//! Emoji newer than the emoji font of this Windows: they would only be an empty box.

use super::*;
use std::sync::LazyLock;

/// Joins and variants (ZWJ, VS16, the tags of a flag) have no picture of their own.
fn joiner(c: char) -> bool { matches!(c, '\u{200D}' | '\u{FE0F}' | '\u{E0000}'..) }

static MISSING: LazyLock<Vec<char>> = LazyLock::new(|| {
    let mut chars: Vec<char> = EMOJIS.iter().flat_map(|e| e.ch.chars()).filter(|c| !joiner(*c)).collect();
    chars.sort_unstable();
    chars.dedup();
    winrust_common::dwrite::missing_glyphs("Segoe UI Emoji", chars)
});

/// Can this Windows draw every part of `ch`?
pub(super) fn has(ch: &str) -> bool { !ch.contains(MISSING.as_slice()) }

#[test]
fn common_emoji_are_never_left_out() {
    // seven that Windows 10 has; also true where the font is missing, as nothing is known then
    for ch in ["🔥", "👍", "😂", "🎉", "❤\u{FE0F}", "🦀", "🚀"] { assert!(has(ch), "{ch}"); }
    assert!(joiner('\u{E0067}') && !joiner('🔥'));
}
