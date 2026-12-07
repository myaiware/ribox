use std::{
    collections::{HashMap, HashSet},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{
    webview::{PageLoadEvent, PermissionKind, PermissionResponse, WebviewBuilder},
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Webview, WebviewUrl, Window, Wry,
};
use url::Url;
use uuid::Uuid;

use crate::{
    accounts::Account,
    badges::{self, Badge, Unread},
    focus::{self, QuietHours, Status},
    links, mailto, notify, sound, user_agent, Ribox, MAIN_WINDOW,
};

pub const SIDEBAR: &str = "sidebar";
pub const SIDEBAR_WIDTH: f64 = 64.0;
const ACCOUNT_PREFIX: &str = "acc-";
const MAX_ALIVE: usize = 5;
const MAX_ICON_URL_LEN: usize = 16 * 1024;
const LAUNCH_WAKE_PAUSE: Duration = Duration::from_secs(2);

const FAVICON_JS: &str = r#"(() => {
  const size = l => Math.max(0, ...String(l.getAttribute('sizes') || '').split(/\s+/).map(s => parseInt(s, 10) || 0));
  const icons = [...document.querySelectorAll('link[rel~="icon"], link[rel="apple-touch-icon"]')].filter(l => l.href);
  const score = l => { const s = size(l); return s === 0 ? 1000 : Math.abs(s - 64); };
  icons.sort((a, b) => score(a) - score(b));
  return icons.length ? icons[0].href : new URL('/favicon.ico', location.origin).href;
})()"#;

#[derive(Default)]
pub struct Shell {
    labels: HashMap<Uuid, String>,
    used: HashMap<Uuid, Instant>,
    next_label: u64,
    active: Option<Uuid>,
    overlay: bool,
    badges: HashMap<Uuid, Badge>,
    // Page sound as last set, by webview label; a new webview starts with sound on.
    sound: HashMap<String, bool>,
    in_call: HashSet<String>,
    // Webviews past their first page commit: wry holds back earlier evals and drops their callbacks.
    loaded: HashSet<String>,
}

impl Shell {
    pub fn active(&self) -> Option<Uuid> {
        self.active
    }

    pub fn is_alive(&self, id: Uuid) -> bool {
        self.labels.contains_key(&id)
    }

    pub fn unread(&self, id: Uuid) -> Unread {
        self.badges.get(&id).map(Badge::shown).unwrap_or_default()
    }

