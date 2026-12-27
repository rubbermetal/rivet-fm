//! Looks for words inside a file. Every word has to be in it, whatever the capitals; words in quotes belong together: "feed water" pump.
//! Text is read a piece at a time, so the size of a file does not matter; documents.rs reads PDF, Word and Excel. Pictures and programs are passed over.
use crate::documents;
use memchr::memmem::Finder;
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::Path;

const PIECE: usize = 1 << 20;
const MOST_WIDE: u64 = 64 << 20; // UTF-16 is read as a whole

/// What to look for: `feed "hot water"` -> feed, hot water. In lower case.
pub fn words(text: &str) -> Vec<String> {
    let mut words = vec![];
    for (i, part) in text.to_lowercase().split('"').enumerate() {
        // Between quotes, also when the second one is still to be typed.
        if i % 2 == 1 { if !part.trim().is_empty() { words.push(part.to_string()); } }
        else { words.extend(part.split_whitespace().map(String::from)); }
    }
    words
}

/// Where the words are: "12: the line around the first of them". None when one is missing, `stop` says so or it is not text.
pub fn find(path: &Path, words: &[String], stop: &dyn Fn() -> bool) -> Option<String> {
    // A pipe would keep us waiting, and what a link leads to is found by itself.
    if words.is_empty() || !path.symlink_metadata().ok()?.is_file() { return None; }
    let mut file = File::open(path).ok()?;
    let mut start = vec![];
    file.by_ref().take(8192).read_to_end(&mut start).ok()?;
    if let Some(low_first) = match start[..] { [0xff, 0xfe, ..] => Some(true), [0xfe, 0xff, ..] => Some(false), _ => None } {
        let wide = fs::read(path).ok().filter(|w| w.len() as u64 <= MOST_WIDE)?;
        let units: Vec<u16> = wide[2..].as_chunks::<2>().0.iter().map(|b| if low_first { u16::from_le_bytes(*b) } else { u16::from_be_bytes(*b) }).collect();
        return look(Cursor::new(String::from_utf16_lossy(&units)), words, PIECE, stop);
    }
    if documents::is_one(path, &start) { return documents::ask(path, words, stop); }
    if start.contains(&0) { return None; }
    look(Cursor::new(start).chain(file), words, PIECE, stop)
}

/// Lower case with the lines where they were.
fn lower(piece: &[u8], plain: bool) -> Vec<u8> {
    if plain { return piece.to_ascii_lowercase(); }
    match std::str::from_utf8(piece) {
        Ok(text) => text.to_lowercase().into_bytes(),
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(piece).to_lowercase().into_bytes(), // a letter was cut in two
        Err(_) => piece.iter().map(|b| *b as char).collect::<String>().to_lowercase().into_bytes(), // an old text in Latin-1
    }
}

pub fn look(mut from: impl Read, words: &[String], size: usize, stop: &dyn Fn() -> bool) -> Option<String> {
    let finders: Vec<Finder> = words.iter().map(|w| Finder::new(w.as_bytes())).collect();
    let plain = words.iter().all(|w| w.is_ascii());
    let keep = words.iter().map(String::len).max()?;
    let mut seen = vec![false; words.len()];
    let (mut line, mut first): (usize, Option<String>) = (1, None);
    let mut piece: Vec<u8> = vec![];
    loop {
        if stop() { return None; }
        let had = piece.len();
        let ended = match from.by_ref().take(size as u64).read_to_end(&mut piece) { Ok(n) => n < size, Err(e) if e.kind() == io::ErrorKind::Interrupted => false, Err(_) => return None };
        // Whole lines, unless one is longer than a piece.
        let end = if ended { piece.len() } else { piece[had..].iter().rposition(|b| *b == b'\n').map_or(piece.len(), |i| had + i + 1) };
        let whole = ended || end < piece.len() || piece.ends_with(b"\n");
        let low = lower(&piece[..end], plain);
        for (seen, finder) in seen.iter_mut().zip(&finders) { *seen = *seen || finder.find(&low).is_some(); }
        // The best line has all of the words; the first one with the first word has to do when there is none.
        for at in finders[0].find_iter(&low) {
            let from = memchr::memrchr(b'\n', &low[..at]).map_or(0, |i| i + 1);
            let to = memchr::memchr(b'\n', &low[at..]).map_or(low.len(), |i| at + i);
            let all = finders.iter().all(|f| f.find(&low[from..to]).is_some());
            if !all && first.is_some() { continue; }
            let number = memchr::memchr_iter(b'\n', &low[..from]).count();
            let text = around(piece[..end].split(|b| *b == b'\n').nth(number).unwrap_or_default(), &words[0]);
            let hit = format!("{}: {text}", line + number);
            if all { return Some(hit); }
            first = Some(hit);
        }
        if ended { return first.filter(|_| seen.iter().all(|s| *s)); }
        line += memchr::memchr_iter(b'\n', &low).count();
        // A word may go on in the next piece of a very long line.
        let mut rest = if whole { end } else { end - keep.min(end) };
        while !whole && rest < end && piece[rest] & 0xc0 == 0x80 { rest += 1; }
        piece.drain(..rest);
    }
}

