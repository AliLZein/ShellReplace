use crate::{win, Launcher, Tile};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{cell::RefCell, collections::BTreeMap, path::Path, rc::Rc};

// name -> (shortcut path, icon)
type Apps = Rc<RefCell<Vec<(String, String, slint::Image)>>>;

fn scan(dir: &Path, found: &mut BTreeMap<String, (String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            scan(&path, found);
        } else if path.extension().is_some_and(|e| ["lnk", "url", "exe", "appref-ms"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let key = name.to_lowercase();
            if !key.contains("uninstall") {
                found.insert(key, (name, path.to_string_lossy().into_owned()));
            }
        }
    }
}

const STEAM_EXE: &str = r"C:\Program Files (x86)\Steam\steam.exe";

/// Every installed Steam game, including ones with no shortcut.
fn steam_games(found: &mut BTreeMap<String, (String, String)>) {
    let mut libraries = vec![r"C:\Program Files (x86)\Steam".to_string()];
    let vdf = std::fs::read_to_string(format!(r"{}\steamapps\libraryfolders.vdf", libraries[0])).unwrap_or_default();
    for line in vdf.lines() {
        if let Some(("path", path)) = pair(line) {
            libraries.push(path.replace(r"\\", r"\"));
        }
    }
    for library in libraries {
        let Ok(entries) = std::fs::read_dir(Path::new(&library).join("steamapps")) else { continue };
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_some_and(|e| e == "acf") {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let get = |key: &str| text.lines().filter_map(pair).find(|(k, _)| *k == key).map(|(_, v)| v.to_string());
                if let (Some(id), Some(name)) = (get("appid"), get("name")) {
                    found.insert(name.to_lowercase(), (name, format!("steam://rungameid/{id}")));
                }
            }
        }
    }
}

// A `"key"  "value"` line
fn pair(line: &str) -> Option<(&str, &str)> {
    let mut parts = line.split('"');
    Some((parts.nth(1)?, parts.nth(1)?))
}

/// Names and paths of the files in your personal folders.
fn index(dir: &Path, depth: u32, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if out.len() >= 30_000 || name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let path = entry.path();
        out.push((name.to_lowercase(), path.to_string_lossy().into_owned()));
        if depth > 0 && entry.file_type().is_ok_and(|t| t.is_dir()) {
            index(&path, depth - 1, out);
        }
    }
}

fn files() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for var in ["USERPROFILE", "OneDrive"] {
        if let Ok(root) = std::env::var(var) {
            for folder in ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music"] {
                index(&Path::new(&root).join(folder), 4, &mut out);
            }
        }
    }
    out
}

/// Adds the built WinRust utilities to the launcher without starting competing shell bars.
fn winrust_tools(found: &mut BTreeMap<String, (String, String)>) {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let tools = [
        ("Rust Explorer", "rust-explorer.exe"),
        ("Rust Settings", "rust-settings.exe"),
        ("WinRust Task Manager", "rtaskmgr-win32.exe"),
        ("WinTools", "wintools.exe"),
        ("WinRust Plugin Launcher", "plugin-launcher.exe"),
        ("Disk Usage", "rs-du.exe"),
        ("Photo Viewer", "photoview.exe"),
        ("Wallpaper", "rs-wallpaper.exe"),
        ("Debloat", "debloat.exe"),
        ("Purge", "purge.exe"),
        ("Rust Shortcuts", "rust-shortcuts.exe"),
        ("Oxid Settings", "oxid-settings.exe"),
        ("Spotify Bar", "view-bar-spotify.exe"),
        ("Rusty Lyrics", "rusty-lyrics.exe"),
        ("WizTree", "wiztree.exe"),
    ];
    let mut roots = vec![dir.to_path_buf()];
    if let Some(repo) = dir.parent().and_then(Path::parent) {
        roots.push(repo.join(r"WinRust\target\release"));
    }
    for root in &roots {
        for (display_name, filename) in tools {
            let path = root.join(filename);
            if path.is_file() {
                found.entry(display_name.to_lowercase()).or_insert_with(|| {
                    (display_name.to_string(), path.to_string_lossy().into_owned())
                });
            }
        }
    }
    // Without the external Rust Explorer, offer the built-in Files window.
    if !roots.iter().any(|root| root.join("rust-explorer.exe").is_file()) {
        found.insert(
            "files".to_string(),
            ("Files".to_string(), crate::files::THIS_PC.to_string()),
        );
    }
}

