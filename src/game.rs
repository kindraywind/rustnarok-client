//! The game scene's own actions on its state (`Game` in main.rs): NPC dialogs, attacking and walking, skills, chat,
//! items and trades, companions, and opening and closing windows.

use super::*;

/// Whether a unit blocks a click on the cell it's drawn on: not while walking, not while hiding (option 0x2), never a
/// warp or an NPC of job 111 or 139 (job 104 does). A dead one blocks until its fade ends: it stays in the units till then.
// ponytail: derived from each unit's state at the click rather than kept as a table updated on each stand, swing,
// flinch, sit and cast; the cells come out the same, except a swing or flinch while walking.
pub(crate) fn unit_blocks(job: u16, walking: bool, hide_option: u32) -> bool {
    !walking && hide_option & 0x2 == 0 && !matches!(job, 45 | 111 | 139)
}

/// The cells units block for a click: each blocking unit's drawn cell, and an Ice Wall's. Every other ground skill unit
/// (Safety Wall, Pneuma, Sanctuary, traps, portals, the unseen damage-only ones) can be stood on.
pub(crate) fn blocked_cells(units: &HashMap<u32, Actor>, skill_units: &HashMap<u32, (u32, [u16; 2], u8)>, now: Instant) -> std::collections::HashSet<[i32; 2]> {
    let standing = units.values().filter(|actor| unit_blocks(actor.job, actor.moving(), actor.hide_option)).map(|actor| actor::drawn_cell(actor.position(now)));
    standing.chain(skill_units.values().filter(|(kind, ..)| *kind == ICE_WALL_UNIT).map(|(_, cell, _)| cell.map(i32::from))).collect()
}

/// rathena's UNT_ICEWALL: the one ground skill unit whose cell the server makes unwalkable.
const ICE_WALL_UNIT: u32 = 0x8d;

/// How a press takes hold of a window to move it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Grab {
    /// By its title bar, when it's the window on top under the press: `App::press` does it for every such window.
    Title(Top),
    /// By its own press code: the whole window, a grip, a title bar that isn't the usual strip.
    Own,
}

/// One window's frame in `Game::frames`.
pub(crate) struct Framed<'a> {
    pub frame: &'a mut window::Frame,
    /// Its height when not minimized: a dragged window stays on the screen by it.
    pub height: f32,
    pub grab: Grab,
    /// Drawn: open, and for a companion's or a guild's window, its owner there (what /window docks to).
    pub shown: bool,
    /// In the basic info window's group: moved along when that window is dragged, if chained to it (`Game::chain`).
    pub member: bool,
}

impl Framed<'_> {
    /// Whether a press at `cursor` on top window `top` takes hold of this window.
    pub fn grabbed(&self, top: Option<Top>, cursor: [f32; 2]) -> bool {
        let Grab::Title(key) = self.grab else { return false };
        top == Some(key) && self.frame.local(cursor, self.height).is_some_and(|local| self.frame.title_hit(local) == Some(window::TitleHit::Title))
    }

    /// Shown only while `owner` is there too.
    fn owned(mut self, owner: bool) -> Self {
        self.shown &= owner;
        self
    }

    /// Shown when `shown`, for a frame whose `open` doesn't say.
    fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    fn member(mut self) -> Self {
        self.member = true;
        self
    }
}

/// What a press or click reaches: the window drawn on top under the pointer (`Game::top_at`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Top {
    Panel(Panel),
    /// A window Esc knows, whether or not it closes it.
    Esc(escape::WindowId),
    // The rest, named as `windows` names them where it does.
    /// Taming's slot machine.
    Slot,
    /// Change Cart's choice.
    CartChoice,
    /// The NPC's say window, its menu or its input box.
    NpcDialog,
    SpecialPopup,
    PartyBooking,
    GameMenu,
    GuildReason,
    GuildStorageLog,
    TradeAsked,
    BookingAsked,
    Refine,
    RouletteIcon,
    GoldPc,
    /// The cash shop button.
    CashShopButton,
    ConfirmDeal,
    MakingMaterial,
    ItemMerge,
    ChatSettings,
    /// A party member's small window, by their account.
    PartyHp(u32),
    SmallMinimap,
    Chat,
    QuestIcon,
    LevelUp,
    /// The pickup popup: a window among the others, though no press reaches it.
    Pickup,
}

impl Top {
    /// Its name in a click's `hit` (a member's window needs their name, `control::window_named` adds it).
    pub(crate) fn name(self) -> String {
        match self {
            Self::Panel(panel) => format!("{panel:?}"),
            Self::Esc(id) => id.name().to_owned(),
            Self::PartyHp(_) => "PartyHp".to_owned(),
            other => format!("{other:?}"),
        }
    }
}

impl Game {
    pub(crate) fn dialog_for(&mut self, npc: u32) -> &mut Dialog {
        if self.dialog.as_ref().is_none_or(|dialog| dialog.npc != npc) {
            self.dialog = Some(Dialog::new(npc));
            self.say.restart();
        }
        self.dialog.as_mut().unwrap()
    }

    /// The dialog's next/close button, `clicked` or pressed by key: Next and a clicked Close wait out the throttle. A
    /// key's Next that comes too soon goes through when the wait ends (`queued_dialog_press`); a click's is dropped.
    pub(crate) fn press_dialog_button(&mut self, clicked: bool) {
        let Some(dialog) = &self.dialog else { return };
        if dialog.button == DialogButton::None {
            return;
        }
        if dialog.button == DialogButton::Next || clicked {
            let now = Instant::now();
            let through = if clicked { self.say.throttle.pass(now) } else { self.say.throttle.press(now, npc_say::Queued::Next) };
            if !through {
                return;
            }
        }
        self.dialog_button();
    }

    /// Next or Close, now.
    fn dialog_button(&mut self) {
        let Some(dialog) = &mut self.dialog else { return };
        match dialog.button {
            DialogButton::Next => {
                let _ = self.session.next(dialog.npc);
                // The text stays until the next page replaces it.
                dialog.wipe = true;
                dialog.button = DialogButton::None;
            }
            DialogButton::Close => {
                let _ = self.session.close_dialog(dialog.npc);
                self.dismiss_dialog();
            }
            DialogButton::None => {}
        }
    }

    /// Picks the highlighted menu item, or cancels the conversation: the menu answers 255 and the menu and the cut-in
    /// go; an open say window is closed too, which the server hears. A menu without items cancels.
    pub(crate) fn choose(&mut self, cancel: bool) {
        let Some(dialog) = &mut self.dialog else { return };
        let Some(menu) = dialog.menu.take() else { return };
        let selected = menu.selected;
        // Warp Portal and Teleport: the map as it came; the row after the maps (Cancel) and Esc cancel.
        if let Some((skill, maps)) = dialog.warp.take() {
            let _ = self.session.select_warp_point(skill, maps.get(selected).filter(|_| !cancel).map_or("cancel", String::as_str));
            self.dismiss_dialog();
            return;
        }
        let cancel = cancel || menu.items.is_empty();
        let _ = self.session.choose(dialog.npc, if cancel { 255 } else { selected as u8 + 1 });
        if cancel {
            if dialog.say_window() {
                let _ = self.session.close_dialog(dialog.npc);
            }
            self.dismiss_dialog();
            self.cutin = None;
        } else if self.units.get(&dialog.npc).is_none_or(|unit| unit.vanish.is_some()) {
            // A box item's menu talks through a stand-in (clif_sendfakenpc) that the server takes away with the menu
            // still up. Class4-RO keeps the script and answers; stock rathena has already freed it (pc_useitem), and
            // nothing would come. So the answer doesn't hold the player: what the script says next opens a new dialog.
            self.dismiss_dialog();
        }
    }

    /// The NPC talk is over: the window goes, and a script-set size returns to the default. Where it was left stays.
    pub(crate) fn dismiss_dialog(&mut self) {
        self.dialog = None;
        self.say.end_talk();
    }

    /// The menu's OK, on the say window's 300 ms timer: by `key` (Enter, Space) one that comes too soon goes through
    /// when the wait ends (`queued_dialog_press`), a click's is dropped.
    pub(crate) fn menu_ok(&mut self, key: bool) {
        let now = Instant::now();
        let through = if key { self.say.throttle.press(now, npc_say::Queued::MenuOk) } else { self.say.throttle.pass(now) };
        if through {
            self.choose(false);
        }
    }

    /// Each frame: a key's Next or menu OK that came inside the 300 ms wait goes through once the wait is over, if
    /// what it pressed is still there.
    pub(crate) fn queued_dialog_press(&mut self, now: Instant) {
        let Some(queued) = self.say.throttle.queued() else { return };
        let still = self.dialog.as_ref().is_some_and(|dialog| match queued {
            npc_say::Queued::Next => dialog.button == DialogButton::Next,
            npc_say::Queued::MenuOk => dialog.menu.is_some(),
        });
        if !still {
            self.say.throttle.forget();
            return;
        }
        match self.say.throttle.due(now) {
            Some(npc_say::Queued::Next) => self.dialog_button(),
            Some(npc_say::Queued::MenuOk) => self.choose(false),
            None => {}
        }
    }

    /// The NPC dialog's buttons as the control socket names them, with the boxes their clicks test: `npc_next` or
    /// `npc_close`, each menu row shown as `npc_menu:<index>`, `npc_menu_ok` and `npc_menu_cancel`, and `npc_input_ok`;
    /// while a scroll bar shows, its arrows and thumb as `npc_say_scroll_up`, `_down`, `_thumb` (`npc_menu_scroll_...`).
    /// `ok` and `cancel` are the buttons' image sizes.
    pub(crate) fn dialog_button_boxes(&self, ok: [f32; 2], cancel: [f32; 2]) -> Vec<(String, [f32; 4])> {
        let Some(dialog) = &self.dialog else { return Vec::new() };
        let mut boxes = Vec::new();
        if let Some(input) = &dialog.input {
            let [x, y] = input.ok_on();
            boxes.push(("npc_input_ok".to_owned(), [x, y, ok[0], ok[1]]));
        }
        let name = match dialog.button {
            DialogButton::Next => Some("npc_next"),
            DialogButton::Close => Some("npc_close"),
            DialogButton::None => None,
        };
        if let Some(name) = name.filter(|_| dialog.say_window()) {
            boxes.push((name.to_owned(), self.say.button_box()));
        }
        let bar = |name: &str, parts: Option<[[f32; 4]; 3]>| {
            parts.into_iter().flatten().zip(["up", "down", "thumb"]).map(move |(area, part)| (format!("{name}_scroll_{part}"), area)).collect::<Vec<_>>()
        };
        if dialog.say_window() {
            boxes.extend(bar("npc_say", self.say.bar_boxes()));
        }
        if let Some(menu) = &dialog.menu {
            for (index, [x, y, width, height]) in menu.row_boxes() {
                let [x, y] = menu.frame(&self.npc_menu).at([x, y]);
                boxes.push((format!("npc_menu:{index}"), [x, y, width, height]));
            }
            boxes.extend(bar("npc_menu", menu.bar_boxes(menu.frame(&self.npc_menu).position)));
            let [ok_at, cancel_at] = menu.buttons().map(|place| menu.frame(&self.npc_menu).at(place));
            boxes.push(("npc_menu_ok".to_owned(), [ok_at[0], ok_at[1], ok[0], ok[1]]));
            boxes.push(("npc_menu_cancel".to_owned(), [cancel_at[0], cancel_at[1], cancel[0], cancel[1]]));
        }
        boxes
    }

    /// Enter or OK in the captcha box: the typed answer goes out.
    pub(crate) fn answer_captcha(&mut self) {
        if let Some(answer) = self.captcha.as_mut().and_then(captcha::Captcha::answer) {
            let _ = self.session.captcha_answer(&answer);
        }
    }

    /// The input box's OK: nothing for an empty field; otherwise the answer goes to an NPC still in view (a text
    /// one also to id 0) and the box closes.
    pub(crate) fn submit_input(&mut self) {
        let Some(dialog) = &mut self.dialog else { return };
        let Some(answer) = dialog.input.as_ref().and_then(npc_input::Input::answer) else { return };
        dialog.input = None;
        let (npc, over) = (dialog.npc, !dialog.said && dialog.menu.is_none() && !dialog.talking);
        let in_view = self.units.contains_key(&npc);
        let _ = match answer {
            npc_input::Answer::Number(value) if in_view => self.session.input_number(npc, value),
            npc_input::Answer::Text(text) if in_view || npc == 0 => self.session.input_text(npc, &text),
            _ => Ok(()),
        };
        // A box that came alone leaves nothing on screen: the talk is over until the script says more.
        if over {
            self.dismiss_dialog();
        }
    }

    /// Whether players win over monsters under the pointer: Shift held, or aiming a skill for players, but not both.
    // ponytail: "a skill for players" is one the server flags as for friends (Heal, Blessing); a skill table may list
    // more.
    /// Opens the dress room on the player's own look.
    pub(crate) fn open_dressroom(&mut self) {
        self.dressroom = Some(dressroom::Room::new(&character_look(&self.me), &self.dress_lists));
    }

    /// A click in the store search window.
    pub(crate) fn click_catalog(&mut self, hit: catalog::Hit, items: &HashMap<u32, ItemInfo>, cards: &inventory::CardNames) {
        let Some(catalog) = &mut self.catalog else { return };
        match hit {
            catalog::Hit::Title(TitleHit::Close) => self.close_catalog(),
            catalog::Hit::Title(title) => catalog.frame.click_title(title),
            catalog::Hit::Kind(buying) => catalog.buying = buying,
            catalog::Hit::Field(field) => {
                if catalog.enabled(field) {
                    catalog.focus = Some(field);
                }
            }
            catalog::Hit::Similar => catalog.similar = !catalog.similar,
            // A search names its items and cards, or says in the window why it can't.
            catalog::Hit::Search if catalog.can_search() => match catalog.query(items, cards) {
                Ok(query) => {
                    catalog.sent();
                    let _ = self.session.search_stores(catalog.buying, query.max, query.min, &query.items, &query.cards);
                }
                Err(message) => catalog.status = Some(message),
            },
            catalog::Hit::Search => {}
            catalog::Hit::Prev => catalog.prev(),
            catalog::Hit::Next => {
                if catalog.next() {
                    let _ = self.session.next_store_page();
                }
            }
            // A double click on a shop's name finds it; a Gold catalog asks before opening it.
            catalog::Hit::Row(index, column) => {
                if catalog.click_row(index) && column == catalog::Column::Shop {
                    let row = &catalog.rows[index];
                    let (account, store, item) = (row.account, row.store, row.item);
                    if catalog.remote {
                        self.question_box = Some(BoxQuestion::OpenStall { account, store, item });
                    } else {
                        let _ = self.session.pick_store(account, store, item);
                    }
                }
            }
            catalog::Hit::Window => catalog.focus = None,
        }
    }

    /// Closes the store search, telling the server (CZ_CLOSE_SEARCH_STORE_INFO).
    pub(crate) fn close_catalog(&mut self) {
        if self.catalog.take().is_some() {
            let _ = self.session.close_store_search();
            self.store_mark = None;
        }
    }

    /// Who the player sides with on this map, for `versus`: the map's flags, our party's online members, our guild and
    /// its allies.
    pub(crate) fn side(&self) -> versus::Side {
        let party = self.party.iter().flat_map(|party| &party.members).filter(|member| member.info.online).map(|member| member.info.account).collect();
        let flags = self.map_property.map_or(0, |(_, flags)| flags);
        let allies = self.guild.iter().flat_map(|guild| &guild.relations).filter(|relation| !relation.antagonist).map(|relation| relation.id).collect();
        versus::Side { flags, party, guild: self.guild.as_ref().map_or(0, |guild| guild.id), allies, camp: self.battle.camp(self.account_id) }
    }

    /// Another player as `versus` sees them.
    pub(crate) fn opponent(&self, id: u32) -> Option<versus::Other> {
        let actor = self.units.get(&id).filter(|actor| actor.kind == PLAYER)?;
        Some(versus::Other { account: id, guild: actor.guild, dead: actor.dead || actor.remove_at.is_some(), camp: self.battle.camps.get(&id).copied() })
    }

    pub(crate) fn players_first(&self, shift: bool) -> bool {
        let support =
            self.targeting.and_then(|(id, _)| self.skills.iter().find(|skill| skill.id == id)).is_some_and(|skill| skill.kind & net::Skill::FRIEND != 0);
        shift != support
    }

    /// A monster coming into view brings its HP bar if it's hurt, and loses it if not.
    pub(crate) fn monster_hp(&mut self, unit: &net::Unit) {
        if unit.kind != MONSTER {
            return;
        }
        match unit.hp {
            Some([hp, max]) => {
                self.unit_hp.insert(unit.id, (hp, max));
            }
            None => {
                self.unit_hp.remove(&unit.id);
            }
        }
    }

    /// Attacks `target` and keeps at it, walking into reach first.
    pub(crate) fn attack(&mut self, target: u32) {
        self.attack = Some(self.new_attack(target, true));
        self.attack_step(Instant::now());
    }

    /// Starts an attack on `id` as a click does (`continuous`: kept up), unless the game refuses one (overweight, …),
    /// which says why in the chat.
    pub(crate) fn start_attack(&mut self, id: u32, continuous: bool, messages: &[String], now: Instant) {
        let weight = |id: u16| self.status.get(&id).copied().unwrap_or(0);
        match attack_refused(weight(net::STATUS_WEIGHT), weight(net::STATUS_MAX_WEIGHT), self.riding) {
            Some(line) => self.chat_line(messages.get(line).cloned().unwrap_or_default(), CHAT_ERROR),
            None => {
                self.attack = Some(self.new_attack(id, continuous));
                self.attack_step(now);
            }
        }
    }

    /// Extras' wheel target: moves the attack to the next monster within 15 cells, nearest first, or the other way to
    /// the one before (`cycled`), and attacks it as a click would; nothing while sitting, hidden or in a trade or shop.
    pub(crate) fn cycle_target(&mut self, rows: i32, messages: &[String]) {
        if self.player.sitting || self.player.option & 0x2 != 0 || self.world_locked() {
            return;
        }
        let me = self.player.cell;
        let dist = |cell: [i32; 2]| (cell[0] - me[0]).abs().max((cell[1] - me[1]).abs());
        let near = self
            .units
            .iter()
            .filter(|(_, unit)| unit.kind == MONSTER && unit.vanish.is_none() && unit.remove_at.is_none() && !unit.hidden && !unit.dead)
            .map(|(&id, unit)| (dist(unit.cell), id))
            .filter(|&(dist, _)| dist <= 15)
            .collect();
        if let Some(target) = cycled(near, self.attack.as_ref().map(|attack| attack.target), rows) {
            self.start_attack(target, true, messages, Instant::now());
        }
    }

    /// An attack on `target` as clicked: fast or slow, and whether it's a skill unit on the ground.
    pub(crate) fn new_attack(&self, target: u32, continuous: bool) -> Attack {
        let ground = !self.units.contains_key(&target) && self.skill_units.contains_key(&target);
        Attack { fast: self.fast_target(target), ground, ..Attack::new(target, continuous) }
    }

    /// What the player is doing, for a pending attack (`attack_works`).
    pub(crate) fn player_motion(&self, now: Instant) -> PlayerMotion {
        let player = &self.player;
        if player.sitting || player.dead {
            return PlayerMotion::Other;
        }
        if self.casts.contains_key(&None) {
            return PlayerMotion::Cast;
        }
        let (action, timing) = player.animation(now);
        let (swing, flinch, _) = actor::combat_actions(player.kind);
        match action {
            actor::WALK => PlayerMotion::Walk,
            _ if !matches!(timing, actor::Timing::Once(..) | actor::Timing::Span(_)) => PlayerMotion::Stand,
            _ if action == flinch => PlayerMotion::Flinch,
            _ if action == swing || action == actor::PICKUP => PlayerMotion::Other,
            _ => PlayerMotion::Skill,
        }
    }

    /// Whether an attack on `target` chases it as a fast one (`slow_target`); ground skill units are.
    pub(crate) fn fast_target(&self, target: u32) -> bool {
        self.units.get(&target).is_none_or(|unit| !slow_target(self.player.step_ms, unit.step_ms))
    }

    /// Where the attack's target is drawn and where a chase aims, as ground points: a unit's drawn position, aimed at
    /// the centre of the cell it walks to when fast; a ground skill unit's cell centre. None when it's gone.
    fn attack_points(&self, attack: Attack, now: Instant) -> Option<([f32; 2], [f32; 2])> {
        let cell = attack_goal(&self.units, &self.skill_units, attack.target)?;
        let Some(unit) = self.units.get(&attack.target) else {
            let centre = world::drawn_point(cell.map(|value| value as f32));
            return Some((centre, centre));
        };
        let drawn = world::drawn_point(unit.position(now));
        let aim = if attack.fast { world::drawn_point(unit.destination().map(|value| value as f32)) } else { drawn };
        Some((drawn, aim))
    }

    /// Moves the attack along, from where the player and the target are drawn: in reach (`world::in_attack_reach`,
    /// with heights) or arrived on the walk cell, the one attack packet goes out, no sooner than ATTACK_GAP after the
    /// last; out of reach, a walk to the chase cell (`world::chase_cell`) when it isn't the walk cell and the target's
    /// gap has passed (`chase_walk`). A target gone (or dying) ends it; after the packet the server keeps at it (or
    /// swings once).
    pub(crate) fn attack_step(&mut self, now: Instant) {
        let Some(mut attack) = self.attack else { return };
        let clock = control::now();
        let Some((drawn, aim)) = self.attack_points(attack, clock) else {
            self.attack = None;
            return;
        };
        if attack.sent || self.store_open() || !attack_works(self.player_motion(clock), self.player.job, attack.ground) {
            return;
        }
        let from = world::drawn_point(self.player.position(clock));
        let gat = &self.world.gat;
        let arrived = self.walk_cell == Some(world::floor_cell(from));
        // Ice Wall and traps: their own range, flat, and a walk whenever the chase cell changes (no timer).
        let (in_reach, range) = if attack.ground {
            ground_unit_reach(from, drawn, self.attack_range, attack.told)
        } else {
            let job = self.units.get(&attack.target).map_or(0, |unit| unit.job);
            let distance = reach_to(world::attack_distance(gat, from, drawn), job, self.location_radius(job));
            (world::in_attack_reach(distance, self.attack_range), self.attack_range)
        };
        if arrived || in_reach {
            match attack_send(&attack, self.last_attack, whole_ms(now)) {
                AttackSend::Send => {
                    let _ = self.session.act(attack.target, attack.action());
                    self.last_attack = Some(whole_ms(Instant::now()));
                    attack.sent = true;
                }
                AttackSend::Drop => {
                    self.attack_was = Some(attack);
                    self.attack = None;
                    return;
                }
                AttackSend::Wait => {}
            }
        } else {
            let cell = world::chase_cell(gat, from, aim, range);
            let gap = if attack.fast { CHASE_GAP_MS } else { ATTACK_GAP_MS };
            let asked = if attack.ground {
                (self.walk_cell != Some(cell)).then(|| *self.walk_cell.insert(cell))
            } else {
                chase_walk(cell, &mut self.walk_cell, &mut self.last_chase_walk, gap, whole_ms(now))
            };
            if let Some(cell) = asked
                && may_move(self.last_move, whole_ms(now))
            {
                self.last_move = Some(whole_ms(Instant::now()));
                let _ = self.session.walk(cell.map(|value| value as u16));
            }
        }
        self.attack_was = Some(attack);
        // A one swing that went out is over; so is one let go of.
        self.attack = Some(attack).filter(|attack| !(attack.sent && !attack.continuous && !attack.held));
    }

    /// The GAT cell the game picks under a point on screen (`world::ground_hit`), if any.
    pub(crate) fn ground_cell(&self, cursor: [f32; 2]) -> Option<[i32; 2]> {
        let view = self.camera.view(screen()[0] / screen()[1]);
        // Through the pointer's whole canvas pixel (its corner), as the game picks.
        view.pick_ground([cursor[0].floor() / screen()[0], cursor[1].floor() / screen()[1]], &self.world.gat)
    }

    /// A point on screen a sixth of its height from the player's cell `toward` a screen direction (Extras' WASD walking).
    pub(crate) fn screen_step(&self, toward: [f32; 2]) -> Option<[f32; 2]> {
        let screen = screen();
        let cell = actor::drawn_cell(self.player.position(control::now()));
        let at = self.camera.view(screen[0] / screen[1]).project(self.world.cell_position([cell[0] as f32, cell[1] as f32]))?;
        let reach = screen[1] * 0.16;
        Some([at[0] * screen[0] + toward[0] * reach, at[1] * screen[1] + toward[1] * reach])
    }

    /// Walks to a cell, or as close to it as can be walked (`world::walk_goal`), judged from the cell the player is
    /// drawn on. A goal ends the pending pickup or skill; while the player is busy (`Actor::busy`) it's stored and
    /// goes out when that ends, otherwise it's sent by `send_walk`. Whether a walk was sent.
    pub(crate) fn walk_toward(&mut self, cell: [i32; 2], now: Instant) -> bool {
        // A click on the ground: the navigation window goes small when its "Minimize" box says so.
        if let Some(window) = &mut self.navi_window {
            window.ground_clicked();
        }
        let clock = control::now();
        let from = actor::drawn_cell(self.player.position(clock));
        let taken = blocked_cells(&self.units, &self.skill_units, clock);
        let gat = &self.world.gat;
        let free = |cell: [i32; 2]| gat.walkable(cell) && !taken.contains(&cell);
        let reachable = |cell: [i32; 2]| world::find_path(gat, from, cell).is_some();
        let Some(goal) = world::walk_goal(cell, from, free, reachable) else { return false };
        let busy = self.player.busy(clock);
        self.stored_walk.click(goal, busy, &mut self.pending).is_some_and(|goal| self.send_walk(goal, now))
    }

    /// Sends CZ_REQUEST_MOVE to `goal` when more than MOVE_GAP_MS whole milliseconds passed since the last one; sooner
    /// it's dropped. With a Laphine or reform window open it counts as sent but nothing goes out (rathena refuses it
    /// then). Whether it counted.
    pub(crate) fn send_walk(&mut self, goal: [i32; 2], now: Instant) -> bool {
        if !may_move(self.last_move, whole_ms(now)) {
            return false;
        }
        self.last_move = Some(whole_ms(Instant::now()));
        if self.synthesis.is_some() || self.upgrade.is_some() || self.reform.is_some() {
            return true;
        }
        self.walk_goal = Some(goal);
        self.walks += 1;
        let _ = self.session.walk(goal.map(|value| value as u16));
        true
    }

    /// Turns toward a cell's centre from where the player is drawn, telling the server even when nothing turns. Only
    /// standing, sitting or flinching; see `turned`, counted from the body's exact facing.
    pub(crate) fn turn_to(&mut self, cell: [i32; 2]) {
        let now = control::now();
        if self.player.moving() || self.player.swinging(now) {
            return;
        }
        let target = direction_toward(self.player.position(now), cell);
        // The sprites count directions the other way round from rathena: body = (4 - ours) mod 8 and back.
        let body = (12 - self.player.direction % 8) % 8;
        let (body, head) = turned(sectors_from(self.player.rot, target), body, self.player.head_direction as u8, target);
        let _ = self.session.change_direction(body, head);
        self.player.set_direction((12 - body) % 8);
        self.player.set_head(u16::from(head));
    }

    /// What a left click on the world does: talk to an NPC, attack, swing once at a player, pick up an item, or
    /// (the ground, anything else) walk.
    pub(crate) fn world_click(&self, cursor: [f32; 2], shift: bool) -> WorldClick {
        match hovered(&self.hit_boxes, cursor, shift) {
            Some(Owner::Unit(id)) => match self.units.get(&id).map(|actor| actor.kind) {
                // A warp portal: walk onto it.
                Some(NPC) if self.units[&id].job == WARP_JOB => WorldClick::Warp,
                Some(NPC) => WorldClick::Talk(id),
                Some(MONSTER) => WorldClick::Attack(id),
                // Players: an attack where the map (or Shift, or /noshift) says so; one swing a click on a siege map.
                Some(PLAYER) => match versus::click(self.side().flags, self.players_first(shift), self.no_shift, self.account_id, id) {
                    versus::Click::Attack => WorldClick::Attack(id),
                    versus::Click::Swing => WorldClick::Swing(id),
                    versus::Click::Walk => WorldClick::Ground,
                },
                // Someone else's homunculus, mercenary or elemental where the map lets them be fought.
                Some(kind @ (HOMUNCULUS | MERCENARY | ELEMENTAL)) => {
                    let ours = self.homunculus_id == Some(id) || self.mercenary.as_ref().is_some_and(|mercenary| mercenary.id == id);
                    match versus::companion_click(self.side().flags, kind, self.players_first(shift), self.no_shift, ours) {
                        versus::Click::Attack => WorldClick::Attack(id),
                        versus::Click::Swing => WorldClick::Swing(id),
                        versus::Click::Walk => WorldClick::Ground,
                    }
                }
                _ => WorldClick::Ground,
            },
            Some(Owner::Item(id)) => WorldClick::PickUp(id),
            // Ice Wall or a trap: attacked like a monster.
            Some(Owner::SkillUnit(id)) => WorldClick::Attack(id),
            _ => WorldClick::Ground,
        }
    }

    /// A shop's windows open at the sizes the last one was left at (an NPC's shop or a market; the others keep
    /// theirs), an NPC's shop where its windows were left, with "Toggle Item Amount." as it was left.
    pub(crate) fn open_shop(&mut self, mut shop: shop::Shop) {
        // A plain shop that the Buy / Sell / Cancel box led to (a script can open one without the box).
        // ponytail: a Buy or Sell the server never answered leaves the mark for the next shop.
        let chosen = std::mem::take(&mut self.deal_chosen);
        shop.dealt = chosen && shop.plain();
        shop.apply_sizes(self.shop_sizes);
        shop.apply_places(&self.shop_places);
        shop.whole = self.shop_whole;
        self.shop = Some(shop);
    }

    /// After the hotkeys or any skill list changes: hotbar skills without a level choice show and use the level learnt.
    pub(crate) fn hotkeys_follow_learnt(&mut self) {
        let learnt = |id: u32| {
            let mut all = self.skills.iter().chain(&self.homunculus_skills).chain(&self.mercenary_skills);
            all.find(|skill| u32::from(skill.id) == id).map(|skill| skill.level)
        };
        let pickable = |id: u32| u16::try_from(id).ok().and_then(|id| self.skill_info.get(&id)).is_some_and(|info| info.separate_level);
        self.hotkeys.follow_learnt(learnt, pickable);
    }

    pub(crate) fn store_open(&self) -> bool {
        self.my_shop.is_some() || self.my_buying_store.is_some()
    }

    /// What a press would aim the skill being aimed at: the cell under the pointer for ground skills (units there
    /// don't count), the unit under it (or the player) for the others.
    pub(crate) fn aim_target(&self, cursor: [f32; 2], players_first: bool) -> Option<SkillTarget> {
        let (id, _) = self.targeting?;
        let ground = self.skills.iter().chain(&self.item_skill).find(|skill| skill.id == id).is_some_and(|skill| skill.kind & net::Skill::GROUND != 0);
        let unit = match hovered_unit(&self.hit_boxes, cursor, players_first) {
            Some(Owner::Unit(unit)) => Some(unit),
            Some(Owner::Player) => Some(self.account_id),
            _ => None,
        };
        aim_use(ground, unit, if ground { self.ground_cell(cursor) } else { None })
    }

    /// A party member's small window under the pointer, for aiming a skill.
    pub(crate) fn party_member_at(&self, cursor: [f32; 2]) -> Option<u32> {
        self.member_windows.hit(cursor, &party::Grid::new(screen()))
    }

    /// The small party windows, saved for the character when they change while in a party.
    // ponytail: kept on each change, so the file is the same as one written when the game ends.
    pub(crate) fn save_small_windows(&mut self) {
        if self.party.is_none() {
            return;
        }
        let saved = self.member_windows.saved();
        if saved != self.small_saved {
            write_small_windows(&self.me.name, &saved);
            self.small_saved = saved;
        }
    }

    /// A unit fading out whose ID comes back: its fading copy moves aside (`leave_behind`).
    pub(crate) fn leave_behind(&mut self, id: u32) {
        leave_behind(&mut self.units, id);
    }

    /// After a warp (to this map or another) the character stands on the cell's centre, facing the way it did on
    /// entering the map server, and the camera looks there at once.
    pub(crate) fn put_after_warp(&mut self, position: [u16; 2]) {
        let feet = self.world.cell_position(position.map(f32::from));
        after_warp(&mut self.player, &mut self.camera, feet, position, self.entered_facing);
    }

    /// Talks to an NPC, turned toward the cell where it's drawn; only standing or sitting (`may_talk`), else nothing at
    /// all. rathena answers when it's too far. While a say window is open another talk is refused with a chat line.
    pub(crate) fn talk_to(&mut self, id: u32, messages: &[String]) {
        let now = control::now();
        if !may_talk(self.player_motion(now), self.player.sitting) {
            return;
        }
        if let Some(cell) = self.units.get(&id).map(|actor| actor.position(now).map(|value| (value + 0.5).floor() as i32)) {
            self.turn_to(cell);
        }
        if self.dialog.as_ref().is_some_and(Dialog::say_window) {
            if let Some(line) = messages.get(TALK_REFUSED) {
                self.chat_line(line.clone(), CHAT_ERROR);
            }
            return;
        }
        let _ = self.session.talk(id);
    }

    /// The world takes no presses and the held button makes no tries (no walking, attacking, talking or picking up):
    /// with the trade or storage window open, or a deal open while we aren't casting.
    pub(crate) fn world_locked(&self) -> bool {
        world_lock(self.trade.is_some() || self.storage.frame.open, self.deal_open(), self.casts.contains_key(&None))
    }

    /// A deal is open: an NPC shop's question or lists (markets and barters too), a vendor's shop or its deal to
    /// confirm, a buying store we sell into, our own shop or buying store.
    fn deal_open(&self) -> bool {
        self.deal_choice.is_some() || self.shop.is_some() || self.deal_confirm.is_some() || self.store_open()
    }

    pub(crate) fn talk_blocks(&self) -> bool {
        talk_holds(self.dialog.as_ref().is_some_and(|dialog| dialog.talking), self.casts.contains_key(&None))
    }

    /// The pointer is on an NPC window: the say window, the menu or an input box.
    pub(crate) fn on_npc_window(&self, cursor: [f32; 2]) -> bool {
        let Some(dialog) = &self.dialog else { return false };
        (dialog.say_window() && self.say.contains(cursor))
            || dialog.menu.as_ref().is_some_and(|menu| menu.frame(&self.npc_menu).local(cursor, menu.size()[1]).is_some())
            || dialog.input.as_ref().is_some_and(|input| input.contains(cursor))
    }

    /// CZ_PROGRESS when the player's progress bar ends now: its time ran out, or the server took it away.
    pub(crate) fn end_progress(&mut self, cancelled: bool) {
        if self.progress.ends(Instant::now(), cancelled) {
            let _ = self.session.progress_done();
        }
    }

    /// A click on an item: the pickup is pending; nothing turns and nothing goes out yet (`pending_step` works on it
    /// once the player stands, after a walk under way).
    pub(crate) fn pick_up(&mut self, id: u32) {
        if self.store_open() || self.player.sitting || self.player.hidden || !self.ground.contains_key(&id) {
            return;
        }
        self.pending = Some((Pending::PickUp(id, 0), None));
    }

