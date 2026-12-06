// Ribox's own Focus: while it is on, accounts not allowed during Focus stay quiet. It does not follow macOS Focus.
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Deserializer, Serialize};
use tauri::{AppHandle, Manager};

use crate::{shell, Ribox};

const MINUTES_PER_DAY: u16 = 24 * 60;
const EVERY_DAY: u8 = 0b111_1111;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietHours {
    pub enabled: bool,
    // Minutes after local midnight; an end at or before the start ends the next day.
    pub start: u16,
    pub end: u16,
    // Bit 0 is Monday and bit 6 Sunday, for the day a quiet window starts on.
    pub days: u8,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start: 22 * 60,
            end: 7 * 60,
            days: EVERY_DAY,
        }
    }
}

impl QuietHours {
    pub fn check(self) -> Result<Self, String> {
        if self.start >= MINUTES_PER_DAY || self.end >= MINUTES_PER_DAY {
            return Err("times must be between 00:00 and 23:59".into());
        }
        if self.days > EVERY_DAY {
            return Err("unknown day".into());
        }
        if self.enabled && self.days == 0 {
            return Err("pick at least one day".into());
        }
        Ok(self)
    }

    fn starts_on(self, date: NaiveDate) -> bool {
        self.days & (1 << date.weekday().num_days_from_monday()) != 0
    }

    // The local date the quiet window around `now` started on.
    pub fn window(self, now: NaiveDateTime) -> Option<NaiveDate> {
        if !self.enabled {
            return None;
        }
        let minute = (now.hour() * 60 + now.minute()) as u16;
        let today = now.date();
        if self.start < self.end {
            let inside = (self.start..self.end).contains(&minute);
            return (inside && self.starts_on(today)).then_some(today);
        }
        if minute >= self.start && self.starts_on(today) {
            return Some(today);
        }
        let yesterday = today.pred_opt()?;
        (minute < self.end && self.starts_on(yesterday)).then_some(yesterday)
    }

    fn ends(self, started: NaiveDate) -> Option<NaiveDateTime> {
        let day = if self.start < self.end {
            started
        } else {
            started.succ_opt()?
        };
        day.and_hms_opt((self.end / 60).into(), (self.end % 60).into(), 0)
    }
}

// Accounts files from before quiet hours, or with a broken value, get the default instead of failing to load.
pub fn lenient<'de, D: Deserializer<'de>>(deserializer: D) -> Result<QuietHours, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let quiet = serde_json::from_value::<QuietHours>(value)
        .map_err(|e| e.to_string())
        .and_then(QuietHours::check);
    Ok(quiet.unwrap_or_else(|e| {
        eprintln!("saved quiet hours are not valid, using the default: {e}");
        QuietHours::default()
    }))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Manual {
    #[default]
    Off,
    Until(SystemTime),
    Forever,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub on: bool,
    pub label: String,
}

#[derive(Debug, Default)]
pub struct Focus {
    manual: Manual,
    // A quiet window the user ended early, by the date it started.
    skipped: Option<NaiveDate>,
    seen: Option<Status>,
}

impl Focus {
    fn manual_on(&self, now: SystemTime) -> bool {
        match self.manual {
            Manual::Off => false,
            Manual::Until(until) => now < until,
            Manual::Forever => true,
        }
    }

    fn quiet_window(&self, quiet: QuietHours, local: NaiveDateTime) -> Option<NaiveDate> {
        quiet
            .window(local)
            .filter(|start| Some(*start) != self.skipped)
    }

    pub fn is_on(&self, quiet: QuietHours, now: SystemTime, local: NaiveDateTime) -> bool {
        self.manual_on(now) || self.quiet_window(quiet, local).is_some()
    }

    fn start(&mut self, minutes: Option<u64>, now: SystemTime) {
        self.manual = match minutes {
            Some(minutes) => Manual::Until(now + Duration::from_secs(minutes * 60)),
            None => Manual::Forever,
        };
    }

    // Ends the quiet window under way too; the next one still starts.
    fn end(&mut self, quiet: QuietHours, local: NaiveDateTime) {
        self.manual = Manual::Off;
        self.skipped = quiet.window(local);
    }

