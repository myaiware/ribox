use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;
use tauri::{AppHandle, Manager, Webview};
use uuid::Uuid;

use crate::{
    accounts::Account,
    badges::{self, Unread},
    focus, mailto, shell, Ribox, MAIN_WINDOW,
};

pub const SHIM_JS: &str = include_str!("notify.js");
const TAKE_JS: &str = "({ n: window.__riboxTakeNotifications ? window.__riboxTakeNotifications() : [], b: window.__riboxBadge ? window.__riboxBadge() : null, c: window.__riboxInCall ? window.__riboxInCall() : false, m: window.__riboxMailHandler ? window.__riboxMailHandler() : null })";
const POLL_EVERY: Duration = Duration::from_secs(2);
const EVAL_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PER_POLL: usize = 3;
const MAX_TITLE: usize = 200;
const MAX_BODY: usize = 500;

// Webview labels with an eval still in flight, so a stalled page never piles up evals.
type Pending = Arc<Mutex<HashMap<String, Instant>>>;

#[derive(Debug, Deserialize)]
struct PageNotification {
    id: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    silent: bool,
}

#[derive(Debug, Default, Deserialize)]
struct Poll {
    #[serde(default)]
    n: Vec<PageNotification>,
    #[serde(default)]
    b: serde_json::Value,
    #[serde(default)]
    c: serde_json::Value,
    #[serde(default)]
    m: serde_json::Value,
}

// What one poll found on a page.
#[derive(Debug, Default)]
struct Page {
    notifications: Vec<PageNotification>,
    badge: Unread,
    in_call: bool,
    mail_handler: Option<String>,
}

#[derive(Debug)]
pub struct Note {
    pub account: Uuid,
    pub page_id: u64,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub silent: bool,
}

impl Note {
    fn new(account: &Account, page: PageNotification) -> Self {
        let title = clean(&page.title, MAX_TITLE);
        let (title, subtitle) = if title.is_empty() || title == account.name {
            (account.name.clone(), String::new())
        } else {
            (title, account.name.clone())
        };
        Self {
            account: account.id,
            page_id: page.id,
            title,
            subtitle,
            body: clean(&page.body, MAX_BODY),
            silent: page.silent || account.sound_muted,
        }
    }

    pub fn identifier(&self) -> String {
        format!("{}/{}", self.account, self.page_id)
    }

    #[cfg(target_os = "linux")]
    pub fn headline(&self) -> String {
        if self.subtitle.is_empty() {
            self.title.clone()
        } else {
            format!("{}: {}", self.subtitle, self.title)
        }
    }
}

fn clean(text: &str, max: usize) -> String {
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(max)
        .collect();
    text.trim().to_string()
}

fn parse_identifier(identifier: &str) -> Option<(Uuid, u64)> {
    let (account, page_id) = identifier.split_once('/')?;
    Some((account.parse().ok()?, page_id.parse().ok()?))
}

fn parse_poll(json: &str) -> Page {
    let Poll {
        n: mut notifications,
        b,
        c,
        m,
    } = serde_json::from_str(json).unwrap_or_default();
    let skip = notifications.len().saturating_sub(MAX_PER_POLL);
    notifications.drain(..skip);
    let badge = match b {
        serde_json::Value::Number(n) => match n.as_f64() {
            Some(n) if n >= 1.0 => Unread::Count(n.min(f64::from(u32::MAX)) as u32),
            _ => Unread::None,
        },
        serde_json::Value::String(s) if s == "dot" => Unread::Dot,
        _ => Unread::None,
    };
    let mail_handler = match m {
        serde_json::Value::String(handler) => Some(handler),
        _ => None,
    };
    Page {
        notifications,
        badge,
        in_call: c == serde_json::Value::Bool(true),
        mail_handler,
    }
}

pub fn init(app: &AppHandle) {
    platform::init(app);
    let pending = Pending::default();
    let app = app.clone();
    let _ = thread::Builder::new()
        .name("ribox-notifications".into())
        .spawn(move || loop {
            thread::sleep(POLL_EVERY);
            poll(&app, &pending);
        });
}

fn poll(app: &AppHandle, pending: &Pending) {
    focus::tick(app);
    badges::settle(app);
    let loaded = app.state::<Ribox>().shell.lock().unwrap().loaded();
    pending
        .lock()
        .unwrap()
        .retain(|label, _| loaded.iter().any(|(_, loaded)| loaded == label));
    for (id, label) in loaded {
        {
            let mut pending = pending.lock().unwrap();
            if pending
                .get(&label)
                .is_some_and(|since| since.elapsed() < EVAL_TIMEOUT)
            {
                continue;
            }
            pending.insert(label.clone(), Instant::now());
        }
        let Some(webview) = app.get_webview(&label) else {
            continue;
        };
        take(&webview, id, label, pending.clone());
    }
}

