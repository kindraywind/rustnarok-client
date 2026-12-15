//! The game window's place on the desktop, kept between runs in the settings file `window`: where it was, how large,
//! whether it was maximised, and the display it was on. A display unplugged or moved since doesn't lose the window: it
//! opens centred on its display if that's still there, else where the system puts it. Full screen is the graphics
//! settings' switch, which follows the window whichever way it went full screen (`App::window_changed`).

use std::time::{Duration, Instant};

use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, Position};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowAttributes};

/// The window's size at first, in logical pixels: the classic 1024×768 canvas.
pub const DEFAULT_SIZE: [u32; 2] = [1024, 768];
/// The smallest the window may be.
pub const MIN_SIZE: [u32; 2] = [512, 384];
/// The largest saved side taken back, so a file edited by hand can't ask for a window too big to make.
const MAX_SIDE: u32 = 16384;
/// How long the window must hold still before its place is written: a drag moves it every frame.
const SAVE_AFTER: Duration = Duration::from_secs(1);
/// How much of the title bar must lie on a display for a saved position to be used, in the desktop's units: enough to
/// grab it by.
const GRIP: [i32; 2] = [64, 24];
/// How far above a display's top a frame may begin and still be on it.
const TOP_SLACK: i32 = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// The frame's top-left corner in the desktop's units (`desktop_scale`); none where the system doesn't say (Wayland).
    pub position: Option<[i32; 2]>,
    /// The drawing area in logical pixels: the canvas, as large on a display of another scale.
    pub size: [u32; 2],
    pub maximized: bool,
    /// The name of the display the window was on, empty when unknown.
    pub monitor: String,
}

impl Default for Place {
    fn default() -> Self {
        Self { position: None, size: DEFAULT_SIZE, maximized: false, monitor: String::new() }
    }
}

impl Place {
    /// From the settings file: width, height, maximised (1 or 0) and, where known, x and y on the first line; the
    /// display's name on the second. Anything else is no place.
    fn parse(text: &str) -> Option<Self> {
        let (numbers, monitor) = text.split_once('\n').unwrap_or((text, ""));
        let values: Vec<i32> = numbers.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?;
        let (width, height, maximized, position) = match values[..] {
            [width, height, maximized] => (width, height, maximized, None),
            [width, height, maximized, x, y] => (width, height, maximized, Some([x, y])),
            _ => return None,
        };
        let side = |value: i32, min: u32| u32::try_from(value).ok().map(|value| value.clamp(min, MAX_SIDE));
        let size = [side(width, MIN_SIZE[0])?, side(height, MIN_SIZE[1])?];
        Some(Self { position, size, maximized: maximized == 1, monitor: monitor.trim().to_owned() })
    }

    fn text(&self) -> String {
        let [width, height] = self.size;
        let position = self.position.map_or(String::new(), |[x, y]| format!(" {x} {y}"));
        format!("{width} {height} {}{position}\n{}", u8::from(self.maximized), self.monitor)
    }

    /// `attributes` with this place on the displays there are now (`placed`), full screen on its display when
    /// `fullscreen`.
    pub fn apply(&self, attributes: WindowAttributes, monitors: impl Iterator<Item = MonitorHandle>, fullscreen: bool) -> WindowAttributes {
        let monitors: Vec<MonitorHandle> = monitors.collect();
        let screens: Vec<Screen> = monitors.iter().map(Screen::of).collect();
        let placed = placed(self, &screens, fullscreen);
        let [width, height] = placed.size;
        let mut attributes = attributes.with_inner_size(LogicalSize::new(width, height)).with_maximized(self.maximized);
        if let Some(position) = placed.position {
            attributes = attributes.with_position(desktop_position(position));
        }
        let monitor = placed.screen.map(|index| monitors[index].clone());
        attributes.with_fullscreen(fullscreen.then_some(Fullscreen::Borderless(monitor)))
    }
}

/// Physical pixels per unit of the desktop's coordinates on a display of `scale`: a Mac lays its displays out in points,
/// the others in pixels.
fn desktop_scale(scale: f64) -> f64 {
    if cfg!(target_os = "macos") { scale } else { 1.0 }
}

