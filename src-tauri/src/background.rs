// Closing the window keeps Ribox running, so accounts keep delivering notifications.
use tauri::{AppHandle, Manager, RunEvent, Window};

use crate::MAIN_WINDOW;

#[cfg(target_os = "windows")]
const TRAY: &str = "main";

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_window(MAIN_WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn quit(app: &AppHandle) {
    app.exit(0);
}

// Returns false when the window should close for real.
pub fn on_close(window: &Window) -> bool {
    // No tray on Linux: it needs libayatana-appindicator, and stock GNOME does not show it.
    if cfg!(target_os = "linux") {
        return window.minimize().is_ok();
    }
    #[cfg(target_os = "windows")]
    if window.app_handle().tray_by_id(TRAY).is_none() {
        return false;
    }
    window.hide().is_ok()
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen {
        has_visible_windows: false,
        ..
    } = event
    {
        show(app);
    }
}

#[cfg(target_os = "windows")]
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    use tauri::{
        menu::MenuBuilder,
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    };

    // Clicks on these items reach `menu::handle`, like every menu event.
    let menu = MenuBuilder::new(app)
        .text("show", "Show Ribox")
        .separator()
        .text("quit", "Quit Ribox")
        .build()?;
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .tooltip("Ribox")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn init(_: &AppHandle) -> tauri::Result<()> {
    Ok(())
}
