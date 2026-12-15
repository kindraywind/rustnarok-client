#!/usr/bin/env python3
"""Visual verification for rustnarok-client: scripted scenarios, screenshots, and before/after diffs.

  visual.py run <scenario.json>... [--bin <client>] [--out <dir>]   play scenarios, save each shot (+ its state)
  visual.py baseline <scenario.json>...                             the same, on origin/main (built in a worktree)
  visual.py diff <before dir> <after dir> [--out <dir>]             per-shot change and before|after|diff sheets
  visual.py check <scenario.json>...                                baseline, this tree, then diff: the PR's pictures
  visual.py suite                                                   check every scenario in scenarios/, one report

A scenario is JSON: {"account": "", "slot": "0", "start": "char_select"|"server_select", "env": {...}, "steps": [...]} with steps such as
  {"say": "@warp prontera 156 180"}  {"settle": 1500}  {"wait": 1500}  {"key": "Alt+E"}  {"type": "hello"}
  {"click": [x, y], "button": "right", "count": 2}  {"drag": [[x, y], [x2, y2]], "button": "right", "mods": "Ctrl"}  {"move": [x, y]} (or a target)
  "hit": "Minimap" on a click or click_on: the window the control socket says the click reached (null: none)
  {"drag": [[x, y], [x2, y2]], "held": true} ... {"cmd": {"cmd": "release"}}  (the button stays down: look mid-drag)
  {"click_on": {"inventory_item": 501}, "count": 2}  {"drag_on": [{"skill": 28}, {"hotkey": 3}]}
    (targets by name from the control socket's `targets`: inventory_item (item id), pick_item (a pick list's row, item
    id), menu_item (part of a right-click menu choice's label, in any letter case: the words are the data's), button (a window button's name, e.g. "feed"),
    hotkey (slot), skill (id), char_slot (a card at character select, by slot), unit (name, from `units`),
    ground_item (item id, from `ground_items`), item_link (an item link in the chat log or NPC window, item id), item_picture (an item's picture in NPC text, item id),
    navi_link (a navigation link there, by its map), place_link (a shared place there, by its map), url_link (a web link there, by its address), quest_link (a
    quest link there, by quest id),
    cell (a map cell [x, y]: its middle on screen; "offset" too, e.g. a pixel off the middle column), or
    {"point": [x, y]}; "offset": [dx, dy] shifts from the centre; a target not on screen fails the step)
  {"wheel": [x, y, rows]}  (the mouse wheel over a point: rows > 0 scrolls down)
  {"mouse_down": <target>} ... {"mouse_up": <target>}  (a button held down between steps; "button": "right")
  {"click_unit": {"kind": "pet", "name": "Poring"}, "button": "right", "mods": "shift"}  (the middle of the nearest
    unit of that kind, and name if given, on screen)
  {"click_unit_id": {"kind": "monster", "name": "Chonchon", "walking": true}, "attack": true}  (the client's own
    click_unit by the id of the nearest such unit, which clicks it where it's drawn then; "walking": first wait up to 5 s
    for one that's moving; "attack": then the player's attack target must be it within 3 s; also button/mods/count)
  {"click_item_id": 909}  (the client's own click_item on the nearest ground item of that item id, where a click picks
    it, not a monster over it; also button/mods/count)
  {"shot": "name", "crop": [x, y, w, h], "mask": [[x, y, w, h], ...], "threshold": 1.0}  {"cmd": {...}}
  {"wait_for": {"event": "ItemUsed", "ms": 5000}}  (or "packet": "0x01c8": seen since the previous command; or "sent":
    "0x0447": a packet the client sent the map server; {"wait_for": {...}, "none": true} passes only if nothing came)
  {"expect": {"chat": "Item created.", "inventory_items": 5, "hp_at_least": 40, "map": "iz_int01.gat",
              "windows_open": ["Inventory"], "windows_closed": ["Skills"], "units_at_least": {"monster": 10},
              "ground_items_at_least": 1, "hotkeys": {"0": 501, "3": null},
              "identified": [1201], "unidentified": [1202], "inventory_has": [{"id": 1201, "cards": [4035, 0, 0, 0]}],
              "characters": {"1": "Name"} (at character select), "weather": [162, 162] (one id per copy; [] for none),
              "state": {"pet.intimacy": 950, "pet": null, "scene": "char_select", "pin": "ask"},
              "achievements": {"200005": "completed"}, "title": 1000, "state_at_least": {"cooldowns.8": 9000},
              "no_sound": "se_prtchbell_03.wav", "log": "char connection", "no_log": "<- 0x"}}
    ("chat_line": {"text": "hold here", "kind": "party"}: one of the last 20 chat lines has that text and kind;
    chat_shown: one of the last five rows of some chat tab, as the chat window shows it, has that text;
    state: values at dotted paths of the game state (a number picks a list's element: "head_emblems.0.name"), or of the whole control state when the game state has no such
    field — e.g. "pin" ("ask"/"new"/"change"/"none") at character select; state_at_least: numbers there at least the
    ones given; achievements: each one "completed" or "rewarded"; title: the one worn; no_sound: that wav didn't play in
    the last 5 seconds; log / no_log: the client's own output (its log under docs/personal) has a line with that text,
    or none; unit: {"name": ..., field: value, ...} the first unit of that name has those
    fields (dotted paths too: "screen.1"), null for one it doesn't have; unit_at_least: numbers there at least the
    ones given; no_unit: no unit of that name is listed; button: {"name": ...,
    field: value, ...} the window button of that name in `targets` has those fields, e.g. a navi_result_<n>'s "text";
    no_target: a target like click_on's, e.g. {"skill": 20}, isn't listed: nothing there takes the click)
A failed `expect` or `wait_for` fails the scenario (the run goes on, so its shots still come out); `run`, `check`
and `suite` exit non-zero when the tree under test fails one. `mask` leaves rectangles (water, portals) out of the
diff; `threshold` (percent, default 1) is how much change a shot takes before the report flags it.
`settle` waits until the map has loaded again, then the given ms (GM commands sent while it loads are lost).
Two players: "second": {"account": "2", "slot": 0, "env": {...}} starts a second client; a step with
"as": "second" (a shot too) acts on it. The first account should be a GM (`@recall` brings the second over).
"{first}" and "{second}" in any string (dict keys too: {"state": {"guild.members.{second}": 1}}) are the two
characters' names, so a scenario runs on anyone's server;
"{repo}" (in steps and "env" values) is the repository's absolute path (`@loadnpc {repo}/.claude/skills/rustnarok-dev/npc/merge.txt`), and
"{scenarios}" the scenarios folder's (`@loadnpc {scenarios}/battleground-team.txt`), both by a short link in /tmp (see `LINK`),
"{stamp}" a token of this run, and "{fresh}" (in "env" values: {"RUSTNAROK_CLIENT_SETTINGS": "{fresh}"}) a new empty temporary
folder each time, removed when the scenario ends. Any other `{word}` fails the scenario before it launches.
{"bmp": {"path": "emblem/x.bmp", "size": [24, 24]}} writes a plain one-colour BMP there, under the repository (where the
client runs), for a file the client should pick up (a guild emblem); {"gif": {"path": "emblem/x.gif", "size": [24, 24]}}
the same as a one-colour GIF (orange, made with Pillow); {"remove": "emblem/x.bmp"} deletes it, and its folder once empty.
{"relaunch": true} quits the client and starts it again as the same player with the same settings folder (what the client
keeps between runs).
Each scenario starts a fresh client; the clock is paused for every shot so frames repeat.
Everything lands under docs/personal/visual/<date>/<HHMMSS>/ (gitignored): game images never go in the repository.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import drive  # noqa: E402

REPO = drive.REPO


def short_link():
    """REPO by a short link. rathena tells loaded NPC files apart by the first 80 characters of their path, so under a
    longer checkout path a file loaded while another still is takes the other's path: its OnInit doesn't run and
    `@unloadnpcfile` doesn't find it."""
    link = f"/tmp/rustnarok-{zlib.crc32(REPO.encode()):08x}"
    try:
        if os.path.realpath(link) != os.path.realpath(REPO):
            if os.path.lexists(link):
                os.remove(link)
            os.symlink(REPO, link)
        return link
    except OSError:  # no /tmp (Windows), or it isn't ours to write
        return REPO


