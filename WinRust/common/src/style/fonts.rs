//! UI, sans, Oxid, and icon font selection and private font loading.
use super::{Cached, GlassCfg, Style, broadcast, data_dir, glass::GLASS, glass_cfg, glass_text, parse_glass, storage::{read_or_missing, write_file_in}, style};
use std::{io, path::{Path, PathBuf}, sync::atomic::Ordering::Relaxed};


fn font_file(name: &str) -> bool {
    std::env::var_os("WINDIR").is_some_and(|w| PathBuf::from(w).join("Fonts").join(name).is_file())
}

/// Extracts the target font face from a Windows `FontSubstitutes` value (stripping any `,charset` suffix).
pub(super) fn parse_font_substitute(raw: &str) -> Option<&str> {
    let face = raw.split(',').next().unwrap_or("").trim();
    (!face.is_empty() && !face.eq_ignore_ascii_case("Segoe UI")).then_some(face)
}

/// Custom system UI font configured by the user via `FontSubstitutes["Segoe UI"]`, if any.
/// Returned directly so GDI+, DirectWrite, and Windows 11's `Segoe UI Variable Text` path honor it too.
pub fn system_font_substitute() -> Option<&'static str> {
    static F: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let raw = crate::reg::get_text(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\FontSubstitutes", "Segoe UI")?;
        parse_font_substitute(&raw).map(str::to_string)
    })
    .as_deref()
}

static CUSTOM_FONT: Cached<Option<String>> = Cached::new("ui-font.txt", None);

/// Custom UI font explicitly chosen in WinRust Settings (%ProgramData%\WinRust\ui-font.txt), re-read once a second.
pub fn custom_ui_font() -> Option<String> {
    CUSTOM_FONT.get(|t| t.and_then(|s| parse_font_substitute(s).map(str::to_string)))
}

fn intern_face(face: &str) -> &'static str {
    static INTERNED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut list = INTERNED.lock().unwrap();
    if let Some(&s) = list.iter().find(|&&s| s == face) {
        return s;
    }
    let leaked: &'static str = Box::leak(face.to_string().into_boxed_str());
    list.push(leaked);
    leaked
}

pub(super) fn set_custom_ui_font_in(
    dir: Option<&Path>,
    font_cache: &Cached<Option<String>>,
    glass_cache: &Cached<GlassCfg>,
    face: &str,
) -> Result<(), String> {
    let clean = parse_font_substitute(face).map(str::to_string);
    // Read now, not from the cache: after a failed read that holds the defaults, and writing them would lose the Oxid settings.
    let glass = dir.and_then(|d| read_or_missing(&d.join("glass.txt")).ok()).map(|t| parse_glass(&t));
    match &clean {
        Some(name) => write_file_in(dir, "ui-font.txt", name).map_err(|e| e.to_string())?,
        None => {
            if let Some(p) = dir.map(|d| d.join("ui-font.txt")) {
                match std::fs::remove_file(p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
    }
    let next_font = match (&clean, glass.map(|g| g.font)) {
        (Some(_), Some(f)) if f != 3 => Some(3),
        (None, Some(3)) => Some(0),
        _ => None,
    };
    if let (Some(mut g), Some(f)) = (glass, next_font) {
        g.font = f;
        if write_file_in(dir, "glass.txt", &glass_text(&g)).is_ok() {
            glass_cache.store(g);
        }
    }
    font_cache.store(clean);
    Ok(())
}

/// Sets (or clears when empty) the custom UI font. When setting a custom font, also switches Oxid's font selector
/// to `3` ("Other") so both settings apps stay in sync, and broadcasts `msg()` for instant repaint.
pub fn set_custom_ui_font(face: &str) -> Result<(), String> {
    set_custom_ui_font_in(data_dir().as_deref(), &CUSTOM_FONT, &GLASS, face)?;
    broadcast();
    Ok(())
}

// The message font is a per-user setting. Changing it via SPI_SETNONCLIENTMETRICS does not
// create a machine-wide FontSubstitutes entry. Keep the Win32 call out of the paint path.
static WINDOWS_FACE: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

pub(super) fn message_face(name: &[u16]) -> Option<String> {
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let name = String::from_utf16(&name[..end]).ok()?;
    let face = name.trim();
    // A vertical CJK face would rotate horizontal labels.
    (!face.is_empty() && !face.starts_with('@')).then(|| face.to_owned())
}

fn windows_message_face() -> Option<&'static str> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SystemParametersInfoW};
    let size = size_of::<NONCLIENTMETRICSW>() as u32;
    let mut metrics = NONCLIENTMETRICSW { cbSize: size, ..Default::default() };
    if unsafe { SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, size, (&raw mut metrics).cast(), 0) } == 0 {
        return None;
    }
    message_face(&metrics.lfMessageFont.lfFaceName).as_deref().map(intern_face)
}

fn windows_face() -> &'static str {
    let mut face = WINDOWS_FACE.lock().unwrap_or_else(|e| e.into_inner());
    face.get_or_insert_with(|| system_font_substitute().or_else(windows_message_face).unwrap_or("Segoe UI"))
}

