// The main window opens where it was last, at the size it had. Values are logical points.
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Window};

pub const DEFAULT_SIZE: (f64, f64) = (1200.0, 800.0);
pub const MIN_SIZE: (f64, f64) = (480.0, 320.0);
const VERSION: u32 = 1;
// The window counts as reachable while this much of its title bar is on a screen, enough to drag it back.
const TITLE_BAR: f64 = 32.0;
const GRIP: (f64, f64) = (64.0, 16.0);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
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
        }
    }

    // `None` on the first launch: the window keeps its default size and the system places it.
    pub fn placement(&self, screens: &[Frame]) -> Option<Placement> {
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
    } = saved.frame;
    let valid = saved.version == VERSION
        && [x, y, width, height].iter().all(|v| v.is_finite())
        && width > 0.0
        && height > 0.0;
    valid.then_some(saved)
}

fn place(saved: &Saved, screens: &[Frame]) -> Placement {
    let frame = saved.frame;
    let size = (frame.width.max(MIN_SIZE.0), frame.height.max(MIN_SIZE.1));
    let reachable = screens.iter().any(|screen| {
        let across = (frame.x + size.0).min(screen.x + screen.width) - frame.x.max(screen.x);
        let down = (frame.y + TITLE_BAR).min(screen.y + screen.height) - frame.y.max(screen.y);
        across >= GRIP.0 && down >= GRIP.1
    });
    Placement {
        size,
        position: reachable.then_some((frame.x, frame.y)),
        maximized: saved.maximized,
    }
}

pub fn screens(app: &AppHandle) -> Vec<Frame> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let position = monitor.position().to_logical::<f64>(scale);
            let size = monitor.size().to_logical::<f64>(scale);
            Frame {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect()
}

struct Reading {
    // None while maximized, full screen or hidden: the frame from before still counts.
    frame: Option<Frame>,
    maximized: bool,
}

// On every move and resize.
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

    const SCREEN: Frame = Frame {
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
            },
            maximized: false,
        }
    }

    #[test]
    fn reads_only_a_whole_current_file() {
        let good = br#"{"version":1,"x":10.5,"y":40,"width":900,"height":600,"maximized":true}"#;
        let parsed = parse(good).unwrap();
        assert_eq!(parsed.frame, saved(10.5, 40.0, 900.0, 600.0).frame);
        assert!(parsed.maximized);
        assert_eq!(parse(b"garbage"), None);
        assert_eq!(parse(br#"{"version":1,"x":0,"y":0,"width":900}"#), None);
        assert_eq!(
            parse(br#"{"version":2,"x":0,"y":0,"width":900,"height":600,"maximized":false}"#),
            None
        );
        assert_eq!(
            parse(br#"{"version":1,"x":0,"y":0,"width":0,"height":600,"maximized":false}"#),
            None
        );
        assert_eq!(
            parse(br#"{"version":1,"x":1e999,"y":0,"width":900,"height":600,"maximized":false}"#),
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
        assert_eq!(
            place(&saved(100.0, 50.0, 1000.0, 700.0), &[]).position,
            None
        );
    }

    #[test]
    fn finds_a_second_screen() {
        let left = Frame {
            x: -1920.0,
            y: -200.0,
            width: 1920.0,
            height: 1080.0,
        };
        let placement = place(&saved(-1500.0, -100.0, 1000.0, 700.0), &[SCREEN, left]);
        assert_eq!(placement.position, Some((-1500.0, -100.0)));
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
