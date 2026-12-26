//! The search box: which processes a typed text finds.
use crate::{data::*, res::Res};
use std::collections::HashSet;
use super::rows::{plain_name, service_host};

/// One search over the processes. `q` is trimmed and in lower case; an empty one finds everything.
pub(super) struct Query<'a> {
    d: &'a Data,
    q: &'a str,
    /// Processes that run a service of this name.
    hosts: HashSet<u32>,
    /// `q` is a part of the svchost.exe group's name.
    svchost: bool,
    /// `q` as a path, when it looks like one. Other texts are not looked up in the paths: "app" would find all of AppData.
    path: Option<String>,
}

impl<'a> Query<'a> {
    pub(super) fn new(d: &'a Data, q: &'a str) -> Self {
        let named = |s: &&crate::sys::Svc| s.pid != 0 && (s.name.to_lowercase().contains(q) || s.display.to_lowercase().contains(q));
        let hosts = if q.is_empty() { HashSet::new() } else { d.svcs.iter().filter(named).map(|s| s.pid).collect() };
        let path = q.contains(['\\', '/']).then(|| q.trim_matches('"').replace('/', "\\"));
        Query { d, q, hosts, svchost: service_host().to_lowercase().contains(q), path }
    }

    pub(super) fn finds(&self, p: &Proc) -> bool {
        self.q.is_empty()
            || matches_with(p, self.q, |e| self.d.res.get(e))
            || self.hosts.contains(&p.pid)
            || self.svchost && p.name.eq_ignore_ascii_case("svchost.exe")
            || self.path.as_deref().is_some_and(|q| p.exe.as_deref().is_some_and(|e| e.to_lowercase().contains(q)))
    }

    /// Details shows the command line, so its arguments are searched there too ("server.js" tells one node.exe from another).
    pub(super) fn finds_args(&self, cmd: &str) -> bool {
        args(cmd).to_lowercase().contains(self.q)
    }
}

/// A command line without the program it starts.
fn args(cmd: &str) -> &str {
    let full = cmd.as_bytes().get(1) == Some(&b':') || cmd.starts_with('\\'); // a full path may have spaces in it
    let end = cmd.to_ascii_lowercase().find(".exe").filter(|_| full).map(|i| i + 4).or_else(|| cmd.find(' ')).unwrap_or(cmd.len());
    &cmd[end..]
}

