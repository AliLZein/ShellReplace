//! Share configuration (`share.txt`), safe placeholder expansion, and app detection.
use std::{
    env, fs,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};
use winrust_common::reg;
use crate::w;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomTarget {
    pub label: String,
    pub exe: String,
    pub args: String,
    pub exts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareConfig {
    pub targets: Vec<CustomTarget>,
}


pub fn config_path() -> Option<PathBuf> {
    env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\share.txt"))
}

pub fn parse_config(text: &str) -> ShareConfig {
    let mut cfg = ShareConfig::default();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') { continue; }
        let Some((k, v)) = line.split_once('=') else { continue };
        if !k.trim().eq_ignore_ascii_case("target") { continue; }
        let parts: Vec<&str> = v.split('|').map(str::trim).collect();
        if parts.len() >= 2 && !parts[0].is_empty() && !parts[1].is_empty() {
            let args = parts.get(2).copied().unwrap_or("{paths}").to_string();
            let exts = parts.get(3).copied().unwrap_or("")
                .split([',', ';', ' '])
                .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            cfg.targets.push(CustomTarget {
                label: parts[0].to_string(),
                exe: parts[1].trim_matches('"').to_string(),
                args, exts,
            });
        }
    }
    cfg
}

pub fn load_config() -> ShareConfig {
    config_path().and_then(|p| fs::read_to_string(p).ok()).map(|s| parse_config(&s)).unwrap_or_default()
}

pub fn ext_matches(exts: &[String], paths: &[PathBuf]) -> bool {
    exts.is_empty() || paths.iter().all(|p| {
        p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|want| want.eq_ignore_ascii_case(e)))
    })
}

pub(super) fn is_batch_target(exe: &str) -> bool {
    let low = exe.trim().trim_matches('"').to_ascii_lowercase();
    low.ends_with(".bat") || low.ends_with(".cmd") || low == "cmd" || low.ends_with("\\cmd.exe") || low == "cmd.exe"
}

fn quote_arg(s: &str, batch_target: bool) -> String {
    // Strip control characters that could break command lines; neutralize quotes and batch env expansion.
    let mut clean = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\r' | '\n' | '\0') { continue; }
        if batch_target && c == '%' { clean.push_str("%%"); }
        else if batch_target && c == '"' { clean.push_str("\"\""); }
        else if c == '"' { clean.push_str("\\\""); }
        else { clean.push(c); }
    }
    let needs_quote = clean.is_empty()
        || clean.contains([' ', '\t', '"', '&', '|', '<', '>', '^', '%', '!']);
    if !needs_quote { return clean; }
    // Escape trailing backslashes so a path ending in `\` doesn't escape the closing quote.
    let trailing_bs = clean.chars().rev().take_while(|&c| c == '\\').count();
    let mut out = String::with_capacity(clean.len() + trailing_bs + 2);
    out.push('"');
    out.push_str(&clean);
    for _ in 0..trailing_bs { out.push('\\'); }
    out.push('"');
    out
}

