//! Atalhos globais. As combinacoes ficam no settings.ini; uma que outro programa ja usa e ignorada.
use crate::settings;
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};

/// Ctrl+Alt e o AltGr: em alguns teclados (polones, tcheco...) ele escreve uma letra com esta tecla, e um atalho a bloquearia.
fn types(vk: u32) -> bool {
    unsafe {
        let mut all = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize];
        GetKeyboardLayoutList(Some(&mut all));
        let mut held = [0u8; 256];
        for k in [0x11, 0x12, 0xA2, 0xA5] { held[k] = 0x80 }
        all.iter().any(|l| ToUnicodeEx(vk, 0, &held, &mut [0u16; 8], 4, Some(*l)) != 0)
    }
}

fn parse(text: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let (mut mods, mut key) = (HOT_KEY_MODIFIERS(0), 0);
    for part in text.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" => mods |= MOD_WIN,
            p => key = match p {
                "up" => 0x26, "down" => 0x28, "left" => 0x25, "right" => 0x27, "home" => 0x24, "end" => 0x23,
                "pageup" => 0x21, "pagedown" => 0x22, "insert" => 0x2D, "delete" => 0x2E, "space" => 0x20,
                "add" => 0x6B, "subtract" => 0x6D, "oemplus" => 0xBB, "oemminus" => 0xBD, "oemcomma" => 0xBC, "oemperiod" => 0xBE,
                _ if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => p.to_uppercase().as_bytes()[0] as u32,
                _ => p.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)).map(|n| 0x6F + n)?,
            },
        }
    }
    (mods.0 != 0 && key != 0).then_some((mods, key))
}

/// 1 = esconder/mostrar, 2 = mais volume, 3 = menos volume.
pub fn start(h: HWND) {
    unsafe {
        for id in 1..=3 { let _ = UnregisterHotKey(Some(h), id); }
        if !settings::hotkeys() { return }
        let toggle = if types(b'S' as u32) { "Ctrl+Alt+Home" } else { "Ctrl+Alt+S" };
        for (id, name, normal) in [(1, "hotkey_toggle", toggle), (2, "hotkey_volume_up", "Ctrl+Alt+Up"), (3, "hotkey_volume_down", "Ctrl+Alt+Down")] {
            if let Some((m, k)) = parse(&settings::text(name).unwrap_or(normal.into())) { let _ = RegisterHotKey(Some(h), id, m, k); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses() {
        assert_eq!(parse("Ctrl+Alt+S"), Some((MOD_CONTROL | MOD_ALT, 0x53)));
        assert_eq!(parse("ctrl + F5"), Some((MOD_CONTROL, 0x74)));
        assert_eq!(parse("S"), None);
        assert_eq!(parse("Ctrl+Nada"), None);
    }
}
