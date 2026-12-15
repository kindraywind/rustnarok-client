//! One small window per whisper partner, the friend setup that opens them, the block list and the away message.
//!
//! Sending still uses the chat name box's packet (`MapSession::whisper`, CZ_WHISPER `0x0096`). The block list is
//! ZC_WHISPER_LIST `0x00D4`; allowing a name again is `MapSession::set_whisper(name, true)`, the same as `/in`.

use std::path::{Path, PathBuf};

use rustnarok_client::text::Font;

use crate::line_edit::{Caret, History, Move};
use crate::render::Texture;
use crate::window::{self, Chrome, Frame, TITLE_HEIGHT, TitleHit};
use crate::{Layer, contains, screen};

/// "Save Chat as Text File", "Register as a Friend".
pub const SAVE_MESSAGE: usize = 312;
pub const FRIEND_MESSAGE: usize = 358;
/// "Open 1:1 Chat between Friends", "…between Strangers".
const FRIENDS_MESSAGE: usize = 359;
const STRANGERS_MESSAGE: usize = 361;
/// "Alarm when receive a 1:1 Chat".
const ALARM_MESSAGE: usize = 362;
/// "Please enter Away Message."
pub const AWAY_PROMPT: usize = 944;

/// Friend Setup's three boxes: when a whisper opens a 1:1 window (by the sender's kind), and the sound it makes. All on
/// by default, as in the game, so out of the box every whisper opens a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenSettings {
    pub friends: bool,
    pub strangers: bool,
    /// "Alarm when receive a 1:1 Chat": the button sound when a whisper opens a window.
    pub alarm: bool,
}

impl Default for OpenSettings {
    fn default() -> Self {
        Self { friends: true, strangers: true, alarm: true }
    }
}

impl OpenSettings {
    /// The box that matches the sender.
    pub fn opens(self, friend: bool) -> bool {
        if friend { self.friends } else { self.strangers }
    }

    /// A key the file doesn't have keeps its default (on).
    pub fn decode(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let on = value.trim() == "1";
            match key.trim() {
                "friends" => settings.friends = on,
                "strangers" => settings.strangers = on,
                "alarm" => settings.alarm = on,
                _ => {}
            }
        }
        settings
    }

    pub fn encode(self) -> String {
        format!("friends={}\nstrangers={}\nalarm={}\n", u8::from(self.friends), u8::from(self.strangers), u8::from(self.alarm))
    }

    pub fn load() -> Self {
        crate::settings_path("whisper").and_then(|path| std::fs::read_to_string(path).ok()).map(|text| Self::decode(&text)).unwrap_or_default()
    }

    pub fn save(self) {
        if let Some(path) = crate::settings_path("whisper") {
            let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, self.encode()));
        }
    }
}

/// What a whisper line offered to the 1:1 windows did: a window took it; that window was opened for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub taken: bool,
    pub opened: bool,
}

/// The game's sound for a new 1:1 window, played from the BGM folder when it's there (whatever the alarm box says);
/// otherwise the button sound when the alarm box is on.
pub const NEW_WINDOW_SOUND: &str = "Msg_NewMsg.wav";

/// A whisper line, in or out, in each place it can show.
pub struct Line {
    /// "name : text" in the 1:1 window, and whether it's ours.
    pub talk: String,
    pub own: bool,
    /// The chat window's line, when no 1:1 window takes it.
    pub shown: String,
    /// The chat's full log keeps this form wherever it shows: the control socket's `chat` and `chat_recent` list every
    /// whisper as "( From name ) : text" or "( To name ) : text" for the scripts that read them.
    pub record: String,
}

/// Every whisper line, in or out, goes to the 1:1 windows first (`Talks::offer`; a new one is `partner`'s). When a
/// window takes it the chat window shows nothing; otherwise it shows `line.shown` as `kind`. The full log keeps
/// `line.record` as a whisper, an administrator's too.
pub fn route(talks: &mut Talks, chat: &mut crate::chat::Chat, name: &str, line: Line, partner: &Partner, opens: bool, kind: crate::chat::Kind) -> Offer {
    let offer = talks.offer(name, line.talk, line.own, opens, partner);
    if !offer.taken {
        chat.show(&line.shown, crate::WHISPER_COLOR, kind);
    }
    chat.record(line.record, crate::WHISPER_COLOR, crate::chat::Kind::Whisper);
    offer
}

/// Who a whisper partner is to the player, for a new 1:1 window's title and the chat lines: a friend, a guild member
/// or neither, and their character's C-Code when it is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partner {
    pub tie: Tie,
    pub code: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tie {
    #[default]
    Stranger,
    Friend,
    Member,
}

/// A partner from their character ID as found in the friend list, the guild's, or elsewhere (the party, in sight): a
/// friend first, then a guild member; the code from the first ID found.
pub fn partner(friend: Option<u32>, member: Option<u32>, seen: Option<u32>) -> Partner {
    let tie = match (friend, member) {
        (Some(_), _) => Tie::Friend,
        (None, Some(_)) => Tie::Member,
        (None, None) => Tie::Stranger,
    };
    Partner { tie, code: friend.or(member).or(seen).filter(|&character| character != 0).map(crate::trade::c_code) }
}

impl Partner {
    /// " (code)" (or in `brackets`) when the code is known, else nothing.
    fn code_part(&self, brackets: [char; 2]) -> String {
        self.code.as_ref().map_or(String::new(), |code| format!(" {}{code}{}", brackets[0], brackets[1]))
    }
}

/// A received whisper in the chat window, by who sent it, in this order: a friend, an administrator, a guild member,
/// anyone else.
pub fn received_line(from: &str, text: &str, partner: &Partner, admin: bool) -> String {
    match partner.tie {
        Tie::Friend => format!("[ Friend {from}{} ] : {text}", partner.code_part(['(', ')'])),
        _ if admin => format!("[ {from}{} ] : {text}", partner.code_part(['(', ')'])),
        Tie::Member => format!("[ Member {from}{} ] : {text}", partner.code_part(['(', ')'])),
        Tie::Stranger => format!("( From {from}{} ) : {text}", partner.code_part(['[', ']'])),
    }
}

/// Our whisper's echo in the chat window: to a friend or guild member with their code, else as the full log keeps it.
// ponytail: the game's echo to anyone else shows the code the server's answer carries, which rathena fills with our
// own character, so it's left out.
pub fn echo_line(to: &str, text: &str, partner: &Partner) -> String {
    match partner.tie {
        Tie::Stranger => format!("( To {to} ) : {text}"),
        Tie::Friend | Tie::Member => format!("[ To {to}{} ] : {text}", partner.code_part(['(', ')'])),
    }
}

/// "Friend": a friend's 1:1 window title tag.
pub const FRIEND_TAG: usize = 102;

/// What a double click on a 1:1 window's title says when it copies the partner's code.
pub const CODE_COPIED: &str = "C-Code copied to clipboard";
pub const CODE_COPIED_COLOR: [u8; 3] = [255, 255, 100];

/// A received whisper's chat kind: an administrator's is in every tab, like a broadcast.
pub fn received_kind(admin: bool) -> crate::chat::Kind {
    if admin { crate::chat::Kind::Broadcast } else { crate::chat::Kind::Whisper }
}

/// What an administrator's whisper also puts in the announcement bar: "[ name ] : text" when a 1:1 window took it, else
/// the chat's line, unless it is in the player's own name (the chat line for that isn't the game's either). Nothing
/// for anyone else's whisper. The bar shows its links as their words (`announce::words`).
pub fn bar_line(admin: bool, taken: bool, from: &str, text: &str, shown: &str, me: &str) -> Option<String> {
    match (admin, taken) {
        (false, _) => None,
        (true, true) => Some(format!("[ {from} ] : {text}")),
        (true, false) => (from != me).then(|| shown.to_owned()),
    }
}

