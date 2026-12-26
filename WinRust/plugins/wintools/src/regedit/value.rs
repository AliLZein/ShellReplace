use crate::gui::*;
use std::ptr::null_mut;
use winrust_common::reg;
use windows_sys::Win32::System::Registry::*;

pub(super) const ROOTS: [(&str, HKEY); 5] = [
    ("HKEY_CLASSES_ROOT", HKEY_CLASSES_ROOT),
    ("HKEY_CURRENT_USER", HKEY_CURRENT_USER),
    ("HKEY_LOCAL_MACHINE", HKEY_LOCAL_MACHINE),
    ("HKEY_USERS", HKEY_USERS),
    ("HKEY_CURRENT_CONFIG", HKEY_CURRENT_CONFIG),
];


pub(super) fn split(path: &str) -> Option<(HKEY, Vec<u16>)> {
    let (root, sub) = path.split_once('\\').unwrap_or((path, ""));
    ROOTS.iter().find(|r| r.0 == root).map(|r| (r.1, w(sub)))
}

pub(super) struct Key(pub(super) HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

pub(super) fn open(path: &str, access: u32) -> Result<Key, u32> {
    let (root, sub) = split(path).ok_or(2u32)?;
    let mut k = null_mut();
    match unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, access, &mut k) } {
        0 => Ok(Key(k)),
        e => Err(e),
    }
}

/// Case-insensitive ordinal name match for registry keys and values (covers non-ASCII letters).
pub(super) fn same_name(a: &str, b: &str) -> bool {
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    unsafe { CompareStringOrdinal(w(a).as_ptr(), -1, w(b).as_ptr(), -1, 1) == CSTR_EQUAL }
}

/// common::reg knows four roots; HKEY_CURRENT_CONFIG is listed through its HKLM home.
pub(super) fn readable(path: &str) -> String {
    path.replacen("HKEY_CURRENT_CONFIG", r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Hardware Profiles\Current", 1)
}

pub(super) fn kind(ty: u32) -> &'static str {
    ["REG_NONE", "REG_SZ", "REG_EXPAND_SZ", "REG_BINARY", "REG_DWORD", "REG_DWORD_BIG_ENDIAN", "REG_LINK", "REG_MULTI_SZ", "REG_RESOURCE_LIST", "REG_FULL_RESOURCE_DESCRIPTOR", "REG_RESOURCE_REQUIREMENTS_LIST", "REG_QWORD"].get(ty as usize).copied().unwrap_or("?")
}

pub(super) fn units(b: &[u8]) -> Vec<u16> {
    b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// Data as the text the edit box takes back (see `parse`); a multi-string has its own box (`multi::lines`), this is its text for the list and the search.
pub fn show(ty: u32, b: &[u8]) -> String {
    match ty {
        1 | 2 => reg::text(ty, b).unwrap_or_default(),
        7 => String::from_utf16_lossy(&units(b)).trim_end_matches('\0').replace('\0', "|"),
        4 if b.len() == 4 => format!("0x{:x}", u32::from_le_bytes(b.try_into().unwrap())),
        11 if b.len() == 8 => format!("0x{:x}", u64::from_le_bytes(b.try_into().unwrap())),
        _ => hex(b, usize::MAX),
    }
}

/// The first `max` characters of `show`; hex data is formatted only as far as that, not for the whole value.
pub fn preview(ty: u32, b: &[u8], max: usize) -> String {
    match ty {
        1 | 2 | 7 => {}
        4 if b.len() == 4 => {}
        11 if b.len() == 8 => {}
        _ => return hex(b, max),
    }
    show(ty, b).chars().take(max).collect()
}

/// Bytes as "0a ff 10", cut to `max` characters, in one buffer. Byte i starts at character 3 * i.
fn hex(b: &[u8], max: usize) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let b = &b[..b.len().min(max / 3 + 1)];
    let mut s = String::with_capacity(b.len() * 3);
    for (i, &x) in b.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push(DIGITS[(x >> 4) as usize] as char);
        s.push(DIGITS[(x & 15) as usize] as char);
    }
    s.truncate(max);
    s
}

/// The typed text back to bytes. Numbers: decimal or 0x..; binary: hex pairs; multi-string: one string per line.
pub fn parse(ty: u32, s: &str) -> Option<Vec<u8>> {
    let num = |s: &str| {
        let s = s.trim();
        s.strip_prefix("0x").map_or_else(|| s.parse::<u64>().ok(), |h| u64::from_str_radix(h, 16).ok())
    };
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    Some(match ty {
        1 | 2 => utf16(&format!("{s}\0")),
        7 => super::multi::bytes(s),
        4 => u32::try_from(num(s)?).ok()?.to_le_bytes().to_vec(),
        11 => num(s)?.to_le_bytes().to_vec(),
        _ => {
            let h: String = s.split_whitespace().collect();
            if !h.len().is_multiple_of(2) || !h.is_ascii() {
                return None;
            }
            (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16)).collect::<Result<_, _>>().ok()?
        }
    })
}

