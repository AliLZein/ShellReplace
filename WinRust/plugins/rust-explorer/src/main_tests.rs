#![allow(unsafe_op_in_unsafe_fn)]
use super::*;

#[cfg(test)]
mod tests {
    #[test]
    fn copy_as_path_quotes_each_on_its_own_line() {
        assert_eq!(super::path_text(&[r"C:\a b\x.txt".into(), r"C:\y".into()]), "\"C:\\a b\\x.txt\"\r\n\"C:\\y\"");
    }

    #[test]
    fn start_args_selects_files_and_folders_from_any_explorer_syntax() {
        let parse = |items: &[&str]| super::parse_start_target(items.iter().map(|s| s.to_string()));
        assert_eq!(
            parse(&["/select,C:\\Users\\Alice\\file.txt"]),
            (PathBuf::from("C:\\Users\\Alice"), Some("file.txt".into()))
        );
        assert_eq!(
            parse(&["/select", "C:\\Users\\Alice\\My Folder"]),
            (PathBuf::from("C:\\Users\\Alice"), Some("My Folder".into()))
        );
        assert_eq!(
            parse(&["/n", "/select,\"D:\\Media\\clip.mp4\""]),
            (PathBuf::from("D:\\Media"), Some("clip.mp4".into()))
        );
        assert_eq!(
            parse(&["/e,/select,D:\\Projects\\WinRust\\"]),
            (PathBuf::from("D:\\Projects"), Some("WinRust".into()))
        );
        assert_eq!(
            parse(&["--select=C:\\Program", "Files\\App\\app.exe"]),
            (PathBuf::from("C:\\Program Files\\App"), Some("app.exe".into()))
        );
        assert_eq!(
            parse(&["--select", "C:\\Program Files\\My App\\app.exe"]),
            (PathBuf::from("C:\\Program Files\\My App"), Some("app.exe".into()))
        );
        assert_eq!(
            parse(&["--select", "D:\\Projects\\WinRust\\"]),
            (PathBuf::from("D:\\Projects"), Some("WinRust".into()))
        );
        assert_eq!(parse(&["--select", "C:\\"]), (PathBuf::from("C:\\"), None));
        assert_eq!(parse(&["D:\\Folder\\"]), (PathBuf::from("D:\\Folder"), None));
        assert_eq!(parse(&["C:\\"]), (PathBuf::from("C:\\"), None));
    }