    /// A pickup or skill waiting on a walk, each frame. A pickup goes out as soon as the player's cell is next to the
    /// item, still walking; a walk the move limit held back is asked for again.
    pub(crate) fn pending_step(&mut self, now: Instant) {
        match self.pending {
            Some((Pending::PickUp(id, retries), _)) => {
                let Some(at) = self.ground.get(&id).map(|item| item.at) else {
                    self.pending = None;
                    return;
                };
                let spot = pickup_spot(self.player.cell, at, |cell| self.world.gat.walkable(cell));
                let motion = self.player_motion(control::now());
                let since_walk = self.last_move.map(|last| whole_ms(now).saturating_sub(last));
                let asked = self.pickups_asked.contains(&id);
                match pickup_step(motion, self.player.cell, at, asked, self.walk_cell, spot, since_walk, retries) {
                    PickStep::Wait => {}
                    // Turned toward it first; one request per item, until an answer or the next map.
                    PickStep::PickUp => {
                        self.pending = None;
                        self.pickups_asked.insert(id);
                        self.turn_to(at);
                        let _ = self.session.pick_up(id);
                    }
                    PickStep::Drop => self.pending = None,
                    PickStep::Retry => {
                        self.walk_cell = None;
                        if let Some((Pending::PickUp(_, count), _)) = &mut self.pending {
                            *count += 1;
                        }
                    }
                    // The walk cell is set only when the walk goes out: one the move limit holds back is asked again.
                    PickStep::Walk => {
                        if may_move(self.last_move, whole_ms(now)) {
                            self.walk_cell = Some(spot);
                            self.last_move = Some(whole_ms(Instant::now()));
                            let _ = self.session.walk(spot.map(|value| value as u16));
                        }
                    }
                }
            }
            // A skill: sent the moment it's in reach (walking or not) or on arriving on the walk cell; out of reach, a
            // walk to the chase cell toward where the target is drawn (a cell's centre on the ground) whenever it
            // isn't the walk cell, with no path needed. Only while the player stands, walks or flinches; a target
            // whose unit is gone ends it (a dying one is still there).
            Some((Pending::Skill { id, level, target }, _)) => {
                let clock = control::now();
                if !matches!(self.player_motion(clock), PlayerMotion::Stand | PlayerMotion::Walk | PlayerMotion::Flinch) {
                    return;
                }
                let from = world::drawn_point(self.player.position(clock));
                let range = self.skill_range(id, level);
                let gat = &self.world.gat;
                // Where it aims, the reach distance, and a big monster's job and radius (the sent cell shifts).
                let toward = match target {
                    SkillTarget::Unit(unit) if unit == self.account_id => Some((from, 0.0, None)),
                    SkillTarget::Unit(unit) => self.units.get(&unit).map(|actor| {
                        let drawn = world::drawn_point(actor.position(clock));
                        let radius = self.location_radius(actor.job);
                        (drawn, reach_to(world::attack_distance(gat, from, drawn), actor.job, radius), Some((actor.job, radius)))
                    }),
                    SkillTarget::Cell(cell) => {
                        let centre = world::drawn_point(cell.map(|value| value as f32));
                        Some((centre, (centre[0] - from[0]).hypot(centre[1] - from[1]), None))
                    }
                };
                let Some((aim, distance, big)) = toward else {
                    self.pending = None;
                    return;
                };
                if skill_in_reach(distance, range) || self.walk_cell == Some(world::floor_cell(from)) {
                    self.pending = None;
                    self.pending_walk = None;
                    self.send_skill(id, level, target);
                    return;
                }
                let cell = world::chase_cell(gat, from, aim, range as i32);
                if self.walk_cell != Some(cell) {
                    self.walk_cell = Some(cell);
                    if may_move(self.last_move, whole_ms(now)) {
                        let sent = big.map_or(cell, |(job, radius)| big_walk_cell(cell, job, radius, from, aim));
                        self.last_move = Some(whole_ms(Instant::now()));
                        let _ = self.session.walk(sent.map(|value| value as u16));
                    }
                }
            }
            _ => {}
        }
    }

