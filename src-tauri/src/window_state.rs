// The main window opens where it was last, at the size it had.
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Window};

pub const DEFAULT_SIZE: (f64, f64) = (1200.0, 800.0);
pub const MIN_SIZE: (f64, f64) = (480.0, 320.0);
const VERSION: u32 = 1;
// The window counts as reachable while this much of its title bar is on a screen, enough to drag it back.
const TITLE_BAR: f64 = 32.0;
const GRIP: (f64, f64) = (64.0, 16.0);
const SETTLE: Duration = Duration::from_millis(250);

// Logical points, with the scale factor of the screen the window was on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

// A screen in the units the system places windows in: points on macOS, pixels elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Saved {
    version: u32,
    #[serde(flatten)]
    frame: Frame,
    maximized: bool,
}

#[derive(Debug, PartialEq)]
pub struct Placement {
    pub size: (f64, f64),
    // None: the window opens centered.
    pub position: Option<(f64, f64)>,
    pub scale: f64,
    pub maximized: bool,
}

#[derive(Default)]
struct Current {
    frame: Option<Frame>,
    maximized: bool,
    dirty: bool,
}

pub struct WindowState {
    path: PathBuf,
    saved: Option<Saved>,
    current: Mutex<Current>,
    pending: AtomicBool,
}

impl WindowState {
    pub fn load(path: PathBuf) -> Self {
        let saved = match fs::read(&path) {
            Ok(bytes) => {
                let saved = parse(&bytes);
                if saved.is_none() {
                    eprintln!("window state unreadable, using the default size");
                }
                saved
            }
            Err(_) => None,
        };
        Self {
            path,
            saved,
            current: Mutex::default(),
            pending: AtomicBool::new(false),
        }
    }

    // `None` on the first launch: the window keeps its default size and the system places it.
    pub fn placement(&self, screens: &[Screen]) -> Option<Placement> {
        self.saved.map(|saved| place(&saved, screens))
    }
}

fn parse(bytes: &[u8]) -> Option<Saved> {
    let saved: Saved = serde_json::from_slice(bytes).ok()?;
    let Frame {
        x,
        y,
        width,
        height,
        scale,
    } = saved.frame;
    let valid = saved.version == VERSION
        && [x, y, width, height, scale].iter().all(|v| v.is_finite())
        && width > 0.0
        && height > 0.0
        && scale > 0.0;
    valid.then_some(saved)
}

fn place(saved: &Saved, screens: &[Screen]) -> Placement {
    let frame = saved.frame;
    let size = (frame.width.max(MIN_SIZE.0), frame.height.max(MIN_SIZE.1));
    let unit = if cfg!(target_os = "macos") {
        1.0
    } else {
        frame.scale
    };
    let (left, top, width) = (frame.x * unit, frame.y * unit, size.0 * unit);
    // macOS sometimes lists no screens this early in a launch: that says nothing about the frame.
    let reachable = screens.is_empty()
        || screens.iter().any(|screen| {
            let across = (left + width).min(screen.x + screen.width) - left.max(screen.x);
            let down = (top + TITLE_BAR * unit).min(screen.y + screen.height) - top.max(screen.y);
            across >= GRIP.0 * unit && down >= GRIP.1 * unit
        });
    Placement {
        size,
        position: reachable.then_some((frame.x, frame.y)),
        scale: frame.scale,
        maximized: saved.maximized,
    }
}

pub fn screens(app: &AppHandle) -> Vec<Screen> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| {
            let unit = if cfg!(target_os = "macos") {
                monitor.scale_factor()
            } else {
                1.0
            };
            let position = monitor.position().to_logical::<f64>(unit);
            let size = monitor.size().to_logical::<f64>(unit);
            Screen {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect()
}

// tao on Windows turns a logical position into pixels with the scale of whichever screen it picks,
// which is the wrong screen when screens differ in scale, so the frame is set again in pixels.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn place_in_pixels(window: &Window, placement: &Placement) -> tauri::Result<()> {
    let Some((x, y)) = placement.position else {
        return Ok(());
    };
    let scale = placement.scale;
    let position = PhysicalPosition::new((x * scale).round() as i32, (y * scale).round() as i32);
    if window.outer_position()? != position {
        window.set_position(position)?;
        window.set_size(PhysicalSize::new(
            (placement.size.0 * scale).round() as u32,
            (placement.size.1 * scale).round() as u32,
        ))?;
    }
    Ok(())
}

struct Reading {
    // None while maximized, full screen or hidden: the frame from before still counts.
    frame: Option<Frame>,
    maximized: bool,
}

// tao on Windows sends Moved before it marks a window maximized, so moves and resizes are read
// once the system is done with them.
pub fn track_soon(window: &Window) {
    if window
        .state::<WindowState>()
        .pending
        .swap(true, Ordering::AcqRel)
    {
        return;
    }
    let window = window.clone();
    thread::spawn(move || {
        thread::sleep(SETTLE);
        let main = window.clone();
        let _ = window.run_on_main_thread(move || {
            main.state::<WindowState>()
                .pending
                .store(false, Ordering::Release);
            track(&main);
        });
    });
}

pub fn track(window: &Window) {
    let Ok(Some(reading)) = read(window) else {
        return;
    };
    let state = window.state::<WindowState>();
    let mut current = state.current.lock().unwrap();
    let frame = reading.frame.or(current.frame);
    if current.frame != frame || current.maximized != reading.maximized {
        current.frame = frame;
        current.maximized = reading.maximized;
        current.dirty = true;
    }
}

