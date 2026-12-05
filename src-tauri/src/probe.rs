//! Dev-only runtime checks, built with `--features probe`. Logs never contain cookie values or email addresses.
//! `RIBOX_PROBE=isolation`: opens the first two accounts and checks that storage written in one is invisible to the other.
//! Any other value: logs every account webview every 10 s, for manual sign-in tests.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::mpsc,
    thread,
    time::Duration,
};

use tauri::{webview::Cookie, AppHandle, Manager, Webview};

use crate::{accounts::Account, shell, Ribox, MAIN_WINDOW};

const PAGE_JS: &str = r#"(() => { try {
  const hash = s => { let h = 5381; for (const c of s) h = (h * 33 + c.charCodeAt(0)) >>> 0; return h.toString(16); };
  const mask = s => s.replace(/[\w.+-]+@[\w-]+(\.[\w-]+)+/g, m => '<email#' + hash(m) + '>');
  const signin = location.host === 'accounts.google.com';
  return JSON.stringify({
    href: location.origin + location.pathname,
    title: mask(document.title),
    ua: navigator.userAgent,
    ls: localStorage.getItem('ribox_probe'),
    jsCookie: document.cookie.split('; ').filter(c => c.startsWith('ribox_probe_js=')).join(),
    text: signin && document.body ? mask(document.body.innerText.replace(/\s+/g, ' ').slice(0, 400)) : '',
  });
} catch (e) { return 'ERR ' + e; } })()"#;

const CAPABILITIES_JS: &str = r#"(() => { try { return JSON.stringify({
  notification: typeof Notification,
  notificationPermission: typeof Notification === 'undefined' ? null : Notification.permission,
  serviceWorker: 'serviceWorker' in navigator,
  pushManager: typeof PushManager,
  mediaDevices: typeof navigator.mediaDevices,
  getUserMedia: !!(navigator.mediaDevices && navigator.mediaDevices.getUserMedia),
  tauriInternals: typeof window.__TAURI_INTERNALS__,
  tauriGlobal: typeof window.__TAURI__,
  badgeApi: typeof navigator.setAppBadge,
}); } catch (e) { return 'ERR ' + e; } })()"#;

const INVOKE_JS: &str = r#"(() => {
  window.__ribox_probe_invoke = 'pending';
  const internals = window.__TAURI_INTERNALS__;
  if (!internals) { window.__ribox_probe_invoke = 'no __TAURI_INTERNALS__'; return 'started'; }
  internals.invoke('remove_account', { id: '00000000-0000-4000-8000-000000000000' })
    .then(r => { window.__ribox_probe_invoke = 'ALLOWED ' + JSON.stringify(r); })
    .catch(e => { window.__ribox_probe_invoke = 'REJECTED ' + e; });
  return 'started';
})()"#;

const WRITE_JS: &str = r#"(() => { try {
  localStorage.setItem('ribox_probe', 'A');
  document.cookie = 'ribox_probe_js=A; domain=.google.com; path=/; secure';
  return 'ok ' + location.origin;
} catch (e) { return 'ERR ' + e; } })()"#;

fn short_hash(value: &str) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:08x}", hasher.finish() as u32)
}

fn eval(webview: &Webview, js: &str) -> String {
    let (tx, rx) = mpsc::channel();
    if let Err(e) = webview.eval_with_callback(js, move |result| {
        let _ = tx.send(result);
    }) {
        return format!("eval error: {e}");
    }
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| "eval timeout".into())
}

fn cookie_summary(webview: &Webview) -> String {
    let cookies: Vec<Cookie<'static>> = match webview.cookies() {
        Ok(cookies) => cookies,
        Err(e) => return format!("cookies error: {e}"),
    };
    let google: Vec<_> = cookies
        .iter()
        .filter(|c| c.domain().is_some_and(|d| d.ends_with("google.com")))
        .collect();
    let mut names: Vec<_> = google.iter().map(|c| c.name().to_string()).collect();
    names.sort();
    names.dedup();
    let tracked: Vec<String> = [
        "NID",
        "SID",
        "__Secure-1PSID",
        "__Secure-3PSID",
        "SAPISID",
        "LSID",
        "__Host-GAPS",
        "ribox_probe_native",
        "ribox_probe_js",
    ]
    .iter()
    .filter_map(|name| {
        google
            .iter()
            .find(|c| c.name() == *name)
            .map(|c| format!("{name}#{}", short_hash(c.value())))
    })
    .collect();
    format!(
        "total={} google={} tracked=[{}] names=[{}]",
        cookies.len(),
        google.len(),
        tracked.join(" "),
        names.join(",")
    )
}

