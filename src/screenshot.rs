//! Screenshots on Print Screen: numbered JPEGs in a ScreenShot folder next to the client, named after the server.

use std::path::{Path, PathBuf};

/// The folder, under the client's own (where it runs, by its data).
pub const FOLDER: &str = "ScreenShot";

/// The first free `<tag>screen<server><NNN>.jpg` in `folder`, NNN from 000 up. The tag is empty but for a trade's shot
/// ("[Trade_<partner>]"); in it and in the server's name, characters a file name can't hold become `_`.
// ponytail: the game counts on from one number for the whole session, tagged shots included; here each name counts up
// from 000 to its first free one.
pub fn next_path(folder: &Path, tag: &str, server: &str) -> PathBuf {
    let safe = |text: &str| -> String {
        text.chars().map(|character| if matches!(character, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { character }).collect()
    };
    let (tag, server) = (safe(tag), safe(server));
    (0..).map(|number| folder.join(format!("{tag}screen{server}{number:03}.jpg"))).find(|path| !path.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_the_shots_after_those_there() {
        let folder = std::env::temp_dir().join(format!("rustnarok-shots-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(next_path(&folder, "", "rAthena"), folder.join("screenrAthena000.jpg"));
        std::fs::write(folder.join("screenrAthena000.jpg"), b"").unwrap();
        std::fs::write(folder.join("screenrAthena001.jpg"), b"").unwrap();
        assert_eq!(next_path(&folder, "", "rAthena"), folder.join("screenrAthena002.jpg"));
        // A trade's tag goes first, numbered on its own.
        assert_eq!(next_path(&folder, "[Trade_Ann]", "rAthena"), folder.join("[Trade_Ann]screenrAthena000.jpg"));
        // Characters a file name can't hold become _.
        assert_eq!(next_path(&folder, "[Trade_a?b]", "a/b:c"), folder.join("[Trade_a_b]screena_b_c000.jpg"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
