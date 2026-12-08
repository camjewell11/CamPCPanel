//! The engine thread: turns knob and button events into volume changes and actions,
//! follows the foreground app for auto profiles, and publishes live state to the UI.

use crate::audio::{app_id_from_path, AppInfo, AppView, Audio, Device, Flow, Matcher, MAX_LEVEL, SYSTEM_SOUNDS};
use crate::config::{parse_color, Action, Config, Curve, Knob, Store, Target, KNOBS};
use crate::hid::{self, HidEvent, LightingSlot};
use crate::{input, winutil};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const HOLD: Duration = Duration::from_millis(500);
const DEBOUNCE: Duration = Duration::from_millis(40);
const OVERLAY_TIME: Duration = Duration::from_millis(1600);
const FOCUS_EVERY: Duration = Duration::from_millis(250);
const SESSIONS_EVERY: Duration = Duration::from_millis(1000);
const DEVICES_EVERY: Duration = Duration::from_millis(3000);
const EMIT_EVERY: Duration = Duration::from_millis(33);
const AUDIO_EMIT_EVERY: Duration = Duration::from_millis(250);
/// Shell surfaces that take focus briefly; they never play audio, so focus tracking skips them.
const IGNORED_FOCUS: &[&str] = &[
    "explorer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "lockapp.exe",
    "textinputhost.exe",
];