/// The line a received whisper is in the full log, whoever shows it (scripts match it).
pub fn received_record(from: &str, text: &str) -> String {
    format!("( From {from} ) : {text}")
}

/// The last whisper sent, which the server's result (ZC_ACK_WHISPER `0x09DF`) answers. One slot that every send
/// overwrites, as the game keeps it: a whisper the server never answers (an @command, an NPC's name) can't put the
/// later echoes out of step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub to: String,
    pub text: String,
}

impl Sent {
    /// The chat line for a result: the echo for 0, else "(name)" and why it failed: 1 offline (msg 148), 2 refused
    /// (149), 3 refusing everyone (150), anything else as 1.
    pub fn result_line(&self, result: u8, messages: &[String]) -> String {
        let message = |id: usize| messages.get(id).cloned().unwrap_or_default();
        match result {
            0 => format!("( To {} ) : {}", self.to, self.text),
            2 | 3 => format!("({}){}", self.to, message(crate::WHISPER_FAILED + usize::from(result) - 1)),
            _ => format!("({}){}", self.to, message(crate::WHISPER_FAILED)),
        }
    }
}

/// The away message's lines: its first text "(Away)", the prefix of a reply, "Send an automated message while you are
/// away." (set) and "Cancel automated away message." (off).
pub const AWAY_FIRST: usize = 940;
pub const AUTOMATED: usize = 941;
pub const AWAY_SET: usize = 942;
pub const AWAY_OFF: usize = 943;
/// The most the away message takes, in bytes as sent.
const AWAY_MOST: usize = 100;

/// The away message (`/am`): on or off, and what it answers with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Away {
    pub on: bool,
    pub message: String,
}

impl Away {
    pub fn new(messages: &[String]) -> Self {
        Self { on: false, message: messages.get(AWAY_FIRST).cloned().unwrap_or_default() }
    }

    /// The reply to a whisper of `text` while on: `prefix` ("[Automated Message]") and the message. Every whisper gets
    /// one, except a reply of that kind, so two players away don't answer each other forever.
    pub fn reply(&self, text: &str, prefix: &str) -> Option<String> {
        (self.on && !prefix.is_empty() && !text.starts_with(prefix)).then(|| format!("{prefix}{}", self.message))
    }
}

/// The 1:1 window, as the game's: 280×120 at first; its corner grip takes it 280–504 wide and 120–376 high, 32 px a
/// step. Under the title the log, (w − 2)×(h − 38) at (1, 17), over the 21-px footer with the input, (w − 30)×16 at
/// (3, h − 18).
pub const TALK_SIZE: [f32; 2] = [280.0, 120.0];
const TALK_STEP: f32 = 32.0;
const TALK_STEPS: [usize; 2] = [7, 8];
/// The place and size the next window takes, until one is moved or resized: (0, 347), 280×120.
pub const TALK_PLACE: [f32; 4] = [0.0, 347.0, TALK_SIZE[0], TALK_SIZE[1]];
/// Each further window is this far down and right.
const CASCADE: f32 = 17.0;
const LINE: f32 = 14.0;
const LOG_AT: [f32; 2] = [1.0, TITLE_HEIGHT];
const LOG_UNDER: f32 = 38.0;
const INPUT_AT: [f32; 2] = [3.0, 18.0];
const FOOTER: f32 = 21.0;
const LINE_CAP: usize = 200;
/// Our own lines and the partner's.
pub const OWN_LINE: [u8; 3] = [255, 255, 0];
pub const PARTNER_LINE: [u8; 3] = [182, 221, 232];

#[derive(Debug, PartialEq)]
pub enum TalkHit {
    Title(TitleHit),
    Input,
    /// The corner grip.
    Resize,
    Window,
}

struct Talk {
    partner: String,
    /// Each line, and whether it's ours.
    lines: Vec<(String, bool)>,
    /// The input, edited like the chat line, with its own lines sent for Up / Down.
    input: String,
    caret: Caret,
    history: History,
    /// The log's rows scrolled back from the newest.
    scroll: usize,
    typing: bool,
    frame: Frame,
    size: [f32; 2],
    grip: window::Grip,
    /// Set when the window opens: a friend or guild member for its title, and their code.
    tie: Tie,
    code: Option<String>,
}

impl Talk {
    /// The name, or "name  (Friend)  *^_^*" (`friend` is that word) or "name  (GuildMember)  *^_^*".
    fn title(&self, friend: &str) -> String {
        match self.tie {
            Tie::Stranger => self.partner.clone(),
            Tie::Friend => format!("{}  ({friend})  *^_^*", self.partner),
            Tie::Member => format!("{}  (GuildMember)  *^_^*", self.partner),
        }
    }

    fn input_box(&self) -> ([f32; 2], [f32; 2]) {
        ([INPUT_AT[0], self.size[1] - INPUT_AT[1]], [self.size[0] - 30.0, 16.0])
    }

    /// The log's text width and its rows.
    fn log_width(&self) -> f32 {
        self.size[0] - LOG_AT[0] * 2.0 - 8.0
    }

    fn log_rows(&self) -> usize {
        ((self.size[1] - LOG_UNDER - 4.0) / LINE) as usize
    }

    /// Its place and size, as the next window takes them.
    fn place(&self) -> [f32; 4] {
        [self.frame.position[0], self.frame.position[1], self.size[0], self.size[1]]
    }
}

/// A 1:1 window's size as far as the grip would take it.
pub fn talk_size(asked: [f32; 2]) -> [f32; 2] {
    [0, 1].map(|axis| TALK_SIZE[axis] + TALK_STEP * window::steps(asked[axis], TALK_SIZE[axis], TALK_STEP, TALK_STEPS[axis]) as f32)
}

/// Where a new 1:1 window goes with `open` already open: `place`'s corner 17 px down and right per open window while that
/// stays 17 px inside the screen, else (17, 17) per open window while that does, else `place`'s corner.
pub fn talk_place([x, y, width, height]: [f32; 4], open: usize, screen: [f32; 2]) -> [f32; 2] {
    let step = CASCADE * open as f32;
    let fits = |left: f32, top: f32| left > 0.0 && top > 0.0 && left + width < screen[0] - CASCADE && top + height < screen[1] - CASCADE;
    if fits(x + step, y + step) {
        [x + step, y + step]
    } else if fits(step, step) {
        [step, step]
    } else {
        [x, y]
    }
}

/// The open 1:1 windows. The last one is the front.
pub struct Talks {
    windows: Vec<Talk>,
    /// Where the next window goes and its size: the last one moved or resized (saved with the window places).
    pub place: [f32; 4],
}

impl Default for Talks {
    fn default() -> Self {
        Self { windows: Vec::new(), place: TALK_PLACE }
    }
}

impl Talks {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn typing(&self) -> bool {
        self.windows.iter().any(|talk| talk.typing)
    }

    pub fn blur(&mut self) {
        for talk in &mut self.windows {
            talk.typing = false;
        }
    }

    /// `windows` lists each one as `Whisper:<name>`.
    pub fn window_names(&self) -> Vec<String> {
        self.windows.iter().filter(|talk| talk.frame.open).map(|talk| format!("Whisper:{}", talk.partner)).collect()
    }

    /// Each window's partner, lines, input, whether the input has the caret, and its place and size, the front one last.
    pub fn logs(&self) -> impl Iterator<Item = (&str, Vec<&str>, &str, bool, [f32; 4])> {
        self.windows
            .iter()
            .map(|talk| (talk.partner.as_str(), talk.lines.iter().map(|(line, _)| line.as_str()).collect(), talk.input.as_str(), talk.typing, talk.place()))
    }