    #[test]
    fn a_zip_on_the_command_line_opens_the_archive_itself() {
        let d = std::env::temp_dir().join(format!("rx-startzip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let z = d.join("a.zip");
        std::fs::write(&z, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let parse = |args: &[String]| super::parse_start_target(args.iter().cloned());
        // a double click on the desktop starts us with the archive: open it, not the folder holding it (#1788)
        assert_eq!(parse(&[z.to_string_lossy().into_owned()]), (z.clone(), None));
        // /select still means "show this file in its folder"
        assert_eq!(parse(&[format!("/select,{}", z.display())]), (d.clone(), Some("a.zip".into())));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn new_window_keeps_the_default_folder_and_file_selection() {
        use std::path::PathBuf;
        let parse = |args: &[&str]| super::parse_start_target(args.iter().map(|a| (*a).to_string()));
        assert_eq!(parse(&["--new-window"]), (PathBuf::from(r"C:\"), None));
        assert_eq!(parse(&[r"D:\my folder", "--new-window"]), (PathBuf::from(r"D:\my folder"), None));
        assert_eq!(parse(&["--select", "Cargo.toml", "--new-window"]),
            (PathBuf::new(), Some("Cargo.toml".into())));
    }
    #[test]
    fn a_tab_request_names_the_folder_and_the_file() {
        assert_eq!(super::parse_tab("C:\\a\0b.txt"), Some(("C:\\a".into(), Some("b.txt".into()))));
        assert_eq!(super::parse_tab("C:\\a\0"), Some(("C:\\a".into(), None)));
        assert_eq!(super::parse_tab("\0b"), None);
        assert_eq!(super::parse_tab("junk"), None);
    }

    #[test]
    fn desktop_grid_reaches_the_bottom_row() {
        let cy = super::desktop_row_spacing(1038, 82);
        assert_eq!(cy, 79);
        assert_eq!(1038 / cy, 13);
        assert_eq!(super::desktop_row_spacing(120, 96), 96); // do not squeeze short views excessively
    }

    #[test]
    fn ctrl_wheel_steps_through_the_desktop_sizes() {
        use super::desktop_size_step as step;
        assert_eq!(step(100, true), 125);
        assert_eq!(step(125, true), 125); // stays at the ends
        assert_eq!(step(85, false), 75);
        assert_eq!(step(75, false), 75);
        assert_eq!(step(42, true), 125); // an unknown size counts as 100
    }

    #[test]
    fn a_wheel_step_needs_a_whole_notch() {
        use super::wheel_steps as steps;
        assert_eq!(steps(0, 120), (1, 0));
        assert_eq!(steps(0, -240), (-2, 0));
        assert_eq!(steps(0, 40), (0, 40)); // touchpad: a third of a notch
        assert_eq!(steps(80, 40), (1, 0));
        assert_eq!(steps(80, -40), (0, -40)); // the other way starts again
    }

    #[test]
    fn desktop_icons_render_in_a_custom_size_list() {
        unsafe {
            let _ = super::InitCommonControlsEx(&super::INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<super::INITCOMMONCONTROLSEX>() as u32,
                dwICC: super::ICC_LISTVIEW_CLASSES,
            });
            let list = super::ImageList_Create(27, 27, super::ILC_COLOR32 | super::ILC_MASK, 1, 1);
            assert_ne!(list, 0);
            super::DESK_IL.set(list as isize);
            let index = super::desktop_icon(0);
            assert!(index >= 0);
            let icon = super::ImageList_GetIcon(list, index, super::ILD_NORMAL);
            assert!(!icon.is_null());
            super::DestroyIcon(icon);
            super::ImageList_Destroy(list);
            super::DESK_IL.set(0);
        }
    }

    #[test]
    fn desktop_follows_the_bars_current_edge() {
        use winrust_common::style::{Side, Style};
        let top = super::RECT { left: 0, top: 0, right: 1920, bottom: 34 };
        let top_hidden = super::RECT { left: 0, top: -34, right: 1920, bottom: 0 };
        let bottom = super::RECT { left: 0, top: 1046, right: 1920, bottom: 1080 };
        let bottom_hidden = super::RECT { left: 0, top: 1080, right: 1920, bottom: 1114 };
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, false, top_hidden, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Normal, false, bottom, 1080), (0, 34));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Normal, false, bottom_hidden, 1080), (0, 34));
        assert_eq!(super::bar_strips(Side::Top, Style::Tiling, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Tiling, false, bottom, 1080), (0, 34));
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, true, top, 1080), (0, 0));

        // Side bar strips (visible, mid-slide, fullscreen-slid-off, autohide, and secondary monitors).
        let left = super::RECT { left: 0, top: 0, right: 90, bottom: 2160 };
        let left_mid = super::RECT { left: -45, top: 0, right: 45, bottom: 2160 };
        let left_hidden = super::RECT { left: -90, top: 0, right: 0, bottom: 2160 };
        let right = super::RECT { left: 5030, top: 0, right: 5120, bottom: 2160 };
        let right_hidden = super::RECT { left: 5120, top: 0, right: 5210, bottom: 2160 };
        let sec_right = super::RECT { left: 5120, top: 0, right: 5210, bottom: 2160 };
        let sec_left = super::RECT { left: -1920, top: 0, right: -1830, bottom: 1080 };
        assert_eq!(super::bar_side_strips(Side::Left, false, left, 5120), (90, 0));
        assert_eq!(super::bar_side_strips(Side::Left, false, left_mid, 5120), (90, 0));
        assert_eq!(super::bar_side_strips(Side::Left, false, left_hidden, 5120), (90, 0));
        assert_eq!(super::bar_side_strips(Side::Right, false, right, 5120), (0, 90));
        assert_eq!(super::bar_side_strips(Side::Right, false, right_hidden, 5120), (0, 90));
        assert_eq!(super::bar_side_strips(Side::Left, true, left, 5120), (0, 0));
        assert_eq!(super::bar_side_strips(Side::Left, false, sec_right, 5120), (0, 0));
        assert_eq!(super::bar_side_strips(Side::Left, false, sec_left, 5120), (0, 0));
    }

