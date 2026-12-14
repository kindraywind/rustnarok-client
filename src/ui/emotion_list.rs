//! The emotion list (Alt+L, /emo, /emotion): the emotions in the data's order, five a row, each as its still picture.
//! A click puts the emotion's command in the chat line (or the macro box being typed in), a double click shows it.

use rustnarok_client::grf::Grf;

use crate::actor::{Placed, SpriteSet, Timing};
use crate::emotion;
use crate::render::{Gpu, Texture};
use crate::window::{BUTTON_SIZE, Chrome, Clicks, Frame, ScrollBar, Thumb, TitleHit};
use crate::{Layer, UI, contains, offset};

pub const SIZE: [f32; 2] = [298.0, 380.0];
/// Where the window first opens, and where a saved place that isn't wholly on screen goes back to.
pub const HOME: [f32; 2] = [200.0, 150.0];
/// The tabs' column: the frame's bar, body and footer start right of it.
const LEFT: f32 = 29.0;
const TITLE: usize = 542;
/// The four tabs down the left: the basic emotions, then the bought, unbought and searched emotion packs.
const TABS: [&str; 4] = ["basic", "bought", "unbought", "search"];
const TAB: [f32; 2] = [30.0, 66.0];
const TABS_TOP: f32 = 46.0;
/// The top row: back, the search box's frame, search, and the short list (the macro window); buy on the footer.
const BACK: [f32; 4] = [36.0, 22.0, 20.0, 18.0];
const SEARCH_BOX: [f32; 4] = [60.0, 22.0, 161.0, 18.0];
const SEARCH: [f32; 4] = [221.0, 22.0, 26.0, 18.0];
const SHORT_UI: [f32; 4] = [252.0, 22.0, 37.0, 18.0];
const BUY: [f32; 4] = [247.0, 355.0, 42.0, 20.0];
/// The emotions' pane, the cells in it (40 × 40, 47 apart, five a row) and the rows it shows.
const PANE: [f32; 4] = [28.0, 47.0, 271.0, 303.0];
const FIRST_CELL: [f32; 2] = [15.0, 4.0];
const CELL: f32 = 40.0;
const PITCH: f32 = 47.0;
const COLUMNS: usize = 5;
const ROWS: usize = 6;
/// The pane's scroll bar: its own 11 px pictures, 2 px in from the pane's right edge.
const BAR: f32 = 11.0;
/// The flags after the command emotions: shown, but with no command to put in the chat line.
const FLAGS: [u8; 9] = [13, 35, 48, 49, 50, 51, 64, 66, 67];
/// The frame a cell shows: the data's default for the emotions, the first for the flags.
const STILL: usize = 5;

/// The window's bitmaps, with the macro window's View button.
pub struct Images {
    /// Each tab: normal, pressed (the one shown).
    tabs: [[Texture; 2]; 4],
    /// Normal and under the pointer.
    back: [Texture; 2],
    search: [Texture; 2],
    short_ui: [Texture; 2],
    buy_off: Texture,
    scroll_arrows: [Texture; 2],
    scroll_thumb: [Texture; 3],
    /// The search box's frame, the line under the top row, and a cell under the pointer.
    outline: Texture,
    line: Texture,
    hover: Texture,
    /// The macro window's View (normal, under the pointer) and its boxes' fill.
    pub view: [Texture; 2],
    pub box_fill: Texture,
}

impl Images {
    pub fn load(gpu: &Gpu, grf: &Grf) -> Self {
        let image = |name: &str| gpu.load_texture(grf, &format!("{UI}cashemotion\\{name}.bmp"), false);
        let pair = |name: &str| ["normal", "over"].map(|look| image(&format!("{name}_{look}")));
        Self {
            tabs: TABS.map(|tab| ["normal", "press"].map(|look| image(&format!("tap_{tab}_{look}")))),
            back: pair("btn_arrowback"),
            search: pair("btn_search"),
            short_ui: pair("btn_shortui"),
            buy_off: image("btn_buy_disable"),
            scroll_arrows: ["up", "down"].map(|end| image(&format!("scroll_btn_{end}_normal"))),
            scroll_thumb: ["top", "mid", "bottom"].map(|part| image(&format!("scrollbar_{part}"))),
            outline: gpu.solid([0xB5, 0xB5, 0xB5, 0xFF]),
            line: gpu.solid([0xCE, 0xCE, 0xCE, 0xFF]),
            hover: gpu.solid([0xC8, 0xC8, 0xC8, 0xFF]),
            view: ["btn_view", "btn_view_a"].map(|name| gpu.load_texture(grf, &format!("{UI}{name}.bmp"), false)),
            box_fill: gpu.solid([0xE8, 0xE8, 0xE8, 0xFF]),
        }
    }
}

