//! The "Start in" folder and arguments of a Windows shortcut (MS-SHLLINK), without COM.

use std::path::{Path, PathBuf};

/// The "Start in" folder of a `.lnk`, when the shortcut sets one that exists. `%VAR%` is expanded as the shell does.
pub(super) fn working_dir(lnk: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(lnk).ok()?;
    let dir = expand_env(&parse_working_dir(&bytes)?);
    Path::new(&dir).is_dir().then(|| PathBuf::from(dir))
}

fn parse_working_dir(bytes: &[u8]) -> Option<String> {
    string_data(bytes, 0x10)
}

/// Raw COMMAND_LINE_ARGUMENTS of a shortcut, empty when not specified.
pub fn shortcut_arguments(bytes: &[u8]) -> String {
    string_data(bytes, 0x20).unwrap_or_default()
}

fn string_data(bytes: &[u8], field: u32) -> Option<String> {
    const CLSID: [u8; 16] = [0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];
    let u16_le = |o: usize| bytes.get(o..o.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_le = |o: usize| bytes.get(o..o.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32_le(0)? != 0x4C || bytes.get(4..20)? != CLSID { return None; }
    let flags = u32_le(0x14)?;
    if flags & field == 0 { return None; }
    let mut pos = 76usize;
    if flags & 0x01 != 0 { // HasLinkTargetIDList
        let id_len = u16_le(pos)? as usize;
        pos = pos.checked_add(2)?.checked_add(id_len)?;
    }
    if flags & 0x02 != 0 { // HasLinkInfo
        let info_size = u32_le(pos)? as usize;
        pos = pos.checked_add(info_size)?;
    }
    let unicode = flags & 0x80 != 0; // IsUnicode
    // StringData order: NAME_STRING, RELATIVE_PATH, WORKING_DIR, COMMAND_LINE_ARGUMENTS, ICON_LOCATION
    for bit in [0x04u32, 0x08, 0x10, 0x20, 0x40] {
        if flags & bit == 0 { continue; }
        let chars = u16_le(pos)? as usize;
        let start = pos.checked_add(2)?;
        let end = start.checked_add(if unicode { chars.checked_mul(2)? } else { chars })?;
        let raw = bytes.get(start..end)?;
        pos = end;
        if bit == field {
            let value = if unicode {
                let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                ansi(raw)
            };
            return (!value.trim().is_empty()).then_some(value);
        }
    }
    None
}

/// An ANSI string in the system code page (shortcuts without IsUnicode).
fn ansi(raw: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, raw.as_ptr(), raw.len() as i32, std::ptr::null_mut(), 0) };
    if n <= 0 { return String::from_utf8_lossy(raw).into_owned(); }
    let mut out = vec![0u16; n as usize];
    unsafe { MultiByteToWideChar(CP_ACP, 0, raw.as_ptr(), raw.len() as i32, out.as_mut_ptr(), n) };
    String::from_utf16_lossy(&out)
}

/// `%VAR%` in a "Start in" folder, as the shell expands it; an unknown name stays as written.
fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 => {
                let name = &after[..j];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => { out.push('%'); out.push_str(name); out.push('%'); }
                }
                rest = &after[j + 1..];
            }
            _ => { out.push('%'); rest = after; }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header-only shortcut with the given LinkFlags groups (bit, string), in StringData order.
    fn make(groups: &[(u32, &str)], unicode: bool) -> Vec<u8> {
        let mut b = vec![0u8; 76];
        b[..4].copy_from_slice(&0x4Cu32.to_le_bytes());
        b[4..20].copy_from_slice(&[0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
        let mut flags = 0u32;
        for (bit, _) in groups { flags |= bit; }
        if unicode { flags |= 0x80; }
        b[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
        for (_, text) in groups {
            let chars: Vec<u16> = text.encode_utf16().collect();
            b.extend_from_slice(&(chars.len() as u16).to_le_bytes());
            if unicode {
                for c in chars { b.extend_from_slice(&c.to_le_bytes()); }
            } else {
                b.extend_from_slice(text.as_bytes());
            }
        }
        b
    }

    #[test]
    fn start_in_is_read_after_the_earlier_string_fields() {
        let bytes = make(&[(0x04, "Name"), (0x08, r"..\rel"), (0x10, r"C:\My Work"), (0x20, "--arg")], true);
        assert_eq!(parse_working_dir(&bytes).as_deref(), Some(r"C:\My Work"));
        assert_eq!(shortcut_arguments(&bytes), "--arg");
        let ansi = make(&[(0x10, r"C:\Plain")], false);
        assert_eq!(shortcut_arguments(&ansi), "");
        assert_eq!(parse_working_dir(&ansi).as_deref(), Some(r"C:\Plain"));
        // no HasWorkingDir: nothing to apply
        assert_eq!(parse_working_dir(&make(&[(0x04, "Name")], true)), None);
        assert_eq!(parse_working_dir(b"not a shortcut"), None);
    }

    #[test]
    fn a_link_target_id_list_is_skipped_before_the_strings() {
        let mut b = vec![0u8; 76];
        b[..4].copy_from_slice(&0x4Cu32.to_le_bytes());
        b[4..20].copy_from_slice(&[0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
        b[0x14..0x18].copy_from_slice(&(0x01u32 | 0x10 | 0x80).to_le_bytes());
        b.extend_from_slice(&3u16.to_le_bytes()); // an id list of 3 bytes
        b.extend_from_slice(&[1, 2, 3]);
        let dir: Vec<u16> = r"D:\Work".encode_utf16().collect();
        b.extend_from_slice(&(dir.len() as u16).to_le_bytes());
        for c in dir { b.extend_from_slice(&c.to_le_bytes()); }
        assert_eq!(parse_working_dir(&b).as_deref(), Some(r"D:\Work"));
    }

    #[test]
    fn environment_names_in_start_in_are_expanded() {
        assert_eq!(expand_env(r"%SystemRoot%\System32"), format!(r"{}\System32", std::env::var("SystemRoot").unwrap_or_default()));
        assert_eq!(expand_env(r"%NOPE_NOT_A_VAR%\x"), r"%NOPE_NOT_A_VAR%\x");
    }

    #[test]
    fn working_dir_reads_a_shortcut_file() {
        let dir = std::env::temp_dir();
        let file = dir.join(format!("winrust-start-in-{}.lnk", std::process::id()));
        let text = dir.to_string_lossy().to_string();
        std::fs::write(&file, make(&[(0x10, &text)], true)).unwrap();
        assert_eq!(working_dir(&file), Some(dir.clone()));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(working_dir(&file), None);
    }
}
