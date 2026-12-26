//! Windows Terminal in the WinRust look: a JSON fragment (a "WinRust" profile and a colour scheme for it, cmd and
//! Windows PowerShell) under %LOCALAPPDATA%, so the user's settings.json is never touched.
//! cmd greets with `fetch` (the logo beside a system summary) through its AutoRun value, however it was opened.
use crate::style::{self, Pal};
use std::{io, path::PathBuf};

const CMD: &str = "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}";
const POWERSHELL: &str = "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}";

fn dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(local).join(r"Microsoft\Windows Terminal\Fragments\WinRust"))
}

pub fn enabled() -> bool {
    dir().is_some_and(|d| d.join("profiles.json").is_file())
}

const AUTORUN: &str = r"HKCU\Software\Microsoft\Command Processor";

/// Our part of cmd's AutoRun. Once per process tree (the variable is inherited, so scripts stay quiet), and nothing
/// if the exe is gone. `fetch` writes to the console itself, so redirected output of `cmd /c` stays clean.
fn greeting(exe: &str) -> String {
    format!(r#"(if not defined WINRUST_FETCH if exist "{exe}" (set WINRUST_FETCH=1&start /b /wait "" "{exe}" --fetch))"#)
}

/// `old` AutoRun without our part, the user's own commands kept.
fn without_greeting(old: &str) -> String {
    let Some(start) = old.find("(if not defined WINRUST_FETCH ") else { return old.into() };
    let end = old[start..].find("--fetch))").map_or(old.len(), |i| start + i + "--fetch))".len());
    let (head, tail) = (old[..start].trim_end_matches('&'), old[end..].trim_start_matches('&'));
    let join = if head.is_empty() || tail.is_empty() { "" } else { "&" };
    format!("{head}{join}{tail}")
}

/// Puts the greeting of `exe` into AutoRun, or takes it out (None).
fn set_greeting(exe: Option<&str>) -> io::Result<()> {
    let old = crate::reg::get_text(AUTORUN, "AutoRun").unwrap_or_default();
    let mut new = without_greeting(&old);
    if let Some(exe) = exe {
        if !new.is_empty() {
            new.push('&');
        }
        new += &greeting(exe);
    }
    let done = if new == old {
        true
    } else if new.is_empty() {
        crate::reg::delete_value(AUTORUN, "AutoRun")
    } else {
        crate::reg::set_text(AUTORUN, "AutoRun", &new)
    };
    if done { Ok(()) } else { Err(io::Error::other("Command Processor\\AutoRun")) }
}

/// Writes the fragment and the greeting. `exe` answers `--fetch` with a call of `fetch`.
pub fn enable(exe: &str) -> io::Result<()> {
    let d = dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA"))?;
    std::fs::create_dir_all(&d)?;
    std::fs::write(d.join("colors.json"), scheme(style::pal()))?;
    std::fs::write(d.join("profiles.json"), profiles())?;
    set_greeting(Some(exe))
}

pub fn disable() -> io::Result<()> {
    set_greeting(None)?;
    match dir().map(std::fs::remove_dir_all) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// After a change of the look: the scheme follows, if the fragment is on. Terminal reads it when it next starts.
pub(crate) fn sync() {
    if !cfg!(test) && enabled() {
        if let Some(d) = dir() {
            let _ = std::fs::write(d.join("colors.json"), scheme(style::pal()));
        }
    }
}

fn hex(c: u32) -> String {
    let [r, g, b, _] = c.to_le_bytes();
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn profiles() -> String {
    let look = r#""colorScheme": "WinRust", "useAcrylic": true, "opacity": 85, "padding": "14""#;
    format!(
        r#"{{ "profiles": [
  {{ "name": "WinRust", "commandline": "cmd.exe", "startingDirectory": "%USERPROFILE%", {look} }},
  {{ "updates": "{CMD}", {look} }},
  {{ "updates": "{POWERSHELL}", {look} }}
] }}
"#
    )
}

/// The background, text and cursor are the style's; the 16 ANSI colours are a readable set for a dark or a light one.
fn scheme(p: &Pal) -> String {
    let [r, g, b, _] = p.bg.to_le_bytes().map(u32::from);
    let light = r * 299 + g * 587 + b * 114 > 128_000;
    let ansi: [&str; 16] = if light {
        ["383A42", "E45649", "50A14F", "C18401", "0184BC", "A626A4", "0997B3", "8A8B91", "4F525D", "DF6C75", "3E8F3D", "A97400", "0070C0", "8F1F8D", "077D95", "202227"]
    } else {
        ["0C0C0C", "E74856", "16C60C", "C19C00", "3B78FF", "B4009E", "3A96DD", "CCCCCC", "767676", "FF6B76", "4BE34B", "F9F1A5", "6CA0FF", "E060D0", "61D6D6", "F2F2F2"]
    };
    const NAMES: [&str; 16] = ["black", "red", "green", "yellow", "blue", "purple", "cyan", "white",
        "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightPurple", "brightCyan", "brightWhite"];
    let ansi: String = NAMES.iter().zip(ansi).map(|(n, c)| format!(",\n  \"{n}\": \"#{c}\"")).collect();
    format!(
        "{{ \"schemes\": [ {{\n  \"name\": \"WinRust\",\n  \"background\": \"{}\",\n  \"foreground\": \"{}\",\n  \"cursorColor\": \"{}\",\n  \"selectionBackground\": \"{}\"{ansi}\n}} ] }}\n",
        hex(p.bg), hex(p.text), hex(p.accent), hex(p.active),
    )
}