fn accounts_webviews(app: &AppHandle) -> Vec<(String, Webview)> {
    let mut webviews: Vec<_> = app
        .webviews()
        .into_iter()
        .filter(|(label, _)| label.starts_with("acc-"))
        .collect();
    webviews.sort_by(|a, b| a.0.cmp(&b.0));
    webviews
}

fn report(app: &AppHandle, phase: &str) {
    for (label, webview) in accounts_webviews(app) {
        println!("PROBE[{phase}] {label} page {}", eval(&webview, PAGE_JS));
        println!("PROBE[{phase}] {label} native {}", cookie_summary(&webview));
    }
}

const GOOGLE_SIGN_IN: &str =
    "https://accounts.google.com/ServiceLogin?service=mail&continue=https://mail.google.com/mail/";

fn first_two_accounts(app: &AppHandle) -> Vec<Account> {
    let ribox = app.state::<Ribox>();
    let mut store = ribox.store.lock().unwrap();
    while store.accounts().len() < 2 {
        let name = format!("Google {}", store.accounts().len() + 1);
        store
            .add(&name, GOOGLE_SIGN_IN, "#0b57d0")
            .expect("probe account");
    }
    store.accounts()[..2].to_vec()
}

fn isolation(app: &AppHandle) {
    thread::sleep(Duration::from_secs(2));
    let accounts = first_two_accounts(app);
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    shell::emit_state(app);
    for account in &accounts {
        if let Err(e) = shell::activate(&window, account) {
            println!("PROBE[open] {} failed: {e}", account.name);
        }
        thread::sleep(Duration::from_secs(8));
    }
    report(app, "loaded");
    for (label, webview) in accounts_webviews(app) {
        println!(
            "PROBE[capabilities] {label} {}",
            eval(&webview, CAPABILITIES_JS)
        );
    }

    let Some(a) = shell::webview_of(app, accounts[0].id) else {
        println!("PROBE[write] first account webview not found");
        return;
    };
    let label = a.label().to_string();
    eval(&a, INVOKE_JS);
    thread::sleep(Duration::from_secs(2));
    println!(
        "PROBE[remote-invoke] {label} {}",
        eval(&a, "window.__ribox_probe_invoke")
    );

    println!("PROBE[write] {label} js {}", eval(&a, WRITE_JS));
    let cookie = Cookie::build(("ribox_probe_native", "A"))
        .domain(".google.com")
        .path("/")
        .secure(true)
        .build();
    println!("PROBE[write] {label} native {:?}", a.set_cookie(cookie));
    thread::sleep(Duration::from_secs(2));
    report(app, "after-write");
}

const SIDEBAR_JS: &str = r#"(() => JSON.stringify({
  dialogOpen: document.getElementById('dialog').open,
  title: document.getElementById('dialog-title').textContent,
  cancelHidden: document.getElementById('cancel').hidden,
  error: document.getElementById('error').textContent,
  tiles: [...document.querySelectorAll('.tile')].map(t => t.getAttribute('aria-label') + (t.getAttribute('aria-selected') === 'true' ? ' [active]' : '')),
  width: window.innerWidth,
}))()"#;

const PICK_GMAIL_JS: &str = r#"(() => {
  const preset = [...document.querySelectorAll('.preset')].find(b => b.textContent.endsWith('Gmail'));
  if (!preset) return 'no Gmail preset';
  preset.click();
  document.getElementById('form').requestSubmit();
  return 'submitted ' + document.getElementById('name').value;
})()"#;

