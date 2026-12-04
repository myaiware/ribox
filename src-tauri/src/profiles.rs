use std::time::Duration;

use tauri::{AppHandle, Manager};
use uuid::Uuid;

use crate::Ribox;

// A webview created moments ago can hold its profile for several seconds after closing.
const REMOVAL_TRIES: u32 = 20;
const REMOVAL_PAUSE: Duration = Duration::from_millis(500);

#[cfg(target_os = "linux")]
pub fn dir(app: &AppHandle, id: Uuid) -> tauri::Result<std::path::PathBuf> {
    Ok(app
        .path()
        .app_data_dir()?
        .join("profiles")
        .join(id.to_string()))
}

pub async fn remove(app: &AppHandle, id: Uuid) -> Result<(), String> {
    let mut last_error = String::new();
    for _ in 0..REMOVAL_TRIES {
        match remove_once(app, id).await {
            Ok(()) => return Ok(()),
            Err(e) => last_error = e,
        }
        sleep(REMOVAL_PAUSE).await;
    }
    Err(last_error)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn remove_once(app: &AppHandle, id: Uuid) -> Result<(), String> {
    app.remove_profile(*id.as_bytes())
        .await
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
async fn remove_once(app: &AppHandle, id: Uuid) -> Result<(), String> {
    match std::fs::remove_dir_all(dir(app, id).map_err(|e| e.to_string())?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn ids(app: &AppHandle) -> Vec<Uuid> {
    match app.fetch_profile_identifiers().await {
        Ok(ids) => ids.into_iter().map(Uuid::from_bytes).collect(),
        Err(e) => {
            eprintln!("could not list profiles: {e}");
            Vec::new()
        }
    }
}

#[cfg(target_os = "linux")]
async fn ids(app: &AppHandle) -> Vec<Uuid> {
    let Ok(root) = app.path().app_data_dir() else {
        return Vec::new();
    };
    std::fs::read_dir(root.join("profiles"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

// Profiles of removed accounts whose deletion failed, for example right after the webview closed.
pub async fn remove_orphans(app: AppHandle) {
    if !app.state::<Ribox>().store.lock().unwrap().read_from_disk() {
        return;
    }
    for id in ids(&app).await {
        // Checked after listing: an account added meanwhile is already in the store.
        let orphan = app.state::<Ribox>().store.lock().unwrap().get(id).is_none();
        if orphan {
            if let Err(e) = remove(&app, id).await {
                eprintln!("leftover profile {id} not deleted: {e}");
            }
        }
    }
}

async fn sleep(duration: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(duration)).await;
}