/// Single-pass placeholder expansion: substituted values are never re-scanned, and all path-derived
/// tokens are safely quoted (with extra `%` / metacharacter protection when invoking `.bat`/`.cmd`).
pub fn expand_placeholders(template: &str, paths: &[PathBuf], batch_target: bool) -> String {
    let first = paths.first().map(|p| p.as_path()).unwrap_or(Path::new(""));
    let first_path = first.to_string_lossy();
    let first_dir = first.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
    let first_name = first.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let first_stem = first.file_stem().map(|n| n.to_string_lossy()).unwrap_or_default();
    let first_ext = first.extension().map(|n| n.to_string_lossy()).unwrap_or_default();

    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        let matched = if let Some(tail) = after.strip_prefix("{paths}") {
            let joined = paths.iter().map(|p| quote_arg(&p.to_string_lossy(), batch_target)).collect::<Vec<_>>().join(" ");
            out.push_str(&joined);
            Some(tail)
        } else if let Some(tail) = after.strip_prefix("{path}") {
            out.push_str(&quote_arg(&first_path, batch_target));
            Some(tail)
        } else if let Some(tail) = after.strip_prefix("{dir}") {
            out.push_str(&quote_arg(&first_dir, batch_target));
            Some(tail)
        } else if let Some(tail) = after.strip_prefix("{name}") {
            out.push_str(&quote_arg(&first_name, batch_target));
            Some(tail)
        } else if let Some(tail) = after.strip_prefix("{stem}") {
            out.push_str(&quote_arg(&first_stem, batch_target));
            Some(tail)
        } else if let Some(tail) = after.strip_prefix("{ext}") {
            out.push_str(&quote_arg(&first_ext, batch_target));
            Some(tail)
        } else {
            None
        };
        if let Some(tail) = matched {
            rest = tail;
        } else {
            out.push('{');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

pub fn extract_exe_from_command(cmd: &str) -> Option<PathBuf> {
    let s = cmd.trim();
    let exe = if let Some(rest) = s.strip_prefix('"') { rest.split('"').next()? } else { s.split_whitespace().next()? };
    (!exe.is_empty()).then(|| PathBuf::from(exe))
}

pub(super) fn detect_telegram() -> Option<PathBuf> {
    if let Some(exe) = reg::get_text(r"HKCR\tg\shell\open\command", "").and_then(|c| extract_exe_from_command(&c)).filter(|p| p.is_file()) {
        return Some(exe);
    }
    [("APPDATA", r"Telegram Desktop\Telegram.exe"), ("LOCALAPPDATA", r"Telegram Desktop\Telegram.exe"), ("ProgramFiles", r"Telegram Desktop\Telegram.exe")]
        .into_iter().find_map(|(v, rel)| Some(PathBuf::from(env::var_os(v)?).join(rel)).filter(|p| p.is_file()))
}

pub(super) fn detect_localsend() -> Option<PathBuf> {
    [("LOCALAPPDATA", r"Programs\LocalSend\localsend_app.exe"), ("ProgramFiles", r"LocalSend\localsend_app.exe"), ("ProgramFiles(x86)", r"LocalSend\localsend_app.exe")]
        .into_iter().find_map(|(v, rel)| Some(PathBuf::from(env::var_os(v)?).join(rel)).filter(|p| p.is_file()))
}

pub(super) fn open_config_file(h: HWND) {
    let Some(path) = config_path() else { return };
    if !path.exists() {
        if let Some(dir) = path.parent() { let _ = fs::create_dir_all(dir); }
        let template = "\
# target = Label | Executable | Args | [ext1,ext2]
# Placeholders: {path} {paths} {dir} {name} {stem} {ext}
";
        let _ = fs::write(&path, template);
    }
    let (verb_w, path_w) = (w("open"), w(&path.to_string_lossy()));
    unsafe { ShellExecuteW(h, verb_w.as_ptr(), path_w.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
}

// ---------- Native Windows 11 Share Sheet (ModernSharing COM + IOleWindow site) ----------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_share_config_and_custom_targets() {
        let txt = "\
# comment
target = Upload Script | C:\\Tools\\upload.exe | --file {paths}
target = Image Compress | C:\\bin\\opt.exe | {path} | png, .jpg
";
        let cfg = parse_config(txt);
        assert_eq!(cfg.targets.len(), 2);
        assert_eq!(cfg.targets[0].label, "Upload Script");
        assert_eq!(cfg.targets[1].exts, vec!["png", "jpg"]);
        assert!(ext_matches(&cfg.targets[1].exts, &[PathBuf::from("a.JPG")]));
        assert!(!ext_matches(&cfg.targets[1].exts, &[PathBuf::from("a.pdf")]));
    }

    #[test]
    fn extracts_exe_from_registry_command_strings() {
        assert_eq!(extract_exe_from_command(r#""D:\Telegram Desktop\Telegram.exe" -- "%1""#), Some(PathBuf::from(r"D:\Telegram Desktop\Telegram.exe")));
        assert_eq!(extract_exe_from_command(r"C:\bin\app.exe %1"), Some(PathBuf::from(r"C:\bin\app.exe")));
    }

    #[test]
    fn expands_placeholders_single_pass_with_safe_quoting_and_batch_escaping() {
        let paths = vec![PathBuf::from(r"C:\My Docs\hello world.pdf"), PathBuf::from(r"C:\My Docs\b.txt")];
        assert_eq!(expand_placeholders("--send {paths}", &paths, false), "--send \"C:\\My Docs\\hello world.pdf\" \"C:\\My Docs\\b.txt\"");
        assert_eq!(expand_placeholders("{name}|{stem}|{ext}", &paths, false), "\"hello world.pdf\"|\"hello world\"|pdf");

        // No double expansion when a path itself contains placeholder syntax
        let tricky = vec![PathBuf::from(r"C:\{dir}\{name}&calc.txt")];
        assert_eq!(expand_placeholders("{path} {name}", &tricky, false), "\"C:\\{dir}\\{name}&calc.txt\" \"{name}&calc.txt\"");

        // Batch targets quote shell metacharacters and escape %VAR%
        let batch_evil = vec![PathBuf::from(r"C:\tmp\a&calc|%TEMP%.txt")];
        assert_eq!(expand_placeholders("{path}", &batch_evil, true), "\"C:\\tmp\\a&calc|%%TEMP%%.txt\"");
        assert!(is_batch_target(r"C:\Tools\send.cmd"));
        assert!(!is_batch_target(r"C:\Tools\send.exe"));
    }
}
