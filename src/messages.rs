//! The client's numbered UI and system messages (data\msgstringtable.csv, or a translation's msgstringtable.txt).

use std::fmt::Display;
use std::io;

use crate::grf::Grf;

const TABLE: &str = "data\\msgstringtable.csv";
const PLAIN_TABLE: &str = "data\\msgstringtable.txt";

/// Message ID 106: the inventory window's title.
pub const INVENTORY: usize = 106;
/// "%s %d 개 획득": an item was picked up.
pub const GOT_ITEM: usize = 153;
/// "%s : %d 개": an item and how many.
pub const ITEM_AMOUNT: usize = 183;
/// "%s [%d Option] : %d Quantity": an identified item with random options, how many, and how many of it.
pub const ITEM_OPTIONS_AMOUNT: usize = 2551;
/// "%s [%d Option]": an identified item with random options, and how many it has.
pub const ITEM_OPTIONS: usize = 2600;
/// Picking up failed: too heavy, or anything else.
pub const CANT_CARRY_WEIGHT: usize = 52;
pub const CANT_CARRY: usize = 53;

/// Messages by ID, the line number. In the csv each line holds a base64 key name and base64 UTF-8 text.
pub fn load(grf: &Grf) -> io::Result<Vec<String>> {
    tables(grf.read(PLAIN_TABLE).ok(), grf.read(TABLE), crate::net::data_codepage())
}

/// The csv is the table, as the game reads only that. A translation's older plain table (one message a line, each
/// ending in #) takes its place only when the csv is the Korean original, or missing: a server that ships a translated
/// csv often leaves a stale plain table beside it, shorter and worded differently.
fn tables(plain_table: Option<Vec<u8>>, csv: io::Result<Vec<u8>>, codepage: &'static encoding_rs::Encoding) -> io::Result<Vec<String>> {
    let csv = csv.and_then(|bytes| {
        let table = std::str::from_utf8(&bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok(table
            .lines()
            .map(|line| {
                let text = line.split_once(',').map_or("", |(_, text)| text);
                base64(text).and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default()
            })
            .collect::<Vec<String>>())
    });
    let translated = csv.as_ref().is_ok_and(|table| !korean(table));
    match plain_table {
        Some(bytes) if !translated => Ok(plain(&bytes, codepage)),
        _ => csv,
    }
}

/// The table is the Korean original: most of its lines hold Hangul.
// ponytail: a csv translated less than halfway counts as Korean and loses to the plain table; merge per line if one is.
fn korean(table: &[String]) -> bool {
    table.iter().filter(|line| line.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))).count() * 2 > table.len()
}

/// Messages from msgstringtable.txt: lines in the data's code page, each ending in `#`.
fn plain(bytes: &[u8], codepage: &'static encoding_rs::Encoding) -> Vec<String> {
    let text = codepage.decode_without_bom_handling(bytes).0;
    text.lines().map(|line| line.trim_end_matches('\r').trim_end_matches('#').to_owned()).collect()
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let digits: Vec<u8> = text.trim_end().bytes().take_while(|&byte| byte != b'=').map(digit).collect::<Option<_>>()?;
    // Each group of n digits (n = 2..4) carries n - 1 bytes.
    Some(
        digits
            .chunks(4)
            .flat_map(|chunk| {
                let bits = chunk.iter().fold(0u32, |bits, &digit| bits << 6 | u32::from(digit)) << (6 * (4 - chunk.len()));
                bits.to_be_bytes()[1..chunk.len()].to_vec()
            })
            .collect(),
    )
}