fn load() -> Vec<(String, String, slint::Image)> {
    let mut found = BTreeMap::new();
    winrust_tools(&mut found);
    steam_games(&mut found);
    for var in ["ProgramData", "APPDATA"] {
        if let Ok(root) = std::env::var(var) {
            scan(&Path::new(&root).join(r"Microsoft\Windows\Start Menu\Programs"), &mut found);
        }
    }
    for var in ["USERPROFILE", "PUBLIC", "OneDrive"] {
        if let Ok(root) = std::env::var(var) {
            scan(&Path::new(&root).join("Desktop"), &mut found);
        }
    }
    let steam = win::icon(STEAM_EXE).unwrap_or_default();
    let mut items: BTreeMap<String, (String, String, slint::Image)> = found
        .into_iter()
        .map(|(key, (name, path))| {
            let icon = if path.starts_with("steam:") {
                steam.clone()
            } else if path == crate::files::THIS_PC {
                let exe = std::env::current_exe().unwrap_or_default();
                let exe_s = exe.to_string_lossy().into_owned();
                win::icon(&exe_s)
                    .or_else(|| win::file_icon(&exe_s))
                    .or_else(|| win::icon(r"C:\Windows\explorer.exe"))
                    .unwrap_or_default()
            } else {
                win::launcher_icon(&path).unwrap_or_default()
            };
            (key, (name, path, icon))
        })
        .collect();

    // Add every app from `shell:AppsFolder` (Microsoft Store / UWP / MSIX apps like Spotify,
    // Calculator, Camera, ChatGPT, Clock, Windows Store, Settings, PWAs, etc.).
    // Launcher tiles are 36x36 logical px, so 64x64 keeps them crisp at ~4x lower RAM than 128x128.
    for (name, path, icon) in win::shell_apps(64) {
        let key = name.to_lowercase();
        if key.contains("uninstall") {
            continue;
        }
        items.entry(key).or_insert((name, path, icon));
    }

    items.into_values().collect()
}

fn search_score(name: &str, query: &str) -> Option<u8> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let lower = name.to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        return Some(0);
    }
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    let compact_name: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    let compact_query: String = query.chars().filter(|c| c.is_alphanumeric()).collect();
    if lower.starts_with(&query) {
        Some(0)
    } else if words.iter().any(|word| word.starts_with(&query)) {
        Some(1)
    } else if compact_query.chars().count() >= 2 && initials.starts_with(&compact_query) {
        Some(2)
    } else if terms.len() > 1 && terms.iter().all(|term| words.iter().any(|word| word.starts_with(term))) {
        Some(3)
    } else if lower.contains(&query) || (!compact_query.is_empty() && compact_name.contains(&compact_query)) {
        Some(4)
    } else {
        None
    }
}

fn item_search_score(item: &Item, query: &str) -> Option<u8> {
    let name_score = search_score(&item.0, query);
    let path_score = Path::new(&item.1)
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| search_score(name, query));
    match (name_score, path_score) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(score), None) | (None, Some(score)) => Some(score),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, item_search_score, search_score};

    #[test]
    fn search_matches_abbreviations_and_reordered_terms() {
        assert_eq!(search_score("Visual Studio Code", "vsc"), Some(2));
        assert_eq!(search_score("Visual Studio Code", "code visual"), Some(3));
        assert_eq!(search_score("Visual Studio Code", "  visual studio  "), Some(0));
        assert_eq!(search_score("Visual Studio Code", "notepad"), None);
    }

    #[test]
    fn search_also_matches_the_shortcut_or_executable_name() {
        let item: Item = ("Calculator".into(), r"C:\Apps\calc-pro.exe".into(), Default::default());
        assert_eq!(item_search_score(&item, "calc"), Some(0));
    }
}

type Item = (String, String, slint::Image);

#[derive(Default)]
struct Grid {
    tiles: Vec<Tile>,
    paths: Vec<String>,
    y: f32,
}

impl Grid {
    fn section(&mut self, title: &str, items: Vec<Item>) {
        if items.is_empty() {
            return;
        }
        self.tiles.push(Tile { name: title.into(), icon: Default::default(), x: 0.0, y: self.y, header: true });
        self.paths.push(String::new());
        self.y += 28.0;
        let rows = items.len().div_ceil(6);
        for (i, (name, path, icon)) in items.into_iter().enumerate() {
            self.tiles.push(Tile { name: name.into(), icon, x: (i % 6) as f32 * 108.0, y: self.y + (i / 6) as f32 * 92.0, header: false });
            self.paths.push(path);
        }
        self.y += rows as f32 * 92.0 + 8.0;
    }
}

fn recent_file() -> std::path::PathBuf {
    Path::new(&std::env::var("APPDATA").unwrap_or_default()).join("topbar_recent.txt")
}

fn recent() -> Vec<String> {
    std::fs::read_to_string(recent_file()).unwrap_or_default().lines().map(String::from).collect()
}