fn take(webview: &Webview, id: Uuid, label: String, pending: Pending) {
    let app = webview.app_handle().clone();
    let _ = webview.eval_with_callback(TAKE_JS, move |json| {
        pending.lock().unwrap().remove(&label);
        // Empty when the eval failed, for example mid navigation: keep the last badge.
        if json.is_empty() {
            return;
        }
        let page = parse_poll(&json);
        badges::on_page(&app, id, page.badge);
        let call_changed = app
            .state::<Ribox>()
            .shell
            .lock()
            .unwrap()
            .set_in_call(&label, page.in_call);
        if call_changed {
            shell::reconcile_sounds(&app);
        }
        if let Some(handler) = page.mail_handler {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { mailto::registered(&app, id, &handler) });
        }
        if page.notifications.is_empty() {
            return;
        }
        let app = app.clone();
        let items = page.notifications;
        tauri::async_runtime::spawn(async move { deliver(&app, id, items) });
    });
}

fn deliver(app: &AppHandle, id: Uuid, items: Vec<PageNotification>) {
    let Some(account) = app.state::<Ribox>().store.lock().unwrap().get(id).cloned() else {
        return;
    };
    if account.muted || (!account.focus_allowed && focus::is_on(app)) {
        return;
    }
    for item in items {
        let note = Note::new(&account, item);
        if platform::available() {
            platform::show(app, &note);
        } else {
            println!(
                "NOTIFY {} at={} title={:?} subtitle={:?} body={:?}",
                note.identifier(),
                now_ms(),
                note.title,
                note.subtitle,
                note.body
            );
        }
    }
}

pub(crate) fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

pub fn clicked(app: &AppHandle, id: Uuid, page_id: u64) {
    let Some(window) = app.get_window(MAIN_WINDOW) else {
        return;
    };
    let Some(account) = app.state::<Ribox>().store.lock().unwrap().get(id).cloned() else {
        return;
    };
    let was_alive = app.state::<Ribox>().shell.lock().unwrap().is_alive(id);
    crate::background::show(app);
    if shell::activate(&window, &account).is_err() || !was_alive {
        return;
    }
    if let Some(webview) = shell::webview_of(app, id) {
        let _ = webview.eval(format!(
            "window.__riboxClickNotification && window.__riboxClickNotification({page_id})"
        ));
    }
}

fn on_click(app: &AppHandle, identifier: &str) {
    let Some((id, page_id)) = parse_identifier(identifier) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move { clicked(&app, id, page_id) });
}

#[cfg(target_os = "macos")]
mod platform {
    use std::sync::atomic::{AtomicBool, Ordering};

    use block2::RcBlock;
    use objc2::{
        define_class, msg_send,
        rc::Retained,
        runtime::{Bool, ProtocolObject},
        AllocAnyThread, DefinedClass,
    };
    use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
        UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
        UNNotificationRequest, UNNotificationResponse, UNNotificationSound,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use tauri::AppHandle;

    use super::Note;

    static AVAILABLE: AtomicBool = AtomicBool::new(false);