fn store_ids(app: &AppHandle) -> Vec<uuid::Uuid> {
    let ribox = app.state::<Ribox>();
    let store = ribox.store.lock().unwrap();
    store.accounts().iter().map(|a| a.id).collect()
}

fn print_flow(app: &AppHandle, sidebar: &Webview, step: &str) {
    println!("FLOW[{step}] sidebar {}", eval(sidebar, SIDEBAR_JS));
    println!(
        "FLOW[{step}] state {}",
        serde_json::to_string(&shell::state_view(app)).unwrap_or_default()
    );
}

fn flows(app: &AppHandle) {
    let wait = |secs| thread::sleep(Duration::from_secs(secs));
    wait(3);
    let sidebar = app.get_webview(shell::SIDEBAR).expect("sidebar");
    print_flow(app, &sidebar, "start");

    println!("FLOW[add-1] {}", eval(&sidebar, PICK_GMAIL_JS));
    wait(4);
    print_flow(app, &sidebar, "after-add-1");

    eval(&sidebar, "openDialog('add'); 'opened'");
    wait(1);
    println!("FLOW[add-2] {}", eval(&sidebar, PICK_GMAIL_JS));
    wait(4);
    print_flow(app, &sidebar, "after-add-2");

    let ids = store_ids(app);
    let (Some(first), Some(second)) = (ids.first().copied(), ids.get(1).copied()) else {
        println!("FLOW[abort] expected two accounts, got {}", ids.len());
        return;
    };
    eval(
        &sidebar,
        &format!("openDialog('rename', '{first}'); 'opened'"),
    );
    wait(1);
    eval(
        &sidebar,
        "document.getElementById('name').value = 'Work mail'; document.getElementById('form').requestSubmit(); 'ok'",
    );
    wait(1);
    print_flow(app, &sidebar, "after-rename");

    eval(&sidebar, &format!("reorder(['{second}', '{first}']); 'ok'"));
    wait(1);
    print_flow(app, &sidebar, "after-reorder");

    eval(
        &sidebar,
        &format!("openDialog('remove', '{first}'); 'opened'"),
    );
    wait(1);
    println!("FLOW[remove] {}", eval(&sidebar, SIDEBAR_JS));
    eval(
        &sidebar,
        "document.getElementById('form').requestSubmit(); 'ok'",
    );
    wait(6);
    print_flow(app, &sidebar, "after-remove");
    let home = std::env::var("HOME").unwrap_or_default();
    for (name, id) in [("removed", first), ("kept", second)] {
        let dir = std::path::Path::new(&home)
            .join("Library/WebKit/ribox/WebsiteDataStore")
            .join(id.to_string());
        println!("FLOW[profile] {name} {id} exists={}", dir.exists());
    }
}

const PRESET_JS: &str = r#"(() => { try {
  const text = document.body ? document.body.innerText.replace(/\s+/g, ' ') : '';
  const warn = text.match(/[^.!?]{0,80}(not supported|unsupported|update your browser|upgrade your browser|supported browser|switch to|use (google )?chrome|isn.t supported|doesn.t support)[^.!?]{0,80}/i);
  return JSON.stringify({
    href: location.origin + location.pathname,
    title: document.title.slice(0, 80),
    warn: warn ? warn[0].trim().slice(0, 200) : null,
    textLength: text.length,
    notification: typeof Notification,
  });
} catch (e) { return 'ERR ' + e; } })()"#;

fn preset_urls() -> Vec<(String, String)> {
    include_str!("../../ui/presets.js")
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let parts: Vec<&str> = line.split('"').collect();
            (line.starts_with("[\"") && parts.len() >= 4)
                .then(|| (parts[1].to_string(), parts[3].to_string()))
        })
        .collect()
}

