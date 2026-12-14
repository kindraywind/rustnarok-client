//! Kafra storage: one stored stack a row with its icon, amount and name, the client's eight tabs down the left, its
//! count and a search field, and boxes that open a small window for each tab's category. Items move in and out by
//! dragging them between it (or a category window) and the inventory.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use rustnarok_client::grf::Grf;
use rustnarok_client::lua::ItemInfo;
use rustnarok_client::net::InventoryItem;
use rustnarok_client::text::Font;
use winit::keyboard::{Key, NamedKey};

use crate::inventory::{self, CardNames};
use crate::render::{Gpu, Texture};
use crate::window::{self, Chrome, Frame, TITLE_HEIGHT, TitleHit};
use crate::{Layer, UI, contains, offset};

const WIDTH: f32 = 280.0;
const CELL: f32 = 32.0;
/// Rows: 12 at the game's least height (458; the older window's 8 at 330), one more for each 32 px the corner grip adds
/// (it only changes the height), as far as 0.7 of the screen's height. Rows = (h − 74) / 32: the title bar, the rows,
/// the 57 px footer.
const LEAST_ROWS: [usize; 2] = [12, 8];
const CHROME_HEIGHT: f32 = 74.0;
const FOOTER_HEIGHT: f32 = 57.0;
/// The side pieces down both edges (every 8 px from y 17), the tab strip over the left one, white beside it. The strip
/// is `tab_item_0n.bmp` (n the picked tab + 1), 20 × 235 at (0, 18): eight tabs of 29 px. The older window's is
/// `tab_itm_ex_0n.bmp`, 20 × 209 at (0, 17): seven, no Costumes.
const SIDE: f32 = 20.0;
const STRIPS: [([f32; 2], [f32; 2]); 2] = [([0.0, 18.0], [20.0, 235.0]), ([0.0, 17.0], [20.0, 209.0])];
const TAB_HEIGHT: f32 = 29.0;
pub const TABS: usize = 8;
const ALL_TABS: [usize; TABS] = [0, 1, 2, 3, 4, 5, 6, 7];
/// The older window's tabs and category boxes: Use, Cash, Armors, Weapons, Ammo, Card, Etc.
const OLDER_TABS: [usize; 7] = [0, 1, 2, 3, 5, 6, 7];
/// The text box takes this many bytes as sent.
const SEARCH_BYTES: usize = 20;
/// Data without the search box's picture (iRO's) has the older window: its footer, tab strip and least height. Set as
/// the pictures load, for what has no pictures at hand (the lists, the rows); `Assets::plain` says the same.
static OLDER: AtomicBool = AtomicBool::new(false);

fn older() -> bool {
    OLDER.load(Ordering::Relaxed)
}

/// The strip's tabs, top to bottom.
fn strip_tabs(older: bool) -> &'static [usize] {
    if older { &OLDER_TABS } else { &ALL_TABS }
}

fn least_rows() -> usize {
    LEAST_ROWS[usize::from(older())]
}
const STRIP_WHITE: f32 = 28.0;
/// Row r: the cell at (40, 17 + 32r) with white beside it to x 264, the icon 4 in, the name at (80, 29 + 32r), 180
/// wide, or on two lines at 23 + 32r and 36 + 32r; the name box 16 px above the cell.
const CELL_X: f32 = 40.0;
const ROWS_TOP: f32 = TITLE_HEIGHT;
const ROW_WHITE: [f32; 2] = [72.0, 264.0];
const ICON_OFFSET: f32 = 4.0;
const NAME_X: f32 = 80.0;
const NAME_TOP: f32 = 12.0;
const NAME_LINES: [f32; 2] = [6.0, 19.0];
const NAME_WIDTH: f32 = 180.0;
const NAME_SHADOW: [u8; 3] = [0xE0, 0xE0, 0xE0];
/// A name's colour by enchants: one is #669900 here, the rest as the inventory's name box.
const ONE_ENCHANT: [u8; 3] = [0x66, 0x99, 0x00];
const NAME_BOX_ABOVE: f32 = 16.0;
/// The footer's bottom row, up from the window's bottom: the count's icon and text, the search box (moved right once
/// the height has changed), its button, Close.
const COUNT_ICON: [f32; 2] = [6.0, 21.0];
const COUNT: [f32; 2] = [22.0, 19.0];
const SEARCH: [f32; 2] = [65.0, 23.0];
const SEARCH_MOVED: f32 = 77.0;
const SEARCH_SIZE: [f32; 2] = [121.0, 18.0];
const FIND: [f32; 2] = [185.0, 23.0];
const FIND_SIZE: [f32; 2] = [23.0, 18.0];
const CLOSE: [f32; 2] = [220.0, 23.0];
/// Close, and the older footer's buttons.
const BUTTON_SIZE: [f32; 2] = [42.0, 20.0];
const COUNT_COLOR: [u8; 3] = [0x23, 0x23, 0x23];
const FULL_COLOR: [u8; 3] = [0xFF, 0x00, 0x00];
/// The wheel moves this many rows a notch (one less than the rows when fewer).
const WHEEL_ROWS: usize = 3;
/// The scroll bars: 15 px from the window's right edge, from 14 px down; the main list's stops 55 px above the bottom
/// as the window opens and 60 px above once its height has changed, a list window's 24 px above.
const BAR_AT: [f32; 2] = [15.0, 14.0];
const BAR_SHORT: [f32; 2] = [69.0, 74.0];
const CATEGORY_BAR_SHORT: f32 = 38.0;
/// The loading panel, over the rows until the list's end: a rounded 1 px line in #8494CE, rounded boxes in #DEE7FF and
/// white inside it, the poring picture, and three lines centred in 257 px from x 20.
const PANEL: [[f32; 4]; 3] = [[55.0, 131.0, 187.0, 139.0], [56.0, 132.0, 185.0, 137.0], [61.0, 137.0, 175.0, 127.0]];
const PANEL_COLORS: [[u8; 4]; 2] = [[0x84, 0x94, 0xCE, 0xFF], [0xDE, 0xE7, 0xFF, 0xFF]];
const PANEL_PORING: [f32; 2] = [116.0, 151.0];
const PANEL_LINES: [(usize, f32, [u8; 3]); 3] = [(3540, 210.0, [0, 0, 0]), (3191, 236.0, [0x82, 0x94, 0xC8]), (3603, 272.0, [0xDC, 0x64, 0x64])];
const PANEL_TEXT: [f32; 2] = [20.0, 257.0];

/// The most rows at a screen `height` tall: 458 + 32k up to ⌊0.7·height⌋, only 12 under 700 (the older window's
/// 330 + 32k).
pub fn most_rows(height: f32) -> usize {
    most_rows_from(least_rows(), height)
}

fn most_rows_from(least: usize, height: f32) -> usize {
    least + window::steps((0.7 * height).floor(), self::height(least), CELL, usize::MAX)
}

/// The window's height with `rows` rows.
fn height(rows: usize) -> f32 {
    CHROME_HEIGHT + rows as f32 * CELL
}
const DEFAULT_POSITION: [f32; 2] = [360.0, 200.0];
const TITLE_MESSAGE: usize = 169;
/// The footer's category boxes, Use to Etc: 23 × 23 at (5 + 26i, h − 52), `<name>-1.bmp` on and `<name>-2.bmp` off.
const BOX_AT: [f32; 2] = [5.0, 52.0];
const BOX_STEP: f32 = 26.0;
const BOX_SIZE: f32 = 23.0;
const BOX_IMAGES: [&str; TABS] = ["소비", "캐시", "방어구", "무기", "의상", "투사체", "카드", "기타"];
/// A category window: its title, where it first opens, and its size at every opening (as far as 320 × 336 by its
/// grip). The title bar, a white body w × (h − 38) from y 17 and a 21 px footer; row r's cell at (10, 17 + 32r), the
/// icon 4 in, the name at (50, 29 + 32r) cut to w − 76, the grade at (14, 33 + 32r); the pointer takes x 20 to 52.
const CATEGORY_TITLES: [usize; TABS] = [1465, 1466, 1467, 1468, 3151, 1469, 1470, 1471];
const CATEGORY_PLACES: [[f32; 2]; TABS] =
    [[210.0, 50.0], [60.0, 50.0], [210.0, 205.0], [60.0, 205.0], [210.0, 360.0], [60.0, 360.0], [210.0, 515.0], [60.0, 515.0]];
/// The older window's seven, in its tabs' order: Ammo, Card and Etc take the places from the fifth on.
const OLDER_PLACES: [[f32; 2]; 7] = [[210.0, 50.0], [60.0, 50.0], [210.0, 205.0], [60.0, 205.0], [210.0, 360.0], [60.0, 360.0], [360.0, 360.0]];

/// Where a tab's category window first opens.
fn category_place(tab: usize, older: bool) -> [f32; 2] {
    let older_place = OLDER_TABS.iter().position(|&each| each == tab).filter(|_| older);
    older_place.map_or(CATEGORY_PLACES[tab], |band| OLDER_PLACES[band])
}
const CATEGORY_SIZE: [f32; 2] = [140.0, 145.0];
const CATEGORY_MOST: [f32; 2] = [320.0, 336.0];
const CATEGORY_FOOTER: f32 = 21.0;
const CATEGORY_CELL_X: f32 = 10.0;
const CATEGORY_NAME_X: f32 = 50.0;
const CATEGORY_POINTER: [f32; 2] = [20.0, 52.0];
/// The Search window: the list windows' look, titled "Search", a close button, first at (510, 360).
const SEARCH_TITLE: usize = 1095;
const SEARCH_PLACE: [f32; 2] = [510.0, 360.0];
/// The sort box: 62 × 18 at (214, h − 52), `bg_setting.bmp` with `combo_btn_a.bmp` at its right; its lines say Base,
/// ascending and descending.
const SORT_AT: [f32; 2] = [214.0, 52.0];
const SORT_SIZE: [f32; 2] = [62.0, 18.0];
const SORT_LINES: [usize; 3] = [3276, 3274, 3275];
/// Data without the search box's picture (iRO's) has the older footer: a plain light grey text box 104 × 16 at
/// (103, h − 23), Find (`btn_find`) at (216, h − 25) and one button at (216, h − 50), Sort (`btn_sort`: by name, up)
/// or, once sorted, Back (`btn_back`: as the items came); no Close (the title's closes it). Seven checkboxes, no
/// Costumes, `grp_online.bmp` on and `grp_offline.bmp` off, 15 × 15 at (22 + 27i, h − 51), at (19 + 28i, h − 51)
/// once the height has changed.
const PLAIN_BOX: [f32; 2] = [103.0, 23.0];
const PLAIN_BOX_SIZE: [f32; 2] = [104.0, 16.0];
const PLAIN_FILL: [u8; 4] = [0xCA, 0xCA, 0xCA, 0xFF];
const PLAIN_FIND: [f32; 2] = [216.0, 25.0];
const PLAIN_SORT: [f32; 2] = [216.0, 50.0];
const CHECK_X: [[f32; 2]; 2] = [[22.0, 27.0], [19.0, 28.0]];
const CHECK_UP: f32 = 51.0;
const CHECK_SIZE: f32 = 15.0;

