//! Chat macros: ten lines the player sets in the macro window (Alt+M) and sends with Alt+1 to Alt+0. A `/` line runs
//! as typed; any other goes out by the chat's send-to group, never as a whisper. Kept in the settings folder's
//! `macros` (`settings_path`), one a line.

use std::path::{Path, PathBuf};

use rustnarok_client::text::Font;

use crate::window::{Chrome, Frame, TITLE_HEIGHT, TitleHit};
use crate::{Layer, contains, offset, screen};

pub const COUNT: usize = 10;

/// What an unset line holds: the commands of emotions 0 to 9, message lines (`/!`, `/?`, `/ho`, ... with English data).
const DEFAULTS: [usize; COUNT] = [544, 545, 546, 547, 549, 550, 551, 552, 553, 554];
/// The longest line, in code-page bytes.
const MOST: usize = 50;
/// Link tags a line may not hold (message 3667 says so instead of sending it).
const TAGS: [&str; 6] = ["<URL>", "<ITEM>", "<TIPBOX>", "<NAVI>", "<ITEML>", "<QUEST>"];

/// Whether a line holds a link tag, which keeps it from being sent.
pub fn has_tag(line: &str) -> bool {
    TAGS.iter().any(|tag| line.contains(tag))
}

pub fn path() -> Option<PathBuf> {
    crate::settings_path("macros")
}

/// The ten lines from `path`: one a line in the file; the defaults without a file, and for lines it doesn't have.
pub fn load(path: Option<&Path>, messages: &[String]) -> [String; COUNT] {
    let text = path.and_then(|path| std::fs::read_to_string(path).ok());
    let lines: Vec<&str> = text.as_deref().map(|text| text.lines().collect()).unwrap_or_default();
    std::array::from_fn(|n| lines.get(n).copied().or_else(|| messages.get(DEFAULTS[n]).map(|line| line.trim())).unwrap_or_default().to_owned())
}

pub fn save(path: Option<&Path>, lines: &[String; COUNT]) {
    let Some(path) = path else { return };
    let text = lines.iter().map(|line| format!("{line}\n")).collect::<String>();
    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, text));
}

// ponytail: ten rows on the window chrome (data.grf has no bitmaps for this window); place it against the real client.
const WIDTH: f32 = 300.0;
const ROW: f32 = 20.0;
const LABEL: f32 = 46.0;
const SIDE: f32 = 7.0;
const HEIGHT: f32 = TITLE_HEIGHT + 6.0 + COUNT as f32 * ROW + 6.0;
const TITLE: usize = 2351;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Hit {
    Title(TitleHit),
    /// A line's field, 0 for Alt+1 to 9 for Alt+0.
    Line(usize),
    Window,
}

/// The macro window: its boxes (the lines as they were when it opened) and which one is being typed in, if one is.
pub struct Window {
    pub editing: Option<usize>,
    boxes: [String; COUNT],
}

impl Window {
    pub fn new(lines: &[String; COUNT]) -> Self {
        Self { editing: None, boxes: lines.clone() }
    }

    /// The window closes: each box with text becomes its line; a box left empty keeps the old line.
    pub fn store(&self, lines: &mut [String; COUNT]) {
        for (line, typed) in lines.iter_mut().zip(&self.boxes) {
            if !typed.is_empty() {
                line.clone_from(typed);
            }
        }
    }

    fn frame() -> Frame {
        let mut frame = Frame::new([((screen()[0] - WIDTH) / 2.0).floor(), ((screen()[1] - HEIGHT) / 2.0).floor()], WIDTH);
        frame.open = true;
        frame
    }

    fn field(line: usize) -> [f32; 2] {
        [SIDE + LABEL, TITLE_HEIGHT + 6.0 + line as f32 * ROW]
    }

    pub fn hit(&self, cursor: [f32; 2]) -> Option<Hit> {
        let frame = Self::frame();
        let local = frame.local(cursor, HEIGHT)?;
        if let Some(hit) = frame.title_hit(local) {
            return Some(Hit::Title(hit));
        }
        let width = WIDTH - SIDE * 2.0 - LABEL;
        Some((0..COUNT).find(|&line| contains(Self::field(line), [width, ROW - 3.0], local)).map_or(Hit::Window, Hit::Line))
    }

    /// Types into the box being edited, up to MOST bytes.
    pub fn type_text(&mut self, text: &str) {
        let Some(line) = self.editing else { return };
        let typed: String = text.chars().filter(|character| !character.is_control()).collect();
        self.put(&format!("{}{typed}", self.boxes[line]));
    }