fn presets(app: &AppHandle) {
    use tauri::{webview::WebviewBuilder, WebviewUrl};

    thread::sleep(Duration::from_secs(2));
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    let Ok((position, size)) = shell::content_area(&window) else {
        return;
    };
    let mut builder = WebviewBuilder::new(
        "preset-check",
        WebviewUrl::External("about:blank".parse().expect("url")),
    )
    .incognito(true);
    if let Some(user_agent) = crate::user_agent::default() {
        builder = builder.user_agent(user_agent);
    }
    let webview = match window.add_child(builder, position, size) {
        Ok(webview) => webview,
        Err(e) => return println!("PRESET webview failed: {e}"),
    };
    let urls = match std::env::var("RIBOX_PROBE_URLS") {
        Ok(list) => list
            .split_whitespace()
            .map(|url| ("custom".to_string(), url.to_string()))
            .collect(),
        Err(_) => preset_urls(),
    };
    for (name, url) in urls {
        let Ok(parsed) = url.parse() else { continue };
        if let Err(e) = webview.navigate(parsed) {
            println!("PRESET {name} | {url} | navigate error {e}");
            continue;
        }
        thread::sleep(Duration::from_secs(8));
        println!("PRESET {name} | {url} | {}", eval(&webview, PRESET_JS));
    }
    println!("PRESET done");
    let _ = webview.close();
}

const POPUP_TEST_URL: &str = "http://127.0.0.1:8765/popup-test.html";

#[cfg(target_os = "macos")]
fn allow_script_popups(webview: &Webview) {
    use objc2::{msg_send, runtime::AnyObject};
    let _ = webview.with_webview(|platform| unsafe {
        let wk = platform.inner().cast::<AnyObject>();
        let config: *mut AnyObject = msg_send![wk, configuration];
        let preferences: *mut AnyObject = msg_send![config, preferences];
        let _: () = msg_send![preferences, setJavaScriptCanOpenWindowsAutomatically: true];
    });
}

fn popup_windows(app: &AppHandle) -> Vec<String> {
    let mut windows: Vec<String> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with("popup-"))
        .map(|(label, window)| format!("{label}: {}", window.title().unwrap_or_default()))
        .collect();
    windows.sort();
    windows
}

fn popups(app: &AppHandle) {
    let wait = |secs| thread::sleep(Duration::from_secs(secs));
    wait(2);
    let account = {
        let ribox = app.state::<Ribox>();
        let mut store = ribox.store.lock().unwrap();
        store
            .add("Popup test", POPUP_TEST_URL, "#4a5568")
            .expect("test account")
    };
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    if let Err(e) = shell::activate(&window, &account) {
        return println!("POPUP open failed: {e}");
    }
    wait(3);
    let Some(page) = shell::webview_of(app, account.id) else {
        return println!("POPUP webview missing");
    };
    #[cfg(target_os = "macos")]
    allow_script_popups(&page);
    println!("POPUP[page] {}", eval(&page, "document.title"));

    eval(&page, "sized(); 'ok'");
    wait(2);
    println!(
        "POPUP[sized] open={:?} results={}",
        popup_windows(app),
        eval(&page, "JSON.stringify(results)")
    );
    wait(4);
    println!(
        "POPUP[sized] after child called window.close: {:?}",
        popup_windows(app)
    );

    eval(&page, "blankThenLink(); 'ok'");
    wait(3);
    println!(
        "POPUP[blank-then-link] windows={:?} results={}",
        popup_windows(app),
        eval(&page, "JSON.stringify(results)")
    );

    eval(&page, "document.getElementById('blank-link').click(); 'ok'");
    wait(2);
    println!("POPUP[target-blank] windows={:?}", popup_windows(app));

    eval(&page, "plainLink(); 'ok'");
    wait(2);
    println!(
        "POPUP[plain] windows={:?} results={}",
        popup_windows(app),
        eval(&page, "JSON.stringify(results)")
    );

    eval(&page, "document.getElementById('mail').click(); 'ok'");
    wait(2);
    println!(
        "POPUP[mailto] page still at {}",
        eval(&page, "location.href")
    );

    discard(app, account.id);
    println!("POPUP done");
}

#[cfg(target_os = "macos")]
fn dock_label(app: &AppHandle) -> String {
    use objc2::{class, msg_send, runtime::AnyObject};
    let (tx, rx) = mpsc::channel();
    let _ = app.run_on_main_thread(move || unsafe {
        let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let tile: *mut AnyObject = msg_send![ns_app, dockTile];
        let label: *mut AnyObject = msg_send![tile, badgeLabel];
        let text = if label.is_null() {
            "none".to_string()
        } else {
            let utf8: *const std::ffi::c_char = msg_send![label, UTF8String];
            std::ffi::CStr::from_ptr(utf8)
                .to_string_lossy()
                .into_owned()
        };
        let _ = tx.send(text);
    });
    rx.recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| "timeout".into())
}