    /// What a press or click at `cursor` reaches: the window drawn on top there. They're listed top first as
    /// `redraw_game` draws them before the windows are put in `front`'s order, each by the area its click takes;
    /// `Front::pick` then picks as the drawing does. Questions in the message box are `message` in size.
    pub(crate) fn top_at(&self, cursor: [f32; 2], message: [f32; 2]) -> Option<Top> {
        use escape::WindowId::*;
        let esc = |id: escape::WindowId, here: bool| here.then_some(Top::Esc(id));
        let asked = |shown: bool| shown && contains(dialog_position_of(screen()), message, cursor);
        let invited = |shown: bool| shown && contains(party::invitation_at(screen()), message, cursor);
        let notice = matches!(self.question_box, Some(BoxQuestion::Notice(_) | BoxQuestion::Said(_)));
        let mail = self.mail.hit(cursor).map(|hit| match hit {
            mail::Hit::Compose(_) => MailWrite,
            mail::Hit::Letter(_) => MailRead,
            _ => Mailbox,
        });
        let docked = self.party_dialog.as_ref().filter(|dialog| dialog.hit(cursor).is_some()).map(|dialog| match dialog.kind {
            party::DialogKind::Setup => PartySetup,
            party::DialogKind::Create => PartyCreate,
            party::DialogKind::Invite => PartyInviteName,
        });
        let hits = [
            // Drawn after every layer.
            (self.slot.is_some() && contains(taming::place(screen()), taming::SIZE, cursor)).then_some(Top::Slot),
            esc(WorldMap, self.world_map.is_some()),
            esc(Menu, self.menu.as_ref().is_some_and(|menu| menu.hit(cursor).is_some())),
            self.on_npc_window(cursor).then_some(Top::NpcDialog),
            esc(Minimap, self.minimap_window.covers(cursor)),
            (self.special_popup.is_some() && special_popup::covers(cursor)).then_some(Top::SpecialPopup),
            // The windows' layer.
            esc(if notice { Notice } else { PartyAsked }, asked(self.question_box.is_some())),
            esc(ShortcutSettings, self.shortcuts_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(GameSettings, self.settings_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(DressRoom, self.dressroom.as_ref().is_some_and(|room| room.hit(cursor).is_some())),
            esc(Reputation, self.reputation_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(Navigation, self.navi_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            self.booking.as_ref().is_some_and(|window| window.hit(cursor).is_some()).then_some(Top::PartyBooking),
            esc(Ranking, self.ranking.as_ref().is_some_and(|board| board.hit(cursor).is_some())),
            esc(AwayMessage, self.away_prompt.as_ref().is_some_and(|prompt| prompt.hit(cursor, [0.0; 2]).is_some())),
            esc(FriendSetup, self.friend_setup.as_ref().is_some_and(|setup| setup.hit(cursor).is_some())),
            esc(Whisper, self.talks.hit(cursor).is_some()),
            self.escape.as_ref().is_some_and(|menu| menu.hit(cursor, self.can_resurrect()).is_some()).then_some(Top::GameMenu),
            esc(SaveAsked, asked(self.save_asked)),
            esc(MemorialAsked, asked(self.memorial_asked)),
            esc(PackageAsked, asked(self.package_pick.as_ref().is_some_and(|pick| pick.asked))),
            esc(SkillApplyAsked, asked(self.apply_asked)),
            esc(CardPicture, self.card_view.as_ref().is_some_and(|view| view.hit(cursor).is_some())),
            esc(CardInfo, self.card_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(ItemInfo, self.item_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(Amount, self.amount.as_ref().is_some_and(|amount| amount.hit(cursor, message, [0.0; 2]).is_some())),
            esc(PartyInvite, invited(self.party_invite.is_some())),
            self.reason_box.as_ref().is_some_and(|reason| reason.hit(cursor, screen()).is_some()).then_some(Top::GuildReason),
            esc(GuildCompanion, self.guild_companion.hit(cursor).is_some()),
            esc(AdoptAsked, asked(self.adopt_asked.is_some())),
            esc(QueueAsked, asked(self.queue_asked.is_some())),
            esc(BattleQueue, self.queue_window.covers(cursor)),
            self.storage_log.as_ref().is_some_and(|log| log.covers(cursor)).then_some(Top::GuildStorageLog),
            self.cart_choice.as_ref().is_some_and(|choice| choice.hit(cursor).is_some()).then_some(Top::CartChoice),
            esc(Memorial, self.memorial.frame.open && self.memorial.hit(cursor).is_some()),
            esc(PackagePick, self.package_pick.as_ref().is_some_and(|pick| pick.hit(cursor).is_some())),
            esc(FriendAsked, asked(self.friend_asked.is_some())),
            // One box, the first of these that's asked.
            esc(DismissAsked, asked(self.dismiss_asked)),
            esc(HomunculusAsked, asked(self.homunculus_asked.is_some())),
            esc(LeaderAsked, asked(self.leader_asked.is_some())),
            esc(BindAsked, asked(self.bind_asked.is_some())),
            esc(ExpansionAsked, asked(self.expansion_asked.is_some())),
            esc(PetAsked, asked(self.pet_asked.is_some())),
            esc(GuildInvite, invited(self.guild_invite.is_some())),
            esc(GuildAsked, asked(self.guild_asked.is_some())),
            esc(CashShopBuy, asked(self.cashshop_buy_asked && self.cashshop.is_some())),
            invited(self.trade_asked.is_some()).then_some(Top::TradeAsked),
            asked(self.booking_asked.is_some()).then_some(Top::BookingAsked),
            esc(Trade, self.trade.as_ref().is_some_and(|trade| trade.hit(cursor).is_some())),
            esc(LaphineUpgrade, self.upgrade.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(LaphineSynthesis, self.synthesis.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(Materials, self.materials.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(Stylist, self.stylist.as_ref().is_some_and(|window| window.covers(cursor))),
            esc(Attendance, self.attendance.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(Enchant, self.enchant.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(GradeEnchant, self.grade.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(ItemReform, self.reform.as_ref().is_some_and(|window| window.hit(cursor, &self.inventory.items).is_some())),
            self.refine.as_ref().is_some_and(|window| window.hit(cursor).is_some()).then_some(Top::Refine),
            esc(OtherEquipment, self.viewing.as_ref().is_some_and(|viewed| viewed.window.hit(cursor, &viewed.items).is_some())),
            esc(CashShop, self.cashshop.as_ref().is_some_and(|shop| shop.hit(cursor).is_some())),
            esc(Bank, self.bank.as_ref().is_some_and(|bank| bank.hit(cursor).is_some())),
            esc(RoomMake, self.room_make.as_ref().is_some_and(|make| make.hit(cursor).is_some())),
            esc(RoomPassword, self.room_password.as_ref().is_some_and(|password| password.hit(cursor).is_some())),
            mail.map(Top::Esc),
            esc(Macros, self.macro_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(EmotionList, self.emotion_list.as_ref().is_some_and(|list| list.hit(cursor).is_some())),
            esc(Roulette, self.roulette.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            esc(MonsterInfo, self.monster_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())),
            roulette::icon_hit(cursor).then_some(Top::RouletteIcon),
            self.cashshop_button_at(cursor).then_some(Top::CashShopButton),
            self.gold_pc.as_ref().is_some_and(|window| window.covers(cursor)).then_some(Top::GoldPc),
            esc(Achievements, self.achievement_window.covers(cursor)),
            esc(Quests, self.quest_window.covers(cursor)),
            esc(MyBuyingStore, self.my_buying_store.as_ref().is_some_and(|store| store.hit(cursor).is_some())),
            esc(BuyingStoreSetup, self.buying_setup.as_ref().is_some_and(|setup| setup.hit(cursor, &self.inventory.items).is_some())),
            esc(SellHistory, self.sell_history.as_ref().is_some_and(|history| history.hit(cursor).is_some())),
            esc(MyShop, self.my_shop.as_ref().is_some_and(|shop| shop.hit(cursor).is_some())),
            esc(VendSetup, self.vend_setup.as_ref().is_some_and(|setup| setup.covers(cursor))),
            esc(ChatRoom, self.room.as_ref().is_some_and(|room| room.hit(cursor).is_some())),
            esc(DealChoice, self.deal_choice.is_some() && contains(self.deal_frame.position, shop::DEAL_SIZE, cursor)),
            self.deal_confirm.as_ref().is_some_and(|confirm| confirm.hit(cursor).is_some()).then_some(Top::ConfirmDeal),
            esc(Shop, self.shop.as_ref().is_some_and(|shop| shop.covers(cursor))),
            self.forge.as_ref().is_some_and(|forge| forge.covers(cursor)).then_some(Top::MakingMaterial),
            self.merge.as_ref().is_some_and(|merge| merge.hit(cursor).is_some()).then_some(Top::ItemMerge),
            esc(PickList, self.pick.as_ref().is_some_and(|(list, _)| list.covers(cursor))),
            esc(SkillDescription, self.skill_description.as_ref().is_some_and(|window| window.contains(cursor))),
            self.chat.settings.as_ref().is_some_and(|settings| settings.hit(cursor).is_some()).then_some(Top::ChatSettings),
            // Layers of their own, under the windows.
            esc(Catalog, self.catalog.as_ref().is_some_and(|catalog| catalog.hit(cursor).is_some())),
            docked.map(Top::Esc),
            self.party_member_at(cursor).map(Top::PartyHp),
            self.window_at(cursor).map(Top::Panel),
            (self.minimap_shown() && minimap::covers(cursor)).then_some(Top::SmallMinimap),
            (self.chat.on_list(cursor) || self.chat.blocks(cursor)).then_some(Top::Chat),
            (self.quest_icon && quest_notice::on_icon(cursor)).then_some(Top::QuestIcon),
            self.level_ups.hit(cursor).is_some().then_some(Top::LevelUp),
        ];
        self.front.pick(hits.into_iter().flatten().filter(|&top| !self.close_tabs.hides(top)))
    }

    /// The item under `cursor` in a trade, a letter or one being written, the vending setup (a row or its mirror),
    /// the shop we run, or the catalog's results: what a right click there describes.
    pub(crate) fn listed_item_at(&self, cursor: [f32; 2]) -> Option<net::InventoryItem> {
        if let Some(trade) = &self.trade
            && let Some(trade::Hit::Item(side, row)) = trade.hit(cursor)
        {
            return trade.items[side].get(row).cloned();
        }
        match self.mail.hit(cursor) {
            Some(mail::Hit::Letter(mail::LetterHit::Item(slot))) => return self.mail.letter.as_ref()?.items.get(slot).cloned(),
            Some(mail::Hit::Compose(mail::ComposeHit::Item(slot))) => return self.mail.compose.as_ref()?.items.get(slot).cloned(),
            _ => {}
        }
        if let Some(setup) = &self.vend_setup {
            let index = match setup.hit(cursor) {
                Some(vend::Hit::Good(row) | vend::Hit::Price(row)) => setup.goods.get(row).map(|good| good.index),
                _ => setup.mirror_hit(cursor, &self.cart.items).flatten(),
            };
            if let Some(index) = index {
                return self.cart.get(index).cloned();
            }
        }
        if let Some(good) = self.my_shop.as_ref().and_then(|shop| shop.good_at(cursor)) {
            return Some(good.item.clone());
        }
        let catalog = self.catalog.as_ref()?;
        match catalog.hit(cursor) {
            Some(catalog::Hit::Row(index, catalog::Column::Item)) => catalog.rows.get(index).map(catalog::item),
            _ => None,
        }
    }

    /// The highest panel under `cursor` (`front`'s order, then `windows`').
    pub(crate) fn window_at(&self, cursor: [f32; 2]) -> Option<Panel> {
        let hit = |id: &Panel| match *id {
            Panel::Hotkeys => self.hotkeys.hit(cursor).is_some(),
            Panel::BasicInfo => self.basic_info.hit(cursor).is_some(),
            Panel::Inventory => self.inventory.hit(cursor).is_some(),
            Panel::Equipment => self.equipment.hit(cursor, &self.inventory.items).is_some(),
            Panel::Skills => self.skill_window.frame.local(cursor, self.skill_window.height()).is_some(),
            Panel::Storage => self.storage.frame.open && self.storage.frame.local(cursor, self.storage.height()).is_some(),
            Panel::StorageCategory(_) | Panel::StorageSearch => {
                let window = storage_list(*id).map(|which| self.storage.list_window(which));
                window.is_some_and(|window| window.frame.open && window.frame.local(cursor, window.height()).is_some())
            }
            Panel::Party => self.party_window.frame.open && self.party_window.hit(cursor, self.party.as_ref(), &self.friends).is_some(),
            Panel::Status => self.status_window.frame.open && self.status_window.frame.local(cursor, self.status_height).is_some(),
            Panel::Guild => self.guild.is_some() && self.guild_window.frame.local(cursor, self.guild_window.height()).is_some(),
            Panel::Clan => self.clan.is_some() && self.clan_window.frame.local(cursor, self.clan_window.height()).is_some(),
            Panel::Cart => self.cart.cart.is_some() && self.cart.hit(cursor).is_some(),
            Panel::Pet => self.pet.is_some() && self.pet_window.hit(cursor).is_some(),
            Panel::Mercenary => self.mercenary.is_some() && self.mercenary_window.hit(cursor).is_some(),
            Panel::MercenarySkills => self.mercenary.is_some() && self.mercenary_skill_list.hit(cursor, &self.mercenary_skills, 0).is_some(),
            Panel::Homunculus => self.homunculus.is_some() && self.homunculus_window.hit(cursor).is_some(),
            Panel::HomunculusSkills => self
                .homunculus
                .as_ref()
                .is_some_and(|homunculus| self.homunculus_skill_list.hit(cursor, &self.homunculus_skills, homunculus.skill_points).is_some()),
            Panel::Cutin => self.cutin.as_ref().is_some_and(|cutin| cutin.contains(cursor)),
        };
        self.windows.iter().rev().copied().filter(hit).fold(None, |best: Option<Panel>, id| match best {
            Some(top) if self.front.rank(Top::Panel(top)) >= self.front.rank(Top::Panel(id)) => Some(top),
            _ => Some(id),
        })
    }

    /// How see-through a window is drawn: half while it's held.
    pub(crate) fn panel_faded(&self, panel: Panel) -> f32 {
        match panel {
            Panel::Hotkeys => self.hotkeys.frame.faded(),
            Panel::BasicInfo => self.basic_info.frame.faded(),
            _ => self.titled_frame(panel).map_or(0.0, window::Frame::faded),
        }
    }

    /// Every window's frame, by name, for saving where each was left. `minimap` is the game's MINIMAPWNDINFO.
    pub(crate) fn panel_frames(&mut self) -> [(&'static str, &mut window::Frame); 29] {
        let [used, cash, armors, weapons, costumes, ammo, card, etc] = &mut self.storage.categories;
        [
            ("hotkeys", &mut self.hotkeys.frame),
            ("quick_slot", &mut self.hotkeys.quick_window),
            ("basic_info", &mut self.basic_info.frame),
            ("inventory", &mut self.inventory.frame),
            ("equipment", &mut self.equipment.frame),
            ("skills", &mut self.skill_window.frame),
            ("storage", &mut self.storage.frame),
            ("storage_use", &mut used.frame),
            ("storage_cash", &mut cash.frame),
            ("storage_armors", &mut armors.frame),
            ("storage_weapons", &mut weapons.frame),
            ("storage_costumes", &mut costumes.frame),
            ("storage_ammo", &mut ammo.frame),
            ("storage_card", &mut card.frame),
            ("storage_etc", &mut etc.frame),
            ("storage_search", &mut self.storage.search_window.frame),
            ("party", &mut self.party_window.frame),
            ("status", &mut self.status_window.frame),
            ("guild", &mut self.guild_window.frame),
            ("clan", &mut self.clan_window.frame),
            ("cart", &mut self.cart.frame),
            ("pet", &mut self.pet_window.frame),
            ("mercenary", &mut self.mercenary_window.frame),
            ("mercenary_skills", &mut self.mercenary_skill_list.frame),
            ("homunculus", &mut self.homunculus_window.frame),
            ("homunculus_skills", &mut self.homunculus_skill_list.frame),
            ("minimap", &mut self.minimap_window.frame),
            ("npc_say", &mut self.say.frame),
            ("npc_menu", &mut self.npc_menu),
        ]
    }

    /// The screen turned from `old` to `new` (the Extras' UI scale): the windows and a moved chat
    /// window keep their gaps to the edges they were nearer, and Game Settings stays under the pointer, which went
    /// from `pointer[0]` to `pointer[1]`: the switch or the arrow just clicked can be clicked again.
    pub(crate) fn refit_windows(&mut self, old: [f32; 2], new: [f32; 2], pointer: [[f32; 2]; 2]) {
        for framed in self.frames() {
            framed.frame.refit(old, new);
        }
        // The frames their modules move themselves (`FRAMES_ELSEWHERE`) that have a saved place.
        for frame in [&mut self.mercenary_skill_list.frame, &mut self.homunculus_skill_list.frame, &mut self.npc_menu] {
            frame.refit(old, new);
        }
        self.chat.refit(old, new);
        if let Some(window) = &mut self.settings_window {
            window.keep_under(pointer, new);
        }
    }

    /// Writes where the windows are and which are collapsed, when that changed and none is being dragged. A client
    /// driven over the control socket (scenarios) neither saves nor restores them, so each run starts the same.
    pub(crate) fn save_places(&mut self) {
        if let Some(window) = &self.item_window {
            self.item_place = window.position;
        }
        if let Some(window) = &self.card_window {
            self.card_place = window.position;
        }
        if let Some(list) = &self.emotion_list {
            self.window_places[0] = list.frame.position;
        }
        if let Some(window) = &self.macro_window {
            self.window_places[1] = window.frame.position;
        }
        match &self.pick {
            Some((list, Picking::Identify)) => self.pick_places[0] = list.frame.position,
            Some((list, Picking::Card(_))) => self.pick_places[1] = list.frame.position,
            _ => {}
        }
        if let Some(shop) = &self.shop {
            shop.keep_places(&mut self.shop_places);
        }
        if let Some(room) = &self.room {
            self.room_place = room.frame.position;
        }
        if control::driven() {
            return;
        }
        let frames = self.panel_frames();
        if frames.iter().any(|(_, frame)| frame.dragging()) {
            return;
        }
        let mut places = window_places(frames.iter().map(|(name, frame)| (*name, frame.position, frame.minimized)));
        // Sizes ride along as lines of their own ("inventory_size columns rows 0", "shop_size width rows 0").
        places += &format!("{PARTY_MODE} 0 {} 0\n", self.party_window.mode);
        let [mode_0, mode_1] = self.party_window.grip_rows();
        places += &format!("{PARTY_SIZE} {mode_0} {mode_1} 0\n");
        places += &minimap_window::checks_line(self.minimap_window.checks);
        if let Some(sizes) = self.shop.as_ref().and_then(shop::Shop::sizes) {
            self.shop_sizes = sizes;
        }
        places += &size_lines(self.inventory.size(), self.cart.size(), self.storage.rows(), self.shop_sizes);
        places += &format!("{STORAGE_CATEGORIES} 0 {} 0\n", self.storage.mask);
        places += &format!("{ROOM_SIZE} {} {} 0\n", self.room_size[0], self.room_size[1]);
        places += &format!("{ROOM_PLACE} {} {} 0\n", self.room_place[0], self.room_place[1]);
        places += &format!("{VEND_SIZE} {} {} 0\n{SKILL_LIST_SIZE} 0 {} 0\n", self.vend_size.width, self.vend_size.rows, self.skill_window.list_rows());
        places += &format!("{ITEM_PLACE} {} {} 0\n{CARD_PLACE} {} {} 0\n", self.item_place[0], self.item_place[1], self.card_place[0], self.card_place[1]);
        places += &format!("{COMPANION_SKILLS_SIZE} {} {} 0\n", self.homunculus_skill_list.height(), self.mercenary_skill_list.height());
        let [identify, card] = self.pick_places;
        places += &format!("{IDENTIFY_LIST_PLACE} {} {} 0\n{CARD_LIST_PLACE} {} {} 0\n", identify[0], identify[1], card[0], card[1]);
        let quest = self.quest_window.frame.position;
        places += &format!("{QUEST_PLACE} {} {} 0\n", quest[0], quest[1]);
        let [x, y, width, height] = self.talks.place;
        places += &format!("{WHISPER_PLACE} {x} {y} 0\n{WHISPER_SIZE} {width} {height} 0\n");
        for (name, [x, y]) in [EMOTION_LIST_PLACE, MACRO_PLACE].into_iter().zip(self.window_places) {
            places += &format!("{name} {x} {y} 0\n");
        }
        for (name, [x, y]) in SHOP_PLACES.into_iter().zip(self.shop_places) {
            places += &format!("{name} {x} {y} 0\n");
        }
        if places != self.saved_places {
            if let Some(path) = settings_path("windows") {
                let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, &places));
            }
            self.saved_places = places;
        }
    }

    /// A card from a description's strip, in its own window where that was last (the description stays).
    pub(crate) fn show_card(&mut self, card: u32, enchant: bool) {
        if let Some(window) = &self.card_window {
            self.card_place = window.position;
        }
        let mut window = iteminfo::ItemWindow::new(iteminfo::Shown::card(card, enchant));
        window.position = self.card_place;
        self.card_window = Some(window);
    }

    /// A card's picture button: its picture, or shut again when it's that card's already (another card's replaces it).
    pub(crate) fn toggle_card_view(&mut self, card: u32, pictures: &iteminfo::CardPictures, items: &HashMap<u32, ItemInfo>) {
        if self.card_view.as_ref().is_some_and(|view| view.card == card) {
            self.card_view = None;
            return;
        }
        if let Some(name) = pictures.name(card) {
            let title = items.get(&card).map_or_else(String::new, |info| info.name.clone());
            self.card_view = Some(iteminfo::CardView::new(iteminfo::cardbmp_path(name), card, title, screen()));
            escape::touch(&mut self.esc_order, escape::WindowId::CardPicture);
        }
    }

    /// The same item again closes its description; another one takes its place (`show_item`).
    pub(crate) fn toggle_item(&mut self, shown: iteminfo::Shown) {
        if self.item_window.as_ref().is_some_and(|window| window.shown.same_item(&shown)) {
            self.item_window = None;
            self.card_view = None;
        } else {
            self.show_item(shown);
        }
    }

    /// Opens an item's description where the window was last, in place of the one shown.
    pub(crate) fn show_item(&mut self, shown: iteminfo::Shown) {
        if let Some(window) = &self.item_window {
            self.item_place = window.position;
        }
        let mut window = iteminfo::ItemWindow::new(shown);
        window.position = self.item_place;
        self.item_window = Some(window);
    }

    /// Puts the windows where they were left last time.
    pub(crate) fn restore_places(&mut self) {
        if control::driven() {
            return;
        }
        let Some(text) = settings_path("windows").and_then(|path| std::fs::read_to_string(path).ok()) else { return };
        let saved = parse_window_places(&text);
        for (name, frame) in self.panel_frames() {
            if let Some(&(position, minimized)) = saved.get(name) {
                frame.position = window::dragged_to(position, [0.0, 0.0]);
                frame.minimized = minimized;
            }
        }
        if let Some(&([columns, rows], _)) = saved.get(INVENTORY_SIZE) {
            self.inventory.set_size([columns as usize, rows as usize]);
        }
        if let Some(&([columns, rows], _)) = saved.get(CART_SIZE) {
            self.cart.set_size([columns as usize, rows as usize]);
        }
        if let Some(&checks) = saved.get(minimap_window::CHECKS_LINE) {
            self.minimap_window.checks = minimap_window::checks_from(checks);
        }
        if let Some(&([mode_0, mode_1], _)) = saved.get(PARTY_SIZE) {
            self.party_window.set_grip_rows([mode_0 as usize, mode_1 as usize]);
        }
        if let Some(&([_, mode], _)) = saved.get(PARTY_MODE) {
            self.party_window.set_mode(mode as usize);
        }
        if let Some(&([_, rows], _)) = saved.get(STORAGE_SIZE) {
            self.storage.set_rows(rows as usize);
        }
        if let Some(&([_, mask], _)) = saved.get(STORAGE_CATEGORIES) {
            self.storage.mask = mask as u8;
        }
        if let Some(&([_, rows], _)) = saved.get(SKILL_LIST_SIZE) {
            self.skill_window.set_list_rows(rows as usize);
        }
        if let Some(&(size, _)) = saved.get(ROOM_SIZE) {
            self.room_size = chatroom::room_size(size);
        }
        if let Some(&([x, y], _)) = saved.get(ROOM_PLACE)
            && (0.0..screen()[0]).contains(&x)
            && (0.0..screen()[1]).contains(&y)
        {
            self.room_place = [x, y];
        }
        if let Some(&([width, rows], _)) = saved.get(VEND_SIZE) {
            self.vend_size = vend::GridSize::clamped(width, rows as usize);
        }
        if let Some(&([homunculus, mercenary], _)) = saved.get(COMPANION_SKILLS_SIZE) {
            self.homunculus_skill_list.set_height(homunculus);
            self.mercenary_skill_list.set_height(mercenary);
        }
        if let Some(&(place, _)) = saved.get(ITEM_PLACE) {
            self.item_place = iteminfo::restored_place(place, screen());
        }
        for (slot, (name, size)) in [(EMOTION_LIST_PLACE, emotion_list::SIZE), (MACRO_PLACE, macros::SIZE)].into_iter().enumerate() {
            if let Some(&(place, _)) = saved.get(name) {
                self.window_places[slot] = emotion_list::restored_place(place, size, screen());
            }
        }
        if let Some(&(place, _)) = saved.get(QUEST_PLACE) {
            self.quest_window.frame.position = quest::restored_place(place, screen());
        }
        if let (Some(&([x, y], _)), Some(&(size, _))) = (saved.get(WHISPER_PLACE), saved.get(WHISPER_SIZE)) {
            let [width, height] = whisper::talk_size(size);
            self.talks.place = [x, y, width, height];
        }
        if let Some(&(place, _)) = saved.get(CARD_PLACE) {
            self.card_place = iteminfo::restored_card_place(place, screen());
        }
        for (slot, name) in [IDENTIFY_LIST_PLACE, CARD_LIST_PLACE].into_iter().enumerate() {
            if let Some(&(place, _)) = saved.get(name) {
                self.pick_places[slot] = pick_list::restored_place(place, screen());
            }
        }
        for (which, name) in SHOP_PLACES.into_iter().enumerate() {
            if let Some(&(place, _)) = saved.get(name) {
                self.shop_places[which] = shop::restored_place(place, which, screen());
            }
        }
        if let (Some(&([width, goods], _)), Some(&([_, deal], _))) = (saved.get(SHOP_SIZE), saved.get(SHOP_DEAL_SIZE)) {
            self.shop_sizes = (shop::snap_width(width), [goods as usize, deal as usize]);
        }
        self.saved_places = text;
    }

    /// The frame of a window with a title bar.
    pub(crate) fn titled_frame(&self, panel: Panel) -> Option<&window::Frame> {
        Some(match panel {
            Panel::Hotkeys | Panel::BasicInfo => return None,
            Panel::Inventory => &self.inventory.frame,
            Panel::Equipment => &self.equipment.frame,
            Panel::Skills => &self.skill_window.frame,
            Panel::Storage => &self.storage.frame,
            Panel::StorageCategory(tab) => &self.storage.categories[tab].frame,
            Panel::StorageSearch => &self.storage.search_window.frame,
            Panel::Party => &self.party_window.frame,
            Panel::Status => &self.status_window.frame,
            Panel::Guild => &self.guild_window.frame,
            Panel::Clan => &self.clan_window.frame,
            Panel::Cart => &self.cart.frame,
            Panel::Pet => &self.pet_window.frame,
            Panel::Mercenary => &self.mercenary_window.frame,
            Panel::MercenarySkills => &self.mercenary_skill_list.frame,
            Panel::Homunculus => &self.homunculus_window.frame,
            Panel::HomunculusSkills => &self.homunculus_skill_list.frame,
            Panel::Cutin => return self.cutin.as_ref().map(|cutin| &cutin.frame),
        })
    }

    /// Whether the pointer is on a window's control: a title bar's close or minimize button, the equipment window's
    /// buttons, a pick list's OK or Cancel, a corner grip.
    // ponytail: tabs, scroll arrows and the minimap aren't told apart yet.
    /// Opens the navigation window, or closes it.
    /// Sends a request to the party booking board off the frame; its answer comes back to `poll_booking`.
    pub(crate) fn booking_request(&mut self, request: booking::Request) {
        if let Some(window) = &mut self.booking {
            window.status = "...".to_owned();
        }
        let (address, auth) = self.booking_web.clone();
        let answers = self.booking_answers.0.clone();
        std::thread::spawn(move || {
            let reply = booking::send(&address, &auth, &request);
            let _ = answers.send((request, reply));
        });
    }

    /// Opens the party booking board (listing what's posted), or closes it.
    pub(crate) fn toggle_booking(&mut self) {
        if self.booking.take().is_none() {
            let level = self.status.get(&net::STATUS_BASE_LEVEL).copied().unwrap_or(1).clamp(1, i64::from(u16::MAX)) as u16;
            self.booking = Some(booking_window::BookingWindow::new(self.account_id, level));
            self.booking_request(booking::Request::List);
        }
        self.sync_esc();
    }

    /// The board's answers: posts found fill the window; a post added or deleted lists the board again.
    pub(crate) fn poll_booking(&mut self) {
        while let Ok((request, reply)) = self.booking_answers.1.try_recv() {
            let Some(window) = &mut self.booking else { continue };
            // ponytail: the board's lines are plain English; the client's own aren't identified.
            match (request, reply) {
                (_, Err(error)) => window.status = format!("The board didn't answer: {error}"),
                (_, Ok(booking::Reply::Posts(posts))) => {
                    window.status = format!("{} posts", posts.len());
                    window.posts = posts;
                }
                (booking::Request::Add(_), Ok(_)) => {
                    window.status = "Posted.".to_owned();
                    self.booking_request(booking::Request::List);
                }
                (_, Ok(_)) => {
                    window.status = "Deleted.".to_owned();
                    self.booking_request(booking::Request::List);
                }
            }
        }
    }

    /// What a click on the board asks.
    pub(crate) fn booking_action(&mut self, action: booking_window::Action) {
        match action {
            booking_window::Action::Close => {
                self.booking = None;
                self.sync_esc();
            }
            booking_window::Action::Search { min_level, max_level, purpose, roles } => {
                self.booking_request(booking::Request::Search { min_level, max_level, purpose, roles });
            }
            booking_window::Action::Post(post) => {
                let post = booking::Post { account: self.account_id, character: self.me.id, name: self.me.name.clone(), ..post };
                self.booking_request(booking::Request::Add(post));
            }
            booking_window::Action::Delete => self.booking_request(booking::Request::Delete),
            booking_window::Action::Join(post) => {
                let _ = self.session.ask_to_join(post.character, post.account);
                if let Some(window) = &mut self.booking {
                    window.status = format!("Asked {} to join.", post.name);
                }
            }
        }
    }

    /// The reason box answered: OK sends the reason as typed (empty is fine), Cancel only closes.
    /// OK in the create (or disband) window: the name's checks, then CZ_REQ_MAKE_GUILD (the window stays open) or,
    /// for the guild's own name, CZ_REQ_DISORGANIZE_GUILD (the window closes).
    pub(crate) fn guild_name_ok(&mut self, messages: &[String]) {
        let Some(create) = &self.guild_companion.create else { return };
        let checked = if create.disband {
            guild_companion::check_disband(&create.name, self.guild.as_ref().map_or("", |guild| guild.name.as_str()))
        } else {
            guild_companion::check_create(&create.name, self.clan.is_some())
        };
        let disband = create.disband;
        match checked {
            guild_companion::Checked::Line(message, color) => self.chat_line(messages.get(message).cloned().unwrap_or_default(), color),
            guild_companion::Checked::Box(message) => {
                if disband {
                    self.guild_companion.create = None;
                }
                self.question_box = Some(BoxQuestion::Notice(message));
            }
            guild_companion::Checked::Send(name) if disband => {
                self.guild_companion.create = None;
                let _ = self.session.disband_guild(&name);
            }
            guild_companion::Checked::Send(name) => {
                let _ = self.session.make_guild(self.me.id, &name);
            }
        }
    }

    pub(crate) fn answer_reason(&mut self, ok: bool) {
        let Some(asked) = self.reason_box.take() else { return };
        let Some(guild) = &self.guild else { return };
        if !ok {
            return;
        }
        let _ = match asked.kind {
            guild::Reasoned::Leave => self.session.leave_guild(guild.id, self.account_id, self.me.id, &asked.text),
            guild::Reasoned::Expel(account, character) if guild.can_expel() => self.session.expel_from_guild(guild.id, account, character, &asked.text),
            guild::Reasoned::Expel(..) => Ok(()),
        };
    }

    /// What a docked party window's click or Enter came to.
    pub(crate) fn party_dialog_action(&mut self, action: party::DialogAction, messages: &[String]) {
        let message = |id: usize| messages.get(id).cloned().unwrap_or_default();
        match action {
            party::DialogAction::Close => self.party_dialog = None,
            party::DialogAction::Send(settings) => {
                self.party_dialog = None;
                let _ = self.session.party_options(settings.exp_even, settings.pickup, settings.share);
            }
            party::DialogAction::LeaderOnly => self.chat_line(message(party::LEADER_ONLY), PARTY_LEADER_ONLY_LINE),
            party::DialogAction::Refused(line) => self.chat_line(message(line), CHAT_ERROR),
            // On a map without parties the game says so and still asks (rathena then refuses it with its own line).
            party::DialogAction::Make(name, pickup, share) => {
                self.party_dialog = None;
                if self.map_property.is_some_and(|(_, flags)| flags & net::MAP_NO_PARTY != 0) {
                    self.chat_line(message(party::NO_PARTY_MAP), [255, 150, 110]);
                }
                let _ = self.session.make_party(&name, pickup, share);
            }
            party::DialogAction::Invite(name) => {
                self.party_dialog = None;
                self.invite_to_party(&name, messages);
            }
        }
    }

    /// Every party invitation goes out here (CZ_PARTY_JOIN_REQ by name): a name of 24 bytes or more gets the box
    /// "Name is too long" (531) instead; once sent, the leader is told "<name> has received an invitation to join your
    /// party." (2059).
    pub(crate) fn invite_to_party(&mut self, name: &str, messages: &[String]) {
        if !party::name_fits(name) {
            self.question_box = Some(BoxQuestion::Notice(guild_companion::NAME_TOO_LONG));
        } else if self.session.invite_to_party(name).is_ok() && self.party.as_ref().and_then(party::Party::leader) == Some(self.account_id) {
            self.chat_line(format!("{name}{}", messages.get(party::INVITATION_SENT).map_or("", String::as_str)), CHAT_ITEM);
        }
    }

    /// Opens a docked party window (closing any other), right of the party window, or closes it when it's the one
    /// open.
    pub(crate) fn toggle_party_dialog(&mut self, kind: party::DialogKind) {
        if self.party_dialog.as_ref().is_some_and(|dialog| dialog.kind == kind) {
            self.party_dialog = None;
            return;
        }
        let leader = self.party.as_ref().is_some_and(|party| party.leader() == Some(self.account_id));
        let at = party::docked_at(self.party_window.frame.open.then_some((self.party_window.frame.position, self.party_window.size()[0])), screen());
        self.party_dialog = Some(party::PartyDialog::new(kind, self.party.as_ref(), leader, at));
    }

    /// The message box answered (OK: `yes`).
    pub(crate) fn answer_box(&mut self, yes: bool, messages: &[String]) {
        let Some(asked) = self.question_box.take() else { return };
        if let BoxQuestion::RebindKey(_) = asked {
            if let Some(window) = &mut self.shortcuts_window {
                window.confirm(yes);
            }
            return;
        }
        if !yes {
            return;
        }
        match asked {
            BoxQuestion::Leave => self.leave_checked(messages),
            BoxQuestion::Disband => self.leave_party(),
            BoxQuestion::Expel(account, name) => {
                let _ = self.session.expel_from_party(account, &name);
            }
            BoxQuestion::DeleteFriend(account, character) => {
                let _ = self.session.remove_friend(account, character);
            }
            BoxQuestion::GuildLeader { account, character, .. } => {
                let _ = self.session.move_members(&[(account, character, 0)]);
            }
            BoxQuestion::FreeGoods => self.open_vending(),
            BoxQuestion::OpenStall { account, store, item } => {
                let _ = self.session.pick_store(account, store, item);
            }
            BoxQuestion::ResetSettings => self.reset_settings = true,
            BoxQuestion::StopNavigation => self.navigation = None,
            BoxQuestion::BuyStyle(picks) => {
                let _ = self.session.buy_style(picks);
            }
            BoxQuestion::GradeStart => {
                if let Some(grade::Action::Enchant { index, material, steps }) = self.grade.as_mut().and_then(grade::GradeEnchant::go) {
                    let _ = self.session.grade_enchant(index, material, steps);
                }
            }
            BoxQuestion::Enchant => {
                let Some(window) = &mut self.enchant else { return };
                let result = match window.confirm() {
                    Some(enchant::Request::Random { table, index }) => self.session.enchant_random(table, index),
                    Some(enchant::Request::Perfect { table, index, item }) => self.session.enchant_perfect(table, index, item),
                    Some(enchant::Request::Upgrade { table, index, slot }) => self.session.enchant_upgrade(table, index, slot),
                    Some(enchant::Request::Reset { table, index }) => self.session.enchant_reset(table, index),
                    None => return,
                };
                // Nothing went out, so the window must not sit waiting for an answer that never comes.
                if result.is_err() {
                    window.forget_request();
                }
            }
            BoxQuestion::RebindKey(_) | BoxQuestion::OnlyLeader | BoxQuestion::LastRow | BoxQuestion::Notice(_) | BoxQuestion::Said(_) => {}
        }
    }

    /// A cart item dragged onto the vending setup: one at once, more asking how many.
    pub(crate) fn sale_dropped(&mut self, index: u16, messages: &[String]) {
        match self.vend_setup.as_ref().and_then(|setup| setup.left_of(index, &self.cart.items)) {
            Some(1) => self.put_on_sale(index, 1, messages),
            Some(left) if left > 1 => self.amount = Some(window::Amount::new(Asked::Vend(index), Some(u32::from(left)))),
            _ => {}
        }
    }

    /// Puts `amount` of a cart item on sale (no more than is left): past 30,000 refused in red; a full stall takes no
    /// more.
    pub(crate) fn put_on_sale(&mut self, index: u16, amount: u32, messages: &[String]) {
        let Some(setup) = &mut self.vend_setup else { return };
        let left = setup.left_of(index, &self.cart.items).unwrap_or(0);
        if amount == 0 {
            return;
        }
        if let Err(Some(id)) = setup.put(index, amount.min(u32::from(left))) {
            let line = rustnarok_client::messages::fill(messages.get(id).map_or("", String::as_str), &[&vend::MOST_AMOUNT]);
            self.chat_line(line, CHAT_ERROR);
        }
    }

    /// Our shop closes (CZ_REQ_CLOSESTORE): its sign goes, and what it sold shows in the Item Sell History.
    pub(crate) fn close_my_shop(&mut self) {
        let _ = self.session.close_shop();
        self.signs.remove(&self.account_id);
        if let Some(shop) = self.my_shop.take() {
            self.sell_history = shop.history();
        }
    }

    /// The vending setup's OK went through: CZ_REQ_OPENSTORE2 with its name and goods.
    pub(crate) fn open_vending(&mut self) {
        if let Some(setup) = &self.vend_setup {
            let _ = self.session.open_shop(&setup.name, true, &setup.for_sale());
        }
    }

    /// CZ_REQ_LEAVE_GROUP; the invite window closes.
    /// Leave (asked by the window, or /leave): a leader hands the party over first, or is kept in (3273), or is asked
    /// whether to disband (3257).
    pub(crate) fn leave_checked(&mut self, messages: &[String]) {
        // With a memorial dungeon made for us, the game says it first and leaves all the same.
        if self.memorial.instance.as_ref().is_some_and(memorial::Instance::made_up) {
            self.chat_line(messages.get(party::MEMORIAL_LEAVE).cloned().unwrap_or_default(), CHAT_ERROR);
        }
        match self.party.as_ref().map(|party| party::leave_decision(party, self.account_id, &self.map)) {
            Some(party::Leaving::HandOver(account)) => {
                let _ = self.session.change_party_leader(account);
                self.leave_party();
            }
            Some(party::Leaving::Delegate) => self.chat_line(messages.get(party::LEAVE_AFTER_DELEGATION).cloned().unwrap_or_default(), CHAT_ERROR),
            Some(party::Leaving::AskDisband) => self.question_box = Some(BoxQuestion::Disband),
            Some(party::Leaving::Leave) | None => self.leave_party(),
        }
    }

    /// /organize and a name (`party::organize`): the window to make the party opens with the name filled in.
    pub(crate) fn organize(&mut self, name: &str, messages: &[String]) {
        let no_party_map = self.map_property.is_some_and(|(_, flags)| flags & net::MAP_NO_PARTY != 0);
        match party::organize(name, self.party.is_some(), no_party_map) {
            party::Organize::Nothing => {}
            party::Organize::Line(id) => self.chat_line(messages.get(id).cloned().unwrap_or_default(), [255, 150, 110]),
            party::Organize::Box(id) => self.question_box = Some(BoxQuestion::Notice(id)),
            party::Organize::Open => {
                let docked = self.party_window.frame.open.then_some((self.party_window.frame.position, self.party_window.size()[0]));
                let mut dialog = party::PartyDialog::new(party::DialogKind::Create, None, false, party::docked_at(docked, screen()));
                dialog.name = name.to_owned();
                self.party_dialog = Some(dialog);
            }
        }
    }

    pub(crate) fn leave_party(&mut self) {
        let _ = self.session.leave_party();
        if self.party_dialog.as_ref().is_some_and(|dialog| dialog.kind == party::DialogKind::Invite) {
            self.party_dialog = None;
        }
    }

    /// A member's menu entry chosen (`member` by account).
    pub(crate) fn member_choice(&mut self, choice: party::MemberChoice, member: u32, messages: &[String]) {
        let Some(info) = self.party.as_ref().and_then(|party| party.members.iter().find(|m| m.info.account == member)).map(|m| m.info.clone()) else {
            return;
        };
        match choice {
            party::MemberChoice::Mail => {
                let _ = self.session.start_mail(&info.name);
            }
            party::MemberChoice::Leave => self.question_box = Some(BoxQuestion::Leave),
            party::MemberChoice::Whisper => self.whisper_member(&info.name),
            party::MemberChoice::Expel => self.question_box = Some(BoxQuestion::Expel(info.account, info.name)),
            party::MemberChoice::Assign if !info.online => self.chat_line(messages.get(LEADER_OFFLINE).cloned().unwrap_or_default(), CHAT_ERROR),
            party::MemberChoice::Assign => self.leader_asked = Some(info.account),
            party::MemberChoice::AddSmall => self.member_windows.add(info.account, &party::Grid::new(screen())),
            party::MemberChoice::RemoveSmall => self.member_windows.close(info.account),
        }
    }

    /// "Open 1:1 Chat" (the player menu, a party, guild or friend row): that name's 1:1 window opens, or comes to the
    /// front, with the caret in it, whatever Friend Setup says. The name joins the whisper list.
    pub(crate) fn whisper_member(&mut self, name: &str) {
        if name.trim().is_empty() {
            return;
        }
        let partner = self.whisper_partner(name, 0);
        self.talks.open_typing(name, &partner);
        self.chat.note_recent(name);
        self.sync_esc();
    }

    /// A friend menu's entry chosen, for that friend (by account and character).
    pub(crate) fn friend_choice(&mut self, choice: party::FriendChoice, account: u32, character: u32, messages: &[String]) {
        let Some(friend) = self.friends.iter().find(|friend| friend.account == account && friend.character == character).cloned() else { return };
        match choice {
            party::FriendChoice::Whisper => self.whisper_member(&friend.name),
            party::FriendChoice::Mail => drop(self.session.start_mail(&friend.name)),
            party::FriendChoice::Delete => self.question_box = Some(BoxQuestion::DeleteFriend(account, character)),
            party::FriendChoice::JoinParty => self.invite_to_party(&friend.name, messages),
        }
    }

    /// The friends tab's Delete: nothing while the window is locked or no row is picked; else it asks first.
    pub(crate) fn ask_delete_friend(&mut self) {
        let picked = self.party_window.picked.and_then(|row| self.friends.get(row)).filter(|_| !self.party_window.locked);
        if let Some(friend) = picked {
            self.question_box = Some(BoxQuestion::DeleteFriend(friend.account, friend.character));
        }
    }

    /// The friend request answered (its box closes); accepting opens the party window on its friends tab.
    pub(crate) fn answer_friend(&mut self, accept: bool) {
        let Some((account, character, _)) = self.friend_asked.take() else { return };
        let _ = self.session.answer_friend(account, character, accept);
        if accept {
            self.party_window.friends = true;
            self.party_window.picked = None;
            self.party_window.frame.open = true;
            self.raise(Panel::Party);
        }
    }

    /// The menu on a friend's row (by place in the list), at the pointer + 1.
    pub(crate) fn friend_menu(&mut self, row: usize, cursor: [f32; 2], messages: &[String], font: &Font) {
        let Some(friend) = self.friends.get(row) else { return };
        let party = self.party.as_ref();
        let leader = party.is_some_and(|party| party.leader() == Some(self.account_id));
        let in_party = party.is_some_and(|party| party.members.iter().any(|member| member.info.name.eq_ignore_ascii_case(&friend.name)));
        let (account, character) = (friend.account, friend.character);
        let label = |choice: party::FriendChoice| rustnarok_client::messages::fill(messages.get(choice.message()).map_or("", String::as_str), &[&friend.name]);
        let choices = party::friend_menu(friend.online, leader, in_party)
            .into_iter()
            .map(|choice| Some((label(choice), Choice::Friend(choice, account, character))))
            .collect();
        self.party_window.picked = Some(row);
        self.menu = Some(menu::Menu::new(offset(cursor, [1.0, 1.0]), choices, font));
    }

    /// The menu on a party member (`small`: on their small window), at the pointer + 1.
    pub(crate) fn member_menu(&mut self, account: u32, small: bool, cursor: [f32; 2], messages: &[String], font: &Font) {
        let leader = self.party.as_ref().is_some_and(|party| party.leader() == Some(self.account_id));
        let online = self.party.as_ref().and_then(|party| party.members.iter().find(|m| m.info.account == account)).is_some_and(|m| m.info.online);
        let choices = party::member_menu(self.account_id, account, leader, small, online)
            .into_iter()
            .map(|choice| Some((messages.get(choice.message()).cloned().unwrap_or_default(), Choice::Member(choice, account))))
            .collect();
        self.menu = Some(menu::Menu::new(offset(cursor, [1.0, 1.0]), choices, font));
    }

    /// Whether a press on this member's row or small window casts the skill being aimed on them.
    pub(crate) fn row_takes_aim(&self, account: u32, shift: bool) -> bool {
        let Some((id, _)) = self.targeting else { return false };
        let friend = self.skills.iter().chain(&self.item_skill).find(|skill| skill.id == id).is_some_and(|skill| skill.kind & net::Skill::FRIEND != 0);
        let online = self.party.as_ref().and_then(|party| party.members.iter().find(|m| m.info.account == account)).is_some_and(|m| m.info.online);
        party::row_takes_skill(id, friend, shift || self.no_shift, account == self.account_id, online)
    }

    /// The party window opens on its party tab (made or joined a party).
    pub(crate) fn open_party_tab(&mut self) {
        self.party_window.friends = false;
        self.party_window.picked = None;
        self.party_window.frame.open = true;
        self.raise(Panel::Party);
    }

    /// The quest NPCs the big minimap shows: those with a mark colour (cell, effect, colour).
    pub(crate) fn big_minimap_quests(&self) -> Vec<([i32; 2], u16, u16)> {
        self.quest_marks.iter().filter(|(.., color)| *color != 0).map(|&(_, cell, effect, color)| (cell, effect, color)).collect()
    }

    /// Whether the small minimap is there: outdoors and not hidden.
    pub(crate) fn minimap_shown(&self) -> bool {
        minimap::shown(self.minimap_view, self.camera_goal.indoor) && !self.close_tabs.hiding()
    }

    /// The navigation window's button or key: opens it; open, it's the window's own close.
    pub(crate) fn toggle_navigation(&mut self) {
        if self.navi_window.is_some() {
            self.close_navigation();
        } else {
            self.open_navigation().typing = true;
        }
    }

    /// Opens the navigation window (open already, it stays as it is).
    pub(crate) fn open_navigation(&mut self) -> &mut navi_window::Window {
        if self.navi_window.is_none() {
            // Its service box as the navigation under way goes: by the Kafra or not.
            self.navi_window = Some(navi_window::Window::new(self.navigation.as_ref().is_some_and(|active| active.services >= 100)));
            self.sync_esc();
        }
        self.navi_window.as_mut().unwrap()
    }

    /// The navigation window's close: while a navigation runs it asks whether to cancel that, and the window stays.
    pub(crate) fn close_navigation(&mut self) {
        // Its side windows (the help, the arrow sets, the route list) close first, one at a time.
        if self.navi_window.as_mut().is_some_and(navi_window::Window::close_side) {
            return;
        }
        if self.navigation.is_some() {
            self.question_box = Some(BoxQuestion::StopNavigation);
        } else {
            self.navi_window = None;
        }
    }

    /// Starts a navigation and says in the chat where it stands; whether a way was found. With no way, or there
    /// already, none runs. A map the tables don't have: nothing, not a word.
    // ponytail: a start that finds no way drops the one under way; what the game keeps of it then isn't known.
    pub(crate) fn navigate(
        &mut self,
        tables: &lua::NaviTables,
        messages: &[String],
        grf: &Grf,
        target: Result<navigation::Target, Option<usize>>,
        services: u8,
    ) -> bool {
        // A start that names nobody the tables have says so (`navigation::target_of`).
        let target = match target {
            Ok(target) if tables.maps.contains_key(&navigation::navi_map(tables, &target.map)) => target,
            Err(Some(message)) => {
                self.chat_line(navigation::says(messages, message), CHAT_NAVIGATION);
                return false;
            }
            _ => return false,
        };
        let found = self.navigation_report(tables, messages, grf, &target, services, true);
        for line in found.lines {
            self.chat_line(line, CHAT_NAVIGATION);
        }
        self.navigation = (found.outcome == navigation::Outcome::Guiding).then(|| {
            let mut active = navigation::Active::new(target, services);
            active.head_for(&self.map, found.next, found.steps);
            active
        });
        // A start shows the window's route view.
        if let (Some(window), Some(_)) = (&mut self.navi_window, &self.navigation) {
            (window.route_view, window.sharing) = (true, None);
        }
        found.outcome != navigation::Outcome::NoWay
    }

    /// `navigation::report` for the player where they stand: this map's walks counted from the player's cell, the
    /// target map's from the target cell (its ground read from the data when a way that arrives there is weighed).
    fn navigation_report(
        &self,
        tables: &lua::NaviTables,
        messages: &[String],
        grf: &Grf,
        target: &navigation::Target,
        services: u8,
        start: bool,
    ) -> navigation::Report {
        let here = world::walk_counts(&self.world.gat, self.player.cell);
        let there = std::cell::OnceCell::new();
        let to_target = |cell: [u16; 2]| {
            let Some(goal) = target.cell.map(|goal| goal.map(i32::from)) else { return Some(0) };
            let counts = there.get_or_init(|| {
                let map = navigation::navi_map(tables, &target.map);
                let read = || rustnarok_client::map::Gat::parse(&grf.read(&format!("data\\{map}.gat")).ok()?).ok();
                // This map's own ground when the target is on it (the cells the server changed too).
                let own = navigation::on_target_map(tables, &self.map, target);
                let counted = |gat: &rustnarok_client::map::Gat| gat.walkable(goal).then(|| world::walk_counts(gat, goal));
                if own { counted(&self.world.gat) } else { read().as_ref().and_then(counted) }
            });
            counts.as_ref().and_then(|counts| counts(cell.map(i32::from)))
        };
        let walks = navigation::Walks { from_player: &|cell| here(cell.map(i32::from)), to_target: &to_target };
        navigation::report(tables, messages, &self.map, self.player.cell, target, services, start, &walks)
    }

    /// A map loaded under a navigation: the chat says where it stands, and on its target's map (for a map or a monster;
    /// for a cell, right on it) it's over.
    pub(crate) fn navigation_loaded(&mut self, tables: &lua::NaviTables, messages: &[String], grf: &Grf) {
        let Some(active) = &self.navigation else { return };
        let found = self.navigation_report(tables, messages, grf, &active.target, active.services, false);
        for line in found.lines {
            self.chat_line(line, CHAT_NAVIGATION);
        }
        match (found.outcome, &mut self.navigation) {
            (navigation::Outcome::Over, _) | (_, None) => self.navigation = None,
            (_, Some(active)) => active.head_for(&self.map, found.next, found.steps),
        }
    }

    /// Opens the reputation window, or closes it.
    pub(crate) fn toggle_reputation(&mut self, tables: &reputation::Tables) {
        self.reputation_window = match self.reputation_window.take() {
            Some(_) => None,
            None => Some(reputation::Window::new(tables, &self.reputation)),
        };
    }

    /// The item link under the pointer: the NPC window's, else an item description's where the NPC window doesn't
    /// cover it, else the chat log's where no window covers it.
    pub(crate) fn link_at(&self, cursor: [f32; 2]) -> Option<&links::Target> {
        if self.minimap_window.covers(cursor) {
            return None;
        }
        links::at(&self.dialog_links, cursor)
            .or_else(|| (!self.on_npc_window(cursor)).then(|| links::at(&self.item_links, cursor)).flatten())
            .or_else(|| self.window_at(cursor).is_none().then(|| links::at(&self.chat_links, cursor)).flatten())
    }

    /// The link a click at `cursor` opens, with `top` the window it reaches: an item description's own links there,
    /// else `link_at` where nothing covers the log.
    pub(crate) fn link_for(&self, top: Option<Top>, cursor: [f32; 2]) -> Option<&links::Target> {
        match top {
            Some(Top::Esc(escape::WindowId::ItemInfo | escape::WindowId::CardInfo)) => links::at(&self.item_links, cursor),
            top if crate::takes_link(top) => self.link_at(cursor),
            _ => None,
        }
    }

    pub(crate) fn on_control(&self, cursor: [f32; 2]) -> bool {
        let inside = |area: [f32; 4]| contains([area[0], area[1]], [area[2], area[3]], cursor);
        let title = self
            .window_at(cursor)
            .and_then(|panel| self.titled_frame(panel))
            .and_then(|frame| frame.title_hit([cursor[0] - frame.position[0], cursor[1] - frame.position[1]]));
        matches!(title, Some(TitleHit::Close | TitleHit::Minimize))
            || self.equipment.button_boxes().into_iter().any(|(_, area)| inside(area))
            || self.pick.as_ref().is_some_and(|(list, _)| list.button_boxes().into_iter().any(|(_, area)| inside(area)))
            || self.forge.as_ref().is_some_and(|forge| forge.button_boxes().into_iter().any(|(_, area)| inside(area)))
            || self.on_grip(cursor)
    }

    /// Whether the pointer is on a window's corner grip (or one is held).
    pub(crate) fn on_grip(&self, cursor: [f32; 2]) -> bool {
        let top = self.window_at(cursor);
        (top == Some(Panel::Inventory) && self.inventory.hit(cursor) == Some(inventory::Hit::Resize))
            || (top == Some(Panel::Cart) && self.cart.hit(cursor) == Some(inventory::Hit::Resize))
            || (top == Some(Panel::Storage) && self.storage.on_grip(cursor))
            || (top == Some(Panel::Party) && self.party_window.on_grip(cursor))
            || top.and_then(storage_list).is_some_and(|which| self.storage.list_window(which).on_grip(cursor))
            || (top == Some(Panel::Skills) && self.skill_window.grip_box().is_some_and(|[x, y, w, h]| contains([x, y], [w, h], cursor)))
            || matches!(self.shop.as_ref().and_then(|shop| shop.hit(cursor)), Some(shop::Hit::Resize(_)))
            || self.my_shop.as_ref().is_some_and(|shop| shop.on_grip(cursor))
            || self.room.as_ref().is_some_and(|room| room.hit(cursor) == Some(chatroom::RoomHit::Resize))
            || self.vend_setup.as_ref().is_some_and(|setup| setup.on_grip(cursor))
            || self.chat.on_grip(cursor)
    }

    /// Whether the aim cursor shows "valid" here: over a unit a press would take; never for a ground skill.
    pub(crate) fn aim_valid(&self, cursor: [f32; 2], shift: bool) -> bool {
        matches!(self.aim_target(cursor, self.players_first(shift)), Some(SkillTarget::Unit(unit)) if self.aim_takes_unit(unit, shift))
    }

    /// Whether a press on `unit` takes the skill being aimed (`aim_takes`). A homunculus takes only Potion Pitcher;
    /// NPCs and the like none.
    pub(crate) fn aim_takes_unit(&self, unit: u32, shift: bool) -> bool {
        let Some((id, _)) = self.targeting else { return false };
        let support = self.skills.iter().chain(&self.item_skill).find(|skill| skill.id == id).is_some_and(|skill| skill.kind == net::Skill::FRIEND);
        let pvp = self.side().flags & net::MAP_NO_LOCK_ON != 0;
        let at = match self.units.get(&unit).map(|actor| actor.kind) {
            _ if unit == self.account_id => AimAt::Me,
            Some(MONSTER) => AimAt::Monster,
            Some(HOMUNCULUS) => return id == POTION_PITCHER,
            Some(NPC) | None => return false,
            Some(_) => AimAt::Player,
        };
        aim_takes(at, support, shift, self.no_shift, pvp)
    }

    pub(crate) fn skill_points(&self) -> i64 {
        self.status.get(&net::STATUS_SKILL_POINT).copied().unwrap_or(0)
    }

    /// Starts using a skill, ending any aim first: by its exact type a self skill goes off at once, an enemy, ground or
    /// support skill is aimed, anything else (passives, traps, mixed types) does nothing. A level above the learned one
    /// does nothing; an aimed skill without a level to pick goes at the learned level.
    pub(crate) fn use_skill(&mut self, id: u16, level: u16) {
        self.targeting = None;
        let Some(&net::Skill { kind, level: learned, .. }) = self.skills.iter().find(|skill| skill.id == id) else {
            return self.use_companion_skill(id, level);
        };
        // With a store open only the mercenary's skills go.
        if self.store_open() {
            return;
        }
        if level == 0 || level > learned {
            return;
        }
        match kind {
            // Change Cart picks the cart in a window of the client's own; the server only takes the SP.
            net::Skill::SELF if id == CHANGE_CART => self.change_cart(level),
            net::Skill::SELF if self.cooled_down(id) => {
                let _ = self.session.use_skill(id, level, self.account_id);
            }
            net::Skill::SELF => {}
            net::Skill::ENEMY | net::Skill::GROUND | net::Skill::FRIEND => {
                let separate = self.skill_info.get(&id).is_some_and(|info| info.separate_level);
                self.targeting = Some((id, if skills::level_pickable(learned, separate) { level } else { learned }));
            }
            // ponytail: trap skills (32) aim at ground skill units in the game; not made yet.
            _ => {}
        }
    }

    /// Change Cart: after the cooldown, without 40 SP or a cart the game's red line; otherwise the cart choice opens and
    /// the skill goes.
    fn change_cart(&mut self, level: u16) {
        if !self.cooled_down(CHANGE_CART) {
            return;
        }
        let sp = self.status.get(&net::STATUS_SP).copied().unwrap_or(0);
        let refused = if sp < cart_choice::SP { Some(0) } else { self.player.cart.is_none().then_some(1) };
        if let Some(line) = refused {
            return self.chat_line(self.cart_refusals[line].clone(), CHAT_ERROR);
        }
        // An open one stays as it is.
        if self.cart_choice.is_none() {
            let base_level = self.status.get(&net::STATUS_BASE_LEVEL).copied().unwrap_or(1);
            self.cart_choice = Some(cart_choice::CartChoice::change_cart(base_level, screen()));
        }
        let _ = self.session.use_skill(CHANGE_CART, level, self.account_id);
    }

    /// An item casts a skill: on oneself at once, otherwise aimed as a known one would be.
    pub(crate) fn cast_item_skill(&mut self, skill: net::Skill) {
        if self.store_open() {
            return;
        }
        if skill.kind & net::Skill::SELF != 0 {
            let _ = self.session.use_skill(skill.id, skill.level, self.account_id);
        } else if skill.kind & (net::Skill::ENEMY | net::Skill::GROUND | net::Skill::FRIEND) != 0 {
            self.targeting = Some((skill.id, skill.level));
            self.item_skill = Some(skill);
        }
    }

    /// Uses the aimed skill on what was clicked, walking into its range first.
    pub(crate) fn aim_skill(&mut self, target: SkillTarget) {
        // A Talkie Box asks for its message first.
        if let (Some((TALKIE_BOX, level)), SkillTarget::Cell(cell), None) = (self.targeting, target, &self.talkie_text) {
            self.targeting = None;
            self.amount = Some(window::Amount::name(Asked::TalkieBox { level, cell }, TALKIE_ASKS));
            return;
        }
        let Some((id, level)) = self.targeting.take() else { return };
        // The mercenary and the homunculus cast their own skills from where they stand; out of its range the server does nothing.
        // With a store open the server still takes them on a unit but refuses every skill on the ground.
        if self.mercenary_skills.iter().chain(&self.homunculus_skills).any(|skill| skill.id == id) {
            let _ = match target {
                SkillTarget::Unit(unit) => self.session.use_skill(id, level, unit),
                SkillTarget::Cell(_) if self.store_open() => return,
                SkillTarget::Cell(cell) => self.session.use_skill_at(id, level, cell.map(|value| value.max(0) as u16)),
            };
            return;
        }
        if self.store_open() {
            return;
        }
        // One pending action: the skill takes the attack's place.
        self.attack = None;
        // Out of reach it walks there first: `pending_step` checks every frame.
        self.pending = Some((Pending::Skill { id, level, target }, None));
        self.pending_walk = None;
        self.pending_step(Instant::now());
    }

    /// Whether a skill's cooldown is over (or under 100 ms is left); if not, says so.
    pub(crate) fn cooled_down(&mut self, id: u16) -> bool {
        if self.cooldowns.left(id, control::now()).is_none_or(|left| left < COOLDOWN_GRACE) {
            return true;
        }
        let name = self.skill_info.get(&id).map_or_else(|| id.to_string(), |info| info.name.clone());
        self.chat_line(rustnarok_client::messages::fill(&self.cooldown_line, &[&name]), CHAT_ERROR);
        false
    }

    /// The range in cells of skill `id` at `level` (`skill_range`): 5 for skill 10000, 1 for one the player doesn't
    /// have (not listed, not an item's).
    pub(crate) fn skill_range(&self, id: u16, level: u16) -> f32 {
        if id == 10000 {
            return 5.0;
        }
        let Some(known) = self.skills.iter().chain(&self.item_skill).find(|skill| skill.id == id) else { return 1.0 };
        let info = self.skill_info.get(&id);
        skill_range(info.map_or(&[][..], |info| &info.attack_range), info.and_then(|info| info.max_lv), level, known.level, known.range)
    }

    /// The radius a unit's job stands on (`lua::location_radii`), 0 for most.
    pub(crate) fn location_radius(&self, job: u16) -> f32 {
        self.location_radii.get(&job).copied().unwrap_or(0.0)
    }

    /// Sends a skill walked into range (refused while its cooldown runs).
    pub(crate) fn send_skill(&mut self, id: u16, level: u16, target: SkillTarget) {
        if !self.cooled_down(id) {
            return;
        }
        self.skill_sent = Some((id, level, target));
        let _ = match target {
            SkillTarget::Unit(unit) => self.session.use_skill(id, level, unit),
            SkillTarget::Cell(cell) => self.send_skill_at(id, level, cell.map(|value| value as u16)),
        };
    }

    /// Plays an effect on a unit (by server ID; the player's own works too) where it stands.
    pub(crate) fn play_effect(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32) {
        self.play_effect_from(gpu, grf, table, effect, unit, Instant::now());
    }

    /// A cast's aura `effect` on `unit` for a cast of `cast_ms` (`Effects::play_cast_aura`).
    pub(crate) fn play_cast_aura(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32, cast_ms: u32) {
        let key = (unit != self.account_id).then_some(unit);
        let cell = match key {
            None => Some(self.player.cell),
            Some(id) => self.units.get(&id).map(|actor| actor.cell),
        };
        if let Some(cell) = cell {
            let at = self.world.cell_position(cell.map(|value| value as f32));
            self.effects.play_cast_aura(gpu, grf, table, effect, key, at, cast_ms, Instant::now());
        }
    }

    /// Escape is used by `unit`: it is tinted and leaves its copies (`Actor::escape`).
    pub(crate) fn start_escape(&mut self, unit: u32) {
        let actor = if unit == self.account_id { Some(&mut self.player) } else { self.units.get_mut(&unit) };
        if let Some(actor) = actor {
            actor.escape();
        }
    }

    /// Jack Frost (WL_JACKFROST / NPC_JACKFROST, effect 801): ten lines of dark blue ice spikes in a star round `source`.
    pub(crate) fn jack_frost(&mut self, gpu: &Gpu, grf: &Grf, source: u32, target: u32) {
        let now = control::now();
        if let (Some(from), Some(_)) = (self.feet(source, now), self.feet(target, now)) {
            self.effects.jack_frost(gpu, grf, from, Instant::now(), |n| effects::pick(0, n.saturating_sub(1)));
        }
    }

    /// Cannon Spear's damage packet from `source` (`Effects::cannon_spear`): its blade points the way it faces on the
    /// screen, after its swing.
    pub(crate) fn cannon_spear(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, source: u32) {
        let key = (source != self.account_id).then_some(source);
        let Some(actor) = (match key {
            None => Some(&self.player),
            Some(id) => self.units.get(&id),
        }) else {
            return;
        };
        let phi = effects::screen_phi(self.camera.yaw.to_degrees(), actor.rot);
        let delay = effects::cannon_delay_ms(actor.sprites.as_ref().map_or(4.0, actor::SpriteSet::current_delay));
        let at = self.world.cell_position(actor.cell.map(|value| value as f32));
        self.effects.cannon_spear(gpu, grf, table, key, at, phi, delay);
    }

    /// A Cross Ripper Slasher damage packet from `source` on `target` (`Effects::cross_ripper`): its blades fly the way it faces
    /// on the screen; nothing when the caster isn't known.
    pub(crate) fn cross_ripper(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, source: u32, target: u32) {
        let unit = |id: u32| (id != self.account_id).then_some(id);
        let actor = |key: Option<u32>| match key {
            None => Some(&self.player),
            Some(id) => self.units.get(&id),
        };
        let Some(caster) = actor(unit(source)) else { return };
        let phi = effects::screen_phi(self.camera.yaw.to_degrees(), caster.rot);
        let place = |actor: &actor::Actor| self.world.cell_position(actor.cell.map(|value| value as f32));
        let caster_at = place(caster);
        let target_at = actor(unit(target)).map(|actor| (unit(target), place(actor)));
        self.effects.cross_ripper(gpu, grf, table, (unit(source), caster_at), target_at, phi);
    }

    /// A Dragon Breath damage packet of `skill` from `source` on `target` (`Effects::dragon_breath`); nothing when the
    /// caster isn't known.
    pub(crate) fn dragon_breath(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, skill: u16, source: u32, target: u32) {
        let unit = |id: u32| (id != self.account_id).then_some(id);
        let actor = |key: Option<u32>| match key {
            None => Some(&self.player),
            Some(id) => self.units.get(&id),
        };
        let Some(caster) = actor(unit(source)) else { return };
        let phi = effects::screen_phi(self.camera.yaw.to_degrees(), caster.rot);
        let place = |actor: &actor::Actor| self.world.cell_position(actor.cell.map(|value| value as f32));
        let caster_at = place(caster);
        let target_at = actor(unit(target)).map(place);
        self.effects.dragon_breath(gpu, grf, table, skill, (unit(source), caster_at), (unit(target), target_at), phi, Instant::now());
    }

    /// A Silvervine Stem Spear or Spirit of Savage damage packet from `source` on `target` (`Effects::summoner_shot`);
    /// nothing unless both are in sight.
    pub(crate) fn summoner_shot(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, skill: u16, source: u32, target: u32) {
        let now = control::now();
        let unit = |id: u32| (id != self.account_id).then_some(id);
        if let (Some(from), Some(to)) = (self.feet(source, now), self.feet(target, now)) {
            self.effects.summoner_shot(gpu, grf, table, skill, (unit(source), from), (unit(target), to));
        }
    }

    /// Lunatic Carrot Beat's carrots (`effect`) round `target` at `level`; nothing for a target not in sight.
    pub(crate) fn carrots(&mut self, gpu: &Gpu, grf: &Grf, effect: u32, target: u32, level: i32) {
        if let Some(at) = self.feet(target, control::now()) {
            self.effects.carrots(gpu, grf, effect, at, level);
        }
    }

    /// A cast start of `skill` by `source` with a cast of `cast_ms`: Competentia's and Nipelheim Requiem's objects; nothing for
    /// a caster not in sight.
    pub(crate) fn fourth_job_cast(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, skill: u16, source: u32, cast_ms: u32) {
        if let Some(at) = self.feet(source, control::now()) {
            self.effects.fourth_job_cast(gpu, grf, table, skill, (source != self.account_id).then_some(source), at, cast_ms);
        }
    }

    /// `unit`'s use of the STR world effect `effect` (D-Machine, the ABR Mother Net support); nothing for a unit not in sight.
    pub(crate) fn used_world(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32) {
        if let Some(at) = self.feet(unit, control::now()) {
            self.effects.used_world(gpu, grf, table, effect, (unit != self.account_id).then_some(unit), at);
        }
    }

    /// A use packet's `point` effect `effect` where `unit` stands, at `scale`; nothing for a unit not in sight.
    pub(crate) fn used_point(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32, scale: f32) {
        if let Some(at) = self.feet(unit, control::now()) {
            self.effects.used_point(gpu, grf, table, effect, at, scale);
        }
    }

    /// Hell Inferno's side pillars round `target`; nothing for a target not in sight.
    pub(crate) fn hell_inferno_ring(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, target: u32) {
        if let Some(at) = self.feet(target, control::now()) {
            self.effects.hell_inferno_ring(gpu, grf, table, at);
        }
    }

    /// The screen direction `unit` faces now (`effects::screen_phi`); None for a unit not known.
    pub(crate) fn facing_phi(&self, unit: u32) -> Option<i32> {
        let actor = if unit == self.account_id { Some(&self.player) } else { self.units.get(&unit) }?;
        Some(effects::screen_phi(self.camera.yaw.to_degrees(), actor.rot))
    }

    /// A damage packet's STR world effect `effect` on `unit`, started after `source`'s swing and `base` ms; nothing for a
    /// unit not in sight.
    pub(crate) fn struck_after_swing(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, source: u32, unit: u32, base: i32) {
        let Some(at) = self.feet(unit, control::now()) else { return };
        let caster = if source == self.account_id { Some(&self.player) } else { self.units.get(&source) };
        let wait = effects::swing_delay_ms(caster.and_then(|actor| actor.sprites.as_ref()).map_or(4.0, actor::SpriteSet::current_delay), base);
        self.effects.launch_world_after(gpu, grf, table, effect, Some((unit != self.account_id).then_some(unit)), at, wait);
    }

    /// Judex's lights round `target`; nothing for a target not in sight.
    pub(crate) fn judex_lights(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, target: u32) {
        if let Some(at) = self.feet(target, control::now()) {
            self.effects.judex_lights(gpu, grf, table, at);
        }
    }

    /// Whether Axe Tornado's whirl still turns on `unit`.
    pub(crate) fn axe_tornado_turning(&self, table: &effects::Table, unit: u32) -> bool {
        self.effects.axe_tornado_turning(table, (unit != self.account_id).then_some(unit))
    }

    /// A Tetra Vortex element's sub explosions `id` round `target`; nothing for a target not in sight.
    pub(crate) fn tetra_subs(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, id: u32, target: u32) {
        if let Some(at) = self.feet(target, control::now()) {
            self.effects.tetra_subs(gpu, grf, table, id, at);
        }
    }

    /// A cast start by `source` of the STR world effect `effect` for `cast_ms`; nothing for a caster not in sight.
    pub(crate) fn cast_world(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, source: u32, cast_ms: u32) {
        if let Some(at) = self.feet(source, control::now()) {
            self.effects.cast_world(gpu, grf, table, effect, Some((source != self.account_id).then_some(source)), at, cast_ms);
        }
    }

    /// A cast start of the STR world effect `effect` at the cell the cast aims at, for `cast_ms`.
    pub(crate) fn cast_world_at(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, cell: [u16; 2], cast_ms: u32) {
        let at = self.world.cell_position(cell.map(f32::from));
        self.effects.cast_world(gpu, grf, table, effect, None, at, cast_ms);
    }

    /// A use packet of Petitio (or its damage) or Gale Storm at `level` on `target`; nothing for a target not in sight.
    pub(crate) fn fourth_job_used(&mut self, gpu: &Gpu, grf: &Grf, skill: u16, target: u32, level: i32) {
        if let Some(at) = self.feet(target, control::now()) {
            self.effects.fourth_job_used(gpu, grf, skill, (target != self.account_id).then_some(target), at, level);
        }
    }

    /// A packet starting shot `effect` (`world_fx::shots`) at `level` from `source` toward `target`; nothing unless both are
    /// in sight.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fourth_job_shot(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, source: u32, target: u32, level: i32) {
        let now = control::now();
        let unit = |id: u32| (id != self.account_id).then_some(id);
        if let (Some(from), Some(to)) = (self.feet(source, now), self.feet(target, now)) {
            self.effects.fourth_job_shot(gpu, grf, table, effect, (unit(source), from), (unit(target), to), level);
        }
    }

    /// Frigg's Song's use packet at `level` from `source`; nothing for a caster not in sight.
    pub(crate) fn frigg_song(&mut self, gpu: &Gpu, grf: &Grf, source: u32, level: i32) {
        if let Some(at) = self.feet(source, control::now()) {
            self.effects.frigg_song(gpu, grf, at, level);
        }
    }

    /// A use packet of Cart Cannon or Shield Shooting from `source` on `target`; nothing unless both are in sight.
    pub(crate) fn thrown(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, skill: u16, source: u32, target: u32) {
        let now = control::now();
        let unit = |id: u32| (id != self.account_id).then_some(id);
        if let (Some(from), Some(to)) = (self.feet(source, now), self.feet(target, now)) {
            self.effects.thrown(gpu, grf, table, skill, (unit(source), from), (unit(target), to), Instant::now());
        }
    }

    /// A damage packet of Triangle Shot (its arrow after the caster's shot) or Axe Boomerang from `source` on `target`;
    /// nothing unless both are in sight.
    pub(crate) fn third_job_hit(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, skill: u16, source: u32, target: u32) {
        let now = control::now();
        let unit = |id: u32| (id != self.account_id).then_some(id);
        let (Some(from), Some(to)) = (self.feet(source, now), self.feet(target, now)) else { return };
        if skill == crate::world_fx::jobs3::AXE_SKILL {
            self.effects.axe_boomerang(gpu, grf, (unit(source), from), (unit(target), to));
            return;
        }
        let caster = if source == self.account_id { Some(&self.player) } else { self.units.get(&source) };
        let delay = effects::cannon_delay_ms(caster.and_then(|actor| actor.sprites.as_ref()).map_or(4.0, actor::SpriteSet::current_delay));
        self.effects.triangle_shot(gpu, grf, table, from, (unit(target), to), delay);
    }

    /// Fallen Angel's cast by `source`: its feathers start where it is drawn; nothing for a caster not in sight.
    pub(crate) fn fallen_angel(&mut self, gpu: &Gpu, grf: &Grf, source: u32) {
        if let Some(at) = self.feet(source, control::now()) {
            self.effects.fallen_angel(gpu, grf, (source != self.account_id).then_some(source), at);
        }
    }

    /// The spirit count of `unit`: a Rebellion's or a Night Watch's coins, none while it is out of sight.
    pub(crate) fn coins(&mut self, gpu: &Gpu, grf: &Grf, unit: u32, count: u16) {
        if let Some((_, seen, at)) = self.spirit_owner(unit, crate::world_fx::jobs3::object_coins) {
            self.effects.coins(gpu, grf, (unit != self.account_id).then_some(unit), count, at, seen);
        }
    }

    /// A charm packet for `unit`: the charm orbs of its kind and count round it, none while it is hidden or cloaked.
    pub(crate) fn charms(&mut self, gpu: &Gpu, grf: &Grf, unit: u32, kind: u16, count: u16) {
        let actor = if unit == self.account_id { Some(&self.player) } else { self.units.get(&unit) };
        let seen = actor.is_some_and(|actor| actor.hide_option & actor::UNSEEN_OPTIONS == 0);
        let at = self.feet(unit, control::now());
        self.effects.charms(gpu, grf, (unit != self.account_id).then_some(unit), (kind, count), at, seen);
    }

    /// The spirit count of `unit`: the Abyss Chaser's shadow balls or the Dragon Knight's swords.
    pub(crate) fn spirit_objects(&mut self, gpu: &Gpu, grf: &Grf, unit: u32, count: u16) {
        if let Some((job, seen, at)) = self.spirit_owner(unit, crate::world_fx::status4::object_spheres) {
            self.effects.spirit_objects(gpu, grf, (unit != self.account_id).then_some(unit), job, count, seen, at);
        }
    }

    /// A unit in sight whose job `shows` its spirits as world objects: its job, whether it is seen (not hidden or cloaked)
    /// and its feet.
    fn spirit_owner(&self, unit: u32, shows: fn(u16) -> bool) -> Option<(u16, bool, world::Vector)> {
        let actor = if unit == self.account_id { Some(&self.player) } else { self.units.get(&unit) };
        let job = if unit == self.account_id { Some(self.me.job) } else { actor.map(|actor| actor.job) };
        let job = job.filter(|&job| shows(job))?;
        let seen = actor.is_some_and(|actor| actor.hide_option & actor::UNSEEN_OPTIONS == 0);
        Some((job, seen, self.feet(unit, control::now())?))
    }

    /// The soul-energy packet for `unit`: a Soul Reaper's orbs, none while it is out of sight or hidden.
    pub(crate) fn soul_objects(&mut self, gpu: &Gpu, grf: &Grf, unit: u32, count: u16) {
        if let Some((_, seen, at)) = self.spirit_owner(unit, crate::world_fx::star::object_souls) {
            self.effects.soul_objects(gpu, grf, (unit != self.account_id).then_some(unit), count, seen, at);
        }
    }

    /// Round Trip's use packet from `source`: the funnel stands where the caster is; nothing for one not in sight.
    pub(crate) fn round_trip(&mut self, gpu: &Gpu, grf: &Grf, source: u32) {
        if let Some(at) = self.feet(source, control::now()) {
            self.effects.round_trip(gpu, grf, at);
        }
    }

    /// The use packet of Eternal Slash or Shadow Exceed from `source`; nothing for a caster not in sight.
    pub(crate) fn status4_used(&mut self, gpu: &Gpu, grf: &Grf, skill: u16, source: u32) {
        if let Some(at) = self.feet(source, control::now()) {
            self.effects.status4_used(gpu, grf, skill, (source != self.account_id).then_some(source), at);
        }
    }

    /// A damage packet of Attack Machine from `source` on `target`: the caster's drone fires, the hit sounds at the target.
    pub(crate) fn a_machine_hit(&mut self, gpu: &Gpu, grf: &Grf, source: u32, target: u32) {
        if let Some(at) = self.feet(target, control::now()) {
            self.effects.a_machine_hit(gpu, grf, (source != self.account_id).then_some(source), at, Instant::now());
        }
    }

    /// The players whose Shadow Exceed double just ended start leaving Kagemusya's afterimages, unless they already do or
    /// the status is already over.
    // ponytail: a monster's Shadow Exceed status is never sent, so nothing would end its afterimages: monsters leave none.
    // Kagemusya's own status going off ends these afterimages too: they share the unit's one switch.
    pub(crate) fn exceed_afterimages(&mut self) {
        for key in self.effects.take_afterimages().into_iter().filter(|key| self.exceed_on.contains(key)) {
            let actor = if key.is_none() { Some(&mut self.player) } else { key.and_then(|id| self.units.get_mut(&id)) };
            if let Some(actor) = actor.filter(|actor| !actor.shadowing() && !actor::is_monster_job(actor.job)) {
                actor.shadow(true);
                self.exceed_shadows.insert(key);
            }
        }
    }

    /// Cold Slower (791): three prims of four snowflakes thrown from caster's feet toward `aim`.
    pub(crate) fn cold_slower(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, source: u32, aim: world::Vector) {
        let key = (source != self.account_id).then_some(source);
        let feet = self.feet(source, control::now()).unwrap_or_else(|| {
            let cell = key.map_or(self.player.cell, |id| self.units.get(&id).map_or([0, 0], |actor| actor.cell));
            self.world.cell_position(cell.map(|v| v as f32))
        });
        self.effects.cold_slower(gpu, grf, table, key, feet, aim, Instant::now());
    }

    /// Plays an effect on a unit from a moment on (a hit when it lands).
    pub(crate) fn play_effect_from(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32, start: Instant) {
        self.play_effect_hits(gpu, grf, table, effect, unit, start, 1);
    }

    /// A Blitz Beat's damage packet sends `caster`'s falcon, if it has one, diving at where `target`'s feet are drawn.
    pub(crate) fn dive_falcon(&mut self, caster: u32, target: u32) {
        let Some(feet) = self.feet(target, control::now()) else { return };
        let actor = if caster == self.account_id { Some(&mut self.player) } else { self.units.get_mut(&caster) };
        if let Some(falcon) = actor.and_then(|actor| actor.falcon.as_mut()) {
            let ground = crate::companion_feet(&self.world, falcon.at, 0.0)[1];
            falcon.dive(feet, ground);
        }
    }

    /// Where a unit's feet are drawn now.
    pub(crate) fn feet(&self, unit: u32, now: Instant) -> Option<world::Vector> {
        let actor = if unit == self.account_id { Some(&self.player) } else { self.units.get(&unit) }?;
        Some(self.world.cell_position(actor.position(now)))
    }

    /// A bow's arrow from over `archer` at `target`, leaving after `wait_ms` (`arrows`).
    pub(crate) fn shoot_arrow(&mut self, grf: &Grf, archer: u32, target: u32, wait_ms: f32) {
        let now = Instant::now();
        let Some(from) = self.feet(archer, now) else { return };
        let aim = arrows::Aim::Unit((target != self.account_id).then_some(target));
        self.effects.shoot_arrow(grf, from, aim, now, Duration::from_secs_f32(wait_ms.max(0.0) / 1000.0));
    }

    /// Arrow Shower's arrows from `archer` at points: the middles of the eight cells round `cell`, and `unit`'s feet
    /// when one is hit there.
    pub(crate) fn arrow_shower(&mut self, grf: &Grf, archer: u32, cell: [i32; 2], unit: Option<u32>) {
        let now = Instant::now();
        let Some(from) = self.feet(archer, now) else { return };
        let round = [[-1, -1], [0, -1], [1, -1], [-1, 0], [1, 0], [-1, 1], [0, 1], [1, 1]]
            .map(|step| self.world.cell_position([cell[0] + step[0], cell[1] + step[1]].map(|value| value as f32)));
        let points: Vec<_> = unit.and_then(|unit| self.feet(unit, now)).into_iter().chain(round).collect();
        for point in points {
            self.effects.shoot_arrow(grf, from, arrows::Aim::Point(point), now, arrows::POINT_WAIT);
        }
    }

    /// An effect from `caster` aimed at where `target` stands (`effects::AIMED`: Soul Strike's ghosts, Fire Ball's
    /// balls…), told the skill's hit count.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn aimed(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, caster: u32, target: u32, hits: u16) {
        // From and to are the feet as drawn, not the cells' centres.
        let now = control::now();
        if let (Some(from), Some(to)) = (self.feet(caster, now), self.feet(target, now)) {
            self.launch_aimed(gpu, grf, table, effect, (caster, target), from, to, hits);
        }
    }

    /// An effect from `caster` at `from` aimed at `to`; Release Ninja Spell's throws the charms the caster holds now.
    #[allow(clippy::too_many_arguments)]
    fn launch_aimed(
        &mut self,
        gpu: &Gpu,
        grf: &Grf,
        table: &effects::Table,
        effect: u32,
        (caster, target): (u32, u32),
        from: world::Vector,
        to: world::Vector,
        hits: u16,
    ) {
        let key = (caster != self.account_id).then_some(caster);
        if effect == crate::prims::throw::CHARMS {
            // ponytail: rathena takes the charms away (a count of 0) before any packet of the skill comes, and sends it no use
            // packet, so on rathena this finds none; remembering the last charms a unit held would show them.
            let charms = self.spirits.get(&key).map_or((0, 0), |orbs| orbs.charms);
            self.effects.throw_charms(gpu, grf, table, charms, key, from, to, Instant::now());
            return;
        }
        self.effects.aimed(gpu, grf, table, effect, (key, target, self.account_id), from, to, hits, Instant::now());
    }

    /// An effect the server sent with no target (`effects::aimed_at_centre`): from `unit`'s feet now, at the map's centre.
    pub(crate) fn aimed_at_centre(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32) {
        let now = control::now();
        let Some(from) = self.feet(unit, now) else { return };
        let to = [self.world.gat.width as f32 * world::CELL / 2.0, 0.0, self.world.gat.height as f32 * world::CELL / 2.0];
        self.launch_aimed(gpu, grf, table, effect, (unit, 0), from, to, 0);
    }

    /// A heal object on `unit`, standing where the unit is.
    pub(crate) fn heal_object(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32) {
        let key = (unit != self.account_id).then_some(unit);
        let cell = match key {
            None => Some(self.player.cell),
            Some(id) => self.units.get(&id).map(|actor| actor.cell),
        };
        if let Some(cell) = cell {
            let at = self.world.cell_position(cell.map(|value| value as f32));
            self.effects.heal_object(gpu, grf, table, key, effect, at, Instant::now());
        }
    }

    /// Plays an effect on a unit told the skill's hit count (a bolt drops an arrow a hit).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn play_effect_hits(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, unit: u32, start: Instant, hits: u16) {
        let key = (unit != self.account_id).then_some(unit);
        // Resurrection's ring is for a player character, not a monster or an NPC.
        if effect == effects::REVIVE_FX && key.is_some_and(|id| self.units.get(&id).is_some_and(|actor| actor.look.is_none())) {
            return;
        }
        let cell = match key {
            None => Some(self.player.cell),
            Some(id) => self.units.get(&id).map(|actor| actor.cell),
        };
        if let Some(cell) = cell {
            let at = self.world.cell_position(cell.map(|value| value as f32));
            self.effects.play_hits(gpu, grf, table, effect, effects::Target::Unit(key), at, start, hits);
            // Blitz Beat's streaks and ring: one ring from the hit effect, none from the server's own.
            if effect == effects::BLITZ_BEAT {
                let rot = key.map_or(Some(self.player.rot), |id| self.units.get(&id).map(|actor| actor.rot));
                self.effects.blitz_beat(gpu, grf, key, rot.unwrap_or(0.0), u32::from(hits > 0), start);
            }
            // EF_HITDARK is EF_HIT1 with near-black sparks.
            if effect == effects::HIT_DARK {
                let rot = key.map_or(Some(self.player.rot), |id| self.units.get(&id).map(|actor| actor.rot));
                self.effects.play_hit_dark(gpu, grf, key, rot.unwrap_or(0.0), start);
            }
            // EF_HIT1 is made in code, flying the exact way the target faces.
            if effect == EF_HIT1 {
                let rot = key.map_or(Some(self.player.rot), |id| self.units.get(&id).map(|actor| actor.rot));
                self.effects.play_hit(gpu, grf, key, rot.unwrap_or(0.0), start);
            }
        }
    }

    /// Blind (health bit 0x10) or Deep Blind on the player: one overlay, ended the tick both are off.
    pub(crate) fn note_blind(&mut self, now: Instant) {
        let on = self.player.health_state & effects::BLIND_BIT != 0 || self.deep_blind;
        self.blind.update(true, on, now);
    }

    /// Starts or stops what a status keeps showing on its unit (the player's own works too): its looping effects, the
    /// copies left behind it (the quickens' afterimage) and Cursed Circle's dark body.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn status_loop(&mut self, gpu: Option<&Gpu>, grf: &Grf, table: &effects::Table, unit: u32, status: u16, on: bool, value: i64) {
        let key = (unit != self.account_id).then_some(unit);
        self.scene.note(key.is_none(), status, on);
        // Deep Blind is the player's overlay. A repeat while it shows does not start the fade again.
        if key.is_none() && status == effects::DEEP_BLIND {
            self.deep_blind = on;
            self.note_blind(control::now());
        }
        // A Warlock's spheres: one a slot, by the element its value names.
        if let (Some(slot), Some(gpu)) = (crate::world_fx::jobs3::sphere_slot(status), gpu) {
            self.effects.sphere(gpu, grf, key, slot, on, value as i32);
        }
        // The fourth-job status objects take the status's value; frostbite thaws as it ends.
        // A unit not in sight starts none; going off only removes.
        if let Some(gpu) = gpu {
            let at = self.feet(unit, control::now());
            if let Some(at) = at.or((!on).then_some([0.0; 3])) {
                self.effects.status_object(gpu, grf, key, at, status, on, value as i32);
            }
            if let Some(at) = at.filter(|_| !on) {
                for &effect in crate::world_fx::status4::end_effects(status) {
                    self.effects.play(gpu, grf, table, effect, effects::Target::Unit(key), at, Instant::now());
                }
            }
        }
        // Shadow Exceed's afterimages last as long as its status.
        if status == crate::world_fx::status4::SHADOW_EXCEED_STATUS {
            if on {
                self.exceed_on.insert(key);
            } else {
                self.exceed_on.remove(&key);
                if self.exceed_shadows.remove(&key) {
                    let actor = if key.is_none() { Some(&mut self.player) } else { key.and_then(|id| self.units.get_mut(&id)) };
                    if let Some(actor) = actor {
                        actor.shadow(false);
                    }
                }
            }
        }
        // Song of Mana's and Wug Dance's circle runs out its ticks when the status goes off.
        if effects::circle_ignores(status, on, value) {
            return;
        }
        let shown = table.status(status);
        self.effects.forget_status(key, status);
        if !on {
            self.effects.status_objects_off(key, shown);
        }
        let actor = match key {
            None => Some(&mut self.player),
            Some(id) => self.units.get_mut(&id),
        };
        let Some(actor) = actor else { return };
        if shown.contains(&actor::AFTERIMAGE) {
            actor.blur(status, on);
        }
        if shown.contains(&actor::HALLUCINATION_WALK) {
            actor.hallucination(on);
        }
        // Cloud Kill's poison greys the unit; the player's statuses sent again after a map load start no second copy.
        if shown.contains(&actor::CLOUD_POISON) {
            let replay = key.is_none() && actor.loaded_at.is_some_and(|at| at.elapsed() < actor::REPLAY_WINDOW);
            actor.cloud_poison(on, replay);
        }
        // Striking leaves white copies behind a player, standing or not.
        if shown.contains(&actor::STRIKING) {
            actor.strike(on && actor.look.is_some());
        }
        // Kagemusya leaves a grey copy behind it every tick.
        if shown.contains(&actor::KAGEMUSYA) {
            actor.shadow(on);
        }
        if actor::CURSED_CIRCLE.contains(&status) {
            actor.cursed = on;
        }
        actor.glow(status, shown, on);
        let job = actor.job;
        let at = self.world.cell_position(actor.cell.map(|value| value as f32));
        let monster = actor::is_monster_job(job);
        if let Some(gpu) = gpu.filter(|_| on) {
            for &effect in shown
                .iter()
                .filter(|&&effect| !matches!(effect, actor::AFTERIMAGE | actor::STRIKING | actor::HALLUCINATION_WALK | actor::KAGEMUSYA | actor::CLOUD_POISON))
                .filter(|&&effect| !crate::world_fx::status4::is_class(effect))
            {
                // Manhole's body is for the other units only; a monster in the hole only sounds.
                if effect == effects::MANHOLE_BODY && monster {
                    self.effects.sound_of(table, effect, at, Instant::now());
                    continue;
                }
                self.effects.play(gpu, grf, table, effect, effects::Target::Status(key, status), at, Instant::now());
            }
        }
    }

    /// Plays an effect at a cell.
    pub(crate) fn play_effect_at(&mut self, gpu: &Gpu, grf: &Grf, table: &effects::Table, effect: u32, cell: [u16; 2]) {
        let at = self.world.cell_position(cell.map(f32::from));
        self.effects.play(gpu, grf, table, effect, effects::Target::Ground, at, Instant::now());
    }

    /// Alt+G and the menu's guild button: the guild window shut, or open (on its last tab, at its last place) with its
    /// pages asked for.
    pub(crate) fn toggle_guild_window(&mut self) {
        if self.guild_window.frame.open {
            self.guild_window.frame.open = false;
            return;
        }
        self.guild_window.open(screen());
        self.raise(Panel::Guild);
        self.ask_guild_pages();
    }

    /// What opening the guild window's tab asks for: which tabs open first, until the server has said, then the tab's
    /// pages (`guild::tab_pages`).
    pub(crate) fn ask_guild_pages(&mut self) {
        let Some(guild) = &self.guild else { return };
        let pages = guild::tab_pages(self.guild_window.tab, guild.info.as_ref().is_some_and(|info| !info.master.is_empty()));
        if self.guild_window.menu == guild::MENU_UNKNOWN {
            let _ = self.session.guild_menu();
        }
        for page in pages {
            let _ = self.session.guild_page(page);
        }
    }

    /// A party member online on our map, seen standing or moving: their minimap dot (and their guild dot, if they
    /// have one) goes to the cell at once, not only on the server's once-a-second update.
    pub(crate) fn follow_dot(&mut self, account: u32, cell: [u16; 2]) {
        let cell = cell.map(i32::from);
        let Some(member) = self.party.as_mut().and_then(|party| party.member(account)).filter(|member| party::is_here(member, &self.map)) else { return };
        member.cell = Some(cell);
        if let Some(place) = self.guild_places.get_mut(&account) {
            *place = cell;
        }
    }

    /// Asks for a guild's emblem unless that version is here or asked for already.
    pub(crate) fn want_emblem(&mut self, guild: u32, version: u32) {
        if guild == 0 || version == 0 {
            return;
        }
        let known = self.emblems.entry(guild).or_insert((0, None));
        if known.0 != version {
            known.0 = version;
            let _ = self.session.guild_emblem(guild);
            // Some servers keep emblems on their web server instead: ask there too, off the frame.
            let (address, auth) = self.booking_web.clone();
            let answers = self.web_emblems.0.clone();
            std::thread::spawn(move || {
                let _ = answers.send((guild, version, guild::download_emblem(&address, &auth, guild)));
            });
        }
    }

    /// Uploads the master's picked emblem file: refused with a box if it isn't a 24 x 24 BMP or GIF, or while one is on
    /// its way; nothing if it can't be read.
    pub(crate) fn upload_emblem(&mut self, row: usize) {
        let (Some(guild), Some(name)) = (&self.guild, self.guild_window.emblem_files.get(row)) else { return };
        let Some(kind) = guild::image_type(name) else { return };
        let Ok(file) = std::fs::read(std::path::Path::new(guild::EMBLEM_FOLDER).join(name)) else { return };
        if let Some(refused) = guild::emblem_refusal(&file, kind) {
            self.question_box = Some(BoxQuestion::Notice(refused));
        } else if self.emblem_upload.is_some() {
            self.question_box = Some(BoxQuestion::Notice(guild::UPLOAD_BUSY));
        } else {
            let (address, auth, guild) = (self.booking_web.0.clone(), self.booking_web.1.clone(), guild.id);
            let (answer, answers) = std::sync::mpsc::channel();
            self.emblem_upload = Some(answers);
            std::thread::spawn(move || answer.send(guild::upload_emblem(&address, &auth, guild, file, kind)));
        }
    }

    /// The upload's answer: a new version goes to the map server, which passes it to the guild (and the emblem comes
    /// back down as any other guild's does); busy asks to try again later.
    pub(crate) fn poll_emblem_upload(&mut self) {
        let Some(answer) = self.emblem_upload.as_ref().map(std::sync::mpsc::Receiver::try_recv) else { return };
        match answer {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Ok(guild::Uploaded::Version(version)) => {
                if let Some(guild) = &self.guild {
                    let _ = self.session.add_new_emblem(guild.id, version);
                }
            }
            Ok(guild::Uploaded::Busy) => self.question_box = Some(BoxQuestion::Notice(guild::UPLOAD_BUSY)),
            Ok(guild::Uploaded::Nothing) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
        self.emblem_upload = None;
    }

    /// The emblems the web server sent: each one that's still the version wanted. One it doesn't have (or a server
    /// without one) leaves what the map server sends.
    pub(crate) fn poll_web_emblems(&mut self, gpu: &Gpu) {
        while let Ok((guild, version, file)) = self.web_emblems.1.try_recv() {
            let Some(known) = self.emblems.get_mut(&guild).filter(|known| known.0 == version) else { continue };
            if let Some(image) = file.ok().as_deref().and_then(guild::decode_emblem_file) {
                known.1 = Some(gpu.texture(&image, false));
            }
        }
    }

    /// Sits down, or stands up.
    pub(crate) fn toggle_sit(&mut self) {
        let _ = self.session.act(0, if self.player.sitting { net::ACT_STAND } else { net::ACT_SIT });
    }

    /// Sends what's typed: whispered when the name box has a name, to the party with a leading % (or `party`, Ctrl
    /// held). Returns a message to show when it can't.
    /// What a chat window action asks to show: a red line in the chat, or a notice box.
    pub(crate) fn chat_said(&mut self, said: Option<chat::Said>, messages: &[String]) {
        match said {
            Some(chat::Said::Line(id)) => self.chat_line(messages.get(id).cloned().unwrap_or_default(), CHAT_ERROR),
            Some(chat::Said::Notice(id)) => self.question_box = Some(BoxQuestion::Notice(id)),
            None => {}
        }
    }

    pub(crate) fn send_chat(&mut self, party: bool, guild: bool, messages: &[String], graphics: &mut options::GraphicsSettings) -> Option<usize> {
        let typed = std::mem::take(&mut self.chat.input);
        if typed.is_empty() {
            return None;
        }
        self.chat.sent(&typed);
        // A line of only spaces is text, and goes as it is. A / line's first word is matched whatever its case.
        let text = chat::lower_command(if typed.trim().is_empty() { typed.as_str() } else { typed.trim() });
        let text = text.as_str();
        if crate::autohunt::command(self, text) {
            return None;
        }
        // In the MCP tab a line is for the agent, except a / command, which is the game's as everywhere.
        if self.chat.on_mcp_tab() && crate::mcp::for_agent(text) {
            crate::mcp::typed(self, text);
            return None;
        }
        let to = self.chat.whisper.trim().to_owned();
        match chat::goes(text, &to, self.battle.chat) {
            chat::Goes::Whisper => {
                self.whisper(&to, text);
                self.chat.note_recent(&to);
                return None;
            }
            chat::Goes::Team => {
                let _ = self.session.battle_chat(&self.me.name, text);
                return None;
            }
            chat::Goes::Chat => {
                // The send-to group, the `%` / `$` in front and Ctrl / Alt pick where it goes.
                let member = [self.party.is_some(), self.guild.is_some(), self.clan.is_some()];
                let _ = match chat::route(self.chat.send_to, text, party, guild, member) {
                    Some((chat::Route::Public, text)) => self.session.chat(&self.me.name, text),
                    Some((chat::Route::Party, text)) => self.session.party_chat(&self.me.name, text),
                    Some((chat::Route::Guild, text)) => self.session.guild_chat(&self.me.name, text),
                    Some((chat::Route::Clan, text)) => self.session.clan_chat(&self.me.name, text),
                    None => Ok(()),
                };
                return None;
            }
            chat::Goes::Command => {}
        }
        // /! /? /ho and the rest show an emotion, by the first word (asked before the other commands, as in the game).
        if let Some(kind) = emotion::by_command(text, messages) {
            self.emote(kind);
            return None;
        }
        if let Some(command) = chat::command(text) {
            self.client_command(command, messages, graphics);
            return None;
        }
        // /sit, /stand and their Korean names: sit down or stand up, as Insert does.
        if chat::SIT_COMMANDS.contains(&chat::first_word(text)) {
            self.toggle_sit();
            return None;
        }
        // /hi [text]: "(Hi) text" whispered to every friend, "*^_^*" when nothing follows.
        if chat::first_word(text) == "/hi" {
            let greeting = format!("(Hi) {}", chat::rest(text, "/hi").unwrap_or("*^_^*"));
            // ponytail: the one sent-whisper slot ends on the last friend, so each answer echoes that one.
            for friend in self.friends.iter().map(|friend| friend.name.clone()).collect::<Vec<_>>() {
                self.whisper(&friend, &greeting);
            }
            self.chat_line(format!("[ To Friends ] : {greeting}"), [255, 255, 30]);
            return None;
        }
        // /gc (/guildchat) and some text: to the guild.
        if let Some(message) = chat::rest(text, "/gc").or_else(|| chat::rest(text, "/guildchat")) {
            let _ = self.session.guild_chat(&self.me.name, message);
            return None;
        }
        // /guildinvite and a name: only in a guild with the right to invite; a name of 24 bytes or more is refused (531).
        // ponytail: alone it does nothing.
        if let Some(command) = ["/guildinvite", "/길드초대", "/rlfemcheo"].into_iter().find(|command| chat::first_word(text) == *command) {
            let name = chat::rest(text, command).unwrap_or_default();
            if !name.is_empty() && self.guild.as_ref().is_some_and(guild::Guild::can_invite) {
                if !party::name_fits(name) {
                    self.question_box = Some(BoxQuestion::Notice(guild_companion::NAME_TOO_LONG));
                } else if self.session.invite_to_guild(name).is_ok() {
                    let line = rustnarok_client::messages::fill(messages.get(GUILD_CHOICE).map_or("", String::as_str), &[&name]);
                    self.chat_line(line, [0x00, 0xFF, 0xFF]);
                }
            }
            return None;
        }
        // The client's party commands (messages 138-140).
        if let Some(command) = party::command(text) {
            match command {
                party::Command::Organize(name) => self.organize(name, messages),
                party::Command::Invite("") => {}
                party::Command::Invite(name) => self.invite_to_party(name, messages),
                party::Command::Leave => self.leave_checked(messages),
                party::Command::Refuse(refuse) => drop(self.session.refuse_parties(refuse)),
                party::Command::Expel(name) => {
                    let member = self.party.as_ref().and_then(|party| party.members.iter().find(|member| member.info.name == name));
                    if let Some(member) = member {
                        let _ = self.session.expel_from_party(member.info.account, &member.info.name);
                    }
                }
            }
            return None;
        }
        if let Some(name) = chat::one_word(text, &["/guild"]) {
            let _ = self.session.make_guild(self.me.id, name.trim_matches('"'));
            return None;
        }
        // The guild's name is the key; rathena does nothing for a wrong one.
        // ponytail: /breakguild takes the disband window's name check.
        if let Some(name) = chat::one_word(text, &["/breakguild"]) {
            match guild_companion::check_disband(name.trim_matches('"'), self.guild.as_ref().map_or("", |guild| guild.name.as_str())) {
                guild_companion::Checked::Send(name) => drop(self.session.disband_guild(&name)),
                guild_companion::Checked::Box(message) => self.question_box = Some(BoxQuestion::Notice(message)),
                guild_companion::Checked::Line(..) => {}
            }
            return None;
        }
        // ponytail: /cl sends to the clan until the chat window has the send-to choice (messages 85, 86, 437, 2361).
        if let Some(message) = chat::rest(text, "/cl").or_else(|| chat::rest(text, "/clanchat")) {
            let _ = self.session.clan_chat(&self.me.name, message);
            return None;
        }
        // /deal and a name (one word) asks a player in sight for a deal; no one of that name: nothing happens.
        if let Some(name) = chat::one_word(text, &["/deal", "/거래", "/교환", "/rjfo", "/ryghks", "/ㅇㄷ미"]) {
            self.ask_trade(name);
            return None;
        }
        // A / line nothing above knows: "Invalid Command", and nothing goes out (not as chat, not as a whisper).
        self.chat_line(messages.get(INVALID_COMMAND).cloned().unwrap_or_default(), CHAT_BROADCAST);
        None
    }

    /// `/ex name` or `/in name`, also the player menu's Block / Unblock Chat: the client's list changes at once and the
    /// server is asked; its answer prints after the name kept here. A name over 24 bytes is ignored.
    pub(crate) fn set_whisper(&mut self, name: &str, allow: bool) {
        let Some(name) = whisper::block_name(name) else { return };
        if allow {
            self.blocked.remove(name);
        } else {
            self.blocked.insert(name.to_owned());
        }
        let _ = self.session.set_whisper(name, allow);
        self.whisper_named = name.to_owned();
    }

    /// Whether `name` is in the friend list.
    fn is_friend(&self, name: &str) -> bool {
        self.friends.iter().any(|friend| friend.name.eq_ignore_ascii_case(name))
    }

    /// Who `name` is to the player (a friend, else a guild member) and their character's C-Code, from the friend, guild
    /// or party list, else their unit in sight (`account`, or by name when it's 0).
    // ponytail: rathena gives a whisper's sender as their account, not their character, so the code comes from what
    // the client already knows of them; someone out of sight and in none of the lists has none.
    pub(crate) fn whisper_partner(&self, name: &str, account: u32) -> whisper::Partner {
        let named = |other: &str| other.eq_ignore_ascii_case(name);
        let friend = self.friends.iter().find(|friend| named(&friend.name)).map(|friend| friend.character);
        let member = self.guild.as_ref().and_then(|guild| guild.members.iter().find(|member| named(&member.name))).map(|member| member.character);
        let seen = self
            .party
            .as_ref()
            .and_then(|party| party.members.iter().find(|member| named(&member.info.name)))
            .map(|member| member.info.character)
            .or_else(|| self.units.iter().find(|&(&id, actor)| id == account || named(&actor.name)).map(|(_, actor)| actor.character));
        whisper::partner(friend, member, seen)
    }

    /// A whisper line, in or out, offered to `name`'s 1:1 window (`whisper::route`). A window made for it joins the
    /// name to the whisper list when the strangers box is on.
    fn route_whisper(&mut self, name: &str, line: whisper::Line, partner: &whisper::Partner, kind: chat::Kind) -> whisper::Offer {
        let opens = self.whisper_open.opens(self.is_friend(name));
        let offer = whisper::route(&mut self.talks, &mut self.chat, name, line, partner, opens, kind);
        if offer.opened {
            if self.whisper_open.strangers && !name.eq_ignore_ascii_case(&self.me.name) {
                self.chat.note_recent(name);
            }
            self.sync_esc();
        }
        offer
    }

    /// An incoming whisper: its 1:1 window takes it when one is open or the setup opens one; else a chat line, which
    /// shows the chat. An administrator's is in the announcement bar too (`whisper::bar_line`). One away reply either
    /// way. Returns whether a window opened.
    /// The chat line says who sent it (`whisper::received_line`); `sender` is their account, or 0.
    pub(crate) fn receive_whisper(&mut self, from: String, text: String, admin: bool, sender: u32, messages: &[String]) -> bool {
        let partner = self.whisper_partner(&from, sender);
        let shown = whisper::received_line(&from, &text, &partner, admin);
        let line = whisper::Line { talk: format!("{from} : {text}"), own: false, shown: shown.clone(), record: whisper::received_record(&from, &text) };
        let offer = self.route_whisper(&from, line, &partner, whisper::received_kind(admin));
        if !offer.taken {
            self.chat.whispered_by(&from);
        }
        if let Some(bar) = whisper::bar_line(admin, offer.taken, &from, &text, &shown, &self.me.name) {
            self.announcements.push_chat_line(bar, control::now());
        }
        if let Some(reply) = self.away.reply(&text, messages.get(whisper::AUTOMATED).map_or("", String::as_str)) {
            self.whisper(&from, &reply);
        }
        offer.opened
    }

    /// The server's result for the last whisper sent: on success our line "MyName : text" goes to that 1:1 window (which
    /// may open for it, as for a received one) or is the chat's echo; else why it failed. Returns whether a window opened.
    pub(crate) fn whisper_result(&mut self, result: u8, messages: &[String]) -> bool {
        let line = self.whispered.result_line(result, messages);
        if result != 0 {
            self.chat_line_kind(line, WHISPER_COLOR, chat::Kind::Whisper);
            return false;
        }
        let whisper::Sent { to, text } = self.whispered.clone();
        let partner = self.whisper_partner(&to, 0);
        let line = whisper::Line { talk: format!("{} : {text}", self.me.name), own: true, shown: whisper::echo_line(&to, &text, &partner), record: line };
        self.route_whisper(&to, line, &partner, chat::Kind::Whisper).opened
    }

    /// Whispers `text` to `to`; the server's result echoes it (`whispered`).
    fn whisper(&mut self, to: &str, text: &str) {
        let _ = self.session.whisper(to, text);
        self.whispered = whisper::Sent { to: to.to_owned(), text: text.to_owned() };
    }

    /// Typing in a 1:1 window whispers that partner, the same packet as the chat's name box; the line shows when the
    /// server says it arrived.
    /// `/q` closes the window and `/savechat` saves its log; any other `/` command comes back, to run as if typed in the
    /// chat.
    pub(crate) fn send_focused_talk(&mut self) -> Option<String> {
        let (partner, text) = self.talks.take_input()?;
        match whisper::talk_line(&text) {
            whisper::TalkLine::Whisper(text) => {
                self.whisper(&partner, text);
                self.chat.note_recent(&partner);
            }
            whisper::TalkLine::Close => {
                self.talks.close(&partner);
                self.sync_esc();
            }
            whisper::TalkLine::Save => self.save_talk(&partner),
            whisper::TalkLine::Command(command) => return Some(command.to_owned()),
        }
        None
    }

    /// A 1:1 window's log, saved to the Whisper folder: "<file> is Saved." as /savechat says it.
    pub(crate) fn save_talk(&mut self, partner: &str) {
        let lines = self.talks.log_of(partner);
        match whisper::save_log(std::path::Path::new(whisper::SAVE_FOLDER), partner, &lines) {
            Ok(path) => self.chat_line(format!("{} is Saved.", path.display()), [0, 255, 0]),
            Err(error) => eprintln!("1:1 chat not saved: {error}"),
        }
    }

    /// The right-click menu on 1:1 window `index` (brought to the front), at the pointer + 1: Save Chat as Text File, and
    /// Register as a Friend while the partner isn't one.
    pub(crate) fn talk_menu(&mut self, index: usize, cursor: [f32; 2], messages: &[String], font: &Font) {
        self.talks.raise(index);
        let Some(partner) = self.talks.front().map(str::to_owned) else { return };
        let label = |id: usize| messages.get(id).cloned().unwrap_or_default();
        let mut choices = vec![Some((label(whisper::SAVE_MESSAGE), Choice::TalkSave))];
        if !self.is_friend(&partner) {
            choices.push(Some((label(whisper::FRIEND_MESSAGE), Choice::TalkFriend)));
        }
        self.menu = Some(menu::Menu::new(offset(cursor, [1.0, 1.0]), choices, font));
    }

    pub(crate) fn open_friend_setup(&mut self) {
        if self.friend_setup.take().is_some() {
            self.sync_esc();
            return;
        }
        self.friend_setup = Some(whisper::FriendSetup::new(self.whisper_open, screen()));
        self.sync_esc();
    }

    pub(crate) fn apply_whisper_open(&mut self, settings: whisper::OpenSettings) {
        self.whisper_open = settings;
        // A driven client (a scenario) doesn't keep the boxes, so the next run still starts with the defaults.
        if !control::driven() {
            settings.save();
        }
    }

    /// `/am`: the away message on, its box open with the message; or off, with a line.
    pub(crate) fn toggle_away(&mut self, messages: &[String]) {
        self.away.on = !self.away.on;
        if self.away.on {
            self.away_prompt = Some(whisper::AwayPrompt::new(self.away.message.clone()));
        } else {
            self.away_prompt = None;
            self.chat_line(messages.get(whisper::AWAY_OFF).cloned().unwrap_or_default(), OPTION_LINE);
        }
        self.sync_esc();
    }

    /// OK on the away box: the message is what it holds.
    pub(crate) fn finish_away(&mut self, text: &str, messages: &[String]) {
        self.away_prompt = None;
        self.away.message = text.to_owned();
        self.chat_line(messages.get(whisper::AWAY_SET).cloned().unwrap_or_default(), OPTION_LINE);
        self.sync_esc();
    }

    /// A click on a whisper window, the friend setup, the block list or the away box.
    pub(crate) fn whisper_click(&mut self, cursor: [f32; 2], ok: [f32; 2], messages: &[String]) -> bool {
        if let Some(hit) = self.away_prompt.as_ref().and_then(|prompt| prompt.hit(cursor, ok)) {
            if hit == whisper::AwayHit::Ok {
                let text = self.away_prompt.take().map(|prompt| prompt.typed).unwrap_or_default();
                self.finish_away(&text, messages);
            }
            return true;
        }
        if let Some((index, hit)) = self.talks.hit(cursor) {
            if self.talks.click(index, hit) {
                self.sync_esc();
            }
            return true;
        }
        if let Some(hit) = self.friend_setup.as_ref().and_then(|setup| setup.hit(cursor)) {
            match hit {
                whisper::SetupHit::Title(TitleHit::Title) => {
                    if let Some(setup) = &mut self.friend_setup {
                        setup.frame.start_drag(cursor);
                    }
                }
                whisper::SetupHit::Title(title) => {
                    let close = title == TitleHit::Close;
                    if let Some(setup) = &mut self.friend_setup {
                        setup.frame.click_title(title);
                        if close || !setup.frame.open {
                            self.friend_setup = None;
                            self.sync_esc();
                        }
                    }
                }
                other => {
                    let changed = self.friend_setup.as_mut().and_then(|setup| setup.click(other));
                    if let Some(whisper::SetupClick::Changed(settings)) = changed {
                        self.apply_whisper_open(settings);
                    }
                }
            }
            return true;
        }
        false
    }

    /// An option command's line: the chat window shown, the option's on or off line in the option colour.
    fn option_said(&mut self, messages: &[String], name: &str, on: bool) {
        self.chat.hidden = false;
        self.chat_line(chat::option_text(messages, name, on), OPTION_LINE);
    }

    /// Answers a chat command the client handles itself; replies from the server come back as map events.
    pub(crate) fn client_command(&mut self, command: chat::Command, messages: &[String], graphics: &mut options::GraphicsSettings) {
        let message = |id: usize| messages.get(id).cloned().unwrap_or_default();
        let _ = match command {
            // /help: the data's help lines (the message table's short list when it has none), the window shown.
            chat::Command::Help => {
                self.chat.hidden = false;
                let lines = if self.help.is_empty() { std::iter::once(HELP_TITLE).chain(HELP_LINES).map(message).collect() } else { self.help.clone() };
                for line in lines {
                    self.chat_line(line, HELP_LINE);
                }
                Ok(())
            }
            chat::Command::EmotionHelp => {
                self.chat.hidden = false;
                for id in chat::emotion_help() {
                    self.chat_line(message(id), HELP_LINE);
                }
                Ok(())
            }
            chat::Command::Who => self.session.user_count(),
            chat::Command::Memo => self.session.remember_warp_point(),
            chat::Command::Ranking(kind) => self.session.ask_ranking(kind),
            chat::Command::BattleChat => {
                let id = self.battle.toggle_chat();
                self.chat_line(message(id), CHAT_ITEM);
                Ok(())
            }
            // On leaves the line open with an empty box; off opens it. The window shows either way.
            chat::Command::BattleMode => {
                let id = self.chat_mode.toggle();
                self.chat_mode.save();
                self.chat.hidden = false;
                self.chat.mode_icon = self.chat_mode.icon();
                self.chat_line(message(id), [255, 255, 100]);
                Ok(())
            }
            // The game's /goldpc prints nothing, and does nothing before the server's first count made the box.
            chat::Command::GoldPc => {
                if let Some(window) = &mut self.gold_pc {
                    self.show_gold_pc = !self.show_gold_pc;
                    window.shown = self.show_gold_pc;
                    if let Some(path) = settings_path("goldpc") {
                        let _ = path
                            .parent()
                            .map_or(Ok(()), std::fs::create_dir_all)
                            .and_then(|()| std::fs::write(path, if self.show_gold_pc { "1" } else { "0" }));
                    }
                }
                Ok(())
            }
            chat::Command::DressRoom => {
                self.open_dressroom();
                Ok(())
            }
            chat::Command::ShowEquipment => self.session.show_equipment(!self.equipment.shown),
            chat::Command::RaiseStat { stat, amount } => self.session.raise_stat(stat, amount),
            chat::Command::RaiseTrait { stat, amount } => self.session.raise_trait(stat, amount),
            chat::Command::Miss
            | chat::Command::StateInfo
            | chat::Command::MinimapButtons
            | chat::Command::MonsterHp
            | chat::Command::QuickSpell
            | chat::Command::QuickWheel
            | chat::Command::WindowDocking
            | chat::Command::ShowName => {
                let (name, on) = match command {
                    chat::Command::Miss => ("miss", &mut self.show_miss),
                    chat::Command::StateInfo => ("stateinfo", &mut self.state_info),
                    chat::Command::MinimapButtons => ("minimap", &mut self.minimap_buttons),
                    chat::Command::QuickSpell => ("q1", &mut self.quick_spell),
                    chat::Command::QuickWheel => ("q2", &mut self.quick_wheel),
                    chat::Command::WindowDocking => ("window", &mut self.window_docking),
                    chat::Command::ShowName => ("showname", &mut self.show_name),
                    _ => ("monsterhp", &mut self.monster_bars),
                };
                *on = !*on;
                let on = *on;
                save_switch(name, on);
                self.option_said(messages, name, on);
                Ok(())
            }
            chat::Command::Bundle(names) => {
                for each in names.iter().filter_map(|name| chat::command(name)) {
                    self.client_command(each, messages, graphics);
                }
                Ok(())
            }
            // /cashshop shows or hides the cash shop button, saying nothing; with no button (new_event) it does nothing.
            chat::Command::CashShop => {
                if cashshop::has_button(&map_key(&self.map)) {
                    self.cashshop_button = !self.cashshop_button;
                    save_switch("cashshop", self.cashshop_button);
                }
                Ok(())
            }
            // The battleground queue; while queued, how many wait is asked again.
            chat::Command::BattleQueue => {
                self.queue_window.frame.toggle();
                if self.queue_window.frame.open
                    && let Some((name, _)) = &self.queued
                {
                    let _ = self.session.ask_queue_number(name);
                }
                Ok(())
            }
            chat::Command::Camera => {
                self.camera_snap = !self.camera_snap;
                if let Some(path) = settings_path("camerasnap") {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if self.camera_snap { "1" } else { "0" }));
                }
                self.option_said(messages, "camera", self.camera_snap);
                Ok(())
            }
            chat::Command::Zoom => {
                let on = !self.camera_goal.zoom_out;
                if let Some(path) = settings_path("zoomout") {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if on { "1" } else { "0" }));
                }
                self.camera_goal.zoom_out = on;
                let distance = self.camera_goal.distance();
                self.camera_goal.set_distance(distance);
                self.option_said(messages, "zoom", on);
                Ok(())
            }
            chat::Command::NoCtrl => {
                self.no_ctrl = !self.no_ctrl;
                if let Some(path) = settings_path("noctrl") {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if self.no_ctrl { "1" } else { "0" }));
                }
                self.option_said(messages, "noctrl", self.no_ctrl);
                Ok(())
            }
            chat::Command::SkillFail => {
                self.skill_fail = !self.skill_fail;
                if let Some(path) = settings_path("skillfail") {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if self.skill_fail { "1" } else { "0" }));
                }
                self.option_said(messages, "skillfail", self.skill_fail);
                Ok(())
            }
            chat::Command::NoTrade => {
                self.no_trade = !self.no_trade;
                self.option_said(messages, "notrade", self.no_trade);
                Ok(())
            }
            chat::Command::Emblem => {
                self.show_emblems = !self.show_emblems;
                if let Some(path) = settings_path("emblem") {
                    let _ =
                        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if self.show_emblems { "1" } else { "0" }));
                }
                self.option_said(messages, "emblem", self.show_emblems);
                Ok(())
            }
            chat::Command::Shopping => {
                self.shopping = !self.shopping;
                self.option_said(messages, "shopping", self.shopping);
                Ok(())
            }
            chat::Command::NoShift => {
                self.no_shift = !self.no_shift;
                if let Some(path) = settings_path("noshift") {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if self.no_shift { "1" } else { "0" }));
                }
                self.option_said(messages, "noshift", self.no_shift);
                Ok(())
            }
            chat::Command::NoTalk | chat::Command::NoGuildTalk => {
                let (name, on) = match command {
                    chat::Command::NoTalk => ("notalkmsg", &mut self.no_talk),
                    _ => ("notalkmsg2", &mut self.no_guild_talk),
                };
                *on = !*on;
                let on = *on;
                if let Some(path) = settings_path(name) {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if on { "1" } else { "0" }));
                }
                self.option_said(messages, name, on);
                Ok(())
            }
            // /savechat: "<file> is Saved." in green for each tab written.
            chat::Command::SaveChat => {
                for path in self.chat.save_logs(std::path::Path::new(chat::SAVE_FOLDER), messages) {
                    self.chat_line(format!("{} is Saved.", path.display()), [0, 255, 0]);
                }
                Ok(())
            }
            chat::Command::LoginOut => {
                let (name, on) = ("loginout", &mut self.login_notices);
                *on = !*on;
                let on = *on;
                if let Some(path) = settings_path(name) {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if on { "1" } else { "0" }));
                }
                self.option_said(messages, name, on);
                Ok(())
            }
            chat::Command::Snap | chat::Command::ItemSnap | chat::Command::SkillSnap => {
                let (name, on) = match command {
                    chat::Command::Snap => ("snap", &mut self.snaps.snap),
                    chat::Command::ItemSnap => ("itemsnap", &mut self.snaps.item),
                    _ => ("skillsnap", &mut self.snaps.skill),
                };
                *on = !*on;
                let on = *on;
                if let Some(path) = settings_path(name) {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, if on { "1" } else { "0" }));
                }
                self.option_said(messages, name, on);
                Ok(())
            }
            chat::Command::Where => {
                self.chat.hidden = false;
                let line = chat::where_line(&self.map_title, &map_key(&self.map), self.player.cell);
                self.chat_line(line, OPTION_LINE);
                Ok(())
            }
            chat::Command::Whispers { name, allow } => {
                self.set_whisper(&name, allow);
                Ok(())
            }
            chat::Command::BlockList => self.session.whisper_list(),
            // /q leaves the room we're in (its window closes when the server says so); outside one it does nothing.
            chat::Command::LeaveRoom if self.room.is_some() => self.session.leave_chat_room(),
            chat::Command::LeaveRoom => Ok(()),
            // /chat: box 587 while our shop is open; with the vending setup open it only asks to close the shop
            // (0x012e); else the room maker opens.
            chat::Command::MakeRoom if self.my_shop.is_some() => {
                self.question_box = Some(BoxQuestion::Notice(chatroom::VENDING));
                Ok(())
            }
            chat::Command::MakeRoom if self.vend_setup.is_some() => self.session.close_shop(),
            chat::Command::MakeRoom => {
                self.room_make = Some(chatroom::Make::default());
                Ok(())
            }
            chat::Command::Away => {
                self.toggle_away(messages);
                Ok(())
            }
            // /inall empties the client's list too.
            chat::Command::AllWhispers { allow } => {
                if allow {
                    self.blocked.clear();
                }
                self.session.set_whisper_all(allow)
            }
            chat::Command::Effect => {
                graphics.effects_on = !graphics.effects_on;
                self.option_said(messages, "effect", graphics.effects_on);
                Ok(())
            }
            chat::Command::Quake => {
                graphics.quake = !graphics.quake;
                self.option_said(messages, "quake", graphics.quake);
                Ok(())
            }
            chat::Command::MinEffect => {
                graphics.min_effect = !graphics.min_effect;
                self.option_said(messages, "mineffect", graphics.min_effect);
                Ok(())
            }
            chat::Command::Fog => {
                graphics.fog = !graphics.fog;
                self.option_said(messages, "fog", graphics.fog);
                Ok(())
            }
            chat::Command::Mable => {
                graphics.mable = !graphics.mable;
                self.option_said(messages, "mable", graphics.mable);
                Ok(())
            }
            // /aura: the max-level aura in full or simplified (its motes only); not while /aura2 has it off.
            chat::Command::Aura => {
                graphics.aura = !graphics.aura;
                let line = match (graphics.aura_off, graphics.aura) {
                    (true, _) => AURA_OFF_FIRST,
                    (false, true) => SIMPLIFIED_AURA_OFF,
                    (false, false) => SIMPLIFIED_AURA_ON,
                };
                self.chat_line(message(line), [255, 255, 100]);
                Ok(())
            }
            // /aura2: no max-level aura at all.
            chat::Command::AuraOff => {
                graphics.aura_off = !graphics.aura_off;
                self.option_said(messages, "aura2", !graphics.aura_off);
                Ok(())
            }
            chat::Command::Achievements => {
                self.achievement_window.frame.toggle();
                Ok(())
            }
            chat::Command::EmotionList => {
                self.toggle_emotion_list();
                Ok(())
            }
        };
    }

    /// An emotion list click: `command` replaces the text of the macro box being typed in while the macro window is
    /// open (nothing when none is), else the chat line's, which takes the caret.
    pub(crate) fn put_command(&mut self, command: &str) {
        if let Some(window) = &mut self.macro_window {
            window.put(command);
            return;
        }
        if !self.chat_mode.chat_line_open() {
            self.chat_mode.toggle_line();
        }
        self.chat.put_input(command);
    }

    /// Sends an emotion (the die rolled), unless one went out too recently (`emotion::may_send`).
    pub(crate) fn emote(&mut self, kind: u8) {
        let now = Instant::now();
        if emotion::may_send(self.emotion_sent, now) {
            self.emotion_sent = Some(now);
            let _ = self.session.emote(emotion::rolled(kind, crate::effects::pick(0, 5)));
        }
    }

    pub(crate) fn toggle_emotion_list(&mut self) {
        self.emotion_list = if self.emotion_list.is_some() { None } else { Some(emotion_list::List::new(self.window_places[0])) };
        if self.emotion_list.is_some() {
            escape::touch(&mut self.esc_order, escape::WindowId::EmotionList);
        } else {
            escape::remove(&mut self.esc_order, escape::WindowId::EmotionList);
        }
    }

    /// Opens the macro window, or closes it keeping what was typed.
    pub(crate) fn toggle_macro_window(&mut self) {
        if self.close_macro_window() {
            escape::remove(&mut self.esc_order, escape::WindowId::Macros);
        } else {
            self.macro_window = Some(macros::Window::new(&self.macro_lines, self.window_places[1]));
            escape::touch(&mut self.esc_order, escape::WindowId::Macros);
        }
    }

    /// Every close of the macro window (its button, Alt+M, Esc, closing all) keeps its boxes and saves. False when it
    /// wasn't open.
    pub(crate) fn close_macro_window(&mut self) -> bool {
        let Some(window) = self.macro_window.take() else { return false };
        window.store(&mut self.macro_lines);
        macros::save(macros::path().as_deref(), &self.macro_lines);
        true
    }

    /// A text box has the caret. The chat line does while it is open, and so does a window's field while it is typed in.
    pub(crate) fn text_box_focused(&self) -> bool {
        // Battle mode off: the line is always open, so letters stay out of the shortcut layer.
        self.window_text_focused() || self.chat_mode.chat_line_open()
    }

    /// A text box in a window has the caret, not the chat line.
    pub(crate) fn window_text_focused(&self) -> bool {
        self.dialog.as_ref().is_some_and(|dialog| dialog.input.is_some())
            || self.amount.is_some()
            || self.vend_setup.as_ref().is_some_and(vend::Setup::typing)
            || self.buying_setup.as_ref().is_some_and(|setup| setup.focus.is_some())
            || self.mail.typing()
            || self.macro_window.as_ref().is_some_and(|window| window.editing.is_some())
            || self.room_make.is_some()
            || self.room_password.is_some()
            || self.room.is_some()
            || self.cashshop.as_ref().is_some_and(|shop| shop.typing)
            || self.bank.as_ref().is_some_and(|bank| bank.typing)
            || self.trade.as_ref().is_some_and(|trade| trade.typing)
            || self.booking.as_ref().is_some_and(|window| window.focus.is_some())
            || self.party_dialog.as_ref().is_some_and(|dialog| dialog.typing)
            || self.reason_box.is_some()
            || self.guild_companion.typing()
            || self.guild_window.typing.is_some()
            || self.storage.typing
            || self.pet_window.typing
            || self.homunculus_window.typing
            || self.quest_window.typing
            || self.catalog.as_ref().is_some_and(|catalog| catalog.focus.is_some())
            || self.talks.typing()
            || self.away_prompt.is_some()
            || self.minimap_window.naming()
    }

    /// Opens the memorial window and puts it first for Esc.
    pub(crate) fn show_memorial(&mut self) {
        self.memorial.frame.open = true;
        self.memorial.frame.minimized = false;
        escape::touch(&mut self.esc_order, escape::WindowId::Memorial);
    }

    /// The instance is gone: the window and its question go with it.
    pub(crate) fn end_memorial(&mut self) {
        self.memorial.instance = None;
        self.memorial.frame.open = false;
        self.memorial_asked = false;
        escape::remove(&mut self.esc_order, escape::WindowId::Memorial);
        escape::remove(&mut self.esc_order, escape::WindowId::MemorialAsked);
    }

    /// F11 ("Close Tabs"), by its stage (`front::CloseTabs`): the basic close, or what Esc can close closed each as Esc
    /// closes it, or the whole interface hidden or shown again.
    pub(crate) fn close_tabs(&mut self) {
        // A Buy / Sell box hidden behind its shop isn't closed this way.
        let closable: Vec<(escape::WindowId, Top)> =
            self.esc_open().into_iter().filter(|&id| id != escape::WindowId::DealChoice || self.deal_choice.is_some()).map(|id| (id, drawn_as(id))).collect();
        let step = self.close_tabs.press(self.front.windows(), &closable);
        for id in step.close {
            self.close_esc(id);
        }
        if step.basic {
            self.close_windows();
        }
    }

    /// F11's basic close: the player's own windows and the hotbar. The storage stays (its lists close), and so does a
    /// talk with an NPC.
    pub(crate) fn close_windows(&mut self) {
        self.package_pick = None;
        // The mailbox is closed the way its close button closes it: the server is told.
        if self.mail.list.frame.open {
            let _ = self.session.close_mailbox();
        }
        for tab in 0..self.storage.categories.len() {
            if self.storage.categories[tab].frame.open {
                self.storage.close_category(tab);
            }
        }
        self.storage.search_window.frame.open = false;
        for frame in [
            &mut self.hotkeys.frame,
            &mut self.basic_info.frame,
            &mut self.inventory.frame,
            &mut self.equipment.frame,
            &mut self.skill_window.frame,
            &mut self.party_window.frame,
            &mut self.status_window.frame,
            &mut self.guild_window.frame,
            &mut self.clan_window.frame,
            &mut self.cart.frame,
            &mut self.pet_window.frame,
            &mut self.mercenary_window.frame,
            &mut self.mercenary_skill_list.frame,
            &mut self.homunculus_window.frame,
            &mut self.homunculus_skill_list.frame,
            &mut self.quest_window.frame,
            &mut self.achievement_window.frame,
            &mut self.mail.list.frame,
            &mut self.queue_window.frame,
        ] {
            frame.open = false;
        }
        self.basic_info.menu_open = false;
        self.equipment.swapping = false;
        self.close_macro_window();
        self.emotion_list = None;
        self.world_map = None;
        self.minimap_window.close();
        self.settings_window = None;
        self.item_window = None;
        self.card_window = None;
        self.card_view = None;
        self.monster_window = None;
        self.ranking = None;
        self.dressroom = None;
        self.dress_figure = None;
        self.party_dialog = None;
        self.talks = whisper::Talks::default();
        self.friend_setup = None;
        self.escape = None;
        self.room_make = None;
        self.viewing = None;
        self.mail.letter = None;
        self.drop_compose();
        self.bank = None;
        self.close_catalog();
    }

    /// The game settings or shortcut settings window under the pointer.
    pub(crate) fn settings_at(&self, cursor: [f32; 2]) -> bool {
        self.settings_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())
            || self.shortcuts_window.as_ref().is_some_and(|window| window.hit(cursor).is_some())
    }

    /// The mail being written goes, and the server hears it's cancelled: until then rathena keeps the player from
    /// walking (`mail_writing`).
    pub(crate) fn drop_compose(&mut self) {
        if self.mail.compose.take().is_some() {
            let _ = self.session.cancel_mail();
        }
    }

    /// The game menu is up and a click here is its, whatever is under it: all but the settings windows it opened and
    /// the menu button "option", which shuts it.
    pub(crate) fn menu_takes(&self, cursor: [f32; 2]) -> bool {
        self.escape.is_some() && !self.settings_at(cursor) && self.basic_info.hit(cursor) != Some(basic_info::Hit::Menu("option"))
    }

    /// Whether the pointer is over the interface (a window, the chat, a dialog, a chat room or shop sign) rather than
    /// the world.
    pub(crate) fn on_ui(&self, cursor: [f32; 2], message: [f32; 2]) -> bool {
        self.on_window(cursor, message)
            || (self.room.is_none() && self.sign_rects.iter().any(|(rect, ..)| contains([rect[0], rect[1]], [rect[2] - rect[0], rect[3] - rect[1]], cursor)))
    }

    /// Whether the pointer is on a window, or something holds the clicks (a dialog, a menu, a question in the message
    /// box of this size): what covers the world and its signs.
    pub(crate) fn on_window(&self, cursor: [f32; 2], message: [f32; 2]) -> bool {
        // What a press there reaches (`top_at` lists every window once), or what holds every click while it's up,
        // wherever the pointer is.
        self.top_at(cursor, message).is_some() || self.clicks_held() || self.link_at(cursor).is_some()
    }

    /// Something holds every click while it's up, wherever the pointer is: an NPC talk, the Amount box, the Esc or death
    /// box, a menu, the cash shop's question.
    pub(crate) fn clicks_held(&self) -> bool {
        self.talk_blocks() || self.amount.is_some() || self.escape.is_some() || self.menu.is_some() || self.cashshop_buy_asked
    }

    /// Moves an item between the inventory and storage, asking how many when there's more than one.
    pub(crate) fn move_item(&mut self, asked: Asked) {
        let amount = match asked {
            Asked::Store(index) | Asked::Drop(index) | Asked::Trade(index) | Asked::ToCart(index) | Asked::Mail(index) | Asked::Material(index) => {
                self.inventory.get(index).map(|item| item.amount)
            }
            Asked::FromCart(index) | Asked::CartToStore(index) => self.cart.get(index).map(|item| item.amount),
            Asked::Take(index) | Asked::TakeFavorite(index) | Asked::StoreToCart(index) => self.storage.get(index).map(|item| item.amount),
            Asked::Shop(_) | Asked::ShopOut(_) | Asked::Vend(_) | Asked::BuyingPrice(..) | Asked::BuyingAmount(_) | Asked::TalkieBox { .. } => None,
        };
        match amount {
            Some(1) => self.give(asked, 1),
            Some(amount) => self.amount = Some(window::Amount::new(asked, Some(u32::from(amount)))),
            None => {}
        }
    }

    /// The box asking how many (or for a name) is answered.
    pub(crate) fn answer_amount(&mut self, ok: bool, messages: &[String]) {
        let Some(amount) = self.amount.take().filter(|_| ok) else { return };
        let name = amount.typed.trim();
        let _: std::io::Result<()> = match amount.what {
            // The message is in: the box goes where it was aimed (walking there first if need be).
            Asked::TalkieBox { level, cell } => {
                self.talkie_text = Some(name.to_owned());
                self.targeting = Some((TALKIE_BOX, level));
                self.aim_skill(SkillTarget::Cell(cell));
                Ok(())
            }
            Asked::BuyingPrice(index, item_id) => {
                if let Some(setup) = &mut self.buying_setup {
                    setup.set_price(index, item_id, amount.value());
                    self.amount = Some(window::Amount::new(Asked::BuyingAmount(index), None));
                }
                Ok(())
            }
            Asked::BuyingAmount(index) => {
                if let Some(setup) = &mut self.buying_setup {
                    setup.set_amount(index, amount.value().min(u32::from(u16::MAX)) as u16);
                }
                Ok(())
            }
            Asked::Vend(index) => {
                self.put_on_sale(index, amount.value(), messages);
                Ok(())
            }
            Asked::ShopOut(row) => {
                if let Some(shop) = &mut self.shop
                    && amount.value() > 0
                {
                    shop.take_out(row, amount.value());
                }
                Ok(())
            }
            Asked::Shop(row) if amount.value() > 0 => {
                let zeny = self.status.get(&net::STATUS_ZENY).copied().unwrap_or(0).max(0) as u64;
                if let Some(shop) = &mut self.shop
                    && let Some((msg_id, arg)) = {
                        shop.zeny = zeny;
                        shop.add_checked(row, amount.value())
                    }
                {
                    let text = messages.get(msg_id).map_or("", String::as_str);
                    let line = match arg {
                        Some(limit) => rustnarok_client::messages::fill(text, &[&limit]),
                        None => text.to_owned(),
                    };
                    self.chat_line(line, CHAT_ERROR);
                }
                Ok(())
            }
            // None or less into storage or the cart is one.
            what @ (Asked::Store(_) | Asked::ToCart(_) | Asked::StoreToCart(_) | Asked::CartToStore(_)) => {
                self.give(what, amount.value().max(1));
                Ok(())
            }
            what if amount.value() > 0 => {
                self.give(what, amount.value());
                Ok(())
            }
            _ => Ok(()),
        };
    }

    /// Does what was asked with `amount` (no more than there is).
    pub(crate) fn give(&mut self, asked: Asked, amount: u32) {
        let _ = match asked {
            Asked::Shop(row) => {
                if let Some(shop) = &mut self.shop {
                    shop.add(row, amount);
                }
                Ok(())
            }
            Asked::ShopOut(row) => {
                if let Some(shop) = &mut self.shop {
                    shop.take_out(row, amount);
                }
                Ok(())
            }
            Asked::Store(index) => {
                let have = self.inventory.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.put_in_storage(index, amount.min(have))
            }
            Asked::Take(index) => {
                let have = self.storage.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.take_from_storage(index, amount.min(have))
            }
            Asked::TakeFavorite(index) => {
                let have = self.storage.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.take_to_favorites(index, amount.min(have))
            }
            // More than there is drops nothing.
            Asked::Drop(index) => match self.inventory.get(index).map_or(0, |item| u32::from(item.amount)) {
                have if amount > have => Ok(()),
                _ => self.session.drop_item(index, amount as u16),
            },
            Asked::BuyingPrice(..) | Asked::BuyingAmount(_) | Asked::TalkieBox { .. } => Ok(()),
            // Answered in `answer_amount`, which has the messages.
            Asked::Vend(_) => Ok(()),
            Asked::ToCart(index) => {
                let have = self.inventory.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.put_in_cart(index, amount.min(have))
            }
            Asked::FromCart(index) => {
                let have = self.cart.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.take_from_cart(index, amount.min(have))
            }
            Asked::StoreToCart(index) => {
                let have = self.storage.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.storage_to_cart(index, between_one_and(amount, have))
            }
            Asked::CartToStore(index) => {
                let have = self.cart.get(index).map_or(0, |item| u32::from(item.amount));
                self.session.cart_to_storage(index, between_one_and(amount, have))
            }
            // Nothing goes to the server until the window's OK.
            Asked::Material(index) => {
                let have = self.inventory.get(index).map_or(0, |item| item.amount);
                if let Some(window) = &mut self.materials {
                    window.add(index, amount.min(u32::from(have)) as u16, have);
                }
                Ok(())
            }
            Asked::Mail(index) => {
                let have = self.inventory.get(index).map_or(0, |item| item.amount);
                self.session.attach_to_mail(index, (amount.min(u32::from(have))) as u16, true)
            }
            Asked::Trade(index) => {
                let have = self.inventory.get(index).map_or(0, |item| u32::from(item.amount));
                match &mut self.trade {
                    Some(trade) => {
                        trade.pending = Some((index, amount.min(have)));
                        self.session.add_to_trade(index, amount.min(have))
                    }
                    None => Ok(()),
                }
            }
        };
    }

    /// Carries out what a click on the mail windows asks; returns a message (by number) for the chat.
    pub(crate) fn mail_action(&mut self, action: mail::Action) -> Option<usize> {
        let _ = match action {
            mail::Action::Open => self.session.open_mailbox(false),
            mail::Action::Close => self.session.close_mailbox(),
            mail::Action::Refresh => self.session.open_mailbox(true),
            mail::Action::Read(kind, id) => self.session.read_mail(kind, id),
            mail::Action::Write(to) => self.session.start_mail(&to),
            mail::Action::Claim { kind, id, zeny } => self.session.claim_mail(kind, id, zeny),
            mail::Action::Delete(kind, id) => self.session.delete_mail(kind, id),
            mail::Action::Check(name) => self.session.check_receiver(&name),
            mail::Action::Detach(index, amount) => self.session.attach_to_mail(index, amount, false),
            // Sending closes the window written in at once, which tells the server writing is over.
            mail::Action::Send => {
                let Some(compose) = &self.mail.compose else { return None };
                let receiver = compose.receiver.map_or(0, |(character, ..)| character);
                let _ = self.session.send_mail(&compose.to, &self.me.name, &compose.title, &compose.text, compose.zeny(), receiver);
                self.drop_compose();
                Ok(())
            }
            mail::Action::Cancel => self.session.cancel_mail(),
            mail::Action::Say(id) => return Some(id),
        };
        None
    }

    /// An inventory item let go on the deal: it goes in unless the deal is locked, holds it already, is full or still
    /// waits on the last add.
    pub(crate) fn offer(&mut self, index: u16, all: bool) -> Option<usize> {
        let trade = self.trade.as_ref()?;
        if !trade.open_for_items() {
            return None;
        }
        if let Some(refused) = trade.refuse_offer(index) {
            return refused;
        }
        match self.inventory.get(index).map(|item| u32::from(item.amount)) {
            Some(amount) if all => self.give(Asked::Trade(index), amount),
            _ => self.move_item(Asked::Trade(index)),
        }
        None
    }

    /// Alt + right click on an inventory item: the whole stack goes to the first that's open of the storage, a trade
    /// and the cart. A refused trade says why.
    pub(crate) fn quick_move(&mut self, index: u16) -> Option<usize> {
        let amount = u32::from(self.inventory.get(index)?.amount);
        match quick_target(self.storage.frame.open, self.trade.is_some(), self.cart.cart.is_some() && self.cart.frame.open)? {
            // One quick move with the storage at a time, until the server answers.
            QuickTo::Storage if self.quick_moving => {}
            QuickTo::Storage => {
                self.quick_moving = true;
                self.give(Asked::Store(index), amount);
            }
            QuickTo::Trade => return self.offer(index, true),
            QuickTo::Cart => self.give(Asked::ToCart(index), amount),
        }
        None
    }

    /// The room maker's OK: a box for what's missing, else sends and closes at once. What it sends is kept: the room
    /// window opens from it on the server's answer, and Room Setup starts from it.
    pub(crate) fn make_room(&mut self) {
        let Some(make) = &self.room_make else { return };
        if let Some(message) = make.refusal() {
            self.question_box = Some(BoxQuestion::Notice(message));
            return;
        }
        let settings = make.settings();
        let chatroom::Settings { title, password, public, limit } = &settings;
        if !make.editing {
            let _ = self.session.make_chat_room(title, *limit, *public, password);
        } else if self.room.is_some() {
            // The server's ZC_CHANGE_CHATROOM brings the changed sign.
            let _ = self.session.change_chat_room(title, *limit, *public, password);
        }
        self.room_settings = settings;
        self.room_make = None;
    }

    /// A line typed in the room to its picked member: a whisper, as the chat line's name box sends it.
    pub(crate) fn whisper_room_member(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        self.whisper(name, text);
        self.chat.note_recent(name);
    }

    /// Save Chat as Text File in the room's member list: its talk into the Chat folder, and the file's name in the chat.
    pub(crate) fn save_room_talk(&mut self) {
        let Some(room) = &self.room else { return };
        match room.save(&std::env::current_dir().unwrap_or_default().join(chatroom::SAVE_FOLDER)) {
            Ok(path) => self.chat_line(format!("{} is Saved.", path.display()), CHAT_SELF),
            Err(error) => eprintln!("room talk not saved: {error}"),
        }
    }

    /// Alt+C on the room maker.
    pub(crate) fn toggle_room_make(&mut self) {
        let open = self.room_make.as_ref().is_some_and(|make| !make.editing);
        match chatroom::toggle(open, self.room.is_some(), self.vend_setup.is_some() || self.my_shop.is_some()) {
            chatroom::Toggle::Close => self.room_make = None,
            chatroom::Toggle::Nothing => {}
            chatroom::Toggle::Refuse => self.question_box = Some(BoxQuestion::Notice(chatroom::VENDING)),
            chatroom::Toggle::Open => self.room_make = Some(chatroom::Make::default()),
        }
    }

    /// The password box's OK: asks to enter its room with what's typed, and closes it.
    pub(crate) fn enter_with_password(&mut self) {
        if let Some(password) = self.room_password.take() {
            let _ = self.session.enter_chat_room(password.room, &password.typed);
        }
    }

    /// The room window, made from the kept settings when the server talks of our room and none is open.
    pub(crate) fn room_window(&mut self) -> &mut chatroom::Room {
        if self.room.is_none() {
            self.room = Some(self.room_at_place(self.room_settings.sign(), Vec::new()));
        }
        self.room.as_mut().unwrap()
    }

    /// A room window at the size and place the last one was left at.
    pub(crate) fn room_at_place(&self, sign: chatroom::Sign, members: Vec<(String, bool)>) -> chatroom::Room {
        let mut room = chatroom::Room::new(sign, members, self.room_size);
        room.frame.position = self.room_place;
        room
    }

    /// Locks our side of the deal in, with the zeny typed (no more than carried; 0 too).
    pub(crate) fn lock_trade(&mut self, zeny: u32) {
        let carried = self.status.get(&net::STATUS_ZENY).copied().unwrap_or(0).max(0) as u32;
        let zeny = zeny.min(carried);
        if let Some(trade) = &mut self.trade {
            trade.typed = zeny.to_string();
        }
        let _ = self.session.add_to_trade(0, zeny);
        let _ = self.session.lock_trade();
    }

    /// Dev switch `RUSTNAROK_CLIENT_TRADE_GIVE`: once a deal opens, puts those in (one add at a time) and locks.
    pub(crate) fn auto_trade(&mut self) {
        let Ok(give) = std::env::var("RUSTNAROK_CLIENT_TRADE_GIVE") else { return };
        let mut zeny = 0;
        self.trade_give.clear();
        for part in give.split(',') {
            if let Some(amount) = part.strip_prefix('z') {
                zeny = amount.parse().unwrap_or(0);
            } else if let Some((id, amount)) = part.split_once(':')
                && let (Ok(id), Ok(amount)) = (id.parse::<u32>(), amount.parse::<u32>())
                && let Some(index) = self.inventory.items.iter().find(|item| item.id == id && item.worn == 0).map(|item| item.index)
            {
                self.trade_give.push_back((index, amount));
            }
        }
        self.trade_give_zeny = Some(zeny);
        self.auto_trade_next();
    }

    /// The dev switch's next add, or the lock once they're all in.
    pub(crate) fn auto_trade_next(&mut self) {
        if let Some((index, amount)) = self.trade_give.pop_front() {
            self.give(Asked::Trade(index), amount);
        } else if let Some(zeny) = self.trade_give_zeny.take() {
            self.lock_trade(zeny);
        }
    }

    /// Asks a player seen by name for a deal (`/deal name`); nothing when no one of that name is in sight.
    pub(crate) fn ask_trade(&mut self, name: &str) {
        let found = self.units.iter().find(|(_, actor)| actor.kind == PLAYER && actor.name == name).map(|(&id, _)| id);
        if let Some(id) = found {
            self.trade_with = name.to_owned();
            self.end_deals();
            let _ = self.session.request_trade(id);
        }
    }

    /// Answers a deal request (3 take, 4 refuse).
    pub(crate) fn answer_trade(&mut self, accept: bool) {
        self.trade_asked = None;
        self.end_deals();
        let _ = self.session.answer_trade(accept);
    }

    /// Before a deal is asked for, answered or opened, every other deal ends: an NPC's talk closes as its Cancel and
    /// Close do, its Buy / Sell box and shop close (the server hears), as do a vendor's or buying store's lists; the
    /// item description and the cut-ins go, and a held drag is let go.
    pub(crate) fn end_deals(&mut self) {
        self.close_deal_choice();
        self.close_shop();
        self.end_deal_talk();
        self.item_window = None;
        self.cutin = None;
        self.drag_cancelled |= self.dragging.take().is_some();
        self.amount.take_if(|amount| amount.what.moves_items());
    }

    /// Dev switch `RUSTNAROK_CLIENT_STORE=put|take:<item>:<amount>`, once storage has opened.
    pub(crate) fn auto_store(&mut self) {
        let Some(order) = self.auto_store.take() else { return };
        let mut parts = order.split(':');
        let (Some(way), Some(Ok(id)), Some(Ok(amount))) = (parts.next(), parts.next().map(str::parse::<u32>), parts.next().map(str::parse::<u32>)) else {
            return;
        };
        let asked = if way == "take" {
            self.storage.items.iter().find(|item| item.id == id).map(|item| Asked::Take(item.index))
        } else {
            self.inventory.items.iter().find(|item| item.id == id && item.worn == 0).map(|item| Asked::Store(item.index))
        };
        if let Some(asked) = asked {
            self.give(asked, amount);
        }
    }

    /// Dev switch `RUSTNAROK_CLIENT_DEAL=buy|sell:<row>:<amount>`: puts a row of the shop in the deal and makes it.
    pub(crate) fn auto_deal(&mut self) {
        let Ok(deal) = std::env::var("RUSTNAROK_CLIENT_DEAL") else { return };
        let mut parts = deal.split(':').skip(1).map(str::parse::<u32>);
        let (Some(Ok(row)), Some(Ok(amount)), Some(shop)) = (parts.next(), parts.next(), self.shop.as_mut()) else { return };
        if (row as usize) < shop.offers.len() {
            shop.add(row as usize, amount);
            let _ = shop.send(&mut self.session);
        }
    }

    /// Words over a unit's head (None = the player); an item link shows as its words.
    pub(crate) fn say(&mut self, unit: Option<u32>, text: String, color: [u8; 3]) {
        let text = links::split(&links::mark(&text, &|_| String::new())).0;
        self.speech.insert(unit, (text, color, Instant::now()));
    }

    /// A unit starts or uses a skill: players strike the skill pose, and units call its name (see `overhead::shouts`).
    /// A player caster's motion for a skill packet (`skill_motions`) and its name shouted. A cast holds the cast pose
    /// for `pace` ms (none for skills cast standing); the others play their motion at `pace` times its ACT pace.
    /// Returns when the hit lands, in ms from now: the swing's "atk" frame, the skill pose's frame 6.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn skill_motion(
        &mut self,
        source: u32,
        skill: u16,
        level: i32,
        packet: overhead::Shout,
        pace: f32,
        info: &HashMap<u16, SkillInfo>,
        tables: &LookTables,
        messages: &[String],
    ) -> Option<f32> {
        let me = self.account_id;
        let actor = (if source == me { Some(&mut self.player) } else { self.units.get_mut(&source) })?;
        if actor.remove_at.is_some() {
            return None;
        }
        let (job, kind) = (actor.job, actor.kind);
        // The poses go by the body drawn, before the all-jobs mount.
        let body = if actor.look.is_some() { actor::sprite_job(actor.job, actor.option) } else { actor.job };
        let mut hit_ms = None;
        // A cast without cast time (but Asura Strike's) leaves the caster as it is. Meteor Storm's meteors (and the like)
        // show it on the third swing's last frame, with no motion.
        let cast = matches!(packet, overhead::Shout::Cast);
        let meteor = matches!(packet, overhead::Shout::Ground) && skill_motions::meteor_like(skill);
        let still = meteor || (cast && !skill_motions::cast_moves(pace as u32, skill));
        if actor.kind == PLAYER && meteor {
            actor.hold_last(11, Instant::now());
        }
        if actor.kind == PLAYER && !still {
            let now = Instant::now();
            // A cast plays its motion at its ACT's pace (`pace` is the cast's length then); the others at `pace` times it.
            let (motion, speed) = if cast { (skill_motions::cast_motion(skill), 1.0) } else { (Some(skill_motions::motion(skill)), pace) };
            // The skill pose's hit comes on its frame 6, whichever action a body plays for it.
            let posed = matches!(motion, Some(skill_motions::Motion::Skill));
            let action = match motion {
                // The cast pose, held for the cast.
                None => {
                    actor.hold_for(skill_motions::cast_pose(body), now, pace);
                    None
                }
                Some(skill_motions::Motion::Keep) => None,
                Some(skill_motions::Motion::Attack) => Some(actor.attack_motion(tables)),
                Some(skill_motions::Motion::Throw) => Some(5),
                Some(skill_motions::Motion::ThirdAttack) => Some(11),
                Some(skill_motions::Motion::PickUp) => Some(actor::PICKUP),
                Some(skill_motions::Motion::Action(action)) => Some(action),
                Some(skill_motions::Motion::Skill) => Some(skill_motions::skill_pose(body)),
            };
            if let Some(action) = action {
                actor.play_at_pace(action, now, speed, false);
                let index = action * 8 + usize::from(actor.direction % 8);
                hit_ms = actor.sprites.as_ref().and_then(|sprites| match action {
                    _ if posed => sprites.frame_ms(index, 6, speed),
                    SKILL_ACTION => sprites.frame_ms(index, 6, speed),
                    _ => sprites.hit_ms(index, speed),
                });
            }
            actor.stand_ready();
        }
        let partner = self.partner.as_deref().filter(|_| source == me);
        let protect_words = messages.get(PROTECT_WORDS).map_or("", String::as_str);
        if overhead::shouts(skill, level, job, kind, packet)
            && let Some(text) = overhead::shout_text(skill, |id| info.get(&id).map(|info| info.name.clone()), partner, protect_words)
        {
            let unit = (source != me).then_some(source);
            self.say(unit, text, CHAT_WHITE);
        }
        hit_ms.map(|ms| ms + skill_motions::hit_extra_ms(skill))
    }

    /// Puts a window in front of the others, and at the front of the Esc list when it is open.
    pub(crate) fn raise(&mut self, id: Panel) {
        self.windows.retain(|&window| window != id);
        self.windows.push(id);
        self.front.raise(Top::Panel(id));
        if let Some(esc) = esc_panel(id) {
            if self.panel_open(id) {
                escape::touch(&mut self.esc_order, esc);
            } else {
                escape::remove(&mut self.esc_order, esc);
            }
        }
    }

    pub(crate) fn panel_open(&self, id: Panel) -> bool {
        match id {
            Panel::Hotkeys => self.hotkeys.frame.open,
            Panel::BasicInfo => self.basic_info.frame.open,
            Panel::Inventory => self.inventory.frame.open,
            Panel::Equipment => self.equipment.frame.open,
            Panel::Skills => self.skill_window.frame.open,
            Panel::Storage => self.storage.frame.open,
            Panel::StorageCategory(tab) => self.storage.categories[tab].frame.open,
            Panel::StorageSearch => self.storage.search_window.frame.open,
            Panel::Party => self.party_window.frame.open,
            Panel::Status => self.status_window.frame.open,
            Panel::Guild => self.guild.is_some() && self.guild_window.frame.open,
            Panel::Clan => self.clan.is_some() && self.clan_window.frame.open,
            Panel::Cart => self.cart.cart.is_some() && self.cart.frame.open,
            Panel::Pet => self.pet.is_some() && self.pet_window.frame.open,
            Panel::Mercenary => self.mercenary.is_some() && self.mercenary_window.frame.open,
            Panel::MercenarySkills => self.mercenary.is_some() && self.mercenary_skill_list.frame.open,
            Panel::Homunculus => self.homunculus.is_some() && self.homunculus_window.frame.open,
            Panel::HomunculusSkills => self.homunculus.is_some() && self.homunculus_skill_list.frame.open,
            Panel::Cutin => self.cutin.is_some(),
        }
    }

    /// The cash shop button, when it shows: on a map that has it, with /cashshop on.
    pub(crate) fn cashshop_button(&self) -> Option<[f32; 4]> {
        (self.cashshop_button && cashshop::has_button(&map_key(&self.map))).then(|| cashshop::button_box(screen()))
    }

    fn cashshop_button_at(&self, cursor: [f32; 2]) -> bool {
        self.cashshop_button().is_some_and(|[x, y, width, height]| contains([x, y], [width, height], cursor))
    }

    /// Token of Siegfried (or Light of Regene): the dead menu offers standing up here.
    pub(crate) fn can_resurrect(&self) -> bool {
        escape::can_stand_up(self.inventory.items.iter().map(|item| item.id), self.status_icons.iter().map(|(id, ..)| *id))
    }

    /// Every window's frame, with its height and how a press takes hold of it: the one list that moves a held window
    /// with the pointer, lets it go on the release, and keeps it on a screen that changed size. A new window's frame
    /// goes here and nowhere else (`frames_are_all_listed` counts them).
    // ponytail: the windows that keep their place without a `Frame` (the chat window, an item's description, the
    // navigation window, …) and the ones behind a module's own `drag_to` (`FRAMES_ELSEWHERE`) still move by
    // their own code; they come here when they take a `Frame`.
    pub(crate) fn frames(&mut self) -> Vec<Framed<'_>> {
        use escape::WindowId::*;
        // A window with a `Top` is grabbed here, by its title bar; the others by their own press code (`Grab::Own`).
        fn title(frame: &mut window::Frame, height: f32, top: Top) -> Framed<'_> {
            Framed { shown: frame.open, frame, height, grab: Grab::Title(top), member: false }
        }
        fn own(frame: &mut window::Frame, height: f32) -> Framed<'_> {
            Framed { shown: frame.open, frame, height, grab: Grab::Own, member: false }
        }
        let resurrect = self.can_resurrect();
        let (info, hotkeys, inventory, equipment) = (self.basic_info.height(), self.hotkeys.height(), self.inventory.height(), self.equipment.height());
        let (skills, storage, party, guild) = (self.skill_window.height(), self.storage.height(), self.party_window.height(), self.guild_window.height());
        let (clan, cart, memorial, say) = (self.clan_window.height(), self.cart.height(), self.memorial.height(), self.say.size()[1]);
        let search = self.storage.search_window.height();
        let owners =
            [self.guild.is_some(), self.clan.is_some(), self.cart.cart.is_some(), self.pet.is_some(), self.mercenary.is_some(), self.homunculus.is_some()];
        let details = self.quest_window.frame.open && self.quest_window.picked.is_some();
        let said = self.dialog.as_ref().is_some_and(|dialog| dialog.say_window());
        // The basic info window first (`drag_frames`), and its group's members: the hotkey bar, the inventory, the
        // equipment, the status window and another player's equipment.
        let mut frames = vec![
            own(&mut self.basic_info.frame, info),
            own(&mut self.hotkeys.frame, hotkeys).member(),
            own(&mut self.hotkeys.quick_window, hotkeys::QUICK_SIZE[1]),
            own(&mut self.inventory.frame, inventory).member(),
            own(&mut self.equipment.frame, equipment).member(),
            own(&mut self.skill_window.frame, skills),
            own(&mut self.storage.frame, storage),
            own(&mut self.storage.search_window.frame, search),
            own(&mut self.party_window.frame, party),
            own(&mut self.status_window.frame, self.status_height).member(),
            own(&mut self.guild_window.frame, guild).owned(owners[0]),
            own(&mut self.clan_window.frame, clan).owned(owners[1]),
            own(&mut self.cart.frame, cart).owned(owners[2]),
            own(&mut self.pet_window.frame, pet::PetWindow::height()).owned(owners[3]),
            own(&mut self.mercenary_window.frame, mercenary::Window::height()).owned(owners[4]),
            own(&mut self.homunculus_window.frame, homunculus::Window::height()).owned(owners[5]),
            own(&mut self.quest_window.frame, quest::HEIGHT),
            own(&mut self.quest_window.detail, quest::DETAIL_HEIGHT).shown(details),
            own(&mut self.minimap_window.frame, minimap_window::HEIGHT),
            own(&mut self.say.frame, say).shown(said),
            own(&mut self.achievement_window.frame, achievement::HEIGHT),
            own(&mut self.memorial.frame, memorial),
            own(&mut self.deal_frame, shop::DEAL_SIZE[1]),
            title(&mut self.queue_window.frame, battle_queue::HEIGHT, Top::Esc(BattleQueue)),
        ];
        // Another player's equipment, a member too, ahead of the other windows that come and go (`chained` keeps
        // places in this list from a press on the basic info window).
        if let Some(viewed) = &mut self.viewing {
            let height = viewed.window.height();
            frames.push(title(&mut viewed.window.frame, height, Top::Esc(OtherEquipment)).member());
        }
        for category in &mut self.storage.categories {
            let height = category.height();
            frames.push(own(&mut category.frame, height));
        }
        if let Some(trade) = &mut self.trade {
            let height = trade.height();
            frames.push(own(&mut trade.frame, height));
        }
        if let Some(list) = &mut self.emotion_list {
            frames.push(own(&mut list.frame, emotion_list::SIZE[1]));
        }
        if let Some(window) = &mut self.macro_window {
            frames.push(title(&mut window.frame, macros::SIZE[1], Top::Esc(Macros)));
        }
        if let Some(menu) = &mut self.escape {
            let height = menu.height(resurrect);
            frames.push(own(&mut menu.frame, height));
        }
        if let Some(forge) = &mut self.forge {
            frames.push(own(&mut forge.frame, forge::HEIGHT));
        }
        if let Some(setup) = &mut self.friend_setup {
            frames.push(own(&mut setup.frame, whisper::FriendSetup::height()));
        }
        if let Some(room) = &mut self.room {
            let height = room.height();
            frames.push(own(&mut room.frame, height));
        }
        if let Some(cutin) = &mut self.cutin {
            let height = cutin.height();
            frames.push(own(&mut cutin.frame, height));
        }
        if let Some(input) = self.dialog.as_mut().and_then(|dialog| dialog.input.as_mut()) {
            let height = input.height();
            frames.push(own(&mut input.frame, height));
        }
        if let Some(window) = &mut self.refine {
            frames.push(own(&mut window.frame, refine::SIZE[1]));
        }
        if let Some(window) = &mut self.grade {
            frames.push(own(&mut window.frame, grade::HEIGHT));
        }
        for window in [&mut self.synthesis, &mut self.upgrade].into_iter().flatten() {
            frames.push(own(&mut window.frame, laphine::SIZE[1]));
        }
        if let Some(room) = &mut self.dressroom {
            frames.push(own(&mut room.frame, dressroom::SIZE[1]));
        }
        if let Some(window) = &mut self.reform {
            frames.push(own(&mut window.frame, reform::SIZE[1]));
        }
        if let Some(window) = &mut self.enchant {
            frames.push(own(&mut window.frame, enchant::HEIGHT));
        }
        if let Some(window) = &mut self.monster_window {
            frames.push(own(&mut window.frame, monster_info::MonsterWindow::height()));
        }
        if let Some(pick) = &mut self.package_pick {
            frames.push(own(&mut pick.frame, package::SIZE[1]));
        }
        if let Some(choice) = &mut self.cart_choice {
            let height = choice.size()[1];
            frames.push(own(&mut choice.frame, height));
        }
        if let Some(window) = &mut self.stylist {
            frames.push(own(&mut window.frame, stylist::HEIGHT));
        }
        if let Some(shop) = &mut self.cashshop {
            frames.push(title(&mut shop.frame, cashshop::HEIGHT, Top::Esc(CashShop)));
        }
        if let Some(bank) = &mut self.bank {
            frames.push(title(&mut bank.frame, bank::HEIGHT, Top::Esc(Bank)));
        }
        if let Some(window) = &mut self.booking {
            frames.push(title(&mut window.frame, booking_window::HEIGHT, Top::PartyBooking));
        }
        if let Some(catalog) = &mut self.catalog {
            frames.push(title(&mut catalog.frame, catalog::HEIGHT, Top::Esc(Catalog)));
        }
        if let Some(window) = &mut self.materials {
            frames.push(title(&mut window.frame, material::Materials::height(), Top::Esc(Materials)));
        }
        if let Some(board) = &mut self.ranking {
            frames.push(title(&mut board.frame, ranking::HEIGHT, Top::Esc(Ranking)));
        }
        if let Some(window) = &mut self.reputation_window {
            let height = window.height;
            frames.push(title(&mut window.frame, height, Top::Esc(Reputation)));
        }
        if let Some(store) = &mut self.my_buying_store {
            let height = store.height();
            frames.push(title(&mut store.frame, height, Top::Esc(MyBuyingStore)));
        }
        if let Some(setup) = &mut self.buying_setup {
            frames.push(title(&mut setup.frame, buying::Setup::height(), Top::Esc(BuyingStoreSetup)));
        }
        if let Some(shop) = &mut self.my_shop {
            let height = shop.height();
            frames.push(title(&mut shop.frame, height, Top::Esc(MyShop)));
        }
        if let Some(setup) = &mut self.vend_setup {
            let (height, mirror) = (setup.height(), setup.size.height());
            frames.push(title(&mut setup.frame, height, Top::Esc(VendSetup)));
            frames.push(title(&mut setup.mirror, mirror, Top::Esc(VendSetup)));
        }
        if let Some(history) = &mut self.sell_history {
            frames.push(title(&mut history.frame, vend::HISTORY_SIZE[1], Top::Esc(SellHistory)));
        }
        frames
    }

    /// Every window held by its frame follows the pointer (`frames`); a dragged basic info window takes the windows
    /// chained to it at the press (`chained`) along, by the same amount.
    pub(crate) fn drag_frames(&mut self, cursor: [f32; 2]) {
        let [_, _, width, height] = self.basic_info.rect();
        let chained = if self.basic_info.frame.dragging() { std::mem::take(&mut self.chained) } else { Vec::new() };
        let mut frames = self.frames();
        let members: Vec<[f32; 4]> = chained.iter().map(|&at| frames[at].frame.rect(frames[at].height)).collect();
        let moved = frames[0].frame.drag_group(cursor, [width, height], &members);
        for (at, framed) in frames.iter_mut().enumerate().skip(1) {
            // A window that opened or closed since the press shifts the places after it: only members follow.
            match moved.filter(|_| framed.member && chained.contains(&at)) {
                Some(by) => framed.frame.position = offset(framed.frame.position, by),
                None => _ = framed.frame.drag_to(cursor, framed.height),
            }
        }
        drop(frames);
        self.chained = chained;
    }

    /// The windows chained to the basic info window now, by their place in `frames`: its group's shown members with
    /// an edge on its edge, or on one chained already (`window::chained`).
    // ponytail: worked out at the press; the game links them again on each release, which differs only when a window
    // moved without being dragged since. A hidden hotkey bar stays behind here; the game hides it without unlinking it.
    pub(crate) fn chain(&mut self) -> Vec<usize> {
        let head = self.basic_info.rect();
        let members: Vec<(usize, [f32; 4])> = self
            .frames()
            .iter()
            .enumerate()
            .filter(|(_, framed)| framed.member && framed.shown)
            .map(|(at, framed)| (at, framed.frame.rect(framed.height)))
            .collect();
        let rects: Vec<[f32; 4]> = members.iter().map(|&(_, rect)| rect).collect();
        window::chained(head, &rects).into_iter().map(|index| members[index].0).collect()
    }

    /// The windows chained to a window of the basic info window's group follow it when it collapses or expands
    /// (`window::collapsed`), seen as its minimised flag changing since the last frame: every way it toggles (its title
    /// bar, its button, Alt+V, a level-up button) goes through here.
    pub(crate) fn follow_collapses(&mut self) {
        let head = self.basic_info.rect();
        let group: Vec<(usize, bool, [f32; 4])> = self
            .frames()
            .iter()
            .enumerate()
            .filter(|(at, framed)| (*at == 0 || framed.member) && framed.shown)
            .map(|(at, framed)| (at, framed.frame.minimized, if at == 0 { head } else { framed.frame.rect(framed.height) }))
            .collect();
        let seen = std::mem::replace(&mut self.group_seen, group.clone());
        // A window that opened or closed since starts the group afresh.
        let same = seen.len() == group.len() && seen.iter().zip(&group).all(|(was, is)| was.0 == is.0);
        let Some(at) = (0..group.len()).find(|&at| same && seen[at].1 != group[at].1) else { return };
        let rects: Vec<[f32; 4]> = seen.iter().map(|&(_, _, rect)| rect).collect();
        let moved = window::collapsed(&rects, (group[0].0 == 0).then_some(0), at, group[at].2[3], crate::screen()[1]);
        let mut frames = self.frames();
        for (&(place, ..), by) in group.iter().zip(&moved) {
            frames[place].frame.position[1] += by;
        }
        drop(frames);
        for (seen, by) in self.group_seen.iter_mut().zip(moved) {
            seen.2[1] += by;
        }
    }

    /// What a dragged window docks to with /window on (`window::set_docking`): every window shown and not moving now.
    pub(crate) fn dock_rects(&mut self) -> Vec<[f32; 4]> {
        let moving = if self.basic_info.frame.dragging() { self.chained.clone() } else { Vec::new() };
        let mut rects = Vec::new();
        // The basic info window, and its menu strip under it as a window of its own.
        if self.basic_info.frame.open && !self.basic_info.frame.dragging() {
            let [x, y, width, height] = self.basic_info.rect();
            rects.extend([[x, y, width, height], [x, y + height, width, self.basic_info.height() - height]]);
        }
        for (at, framed) in self.frames().iter().enumerate().skip(1) {
            if framed.shown && !framed.frame.dragging() && !moving.contains(&at) {
                rects.push(framed.frame.rect(framed.height));
            }
        }
        // The frames their own modules move (`FRAMES`' last column, each a `kept` here), `height` tall unless minimized.
        let kept = |frame: &window::Frame, height: f32| (frame.open && !frame.dragging()).then(|| frame.rect(height));
        let menu = self.dialog.as_ref().and_then(|dialog| dialog.menu.as_ref());
        let party_dialog = self.party_dialog.as_ref().filter(|_| self.party_window.frame.open && !self.party_window.frame.dragging());
        let mut kept_rects = vec![
            self.chat.settings.as_ref().and_then(|settings| kept(&settings.frame, chat::SETTINGS_HEIGHT)),
            self.settings_window.as_ref().and_then(|window| kept(&window.frame, game_settings::SIZE[1])),
            self.shortcuts_window.as_ref().and_then(|window| kept(&window.frame, shortcut_window::SIZE[1])),
            kept(&self.guild_companion.frame, guild_companion::COMPANION_SIZE[1]),
            self.guild_companion.tip.as_ref().and_then(|tip| kept(tip, guild_companion::TIP_SIZE[1])),
            self.guild_companion.create.as_ref().and_then(|create| kept(&create.frame, guild_companion::CREATE_SIZE[1])),
            kept(&self.mail.list.frame, mail::LIST_SIZE[1]),
            self.mail.letter.as_ref().and_then(|letter| kept(&letter.frame, mail::LETTER_SIZE[1])),
            self.mail.compose.as_ref().and_then(|compose| kept(&compose.frame, mail::LETTER_SIZE[1])),
            self.merge.as_ref().and_then(|merge| kept(&merge.frame, merge.size()[1])),
            self.navi_window.as_ref().and_then(|window| kept(&window.frame, window.size()[1])),
            // It sits right of the party window, and follows it there.
            party_dialog.and_then(|dialog| kept(&dialog.frame, dialog.kind.size()[1])),
            self.pick.as_ref().and_then(|(list, _)| kept(&list.frame, list.height())),
            self.roulette.as_ref().and_then(|window| kept(&window.frame, roulette::HEIGHT)),
            self.deal_confirm.as_ref().and_then(|confirm| kept(&confirm.frame, shop::CONFIRM_SIZE[1])),
            // A `Game` field: the NPC menu's place (or the warp list's own).
            menu.and_then(|menu| kept(menu.frame(&self.npc_menu), menu.size()[1])),
        ];
        if let Some(window) = &self.navi_window {
            kept_rects.extend(window.side_frames().map(|(frame, height)| kept(frame, height)));
        }
        for (list, owner) in [(&self.mercenary_skill_list, self.mercenary.is_some()), (&self.homunculus_skill_list, self.homunculus.is_some())] {
            kept_rects.push(kept(&list.frame, list.height()).filter(|_| owner));
        }
        if let Some(shop) = &self.shop {
            kept_rects.extend((0..2).map(|window| kept(&shop.frames[window], shop.height(window))));
        }
        kept_rects.extend(self.talks.frames().map(|(frame, height)| kept(frame, height)));
        rects.extend(kept_rects.into_iter().flatten());
        // The windows that keep their place without a `Frame`: the chat window, its torn-off tabs, the item and card
        // descriptions, the card's picture and the guild storage log.
        rects.extend(self.chat.dock_rect());
        rects.extend(self.chat.torn.iter().filter(|window| !window.dragging()).map(|window| window.rect()));
        for window in [&self.item_window, &self.card_window].into_iter().flatten() {
            rects.extend((!window.dragging()).then(|| window.area()));
        }
        rects.extend(self.card_view.as_ref().filter(|view| !view.dragging()).map(iteminfo::CardView::area));
        rects.extend(self.storage_log.as_ref().and_then(storage_log::Log::dock_rect));
        rects
    }

    /// Every window Esc may close that is open now, questions included.
    pub(crate) fn esc_open(&self) -> Vec<escape::WindowId> {
        self.open_windows().into_iter().filter(|&id| !escape::left_alone(id)).collect()
    }

    /// The windows open now that `windows` names by their `WindowId`: Esc's, and the ones it leaves alone
    /// (`escape::left_alone`), in `WindowId::ALL`'s order.
    fn open_windows(&self) -> Vec<escape::WindowId> {
        escape::WindowId::ALL.iter().copied().filter(|&id| self.is_open(id)).collect()
    }

    /// Whether the window is open. Every `WindowId` has its arm: a new one doesn't build until it says when it's up.
    fn is_open(&self, id: escape::WindowId) -> bool {
        use escape::WindowId::*;
        let docked = self.party_dialog.as_ref().map(|dialog| dialog.kind);
        match id {
            Inventory => self.panel_open(Panel::Inventory),
            Equipment => self.panel_open(Panel::Equipment),
            Skills => self.panel_open(Panel::Skills),
            Party => self.panel_open(Panel::Party),
            Status => self.panel_open(Panel::Status),
            Guild => self.panel_open(Panel::Guild),
            Clan => self.panel_open(Panel::Clan),
            Cart => self.panel_open(Panel::Cart),
            Pet => self.panel_open(Panel::Pet),
            Mercenary => self.panel_open(Panel::Mercenary),
            MercenarySkills => self.panel_open(Panel::MercenarySkills),
            Homunculus => self.panel_open(Panel::Homunculus),
            HomunculusSkills => self.panel_open(Panel::HomunculusSkills),
            StorageCategory(tab) => self.storage.categories.get(tab).is_some_and(|category| category.frame.open),
            StorageSearch => self.storage.search_window.frame.open,
            // An NPC's window and the warp list aren't Esc's to close: they end with their own buttons.
            // An NPC shop isn't Esc's to close.
            Shop => self.shop.as_ref().is_some_and(|shop| !shop.plain()),
            GradeEnchant => self.grade.is_some(),
            LaphineSynthesis => self.synthesis.is_some(),
            LaphineUpgrade => self.upgrade.is_some(),
            ItemReform => self.reform.is_some(),
            Enchant => self.enchant.is_some(),
            Stylist => self.stylist.is_some(),
            Attendance => self.attendance.is_some(),
            Materials => self.materials.is_some(),
            PartySetup => docked == Some(party::DialogKind::Setup),
            PartyCreate => docked == Some(party::DialogKind::Create),
            PartyInviteName => docked == Some(party::DialogKind::Invite),
            Whisper => !self.talks.is_empty(),
            FriendSetup => self.friend_setup.is_some(),
            AwayMessage => self.away_prompt.is_some(),
            DressRoom => self.dressroom.is_some(),
            Ranking => self.ranking.is_some(),
            Reputation => self.reputation_window.is_some(),
            Navigation => self.navi_window.is_some(),
            Catalog => self.catalog.is_some(),
            SkillDescription => self.skill_description.is_some(),
            SkillDelay => self.skill_description.as_ref().is_some_and(|window| window.delays),
            Roulette => self.roulette.is_some(),
            MonsterInfo => self.monster_window.is_some(),
            Achievements => self.achievement_window.frame.open,
            OtherEquipment => self.viewing.is_some(),
            Bank => self.bank.is_some(),
            CashShop => self.cashshop.is_some(),
            PickList => self.pick.is_some(),
            CardPicture => self.card_view.is_some(),
            ItemInfo => self.item_window.is_some(),
            CardInfo => self.card_window.is_some(),
            ChatRoom => self.room.is_some(),
            RoomMake => self.room_make.is_some(),
            RoomPassword => self.room_password.is_some(),
            EmotionList => self.emotion_list.is_some(),
            Macros => self.macro_window.is_some(),
            VendSetup => self.vend_setup.is_some(),
            MyShop => self.my_shop.is_some(),
            SellHistory => self.sell_history.is_some(),
            BuyingStoreSetup => self.buying_setup.is_some(),
            MyBuyingStore => self.my_buying_store.is_some(),
            Mailbox => self.mail.list.frame.open,
            MailRead => self.mail.letter.is_some(),
            MailWrite => self.mail.compose.is_some(),
            GameSettings => self.settings_window.is_some(),
            ShortcutSettings => self.shortcuts_window.is_some(),
            WorldMap => self.world_map.is_some(),
            Minimap => self.minimap_window.frame.open,
            Quests => self.quest_window.frame.open || self.quest_window.picked.is_some(),
            Menu => self.menu.is_some(),
            Capturing => self.capturing,
            Amount => self.amount.is_some(),
            SaveAsked => self.save_asked,
            SkillApplyAsked => self.apply_asked,
            BindAsked => self.bind_asked.is_some(),
            ExpansionAsked => self.expansion_asked.is_some(),
            LeaderAsked => self.leader_asked.is_some(),
            GuildCompanion => self.guild_companion.frame.open,
            GuildCreate => self.guild_companion.create.as_ref().is_some_and(|create| !create.disband),
            GuildDisband => self.guild_companion.create.as_ref().is_some_and(|create| create.disband),
            GuildTip => self.guild_companion.tip.is_some(),
            PartyAsked => self.question_box.as_ref().is_some_and(|asked| !matches!(asked, BoxQuestion::Notice(_) | BoxQuestion::Said(_))),
            Notice => matches!(self.question_box, Some(BoxQuestion::Notice(_) | BoxQuestion::Said(_))),
            DismissAsked => self.dismiss_asked,
            HomunculusAsked => self.homunculus_asked.is_some(),
            PetAsked => self.pet_asked.is_some(),
            CashShopBuy => self.cashshop_buy_asked,
            GuildAsked => self.guild_asked.is_some(),
            GuildInvite => self.guild_invite.is_some(),
            PartyInvite => self.party_invite.is_some(),
            FriendAsked => self.friend_asked.is_some(),
            // The Buy / Sell / Cancel box stays an entry, hidden, while the shop it led to is open: Esc stops at it.
            DealChoice => self.deal_choice.is_some() || self.shop.as_ref().is_some_and(|shop| shop.dealt),
            QuestNotice => self.quest_icon,
            ChatSettings => self.chat.settings.is_some(),
            PartyBooking => self.booking.is_some(),
            BattleQueue => self.queue_window.frame.open,
            Memorial => self.memorial.frame.open,
            MemorialAsked => self.memorial_asked,
            PackagePick => self.package_pick.is_some(),
            PackageAsked => self.package_pick.as_ref().is_some_and(|pick| pick.asked),
            AdoptAsked => self.adopt_asked.is_some(),
            QueueAsked => self.queue_asked.is_some(),
            // Last, so it is the newest of what shows in one frame: dying opens it over the windows already up.
            GameMenu => self.escape.is_some(),
            // The deal isn't Esc's and `windows` names it itself (`esc_names`); it is a `WindowId` as what a press reaches.
            Trade => false,
        }
    }

    /// Whether a skill is used rather than passive (an unknown one counts as used).
    pub(crate) fn skill_active(&self, id: u16) -> bool {
        let guild = self.guild.iter().flat_map(|guild| &guild.skills);
        self.skills
            .iter()
            .chain(guild)
            .chain(&self.homunculus_skills)
            .chain(&self.mercenary_skills)
            .find(|skill| skill.id == id)
            .is_none_or(|skill| skill.kind != 0)
    }

    /// Brings the Esc list in line with what's open.
    pub(crate) fn sync_esc(&mut self) {
        let open = self.esc_open();
        escape::sync(&mut self.esc_order, &open);
    }

    /// `windows` in the control state: the Esc order, newest first, plus a few second names for the same window.
    pub(crate) fn esc_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.esc_order.iter().map(|id| id.name().to_owned()).collect();
        // Open, but never Esc's.
        names.extend(self.open_windows().into_iter().filter(|&id| escape::left_alone(id)).map(|id| id.name().to_owned()));
        if self.equipment.frame.open && self.equipment.swapping {
            names.push("SwapEquipment".into());
        }
        if self.merge.is_some() {
            names.push("ItemMerge".into());
        }
        if self.forge.as_ref().is_some_and(|forge| forge.frame.open) {
            names.push("MakingMaterial".into());
        }
        if self.reason_box.is_some() {
            names.push("GuildReason".into());
        }
        if self.cart_choice.is_some() {
            names.push("CartChoice".into());
        }
        if self.deal_confirm.is_some() {
            names.push("ConfirmDeal".into());
        }
        // Not Esc's to close, but open.
        if self.storage.frame.open {
            names.push("Storage".into());
        }
        if self.refine.is_some() {
            names.push("Refine".into());
        }
        if matches!(self.queue_asked, Some(QueueAsked::Lobby(..))) {
            names.push("BattleLobby".into());
        }
        // Esc reaches neither the deal nor its request.
        if self.trade.is_some() {
            names.push("Trade".into());
        }
        if self.trade_asked.is_some() {
            names.push("TradeAsked".into());
        }
        if self.booking_asked.is_some() {
            names.push("BookingAsked".into());
        }
        names.extend(self.talks.window_names());
        if let Some(dialog) = &self.dialog {
            // The say window, and the menu when it is up (a warp list is the menu's box under its own name).
            if dialog.say_window() {
                names.push("NpcDialog".into());
            }
            if dialog.menu.is_some() {
                names.push(if dialog.warp.is_some() { "WarpList" } else { "NpcMenu" }.into());
            }
            if dialog.input.is_some() {
                names.push("NpcInput".into());
            }
        }
        names
    }

    /// A question is up. An NPC's menu (and the warp list) isn't one: Esc leaves those alone. Nor are the invitations
    /// and the amount box: they are windows with their own buttons.
    pub(crate) fn question_open(&self) -> bool {
        self.save_asked
            || self.apply_asked
            || self.bind_asked.is_some()
            || self.expansion_asked.is_some()
            || self.leader_asked.is_some()
            || self.question_box.is_some()
            || self.deal_confirm.is_some()
            || self.dismiss_asked
            || self.homunculus_asked.is_some()
            || self.pet_asked.is_some()
            || self.cashshop_buy_asked
            || self.guild_asked.is_some()
            || self.queue_asked.is_some()
            || self.booking_asked.is_some()
            || self.memorial_asked
            || self.package_pick.as_ref().is_some_and(|pick| pick.asked)
    }

    /// The Apply question's answer: yes sends each pending level, what it needs first; no keeps them pending.
    pub(crate) fn answer_apply(&mut self, yes: bool) {
        self.apply_asked = false;
        if yes {
            for skill in self.skill_window.take_pending() {
                let _ = self.session.skill_up(skill);
            }
        }
    }

    /// Answers the open question with No.
    pub(crate) fn answer_no(&mut self, messages: &[String]) {
        if let Some((character, account, ..)) = self.booking_asked.take() {
            let _ = self.session.answer_join(character, account, false);
            return;
        }
        if self.save_asked {
            self.save_asked = false;
            return;
        }
        if self.memorial_asked {
            self.memorial_asked = false;
            return;
        }
        if let Some(pick) = self.package_pick.as_mut().filter(|pick| pick.asked) {
            pick.asked = false;
            escape::remove(&mut self.esc_order, escape::WindowId::PackageAsked);
            return;
        }
        if self.apply_asked {
            self.apply_asked = false;
            return;
        }
        if self.bind_asked.is_some() {
            self.answer_bind(false);
            return;
        }
        if self.expansion_asked.is_some() {
            self.expansion_asked = None;
            let _ = self.session.answer_expansion(false);
            return;
        }
        if self.leader_asked.take().is_some() {
            return;
        }
        if self.question_box.take().is_some() || self.deal_confirm.take().is_some() {
            return;
        }
        if self.dismiss_asked {
            self.answer_dismiss(false, messages);
            return;
        }
        if self.homunculus_asked.is_some() {
            self.decline_homunculus();
            return;
        }
        if self.pet_asked.is_some() {
            self.decline_pet();
            return;
        }
        if self.cashshop_buy_asked {
            self.cashshop_buy_asked = false;
            if let Some((free, items)) = self.cashshop.as_ref().and_then(|shop| shop.buy_request(false)) {
                let _ = self.session.buy_cashshop(free, &items);
            }
            return;
        }
        if let Some(GuildAsked::Ally { id, .. }) = self.guild_asked.take() {
            let _ = self.session.answer_alliance(id, false);
            return;
        }
        if self.reason_box.take().is_some() {
            return;
        }
        if let Some(QueueAsked::Lobby(name, _)) = self.queue_asked.take() {
            let _ = self.session.answer_lobby(false, &name);
        }
    }

    /// Closes one window the way its Cancel or close button does, and drops it from the Esc list.
    pub(crate) fn close_esc(&mut self, id: escape::WindowId) {
        use escape::WindowId::*;
        match id {
            Inventory => self.inventory.frame.open = false,
            Equipment => self.equipment.frame.open = false,
            Skills => self.skill_window.frame.open = false,
            StorageCategory(tab) => self.storage.close_category(tab),
            StorageSearch => self.storage.search_window.frame.open = false,
            Party => self.party_window.frame.open = false,
            Status => self.status_window.frame.open = false,
            Guild => self.guild_window.frame.open = false,
            Clan => self.clan_window.frame.open = false,
            Cart => self.cart.frame.open = false,
            Pet => self.pet_window.frame.open = false,
            Mercenary => self.mercenary_window.frame.open = false,
            MercenarySkills => self.mercenary_skill_list.frame.open = false,
            Homunculus => self.homunculus_window.frame.open = false,
            HomunculusSkills => self.homunculus_skill_list.frame.open = false,
            Shop => self.close_shop(),
            GradeEnchant => {
                let _ = self.session.close_grade();
                self.grade = None;
            }
            LaphineSynthesis => {
                let _ = self.session.close_synthesis();
                self.synthesis = None;
            }
            LaphineUpgrade => {
                let _ = self.session.close_upgrade();
                self.upgrade = None;
            }
            ItemReform => {
                let _ = self.session.close_reform();
                self.reform = None;
            }
            Enchant => {
                let _ = self.session.close_enchant();
                self.enchant = None;
            }
            Stylist => {
                let _ = self.session.close_stylist();
                self.stylist = None;
            }
            Attendance => self.attendance = None,
            Materials => self.materials = None,
            PartySetup | PartyCreate | PartyInviteName => self.party_dialog = None,
            DressRoom => {
                self.dressroom = None;
                self.dress_figure = None;
            }
            Ranking => self.ranking = None,
            Reputation => self.reputation_window = None,
            Navigation => self.close_navigation(),
            Catalog => self.close_catalog(),
            SkillDescription => self.skill_description = None,
            SkillDelay => {
                if let Some(window) = &mut self.skill_description {
                    window.delays = false;
                }
            }
            Roulette => self.close_roulette(),
            MonsterInfo => self.monster_window = None,
            Achievements => self.achievement_window.frame.open = false,
            OtherEquipment => self.viewing = None,
            Bank => self.bank = None,
            CashShop => self.close_cashshop(),
            PickList => self.answer_pick(pick_list::PickChoice::Cancel),
            // Only while typing the zeny: Esc stops that, the deal stays.
            Trade => {
                if let Some(trade) = &mut self.trade {
                    trade.typing = false;
                }
            }
            ItemInfo => {
                self.item_window = None;
                self.card_view = None;
            }
            CardPicture => self.card_view = None,
            CardInfo => self.card_window = None,
            ChatRoom => {
                let _ = self.session.leave_chat_room();
            }
            RoomMake => self.room_make = None,
            RoomPassword => self.room_password = None,
            EmotionList => self.emotion_list = None,
            Macros => drop(self.close_macro_window()),
            VendSetup => {
                let _ = self.session.open_shop("", false, &[]);
                self.vend_setup = None;
            }
            MyShop => self.close_my_shop(),
            SellHistory => self.sell_history = None,
            BuyingStoreSetup => {
                let _ = self.session.open_buying_store("", 0, false, &[]);
                self.buying_setup = None;
            }
            MyBuyingStore => {
                let _ = self.session.close_buying_store();
                self.my_buying_store = None;
                self.signs.remove(&self.account_id);
            }
            Mailbox => {
                self.mail.list.frame.open = false;
                let _ = self.session.close_mailbox();
            }
            MailRead => self.mail.letter = None,
            MailWrite => self.drop_compose(),
            GameSettings => self.settings_window = None,
            ShortcutSettings => self.shortcuts_window = None,
            WorldMap => self.world_map = None,
            Minimap => {
                if self.minimap_window.naming() {
                    self.minimap_window.cancel_name();
                } else {
                    self.minimap_window.close();
                }
            }
            Quests => self.quest_window.close(),
            Menu => self.menu = None,
            Capturing => self.capturing = false,
            Amount => self.answer_amount(false, &[]),
            SaveAsked => self.save_asked = false,
            SkillApplyAsked => self.apply_asked = false,
            BindAsked => self.answer_bind(false),
            ExpansionAsked => {
                self.expansion_asked = None;
                let _ = self.session.answer_expansion(false);
            }
            LeaderAsked => {
                self.leader_asked = None;
            }
            PartyAsked | Notice => self.question_box = None,
            GuildCompanion => self.guild_companion.close(),
            GuildCreate | GuildDisband => self.guild_companion.create = None,
            GuildTip => self.guild_companion.tip = None,
            DismissAsked => self.answer_dismiss(false, &[]),
            HomunculusAsked => self.decline_homunculus(),
            PetAsked => self.decline_pet(),
            CashShopBuy => self.cashshop_buy_asked = false,
            GuildAsked => {
                self.guild_asked = None;
            }
            GuildInvite => {
                if let Some((guild, _)) = self.guild_invite.take() {
                    let _ = self.session.answer_guild(guild, false);
                }
            }
            PartyInvite => {
                if let Some((party, _)) = self.party_invite.take() {
                    let _ = self.session.answer_party(party, false);
                }
            }
            FriendAsked => self.answer_friend(false),
            // Hidden behind the shop it led to: Esc stops here and nothing happens.
            DealChoice if self.deal_choice.is_none() => return,
            DealChoice => self.close_deal_choice(),
            GameMenu => self.escape = None,
            QuestNotice => self.quest_icon = false,
            ChatSettings => self.chat.settings = None,
            PartyBooking => self.booking = None,
            BattleQueue => self.queue_window.frame.open = false,
            Memorial => {
                self.memorial.frame.open = false;
                self.memorial_asked = false;
                escape::remove(&mut self.esc_order, escape::WindowId::MemorialAsked);
            }
            MemorialAsked => self.memorial_asked = false,
            PackagePick => {
                self.package_pick = None;
                escape::remove(&mut self.esc_order, escape::WindowId::PackageAsked);
            }
            PackageAsked => {
                if let Some(pick) = &mut self.package_pick {
                    pick.asked = false;
                }
            }
            AdoptAsked => {
                if let Some((parent, partner, _, _)) = self.adopt_asked.take() {
                    let _ = self.session.answer_adoption(parent, partner, false);
                }
            }
            QueueAsked => {
                if let Some(crate::QueueAsked::Lobby(name, _)) = self.queue_asked.take() {
                    let _ = self.session.answer_lobby(false, &name);
                }
            }
            // Never Esc's (`escape::left_alone`): only their close button and /q close them.
            Whisper => {}
            FriendSetup => self.friend_setup = None,
            // Never Esc's; any Esc while it's up turns the away message off (`App::game_escape`).
            AwayMessage => self.away_prompt = None,
        }
        escape::remove(&mut self.esc_order, id);
    }

    /// The window a press reached (`top_at`) goes on top of the others, and to the front of the Esc order, so Esc closes
    /// the one the player just touched. One Esc doesn't close (an NPC shop, the deal) stays out of the Esc order.
    pub(crate) fn press_esc(&mut self, top: Option<Top>) {
        if let Some(top) = top {
            self.front.raise(top);
        }
        self.sync_esc();
        if let Some(id) = esc_reached(top, self.menu.is_some()).filter(|id| self.esc_order.contains(id)) {
            escape::touch(&mut self.esc_order, id);
        }
    }

    /// Asks to wear an item.
    pub(crate) fn wear(&mut self, index: u16, location: u32) {
        self.last_wear = Some(control::now());
        let _ = self.session.wear(index, location);
    }

    /// An inventory item let go over the world: dropped, unless something open or a fresh wear holds it back.
    pub(crate) fn drop_on_ground(&mut self, index: u16, messages: &[String]) {
        let since_wear = self.last_wear.map(|at| control::now().saturating_duration_since(at));
        // Nothing is dropped on the ground while the refine window is open.
        if self.refine.is_some() {
            return;
        }
        let busy = self.trade.is_some() || self.talk_blocks() || self.shop.is_some();
        let mail = self.mail.list.frame.open || self.mail.compose.is_some() || self.mail.letter.is_some();
        let ammo = self.inventory.get(index).is_some_and(|item| item.kind == net::ITEM_AMMO && item.worn != 0);
        match ground_drop_refused(since_wear, busy, self.equipment.frame.open, self.storage.frame.open, mail, ammo) {
            None => self.move_item(Asked::Drop(index)),
            Some(Some(id)) => self.chat_line(messages.get(id).cloned().unwrap_or_default(), CHAT_ERROR),
            Some(None) => {}
        }
    }

    /// Uses an inventory item: consumables are used, equipment is put on.
    pub(crate) fn use_item(&mut self, index: u16, messages: &[String]) {
        if self.store_open() {
            return;
        }
        if let Some(Some(id)) = trade::refusal(self.trade.is_some(), trade::ItemAction::Use) {
            self.chat_line(messages.get(id).cloned().unwrap_or_default(), CHAT_ERROR);
            return;
        }
        let Some(item) = self.inventory.get(index) else { return };
        // While the refine window is open, a double click on equipment that is not worn puts it in (an unidentified one is
        // refused with a timed notice) instead of wearing it.
        if self.refine.is_some() && matches!(item.kind, net::ITEM_WEAPON | net::ITEM_ARMOR | net::ITEM_SHADOW_GEAR) && item.location != 0 && item.worn == 0 {
            let identified = item.identified;
            if let Some(window) = &mut self.refine
                && window.put(identified, control::now())
            {
                let _ = self.session.refine_select(index);
            }
            return;
        }
        // A package box the data lists opens its set pick (an open one closes first) instead of being used.
        if let Some(sets) = self.packages.get(&item.id) {
            let pick = package::PackagePick::new(index, item.id, sets.clone(), screen());
            self.package_pick = Some(pick);
            escape::touch(&mut self.esc_order, escape::WindowId::PackagePick);
            return;
        }
        // ponytail: a voucher asks to grow the inventory; how the real client lets the player ask isn't known.
        if VOUCHERS.contains(&item.id) {
            let _ = self.session.ask_expansion();
            return;
        }
        match item.kind {
            // A reform box is a delayed consume: using it only opens the window.
            net::ITEM_HEALING | net::ITEM_USABLE | net::ITEM_DELAY_CONSUME | net::ITEM_CASH => {
                let _ = self.session.use_item(index, self.account_id);
            }
            // An egg (armor worn nowhere) hatches from the egg list only.
            net::ITEM_ARMOR if item.location == 0 => {}
            // An item that binds once worn asks first.
            net::ITEM_WEAPON | net::ITEM_ARMOR | net::ITEM_SHADOW_GEAR if item.identified && item.bind == 1 => self.bind_asked = Some(index),
            net::ITEM_WEAPON | net::ITEM_ARMOR | net::ITEM_SHADOW_GEAR | net::ITEM_PET_ARMOR | net::ITEM_AMMO if item.identified => {
                let location = item.location;
                self.wear(index, location);
            }
            // A card asks what it can go into.
            net::ITEM_CARD => {
                self.card_asked = Some(index);
                let _ = self.session.card_list(index);
            }
            _ => {}
        }
    }

    /// Closes the shop's windows; a market or barter tells the server, which keeps the player busy until it hears.
    /// The shop's windows close without a deal: a market or barter says so, and so does an NPC shop.
    pub(crate) fn close_shop(&mut self) {
        let _ = match self.shop.take() {
            Some(shop) if shop.plain() => {
                self.end_deal_talk();
                self.session.quit_npc_trade()
            }
            Some(shop) => shop.market.map_or(Ok(()), |kind| self.session.close_market(kind)),
            None => Ok(()),
        };
    }

    pub(crate) fn close_cashshop(&mut self) {
        if self.cashshop.take().is_some() {
            let _ = self.session.close_cashshop();
        }
        self.cashshop_buy_asked = false;
    }

    /// Our own death: the NPC talk goes with nothing sent (the server has ended the script), the Buy / Sell / Cancel
    /// box, the shop lists and the shop setups close as their Cancel does, and our own shop or buying store as its Close
    /// does. The inventory, the storage, pick lists and the rest stay. An open game menu leaves the Esc order, so the
    /// dead one that follows joins it as the newest window.
    pub(crate) fn close_on_death(&mut self) {
        use escape::WindowId::*;
        if self.dialog.as_ref().is_some_and(|dialog| dialog.warp.is_none()) {
            self.dismiss_dialog();
        }
        self.close_deal_choice();
        self.close_shop();
        let open = [
            (VendSetup, self.vend_setup.is_some()),
            (BuyingStoreSetup, self.buying_setup.is_some()),
            (MyShop, self.my_shop.is_some()),
            (MyBuyingStore, self.my_buying_store.is_some()),
        ];
        for (id, _) in open.into_iter().filter(|(_, open)| *open) {
            self.close_esc(id);
        }
        escape::remove(&mut self.esc_order, GameMenu);
    }

    /// The deal-type question goes and its drag is dropped, with no word to the server (a map change, or Buy and Sell
    /// that say their own). The NPC it was for.
    pub(crate) fn drop_deal_choice(&mut self) -> Option<u32> {
        self.deal_frame.open = false;
        self.deal_frame.drop_drag();
        self.deal_choice.take()
    }

    /// The deal-type question closes without Buy or Sell (Cancel, Esc): the server hears the shop closed. A script's
    /// shop marks the player busy as it asks, and until then every NPC refuses to talk.
    pub(crate) fn close_deal_choice(&mut self) {
        if self.drop_deal_choice().is_some() {
            self.end_deal_talk();
            let _ = self.session.quit_npc_trade();
        }
    }

    /// An NPC deal ends (the Buy / Sell box's Cancel, the shop's Buy, Sell or Cancel): the talk that led to it closes as
    /// its Cancel and Close do, which the server hears. Already over (death, a map change), there's nothing to close.
    pub(crate) fn end_deal_talk(&mut self) {
        let Some(dialog) = &self.dialog else { return };
        if dialog.warp.is_some() {
            return;
        }
        if dialog.menu.is_some() {
            self.choose(true);
            return;
        }
        if dialog.say_window() {
            let _ = self.session.close_dialog(dialog.npc);
        }
        self.dismiss_dialog();
    }

    /// The deal-type question's Buy or Sell.
    pub(crate) fn choose_deal(&mut self, sell: bool) {
        if let Some(npc) = self.drop_deal_choice() {
            self.deal_chosen = true;
            let _ = self.session.choose_deal(npc, sell);
        }
    }

    /// The answer to a pick list: the row picked, Cancel, or Close.
    pub(crate) fn answer_pick(&mut self, choice: pick_list::PickChoice) {
        let Some((list, picking)) = self.pick.take() else { return };
        if matches!(choice, pick_list::PickChoice::Close) {
            return;
        }
        let picked = match choice {
            pick_list::PickChoice::Pick(row) => list.items.get(row),
            _ => None,
        };
        let _ = match (picking, picked) {
            (Picking::Card(card), Some(equip)) => self.session.insert_card(card, equip.index),
            // rathena keeps nothing for a card's list.
            (Picking::Card(_), None) => Ok(()),
            // The server waits for the Magnifier's answer, a cancel too.
            (Picking::Identify, item) => self.session.identify(item.map(|item| item.index)),
            // A making list unanswered isn't sent again: a cancel answers item 0.
            (Picking::Make, Some(item)) => {
                if forge::skips_material_window(self.me.job) {
                    self.session.make(item.id, [0, 0, 0])
                } else {
                    self.forge = Some(forge::Forge::new(list.frame.position, item.id));
                    Ok(())
                }
            }
            (Picking::Make, None) => self.session.make(0, [0, 0, 0]),
            // Cancel answers both with -1.
            (Picking::Cook(kind), item) => self.session.cook(kind, item.map_or(u32::MAX, |item| item.id)),
            (Picking::Arrow, item) => self.session.make_arrow(item.map_or(u32::MAX, |item| item.id)),
            // Both lists end with an answer, a cancel too.
            (Picking::Repair, item) => self.session.repair(item),
            // Both hold the player until answered; 0 starts nothing.
            (Picking::Spell, skill) => self.session.select_autospell(skill.map_or(0, |skill| skill.id)),
            (Picking::SkillSelect(why), skill) => self.session.select_skill(why, skill.map_or(0, |skill| skill.id as u16)),
            (Picking::Upgrade, item) => self.session.upgrade_weapon(item.map_or(u32::MAX, |item| u32::from(item.index))),
            // An egg list left unanswered is let go (rathena drops it on the next skill).
            (Picking::Hatch, Some(egg)) => {
                self.pet_window.egg = Some(egg.id);
                self.session.hatch(egg.index)
            }
            (Picking::Hatch, None) => Ok(()),
        };
    }

    pub(crate) fn forget_effect(&mut self, unit: u32, effect: u32) {
        let key = (unit != self.account_id).then_some(unit);
        self.effects.forget_effect(key, effect);
    }

    pub(crate) fn cancel_forge(&mut self) {
        if let Some(mut forge) = self.forge.take() {
            for slot in &mut forge.slots {
                if let Some(item) = slot.take() {
                    self.inventory.extend(vec![item]);
                }
            }
            let _ = self.session.make(0, [0, 0, 0]);
        }
    }

    pub(crate) fn ok_forge(&mut self) {
        if let Some(forge) = self.forge.take() {
            let materials =
                [forge.slots[0].as_ref().map_or(0, |i| i.id), forge.slots[1].as_ref().map_or(0, |i| i.id), forge.slots[2].as_ref().map_or(0, |i| i.id)];
            let _ = self.session.make(forge.item, materials);
        }
    }

    pub(crate) fn take_forge_slot(&mut self, slot: usize) {
        if let Some(forge) = &mut self.forge
            && let Some(item) = forge.take_slot(slot)
        {
            self.inventory.extend(vec![item]);
        }
    }

    /// Answers the bind question: OK wears the item.
    pub(crate) fn answer_bind(&mut self, yes: bool) {
        let Some(index) = self.bind_asked.take().filter(|_| yes) else { return };
        if let Some(location) = self.inventory.get(index).map(|item| item.location) {
            self.wear(index, location);
        }
    }

    /// A ground skill goes out; a Talkie Box carries the message typed for it.
    pub(crate) fn send_skill_at(&mut self, id: u16, level: u16, cell: [u16; 2]) -> std::io::Result<()> {
        match self.talkie_text.take().filter(|_| id == TALKIE_BOX) {
            Some(text) => self.session.use_skill_at_with_text(id, level, cell, &text),
            None => self.session.use_skill_at(id, level, cell),
        }
    }

    /// Closes the roulette's window; the server answers nothing.
    pub(crate) fn close_roulette(&mut self) {
        let _ = self.session.roulette(net::RouletteRequest::Close);
        self.roulette = None;
    }

    /// A command to the pet; sent back to its egg, it's gone and its window closes.
    pub(crate) fn pet_command(&mut self, command: u8) {
        let _ = self.session.pet_command(command);
        if command == net::PET_RETURN {
            (self.pet_id, self.pet) = (None, None);
            self.pet_window.frame.open = false;
        }
    }

    /// Feeding, from the command list or the menu: not while a mail is written, else asked first.
    pub(crate) fn ask_feed(&mut self, messages: &[String]) {
        if self.mail.compose.is_some() {
            self.chat_line(messages.get(pet::FEED_WHILE_MAIL).cloned().unwrap_or_default(), CHAT_ERROR);
        } else {
            self.pet_asked = Some(PetAsked::Feed);
        }
    }

    /// The pet window's rename button, on what the name box holds: turned down, or asked.
    pub(crate) fn ask_rename(&mut self) {
        let Some(pet) = &self.pet else { return };
        let name = self.pet_window.name(pet).to_owned();
        self.pet_window.typing = false;
        self.pet_asked = Some(match pet::rename_refusal(&name, pet::NAME_TOO_LONG) {
            Some(why) => PetAsked::Refused(why),
            None => PetAsked::Rename(name),
        });
    }

    /// Answers the pet question. Feeding: not while trading; without the pet's food in the bag it says so and sends
    /// nothing. Renaming: sent, the window shows the new name at once.
    pub(crate) fn answer_pet(&mut self, yes: bool, pets: &pet::Data, items: &HashMap<u32, ItemInfo>, messages: &[String]) {
        if !yes {
            return self.decline_pet();
        }
        match self.pet_asked.take() {
            Some(PetAsked::Feed) => {
                let food = self.pet.as_ref().and_then(|pet| pets.tables.food.get(&pet.monster)).copied();
                // ponytail: a pet the food table leaves out is fed, and the server decides.
                let has_food = food.is_none_or(|food| self.inventory.items.iter().any(|item| item.id == food));
                match pet::feeding(self.trade.is_some(), has_food) {
                    pet::Feeding::Trading => self.chat_line(messages.get(pet::FEED_WHILE_TRADING).cloned().unwrap_or_default(), CHAT_ERROR),
                    pet::Feeding::NoFood => {
                        let name = inventory::item_name(items, food.unwrap_or_default(), true, 0);
                        self.chat_line(rustnarok_client::messages::fill(messages.get(PET_NO_FOOD).map_or("", String::as_str), &[&name]), PET_NO_FOOD_COLOR);
                    }
                    pet::Feeding::Send => drop(self.session.pet_command(net::PET_FEED)),
                }
            }
            Some(PetAsked::Rename(name)) => {
                let _ = self.session.rename_pet(&name);
                if let Some(pet) = &mut self.pet {
                    pet.name = name;
                }
                self.pet_window.name_text = None;
            }
            Some(PetAsked::Refused(_)) | None => {}
        }
    }

    /// Our pet says a line for an act at a hunger, when it's fond enough of us to talk.
    pub(crate) fn pet_talk(&mut self, act: u8, hunger: u16) {
        if let Some(talk) = self.pet.as_ref().and_then(|pet| pet::talk(pet, act, hunger)) {
            let _ = self.session.pet_act(&talk);
        }
    }

    /// No to the pet question: a refused rename puts the old name back in the box.
    pub(crate) fn decline_pet(&mut self) {
        if let Some(PetAsked::Rename(_)) = self.pet_asked.take() {
            self.pet_window.name_text = None;
        }
    }

    /// The mercenary is gone (dismissed, its contract over, dead): its windows close. On a map change the server sends
    /// it again, so they stay as they were.
    pub(crate) fn forget_mercenary(&mut self, close: bool) {
        self.mercenary = None;
        self.mercenary_skills.clear();
        self.steering = mercenary::Steering::default();
        self.dismiss_asked = false;
        if close {
            self.mercenary_window.frame.open = false;
            self.mercenary_skill_list.frame.open = false;
        }
    }

    /// Answers the dismiss question: OK lets the mercenary go.
    pub(crate) fn answer_dismiss(&mut self, yes: bool, messages: &[String]) {
        self.dismiss_asked = false;
        if yes && self.mercenary.is_some() {
            let _ = self.session.mercenary_command(net::MERCENARY_DISMISS);
            self.forget_mercenary(true);
            // ponytail: rathena answers nothing; when the official client prints this isn't knowable.
            self.chat_line(messages.get(mercenary::RELEASED).cloned().unwrap_or_default(), CHAT_ITEM);
        }
    }

    /// Sends the mercenary or homunculus `id` at the monster under the cursor, or to the cell there; the order it now
    /// follows, if any.
    /// An Alt press for a companion (the mercenary, or the homunculus): on a monster it attacks it, at once with
    /// Shift, otherwise the first press marks it and a second on the same one sends the attack; on the ground it goes
    /// there. False when that companion isn't out (Alt does nothing special then).
    pub(crate) fn companion_press(&mut self, homunculus: bool, cursor: [f32; 2], shift: bool) -> bool {
        let id = if homunculus { self.homunculus_id.filter(|id| self.units.contains_key(id)) } else { self.mercenary.as_ref().map(|hired| hired.id) };
        let Some(id) = id else { return false };
        let monster = match hovered(&self.hit_boxes, cursor, false) {
            Some(Owner::Unit(target)) if self.units.get(&target).is_some_and(|actor| actor.kind == MONSTER) => Some(target),
            _ => None,
        };
        let order = match monster {
            Some(target) => {
                let (mark, attack) = companion_mark(self.companion_mark, id, target, shift);
                self.companion_mark = mark;
                // ponytail: rathena reads non-zero as "keep attacking" and says the client sends 0; 1 keeps it at it.
                attack.then(|| {
                    let _ = self.session.act_npc(id, target, 1);
                    mercenary::Order::Attack(target)
                })
            }
            None => {
                self.companion_mark = None;
                self.ground_cell(cursor).filter(|&cell| self.world.gat.walkable(cell)).map(|cell| {
                    let _ = self.session.move_npc(id, cell.map(|value| value as u16));
                    mercenary::Order::Move(self.player.cell)
                })
            }
        };
        if let Some(order) = order {
            let steering = if homunculus { &mut self.homunculus_steering } else { &mut self.steering };
            steering.order = Some(order);
        }
        true
    }

    /// Calls the mercenary or homunculus `id` back to the player when `steering` says so; an attack order lasts while
    /// its target is there.
    pub(crate) fn follow_player(&mut self, id: u32, homunculus: bool, now: Instant) {
        let Some(cell) = self.units.get(&id).map(|actor| actor.cell) else { return };
        let steering = if homunculus { &mut self.homunculus_steering } else { &mut self.steering };
        if let Some(mercenary::Order::Attack(target)) = steering.order
            && self.units.get(&target).is_none_or(|actor| actor.remove_at.is_some())
        {
            steering.order = None;
        }
        if steering.should_call(cell, self.player.cell, now) {
            let _ = self.session.move_to_owner(id);
        }
    }

    /// Uses a skill of the mercenary's or the homunculus's.
    pub(crate) fn use_companion_skill(&mut self, id: u16, level: u16) {
        if self.homunculus_skills.iter().any(|skill| skill.id == id) {
            self.use_homunculus_skill(id, level);
        } else {
            self.use_mercenary_skill(id, level);
        }
    }

    /// Uses one of the homunculus's skills: on the homunculus at once when it's a self skill, otherwise aimed.
    pub(crate) fn use_homunculus_skill(&mut self, id: u16, level: u16) {
        let (Some(unit), Some(skill)) = (self.homunculus_id, self.homunculus_skills.iter().find(|skill| skill.id == id)) else { return };
        let level = level.clamp(1, skill.level.max(1));
        if skill.kind & net::Skill::SELF != 0 {
            let _ = self.session.use_skill(id, level, unit);
        } else if skill.kind & (net::Skill::ENEMY | net::Skill::GROUND | net::Skill::FRIEND) != 0 {
            self.targeting = Some((id, level));
        }
    }

    /// The homunculus is gone: its windows close when asked to. On a map change the server sends it again, so they
    /// stay as they were.
    pub(crate) fn forget_homunculus(&mut self, close: bool) {
        self.homunculus = None;
        self.homunculus_id = None;
        self.homunculus_skills.clear();
        self.homunculus_steering = mercenary::Steering::default();
        self.homunculus_asked = None;
        self.homunculus_warned = None;
        self.homunculus_window.name_text = None;
        self.homunculus_window.typing = false;
        if close {
            self.homunculus_window.frame.open = false;
            self.homunculus_skill_list.frame.open = false;
        }
    }

    /// The homunculus window's rename button, on what the name box holds: turned down, or asked.
    pub(crate) fn ask_homunculus_rename(&mut self) {
        let Some(homunculus) = &self.homunculus else { return };
        let name = self.homunculus_window.name(homunculus).to_owned();
        self.homunculus_window.typing = false;
        self.homunculus_asked = Some(match pet::rename_refusal(&name, homunculus::NAME_TOO_LONG) {
            Some(why) => HomunculusAsked::Refused(why),
            None => HomunculusAsked::Rename(name),
        });
    }

    /// Answers the homunculus question. Feeding: not while trading. Deleting: it's gone. Renaming: sent (rathena turns
    /// down a second one).
    pub(crate) fn answer_homunculus(&mut self, yes: bool, messages: &[String]) {
        if !yes {
            return self.decline_homunculus();
        }
        match self.homunculus_asked.take() {
            Some(HomunculusAsked::Feed) if self.trade.is_some() => {
                self.chat_line(messages.get(homunculus::FEED_WHILE_TRADING).cloned().unwrap_or_default(), CHAT_ERROR);
            }
            Some(HomunculusAsked::Feed) => drop(self.session.homunculus_command(net::HOMUNCULUS_FEED)),
            Some(HomunculusAsked::Delete) => {
                let _ = self.session.homunculus_command(net::HOMUNCULUS_DELETE);
                self.forget_homunculus(true);
            }
            Some(HomunculusAsked::Rename(name)) => {
                let _ = self.session.rename_homunculus(&name);
                self.homunculus_window.name_text = None;
            }
            Some(HomunculusAsked::Refused(_)) | None => {}
        }
    }

    /// No to the homunculus question: a refused rename puts the old name back in the box.
    pub(crate) fn decline_homunculus(&mut self) {
        if let Some(HomunculusAsked::Rename(_)) = self.homunculus_asked.take() {
            self.homunculus_window.name_text = None;
        }
    }

    /// Uses one of the mercenary's skills: on the mercenary at once when it's a self skill, otherwise aimed.
    pub(crate) fn use_mercenary_skill(&mut self, id: u16, level: u16) {
        let (Some(mercenary), Some(skill)) = (&self.mercenary, self.mercenary_skills.iter().find(|skill| skill.id == id)) else { return };
        let level = level.clamp(1, skill.level.max(1));
        if skill.kind & net::Skill::SELF != 0 {
            let _ = self.session.use_skill(id, level, mercenary.id);
        } else if skill.kind & (net::Skill::ENEMY | net::Skill::GROUND | net::Skill::FRIEND) != 0 {
            self.targeting = Some((id, level));
        }
    }

    /// Presses a hotkey slot: uses the item it holds (the first stack of it carried).
    pub(crate) fn press_hotkey(&mut self, slot: usize, messages: &[String]) {
        if let Some(Some(net::Hotkey { skill: true, id, count })) = self.hotkeys.keys.get(slot).copied() {
            return self.use_skill(id as u16, count.max(1) as u16);
        }
        if let Some(Some(net::Hotkey { skill: false, id, .. })) = self.hotkeys.keys.get(slot).copied()
            && let Some(index) = self.inventory.items.iter().find(|item| item.id == id && item.worn == 0).map(|item| item.index)
        {
            self.use_item(index, messages);
        }
    }

    /// Units locked together, turned to stone or frozen hold still on the frame they had when caught; the others move
    /// again.
    pub(crate) fn hold_locked(&mut self) {
        let now = control::now();
        let me = self.account_id;
        let locks = &self.locks;
        let actors = std::iter::once((me, &mut self.player)).chain(self.units.iter_mut().map(|(id, actor)| (*id, actor)));
        for (id, actor) in actors {
            actor.held = (locked_with(locks, id) > 0 || actor::stilled(actor.body_state)).then(|| actor.held.unwrap_or(now));
        }
    }

    pub(crate) fn chat_line(&mut self, text: String, color: [u8; 3]) {
        self.chat.push(text, color);
    }

    /// A chat line of a kind its colour doesn't tell (whispers share the broadcasts' yellow).
    pub(crate) fn chat_line_kind(&mut self, text: String, color: [u8; 3], kind: chat::Kind) {
        self.chat.push_kind(text, color, kind);
    }

    /// Starts the attacker's swing now; the number, the flinch and the sparks come when the hit lands, which is when
    /// this returns (now, for what isn't a hit).
    /// The numbers shown on the player in the last 3 s: amount, kind and how long ago (for the test driver).
    pub(crate) fn hits_taken(&self, now: Instant) -> Vec<(i32, &'static str, u64)> {
        crate::hits_taken(&self.damages, now)
    }

    pub(crate) fn act(&mut self, act: net::Act, tables: &LookTables, grf: &Grf) -> Instant {
        // Sitting down and standing up.
        if matches!(act.kind, 2 | 3) {
            let who = if act.source == self.account_id { Some(&mut self.player) } else { self.units.get_mut(&act.source) };
            if let Some(actor) = who {
                actor.sitting = act.kind == 2;
            }
            return Instant::now();
        }
        // Picking an item up: bend toward it.
        if act.kind == 1 {
            let item = self.ground.get(&act.target).map(|item| item.at);
            let picker = if act.source == self.account_id { Some(&mut self.player) } else { self.units.get_mut(&act.source) };
            if let Some(picker) = picker.filter(|actor| actor.kind == PLAYER) {
                if let Some(cell) = item {
                    picker.face(cell);
                }
                let duration = picker.sprites.as_ref().and_then(|sprites| sprites.action_ms(actor::PICKUP, picker.direction)).unwrap_or(500.0);
                picker.play(actor::PICKUP, Instant::now(), duration, false);
            }
            return Instant::now();
        }
        // Only hits animate (normal, endure, multi-hit, critical, lucky dodge, ...).
        if !matches!(act.kind, 0 | 4 | 8 | 9 | 10 | 11 | 13) {
            return Instant::now();
        }
        let me = self.account_id;
        let target_cell = if act.target == me { Some(self.player.cell) } else { self.units.get(&act.target).map(|actor| actor.cell) };
        // A tick of poison, bleeding, ... comes as a hit from the unit on itself: no one swings.
        let source = if act.source == act.target {
            None
        } else if act.source == me {
            Some(&mut self.player)
        } else {
            self.units.get_mut(&act.source)
        };
        let mut hit_ms = None;
        let mut bow = false;
        if let Some(source) = source {
            if let Some(cell) = target_cell {
                source.face(cell);
            }
            source.note_hit(&act, crate::control::now());
            let attack = source.attack_motion(tables);
            bow = source.holds_bow(tables);
            let scale = actor::attack_scale(act.source_speed, bow);
            source.play_at_pace(attack, Instant::now(), scale, false);
            source.stand_ready();
            hit_ms = source.sprites.as_ref().and_then(|sprites| sprites.hit_ms(attack * 8 + usize::from(source.direction % 8), scale));
        }
        // A bow shoots its arrow at the swing's hit frame; the hit lands with it.
        if let Some(ms) = hit_ms.filter(|_| bow) {
            self.shoot_arrow(grf, act.source, act.target, ms);
        }
        let hit_ms = hit_ms.map(|ms| actor::bow_flight(ms, bow));
        self.show_hit(&act, hit_ms, MULTI_HIT_DELAY, HitFrom::Attack);
        hit_lands(hit_ms, act.source_speed)
    }

    /// A unit's name for a battle message: ours, the one the map server told, else "Someone".
    fn battle_name(&self, id: u32, messages: &[String]) -> String {
        let name = if id == self.account_id { self.me.name.as_str() } else { self.units.get(&id).map_or("", |actor| actor.name.as_str()) };
        // Names come as "name#party": only the name shows.
        let name = crate::actor::shown_name(name);
        if name.is_empty() { messages.get(BATTLE_SOMEONE).map_or("Someone", String::as_str).trim_end_matches('#').to_owned() } else { name.to_owned() }
    }

    /// The battle messages of a hit (categories 16 and 17): see `chat::battle_line`.
    pub(crate) fn battle_lines(&mut self, act: &net::Act, messages: &[String]) {
        let me = self.account_id;
        let role = |id: u32| {
            if id == me {
                chat::Role::Me
            } else if self.party.as_ref().is_some_and(|party| party.members.iter().any(|member| member.info.account == id)) {
                chat::Role::Party
            } else {
                chat::Role::Other
            }
        };
        let (source, target) = ((role(act.source), self.battle_name(act.source, messages)), (role(act.target), self.battle_name(act.target, messages)));
        if let Some((text, color, kind)) = chat::battle_line(messages, (source.0, &source.1), (target.0, &target.1), act.damage + act.left_damage) {
            self.chat_line_kind(text, color, kind);
        }
    }

    /// The numbers of a hit as it lands: split over a multi-hit's hits (with the running total over monsters),
    /// yellow for a critical, "Lucky" for a lucky dodge, MISS for no damage (a critical's too), none for −30000.
    /// The numbers (and the flinch) of a hit, landing `hit_ms` after now (the attacker's "atk" frame), or after its
    /// attack motion when its sprite doesn't say.
    pub(crate) fn show_hit(&mut self, act: &net::Act, hit_ms: Option<f32>, gap: Duration, from: HitFrom) {
        let me = self.account_id;
        let known = act.target == me || self.units.contains_key(&act.target) || self.skill_units.contains_key(&act.target);
        if preamble(act) || lands_nowhere(from, known) {
            return;
        }
        let target = (act.target != me).then_some(act.target);
        let hit = match target {
            None => Some(&self.player),
            Some(id) => self.units.get(&id),
        };
        let on_player = red_number(hit.map(|actor| actor.job), target.is_some_and(|id| self.skill_units.contains_key(&id)));
        // Hits drift diagonally away from where the target faces.
        let drift = hit.map_or([1.0, 1.0], |actor| actor::number_drift(actor.rot, actor.facing_from_server));
        // A swing's left-hand damage (a katar's, the second weapon's) is a number of its own after the right hand's.
        let attacker = if act.source == me { Some(&self.player) } else { self.units.get(&act.source) };
        let left = left_hand_number(from, act.left_damage, attacker.map(|actor| actor.job));
        let amount = act.damage;
        let lands = hit_lands(hit_ms, act.source_speed);
        let flinch = (amount > 0 && !endured(act.kind, from)).then_some(act.target_speed as f32);
        let kind = match act.kind {
            11 => DamageKind::Lucky,
            kind if misses(kind, amount + left.unwrap_or(0)) => {
                // MISS shows over the attacker: white when it's a monster or an NPC, red otherwise.
                let attacker = if act.source == me { Some(&self.player) } else { self.units.get(&act.source) };
                let red = attacker.is_none_or(|actor| !(actor::is_monster_job(actor.job) || actor::is_npc_job(actor.job)));
                let over = (act.source != me).then_some(act.source);
                for miss in 0..miss_count(self.show_miss, from, act.kind, act.hits) {
                    self.damages.push(Damage {
                        target: over,
                        amount,
                        start: lands + gap * miss,
                        kind: DamageKind::Miss { red },
                        flinch: None,
                        drift,
                        source: None,
                    });
                }
                return;
            }
            10 | 13 => DamageKind::Critical,
            _ => DamageKind::Hit { taken: on_player, sp: act.sp },
        };
        let hits = if amount > 0 { i32::from(act.hits.max(1)) } else { 1 };
        // A swing's critical has its own sound (EF_HIT2's) in place of the weapon's hit sound.
        let heard = (from != HitFrom::Attack || kind != DamageKind::Critical).then_some(act.source);
        for hit in 0..hits {
            let start = lands + gap * hit as u32;
            self.damages.push(Damage { target, amount: amount / hits, start, kind, flinch, drift, source: heard.filter(|_| amount > 0) });
            if shows_total(hits, from) && !on_player {
                self.damages.push(Damage { target, amount: amount / hits * (hit + 1), start, kind: DamageKind::Combo, flinch: None, drift, source: None });
            }
        }
        // ponytail: a multi-hit swing's left hand (no total with it); a katar never double-attacks.
        if let Some(left) = left {
            self.damages.push(Damage { target, amount: left, start: lands + LEFT_HAND_DELAY, kind, flinch, drift, source: heard });
        }
    }
}

