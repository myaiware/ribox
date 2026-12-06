// A mailto link opens the compose window of a mail account in Ribox, the way a browser hands it to a webmail.
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Manager};
use url::{form_urlencoded, Url};

use crate::{
    accounts::Account,
    background,
    links::{self, Source},
    shell, Ribox, MAIN_WINDOW,
};

// Pages that fire one link twice still open one compose window.
const REPEAT_WINDOW: Duration = Duration::from_secs(2);
static RECENT: Mutex<Recent> = Mutex::new(Recent(None));

const OUTLOOK_HOSTS: &[&str] = &[
    "outlook.live.com",
    "outlook.office.com",
    "outlook.office365.com",
    "outlook.cloud.microsoft",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Webmail {
    Gmail,
    Outlook,
    Proton,
}

fn under(url: &Url, prefix: &str) -> bool {
    let path = url.path();
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn webmail(url: &Url) -> Option<Webmail> {
    if url.scheme() != "https" {
        return None;
    }
    let host = url.host_str()?;
    let home = url.path() == "/";
    // Delegated mailboxes live under /mail/b/, which the compose address does not keep.
    let gmail = home || (under(url, "/mail") && !under(url, "/mail/b"));
    if host == "mail.google.com" && gmail {
        Some(Webmail::Gmail)
    } else if OUTLOOK_HOSTS.contains(&host) && (home || under(url, "/mail") || under(url, "/owa")) {
        Some(Webmail::Outlook)
    } else if host == "mail.proton.me" {
        Some(Webmail::Proton)
    } else {
        None
    }
}

fn is_number(segment: &str) -> bool {
    !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit())
}

// Outlook keeps a signed-in account index or a shared mailbox address after /mail/.
fn is_mailbox(segment: &str) -> bool {
    (segment.len() == 1 && is_number(segment)) || segment.contains('@')
}

// The address that opens `mailto` in the account's compose window. It starts from where the account is now,
// so it keeps the account index and the host the service redirected to.
pub fn compose_url(account: &Url, current: Option<&Url>, mailto: &Url) -> Option<Url> {
    let home = shell::service_url(account);
    let service = webmail(&home)?;
    let live = current.filter(|url| webmail(url) == Some(service));
    let at = live.unwrap_or(&home);
    let segments: Vec<&str> = at
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    let encoded: String = form_urlencoded::byte_serialize(mailto.as_str().as_bytes()).collect();
    let mut url = at.clone();
    url.set_fragment(None);
    url.set_query(None);
    match service {
        Webmail::Gmail => {
            let user = match segments[..] {
                ["mail", "u", n, ..] if is_number(n) => format!("u/{n}/"),
                _ => String::new(),
            };
            url.set_path(&format!("/mail/{user}"));
            url.set_query(Some(&format!("extsrc=mailto&url={encoded}")));
        }
        Webmail::Outlook => {
            let mailbox = match segments[..] {
                ["mail", mailbox, ..] if is_mailbox(mailbox) => format!("{mailbox}/"),
                _ => String::new(),
            };
            url.set_path(&format!("/mail/{mailbox}deeplink/compose"));
            url.set_query(Some(&format!("mailtouri={encoded}")));
        }
        // The address Proton registers as its own mailto handler.
        Webmail::Proton => {
            let user = match segments[..] {
                ["u", n, ..] if is_number(n) => format!("/u/{n}"),
                _ => String::new(),
            };
            url.set_path(&format!("{user}/inbox/"));
            url.set_fragment(Some(&format!("mailto={encoded}")));
        }
    }
    Some(url)
}

// The account the link came from when it is a webmail, else the first webmail in the sidebar.
fn pick(accounts: &[Account], source: uuid::Uuid) -> Option<&Account> {
    let is_mail = |account: &&Account| webmail(&shell::service_url(&account.url)).is_some();
    accounts
        .iter()
        .filter(|account| account.id == source)
        .find(is_mail)
        .or_else(|| accounts.iter().find(is_mail))
}

struct Recent(Option<(String, Instant)>);

impl Recent {
    fn repeated(&mut self, link: &str, now: Instant) -> bool {
        let repeated = self.0.as_ref().is_some_and(|(last, at)| {
            last == link && now.saturating_duration_since(*at) < REPEAT_WINDOW
        });
        self.0 = Some((link.to_string(), now));
        repeated
    }
}

// Called from a webview's navigation handler, so the work moves off it.
pub fn open(app: &AppHandle, source: Source, mailto: &Url) {
    if RECENT
        .lock()
        .unwrap()
        .repeated(mailto.as_str(), Instant::now())
    {
        return;
    }
    let app = app.clone();
    let mailto = mailto.clone();
    tauri::async_runtime::spawn(async move {
        if !compose(&app, source, &mailto) {
            links::open_external(&mailto);
        }
    });
}

// False when the link should go to the system mail app instead.
fn compose(app: &AppHandle, source: Source, mailto: &Url) -> bool {
    let ribox = app.state::<Ribox>();
    let (accounts, active) = {
        let store = ribox.store.lock().unwrap();
        let active = ribox.shell.lock().unwrap().active();
        (store.accounts().to_vec(), active)
    };
    let Some(window) = app.get_window(MAIN_WINDOW) else {
        return false;
    };
    // A page the user is not looking at must not pull an account to the front.
    if !source.popup && (active != Some(source.account) || !shell::is_shown(&window)) {
        return false;
    }
    let Some(target) = pick(&accounts, source.account) else {
        return false;
    };
    let live = shell::webview_of(app, target.id);
    let current = live.as_ref().and_then(|webview| webview.url().ok());
    let Some(url) = compose_url(&target.url, current.as_ref(), mailto) else {
        return false;
    };
    background::show(app);
    // A sleeping account starts on the compose page and an open one loads it, which reloads the mailbox.
    let start = Account {
        url: url.clone(),
        ..target.clone()
    };
    let opened = shell::activate(&window, &start).and_then(|()| {
        // Looked up again, as the account may have gone to sleep or been removed meanwhile.
        match shell::webview_of(app, target.id) {
            Some(webview) if live.is_some() => webview.navigate(url).map(|()| true),
            Some(_) => Ok(true),
            None => Ok(false),
        }
    });
    opened.unwrap_or_else(|e| {
        eprintln!("could not open the mail link in {}: {e}", target.name);
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn compose(account: &str, current: Option<&str>) -> Option<String> {
        let mailto = url("mailto:someone@example.com?subject=Hi%20there&body=a%26b+c");
        let current = current.map(url);
        compose_url(&url(account), current.as_ref(), &mailto).map(String::from)
    }

    const ENCODED: &str =
        "mailto%3Asomeone%40example.com%3Fsubject%3DHi%2520there%26body%3Da%2526b%2Bc";

    #[test]
    fn gmail_keeps_the_signed_in_account_index() {
        assert_eq!(
            compose("https://mail.google.com/mail/u/0/", None).unwrap(),
            format!("https://mail.google.com/mail/u/0/?extsrc=mailto&url={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://mail.google.com/",
                Some("https://mail.google.com/mail/u/1/#inbox")
            )
            .unwrap(),
            format!("https://mail.google.com/mail/u/1/?extsrc=mailto&url={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://accounts.google.com/ServiceLogin?service=mail&continue=https://mail.google.com/mail/u/2/",
                Some("https://accounts.google.com/v3/signin/identifier")
            )
            .unwrap(),
            format!("https://mail.google.com/mail/u/2/?extsrc=mailto&url={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://mail.google.com/mail/u/0/",
                Some("https://mail.google.com/mail/b/ALGkd0x/u/0/#inbox")
            )
            .unwrap(),
            format!("https://mail.google.com/mail/u/0/?extsrc=mailto&url={ENCODED}")
        );
        assert_eq!(
            compose("https://mail.google.com/mail/b/ALGkd0x/u/0/", None),
            None
        );
        assert_eq!(compose("https://mail.google.com/chat/u/0/", None), None);
    }

    #[test]
    fn outlook_composes_on_the_host_the_account_moved_to() {
        assert_eq!(
            compose("https://outlook.live.com/mail/", None).unwrap(),
            format!("https://outlook.live.com/mail/deeplink/compose?mailtouri={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://outlook.office.com/mail/",
                Some("https://outlook.cloud.microsoft/mail/0/inbox/id/AAQk")
            )
            .unwrap(),
            format!("https://outlook.cloud.microsoft/mail/0/deeplink/compose?mailtouri={ENCODED}")
        );
        assert_eq!(
            compose("https://outlook.office.com/mail/shared@example.com/", None).unwrap(),
            format!("https://outlook.office.com/mail/shared@example.com/deeplink/compose?mailtouri={ENCODED}")
        );
        assert_eq!(
            compose("https://outlook.office.com/calendar/view/month", None),
            None
        );
    }

    #[test]
    fn proton_opens_its_own_mailto_address() {
        assert_eq!(
            compose("https://mail.proton.me/", None).unwrap(),
            format!("https://mail.proton.me/inbox/#mailto={ENCODED}")
        );
        assert_eq!(
            compose("https://mail.proton.me/u/3/", None).unwrap(),
            format!("https://mail.proton.me/u/3/inbox/#mailto={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://mail.proton.me/",
                Some("https://mail.proton.me/u/1/almost-all-mail/aBc12#old")
            )
            .unwrap(),
            format!("https://mail.proton.me/u/1/inbox/#mailto={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://mail.proton.me/",
                Some("https://account.proton.me/login")
            )
            .unwrap(),
            format!("https://mail.proton.me/inbox/#mailto={ENCODED}")
        );
    }

    #[test]
    fn other_sites_and_lookalikes_are_not_webmail() {
        for account in [
            "https://mail.yahoo.com/",
            "https://www.icloud.com/mail/",
            "https://mail.google.com.evil.example/mail/",
            "http://mail.google.com/mail/",
            "https://outlook.live.com/mailbox",
            "https://web.whatsapp.com/",
        ] {
            assert_eq!(compose(account, None), None, "{account}");
        }
    }

    fn account(name: &str, url: &str) -> Account {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4(),
            "name": name,
            "url": url,
            "color": "#137333",
        }))
        .unwrap()
    }

    #[test]
    fn a_link_stays_in_its_webmail_or_goes_to_the_first_one() {
        let chat = account("Chat", "https://web.whatsapp.com/");
        let work = account("Work", "https://outlook.office.com/mail/");
        let home = account("Home", "https://mail.google.com/mail/u/0/");
        let accounts = [chat.clone(), work.clone(), home.clone()];
        assert_eq!(pick(&accounts, home.id).unwrap().id, home.id);
        assert_eq!(pick(&accounts, chat.id).unwrap().id, work.id);
        assert!(pick(std::slice::from_ref(&chat), chat.id).is_none());
    }

    #[test]
    fn a_repeated_link_opens_once() {
        let mut recent = Recent(None);
        let t0 = Instant::now();
        assert!(!recent.repeated("mailto:a@example.com", t0));
        assert!(recent.repeated("mailto:a@example.com", t0 + Duration::from_millis(1500)));
        assert!(!recent.repeated("mailto:b@example.com", t0 + Duration::from_millis(1600)));
        assert!(!recent.repeated("mailto:b@example.com", t0 + Duration::from_secs(4)));
    }
}
