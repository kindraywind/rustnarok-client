//! Chat rooms: the sign over a room owner's head (title and how full), the room window once inside (talk on the left,
//! who's there on the right), and the window that makes one (Alt+C).

use std::path::{Path, PathBuf};

use rustnarok_client::grf::Grf;
use rustnarok_client::text::Font;

use crate::render::{Gpu, Texture};
use crate::window::{self, Chrome, Frame, TITLE_HEIGHT, TitleHit};
use crate::{Layer, UI, contains, offset, screen};

// ponytail: places are estimates; calibrate against the real client.
/// The board over an owner's head, and where its text starts inside.
pub const SIGN: [f32; 2] = [140.0, 34.0];
const SIGN_TEXT: [f32; 2] = [31.0, 8.0];
/// How far over the feet a shop board's bottom sits, in sprite pixels (the head height); a chat room's sits 17 screen
/// pixels lower.
pub const SIGN_ABOVE: f32 = 96.0;
const ROOM_DROP: f32 = 17.0;
/// A shop board: a white box with rounded corners over all but its bottom 6 px (yellow for the one picked), a grey
/// line with rounded corners inset 2 inside it.
const SHOP_LINE: [u8; 4] = [0xC3, 0xC3, 0xC3, 0xFF];
const SHOP_PICKED: [u8; 4] = [0xFF, 0xFA, 0x7D, 0xFF];
const SHOP_BOTTOM: f32 = 6.0;
const SHOP_INSET: f32 = 2.0;
/// The icon's corner on both boards.
const ICON: [f32; 2] = [3.0, 3.0];
/// The chat room board: the system box's 14-px pieces in two rows, the edges tiled every 12 px from 12. The bottom row
/// ends 6 px over the board's bottom (a box 28 high), and the tail's 14-px piece hangs from it down to the bottom.
const PIECE: f32 = 14.0;
const TILE: f32 = 12.0;
const BOTTOM_ROW: f32 = SIGN[1] - 6.0 - PIECE;
/// The room window, as the game's: 280 × 120 at first, and its corner grip takes it 280 to 504 wide and 120 to 376
/// high, 32 px a step. Under the title bar the talk and the member list (a fifth of the width) stand side by side
/// over the 21 px footer, which holds the line to type on: a box 30 px narrower than the window, 16 high, 18 px up.
pub const ROOM_SIZE: [f32; 2] = [280.0, 120.0];
const ROOM_STEP: f32 = 32.0;
const ROOM_STEPS: [usize; 2] = [7, 8];
const ROOM_FOOTER: f32 = 21.0;
const TYPED_BOX: [f32; 2] = [3.0, 18.0];
const TYPED_FILL: [u8; 4] = [0xF2, 0xF2, 0xF2, 0xFF];
const LINE: f32 = 14.0;
const ROOM_POSITION: [f32; 2] = [100.0, 100.0];
pub const OWN_LINE: [u8; 3] = [0x31, 0x59, 0x37];
pub const JOIN_LINE: [u8; 3] = [0x41, 0x6D, 0x6C];
pub const LEAVE_LINE: [u8; 3] = [0x48, 0x1B, 0x22];
const OWNER: [u8; 3] = [0x36, 0x71, 0x6D];
// ponytail: the member list's picked row is drawn as the friends list's; the game's list look isn't read.
const PICKED: [u8; 4] = [0x73, 0x9C, 0xEF, 0xFF];
const MAKE_SIZE: [f32; 2] = [280.0, 120.0];
const MAKE_FOOTER: f32 = 27.0;
const BUTTON: [f32; 2] = [42.0, 20.0];
/// Room sizes the limit drop-down offers, as "N Ppl" (131); a new room starts at the last.
pub const LIMITS: [u16; 6] = [2, 3, 5, 10, 15, 20];
const PPL: usize = 131;
/// The limit box and its drop button beside it.
const LIMIT_BOX: [f32; 2] = [68.0, 16.0];
const DROP_BUTTON: [f32; 2] = [18.0, 18.0];
/// The password box: 176 x 46, "Please enter Password." (15) over an 8-byte line, OK at (w - 55, h - 32).
const PASSWORD_SIZE: [f32; 2] = [176.0, 46.0];
const PASSWORD_BYTES: usize = 8;
const PASSWORD_LABEL: [f32; 2] = [15.0, 6.0];
const PASSWORD_FIELD: [f32; 2] = [15.0, 22.0];
const PASSWORD_FIELD_SIZE: [f32; 2] = [90.0, 16.0];
const PASSWORD_FILL: [u8; 4] = [0xE8, 0xE8, 0xE8, 0xFF];
const PASSWORD_OK: [f32; 2] = [PASSWORD_SIZE[0] - 55.0, PASSWORD_SIZE[1] - 32.0];
const PASSWORD_MESSAGE: usize = 15;
/// "Create Chat Room", "Private", "Public", "Chat Room".
const MAKE_TITLE: usize = 125;
/// "Room Setup": the owner's menu entry, and the make window's title when it changes the room.
pub const ROOM_SETUP: usize = 126;
const PRIVATE: usize = 200;
const PUBLIC: usize = 201;

/// A chat room seen over its owner's head.
#[derive(Debug, Clone, PartialEq)]
pub struct Sign {
    pub id: u32,
    pub limit: u16,
    pub users: u16,
    /// 0 needs a password, 1 is open, 2 an NPC's waiting room, 3 shows no count; SHOP is a vendor's.
    pub kind: u8,
    pub title: String,
}

/// A vendor's sign, not a room's.
pub const SHOP: u8 = 100;
/// A buying store's sign.
pub const BUYING_STORE: u8 = 101;

impl Sign {
    /// The words on the sign: the title and how full it is (a shop or buying store just its name).
    pub fn text(&self) -> String {
        if matches!(self.kind, 3 | SHOP | BUYING_STORE) { self.title.clone() } else { format!("{} ({}/{})", self.title, self.users, self.limit) }
    }

    /// A vendor's sign for a shop's name.
    pub fn shop(vendor: u32, title: String) -> Self {
        Self { id: vendor, limit: 0, users: 0, kind: SHOP, title }
    }

    /// A buying store's sign for a store's name.
    pub fn buying_store(owner: u32, title: String) -> Self {
        Self { id: owner, limit: 0, users: 0, kind: BUYING_STORE, title }
    }
}

