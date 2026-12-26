//! Replay only the Store tasks Explorer missed before the desktop handoff.
use super::{launch, same_session};
use crate::shell::log;
use std::{path::Path, thread, time::Duration};
use windows_sys::Win32::Foundation::REGDB_E_CLASSNOTREG;
use winrust_common::{apps, launch::executable_cmdline, proc, reg, startup::apps::{Task, is_on, tasks}};

const SPACING: Duration = Duration::from_millis(800);

pub(crate) fn enabled() -> Vec<Task> {
    tasks().into_iter().filter(|t| t.enabled).collect()
}

pub(crate) fn target(t: &Task) -> String {
    match &t.aumid {
        Some(id) => format!("{id} {}", t.args).trim_end().to_string(),
        None => t.command(),
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\").to_lowercase() == b.replace('/', "\\").to_lowercase()
}

fn matches_app(expected: &str, actual: &str) -> bool {
    actual.is_empty() || expected.eq_ignore_ascii_case(actual)
}

fn running(t: &Task, processes: &[(u32, String)]) -> bool {
    let name = t.exe.rsplit('\\').next().unwrap();
    processes.iter().any(|(pid, n)| n.eq_ignore_ascii_case(name) && same_session(*pid)
        && proc::exe_path(*pid).is_some_and(|p| same_path(&t.exe, &p))
        // Multiple tasks can share an exe. Fall back to its path when Windows hides the ID or arguments.
        && match &t.aumid {
            Some(id) => matches_app(id, &apps::proc_aumid(*pid)),
            None => proc::cmdline(*pid).as_deref().and_then(proc::split_exe).is_none_or(|(_, args)| args == t.args.trim()),
        })
}

// Remove observed tasks permanently, including one-shot tasks and apps the user closed.
pub(crate) fn observe(pending: &mut Vec<Task>, processes: &[(u32, String)]) {
    pending.retain(|t| !running(t, processes));
}

fn same_target(a: &Task, b: &Task) -> bool {
    match (&a.aumid, &b.aumid) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        (None, None) => covered(a, &b.exe, &b.args),
        _ => false,
    }
}

fn still_enabled(t: &Task) -> bool {
    reg::get_dword(&t.key, "State").is_some_and(is_on)
}

fn activate(mut attempt: impl FnMut() -> Result<u32, i32>, wait: impl FnOnce(Duration), needed: impl FnOnce() -> bool) {
    if attempt() == Err(REGDB_E_CLASSNOTREG) {
        // ShellAppRuntime can still be registering its classes at the first sign-in activation.
        wait(SPACING);
        if needed() { let _ = attempt(); }
    }
}

fn covered(t: &Task, path: &str, args: &str) -> bool {
    same_path(path, &t.exe) && (t.aumid.is_some() || args.trim() == t.args.trim())
}

fn start_task(t: &Task) -> bool {
    let needed = || still_enabled(t) && !running(t, &proc::list());
    if !needed() { return false; }
    if let Some(id) = &t.aumid {
        activate(|| {
            let result = apps::activate_startup(id, &t.args);
            log(&format!("Store activate {id} -> {result:?}"));
            result
        }, thread::sleep, needed);
    } else {
        let ok = executable_cmdline(Path::new(&t.exe), &t.args);
        log(&format!("Store helper {} -> {ok}", t.exe));
    }
    true
}

pub(crate) fn replay(commands: Vec<String>, pending: Vec<Task>) {
    replay_with(commands, pending, |c| {
        log(&format!("autostart fallback: {c}"));
        launch(c)
    }, start_task, thread::sleep);
}