/// The right half of assets/logo.svg (the Rust gear with its R) rasterized into half blocks; the left half is two squares.
const GEAR: [&str; 17] = [
    "█▄██▄▄█",
    "██████████",
    "    ▀▀███████",
    "        ▀████▄▄",
    "▄█████▄   ▀████",
    "████████▄  ▀████▀",
    "   ██████   ▀███▄",
    "▄▄▄█████▀    ███▀",
    "███████      ████",
    "  ██████    ████▄",
    "   ██████▄▄█████▀",
    "   ▀████████████▄",
    "     ▀▀▀▀▀█████",
    "        ▄████▀▀",
    "    ▄▄███████",
    "██████████",
    "█▀██▀▀█",
];

fn color(c: u32) -> String {
    let [r, g, b, _] = c.to_le_bytes();
    format!("\x1b[38;2;{r};{g};{b}m")
}

/// Logo rows beside `info` rows (label, value); an empty value makes the label a title.
fn layout(info: &[(String, String)], p: &Pal) -> String {
    let blue = color(style::rgb(0, 120, 212));
    let mut out = String::from("\r\n");
    for (i, gear) in GEAR.iter().enumerate() {
        let square = if i == 8 { " " } else { "█" }.repeat(16);
        out += &format!("  {blue}{square} {}{gear:<19}", color(p.text));
        match i.checked_sub(3).and_then(|n| info.get(n)) { // the text is centred beside the logo
            Some((label, value)) if value.is_empty() => out += &format!("\x1b[1m{}{label}\x1b[0m", color(p.accent)),
            Some((label, value)) => out += &format!("\x1b[1m{}{label}\x1b[0m: {value}", color(p.accent)),
            None => {}
        }
        out += "\x1b[0m\r\n";
    }
    out + "\r\n"
}

fn info() -> Vec<(String, String)> {
    use windows_sys::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let nt = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let get = |key: &str, name: &str| crate::reg::get_text(key, name).unwrap_or_default();
    let build = get(nt, "CurrentBuild");
    let mut os = get(nt, "ProductName");
    if build.parse().is_ok_and(|b: u32| b >= 22000) {
        os = os.replace("Windows 10", "Windows 11"); // the registry still says 10
    }
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
    let up = unsafe { GetTickCount64() } / 60_000;
    let env = |n: &str| std::env::var(n).unwrap_or_default();
    let title = format!("{}@{}", env("USERNAME"), env("COMPUTERNAME"));
    let rule = "-".repeat(title.chars().count());
    let dots: String = (40..48).map(|c| format!("\x1b[{c}m   ")).collect::<String>() + "\x1b[0m";
    let mut rows = vec![(title, String::new()), (rule, String::new())];
    rows.extend([
        ("OS", os),
        ("Kernel", format!("NT build {build}")),
        ("Uptime", format!("{}d {}h {}m", up / 1440, up / 60 % 24, up % 60)),
        ("Shell", "cmd".into()),
        ("WM", format!("WinRust ({})", style::bar_style().title())),
        ("CPU", get(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").trim().into()),
        ("Memory", format!("{:.1} GiB / {:.1} GiB ({}%)", gib(m.ullTotalPhys - m.ullAvailPhys), gib(m.ullTotalPhys), m.dwMemoryLoad)),
    ].map(|(label, value)| (label.to_string(), value)));
    rows.extend([(String::new(), String::new()), (dots, String::new())]);
    rows
}

/// Prints the greeting into the console of the program that started us (we are a windowed exe without one of our own).
pub fn fetch() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::*;
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let Ok(con) = std::fs::OpenOptions::new().read(true).write(true).open("CONOUT$") else { return };
    let h = con.as_raw_handle();
    let text: Vec<u16> = layout(&info(), style::pal()).encode_utf16().collect();
    let (mut mode, mut written) = (0, 0);
    unsafe {
        if GetConsoleMode(h, &mut mode) != 0 {
            SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
        WriteConsoleW(h, text.as_ptr(), text.len() as u32, &mut written, std::ptr::null());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autorun_keeps_the_users_commands() {
        let ours = greeting(r"C:\x y\rust-settings.exe");
        assert_eq!(without_greeting(&ours), "");
        assert_eq!(without_greeting(&format!("doskey ls=dir&{ours}")), "doskey ls=dir");
        assert_eq!(without_greeting(&format!("a&{ours}&b")), "a&b");
        assert_eq!(without_greeting("doskey ls=dir"), "doskey ls=dir");
    }

    #[test]
    fn the_scheme_takes_the_palette() {
        let dark = scheme(&style::PALS[0]);
        assert!(dark.contains("\"background\": \"#161618\"") && dark.contains("\"brightWhite\": \"#F2F2F2\""), "{dark}");
        assert!(scheme(&style::PALS[4]).contains("\"black\": \"#383A42\"")); // White road is light
    }

    #[test]
    fn every_logo_row_is_printed_with_its_text() {
        let out = layout(&[("me@pc".into(), String::new()), ("OS".into(), "Windows".into())], &style::PALS[0]);
        assert_eq!(out.matches("\r\n").count(), GEAR.len() + 2);
        assert!(out.contains("me@pc") && out.contains("OS\x1b[0m: Windows"));
        assert!(GEAR.iter().all(|r| r.chars().count() <= 19));
    }
}
