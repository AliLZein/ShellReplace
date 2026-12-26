//! The program that the Start button and the Win key open instead of our Start (#1737), chosen in Bar settings and kept in
//! `%APPDATA%\topbar-start-program.txt` as a command line: `"C:\Program Files\Open-Shell\StartMenu.exe" -toggle`.

use super::*;

/// (program, arguments), None = our own Start. The outer None: the file has not been read yet.
static CHOSEN: Mutex<Option<Option<(String, String)>>> = Mutex::new(None);

fn file() -> PathBuf {
    appdata_file(OPTS[Opt::StartProgram as usize].1)
}

/// The program and its arguments of a command line; a program without quotes is the whole line.
fn parse(line: &str) -> Option<(String, String)> {
    let line = line.trim_start_matches('\u{FEFF}').lines().next()?.trim();
    let (exe, args) = match line.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?,
        None => (line, ""),
    };
    (!exe.trim().is_empty()).then(|| (exe.trim().to_string(), args.trim().to_string()))
}

/// The command line for the picked `exe`. Open-Shell's StartMenu.exe only shows its menu when it is told to.
fn line_for(exe: &str) -> String {
    let open_shell = exe.rsplit(['\\', '/']).next().is_some_and(|n| n.eq_ignore_ascii_case("StartMenu.exe"));
    format!("\"{exe}\"{}", if open_shell { " -toggle" } else { "" })
}

pub(crate) fn chosen() -> Option<(String, String)> {
    CHOSEN.lock().unwrap().get_or_insert_with(|| std::fs::read_to_string(file()).ok().and_then(|s| parse(&s))).clone()
}

pub(crate) fn choose(exe: &str) {
    let line = line_for(exe);
    let _ = std::fs::write(file(), &line);
    *CHOSEN.lock().unwrap() = Some(parse(&line));
}

/// The file is gone (`set_opt`): Start is ours again.
pub(crate) fn forget() {
    *CHOSEN.lock().unwrap() = Some(None);
}

/// Starts the chosen program for a Start click or a Win press. False when there is none, or when our Start is open and
/// the press is to close it: the caller opens or closes ours.
pub(crate) unsafe fn open_chosen() -> bool {
    if fly::is_open(fly::Kind::Start) {
        return false;
    }
    let Some((exe, args)) = chosen() else { return false };
    fly::close();
    AllowSetForegroundWindow(u32::MAX); // the bar got the press, the program's window has to come to the front (as in `open`)
    crate::shared::spawn(move || {
        // uninstalled since, or it did not start: our Start, so that the button never does nothing
        if !std::path::Path::new(&exe).is_file() || !i18n::launch::new_instance(&exe, &args, "") {
            unsafe { PostMessageW(BAR.load(Relaxed) as HWND, WIN_START, 1, 0) };
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_gives_the_program_and_its_arguments() {
        let is = |line: &str, exe: &str, args: &str| assert_eq!(parse(line), Some((exe.to_string(), args.to_string())), "{line}");
        is("\"C:\\Program Files\\Open-Shell\\StartMenu.exe\" -toggle\r\n", r"C:\Program Files\Open-Shell\StartMenu.exe", "-toggle");
        is(r"C:\My Tools\menu.exe", r"C:\My Tools\menu.exe", "");
        is("\u{FEFF}\"C:\\a.exe\"", r"C:\a.exe", "");
        for none in ["", "  \r\n", "\"\"", "\"C:\\a.exe"] {
            assert_eq!(parse(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_picked_program_is_read_back_and_open_shell_gets_its_toggle() {
        assert_eq!(parse(&line_for(r"C:\My Tools\menu.exe")), Some((r"C:\My Tools\menu.exe".into(), String::new())));
        assert_eq!(parse(&line_for(r"C:\Program Files\Open-Shell\startmenu.EXE")).unwrap().1, "-toggle");
        assert_eq!(parse(&line_for(r"C:\MyStartMenu.exe")).unwrap().1, "");
    }
}
