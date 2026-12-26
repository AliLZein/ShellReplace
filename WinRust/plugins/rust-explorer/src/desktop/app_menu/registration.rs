//! Parser for desktop application menu registrations.
use std::path::{Component, Path, Prefix};

const MAX_ACTIONS: usize = 16;

#[derive(Clone, Copy)]
pub(super) struct Owner { pub(super) pid: u32, pub(super) hwnd: usize }

pub(super) struct Action<'a> { pub(super) label: &'a str, pub(super) args: Vec<&'a str> }
pub(super) struct Group<'a> {
    pub(super) label: &'a str,
    pub(super) owner: Option<Owner>,
    pub(super) exe: &'a Path,
    pub(super) actions: Vec<Action<'a>>,
}

fn label(s: &str) -> bool { !s.trim().is_empty() && s.chars().count() <= 120 && !s.chars().any(char::is_control) }

pub(super) fn parse(text: &str) -> Option<Group<'_>> {
    let mut lines = text.lines();
    let mut header = lines.next()?.split('\t');
    let name = header.next()?;
    if !label(name) { return None; }
    let owner = match (header.next(), header.next(), header.next()) {
        (None, None, None) => None,
        (Some(pid), Some(hwnd), None) => {
            let owner = Owner { pid: pid.parse().ok()?, hwnd: hwnd.parse().ok()? };
            if owner.pid == 0 || owner.hwnd == 0 { return None; }
            Some(owner)
        }
        _ => return None,
    };
    let exe = Path::new(lines.next()?);
    if !exe.is_absolute() || !matches!(exe.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || !exe.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) || exe.as_os_str().to_string_lossy().chars().any(char::is_control) { return None; }
    let mut actions = Vec::new();
    for line in lines {
        let mut fields = line.split('\t');
        let text = fields.next()?;
        if actions.len() == MAX_ACTIONS || !label(text) { return None; }
        let args: Vec<_> = fields.collect();
        if args.iter().any(|arg| arg.chars().any(char::is_control)) { return None; }
        actions.push(Action { label: text, args });
    }
    (!actions.is_empty()).then_some(Group { label: name, owner, exe, actions })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applications_keep_arguments_separate_and_reject_other_targets() {
        let group = parse("Workbench\r\nC:\\Program Files\\Workbench.exe\r\nCreate\t--create\twith spaces\t\r\nExit\t--exit\r\n").unwrap();
        assert_eq!(group.actions[0].args, ["--create", "with spaces", ""]);
        for bad in ["relative.exe", "C:relative.exe", "C:\\app.cmd", r"\\server\share\app.exe", "C:\\a.exe\0"] {
            assert!(parse(&format!("App\n{bad}\nRun")).is_none());
        }
        assert!(parse("App\t0\t1\nC:\\app.exe\nRun").is_none());
        assert!(parse("App\nC:\\app.exe").is_none());
    }
}
