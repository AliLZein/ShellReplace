//! Read-only install preview arguments and JSON output.
use std::fmt::Write;
use winrust_common::wintools::WtSelection;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PreviewArgs<'a> {
    pub(crate) names: Vec<&'a str>,
    pub(crate) wintools: Option<WtSelection>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PreviewError {
    Usage,
    InvalidWintools(String),
}

/// None means this is an ordinary command. Either preview flag claims the command,
/// so an invalid preview cannot fall through to an install or a settings write.
pub(crate) fn install_args(args: &[String]) -> Option<Result<PreviewArgs<'_>, PreviewError>> {
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let dry_run = has("--dry-run");
    let json = has("--json");
    if !dry_run && !json {
        return None;
    }

    let [command, rest @ ..] = args else { return Some(Err(PreviewError::Usage)) };
    if command != "install" || !dry_run || !json {
        return Some(Err(PreviewError::Usage));
    }

    let mut names = Vec::new();
    let mut wintools = None;
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if matches!(arg, "--dry-run" | "--json") {
            i += 1;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--wintools=") {
            match WtSelection::parse_list(val) {
                Ok(sel) => wintools = Some(sel),
                Err(bad) => return Some(Err(PreviewError::InvalidWintools(bad))),
            }
            i += 1;
            continue;
        }
        if arg == "--wintools" {
            let Some(next) = rest.get(i + 1).map(String::as_str).filter(|s| !s.starts_with('-')) else {
                return Some(Err(PreviewError::InvalidWintools(String::new())));
            };
            match WtSelection::parse_list(next) {
                Ok(sel) => wintools = Some(sel),
                Err(bad) => return Some(Err(PreviewError::InvalidWintools(bad))),
            }
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            return Some(Err(PreviewError::Usage));
        }
        names.push(arg);
        i += 1;
    }

    Some(if names.is_empty() {
        Err(PreviewError::Usage)
    } else {
        Ok(PreviewArgs { names, wintools })
    })
}

#[cfg(test)]
pub(crate) fn json<'a>(components: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    json_with_tools(components.into_iter().map(|(name, warning)| (name, warning, None)))
}

pub(crate) fn json_with_tools<'a>(
    components: impl IntoIterator<Item = (&'a str, &'a str, Option<Vec<&'static str>>)>,
) -> String {
    let mut out = String::from("{\"components\":[");
    for (index, (name, warning, tools)) in components.into_iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write!(out, "{{\"order\":{},\"name\":", index + 1).unwrap();
        json_string(&mut out, name);
        out.push_str(",\"warning\":");
        json_string(&mut out, warning);
        if let Some(tools) = tools {
            out.push_str(",\"tools\":[");
            for (ti, tool) in tools.into_iter().enumerate() {
                if ti > 0 {
                    out.push(',');
                }
                json_string(&mut out, tool);
            }
            out.push(']');
        }
        out.push('}');
    }
    out.push_str("]}");
    out
}

fn json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0}'..='\u{1f}' => write!(out, "\\u{:04x}", u32::from(ch)).unwrap(),
            _ => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::wintools::WtTool;

    #[test]
    fn preview_flags_never_fall_through_to_normal_commands() {
        let args = |words: &[&str]| words.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        assert!(install_args(&args(&["install", "all", "--yes"])).is_none());
        assert_eq!(
            install_args(&args(&["install", "rust-explorer", "--dry-run", "topbar", "--json"])),
            Some(Ok(PreviewArgs { names: vec!["rust-explorer", "topbar"], wintools: None })),
        );
        assert_eq!(
            install_args(&args(&["install", "wintools", "--wintools=notepad,calc", "--dry-run", "--json"])),
            Some(Ok(PreviewArgs {
                names: vec!["wintools"],
                wintools: Some(WtSelection::EMPTY.with(WtTool::Notepad, true).with(WtTool::Calc, true)),
            })),
        );
        assert_eq!(
            install_args(&args(&["install", "wintools", "--wintools", "notify", "--dry-run", "--json"])),
            Some(Ok(PreviewArgs {
                names: vec!["wintools"],
                wintools: Some(WtSelection::EMPTY.with(WtTool::Notify, true)),
            })),
        );
        assert_eq!(
            install_args(&args(&["install", "wintools", "--wintools=bogus", "--dry-run", "--json"])),
            Some(Err(PreviewError::InvalidWintools("bogus".into()))),
        );
        for words in [
            &["install", "all", "--json", "--yes"][..],
            &["install", "all", "--dry-run", "--yes"],
            &["install", "all", "--dry-run", "--json", "--yes"],
            &["install", "all", "--dry-run", "--json", "--lang", "ja"],
            &["install", "--dry-run", "--json"],
            &["rollback", "--dry-run", "--json", "--yes"],
        ] {
            assert_eq!(install_args(&args(words)), Some(Err(PreviewError::Usage)));
        }
    }

    #[test]
    fn json_keeps_component_order_and_escapes_warnings() {
        assert_eq!(
            json([("topbar", "Hide the taskbar."), ("rust-explorer", "\"変更\"\tC:\\Temp\n\u{000b}")]),
            r#"{"components":[{"order":1,"name":"topbar","warning":"Hide the taskbar."},{"order":2,"name":"rust-explorer","warning":"\"変更\"\u0009C:\\Temp\u000a\u000b"}]}"#,
        );
        assert_eq!(
            json_with_tools([("wintools", "Selected.", Some(vec!["notepad", "calc"]))]),
            r#"{"components":[{"order":1,"name":"wintools","warning":"Selected.","tools":["notepad","calc"]}]}"#,
        );
    }
}
