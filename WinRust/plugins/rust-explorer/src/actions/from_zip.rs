//! rust-explorer: things inside a .zip as files on disk, for the clipboard, a drag and "open".

use super::*;

/// Things from an archive as real files in a temp folder: the clipboard, drag and "open with" need files on disk. One path per name.
/// Folders of earlier days are cleaned up here.
pub(crate) fn materialize(arc: &Path, names: &[String]) -> Result<Vec<PathBuf>, String> {
    let out = temp_out();
    zipx::extract_some(arc, names, &out)?;
    Ok(taken_out(&out, names))
}

/// A new temp folder for things from an archive.
fn temp_out() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = env::temp_dir().join("WinRust-zip");
    for e in fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.path().is_dir() && e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > std::time::Duration::from_secs(86_400)) {
            // a folder somebody has worked in stays: those edits exist nowhere else
            let marker = e.path().with_extension("done");
            let since = fs::metadata(&marker).and_then(|m| m.modified())
                .or_else(|_| e.metadata().and_then(|m| m.created()).map(|t| t + std::time::Duration::from_secs(60)));
            if since.is_ok_and(|since| !changed_after(&e.path(), since)) {
                let _ = fs::remove_dir_all(e.path());
                let _ = fs::remove_file(marker);
            }
        }
    }
    // never into a folder an earlier run (same process id) left behind
    loop {
        let out = root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
        if !out.exists() { break out; }
    }
}

/// `names` are in the temp folder `out` now: one path for each.
pub(crate) fn taken_out(out: &Path, names: &[String]) -> Vec<PathBuf> {
    let _ = fs::write(out.with_extension("done"), ""); // newer than anything just taken out
    // where the extraction put them: a name Windows cannot store was changed on the way out
    names.iter().filter_map(|n| zipx::safe_path(out, n.rsplit('/').next().unwrap_or(n)).ok().flatten()).collect()
}

/// Much to take out of an archive: a job with its progress and Cancel does it, then opens the file or fills the clipboard.
/// False: not in an archive, or small enough to do at once.
pub(super) fn taken_by_job(h: HWND, paths: &[PathBuf], open: bool) -> bool {
    const BIG: u64 = 32 << 20;
    let Some((arc, names)) = zip_names(paths).filter(|(arc, names)| zipx::size_of(arc, names) > BIG) else { return false };
    jobs::take_out(h as isize, arc, names, temp_out(), open);
    true
}

/// Copy / Cut of `paths`, things in an archive too.
pub(crate) fn copy_paths(h: HWND, paths: &[PathBuf], cut: bool) {
    if taken_by_job(h, paths, false) { return; }
    match real_paths(paths) {
        Ok(p) => if let Err(e) = sh::clip_set(h, &p, cut && !in_zip()) { warn(h, &e.message()) },
        Err(e) => warn(h, &e),
    }
}

/// Some file under `dir` was written after `since`.
pub(super) fn changed_after(dir: &Path, since: std::time::SystemTime) -> bool {
    fs::read_dir(dir).into_iter().flatten().flatten().any(|e| match e.metadata() {
        Ok(m) if m.is_dir() => changed_after(&e.path(), since),
        Ok(m) => m.modified().is_ok_and(|t| t > since),
        Err(_) => true,
    })
}

/// `paths` as files on disk: unchanged, or taken out of the archive they are in first.
pub(crate) fn real_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    match zip_names(paths) {
        Some((arc, names)) => materialize(&arc, &names),
        None => Ok(paths.to_vec()),
    }
}

/// Such a job is done: the file opens, or the files are on the clipboard.
pub(crate) fn taken(h: HWND, mut files: Vec<PathBuf>, open: bool) {
    if open { unsafe { activate(h, files.remove(0), false) } } else if let Err(e) = sh::clip_set(h, &files, false) { warn(h, &e.message()) }
}