    /// Each window's title (`friend` is msg 102) and code, in the order of `logs`.
    pub fn titles(&self, friend: &str) -> impl Iterator<Item = (String, Option<&str>)> {
        self.windows.iter().map(move |talk| (talk.title(friend), talk.code.as_deref()))
    }

    /// `partner`'s log, if their window is open.
    pub fn log_of(&self, partner: &str) -> Vec<String> {
        self.index_of(partner).map(|index| self.windows[index].lines.iter().map(|(line, _)| line.clone()).collect()).unwrap_or_default()
    }

    /// The front window's partner.
    pub fn front(&self) -> Option<&str> {
        self.windows.last().map(|talk| talk.partner.as_str())
    }

    /// Opens that partner's window, or brings the open one to the front.
    pub fn ensure(&mut self, partner: &str, who: &Partner) {
        let partner = partner.trim();
        if partner.is_empty() {
            return;
        }
        if let Some(index) = self.index_of(partner) {
            self.bring_to_front(index);
            self.windows.last_mut().unwrap().frame.open = true;
            return;
        }
        let size = talk_size([self.place[2], self.place[3]]);
        let mut frame = Frame::new(talk_place([self.place[0], self.place[1], size[0], size[1]], self.windows.len(), screen()), size[0]);
        frame.open = true;
        self.windows.push(Talk {
            partner: partner.to_owned(),
            lines: Vec::new(),
            input: String::new(),
            caret: Caret::default(),
            history: History::default(),
            scroll: 0,
            typing: false,
            frame,
            size,
            grip: window::Grip::default(),
            tie: who.tie,
            code: who.code.clone(),
        });
    }

    /// A whisper line for `name`'s window (`own`: ours): an open one takes it and comes to the front; with none, one opens
    /// for it when `opens` (the Friend Setup box for the sender's kind).
    pub fn offer(&mut self, name: &str, line: String, own: bool, opens: bool, who: &Partner) -> Offer {
        let name = name.trim();
        let open = self.index_of(name).is_some();
        if name.is_empty() || !(open || opens) {
            return Offer::default();
        }
        self.ensure(name, who);
        self.push_line(name, line, own);
        Offer { taken: true, opened: !open }
    }

    /// Opens or raises `partner`'s window with the caret in its input: the player asked for it ("Open 1:1 Chat").
    pub fn open_typing(&mut self, partner: &str, who: &Partner) {
        self.ensure(partner, who);
        let partner = partner.trim();
        for talk in &mut self.windows {
            talk.typing = talk.partner.eq_ignore_ascii_case(partner);
        }
    }

    pub fn push_line(&mut self, partner: &str, line: String, own: bool) {
        let Some(talk) = self.windows.iter_mut().find(|talk| talk.partner.eq_ignore_ascii_case(partner)) else { return };
        talk.lines.push((line, own));
        talk.scroll = 0;
        if talk.lines.len() > LINE_CAP {
            let extra = talk.lines.len() - LINE_CAP;
            talk.lines.drain(0..extra);
        }
    }

    /// Closes `partner`'s window (`/q` typed in it).
    pub fn close(&mut self, partner: &str) {
        if let Some(index) = self.index_of(partner) {
            self.windows.remove(index);
        }
    }

    /// The wheel over a window scrolls its log by `rows` (as the chat's); whether it was over one.
    pub fn wheel(&mut self, cursor: [f32; 2], rows: i32, font: &Font) -> bool {
        let Some((index, _)) = self.hit(cursor) else { return false };
        let talk = &mut self.windows[index];
        let total = log_rows(&talk.lines, talk.log_width(), &|text| font.width(text)).len();
        talk.scroll = scrolled(talk.scroll, rows, total, talk.log_rows());
        true
    }

    pub fn hit(&self, cursor: [f32; 2]) -> Option<(usize, TalkHit)> {
        self.windows.iter().enumerate().rev().find_map(|(index, talk)| talk.hit(cursor).map(|hit| (index, hit)))
    }

    /// Brings window `index` to the front.
    pub fn raise(&mut self, index: usize) {
        self.bring_to_front(index);
    }

    /// The button going down on window `index`: it comes to the front, and its title bar grabs it or its grip sizes it.
    /// A press on window `index`: its title bar grabs it, its grip sizes it. A second press on the title soon after
    /// gives the partner's code to copy, when known.
    pub fn press(&mut self, index: usize, hit: TalkHit, cursor: [f32; 2]) -> Option<String> {
        if index >= self.windows.len() {
            return None;
        }
        self.bring_to_front(index);
        let talk = self.windows.last_mut().unwrap();
        match hit {
            TalkHit::Title(TitleHit::Title) => {
                let twice = talk.frame.title_pressed_twice();
                talk.frame.start_drag(cursor);
                return talk.code.clone().filter(|_| twice);
            }
            TalkHit::Resize => talk.grip.start(cursor, talk.size),
            _ => {}
        }
        None
    }

    /// A click (the button let go) on window `index`: its close button closes it, its input takes the caret. Whether
    /// it closed.
    pub fn click(&mut self, index: usize, hit: TalkHit) -> bool {
        if index >= self.windows.len() {
            return false;
        }
        self.bring_to_front(index);
        let last = self.windows.len() - 1;
        match hit {
            TalkHit::Title(TitleHit::Close) => {
                self.windows.remove(last);
                return true;
            }
            TalkHit::Input => {
                for (place, talk) in self.windows.iter_mut().enumerate() {
                    talk.typing = place == last;
                }
            }
            _ => {}
        }
        false
    }

    fn focused(&mut self) -> Option<&mut Talk> {
        self.windows.iter_mut().find(|talk| talk.typing)
    }

    /// Types at the caret of the window being typed in (over the selection), up to the chat line's 234 bytes as sent.
    pub fn type_text(&mut self, text: &str) {
        let Some(talk) = self.focused() else { return };
        let text: String = text.chars().filter(|character| !character.is_control()).collect();
        let fits = |candidate: &str| crate::chat::capped(candidate, crate::chat::MESSAGE_MOST).len() == candidate.len();
        talk.caret.insert(&mut talk.input, &text, &fits);
    }

    pub fn backspace(&mut self) {
        if let Some(talk) = self.focused() {
            talk.caret.backspace(&mut talk.input);
        }
    }

    pub fn delete(&mut self) {
        if let Some(talk) = self.focused() {
            talk.caret.delete(&mut talk.input);
        }
    }

    /// Left, Right, Home, End; with Shift they select.
    pub fn go(&mut self, to: Move, select: bool) {
        if let Some(talk) = self.focused() {
            talk.caret.go(&talk.input, to, select);
        }
    }

    pub fn select_all(&mut self) {
        if let Some(talk) = self.focused() {
            talk.caret.select_all(&talk.input);
        }
    }

    /// The selected text, for the clipboard.
    pub fn selected(&self) -> String {
        let talk = self.windows.iter().find(|talk| talk.typing);
        talk.and_then(|talk| talk.caret.selection(&talk.input).map(|range| talk.input[range].to_owned())).unwrap_or_default()
    }

    /// Takes the selection out (Ctrl+X); returns it.
    pub fn cut(&mut self) -> String {
        self.focused().map(|talk| talk.caret.take_selection(&mut talk.input)).unwrap_or_default()
    }

    /// Up / Down: the lines sent from this window, the unsent text back past the newest.
    pub fn recall(&mut self, up: bool) {
        let Some(talk) = self.focused() else { return };
        let line = if up { talk.history.up(&talk.input) } else { talk.history.down() }.map(str::to_owned);
        if let Some(line) = line {
            talk.input = line;
            talk.caret.reset();
        }
    }

    /// The focused window's partner and the text just sent.
    pub fn take_input(&mut self) -> Option<(String, String)> {
        let talk = self.focused()?;
        let text = std::mem::take(&mut talk.input);
        talk.caret.reset();
        talk.history.sent(&text);
        let text = text.trim().to_owned();
        (!text.is_empty()).then(|| (talk.partner.clone(), text))
    }