    fn status(&self, quiet: QuietHours, now: SystemTime, local: NaiveDateTime) -> Status {
        let manual = self.manual_on(now).then_some(self.manual);
        let window = self.quiet_window(quiet, local);
        // With both on, the label names the one that ends later.
        let outlasts_quiet = |until: SystemTime| {
            let left = until.duration_since(now).unwrap_or_default();
            window
                .and_then(|started| quiet.ends(started))
                .is_none_or(|end| (end - local).to_std().unwrap_or_default() < left)
        };
        let label = match manual {
            Some(Manual::Forever) => "Focus is on".to_string(),
            Some(Manual::Until(until)) if outlasts_quiet(until) => {
                format!("Focus until {}", local_clock(until))
            }
            _ if window.is_some() => format!("Quiet hours until {}", clock(quiet.end)),
            _ if quiet.enabled => format!("Focus is off, quiet hours from {}", clock(quiet.start)),
            _ => "Focus is off".to_string(),
        };
        Status {
            on: manual.is_some() || window.is_some(),
            label,
        }
    }
}

fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn local_clock(time: SystemTime) -> String {
    DateTime::<Local>::from(time).format("%H:%M").to_string()
}

fn now() -> (SystemTime, NaiveDateTime) {
    (SystemTime::now(), Local::now().naive_local())
}

fn quiet_hours(app: &AppHandle) -> QuietHours {
    app.state::<Ribox>().store.lock().unwrap().quiet_hours()
}

pub fn is_on(app: &AppHandle) -> bool {
    let quiet = quiet_hours(app);
    let (now, local) = now();
    app.state::<Ribox>()
        .focus
        .lock()
        .unwrap()
        .is_on(quiet, now, local)
}

pub fn status(app: &AppHandle) -> Status {
    let quiet = quiet_hours(app);
    let (now, local) = now();
    app.state::<Ribox>()
        .focus
        .lock()
        .unwrap()
        .status(quiet, now, local)
}

// Minutes, or None until turned off.
pub fn start(app: &AppHandle, minutes: Option<u64>) {
    app.state::<Ribox>()
        .focus
        .lock()
        .unwrap()
        .start(minutes, SystemTime::now());
    tick(app);
}

pub fn end(app: &AppHandle) {
    let quiet = quiet_hours(app);
    let (_, local) = now();
    app.state::<Ribox>().focus.lock().unwrap().end(quiet, local);
    tick(app);
}

pub fn set_quiet_hours(app: &AppHandle, quiet: QuietHours) -> Result<(), String> {
    let changed = {
        let ribox = app.state::<Ribox>();
        let mut store = ribox.store.lock().unwrap();
        let changed = store.quiet_hours() != quiet;
        store.set_quiet_hours(quiet)?;
        changed
    };
    // A new schedule starts fresh, even inside a window that was ended early.
    if changed {
        app.state::<Ribox>().focus.lock().unwrap().skipped = None;
    }
    tick(app);
    Ok(())
}

