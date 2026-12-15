//! Dealing with another player: the trade window (yours on the left, theirs on the right, zeny under each), and the
//! question when someone asks for a deal.

use std::collections::HashMap;

use rustnarok_client::grf::Grf;
use rustnarok_client::lua::ItemInfo;
use rustnarok_client::net::InventoryItem;
use rustnarok_client::text::Font;

use crate::inventory;
use crate::render::{Gpu, Texture};
use crate::shop::group;
use crate::window::{self, Chrome, Frame, TITLE_HEIGHT};
use crate::{Layer, UI, contains, offset};

// ponytail: places over exchange_bg2.bmp; calibrate against the real client.
const WIDTH: f32 = 560.0;
const HEIGHT: f32 = TITLE_HEIGHT + 360.0;
/// The two item boxes: yours, theirs.
const BOXES: [[f32; 2]; 2] = [[2.0, TITLE_HEIGHT + 3.0], [WIDTH - 3.0 - 275.0, TITLE_HEIGHT + 3.0]];
const BOX_SIZE: [f32; 2] = [275.0, 305.0];
const ROWS: usize = 10;
const ROW: f32 = 30.0;
/// The zeny fields under each box.
const ZENY: [[f32; 2]; 2] = [[160.0, TITLE_HEIGHT + 311.0], [440.0, TITLE_HEIGHT + 311.0]];
const ZENY_SIZE: [f32; 2] = [74.0, 17.0];
const BUTTON: [f32; 2] = [42.0, 20.0];
const BUTTON_TOP: f32 = HEIGHT - 4.0 - BUTTON[1];
const OK: [f32; 2] = [5.0, BUTTON_TOP];
const EXCHANGE: [f32; 2] = [260.0, BUTTON_TOP];
const CANCEL: [f32; 2] = [510.0, BUTTON_TOP];
/// "Screenshot Trade": its box, and its label in red.
const SHOT_BOX: [f32; 2] = [105.0, 359.0];
const SHOT_BOX_SIZE: [f32; 2] = [10.0, 10.0];
const SHOT_LABEL: [f32; 2] = [123.0, 356.0];
const SHOT_LABEL_MESSAGE: usize = 1831;
/// "[Trade_%s]": the trade screenshot's tag, the partner's name in it.
pub const SHOT_TAG: usize = 1832;
/// The title bar's two captions: "Trade : ", then the partner.
const CAPTION: [f32; 2] = [12.0, 1.0];
const PARTNER: [f32; 2] = [62.0, 1.0];
const FIELD: [u8; 4] = [0xDD, 0xDD, 0xDD, 0xFF];
const LOCKED: [u8; 4] = [0xCC, 0xCC, 0xCC, 0xFF];
/// What a deal holds at most, kinds of items.
pub const MOST_ITEMS: usize = 10;
/// The most zeny a deal takes.
pub const MOST_ZENY: u32 = 1_000_000_000;
/// Typed past the most: "the most is 1,000,000,000".
pub const ZENY_TOO_MUCH: usize = 2467;
/// "Only the numbers (0~9) are available."
pub const DIGITS_ONLY: usize = 602;
/// Equip, unequip or use while trading.
pub const NO_USE: usize = 1699;
/// An item offered already; more than ten kinds.
const OVERLAP: usize = 51;
const FULL: usize = 297;

pub struct Assets {
    background: Texture,
    slot: Texture,
    /// Normal, hovered, pressed; then the greyed-out one.
    ok: [Texture; 4],
    exchange: [Texture; 4],
    cancel: [Texture; 3],
    field: Texture,
    locked: Texture,
    /// The Screenshot Trade box: off, on.
    check: [Texture; 2],
}

