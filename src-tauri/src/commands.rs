use std::time::Duration;

use tauri::{AppHandle, Manager, Window};
use uuid::Uuid;

use crate::{
    accounts::{Account, AccountPatch},
    menu,
    shell::{self, StateView},
    Ribox,
};

// Commands are async: creating or closing webviews from a sync command can deadlock on Windows.

fn account(app: &AppHandle, id: Uuid) -> Result<Account, String> {
    app.state::<Ribox>()
        .store
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .ok_or_else(|| "unknown account".into())
}

#[tauri::command]
pub async fn get_state(app: AppHandle) -> StateView {
    shell::state_view(&app)
}

#[tauri::command]
pub async fn switch_account(window: Window, id: Uuid) -> Result<(), String> {
    let account = account(window.app_handle(), id)?;
    shell::activate(&window, &account).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn add_account(
    window: Window,
    name: String,
    url: String,
    color: String,
) -> Result<Uuid, String> {
    let account = window
        .state::<Ribox>()
        .store
        .lock()
        .unwrap()
        .add(&name, &url, &color)?;
    shell::set_overlay(&window, false).map_err(|e| e.to_string())?;
    shell::activate(&window, &account).map_err(|e| e.to_string())?;
    Ok(account.id)
}

#[tauri::command]
pub async fn update_account(app: AppHandle, id: Uuid, patch: AccountPatch) -> Result<(), String> {
    app.state::<Ribox>()
        .store
        .lock()
        .unwrap()
        .update(id, patch)?;
    shell::emit_state(&app);
    crate::badges::refresh_app_badge(&app);
    Ok(())
}

#[tauri::command]
pub async fn reorder_accounts(app: AppHandle, ids: Vec<Uuid>) -> Result<(), String> {
    app.state::<Ribox>().store.lock().unwrap().reorder(&ids)?;
    shell::emit_state(&app);
    Ok(())
}

#[tauri::command]
pub async fn reload_account(app: AppHandle, id: Uuid) -> Result<(), String> {
    match shell::webview_of(&app, id) {
        Some(webview) => webview.reload().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

#[tauri::command]
pub async fn remove_account(window: Window, id: Uuid) -> Result<(), String> {
    let app = window.app_handle().clone();
    let was_active = app.state::<Ribox>().shell.lock().unwrap().active() == Some(id);
    shell::hibernate(&app, id).map_err(|e| e.to_string())?;
    let next = {
        let ribox = app.state::<Ribox>();
        let mut store = ribox.store.lock().unwrap();
        let index = store.accounts().iter().position(|a| a.id == id);
        store.remove(id)?;
        let accounts = store.accounts();
        index.and_then(|i| {
            accounts
                .get(i.min(accounts.len().saturating_sub(1)))
                .cloned()
        })
    };
    if was_active {
        if let Some(next) = next {
            shell::activate(&window, &next).map_err(|e| e.to_string())?;
        }
    }
    shell::emit_state(&app);
    crate::badges::refresh_app_badge(&app);
    remove_profile(&app, id).await
}

// A webview created moments ago can hold its profile for several seconds after closing.
const PROFILE_REMOVAL_TRIES: u32 = 20;
const PROFILE_REMOVAL_PAUSE: Duration = Duration::from_millis(500);

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) async fn remove_profile(app: &AppHandle, id: Uuid) -> Result<(), String> {
    let mut last_error = String::new();
    for _ in 0..PROFILE_REMOVAL_TRIES {
        match app.remove_profile(*id.as_bytes()).await {
            Ok(()) => return Ok(()),
            Err(e) => last_error = e.to_string(),
        }
        tokio_sleep(PROFILE_REMOVAL_PAUSE).await;
    }
    Err(format!(
        "account removed, but its browsing data was not deleted: {last_error}"
    ))
}

#[cfg(target_os = "linux")]
pub(crate) async fn remove_profile(app: &AppHandle, id: Uuid) -> Result<(), String> {
    let dir = shell::profile_dir(app, id).map_err(|e| e.to_string())?;
    let mut last_error = String::new();
    for _ in 0..PROFILE_REMOVAL_TRIES {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => last_error = e.to_string(),
        }
        tokio_sleep(PROFILE_REMOVAL_PAUSE).await;
    }
    Err(format!(
        "account removed, but its browsing data was not deleted: {last_error}"
    ))
}

async fn tokio_sleep(duration: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(duration)).await;
}

#[tauri::command]
pub async fn account_menu(window: Window, id: Uuid) -> Result<(), String> {
    let account = account(window.app_handle(), id)?;
    menu::popup_account_menu(&window, &account).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_overlay(window: Window, open: bool) -> Result<(), String> {
    shell::set_overlay(&window, open).map_err(|e| e.to_string())
}
