use super::*;

// ---------- persistence ----------

pub(crate) fn file() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("WinRust").join(FILE) }

/// Pure: the saved text of the fences (fields tab-separated; a title's tabs become spaces, like the pins file's rules).
pub(crate) fn save_text(fences: &[Fence]) -> String {
    let mut s = String::new();
    for f in fences {
        s.push_str(&format!("fence\t{}\t{}\t{}\t{}\n", f.x, f.y, f.w, f.h));
        // its own line so builds before the active-tab memory keep reading this file (they ignore unknown lines)
        s.push_str(&format!("active\t{}\n", f.active));
        for sh in &f.sheets {
            let title = sh.title.replace('\t', " ");
            match &sh.folder {
                Some(dir) => {
                    s.push_str(&format!("sheet\t{}\tfolder\t{}\t{}\t{}\n", title, dir.to_string_lossy(), if sh.view == View::Icons { "icons" } else { "list" }, sh.scale));
                    // The folder stays live, but remember the user's manual/sorted display order of its known members.
                    for name in &sh.items { s.push_str(&format!("item\t{}\n", name.replace('\t', " "))); }
                }
                None => {
                    s.push_str(&format!("sheet\t{}\titems\t{}\t{}\n", title, if sh.view == View::Icons { "icons" } else { "list" }, sh.scale));
                    for i in &sh.items { s.push_str(&format!("item\t{}\n", i.replace('\t', " "))); }
                }
            }
        }
    }
    s
}

/// The icon size field of a saved sheet: a desktop preset in percent (75/85/100/125). Files from before the presets
/// stored pixels (16/32/48): they map onto the nearest preset, so an old fence keeps its size.
pub(crate) fn parse_scale(s: &str) -> u32 {
    let v = s.parse::<u32>().unwrap_or(100);
    match v {
        75 | 85 | 100 | 125 => v,
        0..=24 => 75,   // the old 16 px
        25..=40 => 100, // the old 32 px
        _ => 125,       // the old 48 px
    }
}

/// Pure: the fences of a saved text (unknown or short lines are skipped, so older and newer files both load).
pub(crate) fn load_text(s: &str) -> Vec<Fence> {
    let mut out: Vec<(Fence, Option<usize>)> = vec![]; // the saved active tab, None in files from before it was remembered
    for line in s.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "fence" if f.len() == 5 => {
                let n = |i: usize| f[i].parse::<i32>().unwrap_or(0);
                out.push((Fence { sheets: vec![], active: 0, x: n(1), y: n(2), w: n(3), h: n(4).max(sc(80)), hwnd: std::cell::Cell::new(0), sel: std::cell::RefCell::new(Selection::default()) }, None));
            }
            "active" if f.len() == 2 => {
                let Some((_, saved)) = out.last_mut() else { continue };
                *saved = Some(f[1].parse::<usize>().unwrap_or(0));
            }
            "sheet" if f.len() >= 5 => {
                let Some((last, _)) = out.last_mut() else { continue };
                if last.sheets.len() >= MAX_SHEETS { continue; }
                // `sheet <tab> title <tab> items <tab> view <tab> scale`, or `… folder <tab> path <tab> view <tab> scale`
                let (folder, view_s, scale_s) = if f[2] == "folder" {
                    (Some(PathBuf::from(f.get(3).copied().unwrap_or_default())), f.get(4).copied().unwrap_or("icons"), f.get(5).copied().unwrap_or("100"))
                } else {
                    (None, f.get(3).copied().unwrap_or("icons"), f.get(4).copied().unwrap_or("100"))
                };
                let view = if view_s == "list" { View::List } else { View::Icons };
                last.sheets.push(Sheet { title: f[1].into(), items: vec![], folder, view, scale: parse_scale(scale_s) });
            }
            "item" if f.len() == 2 => {
                let Some((last, _)) = out.last_mut() else { continue };
                if let Some(sh) = last.sheets.last_mut() { if sh.items.len() < 512 { sh.items.push(f[1].into()); } }
            }
            _ => {}
        }
    }
    out.retain(|(f, _)| !f.sheets.is_empty());
    out.into_iter().map(|(mut f, saved)| {
        // files from before the active tab was saved kept the old behaviour (the last sheet); a stale index is clamped
        f.active = saved.unwrap_or(f.sheets.len() - 1).min(f.sheets.len() - 1);
        // saved by an older build (or with fewer tabs): never come back narrower than its title controls
        f.w = f.w.max(min_fence_width(f.sheets.len()));
        // Mapping now defaults the tab title to the folder's own name. Migrate mirrors saved by earlier builds while
        // their title is still the generated blank-sheet name ("Fence 6" / "收纳格 6"); custom names are preserved.
        for sh in &mut f.sheets {
            if let Some(folder) = sh.folder.as_deref() {
                if looks_auto_sheet_title(&sh.title) {
                    if let Some(name) = folder_sheet_title(folder) { sh.title = name; }
                }
            }
        }
        f
    }).collect()
}

/// True for the names generated when adding a blank sheet (`<Fence word> <number>`), so a mirror created before the
/// default-title behavior can be renamed on load without overwriting a name the user chose deliberately.
pub(crate) fn looks_auto_sheet_title(title: &str) -> bool {
    let Some((prefix, number)) = title.rsplit_once(' ') else { return false };
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && matches!(prefix.to_lowercase().as_str(), "fence" | "收纳格" | "收納格")
}

/// Writes the fences to their file (the desktop's own names only: items keep living in the desktop folder).
pub(crate) fn save() {
    let text = FENCES.lock().map(|f| save_text(&f)).unwrap_or_default();
    let path = file();
    if let Some(dir) = path.parent() { let _ = fs::create_dir_all(dir); }
    let _ = fs::write(path, text);
}

/// The names the fences hold: the desktop listing hides them from the open desktop.
pub(crate) fn fenced_names() -> std::collections::HashSet<String> {
    FENCES.lock().map(|f| f.iter().flat_map(|f| f.sheets.iter().filter_map(|s| s.dir().is_none().then_some(&s.items)).flatten().cloned()).collect()).unwrap_or_default()
}