/// Where a row's full name comes from: the messages, the cards' names and the makers' names.
pub type Names<'a> = (&'a [String], &'a CardNames, &'a HashMap<u32, Option<String>>);

/// A list of stored stacks: a tab's (the main window's, a category window's), or the Search window's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum List {
    Tab(usize),
    Search,
}

/// The order every list shows: as the items came, or by full name, compared byte by byte, up or (the same, reversed)
/// down. Each start of the game begins on Base; the choice outlives the window but isn't saved.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Order {
    #[default]
    Base,
    Up,
    Down,
}

/// Puts named stacks in `order`: a stable sort on the names for Up, and that whole list reversed for Down.
fn ordered<T>(mut named: Vec<(T, String)>, order: Order) -> Vec<T> {
    if order != Order::Base {
        named.sort_by(|(_, a), (_, b)| a.as_bytes().cmp(b.as_bytes()));
    }
    if order == Order::Down {
        named.reverse();
    }
    named.into_iter().map(|(item, _)| item).collect()
}

/// Whether a full name matches a search: a plain, case-sensitive substring.
fn matches_search(name: &str, text: &str) -> bool {
    name.contains(text)
}

pub struct Assets {
    footer: [Texture; 3],
    /// A category window's footer.
    bar: [Texture; 3],
    side: [Texture; 2],
    /// The tab strip with each of its tabs picked.
    tabs: Vec<Texture>,
    look: Look,
    cell: Texture,
    count: Texture,
    close: [Texture; 3],
    resize: Texture,
    grades: [Texture; 4],
    /// The loading panel's two colours and its picture.
    panel: [Texture; 2],
    poring: Option<Texture>,
}

/// The footer's own pieces, by the data: the game's (each category's tile on and off, the search box, its button in
/// three looks, the sort box's background and arrow), or the older footer's (Find, Sort and Back in three looks, the
/// checkbox on and off, the text box's grey). One is loaded, once: no point boxing the bigger.
#[allow(clippy::large_enum_variant)]
enum Look {
    Game { boxes: Vec<[Option<Texture>; 2]>, search_box: Texture, search: [Texture; 3], sort: [Texture; 2] },
    Plain { find: [Texture; 3], sort: [Texture; 3], back: [Texture; 3], check: [Texture; 2], fill: Texture },
}

impl Assets {
    fn plain(&self) -> bool {
        matches!(self.look, Look::Plain { .. })
    }

    pub fn load(gpu: &Gpu, grf: &Grf) -> Self {
        let basic = format!("{UI}basic_interface\\");
        let image = |path: String| gpu.load_texture(grf, &path, false);
        let maybe = |path: String| gpu.try_load_texture(grf, &path, false).ok();
        let button = |name: &str| ["", "_a", "_b"].map(|look| image(format!("{UI}{name}{look}.bmp")));
        let older = !grf.contains(&format!("{UI}bg_search.bmp"));
        OLDER.store(older, Ordering::Relaxed);
        let look = if !older {
            Look::Game {
                boxes: BOX_IMAGES.iter().map(|name| [1, 2].map(|look| maybe(format!("{basic}{name}-{look}.bmp")))).collect(),
                search_box: image(format!("{UI}bg_search.bmp")),
                search: ["normal", "over", "press"].map(|look| image(format!("{UI}bt_search_{look}.bmp"))),
                sort: ["bg_setting", "combo_btn_a"].map(|name| image(format!("{basic}{name}.bmp"))),
            }
        } else {
            Look::Plain {
                find: button("btn_find"),
                sort: button("btn_sort"),
                back: button("btn_back"),
                check: ["grp_online", "grp_offline"].map(|name| image(format!("{basic}{name}.bmp"))),
                fill: gpu.solid(PLAIN_FILL),
            }
        };
        Self {
            footer: ["left", "mid", "right"].map(|part| image(format!("{basic}btnbar_{part}3.bmp"))),
            bar: ["left", "mid", "right"].map(|part| image(format!("{basic}btnbar_{part}.bmp"))),
            side: ["left", "right"].map(|part| image(format!("{basic}itemwin_{part}.bmp"))),
            tabs: (1..=strip_tabs(older).len())
                .filter_map(|tab| maybe(format!("{basic}{}{tab}.bmp", if older { "tab_itm_ex_0" } else { "tab_item_0" })))
                .collect(),
            look,
            cell: image(format!("{basic}itemwin_mid.bmp")),
            count: image(format!("{UI}inventory\\icon_num.bmp")),
            close: ["", "_a", "_b"].map(|look| image(format!("{basic}btn_close{look}.bmp"))),
            resize: image(format!("{UI}btn_resize.bmp")),
            grades: std::array::from_fn(|grade| image(format!("{UI}grade_enchant\\grade_icon{}.bmp", grade + 1))),
            panel: PANEL_COLORS.map(|color| gpu.solid(color)),
            poring: maybe(format!("{basic}notice_poring.bmp")),
        }
    }
}

/// The tab an item is listed under, of the eight (Use, Cash, Armors, Weapons, Costumes, Ammo, Card, Etc): by the type
/// byte as the server sends it, and a costume (iteminfo's `costume`) on Costumes only, whatever its type; the older
/// window has no Costumes and lists it by its type. Other types are listed nowhere.
fn tab_of(item: &InventoryItem, info: &HashMap<u32, ItemInfo>, older: bool) -> Option<usize> {
    if !older && info.get(&item.id).is_some_and(|info| info.costume) {
        return Some(4);
    }
    match item.kind {
        0..=2 => Some(0),
        18 => Some(1),
        4 | 11..=14 => Some(2),
        5 | 8 | 9 | 15 => Some(3),
        10 | 16 | 17 | 19 => Some(5),
        6 => Some(6),
        3 | 7 => Some(7),
        _ => None,
    }
}

/// The tab under a point in the window: bands of 29 px down the strip, the last one to its end.
fn tab_at(local: [f32; 2], older: bool) -> Option<usize> {
    let (at, size) = STRIPS[usize::from(older)];
    let tabs = strip_tabs(older);
    contains(at, size, local).then(|| tabs[(((local[1] - at[1]) / TAB_HEIGHT) as usize).min(tabs.len() - 1)])
}

/// A category window's size for the size its grip asks: 140 to 300 wide in 32 px steps, 145 to 305 tall in steps of
/// 32 from 160.
fn category_size([width, height]: [f32; 2]) -> [f32; 2] {
    let [width, height] = [width.clamp(CATEGORY_SIZE[0], CATEGORY_MOST[0]), height.clamp(CATEGORY_SIZE[1], CATEGORY_MOST[1])];
    [CATEGORY_SIZE[0] + CELL * ((width - CATEGORY_SIZE[0]) / CELL).floor(), CATEGORY_SIZE[1] + CELL * ((height - 160.0) / CELL).trunc()]
}

/// A small window listing one tab's stored items, opened by its box in the storage's footer.
pub struct Category {
    pub frame: Frame,
    size: [f32; 2],
    scroll: usize,
    grip: window::Grip,
    thumb: window::Thumb,
}

impl Category {
    fn new(tab: usize) -> Self {
        Self::at(category_place(tab, older()))
    }

    fn at(place: [f32; 2]) -> Self {
        Self { frame: Frame::new(place, CATEGORY_SIZE[0]), size: CATEGORY_SIZE, scroll: 0, grip: window::Grip::default(), thumb: window::Thumb::default() }
    }

    /// Opens at 140 × 145 where it was last, at the top.
    fn open(&mut self) {
        self.size = CATEGORY_SIZE;
        self.frame.set_width(CATEGORY_SIZE[0]);
        self.scroll = 0;
        self.frame.open = true;
        self.frame.minimized = false;
    }

    pub fn height(&self) -> f32 {
        self.size[1]
    }

    fn rows(&self) -> usize {
        ((self.size[1] - 38.0) / CELL).floor() as usize
    }

    /// Its scroll bar for a list of `total` rows (none while it's shut or rolled up).
    fn bar(&self, total: usize) -> window::ScrollBar {
        let rows = if self.frame.open && !self.frame.minimized { total } else { 0 };
        let at = self.frame.at([self.size[0] - BAR_AT[0], BAR_AT[1]]);
        window::ScrollBar { at, height: self.size[1] - CATEGORY_BAR_SHORT, shown: self.rows(), rows, first: self.scroll, size: window::ScrollBar::WIDTH }
    }

    /// The row under a point in the window: x 20 to 52, 10 px right of the drawn cell.
    fn row_at(&self, local: [f32; 2]) -> Option<usize> {
        let row = ((local[1] - ROWS_TOP) / CELL).floor();
        let across = [CATEGORY_POINTER[0], ROWS_TOP];
        (contains(across, [CATEGORY_POINTER[1] - CATEGORY_POINTER[0], self.rows() as f32 * CELL], local) && row >= 0.0).then_some(row as usize)
    }

    pub fn on_grip(&self, cursor: [f32; 2]) -> bool {
        self.frame.open && self.frame.local(cursor, self.height()).is_some_and(|local| window::on_grip(self.size, local))
    }

    pub fn start_resize(&mut self, cursor: [f32; 2]) {
        self.grip.start(cursor, self.size);
    }

    /// While held, both ways in the game's steps, back at the top; whether it's held.
    pub fn resize_to(&mut self, cursor: [f32; 2]) -> bool {
        let Some(asked) = self.grip.asked(cursor) else { return false };
        self.size = category_size(asked);
        self.frame.set_width(self.size[0]);
        self.scroll = 0;
        true
    }

    pub fn stop_resize(&mut self) -> bool {
        self.grip.stop()
    }
}

