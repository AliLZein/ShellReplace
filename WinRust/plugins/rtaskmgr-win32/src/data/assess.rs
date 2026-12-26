//! Suspicion reasons of each process, assessed again only when what they depend on has changed.
use crate::suspect::{Facts, Reason, Sig};
use std::collections::HashMap;
use winrust_common::Lang;

/// What the assessment of one process saw, and what it found.
struct Seen {
    name: String,
    exe: Option<String>,
    parent: Option<String>,
    exists: bool,
    sig: Sig,
    is_self: bool,
    lang: Lang,
    reasons: Vec<Reason>,
}

/// `suspect::assess` lowercases the name, parent and paths of a process and scans them on every call, and most processes
/// do not change from one tick to the next: their last reasons are kept. The reasons depend only on the facts and on the
/// language of their texts, so both are compared; `windir` and `progfiles` are the same for the whole run.
#[derive(Default)]
pub(super) struct Assessed(HashMap<u32, Seen>);

impl Assessed {
    pub(super) fn reasons(&mut self, pid: u32, f: &Facts, lang: Lang, assess: impl FnOnce(&Facts) -> Vec<Reason>) -> Vec<Reason> {
        if let Some(s) = self.0.get(&pid) {
            if s.name == f.name && s.exe.as_deref() == f.exe && s.parent.as_deref() == f.parent && s.exists == f.exists && s.sig == f.sig && s.is_self == f.is_self && s.lang == lang {
                return s.reasons.clone();
            }
        }
        let reasons = assess(f);
        let seen = Seen { name: f.name.into(), exe: f.exe.map(Into::into), parent: f.parent.map(Into::into), exists: f.exists, sig: f.sig, is_self: f.is_self, lang, reasons: reasons.clone() };
        self.0.insert(pid, seen);
        reasons
    }

    /// Forgets the processes that are gone, so that a reused PID is assessed afresh.
    pub(super) fn retain(&mut self, keep: impl Fn(u32) -> bool) {
        self.0.retain(|pid, _| keep(*pid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suspect;
    use std::cell::Cell;

    fn facts<'a>(name: &'a str, exe: &'a str, parent: Option<&'a str>, exists: bool, sig: Sig) -> Facts<'a> {
        Facts { name, exe: Some(exe), parent, exists, sig, windir: r"C:\Windows", progfiles: r"C:\Program Files", is_self: false }
    }

    #[test]
    fn unchanged_processes_are_assessed_once_and_any_change_assesses_again() {
        let calls = Cell::new(0);
        let assess = |f: &Facts| {
            calls.set(calls.get() + 1);
            suspect::assess(f)
        };
        let mut a = Assessed::default();
        let tool = r"C:\Users\u\Downloads\tool.exe";
        let base = facts("tool.exe", tool, Some("explorer.exe"), true, Sig::Unsigned);
        let first = a.reasons(7, &base, Lang::Ru, assess);
        assert!(!first.is_empty());
        for _ in 0..100 {
            assert_eq!(a.reasons(7, &base, Lang::Ru, assess), first);
        }
        assert_eq!(calls.get(), 1);

        // every input of the assessment counts, and the result is always what `assess` says for the new facts
        let changed = [
            facts("svchost.exe", tool, Some("explorer.exe"), true, Sig::Unsigned),
            facts("svchost.exe", r"C:\Users\u\Downloads\svchost.exe", Some("explorer.exe"), true, Sig::Unsigned),
            facts("svchost.exe", r"C:\Users\u\Downloads\svchost.exe", Some("services.exe"), true, Sig::Unsigned),
            facts("svchost.exe", r"C:\Users\u\Downloads\svchost.exe", Some("services.exe"), false, Sig::Unsigned),
            facts("svchost.exe", r"C:\Users\u\Downloads\svchost.exe", Some("services.exe"), false, Sig::Invalid),
            facts("svchost.exe", r"C:\Users\u\Downloads\svchost.exe", None, false, Sig::Invalid),
            Facts { exe: None, ..facts("svchost.exe", "", None, false, Sig::Invalid) },
        ];
        for (i, f) in changed.iter().enumerate() {
            assert_eq!(a.reasons(7, f, Lang::Ru, assess), suspect::assess(f));
            assert_eq!(calls.get(), i + 2);
            a.reasons(7, f, Lang::Ru, assess);
            assert_eq!(calls.get(), i + 2);
        }
        let last = changed.last().unwrap();
        a.reasons(7, last, Lang::En, assess); // the texts follow the language
        assert_eq!(calls.get(), changed.len() + 2);

        // PIDs are kept apart, and a PID that is gone is assessed afresh when it is reused
        a.reasons(8, &base, Lang::Ru, assess);
        assert_eq!(calls.get(), changed.len() + 3);
        a.retain(|pid| pid == 8);
        a.reasons(8, &base, Lang::Ru, assess);
        assert_eq!(calls.get(), changed.len() + 3);
        a.reasons(7, last, Lang::En, assess);
        assert_eq!(calls.get(), changed.len() + 4);
    }
}
