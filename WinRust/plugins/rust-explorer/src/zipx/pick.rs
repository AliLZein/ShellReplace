//! Which entries of an archive belong to the chosen names.
use super::read::{central_directory, Entry};
use std::{collections::{BTreeMap, HashSet}, fs, io, path::Path};

/// Unpacked size of `names` and of what is in them; 0 when the archive cannot be read.
pub fn size_of(archive: &Path, names: &[String]) -> u64 {
    let mut total = 0;
    let _ = fs::File::open(archive).and_then(|mut f| chosen(&mut f, Some(names), |_, e| total += e.usize));
    total
}

/// Visit the chosen entries under their output names, or the whole archive for None.
pub(super) fn chosen(f: &mut fs::File, names: Option<&[String]>, mut visit: impl FnMut(String, Entry)) -> io::Result<()> {
    let Some(names) = names else { return central_directory(f, |n, e| visit(n.into_owned(), e)) };
    let chosen: HashSet<&str> = names.iter().map(|s| s.trim_matches('/')).collect();
    let mut exact = HashSet::new();
    let mut fallback = BTreeMap::new();
    central_directory(f, |name, e| {
        let normalized = name.replace('\\', "/");
        let (n, direct) = super::entry_path(&normalized);
        let entry = n.trim_end_matches('/');
        // the entry itself or a folder above it was chosen: look up each of its prefixes
        let Some(&key) = entry.match_indices('/').map(|(i, _)| i).chain([entry.len()]).find_map(|end| chosen.get(&entry[..end])) else { return };
        if key == n {
            // An explicitly selected file must match the row in list_dir, even if ./file came first.
            if !direct { fallback.insert(key, e); return; }
            exact.insert(key);
        }
        visit(n[key.rfind('/').map_or(0, |i| i + 1)..].to_string(), e);
    })?;
    for (key, e) in fallback {
        if !exact.contains(key) { visit(key.rsplit('/').next().unwrap_or(key).to_string(), e); }
    }
    Ok(())
}