pub struct Assets {
    /// Open and password-locked room icons, a vendor's shop, and a buying store.
    icons: [Texture; 4],
    white: Texture,
    /// A shop board's grey line, and the picked shop's yellow.
    line: Texture,
    picked: Texture,
    /// The chat room board's tail.
    tail: Texture,
    /// The system box's top and bottom rows (lu, mu, ru, ld, md, rd).
    pieces: [Texture; 6],
    ok: [Texture; 3],
    cancel: [Texture; 3],
    radio: [Texture; 2],
    /// The limit's drop button: normal, under the pointer, pressed.
    drop: [Texture; 3],
    /// The room window's box to type in.
    typed: Texture,
    /// The member list's picked row.
    member_picked: Texture,
    /// The password box's line.
    password_fill: Texture,
}

impl Assets {
    pub fn load(gpu: &Gpu, grf: &Grf) -> Self {
        let image = |name: &str| gpu.load_texture(grf, &format!("{UI}{name}.bmp"), false);
        Self {
            icons: [image("chat_open"), image("chat_close"), image("shop"), image("buyingshop")],
            white: gpu.solid([255; 4]),
            line: gpu.solid(SHOP_LINE),
            picked: gpu.solid(SHOP_PICKED),
            tail: image("sysbox_arr_l"),
            pieces: ["lu", "mu", "ru", "ld", "md", "rd"].map(|name| image(&format!("sysbox_{name}"))),
            ok: ["btn_ok", "btn_ok_a", "btn_ok_b"].map(image),
            cancel: ["btn_cancel", "btn_cancel_a", "btn_cancel_b"].map(image),
            radio: [image("radiobtn_off"), image("radiobtn_on")],
            drop: ["a", "b", "c"].map(|look| image(&format!("basic_interface\\txtbox_btn_{look}"))),
            typed: gpu.solid(TYPED_FILL),
            member_picked: gpu.solid(PICKED),
            password_fill: gpu.solid(PASSWORD_FILL),
        }
    }
}

/// Whether a sign is a shop's board (a vendor's or a buying store's), not a chat room's.
fn is_shop(kind: u8) -> bool {
    matches!(kind, SHOP | BUYING_STORE)
}

/// The board's box for a unit whose head point (`SIGN_ABOVE` over its feet) is `head`: centred on it, a shop's bottom
/// there and a chat room's 17 lower.
pub fn sign_rect(kind: u8, head: [f32; 2]) -> [f32; 4] {
    let bottom = head[1] + if is_shop(kind) { 0.0 } else { ROOM_DROP };
    let corner = [(head[0] - SIGN[0] / 2.0).round(), (bottom - SIGN[1]).round()];
    [corner[0], corner[1], corner[0] + SIGN[0], corner[1] + SIGN[1]]
}

/// A shop board's pieces inside the board: the filled box's and the grey line's rectangles, the icon's corner.
fn shop_pieces() -> ([[f32; 4]; 4], [[f32; 4]; 12], [f32; 2]) {
    let [w, h] = [SIGN[0], SIGN[1] - SHOP_BOTTOM];
    let line = window::rounded_outline([w - 2.0 * SHOP_INSET, h - 2.0 * SHOP_INSET]).map(|[x, y, lw, lh]| [x + SHOP_INSET, y + SHOP_INSET, lw, lh]);
    (window::rounded_fill([w, h]), line, ICON)
}

/// Where the chat room board's tiled edge pieces go across, inside the board: every 12 px from 12 while a piece fits
/// before the right corner.
fn edge_tiles() -> Vec<f32> {
    let last = SIGN[0] - PIECE;
    (1..).map(|step| step as f32 * TILE).take_while(|&x| x < last).collect()
}

/// Draws a sign over the unit whose head point is `head`, and gives its box. A `picked` shop board is yellow.
pub fn draw_sign<'a>(layer: &mut Layer<'a>, assets: &'a Assets, font: &Font, sign: &Sign, head: [f32; 2], picked: bool) -> [f32; 4] {
    let rect = sign_rect(sign.kind, head);
    let [x, y] = [rect[0], rect[1]];
    let at = |local: [f32; 2]| [x + local[0], y + local[1]];
    let w = SIGN[0];
    if is_shop(sign.kind) {
        let (fill, line, _) = shop_pieces();
        for [fx, fy, fw, fh] in fill {
            layer.sprites.push((if picked { &assets.picked } else { &assets.white }, at([fx, fy]), [fw, fh]));
        }
        for [lx, ly, lw, lh] in line {
            layer.sprites.push((&assets.line, at([lx, ly]), [lw, lh]));
        }
    } else {
        let [lu, mu, ru, ld, md, rd] = &assets.pieces;
        let piece = [PIECE; 2];
        // The two rows, then the tail over the bottom row's middle.
        for (row, [left, middle, right]) in [(0.0, [lu, mu, ru]), (BOTTOM_ROW, [ld, md, rd])] {
            for tile in edge_tiles() {
                layer.sprites.push((middle, at([tile, row]), piece));
            }
            layer.sprites.push((left, at([0.0, row]), piece));
            layer.sprites.push((right, at([w - PIECE, row]), piece));
        }
        layer.sprites.push((&assets.tail, at([((w - assets.tail.size[0]) / 2.0).floor(), SIGN[1] - assets.tail.size[1]]), assets.tail.size));
    }
    let icon = &assets.icons[match sign.kind {
        0 => 1,
        SHOP => 2,
        BUYING_STORE => 3,
        _ => 0,
    }];
    layer.sprites.push((icon, at(ICON), icon.size));
    layer.texts.push((shown_text(font, sign), at(SIGN_TEXT), [0, 0, 0]));
    rect
}

/// The words as the sign's text strip fits them, cut with "..." when too long.
// ponytail: the client's 12-px font for the board isn't ours; the text keeps the window font in its box.
fn shown_text(font: &Font, sign: &Sign) -> String {
    window::fit(font, &sign.text(), SIGN[0] - SIGN_TEXT[0] - 3.0)
}