/// A point in the desktop's units, as winit takes it.
fn desktop_position([x, y]: [i32; 2]) -> Position {
    if cfg!(target_os = "macos") { LogicalPosition::new(x, y).into() } else { PhysicalPosition::new(x, y).into() }
}

/// A display, as placing the window needs it.
#[derive(Clone, Debug)]
struct Screen {
    name: String,
    /// Left, top, width and height in the desktop's units.
    rect: [i32; 4],
    /// Physical pixels per logical pixel.
    scale: f64,
}

impl Screen {
    fn of(monitor: &MonitorHandle) -> Self {
        let scale = monitor.scale_factor();
        let (position, size) = (monitor.position(), monitor.size());
        let unit = |pixels: f64| (pixels / desktop_scale(scale)).round() as i32;
        let rect = [unit(position.x.into()), unit(position.y.into()), unit(size.width.into()), unit(size.height.into())];
        Self { name: monitor.name().unwrap_or_default(), rect, scale }
    }

    /// A drawing area of `size` logical pixels, in the desktop's units on this display.
    fn units(&self, size: [u32; 2]) -> [i32; 2] {
        size.map(|side| (f64::from(side) * self.scale / desktop_scale(self.scale)).round() as i32)
    }

    /// Whether a frame beginning at `position`, `size` logical pixels inside, has enough of its title bar on this display
    /// to grab.
    fn holds(&self, [x, y]: [i32; 2], size: [u32; 2]) -> bool {
        let [left, top, width, height] = self.rect;
        // Saturating: a file edited by hand may hold any position.
        let overlap = x.saturating_add(self.units(size)[0]).min(left + width) - x.max(left);
        overlap >= GRIP[0] && y >= top - TOP_SLACK && y.saturating_add(GRIP[1]) <= top + height
    }

    /// A window of `size` (shrunk to fit, if it must) in this display's middle.
    fn centred(&self, size: [u32; 2]) -> Placed {
        let [left, top, width, height] = self.rect;
        // The display in logical pixels, less a tenth for the frame and the task bar.
        let room = [width, height].map(|side| (f64::from(side) * desktop_scale(self.scale) / self.scale * 0.9) as u32);
        let size = [0, 1].map(|axis| size[axis].min(room[axis]).max(MIN_SIZE[axis]));
        let [frame_width, frame_height] = self.units(size);
        Placed { position: Some([left + (width - frame_width).max(0) / 2, top + (height - frame_height).max(0) / 2]), size, screen: None }
    }
}

/// Where the window opens, how large, and on which of the displays it goes full screen.
#[derive(Debug, PartialEq)]
struct Placed {
    position: Option<[i32; 2]>,
    size: [u32; 2],
    screen: Option<usize>,
}

/// The place `place` is on the displays there are now: its own position while its title bar is on one of them. Off them,
/// it's centred on its display (by name) if that's still there, else where the system puts it. A window maximised or
/// full screen on another display than its position (moved there that way, its size to go back to still on the first)
/// is centred on that display too.
fn placed(place: &Place, screens: &[Screen], fullscreen: bool) -> Placed {
    let named = screens.iter().position(|screen| !place.monitor.is_empty() && screen.name == place.monitor);
    let holding = place.position.and_then(|position| screens.iter().position(|screen| screen.holds(position, place.size)));
    let whole = place.maximized || fullscreen;
    match (holding, named) {
        (Some(on), Some(named)) if whole && screens[on].name != screens[named].name => Placed { screen: Some(named), ..screens[named].centred(place.size) },
        // Two displays of one model share a name (on a Mac): the one it's on, when that's the name.
        (Some(on), named) => {
            let screen = if screens[on].name == place.monitor { on } else { named.unwrap_or(on) };
            Placed { position: place.position, size: place.size, screen: Some(screen) }
        }
        (None, Some(named)) => Placed { screen: Some(named), ..screens[named].centred(place.size) },
        (None, None) => Placed { position: None, size: place.size, screen: None },
    }
}

fn path() -> Option<std::path::PathBuf> {
    crate::settings_path("window")
}

/// The window's place as this run keeps it: noted as the window changes, written once it holds still and at exit.
pub struct Kept {
    pub place: Place,
    changed: Option<Instant>,
    /// The window moved or changed size since it was last looked at.
    touched: bool,
    on: bool,
}