impl Assets {
    pub fn load(gpu: &Gpu, grf: &Grf) -> Self {
        let image = |name: &str| gpu.load_texture(grf, &format!("{UI}{name}.bmp"), false);
        Self {
            background: image("basic_interface\\exchange_bg2"),
            slot: image("basic_interface\\itemwin_mid"),
            ok: ["btn_ok", "btn_ok_a", "btn_ok_b", "btn_ok_dis"].map(image),
            exchange: ["btn_exchange", "btn_exchange_a", "btn_exchange_b", "btn_exchange_dis"].map(image),
            cancel: ["btn_cancel", "btn_cancel_a", "btn_cancel_b"].map(image),
            field: gpu.solid(FIELD),
            locked: gpu.solid(LOCKED),
            check: ["checkbox_0", "checkbox_1"].map(image),
        }
    }
}

/// A character's C-Code (so a fake name with the same look still shows another code): the ID's digits, each swapped
/// through "3867012495", without leading zeros, and "-" before the last three (150004 is "813-330"; 0 is empty).
pub fn c_code(id: u32) -> String {
    let swap = |digits: String| digits.bytes().map(|digit| char::from(b"3867012495"[usize::from(digit - b'0')])).collect::<String>();
    match id {
        0 => String::new(),
        1..1000 => swap(id.to_string()),
        _ => format!("{}-{}", swap((id / 1000).to_string()), swap(format!("{:03}", id % 1000))),
    }
}

/// The answer to a deal request (0x00e7): the red line it prints, if any. 3 opens the deal.
pub fn answer_line(result: u8) -> Option<usize> {
    match result {
        0..=2 => Some(70 + usize::from(result)),
        4 => Some(69),
        5 => Some(1708),
        _ => None,
    }
}

/// A zeny amount's colours by its size: the text's, and its outline's if it has one.
pub fn zeny_colors(zeny: u64) -> ([u8; 3], Option<[u8; 3]>) {
    const RED: Option<[u8; 3]> = Some([255, 0, 0]);
    const BLACK: Option<[u8; 3]> = Some([0, 0, 0]);
    const BLUE: Option<[u8; 3]> = Some([0, 0, 255]);
    match zeny {
        1_000_000_000.. => ([255, 0, 127], RED),
        100_000_000.. => ([200, 200, 100], BLACK),
        10_000_000.. => ([255, 0, 0], None),
        1_000_000.. => ([0, 255, 0], BLACK),
        100_000.. => ([0, 0, 255], None),
        10_000.. => ([255, 30, 255], None),
        1_000.. => ([255, 255, 0], RED),
        100.. => ([0, 255, 255], BLUE),
        10.. => ([200, 0, 200], BLUE),
        _ => ([0, 255, 255], BLACK),
    }
}

/// Where the window opens, every time: by the screen's size.
pub fn position(screen: [f32; 2]) -> [f32; 2] {
    [(screen[0] - 640.0) / 2.0 + 100.0, 100.0 * screen[1] / 480.0]
}

/// What the player does with an item while a deal is on.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ItemAction {
    /// Use or equip.
    Use,
    Unequip,
    /// Let go on the ground, the storage, the cart, the equipment window or an NPC's list.
    DropOn,
}