#[cfg(not(target_os = "macos"))]
fn dock_label(_: &AppHandle) -> String {
    "not checked on this platform".into()
}

fn badges(app: &AppHandle) {
    let wait = |secs| thread::sleep(Duration::from_secs(secs));
    wait(2);
    let account = {
        let ribox = app.state::<Ribox>();
        let mut store = ribox.store.lock().unwrap();
        store
            .add(
                "Badge test",
                "http://127.0.0.1:8765/badge-test.html",
                "#7b3fb2",
            )
            .expect("test account")
    };
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    if let Err(e) = shell::activate(&window, &account) {
        return println!("BADGE open failed: {e}");
    }
    wait(3);
    let Some(page) = shell::webview_of(app, account.id) else {
        return println!("BADGE webview missing");
    };
    let unread = |app: &AppHandle| {
        let state = serde_json::to_value(shell::state_view(app)).unwrap_or_default();
        state["accounts"]
            .as_array()
            .and_then(|accounts| accounts.iter().find(|a| a["name"] == "Badge test"))
            .map(|a| a["unread"].to_string())
            .unwrap_or_default()
    };
    for title in [
        "(3) Test",
        "Inbox (12) - Test",
        "• Test",
        "(120) Test",
        "Test",
    ] {
        eval(&page, &format!("setTitle({title:?})"));
        wait(1);
        println!(
            "BADGE[{title}] unread={} dock={}",
            unread(app),
            dock_label(app)
        );
    }
    eval(&page, "setTitle('(4) Test')");
    wait(1);
    let patch = crate::accounts::AccountPatch {
        muted: Some(true),
        ..Default::default()
    };
    let _ = app
        .state::<Ribox>()
        .store
        .lock()
        .unwrap()
        .update(account.id, patch);
    crate::badges::refresh_app_badge(app);
    wait(1);
    println!(
        "BADGE[muted (4) Test] unread={} dock={}",
        unread(app),
        dock_label(app)
    );

    discard(app, account.id);
    crate::badges::refresh_app_badge(app);
    wait(1);
    println!("BADGE[removed] dock={}", dock_label(app));
    println!("BADGE done");
}

fn discard(app: &AppHandle, id: uuid::Uuid) {
    let _ = shell::hibernate(app, id);
    let _ = app.state::<Ribox>().store.lock().unwrap().remove(id);
    if let Err(e) = tauri::async_runtime::block_on(crate::profiles::remove(app, id)) {
        println!("PROBE test profile left on disk: {e}");
    }
}

fn delivered(title: &str) -> Option<(uuid::Uuid, u64, String)> {
    let delivered = crate::notify::DELIVERED.lock().unwrap();
    let found = delivered.iter().rev().find(|d| d.title == title)?;
    // Page bodies are "fired <ms>": split the delay into the page's timer and Ribox's polling.
    let fired: Option<u128> = found
        .body
        .strip_prefix("fired ")
        .and_then(|ms| ms.parse().ok());
    let timing = match fired {
        Some(fired) => format!(
            "fired={fired} delivered={} poll_delay_ms={}",
            found.at,
            found.at.saturating_sub(fired)
        ),
        None => format!("delivered={}", found.at),
    };
    Some((found.account, found.page_id, timing))
}

fn timer_delay(title: &str, scheduled: u128) -> String {
    let delivered = crate::notify::DELIVERED.lock().unwrap();
    let Some(found) = delivered.iter().rev().find(|d| d.title == title) else {
        return "not delivered".into();
    };
    let fired: u128 = found
        .body
        .strip_prefix("fired ")
        .and_then(|ms| ms.parse().ok())
        .unwrap_or_default();
    format!(
        "timer_late_ms={} poll_delay_ms={}",
        fired.saturating_sub(scheduled),
        found.at.saturating_sub(fired)
    )
}

