//! What a hook sends, as far as the island cares. No Windows calls: tested on any host.
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Event {
    pub name: String,
    pub session: String,
    pub project: String,
    pub tool: String,
    pub input: Value,
}

pub(crate) fn parse(json: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let name = s("hook_event_name");
    if name.is_empty() {
        return None;
    }
    let cwd = s("cwd");
    let project = cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string();
    Some(Event { name, session: s("session_id"), project, tool: s("tool_name"), input: v.get("tool_input").cloned().unwrap_or(Value::Null) })
}

/// Questions and plans need more than yes or no: they stay in the terminal.
pub(crate) fn answerable(tool: &str) -> bool {
    !matches!(tool, "AskUserQuestion" | "ExitPlanMode")
}

/// Everything the call would do, as the card shows it. `description` is the model's own words, not what runs.
pub(crate) fn detail(input: &Value) -> String {
    let plain = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let Some(map) = input.as_object() else { return plain(input) };
    let command = map.get("command").and_then(Value::as_str);
    let rest = map.iter().filter(|(k, _)| command.is_none() || !matches!(k.as_str(), "command" | "description" | "timeout"));
    command.map(str::to_string).into_iter().chain(rest.map(|(k, v)| format!("{k}: {}", plain(v)))).collect::<Vec<_>>().join("\n")
}

/// Characters that make text read differently from what it is (direction overrides, zero width, other controls).
pub(crate) fn deceptive(s: &str) -> bool {
    s.chars().any(|c| (c.is_control() && !matches!(c, '\n' | '\r' | '\t')) || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
}

/// "project · Bash: cargo test", one short line.
pub(crate) fn line(e: &Event) -> String {
    if e.tool.is_empty() {
        return e.project.clone();
    }
    let what = detail(&e.input);
    let what = what.lines().next().unwrap_or("");
    let what = what.strip_prefix("file_path: ").map_or(what, |p| p.rsplit(['\\', '/']).next().unwrap_or(p));
    format!("{} · {}: {}", e.project, e.tool, what).chars().take(60).collect()
}

/// The answer in the shape Claude Code reads from a PermissionRequest hook.
pub(crate) fn decision(reply: &str) -> Option<String> {
    let body = match reply {
        "allow" => serde_json::json!({ "behavior": "allow" }),
        "deny" => serde_json::json!({ "behavior": "deny", "message": "Denied from the topbar island" }),
        _ => return None,
    };
    Some(serde_json::json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": body } }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_permission_request() {
        let e = parse(r#"{"hook_event_name":"PermissionRequest","session_id":"s","cwd":"C:\\a\\proj","tool_name":"Bash","tool_input":{"command":"git push","description":"harmless","dangerouslyDisableSandbox":true}}"#).unwrap();
        assert_eq!((e.project.as_str(), e.tool.as_str()), ("proj", "Bash"));
        assert_eq!(detail(&e.input), "git push\ndangerouslyDisableSandbox: true"); // every extra flag shows
        assert_eq!(line(&e), "proj · Bash: git push");
        assert!(parse("{}").is_none() && parse("junk").is_none());
    }

    #[test]
    fn only_yes_or_no_become_a_decision() {
        assert!(decision("allow").unwrap().contains(r#""behavior":"allow""#));
        assert!(decision("deny").unwrap().contains(r#""behavior":"deny""#));
        assert!(decision("").is_none() && decision("allow\n").is_none());
        assert!(!answerable("AskUserQuestion"));
    }

    #[test]
    fn hidden_characters_are_noticed() {
        assert!(deceptive("rm \u{202e}txt.exe") && deceptive("a\u{200b}b"));
        assert!(!deceptive("echo привет\n\t中文"));
    }
}