/// A row's name: one line when it fits 180 px, else cut by character into two, the second ending in "..." when it
/// still doesn't fit. Each line with where it starts in the name.
fn name_lines(font: &Font, name: &str) -> Vec<(usize, String)> {
    if font.width(name) <= NAME_WIDTH {
        return vec![(0, name.to_owned())];
    }
    let mut cut = 0;
    for (at, character) in name.char_indices() {
        if font.width(&name[..at + character.len_utf8()]) > NAME_WIDTH {
            break;
        }
        cut = at + character.len_utf8();
    }
    vec![(0, name[..cut].to_owned()), (cut, window::fit(font, &name[cut..], NAME_WIDTH))]
}

/// A name's colour by its enchants: black, #669900 for one, then the name box's.
fn name_color(enchants: usize) -> [u8; 3] {
    match enchants {
        0 => [0, 0, 0],
        1 => ONE_ENCHANT,
        count => inventory::ENCHANTED[count.min(4) - 1],
    }
}

/// A line's pieces in their colours: the maker's name (a byte range of the whole name) in its own.
fn line_pieces(start: usize, line: &str, maker: Option<&inventory::MakerRun>, color: [u8; 3]) -> Vec<(String, [u8; 3])> {
    let Some((range, maker_color)) = maker else { return vec![(line.to_owned(), color)] };
    let local = |at: usize| at.saturating_sub(start).min(line.len());
    let (from, to) = (local(range.start), local(range.end));
    if !line.is_char_boundary(from) || !line.is_char_boundary(to) {
        return vec![(line.to_owned(), color)];
    }
    [(&line[..from], color), (&line[from..to], *maker_color), (&line[to..], color)]
        .into_iter()
        .filter(|(text, _)| !text.is_empty())
        .map(|(text, color)| (text.to_owned(), color))
        .collect()
}

/// The count's colour: red once the storage is full.
fn count_color([count, most]: [u16; 2]) -> [u8; 3] {
    if count >= most { FULL_COLOR } else { COUNT_COLOR }
}

/// The storage's title: the name the server opened it with, else "Storage".
pub fn title<'a>(name: &'a str, messages: &'a [String]) -> &'a str {
    if name.is_empty() { messages.get(TITLE_MESSAGE).map_or("", String::as_str) } else { name }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Hit {
    Title(TitleHit),
    Tab(usize),
    /// A stored item's icon, by storage index.
    Item(u16),
    Search,
    Find,
    Close,
    /// A category's box in the footer.
    Box(usize),
    /// The sort box, and a line of its list while it's down.
    Sort,
    SortLine(Order),
    /// The corner grip.
    Resize,
    Window,
}

pub struct Storage {
    pub items: Vec<InventoryItem>,
    /// How many kinds are stored, and how many can be.
    pub count: [u16; 2],
    pub frame: Frame,
    /// The name the server opened it with (empty: "Storage").
    pub name: String,
    /// From the list's start to its end: the loading panel shows instead of the rows and the count.
    pub loading: bool,
    /// The open tab, of the strip's.
    tab: usize,
    scroll: usize,
    /// What's typed in the search field, and whether typing goes there.
    pub search: String,
    pub typing: bool,
    /// Rows shown, and the corner grip while held.
    rows: usize,
    grip: window::Grip,
    thumb: window::Thumb,
    /// The height has changed since it opened (or opened taller): the search box sits further right.
    resized: bool,
    /// Each tab's category window, and which are on (a bit each, Use first): those open with the storage.
    pub categories: [Category; TABS],
    pub mask: u8,
    /// The Search window and what it looks for.
    pub search_window: Category,
    search_text: String,
    /// The lists' order, and whether the sort box's list is down.
    order: Order,
    sorting: bool,
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            count: [0; 2],
            frame: Frame::new(DEFAULT_POSITION, WIDTH),
            name: String::new(),
            loading: false,
            tab: 0,
            scroll: 0,
            search: String::new(),
            typing: false,
            rows: least_rows(),
            grip: window::Grip::default(),
            thumb: window::Thumb::default(),
            resized: false,
            categories: std::array::from_fn(Category::new),
            mask: 0,
            search_window: Category::at(SEARCH_PLACE),
            search_text: String::new(),
            order: Order::Base,
            sorting: false,
        }
    }
}

impl Storage {
    /// The server starts listing it: the window opens on its first tab, under the name it gave, with the category
    /// windows that were on.
    pub fn open(&mut self, name: String) {
        let frame = std::mem::replace(&mut self.frame, Frame::new(DEFAULT_POSITION, WIDTH));
        let categories = std::mem::replace(&mut self.categories, std::array::from_fn(Category::new));
        let search_window = std::mem::replace(&mut self.search_window, Category::at(SEARCH_PLACE));
        *self = Self {
            frame,
            categories,
            search_window,
            mask: self.mask,
            order: self.order,
            rows: self.rows,
            name,
            loading: true,
            resized: self.rows != least_rows(),
            ..Self::default()
        };
        self.frame.open = true;
        self.frame.minimized = false;
        for (tab, category) in self.categories.iter_mut().enumerate() {
            if self.mask & 1 << tab != 0 {
                category.open();
            }
        }
    }

    /// A list's end: a storage's (kinds 2 and 3, flag 0) is loaded, and its rows and count show.
    pub fn list_end(&mut self, kind: u8, flag: u8) {
        if matches!(kind, 2 | 3) && flag == 0 {
            self.loading = false;
        }
    }

    /// Close (or its title's close): every category window shuts with it, and they open again with it.
    pub fn close(&mut self) {
        self.frame.open = false;
        self.typing = false;
        for category in &mut self.categories {
            category.frame.open = false;
        }
        self.search_window.frame.open = false;
        self.sorting = false;
    }

    /// The search button: with text in the box, the Search window opens (one, reused) looking for it, and the box
    /// empties; with none, nothing. Whether it opened.
    pub fn search(&mut self) -> bool {
        if self.search.is_empty() {
            return false;
        }
        self.search_text = std::mem::take(&mut self.search);
        self.search_window.open();
        true
    }

    /// A list window by its list.
    pub fn list_window(&self, which: List) -> &Category {
        match which {
            List::Tab(tab) => &self.categories[tab],
            List::Search => &self.search_window,
        }
    }

    pub fn list_window_mut(&mut self, which: List) -> &mut Category {
        match which {
            List::Tab(tab) => &mut self.categories[tab],
            List::Search => &mut self.search_window,
        }
    }

    /// A category's box pressed: on opens its window at 140 × 145, off shuts it.
    pub fn toggle_category(&mut self, tab: usize) {
        self.mask ^= 1 << tab;
        if self.mask & 1 << tab != 0 {
            self.categories[tab].open();
        } else {
            self.categories[tab].frame.open = false;
        }
    }

    /// Esc on a category window: it shuts and its box goes off.
    pub fn close_category(&mut self, tab: usize) {
        self.mask &= !(1 << tab);
        self.categories[tab].frame.open = false;
    }

    /// The opening lists, in the order they come.
    pub fn extend(&mut self, items: Vec<InventoryItem>) {
        self.items.extend(items);
    }

    /// An item stored: onto its stack where it is, or a new stack at the end.
    pub fn add(&mut self, item: InventoryItem) {
        match self.items.iter_mut().find(|stored| stored.index == item.index) {
            Some(stored) => stored.amount = stored.amount.saturating_add(item.amount),
            None => self.items.push(item),
        }
    }

    pub fn remove(&mut self, index: u16, amount: u32) {
        if let Some(position) = self.items.iter().position(|item| item.index == index) {
            let item = &mut self.items[position];
            item.amount = item.amount.saturating_sub(amount.min(u32::from(u16::MAX)) as u16);
            if item.amount == 0 {
                self.items.remove(position);
            }
        }
    }

    pub fn get(&self, index: u16) -> Option<&InventoryItem> {
        self.items.iter().find(|item| item.index == index)
    }

