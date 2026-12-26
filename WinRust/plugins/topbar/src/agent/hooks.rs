//! Our entries in Claude Code's settings.json: added and taken out without touching anyone else's. Written only by
//! `topbar --claude-hooks on|off`, which runs with the user's own rights, never the elevated bar's: a link planted at
//! that path must not make an administrator write somewhere else.
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const EVENTS: [&str; 7] = ["UserPromptSubmit", "PreToolUse", "PermissionRequest", "PostToolUse", "PostToolUseFailure", "Stop", "SessionEnd"];

pub(crate) fn path() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".claude")))?;
    Some(dir.join("settings.json"))
}

fn ours(hook: &Value) -> bool {
    let command = hook.get("command").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    command.ends_with("/topbar.exe") && hook.get("args") == Some(&json!(["--hook"]))
}

/// The settings with our hooks taken out and, with `exe`, put in again. Anything of an unexpected shape is refused.
pub(crate) fn merge(settings: &str, exe: Option<&str>) -> Result<String, String> {
    let text = settings.trim_start_matches('\u{feff}').trim();
    let mut root: Value = if text.is_empty() { json!({}) } else { serde_json::from_str(text).map_err(|e| format!("settings.json: {e}"))? };
    let odd = || "settings.json: unexpected shape, nothing changed".to_string();
    let top = root.as_object_mut().ok_or_else(odd)?;
    let mut hooks = match top.get("hooks") {
        None => Map::new(),
        Some(h) => h.as_object().ok_or_else(odd)?.clone(),
    };
    for event in EVENTS {
        let mut groups = match hooks.get(event) {
            None => Vec::new(),
            Some(g) => g.as_array().ok_or_else(odd)?.clone(),
        };
        let had = !groups.is_empty();
        groups.retain_mut(|g| {
            let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let before = list.len();
            list.retain(|h| !ours(h));
            before == 0 || !list.is_empty()
        });
        if let Some(exe) = exe {
            // a permission waits for a click; the rest only reports and must never hold Claude up
            let timeout = if event == "PermissionRequest" { 120 } else { 5 };
            groups.push(json!({ "hooks": [{ "type": "command", "command": exe.replace('\\', "/"), "args": ["--hook"], "timeout": timeout }] }));
        }
        if !groups.is_empty() {
            hooks.insert(event.to_string(), Value::Array(groups));
        } else if had {
            hooks.shift_remove(event);
        }
    }
    if !hooks.is_empty() {
        top.insert("hooks".into(), Value::Object(hooks));
    } else {
        top.shift_remove("hooks");
    }
    serde_json::to_string_pretty(&root).map(|s| s + "\n").map_err(|e| e.to_string())
}

pub(crate) fn installed() -> bool {
    let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    let groups = v.pointer("/hooks/PermissionRequest").and_then(Value::as_array);
    groups.is_some_and(|g| g.iter().filter_map(|g| g.get("hooks")?.as_array()).flatten().any(ours))
}

/// Backs the file up beside itself, then replaces it in one step.
pub(crate) fn write(path: &Path, exe: Option<&str>) -> Result<(), String> {
    let io = |e: std::io::Error| format!("{}: {e}", path.display());
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()); // a linked dotfile stays a link
    let old = match std::fs::read_to_string(&target) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    if old.is_none() && exe.is_none() {
        return Ok(());
    }
    let new = merge(old.as_deref().unwrap_or(""), exe)?;
    let value = |s: &str| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok();
    if old.as_deref().and_then(value) == value(&new) {
        return Ok(()); // nothing to change: the file stays byte for byte
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    if old.is_some() {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        std::fs::copy(&target, target.with_extension(format!("json.topbar-backup-{at}"))).map_err(io)?;
    }
    let tmp = target.with_extension("json.topbar-tmp");
    std::fs::write(&tmp, new).map_err(io)?;
    std::fs::rename(&tmp, &target).map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXE: &str = r"C:\Program Files\topbar\topbar.exe";

    #[test]
    fn adds_and_removes_only_our_hooks() {
        let user = r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"mine.cmd"}]}]},"z":1}"#;
        let on = merge(user, Some(EXE)).unwrap();
        assert!(on.contains("mine.cmd") && on.contains("C:/Program Files/topbar/topbar.exe"));
        assert_eq!(merge(&on, Some(EXE)).unwrap(), on); // twice is once
        let off: Value = serde_json::from_str(&merge(&on, None).unwrap()).unwrap();
        assert_eq!(off, serde_json::from_str::<Value>(user).unwrap());
        assert!(on.find("\"model\"").unwrap() < on.find("\"z\"").unwrap()); // the user's order stays
    }

    #[test]
    fn a_file_it_does_not_understand_is_left_alone() {
        for bad in ["{ broken", "[]", r#"{"hooks":1}"#, r#"{"hooks":{"Stop":{}}}"#] {
            assert!(merge(bad, Some(EXE)).is_err(), "{bad}");
        }
        assert_eq!(merge("", None).unwrap().trim(), "{}");
    }

    #[test]
    fn writing_keeps_a_backup() {
        let dir = std::env::temp_dir().join(format!("topbar-hooks-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, r#"{"model":"x"}"#).unwrap();
        write(&file, Some(EXE)).unwrap();
        let backups = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("backup")).count();
        assert_eq!(backups, 1);
        assert!(std::fs::read_to_string(&file).unwrap().contains("--hook"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