const NOTIFY_A: &str = "http://127.0.0.1:8765/notify-a.html";
const NOTIFY_B: &str = "http://127.0.0.1:8765/notify-b.html";

fn notifications(app: &AppHandle) {
    let wait = |secs| thread::sleep(Duration::from_secs(secs));
    wait(2);
    #[cfg(target_os = "macos")]
    println!(
        "NOTIFY[delegate] registered {}",
        crate::notify::register_delegate_class(app)
    );
    let (a, b) = {
        let ribox = app.state::<Ribox>();
        let mut store = ribox.store.lock().unwrap();
        (
            store
                .add("Notify A", NOTIFY_A, "#1a73e8")
                .expect("account A"),
            store
                .add("Notify B", NOTIFY_B, "#d93025")
                .expect("account B"),
        )
    };
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    let open = |account: &Account| {
        if let Err(e) = shell::activate(&window, account) {
            println!("NOTIFY open {} failed: {e}", account.name);
        }
    };
    let active_is_a =
        |app: &AppHandle| app.state::<Ribox>().shell.lock().unwrap().active() == Some(a.id);
    let set_muted = |muted: bool| {
        let patch = crate::accounts::AccountPatch {
            muted: Some(muted),
            ..Default::default()
        };
        let _ = app
            .state::<Ribox>()
            .store
            .lock()
            .unwrap()
            .update(a.id, patch);
    };
    open(&b);
    open(&a);
    wait(3);
    let Some(page) = shell::webview_of(app, a.id) else {
        return println!("NOTIFY webview missing");
    };
    eval(&page, "permissionQuery()");
    println!(
        "NOTIFY[shim] {}",
        eval(&page, "JSON.stringify({take: typeof __riboxTakeNotifications, permission: Notification.permission, name: Notification.name, results})")
    );

    eval(&page, "now('A visible')");
    wait(3);
    println!("NOTIFY[visible] {:?}", delivered("A visible"));

    eval(&page, "frameNotify('A frame')");
    wait(3);
    println!("NOTIFY[frame] {:?}", delivered("A frame"));

    eval(&page, "viaRegistration('A registration')");
    wait(5);
    println!(
        "NOTIFY[registration] {:?} {}",
        delivered("A registration"),
        eval(&page, "JSON.stringify(results)")
    );

    eval(&page, "microphone()");
    wait(2);
    println!(
        "NOTIFY[microphone] {}",
        eval(&page, "JSON.stringify(results)")
    );

    eval(&page, "for (let i = 0; i < 10; i++) now('flood ' + i)");
    wait(4);
    let flood: Vec<String> = crate::notify::DELIVERED
        .lock()
        .unwrap()
        .iter()
        .filter(|d| d.title.starts_with("flood "))
        .map(|d| d.title.clone())
        .collect();
    println!("NOTIFY[flood of 10] delivered {flood:?}");

    let scheduled = crate::notify::now_ms() + 60_000;
    eval(&page, "later(60000, 'A background')");
    open(&b);
    wait(2);
    println!(
        "NOTIFY[background] A is {}",
        eval(
            &page,
            "document.visibilityState + ' hasFocus=' + document.hasFocus()"
        )
    );
    wait(80);
    println!(
        "NOTIFY[background] {}",
        timer_delay("A background", scheduled)
    );

    let scheduled = crate::notify::now_ms() + 60_000;
    eval(&page, "later(60000, 'A minimized')");
    let _ = window.minimize();
    wait(2);
    println!(
        "NOTIFY[minimized] window minimized={:?} A is {}",
        window.is_minimized(),
        eval(&page, "document.visibilityState")
    );
    wait(80);
    println!(
        "NOTIFY[minimized] {}",
        timer_delay("A minimized", scheduled)
    );
    let _ = window.unminimize();

    set_muted(true);
    eval(&page, "now('A muted')");
    wait(4);
    println!("NOTIFY[muted] {:?}", delivered("A muted"));
    set_muted(false);

    eval(&page, "now('A click'); frameNotify('A frame click')");
    wait(4);
    if let Some((account, page_id, _)) = delivered("A click") {
        crate::notify::clicked(app, account, page_id);
        wait(2);
        println!(
            "NOTIFY[click] active is A={} clicks={}",
            active_is_a(app),
            eval(&page, "JSON.stringify(clicks)")
        );
    }
    open(&b);
    if let Some((account, page_id, _)) = delivered("A frame click") {
        crate::notify::clicked(app, account, page_id);
        wait(2);
        println!(
            "NOTIFY[frame click] active is A={} clicks={}",
            active_is_a(app),
            eval(&page, "JSON.stringify(clicks)")
        );
    }
    open(&b);
    let _ = shell::hibernate(app, a.id);
    if let Some((account, page_id, _)) = delivered("A visible") {
        crate::notify::clicked(app, account, page_id);
        wait(2);
        let alive = app.state::<Ribox>().shell.lock().unwrap().is_alive(a.id);
        println!(
            "NOTIFY[click after hibernate] active is A={} alive={alive}",
            active_is_a(app)
        );
    }

    discard(app, a.id);
    discard(app, b.id);
    println!("NOTIFY done");
}

