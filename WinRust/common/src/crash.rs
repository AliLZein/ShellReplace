//! What a program said when it crashed. The releases end on any panic (`panic = "abort"`) and the windows programs have
//! no console, so without this file only an address in the Event Viewer is left.
use std::{io::Write, path::Path};

const MAX: u64 = 256 * 1024; // past this size the file starts anew

/// Adds the crashes of this program to %LOCALAPPDATA%\WinRust\<name>-crash.log. Call it first in `main`.
pub fn log_panics(name: &'static str) {
    std::panic::set_hook(Box::new(move |info| {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            record(&Path::new(&base).join("WinRust").join(format!("{name}-crash.log")), info);
        }
    }));
}

/// Adds one crash to `file`: for a hook that does more than write.
pub fn record(file: &Path, what: &dyn std::fmt::Display) {
    if let Some(dir) = file.parent() { let _ = std::fs::create_dir_all(dir); }
    let anew = file.metadata().is_ok_and(|m| m.len() > MAX);
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!anew).truncate(anew).open(file) else { return };
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // the text first: when memory has run out, the stack may not come
    let _ = writeln!(f, "[{secs}] {} {what}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(f, "{}", std::backtrace::Backtrace::force_capture());
}

#[cfg(test)]
#[test]
fn crashes_are_added_until_the_file_is_too_big() {
    let file = std::env::temp_dir().join(format!("winrust-crash-{}", std::process::id())).join("x-crash.log");
    record(&file, &"first");
    record(&file, &"second");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("first") && text.contains("second"));
    std::fs::write(&file, vec![b' '; MAX as usize + 1]).unwrap();
    record(&file, &"third");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with('[') && text.contains("third"));
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}