// Runs every poll and after each change: the menus and the sidebar follow, and page sounds are set again.
pub fn tick(app: &AppHandle) {
    let status = status(app);
    let changed = {
        let ribox = app.state::<Ribox>();
        let mut focus = ribox.focus.lock().unwrap();
        let changed = focus.seen.as_ref() != Some(&status);
        focus.seen = Some(status.clone());
        changed
    };
    if changed {
        shell::emit_state(app);
        crate::background::refresh_menu(app);
    }
    // While on, the shown account and the window's visibility decide which pages may play.
    if changed || status.on {
        shell::reconcile_sounds(app);
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    // 2026-12-07 is a Monday.
    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    fn quiet(start: u16, end: u16, days: u8) -> QuietHours {
        QuietHours {
            enabled: true,
            start,
            end,
            days,
        }
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    #[test]
    fn an_overnight_window_belongs_to_the_day_it_starts() {
        let weekdays = quiet(22 * 60, 7 * 60, 0b001_1111);
        assert_eq!(weekdays.window(at(7, 21, 59)), None);
        assert_eq!(weekdays.window(at(7, 22, 0)), Some(date(7)));
        assert_eq!(weekdays.window(at(8, 6, 59)), Some(date(7)));
        assert_eq!(weekdays.window(at(8, 7, 0)), None);
        // Friday night runs into Saturday morning, Saturday night is not quiet.
        assert_eq!(weekdays.window(at(12, 3, 0)), Some(date(11)));
        assert_eq!(weekdays.window(at(12, 23, 0)), None);
        // Monday morning belongs to Sunday night, which is not picked.
        assert_eq!(weekdays.window(at(7, 3, 0)), None);
    }

    #[test]
    fn a_window_ends_on_the_day_after_it_starts_when_overnight() {
        assert_eq!(
            quiet(22 * 60, 7 * 60, EVERY_DAY).ends(date(7)),
            Some(at(8, 7, 0))
        );
        assert_eq!(
            quiet(12 * 60, 13 * 60, EVERY_DAY).ends(date(7)),
            Some(at(7, 13, 0))
        );
        assert_eq!(quiet(0, 0, EVERY_DAY).ends(date(7)), Some(at(8, 0, 0)));
    }

    #[test]
    fn a_daytime_window_and_a_whole_day() {
        let lunch = quiet(12 * 60, 13 * 60, EVERY_DAY);
        assert_eq!(lunch.window(at(9, 12, 30)), Some(date(9)));
        assert_eq!(lunch.window(at(9, 13, 0)), None);
        let sunday = quiet(0, 0, 0b100_0000);
        assert_eq!(sunday.window(at(13, 0, 0)), Some(date(13)));
        assert_eq!(sunday.window(at(13, 23, 59)), Some(date(13)));
        assert_eq!(sunday.window(at(14, 0, 0)), None);
    }

    #[test]
    fn disabled_or_invalid_schedules_are_never_quiet() {
        let mut off = quiet(22 * 60, 7 * 60, EVERY_DAY);
        off.enabled = false;
        assert_eq!(off.window(at(7, 23, 0)), None);
        assert!(quiet(24 * 60, 0, EVERY_DAY).check().is_err());
        assert!(quiet(0, 60, 0).check().is_err());
        assert!(quiet(0, 60, 0x80).check().is_err());
        assert!(quiet(22 * 60, 7 * 60, EVERY_DAY).check().is_ok());
    }

    #[test]
    fn broken_saved_values_fall_back_to_the_default() {
        #[derive(Deserialize)]
        struct File {
            #[serde(default, deserialize_with = "lenient")]
            quiet: QuietHours,
        }
        let read = |json: &str| serde_json::from_str::<File>(json).unwrap().quiet;
        assert_eq!(read("{}"), QuietHours::default());
        assert_eq!(
            read(r#"{"quiet":{"enabled":true,"start":9999,"end":0,"days":1}}"#),
            QuietHours::default()
        );
        assert_eq!(read(r#"{"quiet":"soon"}"#), QuietHours::default());
        assert_eq!(
            read(r#"{"quiet":{"enabled":true,"start":60,"end":120,"days":3}}"#),
            quiet(60, 120, 3)
        );
    }

    #[test]
    fn manual_focus_runs_out_and_ending_skips_only_the_current_window() {
        let nights = quiet(22 * 60, 7 * 60, EVERY_DAY);
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut focus = Focus::default();
        assert!(!focus.is_on(nights, t0, at(9, 15, 0)));
        focus.start(Some(30), t0);
        assert!(focus.is_on(nights, t0 + Duration::from_secs(29 * 60), at(9, 15, 29)));
        assert!(!focus.is_on(nights, t0 + Duration::from_secs(30 * 60), at(9, 15, 30)));
        focus.start(None, t0);
        assert!(focus.is_on(nights, t0 + Duration::from_secs(86_400), at(10, 15, 0)));

        // Ending at 23:00 on the 9th skips that night only.
        focus.end(nights, at(9, 23, 0));
        assert!(!focus.is_on(nights, t0, at(9, 23, 0)));
        assert!(!focus.is_on(nights, t0, at(10, 6, 0)));
        assert!(focus.is_on(nights, t0, at(10, 22, 0)));
    }

    #[test]
    fn the_label_says_what_keeps_focus_on() {
        let nights = quiet(22 * 60, 7 * 60, EVERY_DAY);
        let t0 = SystemTime::UNIX_EPOCH;
        let mut focus = Focus::default();
        assert_eq!(
            focus.status(nights, t0, at(9, 15, 0)).label,
            "Focus is off, quiet hours from 22:00"
        );
        assert_eq!(
            focus.status(QuietHours::default(), t0, at(9, 15, 0)).label,
            "Focus is off"
        );
        let night = focus.status(nights, t0, at(9, 23, 0));
        assert_eq!(
            (night.on, night.label.as_str()),
            (true, "Quiet hours until 07:00")
        );
        focus.start(None, t0);
        assert_eq!(focus.status(nights, t0, at(9, 23, 0)).label, "Focus is on");
        focus.start(Some(60), t0);
        assert!(focus
            .status(QuietHours::default(), t0, at(9, 15, 0))
            .label
            .starts_with("Focus until "));

        // At 06:30 quiet hours have 30 minutes left.
        focus.start(Some(120), t0);
        assert!(focus
            .status(nights, t0, at(10, 6, 30))
            .label
            .starts_with("Focus until "));
        focus.start(Some(15), t0);
        assert_eq!(
            focus.status(nights, t0, at(10, 6, 30)).label,
            "Quiet hours until 07:00"
        );
    }
}