const SWITCH_ROWS_JS: &str = "JSON.stringify([...document.querySelectorAll('#switch-list .switch-row')].map(r => r.querySelector('.switch-name').innerText.replace(/\\n/g, ' / ') + (r.getAttribute('aria-selected') === 'true' ? ' [selected]' : '')))";

fn switcher(app: &AppHandle) {
    let wait = |secs| thread::sleep(Duration::from_secs(secs));
    wait(2);
    let add = |name: &str, url: &str| {
        app.state::<Ribox>()
            .store
            .lock()
            .unwrap()
            .add(name, url, "#4a5568")
            .expect("test account")
    };
    let alpha = add("Alpha", "http://127.0.0.1:8765/badge-test.html");
    let beta = add("Beta", NOTIFY_B);
    let gamma = add("Gamma Mail", NOTIFY_B);
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    let open = |account: &Account| {
        if let Err(e) = shell::activate(&window, account) {
            println!("SWITCH open {} failed: {e}", account.name);
        }
    };
    let active = |app: &AppHandle| {
        let ribox = app.state::<Ribox>();
        let id = ribox.shell.lock().unwrap().active();
        let store = ribox.store.lock().unwrap();
        id.and_then(|id| store.get(id).map(|a| a.name.clone()))
            .unwrap_or_default()
    };
    let alive = |app: &AppHandle, id| app.state::<Ribox>().shell.lock().unwrap().is_alive(id);
    let Some(sidebar) = app.get_webview(shell::SIDEBAR) else {
        return println!("SWITCH sidebar missing");
    };
    let width = |sidebar: &Webview| {
        sidebar
            .size()
            .map(|s| {
                s.to_logical::<f64>(window.scale_factor().unwrap_or(1.0))
                    .width
            })
            .unwrap_or_default()
    };

    open(&alpha);
    wait(3);
    if let Some(page) = shell::webview_of(app, alpha.id) {
        eval(&page, "setTitle('(3) Alpha')");
    }
    open(&beta);
    wait(2);
    eval(&sidebar, "openDialog('switch'); 'ok'");
    wait(1);
    println!(
        "SWITCH[open] rows={} sidebar_width={}",
        eval(&sidebar, SWITCH_ROWS_JS),
        width(&sidebar)
    );
    eval(
        &sidebar,
        "switcher.input.value = 'gam'; switcher.input.dispatchEvent(new Event('input')); 'ok'",
    );
    println!("SWITCH[query gam] rows={}", eval(&sidebar, SWITCH_ROWS_JS));
    eval(
        &sidebar,
        "switcher.input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown' })); 'ok'",
    );
    println!("SWITCH[arrow down] rows={}", eval(&sidebar, SWITCH_ROWS_JS));
    eval(&sidebar, "form.requestSubmit(); 'ok'");
    wait(1);
    println!(
        "SWITCH[enter on the add row] dialog={} search={}",
        eval(&sidebar, "mode && mode.kind"),
        eval(&sidebar, "fields.search.value")
    );
    eval(&sidebar, "openDialog('switch'); 'ok'");
    wait(1);
    eval(&sidebar, "switcher.input.value = 'gamma'; switcher.input.dispatchEvent(new Event('input')); form.requestSubmit(); 'ok'");
    wait(2);
    println!(
        "SWITCH[enter on Gamma] active={} dialog_open={} sidebar_width={}",
        active(app),
        eval(&sidebar, "dialog.open"),
        width(&sidebar)
    );

    let toggle = |account: &Account| {
        crate::menu::handle(
            app,
            tauri::menu::MenuEvent {
                id: tauri::menu::MenuId::new(format!("awake:{}", account.id)),
            },
        );
    };
    toggle(&gamma);
    wait(1);
    let extra: Vec<Account> = (0..6)
        .map(|i| add(&format!("Extra {i}"), NOTIFY_B))
        .collect();
    for account in &extra {
        open(account);
        wait(1);
    }
    let state = serde_json::to_value(shell::state_view(app)).unwrap_or_default();
    let kept: Vec<String> = state["accounts"]
        .as_array()
        .map(|accounts| {
            accounts
                .iter()
                .filter(|a| a["keepAwake"] == true)
                .map(|a| a["name"].to_string())
                .collect()
        })
        .unwrap_or_default();
    println!(
        "AWAKE[after 6 more visits] kept_awake={kept:?} gamma_alive={} alpha_alive={} beta_alive={} extra_alive={:?} active={}",
        alive(app, gamma.id),
        alive(app, alpha.id),
        alive(app, beta.id),
        extra.iter().map(|a| alive(app, a.id)).collect::<Vec<_>>(),
        active(app)
    );
    toggle(&alpha);
    wait(3);
    let woken = shell::webview_of(app, alpha.id);
    println!(
        "AWAKE[keep awake on a sleeping account] alpha_alive={} active={} alpha_page={} alpha_x={:?}",
        alive(app, alpha.id),
        active(app),
        woken
            .as_ref()
            .map(|w| eval(w, "document.visibilityState + ' ' + document.title"))
            .unwrap_or_default(),
        woken.and_then(|w| w.position().ok()).map(|p| p.to_logical::<f64>(window.scale_factor().unwrap_or(1.0)).x)
    );

    for account in [&alpha, &beta, &gamma].into_iter().chain(&extra) {
        discard(app, account.id);
    }
    shell::emit_state(app);
    println!("SWITCH done");
}