    // True when the badge shown for the account changed. A closed webview reports nothing.
    pub fn update_badge(&mut self, id: Uuid, change: impl FnOnce(&mut Badge)) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        let badge = self.badges.entry(id).or_default();
        let before = badge.shown();
        change(badge);
        badge.shown() != before
    }

    pub fn settle_badges(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for badge in self.badges.values_mut() {
            let before = badge.shown();
            badge.settle(now);
            changed |= badge.shown() != before;
        }
        changed
    }

    // True when the page's call state changed.
    pub fn set_in_call(&mut self, label: &str, on: bool) -> bool {
        if !on {
            return self.in_call.remove(label);
        }
        self.labels.values().any(|alive| alive == label) && self.in_call.insert(label.to_string())
    }

    pub fn label(&self, id: Uuid) -> Option<&str> {
        self.labels.get(&id).map(String::as_str)
    }

    pub fn loaded(&self) -> Vec<(Uuid, String)> {
        self.labels
            .iter()
            .filter(|(_, label)| self.loaded.contains(*label))
            .map(|(id, label)| (*id, label.clone()))
            .collect()
    }

    pub fn page_loaded(&mut self, label: &str) {
        if self.labels.values().any(|alive| alive == label) {
            self.loaded.insert(label.to_string());
        }
    }

    pub fn has_page(&self, id: Uuid) -> bool {
        self.label(id)
            .is_some_and(|label| self.loaded.contains(label))
    }

    fn label_for(&mut self, id: Uuid) -> String {
        if let Some(label) = self.labels.get(&id) {
            return label.clone();
        }
        // A session counter, not the account id: pages can read their webview label.
        self.next_label += 1;
        let label = format!("{ACCOUNT_PREFIX}{}", self.next_label);
        self.labels.insert(id, label.clone());
        label
    }

    fn has_room(&self, awake: &[Uuid]) -> bool {
        self.labels.keys().filter(|id| !awake.contains(id)).count() < MAX_ALIVE
    }

    // Accounts kept awake never sleep and do not count against MAX_ALIVE.
    fn touch(&mut self, id: Uuid, awake: &[Uuid]) -> Vec<String> {
        self.active = Some(id);
        self.used.insert(id, Instant::now());
        let mut evicted = Vec::new();
        loop {
            let sleepable: Vec<Uuid> = self
                .labels
                .keys()
                .filter(|other| !awake.contains(other))
                .copied()
                .collect();
            if sleepable.len() <= MAX_ALIVE {
                break;
            }
            let oldest = sleepable
                .into_iter()
                .filter(|other| *other != id)
                .min_by_key(|other| self.used.get(other).copied());
            let Some(oldest) = oldest else { break };
            evicted.extend(self.forget(oldest));
        }
        evicted
    }

    // Leaves the account alone when another caller gave it a new webview meanwhile.
    fn forget_label(&mut self, id: Uuid, label: &str) {
        if self.label(id) == Some(label) {
            self.forget(id);
        }
    }

    pub fn forget(&mut self, id: Uuid) -> Option<String> {
        self.used.remove(&id);
        self.badges.remove(&id);
        if self.active == Some(id) {
            self.active = None;
        }
        let label = self.labels.remove(&id)?;
        self.loaded.remove(&label);
        Some(label)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    id: Uuid,
    name: String,
    host: String,
    color: String,
    muted: bool,
    sound_muted: bool,
    keep_awake: bool,
    focus_allowed: bool,
    icon: Option<Url>,
    alive: bool,
    unread: Unread,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateView {
    accounts: Vec<AccountView>,
    active: Option<Uuid>,
    focus: Status,
    quiet_hours: QuietHours,
}

// The service behind a Google sign-in address, where the account lands once signed in.
pub fn service_url(url: &Url) -> Url {
    let continued = url
        .query_pairs()
        .find(|(key, _)| key == "continue")
        .and_then(|(_, value)| Url::parse(&value).ok());
    match (url.host_str(), continued) {
        (Some("accounts.google.com"), Some(next)) => next,
        _ => url.clone(),
    }
}

pub fn display_host(url: &Url) -> String {
    service_url(url).host_str().unwrap_or_default().to_string()
}

pub fn state_view(app: &AppHandle) -> StateView {
    let focus = focus::status(app);
    let ribox = app.state::<Ribox>();
    let store = ribox.store.lock().unwrap();
    let shell = ribox.shell.lock().unwrap();
    StateView {
        accounts: store
            .accounts()
            .iter()
            .map(|a| AccountView {
                id: a.id,
                name: a.name.clone(),
                host: display_host(&a.url),
                color: a.color.clone(),
                muted: a.muted,
                sound_muted: a.sound_muted,
                keep_awake: a.keep_awake,
                focus_allowed: a.focus_allowed,
                icon: a.icon.clone(),
                alive: shell.is_alive(a.id),
                unread: shell.unread(a.id),
            })
            .collect(),
        active: shell.active(),
        focus,
        quiet_hours: store.quiet_hours(),
    }
}

pub fn emit_state(app: &AppHandle) {
    let _ = app.emit_to(SIDEBAR, "state", state_view(app));
}

pub fn content_area(window: &Window) -> tauri::Result<(LogicalPosition<f64>, LogicalSize<f64>)> {
    let size = window
        .inner_size()?
        .to_logical::<f64>(window.scale_factor()?);
    Ok((
        LogicalPosition::new(SIDEBAR_WIDTH, 0.0),
        LogicalSize::new((size.width - SIDEBAR_WIDTH).max(0.0), size.height),
    ))
}

fn account_webview(
    app: &AppHandle,
    account: &Account,
    label: &str,
) -> tauri::Result<WebviewBuilder<Wry>> {
    let mut builder = WebviewBuilder::new(label, WebviewUrl::External(account.url.clone()));
    if let Some(user_agent) = user_agent::default() {
        builder = builder.user_agent(user_agent);
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let _ = app;
        builder = builder.profile_identifier(*account.id.as_bytes());
    }
    #[cfg(target_os = "linux")]
    {
        builder = builder.data_directory(crate::profiles::dir(app, account.id)?);
    }

    let id = account.id;
    let source = links::Source {
        account: id,
        popup: false,
    };
    let navigator = app.clone();
    let opener = app.clone();
    builder = builder
        .initialization_script(links::POPUP_CLOSE_JS)
        .initialization_script(badges::SCRIPT_JS)
        .initialization_script(mailto::HANDLER_JS)
        .initialization_script_for_all_frames(notify::SHIM_JS)
        .on_permission_request(|_, kind| permission(kind))
        .on_navigation(move |url| links::on_navigation(&navigator, source, url))
        .on_new_window(move |url, features| links::on_new_window(&opener, id, url, features));

    let host = display_host(&account.url);
    let titles = app.clone();
    builder = builder.on_document_title_changed(move |_, title| {
        badges::on_title(&titles, id, &host, &title);
    });
    Ok(builder.on_page_load(move |webview, payload| {
        webview
            .state::<Ribox>()
            .shell
            .lock()
            .unwrap()
            .page_loaded(webview.label());
        if payload.event() == PageLoadEvent::Finished {
            discover_icon(webview, id);
        }
    }))
}

fn permission(kind: PermissionKind) -> PermissionResponse {
    match kind {
        // Pages get the Notification shim, so a native prompt would only duplicate it.
        PermissionKind::Notifications => PermissionResponse::Deny,
        _ => PermissionResponse::Default,
    }
}

fn discover_icon(webview: Webview, id: Uuid) {
    let app = webview.app_handle().clone();
    let _ = webview.eval_with_callback(FAVICON_JS, move |result| {
        let Ok(href) = serde_json::from_str::<String>(&result) else {
            return;
        };
        let Ok(icon) = Url::parse(&href) else { return };
        let allowed = matches!(icon.scheme(), "https" | "http" | "data");
        if !allowed || href.len() > MAX_ICON_URL_LEN {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let changed = app
                .state::<Ribox>()
                .store
                .lock()
                .unwrap()
                .set_icon(id, icon);
            if changed.unwrap_or(false) {
                emit_state(&app);
            }
        });
    });
}