/// The search test of one process. `lookup` reads the exe's description and publisher (a lock and a copy in the
/// cache): it runs at most once, and only when the name and PID did not match already.
fn matches_with(p: &Proc, q: &str, lookup: impl FnOnce(&str) -> Option<Res>) -> bool {
    if p.name.to_lowercase().contains(q) || p.pid.to_string() == q {
        return true;
    }
    let res = p.exe.as_deref().and_then(lookup);
    let shown = res.as_ref().map(|r| r.desc.as_str()).filter(|s| !s.is_empty()).unwrap_or_else(|| plain_name(p)); // as friendly()
    shown.to_lowercase().contains(q)
        || res.as_ref().is_some_and(|r| r.company.to_lowercase().contains(q))
        || p.title.as_deref().is_some_and(|t| t.to_lowercase().contains(q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::{BuildCtx, Page, Row, build_rows}, store, sys};

    #[test]
    fn search_reads_the_exe_details_once_and_only_when_needed() {
        let p = Proc {
            pid: 42, ppid: 0, name: "app.exe".into(), exe: Some(r"C:\X\app.exe".into()), cmd: String::new(), start_time: 0, cpu: 0.0, avg: 0.0,
            mem: 0, commit: 0, disk: 0.0, net: 0.0, gpu: 0.0,
            reasons: vec![], title: Some("Отчёт".into()), user: String::new(),
        };
        let res = Res { icon: 0, desc: "Фоторедактор".into(), company: "Contoso".into() };
        let calls = std::cell::Cell::new(0);
        let found = |q: &str, res: Option<&Res>| matches_with(&p, q, |_| { calls.set(calls.get() + 1); res.cloned() });
        assert!(found("app", Some(&res)) && found("42", Some(&res)));
        assert_eq!(calls.get(), 0, "a name or PID match needs no lookup");
        assert!(found("фото", Some(&res)) && found("contoso", Some(&res)) && found("отчёт", Some(&res)) && !found("zzz", Some(&res)));
        assert_eq!(calls.get(), 4, "one lookup per process, not one per field");
        // without a description the name without ".exe" is what is shown and searched, as before
        assert!(found("app", None) && !found("фото", None) && !found("contoso", None) && !found("4", None));
    }

    fn proc(pid: u32, name: &str, title: Option<&str>) -> Proc {
        Proc {
            pid, ppid: 0, name: name.into(), exe: Some(format!(r"C:\no\such\{name}")), cmd: String::new(), start_time: 0, cpu: 0.0, avg: 0.0,
            mem: 0, commit: 0, disk: 0.0, net: 0.0, gpu: 0.0,
            reasons: vec![], title: title.map(String::from), user: "me".into(),
        }
    }

    fn system() -> Data {
        let mut d = Data::new(store::Settings::default());
        d.procs = vec![
            proc(11, "note.exe", Some("shopping")), proc(12, "note.exe", None), proc(13, "note.exe", None),
            proc(21, "svchost.exe", None), proc(22, "svchost.exe", None),
            proc(31, "host.exe", None), Proc { ppid: 31, ..proc(32, "msedgewebview2.exe", None) },
        ];
        let svc = |name: &str, display: &str, pid| sys::Svc { name: name.into(), display: display.into(), pid, running: pid != 0 };
        d.svcs = vec![svc("wuauserv", "Update service", 21), svc("Audiosrv", "Sound", 22), svc("Fax", "Fax", 0)];
        d
    }

    fn build(d: &Data, page: Page, search: &str, open: &[&str]) -> Vec<Row> {
        let expanded = open.iter().map(|s| s.to_string()).collect();
        build_rows(d, &BuildCtx { page, search, expanded: &expanded, sort: (0, false) }).into_iter().filter(|r| !r.header).collect()
    }

    fn keys(d: &Data, page: Page, search: &str, open: &[&str]) -> Vec<String> {
        build(d, page, search, open).into_iter().map(|r| r.key).collect()
    }

    #[test]
    fn a_group_opens_on_the_processes_that_were_found() {
        let d = system();
        let find = |q: &str| keys(&d, Page::Processes, q, &[]);
        assert_eq!(find("12"), ["note.exe", "note.exe#12"], "by PID");
        assert_eq!(find("SHOPPING"), ["note.exe", "note.exe#11"], "by window title");
        assert_eq!(find("note"), ["note.exe"], "all of them: the group stays closed");
        assert_eq!(find("host.exe"), ["host.exe", "svchost.exe"], "the web views come with their app");
        assert_eq!(find("32"), ["host.exe", "host.exe#32"]);
        // opening the group by hand shows the others too; the head always counts everything
        let open = build(&d, Page::Processes, "12", &["note.exe"]);
        assert_eq!(open.len(), 4);
        assert_eq!((open[0].pids.len(), open[0].expanded), (3, true));
        assert_eq!(keys(&d, Page::Users, "12", &[]), ["user:me", "user:me#12"]);
        assert_eq!(keys(&d, Page::Users, "me", &[]), ["user:me"], "the account itself");
    }

    #[test]
    fn a_service_finds_its_process() {
        let d = system();
        for q in ["wuauserv", "update serv"] {
            assert_eq!(keys(&d, Page::Processes, q, &[]), ["svchost.exe", "svchost.exe#21"]);
            assert_eq!(keys(&d, Page::Details, q, &[]), ["21"]);
        }
        assert_eq!(keys(&d, Page::Processes, "узел службы", &[]), ["svchost.exe"]);
        assert!(keys(&d, Page::Processes, "fax", &[]).is_empty(), "a stopped service has no process");
        assert_eq!(keys(&d, Page::Services, "22", &[]), ["Audiosrv"], "services by PID");
    }

    #[test]
    fn paths_are_searched_only_by_something_like_a_path() {
        let d = system();
        assert_eq!(keys(&d, Page::Details, r"such\note", &[]).len(), 3);
        assert_eq!(keys(&d, Page::Details, "\"C:/no/such/note.exe\"", &[]).len(), 3);
        assert!(keys(&d, Page::Details, "such", &[]).is_empty());
    }

    #[test]
    fn arguments_without_the_program() {
        assert_eq!(args(r"C:\Program Files\n\node.EXE server.js"), " server.js");
        assert_eq!(args("node server.js"), " server.js");
        assert_eq!(args(r"cmd /c C:\x\run.exe"), r" /c C:\x\run.exe");
        assert_eq!(args("node"), "");
        assert_eq!(args(""), "");
    }

    #[test]
    fn rules_are_searched_too() {
        let mut d = system();
        store::set_priority_rule(&mut d.rules, "one.exe", sys::PRIORITIES[1].1);
        store::set_priority_rule(&mut d.rules, "two.exe", sys::PRIORITIES[1].1);
        let found = build(&d, Page::Rules, "two", &[]);
        assert_eq!(found.iter().map(|r| (r.key.as_str(), r.cells[0].as_str())).collect::<Vec<_>>(), [("1", "two.exe")], "the key stays the number of the rule");
        assert_eq!(build(&d, Page::Rules, "", &[]).len(), 2);
    }

    #[test]
    fn startup_is_searched_by_publisher() {
        let mut d = system();
        let item = |name: &str, command: &str| crate::startup::Item { name: name.into(), command: command.into(), source: 0, enabled: true };
        d.startup = Some(vec![item("Notes", r"C:\Windows\System32\notepad.exe"), item("Other", r"C:\no\such\file.exe")]);
        // the publisher is read on another thread
        let found = (0..100).map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            build(&d, Page::Startup, "microsoft", &[])
        }).find(|r| !r.is_empty()).expect("found by its publisher");
        assert_eq!(found.iter().map(|r| r.cells[0].as_str()).collect::<Vec<_>>(), ["Notes"]);
        assert_eq!(build(&d, Page::Startup, "such", &[]).len(), 1, "by command, as before");
    }
}
