//! Windows Core Audio: output/input devices, per-app sessions, and the default device.
//! Everything here lives on the engine thread, which joins the COM multithreaded apartment.

#![allow(non_snake_case)]

use crate::winutil;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{interface, IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateActive, AudioSessionStateExpired,
    EDataFlow, ERole, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

/// The undocumented interface Windows' own sound settings use to change the default device.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, id: PCWSTR, format: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, id: PCWSTR, default: i32, format: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, id: PCWSTR, endpoint: *mut c_void, mix: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, id: PCWSTR, default: i32, def: *mut i64, min: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, id: PCWSTR, period: *mut i64) -> HRESULT;
    fn GetShareMode(&self, id: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, id: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, id: PCWSTR, key: *const c_void, value: *mut c_void) -> HRESULT;
    fn SetPropertyValue(&self, id: PCWSTR, key: *const c_void, value: *mut c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
}

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
pub const SYSTEM_SOUNDS: &str = "#system";
const SESSION_TTL: Duration = Duration::from_millis(1500);

/// The loudest an app can be set: 200%. Past 100% is a boost (see `Boost`).
pub const MAX_LEVEL: f32 = 2.0;

/// A volume multiplier in decibels.
pub fn gain_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-6).log10()
}

fn db_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// The gain a device needs so each app on it can reach its volume: at least 1, at most `MAX_LEVEL`.
pub fn needed_gain(volumes: impl IntoIterator<Item = f32>) -> f32 {
    volumes.into_iter().fold(1.0f32, f32::max).min(MAX_LEVEL)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Output,
    Input,
}

impl Flow {
    fn edf(self) -> EDataFlow {
        match self {
            Flow::Output => eRender,
            Flow::Input => eCapture,
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    pub id: String,
    pub name: String,
    /// 0 to 200; past 100 while boosted.
    pub volume: u16,
    pub muted: bool,
    pub playing: bool,
}

#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub path: String,
}

struct Session {
    app: String,
    key: String,
    /// The output device the session plays on.
    device: String,
    active: bool,
    volume: ISimpleAudioVolume,
}

impl Session {
    /// The session's own Windows volume, 0 to 1.
    fn real(&self) -> f32 {
        unsafe { self.volume.GetMasterVolume().unwrap_or(0.0) }
    }

    fn set_real(&self, v: f32) -> bool {
        unsafe { self.volume.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null()).is_ok() }
    }
}

/// Windows caps an app at its device's volume. To play one louder, CamPanel raises the device by
/// `gain` and divides every app's own volume on it by `gain`: everything else sounds the same, and
/// an app can reach up to `gain` times its old maximum. Volumes CamPanel shows and sets are the
/// apparent ones (own volume times gain). The gain is always just what the loudest app needs, so
/// it returns to 1, and everything to normal, once no app is past 100%.
struct Boost {
    device: String,
    gain: f32,
    /// The device's level in dB without the boost.
    base_db: f32,
    /// The device's volume slider (0 to 1) without the boost, while it's known.
    base_scalar: Option<f32>,
    /// The level CamPanel last set, to notice when something else changes it.
    set_db: f32,
    /// Apps whose sessions are already scaled down for this boost.
    apps: HashSet<String>,
}

/// What's on disk while a boost is on, so a crash can be undone at the next start.
#[derive(Serialize, Deserialize)]
struct BoostRecord {
    device: String,
    gain: f32,
}

/// A device level change worked out before it's made.
struct Plan {
    ep: IAudioEndpointVolume,
    base_db: f32,
    base_scalar: Option<f32>,
    db: f32,
    gain: f32,
}

/// Which sessions a knob or button acts on.
pub enum Matcher<'a> {
    Apps(&'a [String]),
    AllExcept(&'a [String]),
}

impl Matcher<'_> {
    fn matches(&self, app: &str) -> bool {
        match self {
            Matcher::Apps(list) => list.iter().any(|a| a == app),
            Matcher::AllExcept(list) => !list.iter().any(|a| a == app),
        }
    }
}