fn account_webviews(app: &AppHandle) -> impl Iterator<Item = (String, Webview)> {
    app.webviews()
        .into_iter()
        .filter(|(label, _)| label.starts_with(ACCOUNT_PREFIX))
}

fn kept_awake(app: &AppHandle) -> Vec<Uuid> {
    let ribox = app.state::<Ribox>();
    let store = ribox.store.lock().unwrap();
    store
        .accounts()
        .iter()
        .filter(|a| a.keep_awake)
        .map(|a| a.id)
        .collect()
}

pub fn activate(window: &Window, account: &Account) -> tauri::Result<()> {
    let app = window.app_handle();
    let ribox = app.state::<Ribox>();
    let awake = kept_awake(app);
    let (label, evicted, overlay) = {
        let mut shell = ribox.shell.lock().unwrap();
        let label = shell.label_for(account.id);
        let evicted = shell.touch(account.id, &awake);
        (label, evicted, shell.overlay)
    };

    for (other, webview) in account_webviews(app) {
        if evicted.contains(&other) {
            webview.close()?;
        } else if other != label {
            webview.hide()?;
        }
    }

    let webview = match app.get_webview(&label) {
        Some(webview) => webview,
        None => {
            let (position, size) = content_area(window)?;
            let created = account_webview(app, account, &label)
                .and_then(|builder| window.add_child(builder, position, size))
                // wake() may have created this label meanwhile.
                .or_else(|e| app.get_webview(&label).ok_or(e));
            match created {
                Ok(webview) => webview,
                Err(e) => {
                    ribox.shell.lock().unwrap().forget_label(account.id, &label);
                    return Err(e);
                }
            }
        }
    };
    if overlay {
        webview.hide()?;
    } else {
        webview.show()?;
        webview.set_focus()?;
    }
    emit_state(app);
    // During Focus the shown account keeps its sound and the one left behind may lose it.
    reconcile_sounds(app);
    if !evicted.is_empty() {
        badges::refresh_app_badge(app);
    }
    Ok(())
}