/// A saved place, or `HOME` when a window `size` big there wouldn't be wholly on `screen`.
pub fn restored_place(saved: [f32; 2], size: [f32; 2], screen: [f32; 2]) -> [f32; 2] {
    let fits = saved[0] >= 0.0 && saved[1] >= 0.0 && saved[0] + size[0] <= screen[0] && saved[1] + size[1] <= screen[1];
    if fits { saved } else { HOME }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Hit {
    Title(TitleHit),
    Tab(usize),
    /// An emotion: its ET_* number and its command (a message number), none for a flag.
    Emotion(u8, Option<usize>),
    /// Opens or closes the macro window.
    ShortUi,
    /// Back, search, the search box, buy and the scroll bar: they take the press, so it doesn't drag the window.
    Control,
    Window,
}

pub struct List {
    pub frame: Frame,
    entries: Vec<(u8, Option<usize>)>,
    tab: usize,
    /// The pane's first row shown.
    first: usize,
    thumb: Thumb,
    /// Double clicks on an emotion, by ET_* number.
    pub clicks: Clicks,
}

impl List {
    pub fn new(place: [f32; 2]) -> Self {
        let mut frame = Frame::new(place, SIZE[0]);
        frame.open = true;
        let entries = emotion::list().into_iter().map(|(kind, command)| (kind, Some(command))).chain(FLAGS.map(|kind| (kind, None))).collect();
        Self { frame, entries, tab: 0, first: 0, thumb: Thumb::default(), clicks: Clicks::default() }
    }

    /// The emotions the shown tab lists: the packs' tabs need emotion packs, which the server doesn't send.
    fn shown(&self) -> &[(u8, Option<usize>)] {
        if self.tab == 0 { &self.entries } else { &[] }
    }

    fn bar(&self) -> ScrollBar {
        let [x, y, width, height] = PANE;
        let rows = self.shown().len().div_ceil(COLUMNS);
        ScrollBar { at: self.frame.at([x + width - BAR - 2.0, y]), height, shown: ROWS, rows, first: self.first, size: BAR }
    }

    /// The shown entries with their cells' corners inside the window.
    fn cells(&self) -> impl Iterator<Item = (usize, [f32; 2])> + '_ {
        let count = self.shown().len().min((self.first + ROWS) * COLUMNS);
        (self.first * COLUMNS..count).map(|index| {
            let (column, row) = (index % COLUMNS, index / COLUMNS - self.first);
            (index, [PANE[0] + FIRST_CELL[0] + column as f32 * PITCH, PANE[1] + FIRST_CELL[1] + row as f32 * PITCH])
        })
    }

    pub fn hit(&self, cursor: [f32; 2]) -> Option<Hit> {
        let local = self.frame.local(cursor, SIZE[1])?;
        let on = |[x, y, width, height]: [f32; 4]| contains([x, y], [width, height], local);
        let tab = (0..TABS.len()).find(|&tab| on([0.0, TABS_TOP + tab as f32 * TAB[1], TAB[0], TAB[1]]));
        let cell = self.cells().find(|&(_, cell)| contains(cell, [CELL; 2], local)).map(|(index, _)| self.shown()[index]);
        Some(if self.frame.title_hit(local) == Some(TitleHit::Close) {
            Hit::Title(TitleHit::Close)
        } else if let Some(tab) = tab {
            Hit::Tab(tab)
        } else if on(SHORT_UI) {
            Hit::ShortUi
        } else if self.bar().hit(cursor).is_some() || [BACK, SEARCH_BOX, SEARCH, BUY].into_iter().any(on) {
            Hit::Control
        } else if let Some((kind, command)) = cell {
            Hit::Emotion(kind, command)
        } else {
            Hit::Window
        })
    }

    /// A press: the scroll bar takes it, a spot that's no control grabs the window.
    pub fn press(&mut self, cursor: [f32; 2]) {
        if let Some(first) = self.bar().press(cursor, &mut self.thumb) {
            self.first = first;
        } else if self.hit(cursor) == Some(Hit::Window) {
            self.frame.start_drag(cursor);
        }
    }

    /// The pointer moved to height `y`: a held thumb takes the pane along.
    pub fn drag_thumb(&mut self, y: f32) {
        if let Some(first) = self.thumb.first(y) {
            self.first = first;
        }
    }

    pub fn drop_thumb(&mut self) -> bool {
        self.thumb.stop()
    }

    /// The wheel scrolls the pane a row a notch.
    pub fn wheel(&mut self, notches: i32) {
        self.first = (self.first as i64 + i64::from(notches)).clamp(0, self.bar().range() as i64) as usize;
    }

    pub fn pick_tab(&mut self, tab: usize) {
        (self.tab, self.first) = (tab, 0);
    }

    /// For the test driver: `emotion:<ET>` for each cell shown, `emotion_tab:<n>`, `emotion_short_ui`, and the scroll
    /// bar's `emotion_scroll_up`, `_down` and `_thumb` while it shows.
    pub fn button_boxes(&self) -> Vec<(String, [f32; 4])> {
        let place = |[x, y]: [f32; 2], [width, height]: [f32; 2]| {
            let [x, y] = self.frame.at([x, y]);
            [x, y, width, height]
        };
        let mut boxes: Vec<(String, [f32; 4])> =
            self.cells().map(|(index, cell)| (format!("emotion:{}", self.shown()[index].0), place(cell, [CELL; 2]))).collect();
        boxes.extend((0..TABS.len()).map(|tab| (format!("emotion_tab:{tab}"), place([0.0, TABS_TOP + tab as f32 * TAB[1]], TAB))));
        boxes.push(("emotion_short_ui".into(), place([SHORT_UI[0], SHORT_UI[1]], [SHORT_UI[2], SHORT_UI[3]])));
        boxes.extend(
            ["emotion_scroll_up", "emotion_scroll_down", "emotion_scroll_thumb"].into_iter().map(String::from).zip(self.bar().boxes().into_iter().flatten()),
        );
        boxes
    }

    /// Each entry's picture: its emotion's still frame (`STILL`, the first for a flag).
    pub fn icons(&self, gpu: &Gpu, sprite: &mut SpriteSet) -> Vec<Vec<Placed>> {
        self.entries
            .iter()
            .map(|&(kind, command)| {
                let Some(action) = emotion::sprite_action(kind) else { return Vec::new() };
                let count = sprite.frames(action).max(1);
                let frame = if command.is_some() { STILL.min(count - 1) } else { 0 };
                sprite.frame_at(gpu, action, 0, Timing::Span((frame as f32 + 0.5) / count as f32))
            })
            .collect()
    }

    /// The tabs, the bar and body right of them, the top row's buttons, the cells with their pictures, the footer
    /// with buy (switched off: it buys emotion packs), and the pane's scroll bar.
    #[allow(clippy::too_many_arguments)]
    pub fn draw<'a>(
        &self,
        layer: &mut Layer<'a>,
        chrome: &'a Chrome,
        images: &'a Images,
        messages: &[String],
        sprite: Option<&'a SpriteSet>,
        icons: &[Vec<Placed>],
        pointer: [f32; 2],
    ) {
        let at = |local: [f32; 2]| self.frame.at(local);
        let width = SIZE[0] - LEFT - 1.0;
        chrome.draw_body(layer, at([LEFT, 0.0]), [width, SIZE[1]]);
        chrome.draw_footer(layer, at([LEFT, SIZE[1]]), width, 29.0);
        chrome.draw_title_bar(layer, at([LEFT, 0.0]), width);
        for (button, place) in [(0, [LEFT + 3.0, 3.0]), (2, self.frame.close_button())] {
            let image = chrome.button(button, button == 2 && contains(at(place), BUTTON_SIZE, pointer));
            layer.sprites.push((image, at(place), image.size));
        }
        let title = messages.get(TITLE).map_or("", String::as_str);
        layer.texts.push((title.to_owned(), at([LEFT + 18.0, 2.0]), [255, 255, 255]));
        layer.texts.push((title.to_owned(), at([LEFT + 17.0, 1.0]), [0, 0, 0]));
        for (tab, images) in images.tabs.iter().enumerate() {
            let image = &images[usize::from(tab == self.tab)];
            layer.sprites.push((image, at([0.0, TABS_TOP + tab as f32 * TAB[1]]), image.size));
        }
        let [x, y, w, h] = SEARCH_BOX;
        for (corner, size) in [([x, y], [w, 1.0]), ([x, y + h - 1.0], [w, 1.0]), ([x, y], [1.0, h]), ([x + w - 1.0, y], [1.0, h])] {
            layer.sprites.push((&images.outline, at(corner), size));
        }
        layer.sprites.push((&images.line, at([LEFT, TABS_TOP]), [width, 1.0]));
        for (place, pair) in [(BACK, &images.back), (SEARCH, &images.search), (SHORT_UI, &images.short_ui)] {
            let image = &pair[usize::from(contains(at([place[0], place[1]]), [place[2], place[3]], pointer))];
            layer.sprites.push((image, at([place[0], place[1]]), image.size));
        }
        layer.sprites.push((&images.buy_off, at([BUY[0], BUY[1]]), images.buy_off.size));
        let hovered = self.hit(pointer);
        for (index, cell) in self.cells() {
            let (kind, command) = self.shown()[index];
            if hovered == Some(Hit::Emotion(kind, command)) {
                layer.sprites.push((&images.hover, at(cell), [CELL; 2]));
            }
            // The picture with the sprite's origin at the cell's middle.
            if let (Some(sprite), Some(placed)) = (sprite, icons.get(index)) {
                let middle = at(offset(cell, [CELL / 2.0; 2]));
                for (key, position, part, _) in placed {
                    layer.sprites.push((sprite.texture(*key), offset(middle, *position), *part));
                }
            }
        }
        self.bar().draw_with(layer, [&chrome.white; 2], &images.scroll_arrows, &images.scroll_thumb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_the_emotions_five_a_row_and_scrolls_by_rows() {
        let mut list = List::new(HOME);
        let at = |list: &List, column: f32, row: f32| list.frame.at([28.0 + 15.0 + 47.0 * column + 20.0, 47.0 + 4.0 + 47.0 * row + 20.0]);
        assert_eq!(list.hit(at(&list, 0.0, 0.0)), Some(Hit::Emotion(0, Some(544))));
        // The fifth cell is ET 14 (/lv2), as the data orders them; the sixth starts the second row.
        assert_eq!(list.hit(at(&list, 4.0, 0.0)), Some(Hit::Emotion(14, Some(548))));
        assert_eq!(list.hit(at(&list, 0.0, 1.0)), Some(Hit::Emotion(4, Some(549))));
        // Between two cells: the window.
        assert_eq!(list.hit(offset(at(&list, 0.0, 0.0), [22.0, 0.0])), Some(Hit::Window));
        // 64 emotions and 9 flags: 15 rows, 6 shown, so 9 to scroll; the last row holds the last three flags.
        assert_eq!(list.entries.len(), 73);
        list.wheel(20);
        assert_eq!(list.first, 9);
        assert_eq!(list.hit(at(&list, 2.0, 5.0)), Some(Hit::Emotion(67, None)));
        assert_eq!(list.hit(at(&list, 3.0, 5.0)), Some(Hit::Window));
        list.wheel(-3);
        assert_eq!(list.first, 6);
        // The other tabs list packs, which the server doesn't send: empty, no scroll bar.
        list.pick_tab(1);
        assert_eq!((list.first, list.hit(at(&list, 0.0, 0.0))), (0, Some(Hit::Window)));
        assert!(list.button_boxes().iter().all(|(name, _)| !name.starts_with("emotion:") && !name.starts_with("emotion_scroll")));
        assert_eq!(list.hit(list.frame.at([10.0, 46.0 + 66.0 * 2.0 + 5.0])), Some(Hit::Tab(2)));
        assert_eq!(list.hit(list.frame.at([260.0, 30.0])), Some(Hit::ShortUi));
        assert_eq!(list.hit(list.frame.at([290.0, 5.0])), Some(Hit::Title(TitleHit::Close)));
        assert!(FLAGS.iter().all(|&flag| emotion::sprite_action(flag).is_some()));
    }

    #[test]
    fn a_place_off_screen_goes_home() {
        assert_eq!(restored_place([10.0, 20.0], SIZE, [1024.0, 768.0]), [10.0, 20.0]);
        assert_eq!(restored_place([900.0, 20.0], SIZE, [1024.0, 768.0]), HOME);
        assert_eq!(restored_place([-1.0, 20.0], SIZE, [1024.0, 768.0]), HOME);
    }
}
