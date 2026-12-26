//! The emoji used last, kept in `topbar-emoji.txt` (one per line, the last one first) for the next start of the bar.

use super::*;

const FIRST: [&str; 7] = ["🔥", "👍", "😂", "🎉", "❤️", "🦀", "🚀"]; // nothing used yet

fn file() -> std::path::PathBuf { crate::appdata_file("topbar-emoji.txt") }

/// The lines of `text` that are emoji of ours, each once.
fn parse(text: &str) -> Vec<&'static str> {
    let mut list = Vec::new();
    for ch in text.lines().filter_map(|l| EMOJIS.iter().find(|e| e.ch == l.trim())).map(|e| e.ch) {
        if list.len() < MRU_CAP && !list.contains(&ch) { list.push(ch); }
    }
    list
}

pub(super) fn load() -> Vec<&'static str> {
    let list = std::fs::read_to_string(file()).map(|t| parse(&t)).unwrap_or_default();
    if list.is_empty() { FIRST.to_vec() } else { list }
}

pub(super) fn save(list: &[&str]) {
    let _ = winrust_common::style::write_atomic_bytes(&file(), list.join("\n").as_bytes()); // never half a list
}

#[test]
fn saved_emoji_come_back_in_their_order() {
    let mut used = FIRST.to_vec();
    push_mru(&mut used, "🍕");
    assert_eq!(parse(&used.join("\n")), used);
    assert_eq!(parse("🍕\r\nnot an emoji\r\n\r\n🍕\r\n🚀"), ["🍕", "🚀"]);
    assert!(parse("").is_empty());
    let many: Vec<_> = EMOJIS.iter().map(|e| e.ch).collect();
    assert_eq!(parse(&many.join("\n")), many[..MRU_CAP]);
}
