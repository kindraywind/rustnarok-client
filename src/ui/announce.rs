//! The announcement bar: server broadcasts in boxes across the top of the screen, as well as in the chat, and under
//! them the chat lines it also shows (an administrator's whisper); three of each at most, each for 20 seconds.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use rustnarok_client::text::Font;

use crate::links::{self, ItemLink};
use crate::render::{Gpu, Texture};
use crate::{Layer, overhead, screen};

/// The bar's top, below the top of the screen.
const TOP: f32 = 51.0;
const LASTS: Duration = Duration::from_secs(20);
const MOST: usize = 3;
/// Wrapped at this many bytes a line (EUC-KR, as the client counts).
const LINE_BYTES: usize = 72;
/// Text starts `INSET` in and `LINE_GAP` down inside its box; lines are the text's height plus `LINE_GAP` apart, and
/// `LINE_GAP` is left under the last; messages are `MESSAGE_GAP` apart.
const INSET: f32 = 6.0;
const LINE_GAP: f32 = 4.0;
const MESSAGE_GAP: f32 = 10.0;
/// The chat lines' boxes start this much further down once a broadcast has come (the broadcasts' list stays, empty or
/// not).
const GROUP_GAP: f32 = 7.0;
/// The chat lines' colour.
const CHAT_LINE_COLOR: [u8; 3] = [255, 255, 0];
pub const SIZE: u16 = 12;
/// Each box: black at a quarter opacity inside a 1 px grey border with cut corners. Its text has a black shadow 1 px
/// right and down.
const FILL: [u8; 4] = [0, 0, 0, 0x40];
const EDGE: [u8; 4] = [0x5C, 0x5C, 0x5C, 0xFF];

struct Announcement {
    /// Broadcasts (0) or chat lines (1).
    group: usize,
    text: String,
    color: [u8; 3],
    size: u16,
    at: Instant,
    /// Its lines as the last frame drew them, each in black (the shadow) and in its color.
    lines: Option<Vec<[Texture; 2]>>,
}

#[derive(Default)]
pub struct Bar {
    messages: VecDeque<Announcement>,
    /// Which groups have had a message.
    groups: [bool; 2],
    /// The fill and the border.
    background: Option<[Texture; 2]>,
}

/// `text` cut into lines of at most `LINE_BYTES` bytes in the data's code page (2 for a Hangul letter), whole letters.
pub fn wrap(text: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut bytes = 0;
    for character in text.chars() {
        let width = rustnarok_client::net::text_bytes(character);
        if bytes + width > LINE_BYTES {
            lines.push(String::new());
            bytes = 0;
        }
        lines.last_mut().unwrap().push(character);
        bytes += width;
    }
    lines
}

impl Bar {
    /// A broadcast: the oldest broadcast goes when there are already three.
    pub fn push(&mut self, text: String, color: [u8; 3], size: u16, now: Instant) {
        self.add(Announcement { group: 0, text, color, size, at: now, lines: None });
    }

    /// A chat line the bar also shows, in yellow: the oldest such line goes when there are already three.
    pub fn push_chat_line(&mut self, text: String, now: Instant) {
        self.add(Announcement { group: 1, text, color: CHAT_LINE_COLOR, size: SIZE, at: now, lines: None });
    }

    fn add(&mut self, message: Announcement) {
        let group = message.group;
        if self.messages.iter().filter(|message| message.group == group).count() == MOST {
            let oldest = self.messages.iter().position(|message| message.group == group);
            oldest.and_then(|at| self.messages.remove(at));
        }
        self.groups[group] = true;
        self.messages.push_back(message);
    }

    /// Takes off the messages whose time is up.
    pub fn expire(&mut self, now: Instant) {
        self.messages.retain(|message| now.saturating_duration_since(message.at) < LASTS);
    }

    /// The texts showing, oldest first.
    pub fn texts(&self) -> Vec<String> {
        self.messages.iter().map(|message| message.text.clone()).collect()
    }

    /// The announcements showing: text, color, and size, oldest first.
    #[cfg(test)]
    pub fn entries(&self) -> Vec<(&str, [u8; 3], u16)> {
        self.messages.iter().map(|message| (message.text.as_str(), message.color, message.size)).collect()
    }

    /// The lines' textures for this frame: the UI's text, at the screen's own pixel size (and so as sharp as the chat's
    /// on a scaled canvas), kept by `gpu` between frames. Links show as their words (`words`), items named by `name_of`.
    pub fn prepare(&mut self, gpu: &Gpu, font: &Font, name_of: &dyn Fn(&ItemLink) -> String) {
        self.background.get_or_insert_with(|| [gpu.solid(FILL), gpu.solid(EDGE)]);
        for message in &mut self.messages {
            let (color, size) = (message.color, f32::from(message.size));
            let lines = wrap(&words(&message.text, name_of)).into_iter().map(|line| [[0; 3], color].map(|color| gpu.text_sized(font, &line, color, size)));
            message.lines = Some(lines.collect());
        }
    }

