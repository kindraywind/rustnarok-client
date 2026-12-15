//! Screenshots on Print Screen: numbered JPEGs in a ScreenShot folder next to the client, named after the server, each
//! with the date and time written in its bottom-left corner.

use std::path::{Path, PathBuf};

use image::RgbaImage;

/// The folder, under the client's own (where it runs, by its data).
pub const FOLDER: &str = "ScreenShot";

/// The next `<tag>screen<server><NNN>.jpg` in `folder`: one count for the whole session (`number`, from 000), stepped
/// on past names already taken. The tag is empty but for a trade's shot ("[Trade_<partner>]"); in it and in the
/// server's name, characters a file name can't hold become `_`.
pub fn next_path(folder: &Path, tag: &str, server: &str, number: &mut u32) -> PathBuf {
    let safe = |text: &str| -> String {
        text.chars().map(|character| if matches!(character, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { character }).collect()
    };
    let (tag, server) = (safe(tag), safe(server));
    loop {
        let path = folder.join(format!("{tag}screen{server}{:03}.jpg", *number));
        *number += 1;
        if !path.exists() {
            return path;
        }
    }
}

const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// The line written on a shot taken at `unix` local time (`offset` seconds east of UTC):
/// "year/month/day/weekday  hour: minute: second". Where the service type (langtype) is 0, five spaces and the
/// character's id follow, each digit written as a letter (0 R … 9 W, leading zeros left out; an id of ten digits gives
/// no letters); there, a character id of 0 writes no line at all.
pub fn stamp(unix: i64, offset: i64, langtype: u8, character: u32) -> String {
    if langtype == 0 && character == 0 {
        return String::new();
    }
    let [year, month, day, hour, minute, second] = crate::char_select::local_date(unix, offset);
    let weekday = WEEKDAYS[((unix + offset).div_euclid(86_400) + 4).rem_euclid(7) as usize];
    let date = format!("{year}/{month:02}/{day:02}/{weekday}  {hour:02}: {minute:02}: {second:02}");
    if langtype != 0 {
        return date;
    }
    let code: String = if character < 1_000_000_000 {
        character.to_string().bytes().map(|digit| b"ROHUTNASEW"[usize::from(digit - b'0')] as char).collect()
    } else {
        String::new()
    };
    format!("{date}     {code}")
}

/// The stamp's text (`black` and `white`, the same line rendered in each) written onto `shot` at its bottom left: black
/// a pixel left, right, up and down of (4, h − 16), then white there.
pub fn stamp_onto(shot: &mut RgbaImage, black: &RgbaImage, white: &RgbaImage) {
    let top = i64::from(shot.height()) - 16;
    for (x, y) in [(5, top), (3, top), (4, top + 1), (4, top - 1)] {
        image::imageops::overlay(shot, black, x, y);
    }
    image::imageops::overlay(shot, white, 4, top);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_the_shots_on_from_one_count() {
        let folder = std::env::temp_dir().join(format!("rustnarok-shots-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut number = 0;
        assert_eq!(next_path(&folder, "", "rAthena", &mut number), folder.join("screenrAthena000.jpg"));
        // Names already taken are stepped over; the count goes on past them.
        std::fs::write(folder.join("screenrAthena001.jpg"), b"").unwrap();
        std::fs::write(folder.join("screenrAthena002.jpg"), b"").unwrap();
        assert_eq!(next_path(&folder, "", "rAthena", &mut number), folder.join("screenrAthena003.jpg"));
        assert_eq!(number, 4);
        // A trade's tag goes first, on the same count.
        assert_eq!(next_path(&folder, "[Trade_Ann]", "rAthena", &mut number), folder.join("[Trade_Ann]screenrAthena004.jpg"));
        // Characters a file name can't hold become _.
        assert_eq!(next_path(&folder, "[Trade_a?b]", "a/b:c", &mut number), folder.join("[Trade_a_b]screena_b_c005.jpg"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn stamps_the_date_and_the_coded_character() {
        // 2026-12-15 (a Tuesday) 14:05:09 UTC, shown 7 hours east.
        let unix = 1_797_343_509;
        assert_eq!(stamp(unix, 7 * 3600, 1, 150017), "2026/12/15/Tuesday  21: 05: 09");
        assert_eq!(stamp(unix, 0, 0, 150017), "2026/12/15/Tuesday  14: 05: 09     ONRROS");
        assert_eq!(stamp(unix, 0, 0, 234_567_890), "2026/12/15/Tuesday  14: 05: 09     HUTNASEWR");
        assert_eq!(stamp(unix, 0, 0, 4_000_000_000), "2026/12/15/Tuesday  14: 05: 09     ");
        assert_eq!(stamp(unix, 0, 0, 0), "", "no character, no line");
        assert_eq!(stamp(unix, 0, 5, 0), "2026/12/15/Tuesday  14: 05: 09");
        // Midnight on the Sunday before; and 23:59:59 on Saturday, an hour west of it.
        assert_eq!(stamp(1_797_120_000, 0, 1, 1), "2026/12/13/Sunday  00: 00: 00");
        assert_eq!(stamp(1_797_120_000, -3600, 1, 1), "2026/12/12/Saturday  23: 00: 00");
    }

    #[test]
    fn writes_the_stamp_white_over_a_black_edge() {
        let mut shot = RgbaImage::from_pixel(20, 40, image::Rgba([0, 0, 255, 255]));
        let black = RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        stamp_onto(&mut shot, &black, &white);
        assert_eq!(shot.get_pixel(4, 24).0, [255, 255, 255, 255]);
        for (x, y) in [(5, 24), (3, 24), (4, 25), (4, 23)] {
            assert_eq!(shot.get_pixel(x, y).0, [0, 0, 0, 255], "({x}, {y})");
        }
        assert_eq!(shot.get_pixel(3, 23).0, [0, 0, 255, 255], "corners stay");
    }
}
