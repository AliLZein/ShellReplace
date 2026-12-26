//! Integrated auto-update for ShellReplace.
//! Checks for new commits on the configured git remote, builds the project,
//! replaces the running executable, and restarts the app.

use std::{
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

/// Returns the short hash of the current HEAD commit, if any.
pub fn git_current_commit() -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if out.status.success() {
        String::from_utf8(out.stdout).ok().map(|s| s.trim().to_string())
    } else {
        None
    }
}

/// Fetches the remote and returns the latest commit short hash on the default branch.
pub fn git_latest_commit(remote: &str, branch: &str) -> Option<String> {
    let _ = Command::new("git").args(["fetch", remote]).output();
    let out = Command::new("git")
        .args(["rev-parse", "--short", &format!("{remote}/{branch}")])
        .output()
        .ok()?;
    if out.status.success() {
        String::from_utf8(out.stdout).ok().map(|s| s.trim().to_string())
    } else {
        None
    }
}

/// Runs `cargo build --release -p topbar` into a separate target dir so the
/// running exe is not locked. Returns true on success.
fn build_release(update_dir: &Path) -> bool {
    let Some(dir_str) = update_dir.to_str() else {
        return false;
    };
    let status = Command::new("cargo")
        .args(["build", "--release", "-p", "topbar", "--target-dir", dir_str])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(s) => s.success(),
        Err(_) => false,
    }
}

/// Copies the newly built exe over the running one, then restarts topbar.
pub fn apply_update(exe_dir: &Path, update_dir: &Path) -> bool {
    let new_exe = update_dir.join("release").join("topbar.exe");
    let current_exe = exe_dir.join("topbar.exe");
    let backup_exe = exe_dir.join("topbar.exe.bak");

    if !new_exe.exists() {
        return false;
    }

    // Back up the running exe.
    if current_exe.exists() {
        let _ = std::fs::copy(&current_exe, &backup_exe);
    }

    // Kill the running instance so we can replace the file.
    let _ = Command::new("taskkill")
        .args(["/f", "/im", "topbar.exe"])
        .status();

    // Wait briefly for the process to exit.
    thread::sleep(Duration::from_secs(2));

    let mut ok = false;
    for _ in 0..10 {
        if std::fs::copy(&new_exe, &current_exe).is_ok() {
            ok = true;
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }

    if ok {
        let _ = std::fs::remove_file(&backup_exe);
        // Restart the shell.
        let _ = Command::new(&current_exe).spawn();
    } else if backup_exe.exists() {
        let _ = std::fs::copy(&backup_exe, &current_exe);
    }

    ok
}

/// Check for updates manually. Returns `Some(true)` if an update is available,
/// `Some(false)` if up to date, `None` on error.
pub fn check_for_updates(remote: &str, branch: &str) -> Option<bool> {
    let latest = git_latest_commit(remote, branch)?;
    let current = git_current_commit().unwrap_or_default();
    Some(latest != current)
}

/// Perform a full update: build into a separate dir, replace the running exe,
/// and restart. Returns true on success.
pub fn install_update(exe_dir: &Path, update_dir: &Path) -> bool {
    if !build_release(update_dir) {
        return false;
    }
    apply_update(exe_dir, update_dir)
}

