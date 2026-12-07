//! Windows Core Audio: output/input devices, per-app sessions, and the default device.
//! Everything here lives on the engine thread, which joins the COM multithreaded apartment.

#![allow(non_snake_case)]

use crate::winutil;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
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
    pub volume: u8,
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
    active: bool,
    volume: ISimpleAudioVolume,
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
    pub fn new(known: HashMap<String, AppInfo>) -> windows::core::Result<Audio> {
        let en: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        Ok(Audio {
            en,
            sessions: vec![],
            refreshed: None,
            seen_keys: HashSet::new(),
            pid_paths: HashMap::new(),
            known,
            known_changed: false,
        })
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
    pub fn endpoint_state(&self, flow: Flow, id: Option<&str>) -> Option<(f32, bool)> {
        let ep = self.endpoint(flow, id)?;
        unsafe { Some((ep.GetMasterVolumeLevelScalar().ok()?, ep.GetMute().ok()?.as_bool())) }
    }

    pub fn set_endpoint_volume(&self, flow: Flow, id: Option<&str>, level: f32) -> bool {
        self.endpoint(flow, id)
            .map(|ep| unsafe { ep.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null()).is_ok() })
            .unwrap_or(false)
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
                        sessions.push(Session { app, key, active: state == AudioSessionStateActive, volume });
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
        self.seen_keys = keys;
        self.sessions = sessions;
        self.refreshed = Some(Instant::now());
        appeared
    }

    fn fresh(&mut self) {
        if self.refreshed.map_or(true, |t| t.elapsed() > SESSION_TTL) {
            self.refresh();
        }
    }

    /// Sets the volume of matching sessions; returns how many there were.
    pub fn set_apps_volume(&mut self, m: &Matcher, level: f32) -> usize {
        self.fresh();
        let mut n = 0;
        for s in self.sessions.iter().filter(|s| m.matches(&s.app)) {
            if unsafe { s.volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null()) }.is_ok() {
                n += 1;
            }
        }
        n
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
            unsafe {
                let v = s.volume.GetMasterVolume().unwrap_or(0.0);
                level = Some(level.map_or(v, |l: f32| l.max(v)));
                all_muted &= s.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            }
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
            let (v, muted) = unsafe {
                (s.volume.GetMasterVolume().unwrap_or(0.0), s.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false))
            };
            let volume = (v * 100.0).round() as u8;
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
    fn matchers() {
        let list = vec!["discord.exe".to_string()];
        assert!(Matcher::Apps(&list).matches("discord.exe"));
        assert!(!Matcher::Apps(&list).matches("spotify.exe"));
        assert!(Matcher::AllExcept(&list).matches("spotify.exe"));
        assert!(!Matcher::AllExcept(&list).matches("discord.exe"));
    }
}