/// When a hit lands: `hit_ms` from now, else after the swing's `speed`.
/// The key the window Esc knows as `id` is drawn under (`front::place`): a panel's own, or its part's window.
fn drawn_as(id: escape::WindowId) -> Top {
    use escape::WindowId as W;
    let panel = match id {
        W::Inventory => Panel::Inventory,
        W::Equipment => Panel::Equipment,
        W::Skills => Panel::Skills,
        W::StorageCategory(tab) => Panel::StorageCategory(tab),
        W::StorageSearch => Panel::StorageSearch,
        W::Party => Panel::Party,
        W::Status => Panel::Status,
        W::Guild => Panel::Guild,
        W::Clan => Panel::Clan,
        W::Cart => Panel::Cart,
        W::Pet => Panel::Pet,
        W::Mercenary => Panel::Mercenary,
        W::MercenarySkills => Panel::MercenarySkills,
        W::Homunculus => Panel::Homunculus,
        W::HomunculusSkills => Panel::HomunculusSkills,
        _ => match front::place(Top::Esc(id)) {
            front::Place::Window(key) => return key,
            _ => return Top::Esc(id),
        },
    };
    Top::Panel(panel)
}

fn hit_lands(hit_ms: Option<f32>, speed: i32) -> Instant {
    Instant::now() + Duration::from_secs_f32(hit_ms.unwrap_or(speed.max(0) as f32) / 1000.0)
}

