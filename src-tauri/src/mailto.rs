// A mailto link opens the compose window of a mail account in Ribox, the way a browser hands it to a webmail.
use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Manager};
use url::{form_urlencoded, Url};
use uuid::Uuid;

use crate::{
    accounts::Account,
    background,
    links::{self, Source},
    menu, shell, Ribox, MAIN_WINDOW,
};

pub const HANDLER_JS: &str = include_str!("mailto.js");

// Pages that fire one link twice still open one compose window.
const REPEAT_WINDOW: Duration = Duration::from_secs(2);
static RECENT: Mutex<Recent> = Mutex::new(Recent(None));
const MAX_HANDLER_LEN: usize = 2048;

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
    // Workspace mailboxes can be saved as /a/<domain>/. Delegated ones live under /mail/b/,
    // which the compose address does not keep.
    let workspace = url
        .path()
        .strip_prefix("/a/")
        .is_some_and(|domain| !domain.is_empty() && !domain.starts_with('/'));
    let gmail = home || workspace || (under(url, "/mail") && !under(url, "/mail/b"));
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

fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

// The same host or one under the other, such as webmail.example.com for an account at example.com.
fn same_site(a: &Url, b: &Url) -> bool {
    match (a.host_str(), b.host_str()) {
        (Some(a), Some(b)) => {
            a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}"))
        }
        _ => false,
    }
}

// Browsers take a handler only on the page's own origin; Ribox also wants the account's own site,
// so a page the tab wandered off to cannot offer itself under the account's name.
fn page_handler(handler: &str, page: &Url, home: &Url) -> Option<String> {
    if handler.len() > MAX_HANDLER_LEN {
        return None;
    }
    let url = Url::parse(handler).ok()?;
    let secure = url.scheme() == "https" || (url.scheme() == "http" && is_loopback(&url));
    let plain = url.username().is_empty() && url.password().is_none();
    let handler = url.to_string();
    let ours = url.origin() == page.origin() && same_site(&url, home);
    (secure && plain && ours && handler.contains("%s")).then_some(handler)
}

// The WHATWG component percent-encode set, which browsers use for the link they hand to a handler.
fn component_encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => char::from(b).to_string(),
            b'-' | b'.' | b'_' | b'~' | b'!' | b'\'' | b'(' | b')' | b'*' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn fill(handler: &str, mailto: &Url) -> Option<Url> {
    let base = Url::parse(handler).ok()?;
    let url = Url::parse(&handler.replacen("%s", &component_encoded(mailto.as_str()), 1)).ok()?;
    (url.origin() == base.origin()).then_some(url)
}

// Handlers pages offered this run, by account; one is saved only once the user accepts it.
static OFFERS: Mutex<BTreeMap<Uuid, String>> = Mutex::new(BTreeMap::new());

// The link waiting while the user decides whether an account opens email links with this handler.
struct Asking {
    account: Uuid,
    handler: String,
    source: Uuid,
    mailto: Url,
}

static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

// One question at a time. Asked again, it names the first handler in case the sidebar missed it.
fn question(waiting: &mut Option<Asking>, asking: Asking) -> Option<String> {
    let account = asking.account;
    let waiting = waiting.get_or_insert(asking);
    (waiting.account == account).then(|| waiting.handler.clone())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Opener {
    Service(Webmail),
    Page(String),
}

fn opener(account: &Account) -> Option<Opener> {
    match webmail(&shell::service_url(&account.url)) {
        Some(service) => (account.mail_links != Some(false)).then_some(Opener::Service(service)),
        None => account
            .mail_handler
            .clone()
            .filter(|_| account.mail_links == Some(true))
            .map(Opener::Page),
    }
}

// For the account menu: whether the account opens email links, None when it cannot.
pub fn opens_links(account: &Account) -> Option<bool> {
    let offered = OFFERS.lock().unwrap().contains_key(&account.id);
    let able = webmail(&shell::service_url(&account.url)).is_some()
        || account.mail_handler.is_some()
        || offered;
    able.then(|| opener(account).is_some())
}

#[derive(Debug)]
enum Route<'a> {
    Open(&'a Account, Opener),
    Ask(&'a Account, String),
    System,
}

// The account the link came from first, then the sidebar order. An account whose page offered to open
// links is asked about until the user answers.
fn route<'a>(accounts: &'a [Account], offers: &BTreeMap<Uuid, String>, source: Uuid) -> Route<'a> {
    let open = |account: &'a Account| opener(account).map(|opener| Route::Open(account, opener));
    let ask = |account: &'a Account| {
        let offer = offers
            .get(&account.id)
            .filter(|_| account.mail_links.is_none())?;
        Some(Route::Ask(account, offer.clone()))
    };
    let from = accounts.iter().find(|account| account.id == source);
    from.and_then(open)
        .or_else(|| from.and_then(ask))
        .or_else(|| accounts.iter().find_map(open))
        .or_else(|| accounts.iter().find_map(ask))
        .unwrap_or(Route::System)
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
    let active = app.state::<Ribox>().shell.lock().unwrap().active();
    let shown = app
        .get_window(MAIN_WINDOW)
        .is_some_and(|window| shell::is_shown(&window));
    // A page the user is not looking at must not pull an account to the front.
    if !source.popup && (active != Some(source.account) || !shown) {
        return false;
    }
    send(app, source.account, mailto)
}

