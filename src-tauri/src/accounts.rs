use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::focus::{self, QuietHours};

const FILE_VERSION: u32 = 1;
const MAX_NAME_CHARS: usize = 64;
// messenger.com leaves "Keep me signed in" unticked, so its sign-in ended with the app.
const MESSENGER_URL: &str = "https://www.facebook.com/messages/";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: Uuid,
    pub name: String,
    pub url: Url,
    pub color: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub sound_muted: bool,
    #[serde(default)]
    pub keep_awake: bool,
    #[serde(default)]
    pub focus_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Url>,
    // The compose address, with %s for the link, that the page offered and the user accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_handler: Option<String>,
    // Whether this account opens email links; None until the user answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_links: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPatch {
    pub name: Option<String>,
    pub color: Option<String>,
    pub muted: Option<bool>,
    pub sound_muted: Option<bool>,
    pub keep_awake: Option<bool>,
    pub focus_allowed: Option<bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoreFile {
    version: u32,
    accounts: Vec<Account>,
    #[serde(default, deserialize_with = "focus::lenient")]
    quiet_hours: QuietHours,
}

pub struct Store {
    path: PathBuf,
    accounts: Vec<Account>,
    quiet_hours: QuietHours,
    read_from_disk: bool,
}

pub fn parse_url(input: &str) -> Result<Url, String> {
    let input = input.trim();
    let with_scheme = if input.contains("://") {
        input.to_string()
    } else {
        format!("https://{input}")
    };
    let url = Url::parse(&with_scheme).map_err(|e| format!("invalid URL: {e}"))?;
    match (url.scheme(), url.host_str()) {
        ("http" | "https", Some(_)) => Ok(url),
        _ => Err("only http and https URLs are supported".into()),
    }
}

fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("name is empty".into());
    }
    Ok(name.chars().take(MAX_NAME_CHARS).collect())
}

fn move_off_messenger_com(accounts: &mut [Account]) -> bool {
    let mut moved = false;
    for account in accounts {
        if matches!(
            account.url.host_str(),
            Some("messenger.com" | "www.messenger.com")
        ) {
            account.url = Url::parse(MESSENGER_URL).expect("static URL");
            account.icon = None;
            moved = true;
        }
    }
    moved
}

fn clean_color(color: &str) -> Result<String, String> {
    let hex = color.strip_prefix('#').unwrap_or_default();
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        Err(format!("invalid colour {color:?}, expected #rrggbb"))
    }
}

