use serde::Serialize;
use tauri::{
    menu::{CheckMenuItemBuilder, MenuBuilder, MenuEvent, MenuItemBuilder},
    AppHandle, Emitter, Manager, Window,
};
use uuid::Uuid;

use crate::{
    accounts::{Account, AccountPatch},
    background, cache,
    shell::{self, SIDEBAR},
    Ribox, MAIN_WINDOW,
};

#[derive(Clone, Serialize)]
struct Dialog {
    kind: &'static str,
    id: Option<Uuid>,
}

fn open_dialog(app: &AppHandle, kind: &'static str, id: Option<Uuid>) {
    let _ = app.emit_to(SIDEBAR, "dialog", Dialog { kind, id });
}

pub fn popup_account_menu(window: &Window, account: &Account) -> tauri::Result<()> {
    let app = window.app_handle();
    let id = account.id;
    let (alive, active) = {
        let ribox = app.state::<Ribox>();
        let shell = ribox.shell.lock().unwrap();
        (shell.is_alive(id), shell.active() == Some(id))
    };
    let mute = CheckMenuItemBuilder::with_id(format!("mute:{id}"), "Mute Notifications")
        .checked(account.muted)
        .build(app)?;
    let sound = CheckMenuItemBuilder::with_id(format!("sound:{id}"), "Mute Sound")
        .checked(account.sound_muted)
        .build(app)?;
    let awake =
        CheckMenuItemBuilder::with_id(format!("awake:{id}"), "Keep Awake for Notifications")
            .checked(account.keep_awake)
            .build(app)?;
    let reload = MenuItemBuilder::with_id(format!("reload:{id}"), "Reload")
        .enabled(alive)
        .build(app)?;
    let hibernate = MenuItemBuilder::with_id(format!("hibernate:{id}"), "Hibernate")
        .enabled(alive && !active)
        .build(app)?;
    let clear_cache = MenuItemBuilder::with_id(format!("clear-cache:{id}"), "Clear Cache")
        .enabled(alive)
        .build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&reload)
        .item(&clear_cache)
        .item(&hibernate)
        .separator()
        .item(&mute)
        .item(&sound)
        .item(&awake)
        .separator()
        .text(format!("rename:{id}"), "Rename…")
        .text(format!("color:{id}"), "Change Colour…")
        .separator()
        .text(format!("remove:{id}"), "Remove…");
    // Closing the window no longer quits, and only macOS has an app menu.
    #[cfg(not(target_os = "macos"))]
    let menu = menu.separator().text("quit", "Quit Ribox");
    window.popup_menu(&menu.build()?)
}

fn nth_account(app: &AppHandle, index: usize) -> Option<Account> {
    let ribox = app.state::<Ribox>();
    let store = ribox.store.lock().unwrap();
    let accounts = store.accounts();
    let account = if index == 8 {
        accounts.last()
    } else {
        accounts.get(index)
    };
    account.cloned()
}

fn neighbour(app: &AppHandle, step: isize) -> Option<Account> {
    let ribox = app.state::<Ribox>();
    let active = ribox.shell.lock().unwrap().active();
    let store = ribox.store.lock().unwrap();
    let accounts = store.accounts();
    if accounts.is_empty() {
        return None;
    }
    let current = active
        .and_then(|id| accounts.iter().position(|a| a.id == id))
        .unwrap_or(0) as isize;
    let next = (current + step).rem_euclid(accounts.len() as isize) as usize;
    accounts.get(next).cloned()
}

fn activate(app: &AppHandle, account: Option<Account>) {
    if let (Some(window), Some(account)) = (app.get_window(MAIN_WINDOW), account) {
        let _ = shell::activate(&window, &account);
    }
}