/// Whether a hit's number is red: on anything but monsters, NPCs and skill units on the ground (Ice Wall, traps), so on
/// players (us too), homunculi and mercenaries. `job` is the hit unit's, None when it isn't a unit seen.
// ponytail: a skill unit's numbers take a monster's white.
fn red_number(job: Option<u16>, ground_unit: bool) -> bool {
    !ground_unit && job.is_none_or(|job| !(actor::is_monster_job(job) || actor::is_npc_job(job)))
}

/// The damage that marks a hit with no number: −30000, whatever the hit's type (a splash skill's preamble on its first
/// target, Grimtooth's; some servers' extra skill hits). Its hit effects, and no number, MISS or flinch.
const NO_NUMBER: i32 = -30_000;

pub(crate) fn preamble(act: &net::Act) -> bool {
    act.damage == NO_NUMBER
}

/// Whether a swing's hit shows nothing: its target is no unit we know (not us, a unit or a skill unit). The game's swing
/// handler drops the hits then (no number, no MISS), though the attacker still swings; some servers send swings at
/// made-up targets, which came out as a red MISS over the attacker every 200 ms.
// ponytail: swings only; a skill's hit on an unknown target keeps its numbers until its own handler is read.
fn lands_nowhere(from: HitFrom, known: bool) -> bool {
    from == HitFrom::Attack && !known
}