    #[test]
    fn typing_a_name_finds_the_row_not_the_first_one() {
        let rows = [None, Some("Apps"), Some("Documentos"), Some("docs.txt"), None, Some("Música"), Some("zip")];
        let at = |i: usize| rows[i].map(str::to_string);
        let find = |start, typed| super::find_row(rows.len(), start, typed, at);
        assert_eq!(find(0, "z"), Some(6)); // used to land on row 0
        assert_eq!(find(0, "DOC"), Some(2)); // case is ignored
        assert_eq!(find(3, "doc"), Some(3)); // the search starts at the given row ...
        assert_eq!(find(4, "doc"), Some(2)); // ... and wraps round to the top
        assert_eq!(find(0, "mú"), Some(5)); // accents are plain characters
        assert_eq!(find(0, "x"), None); // no match: the selection stays
        assert_eq!(find(0, ""), None);
        assert_eq!(find(99, "a"), Some(1)); // a stale start row is clamped
        assert_eq!(super::find_row(0, 0, "a", |_| None), None);
    }

    #[test]
    fn window_place_parses_and_rejects_junk() {
        let (max, r) = super::parse_place("max 10 20 1010 680").unwrap();
        assert!(max);
        assert_eq!((r.left, r.top, r.right, r.bottom), (10, 20, 1010, 680));
        assert!(!super::parse_place("normal -1900 5 -900 700").unwrap().0); // a monitor left of the primary
        assert!(super::parse_place("max 0 0 50 50").is_none()); // collapsed
        assert!(super::parse_place("max 0 0 800").is_none());
        assert!(super::parse_place("big 0 0 800 600").is_none());
        assert!(super::parse_place("").is_none());
        assert_eq!(super::parse_sort("1 0\n"), Some((1, false)));
        assert_eq!(super::parse_sort("3 1"), Some((3, true)));
        assert!(super::parse_sort("9 1").is_none() && super::parse_sort("").is_none());
    }