    /// Replaces the text of the box being edited, if one is (an emotion list click), up to MOST bytes.
    pub fn put(&mut self, text: &str) {
        if let Some(line) = self.editing {
            self.boxes[line] = crate::chat::capped(text, MOST).to_owned();
        }
    }

    pub fn backspace(&mut self) {
        if let Some(line) = self.editing {
            self.boxes[line].pop();
        }
    }

    pub fn draw<'a>(&self, layer: &mut Layer<'a>, chrome: &'a Chrome, font: &Font, messages: &[String], pointer: [f32; 2], caret: bool) {
        let frame = Self::frame();
        frame.draw_title(layer, chrome, messages.get(TITLE).map_or("", String::as_str), pointer);
        layer.sprites.push((&chrome.white, frame.at([0.0, TITLE_HEIGHT]), [WIDTH, HEIGHT - TITLE_HEIGHT]));
        let width = WIDTH - SIDE * 2.0 - LABEL;
        for (n, line) in self.boxes.iter().enumerate() {
            let field = Self::field(n);
            // Alt+1 … Alt+9, Alt+0.
            layer.texts.push((format!("Alt+{}", (n + 1) % 10), frame.at([SIDE, field[1] + 1.0]), [0, 0, 0]));
            layer.sprites.push((&chrome.border, frame.at(offset(field, [-1.0, -1.0])), [width + 2.0, ROW - 1.0]));
            layer.sprites.push((&chrome.white, frame.at(field), [width, ROW - 3.0]));
            let shown = crate::window::fit(font, line, width - 8.0);
            let text = if self.editing == Some(n) && caret { format!("{shown}|") } else { shown };
            layer.texts.push((text, frame.at(offset(field, [3.0, 1.0])), [0, 0, 0]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// English data's emotion commands for the defaults.
    fn english() -> Vec<String> {
        let mut messages = vec![String::new(); 560];
        for (id, line) in (544..=554).zip(["/!", "/?", "/ho", "/lv", "/lv2", "/swt", "/ic", "/an", "/ag", "/$", "/..."]) {
            messages[id] = line.to_owned();
        }
        messages
    }

    #[test]
    fn loads_saves_and_falls_back() {
        let dir = std::env::temp_dir().join(format!("rustnarok-macros-{}", std::process::id()));
        let path = dir.join("macros");
        let _ = std::fs::remove_dir_all(&dir);
        // No file: the emotion defaults.
        let mut lines = load(Some(&path), &english());
        assert_eq!((lines[0].as_str(), lines[4].as_str(), lines[9].as_str()), ("/!", "/swt", "/..."));
        // The defaults are the data's own words.
        let mut korean = english();
        korean[546] = "/기쁨".into();
        assert_eq!(load(None, &korean)[2], "/기쁨");
        lines[9] = "hello macro".into();
        save(Some(&path), &lines);
        assert_eq!(load(Some(&path), &english())[9], "hello macro");
        // A file with fewer lines keeps the defaults for the rest.
        std::fs::write(&path, "/sit\n").unwrap();
        let lines = load(Some(&path), &english());
        assert_eq!((lines[0].as_str(), lines[1].as_str()), ("/sit", "/?"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edits_the_boxes_and_stores_them_on_close() {
        let mut lines = load(None, &english());
        let mut window = Window::new(&lines);
        window.type_text("ignored");
        let at = |line: usize| offset(Window::frame().at(Window::field(line)), [10.0, 5.0]);
        assert_eq!(window.hit(at(3)), Some(Hit::Line(3)));
        window.editing = Some(3);
        window.backspace();
        window.type_text("2\u{8}");
        assert_eq!(window.boxes[3], "/l2");
        // An emotion list click replaces the box being edited, and nothing without one.
        window.put("/ho");
        assert_eq!(window.boxes[3], "/ho");
        // A box emptied keeps its old line; the lines change only when the window closes.
        window.editing = Some(0);
        window.backspace();
        window.backspace();
        window.editing = None;
        window.put("/!");
        assert_eq!(lines[3], "/lv");
        window.store(&mut lines);
        assert_eq!((lines[0].as_str(), lines[3].as_str()), ("/!", "/ho"));
    }

    #[test]
    fn holds_fifty_bytes_and_refuses_link_tags() {
        let mut window = Window::new(&load(None, &english()));
        window.editing = Some(9);
        window.backspace();
        window.backspace();
        window.backspace();
        window.backspace();
        window.type_text(&"a".repeat(60));
        assert_eq!(window.boxes[9].len(), MOST);
        assert!(has_tag("look <ITEML>000001</ITEML>") && has_tag("<NAVI>Geffen<INFO>geffen,120,100</INFO></NAVI>"));
        assert!(!has_tag("<3 hello") && !has_tag("<ITEMLINK>"));
    }
}