impl Store {
    pub fn load(path: PathBuf) -> Self {
        let (accounts, quiet_hours, read_from_disk) = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<StoreFile>(&bytes) {
                Ok(file) => (file.accounts, file.quiet_hours, true),
                Err(e) => {
                    let backup = path.with_extension("json.broken");
                    eprintln!("accounts file unreadable ({e}), moved to {backup:?}");
                    let _ = fs::rename(&path, backup);
                    (Vec::new(), QuietHours::default(), false)
                }
            },
            Err(_) => (Vec::new(), QuietHours::default(), false),
        };
        let mut store = Self {
            path,
            accounts,
            quiet_hours,
            read_from_disk,
        };
        if move_off_messenger_com(&mut store.accounts) {
            if let Err(e) = store.save() {
                eprintln!("{e}");
            }
        }
        store
    }

    // False on first run or after a corrupt file was moved aside: then profiles on disk may still belong to accounts.
    pub fn read_from_disk(&self) -> bool {
        self.read_from_disk
    }

    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    pub fn quiet_hours(&self) -> QuietHours {
        self.quiet_hours
    }

    pub fn set_quiet_hours(&mut self, quiet: QuietHours) -> Result<(), String> {
        let old = std::mem::replace(&mut self.quiet_hours, quiet.check()?);
        self.save().inspect_err(|_| self.quiet_hours = old)
    }

    pub fn get(&self, id: Uuid) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    fn get_mut(&mut self, id: Uuid) -> Result<&mut Account, String> {
        self.accounts
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| "unknown account".to_string())
    }

    pub fn add(&mut self, name: &str, url: &str, color: &str) -> Result<Account, String> {
        let account = Account {
            id: Uuid::new_v4(),
            name: clean_name(name)?,
            url: parse_url(url)?,
            color: clean_color(color)?,
            muted: false,
            sound_muted: false,
            keep_awake: false,
            focus_allowed: false,
            icon: None,
            mail_handler: None,
            mail_links: None,
        };
        self.accounts.push(account.clone());
        self.save()?;
        Ok(account)
    }

    pub fn update(&mut self, id: Uuid, patch: AccountPatch) -> Result<Account, String> {
        let name = patch.name.as_deref().map(clean_name).transpose()?;
        let color = patch.color.as_deref().map(clean_color).transpose()?;
        let account = self.get_mut(id)?;
        if let Some(name) = name {
            account.name = name;
        }
        if let Some(color) = color {
            account.color = color;
        }
        if let Some(muted) = patch.muted {
            account.muted = muted;
        }
        if let Some(sound_muted) = patch.sound_muted {
            account.sound_muted = sound_muted;
        }
        if let Some(keep_awake) = patch.keep_awake {
            account.keep_awake = keep_awake;
        }
        if let Some(focus_allowed) = patch.focus_allowed {
            account.focus_allowed = focus_allowed;
        }
        let account = account.clone();
        self.save()?;
        Ok(account)
    }

    pub fn set_icon(&mut self, id: Uuid, icon: Url) -> Result<bool, String> {
        let account = self.get_mut(id)?;
        if account.icon.as_ref() == Some(&icon) {
            return Ok(false);
        }
        account.icon = Some(icon);
        self.save()?;
        Ok(true)
    }

    pub fn set_mail_links(
        &mut self,
        id: Uuid,
        on: bool,
        handler: Option<String>,
    ) -> Result<(), String> {
        let account = self.get_mut(id)?;
        account.mail_links = Some(on);
        if let (true, Some(handler)) = (on, handler) {
            account.mail_handler = Some(handler);
        }
        self.save()
    }

    pub fn set_mail_handler(&mut self, id: Uuid, handler: String) -> Result<(), String> {
        let account = self.get_mut(id)?;
        if account.mail_handler.as_ref() == Some(&handler) {
            return Ok(());
        }
        account.mail_handler = Some(handler);
        self.save()
    }

    pub fn remove(&mut self, id: Uuid) -> Result<Account, String> {
        let index = self
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or("unknown account")?;
        let account = self.accounts.remove(index);
        self.save()?;
        Ok(account)
    }

    pub fn reorder(&mut self, ids: &[Uuid]) -> Result<(), String> {
        let mut sorted_new = ids.to_vec();
        let mut sorted_old: Vec<_> = self.accounts.iter().map(|a| a.id).collect();
        sorted_new.sort();
        sorted_old.sort();
        if sorted_new != sorted_old {
            return Err("reorder must list every account exactly once".into());
        }
        self.accounts
            .sort_by_key(|a| ids.iter().position(|id| *id == a.id));
        self.save()
    }

    fn save(&self) -> Result<(), String> {
        write_atomic(
            &self.path,
            &StoreFile {
                version: FILE_VERSION,
                accounts: self.accounts.clone(),
                quiet_hours: self.quiet_hours,
            },
        )
        .map_err(|e| format!("could not save accounts: {e}"))
    }
}