pub enum Msg {
    Hid(HidEvent),
    ConfigChanged,
    SelectProfile(String),
    SetAppVolume(String, f32),
    SetAppMute(String, bool),
    SetDeviceVolume(Flow, String, f32),
    SetDeviceMute(Flow, String, bool),
    SetDefaultOutput(String),
    PreviewOverlay,
    /// Undo any volume boost before the app exits, then reply.
    Shutdown(Sender<()>),
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KnobLive {
    /// Where the physical knob sits, 0 to 100, once the panel has reported it.
    pub position: Option<u8>,
    /// The volume of what the knob controls, 0 to 100, if that exists right now.
    pub level: Option<u8>,
    pub muted: bool,
    pub pressed: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub connected: bool,
    pub serial: Option<String>,
    pub knobs: Vec<KnobLive>,
    pub active_profile: String,
    pub focused: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioSnapshot {
    pub apps: Vec<AppView>,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub known: HashMap<String, AppInfo>,
    pub output_level: Option<(u8, bool)>,
    pub input_level: Option<(u8, bool)>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Snapshot {
    pub live: Live,
    pub audio: AudioSnapshot,
}

pub type Shared = Arc<Mutex<Snapshot>>;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayInfo {
    pub title: String,
    pub detail: String,
    /// "output", "mic", "app", "apps", "focused", "except", "profile", or "none"
    pub glyph: &'static str,
    pub app: Option<String>,
    pub level: Option<u8>,
    pub muted: bool,
    /// The knob asked for more than the apps could get: the boost is out of room on this device.
    pub capped: bool,
    pub color: String,
}

/// The volume (0 to 1, or past 1 for a boost) a knob position maps to while `output` is the default output.
pub fn knob_level(raw: u8, k: &Knob, output: Option<&str>) -> f32 {
    let mut f = raw as f32 / 255.0;
    if raw <= 2 {
        f = 0.0;
    } else if raw >= 253 {
        f = 1.0;
    }
    if k.curve == Curve::Fine {
        f *= f;
    }
    let (min, max) = k.range(output);
    let (lo, hi) = (min as f32 / 100.0, max as f32 / 100.0);
    lo + f * (hi - lo)
}

/// Whether a knob reading is a real move rather than the pot jittering by one step.
pub fn accept_move(prev: Option<u8>, raw: u8) -> bool {
    match prev {
        None => true,
        Some(p) => p != raw && (p.abs_diff(raw) >= 2 || raw == 0 || raw == 255),
    }
}

/// 0 to 1 (or up to `MAX_LEVEL` for a boosted app) as a percentage.
fn pct(v: f32) -> u8 {
    (v.clamp(0.0, MAX_LEVEL) * 100.0).round() as u8
}

/// A knob's target with "focused" turned into the actual app.
enum Resolved {
    Nothing,
    Endpoint(Flow, Option<String>),
    Apps(Vec<String>),
    Except(Vec<String>),
}

#[derive(Default, Clone, Copy)]
struct Button {
    down: Option<Instant>,
    hold_fired: bool,
    last_up: Option<Instant>,
}

pub struct Engine {
    app: AppHandle,
    store: Arc<Store>,
    shared: Shared,
    lighting: LightingSlot,
    audio: Audio,
    data_dir: PathBuf,
    config: Config,
    active: String,
    live: Live,
    raw: [Option<u8>; KNOBS],
    buttons: [Button; KNOBS],
    focused: Option<String>,
    focus_pid: Option<u32>,
    own_pid: u32,
    overlay_until: Option<Instant>,
    emitted_live: Option<Live>,
    emitted_audio: Option<AudioSnapshot>,
    last_emit: Instant,
    last_audio_emit: Instant,
    last_focus: Instant,
    last_sessions: Instant,
    last_devices: Instant,
    outputs: Vec<Device>,
    inputs: Vec<Device>,
    /// The default output as of the last session refresh, to notice when it changes.
    default_output: Option<String>,
}

pub fn load_known(dir: &std::path::Path) -> HashMap<String, AppInfo> {
    std::fs::read_to_string(dir.join("apps.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

impl Engine {
    pub fn run(app: AppHandle, store: Arc<Store>, shared: Shared, lighting: LightingSlot, data_dir: PathBuf, rx: Receiver<Msg>) {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let audio = match Audio::new(load_known(&data_dir), data_dir.join("boost.json")) {
            Ok(a) => a,
            Err(e) => {
                crate::log!("Windows audio is unavailable: {e}");
                return;
            }
        };
        let config = store.get();
        let active = config.active_profile.clone();
        let long_ago = Instant::now() - Duration::from_secs(60);
        let mut e = Engine {
            app,
            store,
            shared,
            lighting,
            audio,
            data_dir,
            live: Live { knobs: vec![KnobLive::default(); KNOBS], active_profile: active.clone(), ..Live::default() },
            config,
            active,
            raw: [None; KNOBS],
            buttons: [Button::default(); KNOBS],
            focused: None,
            focus_pid: None,
            own_pid: std::process::id(),
            overlay_until: None,
            emitted_live: None,
            emitted_audio: None,
            last_emit: long_ago,
            last_audio_emit: long_ago,
            last_focus: long_ago,
            last_sessions: long_ago,
            last_devices: long_ago,
            outputs: vec![],
            inputs: vec![],
            default_output: None,
        };
        e.push_lighting();
        e.tick();
        loop {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(msg) => {
                    // Knob reports arrive in bursts; keep only the newest per knob.
                    let mut knobs: [Option<(u8, bool)>; KNOBS] = [None; KNOBS];
                    let mut queue = vec![msg];
                    while let Ok(m) = rx.try_recv() {
                        queue.push(m);
                    }
                    for m in queue {
                        match m {
                            Msg::Hid(HidEvent::Knob { index, value, initial }) => {
                                knobs[index] = Some((value, initial && knobs[index].map_or(true, |(_, i)| i)))
                            }
                            other => {
                                e.flush_knobs(&mut knobs);
                                e.handle(other);
                            }
                        }
                    }
                    e.flush_knobs(&mut knobs);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            e.tick();
        }
    }

    fn profile(&self) -> &crate::config::Profile {
        self.config.profile(&self.active)
    }

    fn knob(&self, i: usize) -> Knob {
        self.profile().knobs[i].clone()
    }

    fn flush_knobs(&mut self, knobs: &mut [Option<(u8, bool)>; KNOBS]) {
        for (i, k) in knobs.iter_mut().enumerate() {
            if let Some((value, initial)) = k.take() {
                self.knob_moved(i, value, initial);
            }
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Hid(HidEvent::Connected { serial }) => {
                self.live.connected = true;
                self.live.serial = Some(serial);
                self.push_lighting();
            }
            Msg::Hid(HidEvent::Disconnected) => {
                self.live.connected = false;
                self.raw = [None; KNOBS];
                for k in &mut self.live.knobs {
                    k.position = None;
                    k.pressed = false;
                }
            }
            Msg::Hid(HidEvent::Knob { index, value, initial }) => self.knob_moved(index, value, initial),
            Msg::Hid(HidEvent::Button { index, pressed }) => self.button(index, pressed),
            Msg::ConfigChanged => {
                self.config = self.store.get();
                if !self.config.profiles.iter().any(|p| p.id == self.active) {
                    self.active = self.config.active_profile.clone();
                }
                self.after_profile_change();
            }
            Msg::SelectProfile(id) => self.switch_profile(&id, true, false),
            Msg::SetAppVolume(app, v) => {
                self.audio.set_apps_volume(&Matcher::Apps(&[app]), v);
                self.refresh_sessions(false);
            }
            Msg::SetAppMute(app, m) => {
                self.audio.set_apps_mute(&Matcher::Apps(&[app]), m);
                self.refresh_sessions(false);
            }
            Msg::Shutdown(done) => {
                self.audio.end_boost();
                let _ = done.send(());
            }
            Msg::SetDeviceVolume(flow, id, v) => {
                self.audio.set_endpoint_volume(flow, Some(&id), v);
                self.refresh_devices();
            }
            Msg::SetDeviceMute(flow, id, m) => {
                self.audio.set_endpoint_mute(flow, Some(&id), m);
                self.refresh_devices();
            }
            Msg::SetDefaultOutput(id) => {
                self.audio.set_default_output(&id);
                self.refresh_devices();
            }
            Msg::PreviewOverlay => {
                let k = self.knob(0);
                let r = self.resolve(&k.target);
                let state = self.target_state(&r);
                let mut info = self.describe(&k, &r);
                info.level = state.map(|s| pct(s.0)).or(Some(64));
                info.muted = state.is_some_and(|s| s.1);
                self.show_overlay(info, true);
            }
        }
    }

    // ---- knobs ----

    fn knob_moved(&mut self, i: usize, raw: u8, initial: bool) {
        if initial {
            self.raw[i] = Some(raw);
            self.live.knobs[i].position = Some(pct(raw as f32 / 255.0));
            return;
        }
        if !accept_move(self.raw[i], raw) {
            return;
        }
        self.raw[i] = Some(raw);
        self.live.knobs[i].position = Some(pct(raw as f32 / 255.0));
        let k = self.knob(i);
        let output = self.audio.default_id(Flow::Output);
        let level = knob_level(raw, &k, output.as_deref());
        let r = self.resolve(&k.target);
        let found = match &r {
            Resolved::Nothing => false,
            Resolved::Endpoint(flow, id) => self.audio.set_endpoint_volume(*flow, id.as_deref(), level),
            Resolved::Apps(apps) => self.audio.set_apps_volume(&Matcher::Apps(apps), level) > 0,
            Resolved::Except(apps) => self.audio.set_apps_volume(&Matcher::AllExcept(apps), level) > 0,
        };
        let state = if found { self.target_state(&r) } else { None };
        let muted = state.is_some_and(|s| s.1);
        // Show what the apps actually got: a boost stops where the device runs out of volume.
        let capped = matches!(r, Resolved::Apps(_) | Resolved::Except(_)) && state.is_some_and(|s| s.0 + 0.015 < level);
        let got = if capped { state.map_or(level, |s| s.0) } else { level };
        self.live.knobs[i].level = found.then_some(pct(got));
        self.live.knobs[i].muted = muted;
        let mut info = self.describe(&k, &r);
        info.level = Some(pct(got));
        info.muted = muted;
        info.capped = capped;
        if !found && !matches!(r, Resolved::Nothing) {
            info.detail = match k.target {
                Target::Focused => "No audio from this app".into(),
                Target::AllExcept { .. } => "Nothing else is playing".into(),
                _ => "Not running".into(),
            };
        }
        if !matches!(k.target, Target::None) {
            self.show_overlay(info, false);
        }
    }

    fn resolve(&self, t: &Target) -> Resolved {
        match t {
            Target::None => Resolved::Nothing,
            Target::Master { device } => Resolved::Endpoint(Flow::Output, device.clone()),
            Target::Mic { device } => Resolved::Endpoint(Flow::Input, device.clone()),
            Target::Apps { apps } if apps.is_empty() => Resolved::Nothing,
            Target::Apps { apps } => Resolved::Apps(apps.clone()),
            Target::AllExcept { apps } => Resolved::Except(apps.clone()),
            Target::Focused => match &self.focused {
                Some(a) => Resolved::Apps(vec![a.clone()]),
                None => Resolved::Nothing,
            },
        }
    }

    fn target_state(&mut self, r: &Resolved) -> Option<(f32, bool)> {
        match r {
            Resolved::Nothing => None,
            Resolved::Endpoint(flow, id) => self.audio.endpoint_state(*flow, id.as_deref()),
            Resolved::Apps(apps) => self.audio.apps_state(&Matcher::Apps(apps)),
            Resolved::Except(apps) => self.audio.apps_state(&Matcher::AllExcept(apps)),
        }
    }

    fn set_target_mute(&mut self, r: &Resolved, mute: bool) {
        match r {
            Resolved::Nothing => {}
            Resolved::Endpoint(flow, id) => {
                self.audio.set_endpoint_mute(*flow, id.as_deref(), mute);
            }
            Resolved::Apps(apps) => {
                self.audio.set_apps_mute(&Matcher::Apps(apps), mute);
            }
            Resolved::Except(apps) => {
                self.audio.set_apps_mute(&Matcher::AllExcept(apps), mute);
            }
        }
    }

    fn names(&self, apps: &[String]) -> String {
        match apps.len() {
            0 => "No apps".into(),
            1 => self.audio.app_name(&apps[0]),
            2 => format!("{} + {}", self.audio.app_name(&apps[0]), self.audio.app_name(&apps[1])),
            n => format!("{} + {} more", self.audio.app_name(&apps[0]), n - 1),
        }
    }

    fn describe(&self, k: &Knob, r: &Resolved) -> OverlayInfo {
        let (title, detail, glyph, app) = match (&k.target, r) {
            (Target::Master { device }, _) => (
                "Volume".to_string(),
                self.audio.device_display_name(Flow::Output, device.as_deref()).unwrap_or_default(),
                "output",
                None,
            ),
            (Target::Mic { device }, _) => (
                "Microphone".to_string(),
                self.audio.device_display_name(Flow::Input, device.as_deref()).unwrap_or_default(),
                "mic",
                None,
            ),
            (Target::Focused, Resolved::Apps(apps)) => {
                (self.audio.app_name(&apps[0]), "Focused app".to_string(), "focused", Some(apps[0].clone()))
            }
            (Target::Focused, _) => ("Focused app".to_string(), "Nothing focused".to_string(), "focused", None),
            (Target::Apps { apps }, _) if apps.len() == 1 => (self.names(apps), String::new(), "app", Some(apps[0].clone())),
            (Target::Apps { apps }, _) => (self.names(apps), format!("{} apps", apps.len()), "apps", apps.first().cloned()),
            (Target::AllExcept { apps }, _) if apps.is_empty() => ("All apps".to_string(), String::new(), "except", None),
            (Target::AllExcept { apps }, _) => ("Everything else".to_string(), format!("except {}", self.names(apps)), "except", None),
            (Target::None, _) => ("Not assigned".to_string(), String::new(), "none", None),
        };
        let title = if k.label.trim().is_empty() || matches!(k.target, Target::Focused) { title } else { k.label.trim().to_string() };
        OverlayInfo { title, detail, glyph, app, level: None, muted: false, capped: false, color: k.color.clone() }
    }

    // ---- buttons ----

    fn button(&mut self, i: usize, pressed: bool) {
        let now = Instant::now();
        let b = self.buttons[i];
        self.live.knobs[i].pressed = pressed;
        let k = self.knob(i);
        if pressed {
            if b.down.is_some() || b.last_up.is_some_and(|t| now - t < DEBOUNCE) {
                return;
            }
            self.buttons[i].down = Some(now);
            self.buttons[i].hold_fired = false;
            if k.hold == Action::None {
                self.run_action(i, &k.press);
            }
        } else {
            let Some(down) = b.down else { return };
            self.buttons[i].down = None;
            self.buttons[i].last_up = Some(now);
            if k.hold != Action::None && !b.hold_fired && now - down < HOLD {
                self.run_action(i, &k.press);
            }
        }
    }

    fn check_holds(&mut self) {
        for i in 0..KNOBS {
            let b = self.buttons[i];
            if let Some(down) = b.down {
                if !b.hold_fired && down.elapsed() >= HOLD {
                    self.buttons[i].hold_fired = true;
                    let k = self.knob(i);
                    if k.hold != Action::None {
                        self.run_action(i, &k.hold);
                    }
                }
            }
        }
    }

    fn run_action(&mut self, i: usize, action: &Action) {
        let k = self.knob(i);
        match action {
            Action::None => {}
            Action::Mute => {
                let r = self.resolve(&k.target);
                let mut info = self.describe(&k, &r);
                match self.target_state(&r) {
                    Some((level, muted)) => {
                        self.set_target_mute(&r, !muted);
                        self.live.knobs[i].muted = !muted;
                        info.level = Some(pct(level));
                        info.muted = !muted;
                    }
                    None => info.detail = "Nothing to mute".into(),
                }
                self.show_overlay(info, false);
            }
            Action::MuteMic => {
                if let Some((level, muted)) = self.audio.endpoint_state(Flow::Input, None) {
                    self.audio.set_endpoint_mute(Flow::Input, None, !muted);
                    let detail = self.audio.device_display_name(Flow::Input, None).unwrap_or_default();
                    self.show_overlay(
                        OverlayInfo { title: "Microphone".into(), detail, glyph: "mic", app: None, level: Some(pct(level)), muted: !muted, capped: false, color: k.color.clone() },
                        false,
                    );
                    self.update_levels();
                }
            }
            Action::Media { key } => input::media(*key),
            Action::Keys { combo } => input::send_combo(combo),
            Action::Launch { path, args } => {
                if !path.trim().is_empty() {
                    winutil::shell_open(path.clone(), args.clone());
                }
            }
            Action::CycleOutput { devices } => {
                let all = self.audio.devices(Flow::Output);
                let list: Vec<&Device> = if devices.is_empty() {
                    all.iter().collect()
                } else {
                    devices.iter().filter_map(|id| all.iter().find(|d| &d.id == id)).collect()
                };
                if list.is_empty() {
                    return;
                }
                let cur = list.iter().position(|d| d.is_default);
                let next = list[cur.map_or(0, |c| (c + 1) % list.len())];
                let (id, name) = (next.id.clone(), next.name.clone());
                self.set_output(&id, &name, &k.color);
            }
            Action::SetOutput { device } => {
                if let Some(d) = self.audio.devices(Flow::Output).into_iter().find(|d| &d.id == device) {
                    self.set_output(&d.id, &d.name, &k.color);
                }
            }
            Action::NextProfile => {
                let ps = &self.config.profiles;
                let cur = ps.iter().position(|p| p.id == self.active).unwrap_or(0);
                let next = ps[(cur + 1) % ps.len()].id.clone();
                self.switch_profile(&next, true, true);
            }
            Action::Profile { id } => {
                let id = id.clone();
                self.switch_profile(&id, true, true);
            }
        }
    }

    fn set_output(&mut self, id: &str, name: &str, color: &str) {
        let ok = self.audio.set_default_output(id);
        let level = self.audio.endpoint_state(Flow::Output, Some(id));
        self.show_overlay(
            OverlayInfo {
                title: name.to_string(),
                detail: if ok { "Default output".into() } else { "Couldn't switch output".into() },
                glyph: "output",
                app: None,
                level: level.map(|l| pct(l.0)),
                muted: level.is_some_and(|l| l.1),
                capped: false,
                color: color.to_string(),
            },
            false,
        );
        self.refresh_devices();
    }

    // ---- profiles ----

    fn switch_profile(&mut self, id: &str, manual: bool, announce: bool) {
        if !self.config.profiles.iter().any(|p| p.id == id) {
            return;
        }
        if manual && self.config.active_profile != id {
            let mut c = self.store.get();
            c.active_profile = id.to_string();
            self.config = self.store.set(c);
            let _ = self.app.emit("config", &self.config);
        }
        if self.active == id {
            return;
        }
        self.active = id.to_string();
        self.after_profile_change();
        if announce || !manual {
            let p = self.profile();
            let info = OverlayInfo {
                title: p.name.clone(),
                detail: if manual { "Profile".into() } else { "Switched automatically".into() },
                glyph: "profile",
                app: None,
                level: None,
                muted: false,
                capped: false,
                color: p.knobs[0].color.clone(),
            };
            self.show_overlay(info, false);
        }
    }

    fn after_profile_change(&mut self) {
        self.live.active_profile = self.active.clone();
        self.push_lighting();
        self.update_levels();
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || crate::tray::rebuild(&app));
    }

    fn push_lighting(&self) {
        let colors: Vec<[u8; 3]> = self.profile().knobs.iter().map(|k| parse_color(&k.color).unwrap_or([0, 0, 0])).collect();
        hid::set_lighting(&self.lighting, hid::lighting_report(&colors, self.config.settings.brightness));
    }

    fn check_focus(&mut self) {
        let Some(pid) = winutil::foreground_pid() else { return };
        if pid == self.own_pid || Some(pid) == self.focus_pid {
            return;
        }
        let Some(path) = winutil::process_path(pid) else { return };
        let app = app_id_from_path(&path);
        if IGNORED_FOCUS.contains(&app.as_str()) {
            return;
        }
        self.focus_pid = Some(pid);
        if self.focused.as_deref() == Some(app.as_str()) {
            return;
        }
        self.focused = Some(app.clone());
        self.live.focused = Some(app.clone());
        if !self.audio.known.contains_key(&app) {
            let name = winutil::file_description(&path).unwrap_or_else(|| crate::audio::pretty_app_name(&app));
            self.audio.known.insert(app.clone(), AppInfo { name, path });
            self.audio.known_changed = true;
        }
        // Auto profiles: only on a focus change, so picking a profile by hand sticks until focus moves.
        let auto = self.config.profiles.iter().find(|p| p.auto_apps.contains(&app)).map(|p| p.id.clone());
        let target = auto.unwrap_or_else(|| self.config.active_profile.clone());
        if target != self.active {
            self.switch_profile(&target, false, false);
        }
        self.update_levels();
    }

    // ---- periodic ----

    fn refresh_sessions(&mut self, sync: bool) {
        let appeared = self.audio.refresh();
        self.last_sessions = Instant::now();
        let output = self.audio.default_id(Flow::Output);
        if output != self.default_output {
            let first = self.default_output.is_none();
            self.default_output = output;
            if !first {
                self.output_changed();
            }
        }
        if sync && self.config.settings.sync_new_apps {
            for app in appeared {
                self.sync_new_app(&app);
            }
        }
        if self.audio.known_changed {
            self.audio.known_changed = false;
            if let Ok(text) = serde_json::to_string_pretty(&self.audio.known) {
                let _ = std::fs::write(self.data_dir.join("apps.json"), text);
            }
        }
        self.update_levels();
    }

    /// The default output changed: put each app knob's apps at the level its position means on the new
    /// device, since a knob can have a different range there. Focused-app knobs are left alone, because
    /// their position belongs to whatever app was focused when they were last turned.
    fn output_changed(&mut self) {
        let output = self.default_output.clone();
        let name = self.audio.device_display_name(Flow::Output, output.as_deref()).unwrap_or_default();
        crate::log!("default output is now {name}; applying knob positions");
        for i in 0..KNOBS {
            let Some(raw) = self.raw[i] else { continue };
            let k = self.knob(i);
            let level = knob_level(raw, &k, output.as_deref());
            match &k.target {
                Target::Apps { apps } if !apps.is_empty() => {
                    self.audio.set_apps_volume(&Matcher::Apps(apps), level);
                }
                Target::AllExcept { apps } => {
                    self.audio.set_apps_volume(&Matcher::AllExcept(apps), level);
                }
                _ => {}
            }
        }
    }

    /// A newly started app takes the volume its knob is set to.
    fn sync_new_app(&mut self, app: &str) {
        let output = self.audio.default_id(Flow::Output);
        for i in 0..KNOBS {
            let Some(raw) = self.raw[i] else { continue };
            let k = self.knob(i);
            let applies = match &k.target {
                Target::Apps { apps } => apps.iter().any(|a| a == app),
                Target::AllExcept { apps } => app != SYSTEM_SOUNDS && !apps.iter().any(|a| a == app),
                _ => false,
            };
            if applies {
                self.audio.set_apps_volume(&Matcher::Apps(&[app.to_string()]), knob_level(raw, &k, output.as_deref()));
                crate::log!("set {app} to knob {} position", i + 1);
            }
        }
    }

    fn refresh_devices(&mut self) {
        self.outputs = self.audio.devices(Flow::Output);
        self.inputs = self.audio.devices(Flow::Input);
        self.last_devices = Instant::now();
        self.update_levels();
    }

    fn update_levels(&mut self) {
        for i in 0..KNOBS {
            let k = self.knob(i);
            let r = self.resolve(&k.target);
            let s = self.target_state(&r);
            self.live.knobs[i].level = s.map(|s| pct(s.0));
            self.live.knobs[i].muted = s.is_some_and(|s| s.1);
        }
    }

    fn tick(&mut self) {
        self.check_holds();
        if self.last_focus.elapsed() >= FOCUS_EVERY {
            self.last_focus = Instant::now();
            self.check_focus();
        }
        if self.last_devices.elapsed() >= DEVICES_EVERY {
            self.refresh_devices();
        }
        if self.last_sessions.elapsed() >= SESSIONS_EVERY {
            self.refresh_sessions(true);
        }
        if let Some(until) = self.overlay_until {
            if Instant::now() >= until {
                self.overlay_until = None;
                if let Some(w) = self.app.get_webview_window("overlay") {
                    if let Ok(h) = w.hwnd() {
                        let h = h.0 as isize;
                        let _ = self.app.run_on_main_thread(move || winutil::hide(h));
                    }
                }
            }
        }
        if self.last_emit.elapsed() >= EMIT_EVERY {
            self.publish();
        }
    }

    fn publish(&mut self) {
        self.last_emit = Instant::now();
        if self.emitted_live.as_ref() != Some(&self.live) {
            // Update the snapshot first: a window that loads now listens, then reads it.
            self.shared.lock().unwrap().live = self.live.clone();
            let _ = self.app.emit("live", &self.live);
            self.emitted_live = Some(self.live.clone());
        }
        if self.last_audio_emit.elapsed() < AUDIO_EMIT_EVERY {
            return;
        }
        self.last_audio_emit = Instant::now();
        let audio = AudioSnapshot {
            apps: self.audio.app_views(),
            outputs: self.outputs.clone(),
            inputs: self.inputs.clone(),
            known: self.audio.known.clone(),
            output_level: self.audio.endpoint_state(Flow::Output, None).map(|(l, m)| (pct(l), m)),
            input_level: self.audio.endpoint_state(Flow::Input, None).map(|(l, m)| (pct(l), m)),
        };
        if self.emitted_audio.as_ref() != Some(&audio) {
            self.shared.lock().unwrap().audio = audio.clone();
            let _ = self.app.emit("audio", &audio);
            self.emitted_audio = Some(audio);
        }
    }

    // ---- overlay ----

    fn show_overlay(&mut self, info: OverlayInfo, force: bool) {
        if !self.config.settings.overlay && !force {
            return;
        }
        let Some(w) = self.app.get_webview_window("overlay") else { return };
        let _ = self.app.emit_to("overlay", "overlay", &info);
        if self.overlay_until.is_none() {
            if let Ok(h) = w.hwnd() {
                let h = h.0 as isize;
                let place = winutil::overlay_placement(crate::OVERLAY_W, crate::OVERLAY_H, self.config.settings.overlay_position);
                let _ = self.app.run_on_main_thread(move || winutil::show_passive(h, place));
            }
        }
        self.overlay_until = Some(Instant::now() + OVERLAY_TIME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_knob_positions_to_levels() {
        let k = Knob::default();
        assert_eq!(knob_level(0, &k, None), 0.0);
        assert_eq!(knob_level(2, &k, None), 0.0, "snaps the bottom");
        assert_eq!(knob_level(254, &k, None), 1.0, "snaps the top");
        assert!((knob_level(128, &k, None) - 0.502).abs() < 0.01);
        let trimmed = Knob { min: 20, max: 60, ..Knob::default() };
        assert!((knob_level(0, &trimmed, None) - 0.2).abs() < 1e-6);
        assert!((knob_level(255, &trimmed, None) - 0.6).abs() < 1e-6);
        let fine = Knob { curve: Curve::Fine, ..Knob::default() };
        assert!((knob_level(128, &fine, None) - 0.252).abs() < 0.01);
        let per_device = Knob {
            max: 150,
            ranges: vec![crate::config::DeviceRange { device: "{monitor}".into(), name: String::new(), min: 0, max: 200 }],
            ..Knob::default()
        };
        assert_eq!(knob_level(255, &per_device, Some("{headphones}")), 1.5);
        assert_eq!(knob_level(255, &per_device, Some("{monitor}")), 2.0);
        assert_eq!(knob_level(255, &per_device, None), 1.5);
    }

    #[test]
    fn ignores_one_step_jitter() {
        assert!(accept_move(None, 100));
        assert!(!accept_move(Some(100), 100));
        assert!(!accept_move(Some(100), 101));
        assert!(!accept_move(Some(100), 99));
        assert!(accept_move(Some(100), 102));
        assert!(accept_move(Some(1), 0), "always reaches the ends");
        assert!(accept_move(Some(254), 255));
    }
}