fn replay_with(mut commands: Vec<String>, mut pending: Vec<Task>, mut run: impl FnMut(&str) -> Option<(String, String)>,
    mut start: impl FnMut(&Task) -> bool, mut wait: impl FnMut(Duration)) {
    // Start the wallpaper first, keeping Run order for the rest.
    commands.sort_by_key(|c| {
        let low = c.to_lowercase();
        !(low.contains("wallpaper32.exe") || low.contains("wallpaper64.exe"))
    });
    for c in commands {
        if let Some((path, args)) = run(&c) {
            pending.retain(|t| !covered(t, &path, &args));
        }
        wait(SPACING);
    }
    let mut sent: Vec<&Task> = vec![];
    for t in &pending {
        if sent.iter().any(|s| same_target(s, t)) { continue; }
        if start(t) {
            sent.push(t);
            wait(SPACING);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: Option<&str>, exe: &str, args: &str) -> Task {
        Task { aumid: id.map(str::to_string), exe: exe.into(), args: args.into(), key: String::new(), enabled: true,
            full: String::new(), package: String::new(), title: String::new() }
    }

    #[test]
    fn dedup_uses_app_ids_and_full_helper_commands() {
        let app = task(Some("Family!Main"), r"C:\Pkg\App.exe", "--startup");
        assert_eq!(target(&app), "Family!Main --startup");
        assert!(matches_app("Family!Main", "family!main"));
        assert!(matches_app("Family!Main", ""));
        assert!(!matches_app("Family!Main", "Family!Other"));
        assert!(same_target(&app, &task(Some("family!main"), "App.exe", "")));
        assert!(!same_target(&app, &task(Some("Family!Other"), &app.exe, "")));
        let helper = task(None, r"C:\Pkg\Tray.exe", r#"--name "A B""#);
        assert_eq!(target(&helper), r#""C:\Pkg\Tray.exe" --name "A B""#);
        assert!(covered(&app, "C:/Pkg/App.exe", ""));
        assert!(covered(&helper, &helper.exe, &helper.args));
        assert!(!covered(&helper, &helper.exe, "--other"));
        assert!(!covered(&helper, &helper.exe, ""));
        assert!(!covered(&app, r"C:\Other\App.exe", ""));
        assert!(same_target(&helper, &task(None, "c:/pkg/TRAY.exe", &helper.args)));
        assert!(!same_target(&helper, &task(None, &helper.exe, "--other")));
        assert!(!same_target(&helper, &task(None, r"C:\Other\Tray.exe", &helper.args)));
    }

    #[test]
    fn only_this_sessions_matching_exe_is_removed() {
        let pid = std::process::id();
        let path = proc::exe_path(pid).unwrap();
        let name = proc::exe_name(pid).unwrap();
        let line = proc::cmdline(pid).unwrap();
        let (_, args) = proc::split_exe(&line).unwrap();
        let mut tasks = vec![task(None, &path, args), task(None, &format!(r"C:\Other\{name}"), args),
            task(None, &path, "--other-task")];
        observe(&mut tasks, &[(u32::MAX, name.clone())]);
        assert_eq!(tasks.len(), 3);
        observe(&mut tasks, &[(pid, name)]);
        observe(&mut tasks, &[]);
        assert_eq!(tasks.len(), 2);
        assert!(tasks[0].exe.starts_with(r"C:\Other"));
        assert_eq!(tasks[1].args, "--other-task");
    }

    #[test]
    #[ignore = "requires a readable packaged process in another Windows session"]
    fn another_sessions_process_does_not_cover_a_task() {
        let mine = super::super::session_id(std::process::id()).unwrap();
        for (pid, name) in proc::list() {
            if super::super::session_id(pid).is_none_or(|id| id == mine) { continue; }
            let Some(path) = proc::exe_path(pid) else { continue };
            let id = apps::proc_aumid(pid);
            if id.is_empty() { continue; }
            assert!(!running(&task(Some(&id), &path, ""), &[(pid, name)]));
            return;
        }
        panic!("no packaged process in another session");
    }

    #[test]
    fn wallpaper_then_run_then_uncovered_store_tasks() {
        let steps = std::cell::RefCell::new(vec![]);
        let commands = ["first.lnk", "wallpaper32.exe", "last.exe"].map(String::from);
        let tasks = vec![task(None, "tray.exe", "--sync"), task(None, "tray.exe", "--notify"),
            task(Some("Family!A"), "app.exe", ""), task(Some("Family!A"), "app.exe", ""),
            task(Some("Family!B"), "app.exe", "")];
        replay_with(commands.into(), tasks, |c| {
            steps.borrow_mut().push(c.to_string());
            (c == "first.lnk").then(|| ("tray.exe".into(), "--sync".into()))
        }, |t| {
            steps.borrow_mut().push(target(t));
            true
        }, |delay| {
            assert_eq!(delay, Duration::from_millis(800));
            steps.borrow_mut().push("wait".into());
        });
        assert_eq!(*steps.borrow(), ["wallpaper32.exe", "wait", "first.lnk", "wait", "last.exe", "wait",
            r#""tray.exe" --notify"#, "wait", "Family!A", "wait", "Family!B", "wait"]);
    }

    #[test]
    fn store_only_replay_skips_disabled_tasks_without_losing_an_enabled_duplicate() {
        let mut off = task(Some("Family!A"), "app.exe", "");
        off.enabled = false;
        let mut launches = 0;
        replay_with(vec![], vec![off, task(Some("Family!A"), "app.exe", "")], |_| unreachable!(),
            |t| t.enabled, |_| launches += 1);
        assert_eq!(launches, 1);
    }

    #[test]
    fn cold_runtime_retries_once_only_if_still_needed() {
        for (result, needed, expected) in [(Ok(123), true, 1), (Err(-1), true, 1),
            (Err(REGDB_E_CLASSNOTREG), false, 1), (Err(REGDB_E_CLASSNOTREG), true, 2)] {
            let mut calls = 0;
            let mut waited = false;
            activate(|| { calls += 1; result }, |delay| {
                assert_eq!(delay, Duration::from_millis(800));
                waited = true;
            }, || needed);
            assert_eq!(waited, result == Err(REGDB_E_CLASSNOTREG));
            assert_eq!(calls, expected);
        }
    }
}