/// The part of a line around a word, short enough for the list.
fn around(line: &[u8], word: &str) -> String {
    let low = lower(line, word.is_ascii());
    let at = memchr::memmem::find(&low, word.as_bytes()).unwrap_or(0).min(line.len());
    let (from, to) = (if at > 60 { at - 40 } else { 0 }, (at + 200).min(line.len()));
    let text = match std::str::from_utf8(line) { Err(e) if e.error_len().is_some() => line[from..to].iter().map(|b| *b as char).collect(), _ => String::from_utf8_lossy(&line[from..to]).into_owned() };
    let text: String = text.trim_matches('\u{fffd}').split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect();
    format!("{}{text}{}", if from > 0 { "…" } else { "" }, if to < line.len() { "…" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(text: &[u8], search: &str) -> Option<String> {
        let all = look(text, &words(search), PIECE, &|| false);
        // The size of the pieces makes no difference to whether it is found.
        for size in [1, 2, 3, 7, 64] { assert_eq!(look(text, &words(search), size, &|| false).is_some(), all.is_some(), "{search} {size}"); }
        all
    }

    #[test]
    fn what_to_look_for() {
        assert_eq!(words(" Feed  \"Hot Water\" x"), ["feed", "hot water", "x"]);
        assert_eq!(words("\"hot wa"), ["hot wa"]);
        assert!(words(" \"\" \" ").is_empty());
    }

    #[test]
    fn lines() {
        let text = b"one\nTwo pumps\r\nthree\n\tthe feed pump  is on\nfour";
        assert_eq!(hit(text, "pump").unwrap(), "2: Two pumps");
        assert_eq!(hit(text, "pump feed").unwrap(), "4: the feed pump is on");
        assert_eq!(hit(text, "pump FOUR").unwrap(), "2: Two pumps");
        assert_eq!(hit(text, "\"feed pump\"").unwrap(), "4: the feed pump is on");
        assert_eq!(hit(text, "\"pump feed\""), None);
        assert_eq!(hit(text, "pump five"), None);
        assert_eq!(hit(b"", "a"), None);
    }

    #[test]
    fn other_letters() {
        assert_eq!(hit("Grün\nKÄLTE über".as_bytes(), "kälte ÜBER").unwrap(), "2: KÄLTE über");
        assert_eq!(hit(b"x\nK\xc4LTE", "k\u{e4}lte").unwrap(), "2: KÄLTE");
        assert_eq!(hit(b"x\nK\xc4LTE pump", "pump").unwrap(), "2: KÄLTE pump");
    }

    #[test]
    fn a_very_long_line() {
        let text = format!("a\n{} needle {}\nend", "é ".repeat(3000), "y".repeat(5000));
        let hit = hit(text.as_bytes(), "needle").unwrap();
        assert!(hit.starts_with("2: …") && hit.contains("é needle yyy") && hit.ends_with('…') && hit.len() < 400, "{hit}");
    }

    #[test]
    fn kinds_of_files() {
        let dir = std::env::temp_dir().join(format!("rivet-contents-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let wide = |le: bool| [0xfeffu16].into_iter().chain("a\nSupply Fan 1".encode_utf16()).flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() }).collect::<Vec<u8>>();
        fs::write(dir.join("le"), wide(true)).unwrap();
        fs::write(dir.join("be"), wide(false)).unwrap();
        fs::write(dir.join("program"), b"\x7fELF\0\0 supply fan").unwrap();
        std::os::unix::fs::symlink(dir.join("le"), dir.join("link")).unwrap();
        let look = |n: &str| find(&dir.join(n), &words("\"supply fan\""), &|| false);
        assert_eq!(look("le").unwrap(), "2: Supply Fan 1");
        assert_eq!(look("be").unwrap(), "2: Supply Fan 1");
        assert!(look("program").is_none() && look("link").is_none() && look("gone").is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