impl Kept {
    /// The saved place when `on` (a player's client: `crate::keeps_windows`, and no size from the dev switch
    /// `RUSTNAROK_CLIENT_WINDOW`), else the first one.
    pub fn load(on: bool) -> Self {
        let saved = path().filter(|_| on).and_then(|path| std::fs::read_to_string(path).ok());
        Self { place: saved.as_deref().and_then(Place::parse).unwrap_or_default(), changed: None, touched: false, on }
    }

    /// The window moved or changed size. It's looked at once the events in hand are through (`touched`): winit on Windows
    /// marks a window maximised only after the move that maximises it, whose place would pass for the size to go back to.
    pub fn touch(&mut self) {
        self.touched = true;
    }

    /// Whether the window moved or changed size since this was last asked.
    pub fn touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// Notes where `window` is now. Its position and size count only while it's neither maximised, full screen nor
    /// minimised: they're what it goes back to.
    pub fn observe(&mut self, window: &Window, now: Instant) {
        if !self.on || window.is_minimized() == Some(true) {
            return;
        }
        let mut place = self.place.clone();
        place.maximized = window.is_maximized();
        if let Some(name) = window.current_monitor().and_then(|monitor| monitor.name()) {
            place.monitor = name;
        }
        if !place.maximized && window.fullscreen().is_none() {
            let scale = window.scale_factor();
            let size = window.inner_size().to_logical::<f64>(scale);
            place.size = [size.width, size.height].map(|side| side.round() as u32);
            place.size = [0, 1].map(|axis| place.size[axis].max(MIN_SIZE[axis]));
            // Where `with_position` puts it back: the frame's corner, but on a Mac the drawing area's (winit's docs), else
            // the window opens a title bar higher each run.
            let position = if cfg!(target_os = "macos") { window.inner_position() } else { window.outer_position() };
            place.position = position.ok().map(|position| [position.x, position.y].map(|at| (f64::from(at) / desktop_scale(scale)).round() as i32));
        }
        if place != self.place {
            self.place = place;
            self.changed = Some(now);
        }
    }

    /// Writes the place once it has held still `SAVE_AFTER`.
    pub fn settle(&mut self, now: Instant) {
        if self.changed.is_some_and(|at| now.saturating_duration_since(at) >= SAVE_AFTER) {
            self.save();
        }
    }

