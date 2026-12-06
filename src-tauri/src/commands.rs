use tauri::{AppHandle, Manager, Window};
use uuid::Uuid;

use crate::{
    accounts::{Account, AccountPatch},
    background,
    focus::{self, QuietHours},
    mailto, menu, profiles,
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
    let sound_changed = patch.sound_muted.is_some() || patch.focus_allowed.is_some();
    app.state::<Ribox>()
        .store
        .lock()
        .unwrap()
        .update(id, patch)?;
    if sound_changed {
        shell::reconcile_sounds(&app);
    }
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
    // Out of the store before its webview closes, so a webview still loading in the background sees it is gone.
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
    shell::hibernate(&app, id).map_err(|e| e.to_string())?;
    if was_active {
        if let Some(next) = next {
            shell::activate(&window, &next).map_err(|e| e.to_string())?;
        }
    }
    shell::emit_state(&app);
    crate::badges::refresh_app_badge(&app);
    profiles::remove(&app, id)
        .await
        .map_err(|e| format!("account removed, but its browsing data was not deleted: {e}"))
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

#[tauri::command]
pub async fn focus_menu(window: Window) -> Result<(), String> {
    menu::popup_focus_menu(&window).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_quiet_hours(app: AppHandle, quiet: QuietHours) -> Result<(), String> {
    focus::set_quiet_hours(&app, quiet)
}

#[tauri::command]
pub async fn answer_mail_links(
    app: AppHandle,
    id: Uuid,
    answer: Option<bool>,
) -> Result<(), String> {
    mailto::answer(&app, id, answer)
}

#[tauri::command]
pub async fn quit(app: AppHandle) {
    background::quit(&app);
}
