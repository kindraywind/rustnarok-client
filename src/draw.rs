//! Drawing a frame: the loading screen, the scenes before the map, and the game's world and windows.

use super::*;

/// The blind overlay's quads, or none while the player isn't blind. Textures that failed to load are left out.
fn blind_cover<'a>(textures: &'a [Option<Texture>; 2], feet: world::Vector, alpha: f32, showing: bool) -> Vec<world::CoverQuad<'a>> {
    if !showing {
        return Vec::new();
    }
    let tint = effects::blind_color(alpha);
    let at = effects::blind_center(feet);
    effects::blind_pieces()
        .into_iter()
        .filter_map(|piece| {
            let texture = textures[usize::from(!piece.fullb)].as_ref()?;
            Some((texture, at, effects::blind_offsets(&piece), piece.uv, tint))
        })
        .collect()
}

/// A unit sprite's vertex RGB is its tint times the map light. Alpha stays the fade.
fn lit_tint(tint: [f32; 4], light: [f32; 3]) -> [f32; 4] {
    [tint[0] * light[0], tint[1] * light[1], tint[2] * light[2], tint[3]]
}

/// What the STR world effects' head rule needs of a unit: the job it is drawn as and whether it rides the all-jobs mount.
fn world_body(actor: &actor::Actor, scale: f32) -> world_str::Body {
    let rides = actor.body_option() & actor::ALL_RIDING_LOOK != 0;
    world_str::Body { rot: actor.rot, ..world_str::Body::of_job(actor.drawn_job(), scale, rides, actor::is_doram(actor.job)) }
}

impl App {
    /// The loading screen: the picture over everything and an empty progress bar.
    pub(crate) fn draw_loading(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(gpu), Some(assets), Some(loading)) = (&mut self.gpu, &self.assets, &mut self.loading) else { return };
        let mut layer = Layer::default();
        if let Some(image) = &loading.image {
            let (at, size) = picture_place();
            layer.sprites.push((image, at, size));
        }
        let [width, height] = LOADING_BAR;
        let corner = [((screen()[0] - width) / 2.0).floor(), (screen()[1] * 0.75).floor()];
        layer.sprites.push((&assets.loading_bar[0], corner, LOADING_BAR));
        layer.sprites.push((&assets.loading_bar[1], offset(corner, [1.0, 1.0]), [width - 2.0, height - 2.0]));
        let percent = "0%";
        layer.texts.push((percent.to_owned(), [((screen()[0] - self.font.width(percent)) / 2.0).floor(), corner[1] + 1.0], [255, 255, 0]));
        let composed = compose(gpu, &self.font, vec![layer]);
        let (sprites, alphas) = flatten(&composed);
        // Screenshots wait for the game itself, unless RUSTNAROK_CLIENT_SHOT_LOADING asks for this screen.
        match &self.screenshot {
            Some(path) if std::env::var_os("RUSTNAROK_CLIENT_SHOT_LOADING").is_some() => {
                gpu.capture(None, &sprites, &alphas, path);
                event_loop.exit();
            }
            _ => gpu.draw(None, &sprites, &alphas),
        }
        loading.shown = true;
    }
}

impl App {
    /// Applies the map packets that wait for the next frame.
    pub(crate) fn apply_frame_events(&mut self) {
        for event in std::mem::take(&mut self.frame_events) {
            let event = NetEvent::Map(event);
            control::observe(&event);
            self.net_event(event);
        }
    }

    pub(crate) fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let started = std::time::Instant::now();
        // The map packets since the last frame first, before anything moves.
        self.apply_frame_events();
        // A font picked in Game Settings (or put back by Reset) draws from this frame on.
        if self.font.name() != self.graphics.font {
            self.font = Font::named(&self.graphics.font);
            if let Some(gpu) = &self.gpu {
                gpu.forget_texts();
            }
        }
        // A skin picked in Game Settings (or put back by Reset) dresses the interface from this frame on: its images are
        // loaded again, through the skin.
        if self.grf.skin() != self.graphics.skin {
            self.grf.set_skin(&self.graphics.skin, &game_settings::skin_folder(&self.graphics.skin));
            self.icons.clear();
            if let Some(gpu) = &self.gpu {
                self.assets = Some(Assets::load(gpu, &self.grf, &self.font, &self.messages));
            }
        }
        // The Extras' UI scale, switched or set to another size (or Reset), refits the canvas from this frame on: the
        // pointer stays where it is in the window, and the game's windows by the edges they were at.
        if ui_rows() != self.graphics.ui_rows() {
            let (old, scale, pointer) = (screen(), screen_scale(), self.cursor);
            set_ui_rows(self.graphics.ui_rows());
            if let Some(gpu) = &mut self.gpu {
                gpu.resize();
            }
            self.cursor = pointer.map(|at| at * scale / screen_scale());
            if let Scene::Game(game) = &mut self.scene {
                game.refit_windows(old, screen(), [pointer, self.cursor]);
            }
        }
        if self.loading.is_some() {
            return self.draw_loading(event_loop);
        }
        if matches!(self.scene, Scene::Game(_)) {
            // The game moves on, then its frame is drawn, at the same instant.
            let now = control::now();
            self.meter.frame(now);
            self.tick(now);
            self.redraw_game(event_loop, now);
            self.frame_current = true;
            let waited = self.gpu.as_ref().map_or(Duration::ZERO, |gpu| gpu.waited);
            self.meter.worked(started.elapsed().saturating_sub(waited));
            return;
        }
        let blink_phase = self.blink_phase();
        let (Some(gpu), Some(assets)) = (&mut self.gpu, &self.assets) else { return };
        let font = &self.font;
        // Covered scenes don't react to the pointer.
        let interactive =
            matches!(self.scene, Scene::Connections { .. } | Scene::Login | Scene::ServerSelect { .. } | Scene::CharSelect(_) | Scene::CharMake(..));
        let base_pointer = if interactive { (self.cursor, self.mouse_down) } else { ([-1.0; 2], false) };