/// Whether a hit shows MISS: no damage, a critical too; a lucky dodge shows its own.
// ponytail: any other negative damage counts as none; the game draws it as a positive number in the heal style.
fn misses(kind: u8, damage: i32) -> bool {
    kind != 11 && damage <= 0
}

/// How many MISSes a miss shows: one, a skill's multi-hit one per hit, none while /miss is off.
fn miss_count(shown: bool, from: HitFrom, kind: u8, hits: u16) -> u32 {
    match (shown, from, kind) {
        (false, ..) => 0,
        (true, HitFrom::Skill, 8 | 9 | 13) => u32::from(hits.max(1)),
        _ => 1,
    }
}

/// Whether a hit doesn't flinch its target: misses aside, an endured hit or a lucky dodge. A skill's endured multi-hit
/// does flinch (each hit comes with a running total, which no longer counts as endured), and so does every hit from a
/// skill's ground unit.
/// A splash's other target doesn't flinch when it endures (type 14).
fn endured(kind: u8, from: HitFrom) -> bool {
    match from {
        HitFrom::Attack => matches!(kind, 4 | 9 | 11),
        HitFrom::Skill => matches!(kind, 4 | 11),
        HitFrom::Splash => kind == 14,
        HitFrom::Unit => false,
    }
}

/// Whether a monster's hits show the running total too: a multi-hit's, and every hit from a skill's ground unit.
fn shows_total(hits: i32, from: HitFrom) -> bool {
    hits > 1 || from == HitFrom::Unit
}

