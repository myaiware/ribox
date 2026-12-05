use serde::{Serialize, Serializer};
use tauri::{AppHandle, Manager, Window};
use uuid::Uuid;

use crate::{shell, Ribox, MAIN_WINDOW};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Unread {
    #[default]
    None,
    Dot,
    Count(u32),
}

impl Serialize for Unread {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Unread::None => serializer.serialize_none(),
            Unread::Dot => serializer.serialize_str("dot"),
            Unread::Count(n) => serializer.serialize_u32(*n),
        }
    }
}

fn count_in_parens(text: &str) -> Option<u32> {
    let open = text.find(['(', '['])?;
    let rest = &text[open + 1..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let after = rest[digits.len()..].trim_start_matches('+');
    if digits.is_empty() || !after.starts_with([')', ']']) {
        return None;
    }
    digits.parse().ok()
}

// Most apps prefix the title with "(3)". Gmail puts the count after the folder name ("Inbox (3) - ...").
pub fn parse(host: &str, title: &str) -> Unread {
    let title = title.trim();
    let leading = title.starts_with(['(', '[']);
    let first_segment = [" - ", " | ", " – "]
        .iter()
        .filter_map(|separator| title.find(separator))
        .min()
        .map_or(title, |end| &title[..end]);
    let count = if leading {
        count_in_parens(title)
    } else if host == "mail.google.com" {
        count_in_parens(first_segment)
    } else {
        None
    };
    match count {
        Some(0) => Unread::None,
        Some(n) => Unread::Count(n),
        None if title.starts_with(['•', '●', '*']) => Unread::Dot,
        None => Unread::None,
    }
}

pub fn on_title(app: &AppHandle, id: Uuid, host: &str, title: &str) {
    let unread = parse(host, title);
    let changed = app
        .state::<Ribox>()
        .shell
        .lock()
        .unwrap()
        .set_unread(id, unread);
    if changed {
        shell::emit_state(app);
        refresh_app_badge(app);
    }
}

pub fn refresh_app_badge(app: &AppHandle) {
    let Some(window) = app.get_window(MAIN_WINDOW) else {
        return;
    };
    let total = {
        let ribox = app.state::<Ribox>();
        let store = ribox.store.lock().unwrap();
        let shell = ribox.shell.lock().unwrap();
        store
            .accounts()
            .iter()
            .filter(|a| !a.muted)
            .map(|a| shell.unread(a.id))
            .fold(Unread::None, |sum, unread| match (sum, unread) {
                (Unread::Count(a), Unread::Count(b)) => Unread::Count(a + b),
                (Unread::Count(n), _) | (_, Unread::Count(n)) => Unread::Count(n),
                (Unread::Dot, _) | (_, Unread::Dot) => Unread::Dot,
                _ => Unread::None,
            })
    };
    let _ = set_app_badge(&window, total);
}

#[cfg(target_os = "macos")]
fn set_app_badge(window: &Window, total: Unread) -> tauri::Result<()> {
    window.set_badge_label(match total {
        Unread::None => None,
        Unread::Dot => Some("•".into()),
        Unread::Count(n) if n > 99 => Some("99+".into()),
        Unread::Count(n) => Some(n.to_string()),
    })
}

#[cfg(target_os = "linux")]
fn set_app_badge(window: &Window, total: Unread) -> tauri::Result<()> {
    window.set_badge_count(match total {
        Unread::Count(n) => Some(i64::from(n)),
        _ => None,
    })
}

#[cfg(target_os = "windows")]
fn set_app_badge(window: &Window, total: Unread) -> tauri::Result<()> {
    window.set_overlay_icon((total != Unread::None).then(red_dot))
}

#[cfg(target_os = "windows")]
fn red_dot() -> tauri::image::Image<'static> {
    const SIZE: u32 = 16;
    let center = (SIZE as f32 - 1.0) / 2.0;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let distance = ((x as f32 - center).powi(2) + (y as f32 - center).powi(2)).sqrt();
            let alpha = ((center + 0.5 - distance).clamp(0.0, 1.0) * 255.0) as u8;
            rgba.extend_from_slice(&[0xd9, 0x30, 0x25, alpha]);
        }
    }
    tauri::image::Image::new_owned(rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_leading_counts() {
        assert_eq!(parse("web.whatsapp.com", "(3) WhatsApp"), Unread::Count(3));
        assert_eq!(
            parse("www.messenger.com", "(12) Messenger"),
            Unread::Count(12)
        );
        assert_eq!(parse("x.com", "[5] X"), Unread::Count(5));
        assert_eq!(parse("x.com", "(99+) X"), Unread::Count(99));
        assert_eq!(parse("x.com", "(0) X"), Unread::None);
    }

    #[test]
    fn reads_gmail_folder_counts_only_on_gmail() {
        let title = "Inbox (12) - someone@example.com - Gmail";
        assert_eq!(parse("mail.google.com", title), Unread::Count(12));
        assert_eq!(
            parse("docs.google.com", "Report (2) - Google Docs"),
            Unread::None
        );
        assert_eq!(
            parse("mail.google.com", "Inbox - someone@example.com - Gmail"),
            Unread::None
        );
        assert_eq!(
            parse("mail.google.com", "Search results - Gmail (beta)"),
            Unread::None
        );
    }

    #[test]
    fn reads_dot_markers_and_ignores_plain_titles() {
        assert_eq!(parse("app.slack.com", "* Slack | general"), Unread::Dot);
        assert_eq!(parse("discord.com", "• Discord | #general"), Unread::Dot);
        assert_eq!(parse("discord.com", "Discord"), Unread::None);
        assert_eq!(parse("example.com", "Release (2024) notes"), Unread::None);
    }

    #[test]
    fn serialises_for_the_sidebar() {
        let json = serde_json::to_string(&[Unread::None, Unread::Dot, Unread::Count(4)]).unwrap();
        assert_eq!(json, r#"[null,"dot",4]"#);
    }
}
