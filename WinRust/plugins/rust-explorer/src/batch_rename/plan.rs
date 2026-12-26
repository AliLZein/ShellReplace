//! The new names of a batch rename, all worked out and checked before the first file is touched.
use super::has_invalid_name_chars;
use std::{collections::HashSet, path::{Path, PathBuf}};

pub(super) struct Item { pub path: PathBuf, pub dir: bool }

pub(super) enum Rule<'a> {
    Number(&'a str), // "name (1).ext", "name (2).ext"... in the order of the items
    Replace(&'a str, &'a str), // find, replace with: in the name without its extension
}

#[derive(Debug, PartialEq)]
pub(super) enum Problem {
    Bad { old: String, new: String }, // not a name Windows can use
    Twice(String), // two items would get this name
    Taken(String), // something that is not renamed has this name
    Nested(String), // inside a folder that is renamed too: its path changes under it
}

/// (old, new) of the items whose name changes, and the first reason not to go on.
#[derive(Default)]
pub(super) struct Plan { pub pairs: Vec<(PathBuf, PathBuf)>, pub problem: Option<Problem> }

pub(super) fn name_of(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }

/// One key for all spellings that are the same file to Windows: it folds letter by letter ("ß" is not "ss").
pub(super) fn key(p: &Path) -> String {
    p.to_string_lossy().chars().map(|c| {
        let mut up = c.to_uppercase();
        match (up.next(), up.next()) { (Some(u), None) => u, _ => c }
    }).collect()
}

/// (name, extension with its dot); a folder and ".gitignore" have none.
pub(super) fn split(name: &str, dir: bool) -> (&str, &str) {
    match name.rfind('.') { Some(dot) if !dir && dot > 0 => name.split_at(dot), _ => (name, "") }
}

/// Windows refuses such a name, or silently makes another one of it ("a." is "a", "NUL.txt" is no file at all).
fn bad_name(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let numbered = |d: &str| ["COM", "LPT"].iter().any(|p| d.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n.contains(|c| "123456789¹²³".contains(c))));
    name.is_empty() || name.ends_with(['.', ' ']) || has_invalid_name_chars(name) || name.encode_utf16().count() > 255
        || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&device.as_str()) || numbered(&device)
}

