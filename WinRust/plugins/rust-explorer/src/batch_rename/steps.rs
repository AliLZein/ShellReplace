//! Carries out a batch rename one file at a time, so that no name is ever taken from another file.
use super::plan::{key, name_of};
use std::{collections::HashMap, hash::{DefaultHasher, Hash, Hasher}, io, path::{Path, PathBuf}};

/// `at`: where each file is now, in the order of the pairs: its new path, the old one if it was not renamed, or a
/// temporary one if a swap could be neither finished nor taken back.
pub(super) struct Ran { pub at: Vec<PathBuf>, pub errors: Vec<(usize, io::Error)> }

/// Renames (from, to) with `mv`, which must fail when the new name exists. A file whose new name is held by another one of
/// the batch goes after it; in a circle (a swap) one file waits under a temporary name. `stop`: at the first error.
pub(super) fn run(pairs: &[(PathBuf, PathBuf)], stop: bool, mut mv: impl FnMut(&Path, &Path) -> io::Result<()>) -> Ran {
    let holder: HashMap<String, usize> = pairs.iter().enumerate().map(|(i, (from, _))| (key(from), i)).collect();
    let mut ran = Ran { at: pairs.iter().map(|(from, _)| from.clone()).collect(), errors: Vec::new() };
    let mut seen = vec![false; pairs.len()];
    for first in 0..pairs.len() {
        // first, then the file that holds its new name, then the one that holds that file's...
        let (mut chain, mut next) = (Vec::new(), Some(first));
        while let Some(i) = next.filter(|&i| !seen[i]) {
            seen[i] = true;
            chain.push(i);
            next = holder.get(&key(&pairs[i].1)).copied();
        }
        let circle = chain.len() > 1 && next == Some(first);
        let mut steps: Vec<(usize, PathBuf)> = chain.iter().rev().map(|&i| (i, pairs[i].1.clone())).collect();
        if circle { steps.insert(0, (first, waiting_name(&pairs[first].0))); }
        let mut back = Vec::new();
        for (i, to) in steps {
            match mv(&ran.at[i], &to) {
                Ok(()) => back.push((i, std::mem::replace(&mut ran.at[i], to))),
                Err(e) => {
                    ran.errors.push((i, e));
                    // half a circle is no result: put it back the way it came
                    if circle { for (i, was) in back.into_iter().rev() { if mv(&ran.at[i], &was).is_ok() { ran.at[i] = was; } } }
                    if stop { return ran; }
                    break;
                }
            }
        }
    }
    ran
}