// Closes the window like the close button, brings it back, then quits through the menu handler.
fn background(app: &AppHandle) {
    thread::sleep(Duration::from_secs(3));
    let window = app.get_window(MAIN_WINDOW).expect("main window");
    println!("BACKGROUND[start] visible={:?}", window.is_visible());
    let _ = window.close();
    thread::sleep(Duration::from_secs(2));
    println!(
        "BACKGROUND[closed] visible={:?} minimized={:?}",
        window.is_visible(),
        window.is_minimized()
    );
    crate::background::show(app);
    thread::sleep(Duration::from_secs(2));
    println!(
        "BACKGROUND[shown] visible={:?} focused={:?}",
        window.is_visible(),
        window.is_focused()
    );
    println!("BACKGROUND[quit]");
    crate::menu::handle(
        app,
        tauri::menu::MenuEvent {
            id: tauri::menu::MenuId::new("quit"),
        },
    );
}

pub fn spawn(app: AppHandle) {
    let mode = std::env::var("RIBOX_PROBE").unwrap_or_default();
    thread::spawn(move || {
        match mode.as_str() {
            "isolation" => isolation(&app),
            "flows" => flows(&app),
            "presets" => presets(&app),
            "popups" => popups(&app),
            "badges" => badges(&app),
            "notifications" => notifications(&app),
            "switcher" => switcher(&app),
            "background" => background(&app),
            #[cfg(target_os = "macos")]
            "native" => {
                thread::sleep(Duration::from_secs(3));
                println!("NATIVE {}", crate::notify::probe_status());
            }
            _ => {}
        }
        loop {
            thread::sleep(Duration::from_secs(10));
            report(&app, "watch");
        }
    });
}