/// Fills a message's printf-style placeholders (`%s`, `%d`, `%3d`, `%02d`, ...) with `args` in order.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut filled = String::new();
    let mut args = args.iter();
    let mut chars = template.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '%' {
            filled.push(character);
            continue;
        }
        let mut width = String::new();
        while let Some(digit) = chars.next_if(char::is_ascii_digit) {
            width.push(digit);
        }
        let pad: usize = width.parse().unwrap_or(0);
        match chars.next() {
            // "%02d": a number padded with zeros after its sign, as printf does.
            Some('d' | 'u' | 'i') if width.starts_with('0') => {
                let value = args.next().map(ToString::to_string).unwrap_or_default();
                let (sign, digits) = value.split_at(usize::from(value.starts_with('-')));
                filled.push_str(&format!("{sign}{digits:0>zeros$}", zeros = pad.saturating_sub(sign.len())));
            }
            Some('s' | 'd' | 'u' | 'i') => {
                let value = args.next().map(ToString::to_string).unwrap_or_default();
                filled.push_str(&format!("{value:>pad$}"));
            }
            Some('%') => filled.push('%'),
            other => {
                filled.push('%');
                filled.push_str(&width);
                filled.extend(other);
            }
        }
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_base64() {
        assert_eq!(base64("TVNJX0lURU0=").unwrap(), b"MSI_ITEM");
        assert_eq!(base64("YWI=").unwrap(), b"ab");
        assert_eq!(base64("YQ==").unwrap(), b"a");
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(fill("%s : %d 개", &[&"젤로피", &3]), "젤로피 : 3 개");
        assert_eq!(fill("Weight : %3d / %3d", &[&7, &1200]), "Weight :   7 / 1200");
        assert_eq!(fill("100%%", &[]), "100%");
        // A leading 0 pads numbers with zeros (after a minus); a plain width pads with spaces.
        assert_eq!(fill("Deletable on: %02d/%02d", &[&11, &1]), "Deletable on: 11/01");
        assert_eq!(fill("%02d:%02d:%02d", &[&17, &22, &4]), "17:22:04");
        assert_eq!(fill("%04d|%02d|%2d/%2d", &[&-5, &123, &3, &1]), "-005|123| 3/ 1");
    }

    #[test]
    fn reads_a_plain_table_in_its_code_page() {
        // A Thai client's msgstringtable.txt: "ยอมรับ#" then "ID#".
        let table = [0xC2, 0xCD, 0xC1, 0xC3, 0xD1, 0xBA, b'#', b'\r', b'\n', b'I', b'D', b'#'];
        assert_eq!(plain(&table, encoding_rs::WINDOWS_874), ["ยอมรับ", "ID"]);
    }

    #[test]
    fn the_plain_table_stands_in_only_for_a_korean_or_missing_csv() {
        // The plain table says "ยอมรับ#"; a translated csv has "MSI_A,จำไอดี", the original "MSI_A,아이디 저장".
        let thai = vec![0xC2, 0xCD, 0xC1, 0xC3, 0xD1, 0xBA, b'#', b'\n'];
        let translated = || Ok(b"TVNJX0E=,4LiI4Liz4LmE4Lit4LiU4Li1\n".to_vec());
        let original = || Ok(b"TVNJX0E=,7JWE7J2065SUIOyggOyepQ==\n".to_vec());
        let cp874 = encoding_rs::WINDOWS_874;
        assert_eq!(tables(Some(thai.clone()), translated(), cp874).unwrap(), ["จำไอดี"]);
        assert_eq!(tables(Some(thai.clone()), original(), cp874).unwrap(), ["ยอมรับ"]);
        assert_eq!(tables(Some(thai), Err(io::ErrorKind::NotFound.into()), cp874).unwrap(), ["ยอมรับ"]);
        assert_eq!(tables(None, original(), cp874).unwrap(), ["아이디 저장"]);
        assert!(tables(None, Err(io::ErrorKind::NotFound.into()), cp874).is_err());
    }

    /// Needs the official data.grf, at `RUSTNAROK_CLIENT_GRF` or `./data.grf`.
    #[test]
    fn reads_the_client_messages() {
        let Some(grf) = Grf::for_tests() else { return };
        let messages = load(&grf).unwrap();
        assert_eq!(messages[INVENTORY], "소지아이템");
        assert_eq!(messages[ITEM_AMOUNT], "%s : %d 개");
    }
}