/// The text strip of the sign in `rect`: (31, 8), 34 px narrower than the board, 15 high. With the pointer on it, cut
/// words show whole.
pub fn text_strip(rect: [f32; 4]) -> [f32; 4] {
    [rect[0] + SIGN_TEXT[0], rect[1] + SIGN_TEXT[1], rect[2] - rect[0] - 34.0, 15.0]
}

/// The sign's whole words, when its strip cuts them.
pub fn whole_text(font: &Font, sign: &Sign) -> Option<String> {
    let text = sign.text();
    (shown_text(font, sign) != text).then_some(text)
}

/// The room the player is in.
pub struct Room {
    pub frame: Frame,
    pub sign: Sign,
    /// Who's in, and whether they own it.
    pub members: Vec<(String, bool)>,
    pub lines: Vec<(String, [u8; 3])>,
    /// What's typed into its line.
    pub input: String,
    /// The member row picked by the last left click: the line goes to them as a whisper, and the right-click menu is
    /// about them. A change to the list unpicks it.
    pub picked: Option<usize>,
    /// Its size, and the corner grip while held.
    pub size: [f32; 2],
    grip: window::Grip,
}

/// A private room's password box, asked by a double click on its board: the system box with no title bar at
/// ((W - 640)/2 + 200, 200 H / 480), its label, the typed line shown as `*` (8 bytes at most) and OK, which asks to
/// enter with it. Enter presses OK; Esc closes it.
pub struct Password {
    pub room: u32,
    pub typed: String,
}

impl Password {
    pub fn new(room: u32) -> Self {
        Self { room, typed: String::new() }
    }

    fn corner() -> [f32; 2] {
        let [width, height] = screen();
        [((width - 640.0) / 2.0 + 200.0).floor(), (200.0 * height / 480.0).floor()]
    }

    /// Adds what's typed while the line stays within 8 bytes of the code page.
    pub fn type_text(&mut self, text: &str) {
        let mut bytes: usize = self.typed.chars().map(rustnarok_client::net::text_bytes).sum();
        for character in text.chars().filter(|character| !character.is_control()) {
            bytes += rustnarok_client::net::text_bytes(character);
            if bytes > PASSWORD_BYTES {
                break;
            }
            self.typed.push(character);
        }
    }

    /// Over the box: Some(true) on OK, Some(false) elsewhere on it.
    pub fn hit(&self, cursor: [f32; 2]) -> Option<bool> {
        let corner = Self::corner();
        if contains(offset(corner, PASSWORD_OK), BUTTON, cursor) {
            return Some(true);
        }
        contains(corner, PASSWORD_SIZE, cursor).then_some(false)
    }

    /// The control socket's target: its OK button.
    pub fn button_boxes() -> Vec<(String, [f32; 4])> {
        let [x, y] = offset(Self::corner(), PASSWORD_OK);
        vec![("room_password_ok".to_owned(), [x, y, BUTTON[0], BUTTON[1]])]
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw<'a>(
        &self,
        layer: &mut Layer<'a>,
        chrome: &'a Chrome,
        sysbox: &'a crate::pickup::Assets,
        assets: &'a Assets,
        messages: &[String],
        pointer: ([f32; 2], bool),
        caret: bool,
    ) {
        let corner = Self::corner();
        let at = |local: [f32; 2]| offset(corner, local);
        crate::pickup::draw_sysbox(layer, chrome, sysbox, [corner[0], corner[1], PASSWORD_SIZE[0], PASSWORD_SIZE[1]]);
        layer.texts.push((messages.get(PASSWORD_MESSAGE).cloned().unwrap_or_default(), at(PASSWORD_LABEL), [0, 0, 0]));
        layer.sprites.push((&assets.password_fill, at(PASSWORD_FIELD), PASSWORD_FIELD_SIZE));
        let stars = "*".repeat(self.typed.chars().count());
        layer.texts.push((if caret { format!("{stars}|") } else { stars }, at(offset(PASSWORD_FIELD, [2.0, 1.0])), [0, 0, 0]));
        let look = if self.hit(pointer.0) == Some(true) { 1 + usize::from(pointer.1) } else { 0 };
        layer.sprites.push((&assets.ok[look], at(PASSWORD_OK), BUTTON));
    }
}

/// The member list's right-click choices, each with its words' message.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum RoomChoice {
    Kick,
    HandOver,
    /// "View Information": the game only says it isn't there yet (box 191).
    Information,
    Friend,
    Setup,
    /// Save the room's talk to a text file.
    Save,
}

impl RoomChoice {
    pub fn message(self) -> usize {
        match self {
            Self::Kick => 127,
            Self::HandOver => 128,
            Self::Information => 129,
            Self::Friend => 358,
            Self::Setup => ROOM_SETUP,
            Self::Save => 312,
        }
    }
}

/// "This is not implemented yet.": View Information's box.
pub const NOT_YET: usize = 191;
/// Where Save Chat as Text File puts the room's talk, next to the client.
pub const SAVE_FOLDER: &str = "Chat";

/// The file a room titled `title` saves its talk to: `<folder>/<title>.txt`, the title's \ / : * ? " < > | made _,
/// numbered 001, 002, ... while the name is taken.
pub fn save_path(folder: &Path, title: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let name: String = title.chars().map(|character| if "\\/:*?\"<>|".contains(character) { '_' } else { character }).collect();
    let first = folder.join(format!("{name}.txt"));
    if !taken(&first) {
        return first;
    }
    (1..).map(|number| folder.join(format!("{name}{number:03}.txt"))).find(|path| !taken(path)).unwrap()
}