/// Whether a deal refuses the action: `Some(Some(line))` with a line, `Some(None)` silently, `None` lets it be.
pub fn refusal(trading: bool, action: ItemAction) -> Option<Option<usize>> {
    match action {
        _ if !trading => None,
        ItemAction::Use | ItemAction::Unequip => Some(Some(NO_USE)),
        ItemAction::DropOn => Some(None),
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Hit {
    Ok,
    Exchange,
    Cancel,
    Zeny,
    Screenshot,
    /// An item in a box (0 yours, 1 theirs) by row.
    Item(usize, usize),
    /// Your box, where items are let go.
    Yours,
    Window,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    /// Lock your side in (with the zeny typed).
    Lock(u32),
    Exchange,
    Cancel,
}

pub struct Trade {
    pub frame: Frame,
    /// "Trade : ", and the partner: name, level and C-Code.
    pub caption: String,
    pub title: String,
    /// Yours and theirs.
    pub items: [Vec<InventoryItem>; 2],
    /// Their zeny; yours is typed in.
    pub their_zeny: u32,
    pub typed: String,
    pub typing: bool,
    /// Each side locked in (yours, theirs).
    pub locked: [bool; 2],
    /// The item asked to go in (inventory index, amount), until the server says; one at a time.
    pub pending: Option<(u16, u32)>,
    /// OK, Cancel and Trade, once pressed, wait for the server.
    pub ok_pressed: bool,
    pub cancelled: bool,
    pub exchanged: bool,
    /// Screenshot Trade, off each time the window opens: Trade takes a screenshot first, and goes out once it's saved
    /// (`shot_wait`).
    pub screenshot: bool,
    pub shot_wait: bool,
}

impl Trade {
    pub fn new(caption: String, title: String, screen: [f32; 2]) -> Self {
        let mut frame = Frame::new(position(screen), WIDTH);
        frame.open = true;
        Self {
            frame,
            caption,
            title,
            items: [Vec::new(), Vec::new()],
            their_zeny: 0,
            typed: "0".to_owned(),
            typing: false,
            locked: [false; 2],
            pending: None,
            ok_pressed: false,
            cancelled: false,
            exchanged: false,
            screenshot: false,
            shot_wait: false,
        }
    }

    pub fn height(&self) -> f32 {
        HEIGHT
    }

    pub fn hit(&self, cursor: [f32; 2]) -> Option<Hit> {
        let local = self.frame.local(cursor, HEIGHT)?;
        for (place, hit) in [(OK, Hit::Ok), (EXCHANGE, Hit::Exchange), (CANCEL, Hit::Cancel)] {
            if contains(place, BUTTON, local) {
                return Some(hit);
            }
        }
        if contains(ZENY[0], ZENY_SIZE, local) {
            return Some(Hit::Zeny);
        }
        if contains(SHOT_BOX, SHOT_BOX_SIZE, local) {
            return Some(Hit::Screenshot);
        }
        for (side, corner) in BOXES.iter().enumerate() {
            if contains(*corner, BOX_SIZE, local) {
                let row = ((local[1] - corner[1]) / ROW) as usize;
                if row < self.items[side].len() {
                    return Some(Hit::Item(side, row));
                }
                return Some(if side == 0 { Hit::Yours } else { Hit::Window });
            }
        }
        Some(Hit::Window)
    }

    /// Whether items can still go in on your side.
    pub fn open_for_items(&self) -> bool {
        !self.locked[0]
    }

    /// Whether this inventory item may go in: the line saying why not (`Some(None)`: dropped silently, an add is
    /// still on its way).
    pub fn refuse_offer(&self, index: u16) -> Option<Option<usize>> {
        if self.items[0].iter().any(|item| item.index == index) || self.pending.is_some_and(|(pending, _)| pending == index) {
            return Some(Some(OVERLAP));
        }
        if self.items[0].len() >= MOST_ITEMS {
            return Some(Some(FULL));
        }
        self.pending.is_some().then_some(None)
    }

    /// Their zeny as shown: "0" until they press OK.
    pub fn their_zeny_shown(&self) -> u32 {
        if self.locked[1] { self.their_zeny } else { 0 }
    }

    pub fn click(&mut self, hit: Hit) -> Option<Action> {
        self.typing = hit == Hit::Zeny && !self.locked[0];
        match hit {
            Hit::Cancel if !self.cancelled => {
                self.cancelled = true;
                Some(Action::Cancel)
            }
            Hit::Ok if !self.locked[0] && !self.ok_pressed => {
                self.ok_pressed = true;
                Some(Action::Lock(self.typed.parse().unwrap_or(0)))
            }
            Hit::Exchange if self.exchange_enabled() => {
                self.exchanged = true;
                self.shot_wait = self.screenshot;
                Some(Action::Exchange)
            }
            Hit::Screenshot => {
                self.screenshot ^= true;
                None
            }
            _ => None,
        }
    }

    /// OK, Trade, Cancel and our zeny field on screen, by name.
    pub fn button_boxes(&self) -> Vec<(String, [f32; 4])> {
        [
            ("trade_ok", OK, BUTTON),
            ("trade_exchange", EXCHANGE, BUTTON),
            ("trade_cancel", CANCEL, BUTTON),
            ("trade_zeny", ZENY[0], ZENY_SIZE),
            ("trade_screenshot", SHOT_BOX, SHOT_BOX_SIZE),
        ]
        .map(|(name, place, size)| {
            let [x, y] = self.frame.at(place);
            (name.to_owned(), [x, y, size[0], size[1]])
        })
        .to_vec()
    }

    /// Trade takes a press while both sides are locked, once.
    pub fn exchange_enabled(&self) -> bool {
        self.locked == [true; 2] && !self.exchanged
    }

    /// Types digits into the zeny. Anything else is refused whole, with the box saying digits only; past the most it is
    /// the most, and a box says so.
    pub fn type_text(&mut self, text: &str) -> Option<usize> {
        let text: String = text.chars().filter(|character| !character.is_control()).collect();
        if !text.chars().all(|character| character.is_ascii_digit()) {
            return Some(DIGITS_ONLY);
        }
        if self.typed == "0" {
            self.typed.clear();
        }
        self.typed.extend(text.chars().take(13usize.saturating_sub(self.typed.len())));
        if self.typed.parse::<u64>().is_ok_and(|zeny| zeny > u64::from(MOST_ZENY)) {
            self.typed = MOST_ZENY.to_string();
            return Some(ZENY_TOO_MUCH);
        }
        None
    }

    pub fn icons(&self, info: &HashMap<u32, ItemInfo>) -> Vec<String> {
        self.items.iter().flatten().filter_map(|item| info.get(&item.id).map(|info| inventory::icon_path(info, item.identified))).collect()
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
        (cards, makers): inventory::Naming,
        messages: &[String],
        font: &Font,
        pointer: ([f32; 2], bool),
        caret: bool,
    ) {
        let at = |local: [f32; 2]| self.frame.at(local);
        // The title bar has no buttons: the two captions only.
        self.frame.draw_bar(layer, chrome);
        for (text, place) in [(&self.caption, CAPTION), (&self.title, PARTNER)] {
            layer.texts.push((text.clone(), at(offset(place, [1.0, 1.0])), [255; 3]));
            layer.texts.push((text.clone(), at(place), [0, 0, 0]));
        }
        let hit = self.hit(pointer.0);
        let look = |target: Hit| {
            let hovered = hit == Some(target);
            usize::from(hovered) + usize::from(hovered && pointer.1)
        };
        layer.sprites.push((&assets.background, at([0.0, TITLE_HEIGHT]), assets.background.size));
        for (side, corner) in BOXES.iter().enumerate() {
            // A locked side greys out; open ones show a slot per row.
            if self.locked[side] {
                layer.sprites.push((&assets.locked, at(*corner), BOX_SIZE));
            } else {
                for row in 0..ROWS {
                    layer.sprites.push((&assets.slot, at(offset(*corner, [1.0, row as f32 * ROW])), [32.0, ROW]));
                }
            }
            for (row, item) in self.items[side].iter().enumerate() {
                let top = offset(*corner, [0.0, row as f32 * ROW]);
                if let Some(Some(icon)) = items.get(&item.id).and_then(|info| icons.get(&inventory::icon_path(info, item.identified))) {
                    layer.sprites.push((icon, at(offset(top, [4.0, 4.0])), icon.size));
                }
                if inventory::tab_of(item.kind) != 1 {
                    let amount = item.amount.to_string();
                    let place = at(offset(top, [28.0 - font.width(&amount), 15.0]));
                    layer.texts.push((amount.clone(), offset(place, [-1.0, -1.0]), [255; 3]));
                    layer.texts.push((amount, place, [0, 0, 0]));
                }
                // The whole name in black; the balloon in the item's colour, with its options' count.
                let name = inventory::full_name(items, cards, messages, makers, item, true);
                layer.texts.push((window::fit(font, &name, 190.0), at(offset(top, [34.0, 9.0])), [0, 0, 0]));
                if hit == Some(Hit::Item(side, row)) {
                    let text = inventory::option_text(messages, &name, item);
                    window::tooltip(tooltip, chrome, font, &text, offset(pointer.0, [0.0, -20.0]), inventory::name_color(item, items));
                }
            }
        }
        // Zeny: yours typed into a grey field until locked, theirs as text.
        if !self.locked[0] {
            layer.sprites.push((&assets.field, at(ZENY[0]), ZENY_SIZE));
        }
        // Each amount in its size's colours.
        let typed = if self.typing && caret { format!("{}|", self.typed) } else { self.typed.clone() };
        let theirs = self.their_zeny_shown();
        for (text, zeny, place) in [(typed, self.typed.parse().unwrap_or(0), ZENY[0]), (group(u64::from(theirs)), u64::from(theirs), ZENY[1])] {
            let (color, outline) = zeny_colors(zeny);
            let place = at(offset(place, [2.0, 2.0]));
            for (step, edge) in outline.into_iter().flat_map(|edge| [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]].map(|step| (step, edge))) {
                layer.texts.push((text.clone(), offset(place, step), edge));
            }
            layer.texts.push((text, place, color));
        }
        let ok = if self.locked[0] || self.ok_pressed { &assets.ok[3] } else { &assets.ok[look(Hit::Ok)] };
        let exchange = if self.exchange_enabled() { &assets.exchange[look(Hit::Exchange)] } else { &assets.exchange[3] };
        // ponytail: there is no greyed-out Cancel; once pressed it stays at rest.
        let cancel = if self.cancelled { &assets.cancel[0] } else { &assets.cancel[look(Hit::Cancel)] };
        for (image, place) in [(ok, OK), (exchange, EXCHANGE), (cancel, CANCEL)] {
            layer.sprites.push((image, at(place), BUTTON));
        }
        layer.sprites.push((&assets.check[usize::from(self.screenshot)], at(SHOT_BOX), SHOT_BOX_SIZE));
        layer.texts.push((messages.get(SHOT_LABEL_MESSAGE).cloned().unwrap_or_default(), at(SHOT_LABEL), [255, 0, 0]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_ids_and_locks_both_sides() {
        assert_eq!(c_code(150_004), "813-330");
        assert_eq!(c_code(150_000), "813-333");
        assert_eq!(c_code(1_000), "8-333");
        assert_eq!(c_code(7), "4");
        assert_eq!(c_code(0), "");
        assert_eq!(c_code(u32::MAX), "0650524-651");
        let mut trade = Trade::new("Trade : ".into(), "Tester2".into(), [1024.0, 768.0]);
        assert_eq!(trade.frame.position, [292.0, 160.0]);
        assert_eq!(trade.type_text("12"), None);
        assert_eq!(trade.type_text("a"), Some(DIGITS_ONLY));
        assert_eq!(trade.type_text("4a"), Some(DIGITS_ONLY), "refused whole");
        assert_eq!(trade.type_text("3"), None);
        assert_eq!(trade.click(Hit::Ok), Some(Action::Lock(123)));
        assert_eq!(trade.click(Hit::Ok), None, "OK greys out at once");
        assert_eq!(trade.click(Hit::Exchange), None);
        trade.locked = [true; 2];
        assert_eq!(trade.click(Hit::Ok), None);
        assert_eq!(trade.click(Hit::Exchange), Some(Action::Exchange));
        assert!(!trade.shot_wait, "no shot unless ticked");
        assert_eq!(trade.click(Hit::Exchange), None, "once");
        assert_eq!(trade.click(Hit::Cancel), Some(Action::Cancel));
        assert_eq!(trade.click(Hit::Cancel), None, "waits for the server");
    }

    #[test]
    fn screenshot_trade_shoots_before_the_trade_goes() {
        let mut trade = Trade::new(String::new(), String::new(), [1024.0, 768.0]);
        assert!(!trade.screenshot, "off at open");
        // The box sits right of OK, on the button row.
        assert_eq!(trade.hit([292.0 + 110.0, 160.0 + 364.0]), Some(Hit::Screenshot));
        assert_eq!(trade.click(Hit::Screenshot), None);
        assert!(trade.screenshot);
        trade.locked = [true; 2];
        assert_eq!(trade.click(Hit::Exchange), Some(Action::Exchange));
        assert!(trade.shot_wait);
        assert_eq!(trade.click(Hit::Screenshot), None);
        assert!(!trade.screenshot, "ticked off again");
    }

    #[test]
    fn colours_zeny_by_its_size() {
        assert_eq!(zeny_colors(1_000_000_000), ([255, 0, 127], Some([255, 0, 0])));
        assert_eq!(zeny_colors(999_999_999), ([200, 200, 100], Some([0, 0, 0])));
        assert_eq!(zeny_colors(10_000_000), ([255, 0, 0], None));
        assert_eq!(zeny_colors(1_000_000), ([0, 255, 0], Some([0, 0, 0])));
        assert_eq!(zeny_colors(100_000), ([0, 0, 255], None));
        assert_eq!(zeny_colors(10_000), ([255, 30, 255], None));
        assert_eq!(zeny_colors(1_000), ([255, 255, 0], Some([255, 0, 0])));
        assert_eq!(zeny_colors(100), ([0, 255, 255], Some([0, 0, 255])));
        assert_eq!(zeny_colors(99), ([200, 0, 200], Some([0, 0, 255])));
        assert_eq!(zeny_colors(0), ([0, 255, 255], Some([0, 0, 0])));
    }

    #[test]
    fn answers_requests_by_number() {
        assert_eq!([0, 1, 2, 3, 4, 5, 6].map(answer_line), [Some(70), Some(71), Some(72), None, Some(69), Some(1708), None]);
    }

    #[test]
    fn caps_zeny_and_shows_theirs_at_ok() {
        let mut trade = Trade::new(String::new(), String::new(), [800.0, 600.0]);
        assert_eq!(trade.frame.position, [180.0, 125.0]);
        assert_eq!(trade.type_text("999999999"), None);
        assert_eq!(trade.type_text("9"), Some(ZENY_TOO_MUCH));
        assert_eq!(trade.typed, "1000000000");
        trade.their_zeny = 500;
        assert_eq!(trade.their_zeny_shown(), 0);
        trade.locked[1] = true;
        assert_eq!(trade.their_zeny_shown(), 500);
    }

    #[test]
    fn takes_one_add_at_a_time_up_to_ten_kinds() {
        let mut trade = Trade::new(String::new(), String::new(), [1024.0, 768.0]);
        assert_eq!(trade.refuse_offer(5), None);
        trade.pending = Some((5, 1));
        assert_eq!(trade.refuse_offer(5), Some(Some(OVERLAP)));
        assert_eq!(trade.refuse_offer(6), Some(None), "one add on its way");
        trade.pending = None;
        trade.items[0] = (0..10).map(|index| InventoryItem { index, ..Default::default() }).collect();
        assert_eq!(trade.refuse_offer(3), Some(Some(OVERLAP)));
        assert_eq!(trade.refuse_offer(20), Some(Some(FULL)));
    }

    #[test]
    fn blocks_items_while_trading() {
        for action in [ItemAction::Use, ItemAction::Unequip, ItemAction::DropOn] {
            assert_eq!(refusal(false, action), None);
        }
        assert_eq!([ItemAction::Use, ItemAction::Unequip].map(|action| refusal(true, action)), [Some(Some(NO_USE)); 2]);
        assert_eq!(refusal(true, ItemAction::DropOn), Some(None));
    }
}