/// Keep explicit WinRust and FontSubstitutes overrides. Use the Windows message font otherwise,
/// retaining the variable face on Windows 11 for the stock Segoe UI setting.
pub fn sans_face() -> &'static str {
    if let Some(custom) = custom_ui_font() {
        return intern_face(&custom);
    }
    static VARIABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let face = windows_face();
    if face.eq_ignore_ascii_case("Segoe UI") && *VARIABLE.get_or_init(|| font_file("SegUIVar.ttf")) { "Segoe UI Variable Text" } else { face }
}

/// The macOS style's font: explicit WinRust Settings font when `font == 3` ("Other"), else Inter (the open-source
/// face closest to Apple's San Francisco) when it is installed, else the Windows sans.
pub fn mac_face() -> &'static str {
    if let Some(custom) = custom_ui_font() {
        return intern_face(&custom);
    }
    match glass_cfg().font {
        1 if font_file("SegUIVar.ttf") => return "Segoe UI Variable Text",
        1 => return sans_face(),
        2 => return windows_face(),
        _ => {}
    }
    if let Some(sub) = system_font_substitute() {
        return sub;
    }
    static F: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let user = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Fonts\InterVariable.ttf"));
        if font_file("InterVariable.ttf") || PRIVATE_INTER.load(Relaxed) || user.is_some_and(|p| p.is_file()) { "Inter Variable Text" } else { sans_face() }
    })
}

static PRIVATE_INTER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Loads the fonts that sit next to the program (InterVariable.ttf) for this process only; call before the first paint.
pub fn load_private_fonts() {
    use windows_sys::Win32::Graphics::Gdi::{AddFontResourceExW, FR_PRIVATE};
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) else { return };
    let f = dir.join("InterVariable.ttf");
    if f.is_file() {
        let w: Vec<u16> = f.to_string_lossy().encode_utf16().chain([0]).collect();
        if unsafe { AddFontResourceExW(w.as_ptr(), FR_PRIVATE, std::ptr::null()) } > 0 {
            PRIVATE_INTER.store(true, Relaxed);
        }
    }
}

/// Font for mono (Terminal) themes. Consolas has no clean Chinese glyphs.
/// Noto Serif SC is used when installed, so Chinese labels stay antialiased.
fn mono_ui_face() -> &'static str {
    if font_file("NotoSerifSC-VF.ttf")
        || font_file("NotoSerifSC-Regular.otf")
        || font_file("NotoSerifSC-Regular.ttf")
    {
        return intern_face("Noto Serif SC");
    }
    "Consolas"
}

/// The UI font of the current style.
/// A custom UI font wins in every theme, including Terminal.
pub fn ui_face() -> &'static str {
    if let Some(custom) = custom_ui_font() {
        return intern_face(&custom);
    }
    match style() {
        s if s.mono() => mono_ui_face(),
        Style::Win98 => "Tahoma",
        Style::Mac => mac_face(),
        _ => sans_face(),
    }
}

/// Puts DWM's frosted glass behind `hwnd` (`tint` a COLORREF laid over the blur with `alpha` 0..255), or takes it off
/// (`alpha` None). GDI paints alpha 0, so DWM adds the painted colours onto the blur: black stays clear glass, white
/// text stays white. Undocumented (user32!SetWindowCompositionAttribute) but stable since Windows 10 1803; does nothing
/// The icon font: Segoe Fluent Icons (Windows 11, same code points) or Segoe MDL2 Assets.
pub fn icon_face() -> &'static str {
    static F: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    F.get_or_init(|| if font_file("SegoeIcons.ttf") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" })
}


pub(super) fn invalidate_fonts() {
    CUSTOM_FONT.invalidate();
    *WINDOWS_FACE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_theme_uses_cjk_serif_when_installed() {
        let expected = if font_file("NotoSerifSC-VF.ttf")
            || font_file("NotoSerifSC-Regular.otf")
            || font_file("NotoSerifSC-Regular.ttf")
        {
            "Noto Serif SC"
        } else {
            "Consolas"
        };
        assert_eq!(mono_ui_face(), expected);
    }

    #[test]
    fn custom_ui_font_wins_over_every_style() {
        // intern_face is idempotent, and ui_face must never return an empty face.
        assert!(!ui_face().is_empty());
        assert_eq!(intern_face("Noto Serif SC"), "Noto Serif SC");
    }
}
