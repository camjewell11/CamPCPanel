#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod engine;
mod hid;
mod import;
mod input;
mod tray;
mod winutil;

use audio::{AppInfo, Flow};
use base64::Engine as _;
use config::{Config, Store};
use engine::{Msg, Shared};
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

pub const OVERLAY_W: i32 = 340;
pub const OVERLAY_H: i32 = 92;

static LOG: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

pub fn write_log(line: String) {
    eprintln!("{line}");
    if let Some(f) = LOG.get() {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f.lock().unwrap(), "[{secs}] {line}");
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::write_log(format!($($t)*)) };
}

pub struct AppState {
    pub store: Arc<Store>,
    pub shared: Shared,
    pub tx: Mutex<Sender<Msg>>,
    icons: Mutex<HashMap<String, Option<String>>>,
    data_dir: PathBuf,
}

impl AppState {
    fn send(&self, m: Msg) {
        let _ = self.tx.lock().unwrap().send(m);
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Initial {
    config: Config,
    snapshot: engine::Snapshot,
    pcpanel_found: bool,
    pcpanel_running: bool,
}

#[tauri::command]
fn get_initial(state: State<AppState>) -> Initial {
    Initial {
        config: state.store.get(),
        snapshot: state.shared.lock().unwrap().clone(),
        pcpanel_found: import::pcpanel_save_path().is_some(),
        pcpanel_running: winutil::process_running("pcpanel.exe"),
    }
}

#[tauri::command]
fn save_config(state: State<AppState>, config: Config) -> Config {
    let saved = state.store.set(config);
    state.send(Msg::ConfigChanged);
    saved
}

#[tauri::command]
fn select_profile(state: State<AppState>, id: String) {
    state.send(Msg::SelectProfile(id));
}

#[tauri::command]
fn set_app_volume(state: State<AppState>, app: String, volume: f32) {
    state.send(Msg::SetAppVolume(app, volume));
}

#[tauri::command]
fn set_app_mute(state: State<AppState>, app: String, mute: bool) {
    state.send(Msg::SetAppMute(app, mute));
}

fn flow(input: bool) -> Flow {
    if input {
        Flow::Input
    } else {
        Flow::Output
    }
}

#[tauri::command]
fn set_device_volume(state: State<AppState>, input: bool, id: String, volume: f32) {
    state.send(Msg::SetDeviceVolume(flow(input), id, volume));
}

#[tauri::command]
fn set_device_mute(state: State<AppState>, input: bool, id: String, mute: bool) {
    state.send(Msg::SetDeviceMute(flow(input), id, mute));
}

#[tauri::command]
fn set_default_output(state: State<AppState>, id: String) {
    state.send(Msg::SetDefaultOutput(id));
}

#[tauri::command]
fn preview_overlay(state: State<AppState>) {
    state.send(Msg::PreviewOverlay);
}

/// An app's icon as a data URL, from its exe (known from audio sessions, or passed in).
#[tauri::command]
async fn app_icon(state: State<'_, AppState>, app: String, path: Option<String>) -> Result<Option<String>, ()> {
    if let Some(hit) = state.icons.lock().unwrap().get(&app) {
        return Ok(hit.clone());
    }
    let path = path.or_else(|| state.shared.lock().unwrap().audio.known.get(&app).map(|k| k.path.clone()));
    let Some(path) = path else { return Ok(None) };
    let url = winutil::icon_png(&path, 64).map(|png| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)));
    state.icons.lock().unwrap().insert(app, url.clone());
    Ok(url)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowApp {
    id: String,
    name: String,
    path: String,
}

/// Apps with a window open right now, for picking apps that aren't playing audio yet.
#[tauri::command]
async fn window_apps() -> Vec<WindowApp> {
    let own = std::process::id();
    let mut out: Vec<WindowApp> = vec![];
    for pid in winutil::window_pids() {
        if pid == own {
            continue;
        }
        let Some(path) = winutil::process_path(pid) else { continue };
        let id = audio::app_id_from_path(&path);
        if out.iter().any(|a| a.id == id) || id == "applicationframehost.exe" || id == "textinputhost.exe" {
            continue;
        }
        let name = winutil::file_description(&path).unwrap_or_else(|| audio::pretty_app_name(&id));
        out.push(WindowApp { id, name, path });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Adds the PCPanel app's profiles; with `replace`, they become the only profiles.
#[tauri::command]
fn import_pcpanel(state: State<AppState>, replace: bool) -> Result<Config, String> {
    let path = import::pcpanel_save_path().ok_or("PCPanel's save.json wasn't found")?;
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (profiles, active) = import::import(&text)?;
    let mut c = state.store.get();
    if replace {
        c.profiles = profiles;
        if let Some(a) = active {
            c.active_profile = a;
        }
    } else {
        for mut p in profiles {
            while c.profiles.iter().any(|q| q.id == p.id) {
                p.id.push_str("-2");
            }
            p.name = format!("{} (PCPanel)", p.name);
            c.profiles.push(p);
        }
    }
    let saved = state.store.set(c);
    state.send(Msg::ConfigChanged);
    Ok(saved)
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Result<bool, String> {
    let l = app.autolaunch();
    if on { l.enable() } else { l.disable() }.map_err(|e| e.to_string())?;
    Ok(l.is_enabled().unwrap_or(false))
}

#[tauri::command]
fn open_data_dir(state: State<AppState>) {
    winutil::shell_open(state.data_dir.to_string_lossy().into_owned(), String::new());
}

#[tauri::command]
fn known_app(state: State<AppState>, id: String) -> Option<AppInfo> {
    state.shared.lock().unwrap().audio.known.get(&id).cloned()
}

fn data_dir(app: &AppHandle) -> PathBuf {
    let dir = std::env::var_os("CAMPANEL_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| app.path().app_config_dir().expect("no config dir"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn main() {
    let minimized = std::env::args().any(|a| a == "--minimized");
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            let dir = data_dir(&handle);
            if let Ok(f) = std::fs::File::create(dir.join("campanel.log")) {
                let _ = LOG.set(Mutex::new(f));
            }
            log!("CamPanel {} starting; data in {}", env!("CARGO_PKG_VERSION"), dir.display());

            let (store, existed) = Store::open(&dir);
            if !existed {
                if let Some(path) = import::pcpanel_save_path() {
                    match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| import::import(&t)) {
                        Ok((profiles, active)) => {
                            let mut c = store.get();
                            c.profiles = profiles;
                            if let Some(a) = active {
                                c.active_profile = a;
                            }
                            store.set(c);
                            log!("imported settings from {}", path.display());
                        }
                        Err(e) => log!("PCPanel import failed: {e}"),
                    }
                }
                store.save();
            }
            let store = Arc::new(store);
            let shared: Shared = Arc::new(Mutex::new(engine::Snapshot::default()));
            let (tx, rx) = mpsc::channel();
            let lighting = hid::spawn(tx.clone());
            app.manage(AppState { store: store.clone(), shared: shared.clone(), tx: Mutex::new(tx), icons: Mutex::new(HashMap::new()), data_dir: dir.clone() });

            let overlay = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("index.html".into()))
                .title("CamPanel overlay")
                .inner_size(OVERLAY_W as f64, OVERLAY_H as f64)
                .decorations(false)
                .transparent(true)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .shadow(false)
                .visible(false)
                .build()?;
            if let Ok(h) = overlay.hwnd() {
                winutil::make_passive(h.0 as isize);
            }

            tray::create(&handle)?;
            std::thread::Builder::new()
                .name("engine".into())
                .spawn(move || engine::Engine::run(handle, store, shared, lighting, dir, rx))?;

            if !minimized {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_initial,
            save_config,
            select_profile,
            set_app_volume,
            set_app_mute,
            set_device_volume,
            set_device_mute,
            set_default_output,
            preview_overlay,
            app_icon,
            window_apps,
            import_pcpanel,
            get_autostart,
            set_autostart,
            open_data_dir,
            known_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building CamPanel")
        .run(|app, event| {
            // Put a volume boost back before going, so Windows isn't left turned up.
            if let tauri::RunEvent::Exit = event {
                let (done, wait) = mpsc::channel();
                app.state::<AppState>().send(Msg::Shutdown(done));
                let _ = wait.recv_timeout(std::time::Duration::from_secs(2));
            }
        });
}
