//! Syncs Windows `SystemUsesLightTheme` with `topbar`'s active theme so third-party tray icons
//! match the bar background without changing `AppsUseLightTheme`, and restores the original value
//! on clean exit or `--restore`.

use super::*;

const PERSONALIZE: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const KEY: &str = "SystemUsesLightTheme";
const BACKUP_NAME: &str = "topbar-system-theme.txt";

thread_local! {
    static LAST_LIGHT: Cell<Option<bool>> = const { Cell::new(None) };
}

/// True when a COLORREF (`0x00BBGGRR`) background is light enough for dark glyphs.
pub(crate) fn is_light_bg(bg: u32) -> bool {
    (bg & 255) * 299 + ((bg >> 8) & 255) * 587 + ((bg >> 16) & 255) * 114 >= 160_000
}

fn backup_file() -> PathBuf {
    appdata_file(BACKUP_NAME)
}

fn encode_backup(orig: Option<u32>) -> String {
    match orig {
        Some(v) => v.to_string(),
        None => "none".into(),
    }
}

fn decode_backup(text: &str) -> Option<Option<u32>> {
    let t = text.trim();
    if t == "none" {
        Some(None)
    } else {
        t.parse::<u32>().ok().map(Some)
    }
}

fn save_backup(orig: Option<u32>) -> bool {
    let file = backup_file();
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, encode_backup(orig)).is_ok() && std::fs::rename(&tmp, &file).is_ok()
}

pub(crate) fn broadcast_theme_change() {
    let change = crate::wide("ImmersiveColorSet");
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            change.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            200,
            null_mut(),
        );
    }
}

/// Updates `SystemUsesLightTheme` when `topbar`'s light/dark background changes, leaving
/// `AppsUseLightTheme` untouched. Saves the pre-topbar value once so exit/`--restore` can revert it.
pub(crate) fn sync() {
    if i18n::style::high_contrast() {
        return;
    }
    let light = is_light_bg(pal().bg);
    if LAST_LIGHT.get() == Some(light) {
        return;
    }
    LAST_LIGHT.set(Some(light));
    let want = light as u32;
    let current = i18n::reg::get_dword(PERSONALIZE, KEY);
    if current == Some(want) {
        return;
    }
    let created_backup = !backup_file().exists();
    if created_backup && !save_backup(current) {
        return; // do not modify Windows settings without a saved rollback value
    }
    if !i18n::reg::set_dword(PERSONALIZE, KEY, want) {
        if created_backup {
            let _ = std::fs::remove_file(backup_file());
        }
        return;
    }
    crate::shared::spawn(broadcast_theme_change);
}

/// Restores the user's pre-topbar `SystemUsesLightTheme` value on clean exit or `--restore`.
pub(crate) fn restore() {
    LAST_LIGHT.set(None);
    let path = backup_file();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Some(orig) = decode_backup(&text) else {
        let _ = std::fs::remove_file(&path);
        return;
    };
    let current = i18n::reg::get_dword(PERSONALIZE, KEY);
    if current != orig {
        let ok = match orig {
            Some(v) => i18n::reg::set_dword(PERSONALIZE, KEY, v),
            None => i18n::reg::delete_value(PERSONALIZE, KEY),
        };
        if !ok {
            return; // keep backup so a later --restore can retry
        }
        broadcast_theme_change();
    }
    let _ = std::fs::remove_file(&path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_light_bg_matches_builtin_palettes() {
        for (s, p) in i18n::style::ALL.iter().zip(&i18n::style::PALS) {
            if *s == Style::Mac {
                assert!(!is_light_bg(p.bg));
                assert!(is_light_bg(i18n::style::MAC_LIGHT.bg));
            } else {
                assert_eq!(is_light_bg(p.bg), s.light(), "mismatch for {:?}", s);
            }
        }
    }

    #[test]
    fn backup_encoding_round_trips() {
        for orig in [Some(0), Some(1), None] {
            let enc = encode_backup(orig);
            assert_eq!(decode_backup(&enc), Some(orig));
            assert_eq!(decode_backup(&format!("  {enc}\n")), Some(orig));
        }
        assert_eq!(decode_backup(""), None);
        assert_eq!(decode_backup("garbage"), None);
    }
}