    pub fn drag_to(&mut self, cursor: [f32; 2]) {
        for talk in &mut self.windows {
            talk.frame.drag_to(cursor, talk.size[1]);
        }
    }

    /// Where the windows not held are (x, y, width, height): what /window docks others to.
    pub fn dock_rects(&self) -> impl Iterator<Item = [f32; 4]> + '_ {
        self.windows.iter().filter(|talk| !talk.frame.dragging()).map(|talk| talk.frame.rect(talk.size[1]))
    }

    /// Lets go of a held window; the next one opens where it was left.
    pub fn drop_drag(&mut self) -> bool {
        let dropped = self.windows.iter_mut().find_map(|talk| talk.frame.drop_drag().then(|| talk.place()));
        if let Some(place) = dropped {
            self.place = place;
        }
        dropped.is_some()
    }

    /// While a grip is held, the window takes the size the pointer asks for; whether one is held.
    pub fn resize_to(&mut self, cursor: [f32; 2]) -> bool {
        let Some(talk) = self.windows.iter_mut().find(|talk| talk.grip.asked(cursor).is_some()) else { return false };
        talk.size = talk_size(talk.grip.asked(cursor).unwrap());
        talk.frame.set_width(talk.size[0]);
        true
    }

    /// Lets go of a grip; the next window takes that size.
    pub fn stop_resize(&mut self) -> bool {
        let stopped = self.windows.iter_mut().find_map(|talk| talk.grip.stop().then(|| talk.place()));
        if let Some(place) = stopped {
            self.place = place;
        }
        stopped.is_some()
    }

    pub fn button_boxes(&self) -> Vec<(String, [f32; 4])> {
        let mut boxes = Vec::new();
        for talk in self.windows.iter().filter(|talk| talk.frame.open) {
            let place = |at: [f32; 2], size: [f32; 2]| {
                let [x, y] = talk.frame.at(at);
                [x, y, size[0], size[1]]
            };
            let (corner, size) = talk.input_box();
            boxes.push((format!("whisper_input:{}", talk.partner), place(corner, size)));
            boxes.push((format!("whisper_close:{}", talk.partner), place(talk.frame.close_button(), crate::window::BUTTON_SIZE)));
            boxes.push((format!("whisper_title:{}", talk.partner), place([0.0, 0.0], [talk.size[0] - 20.0, TITLE_HEIGHT])));
            boxes.push((format!("whisper_grip:{}", talk.partner), place([talk.size[0] - window::GRIP, talk.size[1] - window::GRIP], [window::GRIP; 2])));
            boxes.push((format!("whisper_log:{}", talk.partner), place(LOG_AT, [talk.size[0] - 2.0, talk.size[1] - LOG_UNDER])));
        }
        boxes
    }

    /// Each window over the ones before it; `caret` when the caret blinks on; `friend` is a friend's title tag.
    #[allow(clippy::too_many_arguments)]
    pub fn draw<'a>(
        &self,
        layer: &mut Layer<'a>,
        chrome: &'a Chrome,
        assets: &'a crate::chat::Assets,
        font: &Font,
        pointer: ([f32; 2], bool),
        caret: bool,
        friend: &str,
    ) {
        let measure = |text: &str| font.width(text);
        for talk in self.windows.iter().filter(|talk| talk.frame.open) {
            layer.esc(crate::escape::WindowId::Whisper);
            let at = |local: [f32; 2]| talk.frame.at(local);
            let [width, height] = talk.size;
            talk.frame.draw_title_no_minimize(layer, chrome, &talk.title(friend), pointer.0);
            // The log on the chat's see-through dark between grey edges, over the footer: the newest rows that fit,
            // scrolled back from the newest.
            let log = [width - 2.0, height - LOG_UNDER];
            layer.sprites.push((&assets.dark, at(LOG_AT), log));
            for x in [0.0, width - 1.0] {
                layer.sprites.push((&chrome.border, at([x, LOG_AT[1]]), [1.0, log[1]]));
            }
            chrome.draw_footer(layer, at([0.0, height]), width, FOOTER);
            let rows = log_rows(&talk.lines, talk.log_width(), &measure);
            let end = rows.len() - talk.scroll.min(rows.len());
            for (row, (text, own)) in rows[end.saturating_sub(talk.log_rows())..end].iter().enumerate() {
                layer.texts.push((text.clone(), at([LOG_AT[0] + 4.0, LOG_AT[1] + 2.0 + row as f32 * LINE]), if *own { OWN_LINE } else { PARTNER_LINE }));
            }
            // The input: a white box in a grey line, the part around the caret that fits, the selection and the caret.
            let (corner, size) = talk.input_box();
            layer.sprites.push((&chrome.border, at(corner), size));
            layer.sprites.push((&chrome.white, at([corner[0] + 1.0, corner[1] + 1.0]), [size[0] - 2.0, size[1] - 2.0]));
            let text = &talk.input;
            let caret_at = talk.caret.at(text);
            let shown = shown_part(text, caret_at, size[0] - 6.0, &measure);
            let [x, y] = [corner[0] + 3.0, corner[1] + 1.0];
            if let Some(range) = talk.caret.selection(text).filter(|_| talk.typing) {
                let [from, to] = [range.start, range.end].map(|at| at.clamp(shown.start, shown.end));
                layer.sprites.push((&chrome.selection, at([x + measure(&text[shown.start..from]), y]), [measure(&text[from..to]), font.line_height()]));
            }
            layer.texts.push((text[shown.clone()].to_owned(), at([x, y]), [0, 0, 0]));
            if talk.typing && caret {
                layer.sprites.push((&chrome.caret, at([x + measure(&text[shown.start..caret_at]), y + 1.0]), [1.0, font.line_height() - 2.0]));
            }
            layer.sprites.push((&assets.grip, at([width - window::GRIP, height - window::GRIP]), assets.grip.size));
        }
    }

    fn index_of(&self, partner: &str) -> Option<usize> {
        self.windows.iter().position(|talk| talk.partner.eq_ignore_ascii_case(partner))
    }

    fn bring_to_front(&mut self, index: usize) {
        if index + 1 < self.windows.len() {
            let talk = self.windows.remove(index);
            self.windows.push(talk);
        }
    }
}

impl Talk {
    fn hit(&self, cursor: [f32; 2]) -> Option<TalkHit> {
        let local = self.frame.local(cursor, self.size[1])?;
        // No minimize button: that corner of the title bar is the title.
        match self.frame.title_hit(local) {
            Some(TitleHit::Close) => return Some(TalkHit::Title(TitleHit::Close)),
            Some(_) => return Some(TalkHit::Title(TitleHit::Title)),
            None => {}
        }
        if window::on_grip(self.size, local) {
            return Some(TalkHit::Resize);
        }
        let (corner, size) = self.input_box();
        Some(if contains(corner, size, local) { TalkHit::Input } else { TalkHit::Window })
    }
}

/// What a line typed in a 1:1 window does: one starting with `/` is a command, `/q` closing the window and `/savechat`
/// saving its log; any other runs as if typed in the chat.
#[derive(Debug, PartialEq)]
pub enum TalkLine<'a> {
    Whisper(&'a str),
    Close,
    Save,
    Command(&'a str),
}

pub fn talk_line(text: &str) -> TalkLine<'_> {
    match text {
        "/q" | "/ㅂ" => TalkLine::Close,
        "/savechat" => TalkLine::Save,
        _ if text.starts_with('/') => TalkLine::Command(text),
        _ => TalkLine::Whisper(text),
    }
}