LINK = short_link()
# cargo for the builds, also when the shell hasn't loaded ~/.cargo/env.
os.environ["PATH"] = os.path.expanduser("~/.cargo/bin") + os.pathsep + os.environ.get("PATH", "")
# One folder per run: visual/<date>/<HHMMSS>/{main,branch,diff}.
VISUAL = os.path.join(REPO, "docs", "personal", "visual", drive.TODAY, time.strftime("%H%M%S"))
WORKTREE = os.path.join(REPO, "docs", "personal", "baseline-tree")


def wait_for_game(timeout=60):
    """Until the player is on a map and loading is done; a refused login ("already online") is retried."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        state = drive.send({"cmd": "state"})
        if state.get("scene") == "game" and not state.get("loading"):
            return state
        time.sleep(0.5)
    raise RuntimeError(f"not in the game after {timeout}s: {json.dumps(state)[:300]}")


def wait_for_server_select(timeout=60):
    """Until the client is on the char-server list (login finished, no autostart)."""
    deadline = time.time() + timeout
    state = {}
    while time.time() < deadline:
        state = drive.send({"cmd": "state"})
        if state.get("scene") == "server_select":
            return state
        time.sleep(0.5)
    raise RuntimeError(f"not at server_select after {timeout}s: {json.dumps(state)[:300]}")


def wait_for_char_select(timeout=60):
    """Until the client is at character select (and any initial 0x08b9 PIN state packet has arrived)."""
    deadline = time.time() + timeout
    state = {}
    while time.time() < deadline:
        state = drive.send({"cmd": "state"})
        if state.get("scene") == "char_select":
            drive.send({"cmd": "wait", "packet": "0x08b9", "ms": 1000})
            time.sleep(0.05)
            return drive.send({"cmd": "state"})
        time.sleep(0.5)
    raise RuntimeError(f"not at char_select after {timeout}s: {json.dumps(state)[:300]}")


def launch_one(binary, player):
    """One client as `player` ({"account", "slot", "start", "env"}), on the client `drive.use` points at."""
    start = player.get("start")
    slot = None if start == "server_select" else "select" if start == "char_select" else str(player.get("slot", "0"))
    ready = wait_for_server_select if start == "server_select" else wait_for_char_select if start == "char_select" else wait_for_game
    for attempt in range(6):
        drive.launch(player.get("account", ""), slot, binary=binary, env_extra=with_names(player.get("env", {}), {}), quiet=True)
        try:
            return ready()
        except RuntimeError:
            drive.quit_quietly()
            time.sleep(10)  # the server still holds the last session
    raise RuntimeError("could not launch client")


def player_name(state):
    if "game" in state:
        return state["game"]["player"]["name"]
    chars = state.get("characters") or []
    return chars[0].get("name", "") if chars else ""


# The binary and scenario of the clients running now, for a "relaunch" step.
LAUNCHED = []


def launch(binary, scenario):
    # Scenarios start from the same server state: RUSTNAROK_CLIENT_SCENARIO_RESET is a shell command (each developer's
    # own, for their server) run before every launch, e.g. clearing the test characters' saved hotkey bars.
    # A lane's own reset script (docs/personal/scenario-reset.sh, from lane.sh) when the variable isn't set.
    reset = os.environ.get("RUSTNAROK_CLIENT_SCENARIO_RESET")
    local_reset = os.path.join(REPO, "docs", "personal", "scenario-reset.sh")
    if not reset and os.path.exists(local_reset):
        reset = f"sh '{local_reset}'"
    if reset:
        subprocess.run(reset, shell=True, check=True)
    # Fresh client settings (saved options, window places) for each scenario, shared by its clients and relaunches:
    # what one scenario saves never reaches the next, nor the player's own settings.
    previous = os.environ.get("RUSTNAROK_CLIENT_SETTINGS", "")
    if os.path.basename(previous).startswith("rustnarok-settings-"):
        shutil.rmtree(previous, ignore_errors=True)
    os.environ["RUSTNAROK_CLIENT_SETTINGS"] = tempfile.mkdtemp(prefix="rustnarok-settings-")
    # Battle mode is on when nothing is saved; scenarios type into an open line unless they turn it on (/bm).
    with open(os.path.join(os.environ["RUSTNAROK_CLIENT_SETTINGS"], "chatmode"), "w") as saved:
        saved.write("0")
    LAUNCHED[:] = [binary, scenario]
    drive.use("first")
    names = {"first": player_name(launch_one(binary, scenario))}
    # A second player, for anything between two: its steps say "as": "second".
    if "second" in scenario:
        drive.use("second")
        try:
            names["second"] = player_name(launch_one(binary, scenario["second"]))
        finally:
            drive.use("first")
    return names


# A short token of this run, for names the server keeps taken after they're gone (a broken guild's).
STAMP = format(int(time.time()) % 36**5, "x")


KNOWN_PLACEHOLDERS = {"first", "second", "repo", "scenarios", "stamp", "fresh"}
FRESH_DIRS = []


def unknown_placeholders(value):
    """The `{word}` placeholders in `value` (a scenario's strings, dict keys too) that `with_names` doesn't know."""
    if isinstance(value, str):
        return sorted(set(re.findall(r"\{([A-Za-z_]\w*)\}", value)) - KNOWN_PLACEHOLDERS)
    if isinstance(value, list):
        return sorted({word for item in value for word in unknown_placeholders(item)})
    if isinstance(value, dict):
        return sorted({word for key, item in value.items() for word in unknown_placeholders(key) + unknown_placeholders(item)})
    return []


def with_names(value, names):
    """`value` with "{first}" and "{second}" turned into the characters' names, "{repo}" into the repository's
    path, "{stamp}" into a token of this run, and "{fresh}" into a new empty temporary folder."""
    if isinstance(value, str):
        while "{fresh}" in value:
            FRESH_DIRS.append(tempfile.mkdtemp(prefix="rustnarok-fresh-"))
            value = value.replace("{fresh}", FRESH_DIRS[-1], 1)
        for client, name in names.items():
            value = value.replace("{" + client + "}", name)
        scenarios = os.path.join(LINK, os.path.relpath(HERE, REPO), "scenarios")
        return value.replace("{repo}", LINK).replace("{scenarios}", scenarios).replace("{stamp}", STAMP)
    if isinstance(value, list):
        return [with_names(item, names) for item in value]
    if isinstance(value, dict):
        return {with_names(key, names): with_names(item, names) for key, item in value.items()}
    return value


def quit_all(scenario):
    for client in ["second", "first"] if "second" in scenario else ["first"]:
        drive.use(client)
        drive.quit_quietly()
    drive.use("first")
    while FRESH_DIRS:
        shutil.rmtree(FRESH_DIRS.pop(), ignore_errors=True)


def reached(answer, action):
    """A click's answer, or with the step's "hit" a failure when the click reached another window than that one."""
    if "hit" not in action:
        return answer
    have = (answer.get("hit") or {}).get("window") if isinstance(answer, dict) else None
    return [] if have == action["hit"] else [f"the click reached {have!r}, not {action['hit']!r}"]


def locate(target):
    """A target's screen point: {"inventory_item": <item id>}, {"hotkey": <slot>}, {"skill": <id>} (the centre of its
    box in the control socket's `targets`), or {"point": [x, y]}. None when it isn't on screen."""
    if "point" in target:
        return target["point"]
    if "cell" in target:
        x, y = target["cell"]
        dx, dy = target.get("offset", [0, 0])
        reply = drive.send({"cmd": "cell_point", "x": x, "y": y})
        return [round(reply["point"][0]) + dx, round(reply["point"][1]) + dy] if reply.get("ok") else None
    target = dict(target)
    dx, dy = target.pop("offset", [0, 0])
    below = target.pop("below", None)
    (kind, value), = target.items()
    state = drive.send({"cmd": "state"})
    game = state.get("game", {})
    if kind in ("unit", "ground_item"):
        # A unit by name (the player too) or an item on the ground by item id (its sprite's box on screen); "offset" from its centre, e.g.
        # into the menu it opens or onto its cell, or "below": that many pixels under the sprite's bottom edge.
        things = game.get("units", []) + [game.get("player", {})] if kind == "unit" else game.get("ground_items", [])
        for thing in things:
            # Not a unit fading out (dead, or gone from sight): a click there walks to its cell.
            if thing.get("name" if kind == "unit" else "item") == value and thing.get("screen") and not thing.get("dying"):
                x0, y0, x1, y1 = thing["screen"]
                y = y1 + below if below is not None else round((y0 + y1) / 2)
                return [round((x0 + x1) / 2) + dx, y + dy]
        return None
    # In the game the game's targets; at character select the screen's (char_slot, menu_item).
    for found in game.get("targets", state.get("targets", [])):
        # A right-click menu's choice by (part of) its label.
        if kind == "menu_item" and found.get("kind") == kind and value.lower() in found.get("label", "").lower():
            x, y, w, h = found["box"]
            return [round(x + w / 2) + dx, round(y + h / 2) + dy]
        key = {"inventory_item": "id", "item_link": "id", "item_picture": "id", "navi_link": "map", "place_link": "map", "url_link": "address", "quest_link": "id", "pick_item": "id", "button": "name", "hotkey": "slot", "skill": "id", "char_slot": "slot"}.get(kind)
        if found.get("kind") == kind and found.get(key) == value:
            x, y, w, h = found["box"]
            return [round(x + w / 2) + dx, round(y + h / 2) + dy]
    return None


def dig(have, path):
    """The value at a dotted path, e.g. "pet.intimacy"; a number on a list picks that element ("head_emblems.0.name"),
    a negative one counts from the end ("chat_tabs.1.-1" is a tab's newest line)."""
    for part in path.split("."):
        if isinstance(have, dict):
            have = have.get(part)
        elif isinstance(have, list) and part.lstrip("-").isdigit():
            have = have[int(part)] if -len(have) <= int(part) < len(have) else None
        else:
            have = None
    return have


def expect(wanted, state):
    """What in `state` doesn't match `wanted`, as messages; empty when everything does."""
    game, failures = state.get("game", {}), []
    chat = game.get("chat", [])
    for key, value in wanted.items():
        if key == "chat" and not any(value in line for line in chat):
            failures.append(f"chat has no {value!r} (last: {chat[-3:]})")
        elif key == "no_chat" and any(value in line for line in chat):
            failures.append(f"chat has {value!r}")
        elif key == "chat_line" and not any(value["text"] in line["text"] and line["kind"] == value["kind"] for line in game.get("chat_recent", [])):
            failures.append(f"chat_recent has no {value['kind']} line with {value['text']!r} (last: {game.get('chat_recent', [])[-3:]})")
        elif key == "chat_shown" and not any(value in row for tab in game.get("chat_tabs", []) for row in tab):
            failures.append(f"no chat tab shows {value!r} (last: {[tab[-1:] for tab in game.get('chat_tabs', [])]})")
        elif key == "no_sound" and value in game.get("sounds_recent", []):
            failures.append(f"{value} played in the last 5 s")
        elif key in ("log", "no_log"):
            with open(drive.LOG, errors="replace") as f:
                found = any(value in line for line in f)
            if found != (key == "log"):
                failures.append(f"the client's log {'has no' if key == 'log' else 'has a'} line with {value!r}")
        elif key in ("unit", "unit_at_least"):
            # The first unit with that name: each other field as given (null: absent), or a number at least the one given.
            fields = dict(value)
            name = fields.pop("name")
            found = next((unit for unit in game.get("units", []) if unit.get("name") == name), None)
            if found is None:
                failures.append(f"no unit named {name!r}")
            for field, want in fields.items() if found else []:
                have = dig(found, field)
                if key == "unit" and have != want:
                    failures.append(f"unit {name!r} {field} is {have!r}, not {want!r}")
                elif key == "unit_at_least" and not (isinstance(have, (int, float)) and have >= want):
                    failures.append(f"unit {name!r} {field} is {have!r}, not at least {want!r}")
        elif key == "button":
            # The first window button with that name among the targets: each other field as given.
            fields = dict(value)
            name = fields.pop("name")
            found = next((target for target in game.get("targets", []) if target.get("kind") == "button" and target.get("name") == name), None)
            if found is None:
                failures.append(f"no button named {name!r}")
            for field, want in fields.items() if found else []:
                if found.get(field) != want:
                    failures.append(f"button {name!r} {field} is {found.get(field)!r}, not {want!r}")
        elif key == "no_target" and locate(value) is not None:
            failures.append(f"target {value} is listed")
        elif key == "no_unit" and any(unit.get("name") == value for unit in game.get("units", [])):
            failures.append(f"a unit named {value!r} is listed")
        elif key == "inventory_items" and game.get("inventory_items") != value:
            failures.append(f"inventory_items {game.get('inventory_items')} != {value}")
        elif key == "hp_at_least" and game.get("player", {}).get("hp", 0) < value:
            failures.append(f"hp {game.get('player', {}).get('hp')} < {value}")
        elif key == "map" and game.get("map") != value:
            failures.append(f"map {game.get('map')} != {value}")
        elif key == "windows_open":
            open_windows = game.get("windows", [])
            # An empty list means nothing is open. A non-empty list is still the windows that must be among the open ones.
            if value == [] and open_windows:
                failures.append(f"windows still open: {open_windows}")
            failures += [f"window {w} not open" for w in value if w not in open_windows]
        elif key == "windows_closed":
            failures += [f"window {w} open" for w in value if w in game.get("windows", [])]
        elif key == "ground_items_at_least" and len(game.get("ground_items", [])) < value:
            failures.append(f"{len(game.get('ground_items', []))} items on the ground < {value}")
        elif key in ("identified", "unidentified"):
            # Item ids carried, each wanted identified (or not).
            for item_id in value:
                found = [item for item in game.get("inventory", []) if item.get("id") == item_id]
                if not found or any(item.get("identified") != (key == "identified") for item in found):
                    failures.append(f"item {item_id} is not {key}: {found}")
        elif key == "hotkeys":
            # {"<slot>": <item or skill id>, or null for an empty slot}
            slots = game.get("hotkeys", [])
            for slot, want in value.items():
                have = slots[int(slot)] if int(slot) < len(slots) else None
                if (have or {}).get("id") != want if want is not None else have is not None:
                    failures.append(f"hotkey {slot} holds {have}, not {want}")
        elif key == "inventory_has":
            # Partial items: each passes when some carried item matches every key given, e.g. {"id": 1201, "cards": [...]}.
            carried = game.get("inventory", [])
            for want in value:
                if not any(all(item.get(field) == wanted for field, wanted in want.items()) for item in carried):
                    failures.append(f"nothing carried like {want}")
        elif key == "zeny" and game.get("player", {}).get("zeny") != value:
            failures.append(f"zeny {game.get('player', {}).get('zeny')} != {value}")
        elif key == "spirits" and game.get("player", {}).get("spirits") != value:
            failures.append(f"spirits {game.get('player', {}).get('spirits')} != {value}")
        elif key == "weather":
            # One effect id per copy, in any order. [] is none. Two snows are [162, 162], not one.
            showing = sorted(game.get("weather", []))
            if showing != sorted(value):
                failures.append(f"weather {showing} != {sorted(value)}")
        elif key == "characters":
            # {"<slot>": "<name>"} at character select (null for an empty slot).
            names = {str(character.get("slot")): character.get("name") for character in state.get("characters", [])}
            for slot, name in value.items():
                if names.get(slot) != name:
                    failures.append(f"slot {slot} holds {names.get(slot)!r}, not {name!r}")
        elif key == "units_at_least":
            for kind, count in value.items():
                have = sum(1 for unit in game.get("units", []) if unit.get("kind") == kind)
                if have < count:
                    failures.append(f"{have} {kind} units < {count}")
        elif key in ("state", "state_at_least"):
            # Values at dotted paths of the game state, e.g. {"pet.intimacy": 950, "pet": null}; a path the game state
            # doesn't start with is read from the whole control state (e.g. "scene", "pin", or "selected" at character select).
            # state_at_least: each a number at least the one given.
            for path, want in value.items():
                have = dig(game if path.split(".")[0] in game else state, path)
                if key == "state" and have != want:
                    failures.append(f"state {path} is {have!r}, not {want!r}")
                elif key == "state_at_least" and not (isinstance(have, (int, float)) and have >= want):
                    failures.append(f"state {path} is {have!r}, not at least {want!r}")
        elif key == "achievements":
            for achievement, want in value.items():
                have = game.get("achievements", {}).get(achievement, {})
                if not have.get(want):
                    failures.append(f"achievement {achievement} is not {want}: {have}")
        elif key == "title" and game.get("title") != value:
            failures.append(f"title {game.get('title')} != {value}")
        elif key not in ("achievements", "title", "state", "state_at_least", "chat", "no_chat", "chat_line", "chat_shown", "no_sound", "log", "no_log", "unit", "unit_at_least", "no_unit", "button", "no_target", "inventory_items", "hp_at_least", "map", "windows_open", "windows_closed", "units_at_least", "ground_items_at_least", "hotkeys", "identified", "unidentified", "inventory_has", "spirits", "zeny", "characters", "weather"):
            failures.append(f"unknown expectation {key}")
    return failures


def step(action, shots_dir, name):
    """One step, on the client it names ("as": "second") or the first."""
    drive.use(action.get("as", "first"))
    try:
        return step_on_client({key: value for key, value in action.items() if key != "as"}, shots_dir, name)
    finally:
        drive.use("first")


def repo_file(path):
    """A path under the repository, refusing anything outside it."""
    full = os.path.realpath(os.path.join(REPO, path))
    if not full.startswith(os.path.realpath(REPO) + os.sep):
        raise RuntimeError(f"{path} is outside the repository")
    return full


def write_bmp(path, width, height, color=(40, 120, 200)):
    """A 24-bit BMP of one colour (blue, green, red per pixel; rows from the bottom, padded to 4 bytes)."""
    row = bytes(reversed(color)) * width + bytes(-width * 3 % 4)
    pixels = row * height
    header = b"BM" + (54 + len(pixels)).to_bytes(4, "little") + bytes(4) + (54).to_bytes(4, "little")
    info = (40).to_bytes(4, "little") + width.to_bytes(4, "little") + height.to_bytes(4, "little") + (1).to_bytes(2, "little")
    info += (24).to_bytes(2, "little") + bytes(4) + len(pixels).to_bytes(4, "little") + bytes(16)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as file:
        file.write(header + info + pixels)


def write_gif(path, width, height, color=(200, 100, 40)):
    """A GIF of one colour, its logical screen width x height."""
    from PIL import Image
    os.makedirs(os.path.dirname(path), exist_ok=True)
    Image.new("RGB", (width, height), color).save(path, "GIF")


def step_on_client(action, shots_dir, name):
    if "bmp" in action:
        return write_bmp(repo_file(action["bmp"]["path"]), *action["bmp"]["size"])
    if "gif" in action:
        return write_gif(repo_file(action["gif"]["path"]), *action["gif"]["size"])
    if "remove" in action:
        path = repo_file(action["remove"])
        if os.path.exists(path):
            os.remove(path)
        if os.path.isdir(os.path.dirname(path)) and not os.listdir(os.path.dirname(path)):
            os.rmdir(os.path.dirname(path))
        return None
    if "relaunch" in action:
        # The client quits and starts again as the same player, with the scenario's settings folder: what it kept shows.
        binary, scenario = LAUNCHED
        drive.quit_quietly()
        time.sleep(3)
        launch_one(binary, scenario["second"] if drive.SOCK.endswith("qa2.sock") else scenario)
        return None
    if "say" in action:
        return drive.send({"cmd": "say", "text": action["say"]})
    if "wait" in action:
        return time.sleep(action["wait"] / 1000)
    if "settle" in action:
        # After a warp or anything that reloads the map: back in the game, then a moment for the server.
        time.sleep(0.5)
        wait_for_game()
        return time.sleep(action["settle"] / 1000)
    if "key" in action:
        command = {"cmd": "key", "key": action["key"]}
        if action.get("repeat"):
            command["repeat"] = True
        # hold: one press, then auto-repeats for that many milliseconds, still one command.
        if action.get("hold"):
            command["hold"] = action["hold"]
        return drive.send(command)
    if "type" in action:
        return drive.send({"cmd": "type", "text": action["type"]})
    if "move" in action:
        # A point, or a target like click_on's.
        point = locate(action["move"]) if isinstance(action["move"], dict) else action["move"]
        if point is None:
            return [f"move {action['move']}: not on screen"]
        return drive.send({"cmd": "move", "x": point[0], "y": point[1]})
    if "click" in action:
        x, y = action["click"]
        command = {"cmd": "click", "x": x, "y": y}
        for key in ("button", "count", "mods"):
            if key in action:
                command[key] = action[key]
        return reached(drive.send(command), action)
    if "click_on" in action:
        point = locate(action["click_on"])
        if point is None:
            return [f"click_on {action['click_on']}: not on screen"]
        command = {"cmd": "click", "x": point[0], "y": point[1]}
        for key in ("button", "count", "mods"):
            if key in action:
                command[key] = action[key]
        return reached(drive.send(command), action)
    for key in ("mouse_down", "mouse_up"):
        if key in action:
            point = locate(action[key])
            if point is None:
                return [f"{key} {action[key]}: not on screen"]
            return drive.send({"cmd": key, "x": point[0], "y": point[1], "button": action.get("button", "left")})
    if "wheel" in action:
        x, y, rows = action["wheel"]
        return drive.send({"cmd": "wheel", "x": x, "y": y, "rows": rows})
    if "click_unit" in action:
        # The nearest unit of a kind (and name, if given): the middle of its box on screen.
        want = action["click_unit"]
        units = drive.send({"cmd": "state"}).get("game", {}).get("units", [])
        found = [unit for unit in units if unit.get("kind") == want["kind"] and want.get("name", unit.get("name")) == unit.get("name") and unit.get("screen") and not unit.get("dying")]
        if not found:
            return [f"click_unit {want}: not on screen"]
        x0, y0, x1, y1 = found[0]["screen"]
        command = {"cmd": "click", "x": round((x0 + x1) / 2), "y": round((y0 + y1) / 2)}
        for key in ("button", "count", "mods"):
            if key in action:
                command[key] = action[key]
        return drive.send(command)
    if "click_unit_id" in action:
        want = action["click_unit_id"]

        def matching():
            units = drive.send({"cmd": "state"}).get("game", {}).get("units", [])
            return [unit for unit in units if unit.get("kind") == want["kind"] and want.get("name", unit.get("name")) == unit.get("name") and not unit.get("dying")]

        found = matching()
        if want.get("walking"):
            # One whose position moved between two looks, on screen.
            found, deadline = [], time.time() + 5
            before = {unit["id"]: unit["position"] for unit in matching()}
            while not found and time.time() < deadline:
                time.sleep(0.1)
                now = matching()
                found = [unit for unit in now if unit.get("screen") and before.get(unit["id"], unit["position"]) != unit["position"]]
                before = {unit["id"]: unit["position"] for unit in now}
        if not found:
            return [f"click_unit_id {want}: no such unit"]
        command = {"cmd": "click_unit", "id": found[0]["id"]}
        for key in ("button", "count", "mods"):
            if key in action:
                command[key] = action[key]
        reply = drive.send(command)
        if not reply.get("ok"):
            return [f"click_unit_id {want}: {reply.get('error')}"]
        print(f"  click_unit {found[0]['id']} at {reply.get('point')}")
        if action.get("attack"):
            deadline = time.time() + 3
            while time.time() < deadline:
                attack = drive.send({"cmd": "state"}).get("game", {}).get("player", {}).get("attack")
                if attack and attack.get("target") == found[0]["id"]:
                    return None
                time.sleep(0.1)
            return [f"click_unit_id {want}: no attack on {found[0]['id']}"]
        return None
    if "click_item_id" in action:
        items = drive.send({"cmd": "state"}).get("game", {}).get("ground_items", [])
        found = [item for item in items if item.get("item") == action["click_item_id"]]
        if not found:
            return [f"click_item_id {action['click_item_id']}: no such item on the ground"]
        command = {"cmd": "click_item", "id": found[0]["id"]}
        for key in ("button", "count", "mods"):
            if key in action:
                command[key] = action[key]
        reply = drive.send(command)
        if not reply.get("ok"):
            return [f"click_item_id {action['click_item_id']}: {reply.get('error')}"]
        print(f"  click_item {found[0]['id']} at {reply.get('point')}")
        return None
    if "drag_on" in action:
        start, end = (locate(target) for target in action["drag_on"])
        if start is None or end is None:
            return [f"drag_on {action['drag_on']}: not on screen"]
        return drive.send({"cmd": "drag", "from": start, "to": end})
    if "drag" in action:
        start, end = action["drag"]
        command = {"cmd": "drag", "from": start, "to": end}
        for key in ("button", "mods", "held"):
            if key in action:
                command[key] = action[key]
        return drive.send(command)
    if "cmd" in action:
        return drive.send(action["cmd"])
    if "wait_for" in action:
        command = {"cmd": "wait", **action["wait_for"]}
        command.setdefault("ms", 5000)
        reply = drive.send(command, timeout=command["ms"] / 1000 + 10)
        if action.get("none"):
            return [f"wait_for {action['wait_for']}: came ({reply.get('seen')})"] if reply.get("ok") else None
        return None if reply.get("ok") else [f"wait_for {action['wait_for']}: {reply.get('error')}"]
    if "expect" in action:
        return expect(action["expect"], drive.send({"cmd": "state"}))
    if "shot" in action:
        drive.send({"cmd": "clock", "action": "pause"})
        path = drive.shot(action["shot"], action.get("crop"), shots_dir)
        state = drive.send({"cmd": "state"})
        with open(os.path.splitext(path)[0] + ".state.json", "w") as f:
            json.dump(state, f, ensure_ascii=False, indent=1)
        # How the diff treats this shot: masked rectangles (in the shot's own pixels) and the change it may take.
        with open(os.path.splitext(path)[0] + ".shot.json", "w") as f:
            json.dump({"mask": action.get("mask", []), "threshold": action.get("threshold", 1.0), "crop": action.get("crop")}, f)
        drive.send({"cmd": "clock", "action": "resume"})
        print(f"  {name}: {os.path.relpath(path, REPO)}")
        return None
    raise ValueError(f"unknown step {action}")


def run(scenarios, binary, out):
    """Plays the scenarios; returns each one's failed expectations (empty: it passed)."""
    os.makedirs(out, exist_ok=True)
    results = {}
    for path in scenarios:
        scenario = json.load(open(path))
        name = os.path.splitext(os.path.basename(path))[0]
        print(f"{name}:")
        unknown = unknown_placeholders({key: item for key, item in scenario.items() if key != "about"})
        if unknown:
            results[name] = [f"unknown placeholder {', '.join('{' + word + '}' for word in unknown)} (known: {', '.join('{' + word + '}' for word in sorted(KNOWN_PLACEHOLDERS))})"]
            print(f"  {name}: FAIL ({results[name][0]})")
            continue
        # A client that can't get in (no character in the slot, an account the accounts file doesn't have) fails its
        # scenario, not the run.
        try:
            names = launch(binary, scenario)
        except (RuntimeError, KeyError) as error:
            quit_all(scenario)
            results[name] = [f"launch: {error}"]
            print(f"  {name}: FAIL (launch: {error})")
            continue
        failures = []
        try:
            for number, action in enumerate(with_names(scenario["steps"], names), 1):
                failed = step(action, out, name)
                if isinstance(failed, list) and failed:
                    failures += [f"step {number}: {message}" for message in failed]
                    print(f"  {name}: FAIL step {number}: {'; '.join(failed)}")
        finally:
            quit_all(scenario)
            time.sleep(2)
        results[name] = failures
        print(f"  {name}: {'PASS' if not failures else f'FAIL ({len(failures)})'}")
    with open(os.path.join(out, "results.json"), "w") as f:
        json.dump(results, f, ensure_ascii=False, indent=1)
    return results


def baseline(scenarios):
    """Builds origin/main in a worktree and plays the scenarios with it, against this repo's data."""
    subprocess.run(["git", "fetch", "-q", "origin"], cwd=REPO, check=True)
    if not os.path.isdir(WORKTREE):
        subprocess.run(["git", "worktree", "add", "-q", "--detach", WORKTREE, "origin/main"], cwd=REPO, check=True)
        # This checkout's build, cloned copy-on-write, so main's first build compiles only this crate (macOS).
        if sys.platform == "darwin" and os.path.isdir(os.path.join(REPO, "target")):
            subprocess.run(["cp", "-c", "-R", os.path.join(REPO, "target"), os.path.join(WORKTREE, "target")], check=False)
    else:
        subprocess.run(["git", "checkout", "-q", "--detach", "origin/main"], cwd=WORKTREE, check=True)
    head = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=WORKTREE, capture_output=True, text=True).stdout.strip()
    subprocess.run(["cargo", "build", "--release", "-q"], cwd=WORKTREE, check=True)
    print(f"baseline: origin/main {head}")
    return run(scenarios, os.path.join(WORKTREE, "target", "release", "rustnarok-client" + (".exe" if os.name == "nt" else "")), os.path.join(VISUAL, "main"))


def diff(before, after, out):
    from PIL import Image, ImageChops, ImageDraw

    os.makedirs(out, exist_ok=True)
    rows = []
    for name in sorted(f for f in os.listdir(after) if f.endswith(".png")):
        new = Image.open(os.path.join(after, name)).convert("RGB")
        old_path = os.path.join(before, name)
        if not os.path.exists(old_path):
            rows.append((name, "new", None))
            continue
        old = Image.open(old_path).convert("RGB")
        if old.size != new.size:
            rows.append((name, f"size {old.size} -> {new.size}", None))
            continue
        delta = ImageChops.difference(old, new).convert("L").point(lambda v: 255 if v > 24 else 0)
        settings_path = os.path.join(after, name.replace(".png", ".shot.json"))
        settings = json.load(open(settings_path)) if os.path.exists(settings_path) else {}
        for x, y, w, h in settings.get("mask", []):
            delta.paste(0, (x, y, x + w, y + h))
        changed = delta.histogram()[255] / (delta.width * delta.height)
        # The diff: the new frame greyed, changed pixels in red.
        marked = Image.composite(Image.new("RGB", new.size, (255, 0, 0)), new.convert("L").convert("RGB"), delta)
        width, height = new.size
        sheet = Image.new("RGB", (width * 3 + 20, height + 24), (32, 32, 32))
        draw = ImageDraw.Draw(sheet)
        for column, (label, image) in enumerate((("before (main)", old), ("after (this branch)", new), (f"diff {changed:.2%}", marked))):
            sheet.paste(image, (column * (width + 10), 24))
            draw.text((column * (width + 10) + 4, 5), label, fill=(255, 255, 255))
        sheet_path = os.path.join(out, name.replace(".png", ".sheet.png"))
        sheet.save(sheet_path)
        flag = " ⚠" if changed * 100 > settings.get("threshold", 1.0) else ""
        rows.append((name, f"{changed:.2%}{flag}", sheet_path))
    print("| shot | changed | sheet |\n|---|---|---|")
    for name, changed, sheet in rows:
        print(f"| {name} | {changed} | {os.path.relpath(sheet, REPO) if sheet else ''} |")
    return rows


def report(scenarios, main_results, branch_results, rows):
    """docs/personal/visual/<date>/<time>/report.md: each scenario's expectations on main and here, then the shots."""
    lines = [f"# Visual check {drive.TODAY} {os.path.basename(VISUAL)}", "", "| scenario | main | this tree |", "|---|---|---|"]
    for path in scenarios:
        name = os.path.splitext(os.path.basename(path))[0]
        verdict = lambda results: "—" if name not in results else ("PASS" if not results[name] else "FAIL: " + "; ".join(results[name]))  # noqa: E731
        lines.append(f"| {name} | {verdict(main_results)} | {verdict(branch_results)} |")
    lines += ["", "| shot | changed (⚠ over its threshold) | sheet |", "|---|---|---|"]
    lines += [f"| {name} | {changed} | {os.path.relpath(sheet, VISUAL) if sheet else ''} |" for name, changed, sheet in rows]
    path = os.path.join(VISUAL, "report.md")
    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")
    print(f"report: {os.path.relpath(path, REPO)}")


def check(scenarios):
    """Main, then this tree, then the diff and the report; exits non-zero when this tree fails an expectation."""
    main_results = baseline(scenarios)
    subprocess.run(["cargo", "build", "--release", "-q"], cwd=REPO, check=True)
    branch_results = run(scenarios, None, os.path.join(VISUAL, "branch"))
    rows = diff(os.path.join(VISUAL, "main"), os.path.join(VISUAL, "branch"), os.path.join(VISUAL, "diff"))
    report(scenarios, main_results, branch_results, rows)
    return branch_results


if __name__ == "__main__":
    what, args = sys.argv[1], sys.argv[2:]
    option = lambda flag, default: args[args.index(flag) + 1] if flag in args else default  # noqa: E731
    files = [a for i, a in enumerate(args) if a.endswith(".json") and (i == 0 or args[i - 1] not in ("--bin", "--out"))]
    results = {}
    if what == "run":
        results = run(files, option("--bin", None), option("--out", os.path.join(VISUAL, "branch")))
    elif what == "baseline":
        results = baseline(files)
    elif what == "diff":
        diff(args[0], args[1], option("--out", os.path.join(VISUAL, "diff")))
    elif what == "check":
        results = check(files)
    elif what == "suite":
        folder = os.path.join(HERE, "scenarios")
        results = check(sorted(os.path.join(folder, f) for f in os.listdir(folder) if f.endswith(".json")))
    else:
        sys.exit(__doc__)
    failed = [name for name, failures in results.items() if failures]
    if failed:
        sys.exit(f"FAILED: {', '.join(failed)}")