    #[test]
    fn a_zip_opens_like_a_folder_and_gives_real_files() {
        let d = std::env::temp_dir().join(format!("rx-zipview-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("f.txt"), "hello").unwrap();
        let z = d.join("a.zip");
        let mut w = zipx::Writer::new(fs::File::create(&z).unwrap());
        w.add_prepared(zipx::prepare("inner/f.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.add_prepared(zipx::prepare("top.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.add_prepared(zipx::prepare("inner/a?.txt".into(), &d.join("f.txt")).unwrap()).unwrap(); // made on another system
        w.finish().unwrap();
        let names = |dir: &PathBuf| rows_of(dir).unwrap().into_iter().map(|r| format!("{}{}", r.name, if r.dir { "/" } else { "" })).collect::<Vec<_>>();
        assert_eq!(names(&z), ["inner/", "top.txt"]); // folders first
        assert_eq!(names(&z.join("inner")), ["a?.txt", "f.txt"]);
        assert!(rows_of(&d.join("nothing.zip")).is_none());
        let paths = [z.join("inner").join("f.txt"), z.join("top.txt"), z.join("inner").join("a?.txt")];
        let real = real_paths(&paths).unwrap();
        assert!(real.iter().all(|p| p.is_file() && fs::read_to_string(p).unwrap() == "hello"), "{real:?}");
        assert_eq!(real_paths(&[d.join("f.txt")]).unwrap(), [d.join("f.txt")], "ordinary files stay as they are");
        assert!(zip_names(&[z.join("top.txt"), d.join("f.txt")]).is_none(), "mixed selections are not archive selections");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(real[0].parent().unwrap());
    }

    /// By hand (needs the real shell): `cargo test -p rust-explorer system_zip -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn system_zip_is_not_in_the_menu() {
        sh::init();
        let f = std::env::temp_dir().join("rx-menu-dump.txt");
        std::fs::write(&f, "x").unwrap();
        let menu = sh::menu_dump(std::slice::from_ref(&f));
        let _ = std::fs::remove_file(f);
        println!("{}", menu.join("
"));
        assert!(menu.iter().any(|l| l.contains("Se&nd to") || l.contains("Send to") || l.contains("&Delete") || l.contains("Delete")), "the menu is there");
        if let Some(n) = sh::system_zip_name() { assert!(!menu.iter().any(|l| l.trim().starts_with(&n)), "{n} should be gone"); }
    }

    use super::*;

    fn r(name: &str, dir: bool, size: u64, time: u64) -> Row { Row { display_date: None, name: name.into(), dir, size, time, icon: -1, thumb: -2 , hdr: false, grp: -1 } }
    #[test]
    fn port_display_date_sort_reverts_to_disk_order() {
        let mut rows = [r("one", true, 0, 10), r("two", true, 0, 20)];
        rows[0].display_date = Some(30);
        sort_rows(&mut rows, 1, true, None);
        assert_eq!(names(&rows), ["two", "one"]);
        assert_eq!(rows[1].time, 10);
        rows[1].display_date = None;
        sort_rows(&mut rows, 1, true, None);
        assert_eq!(names(&rows), ["one", "two"]);
    }
    fn names(v: &[Row]) -> Vec<&str> { v.iter().map(|r| r.name.as_str()).collect() }

    /// A folder name full of what cmd and PowerShell treat as code: both consoles must land in it and run nothing else.
    #[test]
    fn admin_consoles_take_any_folder_name_literally() {
        use std::os::windows::process::CommandExt;
        assert_eq!(ps_cd("a’b'c"), "Set-Location -LiteralPath 'a’’b''c'"); // the console output below is ASCII only
        // the long form: CI's temp folder is a short name (RUNNER~1), which PowerShell prints expanded
        let tmp = fs::canonicalize(env::temp_dir()).unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let d = PathBuf::from(tmp).join(format!("rx {} a&b'c;d%PATH%e (f)^g!h$i`j", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let sys = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
        let ds = d.to_string_lossy().into_owned();
        let out = std::process::Command::new(sys.join("cmd.exe")).creation_flags(0x0800_0000).raw_arg(format!("{} && cd", cmd_args(&ds))).stdin(std::process::Stdio::null()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().find(|l| !l.trim().is_empty()).map(str::trim), Some(ds.as_str()));
        let out = std::process::Command::new(sys.join(r"WindowsPowerShell\v1.0\powershell.exe")).creation_flags(0x0800_0000)
            .raw_arg(format!("-NoProfile -Command \"{}; (Get-Location).Path\"", ps_cd(&ds)))
            .stdin(std::process::Stdio::null()).output().unwrap();
        let _ = fs::remove_dir(&d);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), ds);
        assert!(!console_dir(Path::new(r"Portable devices\Phone")) && !console_dir(&d.join(super::BIN)));
    }

    /// rs-shell starts us with NUL as standard input: a console opened from here must not get it, or it closes at once (#1890).
    #[test]
    fn consoles_stay_open_when_our_own_input_is_nul() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::{Console::{GetStdHandle, STD_INPUT_HANDLE, SetStdHandle}, Threading::{TerminateProcess, WaitForSingleObject}};
        let sys = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
        let nul = fs::File::open("NUL").unwrap();
        let old = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        unsafe { SetStdHandle(STD_INPUT_HANDLE, nul.as_raw_handle() as _) };
        let started = spawn_console(&sys.join("cmd.exe"), "", &env::temp_dir(), SW_HIDE);
        unsafe { SetStdHandle(STD_INPUT_HANDLE, old) };
        let p = started.unwrap();
        let waited = unsafe { WaitForSingleObject(p.as_raw_handle() as _, 2000) };
        unsafe { TerminateProcess(p.as_raw_handle() as _, 0) };
        assert_eq!(waited, WAIT_TIMEOUT, "cmd closed by itself");
        assert!(spawn_console(&sys.join("no such console.exe"), "", &env::temp_dir(), SW_HIDE).is_err());
    }

    #[test]
    fn copy_as_path_quotes_every_selection_and_joins_with_crlf() {
        assert_eq!(path_text(&[]), "");
        assert_eq!(path_text(&[PathBuf::from(r"C:\Users\me\note.txt")]), r#""C:\Users\me\note.txt""#);
        assert_eq!(
            path_text(&[
                PathBuf::from(r"C:\Program Files\WinRust\topbar.exe"),
                PathBuf::from(r"D:\日本語\doc 1.pdf"),
            ]),
            "\"C:\\Program Files\\WinRust\\topbar.exe\"\r\n\"D:\\日本語\\doc 1.pdf\"",
        );
    }

    #[test]
    fn chat_drag_distinguishes_files_from_shortcuts() {
        assert_ne!(shown_name("照片.jpg.lnk", false), shown_name("照片.jpg", false));
    }

    #[test]
    fn folder_shortcuts_show_extensions_and_desktop_trims_paths() {
        assert_eq!(shown_name(r"C:\Users\Public\Desktop\Steam.lnk", true), "Steam");
        assert_eq!(shown_name("Notes.txt", true), "Notes.txt");
        assert_eq!(shown_name(super::BIN, true), "Корзина");
        assert_eq!(shown_name(r"C:\x\Game.URL", true), "Game");
        assert_eq!(shown_name("Steam.lnk", false), "Steam.lnk");
        assert_eq!(shown_name("Game.URL", false), "Game.URL");
        assert_eq!(shown_name("Legacy.pif", false), "Legacy.pif");
        assert_eq!(shown_name("Notes.txt", false), "Notes.txt");
        assert_eq!(shown_name(r"C:\x\Steam.lnk", false), r"C:\x\Steam.lnk");
        assert_eq!(shown_name(".lnk", false), ".lnk");
        assert_eq!(shown_name(r"C:\x\.lnk", false), r"C:\x\.lnk");
        assert_eq!(shown_name("日本語.lnk", false), "日本語.lnk");
        assert_eq!(shown_name("日本語", false), "日本語");
    }

    #[test]
    fn folders_first_then_by_the_chosen_column() {
        let mut v = vec![r("b.txt", false, 5, 1), r("A", true, 0, 2), r("a.txt", false, 9, 3)];
        sort_rows(&mut v, 0, true, None);
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 3, false, None); // biggest first, the folder still on top
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 1, true, None); // oldest first
        assert_eq!(names(&v), ["A", "b.txt", "a.txt"]);
    }

    #[test]
    fn type_key_orders_by_kind_extension_and_name() {
        let kind = |n: &str, d: bool| { let (t, e, _) = type_key(n, d); (t, e) };
        assert_eq!(kind(r"C:\d\b.tar.gz", false), ("Файл GZ".into(), "GZ".into()));
        assert_eq!(kind("notes.TXT", false), ("Файл TXT".into(), "TXT".into()));
        assert_eq!(kind(".gitignore", false), ("Файл".into(), String::new()));
        assert_eq!(kind("Makefile", false), ("Файл".into(), String::new()));
        assert_eq!(kind("folder", true), ("Папка с файлами".into(), String::new()));
        assert!(type_key("a.png", false) < type_key("b.txt", false), "the type and its extension come before the name");
        assert!(type_key("a.txt", false) < type_key("b.txt", false), "same type: the name decides");
        assert!(type_key("file 2.txt", false) < type_key("file 10.txt", false), "names in Windows' logical order");
    }

    #[test]
    fn type_sort_groups_files_by_type_then_name() {
        let mut v = vec![
            r("z.txt", false, 0, 0), r("a.TXT", false, 0, 0), r("b.png", false, 0, 0),
            r("Makefile", false, 0, 0), r("c.txt", false, 0, 0), r("Docs", true, 0, 0),
        ];
        sort_rows(&mut v, 2, true, None);
        // folders first; plain files ("Файл") before typed ones; then by extension, same type by name
        assert_eq!(names(&v), ["Docs", "Makefile", "b.png", "a.TXT", "c.txt", "z.txt"]);
        sort_rows(&mut v, 2, false, None);
        assert_eq!(names(&v), ["Docs", "z.txt", "c.txt", "a.TXT", "b.png", "Makefile"]);
    }

    #[test]
    fn desktop_sort_menu_maps_every_item_to_its_column() {
        assert_eq!(desk_sort_col(8), Some(0)); // name
        assert_eq!(desk_sort_col(9), Some(1)); // date
        assert_eq!(desk_sort_col(10), Some(3)); // size
        assert_eq!(desk_sort_col(12), Some(2)); // type
        assert_eq!(desk_sort_col(11), None); // arrange icons: keeps the current order
        assert_eq!(desk_sort_col(20), None); // the folder menu's own sort ids
    }

    #[test]
    fn search_hit_paths_sort_by_file_name() {
        let mut v = vec![r("C:\\z\\b.txt", false, 1, 1), r("D:\\a\\a.txt", false, 1, 1)];
        sort_rows(&mut v, 0, true, None);
        assert_eq!(names(&v), ["D:\\a\\a.txt", "C:\\z\\b.txt"]);
    }

    #[test]
    fn numbers_in_names_sort_by_value_like_explorer() {
        let mut v: Vec<Row> = ["10", "2", "1", "100", "11", "01", "1-10", "1-2", "a10", "a2", "a1", "b", "A", "img10", "img2", "file 10", "file 2", "x.txt", "x (1).txt"].iter().map(|n| r(n, false, 0, 0)).collect();
        sort_rows(&mut v, 0, true, None);
        assert_eq!(names(&v), ["01", "1", "1-2", "1-10", "2", "10", "11", "100", "A", "a1", "a2", "a10", "b", "file 2", "file 10", "img2", "img10", "x (1).txt", "x.txt"]);
        sort_rows(&mut v, 0, false, None); // newest first: the same order reversed
        assert_eq!(names(&v), ["x.txt", "x (1).txt", "img10", "img2", "file 10", "file 2", "b", "a10", "a2", "a1", "A", "100", "11", "10", "2", "1-10", "1-2", "1", "01"]);
    }

    /// `StrCmpLogicalW` answers in a circle for these ("11" < "²" < "9" < "11"): the order depended on where the rows started, or the sort panicked.
    #[test]
    fn names_with_superscript_digits_have_one_order() {
        let all: Vec<String> = (0..40).flat_map(|i| [format!("{i}.txt"), format!("{i} m².txt"), format!("²{i}.txt"), format!("{i}²{}.txt", 40 - i)]).collect();
        let sorted = |by: usize| {
            let mut v: Vec<Row> = (0..all.len()).map(|i| r(&all[(i * by + by) % all.len()], false, 0, 0)).collect();
            sort_rows(&mut v, 0, true, None);
            v.into_iter().map(|r| r.name).collect::<Vec<_>>()
        };
        let one = sorted(1);
        assert_eq!(one.len(), 160);
        for by in [3, 7, 11, 13, 17, 19, 23, 159] { assert_eq!(sorted(by), one); } // none shares a factor with 160: every name once
        let mut v: Vec<Row> = ["zoo", "\u{e9}t\u{e9} 10", "eta", "\u{e9}t\u{e9} 2", ""].iter().map(|n| r(n, false, 0, 0)).collect();
        sort_rows(&mut v, 0, true, None);
        assert_eq!(names(&v), ["", "eta", "\u{e9}t\u{e9} 2", "\u{e9}t\u{e9} 10", "zoo"]);
        let (a, b) = ("a".repeat(5000) + "2", "a".repeat(5000) + "10"); // longer than the first buffer
        assert!(name_key(&a) < name_key(&b) && !name_key(&a).is_empty());
    }

    #[test]
    fn date_groups_follow_the_calendar() {
        // a Wednesday: the week starts on Monday the 14th, the month on the 1st, last month on the 1st before it, the year on Jan 1st
        let c = BucketCtx { today: 1000, off: 0, week_start: 998, last_week_start: 991, month_start: 990, prev_month_start: 965, year_start: 900 };
        assert_eq!([1001, 1000, 999, 998, 995, 997, 991, 990, 989, 965, 964, 900, 899].map(|d| bucket_of_day(d, &c)), [0, 0, 1, 2, 3, 3, 3, 4, 5, 5, 6, 6, 7]);
        // the same bucket on a Monday: Sunday the 6th is already last week, Saturday the 5th and earlier this month
        let monday = BucketCtx { today: 1000, week_start: 1000, last_week_start: 993, ..c };
        assert_eq!(bucket_of_day(998, &monday), 3);
        assert_eq!(bucket_of_day(993, &monday), 3);
        assert_eq!(bucket_of_day(992, &monday), 4);
    }

    #[test]
    fn date_headings_gather_rows_into_their_groups_and_fold_away() {
        bucket_refresh();
        let c = BCTX.get();
        let at = |day: i64| (day * DAY - c.off) as u64; // local midnight of that day, as FILETIME ticks
        let mut v = vec![r("today", false, 0, at(c.today)), r("yesterday", false, 0, at(c.today - 1)), r("old", false, 0, at(c.today - 400))];
        let titles = group_titles(&v, Some(Group::Date));
        let hidden = insert_headers(&mut v, &titles, &Default::default());
        assert_eq!(names(&v), ["?Сегодня", "today", "?Вчера", "yesterday", "?Давно", "old"]);
        assert!(hidden.iter().all(|h| h.is_empty()));
        let mut v = vec![r("a", false, 0, at(c.today)), r("b", false, 0, at(c.today)), r("c", false, 0, at(c.today - 1))];
        let hidden = insert_headers(&mut v, &titles, &[titles[0].clone()].into()); // the Today group starts folded
        assert_eq!(names(&v), ["?Сегодня", "?Вчера", "c"]);
        assert_eq!(names(&hidden[0]), ["a", "b"]);
    }

    #[test]
    fn type_headings_gather_rows_as_the_type_column_names_them() {
        let mut v = vec![r("b.txt", false, 5, 0), r("a.PNG", false, 1, 0), r("z", true, 0, 0), r("a.TXT", false, 9, 0), r("Makefile", false, 0, 0)];
        sort_rows(&mut v, 0, true, Some(Group::Type));
        assert_eq!(v.iter().map(|r| r.grp).collect::<Vec<_>>(), [0, 1, 2, 3, 3]);
        let titles = group_titles(&v, Some(Group::Type));
        assert_eq!(titles, ["Папка с файлами", "Файл", "Файл PNG", "Файл TXT"]);
        let hidden = insert_headers(&mut v, &titles, &["Файл PNG".to_string()].into());
        assert_eq!(names(&v), ["?Папка с файлами", "z", "?Файл", "Makefile", "?Файл PNG", "?Файл TXT", "a.TXT", "b.txt"]);
        assert_eq!(names(&hidden[2]), ["a.PNG"]);
        assert!(group_titles(&[], Some(Group::Type)).is_empty() && group_titles(&v, None).is_empty());
    }

    #[test]
    fn a_folder_is_grouped_by_one_thing_and_older_markers_still_count() {
        assert_eq!(group_of_markers(false, false, false), None);
        assert_eq!(group_of_markers(false, true, false), Some(Group::Date));
        assert_eq!(group_of_markers(true, false, false), Some(Group::Date)); // Downloads, untouched
        assert_eq!(group_of_markers(true, true, false), None); // "off" there
        for downloads in [false, true] {
            for by in [None, Some(Group::Date), Some(Group::Type)] {
                let (date, by_type) = markers_of_group(downloads, by);
                assert_eq!(group_of_markers(downloads, date, by_type), by);
            }
        }
    }

    #[test]
    fn history_goes_back_and_forward_and_a_new_visit_drops_the_forward_trail() {
        let mut h = Hist::default();
        for p in ["a", "b", "c"] { h.visit(p.into()); }
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.back(), Some("a".into()));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some("b".into()));
        h.visit("x".into()); // from b: c is no longer ahead
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some("b".into()));
        h.visit("x".into()); h.visit("x".into()); // same folder twice is one step
        assert_eq!(h.v.len(), 3);
    }

