//! Emotions over heads (data\sprite\이팩트\emotion.spr): the client's ET_* numbers, which action of the sprite each
//! plays, and the chat commands that show them: each emotion's message-table line (`/ho` with English data, `/기쁨`
//! with Korean) and the aliases every data set shares (`/delight`, `/e1`, `/ㄱ`, ...).

/// By ET_* number: the sprite's action and the aliases for it (the commands besides its message line).
const EMOTIONS: &[(usize, &[&str])] = &[
    (0, &[]),
    (1, &[]),
    (2, &["delight", "rlQma", "ㄱ"]),
    (3, &["heart", "gkxm"]),
    (5, &["sweat", "Eka"]),
    (6, &["aha", "dkgk"]),
    (7, &["fret", "Wkwmd"]),
    (8, &["ghk", "anger"]),
    (9, &["money", "ehs"]),
    (10, &[]),
    (12, &["rkdnl", "gawi"]),
    (11, &["wnajr", "bawi", "qkdnl", "바위"]),
    (13, &["qh", "bo"]),
    (14, &[]),
    (4, &[]),
    (15, &["ㄳ"]),
    (16, &[]),
    (17, &["sorry"]),
    (18, &["하하", "ㅇ", "smile"]),
    (19, &[]),
    (20, &[]),
    (21, &["원츄", "ㅊ"]),
    (22, &[]),
    (23, &["ㅎ"]),
    (24, &["o"]),
    (25, &["x"]),
    // ponytail: the data also aliases /help here; /help stays the client's help list.
    (26, &["ㅊㅊ"]),
    (27, &[]),
    (28, &[]),
    (29, &["킥", "ㅋ", "케케"]),
    (30, &[]),
    (31, &[]),
    (32, &[]),
    (33, &["끄덕"]),
    (1000, &[]),
    (34, &[]),
    (35, &["e1", "ㅉ"]),
    (36, &["e2"]),
    (37, &["e3"]),
    (38, &["e4"]),
    (39, &["e5", "부"]),
    (40, &["e6"]),
    (41, &["엠", "e7"]),
    (42, &["e8"]),
    (43, &["e9"]),
    (44, &["ㅈ", "e10"]),
    (45, &["ㅊㅋ", "e11"]),
    (46, &["피", "e12"]),
    (47, &[]),
    (48, &[]),
    (49, &[]),
    (50, &[]),
    (51, &["e13"]),
    (52, &["e14"]),
    (53, &["한숨", "e15"]),
    (54, &["e16"]),
    (55, &["시끌시끌", "e17"]),
    (56, &["otl", "e18"]),
    (57, &["dice", "e19"]),
    (58, &[]),
    (59, &[]),
    (60, &[]),
    (61, &[]),
    (62, &[]),
    (63, &[]),
    (64, &["e20"]),
    (65, &[]),
    (66, &[]),
    (67, &["e21"]),
    (68, &["e22"]),
    (69, &["e23"]),
    (70, &["e24"]),
    (71, &["e25"]),
    (72, &["e26"]),
    (73, &["흠", "e27"]),
    (74, &["멍", "e28"]),
    (75, &["웁", "e29"]),
    (76, &["웩", "e30"]),
    (77, &["e31", "탈력"]),
    (78, &["e32", "공황"]),
    (79, &["e33", "위스퍼"]),
    (80, &[]),
    (81, &[]),
    (82, &[]),
    (83, &[]),
    (84, &[]),
    (85, &[]),
    (86, &[]),
];

/// The first of the six die faces: `/dice` shows one of them, picked by the client.
const DICE: u8 = 58;

/// The emotion list's entries in order, by ET_* number, each with its label (a message number): the order of
/// `EMOTION_ORDERLIST` and the `InsertEmotionListTable` calls in data.grf's
/// `data\luafiles514\lua files\emotion\emotionlist.lub` (compiled Lua needing the official client, so copied here).
pub fn list() -> Vec<(u8, usize)> {
    let runs: [(&[u8], usize); 7] = [
        (&[0, 1, 2, 3, 14, 4, 5, 6, 7, 8, 9], 544),
        (&[11, 10, 12], 1501),
        (&[15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33], 555),
        (&[36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47], 772),
        (&[52, 53, 54, 55, 56, 57], 945),
        (&[65, 68, 69], 1504),
        (&[71, 72, 73, 74, 75, 76, 77, 78, 79, 80], 1508),
    ];
    runs.iter().flat_map(|(kinds, first)| kinds.iter().enumerate().map(move |(n, &kind)| (kind, first + n))).collect()
}

/// How long an emotion stays when its sprite doesn't say.
pub const SHOWN_MS: f32 = 2500.0;

/// The least time between two emotions the client sends; one asked for sooner is dropped without a word.
const GAP: std::time::Duration = std::time::Duration::from_millis(2500);