fn write_atomic(path: &Path, file: &StoreFile) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ribox-test-{}", Uuid::new_v4()));
        let path = dir.join("accounts.json");
        (Store::load(path.clone()), dir)
    }

    #[test]
    fn adds_and_reloads_accounts() {
        let (mut store, dir) = temp_store();
        let mail = store.add(" Mail ", "mail.google.com", "#0B57D0").unwrap();
        assert_eq!(mail.name, "Mail");
        assert_eq!(mail.url.as_str(), "https://mail.google.com/");
        assert_eq!(mail.color, "#0b57d0");

        let reloaded = Store::load(dir.join("accounts.json"));
        assert_eq!(reloaded.accounts(), store.accounts());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_invalid_input() {
        let (mut store, dir) = temp_store();
        assert!(store.add("", "https://a.example", "#000000").is_err());
        assert!(store.add("A", "file:///etc/passwd", "#000000").is_err());
        assert!(store.add("A", "javascript:alert(1)", "#000000").is_err());
        assert!(store.add("A", "https://a.example", "red").is_err());
        assert!(store.accounts().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn updates_and_removes() {
        let (mut store, dir) = temp_store();
        let a = store.add("A", "https://a.example", "#000000").unwrap();
        let patch = AccountPatch {
            name: Some("B".into()),
            muted: Some(true),
            sound_muted: Some(true),
            keep_awake: Some(true),
            focus_allowed: Some(true),
            ..Default::default()
        };
        let updated = store.update(a.id, patch).unwrap();
        assert_eq!((updated.name.as_str(), updated.muted), ("B", true));
        let reloaded = Store::load(dir.join("accounts.json"));
        let saved = &reloaded.accounts()[0];
        assert!(saved.keep_awake && saved.sound_muted && saved.focus_allowed);
        assert_eq!(store.remove(a.id).unwrap().id, a.id);
        assert!(store.remove(a.id).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reorders_only_with_a_full_permutation() {
        let (mut store, dir) = temp_store();
        let a = store.add("A", "https://a.example", "#000000").unwrap().id;
        let b = store.add("B", "https://b.example", "#000000").unwrap().id;
        let c = store.add("C", "https://c.example", "#000000").unwrap().id;
        store.reorder(&[c, a, b]).unwrap();
        let order: Vec<_> = store.accounts().iter().map(|x| x.id).collect();
        assert_eq!(order, [c, a, b]);
        assert!(store.reorder(&[a, b]).is_err());
        assert!(store.reorder(&[a, a, b]).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moves_messenger_com_accounts_to_facebook_once() {
        let (mut store, dir) = temp_store();
        let messenger = store
            .add("Messenger", "https://www.messenger.com/t/123", "#0b57d0")
            .unwrap();
        let bare = store.add("M", "messenger.com", "#0b57d0").unwrap();
        let other = store.add("X", "https://x.com/", "#000000").unwrap();
        store
            .set_icon(
                messenger.id,
                Url::parse("https://www.messenger.com/favicon.ico").unwrap(),
            )
            .unwrap();

        let path = dir.join("accounts.json");
        let moved = Store::load(path.clone());
        let urls: Vec<&str> = moved.accounts().iter().map(|a| a.url.as_str()).collect();
        assert_eq!(urls, [MESSENGER_URL, MESSENGER_URL, "https://x.com/"]);
        assert_eq!(moved.get(messenger.id).unwrap().icon, None);
        assert_eq!(moved.get(bare.id).unwrap().name, "M");
        assert_eq!(moved.get(other.id), store.get(other.id));

        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(Store::load(path).accounts(), moved.accounts());
        assert!(!saved.contains("messenger.com"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saves_quiet_hours_and_survives_a_bad_value() {
        let (mut store, dir) = temp_store();
        store.add("A", "https://a.example", "#000000").unwrap();
        let path = dir.join("accounts.json");
        assert_eq!(
            Store::load(path.clone()).quiet_hours(),
            QuietHours::default()
        );

        let quiet = QuietHours {
            enabled: true,
            start: 21 * 60 + 30,
            end: 6 * 60,
            days: 0b001_1111,
        };
        store.set_quiet_hours(quiet).unwrap();
        assert_eq!(Store::load(path.clone()).quiet_hours(), quiet);
        let no_days = QuietHours { days: 0, ..quiet };
        assert!(store.set_quiet_hours(no_days).is_err());
        assert_eq!(store.quiet_hours(), quiet);

        let blocker = path.with_extension("json.tmp");
        fs::create_dir(&blocker).unwrap();
        let unsaved = QuietHours { start: 0, ..quiet };
        assert!(store.set_quiet_hours(unsaved).is_err());
        assert_eq!(store.quiet_hours(), quiet);
        fs::remove_dir(&blocker).unwrap();

        let broken = fs::read_to_string(&path)
            .unwrap()
            .replace("\"start\": 1290", "\"start\": 99999");
        fs::write(&path, broken).unwrap();
        let reloaded = Store::load(path);
        assert_eq!(reloaded.accounts().len(), 1);
        assert_eq!(reloaded.quiet_hours(), QuietHours::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_the_email_links_answer_and_the_accepted_handler() {
        let (mut store, dir) = temp_store();
        let a = store
            .add("Mail", "https://webmail.example.com", "#000000")
            .unwrap();
        let offer = || Some("https://webmail.example.com/cpsess1/?_to=%s".to_string());
        store.set_mail_links(a.id, false, offer()).unwrap();
        let saved = store.get(a.id).unwrap();
        assert_eq!(
            (saved.mail_links, saved.mail_handler.as_deref()),
            (Some(false), None)
        );
        store.set_mail_links(a.id, true, offer()).unwrap();
        store
            .set_mail_handler(a.id, "https://webmail.example.com/cpsess2/?_to=%s".into())
            .unwrap();
        store.set_mail_links(a.id, false, None).unwrap();
        let reloaded = Store::load(dir.join("accounts.json"));
        let saved = reloaded.get(a.id).unwrap();
        assert_eq!(saved.mail_links, Some(false));
        assert_eq!(
            saved.mail_handler.as_deref(),
            Some("https://webmail.example.com/cpsess2/?_to=%s")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moves_a_corrupt_file_aside() {
        let (_, dir) = temp_store();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("accounts.json");
        fs::write(&path, b"{not json").unwrap();
        let store = Store::load(path.clone());
        assert!(store.accounts().is_empty());
        assert!(dir.join("accounts.json.broken").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