pub struct Audio {
    en: IMMDeviceEnumerator,
    sessions: Vec<Session>,
    refreshed: Option<Instant>,
    seen_keys: HashSet<String>,
    pid_paths: HashMap<u32, Option<String>>,
    /// Every app seen with audio, for names and icons when it isn't running.
    pub known: HashMap<String, AppInfo>,
    pub known_changed: bool,
    boost: Option<Boost>,
    boost_path: PathBuf,
}

fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
    s
}

fn device_id(d: &IMMDevice) -> Option<String> {
    unsafe { d.GetId().ok().map(take_pwstr) }
}

fn device_name(d: &IMMDevice) -> String {
    unsafe {
        d.OpenPropertyStore(STGM_READ)
            .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
            .and_then(|v| PropVariantToStringAlloc(&v))
            .map(take_pwstr)
            .unwrap_or_else(|_| "Unknown device".into())
    }
}

/// "spotify.exe" from "C:\...\Spotify.exe".
pub fn app_id_from_path(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// A readable name for an app id when its exe has no description: "plex media server.exe" → "Plex Media Server".
pub fn pretty_app_name(id: &str) -> String {
    if id == SYSTEM_SOUNDS {
        return "System sounds".into();
    }
    let stem = id.strip_suffix(".exe").unwrap_or(id);
    stem.split(|c: char| c == ' ' || c == '_' || c == '-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Audio {
    /// `boost_path` records a boost in progress; one left by a crash is undone here.
    pub fn new(known: HashMap<String, AppInfo>, boost_path: PathBuf) -> windows::core::Result<Audio> {
        let en: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let mut a = Audio {
            en,
            sessions: vec![],
            refreshed: None,
            seen_keys: HashSet::new(),
            pid_paths: HashMap::new(),
            known,
            known_changed: false,
            boost: None,
            boost_path,
        };
        a.recover_boost();
        Ok(a)
    }

    pub fn devices(&self, flow: Flow) -> Vec<Device> {
        let default = self.default_id(flow);
        let mut out = vec![];
        unsafe {
            let Ok(coll) = self.en.EnumAudioEndpoints(flow.edf(), DEVICE_STATE_ACTIVE) else { return out };
            for i in 0..coll.GetCount().unwrap_or(0) {
                let Ok(d) = coll.Item(i) else { continue };
                let Some(id) = device_id(&d) else { continue };
                out.push(Device { is_default: default.as_deref() == Some(&id), name: device_name(&d), id });
            }
        }
        out
    }

    pub fn default_id(&self, flow: Flow) -> Option<String> {
        unsafe { self.en.GetDefaultAudioEndpoint(flow.edf(), eMultimedia).ok().and_then(|d| device_id(&d)) }
    }

    fn device(&self, flow: Flow, id: Option<&str>) -> Option<IMMDevice> {
        unsafe {
            match id {
                Some(id) => self.en.GetDevice(&HSTRING::from(id)).ok(),
                None => self.en.GetDefaultAudioEndpoint(flow.edf(), eMultimedia).ok(),
            }
        }
    }

    pub fn device_display_name(&self, flow: Flow, id: Option<&str>) -> Option<String> {
        self.device(flow, id).map(|d| device_name(&d))
    }

    fn endpoint(&self, flow: Flow, id: Option<&str>) -> Option<IAudioEndpointVolume> {
        let d = self.device(flow, id)?;
        unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok() }
    }

    /// Volume (0 to 1) and mute of a device.
    /// The boost on a device, if `id` (or the default output, for None) has one.
    fn boost_on(&self, flow: Flow, id: Option<&str>) -> Option<&Boost> {
        if flow != Flow::Output {
            return None;
        }
        let b = self.boost.as_ref()?;
        let id = id.map(str::to_string).or_else(|| self.default_id(Flow::Output))?;
        (b.device == id).then_some(b)
    }

    /// Volume (0 to 1) and mute of a device. While boosted, the volume is the one the user set.
    pub fn endpoint_state(&self, flow: Flow, id: Option<&str>) -> Option<(f32, bool)> {
        let ep = self.endpoint(flow, id)?;
        unsafe {
            let mut level = ep.GetMasterVolumeLevelScalar().ok()?;
            if let Some(b) = self.boost_on(flow, id) {
                let unchanged = ep.GetMasterVolumeLevel().is_ok_and(|db| (db - b.set_db).abs() < 0.1);
                if let (true, Some(base)) = (unchanged, b.base_scalar) {
                    level = base;
                }
            }
            Some((level, ep.GetMute().ok()?.as_bool()))
        }
    }

    pub fn set_endpoint_volume(&mut self, flow: Flow, id: Option<&str>, level: f32) -> bool {
        let Some(ep) = self.endpoint(flow, id) else { return false };
        let level = level.clamp(0.0, 1.0);
        let ok = unsafe { ep.SetMasterVolumeLevelScalar(level, std::ptr::null()).is_ok() };
        // Boosted: that's the new unboosted level; raise the device above it again.
        let boosted = self.boost_on(flow, id).map(|b| (b.device.clone(), b.gain));
        if let (true, Some((device, gain))) = (ok, boosted) {
            let base = unsafe { ep.GetMasterVolumeLevel().unwrap_or(0.0) };
            if let Some(b) = self.boost.as_mut() {
                b.base_db = base;
                b.base_scalar = Some(level);
                b.set_db = base;
            }
            self.fresh();
            self.rebalance(&device, None, Some(gain));
        }
        ok
    }

    pub fn set_endpoint_mute(&self, flow: Flow, id: Option<&str>, mute: bool) -> bool {
        self.endpoint(flow, id)
            .map(|ep| unsafe { ep.SetMute(mute, std::ptr::null()).is_ok() })
            .unwrap_or(false)
    }

    pub fn set_default_output(&self, id: &str) -> bool {
        unsafe {
            let Ok(policy) = CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) else {
                crate::log!("IPolicyConfig is unavailable");
                return false;
            };
            let id = HSTRING::from(id);
            let mut ok = true;
            for role in [eConsole, eMultimedia, eCommunications] {
                ok &= policy.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role).is_ok();
            }
            ok
        }
    }

    fn pid_path(&mut self, pid: u32) -> Option<String> {
        self.pid_paths.entry(pid).or_insert_with(|| winutil::process_path(pid)).clone()
    }

    /// Re-reads every audio session on every active output device.
    /// Returns the apps whose sessions appeared since the last refresh (none on the first).
    pub fn refresh(&mut self) -> Vec<String> {
        let first = self.refreshed.is_none();
        let mut sessions = vec![];
        let mut live_pids = HashSet::new();
        unsafe {
            if let Ok(coll) = self.en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                for i in 0..coll.GetCount().unwrap_or(0) {
                    let Ok(dev) = coll.Item(i) else { continue };
                    let Some(device) = device_id(&dev) else { continue };
                    let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                    let Ok(en) = mgr.GetSessionEnumerator() else { continue };
                    for j in 0..en.GetCount().unwrap_or(0) {
                        let Ok(ctl) = en.GetSession(j) else { continue };
                        let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                        let state = ctl.GetState().unwrap_or(AudioSessionStateExpired);
                        if state == AudioSessionStateExpired {
                            continue;
                        }
                        let app = if ctl2.IsSystemSoundsSession() == HRESULT(0) {
                            SYSTEM_SOUNDS.to_string()
                        } else {
                            let pid = ctl2.GetProcessId().unwrap_or(0);
                            if pid == 0 {
                                continue;
                            }
                            live_pids.insert(pid);
                            let Some(path) = self.pid_path(pid) else { continue };
                            let id = app_id_from_path(&path);
                            if !self.known.get(&id).is_some_and(|k| k.path == path) {
                                let name = winutil::file_description(&path).unwrap_or_else(|| pretty_app_name(&id));
                                self.known.insert(id.clone(), AppInfo { name, path });
                                self.known_changed = true;
                            }
                            id
                        };
                        let Ok(volume) = ctl.cast::<ISimpleAudioVolume>() else { continue };
                        let key = ctl2.GetSessionInstanceIdentifier().map(take_pwstr).unwrap_or_default();
                        sessions.push(Session { app, key, device: device.clone(), active: state == AudioSessionStateActive, volume });
                    }
                }
            }
        }
        self.pid_paths.retain(|pid, _| live_pids.contains(pid));
        let mut appeared = vec![];
        let keys: HashSet<String> = sessions.iter().map(|s| s.key.clone()).collect();
        if !first {
            for s in &sessions {
                if !self.seen_keys.contains(&s.key) && !appeared.contains(&s.app) {
                    appeared.push(s.app.clone());
                }
            }
        }
        // An app that starts during a boost would play louder by the gain; scale it like the rest.
        if let Some(b) = self.boost.as_mut() {
            for s in sessions.iter().filter(|s| s.device == b.device && !self.seen_keys.contains(&s.key)) {
                if b.apps.insert(s.app.clone()) {
                    s.set_real(s.real() / b.gain);
                }
            }
        }
        self.seen_keys = keys;
        self.sessions = sessions;
        self.refreshed = Some(Instant::now());
        self.end_stale_boost();
        appeared
    }

    /// A boost stays on its device; once that's no longer the default output, end it. This has to
    /// happen before any boost starts on the new default, since there's only one boost record.
    fn end_stale_boost(&mut self) {
        if let Some(device) = self.boost.as_ref().map(|b| b.device.clone()) {
            if self.default_id(Flow::Output).as_deref() != Some(device.as_str()) {
                self.rebalance(&device, None, Some(1.0));
            }
        }
    }

    fn fresh(&mut self) {
        if self.refreshed.map_or(true, |t| t.elapsed() > SESSION_TTL) {
            self.refresh();
        }
    }

    fn gain_on(&self, device: &str) -> f32 {
        self.boost.as_ref().filter(|b| b.device == device).map_or(1.0, |b| b.gain)
    }

    /// A session's volume as the user sees it: its own volume times its device's boost.
    fn apparent(&self, s: &Session) -> f32 {
        s.real() * self.gain_on(&s.device)
    }

    /// Sets the volume (0 to `MAX_LEVEL`) of matching sessions; returns how many there were.
    /// Past 1 boosts them, on the default output only; elsewhere they stop at 1.
    pub fn set_apps_volume(&mut self, m: &Matcher, level: f32) -> usize {
        self.fresh();
        self.end_stale_boost();
        let level = level.clamp(0.0, MAX_LEVEL);
        let default = self.default_id(Flow::Output);
        let mut n = 0;
        for s in self.sessions.iter().filter(|s| m.matches(&s.app)) {
            n += 1;
            if Some(s.device.as_str()) != default.as_deref() {
                s.set_real(level);
            }
        }
        if let (true, Some(d)) = (n > 0, default) {
            self.rebalance(&d, Some((m, level)), None);
        }
        n
    }

    /// Ends any boost, putting the device and every app back to how they sound unboosted.
    pub fn end_boost(&mut self) {
        if let Some(device) = self.boost.as_ref().map(|b| b.device.clone()) {
            self.fresh();
            self.rebalance(&device, None, Some(1.0));
        }
    }

    /// Applies `change` to a device's sessions and sets its gain to what they now need
    /// (or to `force`), keeping every other session sounding the same.
    fn rebalance(&mut self, device: &str, change: Option<(&Matcher, f32)>, force: Option<f32>) {
        let old = self.gain_on(device);
        let wanted: Vec<Option<(f32, bool)>> = self
            .sessions
            .iter()
            .map(|s| {
                (s.device == device).then(|| match change {
                    Some((m, level)) if m.matches(&s.app) => (level, true),
                    _ => (s.real() * old, false),
                })
            })
            .collect();
        let want = force.unwrap_or_else(|| needed_gain(wanted.iter().flatten().map(|w| w.0)));
        let plan = if want > 1.0 || old > 1.0 || force.is_some() { self.plan_gain(device, want) } else { None };
        let gain = plan.as_ref().map_or(old, |p| p.gain);
        let regain = (gain - old).abs() > 1e-4;
        let apply = |sessions: &[Session]| {
            for (s, w) in sessions.iter().zip(&wanted) {
                if let Some((v, changed)) = w {
                    if *changed || regain {
                        s.set_real(v / gain);
                    }
                }
            }
        };
        match plan {
            // Turning the device up: lower the apps first, so nothing blares for a moment.
            Some(p) if gain >= old => {
                apply(&self.sessions);
                self.commit(device, p);
            }
            Some(p) => {
                self.commit(device, p);
                apply(&self.sessions);
            }
            None => {
                if force.is_some() && self.gain_on(device) > 1.0 {
                    // The device is gone; nothing to restore.
                    self.boost = None;
                    self.save_boost();
                }
                apply(&self.sessions);
            }
        }
    }

    fn plan_gain(&self, device: &str, want: f32) -> Option<Plan> {
        let ep = self.endpoint(Flow::Output, Some(device))?;
        unsafe {
            let cur = ep.GetMasterVolumeLevel().ok()?;
            let (mut lo, mut hi, mut step) = (0f32, 0f32, 0f32);
            ep.GetVolumeRange(&mut lo, &mut hi, &mut step).ok()?;
            let (base_db, base_scalar) = match self.boost.as_ref().filter(|b| b.device == device) {
                Some(b) if (cur - b.set_db).abs() < 0.1 => (b.base_db, b.base_scalar),
                // Changed elsewhere during the boost: the new level counts as boosted.
                Some(b) => (cur - gain_db(b.gain), None),
                None => (cur, ep.GetMasterVolumeLevelScalar().ok()),
            };
            let db = (base_db + gain_db(want.max(1.0))).min(hi);
            Some(Plan { ep, base_db, base_scalar, db, gain: db_gain(db - base_db).max(1.0) })
        }
    }

    fn commit(&mut self, device: &str, p: Plan) {
        let ending = p.gain <= 1.0005;
        unsafe {
            match (ending, p.base_scalar) {
                // Put the slider back exactly where it was.
                (true, Some(s)) => {
                    let _ = p.ep.SetMasterVolumeLevelScalar(s, std::ptr::null());
                }
                _ => {
                    let _ = p.ep.SetMasterVolumeLevel(p.db, std::ptr::null());
                }
            }
        }
        if ending {
            if self.boost.as_ref().is_some_and(|b| b.device == device) {
                self.boost = None;
                crate::log!("volume boost ended");
            }
        } else {
            if let Some(other) = self.boost.as_ref().filter(|b| b.device != device) {
                // end_stale_boost should have ended it; say so rather than silently drop it.
                crate::log!("replacing a boost on another device ({}, x{:.2}) without undoing it", other.device, other.gain);
            }
            let set_db = unsafe { p.ep.GetMasterVolumeLevel().unwrap_or(p.db) };
            let mut apps = self.boost.take().filter(|b| b.device == device).map(|b| b.apps).unwrap_or_else(|| {
                crate::log!("volume boost started");
                HashSet::new()
            });
            apps.extend(self.sessions.iter().filter(|s| s.device == device).map(|s| s.app.clone()));
            self.boost = Some(Boost { device: device.to_string(), gain: p.gain, base_db: p.base_db, base_scalar: p.base_scalar, set_db, apps });
        }
        self.save_boost();
    }

    fn save_boost(&self) {
        match &self.boost {
            Some(b) => {
                let rec = BoostRecord { device: b.device.clone(), gain: b.gain };
                if let Ok(text) = serde_json::to_string(&rec) {
                    let _ = std::fs::write(&self.boost_path, text);
                }
            }
            None => {
                let _ = std::fs::remove_file(&self.boost_path);
            }
        }
    }

    /// Undoes a boost a crash left behind.
    fn recover_boost(&mut self) {
        let Some(rec) = std::fs::read_to_string(&self.boost_path).ok().and_then(|t| serde_json::from_str::<BoostRecord>(&t).ok()) else {
            return;
        };
        self.refresh();
        if let Some(ep) = self.endpoint(Flow::Output, Some(&rec.device)) {
            unsafe {
                if let Ok(cur) = ep.GetMasterVolumeLevel() {
                    let _ = ep.SetMasterVolumeLevel(cur - gain_db(rec.gain), std::ptr::null());
                }
            }
        }
        for s in self.sessions.iter().filter(|s| s.device == rec.device) {
            s.set_real(s.real() * rec.gain);
        }
        let _ = std::fs::remove_file(&self.boost_path);
        crate::log!("undid a volume boost left from last time (x{:.2})", rec.gain);
    }

    pub fn set_apps_mute(&mut self, m: &Matcher, mute: bool) -> usize {
        self.fresh();
        let mut n = 0;
        for s in self.sessions.iter().filter(|s| m.matches(&s.app)) {
            if unsafe { s.volume.SetMute(mute, std::ptr::null()) }.is_ok() {
                n += 1;
            }
        }
        n
    }

    /// The loudest matching session's volume, and whether every matching session is muted.
    pub fn apps_state(&mut self, m: &Matcher) -> Option<(f32, bool)> {
        self.fresh();
        let mut level: Option<f32> = None;
        let mut all_muted = true;
        for s in self.sessions.iter().filter(|s| m.matches(&s.app)) {
            let v = self.apparent(s);
            level = Some(level.map_or(v, |l: f32| l.max(v)));
            all_muted &= unsafe { s.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
        }
        level.map(|l| (l, all_muted))
    }

    pub fn app_name(&self, id: &str) -> String {
        self.known.get(id).map(|k| k.name.clone()).unwrap_or_else(|| pretty_app_name(id))
    }

    /// One row per app with audio, for the mixer view.
    pub fn app_views(&self) -> Vec<AppView> {
        let mut out: Vec<AppView> = vec![];
        for s in &self.sessions {
            let muted = unsafe { s.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
            let volume = (self.apparent(s) * 100.0).round() as u16;
            if let Some(row) = out.iter_mut().find(|r| r.id == s.app) {
                row.volume = row.volume.max(volume);
                row.muted &= muted;
                row.playing |= s.active;
            } else {
                out.push(AppView { id: s.app.clone(), name: self.app_name(&s.app), volume, muted, playing: s.active });
            }
        }
        out.sort_by(|a, b| (a.id == SYSTEM_SOUNDS).cmp(&(b.id == SYSTEM_SOUNDS)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_and_names() {
        assert_eq!(app_id_from_path(r"C:\Program Files\Plex\Plex.exe"), "plex.exe");
        assert_eq!(pretty_app_name("plex media server.exe"), "Plex Media Server");
        assert_eq!(pretty_app_name("obs64.exe"), "Obs64");
        assert_eq!(pretty_app_name(SYSTEM_SOUNDS), "System sounds");
    }

    #[test]
    fn boost_math() {
        assert_eq!(needed_gain([0.5, 0.8]), 1.0);
        assert_eq!(needed_gain([0.5, 1.6]), 1.6);
        assert_eq!(needed_gain([3.0]), MAX_LEVEL);
        assert!((gain_db(2.0) - 6.0206).abs() < 1e-3);
        assert!((db_gain(gain_db(1.6)) - 1.6).abs() < 1e-5);
    }

    #[test]
    fn matchers() {
        let list = vec!["discord.exe".to_string()];
        assert!(Matcher::Apps(&list).matches("discord.exe"));
        assert!(!Matcher::Apps(&list).matches("spotify.exe"));
        assert!(Matcher::AllExcept(&list).matches("spotify.exe"));
        assert!(!Matcher::AllExcept(&list).matches("discord.exe"));
    }
}