// None while minimized, when the maximized flag cannot be trusted either.
fn read(window: &Window) -> tauri::Result<Option<Reading>> {
    if window.is_minimized()? {
        return Ok(None);
    }
    let maximized = window.is_maximized()?;
    if maximized || window.is_fullscreen()? || !window.is_visible()? {
        return Ok(Some(Reading {
            frame: None,
            maximized,
        }));
    }
    let scale = window.scale_factor()?;
    let position = window.outer_position()?.to_logical::<f64>(scale);
    let size = window.inner_size()?.to_logical::<f64>(scale);
    Ok(Some(Reading {
        frame: Some(Frame {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
            scale,
        }),
        maximized,
    }))
}

pub fn save(app: &AppHandle) {
    let Some(state) = app.try_state::<WindowState>() else {
        return;
    };
    let mut current = state.current.lock().unwrap();
    let Some(frame) = current.frame.filter(|_| current.dirty) else {
        return;
    };
    let saved = Saved {
        version: VERSION,
        frame,
        maximized: current.maximized,
    };
    match write_atomic(&state.path, &saved) {
        Ok(()) => current.dirty = false,
        Err(e) => eprintln!("could not save the window size: {e}"),
    }
}

fn write_atomic(path: &Path, saved: &Saved) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(saved)?)?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Screen = Screen {
        x: 0.0,
        y: 0.0,
        width: 1512.0,
        height: 982.0,
    };

    fn saved(x: f64, y: f64, width: f64, height: f64) -> Saved {
        Saved {
            version: VERSION,
            frame: Frame {
                x,
                y,
                width,
                height,
                scale: 1.0,
            },
            maximized: false,
        }
    }

    #[test]
    fn reads_only_a_whole_current_file() {
        let good =
            br#"{"version":1,"x":10.5,"y":40,"width":900,"height":600,"scale":1,"maximized":true}"#;
        let parsed = parse(good).unwrap();
        assert_eq!(parsed.frame, saved(10.5, 40.0, 900.0, 600.0).frame);
        assert!(parsed.maximized);
        assert_eq!(parse(b"garbage"), None);
        assert_eq!(parse(br#"{"version":1,"x":0,"y":0,"width":900}"#), None);
        assert_eq!(
            parse(br#"{"version":2,"x":0,"y":0,"width":900,"height":600,"scale":1,"maximized":false}"#),
            None
        );
        assert_eq!(
            parse(
                br#"{"version":1,"x":0,"y":0,"width":0,"height":600,"scale":1,"maximized":false}"#
            ),
            None
        );
        assert_eq!(
            parse(br#"{"version":1,"x":1e999,"y":0,"width":900,"height":600,"scale":1,"maximized":false}"#),
            None
        );
        assert_eq!(
            parse(br#"{"version":1,"x":0,"y":0,"width":900,"height":600,"scale":0,"maximized":false}"#),
            None
        );
        assert_eq!(
            parse(br#"{"version":1,"x":0,"y":0,"width":900,"height":600,"maximized":false}"#),
            None
        );
    }

    #[test]
    fn keeps_a_reachable_frame() {
        let placement = place(&saved(100.0, 50.0, 1000.0, 700.0), &[SCREEN]);
        assert_eq!(
            placement,
            Placement {
                size: (1000.0, 700.0),
                position: Some((100.0, 50.0)),
                scale: 1.0,
                maximized: false,
            }
        );
    }

    #[test]
    fn keeps_a_frame_whose_border_pokes_above_the_screen() {
        let placement = place(&saved(-7.0, -7.0, 760.0, 900.0), &[SCREEN]);
        assert_eq!(placement.position, Some((-7.0, -7.0)));
    }

    #[test]
    fn grows_a_frame_below_the_minimum() {
        let placement = place(&saved(100.0, 50.0, 100.0, 50.0), &[SCREEN]);
        assert_eq!(placement.size, MIN_SIZE);
    }

    #[test]
    fn drops_the_position_when_the_title_bar_is_off_screen() {
        // A monitor that was unplugged, a title bar above or below every screen, a sliver at the edge.
        for (x, y) in [
            (99999.0, 50.0),
            (100.0, -500.0),
            (100.0, 975.0),
            (1460.0, 50.0),
        ] {
            let placement = place(&saved(x, y, 1000.0, 700.0), &[SCREEN]);
            assert_eq!(placement.position, None, "at {x},{y}");
        }
    }

    #[test]
    fn keeps_the_position_when_no_screen_is_listed() {
        assert_eq!(
            place(&saved(100.0, 50.0, 1000.0, 700.0), &[]).position,
            Some((100.0, 50.0))
        );
    }

    #[test]
    fn finds_a_second_screen() {
        let left = Screen {
            x: -1920.0,
            y: -200.0,
            width: 1920.0,
            height: 1080.0,
        };
        let placement = place(&saved(-1500.0, -100.0, 1000.0, 700.0), &[SCREEN, left]);
        assert_eq!(placement.position, Some((-1500.0, -100.0)));
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn checks_screens_in_pixels_off_macos() {
        // A 150% laptop screen right of a 100% one: 1300 points at 150% is pixel 1950, on the laptop.
        let external = Screen {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let laptop = Screen {
            x: 1920.0,
            y: 0.0,
            width: 2880.0,
            height: 1800.0,
        };
        let mut on_laptop = saved(1300.0, 100.0, 1000.0, 700.0);
        on_laptop.frame.scale = 1.5;
        assert_eq!(
            place(&on_laptop, &[external, laptop]).position,
            Some((1300.0, 100.0))
        );
        assert_eq!(place(&on_laptop, &[external]).position, None);
    }

    #[test]
    fn saves_atomically_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("ribox-window-{}", uuid::Uuid::new_v4()));
        let path = dir.join("window.json");
        let state = saved(12.0, 34.0, 1100.0, 750.0);
        write_atomic(&path, &state).unwrap();
        assert_eq!(parse(&fs::read(&path).unwrap()), Some(state));
        assert!(!path.with_extension("json.tmp").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
