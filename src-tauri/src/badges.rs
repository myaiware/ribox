use std::time::{Duration, Instant};

use serde::{Serialize, Serializer};
use tauri::{AppHandle, Manager, Window};
use uuid::Uuid;

use crate::{
    shell::{self, Shell},
    Ribox, MAIN_WINDOW,
};

pub const SCRIPT_JS: &str = include_str!("badge.js");
// Facebook blinks its title between "(3) Facebook" and a message without the count.
const BLINK_HOLD: Duration = Duration::from_secs(3);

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

impl Unread {
    fn max(self, other: Unread) -> Unread {
        match (self, other) {
            (Unread::Count(a), Unread::Count(b)) => Unread::Count(a.max(b)),
            (Unread::Count(n), _) | (_, Unread::Count(n)) => Unread::Count(n),
            (Unread::Dot, _) | (_, Unread::Dot) => Unread::Dot,
            _ => Unread::None,
        }
    }
}

// What the title and the page itself last said about one account.
#[derive(Debug, Default)]
pub struct Badge {
    title: Unread,
    counted_at: Option<Instant>,
    cleared_at: Option<Instant>,
    page: Unread,
}

impl Badge {
    pub fn shown(&self) -> Unread {
        self.title.max(self.page)
    }

    pub fn on_title(&mut self, unread: Unread, now: Instant) {
        if unread != Unread::None {
            self.title = unread;
            self.counted_at = Some(now);
            self.cleared_at = None;
        } else if self
            .counted_at
            .is_some_and(|at| now.duration_since(at) < BLINK_HOLD)
        {
            self.cleared_at.get_or_insert(now);
        } else {
            self.title = Unread::None;
            self.cleared_at = None;
        }
    }

    pub fn on_page(&mut self, unread: Unread) {
        self.page = unread;
    }

    pub fn settle(&mut self, now: Instant) {
        if self
            .cleared_at
            .is_some_and(|at| now.duration_since(at) >= BLINK_HOLD)
        {
            self.title = Unread::None;
            self.cleared_at = None;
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
    let now = Instant::now();
    update(app, |shell| {
        shell.update_badge(id, |badge| badge.on_title(unread, now))
    });
}

pub fn on_page(app: &AppHandle, id: Uuid, unread: Unread) {
    update(app, |shell| {
        shell.update_badge(id, |badge| badge.on_page(unread))
    });
}

pub fn settle(app: &AppHandle) {
    let now = Instant::now();
    update(app, |shell| shell.settle_badges(now));
}

fn update(app: &AppHandle, change: impl FnOnce(&mut Shell) -> bool) {
    let changed = change(&mut app.state::<Ribox>().shell.lock().unwrap());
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
                (Unread::Count(a), Unread::Count(b)) => Unread::Count(a.saturating_add(b)),
                (sum, unread) => sum.max(unread),
            })
    };
    let _ = set_app_badge(&window, total);
    crate::background::show_unread(app, total);
}

// What macOS shows on the Dock icon and beside the menu bar icon.
#[cfg(target_os = "macos")]
pub fn label(total: Unread) -> Option<String> {
    match total {
        Unread::None => None,
        Unread::Dot => Some("•".into()),
        Unread::Count(n) if n > 99 => Some("99+".into()),
        Unread::Count(n) => Some(n.to_string()),
    }
}

#[cfg(target_os = "macos")]
fn set_app_badge(window: &Window, total: Unread) -> tauri::Result<()> {
    window.set_badge_label(label(total))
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

#[cfg(any(target_os = "windows", test))]
const RED: [u8; 3] = [0xd9, 0x30, 0x25];

#[cfg(target_os = "windows")]
fn red_dot() -> tauri::image::Image<'static> {
    const SIZE: u32 = 16;
    let mut rgba = vec![0; (SIZE * SIZE * 4) as usize];
    let center = (SIZE as f32 - 1.0) / 2.0;
    paint_disc(&mut rgba, SIZE, (center, center), center + 0.5, RED);
    tauri::image::Image::new_owned(rgba, SIZE, SIZE)
}