/// The log's rows: each line wrapped to `width` as the chat wraps, oldest first.
fn log_rows(lines: &[(String, bool)], width: f32, measure: &dyn Fn(&str) -> f32) -> Vec<(String, bool)> {
    lines.iter().flat_map(|(line, own)| crate::chat::wrap(line, width, measure).into_iter().map(move |row| (row, *own))).collect()
}

/// The scroll after the wheel moved `rows` (back is negative, as the chat's), kept between the newest row and the
/// oldest page.
fn scrolled(scroll: usize, rows: i32, total: usize, shown: usize) -> usize {
    (scroll as i32 - rows).clamp(0, total.saturating_sub(shown) as i32) as usize
}

/// The bytes of a one-line box's text shown in `width`: from where the text up to the caret still fits, as far as fits.
fn shown_part(text: &str, caret: usize, width: f32, measure: &dyn Fn(&str) -> f32) -> std::ops::Range<usize> {
    let from = text[..caret].char_indices().map(|(at, _)| at).find(|&from| measure(&text[from..caret]) <= width).unwrap_or(caret);
    let ends = text[from..].char_indices().map(|(at, character)| from + at + character.len_utf8());
    let end = ends.take_while(|&end| measure(&text[from..end]) <= width).last().unwrap_or(from).max(caret);
    from..end
}

/// The folder a 1:1 window's log is saved to.
pub const SAVE_FOLDER: &str = "Whisper";

/// Writes the log to `folder/<name>.txt`, or `<name>001.txt` and on when that is taken.
pub fn save_log(folder: &Path, partner: &str, lines: &[String]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let safe: String = partner.chars().filter(|character| !matches!(character, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let path = std::iter::once(folder.join(format!("{safe}.txt")))
        .chain((1..1000).map(|number| folder.join(format!("{safe}{number:03}.txt"))))
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join(format!("{safe}999.txt")));
    std::fs::write(&path, lines.join("\n"))?;
    Ok(path)
}

/// Friend Setup, as the game's: 213×90 at ((W − 640) / 2 + 200, 120·H / 480), titled "Friend Setup", its three boxes
/// at x 6, y 21 / 37 / 53 over the footer.
const SETUP_W: f32 = 213.0;
const SETUP_H: f32 = 90.0;
const SETUP_TITLE: usize = 355;
const SETUP_FOOTER: f32 = 21.0;
const SETUP_FIRST: [f32; 2] = [6.0, 21.0];
const SETUP_ROW: f32 = 16.0;
// ponytail: each box takes the row's width less 15; the game's ends 12 px past its words.
const SETUP_BOX: [f32; 2] = [SETUP_W - 15.0 - SETUP_FIRST[0], 12.0];
/// The boxes in the game's order: each one's button name, message and words when the data has none.
const SETUP_BOXES: [(&str, usize, &str); 3] = [
    ("strangers", STRANGERS_MESSAGE, "Open 1:1 Chat between Strangers"),
    ("friends", FRIENDS_MESSAGE, "Open 1:1 Chat between Friends"),
    ("alarm", ALARM_MESSAGE, "Alarm when receive a 1:1 Chat"),
];

#[derive(Debug, PartialEq)]
pub enum SetupHit {
    Title(TitleHit),
    /// A box, by its place in `SETUP_BOXES`.
    Box(usize),
    Window,
}

#[derive(Debug, PartialEq)]
pub enum SetupClick {
    Close,
    Changed(OpenSettings),
}

pub struct FriendSetup {
    pub frame: Frame,
    pub settings: OpenSettings,
}

impl FriendSetup {
    pub fn new(settings: OpenSettings, [width, height]: [f32; 2]) -> Self {
        let mut frame = Frame::new([((width - 640.0) / 2.0 + 200.0).floor(), (120.0 * height / 480.0).floor()], SETUP_W);
        frame.open = true;
        Self { frame, settings }
    }

    pub fn height() -> f32 {
        SETUP_H
    }

    fn row_at(row: usize) -> [f32; 2] {
        [SETUP_FIRST[0], SETUP_FIRST[1] + row as f32 * SETUP_ROW]
    }

    /// Box `row`'s setting.
    fn setting(&mut self, row: usize) -> &mut bool {
        match row {
            0 => &mut self.settings.strangers,
            1 => &mut self.settings.friends,
            _ => &mut self.settings.alarm,
        }
    }

    pub fn hit(&self, cursor: [f32; 2]) -> Option<SetupHit> {
        let local = self.frame.local(cursor, SETUP_H)?;
        if let Some(hit) = self.frame.title_hit(local) {
            return Some(SetupHit::Title(hit));
        }
        let row = (0..SETUP_BOXES.len()).find(|&row| contains(Self::row_at(row), SETUP_BOX, local));
        Some(row.map_or(SetupHit::Window, SetupHit::Box))
    }

    pub fn click(&mut self, hit: SetupHit) -> Option<SetupClick> {
        match hit {
            SetupHit::Title(TitleHit::Close) => Some(SetupClick::Close),
            SetupHit::Box(row) => {
                let on = self.setting(row);
                *on = !*on;
                Some(SetupClick::Changed(self.settings))
            }
            _ => None,
        }
    }

    pub fn button_boxes(&self) -> Vec<(&'static str, [f32; 4])> {
        if !self.frame.open || self.frame.minimized {
            return Vec::new();
        }
        let place = |row: usize| {
            let [x, y] = self.frame.at(Self::row_at(row));
            [x, y, SETUP_BOX[0], SETUP_BOX[1]]
        };
        SETUP_BOXES.iter().enumerate().map(|(row, (name, ..))| (*name, place(row))).collect()
    }

    /// The checkbox pictures, off and on.
    pub fn draw<'a>(&self, layer: &mut Layer<'a>, chrome: &'a Chrome, checkbox: &'a [Texture; 2], messages: &[String], cursor: [f32; 2]) {
        if !self.frame.open {
            return;
        }
        let title = messages.get(SETUP_TITLE).filter(|text| !text.is_empty()).map_or("Friend Setup", String::as_str);
        self.frame.draw_title(layer, chrome, title, cursor);
        if self.frame.minimized {
            return;
        }
        let at = |local: [f32; 2]| self.frame.at(local);
        chrome.draw_body(layer, self.frame.position, [SETUP_W, SETUP_H]);
        chrome.draw_footer(layer, at([0.0, SETUP_H]), SETUP_W, SETUP_FOOTER);
        let ons = [self.settings.strangers, self.settings.friends, self.settings.alarm];
        for (row, ((_, id, fallback), on)) in SETUP_BOXES.iter().zip(ons).enumerate() {
            let text = messages.get(*id).filter(|text| !text.is_empty()).cloned().unwrap_or_else(|| (*fallback).to_owned());
            let corner = Self::row_at(row);
            let image = &checkbox[usize::from(on)];
            layer.sprites.push((image, at(corner), image.size));
            layer.texts.push((text, at([corner[0] + 14.0, corner[1] - 1.0]), [0, 0, 0]));
        }
    }
}

/// The lines `/ex` and its answers print: the block list (cyan) and the results of `/ex name`, `/in name`, `/exall` and
/// `/inall` (yellow).
pub const NO_BLOCK_LIST: usize = 3395;
pub const BLOCK_LIST_TITLE: usize = 3396;

/// The name `/ex` or `/in` takes: the rest of the line as typed, at most 24 bytes as sent; a longer one is ignored.
pub fn block_name(name: &str) -> Option<&str> {
    (!name.is_empty() && crate::chat::capped(name, crate::chat::NAME_MOST).len() == name.len()).then_some(name)
}

/// The answer to `/ex` alone, in the chat: "There is no block list.", or "-Block list-" and a line a name.
pub fn block_list_lines(names: &[String], messages: &[String]) -> Vec<String> {
    let message = |id: usize| messages.get(id).cloned().unwrap_or_default();
    if names.is_empty() {
        return vec![message(NO_BLOCK_LIST)];
    }
    std::iter::once(message(BLOCK_LIST_TITLE)).chain(names.iter().cloned()).collect()
}