// Loads an account in the background so it can notify, without switching to it.
pub fn wake(window: &Window, account: &Account) -> tauri::Result<()> {
    let app = window.app_handle();
    let ribox = app.state::<Ribox>();
    let label = {
        let mut shell = ribox.shell.lock().unwrap();
        if shell.is_alive(account.id) {
            return Ok(());
        }
        shell.label_for(account.id)
    };
    let (position, size) = content_area(window)?;
    // Child webviews cannot start hidden, so this one starts off screen.
    let off_screen = LogicalPosition::new(-(size.width + SIDEBAR_WIDTH) * 2.0, 0.0);
    let created = account_webview(app, account, &label)
        .map(|builder| builder.focused(false))
        .and_then(|builder| window.add_child(builder, off_screen, size));
    let webview = match created {
        Ok(webview) => webview,
        // activate() created this label meanwhile.
        Err(_) if app.get_webview(&label).is_some() => return Ok(()),
        Err(e) => {
            ribox.shell.lock().unwrap().forget_label(account.id, &label);
            return Err(e);
        }
    };
    // The account may have been removed, hibernated or evicted while this webview loaded.
    let kept = {
        let store = ribox.store.lock().unwrap();
        let mut shell = ribox.shell.lock().unwrap();
        let kept = store.get(account.id).is_some() && shell.label(account.id) == Some(&label);
        if !kept {
            shell.forget_label(account.id, &label);
        }
        kept
    };
    if !kept {
        return webview.close();
    }
    reconcile_sounds(app);
    webview.hide()?;
    webview.set_position(position)?;
    // Checked after the hide, so the hide cannot undo a show from activate() meanwhile.
    let opened = {
        let shell = ribox.shell.lock().unwrap();
        shell.active() == Some(account.id) && !shell.overlay
    };
    if opened {
        webview.show()?;
        webview.set_focus()?;
    }
    emit_state(app);
    Ok(())
}