impl Room {
    /// Saves the room's talk, one line each in the data's code page, and gives the file.
    pub fn save(&self, folder: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(folder)?;
        let path = save_path(folder, &self.sign.title, Path::exists);
        let mut bytes = Vec::new();
        for (line, _) in &self.lines {
            bytes.extend(rustnarok_client::net::encode_text(line));
            bytes.extend(b"\r\n");
        }
        std::fs::write(&path, bytes)?;
        Ok(path)
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum RoomHit {
    Title(TitleHit),
    /// The corner grip.
    Resize,
    /// The member list: a name by its row, or the room under the names.
    Members(Option<usize>),
    Window,
}

/// A room window's size as far as the grip would take it.
pub fn room_size(asked: [f32; 2]) -> [f32; 2] {
    [0, 1].map(|axis| ROOM_SIZE[axis] + ROOM_STEP * window::steps(asked[axis], ROOM_SIZE[axis], ROOM_STEP, ROOM_STEPS[axis]) as f32)
}

impl Room {
    pub fn new(sign: Sign, members: Vec<(String, bool)>, size: [f32; 2]) -> Self {
        let mut frame = Frame::new(ROOM_POSITION, size[0]);
        frame.open = true;
        Self { frame, sign, members, lines: Vec::new(), input: String::new(), picked: None, size, grip: window::Grip::default() }
    }

    pub fn height(&self) -> f32 {
        self.size[1]
    }

    /// Where the line between the talk and the member list stands; the list is a fifth of the width.
    fn divider(&self) -> f32 {
        self.size[0] - (self.size[0] / 5.0).floor() - 2.0
    }

    /// Whether `name` owns the room.
    pub fn owned_by(&self, name: &str) -> bool {
        self.members.iter().any(|(member, owner)| member == name && *owner)
    }

    /// What `cursor` is on.
    pub fn hit(&self, cursor: [f32; 2]) -> Option<RoomHit> {
        let local = self.frame.local(cursor, self.height())?;
        if let Some(hit) = self.frame.title_hit(local) {
            return Some(RoomHit::Title(hit));
        }
        if window::on_grip(self.size, local) {
            return Some(RoomHit::Resize);
        }
        if local[0] > self.divider() && local[1] < self.size[1] - ROOM_FOOTER {
            let row = ((local[1] - TITLE_HEIGHT - 5.0) / LINE).floor();
            return Some(RoomHit::Members((row >= 0.0 && (row as usize) < self.members.len()).then_some(row as usize)));
        }
        Some(RoomHit::Window)
    }

    /// The picked member's name.
    pub fn picked_name(&self) -> Option<&str> {
        self.members.get(self.picked?).map(|(name, _)| name.as_str())
    }

    /// Who a line typed in the room goes to: the picked member as a whisper, unless it's us or a / command.
    pub fn whisper_to(&self, me: &str, line: &str) -> Option<String> {
        self.picked_name().filter(|name| *name != me && !line.starts_with('/')).map(str::to_owned)
    }

    /// The right-click menu in the member list, by our role and the picked row: with no row the owner's Room Setup and
    /// everyone's save; on a row the owner's kick and hand over (not on us), the information, register as a friend (not
    /// us, not a friend already), and the owner's Room Setup.
    pub fn menu(&self, me: &str, friend: impl Fn(&str) -> bool) -> Vec<RoomChoice> {
        let owner = self.owned_by(me);
        let Some(name) = self.picked_name() else {
            return [owner.then_some(RoomChoice::Setup), Some(RoomChoice::Save)].into_iter().flatten().collect();
        };
        let others = name != me;
        [
            (owner && others).then_some(RoomChoice::Kick),
            (owner && others).then_some(RoomChoice::HandOver),
            Some(RoomChoice::Information),
            (others && !friend(name)).then_some(RoomChoice::Friend),
            owner.then_some(RoomChoice::Setup),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The owner's choices for member `row`: kick, hand over (none for the owner's own name or a non-owner).
    pub fn member_choices(&self, row: usize, me: &str) -> Option<String> {
        let (name, _) = self.members.get(row)?;
        (self.owned_by(me) && name != me).then(|| name.clone())
    }

    pub fn start_resize(&mut self, cursor: [f32; 2]) {
        self.grip.start(cursor, self.size);
    }

    /// While held by its grip, takes the size the pointer asks for; returns whether it's held.
    pub fn resize_to(&mut self, cursor: [f32; 2]) -> bool {
        let Some(asked) = self.grip.asked(cursor) else { return false };
        self.size = room_size(asked);
        self.frame.set_width(self.size[0]);
        true
    }

    pub fn stop_resize(&mut self) -> bool {
        self.grip.stop()
    }

    /// The corner grip, the title's close button and the member rows on screen (for the test driver).
    pub fn button_boxes(&self) -> Vec<(String, [f32; 4])> {
        if !self.frame.open || self.frame.minimized {
            return Vec::new();
        }
        let [x, y] = self.frame.at([self.size[0] - window::GRIP, self.size[1] - window::GRIP]);
        let mut boxes = vec![("room_resize".to_owned(), [x, y, window::GRIP, window::GRIP])];
        for (row, (name, _)) in self.members.iter().enumerate() {
            let [x, y] = self.frame.at([self.divider() + 2.0, TITLE_HEIGHT + 5.0 + row as f32 * LINE]);
            boxes.push((format!("room_member_{name}"), [x, y, self.size[0] - self.divider() - 4.0, LINE]));
        }
        let [x, y] = self.frame.at(self.frame.close_button());
        boxes.push(("room_close".to_owned(), [x, y, window::BUTTON_SIZE[0], window::BUTTON_SIZE[1]]));
        boxes
    }

    /// The window's title: "Pub:" (90) or "Pri:" (89), the room's title, " (users/limit)". The board over the owner's
    /// head has no such prefix.
    pub fn title(&self, messages: &[String]) -> String {
        let prefix = messages.get(if self.sign.kind == 0 { 89 } else { 90 }).map_or("", String::as_str);
        format!("{prefix}{} ({}/{})", self.sign.title, self.sign.users, self.sign.limit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw<'a>(
        &self,
        layer: &mut Layer<'a>,
        chrome: &'a Chrome,
        assets: &'a Assets,
        grip: &'a Texture,
        font: &Font,
        messages: &[String],
        pointer: [f32; 2],
        caret: bool,
    ) {
        let at = |local: [f32; 2]| self.frame.at(local);
        self.frame.draw_title(layer, chrome, &self.title(messages), pointer);
        if self.frame.minimized {
            return;
        }
        let ([width, height], divider) = (self.size, self.divider());
        let lists = height - TITLE_HEIGHT - ROOM_FOOTER;
        chrome.draw_body(layer, self.frame.position, self.size);
        chrome.draw_footer(layer, at([0.0, height]), width, ROOM_FOOTER);
        layer.sprites.push((&chrome.border, at([divider, TITLE_HEIGHT]), [1.0, lists]));
        // The newest lines that fit, wrapped to the talk column.
        let rows = ((lists - 5.0) / LINE) as usize;
        let wrapped: Vec<_> = self
            .lines
            .iter()
            .flat_map(|(line, color)| window::wrap(font, line, divider - 8.0, usize::MAX).into_iter().map(move |piece| (piece, *color)))
            .collect();
        for (row, (line, color)) in wrapped.iter().skip(wrapped.len().saturating_sub(rows)).enumerate() {
            layer.texts.push((line.clone(), at([4.0, TITLE_HEIGHT + 5.0 + row as f32 * LINE]), *color));
        }
        for (row, (name, owner)) in self.members.iter().enumerate().take(rows) {
            if self.picked == Some(row) {
                layer.sprites.push((&assets.member_picked, at([divider + 2.0, TITLE_HEIGHT + 5.0 + row as f32 * LINE]), [width - divider - 4.0, LINE]));
            }
            let name = window::fit(font, name, width - divider - 6.0);
            layer.texts.push((name, at([divider + 4.0, TITLE_HEIGHT + 5.0 + row as f32 * LINE]), if *owner { OWNER } else { [0, 0, 0] }));
        }
        let typed_box = [TYPED_BOX[0], height - TYPED_BOX[1]];
        layer.sprites.push((&assets.typed, at(typed_box), [width - 30.0, 16.0]));
        let typed = if caret { format!("{}|", self.input) } else { self.input.clone() };
        layer.texts.push((typed, at(offset(typed_box, [2.0, ((16.0 - font.line_height()) / 2.0).floor()])), [0, 0, 0]));
        layer.sprites.push((grip, at([width - window::GRIP, height - window::GRIP]), grip.size));
    }
}

/// A room's settings as this client last sent them, or as its board showed them on entering (no password then): Room
/// Setup starts from them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    pub title: String,
    pub password: String,
    pub public: bool,
    pub limit: u16,
}

impl Settings {
    /// What entering a room tells of it: its board's title, kind and limit.
    pub fn from_sign(sign: &Sign) -> Self {
        Self { title: sign.title.clone(), password: String::new(), public: sign.kind != 0, limit: sign.limit }
    }

    /// The room these settings make, with us alone in it (its ID unknown yet).
    pub fn sign(&self) -> Sign {
        Sign { id: 0, limit: self.limit, users: 1, kind: u8::from(self.public), title: self.title.clone() }
    }
}

/// The limit drop-down's words for a size: "20 Ppl".
pub fn limit_label(limit: u16, messages: &[String]) -> String {
    format!("{limit} {}", messages.get(PPL).map_or("", String::as_str))
}

/// "Please Enter Room Title.", "Please enter Password.", "... at least 4 characters long.", and Alt+C while vending.
const NO_TITLE: usize = 13;
const NO_PASSWORD: usize = 15;
const SHORT_PASSWORD: usize = 16;
pub const VENDING: usize = 587;

/// What Alt+C does: closes the room maker when it is open; nothing while in a room; refuses while vending (box 587);
/// otherwise opens it.
#[derive(Debug, PartialEq)]
pub enum Toggle {
    Close,
    Nothing,
    Refuse,
    Open,
}

pub fn toggle(maker_open: bool, in_room: bool, vending: bool) -> Toggle {
    if maker_open {
        Toggle::Close
    } else if in_room {
        Toggle::Nothing
    } else if vending {
        Toggle::Refuse
    } else {
        Toggle::Open
    }
}

/// The window making a room: title, size, open or with a password.
pub struct Make {
    pub title: String,
    /// The room's size: one of LIMITS, or what Room Setup found.
    pub limit: u16,
    pub public: bool,
    pub password: String,
    /// Typing goes to the password, not the title.
    pub on_password: bool,
    /// It changes the room the player owns, not a new one.
    pub editing: bool,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum MakeHit {
    Title,
    /// The limit's drop button: the sizes to pick from.
    Limit,
    Public(bool),
    Password,
    Ok,
    Cancel,
    Window,
}

impl Default for Make {
    fn default() -> Self {
        Self { title: String::new(), limit: LIMITS[LIMITS.len() - 1], public: true, password: String::new(), on_password: false, editing: false }
    }
}

impl Make {
    /// Room Setup: the window filled from the room's kept settings, its password and real size included.
    pub fn setup(settings: &Settings) -> Self {
        let Settings { title, password, public, limit } = settings.clone();
        Self { title, limit, public, password, editing: true, ..Self::default() }
    }

    /// What OK sends.
    pub fn settings(&self) -> Settings {
        Settings { title: self.title.clone(), password: self.password.clone(), public: self.public, limit: self.limit }
    }

    /// Why OK can't send, as the message its box shows: no title; a private room with no password, or one under 4 bytes.
    pub fn refusal(&self) -> Option<usize> {
        let password = self.password.chars().map(rustnarok_client::net::text_bytes).sum::<usize>();
        if self.title.is_empty() {
            Some(NO_TITLE)
        } else if !self.public && password < 4 {
            Some(if password == 0 { NO_PASSWORD } else { SHORT_PASSWORD })
        } else {
            None
        }
    }

    fn corner() -> [f32; 2] {
        [((screen()[0] - MAKE_SIZE[0]) / 2.0).floor(), ((screen()[1] - MAKE_SIZE[1]) / 2.0).floor()]
    }

    /// The rows: title, then the limit, then open or private and the password.
    fn places() -> [[f32; 2]; 3] {
        [[7.0, TITLE_HEIGHT + 6.0], [7.0, TITLE_HEIGHT + 28.0], [7.0, TITLE_HEIGHT + 50.0]]
    }

    pub fn hit(&self, cursor: [f32; 2]) -> Option<MakeHit> {
        let local = offset(cursor, Self::corner().map(|value| -value));
        if !contains([0.0; 2], MAKE_SIZE, local) {
            return None;
        }
        let [title, limit, mode] = Self::places();
        let footer = MAKE_SIZE[1] - MAKE_FOOTER;
        // The title bar's close is Cancel.
        let close = Frame::new([0.0; 2], MAKE_SIZE[0]).close_button();
        Some(if contains(close, window::BUTTON_SIZE, local) {
            MakeHit::Cancel
        } else if contains([MAKE_SIZE[0] - 110.0, footer + 4.0], BUTTON, local) {
            MakeHit::Ok
        } else if contains([MAKE_SIZE[0] - 60.0, footer + 4.0], BUTTON, local) {
            MakeHit::Cancel
        } else if contains(offset(title, [60.0, 0.0]), [200.0, 16.0], local) {
            MakeHit::Title
        } else if contains(offset(limit, [60.0 + LIMIT_BOX[0], -1.0]), DROP_BUTTON, local) {
            MakeHit::Limit
        } else if contains(offset(mode, [60.0, 0.0]), [50.0, 16.0], local) {
            MakeHit::Public(true)
        } else if contains(offset(mode, [110.0, 0.0]), [50.0, 16.0], local) {
            MakeHit::Public(false)
        } else if contains(offset(mode, [165.0, 0.0]), [95.0, 16.0], local) && !self.public {
            MakeHit::Password
        } else {
            MakeHit::Window
        })
    }

    /// A click; true when OK asks to make the room.
    pub fn click(&mut self, hit: MakeHit) -> bool {
        match hit {
            MakeHit::Title => self.on_password = false,
            MakeHit::Password => self.on_password = true,
            // The pick list under the box is the caller's (see `limit_list`).
            MakeHit::Limit => {}
            MakeHit::Public(public) => {
                self.public = public;
                self.on_password = !public;
            }
            MakeHit::Ok => return true,
            MakeHit::Cancel | MakeHit::Window => {}
        }
        false
    }

    /// Where the limit's pick list opens: under its box.
    pub fn limit_list() -> [f32; 2] {
        offset(Self::corner(), offset(Self::places()[1], [60.0, LIMIT_BOX[1] + 1.0]))
    }

    /// The window's boxes and buttons on screen (for the test driver).
    pub fn button_boxes() -> Vec<(String, [f32; 4])> {
        let [title, limit, mode] = Self::places();
        let footer = MAKE_SIZE[1] - MAKE_FOOTER;
        [
            ("room_make_title", offset(title, [60.0, 0.0]), [200.0, 16.0]),
            ("room_make_limit", offset(limit, [60.0 + LIMIT_BOX[0], -1.0]), DROP_BUTTON),
            ("room_make_public", offset(mode, [60.0, 0.0]), [50.0, 16.0]),
            ("room_make_private", offset(mode, [110.0, 0.0]), [50.0, 16.0]),
            ("room_make_password", offset(mode, [165.0, 0.0]), [95.0, 16.0]),
            ("room_make_ok", [MAKE_SIZE[0] - 110.0, footer + 4.0], BUTTON),
            ("room_make_cancel", [MAKE_SIZE[0] - 60.0, footer + 4.0], BUTTON),
        ]
        .into_iter()
        .map(|(name, place, size)| {
            let [x, y] = offset(Self::corner(), place);
            (name.to_owned(), [x, y, size[0], size[1]])
        })
        .collect()
    }

    pub fn type_text(&mut self, text: &str) {
        let (field, most) = if self.on_password { (&mut self.password, 8) } else { (&mut self.title, 32) };
        let room = most - field.chars().count().min(most);
        field.extend(text.chars().filter(|character| !character.is_control()).take(room));
    }

    pub fn backspace(&mut self) {
        if self.on_password {
            self.password.pop()
        } else {
            self.title.pop()
        };
    }

    pub fn draw<'a>(&self, layer: &mut Layer<'a>, chrome: &'a Chrome, assets: &'a Assets, messages: &[String], pointer: ([f32; 2], bool), caret: bool) {
        let corner = Self::corner();
        let at = |local: [f32; 2]| offset(corner, local);
        let message = |id: usize| messages.get(id).map_or("", String::as_str);
        let frame = {
            let mut frame = Frame::new(corner, MAKE_SIZE[0]);
            frame.open = true;
            frame
        };
        frame.draw_title(layer, chrome, message(if self.editing { ROOM_SETUP } else { MAKE_TITLE }), pointer.0);
        chrome.draw_body(layer, corner, MAKE_SIZE);
        let [title, limit, mode] = Self::places();
        let field = |layer: &mut Layer<'a>, place: [f32; 2], width: f32, text: String| {
            layer.sprites.push((&chrome.border, at(offset(place, [-1.0, -1.0])), [width + 2.0, 18.0]));
            layer.sprites.push((&chrome.white, at(place), [width, 16.0]));
            layer.texts.push((text, at(offset(place, [3.0, 1.0])), [0, 0, 0]));
        };
        let typed = |text: &str, on: bool| if on && caret { format!("{text}|") } else { text.to_owned() };
        layer.texts.push(("Title :".to_owned(), at(offset(title, [0.0, 1.0])), [0, 0, 0]));
        field(layer, offset(title, [60.0, 0.0]), 200.0, typed(&self.title, !self.on_password));
        layer.texts.push(("Limit :".to_owned(), at(offset(limit, [0.0, 1.0])), [0, 0, 0]));
        // ponytail: the limit box and its button stand where this window's own rows put them, not the game's places.
        field(layer, offset(limit, [60.0, 0.0]), LIMIT_BOX[0], limit_label(self.limit, messages));
        let drop = offset(limit, [60.0 + LIMIT_BOX[0], -1.0]);
        let look = if self.hit(pointer.0) == Some(MakeHit::Limit) { 1 + usize::from(pointer.1) } else { 0 };
        layer.sprites.push((&assets.drop[look], at(drop), DROP_BUTTON));
        layer.texts.push((message(130).to_owned(), at(offset(limit, [160.0, 1.0])), [0, 0, 0]));
        for (public, x, label) in [(true, 60.0, PUBLIC), (false, 110.0, PRIVATE)] {
            let radio = &assets.radio[usize::from(self.public == public)];
            layer.sprites.push((radio, at(offset(mode, [x, 2.0])), radio.size));
            layer.texts.push((message(label).to_owned(), at(offset(mode, [x + 15.0, 1.0])), [0, 0, 0]));
        }
        if !self.public {
            field(layer, offset(mode, [165.0, 0.0]), 90.0, typed(&"*".repeat(self.password.chars().count()), self.on_password));
        }
        let footer = MAKE_SIZE[1] - MAKE_FOOTER;
        chrome.draw_footer(layer, at([0.0, MAKE_SIZE[1]]), MAKE_SIZE[0], MAKE_FOOTER);
        let hit = self.hit(pointer.0);
        for (images, place, target) in
            [(&assets.ok, [MAKE_SIZE[0] - 110.0, footer + 4.0], MakeHit::Ok), (&assets.cancel, [MAKE_SIZE[0] - 60.0, footer + 4.0], MakeHit::Cancel)]
        {
            let look = if hit == Some(target) { 1 + usize::from(pointer.1) } else { 0 };
            layer.sprites.push((&images[look], at(place), BUTTON));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_cut_sign_its_whole_words() {
        let font = Font::load();
        assert_eq!(whole_text(&font, &Sign::shop(7, "Cheap pots".to_owned())), None);
        let long = Sign::shop(7, "Selling cheap Jellopy for every adve".to_owned());
        assert!(shown_text(&font, &long).ends_with("..."));
        assert_eq!(whole_text(&font, &long).as_deref(), Some(long.title.as_str()));
        // The strip on a board at (430, 266): (461, 274), 106 x 15.
        assert_eq!(text_strip([430.0, 266.0, 570.0, 300.0]), [461.0, 274.0, 106.0, 15.0]);
    }

    #[test]
    fn places_the_boards() {
        // A head point at (500, 300): both 140x34 and centred, a shop's bottom on it, a chat room's 17 lower.
        assert_eq!(sign_rect(SHOP, [500.0, 300.0]), [430.0, 266.0, 570.0, 300.0]);
        assert_eq!(sign_rect(BUYING_STORE, [500.0, 300.0]), [430.0, 266.0, 570.0, 300.0]);
        assert_eq!(sign_rect(1, [500.0, 300.0]), [430.0, 283.0, 570.0, 317.0]);
        assert_eq!(sign_rect(0, [500.5, 300.0]), [431.0, 283.0, 571.0, 317.0]);
        // A shop board: white over 140 x 28, the grey line 136 x 24 at (2, 2), both with rounded corners; the icon at (3, 3).
        let (fill, line, icon) = shop_pieces();
        assert_eq!([fill[0], fill[2]], [[3.0, 0.0, 134.0, 1.0], [0.0, 3.0, 140.0, 22.0]]);
        assert_eq!(line[..4], [[5.0, 2.0, 130.0, 1.0], [5.0, 25.0, 130.0, 1.0], [2.0, 5.0, 1.0, 18.0], [137.0, 5.0, 1.0, 18.0]]);
        assert_eq!(icon, [3.0, 3.0]);
        // The chat room board's edges: tiles every 12 px from 12 up to the right corner at 126; the bottom row under the top one.
        assert_eq!(edge_tiles(), (1..=10).map(|step| step as f32 * 12.0).collect::<Vec<_>>());
        assert_eq!(BOTTOM_ROW, PIECE);
    }

    #[test]
    fn gives_the_owner_its_tools() {
        let sign = Sign { id: 7, limit: 12, users: 2, kind: 0, title: "QA room".into() };
        let mut room = Room::new(sign.clone(), vec![("LaneA1".into(), true), ("LaneA2".into(), false)], ROOM_SIZE);
        assert!(room.owned_by("LaneA1") && !room.owned_by("LaneA2"));
        // The owner's menu is for the others; the others have none.
        assert_eq!(room.member_choices(1, "LaneA1"), Some("LaneA2".into()));
        assert_eq!([room.member_choices(0, "LaneA1"), room.member_choices(0, "LaneA2")], [None, None]);
        // The member rows hit, and the list under them (where the owner's menu is Room Setup alone).
        let boxes = room.button_boxes();
        let middle = |area: [f32; 4]| [area[0] + area[2] / 2.0, area[1] + area[3] / 2.0];
        assert_eq!((boxes[2].0.as_str(), room.hit(middle(boxes[2].1))), ("room_member_LaneA2", Some(RoomHit::Members(Some(1)))));
        assert_eq!(room.hit(offset(middle(boxes[2].1), [0.0, LINE])), Some(RoomHit::Members(None)));
        // The line between the talk and the list is at 222 of 280; the footer under them is the window's.
        assert_eq!(room.divider(), 222.0);
        assert_eq!(room.hit(room.frame.at([250.0, ROOM_SIZE[1] - ROOM_FOOTER])), Some(RoomHit::Window));
        // The corner grip: 32 px steps from 280 x 120 up to 504 x 376.
        assert_eq!(room.hit(middle(boxes[0].1)), Some(RoomHit::Resize));
        assert_eq!([room_size([100.0, 100.0]), room_size([311.0, 152.0]), room_size([900.0, 900.0])], [ROOM_SIZE, [280.0, 152.0], [504.0, 376.0]]);
        room.start_resize([0.0; 2]);
        assert!(room.resize_to([40.0, 70.0]) && room.stop_resize() && !room.resize_to([0.0; 2]));
        assert_eq!((room.size, room.divider()), ([312.0, 184.0], 248.0));
        // Room Setup starts from the kept settings: the password and a size not in the list are kept; entering keeps the
        // board's words with no password.
        let kept = Settings { title: "QA room".into(), password: "pw12".into(), public: false, limit: 12 };
        let make = Make::setup(&kept);
        assert_eq!((make.title.as_str(), make.limit, make.public, make.password.as_str(), make.editing), ("QA room", 12, false, "pw12", true));
        assert_eq!(make.settings(), kept);
        assert_eq!(kept.sign(), Sign { id: 0, users: 1, ..sign.clone() });
        assert_eq!(Settings::from_sign(&sign), Settings { password: String::new(), ..kept });
    }

    #[test]
    fn asks_a_password_in_its_own_box() {
        // At 1024 x 768 the box is at (392, 320), OK at (121, 14) in it; the rest of the box is just the box.
        let mut password = Password::new(7);
        assert_eq!(Password::corner(), [392.0, 320.0]);
        assert_eq!([password.hit([513.0, 334.0]), password.hit([400.0, 330.0]), password.hit([391.0, 330.0])], [Some(true), Some(false), None]);
        assert_eq!(Password::button_boxes(), vec![("room_password_ok".to_owned(), [513.0, 334.0, 42.0, 20.0])]);
        // 8 bytes at most, control characters left out.
        password.type_text("abc\r");
        password.type_text("defghij");
        assert_eq!(password.typed, "abcdefgh");
    }

    #[test]
    fn titles_the_window_public_or_private() {
        let messages: Vec<String> = (0..=90)
            .map(|id| match id {
                89 => "Pri:".to_owned(),
                90 => "Pub:".to_owned(),
                _ => String::new(),
            })
            .collect();
        let sign = Sign { id: 7, limit: 20, users: 2, kind: 0, title: "QA".into() };
        let room = Room::new(sign.clone(), Vec::new(), ROOM_SIZE);
        assert_eq!(room.title(&messages), "Pri:QA (2/20)");
        // Any other kind is public, an NPC's too; the board keeps no prefix.
        for kind in [1, 3] {
            assert_eq!(Room::new(Sign { kind, ..sign.clone() }, Vec::new(), ROOM_SIZE).title(&messages), "Pub:QA (2/20)");
        }
        assert_eq!(sign.text(), "QA (2/20)");
    }

    #[test]
    fn picks_a_member_for_whispers_and_the_menu() {
        use RoomChoice::*;
        let sign = Sign { id: 7, limit: 20, users: 3, kind: 1, title: "QA room".into() };
        let mut room = Room::new(sign, vec![("Owner".into(), true), ("Guest".into(), false), ("Pal".into(), false)], ROOM_SIZE);
        let friend = |name: &str| name == "Pal";
        // No row picked: the owner's Room Setup and everyone's save; lines go to the room.
        assert_eq!((room.menu("Owner", friend), room.menu("Guest", friend)), (vec![Setup, Save], vec![Save]));
        assert_eq!(room.whisper_to("Guest", "hi"), None);
        // The owner picks a guest: kick, hand over, information, friend, Room Setup; a friend already isn't offered again.
        room.picked = Some(1);
        assert_eq!(room.menu("Owner", friend), vec![Kick, HandOver, Information, Friend, Setup]);
        room.picked = Some(2);
        assert_eq!(room.menu("Owner", friend), vec![Kick, HandOver, Information, Setup]);
        // A member on another member, and anyone on their own row.
        assert_eq!(room.menu("Guest", friend), vec![Information]);
        room.picked = Some(0);
        assert_eq!((room.menu("Guest", friend), room.menu("Owner", friend)), (vec![Information, Friend], vec![Information, Setup]));
        // A picked member gets the line as a whisper, unless it's us or a / command.
        assert_eq!(room.whisper_to("Guest", "hi"), Some("Owner".into()));
        assert_eq!([room.whisper_to("Owner", "hi"), room.whisper_to("Guest", "/q")], [None, None]);
        assert_eq!([Kick, HandOver, Information, Friend, Setup, Save].map(RoomChoice::message), [127, 128, 129, 358, 126, 312]);
    }

    #[test]
    fn names_the_saved_talk_after_the_room() {
        let folder = Path::new("Chat");
        assert_eq!(save_path(folder, "QA room", |_| false), folder.join("QA room.txt"));
        // Characters a file name can't hold become _, and a taken name is numbered.
        assert_eq!(save_path(folder, "a/b:c*?\"<>|\\", |_| false), folder.join("a_b_c_______.txt"));
        let taken = [folder.join("QA.txt"), folder.join("QA001.txt")];
        assert_eq!(save_path(folder, "QA", |path| taken.iter().any(|taken| taken == path)), folder.join("QA002.txt"));
    }

    #[test]
    fn signs_count_and_makes_pick_sizes() {
        let sign = Sign { id: 1, limit: 20, users: 3, kind: 1, title: "Hi".into() };
        assert_eq!(sign.text(), "Hi (3/20)");
        assert_eq!(Sign { kind: 3, ..sign }.text(), "Hi");
        assert_eq!(Sign::buying_store(7, "Buying Jellopy".into()).text(), "Buying Jellopy");
        let mut make = Make::default();
        make.type_text("Trade\u{8} room");
        assert_eq!(make.title, "Trade room");
        // A new room is for 20; the drop button offers 2 to 20 and a click leaves the size as it was.
        assert_eq!(make.limit, 20);
        assert!(!make.click(MakeHit::Limit));
        assert_eq!(make.limit, 20);
        let messages: Vec<String> = (0..=PPL).map(|id| if id == PPL { "Ppl".into() } else { String::new() }).collect();
        assert_eq!(LIMITS.map(|limit| limit_label(limit, &messages)), ["2 Ppl", "3 Ppl", "5 Ppl", "10 Ppl", "15 Ppl", "20 Ppl"]);
        let boxes = Make::button_boxes();
        let drop = boxes.iter().find(|(name, _)| name == "room_make_limit").unwrap().1;
        assert_eq!(make.hit([drop[0] + 9.0, drop[1] + 9.0]), Some(MakeHit::Limit));
        assert_eq!(make.hit([drop[0] - 9.0, drop[1] + 9.0]), Some(MakeHit::Window));
        // The pick list opens under the limit box.
        assert_eq!(Make::limit_list(), [drop[0] - LIMIT_BOX[0], drop[1] + 1.0 + LIMIT_BOX[1] + 1.0]);
        make.click(MakeHit::Public(false));
        make.type_text("123456789");
        assert_eq!(make.password, "12345678");
        assert!(make.click(MakeHit::Ok));
        assert_eq!(make.refusal(), None);
        // OK's checks: a title, then a private room's password of 4 bytes or more.
        assert_eq!(Make::default().refusal(), Some(NO_TITLE));
        let private = |password: &str| Make { title: "Hi".into(), public: false, password: password.into(), ..Make::default() };
        assert_eq!([private("").refusal(), private("abc").refusal(), private("abcd").refusal()], [Some(NO_PASSWORD), Some(SHORT_PASSWORD), None]);
        assert_eq!(Make { public: true, ..private("") }.refusal(), None);
        // Alt+C: a toggle, then nothing in a room, then the vending refusal.
        assert_eq!(
            [toggle(true, true, true), toggle(false, true, true), toggle(false, false, true), toggle(false, false, false)],
            [Toggle::Close, Toggle::Nothing, Toggle::Refuse, Toggle::Open]
        );
        // The title bar's close is Cancel.
        let close = offset(Make::corner(), [MAKE_SIZE[0] - 14.0 + 5.0, 3.0 + 5.0]);
        assert_eq!(make.hit(close), Some(MakeHit::Cancel));
    }
}