fn file_item(path: &str) -> Item {
    let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned();
    (name, path.to_string(), win::launcher_icon(path).unwrap_or_default())
}

fn on_desktop(path: &str) -> bool {
    path.to_lowercase().contains(r"\desktop\")
}

fn build(apps: &[Item], files_index: &std::cell::OnceCell<Vec<(String, String)>>, text: &str) -> Grid {
    let query = text.trim().to_lowercase();
    let mut matching: Vec<&Item> = apps.iter().filter(|a| item_search_score(a, &query).is_some()).collect();
    matching.sort_by_key(|a| (item_search_score(a, &query).unwrap_or(u8::MAX), a.0.to_lowercase()));
    let top = (!query.is_empty()).then(|| matching.first().map(|a| (*a).clone())).flatten();
    if top.is_some() {
        matching.remove(0);
    }
    let pick = |keep: &dyn Fn(&str) -> bool| -> Vec<Item> { matching.iter().filter(|a| keep(&a.1)).map(|a| (*a).clone()).collect() };
    let mut desktop = pick(&|p| on_desktop(p));
    let games = pick(&|p| p.starts_with("steam:"));
    let others = pick(&|p| !on_desktop(p) && !p.starts_with("steam:"));
    let is_shortcut = |p: &str| p.ends_with(".lnk") || p.ends_with(".url") || p.ends_with(".exe");

    let mut grid = Grid::default();
    if query.is_empty() {
        let recents = recent()
            .iter()
            .filter_map(|p| apps.iter().find(|a| &a.1 == p).cloned().or_else(|| Path::new(p).exists().then(|| file_item(p))))
            .collect();
        grid.section("Recent", recents);
        let mut loose = Vec::new();
        for var in ["USERPROFILE", "OneDrive"] {
            if let Ok(root) = std::env::var(var) {
                index(&Path::new(&root).join("Desktop"), 0, &mut loose);
            }
        }
        desktop.extend(loose.iter().filter(|(n, _)| !is_shortcut(n) && n != "desktop.ini").map(|(_, p)| file_item(p)));
        grid.section("Desktop", desktop);
        grid.section("Games", games);
        grid.section("Apps", others);
    } else {
        if let Some(answer) = calculate(text) {
            let icon = win::icon(r"C:\Windows\System32\calc.exe").unwrap_or_default();
            grid.section("Answer", vec![(format!("= {answer}"), String::new(), icon)]);
        }
        if let Some(best) = top {
            grid.section("Top result", vec![best]);
        }
        grid.section("Apps", others);
        grid.section("Games", games);
        let mut documents = Vec::new();
        if query.chars().count() >= 2 {
            let found = files_index.get_or_init(files).iter().filter(|(n, _)| n.contains(&query) && !is_shortcut(n));
            for (_, path) in found.take(36) {
                if on_desktop(path) {
                    desktop.push(file_item(path));
                } else {
                    documents.push(file_item(path));
                }
            }
        }
        grid.section("Desktop", desktop);
        grid.section("Files", documents);
        let encoded: String = text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let icon = win::icon(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe").unwrap_or_default();
        grid.section("Web", vec![("Search web".into(), format!("https://www.google.com/search?q={encoded}"), icon)]);
    }
    grid
}

pub fn setup(launcher: &Launcher) {
    let apps: Apps = Default::default();
    let visible: Rc<RefCell<Vec<String>>> = Default::default();
    let indexed: std::cell::OnceCell<Vec<(String, String)>> = Default::default();

    let (weak, all, shown) = (launcher.as_weak(), apps.clone(), visible.clone());
    launcher.on_search(move |text| {
        let Some(launcher) = weak.upgrade() else { return };
        if all.borrow().is_empty() {
            *all.borrow_mut() = load();
        }
        let grid = build(&all.borrow(), &indexed, &text);
        launcher.set_selected(grid.paths.iter().position(|p| !p.is_empty()).map_or(-1, |i| i as i32));
        *shown.borrow_mut() = grid.paths;
        launcher.set_content(grid.y);
        launcher.set_tiles(ModelRc::from(Rc::new(VecModel::from(grid.tiles))));
    });

    // Left and right go tile by tile (1), up and down row by row (2), skipping headings
    let weak = launcher.as_weak();
    launcher.on_step(move |by| {
        let Some(launcher) = weak.upgrade() else { return };
        let tiles = launcher.get_tiles();
        let apps: Vec<(i32, Tile)> = (0..tiles.row_count())
            .filter_map(|i| tiles.row_data(i).filter(|t| !t.header).map(|t| (i as i32, t)))
            .collect();
        let Some(at) = apps.iter().position(|(i, _)| *i == launcher.get_selected()) else { return };
        let here = &apps[at].1;
        let next = match by {
            1 => apps.get(at + 1),
            -1 => at.checked_sub(1).and_then(|i| apps.get(i)),
            _ => {
                let down = by > 0;
                let beyond = apps.iter().filter(|(_, t)| if down { t.y > here.y } else { t.y < here.y });
                // The closest row first, then the closest column
                beyond.min_by_key(|(_, t)| (((t.y - here.y).abs()) as i32, ((t.x - here.x).abs()) as i32))
            }
        };
        if let Some((index, tile)) = next {
            launcher.set_selected(*index);
            launcher.invoke_reveal(tile.y);
        }
    });

    let paths = visible.clone();
    launcher.on_pin(move |i| {
        if let Some(path) = paths.borrow().get(i as usize) {
            crate::pins::toggle(path);
        }
    });

    let weak = launcher.as_weak();
    launcher.on_open(move |i| {
        let paths = visible.borrow();
        // -1 means Enter: open the first result
        let chosen = if i < 0 { paths.iter().find(|p| !p.is_empty()) } else { paths.get(i as usize).filter(|p| !p.is_empty()) };
        let Some(path) = chosen else { return };
        if let Some(launcher) = weak.upgrade().filter(|l| l.get_adding()) {
            // Stays open, so several apps can be changed in one go
            let name = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let before = crate::pins::contains(path);
            crate::pins::toggle(path);
            let message = match (before, crate::pins::contains(path)) {
                (false, true) => format!("Added {name}"),
                (true, false) => format!("Removed {name}"),
                _ => format!("{name} can't be added to the dock"),
            };
            launcher.set_hint(message.into());
            return;
        }
        win::open(path);
        if !path.starts_with("https:") {
            let mut list = recent();
            list.retain(|p| p != path);
            list.insert(0, path.clone());
            list.truncate(6);
            let _ = std::fs::write(recent_file(), list.join("\n"));
        }
        if let Some(launcher) = weak.upgrade() {
            let _ = launcher.hide();
        }
    });

    launcher.on_power(|i| {
        let (program, args): (&str, &[&str]) = match i {
            0 => ("rundll32.exe", &["user32.dll,LockWorkStation"]),
            1 => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
            2 => ("shutdown.exe", &["/r", "/t", "0"]),
            _ => ("shutdown.exe", &["/s", "/t", "0"]),
        };
        let _ = std::process::Command::new(program).args(args).spawn();
    });

    launcher.on_check_updates(move || {
        let exe = std::env::current_exe().unwrap_or_default();
        let exe_dir = exe.parent().unwrap_or(std::path::Path::new("")).to_path_buf();
        let update_dir = exe_dir.join("update");
        let _ = std::fs::create_dir_all(&update_dir);
        match crate::update::check_for_updates("origin", "main") {
            Some(true) => {
                let _ = crate::update::install_update(&exe_dir, &update_dir);
            }
            Some(false) => {
                // Already up to date - could show a toast
            }
            None => {
                // Failed to check
            }
        }
    });

    let weak = launcher.as_weak();
    launcher.on_dismiss(move || {
        if let Some(launcher) = weak.upgrade() {
            let _ = launcher.hide();
        }
    });
}

/// Works out sums such as 12*(3+4). None if the text isn't one.
fn calculate(text: &str) -> Option<f64> {
    let s: Vec<u8> = text.bytes().filter(|b| *b != b' ').collect();
    if !s.iter().any(|b| b"+-*/".contains(b)) {
        return None;
    }
    let mut at = 0;
    let value = sum(&s, &mut at, 0)?;
    (at == s.len() && value.is_finite()).then_some(value)
}

fn sum(s: &[u8], at: &mut usize, level: u8) -> Option<f64> {
    if level == 2 {
        if s.get(*at) == Some(&b'-') {
            *at += 1;
            return Some(-sum(s, at, 2)?);
        }
        if s.get(*at) == Some(&b'(') {
            *at += 1;
            let v = sum(s, at, 0)?;
            (s.get(*at) == Some(&b')')).then_some(())?;
            *at += 1;
            return Some(v);
        }
        let start = *at;
        while s.get(*at).is_some_and(|b| b.is_ascii_digit() || *b == b'.') {
            *at += 1;
        }
        return std::str::from_utf8(&s[start..*at]).ok()?.parse().ok();
    }
    let ops: &[u8] = if level == 0 { b"+-" } else { b"*/" };
    let mut v = sum(s, at, level + 1)?;
    while let Some(&op) = s.get(*at).filter(|b| ops.contains(b)) {
        *at += 1;
        let next = sum(s, at, level + 1)?;
        match op {
            b'+' => v += next,
            b'-' => v -= next,
            b'*' => v *= next,
            _ => v /= next,
        }
    }
    Some(v)
}
