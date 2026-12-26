//! Saved look templates (themes.txt), shareable look codes, and bar settings reset.
use super::{
    AutoHide, Corners, Style, bar_opacity, broadcast, clear_tray_all, colors_text, parse_colors, read_colors, read_file,
    save_colors, set_align_left, set_alttab_per_monitor, set_autohide_mode, set_bar_opacity, style, windows_looks,
    set_bar_size, set_floating, set_icon_size, reset_side, set_start_left, set_style, try_set_corners, write_file,
};

/// A saved look (a "template"): the style, the user's colours and the bar's opacity. One per line of
/// %ProgramData%\WinRust\themes.txt: `name<TAB>style<TAB>opacity<TAB>bg=RRGGBB;text=RRGGBB;`.
#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub name: String,
    pub style: Style,
    pub colors: [u32; 7],
    pub opacity: u8,
}

impl Theme {
    pub(super) fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}", self.name.replace(['\t', '\r', '\n'], " "), self.style.name(), self.opacity, colors_text(&self.colors, ";"))
    }
    pub(super) fn parse(l: &str) -> Option<Theme> {
        let mut f = l.trim_end_matches('\r').splitn(4, '\t');
        let name = f.next().filter(|n| !n.trim().is_empty())?.to_string();
        let style = Style::parse(f.next()?);
        let opacity = f.next()?.trim().parse::<u8>().ok()?.min(100);
        Some(Theme { name, style, colors: parse_colors(f.next().unwrap_or("")), opacity })
    }
    /// What is on screen now.
    pub fn current(name: &str) -> Theme {
        let colors = windows_looks::active().map_or_else(read_colors, |look| look.colors);
        Theme { name: name.into(), style: style(), colors, opacity: bar_opacity() }
    }
    /// Switches every WinRust window to this look.
    pub fn apply(&self) {
        set_bar_opacity(self.opacity);
        let _ = save_colors(self.colors);
        set_style(self.style);
    }
    /// A single-line code that carries this look, for chat or Discord.
    pub fn share_code(&self) -> String {
        format!("{LOOK_CODE_PREFIX}{}", b64url_encode(self.line().as_bytes()))
    }
    /// Reads a code made by `share_code`; whitespace and text around it (such as backticks) are ignored.
    pub fn from_share_code(code: &str) -> Option<Theme> {
        let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        let start = compact.find(LOOK_CODE_PREFIX)? + LOOK_CODE_PREFIX.len();
        let data: String = compact[start..].chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '=')).collect();
        let bytes = b64url_decode(&data)?;
        Theme::parse(std::str::from_utf8(&bytes).ok()?)
    }
}

const LOOK_CODE_PREFIX: &str = "WINRUST-LOOK-1:";
const THEME_PRESETS_MARKER: &str = "# winrust-presets-v1";
const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(super) fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = ((chunk[0] as u32) << 16) | ((chunk.get(1).copied().unwrap_or(0) as u32) << 8) | chunk.get(2).copied().unwrap_or(0) as u32;
        out.push(B64URL[((n >> 18) & 63) as usize] as char);
        out.push(B64URL[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64URL[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL[(n & 63) as usize] as char);
        }
    }
    out
}

pub(super) fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'-' | b'+' => Some(62),
            b'_' | b'/' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = s.bytes().filter(|&b| b != b'=').collect();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in bytes {
        acc = ((acc << 6) | val(b)?) & 0x00FF_FFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1u32 << bits) - 1;
        }
    }
    if bits > 0 && acc != 0 {
        return None; // leftover bits must be zero padding
    }
    Some(out)
}

/// The saved templates, oldest first.
pub fn themes() -> Vec<Theme> {
    let Some(text) = read_file("themes.txt") else {
        return builtin_themes();
    };
    // (a byte order mark, left by an editor or a script, is not a part of the first name)
    let mut list: Vec<Theme> = text.trim_start_matches('\u{FEFF}').lines().filter_map(Theme::parse).collect();
    if !text.lines().any(|line| line.trim() == THEME_PRESETS_MARKER) {
        for theme in builtin_themes() {
            if !list.iter().any(|saved| saved.name == theme.name) {
                list.push(theme);
            }
        }
    }
    list
}

fn builtin_themes() -> Vec<Theme> {
    use super::{Style, rgb};
    vec![
        Theme {
            name: "WinRust - Forge".into(),
            style: Style::Ruby,
            colors: [
                rgb(25, 16, 20), rgb(77, 42, 48), rgb(45, 28, 34), rgb(62, 35, 43),
                rgb(255, 142, 92), rgb(255, 239, 230), rgb(193, 157, 151),
            ],
            opacity: 94,
        },
        Theme {
            name: "Pixel Duo".into(),
            style: Style::Terminal,
            colors: [
                rgb(9, 13, 22), rgb(30, 43, 62), rgb(17, 26, 42), rgb(29, 43, 64),
                rgb(44, 255, 164), rgb(239, 247, 255), rgb(124, 157, 179),
            ],
            opacity: 100,
        },
    ]
}

pub fn save_themes(t: &[Theme]) {
    let text = format!("{THEME_PRESETS_MARKER}\n{}", t.iter().map(|t| t.line() + "\n").collect::<String>());
    if write_file("themes.txt", &text).is_ok() && windows_looks::reload() {
        broadcast();
    }
}

/// The saved looks as text: one look per line, the same lines `themes.txt` carries — what an export writes and
/// an import reads, so a file of looks travels between machines and stays openable in an editor.
pub fn themes_text(t: &[Theme]) -> String {
    t.iter().map(|t| t.line() + "\n").collect()
}

/// The looks a text carries: every line that parses as one, in order (comments and anything else are left out).
pub fn themes_from_text(text: &str) -> Vec<Theme> {
    text.trim_start_matches('\u{FEFF}').lines().filter_map(Theme::parse).collect()
}

/// Everything the bar settings window sets, back to how a fresh install looks (the saved templates stay).
pub fn reset_all() {
    reset_side();
    set_bar_size(1);
    set_icon_size(60);
    set_autohide_mode(AutoHide::Off);
    set_floating(false);
    set_align_left(!crate::win11()); // as a fresh install on this Windows: left on 10, centered on 11
    clear_tray_all();
    set_start_left(false);
    set_alttab_per_monitor(false);
    let _ = try_set_corners(Corners::Style);
    Theme { name: String::new(), style: Style::Normal, colors: [u32::MAX; 7], opacity: 100 }.apply();
}

#[cfg(test)]
mod tests {
    use super::builtin_themes;
    use crate::style::Style;

    #[test]
    fn built_in_looks_include_forge_and_pixel_duo() {
        let themes = builtin_themes();
        assert_eq!(themes.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["WinRust - Forge", "Pixel Duo"]);
        assert_eq!(themes[1].style, Style::Terminal);
        assert_eq!(themes[1].colors[4], crate::style::rgb(44, 255, 164));
    }
}