    /// Writes a change not written yet.
    pub fn save(&mut self) {
        if self.changed.take().is_some()
            && let Some(path) = path()
        {
            let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, self.place.text()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A display of `scale` at `rect`, in pixels.
    fn screen(name: &str, [left, top, width, height]: [i32; 4], scale: f64) -> Screen {
        let unit = |pixels: i32| (f64::from(pixels) / desktop_scale(scale)).round() as i32;
        Screen { name: name.into(), rect: [unit(left), unit(top), unit(width), unit(height)], scale }
    }

    fn place(position: Option<[i32; 2]>, maximized: bool, monitor: &str) -> Place {
        Place { position, size: [1280, 960], maximized, monitor: monitor.into() }
    }

    #[test]
    fn a_place_reads_back_as_written() {
        for place in [place(Some([-1913, 120]), true, r"\\.\DISPLAY2"), place(None, false, ""), Place::default()] {
            assert_eq!(Place::parse(&place.text()), Some(place));
        }
        // A Windows editor's line end, and a size below the smallest the window can be.
        let read = Place::parse("200 100 0 5 6\r\nDELL U2720Q\r\n").unwrap();
        assert_eq!(read, Place { position: Some([5, 6]), size: MIN_SIZE, maximized: false, monitor: "DELL U2720Q".into() });
        for broken in ["", "1024", "1024 768 0 5", "1024 768 x", "-1 768 0"] {
            assert_eq!(Place::parse(broken), None, "{broken:?}");
        }
    }

    #[test]
    fn a_place_on_its_display_stays() {
        let screens = [screen("main", [0, 0, 1920, 1080], 1.0), screen("side", [1920, 0, 2560, 1440], 1.0)];
        // On the second display, maximised there or not; full screen on it.
        let on_side = place(Some([2000, 50]), false, "side");
        assert_eq!(placed(&on_side, &screens, false), Placed { position: Some([2000, 50]), size: [1280, 960], screen: Some(1) });
        assert_eq!(placed(&place(Some([2000, 50]), true, "side"), &screens, true).position, Some([2000, 50]));
        // Mostly off the left edge with a grip of its title bar left; just above the top, as Windows' frames begin.
        assert_eq!(placed(&place(Some([-1200, -8]), false, "main"), &screens, false).position, Some([-1200, -8]));
        // Across two displays, named by the one with more of it: kept as it is.
        assert_eq!(placed(&place(Some([1500, 50]), false, "side"), &screens, false).position, Some([1500, 50]));
    }

    #[test]
    fn a_place_off_the_displays_comes_back() {
        let screens = [screen("main", [0, 0, 1920, 1080], 1.0)];
        // Its display unplugged: where the system puts it.
        let gone = place(Some([2000, 50]), false, "side");
        assert_eq!(placed(&gone, &screens, false), Placed { position: None, size: [1280, 960], screen: None });
        // Its display moved: centred on it.
        let moved = place(Some([5000, 50]), false, "main");
        assert_eq!(placed(&moved, &screens, false), Placed { position: Some([320, 60]), size: [1280, 960], screen: Some(0) });
        // Only the title bar's corner on it, or the title bar under its bottom.
        assert_eq!(placed(&place(Some([-1250, 50]), false, "main"), &screens, false).position, Some([320, 60]));
        assert_eq!(placed(&place(Some([100, 1070]), false, "main"), &screens, false).position, Some([320, 60]));
        // Too large for the display it's centred on: shrunk to fit.
        let big = Place { size: [3000, 2000], ..moved };
        assert_eq!(placed(&big, &screens, false), Placed { position: Some([96, 54]), size: [1728, 972], screen: Some(0) });
    }

    #[test]
    fn a_window_maximised_on_another_display_opens_there() {
        let screens = [screen("main", [0, 0, 1920, 1080], 1.0), screen("side", [1920, 0, 2560, 1440], 1.0)];
        // Maximised, then moved to the second display that way: its size to go back to is still on the first.
        let moved = place(Some([100, 50]), true, "side");
        assert_eq!(placed(&moved, &screens, false), Placed { position: Some([2560, 240]), size: [1280, 960], screen: Some(1) });
        // Full screen the same.
        assert_eq!(placed(&place(Some([100, 50]), false, "side"), &screens, true).screen, Some(1));
        // A window as it is, across the two, isn't moved.
        assert_eq!(placed(&place(Some([100, 50]), false, "side"), &screens, false).position, Some([100, 50]));
        // Two displays of one model, one name: full screen on the one it's on, not the first.
        let twins = [screen("twin", [0, 0, 1920, 1080], 1.0), screen("twin", [1920, 0, 1920, 1080], 1.0)];
        assert_eq!(placed(&place(Some([2000, 50]), false, "twin"), &twins, true).screen, Some(1));
    }

    #[test]
    fn a_position_edited_out_of_range_comes_back() {
        let screens = [screen("main", [0, 0, 1920, 1080], 1.0)];
        let far = Place::parse("1280 960 0 2147483647 2147483647\nmain").unwrap();
        assert_eq!(placed(&far, &screens, false).position, Some([320, 60]));
    }

    #[test]
    fn sizes_are_logical_on_a_scaled_display() {
        // At 150%, 1280×960 logical pixels are 1920×1440 pixels; on a Mac, the desktop counts in points.
        let screens = [screen("main", [0, 0, 3840, 2160], 1.5)];
        let centred = placed(&place(None, false, "main"), &screens, false);
        let [left, top, width, height] = screens[0].rect;
        let [frame_width, frame_height] = screens[0].units([1280, 960]);
        assert_eq!(centred.position, Some([left + (width - frame_width) / 2, top + (height - frame_height) / 2]));
        assert_eq!(centred.size, [1280, 960]);
        assert_eq!(screens[0].units([1280, 960]), if cfg!(target_os = "macos") { [1280, 960] } else { [1920, 1440] });
    }
}