// ponytail: the game also holds emotions until its own one has played (or the server refused it); the time alone
// stands in, since a hold the client misses clearing would stop every emotion after it.
/// Whether an emotion may go out at `now`, the last one having gone at `last`.
pub fn may_send(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) > GAP)
}

/// The sprite action of an emotion, by its ET_* number.
pub fn sprite_action(kind: u8) -> Option<usize> {
    EMOTIONS.get(usize::from(kind)).map(|(action, _)| *action).filter(|&action| action < 1000)
}

/// The emotion a chat command asks for, if it is one: by the line's first word, the words after it dropped (the caller
/// lower-cases that word, so an alias holding a capital letter never matches, as in the game). The word is an emotion's
/// message line (`/ho`, the list's ones and the die's and the first antenna's) or one of the aliases.
pub fn by_command(text: &str, messages: &[String]) -> Option<u8> {
    let word = text.split(' ').next()?;
    let alias = word.strip_prefix('/')?;
    let message_line = |&(_, message): &(u8, usize)| messages.get(message).is_some_and(|line| line.trim() == word);
    (list().into_iter().chain([(DICE, 951), (70, 1507)]).find(message_line).map(|(kind, _)| kind))
        .or_else(|| EMOTIONS.iter().position(|(_, aliases)| aliases.contains(&alias)).map(|kind| kind as u8))
}

/// The emotion that goes out for `kind`: the die (`/dice`) shows face `roll` % 6, every other one itself.
pub fn rolled(kind: u8, roll: u32) -> u8 {
    if kind == DICE { DICE + (roll % 6) as u8 } else { kind }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_emotions_in_the_datas_order() {
        let list = list();
        assert_eq!(list.len(), 64);
        assert_eq!(&list[..5], &[(0, 544), (1, 545), (2, 546), (3, 547), (14, 548)]);
        assert_eq!(list[11..14], [(11, 1501), (10, 1502), (12, 1503)]);
        assert_eq!(list[63], (80, 1517));
        assert!(list.iter().all(|&(kind, label)| sprite_action(kind).is_some() && label > 0));
    }

    /// A message table with the given lines.
    fn messages(lines: &[(usize, &str)]) -> Vec<String> {
        let mut messages = vec![String::new(); 1600];
        for &(id, line) in lines {
            messages[id] = line.to_owned();
        }
        messages
    }

    #[test]
    fn finds_emotions_by_command() {
        let english = messages(&[(544, "/!"), (546, "/ho"), (548, "/lv2"), (951, "/dice"), (1507, "/antenna0"), (1516, "/panic")]);
        assert_eq!(by_command("/!", &english), Some(0));
        assert_eq!(by_command("/ho", &english), Some(2));
        assert_eq!(by_command("/lv2", &english), Some(14));
        assert_eq!(by_command("/dice", &english), Some(58));
        assert_eq!(by_command("/antenna0", &english), Some(70));
        assert_eq!(by_command("/panic", &english), Some(79));
        // Aliases, the same with every data set.
        assert_eq!(by_command("/delight", &english), Some(2));
        assert_eq!(by_command("/ㄳ", &english), Some(15));
        assert_eq!(by_command("/e33", &english), Some(80));
        assert_eq!(by_command("/공황", &english), Some(79));
        assert_eq!(by_command("hello", &english), None);
        assert_eq!(by_command("/", &english), None);
        // Korean data: its own words, and the English ones are no commands.
        let korean = messages(&[(546, "/기쁨"), (547, "/하트")]);
        assert_eq!(by_command("/기쁨", &korean), Some(2));
        assert_eq!(by_command("/ho", &korean), None);
        assert_eq!(by_command("/heart", &korean), Some(3));
        // The first word only: `/ho hello` is the emotion and nothing more.
        assert_eq!(by_command("/ho hello", &english), Some(2));
        assert_eq!(by_command("/delight hello", &english), Some(2));
        assert_eq!(by_command("/hoo", &english), None);
        assert_eq!(sprite_action(4), Some(5));
        assert_eq!(sprite_action(34), None);
    }

    #[test]
    fn rolls_the_die() {
        assert_eq!([0, 1, 5, 6, 11].map(|roll| rolled(DICE, roll)), [58, 59, 63, 58, 63]);
        assert_eq!(rolled(2, 3), 2);
    }

    #[test]
    fn keeps_two_and_a_half_seconds_between_emotions() {
        let start = std::time::Instant::now();
        let after = |ms: u64| start + std::time::Duration::from_millis(ms);
        assert!(may_send(None, start));
        assert!(!may_send(Some(start), after(1000)));
        assert!(!may_send(Some(start), after(2500)));
        assert!(may_send(Some(start), after(2501)));
    }
}
