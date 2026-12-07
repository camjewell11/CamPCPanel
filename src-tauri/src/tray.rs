//! The tray icon: open the window, pick a profile, quit.

use crate::AppState;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

pub const ID: &str = "campanel";

fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let config = state.store.get();
    let active = state.shared.lock().unwrap().live.active_profile.clone();
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "open", "Open CamPanel", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    for p in &config.profiles {
        let on = if active.is_empty() { p.id == config.active_profile } else { p.id == active };
        menu.append(&CheckMenuItem::with_id(app, format!("profile:{}", p.id), &p.name, true, on, None::<&str>)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit CamPanel", true, None::<&str>)?)?;
    Ok(menu)
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id(ID)
        .tooltip("CamPanel")
        .menu(&menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == "open" {
                crate::show_main(app);
            } else if id == "quit" {
                app.exit(0);
            } else if let Some(p) = id.strip_prefix("profile:") {
                let state = app.state::<AppState>();
                let _ = state.tx.lock().unwrap().send(crate::engine::Msg::SelectProfile(p.to_string()));
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                crate::show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

pub fn rebuild(app: &AppHandle) {
    if let (Some(tray), Ok(m)) = (app.tray_by_id(ID), menu(app)) {
        let _ = tray.set_menu(Some(m));
    }
}