    /// A list's stacks in the order chosen: a tab's, or every stack whose full name (as the rows show it) holds the
    /// Search window's text.
    pub fn list<'s>(&'s self, which: List, info: &HashMap<u32, ItemInfo>, (messages, cards, makers): Names) -> Vec<&'s InventoryItem> {
        let name = |item: &InventoryItem| inventory::full_name_maker(info, cards, messages, makers, item, false).0;
        let named = self.items.iter().filter_map(|item| match which {
            List::Tab(tab) => (tab_of(item, info, older()) == Some(tab)).then(|| (item, if self.order == Order::Base { String::new() } else { name(item) })),
            List::Search => {
                let full = name(item);
                matches_search(&full, &self.search_text).then_some((item, full))
            }
        });
        ordered(named.collect(), self.order)
    }

    /// The open tab's list, as the main window shows it (for the test driver).
    pub fn shown(&self, info: &HashMap<u32, ItemInfo>, names: Names) -> Vec<u32> {
        self.listed(info, names).iter().map(|item| item.id).collect()
    }

    /// The main window's list: the open tab's, whatever is typed in the box.
    fn listed<'s>(&'s self, info: &HashMap<u32, ItemInfo>, names: Names) -> Vec<&'s InventoryItem> {
        self.list(List::Tab(self.tab), info, names)
    }

    pub fn height(&self) -> f32 {
        height(self.rows)
    }

    /// A footer place, given up from the window's bottom, in the window.
    fn footer_at(&self, [x, up]: [f32; 2]) -> [f32; 2] {
        [x, self.height() - up]
    }

    fn search_at(&self) -> [f32; 2] {
        self.footer_at([if self.resized { SEARCH_MOVED } else { SEARCH[0] }, SEARCH[1]])
    }

    /// The row under a point in the window: only its icon cell, x 40 to 72.
    fn row_at(&self, local: [f32; 2]) -> Option<usize> {
        let row = ((local[1] - ROWS_TOP) / CELL).floor();
        (contains([CELL_X, ROWS_TOP], [CELL, self.rows as f32 * CELL], local) && row >= 0.0).then_some(row as usize)
    }

    /// The tabs, the footer's buttons, the title's close (`storage_title_close`) and the listed items' icon cells on
    /// screen (for the test driver): `storage_tab:<n>`, `storage_item:<id>`.
    pub fn button_boxes(&self, assets: &Assets, info: &HashMap<u32, ItemInfo>, names: Names) -> Vec<(String, [f32; 4])> {
        if !self.frame.open {
            return Vec::new();
        }
        let place = |local: [f32; 2], size: [f32; 2]| {
            let [x, y] = self.frame.at(local);
            [x, y, size[0], size[1]]
        };
        let ([x, y], _) = STRIPS[usize::from(assets.plain())];
        let tabs = strip_tabs(assets.plain()).iter().enumerate();
        let tabs = tabs.map(|(band, tab)| (format!("storage_tab:{tab}"), place([x, y + band as f32 * TAB_HEIGHT], [SIDE, TAB_HEIGHT])));
        let mut boxes: Vec<_> = tabs.collect();
        boxes.extend(self.boxes(assets.plain()).into_iter().map(|(tab, at, size)| (format!("storage_box:{tab}"), place(at, [size; 2]))));
        // The older footer's Sort/Back is `storage_sort` too.
        for (hit, at, size) in self.buttons(assets.plain()) {
            let name = match hit {
                Hit::Close => "storage_close",
                Hit::Find => "storage_find",
                Hit::Search => "storage_search",
                _ => "storage_sort",
            };
            boxes.push((name.into(), place(at, size)));
        }
        boxes.push(("storage_title_close".into(), place(self.frame.close_button(), window::BUTTON_SIZE)));
        if self.sorting {
            for line in 0..3 {
                boxes.push((format!("storage_sort:{line}"), place(self.sort_line_at(line), SORT_SIZE)));
            }
        }
        let listed = self.listed(info, names);
        let bar_boxes = |name: &str, bar: window::ScrollBar| {
            bar.boxes().into_iter().flatten().zip(["up", "down", "thumb"]).map(move |(area, part)| (format!("{name}_scroll_{part}"), area)).collect::<Vec<_>>()
        };
        boxes.extend(bar_boxes("storage", self.bar(listed.len())));
        let rows = listed.into_iter().skip(self.scroll).take(self.rows).enumerate();
        boxes.extend(rows.map(|(row, item)| (format!("storage_item:{}", item.id), place([CELL_X, ROWS_TOP + row as f32 * CELL], [CELL, CELL]))));
        // Each open list window's rows: `storage_cat<tab>_item:<id>` (`storage_found_item:<id>` for the Search
        // window), its grip `storage_cat<tab>_resize` (`storage_found_resize`), and its scroll bar's parts while it
        // shows, as the main window's: `storage_scroll_up`, `_down`, `_thumb`; `storage_cat<tab>_scroll_up`...
        let windows = (0..TABS).map(List::Tab).chain([List::Search]);
        for which in windows.filter(|&which| self.list_window(which).frame.open) {
            let name = match which {
                List::Tab(tab) => format!("storage_cat{tab}"),
                List::Search => "storage_found".to_owned(),
            };
            let window = self.list_window(which);
            let listed = self.list(which, info, names);
            boxes.extend(bar_boxes(&name, window.bar(listed.len())));
            let rows = listed.into_iter().skip(window.scroll).take(window.rows()).enumerate();
            boxes.extend(rows.map(|(row, item)| {
                let [x, y] = window.frame.at([CATEGORY_POINTER[0], ROWS_TOP + row as f32 * CELL]);
                (format!("{name}_item:{}", item.id), [x, y, CATEGORY_POINTER[1] - CATEGORY_POINTER[0], CELL])
            }));
            let [x, y] = window.frame.at([window.size[0] - window::GRIP, window.size[1] - window::GRIP]);
            boxes.push((format!("{name}_resize"), [x, y, window::GRIP, window::GRIP]));
            if which == List::Search {
                let [x, y] = window.frame.at(window.frame.close_button());
                boxes.push(("storage_found_close".into(), [x, y, 11.0, 11.0]));
            }
        }
        boxes
    }

    /// A line of the sort box's list, in the window.
    // ponytail: the list opens upward from the box, in the box's own size, so it stays within the window.
    fn sort_line_at(&self, line: usize) -> [f32; 2] {
        let [x, y] = self.footer_at(SORT_AT);
        [x, y - (3 - line) as f32 * SORT_SIZE[1]]
    }

    /// Each category's box in the footer: its tab, its place in the window and its size; the game's eight tiles, or the
    /// older footer's seven checkboxes.
    fn boxes(&self, plain: bool) -> Vec<(usize, [f32; 2], f32)> {
        if plain {
            let [x, step] = CHECK_X[usize::from(self.resized)];
            OLDER_TABS.iter().enumerate().map(|(n, &tab)| (tab, self.footer_at([x + n as f32 * step, CHECK_UP]), CHECK_SIZE)).collect()
        } else {
            (0..TABS).map(|tab| (tab, self.footer_at([BOX_AT[0] + tab as f32 * BOX_STEP, BOX_AT[1]]), BOX_SIZE)).collect()
        }
    }

    /// The footer's buttons and its text box, in the order a press tries them: each one's hit, place in the window and
    /// size. The older footer's Sort is a line of the sort box's list (by name, up), and Back the first (as they came).
    fn buttons(&self, plain: bool) -> Vec<(Hit, [f32; 2], [f32; 2])> {
        if plain {
            let sort = if self.order == Order::Base { Order::Up } else { Order::Base };
            vec![
                (Hit::SortLine(sort), self.footer_at(PLAIN_SORT), BUTTON_SIZE),
                (Hit::Find, self.footer_at(PLAIN_FIND), BUTTON_SIZE),
                (Hit::Search, self.footer_at(PLAIN_BOX), PLAIN_BOX_SIZE),
            ]
        } else {
            vec![
                (Hit::Sort, self.footer_at(SORT_AT), SORT_SIZE),
                (Hit::Close, self.footer_at(CLOSE), BUTTON_SIZE),
                (Hit::Find, self.footer_at(FIND), FIND_SIZE),
                (Hit::Search, self.search_at(), SEARCH_SIZE),
            ]
        }
    }

    /// Its rows.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The list's first row shown.
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Takes `rows` as far as the grip would go at this screen size.
    pub fn set_rows(&mut self, rows: usize) {
        self.rows = rows.clamp(least_rows(), most_rows(crate::screen()[1]));
    }

    /// The corner grip on screen while the window is open (for the test driver).
    pub fn grip_box(&self) -> Option<[f32; 4]> {
        let [x, y] = self.frame.at([WIDTH - window::GRIP, self.height() - window::GRIP]);
        (self.frame.open && !self.frame.minimized).then_some([x, y, window::GRIP, window::GRIP])
    }

    /// Whether `cursor` is on the corner grip.
    pub fn on_grip(&self, cursor: [f32; 2]) -> bool {
        !self.frame.minimized && self.frame.local(cursor, self.height()).is_some_and(|local| window::on_grip([WIDTH, self.height()], local))
    }

    /// Held by the corner grip at `cursor`.
    pub fn start_resize(&mut self, cursor: [f32; 2]) {
        self.grip.start(cursor, [WIDTH, self.height()]);
    }

    /// While held, the bottom follows the pointer from the press, a row per 32 px (rounding toward the least); returns
    /// whether it's held.
    pub fn resize_to(&mut self, cursor: [f32; 2]) -> bool {
        let Some([_, asked]) = self.grip.asked(cursor) else { return false };
        let rows = self.rows;
        self.set_rows(least_rows() + window::steps(asked, height(least_rows()), CELL, usize::MAX));
        self.resized |= self.rows != rows;
        true
    }

    pub fn stop_resize(&mut self) -> bool {
        self.grip.stop()
    }

    pub fn hit(&self, cursor: [f32; 2], assets: &Assets, info: &HashMap<u32, ItemInfo>, names: Names) -> Option<Hit> {
        let local = self.frame.local(cursor, self.height())?;
        // The sort box's list, while down, is over everything under it.
        if self.sorting
            && let Some(line) = (0..3).find(|&line| contains(self.sort_line_at(line), SORT_SIZE, local))
        {
            return Some(Hit::SortLine([Order::Base, Order::Up, Order::Down][line]));
        }
        // The title bar has the close button only.
        match self.frame.title_hit(local) {
            Some(TitleHit::Minimize) => return Some(Hit::Title(TitleHit::Title)),
            Some(hit) => return Some(Hit::Title(hit)),
            None => {}
        }
        if let Some(tab) = tab_at(local, assets.plain()) {
            return Some(Hit::Tab(tab));
        }
        if let Some((tab, ..)) = self.boxes(assets.plain()).into_iter().find(|&(_, at, size)| contains(at, [size; 2], local)) {
            return Some(Hit::Box(tab));
        }
        if let Some((hit, ..)) = self.buttons(assets.plain()).into_iter().find(|&(_, at, size)| contains(at, size, local)) {
            return Some(hit);
        }
        if window::on_grip([WIDTH, self.height()], local) {
            return Some(Hit::Resize);
        }
        let item = self.row_at(local).and_then(|row| self.listed(info, names).get(self.scroll + row).copied());
        Some(item.map_or(Hit::Window, |item| Hit::Item(item.index)))
    }

    /// The list's scroll bar for `total` rows (none while it loads, or the window is shut or rolled up).
    fn bar(&self, total: usize) -> window::ScrollBar {
        let rows = if self.frame.open && !self.frame.minimized && !self.loading { total } else { 0 };
        let height = self.height() - BAR_SHORT[usize::from(self.resized)];
        window::ScrollBar {
            at: self.frame.at([WIDTH - BAR_AT[0], BAR_AT[1]]),
            height,
            shown: self.rows,
            rows,
            first: self.scroll,
            size: window::ScrollBar::WIDTH,
        }
    }

    /// A press: true when the list's scroll bar took it (an arrow, the track, or the thumb, which is then held).
    pub fn press_bar(&mut self, cursor: [f32; 2], info: &HashMap<u32, ItemInfo>, names: Names) -> bool {
        let bar = self.bar(self.listed(info, names).len());
        let Some(first) = bar.press(cursor, &mut self.thumb) else { return false };
        self.scroll = first;
        true
    }

    /// The same for a list window's bar.
    pub fn press_category_bar(&mut self, which: List, cursor: [f32; 2], info: &HashMap<u32, ItemInfo>, names: Names) -> bool {
        let total = self.list(which, info, names).len();
        let window = self.list_window_mut(which);
        let Some(first) = window.bar(total).press(cursor, &mut window.thumb) else { return false };
        window.scroll = first;
        true
    }

    /// The pointer moved to height `y`: a held thumb takes its list along.
    pub fn drag_thumbs(&mut self, y: f32) {
        if let Some(first) = self.thumb.first(y) {
            self.scroll = first;
        }
        for window in self.categories.iter_mut().chain([&mut self.search_window]) {
            if let Some(first) = window.thumb.first(y) {
                window.scroll = first;
            }
        }
    }

    /// Lets go of any held thumb; whether one was held.
    pub fn drop_thumbs(&mut self) -> bool {
        let lists = self.categories.iter_mut().chain([&mut self.search_window]).fold(false, |any, window| window.thumb.stop() | any);
        self.thumb.stop() | lists
    }

    /// A click: true when it asks to close the storage. A tab keeps the scroll row as far as the new tab's list goes,
    /// and the search box's text. The sort box drops its list; a line of it sets the order.
    pub fn click(&mut self, hit: Hit, info: &HashMap<u32, ItemInfo>, names: Names) -> bool {
        self.typing = hit == Hit::Search;
        let was_sorting = std::mem::take(&mut self.sorting);
        match hit {
            Hit::Title(TitleHit::Close) | Hit::Close => return true,
            Hit::Title(title) => self.frame.click_title(title),
            Hit::Tab(tab) => {
                self.tab = tab;
                let total = self.listed(info, names).len();
                self.scroll = self.scroll.min(total.saturating_sub(self.rows));
            }
            Hit::Sort => self.sorting = !was_sorting,
            Hit::SortLine(order) => self.order = order,
            // A box acts on the press (`toggle_category`); the search button is `search`.
            Hit::Box(_) | Hit::Item(_) | Hit::Search | Hit::Find | Hit::Resize | Hit::Window => {}
        }
        false
    }

    /// The wheel: 3 rows a notch (fewer when fewer show), as far as the list goes.
    pub fn scroll_by(&mut self, notches: i32, info: &HashMap<u32, ItemInfo>, names: Names) {
        let step = WHEEL_ROWS.min(self.rows - 1) as i32;
        let total = self.listed(info, names).len();
        self.scroll = (self.scroll as i32 + notches * step).clamp(0, total.saturating_sub(self.rows) as i32) as usize;
    }

    /// What's under the pointer in a list window: its title (a category window's has no buttons, the Search window's
    /// a close button), a row's item, the grip, or the window.
    pub fn category_hit(&self, which: List, cursor: [f32; 2], info: &HashMap<u32, ItemInfo>, names: Names) -> Option<Hit> {
        let window = self.list_window(which);
        if !window.frame.open {
            return None;
        }
        let local = window.frame.local(cursor, window.height())?;
        if local[1] < TITLE_HEIGHT {
            let close = which == List::Search && window.frame.title_hit(local) == Some(TitleHit::Close);
            return Some(Hit::Title(if close { TitleHit::Close } else { TitleHit::Title }));
        }
        if window::on_grip(window.size, local) {
            return Some(Hit::Resize);
        }
        let item = window.row_at(local).and_then(|row| self.list(which, info, names).get(window.scroll + row).copied());
        Some(item.map_or(Hit::Window, |item| Hit::Item(item.index)))
    }

    /// The wheel over a list window: as the main window's.
    pub fn category_scroll_by(&mut self, which: List, notches: i32, info: &HashMap<u32, ItemInfo>, names: Names) {
        let total = self.list(which, info, names).len();
        let window = self.list_window_mut(which);
        let rows = window.rows();
        let step = WHEEL_ROWS.min(rows.saturating_sub(1)).max(1) as i32;
        window.scroll = (window.scroll as i32 + notches * step).clamp(0, total.saturating_sub(rows) as i32) as usize;
    }

    /// Typing while the search field has the caret: the list doesn't filter (the search button does).
    pub fn type_text(&mut self, text: &str) {
        self.search.extend(text.chars().filter(|character| !character.is_control()));
        self.search.truncate(crate::chat::capped(&self.search, SEARCH_BYTES).len());
    }

    /// A key while the search field has the caret (Esc goes to the Esc order first): Enter is the search button and the
    /// caret stays; Backspace takes a character; the rest type. Whether the Search window opened.
    pub fn key(&mut self, key: &Key, text: &str) -> bool {
        match key {
            Key::Named(NamedKey::Enter) => return self.search(),
            Key::Named(NamedKey::Backspace) => {
                self.search.pop();
            }
            _ => self.type_text(text),
        }
        false
    }

    pub fn icons(&self, info: &HashMap<u32, ItemInfo>) -> Vec<String> {
        if !self.frame.open {
            return Vec::new();
        }
        self.items.iter().filter_map(|item| info.get(&item.id).map(|info| inventory::icon_path(info, item.identified))).collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw<'a>(
        &self,
        layer: &mut Layer<'a>,
        tooltip: &mut Layer<'a>,
        chrome: &'a Chrome,
        assets: &'a Assets,
        icons: &'a HashMap<String, Option<Texture>>,
        items: &HashMap<u32, ItemInfo>,
        (messages, cards, makers): (&[String], &CardNames, &HashMap<u32, Option<String>>),
        font: &Font,
        pointer: ([f32; 2], bool),
        caret: bool,
    ) {
        if !self.frame.open {
            return;
        }
        let at = |local: [f32; 2]| self.frame.at(local);
        self.frame.draw_bar(layer, chrome);
        self.frame.draw_bare_title(layer, chrome, title(&self.name, messages), pointer.0);
        let names = (messages, cards, makers);
        let hit = self.hit(pointer.0, assets, items, names);
        let look = |target: Hit| {
            let hovered = hit == Some(target);
            usize::from(hovered) + usize::from(hovered && pointer.1)
        };
        let h = self.height();

        // Body: the side pieces, the tab strip over the left one, white beside it, then each row's cell and white.
        let [left, right] = &assets.side;
        for step in 0..((h - 38.0) / 8.0).ceil() as usize {
            let y = TITLE_HEIGHT + step as f32 * 8.0;
            layer.sprites.push((left, at([0.0, y]), left.size));
            layer.sprites.push((right, at([WIDTH - SIDE, y]), right.size));
        }
        let band = strip_tabs(assets.plain()).iter().position(|&tab| tab == self.tab);
        if let Some(strip) = band.and_then(|band| assets.tabs.get(band)) {
            layer.sprites.push((strip, at(STRIPS[usize::from(assets.plain())].0), strip.size));
        }
        layer.sprites.push((&chrome.white, at([SIDE, TITLE_HEIGHT]), [STRIP_WHITE, h - 38.0]));
        let rows = if self.loading { 0 } else { self.rows };
        for row in 0..rows {
            let top = ROWS_TOP + row as f32 * CELL;
            layer.sprites.push((&assets.cell, at([CELL_X, top]), assets.cell.size));
            layer.sprites.push((&chrome.white, at([ROW_WHITE[0], top]), [ROW_WHITE[1] - ROW_WHITE[0], CELL]));
        }
        // Each row's item: the icon, its amount outlined, the name in its enchants' colour, the grade.
        for (row, item) in self.listed(items, names).into_iter().skip(self.scroll).take(rows).enumerate() {
            let top = ROWS_TOP + row as f32 * CELL;
            let place = at([CELL_X, top]);
            let info = items.get(&item.id);
            if let Some(Some(icon)) = info.and_then(|info| icons.get(&inventory::icon_path(info, item.identified))) {
                layer.sprites.push((icon, offset(place, [ICON_OFFSET, ICON_OFFSET]), icon.size));
            }
            let amount = item.amount.to_string();
            let corner = offset(place, inventory::amount_at(item.amount));
            for step in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
                layer.texts.push((amount.clone(), offset(corner, step), [255; 3]));
            }
            layer.texts.push((amount, corner, [0, 0, 0]));
            let (name, maker) = inventory::full_name_maker(items, cards, messages, makers, item, false);
            let color = name_color(inventory::enchants(item, items));
            let lines = name_lines(font, &name);
            for (number, (start, line)) in lines.iter().enumerate() {
                let y = if lines.len() == 1 { NAME_TOP } else { NAME_LINES[number] };
                let mut x = NAME_X;
                for (piece, color) in line_pieces(*start, line, maker.as_ref(), color) {
                    layer.texts.push((piece.clone(), at([x + 1.0, top + y + 1.0]), NAME_SHADOW));
                    layer.texts.push((piece.clone(), at([x, top + y]), color));
                    x += font.width(&piece);
                }
            }
            if let Some(grade) = assets.grades.get(usize::from(item.grade).wrapping_sub(1)) {
                layer.sprites.push((grade, offset(place, [4.0, 16.0]), grade.size));
            }
            if contains(place, [CELL, CELL], pointer.0) {
                let name = inventory::option_text(messages, &inventory::full_name(items, cards, messages, makers, item, true), item);
                window::tooltip(tooltip, chrome, font, &name, offset(place, [0.0, -NAME_BOX_ABOVE]), inventory::name_color(item, items));
            }
        }

        if self.loading {
            self.draw_panel(layer, chrome, assets, messages, font);
        }

        // Footer: the count (red when full, none while loading), the search box, its button, Close; or the older
        // footer's text box, Find and Sort or Back.
        let [left, middle, right] = &assets.footer;
        let footer_top = h - FOOTER_HEIGHT;
        layer.sprites.push((left, at([0.0, footer_top]), left.size));
        layer.sprites.push((middle, at([left.size[0], footer_top]), [WIDTH - left.size[0] - right.size[0], FOOTER_HEIGHT]));
        layer.sprites.push((right, at([WIDTH - right.size[0], footer_top]), right.size));
        // The category boxes along the footer's top row, on or off; each names its category, 20 px above it.
        for (tab, place, size) in self.boxes(assets.plain()) {
            let off = usize::from(self.mask & 1 << tab == 0);
            let image = match &assets.look {
                Look::Game { boxes, .. } => boxes[tab][off].as_ref(),
                Look::Plain { check, .. } => Some(&check[off]),
            };
            if let Some(image) = image {
                layer.sprites.push((image, at(place), [size; 2]));
            }
            let name = messages.get(CATEGORY_TITLES[tab]).map_or("", String::as_str);
            if contains(at(place), [size; 2], pointer.0) && !name.is_empty() {
                window::tooltip(tooltip, chrome, font, name, at(offset(place, [0.0, -20.0])), [255; 3]);
            }
        }
        layer.sprites.push((&assets.count, at(self.footer_at(COUNT_ICON)), assets.count.size));
        if !self.loading {
            let count = self.count[0].to_string();
            let [x, y] = self.footer_at(COUNT);
            layer.texts.push((count.clone(), at([x, y]), count_color(self.count)));
            layer.texts.push((format!("/{}", self.count[1]), at([x + 1.0 + font.width(&count), y]), [0, 0, 0]));
        }
        let shown = if self.typing && caret { format!("{}|", self.search) } else { self.search.clone() };
        match &assets.look {
            Look::Game { search_box, search, .. } => {
                layer.sprites.push((search_box, at(self.search_at()), SEARCH_SIZE));
                layer.texts.push((window::fit(font, &shown, SEARCH_SIZE[0] - 6.0), at(offset(self.search_at(), [3.0, 3.0])), [0, 0, 0]));
                let find = &search[look(Hit::Find)];
                layer.sprites.push((find, at(self.footer_at(FIND)), find.size));
                layer.sprites.push((&assets.close[look(Hit::Close)], at(self.footer_at(CLOSE)), BUTTON_SIZE));
            }
            Look::Plain { find, sort, back, fill, .. } => {
                for (target, place, size) in self.buttons(true) {
                    let button = match target {
                        Hit::Search => {
                            layer.sprites.push((fill, at(place), size));
                            layer.texts.push((window::fit(font, &shown, size[0] - 4.0), at(offset(place, [2.0, 1.0])), [0, 0, 0]));
                            continue;
                        }
                        Hit::Find => find,
                        Hit::SortLine(Order::Up) => sort,
                        _ => back,
                    };
                    layer.sprites.push((&button[look(target)], at(place), size));
                }
            }
        }
        layer.sprites.push((&assets.resize, at([WIDTH - window::GRIP, h - window::GRIP]), assets.resize.size));
        self.bar(self.listed(items, names).len()).draw(layer, chrome);
        // The sort box showing the chosen line, and its list while down.
        let Look::Game { sort: [back, arrow], .. } = &assets.look else { return };
        let line = |order: Order| messages.get(SORT_LINES[order as usize]).map_or("", String::as_str);
        let sort_at = self.footer_at(SORT_AT);
        layer.sprites.push((back, at(sort_at), back.size));
        layer.sprites.push((arrow, at([sort_at[0] + SORT_SIZE[0] - arrow.size[0], sort_at[1]]), arrow.size));
        layer.texts.push((window::fit(font, line(self.order), back.size[0] - 4.0), at(offset(sort_at, [3.0, 3.0])), [0, 0, 0]));
        if self.sorting {
            for (number, order) in [Order::Base, Order::Up, Order::Down].into_iter().enumerate() {
                let place = self.sort_line_at(number);
                let lit = hit == Some(Hit::SortLine(order));
                layer.sprites.push((&chrome.white, at(place), SORT_SIZE));
                layer.texts.push((line(order).to_owned(), at(offset(place, [3.0, 3.0])), if lit { [0, 0, 0xFF] } else { [0, 0, 0] }));
            }
        }
    }
}

