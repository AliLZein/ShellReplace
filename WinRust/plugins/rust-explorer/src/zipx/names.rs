//! Names in a ZIP: which code page they were written in.
use std::borrow::Cow;

pub(super) const CP437_HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// Preserve UTF-8 first. Windows tools write unflagged names in the system's OEM code page (936 in China, 866 in
/// Russia, 850 in Western Europe): try it strictly, then retain the ZIP CP437 fallback.
pub(super) fn decode_name(b: &[u8], flags: u16, code_page: u32) -> Cow<'_, str> {
    #[cfg(not(windows))]
    let _ = code_page;
    match std::str::from_utf8(b) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) if flags & 0x800 != 0 => String::from_utf8_lossy(b),
        Err(_) => {
            #[cfg(windows)]
            if !matches!(code_page, 0 | 437 | 65001) {
                use windows_sys::Win32::Globalization::{MB_ERR_INVALID_CHARS, MultiByteToWideChar};
                // Each input byte contributes at most one UTF-16 unit in these code pages.
                let mut wide = vec![0u16; b.len()];
                if let Ok(len) = i32::try_from(b.len()) {
                    let written = unsafe { MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, b.as_ptr(), len, wide.as_mut_ptr(), len) };
                    if written > 0 {
                        if let Ok(name) = String::from_utf16(&wide[..written as usize]) {
                            return Cow::Owned(name);
                        }
                    }
                }
            }
            let high: Vec<char> = CP437_HIGH.chars().collect();
            Cow::Owned(b.iter().map(|&c| if c < 0x80 { c as char } else { high[c as usize - 0x80] }).collect())
        }
    }
}