    #[test]
    fn history_goes_past_a_folder_that_is_gone() {
        let mut h = Hist::default();
        for p in ["a", "gone", "b", "gone", "c"] { h.visit(p.into()); }
        assert_eq!(h.back(), Some("gone".into())); // c stays on screen
        h.skip(Path::new("gone"), Path::new("c"));
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.forward(), Some("c".into()));
        h.back();
        h.back();
        h.skip(Path::new("gone"), Path::new("b"));
        h.visit("x".into());
        assert_eq!(h.v, ["a", "b", "x"].map(PathBuf::from));
        h.back();
        assert_eq!(h.forward(), Some("x".into()));
        h.skip(Path::new("x"), Path::new("b")); // the same the other way
        assert_eq!((h.back(), h.forward()), (Some("a".into()), Some("b".into())));
    }

    #[test]
    fn type_and_size_read_like_explorers() {
        // the tests run in Russian (lang!() in a test build), like Explorer's own Type column
        assert_eq!(type_text("x", true), "Папка с файлами");
        assert_eq!(type_text("a.txt", false), "Файл TXT");
        assert_eq!(type_text("C:\\d\\b.tar.gz", false), "Файл GZ");
        assert_eq!(type_text(".gitignore", false), "Файл"); // a dot file has no extension
        assert_eq!(type_text("Makefile", false), "Файл");
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
        assert_eq!(size_text(3 << 30), "3.00 GB");
        assert_eq!(size_text(1023 << 30), "1023.00 GB");
        assert_eq!(size_text(7 << 38), "1.75 TB");
    }

    #[test]
    fn dates_are_formatted_and_zero_is_blank() {
        assert_eq!(date_text(0), "");
        let t = date_text(132_000_000_000_000_000); // some day in 2019, local time zone
        assert!(t.len() == 16 && t.starts_with("20"), "{t}");
    }

    #[test]
    fn protected_files_have_a_switch_of_their_own() {
        let (plain, hidden, system, protected) = (0x20, 0x2, 0x4, 0x6);
        let left_out = |show_hidden, show_system| [plain, hidden, system, protected].map(|a| concealed(a, show_hidden, show_system));
        assert_eq!(left_out(false, false), [false, true, false, true]);
        assert_eq!(left_out(true, false), [false, false, false, true]);
        assert_eq!(left_out(true, true), [false; 4]);
        assert_eq!(left_out(false, true), [false, true, false, true]); // only together with the hidden ones
    }

    #[test]
    fn show_hidden_persists_across_restarts_and_stays_in_sync_with_marker() {
        let dir = env::temp_dir().join(format!("rx-show-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let marker = dir.join("nested").join("show-hidden");

        // Fresh start without a marker defaults to hidden files off.
        let flag = AtomicBool::new(true);
        assert!(!load_show_hidden_from(&flag, &marker));
        assert!(!flag.load(Relaxed));

        // Toggling on writes the marker (creating missing parent folders) and survives a restart.
        assert!(toggle_show_hidden_at(&flag, &marker));
        assert!(flag.load(Relaxed));
        assert!(marker.exists());

        let restarted = AtomicBool::new(false);
        assert!(load_show_hidden_from(&restarted, &marker));
        assert!(restarted.load(Relaxed));

        // Another window that still had false locally keeps the marker present when toggled on.
        let stale = AtomicBool::new(false);
        assert!(toggle_show_hidden_at(&stale, &marker));
        assert!(stale.load(Relaxed));
        assert!(marker.exists());

        // Toggling off removes the marker and stays off after a restart.
        assert!(!toggle_show_hidden_at(&restarted, &marker));
        assert!(!restarted.load(Relaxed));
        assert!(!marker.exists());

        let restarted_off = AtomicBool::new(true);
        assert!(!load_show_hidden_from(&restarted_off, &marker));
        assert!(!restarted_off.load(Relaxed));

        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod search_tests {
    #[test]
    fn local_search_finds_names_below_the_folder() {
        let d = std::env::temp_dir().join(format!("rx-search-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"sub\deep")).unwrap();
        for f in [r"Report.txt", r"sub\notes.md", r"sub\deep\REPORT-2.pdf"] { std::fs::write(d.join(f), "x").unwrap(); }
        let (rows, cut, flipped) = super::local_search(&d, "report");
        let (wrong, _, was_flipped) = super::local_search(&d, "кузщке"); // "report" typed in the Russian layout
        let mut names: Vec<String> = rows.iter().map(|r| std::path::Path::new(&r.name).file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(names, ["REPORT-2.pdf", "Report.txt"]); // any case, any depth, absolute paths
        assert!(!cut && !flipped);
        assert!(was_flipped && wrong.len() == 2);
    }

    #[test]
    fn layout_flip_both_ways() {
        assert_eq!(super::flip_layout("сфкпщ"), "cargo");
        assert_eq!(super::flip_layout("ljrevtyns"), "документы");
        assert_eq!(super::flip_layout("Ыфму"), "Save");
    }
}

#[cfg(test)]
mod folder_change_tests {
    #[test]
    fn a_new_file_moves_the_folders_time() {
        let d = std::env::temp_dir().join(format!("winrust-changed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let before = super::changed_at(&d);
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(d.join("new.txt"), "x").unwrap();
        let after = super::changed_at(&d);
        let _ = std::fs::remove_dir_all(&d);
        assert_ne!(before, after);
    }
}
