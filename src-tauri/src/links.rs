use std::sync::atomic::{AtomicU64, Ordering};

use tauri::{
    webview::{NewWindowFeatures, NewWindowResponse},
    AppHandle, WebviewUrl, WebviewWindowBuilder, Wry,
};
use url::Url;
use uuid::Uuid;

use crate::mailto;

const CLOSE_MARKER: &str = "\u{2063}ribox-close";

// Popups share their opener's WKWebView configuration, so this script also runs in them.
// wry has no `webViewDidClose`, so a popup's window.close() is relayed through its title.
pub const POPUP_CLOSE_JS: &str = r#"(() => {
  if (!window.opener || window.top !== window) return;
  const close = window.close.bind(window);
  window.close = () => { document.title = '⁣ribox-close'; setTimeout(close, 0); };
})();"#;

const AUTH_HOSTS: &[&str] = &[
    "accounts.google.com",
    "login.microsoftonline.com",
    "login.live.com",
    "login.microsoft.com",
    "appleid.apple.com",
    "id.apple.com",
    "github.com",
    "id.atlassian.com",
    "auth.atlassian.com",
    "slack.com",
    "facebook.com",
    "discord.com",
    "login.yahoo.com",
    "account.proton.me",
    "id.zalo.me",
    "oauth.zaloapp.com",
    "auth0.com",
    "okta.com",
    "onelogin.com",
];

static NEXT_POPUP: AtomicU64 = AtomicU64::new(1);

// The account whose page, or popup of it, followed a link.
#[derive(Clone, Copy, Debug)]
pub struct Source {
    pub account: Uuid,
    pub popup: bool,
}

fn is_auth_host(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    AUTH_HOSTS
        .iter()
        .any(|auth| host == *auth || host.ends_with(&format!(".{auth}")))
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

#[derive(Debug, PartialEq)]
enum Target {
    Popup,
    Browser,
    Drop,
}

fn new_window_target(url: &Url, sized: bool) -> Target {
    match url.scheme() {
        "about" | "blob" | "data" => Target::Popup,
        "http" | "https" if sized || is_auth_host(url) => Target::Popup,
        "http" | "https" | "mailto" | "tel" => Target::Browser,
        _ => Target::Drop,
    }
}

fn navigation_allowed(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "about" | "blob" | "data")
}

pub fn open_external(url: &Url) {
    if !matches!(url.scheme(), "http" | "https" | "mailto" | "tel") {
        return;
    }
    if let Err(e) = open::that_detached(url.as_str()) {
        eprintln!("could not open {url}: {e}");
    }
}

fn hand_off(app: &AppHandle, source: Source, url: &Url) {
    if url.scheme() == "mailto" {
        mailto::open(app, source, url);
    } else {
        open_external(url);
    }
}

pub fn on_navigation(app: &AppHandle, source: Source, url: &Url) -> bool {
    if navigation_allowed(url) {
        return true;
    }
    if matches!(url.scheme(), "mailto" | "tel") {
        hand_off(app, source, url);
    }
    false
}

pub fn on_new_window(
    app: &AppHandle,
    account: Uuid,
    url: Url,
    features: NewWindowFeatures,
) -> NewWindowResponse<Wry> {
    let sized = features.size().is_some();
    match new_window_target(&url, sized) {
        Target::Popup => match popup(app, account, &url, features, sized) {
            Ok(window) => NewWindowResponse::Create { window },
            Err(e) => {
                eprintln!("popup for {url} failed: {e}");
                NewWindowResponse::Deny
            }
        },
        Target::Browser => {
            let source = Source {
                account,
                popup: false,
            };
            hand_off(app, source, &url);
            NewWindowResponse::Deny
        }
        Target::Drop => NewWindowResponse::Deny,
    }
}

fn popup(
    app: &AppHandle,
    account: Uuid,
    url: &Url,
    features: NewWindowFeatures,
    sized: bool,
) -> tauri::Result<tauri::WebviewWindow<Wry>> {
    let label = format!("popup-{}", NEXT_POPUP.fetch_add(1, Ordering::Relaxed));
    // An unsized blank popup is usually a link opened by script: send it to the browser once it gets a real URL.
    let scripted_link = !sized && !is_web(url);
    let mut builder = WebviewWindowBuilder::new(
        app,
        &label,
        WebviewUrl::External(Url::parse("about:blank").expect("static URL")),
    )
    .title(url.host_str().unwrap_or("Ribox"))
    .window_features(features)
    .on_document_title_changed(|window, title| {
        if title == CLOSE_MARKER {
            let _ = window.close();
        } else {
            let _ = window.set_title(&title);
        }
    });
    if !sized {
        builder = builder.inner_size(1000.0, 760.0);
    }
    let app = app.clone();
    let source = Source {
        account,
        popup: true,
    };
    builder = builder.on_navigation(move |next| {
        if !navigation_allowed(next) {
            return on_navigation(&app, source, next);
        }
        if scripted_link && is_web(next) && !is_auth_host(next) {
            open_external(next);
            if let Some(window) = tauri::Manager::get_webview_window(&app, &label) {
                let _ = window.close();
            }
            return false;
        }
        true
    });
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn sized_or_auth_popups_stay_in_the_app() {
        assert_eq!(
            new_window_target(&url("https://example.com/call"), true),
            Target::Popup
        );
        assert_eq!(
            new_window_target(&url("https://accounts.google.com/o/oauth2/auth"), false),
            Target::Popup
        );
        assert_eq!(
            new_window_target(&url("https://x.okta.com/sso"), false),
            Target::Popup
        );
        assert_eq!(new_window_target(&url("about:blank"), false), Target::Popup);
    }

    #[test]
    fn plain_links_go_to_the_browser_and_unknown_schemes_are_dropped() {
        assert_eq!(
            new_window_target(&url("https://example.com/"), false),
            Target::Browser
        );
        assert_eq!(
            new_window_target(&url("mailto:a@example.com"), false),
            Target::Browser
        );
        assert_eq!(new_window_target(&url("ms-msdt:/id"), false), Target::Drop);
        assert_eq!(
            new_window_target(&url("file:///etc/passwd"), true),
            Target::Drop
        );
    }

    #[test]
    fn lookalike_hosts_are_not_auth_hosts() {
        assert!(!is_auth_host(&url(
            "https://accounts.google.com.evil.example/"
        )));
        assert!(!is_auth_host(&url("https://notgithub.com/")));
        assert!(is_auth_host(&url("https://www.facebook.com/dialog/oauth")));
    }
}