/// How long after a swing's first number its left-hand number comes.
const LEFT_HAND_DELAY: Duration = Duration::from_millis(350);

/// A swing's left-hand number, when its attacker (by job) shows one: the Assassin (12), every job past 4000, and the
/// NPC (45 – 999) and 10001 – 19998 ranges. Other attackers' left-hand damage isn't shown.
fn left_hand_number(from: HitFrom, damage: i32, attacker: Option<u16>) -> Option<i32> {
    let shows = |job: u16| job == 12 || job > 4000 || (45..1000).contains(&job) || (10001..=19998).contains(&job);
    (from == HitFrom::Attack && damage > 0 && attacker.is_some_and(shows)).then_some(damage)
}

/// Trading or storage always locks the world; an open deal does, except while our own cast bar is up.
fn world_lock(trade_or_storage: bool, deal: bool, casting: bool) -> bool {
    trade_or_storage || (deal && !casting)
}

/// The monster the wheel moves to among `near` (distance, id): the nearest when `current` isn't among them, else the
/// next farther one for a wheel toward you (`rows` < 0) and the next nearer away from you, round the ends.
fn cycled(mut near: Vec<(i32, u32)>, current: Option<u32>, rows: i32) -> Option<u32> {
    near.sort_unstable();
    let at = current.and_then(|current| near.iter().position(|&(_, id)| id == current));
    let next = at.map_or(0, |at| (at as i32 + if rows > 0 { -1 } else { 1 }).rem_euclid(near.len() as i32) as usize);
    near.get(next).map(|&(_, id)| id)
}