/// `taken`: the `key` of everything in the items' folders, the items too.
pub(super) fn plan(items: &[Item], rule: &Rule, taken: &HashSet<String>) -> Plan {
    let mut out = Plan::default();
    if matches!(rule, Rule::Number("") | Rule::Replace("", _)) { return out; } // nothing typed yet
    let mut bad = None;
    let mut results = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let old = name_of(&it.path);
        let (stem, ext) = split(&old, it.dir);
        let stem = match rule {
            Rule::Number(base) => format!("{base} ({})", i + 1),
            Rule::Replace(find, with) => stem.replace(find, with),
        };
        let new = format!("{stem}{ext}");
        if new == old { results.push(it.path.clone()); continue; }
        // an old name like "a." (made by another system) would reach the file "a" instead
        if bad.is_none() && (stem.trim().is_empty() || bad_name(&new) || bad_name(&old)) { bad = Some(Problem::Bad { old, new: new.clone() }); }
        let to = it.path.with_file_name(new);
        results.push(to.clone());
        out.pairs.push((it.path.clone(), to));
    }
    let moving: HashSet<String> = out.pairs.iter().map(|(from, _)| key(from)).collect();
    let nested = || out.pairs.iter().find(|(from, _)| from.ancestors().skip(1).any(|p| moving.contains(&key(p)))).map(|(from, _)| Problem::Nested(name_of(from)));
    let twice = || { let mut seen = HashSet::new(); results.iter().find(|p| !seen.insert(key(p))).map(|p| Problem::Twice(name_of(p))) };
    let in_use = || out.pairs.iter().map(|(_, to)| (to, key(to))).find(|(_, k)| taken.contains(k) && !moving.contains(k)).map(|(to, _)| Problem::Taken(name_of(to)));
    out.problem = bad.or_else(nested).or_else(twice).or_else(in_use);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<Item> { names.iter().map(|n| Item { path: Path::new("d").join(n), dir: false }).collect() }
    fn run(items: &[Item], rule: Rule, others: &[&str]) -> Plan {
        let taken = items.iter().map(|i| key(&i.path)).chain(others.iter().map(|n| key(&Path::new("d").join(n)))).collect();
        plan(items, &rule, &taken)
    }
    fn names(p: &Plan) -> Vec<String> { p.pairs.iter().map(|(_, to)| name_of(to)).collect() }

    #[test]
    fn numbers_follow_the_list_and_keep_every_extension() {
        let mut items = files(&["z.jpg", "a.tar.gz", "README", ".gitignore"]);
        items.push(Item { path: "d/v1.2".into(), dir: true });
        let p = run(&items, Rule::Number("trip"), &[]);
        assert_eq!(names(&p), ["trip (1).jpg", "trip (2).gz", "trip (3)", "trip (4)", "trip (5)"]);
        assert_eq!(p.problem, None);
    }

    #[test]
    fn find_and_replace_leaves_extensions_and_other_names_alone() {
        let p = run(&files(&["txt a.txt", "b.txt", "a txt.TXT"]), Rule::Replace("txt", "doc"), &[]);
        assert_eq!(p.pairs, [("d/txt a.txt".into(), "d/doc a.txt".into()), ("d/a txt.TXT".into(), PathBuf::from("d/a doc.TXT"))]);
        assert_eq!(p.problem, None);
        assert_eq!(names(&run(&files(&["a.b.txt"]), Rule::Replace(".", "_"), &[])), ["a_b.txt"]); // plain text, no pattern
    }

    #[test]
    fn nothing_typed_or_nothing_found_is_an_empty_plan() {
        for rule in [Rule::Number(""), Rule::Replace("", "x"), Rule::Replace("q", "x")] {
            let p = run(&files(&["a.txt", "b.txt"]), rule, &[]);
            assert!(p.pairs.is_empty() && p.problem.is_none());
        }
    }

    #[test]
    fn names_windows_cannot_use_are_refused() {
        for with in ["a/b", "a:b", "a?", "", " "] {
            assert!(matches!(run(&files(&["x.txt", "y.txt"]), Rule::Replace("x", with), &[]).problem, Some(Problem::Bad { .. })), "{with:?}");
        }
        for with in ["con", "NUL", "Com1", "lpt²", "aux"] {
            assert!(matches!(run(&files(&["x.txt", "y.txt"]), Rule::Replace("x", with), &[]).problem, Some(Problem::Bad { .. })), "{with:?}");
        }
        for (old, with) in [("ax", "."), ("ax", " "), ("ax", "..")] { // no extension after them: Windows would drop them
            assert!(matches!(run(&files(&[old, "y"]), Rule::Replace("x", with), &[]).problem, Some(Problem::Bad { .. })), "{with:?}");
        }
        for name in ["concert", "com", "com10", "nul1", "a.con", ".net"] { assert!(!bad_name(name), "{name}"); }
        assert!(bad_name("con .txt") && bad_name(&"n".repeat(256)) && !bad_name(&"n".repeat(255)));
        // the old name reaches another file: "a." is "a" to Windows
        assert!(matches!(run(&files(&["a.", "b"]), Rule::Number("n"), &[]).problem, Some(Problem::Bad { .. })));
    }

    #[test]
    fn two_equal_results_are_refused_whatever_their_case() {
        assert_eq!(run(&files(&["a1.txt", "A.TXT"]), Rule::Replace("1", ""), &[]).problem, Some(Problem::Twice("A.TXT".into())));
        assert_eq!(run(&files(&["xé.txt", "É.txt"]), Rule::Replace("x", ""), &[]).problem, Some(Problem::Twice("É.txt".into())));
        assert_eq!(run(&files(&["1ß.txt", "ss.txt"]), Rule::Replace("1", ""), &[]).problem, None);
    }

    #[test]
    fn a_name_in_use_is_refused_unless_its_owner_is_renamed_too() {
        assert_eq!(run(&files(&["a.txt", "b.txt"]), Rule::Number("n"), &["N (2).txt"]).problem, Some(Problem::Taken("n (2).txt".into())));
        let swap = run(&files(&["n (2).txt", "n (1).txt"]), Rule::Number("n"), &["other.txt"]);
        assert_eq!((names(&swap), swap.problem), (vec!["n (1).txt".to_string(), "n (2).txt".into()], None));
        let case = run(&files(&["photo.txt", "b.txt"]), Rule::Replace("photo", "Photo"), &[]);
        assert_eq!((names(&case), case.problem), (vec!["Photo.txt".to_string()], None));
    }

    #[test]
    fn the_same_name_in_two_folders_is_no_conflict_but_a_renamed_folder_and_its_file_are() {
        let item = |p: &str, dir| Item { path: p.into(), dir };
        let apart = [item("d/one/xa", false), item("d/two/xa", false)];
        assert_eq!(plan(&apart, &Rule::Replace("x", ""), &HashSet::new()).problem, None);
        let nested = [item("d/x", true), item("d/x/xa", false)];
        assert_eq!(plan(&nested, &Rule::Replace("x", "y"), &HashSet::new()).problem, Some(Problem::Nested("xa".into())));
        assert_eq!(plan(&nested, &Rule::Replace("a", "b"), &HashSet::new()).problem, None); // the folder keeps its name
    }
}
