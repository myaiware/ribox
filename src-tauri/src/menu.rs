use serde::Serialize;
use tauri::{
    menu::{
        CheckMenuItemBuilder, IsMenuItem, MenuBuilder, MenuEvent, MenuItemBuilder, MenuItemKind,
        PredefinedMenuItem,
    },
    AppHandle, Emitter, Manager, Window, Wry,
};
use uuid::Uuid;

use crate::{
    accounts::{Account, AccountPatch},
    background, cache,
    focus::{self, Status},
    mailto,
    shell::{self, SIDEBAR},
    Ribox, MAIN_WINDOW,
};

#[derive(Clone, Serialize)]
struct Dialog {
    kind: &'static str,
    id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
}

fn open_dialog(app: &AppHandle, kind: &'static str, id: Option<Uuid>) {
    let dialog = Dialog {
        kind,
        id,
        host: None,
    };
    let _ = app.emit_to(SIDEBAR, "dialog", dialog);
}

pub fn ask_mail_links(app: &AppHandle, id: Uuid, host: String) {
    let dialog = Dialog {
        kind: "mail",
        id: Some(id),
        host: Some(host),
    };
    let _ = app.emit_to(SIDEBAR, "dialog", dialog);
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
    let allow = CheckMenuItemBuilder::with_id(format!("allow:{id}"), "Allow During Focus")
        .checked(account.focus_allowed)
        .build(app)?;
    let awake =
        CheckMenuItemBuilder::with_id(format!("awake:{id}"), "Keep Awake for Notifications")
            .checked(account.keep_awake)
            .build(app)?;
    let mail = mailto::opens_links(account)
        .map(|on| {
            CheckMenuItemBuilder::with_id(format!("mail:{id}"), "Use for Email Links")
                .checked(on)
                .build(app)
        })
        .transpose()?;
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
        .item(&allow)
        .item(&awake);
    let menu = match &mail {
        Some(mail) => menu.item(mail),
        None => menu,
    };
    let menu = menu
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

// With a status the items describe Focus now; without one they suit a menu built once.
fn focus_items(app: &AppHandle, status: Option<&Status>) -> tauri::Result<Vec<MenuItemKind<Wry>>> {
    let mut items = Vec::new();
    if let Some(status) = status {
        let line = MenuItemBuilder::with_id("focus-status", &status.label)
            .enabled(false)
            .build(app)?;
        items.push(MenuItemKind::MenuItem(line));
        items.push(MenuItemKind::Predefined(PredefinedMenuItem::separator(
            app,
        )?));
    }
    for (id, text) in [
        ("focus:30", "Focus for 30 Minutes"),
        ("focus:60", "Focus for 1 Hour"),
        ("focus:120", "Focus for 2 Hours"),
        ("focus:on", "Focus Until Turned Off"),
    ] {
        items.push(MenuItemKind::MenuItem(
            MenuItemBuilder::with_id(id, text).build(app)?,
        ));
    }
    let end = MenuItemBuilder::with_id("focus:off", "End Focus")
        .enabled(status.is_none_or(|status| status.on))
        .build(app)?;
    items.push(MenuItemKind::MenuItem(end));
    items.push(MenuItemKind::Predefined(PredefinedMenuItem::separator(
        app,
    )?));
    items.push(MenuItemKind::MenuItem(
        MenuItemBuilder::with_id("quiet-hours", "Quiet Hours…").build(app)?,
    ));
    Ok(items)
}

fn refs(items: &[MenuItemKind<Wry>]) -> Vec<&dyn IsMenuItem<Wry>> {
    items
        .iter()
        .map(|item| item as &dyn IsMenuItem<Wry>)
        .collect()
}

// For the tray and the macOS app menu, which Linux builds do not have.
#[cfg(not(target_os = "linux"))]
pub fn focus_submenu(
    app: &AppHandle,
    status: Option<&Status>,
) -> tauri::Result<tauri::menu::Submenu<Wry>> {
    let items = focus_items(app, status)?;
    tauri::menu::SubmenuBuilder::new(app, "Focus")
        .items(&refs(&items))
        .build()
}

pub fn popup_focus_menu(window: &Window) -> tauri::Result<()> {
    let app = window.app_handle();
    let items = focus_items(app, Some(&focus::status(app)))?;
    window.popup_menu(&MenuBuilder::new(app).items(&refs(&items)).build()?)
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
        "quiet-hours" => {
            background::show(app);
            return open_dialog(app, "quiet", None);
        }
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
    if action == "focus" {
        match arg {
            "off" => focus::end(app),
            "on" => focus::start(app, None),
            minutes => {
                if let Ok(minutes) = minutes.parse::<u64>() {
                    focus::start(app, Some(minutes));
                }
            }
        }
        return;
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
            shell::reconcile_sounds(app);
            shell::emit_state(app);
        }
        "allow" => {
            let ribox = app.state::<Ribox>();
            let mut store = ribox.store.lock().unwrap();
            let allowed = store.get(account_id).is_some_and(|a| a.focus_allowed);
            let patch = AccountPatch {
                focus_allowed: Some(!allowed),
                ..Default::default()
            };
            let _ = store.update(account_id, patch);
            drop(store);
            shell::reconcile_sounds(app);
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
        "mail" => {
            if let Err(e) = mailto::toggle(app, account_id) {
                eprintln!("could not change Use for Email Links: {e}");
            }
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
    menu.insert(&focus_submenu(app, None)?, 5)?;
    Ok(menu)
}