/// The line after the name for the result of `/ex name` (none when it worked; 194 failed, 195 the list is full) or
/// `/in name` (196 accepted, 197 failed, 198 full).
pub fn setting_message(allow: bool, result: u8) -> Option<usize> {
    let result = usize::from(result.min(2));
    if allow { Some(196 + result) } else { (result != 0).then_some(193 + result) }
}

/// The line for the result of `/exall` (3427 done, 3428 failed) or `/inall` (3429, 3430).
pub fn setting_all_message(allow: bool, result: u8) -> usize {
    3427 + 2 * usize::from(allow) + usize::from(result != 0)
}

// ponytail: a plain white box with a grey edge, black text; the game's box art and its light text would replace it.
const AWAY_SIZE: [f32; 2] = [280.0, 48.0];
const AWAY_TEXT: [f32; 2] = [15.0, 6.0];
const AWAY_EDIT: ([f32; 2], [f32; 2]) = ([15.0, 22.0], [203.0, 16.0]);
/// The OK button, `w − 55` and `h − 32` in.
const AWAY_OK: [f32; 2] = [AWAY_SIZE[0] - 55.0, AWAY_SIZE[1] - 32.0];

#[derive(Debug, PartialEq)]
pub enum AwayHit {
    Ok,
    Box,
}

/// The away message's box: what `/am` opens, holding the message, with OK (also Enter) and no close or cancel.
pub struct AwayPrompt {
    pub typed: String,
}

impl AwayPrompt {
    pub fn new(typed: String) -> Self {
        Self { typed }
    }

    /// Typed at the end, up to 100 bytes as sent.
    pub fn type_text(&mut self, text: &str) {
        let text: String = text.chars().filter(|character| !character.is_control()).collect();
        let joined = format!("{}{text}", self.typed);
        self.typed = crate::chat::capped(&joined, AWAY_MOST).to_owned();
    }

    /// Its corner: 185 and 180 in from where a 640×480 screen would sit in the middle.
    fn corner() -> [f32; 2] {
        let size = screen();
        [((size[0] - 640.0) / 2.0).floor() + 185.0, ((size[1] - 480.0) / 2.0).floor() + 180.0]
    }

    pub fn hit(&self, cursor: [f32; 2], ok: [f32; 2]) -> Option<AwayHit> {
        if contains(Self::ok_at(), ok, cursor) {
            return Some(AwayHit::Ok);
        }
        contains(Self::corner(), AWAY_SIZE, cursor).then_some(AwayHit::Box)
    }

    pub fn button_boxes(&self, ok: [f32; 2]) -> Vec<(&'static str, [f32; 4])> {
        let [x, y] = Self::ok_at();
        vec![("away_ok", [x, y, ok[0], ok[1]])]
    }

    /// Where its OK button goes on screen.
    pub fn ok_at() -> [f32; 2] {
        let corner = Self::corner();
        [corner[0] + AWAY_OK[0], corner[1] + AWAY_OK[1]]
    }