    pub struct Ivars {
        app: AppHandle,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "RiboxNotificationDelegate"]
        #[ivars = Ivars]
        pub struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion_handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                completion_handler.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                completion_handler: &block2::DynBlock<dyn Fn()>,
            ) {
                let default = unsafe { UNNotificationDefaultActionIdentifier };
                if response.actionIdentifier().to_string() == default.to_string() {
                    let identifier = response.notification().request().identifier();
                    super::on_click(&self.ivars().app, &identifier.to_string());
                }
                completion_handler.call(());
            }
        }
    );

    impl Delegate {
        pub fn new(app: AppHandle) -> Retained<Self> {
            let this = Self::alloc().set_ivars(Ivars { app });
            unsafe { msg_send![super(this), init] }
        }
    }

    // UNUserNotificationCenter raises an exception outside an app bundle, and `cargo run` has none.
    fn bundled() -> bool {
        let bundle = NSBundle::mainBundle();
        bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
    }

    pub fn init(app: &AppHandle) {
        if !bundled() {
            return;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate = Delegate::new(app.clone());
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The center holds its delegate weakly.
        std::mem::forget(delegate);
        let done = RcBlock::new(|granted: Bool, error: *mut NSError| {
            if !granted.as_bool() {
                let reason = unsafe { error.as_ref() }
                    .map(|error| {
                        let (domain, code) = (error.domain(), error.code());
                        format!("{} ({domain} {code})", error.localizedDescription())
                    })
                    .unwrap_or_else(|| "turned off in System Settings".into());
                eprintln!("notifications are off for Ribox: {reason}");
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert
                | UNAuthorizationOptions::Sound
                | UNAuthorizationOptions::Badge,
            &done,
        );
        AVAILABLE.store(true, Ordering::Relaxed);
    }

    pub fn available() -> bool {
        AVAILABLE.load(Ordering::Relaxed)
    }

    fn request(note: &Note) -> Retained<UNNotificationRequest> {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&note.title));
        if !note.subtitle.is_empty() {
            content.setSubtitle(&NSString::from_str(&note.subtitle));
        }
        content.setBody(&NSString::from_str(&note.body));
        // Notification Center groups by thread, so each account gets its own stack.
        content.setThreadIdentifier(&NSString::from_str(&note.account.to_string()));
        if !note.silent {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&note.identifier()),
            &content,
            None,
        )
    }

    pub fn show(_app: &AppHandle, note: &Note) {
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request(note), None);
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tauri::AppHandle;

    use super::Note;

    // Each shown notification parks a thread until it is clicked or closed.
    const MAX_WAITING: usize = 16;
    static WAITING: AtomicUsize = AtomicUsize::new(0);

    pub fn init(_: &AppHandle) {}

    pub fn available() -> bool {
        true
    }

    pub fn show(app: &AppHandle, note: &Note) {
        let mut notification = notify_rust::Notification::new();
        notification.body(&note.body);
        #[cfg(target_os = "windows")]
        {
            notification.summary(&note.title).subtitle(&note.subtitle);
            // Toasts are silent unless a sound is named.
            if !note.silent {
                notification.sound_name("Default");
            }
            if installed() {
                notification.app_id(&app.config().identifier);
            }
        }
        #[cfg(target_os = "linux")]
        {
            notification
                .summary(&note.headline())
                .appname("Ribox")
                .action("default", "");
            if note.silent {
                notification.hint(notify_rust::Hint::SuppressSound(true));
            }
        }

        if WAITING.fetch_add(1, Ordering::SeqCst) >= MAX_WAITING {
            WAITING.fetch_sub(1, Ordering::SeqCst);
            let _ = notification.show();
            return;
        }
        let app = app.clone();
        let identifier = note.identifier();
        let spawned = std::thread::Builder::new()
            .name("ribox-notification".into())
            .spawn(move || {
                if let Ok(handle) = notification.show() {
                    wait(handle, &app, &identifier);
                }
                WAITING.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            WAITING.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[cfg(target_os = "windows")]
    fn wait(handle: notify_rust::NotificationHandle, app: &AppHandle, identifier: &str) {
        let _ = handle.wait_for_response(|response: &notify_rust::NotificationResponse| {
            if matches!(response, notify_rust::NotificationResponse::Default) {
                super::on_click(app, identifier);
            }
        });
    }

    #[cfg(target_os = "linux")]
    fn wait(handle: notify_rust::NotificationHandle, app: &AppHandle, identifier: &str) {
        handle.wait_for_action(|action| {
            if action == "default" {
                super::on_click(app, identifier);
            }
        });
    }

    // Toasts need an AppUserModelID registered by the installer, so a cargo build keeps the default one.
    #[cfg(target_os = "windows")]
    fn installed() -> bool {
        let Ok(exe) = tauri::utils::platform::current_exe() else {
            return false;
        };
        let dir = exe.parent().map(|dir| dir.to_string_lossy().to_lowercase());
        !dir.is_some_and(|dir| {
            dir.ends_with("\\target\\debug") || dir.ends_with("\\target\\release")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(name: &str) -> Account {
        serde_json::from_value(serde_json::json!({
            "id": "7c6ab866-abfc-4e65-b5bc-c01a3ca587d3",
            "name": name,
            "url": "https://mail.google.com/",
            "color": "#137333",
        }))
        .unwrap()
    }

    #[test]
    fn keeps_the_newest_items_of_a_flood() {
        let json = r#"{"n":[{"id":1,"title":"a"},{"id":2,"title":"b"},{"id":3},{"id":4,"title":"d","silent":true}],"b":null}"#;
        let page = parse_poll(json);
        let ids: Vec<u64> = page.notifications.iter().map(|n| n.id).collect();
        assert_eq!(ids, [2, 3, 4]);
        assert_eq!(page.badge, Unread::None);
        assert!(!page.in_call);
        assert!(parse_poll("null").notifications.is_empty());
        assert!(parse_poll("not json").notifications.is_empty());
    }

    #[test]
    fn reads_the_badge_a_page_reports() {
        let badge = |json: &str| parse_poll(json).badge;
        assert_eq!(badge(r#"{"n":[],"b":7}"#), Unread::Count(7));
        assert_eq!(badge(r#"{"n":[],"b":0}"#), Unread::None);
        assert_eq!(badge(r#"{"n":[],"b":"dot"}"#), Unread::Dot);
        assert_eq!(badge(r#"{"n":[],"b":-2}"#), Unread::None);
        assert_eq!(badge(r#"{"n":[],"b":"7"}"#), Unread::None);
        assert_eq!(badge(r#"{"n":[]}"#), Unread::None);
        assert_eq!(badge(r#"{"b":5.0}"#), Unread::Count(5));
        assert_eq!(badge(r#"{"b":0.5}"#), Unread::None);
        assert_eq!(badge(r#"{"b":1e12}"#), Unread::Count(u32::MAX));
    }

    #[test]
    fn reads_a_call_only_from_a_true_flag() {
        let call = |json: &str| parse_poll(json).in_call;
        assert!(call(r#"{"n":[],"b":null,"c":true}"#));
        assert!(!call(r#"{"n":[],"b":null,"c":false}"#));
        assert!(!call(r#"{"n":[],"b":null,"c":"yes"}"#));
        assert!(!call(r#"{"n":[],"b":null}"#));
        let page = parse_poll(r#"{"n":[{"id":1,"title":"a"}],"b":2,"c":{"x":1}}"#);
        assert_eq!((page.notifications.len(), page.in_call), (1, false));
    }

    #[test]
    fn a_strange_mail_handler_value_leaves_the_rest_of_the_poll() {
        let page = parse_poll(r#"{"n":[{"id":1}],"b":3,"m":"https://a.example/?to=%s"}"#);
        assert_eq!(
            page.mail_handler.as_deref(),
            Some("https://a.example/?to=%s")
        );
        assert_eq!(page.badge, Unread::Count(3));
        let page = parse_poll(r#"{"n":[{"id":1}],"b":3,"m":{"x":1}}"#);
        assert_eq!(page.mail_handler, None);
        assert_eq!(
            (page.notifications.len(), page.badge),
            (1, Unread::Count(3))
        );
    }

    #[test]
    fn names_the_account_and_strips_control_characters() {
        let page = PageNotification {
            id: 9,
            title: " Alice\u{0007} ".into(),
            body: "Hi\nthere\u{001b}".into(),
            silent: false,
        };
        let note = Note::new(&account("Work"), page);
        assert_eq!(note.title, "Alice");
        assert_eq!(note.subtitle, "Work");
        assert_eq!(note.body, "Hi\nthere");

        let untitled = PageNotification {
            id: 10,
            title: String::new(),
            body: String::new(),
            silent: true,
        };
        let note = Note::new(&account("Work"), untitled);
        assert_eq!((note.title.as_str(), note.subtitle.as_str()), ("Work", ""));
    }

    #[test]
    fn a_sound_muted_account_notifies_silently() {
        let page = || PageNotification {
            id: 11,
            title: "Alice".into(),
            body: String::new(),
            silent: false,
        };
        let mut quiet = account("Work");
        quiet.sound_muted = true;
        assert!(Note::new(&quiet, page()).silent);
        assert!(!Note::new(&account("Work"), page()).silent);
    }

    #[test]
    fn identifiers_round_trip_and_reject_garbage() {
        let note = Note::new(
            &account("Work"),
            PageNotification {
                id: 42,
                title: "x".into(),
                body: String::new(),
                silent: false,
            },
        );
        assert_eq!(
            parse_identifier(&note.identifier()),
            Some((note.account, 42))
        );
        assert_eq!(parse_identifier("nope"), None);
        assert_eq!(
            parse_identifier("7c6ab866-abfc-4e65-b5bc-c01a3ca587d3/x"),
            None
        );
    }

    #[test]
    fn caps_lengths() {
        assert_eq!(clean(&"a".repeat(1000), MAX_TITLE).len(), MAX_TITLE);
    }
}