        // Character figures decode their textures first (mutably), then the frame borrows them.
        let poses = match self.scene.base_mut() {
            Scene::CharSelect(select) => {
                // Each change of the selection is kept, for the next time character select opens.
                if let Some(slot) = select.changed_selection()
                    && let Some(path) = settings_path("char_slot")
                {
                    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, slot.to_string()));
                }
                for path in select.job_icons() {
                    self.icons.entry(path.clone()).or_insert_with(|| gpu.try_load_texture(&self.grf, &path, false).ok());
                }
                select.pose(gpu)
            }
            _ => Vec::new(),
        };
        let make_poses = match self.scene.base_mut() {
            Scene::CharMake(make, _) => make.pose(gpu),
            _ => [None, None, None],
        };

        let mut base = Layer::default();
        let (at, size) = picture_place();
        base.sprites.push((&assets.background, at, size));
        let mut caret = None;
        // The login window and the server list close while the wait box is up.
        let boxed = matches!(&self.scene, Scene::Waiting(wait, _) if wait.message().is_some());
        let shown = match self.scene.base() {
            Scene::Login | Scene::ServerSelect { .. } if boxed => &Scene::Quit,
            scene => scene,
        };
        match shown {
            Scene::Login => {
                let login = login_position();
                let message = |id: usize| self.messages.get(id).map_or("", String::as_str);
                let layout = assets.login_layout;
                base.sprites.push((&assets.login, login, assets.login.size));
                base.sprites.push(button_sprite(base_pointer, offset(login, layout.start.0), &assets.connect));
                base.sprites.push(button_sprite(base_pointer, offset(login, layout.exit.0), &assets.exit));
                let save = &assets.save[usize::from(self.save_id)];
                base.sprites.push((save, offset(login, layout.save.0), save.size));
                let label_top = |(corner, size): ([f32; 2], [f32; 2])| corner[1] + ((size[1] - font.line_height()) / 2.0).floor();
                if layout.picture {
                    base.texts.push((message(SAVE_ID_LABEL).to_owned(), [login[0] + LOGIN_SAVE_LABEL.0[0], login[1] + LOGIN_SAVE_LABEL.0[1]], SAVE_ID_COLOR));
                    // The account drop-down shows its pick; open, its two accounts under it.
                    let (corner, size) = LOGIN_DROP;
                    base.texts.push((
                        message(LOGIN_ACCOUNTS[self.account_kind]).to_owned(),
                        offset(login, [corner[0] + 5.0, label_top(LOGIN_DROP)]),
                        TEXT_COLOR,
                    ));
                    if self.account_list {
                        for (row, &id) in LOGIN_ACCOUNTS.iter().enumerate() {
                            let at = offset(login, account_row(row));
                            base.sprites.push((&assets.chrome.border, at, size));
                            base.sprites.push((&assets.chrome.white, offset(at, [1.0, 1.0]), [size[0] - 2.0, size[1] - 2.0]));
                            base.texts.push((message(id).to_owned(), offset(at, [5.0, ((size[1] - font.line_height()) / 2.0).floor()]), TEXT_COLOR));
                        }
                    }
                }
                // Opening and Sign Up, their labels centred. A rathena server has no page for them, so they show dimmed.
                for ((corner, size), images, label) in [(LOGIN_OPENING, &assets.opening, OPENING_LABEL), (LOGIN_SIGN_UP, &assets.sign_up, SIGN_UP_LABEL)] {
                    let Some(images) = images else { continue };
                    let at = offset(login, corner);
                    base.sprites.push((&images[0], at, images[0].size));
                    base.sprites.push((&assets.chrome.dimmed, at, images[0].size));
                    let text = message(label);
                    let left = corner[0] + ((size[0] - font.width(text)) / 2.0).floor();
                    base.texts.push((text.to_owned(), offset(login, [left, label_top((corner, size))]), DIMMED_LABEL_COLOR));
                }
                for (index, value) in self.fields.iter().enumerate() {
                    let shown = if index == 1 { "*".repeat(value.len()) } else { value.clone() };
                    // Long input scrolls: keep the tail that fits the box.
                    let mut start = 0;
                    while font.width(&shown[start..]) > layout.field_size[0] - 2.0 * FIELD_PADDING {
                        start += 1;
                    }
                    // Centred in the picture window's boxes, from the left in the older window's.
                    // ponytail: the older box's left margin is FIELD_PADDING, unmeasured.
                    let field = offset(login, layout.fields[index]);
                    let left = if layout.picture { ((layout.field_size[0] - font.width(&shown[start..])) / 2.0).floor() } else { FIELD_PADDING };
                    let position = [field[0] + left, field[1] + ((layout.field_size[1] - font.line_height()) / 2.0).floor()];
                    if index == self.focus && matches!(self.scene, Scene::Login) && blink_phase.is_multiple_of(2) {
                        caret = Some([position[0] + font.width(&shown[start..]).round(), position[1] + 1.0]);
                    }
                    base.texts.push((shown[start..].to_owned(), position, TEXT_COLOR));
                }
            }
            Scene::Connections { selected } => {
                let service = service_position(&assets.service);
                let list = offset(service, SERVER_LIST);
                base.sprites.push((&assets.service, service, assets.service.size));
                base.sprites.push((&assets.selection, offset(list, [0.0, *selected as f32 * SERVER_ROW[1]]), SERVER_ROW));
                base.sprites.push(button_sprite(base_pointer, offset(service, LEFT_BUTTON), &assets.ok));
                base.sprites.push(button_sprite(base_pointer, offset(service, RIGHT_BUTTON), &assets.cancel));
                for (row, connection) in self.connections.iter().enumerate() {
                    base.texts.push((connection.display.clone(), offset(list, [4.0, row as f32 * SERVER_ROW[1] + 3.0]), TEXT_COLOR));
                }
            }
            Scene::ServerSelect { accepted, selected, scroll } => {
                let place = servers::place(screen());
                assets.chrome.draw_body(&mut base, place, [servers::WIDTH, servers::HEIGHT]);
                assets.chrome.draw_footer(&mut base, offset(place, [0.0, servers::HEIGHT]), servers::WIDTH, servers::FOOTER);
                let list = offset(place, servers::LIST);
                base.sprites.push((&assets.server_fill, list, servers::LIST_SIZE));
                if servers::shown(*scroll, accepted.char_servers.len()).contains(selected) {
                    let band = (*selected - *scroll) as f32 * servers::ROW;
                    base.sprites.push((&assets.white, offset(list, [0.0, band]), servers::BAND));
                }
                let mut frame = window::Frame::new(place, servers::WIDTH);
                frame.open = true;
                let title = self.messages.get(servers::TITLE).map(String::as_str).unwrap_or("");
                frame.draw_title(&mut base, &assets.chrome, title, base_pointer.0);
                base.sprites.push(button_sprite(base_pointer, offset(place, servers::OK), &assets.ok));
                base.sprites.push(button_sprite(base_pointer, offset(place, servers::CANCEL), &assets.cancel));
                let words = servers::Words::from_messages(&self.messages);
                let text_y = ((servers::ROW - font.line_height()).max(0.0) / 2.0).floor();
                for row in servers::shown(*scroll, accepted.char_servers.len()) {
                    let server = &accepted.char_servers[row];
                    let text = servers::row(&server.name, server.users, server.kind, server.new, &words);
                    let at = offset(list, [servers::TEXT_X, (row - *scroll) as f32 * servers::ROW + text_y]);
                    if text.crowd.is_empty() {
                        base.texts.push((text.rest, at, TEXT_COLOR));
                    } else {
                        base.texts.push((text.crowd.clone(), at, text.color));
                        if !text.rest.is_empty() {
                            base.texts.push((text.rest, [at[0] + font.width(&text.crowd), at[1]], TEXT_COLOR));
                        }
                    }
                }
            }
            Scene::CharSelect(select) => {
                let select_pointer = if select.pin_pad.is_some() { ([-1.0; 2], false) } else { base_pointer };
                select.draw(&mut base, &assets.char_select, font, &self.messages, &self.pc_job_names, &self.map_names, &self.icons, select_pointer, &poses);
                if let Some(pad) = &select.pin_pad {
                    pad.draw(&mut base, &assets.chrome, &assets.pin, font, &self.messages, base_pointer);
                }
            }
            Scene::CharMake(make, _) => {
                let caret = matches!(self.scene, Scene::CharMake(..)) && blink_phase.is_multiple_of(2);
                make.draw(&mut base, &assets.char_make, font, &self.messages, base_pointer, &make_poses, caret)
            }
            Scene::Quit => {}
            Scene::Game(_) | Scene::Waiting(..) | Scene::Message(..) | Scene::Confirm(..) | Scene::Prompt { .. } => unreachable!("handled elsewhere"),
        }

        let mut overlay = Layer::default();
        let pointer = (self.cursor, self.mouse_down);
        let dialog = dialog_position(&assets.message);
        let (text, buttons) = match &self.scene {
            Scene::Message(text, _) => (Some(text), vec![(RIGHT_BUTTON, &assets.ok)]),
            Scene::Confirm(text, ..) | Scene::Prompt { text, .. } => (Some(text), vec![(LEFT_BUTTON, &assets.ok), (RIGHT_BUTTON, &assets.cancel)]),
            _ => (None, Vec::new()),
        };
        if let Some(text) = text {
            overlay.sprites.push((&assets.message, dialog, assets.message.size));
            for (place, images) in buttons {
                overlay.sprites.push(button_sprite(pointer, offset(dialog, place), images));
            }
            let lines = message_lines(font, text, MESSAGE_WIDTH);
            let top = if matches!(self.scene, Scene::Prompt { .. }) { MESSAGE_TEXT[1] - 16.0 } else { MESSAGE_TEXT[1] };
            for (row, line) in lines.into_iter().enumerate() {
                overlay.texts.push((line.trim_start().to_owned(), offset(dialog, [MESSAGE_TEXT[0], top + row as f32 * MESSAGE_LINE]), TEXT_COLOR));
            }
        }
        // The wait box: its line, and Cancel.
        if let Scene::Waiting(wait, _) = &self.scene
            && let Some(id) = wait.message()
        {
            let at = login_position();
            overlay.sprites.push((&assets.message, at, assets.message.size));
            overlay.sprites.push(button_sprite(pointer, offset(at, WAIT_CANCEL), &assets.cancel));
            let text = self.messages.get(id).map_or("", String::as_str);
            for (row, line) in message_lines(font, text, WAIT_TEXT_WIDTH).into_iter().enumerate() {
                overlay.texts.push((line.trim_start().to_owned(), offset(at, [WAIT_TEXT[0], WAIT_TEXT[1] + row as f32 * MESSAGE_LINE]), TEXT_COLOR));
            }
        }
        if let Scene::Prompt { input, .. } = &self.scene {
            let field = offset(dialog, PROMPT_FIELD);
            overlay.sprites.push((&assets.grey, offset(field, [-1.0, -1.0]), [PROMPT_FIELD_SIZE[0] + 2.0, PROMPT_FIELD_SIZE[1] + 2.0]));
            overlay.sprites.push((&assets.white, field, PROMPT_FIELD_SIZE));
            let at = [field[0] + FIELD_PADDING, field[1] + ((PROMPT_FIELD_SIZE[1] - font.line_height()) / 2.0).floor()];
            overlay.texts.push((input.clone(), at, TEXT_COLOR));
            if blink_phase.is_multiple_of(2) {
                caret = Some([at[0] + font.width(input).round(), at[1] + 1.0]);
            }
        }

        // A character card's menu, over the cards.
        let mut card_menu = Layer::default();
        if let Scene::CharSelect(select) = &self.scene {
            select.draw_menu(&mut card_menu, &assets.context_menu, font, self.cursor);
        }
        let composed = compose(gpu, font, vec![base, card_menu, overlay]);
        let (mut sprites, alphas) = flatten(&composed);
        if let Some(position) = caret {
            sprites.push((&assets.black, position, [1.0, font.line_height() - 2.0]));
        }
        self.cursor_look.set(cursor::Kind::Default);
        sprites.extend(self.cursor_look.draw(gpu, font, self.cursor, None));

        // With RUSTNAROK_CLIENT_AUTOSTART=<slot> the shot waits for the game; any other value stops at character select.
        let autostart = std::env::var("RUSTNAROK_CLIENT_AUTOSTART").ok();
        let playing_slot = autostart.as_deref().is_some_and(|value| value.parse::<usize>().is_ok());
        let settled = !matches!(self.scene, Scene::Waiting(..))
            && match autostart {
                None => true,
                // Back from the game (the option menu's character select) counts too.
                Some(_) if playing_slot => matches!(self.scene, Scene::Message(..)) || (self.returned && matches!(self.scene, Scene::CharSelect(_))),
                Some(_) => matches!(self.scene, Scene::CharSelect(_) | Scene::CharMake(..) | Scene::Message(..) | Scene::Confirm(..) | Scene::Prompt { .. }),
            };
        match &self.screenshot {
            Some(path) if settled => {
                gpu.capture(None, &sprites, &alphas, path);
                event_loop.exit();
            }
            _ => gpu.draw(None, &sprites, &alphas),
        }
        self.drawn_blink_phase = blink_phase;
    }

    pub(crate) fn redraw_game(&mut self, event_loop: &ActiveEventLoop, now: Instant) {
        use escape::WindowId as W;
        let (Some(gpu), Some(assets), Scene::Game(game)) = (&mut self.gpu, &self.assets, &mut self.scene) else { return };
        // A saved screenshot: "<file> is Saved." in green.
        if let Some(path) = self.shot_saved.take() {
            game.chat_line(format!("{path} is Saved."), [0, 255, 0]);
        }
        let (grf, items, messages, icons, cursor_look, pc_job_names) =
            (&self.grf, &self.items, &self.messages, &mut self.icons, &mut self.cursor_look, &self.pc_job_names);
        let (audio, sound) = (&mut self.audio, &self.sound);
        let (worlds, map_names, quest_texts) = (&self.worlds, &self.map_names, &self.quest_texts);
        let (card_names, option_texts) = (&self.card_names, &self.random_option_texts);
        let (achievement_info, title_names) = (&self.achievement_info, &self.title_names);
        let (skill_info, skill_trees, status_icon_files) = (&self.skill_info, &self.skill_trees, &self.status_icon_files);
        let state_infos = &self.state_infos;
        let monster_sizes = &self.monster_sizes;
        let shadow_factors = &self.shadow_factors;
        let font = &self.font;
        let pointer = (self.cursor, self.mouse_down);
        let pet_window = &mut game.pet_window;
        pet_window.auto_label = font.width(messages.get(pet::AUTO_FEED_LABEL).map_or("", String::as_str));
        // ponytail: the box only hides; rathena itself refuses feeding by itself to a pet it doesn't allow.
        pet_window.auto_allowed = pet_window.egg.is_some_and(|egg| self.pets.auto_eggs.contains(&egg));
        let players_first = game.players_first(self.modifiers.shift_key());
        let message = |id: usize| messages.get(id).map_or("", String::as_str);

        // The map's moving RSM 2 models, posed for now.
        game.world.animate(gpu, now);
        // The mist and the like that skill units put on a grid of points round their cells.
        for (effect, at, start) in game.effects.take_areas() {
            game.effects.play(gpu, grf, &self.effect_table, effect, effects::Target::Ground, at, start);
        }
        // What Escape's copies started on themselves since the last frame.
        let launches: Vec<_> = std::iter::once(&mut game.player).chain(game.units.values_mut()).flat_map(|actor| actor.take_launches()).collect();
        for (effect, at) in launches {
            game.effects.play(gpu, grf, &self.effect_table, effect, effects::Target::Ground, at, now);
        }
        game.poll_web_emblems(gpu);
        game.poll_emblem_upload();
        // The map's own effects: those started at its load, then each on its timer while the player is near.
        let near = actor::world_xz(game.player.position(now));
        for (effect, at, size) in game.world.map_effects.due(crate::whole_ms(now), near) {
            game.effects.play_map(gpu, grf, &self.effect_table, effect, at, size, now);
        }
        game.effects.keep_map_strs(gpu, grf, &self.effect_table, &game.world.emitters.strs);
        // The party's docked window stays right of the party window.
        if game.party_window.frame.open
            && let Some(dialog) = &mut game.party_dialog
        {
            dialog.frame.position = party::docked_at(Some((game.party_window.frame.position, game.party_window.size()[0])), screen());
        }
        // The tick moved the player; the others walk on its clock. Then the sprite frames are decoded (mutably) before
        // borrowing them.
        let walk_now = game.walk_clock;
        let player_cell = game.player.position(now);
        let mut player_feet = game.world.cell_position(player_cell);
        // The map's particle emitters throw while the player is near, in 16 ms ticks.
        game.world.emitters.tick(crate::whole_ms(now), player_feet, &mut emitters::chance);
        // The looks of the map's other effect objects (glows, torches, flies, smoke) run in the same ticks.
        game.effects.advance_map_looks(gpu, now, player_feet);
        player_feet[1] += game.effects.lift(None);
        if game.weather.take_map_launch() && self.graphics.effects_on {
            for &(effect, count) in assets.weather.map_launches(&game.map) {
                game.weather.launch(effect, count, now, player_feet);
            }
        }
        // Sparks, bangs and falling flakes keep time with /effect off. Sparks and flakes draw only while it's on; the
        // bang is heard either way.
        let ground_gat = -game.world.ground_under(player_feet)[1];
        game.weather.step(now, player_feet, ground_gat);
        let bangs = game.weather.take_bangs(now);
        // Game Settings' Extras (or their Reset) can switch the far zoom any time.
        game.camera_goal.set_far(self.graphics.far_zoom);
        game.camera_goal.drag_frame();
        game.camera_goal.ease(&mut game.camera, now.duration_since(game.last_frame), player_feet, game.camera_snap);
        // An earthquake shakes the view sideways, in and out and in tilt, the other way each frame, and snaps back when it ends.
        let quake = game.effects.quake(now).filter(|_| self.graphics.quake);
        game.camera_goal.shake(&mut game.camera, player_feet, quake);
        // The eye stays above the ground under it.
        let horizontal = game.camera.distance * game.camera.pitch.cos();
        let eye = [game.camera.target[0] - horizontal * game.camera.yaw.sin(), game.camera.target[2] - horizontal * game.camera.yaw.cos()];
        game.camera.ground = -game.world.gat.height(eye.map(|axis| (axis / world::CELL).floor() as i32));
        game.scene.advance(now.saturating_duration_since(game.last_frame));
        game.last_frame = now;
        let view = game.camera.view(screen()[0] / screen()[1]);
        let yaw = game.camera.yaw;
        let mut frames = Vec::new();
        let mut sounds: Vec<(String, f32)> = game.player.sounds_now(now).into_iter().map(|sound| (sound, 1.0)).collect();
        let (action, timing) = game.player.animation(now);
        let head_direction = game.player.head_direction;
        // Falcon Assault spins whoever it hits.
        let turned = game.effects.turned(None, now, !game.player.moving());
        if turned != 0.0 {
            game.player.rot = (game.player.rot + turned).rem_euclid(360.0);
        }
        let player_seen = seen_direction(game.player.rot, yaw, rounds_facing(game.player.drawn_job(), action));
        // A Shadow Exceed double that ended leaves its unit's afterimages.
        game.exceed_afterimages();
        // Pushcarts, apart from the bodies (their textures are the cart's, and they cast no shadow of their own).
        // A cart's ACT has one action per direction; its frames turn the wheels, so they run only while walking.
        // ponytail: the cart's anchor half a cell behind its owner; place it against the real client.
        // A cart stands on the ground where its rope has it, facing its owner, its wheels at the distance rolled. Its
        // ACT has one action per direction.
        let world = &game.world;
        let cart_frame = |cart: &mut actor::Cart| {
            let seen = usize::from(seen_direction(cart.rot, yaw, true));
            let frame = cart.frame(cart.sprites.frames(seen));
            let count = cart.sprites.frames(seen).max(1) as f32;
            let placed = cart.sprites.frame_at(gpu, seen, 0, Timing::Span((frame as f32 + 0.5) / count));
            (world.ground_under([cart.at[0], 0.0, cart.at[1]]), placed)
        };
        let mut carts = Vec::new();
        let mut companion_draws: Vec<CompanionDraw> = Vec::new();
        // ponytail: Clairvoyance is status 184 on our own character.
        let clairvoyance = game.status_icons.iter().any(|(kind, ..)| *kind == actor::CLAIRVOYANCE);
        if let Some(cart) = &mut game.player.cart
            && actor::seen(game.player.hide_option, true, clairvoyance) == actor::Seen::Whole
        {
            let (feet, placed) = cart_frame(cart);
            carts.push((Owner::Player, feet, placed));
        }
        game.player.step_blur(now, || crate::effects::pick(0, 13) == 0);
        let player_tint = effects::mix_tints(game.player.body_tint(), game.effects.body_tint(None, now));
        let player_tint = game.player.strike_colour(game.effects.body_tint(None, now)).or(player_tint);
        let player_scale = unit_draw_scale(monster_sizes, game.player.kind, game.player.job, game.player.size_percent) * game.effects.body_scale(None, now);
        // The units the STR world effects' head rule is for.
        let head_owners = game.effects.world_head_owners();
        let mut bodies = HashMap::new();
        if head_owners.contains(&None) {
            bodies.insert(None, world_body(&game.player, player_scale));
        }
        // Chase Walk's footprints: one every 12 ticks while we move; others don't see the walker, so only our own are made.
        for (effect, at, heading) in game.player.step_chase(now, player_feet) {
            game.effects.chase_print(gpu, grf, effect, at, heading, now);
        }
        // Our own character in Hiding shows its shadow alone (a frame with no sprite); cloaked, chase-walking or
        // GM-hidden, nothing. We are never drawn as a silhouette.
        match actor::seen(game.player.hide_option, true, clairvoyance) {
            actor::Seen::Whole => {
                if let Some(sprites) = &mut game.player.sprites {
                    sprites.set_tint(player_tint);
                    let mut placed = sprites.frame(gpu, action, player_seen, head_direction, timing);
                    scale_frame(&mut placed, player_scale);
                    game.effects.reshape(None, now, &mut placed);
                    game.player.leave_ghost(now, player_feet, &placed);
                    frames.push((Owner::Player, player_feet, placed));
                }
            }
            actor::Seen::Shadow => frames.push((Owner::Player, player_feet, Vec::new())),
            actor::Seen::Nothing | actor::Seen::Silhouette => {}
        }
        if !game.player.cloaked {
            if let Some(falcon) = &mut game.player.falcon {
                push_companion(falcon, false, Owner::Player, gpu, &game.world, yaw, now, &mut companion_draws);
            }
            if let Some(warg) = &mut game.player.warg {
                push_companion(warg, true, Owner::Player, gpu, &game.world, yaw, now, &mut companion_draws);
            }
        }
        // The dress room's figure: rebuilt when a pick changes, standing the way it's turned.
        if let Some(room) = &mut game.dressroom
            && room.changed
        {
            game.dress_figure = SpriteSet::player(grf, &room.look(&character_look(&game.me), &game.dress_lists), &self.look_tables);
            room.changed = false;
        }
        let dress_placements = match (&game.dressroom, &mut game.dress_figure) {
            (Some(room), Some(figure)) => figure.flat_frame(gpu, actor::IDLE, room.direction, 0, Timing::Loop(0.0)),
            _ => Vec::new(),
        };
        // The equipment window shows the character standing, facing front.
        let preview_feet = game.equipment.preview_feet();
        let viewed_feet = game.viewing.as_ref().and_then(|viewed| viewed.window.preview_feet());
        // Dressed from the open tab's headgear and garment, with no weapon or shield.
        let own_views: Vec<(u32, u16)> = game
            .inventory
            .items
            .iter()
            .filter(|item| item.worn != 0)
            .map(|item| (item.worn, items.get(&item.id).map_or(0, |info| info.class_num as u16)))
            .collect();
        let own_look = preview_feet.and(game.player.look.as_ref()).map(|look| game.equipment.preview_look(look, &own_views));
        dress_preview(&mut game.preview_figure, own_look, grf, &self.look_tables);
        if let Some(viewed) = &mut game.viewing {
            let look = viewed_feet.map(|_| viewed.window.preview_look(&viewed.look, &viewed.views));
            dress_preview(&mut viewed.figure, look, grf, &self.look_tables);
        }
        let viewed_placements = match (viewed_feet, game.viewing.as_mut().and_then(|viewed| viewed.figure.as_mut()).and_then(|(_, sprites)| sprites.as_mut())) {
            (Some(_), Some(sprites)) => sprites.flat_frame(gpu, actor::IDLE, 0, 0, Timing::Loop(0.0)),
            _ => Vec::new(),
        };
        let preview_placements = match (preview_feet, game.preview_figure.as_mut().and_then(|(_, sprites)| sprites.as_mut())) {
            (Some(_), Some(sprites)) => sprites.flat_frame(gpu, actor::IDLE, 0, 0, Timing::Loop(0.0)),
            _ => Vec::new(),
        };
        let stylist_placements = game.stylist.as_mut().map(|window| window.pose(gpu)).unwrap_or_default();
        let mut labels = Vec::new();
        // Whose names show grey (ours) and against what level monsters' are judged.
        let own_level = game.status.get(&net::STATUS_BASE_LEVEL).copied().unwrap_or(1);
        let our_summons = [game.pet_id, game.homunculus_id, game.mercenary.as_ref().map(|mercenary| mercenary.id)];
        // Talkie Boxes saying their words stand where their traps were.
        let mut feet_of = game.talkie_spots.clone();
        // Hidden NPCs aren't drawn, but a chat room one hosts still has its board over its cell (`hideonnpc` then
        // `waitingroom`: the Knight and Assassin job tests' arenas).
        let mut hidden_npc_feet = HashMap::new();
        let mut prop_units: Vec<(u32, u16, world::Vector, f32)> = Vec::new();
        let mut rises = HashMap::from([(None, actor::glint_rise(true, game.player.job, game.player.option))]);
        let mut facings = HashMap::from([(None, game.player.rot)]);
        for (&id, actor) in &mut game.units {
            actor.casting = game.casts.contains_key(&Some(id));
            let cell = actor.update(walk_now);
            actor.step_companions(actor::world_xz(cell), now);
            // Hidden units aren't drawn, except as black silhouettes while we have Clairvoyance. GM hide stays hidden.
            let show = actor::seen(actor.hide_option, false, clairvoyance);
            if show == actor::Seen::Nothing {
                if actor.kind == NPC {
                    hidden_npc_feet.insert(id, game.world.cell_position(cell));
                }
                continue;
            }
            let silhouette = show == actor::Seen::Silhouette;
            let mut feet = game.world.cell_position(cell);
            feet[1] += game.effects.lift(Some(id));
            feet_of.insert(id, feet);
            rises.insert(Some(id), actor::glint_rise(actor.kind == PLAYER, actor.job, actor.option));
            facings.insert(Some(id), actor.rot);
            if !silhouette {
                let loudness = heard(f32::hypot(cell[0] - player_cell[0], cell[1] - player_cell[1]));
                sounds.extend(actor.sounds_now(now).into_iter().map(|sound| (sound, loudness)));
            }
            let (action, timing) = actor.animation(now);
            let head_direction = actor.head_direction;
            let turned = game.effects.turned(Some(id), now, !actor.moving());
            if turned != 0.0 {
                actor.rot = (actor.rot + turned).rem_euclid(360.0);
            }
            let seen = seen_direction(actor.rot, yaw, rounds_facing(actor.drawn_job(), action));
            // NPC names show under them; players' and monsters' on hover (below).
            if !silhouette && !actor.hidden && (actor.kind == NPC || actor.sprites.is_none()) {
                labels.push((actor.name.clone(), feet, name_color(actor.kind, actor.job, actor.level, our_summons.contains(&Some(id)), own_level)));
            }
            if !silhouette && let Some(cart) = &mut actor.cart {
                let (feet, placed) = cart_frame(cart);
                carts.push((Owner::Unit(id), feet, placed));
            }
            // A silhouette multiplies the sprite's RGB by 0 and keeps its alpha. It casts no shadow.
            actor.step_blur(now, || crate::effects::pick(0, 13) == 0);
            let tint = if silhouette { Some([0, 0, 0]) } else { effects::mix_tints(actor.body_tint(), game.effects.body_tint(Some(id), now)) };
            let tint = if silhouette { tint } else { actor.strike_colour(game.effects.body_tint(Some(id), now)).or(tint) };
            let scale = unit_draw_scale(monster_sizes, actor.kind, actor.job, actor.size_percent) * game.effects.body_scale(Some(id), now);
            if head_owners.contains(&Some(id)) {
                bodies.insert(Some(id), world_body(actor, scale));
            }
            if actor.sprites.is_none()
                && let Some(name) = self.job_names.get(&actor.job).filter(|name| props::is_model(name))
                && game.props.entry(actor.job).or_insert_with(|| props::Prop::load(gpu, grf, name)).is_some()
            {
                prop_units.push((id, actor.job, feet, actor.rot));
            }
            if let Some(sprites) = &mut actor.sprites {
                sprites.set_tint(tint);
                let mut placed = sprites.frame(gpu, action, seen, head_direction, timing);
                scale_frame(&mut placed, scale);
                game.effects.reshape(Some(id), now, &mut placed);
                actor.leave_ghost(now, feet, &placed);
                frames.push((Owner::Unit(id), feet, placed));
            }
            if !silhouette && !actor.cloaked {
                if let Some(falcon) = &mut actor.falcon {
                    push_companion(falcon, false, Owner::Unit(id), gpu, &game.world, yaw, now, &mut companion_draws);
                }
                if let Some(warg) = &mut actor.warg {
                    push_companion(warg, true, Owner::Unit(id), gpu, &game.world, yaw, now, &mut companion_draws);
                }
            }
        }
        // Skill units on the ground stand on their cell: the numbers of hits on an Ice Wall or a trap, effects on them.
        for (&id, &(_, cell, _)) in &game.skill_units {
            feet_of.entry(id).or_insert_with(|| game.world.cell_position(cell.map(f32::from)));
        }
        if let Some(audio) = audio {
            for (sound, volume) in sounds {
                audio.play(grf, &sound, volume);
            }
        }
        // Items on the ground; just-dropped ones fall into place.
        let mut item_feet = HashMap::new();
        for (&id, item) in &game.ground {
            let mut feet = game.world.ground_under(game.world.cell_position(item.cell));
            // The world objects of an item (its light pillar) stand where it lies, not where it falls.
            item_feet.insert(id, feet);
            let Some(Some(sprites)) = game.item_sprites.get_mut(ground_sprite(items, item.item, item.identified)) else { continue };
            if let Some(dropped) = item.dropped {
                feet[1] += item_fall_height(now.saturating_duration_since(dropped).as_secs_f32() / 0.024);
            }
            frames.push((Owner::Item(id), feet, sprites.frame(gpu, 0, 0, 0, Timing::Loop(0.0))));
        }

        // Clickable areas: each unit's and item's sprite bounds on screen, in logical pixels, and how far along the
        // camera's view it stands. The dead and the hidden can't be clicked; the dead on screen keep their box apart.
        let to_screen = |[x, y]: [f32; 2]| [x * screen()[0], y * screen()[1]];
        let siege_map = game.map_property.is_some_and(|(_, flags)| versus::siege(flags));
        let our_guild = game.guild.as_ref().map_or(0, |guild| guild.id);
        let boxes = frames
            .iter()
            .filter(|(owner, ..)| !matches!(owner, Owner::Unit(id) if game.units.get(id).is_some_and(|actor| actor.hidden)))
            .filter(|(_, _, placements)| !placements.is_empty())
            .filter_map(|(owner, feet, placements)| {
                let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
                for (_, position, size, _) in placements {
                    for axis in 0..2 {
                        let (a, b) = (position[axis], position[axis] + size[axis]);
                        low[axis] = low[axis].min(a.min(b));
                        high[axis] = high[axis].max(a.max(b));
                    }
                }
                let [left, top, right, bottom] = view.sprite_rect(*feet, low, high)?;
                let sprite = [left * screen()[0], top * screen()[1], right * screen()[0], bottom * screen()[1]];
                let depth = (0..3).map(|axis| (feet[axis] - view.eye[axis]) * view.forward[axis]).sum::<f32>();
                let kind = match owner {
                    Owner::Player => picking::Kind::Player,
                    Owner::Item(_) => picking::Kind::Item,
                    Owner::SkillUnit(_) => picking::Kind::SkillUnit,
                    Owner::Unit(id) => match game.units.get(id).map(|actor| actor.kind) {
                        Some(MONSTER) => picking::Kind::Monster,
                        Some(NPC) => picking::Kind::Npc,
                        Some(HOMUNCULUS) => picking::Kind::Homunculus,
                        // On a siege map players outside our guild rank with monsters.
                        Some(PLAYER) if siege_map && game.units.get(id).is_some_and(|actor| our_guild == 0 || actor.guild != our_guild) => picking::Kind::Foe,
                        Some(PLAYER) => picking::Kind::Player,
                        _ => picking::Kind::Other,
                    },
                };
                let min = if kind == picking::Kind::Item { picking::ITEM_MIN } else { picking::UNIT_MIN };
                Some(picking::Target { owner: *owner, kind, sprite, area: picking::area(sprite, min), depth })
            })
            .collect();
        (game.hit_boxes, game.fading_boxes) = fading_apart(boxes, |id| game.units.get(&id).is_some_and(|actor| actor.remove_at.is_some()), screen());

        // Ice Wall and the traps a hand can break: their cell, grown to an item's least box.
        // ponytail: drawn as effects, they have no sprite to pick by; the cell is the box, as for warps.
        for (&id, &(_, cell, _)) in game.skill_units.iter().filter(|(_, (kind, ..))| attackable_ground_unit(*kind)) {
            let feet = game.world.cell_position(cell.map(f32::from));
            if let Some([left, top, right, bottom]) = warp_pick_rect(&view, feet) {
                let sprite = picking::bounds(&[to_screen([left, top]), to_screen([right, bottom])]);
                let depth = (0..3).map(|axis| (feet[axis] - view.eye[axis]) * view.forward[axis]).sum::<f32>();
                game.hit_boxes.push(picking::Target {
                    owner: Owner::SkillUnit(id),
                    kind: picking::Kind::SkillUnit,
                    sprite,
                    area: picking::area(sprite, picking::ITEM_MIN),
                    depth,
                });
            }
        }

        // Warp portals have no sprite: their pick box is drawn around the feet. They rank as NPCs.
        for (&id, actor) in game.units.iter().filter(|(_, actor)| actor.job == WARP_JOB) {
            let feet = game.world.cell_position(actor.cell.map(|value| value as f32));
            if let Some([left, top, right, bottom]) = warp_pick_rect(&view, feet) {
                let cell = picking::bounds(&[to_screen([left, top]), to_screen([right, bottom])]);
                let depth = (0..3).map(|axis| (feet[axis] - view.eye[axis]) * view.forward[axis]).sum::<f32>();
                game.hit_boxes.push(picking::Target {
                    owner: Owner::Unit(id),
                    kind: picking::Kind::Npc,
                    sprite: cell,
                    area: picking::area(cell, picking::UNIT_MIN),
                    depth,
                });
            }
        }

        // Hidden NPCs (JT_HIDDEN_NPC) have no sprite either: their pick box stands on the feet, sized by the server.
        for (&id, actor) in game.units.iter().filter(|(_, actor)| hidden_npc(actor) && actor.remove_at.is_none()) {
            let Some(&feet) = feet_of.get(&id) else { continue };
            let (top_left, bottom_right) = hidden_npc_pick(actor.pick_size);
            if let Some([left, top, right, bottom]) = view.sprite_rect(feet, top_left, bottom_right) {
                let sprite = [left * screen()[0], top * screen()[1], right * screen()[0], bottom * screen()[1]];
                let depth = (0..3).map(|axis| (feet[axis] - view.eye[axis]) * view.forward[axis]).sum::<f32>();
                game.hit_boxes.push(picking::Target {
                    owner: Owner::Unit(id),
                    kind: picking::Kind::Npc,
                    sprite,
                    area: picking::area(sprite, picking::UNIT_MIN),
                    depth,
                });
            }
        }

        // Units drawn as models have no sprite: their pick box is their model's box on screen.
        for &(id, job, feet, rot) in &prop_units {
            let Some(Some(prop)) = game.props.get(&job) else { continue };
            if game.units.get(&id).is_none_or(|actor| actor.remove_at.is_some() || actor.hidden) {
                continue;
            }
            let Some(corners) = prop.box_corners(feet, rot).iter().map(|&point| view.project(point).map(to_screen)).collect::<Option<Vec<_>>>() else {
                continue;
            };
            let sprite = picking::bounds(&corners);
            let depth = (0..3).map(|axis| (feet[axis] - view.eye[axis]) * view.forward[axis]).sum::<f32>();
            let kind = match game.units.get(&id).map(|actor| actor.kind) {
                Some(MONSTER) => picking::Kind::Monster,
                Some(NPC) => picking::Kind::Npc,
                _ => picking::Kind::Other,
            };
            game.hit_boxes.push(picking::Target { owner: Owner::Unit(id), kind, sprite, area: picking::area(sprite, picking::UNIT_MIN), depth });
        }

        // The message sprite's frames for critical bursts and Lucky, posed while the sprite can still decode them.
        let message_frames: Vec<Vec<actor::Placed>> = match &mut game.message_sprite {
            Some(sprite) => game
                .damages
                .iter()
                .map(|damage| {
                    let elapsed = now.saturating_duration_since(damage.start).as_secs_f32();
                    match damage.kind {
                        _ if damage.start > now => Vec::new(),
                        DamageKind::Critical => {
                            let frames = sprite.frames(actor::BURST_ACTION).max(1) as f32;
                            sprite.frame_at(gpu, actor::BURST_ACTION, 0, Timing::Span((elapsed / 0.024 / 2.0).floor() / frames))
                        }
                        DamageKind::Lucky => sprite.frame_at(gpu, actor::LUCKY_ACTION, 0, Timing::Once(elapsed * 1000.0, 1.0)),
                        _ => Vec::new(),
                    }
                })
                .collect(),
            None => Vec::new(),
        };

        // Shadows first, so characters standing at the same depth draw over them.
        let shadow_placements = game.shadow.as_mut().map(|shadow| shadow.frame(gpu, 0, 0, 0, Timing::Loop(0.0))).unwrap_or_default();
        let mut billboards: Vec<Billboard> = Vec::new();
        if let Some(shadow) = &game.shadow {
            // On the ground under each unit, even one in the air (a falling item).
            let cast = |actor: &actor::Actor, scale: f32| {
                let factor = actor::shadow_factor(shadow_factors, actor.kind == PLAYER, actor.job, actor.body_option(), actor.sitting, actor.dead);
                factor * scale
            };
            for (owner, feet, _) in &frames {
                let dead = matches!(owner, Owner::Unit(id) if game.units.get(id).is_some_and(|actor| actor.shadowless(now)));
                let scale = match owner {
                    Owner::Item(_) => ITEM_SHADOW,
                    Owner::SkillUnit(_) => 0.0,
                    Owner::Player => cast(&game.player, player_scale),
                    Owner::Unit(id) => match game.units.get(id) {
                        Some(actor) if actor::seen(actor.hide_option, false, clairvoyance) == actor::Seen::Silhouette => 0.0,
                        Some(actor) => cast(actor, unit_draw_scale(monster_sizes, actor.kind, actor.job, actor.size_percent)),
                        None => 1.0,
                    },
                };
                if !dead && scale > 0.0 {
                    let ground = game.world.ground_under(*feet);
                    billboards.extend(shadow_placements.iter().map(|(key, position, size, angle)| {
                        (
                            shadow.texture(*key),
                            ground,
                            position.map(|value| value * scale),
                            size.map(|value| value * scale),
                            [1.0; 4],
                            *angle,
                            DepthLayer::default(),
                        )
                    }));
                }
            }
            // A cart's, a body's.
            for (_, feet, _) in &carts {
                billboards.extend(
                    shadow_placements
                        .iter()
                        .map(|(key, position, size, angle)| (shadow.texture(*key), *feet, *position, *size, [1.0; 4], *angle, DepthLayer::default())),
                );
            }
            // The warg's shadow is twice a body's (a baby's a body's). The falcon, up in the air, casts none.
            for draw in companion_draws.iter().filter(|draw| draw.shadow > 0.0) {
                let scale = draw.shadow;
                billboards.extend(shadow_placements.iter().map(|(key, position, size, angle)| {
                    (
                        shadow.texture(*key),
                        draw.feet,
                        position.map(|value| value * scale),
                        size.map(|value| value * scale),
                        [1.0; 4],
                        *angle,
                        DepthLayer::default(),
                    )
                }));
            }
        }
        let shadows = billboards.len();
        let sprites_of = |owner: &Owner| match owner {
            Owner::Player => game.player.sprites.as_ref(),
            Owner::Unit(id) => game.units[id].sprites.as_ref(),
            Owner::SkillUnit(_) => None,
            Owner::Item(id) => {
                let item = &game.ground[id];
                game.item_sprites.get(ground_sprite(items, item.item, item.identified)).and_then(Option::as_ref)
            }
        };
        // Spirit spheres, or coins for the Gunslinger line, circling the body at chest height: the far half of the
        // circle behind the body, the near half in front.
        let turned = now.duration_since(game.entered).as_secs_f32();
        let coin = game.coin_sprite.as_mut().map(|sprite| sprite.frame_at(gpu, 0, 0, Timing::Loop(turned * 1000.0))).unwrap_or_default();
        let mut spirits: [Vec<Billboard>; 2] = [Vec::new(), Vec::new()];
        let orbit_layer = |near: bool| DepthLayer { nudge: if near { IN_FRONT } else { -1.0 }, ..DepthLayer::default() };
        for (unit, orbs) in &game.spirits {
            let (feet, job) = match unit {
                None => (player_feet, game.me.job),
                Some(id) => match (feet_of.get(id), game.units.get(id)) {
                    (Some(feet), Some(actor)) => (*feet, actor.job),
                    _ => continue,
                },
            };
            // Shields at the waist, souls over the spheres (the charms are world objects).
            let pictures = [
                (game.shield.as_ref(), orbs.shields, SHIELD_HEIGHT, SHIELD_SCALE, [1.0; 4]),
                // A Soul Reaper's soul energy is a world object (1225).
                (game.sphere.as_ref(), if crate::world_fx::star::object_souls(job) { 0 } else { orbs.souls }, SOUL_HEIGHT, SPHERE_SCALE, SOUL_TINT),
            ];
            for (picture, count, height, scale, tint) in pictures {
                let Some(picture) = picture else { continue };
                let size = picture.size.map(|side| side * scale);
                for (center, near) in orbit(count, height, turned) {
                    spirits[usize::from(near)].push((
                        picture,
                        feet,
                        [center[0] - size[0] / 2.0, center[1] - size[1] / 2.0],
                        size,
                        tint,
                        0.0,
                        orbit_layer(near),
                    ));
                }
            }
            for (center, near) in orbit(orbs.spheres, SPIRIT_HEIGHT, turned) {
                let side = &mut spirits[usize::from(near)];
                if coin_job(job) {
                    // The Rebellion's and the Night Watch's coins are world objects (1135).
                    if let Some(sprite) = game.coin_sprite.as_ref().filter(|_| !crate::world_fx::jobs3::object_coins(job)) {
                        side.extend(coin.iter().map(|(key, position, size, angle)| {
                            (sprite.texture(*key), feet, [center[0] + position[0], center[1] + position[1]], *size, [1.0; 4], *angle, orbit_layer(near))
                        }));
                    }
                } else if let Some(sphere) = game.sphere.as_ref().filter(|_| !crate::world_fx::status4::object_spheres(job)) {
                    // The Abyss Chaser's balls and the Dragon Knight's swords are world objects (2109, 2460).
                    let size = sphere.size.map(|side| side * SPHERE_SCALE);
                    side.push((sphere, feet, [center[0] - size[0] / 2.0, center[1] - size[1] / 2.0], size, [1.0; 4], 0.0, orbit_layer(near)));
                }
            }
        }
        let [behind, in_front] = spirits;
        billboards.extend(behind);
        // Carts before the bodies, so the one pulling a cart draws over it.
        let cart_of = |owner: &Owner| match owner {
            Owner::Player => game.player.cart.as_ref().map(|cart| &cart.sprites),
            Owner::Unit(id) => game.units.get(id).and_then(|actor| actor.cart.as_ref()).map(|cart| &cart.sprites),
            Owner::Item(_) | Owner::SkillUnit(_) => None,
        };
        billboards.extend(carts.iter().flat_map(|(owner, feet, placements)| {
            let cart = cart_of(owner).unwrap();
            placements.iter().enumerate().map(move |(index, (key, position, size, angle))| {
                (cart.texture(*key), *feet, *position, *size, [1.0; 4], *angle, sprite_layer(index, false, false))
            })
        }));
        // The dead lie flat.
        let stand_of = |owner: &Owner| match owner {
            Owner::Player => (true, game.player.dead),
            Owner::Unit(id) => game.units.get(id).map_or((false, false), |actor| (actor.kind == PLAYER, actor.dead || actor.remove_at.is_some())),
            Owner::Item(_) | Owner::SkillUnit(_) => (false, false),
        };
        // A status's body flags draw a part again (added on or grown) or in place of itself (`actor::glow_copies`).
        let mut glows: Vec<world::Glow> = Vec::new();
        let grow_unit = 400.0 / game.camera.distance.max(1.0);
        // ponytail: Assumptio breathes once each 1.5 s and Kaite's copies spread over 1.1 s by the clock; the game steps
        // both once per part it draws.
        let seconds = now.saturating_duration_since(game.entered).as_secs_f32();
        let (breath, spread) = ((seconds / 1.5).fract() * 180.0, (seconds / 1.1).fract() * 20.0);
        for (owner, feet, placements) in &frames {
            let sprites = sprites_of(owner).unwrap();
            let tint = match owner {
                Owner::Player => game.effects.cloak_tint(None, now),
                Owner::Unit(id) => {
                    let cloak = game.effects.cloak_tint(Some(*id), now);
                    [cloak[0], cloak[1], cloak[2], game.units.get(id).map_or(1.0, |actor| actor.alpha(now)).min(cloak[3])]
                }
                Owner::Item(id) if game.ground.get(id).is_some_and(|item| item_glints(now.saturating_duration_since(item.seen).as_secs_f32() / 0.024)) => {
                    [1.0, 1.0, 0.0, 1.0]
                }
                _ => [1.0; 4],
            };
            // Layer colour and status tints are already in the sprite image. Shadows, items and skill units stay unlit.
            let tint = match owner {
                Owner::Player | Owner::Unit(_) => lit_tint(tint, game.world.sprite_light(*feet)),
                _ => tint,
            };
            let (player, flat) = stand_of(owner);
            let glow = match owner {
                Owner::Player => Some(game.player.glow_flags()),
                Owner::Unit(id) => game.units.get(id).map(actor::Actor::glow_flags),
                Owner::Item(_) | Owner::SkillUnit(_) => None,
            };
            // An effect's strobe adds its flags and colour (Full Protection's).
            let effect_glow = match owner {
                Owner::Player => game.effects.body_glow(None, now),
                Owner::Unit(id) => game.effects.body_glow(Some(*id), now),
                Owner::Item(_) | Owner::SkillUnit(_) => None,
            };
            let glow = glow.map(|(flags, tint)| match effect_glow {
                Some((extra, extra_tint)) => (flags | extra, extra_tint.or(tint)),
                None => (flags, tint),
            });
            // Close Confine shakes every part of its target: each edge of its rectangle moves on its own, afresh every frame.
            let shake = match owner {
                Owner::Player => game.effects.shakes(None, now).then_some(5),
                Owner::Unit(id) => {
                    game.effects.shakes(Some(*id), now).then(|| if game.units.get(id).is_some_and(|actor| actor.kind == PLAYER) { 5 } else { 10 })
                }
                Owner::Item(_) | Owner::SkillUnit(_) => None,
            };
            // Magic Power flickers a player's weapon: it is drawn once more, added on, on every other drawn frame.
            let owner_actor = match owner {
                Owner::Player => Some(&game.player),
                Owner::Unit(id) => game.units.get(id),
                Owner::Item(_) | Owner::SkillUnit(_) => None,
            };
            let is_player = owner_actor.is_some_and(|actor| actor.kind == PLAYER);
            let flicker_copy = owner_actor.filter(|_| is_player && glow.is_some_and(|(flags, _)| flags & actor::GLOW_FLICKER != 0)).is_some_and(|actor| {
                let was = actor.flicker.get();
                actor.flicker.set(!was);
                !was
            });
            // A swinging head and gear (a player's only) run round their circles.
            let spinning = glow.filter(|(flags, _)| flags & actor::GLOW_SWING != 0).map(|(flags, _)| flags >> actor::PARAM_SHIFT);
            let swing = spinning.filter(|_| is_player);
            for (index, &(key, position, size, angle)) in placements.iter().enumerate() {
                // The swing turns every layer once round (a monster's too).
                let angle = spinning.map_or(angle, actor::swing_spin);
                let position = match swing {
                    Some(n) => actor::swing_offset(n, sprites.swing_reach(key), position),
                    None => position,
                };
                let texture = sprites.texture(key);
                let layer = sprite_layer(index, player, flat);
                if let Some(range) = shake {
                    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|uv| world::sprite_corner(position, size, angle, uv).0);
                    let edge = |axis: usize, pick_max: bool| {
                        let values = corners.map(|corner| corner[axis]);
                        let at = if pick_max { values.into_iter().fold(f32::MIN, f32::max) } else { values.into_iter().fold(f32::MAX, f32::min) };
                        at + (crate::effects::pick(0, 2 * range) as f32 - range as f32) * grow_unit
                    };
                    let [left, top, right, bottom] = [edge(0, false), edge(1, false), edge(0, true), edge(1, true)];
                    glows.push((texture, *feet, [[left, top], [right, top], [right, bottom], [left, bottom]], tint, false, 0.0));
                    continue;
                }
                let Some((flags, body_tint)) = glow.filter(|(flags, tint)| *flags != 0 || tint.is_some()) else {
                    billboards.push((texture, *feet, position, size, tint, angle, layer));
                    continue;
                };
                let group = sprites.part_group(key);
                // Manhole: a player sinks, its body and gear turning into a faint grey ghost, its head and headgears as they are.
                if is_player && flags & actor::GLOW_MANHOLE != 0 {
                    let drop = 60.0 * grow_unit;
                    let lowered = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|uv| {
                        let [x, y] = world::sprite_corner(position, size, angle, uv).0;
                        [x, y + drop]
                    });
                    if sprites.manhole_ghost(key) {
                        glows.push((texture, *feet, lowered, [55.0 / 255.0, 55.0 / 255.0, 55.0 / 255.0, 30.0 / 255.0], true, 0.0));
                    } else {
                        glows.push((texture, *feet, lowered, tint, false, 0.0));
                    }
                    continue;
                }
                // The drop-in landing of High Jump and Lope: a player's parts fall from the sky turning, fading in.
                if is_player && flags & actor::GLOW_DROP != 0 {
                    let f = flags >> actor::PARAM_SHIFT;
                    let lift = crate::prims::body::drop_lift(f, grow_unit);
                    let spin = if f < 25 { crate::prims::body::drop_spin(f) } else { angle };
                    let lifted = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|uv| {
                        let [x, y] = world::sprite_corner(position, size, if f < 25 { spin } else { angle }, uv).0;
                        [x, y - lift]
                    });
                    let white = [1.0, 1.0, 1.0, crate::prims::body::drop_alpha(f) / 255.0];
                    glows.push((texture, *feet, lifted, std::array::from_fn(|channel| tint[channel] * white[channel]), false, 0.0));
                    continue;
                }
                let (part, copies) = actor::glow_copies(flags, body_tint, group, breath, spread, grow_unit, is_player);
                let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|uv| world::sprite_corner(position, size, angle, uv).0);
                let times = |color: [f32; 4]| std::array::from_fn(|channel| tint[channel] * color[channel]);
                glows.extend(copies.iter().map(|copy| {
                    let moved = corners.map(|corner| [corner[0] * copy.scale + copy.offset[0], corner[1] * copy.scale + copy.offset[1]]);
                    (texture, *feet, moved, times(copy.color), copy.additive, copy.grow)
                }));
                if flicker_copy && group == actor::PartGroup::Weapon {
                    glows.push((texture, *feet, corners, times([1.0; 4]), true, 0.0));
                }
                if part.additive {
                    glows.push((texture, *feet, corners, times(part.color), true, 0.0));
                } else {
                    billboards.push((texture, *feet, position, size, times(part.color), angle, layer));
                }
            }
        }
        // The copies left behind units that blur (the quickens), fading out.
        let blurring = std::iter::once((Owner::Player, &game.player)).chain(game.units.iter().map(|(&id, actor)| (Owner::Unit(id), actor)));
        for (owner, actor) in blurring.filter(|(_, actor)| !actor.ghosts.is_empty()) {
            let Some(sprites) = actor.sprites.as_ref() else { continue };
            let (player, flat) = stand_of(&owner);
            for ghost in &actor.ghosts {
                let alpha = ghost.alpha(now);
                let [red, green, blue] = ghost.tint.map(|channel| f32::from(channel) / 255.0);
                let tint = lit_tint([red, green, blue, alpha], game.world.sprite_light(ghost.feet));
                billboards.extend(ghost.placed.iter().enumerate().filter_map(|(index, (key, position, size, angle))| {
                    Some((sprites.texture_of(*key)?, ghost.feet, *position, *size, tint, *angle, sprite_layer(index, player, flat)))
                }));
            }
        }
        for draw in &companion_draws {
            let actor = match draw.owner {
                Owner::Player => &game.player,
                Owner::Unit(id) => match game.units.get(&id) {
                    Some(actor) => actor,
                    None => continue,
                },
                Owner::Item(_) | Owner::SkillUnit(_) => continue,
            };
            let Some(sprites) = (if draw.warg { actor.warg.as_ref() } else { actor.falcon.as_ref() }).and_then(actor::Companion::sprites) else { continue };
            billboards.extend(draw.placed.iter().enumerate().map(|(index, (key, position, size, angle))| {
                (sprites.texture(*key), draw.feet, *position, *size, [1.0; 4], *angle, sprite_layer(index, false, false))
            }));
        }
        billboards.extend(in_front);
        // The emotion list's pictures, posed while the sprite can still decode them.
        let emotion_icons = match (&game.emotion_list, &mut game.emotion_sprite) {
            (Some(list), Some(sprite)) => list.icons(gpu, sprite),
            _ => Vec::new(),
        };
        // The emotions in the NPC's text, each looping on the clock in its box.
        // ponytail: they loop from the client's start, not from when their line came; nobody can tell the phase.
        let say_emotions: Vec<(u16, Vec<actor::Placed>)> = match (&game.dialog, &mut game.emotion_sprite) {
            (Some(dialog), Some(sprite)) => {
                let ms = now.duration_since(*crate::START).as_secs_f32() * 1000.0;
                let mut ids: Vec<u16> = npc_say::emotions(&dialog.lines).collect();
                ids.sort_unstable();
                ids.dedup();
                ids.into_iter()
                    .filter_map(|id| Some((id, sprite.frame_at(gpu, emotion::sprite_action(u8::try_from(id).ok()?)?, 0, Timing::Loop(ms)))))
                    .collect()
            }
            _ => Vec::new(),
        };
        // Taming's slot machine: its result played once, then held a moment.
        // The PvP counter while the map counts and a rank came, the first-place clock while we're first among more than
        // one, and the banner its first 3 s: each glyph's frame at its anchor.
        let counting = game.map_property.is_some_and(|(_, flags)| flags & net::MAP_COUNT_PK != 0);
        let glyph_frames =
            |font: &mut Option<Option<SpriteSet>>, path: &str, glyphs: Vec<(usize, [f32; 2])>, timing: Timing| -> Vec<(Vec<actor::Placed>, [f32; 2])> {
                match font.get_or_insert_with(|| SpriteSet::at(grf, path)) {
                    Some(font) => glyphs.into_iter().map(|(action, at)| (font.frame_at(gpu, action, 0, timing), at)).collect(),
                    None => Vec::new(),
                }
            };
        let counter = match game.pvp_rank.filter(|_| counting) {
            Some((rank, players)) => {
                glyph_frames(&mut game.rank_font, "data\\sprite\\이팩트\\rankfont", counter_glyphs(rank, players, screen()), Timing::Span(0.0))
            }
            None => Vec::new(),
        };
        let first_place = game.first_since.filter(|_| counting && game.pvp_rank.is_some_and(|(_, players)| players > 1));
        let clock = match first_place {
            Some(since) => {
                let glyphs = clock_glyphs(now.saturating_duration_since(since).as_secs());
                let left = screen()[0] / 2.0 - 20.0 * glyphs.len() as f32;
                let placed = glyphs.into_iter().enumerate().map(|(n, glyph)| (glyph, [left + n as f32 * 40.0, 40.0])).collect();
                glyph_frames(&mut game.time_font, "data\\sprite\\이팩트\\timefont", placed, Timing::Span(0.0))
            }
            None => Vec::new(),
        };
        let banner = match first_place.map(|since| now.saturating_duration_since(since)).filter(|elapsed| *elapsed < FIRST_PLACE_BANNER) {
            Some(elapsed) => glyph_frames(
                &mut game.time_attack,
                "data\\sprite\\이팩트\\timeattack",
                vec![(0, [screen()[0] / 2.0, 120.0])],
                Timing::Loop(elapsed.as_secs_f32() * 1000.0),
            ),
            None => Vec::new(),
        };
        // The quest details: the description wrapped for its panel; the NPC picture's sprite, loaded once per name.
        game.quest_window.lay_out(font, quest_texts);
        let quest_npc = game.quest_window.npc_sprite(quest_texts, &game.quests);
        if let Some((name, _)) = &quest_npc
            && game.quest_npc.as_ref().is_none_or(|(loaded, _)| loaded != name)
        {
            game.quest_npc = Some((name.clone(), SpriteSet::at(grf, &format!("data\\sprite\\npc\\{name}"))));
        }
        let quest_npc_frame = match (quest_npc, game.quest_npc.as_mut()) {
            (Some((_, feet)), Some((_, Some(sprite)))) => sprite.frame(gpu, 0, 0, 0, Timing::Span(0.0)).into_iter().map(|placed| (placed, feet)).collect(),
            _ => Vec::new(),
        };
        // The cart choice's carts: each sprite loaded once, its first frame.
        let cart_frames = match &game.cart_choice {
            Some(choice) => {
                for &kind in &choice.kinds {
                    game.cart_sprites.entry(kind).or_insert_with(|| cart_choice::load_sprite(grf, kind));
                }
                cart_choice::frames(gpu, &mut game.cart_sprites, &choice.kinds)
            }
            None => HashMap::new(),
        };
        let slot_frame = match (&mut game.slot_sprite, game.slot.as_ref()) {
            (Some(sprite), Some(machine)) => match machine.frame(now, [0, 1].map(|action| sprite.frames(action))) {
                Some((action, frame)) => {
                    let count = sprite.frames(action).max(1);
                    sprite.frame_at(gpu, action, 0, Timing::Span((frame as f32 + 0.5) / count as f32))
                }
                None => {
                    game.slot = None;
                    Vec::new()
                }
            },
            _ => Vec::new(),
        };
        // Emotions play once over heads.
        let mut shown = Vec::new();
        if let Some(sprite) = &mut game.emotion_sprite {
            game.emotions.retain(|_, (action, start)| head_marks::playing(now.duration_since(*start), sprite.index_ms(*action).unwrap_or(emotion::SHOWN_MS)));
            for (unit, (action, start)) in &game.emotions {
                let feet = match unit {
                    None => player_feet,
                    Some(id) => match feet_of.get(id) {
                        Some(feet) => *feet,
                        None => continue,
                    },
                };
                let elapsed = now.duration_since(*start).as_secs_f32() * 1000.0;
                shown.push((feet, sprite.frame_at(gpu, *action, 0, Timing::Loop(elapsed))));
            }
        }
        // NPCs' quest marks loop over their heads while they're in view.
        let mut quest_shown = Vec::new();
        if let Some(sprite) = &mut game.emotion_sprite {
            for &(npc, _, effect, _) in &game.quest_marks {
                let (Some(action), Some(feet)) = (head_marks::quest_action(effect), feet_of.get(&npc)) else { continue };
                let started = game.quest_started.get(&npc).copied().unwrap_or(now);
                let elapsed = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
                quest_shown.push((head_marks::quest_anchor(*feet), sprite.frame_at(gpu, action, 0, Timing::Loop(elapsed))));
            }
        }
        // The MVP sprite plays once over the winner, where emotions hang, following them.
        let mut mvp_shown = Vec::new();
        if let Some(sprite) = &mut game.mvp_sprite {
            let length = sprite.index_ms(0).unwrap_or(emotion::SHOWN_MS);
            game.mvps.retain(|_, start| head_marks::playing(now.duration_since(*start), length));
            for (unit, start) in &game.mvps {
                let Some(feet) = unit.map_or(Some(player_feet), |id| feet_of.get(&id).copied()) else { continue };
                mvp_shown.push((feet, sprite.frame_at(gpu, 0, 0, Timing::Loop(now.duration_since(*start).as_secs_f32() * 1000.0))));
            }
        }
        // Status marks: stun stars, sleep, curse and silence's "..." over heads, the ice block at a frozen unit's feet.
        let looped = now.duration_since(game.entered).as_secs_f32() * 1000.0;
        let mut marked = Vec::new();
        let states = std::iter::once((player_feet, game.player.body_state, game.player.health_state))
            .chain(game.units.iter().filter_map(|(id, actor)| feet_of.get(id).map(|&feet| (feet, actor.body_state, actor.health_state))));
        for (feet, body, health) in states {
            for mark in head_marks::marks(body, health) {
                let anchor = head_marks::anchor(feet, mark.height());
                match mark.sprite() {
                    Some(name) => {
                        if let Some(sprite) = game.mark_sprites.get_mut(name) {
                            marked.push((Some(name), anchor, sprite.frame_at(gpu, 0, 0, Timing::Loop(looped))));
                        }
                    }
                    None => {
                        if let (Some(sprite), Some(action)) = (&mut game.emotion_sprite, emotion::sprite_action(head_marks::SILENCE_EMOTION)) {
                            marked.push((None, anchor, sprite.frame_at(gpu, action, 0, Timing::Loop(looped))));
                        }
                    }
                }
            }
        }
        // Each layer of an emotion (the bubble, then the face) steps one nearer than the one under it.
        if let Some(sprite) = &game.emotion_sprite {
            billboards.extend(shown.into_iter().flat_map(|(feet, placements)| {
                let anchor = head_marks::anchor(feet, head_marks::ANCHOR);
                placements.into_iter().enumerate().map(move |(layer, (key, position, size, angle))| {
                    (sprite.texture(key), anchor, position, size, [1.0; 4], angle, DepthLayer { nudge: IN_FRONT + layer as f32, ..DepthLayer::default() })
                })
            }));
        }
        if let Some(sprite) = &game.emotion_sprite {
            billboards.extend(quest_shown.into_iter().flat_map(|(anchor, placements)| {
                placements.into_iter().enumerate().map(move |(layer, (key, position, size, angle))| {
                    (sprite.texture(key), anchor, position, size, [1.0; 4], angle, DepthLayer { nudge: IN_FRONT + layer as f32, ..DepthLayer::default() })
                })
            }));
        }
        if let Some(sprite) = &game.mvp_sprite {
            billboards.extend(mvp_shown.into_iter().flat_map(|(feet, placements)| {
                let anchor = head_marks::anchor(feet, head_marks::ANCHOR);
                placements.into_iter().enumerate().map(move |(layer, (key, position, size, angle))| {
                    (sprite.texture(key), anchor, position, size, [1.0; 4], angle, DepthLayer { nudge: IN_FRONT + layer as f32, ..DepthLayer::default() })
                })
            }));
        }
        for (name, anchor, placements) in marked {
            let sprite = match name {
                Some(name) => game.mark_sprites.get(name),
                None => game.emotion_sprite.as_ref(),
            };
            if let Some(sprite) = sprite {
                billboards.extend(placements.into_iter().enumerate().map(|(layer, (key, position, size, angle))| {
                    (sprite.texture(key), anchor, position, size, [1.0; 4], angle, DepthLayer { nudge: IN_FRONT + layer as f32, ..DepthLayer::default() })
                }));
            }
        }

        // Numbers over units: hits arc and drift away from where the target faces, shrinking and fading; MISS rises
        // over the attacker; heals rise slowly; a multi-hit's total pops up high (the newest only); a critical's burst
        // follows its number; Lucky plays once over the dodger. Heals take the depth test; the rest draw over walls.
        let mut over_numbers: Vec<Billboard> = Vec::new();
        if let Some(digits) = &game.digits {
            let mut newest_combo: HashMap<Option<u32>, Instant> = HashMap::new();
            for damage in game.damages.iter().filter(|damage| damage.start <= now && damage.kind == DamageKind::Combo) {
                let newest = newest_combo.entry(damage.target).or_insert(damage.start);
                *newest = (*newest).max(damage.start);
            }
            let message_sprite = game.message_sprite.as_ref();
            fn put<'a>(kind: DamageKind, parts: Vec<Billboard<'a>>, heals: &mut Vec<Billboard<'a>>, over: &mut Vec<Billboard<'a>>) {
                if crate::number_depth_tested(kind) { heals.extend(parts) } else { over.extend(parts) }
            }
            let numbers_hidden = game.map_property.is_some_and(|(_, flags)| versus::numbers_hidden(flags));
            for (index, damage) in game.damages.iter().enumerate().filter(|(_, damage)| damage.start <= now) {
                if numbers_hidden && matches!(damage.kind, DamageKind::Hit { .. } | DamageKind::Heal { .. } | DamageKind::Combo) {
                    continue;
                }
                let Some(feet) = damage.target.map_or(Some(player_feet), |id| feet_of.get(&id).copied()) else { continue };
                let elapsed = now.duration_since(damage.start).as_secs_f32();
                let posed = message_frames.get(index).map(Vec::as_slice).unwrap_or_default();
                if elapsed >= damage.kind.duration(damage.amount) {
                    continue;
                }
                let ticks = elapsed / 0.024;
                let at = |motion: &actor::NumberMotion| {
                    let [east, north] = damage.drift.map(|sign| sign * motion.drift);
                    [feet[0] + east, feet[1] + motion.height, feet[2] + north]
                };
                let extended_damage = self.graphics.extended_damage;
                // Digits stand a step in front of a critical's burst behind them.
                let digits_layer = DepthLayer { nudge: 1.0, ..DepthLayer::default() };
                let number = |motion: actor::NumberMotion, color: [f32; 3]| {
                    let tint = [color[0], color[1], color[2], motion.alpha];
                    let anchor = at(&motion);
                    digits
                        .place(damage.amount, motion.scale, extended_damage)
                        .into_iter()
                        .map(move |(texture, position, size)| (texture, anchor, position, size, tint, 0.0, digits_layer))
                };
                match damage.kind {
                    DamageKind::Hit { taken, sp } => {
                        let color = if sp {
                            [0x1E as f32 / 255.0, 0x90 as f32 / 255.0, 1.0]
                        } else if taken {
                            [1.0, 0.0, 0.0]
                        } else {
                            [1.0; 3]
                        };
                        put(damage.kind, number(actor::hit_number(ticks, false), color).collect(), &mut billboards, &mut over_numbers);
                    }
                    DamageKind::Critical => {
                        let mut parts = Vec::new();
                        if let Some(sprite) = message_sprite {
                            let motion = actor::burst(ticks);
                            let tint = [0xAA as f32 / 255.0, 0xAA as f32 / 255.0, 0xAA as f32 / 255.0, motion.alpha];
                            let anchor = at(&motion);
                            parts.extend(posed.iter().map(|&(key, position, size, angle)| {
                                (
                                    sprite.texture(key),
                                    anchor,
                                    position.map(|value| value * motion.scale),
                                    size.map(|value| value * motion.scale),
                                    tint,
                                    angle,
                                    DepthLayer::default(),
                                )
                            }));
                        }
                        if !numbers_hidden {
                            parts.extend(number(actor::hit_number(ticks, true), [1.0, 1.0, 0.0]));
                        }
                        put(damage.kind, parts, &mut billboards, &mut over_numbers);
                    }
                    DamageKind::Miss { red } => {
                        let motion = actor::miss_number(ticks);
                        let size = digits.miss.size.map(|value| value * motion.scale);
                        let color = if red { [1.0, 0.0, 0.0, motion.alpha] } else { [1.0, 1.0, 1.0, motion.alpha] };
                        put(
                            damage.kind,
                            vec![(&digits.miss, at(&motion), [-size[0] / 2.0, -size[1] / 2.0], size, color, 0.0, DepthLayer::default())],
                            &mut billboards,
                            &mut over_numbers,
                        );
                    }
                    DamageKind::Lucky => {
                        if let Some(sprite) = message_sprite {
                            let anchor = [feet[0], feet[1] + actor::LUCKY_HEIGHT, feet[2]];
                            put(
                                damage.kind,
                                posed
                                    .iter()
                                    .map(|&(key, position, size, angle)| (sprite.texture(key), anchor, position, size, [1.0; 4], angle, DepthLayer::default()))
                                    .collect(),
                                &mut billboards,
                                &mut over_numbers,
                            );
                        }
                    }
                    DamageKind::Heal { color } => {
                        put(damage.kind, number(actor::heal_number(ticks), color.map(|c| c as f32 / 255.0)).collect(), &mut billboards, &mut over_numbers)
                    }
                    DamageKind::Combo => {
                        if newest_combo.get(&damage.target) == Some(&damage.start) {
                            put(damage.kind, number(actor::total_number(ticks), [1.0, 1.0, 0.0]).collect(), &mut billboards, &mut over_numbers);
                        }
                    }
                }
            }
        }
        // Kills' exp over where the monsters died, floating up slowly and fading (`exp_shown::motion`): a small label and the amount in
        // the damage digits, tinted; base, then job under it. An extra (Extras > Kill exp).
        if self.graphics.kill_exp {
            game.exp_shown.prepare(gpu, font);
        }
        if let (true, Some(digits), Some(labels)) = (self.graphics.kill_exp, &game.digits, &game.exp_shown.labels) {
            for &(at, start, base, job) in game.exp_shown.shown.iter().filter(|(_, start, ..)| *start <= now) {
                let elapsed = now.duration_since(start);
                if elapsed >= crate::exp_shown::SHOWN {
                    continue;
                }
                let motion = crate::exp_shown::motion(elapsed.as_secs_f32() / 0.024);
                let anchor = [at[0], at[1] + motion.height, at[2]];
                let lines = [base, job].into_iter().zip(labels.iter().zip(crate::exp_shown::COLORS)).filter(|(amount, _)| *amount > 0);
                for (row, (amount, (label, color))) in lines.enumerate() {
                    let glyphs = digits.place(i32::try_from(amount).unwrap_or(i32::MAX), motion.scale, self.graphics.extended_damage);
                    let left = glyphs.iter().map(|(_, corner, _)| corner[0]).fold(f32::MAX, f32::min);
                    let right = glyphs.iter().map(|(_, corner, size)| corner[0] + size[0]).fold(f32::MIN, f32::max);
                    let height = glyphs.iter().map(|(_, _, size)| size[1]).fold(0.0, f32::max);
                    let label_size = label.size.map(|value| value / crate::exp_shown::RASTER);
                    // Both centred on the row, the label then a gap then the digits, the whole line centred on the spot.
                    const GAP: f32 = 3.0;
                    let line_left = -(label_size[0] + GAP + right - left) / 2.0;
                    let middle = (row as f32 - 1.0) * height * 1.15;
                    over_numbers.push((
                        label,
                        anchor,
                        [line_left, middle - label_size[1] / 2.0],
                        label_size,
                        [1.0, 1.0, 1.0, motion.alpha],
                        0.0,
                        DepthLayer::default(),
                    ));
                    let shift = line_left + label_size[0] + GAP - left;
                    let tint = [color[0], color[1], color[2]].map(|value| f32::from(value) / 255.0);
                    over_numbers.extend(glyphs.into_iter().map(|(texture, corner, size)| {
                        (texture, anchor, [corner[0] + shift, corner[1] + middle], size, [tint[0], tint[1], tint[2], motion.alpha], 0.0, DepthLayer::default())
                    }));
                }
            }
        }

        let viewed_preview: Vec<Sprite> =
            match (viewed_feet, game.viewing.as_ref().and_then(|viewed| viewed.figure.as_ref()).and_then(|(_, sprites)| sprites.as_ref())) {
                (Some(feet), Some(sprites)) => {
                    viewed_placements.iter().map(|(key, position, size, _)| (sprites.texture(*key), offset(feet, *position), *size)).collect()
                }
                _ => Vec::new(),
            };
        let preview: Vec<Sprite> = match (preview_feet, game.preview_figure.as_ref().and_then(|(_, sprites)| sprites.as_ref())) {
            (Some(feet), Some(sprites)) => {
                preview_placements.iter().map(|(key, position, size, _)| (sprites.texture(*key), offset(feet, *position), *size)).collect()
            }
            _ => Vec::new(),
        };

        // A monster or another player under the pointer shows its name at its feet (NPCs show theirs always). A
        // player's is a block: `[Title] Name (Party)` over `Guild [Position]` (in /showname's type 1 the position over
        // the name), their guild's (or our clan's) emblem left of the lines (drawn with the names below); the server
        // tells those each time the pointer comes onto them, as what it sends unasked can be stale.
        let mut name_block = None;
        // Over a window, the chat or a dialog the pointer is on the interface: nothing in the world under it is named
        // (nor asked for), as a click there doesn't reach the world either.
        let on_world = !game.on_ui(pointer.0, assets.message.size);
        // Ourselves count here (not for clicks): the game picks the own character too, and names it.
        let under_pointer = hovered_named(&game.hit_boxes, pointer.0, players_first).filter(|_| on_world);
        // Whatever the pointer is on has its name asked for, every kind but a warp portal.
        match under_pointer {
            Some(Owner::Unit(id)) if game.units.get(&id).is_some_and(|actor| actor.job != WARP_JOB) => game.unit_names.want(id),
            Some(Owner::Player) => game.unit_names.want(game.account_id),
            _ => {}
        }
        let pointed = match under_pointer {
            Some(Owner::Unit(id)) => game
                .units
                .get(&id)
                // A hidden NPC has no name under it: it shows on hover.
                .filter(|actor| hidden_npc(actor) || (!actor.hidden && actor.kind != NPC && actor.sprites.is_some()))
                .zip(feet_of.get(&id))
                .map(|(actor, &feet)| (id, actor, feet)),
            Some(Owner::Player) => Some((game.account_id, &game.player, player_feet)),
            _ => None,
        };
        let pointed_id = pointed.map(|(id, ..)| id);
        // /showname: names in bold without the party (type 1), or thin with it (type 2).
        let bold = overhead::bold_names(game.show_name, net::langtype());
        let name_width = |text: &str| if bold { font.bold_width(text) } else { font.width(text) };
        if let Some((id, actor, feet)) = pointed {
            let tag = game.name_tags.get(&id).filter(|_| actor.kind == PLAYER);
            let color = name_color(actor.kind, actor.job, actor.level, our_summons.contains(&Some(id)), own_level);
            let siege = game.map_property.is_some_and(|(_, flags)| versus::siege(flags));
            let shown_name = if overhead::name_hidden(game.map_type, siege, game.unknown_names.contains(&id)) { HIDDEN_NAME } else { &actor.name };
            match tag {
                Some(tag) => {
                    let title = title_names.get(&tag.title).map(String::as_str);
                    let lines = if bold {
                        overhead::bold_name_lines(shown_name, &tag.position)
                    } else {
                        overhead::name_lines(shown_name, title, &tag.party, &tag.guild, &tag.position)
                    };
                    // A guild's emblem; without a guild, rathena tells a clan as the position with no guild name, and
                    // only our own clan's emblem is known.
                    // ponytail: a clanmate is told apart by our clan's name in that field.
                    let emblem = if !tag.guild.is_empty() {
                        game.emblems.get(&actor.guild).and_then(|(_, emblem)| emblem.as_ref())
                    } else {
                        game.clan.as_ref().filter(|clan| !tag.position.is_empty() && clan.name == tag.position).and_then(|clan| assets.clan.emblem(clan.id))
                    };
                    name_block = Some((lines, feet, color, emblem.filter(|_| game.show_emblems), siege));
                }
                // The Extras' monster level after its name.
                None if actor.kind == MONSTER && actor.level > 0 && self.graphics.monster_level => {
                    labels.push((format!("{} (Lv {})", crate::actor::shown_name(shown_name), actor.level), feet, color));
                }
                None => labels.push((shown_name.to_owned(), feet, color)),
            }
        }
        game.pointed = pointed_id;
        // The item under the pointer shows its name and amount.
        if let Some(Owner::Item(id)) = hovered(&game.hit_boxes, pointer.0, players_first).filter(|_| on_world)
            && let Some(item) = game.ground.get(&id)
        {
            let name = inventory::item_name(items, item.item, item.identified, 0);
            labels.push((messages::fill(message(messages::ITEM_AMOUNT), &[&name, &item.amount]), game.world.cell_position(item.cell), ITEM_NAME_COLOR));
        }

        // In-world overlays: under the feet (in sprite pixels, the way sprites are drawn) HP bars and names under them;
        // over the head cast bars and what's said.
        let sprite_point = |feet: [f32; 3], y: f32| view.sprite_rect(feet, [0.0, y], [0.0, y]).map(|[x, y, ..]| [x * screen()[0], y * screen()[1]]);
        let mut base = Layer::default();
        for (name, feet, color) in &labels {
            let name = crate::actor::shown_name(name);
            if let Some(point) = sprite_point(*feet, overhead::NAME_BELOW) {
                let [x, y] = overhead::label_corner(point, name_width(name), font.line_height(), screen());
                base.outlined_in_style(name, [x, y + overhead::NAME_TEXT_TOP], *color, bold);
            }
        }
        // The hovered player's block: the emblem (and on siege maps its frame) at the left, centred on the lines, the
        // lines after it, each from the same left edge.
        // ponytail: the siege frame always drawn (the game's option for it is unknown).
        game.hover_block = None;
        if let Some((lines, feet, color, emblem, siege)) = &name_block
            && let Some(point) = sprite_point(*feet, overhead::NAME_BELOW)
        {
            let frame = assets.guild.emblem_frame();
            let layout = overhead::block_layout(emblem.is_some(), siege.then_some(frame.size[0]));
            let text_width = lines.iter().map(|line| name_width(line)).fold(0.0, f32::max);
            let height = overhead::NAME_TEXT_TOP + overhead::NAME_LINE * lines.len() as f32;
            let [left, top] = overhead::label_corner(point, layout.text_x + text_width, height, screen());
            for (row, line) in lines.iter().enumerate() {
                base.outlined_in_style(line, [left + layout.text_x, top + overhead::NAME_TEXT_TOP + overhead::NAME_LINE * row as f32], *color, bold);
            }
            if let Some(frame_x) = layout.frame_x {
                base.sprites.push((frame, [left + frame_x, top + overhead::centred_on_lines(lines.len(), frame.size[1])], frame.size));
            }
            let emblem_box = emblem.zip(layout.emblem_x).map(|(emblem, x)| {
                let corner = [left + x, top + overhead::centred_on_lines(lines.len(), guild::EMBLEM_SIZE[1])];
                base.sprites.push((emblem, corner, guild::EMBLEM_SIZE));
                [corner[0], corner[1], guild::EMBLEM_SIZE[0], guild::EMBLEM_SIZE[1]]
            });
            game.hover_block = Some((lines.clone(), emblem_box));
        }
        // ponytail: nothing says how camps look; a square in the camp's color over each player's head, and the score
        // as "A : B" under the minimap (the top middle is the announcements').
        if let (Some(ours), Some((_, marks))) = (game.battle.camp(game.account_id), &game.camp_looks) {
            for (id, camp) in &game.battle.camps {
                let Some(above) = feet_of.get(id).and_then(|&feet| sprite_point(feet, -100.0)) else { continue };
                let mark = &marks[usize::from(*camp != ours)];
                base.sprites.push((mark, [above[0] - 4.0, above[1] - 12.0], [8.0, 8.0]));
            }
        }
        if let Some([a, b]) = game.battle.score {
            let score = format!("{a} : {b}");
            base.outlined(&score, [(screen()[0] - 12.0 - font.width(&score)).floor(), 166.0]);
        }
        // The frames a second and the ping in the bottom-right corner, an extra (Extras > FPS and ping).
        if self.graphics.fps_ping {
            let text = self.meter.text();
            base.outlined(&text, [(screen()[0] - 8.0 - font.width(&text)).floor(), screen()[1] - 20.0]);
        }
        // On a siege map (not a battleground) other players in a guild, and the guardians, carry its emblem over their
        // heads; it follows the unit but doesn't grow with the zoom.
        game.head_emblems.clear();
        if game.map_property.is_some_and(|(_, flags)| versus::siege(flags)) {
            for (id, actor) in &game.units {
                let wears = guild::wears_head_emblem(actor.kind == PLAYER, actor.job, actor.guild, actor.cloaked || actor.hidden, *id == game.account_id);
                let Some(&feet) = feet_of.get(id).filter(|_| wears) else { continue };
                let (Some(emblem), Some(at_feet), Some(above)) =
                    (game.emblems.get(&actor.guild).and_then(|(_, emblem)| emblem.as_ref()), sprite_point(feet, 0.0), sprite_point(feet, -100.0))
                else {
                    continue;
                };
                // The unit's perspective factor, from the screen pixels a sprite pixel takes at its feet.
                let perspective = guild::perspective((at_feet[1] - above[1]) / 100.0, screen()[1]);
                let [left, top, right, bottom] = guild::head_emblem_box(at_feet, screen(), perspective);
                base.sprites.push((emblem, [left.round(), top.round()], guild::EMBLEM_SIZE));
                game.head_emblems.push((actor.name.clone(), actor.guild, [left, top, right, bottom]));
            }
        }
        let status = |id| game.status.get(&id).copied().unwrap_or(0);
        let [border, background, green, red, blue, hunger, third] = &assets.bars;
        // Each bar: whose, where, its rows (value, maximum, color, low color), its border and background.
        let mut bars = Vec::new();
        if game.show_bars {
            let mut rows =
                vec![(status(net::STATUS_HP), status(net::STATUS_MAX_HP), green, red), (status(net::STATUS_SP), status(net::STATUS_MAX_SP), blue, blue)];
            // ponytail: a 4th job's third row taken as its AP.
            if basic_info::fourth_job(game.me.job) {
                rows.push((status(net::STATUS_AP), status(net::STATUS_MAX_AP), third, third));
            }
            bars.push((overhead::BarOwner::Player, "player".to_string(), player_feet, rows, [border, background], overhead::bar_fill as overhead::Fill));
        }
        // The player's own summons while in sight: HP, SP, and a homunculus's or pet's hunger.
        // ponytail: hunger fills over a maximum of 100.
        let pair = |value: u32, max: u32| (i64::from(value), i64::from(max));
        let hp_sp = |[hp, max_hp, sp, max_sp]: [u32; 4]| {
            let ((hp, max_hp), (sp, max_sp)) = (pair(hp, max_hp), pair(sp, max_sp));
            vec![(hp, max_hp, green, red), (sp, max_sp, blue, blue)]
        };
        let mut summons = Vec::new();
        if let (Some(id), Some(homunculus)) = (game.homunculus_id, &game.homunculus) {
            let mut rows = hp_sp([homunculus.hp, homunculus.max_hp, homunculus.sp, homunculus.max_sp]);
            rows.push((i64::from(homunculus.hunger), 100, hunger, red));
            summons.push(("homunculus", id, rows));
        }
        if let Some(hired) = &game.mercenary {
            summons.push(("mercenary", hired.id, hp_sp([hired.hp, hired.max_hp, hired.sp, hired.max_sp])));
        }
        if let Some((id, values)) = game.elemental {
            summons.push(("elemental", id, hp_sp(values)));
        }
        if let (Some(id), Some(pet)) = (game.pet_id, &game.pet) {
            summons.push(("pet", id, vec![(i64::from(pet.hunger), 100, hunger, red)]));
        }
        for (kind, id, rows) in summons {
            if let Some(&feet) = feet_of.get(&id) {
                bars.push((overhead::BarOwner::Summon, kind.to_string(), feet, rows, [border, background], overhead::bar_fill));
            }
        }
        // Monsters' bars in their own colors; a dying unit's bar shows empty while it dies, and its corpse has none.
        // Party members and battleground teammates fill by whole percents.
        bars.extend(game.unit_hp.iter().filter_map(|(id, &(hp, max))| {
            let actor = game.units.get(id)?;
            let hp = actor.bar_hp(hp, now)?;
            let monster = actor.kind == MONSTER;
            // /monsterhp off: no monster's bar.
            // ponytail: by the unit's kind. The game hides every bar the HP-info packets gave (a stranger's too), but
            // unit_hp doesn't keep where a bar came from; keep it per source if strangers' bars ever come from there.
            if monster && !game.monster_bars {
                return None;
            }
            let [border, background, fill, low] = if monster { assets.monster_bars.each_ref() } else { [border, background, green, red] };
            let filled: overhead::Fill = if monster { overhead::bar_fill } else { overhead::party_fill };
            let owner = if monster { overhead::BarOwner::Monster(*id) } else { overhead::BarOwner::Character(*id) };
            Some((owner, id.to_string(), *feet_of.get(id)?, vec![(i64::from(hp), i64::from(max), fill, low)], [border, background], filled))
        }));
        // Monsters' bars under characters', the player's own on top (issue #1115).
        bars.sort_by_key(|bar| bar.0);
        game.bars_drawn.clear();
        for (_, whose, feet, rows, [border, background], filled) in bars {
            let Some(point) = sprite_point(feet, overhead::BAR_BELOW) else { continue };
            let [x, y] = [point[0].trunc() - overhead::BAR_WIDTH / 2.0, point[1].trunc()];
            let rects = overhead::gage(&rows, border, background, filled);
            game.bars_drawn.push((whose, [x, y, rects[0].1[2], rects[0].1[3]], rows.iter().map(|&(value, max, ..)| filled(value, max)).collect()));
            for (texture, [left, top, width, height]) in rects {
                base.sprites.push((texture, [x + left, y + top], [width, height]));
            }
        }
        // The Extras' monster HP: a hurt monster's (the server tells no other's) in numbers on a line under its bar, or
        // under its name while that shows (hovered).
        if self.graphics.monster_hp && game.monster_bars {
            for (id, &(hp, max)) in &game.unit_hp {
                let monster = game.units.get(id).is_some_and(|actor| actor.kind == MONSTER && actor.remove_at.is_none());
                let Some(&feet) = feet_of.get(id).filter(|_| monster) else { continue };
                let Some(bar) = sprite_point(feet, overhead::BAR_BELOW) else { continue };
                let under_name = sprite_point(feet, overhead::NAME_BELOW)
                    .filter(|_| pointed_id == Some(*id))
                    .map(|point| overhead::label_corner(point, 0.0, font.line_height(), screen())[1] + overhead::NAME_TEXT_TOP + font.line_height());
                let text = format!("{hp}/{max}");
                let top = under_name.unwrap_or(bar[1].trunc() + overhead::HP_LINE_TOP);
                base.outlined(&text, [bar[0].trunc() - (font.width(&text) / 2.0).round(), top]);
            }
        }

        // Over heads: cast bars filling green, and the words said there.
        game.casts.retain(|_, (start, length)| now.duration_since(*start) < *length);
        game.speech.retain(|_, (.., said)| now.duration_since(*said) < SPEECH_TIME);
        game.talkie_spots.retain(|id, _| game.speech.contains_key(&Some(*id)));
        let head = |unit: &Option<u32>| -> Option<[f32; 2]> {
            let feet = match unit {
                None => player_feet,
                Some(id) => *feet_of.get(id)?,
            };
            sprite_point(feet, -overhead::HEAD).map(|point| point.map(f32::round))
        };
        let [border, background, ..] = &assets.bars;
        for (unit, (start, length)) in &game.casts {
            let feet = match unit {
                None => player_feet,
                Some(id) => match feet_of.get(id) {
                    Some(&feet) => feet,
                    None => continue,
                },
            };
            let Some(top) = sprite_point(feet, -overhead::CAST_ABOVE) else { continue };
            let [left, y, width, height] = overhead::cast_rect(top);
            let done = now.duration_since(*start).as_secs_f32() / length.as_secs_f32();
            base.sprites.push((border, [left, y], [width, height]));
            base.sprites.push((background, [left + 1.0, y + 1.0], [width - 2.0, height - 2.0]));
            base.sprites.push((&assets.cast_fill, [left + 1.0, y + 1.0], [overhead::cast_fill(done), height - 2.0]));
        }
        // Combo windows: a bar under the cast bar's place, emptying as the window runs out.
        // ponytail: how the official client shows a combo window isn't knowable from rathena.
        game.combos.retain(|_, (start, length)| now.duration_since(*start) < *length);
        for (unit, &(start, length)) in &game.combos {
            let Some([x, y]) = head(unit) else { continue };
            let [left, top] = [x - overhead::CAST_BAR[0] / 2.0, y + overhead::CAST_BAR[1] + 1.0];
            base.sprites.push((border, [left, top], overhead::CAST_BAR));
            base.sprites.push((background, [left + 1.0, top + 1.0], [overhead::CAST_BAR[0] - 2.0, overhead::CAST_BAR[1] - 2.0]));
            base.sprites.push((
                &assets.combo_fill,
                [left + 1.0, top + 1.0],
                [((overhead::CAST_BAR[0] - 2.0) * share_left(start, length, now)).round(), overhead::CAST_BAR[1] - 2.0],
            ));
        }
        // Navigation: the trail to where it heads on this map (its arrows and marker go on the ground, with the cursor).
        let here = navigation::map_key(&game.map);
        let navi_next = game.navigation.as_ref().and_then(|active| active.next_cell(&here));
        if let Some(active) = &mut game.navigation {
            let gat = &game.world.gat;
            active.update_trail(&here, game.player.cell, navi_next, |from, to| world::find_trail(gat, from, to));
        }
        // Chat room signs over their owners' heads, like speech (not the room we're in).
        game.sign_rects.clear();
        // ponytail: boards overlap in the order of their owners' ids, the same every frame; the game's is the order
        // they were made in.
        let mut signs: Vec<(&u32, &chatroom::Sign)> = game.signs.iter().collect();
        signs.sort_unstable_by_key(|(owner, _)| **owner);
        for (owner, sign) in signs {
            if game.room.as_ref().is_some_and(|room| room.sign.id == sign.id) {
                continue;
            }
            let unit = (*owner != game.account_id).then_some(*owner);
            let feet = match unit {
                None => player_feet,
                Some(id) => match feet_of.get(&id).or_else(|| hidden_npc_feet.get(&id)) {
                    Some(&feet) => feet,
                    None => continue,
                },
            };
            let Some(point) = sprite_point(feet, -chatroom::SIGN_ABOVE) else { continue };
            // ponytail: the one yellow shop board is the vendor whose shop window is open.
            let picked = game.shop.as_ref().and_then(|shop| shop.vendor.as_ref()).is_some_and(|(vendor, ..)| vendor == owner);
            // A board is one piece: it covers the words of the boards under it, as a window does.
            let rect = chatroom::draw_sign(base.window(), &assets.chatroom, font, sign, point.map(f32::round), picked);
            game.sign_rects.push((rect, sign.id, sign.kind));
        }
        for (unit, (text, color, _)) in &game.speech {
            let Some(anchor) = head(unit) else { continue };
            let lines = overhead::lines(text);
            let size = overhead::size(lines.iter().map(|line| font.width(line)).fold(0.0, f32::max), lines.len());
            let corner = overhead::corner(anchor, size, screen());
            // So is a speech balloon.
            base.window();
            base.sprites.push((&assets.speech_fill, corner, size));
            for (edge, piece) in overhead::border(size) {
                base.sprites.push((&assets.speech_border, offset(corner, edge), piece));
            }
            for (row, line) in lines.into_iter().enumerate() {
                let place = offset(corner, [overhead::TEXT_AT[0], overhead::TEXT_AT[1] + row as f32 * overhead::LINE_STEP]);
                base.texts.push((line.clone(), offset(place, [1.0, 1.0]), [0, 0, 0]));
                base.texts.push((line, place, *color));
            }
        }

        // Windows over the world, NPC conversations over windows, tooltips over everything.
        let shown_items = game
            .inventory
            .items
            .iter()
            .chain(game.cart.items.iter().filter(|_| game.cart.frame.open))
            .map(|item| (item.id, item.identified))
            .chain(game.hotkeys.keys.iter().flatten().filter(|key| !key.skill).map(|key| (key.id, true)))
            .chain(game.viewing.iter().flat_map(|viewed| viewed.items.iter()).map(|item| (item.id, item.identified)))
            .chain(game.attendance.iter().flat_map(|_| self.attendance.rewards.iter()).map(|&(item, _)| (item, true)));
        for (id, identified) in shown_items {
            if let Some(info) = items.get(&id) {
                let path = inventory::icon_path(info, identified);
                icons.entry(path.clone()).or_insert_with(|| gpu.try_load_texture(grf, &path, false).ok());
            }
        }
        let jobs = skills::tabs(skill_trees, game.me.job, &game.skills);
        let points = game.skill_points();
        let sheet = skills::Sheet { trees: skill_trees, jobs: &jobs, skills: &game.skills, info: skill_info, points };
        let skill_icons = game
            .skill_window
            .icons(&sheet)
            .into_iter()
            .chain(game.guild.as_ref().map(|guild| game.guild_window.icons(guild, skill_info)).unwrap_or_default())
            .chain(homunculus::SkillList::icons(&game.mercenary_skills, skill_info))
            .chain(homunculus::SkillList::icons(&game.homunculus_skills, skill_info))
            .chain(game.hotkeys.keys.iter().flatten().filter(|key| key.skill).filter_map(|key| skill_info.get(&(key.id as u16)).map(skills::icon_path)));
        let status_paths =
            game.status_icons.iter().filter_map(|(kind, ..)| status_icon_files.get(kind).map(|(_, file)| format!("data\\texture\\effect\\{file}")));
        // The style shop's list of what will be bought, by the zeny and coupons carried.
        let style_zeny = game.status.get(&net::STATUS_ZENY).copied().unwrap_or(0);
        let style_carried: HashMap<u32, u32> = game.inventory.items.iter().fold(HashMap::new(), |mut carried, item| {
            *carried.entry(item.id).or_default() += u32::from(item.amount);
            carried
        });
        let style_has = |id: u32| style_carried.get(&id).copied().unwrap_or(0);
        let style_job = game.player.look.as_ref().map_or(game.me.job, |look| look.job);
        let style_rows =
            game.stylist.as_ref().map(|window| stylist::list(&self.styling_shop, style_job, window.picks, style_zeny, style_has)).unwrap_or_default();
        let mut shop_icons = game.shop.as_ref().map(|shop| shop.icons(items)).unwrap_or_default();
        shop_icons.extend(game.stylist.as_ref().map(|window| window.icons(items, &style_rows)).unwrap_or_default());
        shop_icons.extend(game.cashshop.as_ref().map(|shop| shop.icons(items)).unwrap_or_default());
        let mut pick_icons = game.pick.as_ref().map(|(list, _)| list.icons(items, skill_info)).unwrap_or_default();
        pick_icons.extend(game.refine.as_ref().map(|window| window.icons(items, &game.inventory.items)).unwrap_or_default());
        pick_icons.extend(game.reform.as_ref().map(|window| window.icons(items)).unwrap_or_default());
        pick_icons.extend(game.grade.as_ref().map(|window| window.icons(items, &game.inventory.items)).unwrap_or_default());
        pick_icons.extend(game.enchant.as_ref().map(|window| window.icons(items, &game.inventory.items)).unwrap_or_default());
        pick_icons.extend(game.materials.as_ref().map(|window| window.icons(items, &game.inventory.items)).unwrap_or_default());
        pick_icons.extend(game.forge.as_ref().map(|window| window.icons(items)).unwrap_or_default());
        pick_icons.extend(game.merge.as_ref().map(|window| window.icons(items)).unwrap_or_default());
        pick_icons.extend(game.synthesis.as_ref().map(|window| window.icons(items, &game.inventory.items)).unwrap_or_default());
        pick_icons.extend(game.upgrade.as_ref().map(|window| window.icons(items, &game.inventory.items)).unwrap_or_default());
        pick_icons.extend(game.achievement_window.icons(achievement_info));
        pick_icons.extend(game.roulette.as_ref().map(|window| window.icons(items)).unwrap_or_default());
        // With compare on, the description's item next to what's worn in its slot.
        let compared = game
            .item_window
            .as_ref()
            .filter(|window| game.inventory.compare && !window.compare)
            .and_then(|window| Some((window.position, iteminfo::compared(&window.shown, &game.inventory.items)?)))
            .map(|(position, worn)| {
                let mut window = iteminfo::ItemWindow::new(iteminfo::Shown::of(worn));
                window.compare = true;
                window.position = iteminfo::compare_place(position);
                window
            });
        let mut trade_icons = game.trade.as_ref().map(|trade| trade.icons(items)).unwrap_or_default();
        trade_icons.extend(game.item_window.as_ref().map(|window| window.images(items)).unwrap_or_default());
        trade_icons.extend(game.card_window.as_ref().map(|window| window.images(items)).unwrap_or_default());
        trade_icons.extend(compared.iter().flat_map(|window| window.images(items)));
        trade_icons.extend(game.card_view.iter().map(|view| view.path.clone()));
        trade_icons.extend(game.quest_window.icons(&game.quests, quest_texts, items));
        if game.vend_setup.is_some() {
            trade_icons.extend(vend::icons(items, game.cart.items.iter().map(|item| (item.id, item.identified))));
        }
        if let Some(shop) = &game.my_shop {
            trade_icons.extend(vend::icons(items, shop.goods.iter().map(|good| (good.item.id, good.item.identified))));
        }
        if let Some(history) = &game.sell_history {
            trade_icons.extend(vend::icons(items, history.sales.iter().map(|sale| (sale.item.id, sale.item.identified))));
        }
        if game.buying_setup.is_some() {
            trade_icons.extend(vend::icons(items, game.inventory.items.iter().map(|item| (item.id, item.identified))));
        }
        if let Some(store) = &game.my_buying_store {
            trade_icons.extend(vend::icons(items, store.items.iter().map(|item| (item.item_id, true))));
        }
        trade_icons.extend(game.mail.icons(items));
        trade_icons.extend(game.package_pick.iter().flat_map(|pick| pick.icons(items)));
        trade_icons.extend(game.pickup_popup.as_ref().map(|popup| popup.icon.clone()).filter(|icon| !icon.is_empty()));
        trade_icons.extend(game.catalog.as_ref().map(|catalog| catalog.icons(items)).unwrap_or_default());
        let said = game.dialog.iter().flat_map(|dialog| npc_say::pictures(&dialog.lines));
        trade_icons.extend(said.filter_map(|id| items.get(&id)).map(|info| inventory::icon_path(info, true)));
        for path in skill_icons.chain(status_paths).chain(shop_icons).chain(pick_icons).chain(game.storage.icons(items)).chain(trade_icons) {
            icons.entry(path.clone()).or_insert_with(|| gpu.try_load_texture(grf, &path, false).ok());
        }
        party::load_icons(icons, gpu, grf, game.party.as_ref());
        roulette::load_grey(icons, gpu, grf, items, game.roulette.as_ref());
        // Online guild members' heads, for the member list.
        if game.guild_window.frame.open {
            for member in game.guild.iter().flat_map(|guild| guild.members.iter()).filter(|member| member.online) {
                icons.entry(guild::head_key(member)).or_insert_with(|| {
                    let look = actor::Look { job: member.job, sex: member.sex as u8, hair: member.hair, hair_color: member.hair_color, ..Default::default() };
                    actor::head_image(grf, &look).map(|image| gpu.texture(&image, false))
                });
            }
        }
        // NPC windows: a window like the others (`front`).
        let mut overlay = Layer::of(Top::NpcDialog);
        let mut dialog_links = Vec::new();
        if let Some(dialog) = &game.dialog {
            // The say window, once something was said: a menu or an input box alone has none, nor has a warp list.
            if dialog.say_window() {
                let lines: links::LinkedLines = dialog
                    .lines
                    .iter()
                    .flat_map(|line| wrap_linked_by(font, &npc_say::font_tags(line), game.say.wrap_width(), true, links::Target::npc_color))
                    .collect();
                let heights: Vec<f32> = lines.iter().map(|pieces| npc_say::line_height(font.line_height(), pieces)).collect();
                game.say.text_height = heights.iter().map(|height| height + npc_say::LINE_GAP).sum();
                game.say.scroll_by(0.0);
                game.say.draw(&mut overlay, &assets.chrome, &assets.pickup, &assets.say);
                // The text is cut at the panel's edges: a line half out shows its inside part, and only that part of
                // a link or a picture takes a click.
                let panel = game.say.panel_box();
                overlay.clipped(Some(panel));
                let mut drawn = Vec::new();
                let mut above = 0.0;
                for (pieces, height) in lines.iter().zip(heights) {
                    let place = game.say.line_at(above, height);
                    above += height + npc_say::LINE_GAP;
                    let Some([mut x, top]) = place else { continue };
                    let left = x;
                    let y = top + height - font.line_height();
                    for (color, piece, item) in pieces {
                        // An item's picture: its icon in a box of its own, pointed and right-clicked like an item.
                        if let Some(links::Target::Picture(id)) = item {
                            let corner = [x, top + height - npc_say::PICTURE];
                            if let Some(icon) = items.get(id).and_then(|info| icons.get(&inventory::icon_path(info, true))).and_then(Option::as_ref) {
                                overlay.sprites.push((icon, corner, icon.size));
                            }
                            if let Some(area) = npc_say::cut([corner[0], corner[1], npc_say::PICTURE, npc_say::PICTURE], panel) {
                                dialog_links.push((area, links::Target::Picture(*id)));
                            }
                            x += npc_say::PICTURE;
                            continue;
                        }
                        // An emotion's picture: its frame with the sprite's origin at the box's middle.
                        if let Some(links::Target::Emotion(id)) = item {
                            let size = npc_say::EMOTION_PICTURE;
                            let middle = [x + size / 2.0, top + height - size / 2.0];
                            if let (Some(sprite), Some((_, placed))) = (&game.emotion_sprite, say_emotions.iter().find(|(shown, _)| shown == id)) {
                                for (key, position, part, _) in placed {
                                    overlay.sprites.push((sprite.texture(*key), offset(middle, *position), *part));
                                }
                            }
                            if let Some(area) = npc_say::cut([x, top + height - size, size, size], panel) {
                                dialog_links.push((area, links::Target::Emotion(*id)));
                            }
                            x += size;
                            continue;
                        }
                        let width = font.width(piece);
                        overlay.texts.push((piece.clone(), [x, y], *color));
                        // Links underlined in their colour, and clickable.
                        if let Some(item) = item {
                            let line = if matches!(item, links::Target::Url(_)) { &assets.url_line } else { &assets.link_line };
                            overlay.sprites.push((line, [x, y + font.line_height() - 1.0], [width, 1.0]));
                            if let Some(area) = npc_say::cut([x, y, width, font.line_height()], panel) {
                                dialog_links.push((area, item.clone()));
                            }
                        }
                        x += width;
                    }
                    if let Some(area) = npc_say::cut([left, top, x - left, height], panel) {
                        drawn.push((pieces.iter().map(|(_, piece, _)| piece.as_str()).collect(), area));
                    }
                }
                game.say.drawn = drawn;
                overlay.clipped(None);
                let [x, y, _, _] = game.say.button_box();
                match dialog.button {
                    DialogButton::Next => overlay.sprites.push(button_sprite(pointer, [x, y], &assets.next)),
                    DialogButton::Close => overlay.sprites.push(button_sprite(pointer, [x, y], &assets.close)),
                    DialogButton::None => {}
                }
            }
            if let Some(menu) = &dialog.menu {
                let corner = menu.frame(&game.npc_menu).position;
                menu.draw(overlay.window(), &assets.chrome, &assets.pickup, &assets.npc_menu, corner, font);
                let [ok, cancel] = menu.buttons().map(|place| offset(corner, place));
                overlay.sprites.push(button_sprite(pointer, ok, &assets.ok));
                overlay.sprites.push(button_sprite(pointer, cancel, &assets.cancel));
            }
            if let Some(input) = &dialog.input {
                input.draw(overlay.window(), &assets.chrome, &assets.pickup, &assets.npc_input);
                overlay.sprites.push(button_sprite(pointer, input.ok_on(), &assets.ok));
            }
        }
        // A captcha check over everything, once the server asks.
        if let Some(check) = game.captcha.as_ref().filter(|check| check.asked.is_some()) {
            check.draw(overlay.window(), &assets.chrome, &assets.captcha, font, messages, screen(), now);
            overlay.sprites.push(button_sprite(pointer, captcha::ok_on(screen()), &assets.ok));
        }

        let mut tooltip = Layer::over();
        // A pointed item picture in the NPC window: the item's name over it.
        if let Some((area, links::Target::Picture(id))) =
            dialog_links.iter().rev().find(|(area, _)| contains([area[0], area[1]], [area[2], area[3]], pointer.0))
            && items.contains_key(id)
        {
            let name = inventory::item_name(items, *id, true, 0);
            window::tooltip(&mut tooltip, &assets.chrome, font, &name, offset([area[0], area[1]], npc_say::PICTURE_NAME_AT), [255; 3]);
        }
        // A sign's cut words show whole while the pointer is on its text: a darker speech balloon over the text, the
        // words starting where they were (the topmost sign, as a press takes it); not through a window over it.
        if !game.on_window(pointer.0, assets.message.size)
            && let Some((rect, id, _)) =
                game.sign_rects.iter().rev().find(|(rect, ..)| contains([rect[0], rect[1]], [rect[2] - rect[0], rect[3] - rect[1]], pointer.0))
            && let strip = chatroom::text_strip(*rect)
            && contains([strip[0], strip[1]], [strip[2], strip[3]], pointer.0)
            && let Some(text) = game.signs.values().find(|sign| sign.id == *id).and_then(|sign| chatroom::whole_text(font, sign))
        {
            window::whole_text(&mut tooltip, &assets.chrome, font, &text, [strip[0], strip[1]]);
        }
        let mut chat_layer = Layer::default();
        // The chat window on a layer of its own, to go half see-through while it's held.
        let mut chat_window = Layer { faded: game.chat.faded(), ..Layer::of(Top::Chat) };
        let open = game.chat_mode.chat_line_open();
        let caret = open && (game.entered.elapsed().as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
        let name_of = |item: &links::ItemLink| inventory::item_name(items, item.id, true, item.refine);
        // The basic info and chat windows are kept as they're left.
        let job = pc_job_names.get(&game.me.job).map_or("", String::as_str);
        // A window that grew (more zeny, a longer HP line) takes the hotbar's place: the bar moves out of its way.
        if game.basic_info.update_width(font, messages, &game.status, job) {
            game.hotkeys.clear_of(game.basic_info.bounds(), screen()[0]);
        }
        game.basic_info.save_if_changed();
        game.chat.save_if_changed();
        game.chat.layout(&|text| font.width(text), &name_of);
        game.chat.measure_tabs(messages, &|text| font.width(text));
        game.chat.mode_icon = game.chat_mode.icon();
        game.chat_links = game.chat.draw(&mut chat_window, &assets.chat, font, messages, open, caret, &name_of);
        let mut chat_lists = Layer::of(Top::Chat);
        game.chat.draw_lists(&mut chat_lists, &assets.chat, messages);
        // Torn-off chat windows over it, each on its own layer to fade while held.
        let caret_blink = (game.entered.elapsed().as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
        let mut torn_layers = Vec::new();
        for (index, window) in game.chat.torn.iter().enumerate() {
            let mut layer = Layer { faded: window.faded(), ..Layer::of(Top::Chat) };
            let links = game.chat.draw_torn(index, &mut layer, &assets.chat, font, messages, caret_blink, &name_of);
            game.chat_links.extend(links);
            torn_layers.push(layer);
        }
        // The input bar buttons' tooltips: the shared box, over the button.
        if let Some((text, corner)) = game.chat.tooltip(pointer.0).and_then(|(id, corner)| Some((messages.get(id)?, corner))) {
            window::tooltip(&mut tooltip, &assets.chrome, font, text, corner, [255; 3]);
        }
        let size = [game.world.gat.width as u32, game.world.gat.height as u32];
        // NPC marks last until they're taken down. Each blinks from the moment it was set.
        game.marks.retain(|(_, (_, _, until, _))| until.is_none_or(|until| until > now));
        // The pickup popup's five seconds; an open inventory has been seen.
        if game.pickup_popup.as_ref().is_some_and(|popup| !popup.alive(control::now())) {
            game.pickup_popup = None;
        }
        if game.inventory.frame.open {
            game.new_items = false;
        }
        game.inventory.note_open();
        // What the equipment window's dismount and Cart Items buttons go by.
        game.equipment.option = game.player.hide_option;
        game.equipment.job = game.me.job;
        game.equipment.cart = game.cart.cart.is_some();
        if game.quest_window.frame.open {
            game.quest_icon = false;
        }
        game.basic_info.fourth = basic_info::fourth_job(game.me.job);
        game.basic_info.doram = basic_info::doram(game.me.job);
        game.banners.current(control::now());
        game.level_ups.seen(level_up::opened(&game.status_window.frame), level_up::opened(&game.skill_window.frame));
        let marks: Vec<_> = game
            .marks
            .iter()
            .filter(|(_, (_, _, _, set))| minimap::mark_visible(0, now.saturating_duration_since(*set).as_millis()))
            .map(|(_, (cell, color, _, _))| (*cell, color))
            .collect();
        // Party members on this map, in their colours (their places in the list when they were added).
        if game.party_colors.is_empty() {
            game.party_colors = (0..17).map(|place| gpu.solid(minimap::party_color(place))).collect();
        }
        let members: Vec<_> = game
            .party
            .iter()
            .flat_map(|party| party.members.iter())
            .filter_map(|member| Some((member.color, member.info.account, party::on_minimap(member, game.account_id, &game.map)?)))
            .collect();
        // On a battleground, teammates in our camp's color.
        let mut dots: Vec<_> = members.iter().map(|&(place, _, cell)| (cell, &game.party_colors[place.min(16)])).collect();
        if let Some((team_dot, _)) = &game.camp_looks {
            dots.extend(game.battle.dots.values().map(|&[x, y]| ([i32::from(x), i32::from(y)], team_dot)));
        }
        // Guild members not in the party.
        let in_party = |account: &u32| members.iter().any(|(_, member, _)| member == account);
        let guild: Vec<[i32; 2]> =
            game.guild_places.iter().filter(|(account, _)| !in_party(account) && **account != game.account_id).map(|(_, cell)| *cell).collect();
        let boss = game.boss.as_ref().map(|(_, cell)| *cell);
        // The overview's window, cut again only when the zoom, the window or the view changed.
        let overview = match (&game.minimap, game.minimap_view) {
            (_, minimap::View::Hidden) | (None, _) => None,
            (Some(image), view) => {
                let window = minimap::window(minimap::share(game.player.cell, size), game.minimap_zoom);
                let key = minimap::crop_key(image, window, game.minimap_zoom, view);
                if game.minimap_crop.as_ref().is_none_or(|(cut, _)| *cut != key) {
                    let part = minimap::crop(image, window, game.minimap_zoom, view.alpha());
                    game.minimap_crop = Some((key, gpu.texture(&part, true)));
                }
                game.minimap_crop.as_ref().map(|(_, texture)| texture)
            }
        };
        let markers = minimap::Markers {
            cell: game.player.cell,
            yaw: game.player.rot,
            marks: &marks,
            quests: &game.quest_marks.iter().map(|&(_, cell, _, color)| (cell, color)).collect::<Vec<_>>(),
            store: game.store_mark,
            party: &dots,
            guild: &guild,
            boss,
        };
        if game.minimap_shown() {
            let pointed = minimap::Pointer { at: pointer.0, down: pointer.1 };
            minimap::draw(&mut chat_layer, &assets.minimap, overview, size, game.minimap_zoom, &markers, pointed, game.minimap_buttons);
        }
        if game.minimap_buttons
            && !game.minimap_window.covers(pointer.0)
            && game.window_at(pointer.0).is_none()
            && let Some((name, corner)) = minimap::button_corner_at(pointer.0)
        {
            let text = messages.get(minimap::tooltip_id(name)).map(String::as_str).unwrap_or("");
            if !text.is_empty() {
                window::tooltip(&mut tooltip, &assets.chrome, font, text, offset(corner, [0.0, -20.0]), [255; 3]);
            }
        }
        // Status icons down the right, each with the clock of its time (orange in the last minute).
        // In the game's five priority passes, 42 as 12.
        let started: Vec<(u16, (Instant, Option<Instant>))> = game.status_icons.iter().map(|&(kind, start, end)| (kind, (start, end))).collect();
        let order = status_tip::placed(&started, |kind| status_icon_files.get(&kind).map(|(priority, _)| *priority));
        let shown = order.iter().filter_map(|(kind, (start, end))| {
            let (_, file) = status_icon_files.get(kind)?;
            Some((*kind, icons.get(&format!("data\\texture\\effect\\{file}"))?.as_ref()?, start, end))
        });
        game.status_tip = None;
        for (order, (kind, icon, start, end)) in shown.enumerate() {
            let corner = status_tip::icon_corner(order, screen());
            // Pointed at: what it is and the time it has left, in a box at its left, rebuilt each frame.
            // /stateinfo off: no description.
            if game.state_info
                && status_tip::on_icon(corner, pointer.0)
                && let Some(info) = state_infos.get(&kind)
            {
                let left = end.filter(|_| info.time_limit).map(|end| end.saturating_duration_since(now).as_secs());
                let lines = status_tip::lines(info, left, messages);
                let widest = lines.iter().map(|(line, _)| font.width(line)).fold(0.0, f32::max);
                let (box_corner, size) = status_tip::place(corner, widest, lines.len(), font.line_height());
                tooltip.sprites.push((&assets.speech_fill, box_corner, size));
                for (edge, piece) in overhead::border(size) {
                    tooltip.sprites.push((&assets.speech_border, offset(box_corner, edge), piece));
                }
                for (row, (line, color)) in lines.iter().enumerate() {
                    let at = status_tip::line_at(box_corner, row, font.line_height());
                    tooltip.texts.push((line.clone(), offset(at, [1.0, 1.0]), [0, 0, 0]));
                    tooltip.texts.push((line.clone(), at, *color));
                }
                game.status_tip = Some(lines.into_iter().map(|(line, _)| line).collect());
            }
            let scale = (STATUS_ICON / icon.size[0].max(icon.size[1])).min(1.0);
            let size = icon.size.map(|value| value * scale);
            let (draw_icon, draw_clock) = status_tip::icon_sprites(*end, game.blind.showing());
            if draw_icon {
                chat_layer.sprites.push((icon, offset(corner, [(STATUS_ICON - size[0]) / 2.0, (STATUS_ICON - size[1]) / 2.0]), size));
            }
            if draw_clock {
                let end = end.unwrap();
                let left = end.saturating_duration_since(now).as_secs_f32();
                let (color, share) = if left < 60.0 {
                    (1, 1.0 - left / 60.0)
                } else {
                    (0, now.duration_since(*start).as_secs_f32() / (end.duration_since(*start).as_secs_f32() - 60.0).max(1.0))
                };
                let step = ((share.clamp(0.0, 1.0) * CLOCK_STEPS as f32) as usize).min(CLOCK_STEPS);
                chat_layer.sprites.push((&assets.clocks[color][step], corner, [STATUS_ICON; 2]));
            }
        }
        // The quest tracker, under the minimap.
        if game.quest_window.tracker {
            quest_tracker::draw(&mut chat_layer, &quest_tracker::blocks(&game.quests, quest_texts, &game.quest_window.hidden, messages));
        }
        game.status_height = game.status_window.height();
        // Our own HP in the party window comes from our status.
        let own_hp = [net::STATUS_HP, net::STATUS_MAX_HP].map(|kind| game.status.get(&kind).copied().unwrap_or(0) as i32);
        let account = game.account_id;
        if let Some(member) = game.party.as_mut().and_then(|party| party.member(account)) {
            member.hp = Some(own_hp);
        }
        // Announcements under the windows.
        game.announcements.expire(now);
        game.announcements.prepare(gpu, font, &|item: &links::ItemLink| inventory::item_name(items, item.id, true, item.refine));
        if let Some(window) = &mut game.attendance {
            window.prepare(gpu, font);
        }
        let mut announce_layer = Layer::default();
        game.announcements.draw(&mut announce_layer);
        game.level_ups.draw(&mut announce_layer, &assets.level_up, pointer);
        // ponytail: the new-quest icon covers the base level button when both are up.
        if game.quest_icon {
            quest_notice::draw_icon(&mut announce_layer, &assets.quest_notice, pointer);
        }
        game.banners.draw(&mut announce_layer, &assets.quest_notice, font);
        // The pickup popup is a window like the others: on top when it shows, under what's pressed after. It takes no
        // clicks.
        let mut pickup_layer = Layer::of(Top::Pickup);
        if let Some(popup) = &game.pickup_popup {
            let icon = icons.get(&popup.icon).and_then(Option::as_ref);
            popup.draw(&mut pickup_layer, &assets.chrome, &assets.pickup, icon, font);
        }
        let mut layers = vec![base, announce_layer, pickup_layer, chat_window, chat_lists];
        layers.extend(torn_layers);
        layers.push(chat_layer);
        let mut preview = Some(preview);
        let numbers = self.graphics.cooldown_numbers.then_some(font);
        let cooling = skills::Cooling { cooldowns: &game.cooldowns, fan: &assets.fan, now: control::now(), numbers };
        // An inventory item being dragged: where it could be worn, for the equipment window's ovals.
        let dropping = match game.dragging {
            Some((Dragged::Item(index), _, true)) => game.inventory.get(index).map(|item| item.location),
            _ => None,
        };
        for &id in &game.windows {
            let mut layer = Layer::of(Top::Panel(id));
            match id {
                Panel::Hotkeys => game.hotkeys.draw(
                    &mut layer,
                    &mut tooltip,
                    &assets.chrome,
                    &assets.hotkeys,
                    icons,
                    items,
                    skill_info,
                    &game.skills,
                    &game.inventory.items,
                    font,
                    messages,
                    pointer.0,
                    &cooling,
                    &self.keybinds,
                ),
                Panel::Skills => {
                    game.skill_window.draw(&mut layer, &mut tooltip, &assets.chrome, &assets.skills, icons, font, messages, &sheet, pointer, &cooling)
                }
                Panel::BasicInfo => {
                    let info = basic_info::Info {
                        name: &game.me.name,
                        job: pc_job_names.get(&game.me.job).map_or("", String::as_str),
                        status: &game.status,
                        unread_mail: game.mail.unread,
                        reward_waiting: game.achievements.values().any(|achievement| achievement::claimable(Some(achievement))),
                        new_items: game.new_items,
                        new_level: game.level_ups.base,
                        new_job_level: game.level_ups.job,
                        overweight: game.overweight,
                        keys: Some(&self.keybinds),
                        exp_hundredths: self.graphics.exp_hundredths,
                    };
                    game.basic_info.draw(&mut layer, &mut tooltip, &assets.chrome, &assets.basic_info, font, messages, &info, pointer.0);
                }
                Panel::Inventory => game.inventory.draw(
                    &mut layer,
                    &mut tooltip,
                    &assets.chrome,
                    &assets.inventory,
                    icons,
                    items,
                    messages,
                    font,
                    pointer.0,
                    (card_names, &game.char_names, self.graphics.item_options.then_some(option_texts)),
                ),
                Panel::Cart if game.cart.cart.is_some() => game.cart.draw(
                    &mut layer,
                    &mut tooltip,
                    &assets.chrome,
                    &assets.inventory,
                    icons,
                    items,
                    messages,
                    font,
                    pointer.0,
                    (card_names, &game.char_names, self.graphics.item_options.then_some(option_texts)),
                ),
                Panel::Cart => {}
                Panel::Pet => {
                    if let Some(pet) = &game.pet {
                        let blink = (game.entered.elapsed().as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
                        game.pet_window.draw(&mut layer, &assets.chrome, &assets.pet, font, messages, pet, game.me.job, pointer, blink);
                    }
                }
                Panel::Mercenary => {
                    if let Some(hired) = &game.mercenary {
                        let job = game.units.get(&hired.id).map_or(0, |actor| actor.job);
                        game.mercenary_window.draw(&mut layer, &assets.chrome, &assets.mercenary, font, messages, hired, job, pointer);
                    }
                }
                Panel::MercenarySkills => {
                    if game.mercenary.is_some() {
                        let list = &game.mercenary_skill_list;
                        let skills = &game.mercenary_skills;
                        list.draw(&mut layer, &assets.chrome, &assets.companion_skills, &assets.skills, icons, font, messages, skills, 0, skill_info, pointer);
                    }
                }
                Panel::Homunculus => {
                    if let Some(homunculus) = &game.homunculus {
                        let blink = (game.entered.elapsed().as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
                        game.homunculus_window.draw(&mut layer, &mut tooltip, &assets.chrome, &assets.homunculus, font, messages, homunculus, pointer, blink);
                    }
                }
                Panel::HomunculusSkills => {
                    if let Some(homunculus) = &game.homunculus {
                        let list = &game.homunculus_skill_list;
                        let skills = &game.homunculus_skills;
                        let points = homunculus.skill_points;
                        list.draw(
                            &mut layer,
                            &assets.chrome,
                            &assets.companion_skills,
                            &assets.skills,
                            icons,
                            font,
                            messages,
                            skills,
                            points,
                            skill_info,
                            pointer,
                        );
                    }
                }
                Panel::Cutin => {
                    if let Some(cutin) = &game.cutin {
                        cutin.draw(&mut layer, &assets.chrome, &assets.cutin, pointer.0);
                    }
                }
                Panel::Status => {
                    let guild = game.guild.as_ref().map_or("", |guild| guild.name.as_str());
                    game.status_window.draw(&mut layer, &mut tooltip, &assets.chrome, &assets.status, font, messages, &game.status, guild, pointer);
                }
                Panel::Guild => {
                    if let Some(guild) = &game.guild {
                        let emblem = game.emblems.get(&guild.id).and_then(|(_, emblem)| emblem.as_ref());
                        game.guild_window.draw(
                            &mut layer,
                            &assets.chrome,
                            &assets.guild,
                            icons,
                            font,
                            messages,
                            guild,
                            (pc_job_names, skill_info),
                            &self.agit_names,
                            emblem,
                            pointer,
                        );
                    }
                }
                Panel::Clan => {
                    if let Some(clan) = &game.clan {
                        game.clan_window.draw(&mut layer, &assets.chrome, &assets.clan, messages, clan, pointer.0);
                    }
                }
                Panel::Party => {
                    let stem = |map: &str| map.trim_end_matches(".gat").to_owned();
                    let our_hp = [net::STATUS_HP, net::STATUS_MAX_HP].map(|id| game.status.get(&id).copied().unwrap_or(0) as i32);
                    let on_screen = |account: u32| game.units.contains_key(&account);
                    game.party_window.draw(
                        &mut layer,
                        &mut tooltip,
                        &assets.chrome,
                        &assets.party,
                        icons,
                        font,
                        messages,
                        game.party.as_ref(),
                        &game.friends,
                        (game.account_id, our_hp, &on_screen, &stem),
                        &game.member_windows.open.iter().map(|window| window.account).collect::<Vec<_>>(),
                        pointer,
                    );
                }
                Panel::Storage => {
                    let names = (&messages[..], card_names, &game.char_names);
                    game.storage.draw(&mut layer, &mut tooltip, &assets.chrome, &assets.storage, icons, items, names, font, pointer, caret);
                }
                Panel::StorageCategory(_) | Panel::StorageSearch => {
                    let names = (&messages[..], card_names, &game.char_names);
                    if let Some(which) = storage_list(id) {
                        game.storage.draw_category(which, &mut layer, &mut tooltip, &assets.chrome, &assets.storage, icons, items, names, font, pointer.0);
                    }
                }
                Panel::Equipment => game.equipment.draw(
                    &mut layer,
                    &mut tooltip,
                    &assets.chrome,
                    &assets.equipment,
                    icons,
                    items,
                    messages,
                    font,
                    pointer.0,
                    &game.inventory.items,
                    preview.take().unwrap_or_default(),
                    (card_names, &game.char_names),
                    dropping,
                ),
            }
            layer.faded = game.panel_faded(id);
            layers.push(layer);
        }
        // A window's close button names the key that opens and closes it, 20 px above the button; Basic Info's minimize
        // button names its own.
        if let Some(panel) = game.window_at(pointer.0) {
            let button = match panel {
                Panel::BasicInfo => Some(game.basic_info.frame.at(game.basic_info.minimize_button())),
                _ => game.titled_frame(panel).map(|frame| frame.at(frame.close_button())),
            };
            if let Some(corner) = button.filter(|&corner| contains(corner, window::BUTTON_SIZE, pointer.0))
                && let Some(keys) = panel_action(panel).and_then(|action| self.keybinds.keys_for(action))
            {
                window::tooltip(&mut tooltip, &assets.chrome, font, &keys, offset(corner, [0.0, -20.0]), [255; 3]);
            }
        }
        // Party members dragged out of the list, over the other windows.
        let mut member_layer = Layer::of(Top::PartyHp(0));
        let mut member_tooltip = Layer::over();
        {
            let stem = |map: &str| self.map_names.get(map.trim_end_matches(".gat")).cloned().unwrap_or_else(|| map.trim_end_matches(".gat").to_owned());
            let our_hp = [net::STATUS_HP, net::STATUS_MAX_HP].map(|id| game.status.get(&id).copied().unwrap_or(0) as i32);
            let on_screen = |account: u32| game.units.contains_key(&account);
            game.member_windows.draw(
                &mut member_layer,
                &mut member_tooltip,
                &assets.chrome,
                &assets.party,
                icons,
                font,
                game.party.as_ref(),
                (game.account_id, our_hp, &on_screen, &stem),
                &party::Grid::new(screen()),
                pointer.0,
            );
        }
        layers.push(member_layer);
        layers.push(member_tooltip);
        // A dragged item's or skill's icon follows the pointer.
        let dragged_icon = match game.dragging {
            Some((
                Dragged::Item(index) | Dragged::Worn(index) | Dragged::LaphineRow(index) | Dragged::LaphineSlot(index) | Dragged::GradeItem(index),
                _,
                true,
            )) => game.inventory.get(index).and_then(|item| items.get(&item.id).map(|info| inventory::icon_path(info, item.identified))),
            Some((Dragged::Skill(id), _, true)) => skill_info.get(&id).map(skills::icon_path),
            Some((Dragged::Stored(index), _, true)) => {
                game.storage.get(index).and_then(|item| items.get(&item.id).map(|info| inventory::icon_path(info, item.identified)))
            }
            Some((Dragged::ShopOffer(row), _, true)) => game
                .shop
                .as_ref()
                .and_then(|shop| shop.offer_at(0, row))
                .and_then(|offer| items.get(&offer.item).map(|info| inventory::icon_path(info, offer.identified))),
            Some((Dragged::ShopDeal(row), _, true)) => game
                .shop
                .as_ref()
                .and_then(|shop| shop.offer_at(1, row))
                .and_then(|offer| items.get(&offer.item).map(|info| inventory::icon_path(info, offer.identified))),
            Some((Dragged::Carted(index) | Dragged::VendMirror(index), _, true)) => {
                game.cart.get(index).and_then(|item| items.get(&item.id).map(|info| inventory::icon_path(info, item.identified)))
            }
            Some((Dragged::VendGood(row), _, true)) => game
                .vend_setup
                .as_ref()
                .and_then(|setup| setup.goods.get(row))
                .and_then(|good| game.cart.get(good.index))
                .and_then(|item| items.get(&item.id).map(|info| inventory::icon_path(info, item.identified))),
            Some((Dragged::Hotkey(slot), _, true)) => match game.hotkeys.keys.get(slot).copied().flatten() {
                Some(net::Hotkey { skill: true, id, .. }) => u16::try_from(id).ok().and_then(|id| skill_info.get(&id)).map(skills::icon_path),
                Some(net::Hotkey { id, .. }) => items.get(&id).map(|info| inventory::icon_path(info, true)),
                None => None,
            },
            _ => None,
        };
        if let Some(Some(icon)) = dragged_icon.and_then(|path| icons.get(&path)) {
            let size = [icon.size[0] * DRAG_ICON_SCALE, icon.size[1] * DRAG_ICON_SCALE];
            tooltip.sprites.push((icon, [pointer.0[0] - size[0] / 2.0, pointer.0[1] - size[1] / 2.0], size));
        }

        // An aimed skill: its name in a balloon at the top, "select a target" in one at the bottom, centred. Taming has
        // no skill: the bottom one only.
        let mut aim_lines = Vec::new();
        if let Some((id, level)) = game.targeting {
            let mut name = skill_info.get(&id).map_or_else(|| id.to_string(), |info| info.name.clone());
            // A skill whose level can be picked (the wheel) shows the one it goes off at.
            let separate = skill_info.get(&id).is_some_and(|info| info.separate_level);
            if let Some(skill) = game.skills.iter().find(|skill| skill.id == id)
                && skills::level_pickable(skill.level, separate)
            {
                name = format!("{name} Lv {level}/{}", skill.level);
            }
            aim_lines.push((name, screen()[1] * 46.0 / 480.0));
        }
        if game.targeting.is_some() || game.capturing {
            aim_lines.push((message(TARGET_MESSAGE).to_owned(), screen()[1] * 400.0 / 480.0));
        }
        for (text, top) in aim_lines {
            let size = overhead::size(font.width(&text), 1);
            let corner = [((screen()[0] - size[0]) / 2.0).floor(), top.floor()];
            tooltip.sprites.push((&assets.speech_fill, corner, size));
            for (edge, piece) in overhead::border(size) {
                tooltip.sprites.push((&assets.speech_border, offset(corner, edge), piece));
            }
            let place = offset(corner, overhead::TEXT_AT);
            tooltip.texts.push((text.clone(), offset(place, [1.0, 1.0]), [0, 0, 0]));
            tooltip.texts.push((text, place, AIM_TEXT));
        }
        // The store search under the shops it opens from afar.
        let mut catalog_layer = Layer::of(Top::Esc(W::Catalog));
        if let Some(catalog) = &game.catalog {
            let names = (&messages[..], card_names, &game.char_names);
            catalog.draw(&mut catalog_layer, &mut tooltip, &assets.chrome, &assets.catalog, icons, items, font, names, (pointer.0, pointer.1, caret));
        }
        // A shop's windows over the others; its question in a message box.
        let mut shop_layer = Layer::over();
        // The row the pointer rests on in the tab settings window is its picked one.
        if game.top_at(pointer.0, assets.message.size) == Some(Top::ChatSettings)
            && let Some(settings) = &mut game.chat.settings
        {
            settings.rest(pointer.0);
        }
        if let Some(settings) = &game.chat.settings
            && let Some(tab) = game.chat.settings_tab()
        {
            settings.draw(shop_layer.window_of(Top::ChatSettings), &assets.chrome, &assets.chat, messages, tab, pointer.0);
        }
        // A skill's description, over the windows.
        if let Some(window) = &game.skill_description {
            window.draw(shop_layer.esc(W::SkillDescription), &assets.chrome, &assets.skill_descript, font, pointer.0, &cooling, skill_info);
        }
        if let Some((list, _)) = &game.pick {
            list.draw(
                shop_layer.esc(W::PickList),
                &assets.chrome,
                &assets.pick_list,
                &assets.npc_menu,
                icons,
                items,
                (card_names, &game.char_names),
                skill_info,
                messages,
                font,
                pointer,
            );
        }
        if let Some(merge) = &game.merge {
            let naming = (card_names, &game.char_names);
            merge.draw(shop_layer.window_of(Top::ItemMerge), &assets.chrome, &assets.vend, icons, items, naming, messages, font, pointer);
        }
        if let Some(forge) = &game.forge {
            forge.draw(shop_layer.window_of(Top::MakingMaterial), &assets.chrome, &assets.forge, icons, items, messages, font, pointer);
        }
        if let Some(shop) = &game.shop {
            shop.draw(shop_layer.esc(W::Shop), &assets.chrome, &assets.shop, icons, items, (card_names, &game.char_names), messages, font, pointer);
        }
        if let Some(confirm) = &game.deal_confirm {
            confirm.draw(shop_layer.window_of(Top::ConfirmDeal), &assets.chrome, &assets.shop, messages, pointer);
        }
        if game.deal_choice.is_some() {
            let dialog = game.deal_frame.position;
            shop_layer.esc(W::DealChoice).sprites.push((&assets.message, dialog, assets.message.size));
            for (images, place) in assets.shop_buttons().into_iter().zip(DEAL_BUTTONS) {
                shop_layer.sprites.push(button_sprite(pointer, offset(dialog, place), images));
            }
            shop_layer.texts.push((message(DEAL_MESSAGE).to_owned(), offset(dialog, MESSAGE_TEXT), TEXT_COLOR));
        }
        if let Some(room) = &game.room {
            room.draw(shop_layer.esc(W::ChatRoom), &assets.chrome, &assets.chatroom, &assets.vend.resize, font, messages, pointer.0, caret);
        }
        if let Some(setup) = &game.vend_setup {
            setup.draw(
                shop_layer.esc(W::VendSetup),
                &assets.chrome,
                &assets.vend,
                icons,
                items,
                (card_names, &game.char_names),
                &game.cart.items,
                font,
                messages,
                pointer,
                caret,
            );
        }
        if let Some(shop) = &game.my_shop {
            shop.draw(shop_layer.esc(W::MyShop), &assets.chrome, &assets.vend, icons, items, (card_names, &game.char_names), font, messages, pointer);
        }
        if let Some(history) = &game.sell_history {
            history.draw(shop_layer.esc(W::SellHistory), &assets.chrome, &assets.vend, icons, items, (card_names, &game.char_names), font, messages, pointer);
        }
        if let Some(setup) = &game.buying_setup {
            setup.draw(
                shop_layer.esc(W::BuyingStoreSetup),
                &assets.chrome,
                &assets.vend,
                icons,
                items,
                (card_names, &game.char_names),
                &game.inventory.items,
                font,
                messages,
                pointer,
                caret,
            );
        }
        if let Some(store) = &game.my_buying_store {
            store.draw(shop_layer.esc(W::MyBuyingStore), &assets.chrome, &assets.vend, icons, items, (card_names, &game.char_names), font, messages, pointer);
        }
        game.quest_window.draw(
            shop_layer.esc(W::Quests),
            &mut tooltip,
            &assets.chrome,
            &assets.quest,
            icons,
            items,
            font,
            messages,
            &game.quests,
            quest_texts,
            pointer,
        );
        game.achievement_window.draw(
            shop_layer.esc(W::Achievements),
            &assets.chrome,
            &assets.achievement,
            icons,
            font,
            messages,
            achievement_info,
            &game.achievements,
            &game.achievement_totals,
            title_names,
            items,
            pointer,
        );
        // ponytail: the roulette's icon stands left of the minimap; where the real client puts it isn't known.
        if game.cashshop_button().is_some() {
            cashshop::draw_button(shop_layer.window_of(Top::CashShopButton), &assets.cashshop);
        }
        roulette::draw_icon(shop_layer.window_of(Top::RouletteIcon), &mut tooltip, &assets.chrome, &assets.roulette, font, messages, pointer.0);
        if let Some(window) = &game.gold_pc {
            window.draw(shop_layer.window_of(Top::GoldPc), &mut tooltip, &assets.chrome, &assets.gold_pc, font, messages, pointer.0, control::now());
        }
        if let Some(window) = &game.monster_window {
            window.draw(shop_layer.esc(W::MonsterInfo), &assets.chrome, font, messages, pointer.0);
        }
        if let Some(window) = &game.roulette {
            window.draw(shop_layer.esc(W::Roulette), &mut tooltip, &assets.chrome, &assets.roulette, icons, items, font, messages, control::now(), pointer);
        }
        if let Some(list) = &game.emotion_list {
            list.draw(shop_layer.esc(W::EmotionList), &assets.chrome, &assets.emotion_list, messages, game.emotion_sprite.as_ref(), &emotion_icons, pointer.0);
        }
        if let Some(window) = &game.macro_window {
            // Each row's label is the key that sends its line, "Alt + 1" while none does.
            let labels =
                std::array::from_fn(|n| self.keybinds.keys_for(shortcuts::Action::Macro(n as u8)).unwrap_or_else(|| format!("Alt + {}", (n + 1) % 10)));
            window.draw(shop_layer.esc(W::Macros), &assets.chrome, &assets.emotion_list, font, messages, &labels, pointer.0, caret);
        }
        game.mail.draw(
            shop_layer.esc(W::Mailbox),
            &mut tooltip,
            &assets.chrome,
            &assets.mail,
            icons,
            items,
            (card_names, &game.char_names),
            font,
            messages,
            pc_job_names,
            pointer,
            caret,
        );
        if let Some(make) = &game.room_make {
            make.draw(shop_layer.esc(W::RoomMake), &assets.chrome, &assets.chatroom, messages, pointer, caret);
        }
        if let Some(password) = &game.room_password {
            password.draw(shop_layer.esc(W::RoomPassword), &assets.chrome, &assets.pickup, &assets.chatroom, messages, pointer, caret);
        }
        if let Some(bank) = &game.bank {
            let carried = game.status.get(&net::STATUS_ZENY).copied().unwrap_or(0).max(0) as u32;
            bank.draw(shop_layer.esc(W::Bank), &mut tooltip, &assets.chrome, &assets.bank, messages, font, pointer, caret, carried);
        }
        if let Some(shop) = &game.cashshop {
            shop.draw(shop_layer.esc(W::CashShop), &mut tooltip, &assets.chrome, &assets.cashshop, icons, items, messages, font, pointer, caret);
        }
        if let Some(viewed) = &game.viewing {
            let window = &viewed.window;
            window.draw(
                shop_layer.esc(W::OtherEquipment),
                &mut tooltip,
                &assets.chrome,
                &assets.equipment,
                icons,
                items,
                messages,
                font,
                pointer.0,
                &viewed.items,
                viewed_preview,
                (card_names, &game.char_names),
                None,
            );
        }
        if let Some(window) = &game.refine {
            let zeny = game.status.get(&net::STATUS_ZENY).copied().unwrap_or(0).max(0) as u32;
            let names = (card_names, &game.char_names);
            window.draw(
                shop_layer.window_of(Top::Refine),
                &mut tooltip,
                &assets.chrome,
                &assets.refine,
                icons,
                items,
                &game.inventory.items,
                messages,
                names,
                font,
                pointer,
                control::now(),
                zeny,
            );
        }
        if let Some(window) = &game.reform {
            window.draw(shop_layer.esc(W::ItemReform), &assets.chrome, &assets.reform, icons, items, &game.inventory.items, messages, font, pointer);
        }
        if let Some(window) = &game.grade {
            let status = |kind| game.status.get(&kind).copied().unwrap_or(0).max(0) as u32;
            let heavy = status(net::STATUS_WEIGHT) * 10 > status(net::STATUS_MAX_WEIGHT) * 7;
            let more = (status(net::STATUS_ZENY), heavy, control::now());
            window.draw(
                shop_layer.esc(W::GradeEnchant),
                &mut tooltip,
                &assets.chrome,
                &assets.grade,
                icons,
                items,
                &game.inventory.items,
                messages,
                font,
                pointer,
                more,
            );
        }
        if let Some(window) = &game.enchant {
            window.draw(
                shop_layer.esc(W::Enchant),
                &mut tooltip,
                (card_names, &game.char_names),
                &assets.chrome,
                &assets.enchant,
                icons,
                items,
                &game.inventory.items,
                messages,
                font,
                pointer,
            );
        }
        if let Some(window) = &game.stylist {
            window.draw(
                shop_layer.esc(W::Stylist),
                &assets.chrome,
                &assets.stylist,
                icons,
                items,
                &self.styling_shop,
                &style_rows,
                style_zeny,
                style_has,
                messages,
                font,
                pointer,
                &stylist_placements,
            );
        }
        if let Some(window) = &game.materials {
            window.draw(shop_layer.esc(W::Materials), &assets.chrome, &assets.pick_list, icons, items, &game.inventory.items, messages, font, pointer);
        }
        if let Some(window) = &game.synthesis {
            window.draw(shop_layer.esc(W::LaphineSynthesis), &assets.chrome, &assets.laphine, icons, items, &game.inventory.items, messages, font, pointer);
        }
        if let Some(window) = &game.upgrade {
            window.draw(shop_layer.esc(W::LaphineUpgrade), &assets.chrome, &assets.laphine, icons, items, &game.inventory.items, messages, font, pointer);
        }
        if let Some(trade) = &game.trade {
            trade.draw(
                shop_layer.esc(W::Trade),
                &mut tooltip,
                &assets.chrome,
                &assets.trade,
                icons,
                items,
                (card_names, &game.char_names),
                messages,
                font,
                pointer,
                caret,
            );
        }
        // Someone asks to join through our booking post: who, their level and job.
        // ponytail: the question's words are plain English; the client's own aren't identified.
        if let Some((_, _, name, level, job)) = &game.booking_asked {
            let dialog = dialog_position(&assets.message);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            let job_name = self.pc_job_names.get(job).cloned().unwrap_or_default();
            let lines = [format!("{name} asks to join your party."), format!("Lv.{level} {job_name}")];
            for (row, line) in lines.into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        // Someone asks for a deal: who, their C-Code and level, OK or cancel.
        if let Some((name, id, level)) = &game.trade_asked {
            let dialog = party::invitation_at(screen());
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            let lines = [format!("({name}){}", message(TRADE_ASKS)), format!("C-Code : {}     Lv.{level}", trade::c_code(*id))];
            for (row, line) in lines.into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if game.cashshop_buy_asked
            && let Some(shop) = &game.cashshop
        {
            let dialog = dialog_position(&assets.message);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            let cash = shop.cart_total().saturating_sub(shop.free_to_spend);
            let question = messages::fill(message(1312), &[&cash, &shop.free_to_spend]);
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        // A guild invites us, asks for an alliance, or the player is about to leave.
        let guild_question = match (&game.guild_invite, &game.guild_asked) {
            (Some((_, name)), _) => Some(format!("({name}){}", message(GUILD_INVITED))),
            (_, Some(GuildAsked::Ally { guild, .. })) => Some(format!("({guild}){}", message(ALLY_ASKS))),
            _ => None,
        };
        if let Some(question) = guild_question {
            // The invitation sits where the party's does.
            let dialog = if game.guild_invite.is_some() { party::invitation_at(screen()) } else { dialog_position(&assets.message) };
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        // Growing the inventory (which voucher, from how many slots to how many) or a pet question, in the message's
        // colors.
        let colored_question = match (game.expansion_asked, &game.pet_asked) {
            _ if game.dismiss_asked => Some(message(mercenary::DISMISS_QUESTION).to_owned()),
            _ if game.homunculus_asked.is_some() => Some(match game.homunculus_asked.as_ref().unwrap() {
                HomunculusAsked::Feed => message(homunculus::FEED_ASKS).to_owned(),
                HomunculusAsked::Delete => message(homunculus::DELETE_ASKS).to_owned(),
                HomunculusAsked::Rename(name) => messages::fill(message(homunculus::RENAME_ASKS), &[name]),
                HomunculusAsked::Refused(why) => message(*why).to_owned(),
            }),
            _ if game.leader_asked.is_some() => Some(message(LEADER_QUESTION).to_owned()),
            _ if game.bind_asked.is_some() => Some(message(BIND_ASKS).to_owned()),
            (Some(voucher), _) => {
                let now = inventory::BASE_SLOTS + usize::from(game.inventory.expansion);
                let name = inventory::item_name(items, voucher, true, 0);
                Some(messages::fill(message(EXPANSION_ASKS), &[&name, &now, &(now + VOUCHER_SLOTS)]))
            }
            (None, Some(PetAsked::Feed)) => Some(message(PET_FEED_ASKS).to_owned()),
            (None, Some(PetAsked::Rename(name))) => Some(messages::fill(message(PET_RENAME_ASKS), &[name])),
            (None, Some(PetAsked::Refused(why))) => Some(message(*why).to_owned()),
            (None, None) => None,
        };
        if let Some(question) = colored_question {
            let dialog = dialog_position(&assets.message);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, pieces) in wrap_colored(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                let mut x = dialog[0] + MESSAGE_TEXT[0];
                for (color, piece) in pieces {
                    let width = font.width(&piece);
                    // The message's black is the box's text color.
                    let color = if color == [0, 0, 0] { TEXT_COLOR } else { color };
                    shop_layer.texts.push((piece, [x, dialog[1] + MESSAGE_TEXT[1] + row as f32 * font.line_height()], color));
                    x += width;
                }
            }
        }
        // Someone asks to be friends.
        if let Some((_, _, name)) = &game.friend_asked {
            let dialog = friend_box_position(screen());
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            let question = messages::fill(message(FRIEND_ASKS), &[name]);
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if let (Some(window), Some(images)) = (&game.attendance, &assets.attendance) {
            let server = self.account.as_ref().and_then(|account| account.char_servers.get(self.char_server)).map_or("", |server| server.name.as_str());
            window.draw(shop_layer.esc(W::Attendance), images, icons, items, font, messages, &self.attendance, server, pointer, now);
            window.draw_taken(shop_layer.esc(W::Attendance), images, &self.attendance);
            // A slot's reward by name, over the pointer.
            if game.top_at(pointer.0, assets.message.size) == Some(Top::Esc(W::Attendance))
                && let Some(name) = window.reward_at(pointer.0, &self.attendance).and_then(|(item, _)| items.get(&item)).map(|info| info.name(true))
            {
                window::tooltip(&mut tooltip, &assets.chrome, font, name, offset(pointer.0, [0.0, -20.0]), [255; 3]);
            }
        }
        if let Some(pick) = &game.package_pick {
            pick.draw(shop_layer.esc(W::PackagePick), &assets.chrome, &assets.package, icons, items, messages, font, pointer.0);
        }
        if game.memorial.frame.open {
            game.memorial.draw(shop_layer.esc(W::Memorial), &assets.chrome, font, messages, pointer.0, memorial::unix_now());
        }
        if let Some(log) = &game.storage_log {
            let names = (&messages[..], card_names, &game.char_names);
            log.draw(shop_layer.window_of(Top::GuildStorageLog), &assets.chrome, &assets.storage_log, items, names, font, pointer);
        }
        if let Some(choice) = &game.cart_choice {
            let sprites = (&game.cart_sprites, &cart_frames);
            choice.draw(shop_layer.window_of(Top::CartChoice), &assets.chrome, &assets.cart_choice, sprites, messages, pointer.0);
        }
        // The battleground queue, and its question: applying, leaving, or entering with the time left.
        if game.queue_window.frame.open {
            game.queue_window.draw(
                shop_layer.esc(W::BattleQueue),
                &assets.chrome,
                &assets.battle_queue,
                font,
                messages,
                &self.battlegrounds,
                game.queued.as_ref(),
                pointer,
            );
        }
        let queue_question = match &game.queue_asked {
            Some(QueueAsked::Apply(kind, _)) => {
                let index = [net::QUEUE_ALONE, net::QUEUE_PARTY, net::QUEUE_GUILD].iter().position(|each| each == kind).unwrap_or(0);
                Some(message(battle_queue::APPLY_ASKS[index]).to_owned())
            }
            Some(QueueAsked::Cancel(_)) => Some(message(battle_queue::CANCEL_ASKS).to_owned()),
            Some(QueueAsked::Lobby(_, until)) => {
                let left = until.saturating_duration_since(Instant::now()).as_secs();
                let note = battle_queue::LOBBY_NOTE.iter().map(|&id| message(id)).collect::<Vec<_>>().join(" ");
                Some(format!("{} {note} {}", message(battle_queue::LOBBY_ASKS), messages::fill(message(battle_queue::LOBBY_TIME), &[&left])))
            }
            None => None,
        };
        if let Some(question) = queue_question {
            let dialog = dialog_position(&assets.message);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        // Asked to be adopted: who asks, then whether they're sure (what a baby class gives up is in the chat).
        // ponytail: the second question (888) is an estimate, and so is splitting it: the box holds three lines, so it
        // shows the last sentence.
        if let Some((_, _, name, again)) = &game.adopt_asked {
            let question = if *again { last_sentence(message(ADOPT_ASKS_AGAIN)).to_owned() } else { format!("({name}){}", message(ADOPT_ASKS)) };
            let dialog = dialog_position(&assets.message);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        // The Guild Companion and its windows.
        {
            let caret = (now.saturating_duration_since(game.entered).as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
            game.guild_companion.draw(shop_layer.esc(W::GuildCompanion), &assets.chrome, &assets.guild_companion, font, messages, caret, pointer);
        }
        // The guild's reason box.
        if let Some(reason) = &game.reason_box {
            let caret = (now.saturating_duration_since(game.entered).as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
            reason.draw(shop_layer.window(), &assets.chrome, &assets.guild, (&assets.ok, &assets.cancel), font, messages, screen(), pointer, caret);
        }
        // A party invites us: its name and the question, OK or cancel.
        if let Some((_, name)) = &game.party_invite {
            let dialog = party::invitation_at(screen());
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            let question = party::invitation_text(name, message(PARTY_INVITED));
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if let Some(amount) = &game.amount {
            amount.draw(shop_layer.window(), &assets.chrome, &assets.message, [&assets.ok, &assets.cancel], messages, pointer);
        }
        let mut item_links = Vec::new();
        // The description and the worn piece beside it, their option rows level.
        let unix_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs());
        let mut compared = compared.map(|mut window| {
            let (lines, options) = window.layout(items, messages, unix_now, option_texts);
            (window, lines, options)
        });
        if let Some(window) = &mut game.item_window {
            let (lines, options) = window.layout(items, messages, unix_now, option_texts);
            game.item_lines = lines.len();
            if let Some((beside, ..)) = &mut compared {
                iteminfo::pair(window, beside);
            }
            let names = (card_names, &messages[..], &game.char_names);
            item_links.extend(window.draw(
                shop_layer.esc(W::ItemInfo),
                &mut tooltip,
                &assets.chrome,
                &assets.item_window,
                icons,
                items,
                names,
                font,
                &lines,
                &options,
                pointer.0,
            ));
        }
        if let Some((window, lines, options)) = compared {
            let names = (card_names, &messages[..], &game.char_names);
            item_links.extend(window.draw(
                shop_layer.esc(W::ItemInfo),
                &mut tooltip,
                &assets.chrome,
                &assets.item_window,
                icons,
                items,
                names,
                font,
                &lines,
                &options,
                pointer.0,
            ));
        }
        if let Some(window) = &mut game.card_window {
            let lines = window.lines(items, messages, unix_now);
            window.fit(lines.len());
            game.card_lines = lines.len();
            let names = (card_names, &messages[..], &game.char_names);
            item_links.extend(window.draw(
                shop_layer.esc(W::CardInfo),
                &mut tooltip,
                &assets.chrome,
                &assets.item_window,
                icons,
                items,
                names,
                font,
                &lines,
                &[],
                pointer.0,
            ));
        }
        game.item_links = item_links;
        if let Some(view) = &game.card_view {
            view.draw(shop_layer.esc(W::CardPicture), &assets.chrome, &assets.item_window, icons, pointer.0);
        }
        if game.apply_asked {
            let dialog = dialog_position(&assets.message);
            let question = messages.get(skills::APPLY_QUESTION).map_or("", String::as_str);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if game.package_pick.as_ref().is_some_and(|pick| pick.asked) {
            let pick = game.package_pick.as_ref().unwrap();
            let dialog = dialog_position(&assets.message);
            let name = pick.picked_set().map_or("", |set| set.name.as_str());
            let question = messages.get(package::QUESTION).map_or(String::new(), |line| line.replacen("%s", name, 1));
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, &question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if game.memorial_asked {
            let dialog = dialog_position(&assets.message);
            // ponytail: no msgstringtable id was given for this question, so the Destroy button's label asks it.
            let question = messages.get(memorial::DESTROY_ASK).map_or("Destroy instance", String::as_str);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if game.save_asked {
            let dialog = dialog_position(&assets.message);
            let question = messages.get(escape::SAVE_QUESTION).map_or("Do you really want to go back to your savepoint?", String::as_str);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, LEFT_BUTTON), &assets.ok));
            shop_layer.sprites.push(button_sprite(pointer, offset(dialog, RIGHT_BUTTON), &assets.cancel));
            for (row, line) in message_lines(font, question, MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        if let Some(menu) = &game.escape {
            menu.draw(shop_layer.window_of(Top::GameMenu), &assets.chrome, &assets.escape, messages, game.me.id, pointer, game.can_resurrect());
        }
        // The party's docked window, half see-through while the party window is dragged.
        if let Some(dialog) = &game.party_dialog {
            let mut docked = Layer { faded: game.party_window.frame.faded(), ..Layer::of(Top::Esc(W::PartySetup)) };
            dialog.draw(&mut docked, &assets.chrome, &assets.party, (&assets.ok, &assets.cancel), font, messages, caret, pointer);
            layers.push(docked);
        }
        game.talks.draw(shop_layer.esc(W::Whisper), &assets.chrome, &assets.chat, font, pointer, caret, message(whisper::FRIEND_TAG));
        if let Some(setup) = &game.friend_setup {
            setup.draw(shop_layer.esc(W::FriendSetup), &assets.chrome, &assets.chat.all_box, messages, pointer.0);
        }
        if let Some(prompt) = &game.away_prompt {
            prompt.draw(shop_layer.esc(W::AwayMessage), &assets.chrome, messages, caret);
            shop_layer.sprites.push(button_sprite(pointer, whisper::AwayPrompt::ok_at(), &assets.ok));
        }
        if let Some(board) = &game.ranking {
            board.draw(shop_layer.esc(W::Ranking), &assets.chrome, font, messages, &game.char_names, pointer.0);
        }
        if let Some(window) = &game.booking {
            let caret = (game.entered.elapsed().as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
            window.draw(shop_layer.window_of(Top::PartyBooking), &assets.chrome, font, pointer.0, caret);
        }
        // The navigation window, in a layer of its own: its small form is see-through. It shows the route of the
        // navigation under way on the picture of the map the player is on.
        let navi_here = navigation::navi_map(&self.navi_tables, &game.map);
        if let Some(window) = &mut game.navi_window {
            window.follow(gpu, &self.grf, &navi_here, game.navigation.is_some(), game.navigation.as_ref().map_or(0, |active| active.steps.len()));
            let ms = control::now().saturating_duration_since(game.entered).as_secs_f32() * 1000.0;
            window.show_picked(gpu, &self.grf, &self.navi_tables, messages, &self.job_names, ms);
        }
        let mut navi_layer = Layer { faded: game.navi_window.as_ref().map_or(0.0, navi_window::Window::fade), ..Layer::of(Top::Esc(W::Navigation)) };
        if let Some(window) = &game.navi_window {
            let caret = (game.entered.elapsed().as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
            let guide = game.navigation.as_ref().map(|active| navi_window::Guide {
                map: &navi_here,
                size: [game.world.gat.width, game.world.gat.height],
                player: game.player.cell,
                trail: &active.trail,
                next: active.next_cell(&game.map),
                target: &active.target,
                steps: &active.steps,
            });
            window.draw(
                &mut navi_layer,
                &assets.chrome,
                &assets.navi_window,
                font,
                &self.navi_tables,
                messages,
                pointer.0,
                caret,
                guide.as_ref(),
                self.graphics.navi_icons,
            );
        }
        if let Some(window) = &game.reputation_window {
            window.draw(
                shop_layer.esc(W::Reputation),
                &assets.chrome,
                &assets.reputation,
                font,
                messages,
                &self.reputation_tables,
                &game.reputation,
                pointer.0,
            );
        }
        if let Some(room) = &game.dressroom {
            let feet = room.feet();
            let figure = match &game.dress_figure {
                Some(sprites) => dress_placements.iter().map(|(key, position, size, _)| (sprites.texture(*key), offset(feet, *position), *size)).collect(),
                None => Vec::new(),
            };
            room.draw(shop_layer.esc(W::DressRoom), &mut tooltip, &assets.chrome, &assets.dressroom, font, messages, &game.dress_lists, figure, pointer);
        }
        if let Some(window) = &game.settings_window {
            window.draw(
                shop_layer.esc(W::GameSettings),
                &assets.chrome,
                &assets.game_settings,
                &assets.options,
                font,
                messages,
                (sound, &self.graphics),
                pointer,
            );
        }
        if let Some(window) = &game.shortcuts_window {
            window.draw(
                shop_layer.esc(W::ShortcutSettings),
                &assets.chrome,
                &assets.shortcut_window,
                &assets.options.check,
                font,
                messages,
                game.chat_mode.enabled(),
                pointer,
            );
        }
        // The message box over every window: its words, OK and Cancel (OK alone when it only tells).
        if let Some(asked) = &game.question_box {
            let dialog = dialog_position(&assets.message);
            shop_layer.window().sprites.push((&assets.message, dialog, assets.message.size));
            for (place, yes) in box_buttons(asked.asks()) {
                shop_layer.sprites.push(button_sprite(pointer, offset(dialog, place), if yes { &assets.ok } else { &assets.cancel }));
            }
            for (row, line) in message_lines(font, &asked.text(messages), MESSAGE_WIDTH).into_iter().enumerate() {
                shop_layer.texts.push((line, offset(dialog, [MESSAGE_TEXT[0], MESSAGE_TEXT[1] + row as f32 * font.line_height()]), TEXT_COLOR));
            }
        }
        let mut menu_layer = Layer::over();
        if let Some(menu) = &game.menu {
            menu.draw(&mut menu_layer, &assets.context_menu, font, pointer.0);
        }
        let mut world_layer = Layer::over();
        // The world map shows the route of the navigation under way, and the place picked for one.
        if let Some(world_map) = &mut game.world_map {
            world_map.set_route(gpu, &worlds.0, &game.navigation.as_ref().map(navigation::Active::route_maps).unwrap_or_default());
        }
        if let Some(world_map) = &game.world_map {
            let target = game.navigation.as_ref().map(|active| active.target.map.as_str());
            let picked = game.navi_window.as_ref().and_then(navi_window::Window::picked).map(|place| place.map.as_str()).or(target);
            world_map.draw(&mut world_layer, &assets.chrome, font, &worlds.0, map_names, &map_key(&game.map), pointer.0, target, picked);
        }
        game.dialog_links = dialog_links;
        let mut minimap_layer = Layer::of(Top::Esc(W::Minimap));
        let mut minimap_tooltip = Layer::over();
        {
            minimap_layer.faded = game.minimap_window.frame.faded();
            let map = map_key(&game.map);
            let title = minimap_window::title(map_names.get(&map).map_or(map.as_str(), String::as_str), &map, game.player.cell);
            let naming_caret = (now.saturating_duration_since(game.entered).as_millis() / CARET_BLINK.as_millis()).is_multiple_of(2);
            let party_cells: Vec<[i32; 2]> = dots.iter().map(|(cell, _)| *cell).collect();
            let quests = game.big_minimap_quests();
            let pins = minimap_window::Pins { player: game.player.cell, party: &party_cells, guild: &guild, boss, quests: &quests };
            game.minimap_window.draw(&mut minimap_layer, &mut minimap_tooltip, &assets.chrome, font, messages, &title, size, &pins, pointer, naming_caret);
        }
        let mut popup_layer = Layer::over();
        if let Some(id) = game.special_popup {
            special_popup::draw(&mut popup_layer, &assets.chrome, &assets.pickup, id);
        }
        // Bottom to top. `Game::top_at` lists the windows in this order, top first: presses and clicks go by it.
        layers.extend([catalog_layer, shop_layer, navi_layer, popup_layer, minimap_layer, overlay, menu_layer, tooltip, minimap_tooltip, world_layer]);
        let mut composed = compose(gpu, font, layers);
        order_windows(&mut composed, &mut game.front);
        // What F11 hid isn't drawn; one that closed since is forgotten, to show when it opens again.
        game.close_tabs.drawn(game.front.windows());
        composed.retain(|piece| !matches!(piece.3, front::Place::Window(key) if game.close_tabs.hidden.contains(&key)));
        let (mut sprites, alphas) = flatten(&composed);

        // The cursor shows what a click would do.
        let on_window = game.on_ui(pointer.0, assets.message.size);
        let ground = view.pick_ground([pointer.0[0].floor() / screen()[0], pointer.0[1].floor() / screen()[1]], &game.world.gat);
        let (shift, alt) = (self.modifiers.shift_key(), self.modifiers.alt_key());
        let look = if turning_cursor(game.camera_goal.dragging.is_some(), shift, alt) {
            cursor::Kind::Rotate
        } else if pointer.1 && game.attack.is_some_and(|attack| attack.held) {
            cursor::Kind::Attack
        } else if (game.targeting.is_some() || game.capturing) && !on_window {
            if game.aim_valid(pointer.0, self.modifiers.shift_key()) { cursor::Kind::TargetValid } else { cursor::Kind::Target }
        // A link's hand; an item's picture keeps the arrow.
        } else if game.link_at(pointer.0).is_some_and(|target| !matches!(target, links::Target::Picture(_))) {
            cursor::Kind::Clickable
        } else if on_window {
            if game.on_control(pointer.0) { cursor::Kind::Clickable } else { cursor::Kind::Default }
        } else if game.companion_mark.is_some_and(|(_, target)| hovered(&game.hit_boxes, pointer.0, false) == Some(Owner::Unit(target))) {
            cursor::Kind::TargetValid
        } else {
            match hovered(&game.hit_boxes, pointer.0, players_first) {
                Some(Owner::Unit(id)) => match game.units.get(&id).map(|actor| actor.kind) {
                    Some(MONSTER) => monster_cursor(shift, game.no_shift),
                    Some(NPC) => npc_cursor(game.units[&id].job),
                    Some(PLAYER) if game.opponent(id).is_some_and(|other| game.side().attack_cursor(&other, players_first, false)) => cursor::Kind::Attack,
                    Some(HOMUNCULUS | MERCENARY | ELEMENTAL) if versus::companion_cursor(game.side().flags) => cursor::Kind::Attack,
                    _ => cursor::Kind::Default,
                },
                Some(Owner::Item(_)) => cursor::Kind::Pick,
                Some(Owner::SkillUnit(_)) => cursor::Kind::Attack,
                // Past the map's edge counts as somewhere that can't be walked.
                _ => match ground {
                    Some(cell) if game.world.gat.walkable(cell) => cursor::Kind::Default,
                    _ => cursor::Kind::NoWalk,
                },
            }
        };
        cursor_look.set(look);
        // The ground cursor follows the pointer while a click would walk there: the walkable cell under it, nothing
        // over one that can't be walked. Over a window or a unit, or with Ctrl held, it stays where it was.
        if game.ground_cursor
            && !on_window
            && !self.modifiers.control_key()
            && matches!(look, cursor::Kind::Default | cursor::Kind::NoWalk | cursor::Kind::Warp)
        {
            game.ground_mark = ground.filter(|&cell| game.world.gat.walkable(cell));
        }
        for (font, frames) in [(&game.rank_font, &counter), (&game.time_font, &clock), (&game.time_attack, &banner)] {
            if let Some(Some(font)) = font {
                for (placed, anchor) in frames {
                    sprites.extend(placed.iter().map(|(key, at, size, _)| (font.texture(*key), [anchor[0] + at[0], anchor[1] + at[1]], *size)));
                }
            }
        }
        // ponytail: over everything, as the slot machine.
        if let Some((_, Some(sprite))) = &game.quest_npc {
            sprites.extend(quest_npc_frame.into_iter().map(|((key, at, size, _), feet)| (sprite.texture(key), [feet[0] + at[0], feet[1] + at[1]], size)));
        }
        if let Some(sprite) = &game.slot_sprite {
            let middle = [screen()[0] / 2.0, screen()[1] / 2.0];
            sprites.extend(slot_frame.into_iter().map(|(key, offset, size, _)| (sprite.texture(key), [middle[0] + offset[0], middle[1] + offset[1]], size)));
        }
        // The cursor drawn at the middle of what it snaps to (clicks still go by the pointer).
        let aiming_unit = game.targeting.is_some_and(|(id, _)| {
            game.skills.iter().chain(&game.item_skill).find(|skill| skill.id == id).is_none_or(|skill| skill.kind & net::Skill::GROUND == 0)
        });
        let picked =
            if game.targeting.is_some() { hovered_unit(&game.hit_boxes, pointer.0, players_first) } else { hovered(&game.hit_boxes, pointer.0, players_first) };
        let under = picked.filter(|_| !on_window).and_then(|owner| {
            let area = game.hit_boxes.iter().find(|target| target.owner == owner)?.area;
            let kind = match owner {
                Owner::Item(_) => SnapTo::Item,
                Owner::Unit(id) => match game.units.get(&id).map(|actor| actor.kind) {
                    Some(MONSTER) => SnapTo::Monster,
                    Some(HOMUNCULUS) if game.homunculus_id == Some(id) => SnapTo::OurHomunculus,
                    _ => SnapTo::Other,
                },
                // Ice Wall and traps are attacked like monsters.
                Owner::SkillUnit(_) => SnapTo::Monster,
                Owner::Player => SnapTo::Other,
            };
            Some((kind, area))
        });
        let pitcher = game.targeting.is_some_and(|(id, _)| id == POTION_PITCHER);
        game.cursor_at = snap_point(under, aiming_unit, pitcher, game.snaps).unwrap_or(pointer.0);
        cursor_look.press(pointer.1);
        sprites.extend(cursor_look.draw(gpu, font, game.cursor_at, game.targeting.map(|(_, level)| level)));

        // With /effect off, effects still play on, unseen but for the force-drawn ones, and their sounds are still heard.
        let effects_on = self.graphics.effects_on;
        game.effects.only_forced = !effects_on;
        game.effects.min = effects::min_effect(self.graphics.min_effect, game.map_property.map(|(_, flags)| flags));
        game.effects.advance(gpu, now, yaw);
        if let Some(audio) = audio {
            for (file, at) in game.effects.due_sounds(now) {
                // A sound made at the listener (NaN) is heard at full volume.
                let distance = if at[0].is_nan() { 0.0 } else { f32::hypot(at[0] - player_feet[0], at[2] - player_feet[2]) / world::CELL };
                audio.play(grf, &file, heard(distance));
            }
            for _ in 0..bangs {
                audio.play(grf, weather::BANG_SOUND, 1.0);
            }
        }
        let feet_of_unit = |unit: Option<u32>| match unit {
            None => Some(player_feet),
            Some(id) => feet_of.get(&id).copied(),
        };
        // The STR world effects tick before the units; a skill unit's body for the head rule is a fixed one.
        let body_of = |owner: Option<u32>| {
            bodies
                .get(&owner)
                .copied()
                .or_else(|| owner.filter(|id| feet_of.contains_key(id) && !game.units.contains_key(id)).map(|_| world_str::Body::skill_unit()))
        };
        let ground_at = |x: f32, z: f32| -game.world.gat.height_at([x / world::CELL, z / world::CELL]);
        let feet_of_object = |owner: Option<u32>| feet_of_unit(owner).or_else(|| owner.and_then(|id| item_feet.get(&id).copied()));
        let scene = world_str::Scene {
            player: player_feet,
            feet: &feet_of_object,
            body: &body_of,
            longitude: yaw.to_degrees(),
            right: view.right,
            up: view.up,
            ground: &ground_at,
        };
        // The world objects draw unless far, /effect (or /mable, Spirit Marble's) hides them, or their owner's body is hidden.
        let mable = self.graphics.mable;
        let effects_shown = |id: u32| (effects_on || effects::force_drawn(id)) && (mable || id != world_fx::summoner::MABLE);
        let hidden = |unit: Option<u32>| {
            let seen = match unit {
                None => Some(actor::seen(game.player.hide_option, true, clairvoyance)),
                Some(id) => game.units.get(&id).map(|actor| actor::seen(actor.hide_option, false, clairvoyance)),
            };
            matches!(seen, Some(actor::Seen::Nothing | actor::Seen::Shadow))
        };
        let fx_seen = world_fx::Seen {
            eye: world_fx::Eye { right: view.right, up: view.up, forward: view.forward },
            shows: &effects_shown,
            hidden: &hidden,
            ground: &ground_at,
            dim: game.map.trim_end_matches(".gat") == "ecl_fild01",
        };
        game.effects.advance_world(gpu, grf, &self.effect_table, now, &scene, &fx_seen);
        // The Sight option (bit 0x1) keeps a flame circling its unit.
        let sights: Vec<_> = std::iter::once((None, game.player.hide_option & 1 != 0))
            .chain(game.units.iter().map(|(&id, actor)| (Some(id), actor.hide_option & 1 != 0)))
            .collect();
        game.effects.watch_sight(grf, sights, now);
        game.effects.rises = rises;
        game.effects.facings = facings;
        game.effects.aim_arrows(now, feet_of_unit);
        game.effects.dim = game.map.trim_end_matches(".gat") == "ecl_fild01";
        game.effects.pitch = game.camera.pitch.to_degrees();
        game.effects.follow_boomerangs(now, feet_of_unit);

        let ground = &game.world.gat;
        game.effects.settle_hits(now, feet_of_unit, |x, z| -ground.height_at([x / world::CELL, z / world::CELL]));
        let (mut effect_quads, mut effect_meshes) = (game.effects.quads(now, feet_of_unit), game.effects.meshes(now, feet_of_unit));
        if effects_on {
            effect_quads.extend(game.weather.spark_quads(&assets.weather, now));
        }
        let mut screen_shapes = game.effects.screen_shapes(now, feet_of_unit);
        // The frostbite frame lies over the whole screen, centred on the point the camera looks at.
        if let Some(texture) = game.effects.frost_frame() {
            let size = [world::SCREEN_HEIGHT * view.aspect, world::SCREEN_HEIGHT];
            let centre = std::array::from_fn(|axis| view.eye[axis] + view.forward[axis] * view.distance);
            for (corners, uv) in world_fx::status4::frost_quads(size[0], size[1]) {
                let corner = |index: usize| ([corners[index][0] - size[0] / 2.0, corners[index][1] - size[1] / 2.0], uv[index], [1.0; 4]);
                screen_shapes.push((texture, centre, [0, 1, 2, 2, 1, 3].into_iter().map(corner).collect()));
            }
        }
        // The sky's puffs and cloud fields run on; with /effect on they draw as meshes, one per picture and blending.
        // ponytail: alpha-blended puffs go through the mesh pass, which fogs them; the game doesn't fog them.
        let player_at = game.world.cell_position(game.player.position(now));
        game.sky.advance(crate::whole_ms(now), player_at, &sky::ground_of(&game.world.gat));
        if effects_on {
            let mut sky_meshes: Vec<(sky::Look, usize, bool, Vec<world::MeshVertex>)> = Vec::new();
            for (look, picture, vertices, additive) in game.sky.quads(view.right, view.up, player_at) {
                match sky_meshes.iter_mut().find(|(l, p, a, _)| *l == look && *p == picture && *a == additive) {
                    Some((.., group)) => group.extend(vertices),
                    None => sky_meshes.push((look, picture, additive, vertices.to_vec())),
                }
            }
            for (look, picture, additive, vertices) in sky_meshes {
                if let Some(texture) = assets.sky.picture(look, picture) {
                    effect_meshes.push((texture, vertices, additive));
                }
            }
        }
        let mut top_meshes = game.effects.top_meshes(now, feet_of_unit);
        // The map emitters' particles (hidden by /effect), each shape with its picture and its look.
        let emitter_shapes = if effects_on { game.world.emitters.shapes(&fx_seen.eye) } else { Vec::new() };
        let (emitter_meshes, emitter_looks): (Vec<world::EffectMesh>, Vec<usize>) =
            emitter_shapes.into_iter().filter_map(|shape| Some(((game.world.emitter_texture(shape.picture)?, shape.vertices, false), shape.look))).unzip();
        // The world objects' faces: the effect list joins the meshes, the lists over everything the top meshes.
        let mut fx_lists = game.effects.fx_lists(&fx_seen, |point| view.depth_of(point));
        let light = game.world.light();
        for &(_, job, feet, rot) in &prop_units {
            if let Some(Some(prop)) = game.props.get(&job) {
                fx_lists.opaque.extend(prop.meshes(feet, rot, light));
            }
        }
        effect_meshes.append(&mut fx_lists.effect);
        top_meshes.append(&mut fx_lists.top_add);
        top_meshes.append(&mut fx_lists.top);
        // Max-level auras under the feet of those in sight, with the effects (unless /aura2 has them off).
        if effects_on && !self.graphics.aura_off {
            let seconds = now.duration_since(game.entered).as_secs_f32();
            let own_level = game.status.get(&net::STATUS_BASE_LEVEL).copied().unwrap_or(0).clamp(0, i64::from(u16::MAX)) as u16;
            let own_job = game.player.look.as_ref().map_or(game.me.job, |look| look.job);
            let player = (!game.player.cloaked).then_some((game.account_id, own_job, own_level, player_feet));
            let others = game.units.iter().filter(|(_, actor)| !actor.cloaked && actor.remove_at.is_none()).filter_map(|(&id, actor)| {
                let feet = *feet_of.get(&id)?;
                let near = f32::hypot(feet[0] - player_feet[0], feet[2] - player_feet[2]) <= aura::SEEN_CELLS * world::CELL;
                near.then_some((id, actor.job, actor.level, feet))
            });
            for (id, job, level, feet) in player.into_iter().chain(others) {
                if let Some(kind) = aura::kind(job, level) {
                    aura::draw(&assets.aura, kind, feet, seconds, id, self.graphics.aura, &mut effect_meshes, &mut effect_quads);
                }
            }
        }
        // Magic squares under ground casts, for as long as their casts last; flat on the ground, a little over it.
        game.cast_squares.retain(|caster, square| square.alive(now) && game.casts.contains_key(caster));
        if let Some(texture) = &assets.magic_target {
            for square in game.cast_squares.values() {
                let steps = square.width.ceil() as usize;
                let alpha = square.pose(now).1;
                let vertices = square
                    .triangles(now, steps)
                    .into_iter()
                    .map(|(cell, uv)| {
                        let ground = game.world.cell_position(cell);
                        world::MeshVertex {
                            position: [cell[0] * world::CELL + world::CELL / 2.0, ground[1] + CAST_SQUARE_LIFT, cell[1] * world::CELL + world::CELL / 2.0],
                            uv,
                            tint: [1.0, 1.0, 1.0, alpha],
                        }
                    })
                    .collect();
                effect_meshes.push((texture, vertices, true));
            }
        }
        // The red cells casts will hit: a tile on each cell at the ground's corner heights, added on, pulsing.
        game.skill_areas.retain(|area| area.alive(now));
        if let Some(texture) = &assets.warning_plane {
            for area in &game.skill_areas {
                let tint = [1.0, 0.0, 0.0, area.alpha(now)];
                let vertices = area
                    .cells()
                    .filter_map(|cell| game.world.cell_quad(cell))
                    .flat_map(|corners| {
                        let vertex = |corner: usize, uv| {
                            let [x, y, z] = corners[corner];
                            world::MeshVertex { position: [x, y + CAST_SQUARE_LIFT, z], uv, tint }
                        };
                        let [a, b, c, d] = [vertex(0, [0.0, 1.0]), vertex(1, [1.0, 1.0]), vertex(2, [0.0, 0.0]), vertex(3, [1.0, 0.0])];
                        [a, b, d, a, d, c]
                    })
                    .collect();
                effect_meshes.push((texture, vertices, true));
            }
        }
        // A navigation's arrows, flat on the cells of its trail, and the marker turning on the cell it heads for (two
        // cells wide; tinted on the way to a warp).
        if let Some(active) = &game.navigation {
            let ms = now.duration_since(game.entered).as_millis();
            let mut tile = |texture, cell: [i32; 2], grow: f32, tint: [f32; 4]| {
                let Some(corners) = game.world.cell_quad(cell) else { return };
                let vertex = |corner: usize, uv: [f32; 2]| {
                    let [x, y, z] = corners[corner];
                    world::MeshVertex { position: [x + (uv[0] * 2.0 - 1.0) * grow, y + CAST_SQUARE_LIFT, z + (uv[1] * 2.0 - 1.0) * grow], uv, tint }
                };
                let [a, b, c, d] = [vertex(0, [0.0, 0.0]), vertex(1, [1.0, 0.0]), vertex(2, [0.0, 1.0]), vertex(3, [1.0, 1.0])];
                effect_meshes.push((texture, vec![a, b, d, a, d, c], false));
            };
            for (cell, turn, bright) in navigation::arrows(&active.trail, game.player.cell, ms) {
                tile(
                    &assets.navi_arrows[usize::from(self.graphics.navi_icons.clamp(1, 8)) - 1][turn],
                    cell,
                    0.0,
                    [1.0, 1.0, 1.0, navigation::ARROW_ALPHA[usize::from(bright)]],
                );
            }
            if let Some(cell) = navigation::marker(&active.trail, game.player.cell) {
                let at_goal = navigation::on_target_map(&self.navi_tables, &game.map, &active.target);
                let tint = if at_goal { navigation::MARKER_TINT } else { navigation::STEP_MARKER_TINT };
                tile(&assets.navi_marker[navigation::marker_frame(ms)], cell, world::CELL / 2.0, tint);
            }
        }
        // Extras' target ring: the navigation's turning marker, tinted blue, under the monster being attacked.
        if let Some(unit) = game
            .attack
            .as_ref()
            .filter(|_| self.graphics.target_ring)
            .and_then(|attack| game.units.get(&attack.target))
            .filter(|unit| unit.vanish.is_none() && !unit.dead)
        {
            let cell = actor::drawn_cell(unit.position(now));
            if let Some(corners) = game.world.cell_quad(cell) {
                let grow = world::CELL * 0.75;
                let tint = [0.25, 0.6, 1.0, 1.0];
                let vertex = |corner: usize, uv: [f32; 2]| {
                    let [x, y, z] = corners[corner];
                    world::MeshVertex { position: [x + (uv[0] * 2.0 - 1.0) * grow, y + CAST_SQUARE_LIFT, z + (uv[1] * 2.0 - 1.0) * grow], uv, tint }
                };
                let [a, b, c, e] = [vertex(0, [0.0, 0.0]), vertex(1, [1.0, 0.0]), vertex(2, [0.0, 1.0]), vertex(3, [1.0, 1.0])];
                // The marker's last frame, held: the full ring (the navigation plays the four, growing from a dot that
                // the monster would hide). Drawn twice so it reads solid over bright ground, not see-through.
                for _ in 0..2 {
                    effect_meshes.push((&assets.navi_marker[3], vec![a, b, e, a, e, c], false));
                }
            }
        }
        // The ground cursor: its square over the cell, at the corner heights of the ground tile it's part of.
        if let (Some(texture), Some(corners)) = (&assets.ground_grid, game.ground_mark.and_then(|cell| game.world.cell_quad(cell))) {
            let vertex = |corner: usize, uv| {
                let [x, y, z] = corners[corner];
                world::MeshVertex { position: [x, y + CAST_SQUARE_LIFT, z], uv, tint: GROUND_CURSOR_TINT }
            };
            let [a, b, c, d] = [vertex(0, [0.0, 1.0]), vertex(1, [1.0, 1.0]), vertex(2, [0.0, 0.0]), vertex(3, [1.0, 0.0])];
            effect_meshes.push((texture, vec![a, b, d, a, d, c], false));
        }
        // Snow, sakura and leaves sort and fog with the other sprites. /effect off leaves them running, undrawn.
        if effects_on {
            billboards.extend(game.weather.world_sprites(&assets.weather));
        }
        // The overlay follows the player and stays up with /effect off. 334 is not an effect that switch hides.
        let mut cover = blind_cover(&assets.blind_textures, player_feet, game.blind.alpha(now), game.blind.showing());
        cover.extend(game.effects.cover_quads(now, view.forward, feet_of_unit));
        let frame = WorldFrame {
            world: &game.world,
            view: &view,
            billboards: &billboards,
            shadows,
            numbers: &over_numbers,
            effects: &effect_quads,
            glows: &glows,
            meshes: &effect_meshes,
            emitters: &emitter_meshes,
            emitter_looks: &emitter_looks,
            screen: &screen_shapes,
            cover: &cover,
            top_meshes: &top_meshes,
            fx: &fx_lists,
            time: now.duration_since(game.entered).as_secs_f32(),
            blind: game.blind.showing(),
            tint: game.scene.tint(),
            fog: self.graphics.fog,
            fog_push: if self.graphics.far_zoom { (game.camera.distance - DISTANCE_RANGE[1]).max(0.0) } else { 0.0 },
        };
        if let Some(path) = self.print_screen.take() {
            let _ = path.parent().map(std::fs::create_dir_all);
            let mut shot = gpu.snapshot(Some(&frame), &sprites, &alphas);
            let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
            let stamp = screenshot::stamp(unix, char_select::local_offset(), net::langtype(), game.me.id);
            if !stamp.is_empty() {
                screenshot::stamp_onto(&mut shot, &font.render(&stamp, [0; 3]), &font.render(&stamp, [255; 3]));
            }
            let shot = image::DynamicImage::ImageRgba8(shot).to_rgb8();
            if shot.save(&path).is_ok() {
                self.shot_saved = Some(path.display().to_string());
            }
            // A deal's Trade waited for its screenshot.
            if let Some(trade) = game.trade.as_mut().filter(|trade| trade.shot_wait) {
                trade.shot_wait = false;
                let _ = game.session.finish_trade();
            }
        }
        let shot_delay = std::env::var("RUSTNAROK_CLIENT_SHOT_DELAY").ok().and_then(|seconds| seconds.parse().ok()).unwrap_or(2.0);
        match &self.screenshot {
            Some(path) if game.entered.elapsed().as_secs_f32() > shot_delay => {
                gpu.capture(Some(&frame), &sprites, &alphas, path);
                event_loop.exit();
            }
            _ => gpu.draw(Some(&frame), &sprites, &alphas),
        }
    }
}

/// The shortcut that opens and closes a window, which its close button names.
fn panel_action(panel: Panel) -> Option<shortcuts::Action> {
    use shortcuts::Action;
    Some(match panel {
        Panel::BasicInfo => Action::BasicInfo,
        Panel::Inventory => Action::Inventory,
        Panel::Equipment => Action::Equipment,
        Panel::Skills => Action::Skills,
        Panel::Party => Action::Party,
        Panel::Status => Action::Status,
        Panel::Guild => Action::Guild,
        Panel::Clan => Action::Clan,
        Panel::Cart => Action::Cart,
        Panel::Pet => Action::Pet,
        Panel::Mercenary => Action::Mercenary,
        Panel::Homunculus => Action::Homunculus,
        _ => return None,
    })
}
