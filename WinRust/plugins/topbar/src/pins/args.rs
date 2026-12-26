//! topbar: what a running app was started with, for its pin.

use super::*;

/// What a running process was started with, minus the exe (e.g. `--profile-directory="Profile 2"`) and minus the document
/// or link it opened: a pin starts the app.
pub(crate) fn proc_args(pid: u32, exe: &str) -> String {
    if pid == 0 {
        return String::new();
    }
    // the PEB first (microseconds); WMI only for a process that cannot be opened for reading
    let cl = winrust_common::proc::cmdline(pid).or_else(|| wmi::string(r"root\cimv2", &format!("SELECT CommandLine FROM Win32_Process WHERE ProcessId={pid}"), "CommandLine"));
    without_document(after_exe(cl.unwrap_or_default().trim(), exe), |p| std::path::Path::new(p).is_file())
}

/// The command line after the program's own path, which may hold spaces without being quoted.
fn after_exe<'a>(cl: &'a str, exe: &str) -> &'a str {
    if let Some(r) = cl.strip_prefix('"') {
        return r.split_once('"').map_or("", |x| x.1).trim();
    }
    match cl.get(..exe.len()) {
        Some(p) if !exe.is_empty() && p.to_lowercase() == exe.to_lowercase() => cl[exe.len()..].trim(),
        _ => cl.split_once(' ').map_or("", |x| x.1).trim(),
    }
}

/// `args` without the files opened from Explorer. A script or a console stays: `mmc.exe C:\...\services.msc` is the app.
/// Windows hands a browser its link (or file) last, after a switch: `--single-argument` for Chrome and Edge, where the rest
/// of the line is that one argument, `-osint -url` for Firefox. An address without them stays, `--app=https://...` is the app.
fn without_document(args: &str, is_file: impl Fn(&str) -> bool) -> String {
    const PROGRAMS: [&str; 12] = ["msc", "jar", "py", "pyw", "ahk", "vbs", "js", "ps1", "cmd", "bat", "hta", "lua"];
    let document = |a: &str| {
        let p = std::path::Path::new(a);
        p.is_absolute() && !p.extension().is_some_and(|x| PROGRAMS.iter().any(|k| x.eq_ignore_ascii_case(k))) && is_file(a)
    };
    if document(args) {
        return String::new(); // one path with spaces, not quoted
    }
    let (mut out, mut start, mut quoted) = (String::new(), 0, false);
    for (i, c) in args.char_indices().chain([(args.len(), ' ')]) {
        if c == '"' {
            quoted = !quoted;
        }
        if (c == ' ' && !quoted) || i == args.len() {
            let a = &args[start..i];
            if a == "--single-argument" || (a == "-osint" && args[i..].starts_with(" -url ")) {
                break;
            }
            if !a.is_empty() && !document(a.trim_matches('"')) {
                out.push_str(if out.is_empty() { "" } else { " " });
                out.push_str(a);
            }
            start = i + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_leaves_the_opened_document_out() {
        let there = |p: &str| !p.ends_with(" /s"); // no file has that name
        assert_eq!(without_document(r#""C:\My files\a b.txt""#, there), "");
        assert_eq!(without_document(r"C:\My files\a b.txt", there), "");
        assert_eq!(without_document(r#"--new "C:\a b.txt" --x"#, there), "--new --x");
        assert_eq!(without_document(r#"--profile-directory="Profile 2""#, there), r#"--profile-directory="Profile 2""#);
        assert_eq!(without_document(r"C:\Windows\system32\services.msc /s", there), r"C:\Windows\system32\services.msc /s");
        assert_eq!(without_document(r"C:\gone.txt", |_| false), r"C:\gone.txt");
    }

    #[test]
    fn a_pin_leaves_the_link_a_browser_was_opened_with_out() {
        let args = |a: &str| without_document(a, |_| false);
        // Chrome and Edge, with a link and with a document (its path comes without quotes), then Firefox
        assert_eq!(args("--single-argument https://example.org/a?b=1"), "");
        assert_eq!(args(r"--single-argument C:\My files\a b.pdf"), "");
        assert_eq!(args(r#"--profile-directory="Profile 2" --single-argument https://example.org/"#), r#"--profile-directory="Profile 2""#);
        assert_eq!(args(r#"-osint -url "https://example.org/""#), "");
        // an address that came any other way may be what makes it this app
        for kept in ["--app=https://example.org/", "--kiosk https://example.org/", "--profile-directory=Default --app-id=abc", "https://example.org/", "-url https://example.org/"] {
            assert_eq!(args(kept), kept);
        }
    }

    #[test]
    fn a_program_path_with_spaces_may_be_unquoted() {
        assert_eq!(after_exe(r"C:\Program Files\App\app.exe --x", r"c:\program files\app\app.exe"), "--x");
        assert_eq!(after_exe(r#""C:\Program Files\App\app.exe" --x"#, r"c:\program files\app\app.exe"), "--x");
        assert_eq!(after_exe("app.exe --x", r"c:\app\app.exe"), "--x");
        assert_eq!(after_exe("app.exe", r"c:\app\app.exe"), "");
    }
}