fn send(app: &AppHandle, source: Uuid, mailto: &Url) -> bool {
    let accounts = app
        .state::<Ribox>()
        .store
        .lock()
        .unwrap()
        .accounts()
        .to_vec();
    let offers = OFFERS.lock().unwrap().clone();
    match route(&accounts, &offers, source) {
        Route::Open(target, opener) => open_in(app, target, opener, mailto),
        Route::Ask(account, offer) => ask(app, account, offer, source, mailto),
        Route::System => false,
    }
}

fn open_in(app: &AppHandle, target: &Account, opener: Opener, mailto: &Url) -> bool {
    let Some(window) = app.get_window(MAIN_WINDOW) else {
        return false;
    };
    let live = shell::webview_of(app, target.id);
    let url = match opener {
        Opener::Service(_) => {
            let current = live.as_ref().and_then(|webview| webview.url().ok());
            compose_url(&target.url, current.as_ref(), mailto)
        }
        Opener::Page(handler) => fill(&handler, mailto),
    };
    let Some(url) = url else {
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

// Asked at the first link the account could open, so the question comes with a reason.
fn ask(app: &AppHandle, account: &Account, offer: String, source: Uuid, mailto: &Url) -> bool {
    let asking = Asking {
        account: account.id,
        handler: offer,
        source,
        mailto: mailto.clone(),
    };
    let Some(handler) = question(&mut ASKING.lock().unwrap(), asking) else {
        return true;
    };
    let host = Url::parse(&handler)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_default();
    background::show(app);
    menu::ask_mail_links(app, account.id, host);
    true
}

// Use opens the waiting link in the account, Don't Use sends it on, and no answer drops it.
pub fn answer(app: &AppHandle, id: Uuid, answer: Option<bool>) -> Result<(), String> {
    let Some(asking) = ASKING
        .lock()
        .unwrap()
        .take_if(|asking| asking.account == id)
    else {
        return Ok(());
    };
    let Some(on) = answer else {
        return Ok(());
    };
    let saved = {
        let ribox = app.state::<Ribox>();
        let mut store = ribox.store.lock().unwrap();
        // The handler the question named, even if the page offered another one since.
        store
            .set_mail_links(id, on, Some(asking.handler.clone()))
            .map(|()| store.get(id).cloned())
    };
    let account = match saved {
        Ok(account) => account,
        Err(e) => {
            // The dialog stays open after a failed Use, so the link waits for another try.
            if on {
                ASKING.lock().unwrap().get_or_insert(asking);
            }
            return Err(e);
        }
    };
    let chosen = account
        .filter(|_| on)
        .and_then(|account| opener(&account).map(|opener| (account, opener)));
    let sent = match chosen {
        Some((account, opener)) => open_in(app, &account, opener, &asking.mailto),
        None => send(app, asking.source, &asking.mailto),
    };
    if !sent {
        links::open_external(&asking.mailto);
    }
    Ok(())
}

// Use for Email Links in the account menu.
pub fn toggle(app: &AppHandle, id: Uuid) -> Result<(), String> {
    let ribox = app.state::<Ribox>();
    let mut store = ribox.store.lock().unwrap();
    let Some(on) = store.get(id).and_then(opens_links) else {
        return Ok(());
    };
    let offer = OFFERS.lock().unwrap().get(&id).cloned();
    store.set_mail_links(id, !on, offer)
}

// The handler each account's page last offered, as the page poll reads it every time.
static SEEN: Mutex<BTreeMap<Uuid, String>> = Mutex::new(BTreeMap::new());

// A page called registerProtocolHandler for mailto; the shim hands the address over in the page poll.
// Off the main thread, as it reads the page address.
pub fn registered(app: &AppHandle, id: Uuid, handler: &str) {
    if SEEN
        .lock()
        .unwrap()
        .get(&id)
        .is_some_and(|seen| seen == handler)
    {
        return;
    }
    let Some(page) = shell::webview_of(app, id).and_then(|webview| webview.url().ok()) else {
        return;
    };
    SEEN.lock().unwrap().insert(id, handler.to_string());
    let ribox = app.state::<Ribox>();
    let mut store = ribox.store.lock().unwrap();
    let Some(account) = store.get(id) else {
        return;
    };
    let home = shell::service_url(&account.url);
    // Gmail, Outlook and Proton open links without asking.
    if webmail(&home).is_some() {
        return;
    }
    let Some(handler) = page_handler(handler, &page, &home) else {
        return;
    };
    let origin = |handler: &str| Url::parse(handler).ok().map(|url| url.origin());
    let accepted = account.mail_links == Some(true)
        && account.mail_handler.as_deref().and_then(origin) == origin(&handler);
    if accepted {
        // cPanel puts a session in the path, so an accepted handler follows its page and drops older offers.
        OFFERS.lock().unwrap().remove(&id);
        if let Err(e) = store.set_mail_handler(id, handler) {
            eprintln!("could not update the mail handler: {e}");
        }
    } else {
        OFFERS.lock().unwrap().insert(id, handler);
    }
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
    fn gmail_workspace_addresses_are_gmail() {
        assert_eq!(
            compose("https://mail.google.com/a/example.com/", None).unwrap(),
            format!("https://mail.google.com/mail/?extsrc=mailto&url={ENCODED}")
        );
        assert_eq!(
            compose(
                "https://mail.google.com/a/example.com/",
                Some("https://mail.google.com/mail/u/1/#inbox")
            )
            .unwrap(),
            format!("https://mail.google.com/mail/u/1/?extsrc=mailto&url={ENCODED}")
        );
        assert_eq!(compose("https://mail.google.com/a/", None), None);
        assert_eq!(compose("https://mail.google.com/a//x", None), None);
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

    fn opened_in(route: Route) -> Option<Uuid> {
        match route {
            Route::Open(account, _) => Some(account.id),
            _ => None,
        }
    }

    #[test]
    fn a_link_stays_in_its_webmail_or_goes_to_the_first_one() {
        let chat = account("Chat", "https://web.whatsapp.com/");
        let work = account("Work", "https://outlook.office.com/mail/");
        let home = account("Home", "https://mail.google.com/mail/u/0/");
        let accounts = [chat.clone(), work.clone(), home.clone()];
        let none = BTreeMap::new();
        assert_eq!(opened_in(route(&accounts, &none, home.id)), Some(home.id));
        assert_eq!(opened_in(route(&accounts, &none, chat.id)), Some(work.id));
        let only_chat = std::slice::from_ref(&chat);
        assert!(matches!(route(only_chat, &none, chat.id), Route::System));
        let mut work_off = work.clone();
        work_off.mail_links = Some(false);
        let accounts = [chat.clone(), work_off, home.clone()];
        assert_eq!(opened_in(route(&accounts, &none, chat.id)), Some(home.id));
    }

    #[test]
    fn an_offered_webmail_is_asked_about_until_answered() {
        let chat = account("Chat", "https://web.whatsapp.com/");
        let mut mail = account("Mail", "https://webmail.example.com/");
        let handler = "https://webmail.example.com/?_task=mail&_to=%s".to_string();
        let offers = BTreeMap::from([(mail.id, handler.clone())]);
        let accounts = [chat.clone(), mail.clone()];
        assert!(matches!(route(&accounts, &offers, chat.id), Route::Ask(a, _) if a.id == mail.id));
        assert!(matches!(
            route(&accounts, &BTreeMap::new(), chat.id),
            Route::System
        ));
        mail.mail_links = Some(false);
        let accounts = [chat.clone(), mail.clone()];
        assert!(matches!(route(&accounts, &offers, chat.id), Route::System));
        mail.mail_links = Some(true);
        mail.mail_handler = Some(handler);
        let gmail = account("Gmail", "https://mail.google.com/mail/u/0/");
        let accounts = [chat.clone(), gmail.clone(), mail.clone()];
        assert!(
            matches!(route(&accounts, &offers, mail.id), Route::Open(a, Opener::Page(_)) if a.id == mail.id)
        );
        assert_eq!(
            opened_in(route(&accounts, &offers, chat.id)),
            Some(gmail.id)
        );
    }

    #[test]
    fn one_question_at_a_time_keeps_the_first_link() {
        let asking = |account: u128, handler: &str, link: &str| Asking {
            account: Uuid::from_u128(account),
            handler: handler.to_string(),
            source: Uuid::from_u128(9),
            mailto: url(link),
        };
        let first = "https://mail.example.com/?to=%s";
        let mut waiting = None;
        let asked = question(&mut waiting, asking(1, first, "mailto:one@example.com"));
        assert_eq!(asked.as_deref(), Some(first));
        let again = asking(1, "https://example.com/?to=%s", "mailto:two@example.com");
        assert_eq!(question(&mut waiting, again).as_deref(), Some(first));
        let other = asking(
            2,
            "https://other.example/?to=%s",
            "mailto:three@example.com",
        );
        assert_eq!(question(&mut waiting, other), None);
        let waiting = waiting.unwrap();
        assert_eq!(
            (waiting.handler.as_str(), waiting.mailto.as_str()),
            (first, "mailto:one@example.com")
        );
    }

    #[test]
    fn the_menu_offers_email_links_only_where_they_can_open() {
        assert_eq!(
            opens_links(&account("Chat", "https://web.whatsapp.com/")),
            None
        );
        assert_eq!(
            opens_links(&account("Gmail", "https://mail.google.com/mail/u/0/")),
            Some(true)
        );
        let mail = account("Mail", "https://webmail.example.com/");
        assert_eq!(opens_links(&mail), None);
        OFFERS
            .lock()
            .unwrap()
            .insert(mail.id, "https://webmail.example.com/?_to=%s".into());
        assert_eq!(opens_links(&mail), Some(false));
    }

    #[test]
    fn a_page_offers_a_handler_only_for_its_own_site() {
        let page = url("https://webmail.example.com/?_task=mail");
        let home = url("https://example.com/");
        let offer = |handler: &str| page_handler(handler, &page, &home);
        for handler in [
            "https://webmail.example.com/?_task=mail&_action=compose&_to=%s",
            "https://webmail.example.com/mailto#url=%s",
        ] {
            assert_eq!(offer(handler).as_deref(), Some(handler));
        }
        let long = format!(
            "https://webmail.example.com/?to=%s&pad={}",
            "a".repeat(MAX_HANDLER_LEN)
        );
        for handler in [
            "https://webmail.example.com/?_to=",
            "https://other.example/?to=%s",
            "http://webmail.example.com/?to=%s",
            "https://webmail.example.com:8443/?to=%s",
            "https://%s@webmail.example.com/",
            "https://user:pw@webmail.example.com/?to=%s",
            "javascript:alert(1)//%s",
            &long,
        ] {
            assert_eq!(offer(handler), None, "{handler}");
        }
        let elsewhere = url("https://mail.other.example/");
        assert_eq!(
            page_handler("https://mail.other.example/?to=%s", &elsewhere, &home),
            None
        );
        let local = url("http://127.0.0.1:8080/mail.html");
        assert!(page_handler("http://127.0.0.1:8080/compose?to=%s", &local, &local).is_some());
    }

    #[test]
    fn a_page_handler_gets_the_whole_link_like_in_a_browser() {
        let mailto = url("mailto:someone@example.com?subject=Hi%20there&body=a%26b+c");
        let filled = fill("https://webmail.example.com/?_task=mail&_to=%s", &mailto).unwrap();
        assert_eq!(
            filled.as_str(),
            format!("https://webmail.example.com/?_task=mail&_to={ENCODED}")
        );
        let filled = fill("https://webmail.example.com/c?to=%s&cc=%s", &mailto).unwrap();
        assert!(filled.as_str().ends_with("&cc=%s"));
        assert_eq!(
            component_encoded("a-b_c.d~e!f'g(h)i*j k/\u{e9}"),
            "a-b_c.d~e!f'g(h)i*j%20k%2F%C3%A9"
        );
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