// Loads further accounts after launch, one at a time, so their badges show without a click.
pub fn wake_after_launch(window: &Window) {
    let window = window.clone();
    let spawned = thread::Builder::new()
        .name("ribox-wake".into())
        .spawn(move || {
            let app = window.app_handle();
            let ids: Vec<Uuid> = {
                let ribox = app.state::<Ribox>();
                let store = ribox.store.lock().unwrap();
                store.accounts().iter().map(|a| a.id).collect()
            };
            for id in ids {
                if app.state::<Ribox>().shell.lock().unwrap().is_alive(id) {
                    continue;
                }
                thread::sleep(LAUNCH_WAKE_PAUSE);
                let awake = kept_awake(app);
                if !app.state::<Ribox>().shell.lock().unwrap().has_room(&awake) {
                    break;
                }
                let account = app.state::<Ribox>().store.lock().unwrap().get(id).cloned();
                if let Some(account) = account {
                    if let Err(e) = wake(&window, &account) {
                        eprintln!("could not load {}: {e}", account.name);
                    }
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("accounts will load when clicked: {e}");
    }
}

pub fn hibernate(app: &AppHandle, id: Uuid) -> tauri::Result<()> {
    let label = app.state::<Ribox>().shell.lock().unwrap().forget(id);
    if let Some(webview) = label.and_then(|label| app.get_webview(&label)) {
        webview.close()?;
    }
    emit_state(app);
    badges::refresh_app_badge(app);
    Ok(())
}

pub fn active_webview(app: &AppHandle) -> Option<Webview> {
    let ribox = app.state::<Ribox>();
    let shell = ribox.shell.lock().unwrap();
    let label = shell.active().and_then(|id| shell.label(id))?.to_string();
    drop(shell);
    app.get_webview(&label)
}

pub fn webview_of(app: &AppHandle, id: Uuid) -> Option<Webview> {
    let label = app
        .state::<Ribox>()
        .shell
        .lock()
        .unwrap()
        .label(id)?
        .to_string();
    app.get_webview(&label)
}

// WebKit has nothing to reload before a first page commits, for example after a launch while offline.
pub fn reload(app: &AppHandle, id: Uuid) -> tauri::Result<()> {
    let Some(webview) = webview_of(app, id) else {
        return Ok(());
    };
    let ribox = app.state::<Ribox>();
    if ribox.shell.lock().unwrap().has_page(id) {
        return webview.reload();
    }
    let home = ribox.store.lock().unwrap().get(id).map(|a| a.url.clone());
    match home {
        Some(home) => webview.navigate(home),
        None => Ok(()),
    }
}

pub fn is_shown(window: &Window) -> bool {
    window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
}

// Every page sound change runs on the main thread, one at a time, so the last state worked out is the one set.
pub fn reconcile_sounds(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || apply_sounds(&handle));
}

fn apply_sounds(app: &AppHandle) {
    let focus = focus::is_on(app);
    // Getters answer at once on the main thread.
    let shown = app
        .get_window(MAIN_WINDOW)
        .is_some_and(|window| is_shown(&window));
    let ribox = app.state::<Ribox>();
    let changes: Vec<(String, bool)> = {
        let store = ribox.store.lock().unwrap();
        let mut shell = ribox.shell.lock().unwrap();
        let wanted: HashMap<String, bool> = shell
            .labels
            .iter()
            .map(|(id, label)| {
                let seen = shown && shell.active == Some(*id);
                let muted = store.get(*id).is_some_and(|account| {
                    account.sound_muted
                        || (focus
                            && !account.focus_allowed
                            && !seen
                            && !shell.in_call.contains(label))
                });
                (label.clone(), muted)
            })
            .collect();
        shell.sound.retain(|label, _| wanted.contains_key(label));
        shell.in_call.retain(|label| wanted.contains_key(label));
        wanted
            .into_iter()
            .filter(|(label, muted)| shell.sound.get(label).copied().unwrap_or(false) != *muted)
            .collect()
    };
    for (label, muted) in changes {
        let Some(webview) = app.get_webview(&label) else {
            continue;
        };
        if sound::set_muted(&webview, muted).is_ok() {
            ribox.shell.lock().unwrap().sound.insert(label, muted);
        }
    }
}

pub fn relayout(window: &Window) -> tauri::Result<()> {
    let app = window.app_handle();
    let overlay = app.state::<Ribox>().shell.lock().unwrap().overlay;
    let (position, size) = content_area(window)?;
    let full_width = size.width + SIDEBAR_WIDTH;
    if let Some(sidebar) = app.get_webview(SIDEBAR) {
        let width = if overlay { full_width } else { SIDEBAR_WIDTH };
        sidebar.set_size(LogicalSize::new(width, size.height))?;
    }
    for (_, webview) in account_webviews(app) {
        webview.set_position(position)?;
        webview.set_size(size)?;
    }
    Ok(())
}

pub fn set_overlay(window: &Window, open: bool) -> tauri::Result<()> {
    let app = window.app_handle();
    app.state::<Ribox>().shell.lock().unwrap().overlay = open;
    relayout(window)?;
    if let Some(webview) = active_webview(app) {
        if open {
            webview.hide()?;
        } else {
            webview.show()?;
            webview.set_focus()?;
        }
    }
    if open {
        if let Some(sidebar) = app.get_webview(SIDEBAR) {
            sidebar.set_focus()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_session_counters_not_account_ids() {
        let mut shell = Shell::default();
        let id = Uuid::new_v4();
        let label = shell.label_for(id);
        assert_eq!(label, "acc-1");
        assert!(!label.contains(&id.simple().to_string()));
        assert_eq!(shell.label_for(id), label);
    }

    #[test]
    fn evicts_least_recently_used_above_the_limit_but_never_the_active() {
        let mut shell = Shell::default();
        let ids: Vec<Uuid> = (0..=MAX_ALIVE).map(|_| Uuid::new_v4()).collect();
        for id in &ids[..MAX_ALIVE] {
            shell.label_for(*id);
            assert!(shell.touch(*id, &[]).is_empty());
        }
        let newest = ids[MAX_ALIVE];
        shell.label_for(newest);
        let evicted = shell.touch(newest, &[]);
        assert_eq!(evicted, vec!["acc-1".to_string()]);
        assert!(!shell.is_alive(ids[0]));
        assert!(shell.is_alive(newest));
        assert_eq!(shell.active(), Some(newest));
    }

    #[test]
    fn accounts_kept_awake_never_sleep_and_leave_room_for_others() {
        let mut shell = Shell::default();
        let awake: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
        for id in &awake {
            shell.label_for(*id);
        }
        let others: Vec<Uuid> = (0..=MAX_ALIVE).map(|_| Uuid::new_v4()).collect();
        let mut evicted = Vec::new();
        for id in &others {
            shell.label_for(*id);
            evicted.extend(shell.touch(*id, &awake));
        }
        assert_eq!(evicted.len(), 1);
        assert!(awake.iter().all(|id| shell.is_alive(*id)));
        assert!(!shell.is_alive(others[0]));
        assert!(others[1..].iter().all(|id| shell.is_alive(*id)));
    }

    #[test]
    fn shows_the_service_host_behind_a_google_sign_in_url() {
        let url = Url::parse("https://accounts.google.com/ServiceLogin?service=cl&continue=https://calendar.google.com/calendar/r").unwrap();
        assert_eq!(display_host(&url), "calendar.google.com");
        let plain = Url::parse("https://app.todoist.com/").unwrap();
        assert_eq!(display_host(&plain), "app.todoist.com");
    }

    #[test]
    fn badges_belong_to_live_webviews_only() {
        let mut shell = Shell::default();
        let id = Uuid::new_v4();
        assert!(!shell.update_badge(id, |badge| badge.on_page(Unread::Count(2))));
        assert_eq!(shell.unread(id), Unread::None);

        shell.label_for(id);
        assert!(shell.update_badge(id, |badge| badge.on_page(Unread::Count(2))));
        assert!(!shell.update_badge(id, |badge| badge.on_page(Unread::Count(2))));
        assert_eq!(shell.unread(id), Unread::Count(2));

        shell.forget(id);
        assert_eq!(shell.unread(id), Unread::None);
    }

    #[test]
    fn leaves_room_for_the_sleepable_limit_only() {
        let mut shell = Shell::default();
        let awake = Uuid::new_v4();
        shell.label_for(awake);
        for _ in 0..MAX_ALIVE - 1 {
            shell.label_for(Uuid::new_v4());
        }
        assert!(shell.has_room(&[awake]));
        shell.label_for(Uuid::new_v4());
        assert!(!shell.has_room(&[awake]));
        assert!(!shell.has_room(&[]));
    }

    #[test]
    fn forgets_a_label_only_while_it_is_still_the_accounts() {
        let mut shell = Shell::default();
        let id = Uuid::new_v4();
        let first = shell.label_for(id);
        shell.forget(id);
        let second = shell.label_for(id);
        shell.forget_label(id, &first);
        assert_eq!(shell.label(id), Some(second.as_str()));
        shell.forget_label(id, &second);
        assert!(!shell.is_alive(id));
    }

    #[test]
    fn a_webview_is_read_only_once_its_own_page_loaded() {
        let mut shell = Shell::default();
        let id = Uuid::new_v4();
        let first = shell.label_for(id);
        assert!(shell.loaded().is_empty());
        assert!(!shell.has_page(id));
        shell.page_loaded(&first);
        assert_eq!(shell.loaded(), vec![(id, first.clone())]);
        assert!(shell.has_page(id));

        shell.forget(id);
        shell.page_loaded(&first);
        let second = shell.label_for(id);
        assert!(shell.loaded().is_empty());
        assert!(!shell.has_page(id));
        shell.page_loaded(&second);
        assert_eq!(shell.loaded(), vec![(id, second)]);
        assert_eq!(shell.loaded.len(), 1);
    }

    #[test]
    fn forgetting_the_active_account_clears_it() {
        let mut shell = Shell::default();
        let id = Uuid::new_v4();
        shell.label_for(id);
        shell.touch(id, &[]);
        assert_eq!(shell.forget(id).as_deref(), Some("acc-1"));
        assert_eq!(shell.active(), None);
    }
}