pub fn handle(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    match id {
        "add" => return open_dialog(app, "add", None),
        "show" => return background::show(app),
        "quit" => return background::quit(app),
        "switch" => return open_dialog(app, "switch", None),
        "next" => return activate(app, neighbour(app, 1)),
        "previous" => return activate(app, neighbour(app, -1)),
        "reload-active" => {
            if let Some(webview) = shell::active_webview(app) {
                let _ = webview.reload();
            }
            return;
        }
        _ => {}
    }
    let Some((action, arg)) = id.split_once(':') else {
        return;
    };
    if action == "goto" {
        let index = arg.parse::<usize>().unwrap_or(0);
        return activate(app, nth_account(app, index));
    }
    let Ok(account_id) = arg.parse::<Uuid>() else {
        return;
    };
    match action {
        "reload" => {
            if let Some(webview) = shell::webview_of(app, account_id) {
                let _ = webview.reload();
            }
        }
        "clear-cache" => {
            if let Some(webview) = shell::webview_of(app, account_id) {
                if let Err(e) = cache::clear(&webview) {
                    eprintln!("could not clear the cache: {e}");
                }
            }
        }
        "hibernate" => {
            let _ = shell::hibernate(app, account_id);
        }
        "mute" => {
            let ribox = app.state::<Ribox>();
            let mut store = ribox.store.lock().unwrap();
            let muted = store.get(account_id).is_some_and(|a| a.muted);
            let patch = AccountPatch {
                muted: Some(!muted),
                ..Default::default()
            };
            let _ = store.update(account_id, patch);
            drop(store);
            shell::emit_state(app);
            crate::badges::refresh_app_badge(app);
        }
        "sound" => {
            let ribox = app.state::<Ribox>();
            let mut store = ribox.store.lock().unwrap();
            let sound_muted = store.get(account_id).is_some_and(|a| a.sound_muted);
            let patch = AccountPatch {
                sound_muted: Some(!sound_muted),
                ..Default::default()
            };
            let _ = store.update(account_id, patch);
            drop(store);
            shell::apply_sound(app, account_id);
            shell::emit_state(app);
        }
        "awake" => {
            let ribox = app.state::<Ribox>();
            let mut store = ribox.store.lock().unwrap();
            let awake = !store.get(account_id).is_some_and(|a| a.keep_awake);
            let patch = AccountPatch {
                keep_awake: Some(awake),
                ..Default::default()
            };
            let account = store.update(account_id, patch);
            drop(store);
            if let (true, Ok(account), Some(window)) = (awake, account, app.get_window(MAIN_WINDOW))
            {
                let _ = shell::wake(&window, &account);
            }
            shell::emit_state(app);
        }
        "rename" => open_dialog(app, "rename", Some(account_id)),
        "color" => open_dialog(app, "color", Some(account_id)),
        "remove" => open_dialog(app, "remove", Some(account_id)),
        _ => {}
    }
}

#[cfg(target_os = "macos")]
pub fn app_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, SubmenuBuilder};

    let menu = Menu::default(app)?;
    let mut accounts = SubmenuBuilder::new(app, "Accounts")
        .item(
            &MenuItemBuilder::with_id("add", "Add Account…")
                .accelerator("CmdOrCtrl+N")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("reload-active", "Reload")
                .accelerator("CmdOrCtrl+R")
                .build(app)?,
        )
        .separator()
        // Browsers reserve Cmd+T, so web apps leave it free, unlike Cmd+K.
        .item(
            &MenuItemBuilder::with_id("switch", "Switch Account…")
                .accelerator("CmdOrCtrl+T")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("next", "Next Account")
                .accelerator("Ctrl+Tab")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("previous", "Previous Account")
                .accelerator("Ctrl+Shift+Tab")
                .build(app)?,
        )
        .separator();
    for index in 0..9 {
        let text = if index == 8 {
            "Last Account".to_string()
        } else {
            format!("Account {}", index + 1)
        };
        accounts = accounts.item(
            &MenuItemBuilder::with_id(format!("goto:{index}"), text)
                .accelerator(format!("CmdOrCtrl+{}", index + 1))
                .build(app)?,
        );
    }
    menu.insert(&accounts.build()?, 4)?;
    Ok(menu)
}