    /// The box and its text; the OK button goes over it (`ok_at`).
    pub fn draw<'a>(&self, layer: &mut Layer<'a>, chrome: &'a Chrome, messages: &[String], caret: bool) {
        let corner = Self::corner();
        let at = |local: [f32; 2]| [corner[0] + local[0], corner[1] + local[1]];
        layer.sprites.push((&chrome.border, corner, AWAY_SIZE));
        layer.sprites.push((&chrome.white, at([1.0, 1.0]), [AWAY_SIZE[0] - 2.0, AWAY_SIZE[1] - 2.0]));
        let prompt = messages.get(AWAY_PROMPT).filter(|text| !text.is_empty()).cloned().unwrap_or_else(|| "Please enter Away Message.".to_owned());
        layer.texts.push((prompt, at(AWAY_TEXT), [0, 0, 0]));
        let (edit, size) = AWAY_EDIT;
        layer.sprites.push((&chrome.border, at(edit), size));
        layer.sprites.push((&chrome.white, at([edit[0] + 1.0, edit[1] + 1.0]), [size[0] - 2.0, size[1] - 2.0]));
        let shown = if caret { format!("{}|", self.typed) } else { self.typed.clone() };
        layer.texts.push((shown, at([edit[0] + 3.0, edit[1] + 1.0]), [0, 0, 0]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_a_window_only_for_the_box_that_is_on() {
        // All three on out of the box, and for a file that doesn't name them.
        let all = OpenSettings::default();
        assert!(all.friends && all.strangers && all.alarm);
        assert_eq!(OpenSettings::decode(""), all);
        assert!(all.opens(true) && all.opens(false));
        let friends = OpenSettings { strangers: false, ..all };
        assert!(friends.opens(true) && !friends.opens(false));
        let strangers = OpenSettings { friends: false, ..all };
        assert!(!strangers.opens(true) && strangers.opens(false));
        let off = OpenSettings { friends: false, strangers: false, alarm: false };
        assert_eq!(OpenSettings::decode(&off.encode()), off);
        assert_eq!(OpenSettings::decode("friends=0\n"), strangers);
    }

    #[test]
    fn a_whisper_line_goes_to_its_window_or_the_chat() {
        let mut talks = Talks::default();
        let mut chat = crate::chat::Chat::with_tabs(crate::chat::default_tabs());
        let shown = |chat: &crate::chat::Chat| chat.tab_lines(0).iter().map(|row| row.0.clone()).collect::<Vec<_>>();
        let friend = Partner { tie: Tie::Friend, code: Some("813-380".into()) };
        let received = |text: &str| Line {
            talk: format!("Poring : {text}"),
            own: false,
            shown: received_line("Poring", text, &friend, false),
            record: received_record("Poring", text),
        };
        // No window and the box off: a chat line, in its shown form; the full log keeps the record.
        let offer = route(&mut talks, &mut chat, "Poring", received("one"), &friend, false, crate::chat::Kind::Whisper);
        assert_eq!(offer, Offer::default());
        assert_eq!(shown(&chat), ["[ Friend Poring (813-380) ] : one"]);
        assert_eq!(chat.lines.last().map(|line| line.0.as_str()), Some("( From Poring ) : one"));
        assert!(talks.is_empty());
        // The box on: a window opens and takes it, titled and coded for its partner; the chat window shows nothing.
        let offer = route(&mut talks, &mut chat, "Poring", received("two"), &friend, true, crate::chat::Kind::Whisper);
        assert_eq!(offer, Offer { taken: true, opened: true });
        assert_eq!(talks.window_names(), ["Whisper:Poring"]);
        assert_eq!(talks.titles("Friend").collect::<Vec<_>>(), [("Poring  (Friend)  *^_^*".to_owned(), Some("813-380"))]);
        assert_eq!(shown(&chat), ["[ Friend Poring (813-380) ] : one"]);
        // A window already open takes the line whatever the box says, and opens nothing new.
        let echo = Line { talk: "Me : three".into(), own: true, shown: echo_line("Poring", "three", &friend), record: "( To Poring ) : three".into() };
        let offer = route(&mut talks, &mut chat, "poring", echo, &Partner::default(), false, crate::chat::Kind::Whisper);
        assert_eq!(offer, Offer { taken: true, opened: false });
        assert_eq!(talks.windows[0].lines, [("Poring : two".to_owned(), false), ("Me : three".to_owned(), true)]);
        assert_eq!(shown(&chat), ["[ Friend Poring (813-380) ] : one"]);
        assert_eq!(chat.lines.last().map(|line| line.0.as_str()), Some("( To Poring ) : three"));
    }

    #[test]
    fn a_partner_is_a_friend_then_a_guild_member_with_the_first_code_found() {
        let code = |id: u32| Some(crate::trade::c_code(id));
        assert_eq!(partner(Some(150_014), Some(150_014), None), Partner { tie: Tie::Friend, code: code(150_014) });
        assert_eq!(partner(None, Some(150_000), Some(7)), Partner { tie: Tie::Member, code: code(150_000) });
        assert_eq!(partner(None, None, Some(150_004)), Partner { tie: Tie::Stranger, code: code(150_004) });
        assert_eq!(partner(None, None, Some(0)), Partner::default());
        assert_eq!(partner(None, None, None), Partner::default());
    }

    #[test]
    fn a_whisper_line_says_who_sent_it_and_their_code() {
        let code = Some("813-380".to_owned());
        let [friend, member, stranger] = [Tie::Friend, Tie::Member, Tie::Stranger].map(|tie| Partner { tie, code: code.clone() });
        assert_eq!(received_line("Poring", "hi", &friend, true), "[ Friend Poring (813-380) ] : hi");
        assert_eq!(received_line("Poring", "hi", &member, true), "[ Poring (813-380) ] : hi");
        assert_eq!(received_line("Poring", "hi", &member, false), "[ Member Poring (813-380) ] : hi");
        assert_eq!(received_line("Poring", "hi", &stranger, false), "( From Poring [813-380] ) : hi");
        // No code known: none shown.
        assert_eq!(received_line("Poring", "hi", &Partner::default(), false), "( From Poring ) : hi");
        assert_eq!(received_line("Poring", "hi", &Partner { tie: Tie::Friend, code: None }, false), "[ Friend Poring ] : hi");
        // Our echo: to a friend or guild member with the code; to anyone else as before.
        assert_eq!(echo_line("Poring", "hi", &friend), "[ To Poring (813-380) ] : hi");
        assert_eq!(echo_line("Poring", "hi", &member), "[ To Poring (813-380) ] : hi");
        assert_eq!(echo_line("Poring", "hi", &stranger), "( To Poring ) : hi");
    }

    #[test]
    fn a_talk_window_is_titled_by_its_tie_and_a_title_double_press_gives_its_code() {
        let mut talks = Talks::default();
        talks.ensure("Drops", &Partner { tie: Tie::Member, code: Some("8-333".into()) });
        talks.ensure("Lunatic", &Partner::default());
        let titles: Vec<_> = talks.titles("Friend").collect();
        assert_eq!(titles, [("Drops  (GuildMember)  *^_^*".to_owned(), Some("8-333")), ("Lunatic".to_owned(), None)]);
        // Each press on the title of the one with a code: the first grabs it, the second soon after gives the code.
        let title = |talks: &Talks, index: usize| {
            let [x, y] = talks.windows[index].frame.position;
            [x + 40.0, y + 5.0]
        };
        let drops = title(&talks, 0);
        assert_eq!(talks.press(0, TalkHit::Title(TitleHit::Title), drops), None);
        talks.drop_drag();
        assert_eq!(talks.press(1, TalkHit::Title(TitleHit::Title), drops), Some("8-333".to_owned()));
        talks.drop_drag();
        // No code: nothing to copy.
        let lunatic = title(&talks, 0);
        talks.press(0, TalkHit::Title(TitleHit::Title), lunatic);
        assert_eq!(talks.press(1, TalkHit::Title(TitleHit::Title), lunatic), None);
    }

    #[test]
    fn an_administrators_whisper_goes_to_the_announcement_bar() {
        let shown = "[ Admin (813-333) ] : hello";
        // A 1:1 window took it: name and text alone; else the chat's line.
        assert_eq!(bar_line(true, true, "Admin", "hello", shown, "Me").as_deref(), Some("[ Admin ] : hello"));
        assert_eq!(bar_line(true, false, "Admin", "hello", shown, "Me").as_deref(), Some(shown));
        // Not for one in the player's own name that the chat showed, nor for anyone else's whisper.
        assert_eq!(bar_line(true, false, "Me", "hello", shown, "Me"), None);
        assert_eq!(bar_line(true, true, "Me", "hello", shown, "Me").as_deref(), Some("[ Me ] : hello"));
        assert_eq!(bar_line(false, false, "Admin", "hello", "( From Admin ) : hello", "Me"), None);
        assert_eq!(bar_line(false, true, "Admin", "hello", "( From Admin ) : hello", "Me"), None);
    }

    #[test]
    fn an_administrators_whisper_is_in_every_tab() {
        assert_eq!((received_kind(true), received_kind(false)), (crate::chat::Kind::Broadcast, crate::chat::Kind::Whisper));
    }

    #[test]
    fn the_result_echoes_the_last_whisper_sent() {
        let mut messages = vec![String::new(); 151];
        messages[148] = "There is no such character name or the user is offline.".into();
        messages[149] = " doesn't want to receive your messages.".into();
        // An @command with a name in the box goes out as a whisper the server never answers; the next one is echoed.
        let mut sent = Sent { to: "Poring".into(), text: "@where".into() };
        assert_eq!(sent.result_line(0, &messages), "( To Poring ) : @where");
        sent = Sent { to: "Poring".into(), text: "first real whisper".into() };
        assert_eq!(sent.result_line(0, &messages), "( To Poring ) : first real whisper");
        assert_eq!(sent.result_line(1, &messages), format!("(Poring){}", messages[148]));
        assert_eq!(sent.result_line(2, &messages), "(Poring) doesn't want to receive your messages.");
        assert_eq!(sent.result_line(9, &messages), sent.result_line(1, &messages));
    }

    #[test]
    fn the_away_message_answers_every_whisper_but_an_automated_one() {
        let messages: Vec<String> = (0..950).map(|id| format!("m{id}")).collect();
        let mut away = Away::new(&messages);
        assert_eq!((away.on, away.message.as_str()), (false, "m940"));
        let prefix = "[Automated Message]";
        assert_eq!(away.reply("hi", prefix), None);
        away.on = true;
        away.message = "brb".into();
        assert_eq!(away.reply("hi", prefix).as_deref(), Some("[Automated Message]brb"));
        assert_eq!(away.reply("hi again", prefix).as_deref(), Some("[Automated Message]brb"));
        assert_eq!(away.reply("[Automated Message]out too", prefix), None);
        // 100 bytes as sent.
        let mut prompt = AwayPrompt::new("(Away)".into());
        prompt.type_text(&"a".repeat(120));
        assert_eq!(prompt.typed.len(), AWAY_MOST);
    }

    #[test]
    fn the_talk_input_edits_like_the_chat_line() {
        let mut talks = Talks::default();
        talks.open_typing("Poring", &Partner::default());
        talks.type_text("abc");
        talks.go(Move::Left, false);
        talks.go(Move::Left, false);
        talks.type_text("X");
        talks.go(Move::Home, false);
        talks.type_text("H");
        assert_eq!(talks.windows[0].input, "HaXbc");
        talks.go(Move::End, false);
        talks.go(Move::Left, true);
        assert_eq!(talks.cut(), "c");
        assert_eq!(talks.take_input(), Some(("Poring".to_owned(), "HaXb".to_owned())));
        // Up brings the line sent back; Down the empty draft.
        talks.recall(true);
        assert_eq!(talks.windows[0].input, "HaXb");
        talks.recall(false);
        assert_eq!(talks.windows[0].input, "");
        // 234 bytes as sent, as the chat line.
        talks.type_text(&"a".repeat(300));
        assert_eq!(talks.windows[0].input.len(), crate::chat::MESSAGE_MOST);
    }

    #[test]
    fn a_slash_line_in_a_talk_window_is_a_command() {
        assert_eq!(talk_line("hello"), TalkLine::Whisper("hello"));
        assert_eq!(talk_line("/q"), TalkLine::Close);
        assert_eq!(talk_line("/ㅂ"), TalkLine::Close);
        assert_eq!(talk_line("/savechat"), TalkLine::Save);
        assert_eq!(talk_line("/where"), TalkLine::Command("/where"));
        assert_eq!(talk_line("/quit"), TalkLine::Command("/quit"));
    }

    #[test]
    fn the_talk_log_wraps_and_scrolls() {
        // Six pixels a character.
        let measure = |text: &str| text.chars().count() as f32 * 6.0;
        let lines = [("Poring : one two three".to_owned(), false), ("me : hi".to_owned(), true)];
        let rows = log_rows(&lines, 60.0, &measure);
        assert_eq!(
            rows.iter().map(|(row, own)| (row.as_str(), *own)).collect::<Vec<_>>(),
            [("Poring :", false), ("one two", false), ("three", false), ("me : hi", true)]
        );
        // Back (rows up) and forward, kept between the newest row and the oldest page.
        assert_eq!(scrolled(0, 3, 10, 7), 0);
        assert_eq!(scrolled(0, -2, 10, 7), 2);
        assert_eq!(scrolled(2, -3, 10, 7), 3);
        assert_eq!(scrolled(3, 1, 10, 7), 2);
        assert_eq!(scrolled(0, -3, 5, 7), 0);
        // The input shows the part around the caret that fits.
        assert_eq!(shown_part("abcdef", 6, 24.0, &measure), 2..6);
        assert_eq!(shown_part("abcdef", 1, 24.0, &measure), 0..4);
        assert_eq!(shown_part("ab", 2, 24.0, &measure), 0..2);
    }

    #[test]
    fn one_window_per_partner_and_the_stranger_box() {
        let mut talks = Talks::default();
        assert!(OpenSettings::default().opens(false));
        talks.ensure("Poring", &Partner::default());
        talks.push_line("Poring", "Poring : hi".into(), false);
        talks.ensure("poring", &Partner::default());
        assert_eq!(talks.window_names(), ["Whisper:Poring"]);
        assert_eq!(talks.windows[0].lines.len(), 1);
        let input = {
            let [x, y, w, h] = talks.button_boxes().into_iter().find(|(name, _)| name == "whisper_input:Poring").unwrap().1;
            [x + w / 2.0, y + h / 2.0]
        };
        assert_eq!(talks.hit(input).map(|(_, hit)| hit), Some(TalkHit::Input));
        talks.click(0, TalkHit::Input);
        talks.type_text("hello");
        assert_eq!(talks.take_input(), Some(("Poring".into(), "hello".into())));
    }

    #[test]
    fn friend_setup_toggles_each_box() {
        let mut setup = FriendSetup::new(OpenSettings::default(), [1024.0, 768.0]);
        assert_eq!(setup.frame.position, [392.0, 192.0]);
        let point = |setup: &FriendSetup, name: &str| {
            let [x, y, w, h] = setup.button_boxes().into_iter().find(|(found, _)| *found == name).unwrap().1;
            [x + w / 2.0, y + h / 2.0]
        };
        let all = OpenSettings::default();
        let strangers = point(&setup, "strangers");
        let friends = point(&setup, "friends");
        let alarm = point(&setup, "alarm");
        assert_eq!(setup.click(setup.hit(strangers).unwrap()), Some(SetupClick::Changed(OpenSettings { strangers: false, ..all })));
        assert_eq!(setup.click(setup.hit(friends).unwrap()), Some(SetupClick::Changed(OpenSettings { strangers: false, friends: false, ..all })));
        assert_eq!(setup.click(setup.hit(alarm).unwrap()), Some(SetupClick::Changed(OpenSettings { strangers: false, friends: false, alarm: false })));
        assert_eq!(setup.click(setup.hit(strangers).unwrap()), Some(SetupClick::Changed(OpenSettings { friends: false, alarm: false, ..all })));
        assert_eq!(setup.click(SetupHit::Title(TitleHit::Close)), Some(SetupClick::Close));
    }

    #[test]
    fn block_commands_take_the_name_as_typed_and_print_the_games_lines() {
        assert_eq!(block_name("\"Big Poring\""), Some("\"Big Poring\""));
        assert_eq!(block_name(&"a".repeat(24)), Some("a".repeat(24).as_str()));
        assert_eq!(block_name(&"a".repeat(25)), None);
        assert_eq!(block_name(""), None);
        let messages: Vec<String> = (0..3400).map(|id| format!("m{id}")).collect();
        assert_eq!(block_list_lines(&[], &messages), ["m3395"]);
        assert_eq!(block_list_lines(&["Poring".into(), "Drops".into()], &messages), ["m3396", "Poring", "Drops"]);
        assert_eq!([0, 1, 2, 7].map(|result| setting_message(false, result)), [None, Some(194), Some(195), Some(195)]);
        assert_eq!([0, 1, 2].map(|result| setting_message(true, result)), [Some(196), Some(197), Some(198)]);
        assert_eq!([(false, 0), (false, 1), (true, 0), (true, 1)].map(|(allow, result)| setting_all_message(allow, result)), [3427, 3428, 3429, 3430]);
    }

    #[test]
    fn saves_the_log_as_the_name_then_numbered() {
        let folder = std::env::temp_dir().join(format!("rustnarok-whisper-{}", std::process::id()));
        let path = save_log(&folder, "Po/ring", &["Po/ring : hi".into()]).unwrap();
        assert_eq!(path, folder.join("Poring.txt"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Po/ring : hi");
        assert_eq!(save_log(&folder, "Po/ring", &[]).unwrap(), folder.join("Poring001.txt"));
        assert_eq!(save_log(&folder, "Po/ring", &[]).unwrap(), folder.join("Poring002.txt"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_new_talk_window_cascades_from_the_kept_place() {
        let screen = [1024.0, 768.0];
        // The first at the kept place; each further one 17 px down and right of it.
        assert_eq!(talk_place(TALK_PLACE, 0, screen), [0.0, 347.0]);
        assert_eq!(talk_place(TALK_PLACE, 1, screen), [17.0, 364.0]);
        assert_eq!(talk_place(TALK_PLACE, 3, screen), [51.0, 398.0]);
        // Past 17 px from the screen's bottom: (17n, 17n) instead, and the kept place when that won't do either.
        assert_eq!(talk_place([0.0, 600.0, 280.0, 120.0], 2, screen), [34.0, 34.0]);
        assert_eq!(talk_place([0.0, 600.0, 280.0, 120.0], 40, screen), [0.0, 600.0]);
    }

    #[test]
    fn the_grip_sizes_a_talk_window_in_32_px_steps() {
        assert_eq!(talk_size([100.0, 50.0]), TALK_SIZE);
        assert_eq!(talk_size([311.0, 151.0]), [280.0, 120.0]);
        assert_eq!(talk_size([312.0, 152.0]), [312.0, 152.0]);
        assert_eq!(talk_size([900.0, 900.0]), [504.0, 376.0]);
        // A grip held and moved; the next window opens at that size.
        let mut talks = Talks::default();
        talks.ensure("Poring", &Partner::default());
        let corner = [TALK_PLACE[0] + 270.0, TALK_PLACE[1] + 110.0];
        assert_eq!(talks.hit(corner).map(|(_, hit)| hit), Some(TalkHit::Resize));
        talks.press(0, TalkHit::Resize, corner);
        assert!(talks.resize_to([corner[0] + 40.0, corner[1] + 70.0]));
        assert!(talks.stop_resize());
        assert_eq!(talks.place, [0.0, 347.0, 312.0, 184.0]);
        talks.ensure("Drops", &Partner::default());
        assert_eq!(talks.logs().last().map(|(.., place)| place), Some([17.0, 364.0, 312.0, 184.0]));
    }
}