impl Storage {
    /// The loading panel: white over the rows, the boxes, the poring and the three lines.
    fn draw_panel<'a>(&self, layer: &mut Layer<'a>, chrome: &'a Chrome, assets: &'a Assets, messages: &[String], font: &Font) {
        let at = |local: [f32; 2]| self.frame.at(local);
        layer.sprites.push((&chrome.white, at([CELL_X, ROWS_TOP]), [ROW_WHITE[1] - CELL_X, self.rows as f32 * CELL]));
        let [[x, y, w, h], inner, white] = PANEL;
        for [px, py, pw, ph] in window::rounded_outline([w, h]) {
            layer.sprites.push((&assets.panel[0], at([x + px, y + py]), [pw, ph]));
        }
        for (texture, [x, y, w, h]) in [(&assets.panel[1], inner), (&chrome.white, white)] {
            for [px, py, pw, ph] in window::rounded_fill([w, h]) {
                layer.sprites.push((texture, at([x + px, y + py]), [pw, ph]));
            }
        }
        if let Some(poring) = &assets.poring {
            layer.sprites.push((poring, at(PANEL_PORING), poring.size));
        }
        for (id, y, color) in PANEL_LINES {
            let line = messages.get(id).map_or("", String::as_str);
            let x = PANEL_TEXT[0] + ((PANEL_TEXT[1] - font.width(line)) / 2.0).floor();
            layer.texts.push((line.to_owned(), at([x, y]), color));
        }
    }

    /// A list window: the title bar (a category window's with no buttons, the Search window's with a close button), a
    /// white body, a cell and the item for each row, the footer and the grip.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_category<'a>(
        &self,
        which: List,
        layer: &mut Layer<'a>,
        tooltip: &mut Layer<'a>,
        chrome: &'a Chrome,
        assets: &'a Assets,
        icons: &'a HashMap<String, Option<Texture>>,
        items: &HashMap<u32, ItemInfo>,
        (messages, cards, makers): (&[String], &CardNames, &HashMap<u32, Option<String>>),
        font: &Font,
        pointer: [f32; 2],
    ) {
        let category = self.list_window(which);
        if !category.frame.open {
            return;
        }
        let at = |local: [f32; 2]| category.frame.at(local);
        let [w, h] = category.size;
        let message = |id: usize| messages.get(id).map_or("", String::as_str);
        match which {
            List::Tab(tab) => category.frame.draw_title_only(layer, chrome, message(CATEGORY_TITLES[tab])),
            List::Search => {
                category.frame.draw_bar(layer, chrome);
                category.frame.draw_bare_title(layer, chrome, message(SEARCH_TITLE), pointer);
            }
        }
        layer.sprites.push((&chrome.white, at([0.0, TITLE_HEIGHT]), [w, h - 38.0]));
        for row in 0..category.rows() {
            layer.sprites.push((&assets.cell, at([CATEGORY_CELL_X, ROWS_TOP + row as f32 * CELL]), assets.cell.size));
        }
        for (row, item) in self.list(which, items, (messages, cards, makers)).into_iter().skip(category.scroll).take(category.rows()).enumerate() {
            let top = ROWS_TOP + row as f32 * CELL;
            let place = at([CATEGORY_CELL_X, top]);
            let info = items.get(&item.id);
            if let Some(Some(icon)) = info.and_then(|info| icons.get(&inventory::icon_path(info, item.identified))) {
                layer.sprites.push((icon, offset(place, [ICON_OFFSET, ICON_OFFSET]), icon.size));
            }
            let amount = item.amount.to_string();
            let corner = offset(place, inventory::amount_at(item.amount));
            for step in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
                layer.texts.push((amount.clone(), offset(corner, step), [255; 3]));
            }
            layer.texts.push((amount, corner, [0, 0, 0]));
            let (name, _) = inventory::full_name_maker(items, cards, messages, makers, item, false);
            let name = window::fit(font, &name, w - 76.0);
            layer.texts.push((name.clone(), at([CATEGORY_NAME_X + 1.0, top + NAME_TOP + 1.0]), NAME_SHADOW));
            layer.texts.push((name, at([CATEGORY_NAME_X, top + NAME_TOP]), name_color(inventory::enchants(item, items))));
            if let Some(grade) = assets.grades.get(usize::from(item.grade).wrapping_sub(1)) {
                layer.sprites.push((grade, offset(place, [4.0, 16.0]), grade.size));
            }
            // The name box comes up over the pointer's cell, 10 px right of the drawn one.
            let pointer_cell = at([CATEGORY_POINTER[0], top]);
            if contains(pointer_cell, [CATEGORY_POINTER[1] - CATEGORY_POINTER[0], CELL], pointer) {
                let name = inventory::option_text(messages, &inventory::full_name(items, cards, messages, makers, item, true), item);
                window::tooltip(tooltip, chrome, font, &name, offset(at([NAME_X - CELL_X, top]), [0.0, -NAME_BOX_ABOVE]), inventory::name_color(item, items));
            }
        }
        let [left, middle, right] = &assets.bar;
        let footer_top = h - CATEGORY_FOOTER;
        layer.sprites.push((left, at([0.0, footer_top]), left.size));
        layer.sprites.push((middle, at([left.size[0], footer_top]), [w - left.size[0] - right.size[0], CATEGORY_FOOTER]));
        layer.sprites.push((right, at([w - right.size[0], footer_top]), right.size));
        layer.sprites.push((&assets.resize, at([w - window::GRIP, h - window::GRIP]), assets.resize.size));
        category.bar(self.list(which, items, (messages, cards, makers)).len()).draw(layer, chrome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizes_its_height_in_the_games_steps() {
        // h = 74 + 32 a row: 458, 490, 522; up to 0.7 of the screen, only 12 under 700.
        assert_eq!([12, 13, 14].map(height), [458.0, 490.0, 522.0]);
        assert_eq!([600.0, 699.0, 768.0, 1080.0].map(most_rows), [12, 12, 14, 21]);
        // The older window: 8 rows at 330, then the same 32 px steps.
        assert_eq!((height(LEAST_ROWS[1]), [600.0, 768.0].map(|screen| most_rows_from(LEAST_ROWS[1], screen))), (330.0, [10, 14]));
        let mut storage = Storage::default();
        assert_eq!((storage.rows(), storage.frame.position), (LEAST_ROWS[0], [360.0, 200.0]));
        storage.open(String::new());
        assert!(!storage.resized);
        let corner = storage.frame.at([WIDTH - 5.0, storage.height() - 5.0]);
        assert!(storage.on_grip(corner));
        storage.start_resize(corner);
        // 31 px down isn't a row yet; 32 is; the width never changes. Once the height changed, the search box moves.
        assert!(storage.resize_to([corner[0] + 100.0, corner[1] + 31.0]));
        assert_eq!(storage.rows(), 12);
        assert_eq!(storage.search_at(), [65.0, 458.0 - 23.0]);
        storage.resize_to([corner[0], corner[1] + 64.0]);
        assert_eq!(storage.rows(), most_rows(crate::screen()[1]).min(14));
        storage.resize_to([corner[0], corner[1] - 500.0]);
        assert_eq!(storage.rows(), LEAST_ROWS[0]);
        assert!(storage.stop_resize() && !storage.resize_to(corner));
        if most_rows(crate::screen()[1]) > LEAST_ROWS[0] {
            assert_eq!(storage.search_at(), [77.0, 458.0 - 23.0]);
        }
        // Kept rows survive the next opening, which counts as changed; a kept value out of range is clamped.
        storage.set_rows(13);
        storage.open("Guild Storage".into());
        assert_eq!(storage.rows(), 13.min(most_rows(crate::screen()[1])));
        assert_eq!(storage.resized, storage.rows() != LEAST_ROWS[0]);
        storage.set_rows(99);
        assert_eq!(storage.rows(), most_rows(crate::screen()[1]));
    }

    use rustnarok_client::net;

    fn item(index: u16, kind: u8, location: u32) -> InventoryItem {
        InventoryItem { index, id: 2220, kind, amount: 1, location, identified: true, ..Default::default() }
    }

    #[test]
    fn sorts_into_the_clients_tabs() {
        let none = HashMap::new();
        let tab = |kind: u8| tab_of(&item(1, kind, 0), &none, false);
        // Use, Cash, Armors, Weapons, (Costumes), Ammo, Card, Etc by the type byte; others nowhere.
        assert_eq!([0, 1, 2].map(tab), [Some(0); 3]);
        assert_eq!(tab(18), Some(1));
        assert_eq!([4, 11, 12, 13, 14].map(tab), [Some(2); 5], "Fly Wing (11) is on Armors");
        assert_eq!([5, 8, 9, 15].map(tab), [Some(3); 4]);
        assert_eq!([10, 16, 17, 19].map(tab), [Some(5); 4]);
        assert_eq!((tab(6), tab(3), tab(7)), (Some(6), Some(7), Some(7)));
        assert_eq!([20, 99].map(tab), [None; 2]);
        // A costume by iteminfo, whatever its type (not by where it's worn).
        let costume = HashMap::from([(2220, ItemInfo { costume: true, ..Default::default() })]);
        assert_eq!(tab_of(&item(1, 4, 0x400), &costume, false), Some(4));
        assert_eq!(tab_of(&item(1, 4, 0x400), &none, false), Some(2));
        assert_eq!(tab_of(&item(1, 4, 0x400), &costume, true), Some(2), "the older window lists it as armour");
    }

    #[test]
    fn picks_tabs_in_29_px_bands() {
        assert_eq!([18.0, 46.0, 47.0, 252.0].map(|y| tab_at([10.0, y], false)), [Some(0), Some(0), Some(1), Some(7)]);
        assert_eq!((tab_at([20.0, 30.0], false), tab_at([5.0, 253.0], false)), (None, None));
        // The older window's seven from y 17, Costumes left out: the fifth band is Ammo, the last runs to 226.
        assert_eq!([17.0, 45.0, 46.0, 133.0, 225.0].map(|y| tab_at([10.0, y], true)), [0, 0, 1, 5, 7].map(Some));
        assert_eq!(tab_at([10.0, 226.0], true), None);
    }

    #[test]
    fn keeps_the_scroll_row_across_tabs() {
        let mut storage = Storage::default();
        storage.open(String::new());
        let none = HashMap::new();
        // 30 usable and 20 etc items: row 4 of Use, over to Etc and back, is still row 4.
        storage.extend((0..30).map(|index| item(index, 0, 0)).chain((30..50).map(|index| item(index, 3, 0))).collect());
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        storage.scroll = 4;
        storage.click(Hit::Tab(7), &none, names);
        assert_eq!(storage.scroll, 4);
        storage.click(Hit::Tab(0), &none, names);
        assert_eq!(storage.scroll, 4);
        // A tab with fewer rows keeps the last there is; the search box's text stays.
        storage.search = "x".into();
        storage.click(Hit::Tab(6), &none, names);
        assert_eq!((storage.scroll, storage.search.as_str()), (0, "x"));
    }

    #[test]
    fn the_wheel_stops_on_the_last_row() {
        let none = HashMap::new();
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        // A full window (as many items as rows) doesn't scroll; one item more scrolls one row, and stays there.
        for (extra, bottom) in [(0, 0), (1, 1)] {
            let mut storage = Storage::default();
            storage.open(String::new());
            storage.extend((0..LEAST_ROWS[0] as u16 + extra).map(|index| item(index, 0, 0)).collect());
            for _ in 0..3 {
                storage.scroll_by(1, &none, names);
                assert_eq!(storage.scroll(), bottom);
            }
            storage.scroll_by(-1, &none, names);
            assert_eq!(storage.scroll(), 0);
        }
    }

    #[test]
    fn the_lists_have_scroll_bars_where_the_rows_dont_fit() {
        let none = HashMap::new();
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        let mut storage = Storage::default();
        storage.open(String::new());
        storage.loading = false;
        let [x, y] = storage.frame.position;
        // Twelve rows fit: no bar, and a press there isn't the bar's.
        storage.extend((0..12).map(|index| item(index, 0, 0)).collect());
        assert_eq!(storage.bar(12).boxes(), None);
        assert!(!storage.press_bar([x + 270.0, y + 20.0], &none, names));
        // Twenty rows: the bar at (265, 14), 13 x 389 as the window opens at 458.
        storage.extend((12..20).map(|index| item(index, 0, 0)).collect());
        let bar = storage.bar(20);
        assert_eq!((bar.at, bar.height, bar.shown, bar.rows), ([x + 265.0, y + 14.0], 389.0, 12, 20));
        // The down arrow steps a row, the track under the thumb pages 3, the up arrow steps back.
        assert!(storage.press_bar([x + 270.0, y + 14.0 + 380.0], &none, names));
        assert_eq!(storage.scroll(), 1);
        assert!(storage.press_bar([x + 270.0, y + 14.0 + 370.0], &none, names));
        assert_eq!(storage.scroll(), 4);
        assert!(storage.press_bar([x + 270.0, y + 16.0], &none, names));
        assert_eq!(storage.scroll(), 3);
        assert!(!storage.drop_thumbs());
        // The thumb held and pulled to the bottom shows the last rows; let go, the pointer moves nothing.
        let thumb = storage.bar(20).boxes().unwrap()[2];
        assert!(storage.press_bar([thumb[0] + 5.0, thumb[1] + 5.0], &none, names));
        storage.drag_thumbs(thumb[1] + 400.0);
        assert_eq!(storage.scroll(), 8);
        assert!(storage.drop_thumbs());
        storage.drag_thumbs(0.0);
        assert_eq!(storage.scroll(), 8);
        // No bar while the list loads; once the height has changed the bar is as tall as the rows.
        storage.loading = true;
        assert_eq!(storage.bar(20).boxes(), None);
        storage.loading = false;
        storage.resized = true;
        assert_eq!(storage.bar(20).height, storage.height() - 74.0);
        // A 140 x 145 list window: (125, 14), 13 x 107, for the 3 rows it shows.
        storage.toggle_category(0);
        let [x, y] = storage.categories[0].frame.position;
        let bar = storage.categories[0].bar(20);
        assert_eq!((bar.at, bar.height, bar.shown), ([x + 125.0, y + 14.0], 107.0, 3));
        assert!(storage.press_category_bar(List::Tab(0), [x + 130.0, y + 14.0 + 100.0], &none, names));
        assert_eq!(storage.categories[0].scroll, 1);
        assert!(!storage.press_category_bar(List::Tab(0), [x + 60.0, y + 60.0], &none, names));
    }

    #[test]
    fn sizes_a_category_window_by_its_grip() {
        assert_eq!([139.0, 171.0, 172.0, 400.0].map(|w| category_size([w, 145.0])[0]), [140.0, 140.0, 172.0, 300.0]);
        assert_eq!([150.0, 191.0, 192.0, 400.0].map(|h| category_size([140.0, h])[1]), [145.0, 145.0, 177.0, 305.0]);
        // The pointer box is 10 px right of the drawn cell: x 20 and 51 hit, 10 and 52 don't.
        let category = Category::new(0);
        assert_eq!([20.0, 51.0, 10.0, 52.0].map(|x| category.row_at([x, 20.0])), [Some(0), Some(0), None, None]);
        assert_eq!((category.rows(), category.row_at([30.0, 17.0 + 96.0])), (3, None));
    }

    /// Items named by id: 501 "Red Potion", 502 "Orange Potion", 512 "Apple", 513 "Banana", 514 "apple", 909 "Jellopy".
    fn named() -> HashMap<u32, ItemInfo> {
        [(501, "Red Potion"), (502, "Orange Potion"), (512, "Apple"), (513, "Banana"), (514, "apple"), (909, "Jellopy")]
            .into_iter()
            .map(|(id, name)| (id, ItemInfo { name: name.into(), ..Default::default() }))
            .collect()
    }

    fn stored(index: u16, id: u32, kind: u8) -> InventoryItem {
        InventoryItem { index, id, kind, amount: 1, identified: true, ..Default::default() }
    }

    #[test]
    fn searches_into_its_own_window() {
        let info = named();
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        let mut storage = Storage::default();
        storage.open(String::new());
        storage.extend(vec![stored(1, 501, 0), stored(2, 909, 3), stored(3, 502, 0)]);
        // Typing doesn't filter; an empty box does nothing.
        storage.type_text("Potion");
        assert_eq!(storage.listed(&info, names).len(), 2);
        assert!(!Storage::default().search());
        // The button opens the Search window with the text and empties the box; any tab, case-sensitive.
        assert!(storage.search());
        assert!(storage.search.is_empty() && storage.search_window.frame.open);
        assert_eq!(storage.search_window.frame.position, [510.0, 360.0]);
        let found = |storage: &Storage| storage.list(List::Search, &info, names).iter().map(|item| item.id).collect::<Vec<_>>();
        assert_eq!(found(&storage), [501, 502]);
        storage.type_text("potion");
        storage.search();
        assert!(found(&storage).is_empty());
        // It filters again as the storage changes; Close shuts it.
        storage.type_text("Jell");
        storage.search();
        storage.add(stored(4, 909, 3));
        assert_eq!(found(&storage), [909, 909]);
        storage.close();
        assert!(!storage.search_window.frame.open);
        // Its sizes and pointer box are the category windows'.
        assert_eq!(storage.list_window(List::Search).size, [140.0, 145.0]);
        assert_eq!(storage.search_window.row_at([20.0, 20.0]), Some(0));
    }

    #[test]
    fn loads_until_its_lists_end() {
        // The start opens it loading; the inventory's and cart's ends, or a flagged one, leave it so; its own clears it.
        let mut storage = Storage::default();
        storage.open("Storage".into());
        assert!(storage.loading);
        for (kind, flag) in [(0, 0), (1, 0), (2, 1)] {
            storage.list_end(kind, flag);
            assert!(storage.loading);
        }
        storage.list_end(2, 0);
        assert!(!storage.loading);
        storage.open(String::new());
        storage.list_end(3, 0);
        assert!(!storage.loading);
    }

    #[test]
    fn enter_in_the_box_searches() {
        let info = named();
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        let mut storage = Storage::default();
        storage.open(String::new());
        storage.extend(vec![stored(1, 501, 0), stored(2, 909, 3), stored(3, 502, 0)]);
        storage.typing = true;
        let enter = Key::Named(NamedKey::Enter);
        // An empty box: nothing.
        assert!(!storage.key(&enter, "\r"));
        assert!(!storage.search_window.frame.open);
        for letter in ["P", "o", "t", "x"] {
            storage.key(&Key::Character(letter.into()), letter);
        }
        storage.key(&Key::Named(NamedKey::Backspace), "");
        storage.key(&Key::Character("i".into()), "i");
        assert_eq!(storage.search, "Poti");
        // Enter is the search button; the caret stays for the next search.
        assert!(storage.key(&enter, "\r"));
        assert!(storage.search.is_empty() && storage.typing && storage.search_window.frame.open);
        assert_eq!(storage.list(List::Search, &info, names).iter().map(|item| item.id).collect::<Vec<_>>(), [501, 502]);
    }

    #[test]
    fn orders_every_list() {
        let info = named();
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        let mut storage = Storage::default();
        storage.open(String::new());
        // Banana, apple, Apple (twice: two stacks), all usable.
        storage.extend(vec![stored(1, 513, 0), stored(2, 514, 0), stored(3, 512, 0), stored(4, 512, 0)]);
        let indices = |storage: &Storage| storage.listed(&info, names).iter().map(|item| item.index).collect::<Vec<_>>();
        assert_eq!(indices(&storage), [1, 2, 3, 4], "Base: as they came");
        storage.click(Hit::SortLine(Order::Up), &info, names);
        assert_eq!(indices(&storage), [3, 4, 1, 2], "Apple, Apple, Banana, apple: byte by byte, stable");
        storage.click(Hit::SortLine(Order::Down), &info, names);
        assert_eq!(indices(&storage), [2, 1, 4, 3], "the same reversed: the two Apples swap");
        // The order holds through closing and opening again; the category windows take it too.
        storage.close();
        storage.open(String::new());
        storage.extend(vec![stored(1, 513, 0), stored(3, 512, 0)]);
        assert_eq!(storage.list(List::Tab(0), &info, names).iter().map(|item| item.index).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(Storage::default().order, Order::Base);
        // The sort box drops its list and a press elsewhere puts it away.
        storage.click(Hit::Sort, &info, names);
        assert!(storage.sorting);
        storage.click(Hit::Window, &info, names);
        assert!(!storage.sorting);
    }

    #[test]
    fn the_older_windows_category_windows_open_in_its_places() {
        assert_eq!([4, 5, 6, 7].map(|tab| category_place(tab, false)), [[210.0, 360.0], [60.0, 360.0], [210.0, 515.0], [60.0, 515.0]]);
        assert_eq!([0, 5, 6, 7].map(|tab| category_place(tab, true)), [[210.0, 50.0], [210.0, 360.0], [60.0, 360.0], [360.0, 360.0]]);
    }

    #[test]
    fn the_box_takes_20_bytes() {
        let mut storage = Storage::default();
        storage.type_text(&"a".repeat(19));
        storage.type_text("bc");
        assert_eq!(storage.search, format!("{}b", "a".repeat(19)));
    }

    #[test]
    fn the_older_footer_has_seven_checkboxes_and_one_sort_button() {
        let info = named();
        let (cards, makers) = (CardNames::default(), HashMap::new());
        let names: Names = (&[], &cards, &makers);
        let mut storage = Storage::default();
        let bottom = storage.height();
        let tabs = |boxes: Vec<(usize, [f32; 2], f32)>| boxes.into_iter().map(|(tab, ..)| tab).collect::<Vec<_>>();
        assert_eq!(tabs(storage.boxes(false)), [0, 1, 2, 3, 4, 5, 6, 7], "the game's eight tiles");
        assert_eq!(storage.boxes(false)[1], (1, [31.0, bottom - 52.0], 23.0));
        assert_eq!(tabs(storage.boxes(true)), [0, 1, 2, 3, 5, 6, 7], "no Costumes");
        assert_eq!(storage.boxes(true)[4], (5, [130.0, bottom - 51.0], 15.0));
        storage.resized = true;
        assert_eq!(storage.boxes(true)[4].1, [131.0, bottom - 51.0], "closer once the height has changed");
        // No Close; one button that sorts by name and then goes back to the order the items came in.
        let hits = |storage: &Storage| storage.buttons(true).into_iter().map(|(hit, ..)| hit).collect::<Vec<_>>();
        assert_eq!(hits(&storage), [Hit::SortLine(Order::Up), Hit::Find, Hit::Search]);
        assert_eq!(storage.buttons(true)[1].1, [216.0, bottom - 25.0]);
        storage.click(Hit::SortLine(Order::Up), &info, names);
        assert_eq!((storage.order, hits(&storage)[0]), (Order::Up, Hit::SortLine(Order::Base)));
        storage.click(Hit::SortLine(Order::Base), &info, names);
        assert_eq!(storage.order, Order::Base);
        assert!(hits(&storage).contains(&Hit::SortLine(Order::Up)));
        assert!(storage.buttons(false).iter().any(|&(hit, ..)| hit == Hit::Close));
    }

    #[test]
    fn reopens_the_categories_that_were_on() {
        let mut storage = Storage::default();
        storage.open(String::new());
        storage.toggle_category(0);
        storage.toggle_category(3);
        assert_eq!(storage.mask, 0b1001);
        assert!(storage.categories[0].frame.open && storage.categories[3].frame.open);
        assert_eq!((storage.categories[0].frame.position, storage.categories[0].size), ([210.0, 50.0], [140.0, 145.0]));
        // Close shuts them all and keeps the mask; the next opening brings them back at 140 × 145.
        storage.categories[0].size = [300.0, 305.0];
        storage.close();
        assert!(storage.categories.iter().all(|category| !category.frame.open) && storage.mask == 0b1001);
        storage.open(String::new());
        assert!(storage.categories[0].frame.open && storage.categories[3].frame.open && !storage.categories[1].frame.open);
        assert_eq!(storage.categories[0].size, [140.0, 145.0]);
        // Esc shuts one and turns its box off: it doesn't come back.
        storage.close_category(0);
        storage.close();
        storage.open(String::new());
        assert_eq!(storage.mask, 0b1000);
        assert!(!storage.categories[0].frame.open && storage.categories[3].frame.open);
    }

    #[test]
    fn keeps_the_order_items_came_in() {
        let mut storage = Storage::default();
        storage.open(String::new());
        storage.extend(vec![item(4, 3, 0), item(2, net::ITEM_HEALING, 0), item(9, 3, 0)]);
        // A stack stays where it is; a new one goes last; a removal closes up.
        storage.add(InventoryItem { amount: 2, ..item(2, net::ITEM_HEALING, 0) });
        storage.add(item(1, 3, 0));
        storage.remove(4, 1);
        assert_eq!(storage.items.iter().map(|item| (item.index, item.amount)).collect::<Vec<_>>(), [(2, 3), (9, 1), (1, 1)]);
    }

    #[test]
    fn takes_the_pointer_on_the_icon_cell_only() {
        let storage = Storage::default();
        assert_eq!(storage.row_at([40.0, 17.0]), Some(0));
        assert_eq!(storage.row_at([71.0, 17.0 + 32.0 * 11.0 + 31.0]), Some(11));
        assert_eq!(storage.row_at([39.0, 20.0]), None);
        assert_eq!(storage.row_at([72.0, 20.0]), None);
        assert_eq!(storage.row_at([50.0, 17.0 + 32.0 * 12.0]), None);
        // The amount's place, as the inventory's cells.
        assert_eq!((inventory::amount_at(999), inventory::amount_at(1000)), ([18.0, 19.0], [4.0, 19.0]));
    }

    #[test]
    fn writes_long_names_on_two_lines() {
        let font = Font::load();
        assert_eq!(name_lines(&font, "Knife"), [(0, "Knife".to_owned())]);
        let long = "Very Very Strong Fire Blade of the Faraway Mountains";
        let lines = name_lines(&font, long);
        assert_eq!(lines.len(), 2);
        // Cut by character: the first line is as much as fits, the second goes on from there.
        assert!(font.width(&lines[0].1) <= NAME_WIDTH);
        assert!(font.width(&long[..lines[0].1.len() + 1]) > NAME_WIDTH);
        assert_eq!(lines[1].0, lines[0].1.len());
        assert!(long.ends_with(&lines[1].1));
        let longer = long.repeat(3);
        let lines = name_lines(&font, &longer);
        assert!(lines[1].1.ends_with("...") && font.width(&lines[1].1) <= NAME_WIDTH);
        // The maker's name keeps its colour across a line.
        let maker = (6..12, inventory::MAKER_COLOR);
        assert_eq!(
            line_pieces(4, "AAbbbbbbCC", Some(&maker), [0, 0, 0]),
            [("AA".to_owned(), [0, 0, 0]), ("bbbbbb".to_owned(), inventory::MAKER_COLOR), ("CC".to_owned(), [0, 0, 0])]
        );
        assert_eq!([0, 1, 2, 4].map(name_color), [[0, 0, 0], ONE_ENCHANT, inventory::ENCHANTED[1], inventory::ENCHANTED[3]]);
    }

    #[test]
    fn counts_red_when_full_and_scrolls_three_rows() {
        assert_eq!(count_color([99, 100]), COUNT_COLOR);
        assert_eq!(count_color([100, 100]), FULL_COLOR);
        let messages = vec!["".to_owned(); 170]
            .into_iter()
            .enumerate()
            .map(|(id, text)| if id == TITLE_MESSAGE { "Storage".to_owned() } else { text })
            .collect::<Vec<_>>();
        assert_eq!((title("", &messages), title("Guild Storage", &messages)), ("Storage", "Guild Storage"));
        assert_eq!(WHEEL_ROWS.min(LEAST_ROWS[0] - 1), 3);
    }
}
