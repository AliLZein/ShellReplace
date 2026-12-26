/// Extracts the local target `.exe` path from a Windows `.lnk` (MS-SHLLINK) binary's LinkInfo block, if present.
/// Combines LocalBasePath with CommonPathSuffix (preferring Unicode offsets when LinkInfoHeaderSize >= 0x24).
pub(crate) fn parse_lnk_target(bytes: &[u8]) -> Option<String> {
    const CLSID: [u8; 16] = [0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];
    let u16_le = |o: usize| bytes.get(o..o.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_le = |o: usize| bytes.get(o..o.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32_le(0)? != 0x4C || bytes.get(4..20)? != CLSID { return None; }
    let flags = u32_le(0x14)?;
    let mut pos = 76usize;
    if flags & 0x01 != 0 {
        let id_len = u16_le(pos)? as usize;
        pos = pos.checked_add(2)?.checked_add(id_len)?;
    }
    if flags & 0x02 == 0 { return None; }
    let info_size = u32_le(pos)? as usize;
    let hdr_size = u32_le(pos.checked_add(4)?)? as usize;
    let info_flags = u32_le(pos.checked_add(8)?)?;
    if hdr_size < 0x1C || info_size < hdr_size || info_flags & 1 == 0 { return None; }
    let info_end = pos.checked_add(info_size)?.min(bytes.len());
    let read_utf16 = |off_field: usize| -> Option<String> {
        let off = u32_le(pos.checked_add(off_field)?)? as usize;
        let start = pos.checked_add(off)?;
        if off == 0 || start >= info_end { return None; }
        let units: Vec<u16> = bytes[start..info_end]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    };
    let read_ansi = |off_field: usize| -> Option<String> {
        let off = u32_le(pos.checked_add(off_field)?)? as usize;
        let start = pos.checked_add(off)?;
        if off == 0 || start >= info_end { return None; }
        let slice = &bytes[start..info_end];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Some(String::from_utf8_lossy(&slice[..end]).into_owned())
    };
    let join_suffix = |mut base: String, suffix: Option<String>| -> String {
        if let Some(s) = suffix.filter(|s| !s.is_empty()) {
            if !base.ends_with(['\\', '/']) && !s.starts_with(['\\', '/']) {
                base.push('\\');
            }
            base.push_str(&s);
        }
        base
    };
    let path = if hdr_size >= 0x24 {
        read_utf16(0x1C).map(|b| join_suffix(b, read_utf16(0x20)))
    } else {
        None
    };
    // shortcut: ANSI LinkInfo without Unicode offsets is read as lossy UTF-8; non-ASCII Windows shortcuts normally write Unicode offsets
    let path = path.or_else(|| read_ansi(0x10).map(|b| join_suffix(b, read_ansi(0x18))))?;
    path.to_ascii_lowercase().ends_with(".exe").then_some(path)
}

/// Keep the full path so two packages with the same exe name stay distinct.
pub(crate) fn lnk_target(cmd: &str) -> Option<(String, String)> {
    let raw = cmd.trim().trim_matches('"');
    if !raw.to_ascii_lowercase().ends_with(".lnk") { return None; }
    let bytes = std::fs::read(raw).ok()?;
    Some((parse_lnk_target(&bytes)?, winrust_common::launch::shortcut_arguments(&bytes)))
}