#[cfg(any(target_os = "windows", test))]
pub fn with_dot(icon: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let (width, height) = (icon.width(), icon.height());
    let mut rgba = icon.rgba().to_vec();
    let side = width.min(height) as f32;
    let radius = side * 0.25;
    let center = (width as f32 - radius - side * 0.06, radius + side * 0.06);
    paint_disc(&mut rgba, width, center, radius + side * 0.06, [0xff; 3]);
    paint_disc(&mut rgba, width, center, radius, RED);
    tauri::image::Image::new_owned(rgba, width, height)
}

// Paints an opaque disc over straight alpha RGBA, with a one pixel soft edge.
#[cfg(any(target_os = "windows", test))]
fn paint_disc(rgba: &mut [u8], width: u32, center: (f32, f32), radius: f32, color: [u8; 3]) {
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % width) as f32, (i as u32 / width) as f32);
        let distance = ((x - center.0).powi(2) + (y - center.1).powi(2)).sqrt();
        let cover = (radius - distance).clamp(0.0, 1.0);
        if cover == 0.0 {
            continue;
        }
        let below = f32::from(pixel[3]) / 255.0 * (1.0 - cover);
        let alpha = cover + below;
        for (channel, value) in pixel[..3].iter_mut().zip(color) {
            *channel =
                ((f32::from(value) * cover + f32::from(*channel) * below) / alpha).round() as u8;
        }
        pixel[3] = (alpha * 255.0).round() as u8;
    }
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
    fn holds_a_count_through_a_blinking_title() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut badge = Badge::default();
        badge.on_title(Unread::Count(3), at(0));
        badge.on_title(Unread::None, at(1500));
        badge.settle(at(2000));
        assert_eq!(badge.shown(), Unread::Count(3));
        badge.on_title(Unread::Count(3), at(3000));
        badge.on_title(Unread::None, at(4500));
        badge.settle(at(6000));
        assert_eq!(badge.shown(), Unread::Count(3));
        badge.settle(at(7500));
        assert_eq!(badge.shown(), Unread::None);
    }

    #[test]
    fn clears_at_once_when_the_count_is_old() {
        let start = Instant::now();
        let mut badge = Badge::default();
        badge.on_title(Unread::Count(2), start);
        badge.on_title(Unread::None, start + Duration::from_secs(10));
        assert_eq!(badge.shown(), Unread::None);
    }

    #[test]
    fn shows_the_larger_of_title_and_page() {
        let mut badge = Badge::default();
        badge.on_page(Unread::Count(4));
        assert_eq!(badge.shown(), Unread::Count(4));
        badge.on_title(Unread::Count(6), Instant::now());
        assert_eq!(badge.shown(), Unread::Count(6));
        badge.on_page(Unread::None);
        assert_eq!(badge.shown(), Unread::Count(6));

        let mut dot = Badge::default();
        dot.on_page(Unread::Dot);
        assert_eq!(dot.shown(), Unread::Dot);
        dot.on_title(Unread::Count(1), Instant::now());
        assert_eq!(dot.shown(), Unread::Count(1));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn labels_cap_at_99() {
        assert_eq!(label(Unread::None), None);
        assert_eq!(label(Unread::Dot).as_deref(), Some("•"));
        assert_eq!(label(Unread::Count(7)).as_deref(), Some("7"));
        assert_eq!(label(Unread::Count(120)).as_deref(), Some("99+"));
    }

    #[test]
    fn rings_a_red_dot_in_the_tray_icon_corner() {
        let blue = [0x13, 0x73, 0xe8, 0xff];
        for background in [blue, [0; 4]] {
            let icon = tauri::image::Image::new_owned(background.repeat(32 * 32), 32, 32);
            let dotted = with_dot(&icon);
            let pixel = |x: u32, y: u32| dotted.rgba()[((y * 32 + x) * 4) as usize..][..4].to_vec();
            assert_eq!(pixel(22, 10), [0xd9, 0x30, 0x25, 0xff]);
            assert_eq!(pixel(22, 1), [0xff, 0xff, 0xff, 0xff]);
            assert_eq!(pixel(4, 28), background);
        }
    }

    #[test]
    fn serialises_for_the_sidebar() {
        let json = serde_json::to_string(&[Unread::None, Unread::Dot, Unread::Count(4)]).unwrap();
        assert_eq!(json, r#"[null,"dot",4]"#);
    }
}