#[cfg(test)]
mod tests {
    /// The `Frame` fields of each module, as (in `Game::frames`, moved by the module's own code). The second kind:
    /// a frame docked to another window, behind a `drag_to` of its module that does more than move it, or fixed.
    const FRAMES: &[(&str, usize, usize)] = &[
        ("achievement", 1, 0),
        ("bank", 1, 0),
        ("basic_info", 1, 0),
        ("battle_queue", 1, 0),
        ("booking_window", 1, 0),
        ("buying", 2, 0),
        ("cart_choice", 1, 0),
        ("cashshop", 1, 0),
        ("catalog", 1, 0),
        // A torn-off tab's window moves with the chat's own code.
        ("chat", 0, 1),
        ("chatroom", 1, 0),
        ("clan", 1, 0),
        ("cutin", 1, 0),
        ("dressroom", 1, 0),
        ("emotion_list", 1, 0),
        ("enchant", 1, 0),
        ("equipment", 1, 0),
        ("escape", 1, 0),
        ("forge", 1, 0),
        // Its sliders are dragged with it.
        ("game_settings", 0, 1),
        ("grade", 1, 0),
        ("guild", 1, 0),
        // The companion, its tip and its create window keep their places by each other.
        ("guild_companion", 0, 3),
        // The skill list's height is its rows'.
        ("homunculus", 1, 1),
        ("hotkeys", 2, 0),
        ("inventory", 1, 0),
        ("laphine", 1, 0),
        ("macros", 1, 0),
        // The three mail windows move as the mailbox says.
        ("mail", 0, 3),
        ("material", 1, 0),
        ("memorial", 1, 0),
        ("mercenary", 1, 0),
        // Dragged, resized and scrolled by `Merge::drag_to`.
        ("merge", 0, 1),
        ("minimap_window", 1, 0),
        ("monster_info", 1, 0),
        // Its side windows go with it.
        ("navi_window", 0, 2),
        ("npc_input", 1, 0),
        ("npc_say", 1, 0),
        ("package", 1, 0),
        // The window docked right of the party window.
        ("party", 1, 1),
        ("pet", 1, 0),
        // Its scroll thumb is dragged with it.
        ("pick_list", 0, 1),
        ("quest", 2, 0),
        ("ranking", 1, 0),
        ("refine", 1, 0),
        ("reform", 1, 0),
        ("reputation", 1, 0),
        // The game doesn't move it.
        ("roulette", 0, 1),
        // The two shop windows resize and scroll in `Shop::drag_to`; the amount box sits on them.
        ("shop", 0, 2),
        ("shortcut_window", 0, 1),
        ("skills", 1, 0),
        ("status", 1, 0),
        ("storage", 2, 0),
        ("stylist", 1, 0),
        ("trade", 1, 0),
        ("vend", 4, 0),
        // The 1:1 chat windows move by `Talks::drag_to`.
        ("whisper", 1, 1),
    ];

    /// The windows a press reaches without an entry of their own in `top_at`, and why.
    const REACHED_OTHERWISE: &[(&str, &str)] = &[
        ("Inventory", "a panel: `window_at`"),
        ("Equipment", "a panel"),
        ("Skills", "a panel"),
        ("StorageCategory", "a panel"),
        ("StorageSearch", "a panel"),
        ("Party", "a panel"),
        ("Status", "a panel"),
        ("Guild", "a panel"),
        ("Clan", "a panel"),
        ("Cart", "a panel"),
        ("Pet", "a panel"),
        ("Mercenary", "a panel"),
        ("MercenarySkills", "a panel"),
        ("Homunculus", "a panel"),
        ("HomunculusSkills", "a panel"),
        ("SkillDelay", "beside the description, inside its area"),
        ("Capturing", "the taming cursor: no area"),
        ("GuildCreate", "the Guild Companion's hit"),
        ("GuildDisband", "the Guild Companion's hit"),
        ("GuildTip", "the Guild Companion's hit"),
        ("QuestNotice", "the quest icon, `Top::QuestIcon`"),
    ];

    /// A window missing from `top_at` is drawn but lets every press through to the world: each `WindowId` is named
    /// there, or here with what reaches it instead.
    #[test]
    fn top_at_names_every_window() {
        let source = include_str!("game.rs");
        let body = &source[source.find("pub(crate) fn top_at(").unwrap()..source.find("self.front.pick(hits").unwrap()];
        let whole = |at: usize, len: usize| {
            !body[..at].ends_with(|before: char| before.is_alphanumeric()) && !body[at + len..].starts_with(|next: char| next.is_alphanumeric())
        };
        let named = |name: &str| body.match_indices(name).any(|(at, _)| whole(at, name.len()));
        for id in escape::WindowId::ALL {
            let name = format!("{id:?}");
            let name = name.split('(').next().unwrap();
            let otherwise = REACHED_OTHERWISE.iter().any(|&(other, _)| other == name);
            assert!(named(name) != otherwise, "{name}: in `top_at` or in REACHED_OTHERWISE, one of the two");
        }
    }

    /// A window whose frame is in no list can be grabbed but never moves: every `Frame` field of a window module is
    /// counted here, so a new one is put in `Game::frames` (or its module's own code moves it, and `FRAMES` says so).
    #[test]
    fn frames_are_all_listed() {
        let is_frame = |line: &str| {
            let Some((_, kind)) = line.trim().trim_end_matches(',').split_once(": ") else { return false };
            let kind = kind.trim_start_matches("window::");
            !line.contains('(') && !line.contains('{') && ["Frame", "Option<Frame>"].contains(&kind)
                || kind.starts_with("[Frame;")
                || kind.starts_with("[Option<Frame>;")
        };
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let fields = text.lines().filter(|line| is_frame(line)).count();
            if fields > 0 {
                found.push((path.file_stem().unwrap().to_string_lossy().into_owned(), fields));
            }
        }
        found.sort();
        let listed: Vec<(String, usize)> = FRAMES.iter().map(|&(module, here, own)| (module.to_owned(), here + own)).collect();
        assert_eq!(found, listed, "a window's `Frame` field isn't in `Game::frames` (game.rs): add it there, then count it in FRAMES");
        // The list itself: one entry for each frame counted as in it (a storage category's stands for all eight).
        let source = include_str!("game.rs");
        let body = &source[source.find("pub(crate) fn frames(").unwrap()..source.find("pub(crate) fn esc_open(").unwrap()];
        let entries = body.matches("own(&mut ").count() + body.matches("title(&mut ").count();
        // The storage's Search window is a second `Category`, Change Material and Upgrade share one window type, and
        // another player's equipment is a second `Equipment`.
        assert_eq!(entries, FRAMES.iter().map(|&(_, here, _)| here).sum::<usize>() + 1 + 2 + 1);
        // The frames their modules move are docked to too: one `kept` each in `dock_rects`, and the NPC menu's (a
        // `Game` field).
        let docked = &source[source.find("pub(crate) fn dock_rects(").unwrap()..source.find("pub(crate) fn esc_open(").unwrap()];
        assert_eq!(docked.matches("kept(").count(), FRAMES.iter().map(|&(_, _, own)| own).sum::<usize>() + 1, "a frame its module moves isn't in `dock_rects`");
    }

    use super::*;

    #[test]
    fn the_wheel_moves_the_target_nearest_first_and_wraps() {
        let near = vec![(9, 30), (2, 10), (5, 20)];
        assert_eq!(cycled(near.clone(), None, -1), Some(10), "no target yet: the nearest");
        assert_eq!(cycled(near.clone(), Some(99), 1), Some(10), "the target left the 15 cells: the nearest");
        assert_eq!(cycled(near.clone(), Some(10), -1), Some(20), "toward you: farther");
        assert_eq!(cycled(near.clone(), Some(30), -1), Some(10), "round the far end");
        assert_eq!(cycled(near.clone(), Some(10), 1), Some(30), "away from you: nearer, round the near end");
        assert_eq!(cycled(Vec::new(), Some(10), 1), None, "no monster near");
    }

    #[test]
    fn locks_the_world_while_trading_or_dealing() {
        assert!(!world_lock(false, false, false));
        assert!(world_lock(true, false, false) && world_lock(true, false, true), "trade or storage, cast or not");
        assert!(world_lock(false, true, false), "a shop open");
        assert!(!world_lock(false, true, true), "a shop open while our cast bar is up");
    }

    #[test]
    fn hits_on_ice_wall_show_white() {
        // A player, a monster (Poring), an Ice Wall's unit, and an unknown target.
        assert!(red_number(Some(0), false));
        assert!(!red_number(Some(1002), false));
        assert!(!red_number(None, true));
        assert!(red_number(None, false));
    }
    use rustnarok_client::map::Gat;

    #[test]
    fn a_swings_left_hand_is_a_number_of_its_own() {
        // An Assassin's and an Assassin Cross's katar; a Kagerou's second dagger.
        assert_eq!(left_hand_number(HitFrom::Attack, 80, Some(12)), Some(80));
        assert_eq!(left_hand_number(HitFrom::Attack, 80, Some(4013)), Some(80));
        assert_eq!(left_hand_number(HitFrom::Attack, 80, Some(4211)), Some(80));
        // Not for a Knight, a Rogue or a monster, without left-hand damage, or for a skill.
        assert_eq!(left_hand_number(HitFrom::Attack, 80, Some(7)), None);
        assert_eq!(left_hand_number(HitFrom::Attack, 80, Some(17)), None);
        assert_eq!(left_hand_number(HitFrom::Attack, 80, Some(1002)), None);
        assert_eq!(left_hand_number(HitFrom::Attack, 0, Some(12)), None);
        assert_eq!(left_hand_number(HitFrom::Skill, 80, Some(12)), None);
        assert_eq!(left_hand_number(HitFrom::Attack, 80, None), None);
        assert_eq!(LEFT_HAND_DELAY, MULTI_HIT_DELAY + MULTI_HIT_DELAY / 4 + MULTI_HIT_DELAY / 2);
    }

    #[test]
    fn skill_hits_flinch_and_total_as_the_game() {
        // An endured hit: an attack's double and a skill's single don't flinch; a skill's multi-hit and a ground unit's do.
        assert!(endured(9, HitFrom::Attack) && endured(4, HitFrom::Skill));
        assert!(!endured(9, HitFrom::Skill) && !endured(4, HitFrom::Unit) && !endured(9, HitFrom::Unit));
        // A splash's other target: endured (14) it doesn't flinch, else (5) it does; on Napalm Beat's whole path, 14 does.
        assert!(endured(14, HitFrom::Splash) && !endured(5, HitFrom::Splash) && !endured(14, HitFrom::Skill));
        // A ground unit's single hit shows the total; a skill's single hit doesn't.
        assert!(shows_total(1, HitFrom::Unit) && !shows_total(1, HitFrom::Skill) && shows_total(2, HitFrom::Skill));
        // −30000 shows the hit effects alone, whatever the type (Grimtooth's preamble is type 6; a server sends it on a
        // multi-hit or a critical too); a real miss (0) and a hit aren't one.
        let act = |kind, damage| net::Act { source: 1, target: 2, source_speed: 432, target_speed: 288, damage, sp: false, hits: 1, kind, left_damage: 0 };
        assert!(preamble(&act(6, -30000)) && preamble(&act(8, -30000)) && preamble(&act(10, -30000)));
        assert!(!preamble(&act(8, 0)) && !preamble(&act(8, 120)) && !preamble(&act(6, 50)));
        // A critical of 0 is a MISS like any hit of 0; a lucky dodge isn't, and a critical that hits isn't.
        assert!(misses(10, 0) && misses(13, 0) && misses(0, 0) && misses(8, -1));
        assert!(!misses(11, 0) && !misses(10, 1627) && !misses(0, 977));
        assert_eq!([miss_count(true, HitFrom::Attack, 0, 1), miss_count(true, HitFrom::Skill, 8, 3), miss_count(true, HitFrom::Attack, 8, 3)], [1, 3, 1]);
        assert_eq!([miss_count(false, HitFrom::Attack, 0, 1), miss_count(false, HitFrom::Skill, 8, 3)], [0, 0]);
        // A swing at a target we don't know shows nothing (a made-up target's crit of 0 was a MISS); a known one does,
        // and a skill's hit isn't held back.
        assert!(lands_nowhere(HitFrom::Attack, false) && !lands_nowhere(HitFrom::Attack, true));
        assert!(!lands_nowhere(HitFrom::Skill, false) && !lands_nowhere(HitFrom::Splash, false) && !lands_nowhere(HitFrom::Unit, false));
    }

    #[test]
    fn units_block_where_they_stand() {
        let gat = Gat { width: 30, height: 30, cells: vec![([0.0; 4], 0); 900] };
        let now = Instant::now();
        let mut units = HashMap::new();
        let mut monster = Actor::new("Poring".into(), None, [10, 10], 0, 150);
        monster.job = 1002;
        units.insert(1, monster);
        let skill_units = HashMap::new();
        let goal = |units: &HashMap<u32, Actor>, from: [i32; 2], click: [i32; 2]| {
            let taken = blocked_cells(units, &skill_units, now);
            world::walk_goal(click, from, |cell| gat.walkable(cell) && !taken.contains(&cell), |cell| world::find_path(&gat, from, cell).is_some())
        };
        // A standing monster on (10, 10): a click there from (15, 12) goes to (11, 10).
        assert_eq!(goal(&units, [15, 12], [10, 10]), Some([11, 10]));
        // Walking, it blocks nothing.
        units.get_mut(&1).unwrap().walk_from([10, 10], [8, 8], vec![[10, 11], [10, 12]], now, now, true);
        assert_eq!(goal(&units, [15, 12], [10, 10]), Some([10, 10]));
        // Stopped on (12, 10), it blocks that cell.
        units.get_mut(&1).unwrap().stop_at([12, 10]);
        assert!(blocked_cells(&units, &skill_units, now).contains(&[12, 10]));
        // A dead one still blocks while it fades.
        units.get_mut(&1).unwrap().remove_at = Some(now + std::time::Duration::from_secs(1));
        assert!(blocked_cells(&units, &skill_units, now).contains(&[12, 10]));
        // An Ice Wall blocks its cell; a dummy unit (0x86), Safety Wall (0x7e), Pneuma (0x85) and a trap (0x8a) don't.
        let mut skill_units = HashMap::new();
        for (id, (kind, cell)) in [(0x8d, [3, 3]), (0x86, [4, 4]), (0x7e, [5, 5]), (0x85, [6, 6]), (0x8a, [7, 7])].into_iter().enumerate() {
            skill_units.insert(id as u32, (kind, cell, 0));
        }
        let taken = blocked_cells(&HashMap::new(), &skill_units, now);
        assert_eq!(taken, std::collections::HashSet::from([[3, 3]]));
        // A click on a Safety Wall's cell walks onto it.
        let walk = world::walk_goal([5, 5], [9, 5], |cell| gat.walkable(cell) && !taken.contains(&cell), |cell| world::find_path(&gat, [9, 5], cell).is_some());
        assert_eq!(walk, Some([5, 5]));
        // A hiding player doesn't; a job-104 NPC does; a warp doesn't.
        assert!(!unit_blocks(4001, false, 0x2) && unit_blocks(4001, false, 0x4));
        assert!(unit_blocks(104, false, 0) && !unit_blocks(45, false, 0) && !unit_blocks(111, false, 0) && !unit_blocks(139, false, 0));
    }

    #[test]
    fn judges_clicks_from_the_drawn_cell() {
        // Walking (10, 10) → (11, 10) → (12, 11) at 150 ms a cell: at 100 ms it's on (11, 10), at 300 ms on (12, 11).
        let start = Instant::now();
        let mut player = Actor::new("Me".into(), None, [10, 10], 0, 150);
        player.step_ms = 150.0;
        player.walk_from([10, 10], [8, 8], vec![[11, 10], [12, 11]], start, start, false);
        let at = |ms: u64| start + std::time::Duration::from_millis(ms);
        player.update(at(100));
        assert_eq!(actor::drawn_cell(player.position(at(100))), [11, 10]);
        player.update(at(300));
        assert_eq!(actor::drawn_cell(player.position(at(300))), [12, 11]);
        // A click on the cell it's drawn on sends nothing: no path to itself.
        let gat = Gat { width: 30, height: 30, cells: vec![([0.0; 4], 0); 900] };
        let from = [11, 10];
        assert_eq!(world::walk_goal(from, from, |cell| gat.walkable(cell), |cell| world::find_path(&gat, from, cell).is_some()), None);
    }
}