    pub fn draw<'a>(&'a self, layer: &mut Layer<'a>) {
        let Some([fill, edge]) = &self.background else { return };
        let mut top = TOP;
        let groups = (0..self.groups.len()).filter(|group| self.groups[*group]);
        let messages = groups.flat_map(|group| self.messages.iter().filter(move |message| message.group == group).map(Some).chain([None]));
        for message in messages {
            let Some(message) = message else {
                top += GROUP_GAP;
                continue;
            };
            let Some(lines) = &message.lines else { continue };
            let [width, height] = box_size(&lines.iter().map(|[_, line]| line.size).collect::<Vec<_>>());
            let left = ((screen()[0] - width) / 2.0).floor();
            layer.sprites.push((fill, [left + 1.0, top + 1.0], [width - 2.0, height - 2.0]));
            for (at, size) in overhead::border([width, height]) {
                layer.sprites.push((edge, [left + at[0], top + at[1]], size));
            }
            let mut y = top + LINE_GAP;
            for [shadow, line] in lines {
                layer.sprites.push((shadow, [left + INSET + 1.0, y + 1.0], shadow.size));
                layer.sprites.push((line, [left + INSET, y], line.size));
                y += line.size[1] + LINE_GAP;
            }
            top += height + MESSAGE_GAP;
        }
    }
}

/// A line as the bar shows it: its item links (`<ITEML>`) as the item's words and its shared places (`<NAVIL>`) as
/// "<map x,y>"; other tags stay as they came.
// ponytail: every such link becomes words. The game turns only the first shared place or two of a line into words, and
// none in a whisper's "[ name ] : text" line that holds no item link.
pub fn words(text: &str, name_of: &dyn Fn(&ItemLink) -> String) -> String {
    links::split(&links::mark_only(text, name_of, &["ITEML", "NAVIL"])).0
}

/// A box around lines of these sizes: the widest and `INSET` each side, the lines and `LINE_GAP` above each and under
/// the last.
fn box_size(lines: &[[f32; 2]]) -> [f32; 2] {
    let width = lines.iter().map(|line| line[0]).fold(0.0, f32::max) + 2.0 * INSET;
    [width, lines.iter().map(|line| line[1] + LINE_GAP).sum::<f32>() + LINE_GAP]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_lines_4_px_down_and_6_in() {
        assert_eq!(box_size(&[[100.0, 15.0]]), [112.0, 23.0]);
        assert_eq!(box_size(&[[100.0, 15.0], [80.0, 15.0]]), [112.0, 42.0]);
    }

    #[test]
    fn shows_item_links_and_places_as_their_words() {
        let name_of = |item: &ItemLink| format!("Item {}", item.id);
        assert_eq!(words("see <ITEML>00000085</ITEML> at <NAVIL>payon2a3b</NAVIL>!", &name_of), "see Item 501 at <payon 134,197>!");
        // A place with no cell.
        assert_eq!(words("<NAVIL>payong8g8</NAVIL>", &name_of), "<payon>");
        // Other tags, and text with none, stay as they came.
        let web = "<URL>site<INFO>http://example.test</INFO></URL> and <ITEM>Apple<INFO>512</INFO></ITEM>";
        assert_eq!(words(web, &name_of), web);
        assert_eq!(words("plain < text >", &name_of), "plain < text >");
    }

    #[test]
    fn wraps_at_72_bytes() {
        let lines = wrap(&"x".repeat(150));
        assert_eq!(lines.iter().map(String::len).collect::<Vec<_>>(), [72, 72, 6]);
        // Hangul counts two bytes a letter.
        assert_eq!(wrap(&"가".repeat(40)).iter().map(|line| line.chars().count()).collect::<Vec<_>>(), [36, 4]);
        assert_eq!(wrap("Hello"), ["Hello"]);
    }

    #[test]
    fn keeps_the_newest_three_for_20_seconds() {
        let mut bar = Bar::default();
        let now = Instant::now();
        for (n, text) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
            bar.push(text.into(), [255, 255, 0], SIZE, now + Duration::from_secs(n as u64));
        }
        assert_eq!(bar.texts(), ["Two", "Three", "Four"]);
        bar.expire(now + Duration::from_millis(21_500));
        assert_eq!(bar.texts(), ["Three", "Four"], "Two came at 1 s");
        bar.expire(now + Duration::from_secs(24));
        assert!(bar.texts().is_empty());
    }

    #[test]
    fn keeps_three_chat_lines_beside_three_broadcasts() {
        let mut bar = Bar::default();
        let now = Instant::now();
        bar.push("broadcast".into(), [255, 255, 0], SIZE, now);
        for text in ["One", "Two", "Three", "Four"] {
            bar.push_chat_line(text.into(), now);
        }
        // A fourth chat line takes the oldest chat line's place, never a broadcast's; and the other way round.
        assert_eq!(bar.texts(), ["broadcast", "Two", "Three", "Four"]);
        for text in ["b2", "b3", "b4"] {
            bar.push(text.into(), [255, 255, 0], SIZE, now);
        }
        assert_eq!(bar.texts(), ["Two", "Three", "Four", "b2", "b3", "b4"]);
        assert_eq!(bar.entries()[0], ("Two", [255, 255, 0], SIZE));
        assert_eq!(bar.groups, [true, true]);
    }
}
