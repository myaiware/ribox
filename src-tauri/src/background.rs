// Closing the window keeps Ribox running, so accounts keep delivering notifications.
use tauri::{AppHandle, Manager, RunEvent, Window};

use crate::{badges::Unread, MAIN_WINDOW};

#[cfg(not(target_os = "linux"))]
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

pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    if let RunEvent::Exit = event {
        crate::window_state::save(app);
    }
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen {
        has_visible_windows: false,
        ..
    } = event
    {
        show(app);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let mut tray = TrayIconBuilder::with_id(TRAY)
        .tooltip(tooltip(Unread::None))
        .menu(&tray_menu(app)?)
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
    #[cfg(target_os = "macos")]
    {
        tray = tray.icon_templated(menu_bar_icon());
    }
    #[cfg(target_os = "windows")]
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn init(_: &AppHandle) -> tauri::Result<()> {
    Ok(())
}

// Clicks on these items reach `menu::handle`, like every menu event.
#[cfg(not(target_os = "linux"))]
fn tray_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let status = crate::focus::status(app);
    tauri::menu::MenuBuilder::new(app)
        .text("show", "Show Ribox")
        .separator()
        .item(&crate::menu::focus_submenu(app, Some(&status))?)
        .separator()
        .text("quit", "Quit Ribox")
        .build()
}

// The Focus line in the tray menu follows the state.
#[cfg(not(target_os = "linux"))]
pub fn refresh_menu(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY) else {
        return;
    };
    match tray_menu(app) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(e) => eprintln!("could not update the tray menu: {e}"),
    }
}

#[cfg(target_os = "linux")]
pub fn refresh_menu(_: &AppHandle) {}

// macOS writes the count beside the menu bar icon; a Windows tray icon cannot hold text, so it gets a dot.
#[cfg(not(target_os = "linux"))]
pub fn show_unread(app: &AppHandle, total: Unread) {
    let Some(tray) = app.tray_by_id(TRAY) else {
        return;
    };
    let _ = tray.set_tooltip(Some(tooltip(total)));
    #[cfg(target_os = "macos")]
    let _ = tray.set_title(crate::badges::label(total));
    #[cfg(target_os = "windows")]
    if let Some(icon) = app.default_window_icon() {
        let icon = match total {
            Unread::None => icon.clone(),
            _ => crate::badges::with_dot(icon),
        };
        let _ = tray.set_icon(Some(icon));
    }
}

#[cfg(target_os = "linux")]
pub fn show_unread(_: &AppHandle, _: Unread) {}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn tooltip(total: Unread) -> String {
    match total {
        Unread::None => "Ribox".into(),
        Unread::Dot => "Ribox, unread".into(),
        Unread::Count(n) => format!("Ribox, {n} unread"),
    }
}

// The "r" and its dot from icons/app-icon.svg, black on clear so macOS can tint it as a template.
#[cfg(any(target_os = "macos", test))]
fn menu_bar_icon() -> tauri::image::Image<'static> {
    // 22 pt, the menu bar height, at 2x.
    const SIZE: u32 = 44;
    const SAMPLES: u32 = 4;
    // The mark spans x 300..723 and y 330..740 in the SVG and is drawn 32 px tall.
    let scale = 410.0 / 32.0;
    let left = 511.5 - SIZE as f32 / 2.0 * scale;
    let top = 535.0 - SIZE as f32 / 2.0 * scale;
    let inside = |x: f32, y: f32| {
        let stem = (x - 365.0).powi(2) + (y - y.clamp(395.0, 675.0)).powi(2) <= 65.0f32.powi(2);
        let arc = x <= 525.0
            && y <= 610.0
            && (((x - 525.0).powi(2) + (y - 610.0).powi(2)).sqrt() - 160.0).abs() <= 65.0;
        let dot = (x - 615.0).powi(2) + (y - 450.0).powi(2) <= 108.0f32.powi(2);
        stem || arc || dot
    };
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = left + (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * scale;
                    let y = top + (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * scale;
                    hits += u32::from(inside(x, y));
                }
            }
            let alpha = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
            rgba.extend_from_slice(&[0, 0, 0, alpha]);
        }
    }
    tauri::image::Image::new_owned(rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltips_name_the_count() {
        assert_eq!(tooltip(Unread::None), "Ribox");
        assert_eq!(tooltip(Unread::Dot), "Ribox, unread");
        assert_eq!(tooltip(Unread::Count(120)), "Ribox, 120 unread");
    }

    #[test]
    fn menu_bar_icon_is_the_mark_in_black() {
        let icon = menu_bar_icon();
        let alpha = |x: u32, y: u32| icon.rgba()[((y * icon.width() + x) * 4 + 3) as usize];
        assert_eq!((icon.width(), icon.height()), (44, 44));
        assert!(icon.rgba().chunks(4).all(|px| px[..3] == [0, 0, 0]));
        // Corners stay clear, the stem and the dot are solid.
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(43, 43), 0);
        assert_eq!(alpha(14, 30), 255);
        assert_eq!(alpha(30, 15), 255);
    }
}
