use std::{collections::HashMap, sync::Mutex, time::Instant};

use tauri::{
    webview::WebviewBuilder, window::WindowBuilder, LogicalPosition, LogicalSize, Manager, State,
    Webview, WebviewUrl, Window, WindowEvent,
};
use uuid::Uuid;

#[cfg(feature = "probe")]
mod probe;
mod user_agent;

const SIDEBAR_WIDTH: f64 = 64.0;
const MAX_ALIVE: usize = 5;

#[derive(Clone, serde::Deserialize)]
struct Account {
    id: Uuid,
    url: url::Url,
}

#[derive(Default)]
struct Alive(Mutex<HashMap<Uuid, Instant>>);

fn account_label(id: &Uuid) -> String {
    format!("acc-{}", id.simple())
}

fn content_area(window: &Window) -> tauri::Result<(LogicalPosition<f64>, LogicalSize<f64>)> {
    let size = window
        .inner_size()?
        .to_logical::<f64>(window.scale_factor()?);
    Ok((
        LogicalPosition::new(SIDEBAR_WIDTH, 0.0),
        LogicalSize::new((size.width - SIDEBAR_WIDTH).max(0.0), size.height),
    ))
}

fn open_account(window: &Window, account: &Account) -> tauri::Result<Webview> {
    let app = window.app_handle();
    let label = account_label(&account.id);
    for (other, webview) in app.webviews() {
        if other.starts_with("acc-") && other != label {
            webview.hide()?;
        }
    }
    if let Some(webview) = app.get_webview(&label) {
        webview.show()?;
        return Ok(webview);
    }

    let mut builder = WebviewBuilder::new(&label, WebviewUrl::External(account.url.clone()));
    if let Some(user_agent) = user_agent::default() {
        builder = builder.user_agent(user_agent);
    }
    #[cfg(feature = "probe")]
    if let Ok(user_agent) = std::env::var("RIBOX_UA") {
        builder = builder.user_agent(&user_agent);
    }
    // Linux has no profile_identifier: one data directory per account instead.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let builder = builder.profile_identifier(*account.id.as_bytes());
    #[cfg(target_os = "linux")]
    let builder = builder.data_directory(
        app.path()
            .app_data_dir()?
            .join("profiles")
            .join(account.id.to_string()),
    );

    let (position, size) = content_area(window)?;
    window.add_child(builder, position, size)
}

fn hibernate_least_recent(
    window: &Window,
    alive: &mut HashMap<Uuid, Instant>,
) -> tauri::Result<()> {
    while alive.len() > MAX_ALIVE {
        let Some((&oldest, _)) = alive.iter().min_by_key(|(_, used)| **used) else {
            break;
        };
        alive.remove(&oldest);
        if let Some(webview) = window.app_handle().get_webview(&account_label(&oldest)) {
            webview.close()?;
        }
    }
    Ok(())
}

fn relayout(window: &Window) -> tauri::Result<()> {
    let (position, size) = content_area(window)?;
    for (label, webview) in window.app_handle().webviews() {
        if label == "sidebar" {
            webview.set_size(LogicalSize::new(SIDEBAR_WIDTH, size.height))?;
        } else if label.starts_with("acc-") {
            webview.set_position(position)?;
            webview.set_size(size)?;
        }
    }
    Ok(())
}

// async: creating a webview from a sync command can deadlock on Windows.
#[tauri::command]
async fn switch_account(
    window: Window,
    alive: State<'_, Alive>,
    account: Account,
) -> Result<(), String> {
    open_account(&window, &account).map_err(|e| e.to_string())?;
    let mut alive = alive.0.lock().map_err(|e| e.to_string())?;
    alive.insert(account.id, Instant::now());
    hibernate_least_recent(&window, &mut alive).map_err(|e| e.to_string())
}

pub fn run() {
    tauri::Builder::default()
        .manage(Alive::default())
        .invoke_handler(tauri::generate_handler![switch_account])
        .setup(|app| {
            let window = WindowBuilder::new(app.handle(), "main")
                .title("Ribox")
                .inner_size(1200.0, 800.0)
                .build()?;
            let (_, size) = content_area(&window)?;
            window.add_child(
                WebviewBuilder::new("sidebar", WebviewUrl::App("index.html".into())),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(SIDEBAR_WIDTH, size.height),
            )?;
            let resized = window.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::Resized(_) = event {
                    let _ = relayout(&resized);
                }
            });
            #[cfg(feature = "probe")]
            probe::spawn(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Ribox");
}
