use rust_glass::prelude::*;
use winrust_common::style as st;

/// The accent colours of macOS, as `colors.txt` writes them.
pub(crate) const ACCENTS: [(&str, &str, u32); 8] = [
    ("Синий", "Blue", 0x0A84FF),
    ("Фиолетовый", "Purple", 0xBF5AF2),
    ("Розовый", "Pink", 0xFF375F),
    ("Красный", "Red", 0xFF453A),
    ("Оранжевый", "Orange", 0xFF9F0A),
    ("Жёлтый", "Yellow", 0xFFD60A),
    ("Зелёный", "Green", 0x30D158),
    ("Графитовый", "Graphite", 0x8E8E93),
];



pub(crate) fn hex(c: u32) -> Color {
    Color::hex(c)
}

fn colors_path() -> Option<std::path::PathBuf> {
    std::env::var_os("ProgramData").map(|p| std::path::PathBuf::from(p).join("WinRust").join("colors.txt"))
}

/// The accent now in colors.txt, if one is set.
fn stored() -> Option<u32> {
    let t = colors_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    t.split(['\n', ';'])
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == "accent")
        .and_then(|(_, v)| u32::from_str_radix(v.trim(), 16).ok())
}

/// The accent in use as an index into ACCENTS: blue when unset, past the end for a colour of the user's own.
pub(crate) fn read_accent() -> usize {
    index_of(stored())
}

pub(crate) fn index_of(stored: Option<u32>) -> usize {
    stored.map_or(0, |v| ACCENTS.iter().position(|a| a.2 == v).unwrap_or(ACCENTS.len()))
}

/// The colour of `read_accent`'s index.
pub(crate) fn accent_color(i: usize) -> Color {
    static OWN: std::sync::OnceLock<u32> = std::sync::OnceLock::new(); // asked for on every frame
    hex(ACCENTS.get(i).map_or_else(|| *OWN.get_or_init(|| stored().unwrap_or(ACCENTS[0].2)), |a| a.2))
}

/// Converts an `ACCENTS` index into a Win32 COLORREF (`None` for default Blue or out-of-range).
pub(crate) fn accent_colorref(i: usize) -> Option<u32> {
    ACCENTS.get(i).filter(|_| i != 0).map(|a| st::rgb((a.2 >> 16) as u8, (a.2 >> 8) as u8, a.2 as u8))
}

/// Sets the accent colour (slot 4) through winrust_common::style, preserving other colours and broadcasting a repaint.
pub(crate) fn write_accent(i: usize) {
    let _ = st::try_set_custom_color(4, accent_colorref(i));
}

/// The accents as a row of round swatches; a click picks one.
pub(crate) fn swatches(ui: &mut Ui, accent: &mut usize) {
    for (i, (ru, en, c)) in ACCENTS.iter().enumerate() {
        let r = ui.allocate_response(vec2(30.0, 30.0), Sense::Click);
        if r.clicked() {
            *accent = i;
        }
        let col = hex(*c);
        let mut p = ui.painter();
        p.fill(r.rect.shrink(3.0), Corner::Capsule, col);
        if i == *accent {
            p.stroke(r.rect, Corner::Capsule, 2.0, Color::WHITE.alpha(0.9));
            p.icon(r.rect.center(), 14.0, Icon::Check, Color::WHITE);
        }
        r.on_hover_text(ui, winrust_common::tables::extra(en, t!(*ru, *en)));
    }
}

/// Oxid's ring, as RGBA.
pub(crate) fn logo() -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(include_bytes!("../oxid.png")).ok()?.to_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
}

/// The desktop wallpaper, scaled down, as RGBA: the glass of this window bends it.
pub(crate) fn wallpaper() -> Option<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SystemParametersInfoW};
    if std::env::var_os("OXID_PLAIN").is_some() {
        return None; // for screenshots: the gradient instead of somebody's wallpaper
    }
    let mut buf = [0u16; 520];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as _, 0) };
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let mut path = String::from_utf16_lossy(&buf[..n]);
    if path.is_empty() || !std::path::Path::new(&path).is_file() {
        // the copy Windows keeps of the current wallpaper
        path = std::env::var("APPDATA").ok()? + r"\Microsoft\Windows\Themes\TranscodedWallpaper";
    }
    let bytes = std::fs::read(&path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let img = img.resize(1600, 1600, image::imageops::FilterType::Triangle).to_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
}