/// Keep the name recognizable, with its extension, when it fits in a Windows filename.
fn waiting_name(p: &Path) -> PathBuf {
    let pid = std::process::id();
    let name = format!("~{pid} {}", name_of(p));
    if name.encode_utf16().count() <= 255 { return p.with_file_name(name); }
    let mut hash = DefaultHasher::new();
    p.hash(&mut hash);
    p.with_file_name(format!("~{pid}-{:016x}.tmp", hash.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A folder in memory: name -> what the file was called at first. `locked`: a file that cannot be renamed.
    struct Disk { files: BTreeMap<PathBuf, String>, locked: Option<&'static str> }

    impl Disk {
        fn new(names: &[&str]) -> Self { Disk { files: names.iter().map(|n| (Path::new("d").join(n), n.to_string())).collect(), locked: None } }
        fn mv(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            if name_of(to).encode_utf16().count() > 255 { return Err(io::ErrorKind::InvalidInput.into()); }
            if key(from) != key(to) && self.files.keys().any(|f| key(f) == key(to)) { return Err(io::ErrorKind::AlreadyExists.into()); }
            if self.files.get(from).is_some_and(|f| Some(f.as_str()) == self.locked) { return Err(io::ErrorKind::PermissionDenied.into()); }
            let f = self.files.remove(from).ok_or(io::ErrorKind::NotFound)?;
            self.files.insert(to.into(), f);
            Ok(())
        }
        fn run(&mut self, pairs: &[(PathBuf, PathBuf)], stop: bool) -> Ran { run(pairs, stop, |a, b| self.mv(a, b)) }
        fn list(&self) -> String { self.files.iter().map(|(p, was)| format!("{}={was}", name_of(p))).collect::<Vec<_>>().join(" ") }
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(PathBuf, PathBuf)> { v.iter().map(|(a, b)| (Path::new("d").join(a), Path::new("d").join(b))).collect() }

    #[test]
    fn chains_run_from_their_free_end() {
        for order in [[("a", "b"), ("b", "c"), ("c", "e")], [("c", "e"), ("a", "b"), ("b", "c")], [("b", "c"), ("c", "e"), ("a", "b")]] {
            let mut d = Disk::new(&["a", "b", "c", "x"]);
            let ran = d.run(&pairs(&order), true);
            assert!(ran.errors.is_empty());
            assert_eq!(d.list(), "b=a c=b e=c x=x");
        }
    }

    #[test]
    fn swaps_circles_and_case_changes_work_and_go_back() {
        let there = pairs(&[("a", "b"), ("b", "C"), ("c", "a"), ("x", "X"), ("p", "q"), ("q", "p")]);
        let mut d = Disk::new(&["a", "b", "c", "x", "p", "q"]);
        let ran = d.run(&there, true);
        assert!(ran.errors.is_empty() && ran.at.iter().zip(&there).all(|(at, (_, to))| at == to));
        assert_eq!(d.list(), "C=b X=x a=c b=a p=q q=p");
        let back: Vec<_> = there.into_iter().map(|(from, to)| (to, from)).collect();
        assert!(d.run(&back, false).errors.is_empty());
        assert_eq!(d.list(), "a=a b=b c=c p=p q=q x=x");
    }

    #[test]
    fn a_waiting_name_that_fits_keeps_its_old_spelling_and_extension() {
        let name = format!("{}.txt", "😀".repeat(100));
        let path = Path::new("d").join(&name);
        assert_eq!(waiting_name(&path), path.with_file_name(format!("~{} {name}", std::process::id())));
    }

    #[test]
    fn swaps_work_at_the_windows_filename_limit() {
        for base in ["a".repeat(247), format!("{}a", "😀".repeat(123))] {
            let (a, b) = (format!("{base} (1).txt"), format!("{base} (2).txt"));
            assert_eq!(a.encode_utf16().count(), 255);
            let there = pairs(&[(&a, &b), (&b, &a)]);
            let mut d = Disk::new(&[&a, &b]);
            let ran = d.run(&there, true);
            assert!(ran.errors.is_empty());
            assert_eq!(ran.at, [there[0].1.clone(), there[1].1.clone()]);
            assert_eq!(d.files.len(), 2);
            assert_eq!(d.files[&there[0].1], a);
            assert_eq!(d.files[&there[1].1], b);
        }
    }

    #[test]
    fn a_failed_long_swap_restores_the_original_names() {
        let (a, b) = ("a".repeat(255), "b".repeat(255));
        let swaps = pairs(&[(&a, &b), (&b, &a)]);
        let mut d = Disk::new(&[&a, &b]);
        let ran = run(&swaps, true, |from, to| {
            if from == swaps[1].0.as_path() { return Err(io::ErrorKind::PermissionDenied.into()); }
            d.mv(from, to)
        });
        assert_eq!(ran.errors.len(), 1);
        assert_eq!(ran.errors[0].0, 1); // the first file reached its temporary name
        assert_eq!(ran.at, [swaps[0].0.clone(), swaps[1].0.clone()]);
        assert_eq!(d.files, Disk::new(&[&a, &b]).files);
    }

    #[test]
    fn a_failure_stops_and_tells_what_was_renamed() {
        let mut d = Disk::new(&["a", "b", "c"]);
        d.locked = Some("b");
        let ran = d.run(&pairs(&[("a", "1"), ("b", "2"), ("c", "3")]), true);
        assert_eq!(ran.at, ["1", "b", "c"].map(|n| Path::new("d").join(n)));
        assert_eq!(ran.errors.iter().map(|e| e.0).collect::<Vec<_>>(), [1]);
        assert_eq!(d.list(), "1=a b=b c=c");
        // going back tries every file: one that is gone or locked does not keep the others
        let mut d = Disk::new(&["a", "b", "c"]);
        d.locked = Some("b");
        let ran = d.run(&pairs(&[("a", "1"), ("b", "2"), ("gone", "4"), ("c", "3")]), false);
        assert_eq!(ran.errors.iter().map(|e| e.0).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(d.list(), "1=a 3=c b=b");
    }

    #[test]
    fn nothing_is_overwritten_when_a_name_got_taken_meanwhile() {
        let mut d = Disk::new(&["a", "b", "1"]);
        let ran = d.run(&pairs(&[("a", "1"), ("b", "2")]), true);
        assert_eq!(ran.errors[0].1.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(d.list(), "1=1 a=a b=b");
    }

    #[test]
    fn a_circle_that_fails_anywhere_is_put_back_whole() {
        let circle = pairs(&[("a", "b"), ("b", "c"), ("c", "a")]);
        for locked in ["a", "b", "c"] {
            let mut d = Disk::new(&["a", "b", "c"]);
            d.locked = Some(locked);
            let ran = d.run(&circle, true);
            assert_eq!(ran.errors.len(), 1);
            assert_eq!(d.list(), "a=a b=b c=c", "{locked}");
            assert!(ran.at.iter().zip(&circle).all(|(at, (from, _))| at == from));
        }
    }

    #[test]
    fn a_file_left_under_its_waiting_name_is_reported_there() {
        let mut d = Disk::new(&["a", "b"]);
        let mut n = 0;
        // the disk goes away after the first step: neither forward nor back
        let ran = run(&pairs(&[("a", "b"), ("b", "a")]), true, |from, to| { n += 1; if n == 1 { d.mv(from, to) } else { Err(io::ErrorKind::NotConnected.into()) } });
        assert_eq!(ran.at, [waiting_name(Path::new("d/a")), "d/b".into()]);
        assert_eq!(d.files[&ran.at[0]], "a");
    }
}
