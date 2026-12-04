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
  internals.invoke('switch_account', { account: { id: '00000000-0000-4000-8000-000000000000', url: 'https://example.com/' } })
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

fn accounts(app: &AppHandle) -> Vec<(String, Webview)> {
    let mut webviews: Vec<_> = app
        .webviews()
        .into_iter()
        .filter(|(label, _)| label.starts_with("acc-"))
        .collect();
    webviews.sort_by(|a, b| a.0.cmp(&b.0));
    webviews
}

fn report(app: &AppHandle, phase: &str) {
    for (label, webview) in accounts(app) {
        println!("PROBE[{phase}] {label} page {}", eval(&webview, PAGE_JS));
        println!("PROBE[{phase}] {label} native {}", cookie_summary(&webview));
    }
}

fn click(app: &AppHandle, index: usize) {
    if let Some(sidebar) = app.get_webview("sidebar") {
        let _ = sidebar.eval(format!(
            "document.querySelectorAll('[data-account]')[{index}].click()"
        ));
    }
}

fn first_opened(app: &AppHandle) -> Option<(String, Webview)> {
    let label = eval(
        &app.get_webview("sidebar")?,
        "document.querySelectorAll('[data-account]')[0].dataset.account",
    );
    let label = format!("acc-{}", label.trim_matches('"').replace('-', ""));
    app.get_webview(&label).map(|webview| (label, webview))
}

fn isolation(app: &AppHandle) {
    thread::sleep(Duration::from_secs(2));
    click(app, 0);
    thread::sleep(Duration::from_secs(8));
    click(app, 1);
    thread::sleep(Duration::from_secs(8));
    report(app, "loaded");
    for (label, webview) in accounts(app) {
        println!(
            "PROBE[capabilities] {label} {}",
            eval(&webview, CAPABILITIES_JS)
        );
    }

    let Some((label, a)) = first_opened(app) else {
        println!("PROBE[write] first account webview not found");
        return;
    };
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

pub fn spawn(app: AppHandle) {
    let mode = std::env::var("RIBOX_PROBE").unwrap_or_default();
    thread::spawn(move || {
        if mode == "isolation" {
            isolation(&app);
        }
        loop {
            thread::sleep(Duration::from_secs(10));
            report(&app, "watch");
        }
    });
}
