//! Optional application groups in the desktop background menu.
use crate::*;
use std::io::Read;

mod registration;
use registration::{Owner, parse};
use menu::assets::{is_local, open_local};

// Keep our IDs below the layout and ShellNew ranges.
const FIRST: i32 = 100;
const MAX_GROUPS: usize = 16;
const MAX_BYTES: u64 = 16 * 1024;

impl Owner {
    fn alive(self) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(self.hwnd as HWND, &mut pid) != 0 && pid == self.pid }
    }
}

fn read(path: &Path, max: u64) -> Option<String> {
    let mut text = String::new();
    open_local(path, max)?.take(max + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= max).then_some(text)
}

fn local_dir(path: &Path) -> bool { fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && is_local(&m)) }

fn appearance_width(dir: &Path) -> Option<i32> {
    let width = read(&dir.join("width.txt"), 16)?.trim().parse().ok()?;
    (100..=600).contains(&width).then_some(width)
}

fn direct_placement(dir: &Path) -> bool {
    read(&dir.join("placement.txt"), 16).is_some_and(|text| text.trim() == "direct")
}

struct Command { exe: PathBuf, owner: Option<Owner>, args: Vec<String> }

#[derive(Default)]
pub(super) struct Menu(Vec<Command>);

impl Menu {
    pub(super) unsafe fn append(&mut self, parent: HMENU) {
        let Some(dir) = env::var_os("LOCALAPPDATA") else { return };
        unsafe { self.append_from(parent, &PathBuf::from(dir).join(r"WinRust\desktop-menu.d")); }
    }

    unsafe fn append_from(&mut self, parent: HMENU, dir: &Path) {
        if !local_dir(dir) { return; }
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut paths: Vec<_> = entries.flatten().filter_map(|entry| {
            let path = entry.path();
            (path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("tsv")) && entry.file_type().ok()?.is_file()).then_some(path)
        }).collect();
        paths.sort_unstable();
        let mut added = 0;
        for path in paths {
            if let Some(text) = read(&path, MAX_BYTES) {
                let style = path.with_extension("appearance");
                added += usize::from(unsafe { self.append_group(parent, &text, Some(&style)) });
                if added == MAX_GROUPS { break; }
            }
        }
    }

    unsafe fn append_group(&mut self, parent: HMENU, text: &str, style: Option<&Path>) -> bool {
        let Some(group) = parse(text) else { return false };
        if group.owner.is_some_and(|owner| !owner.alive()) { return false; }
        let style = style.filter(|dir| local_dir(dir));
        let direct = group.actions.len() == 1 && style.is_some_and(direct_placement);
        let target = if direct { parent } else { unsafe { CreatePopupMenu() } };
        if target.is_null() { return false; }
        let before = self.0.len();
        let width = if direct { None } else { style.and_then(appearance_width) };
        for (index, action) in group.actions.into_iter().enumerate() {
            let count = unsafe { GetMenuItemCount(target) };
            unsafe { menu::item(target, FIRST as usize + self.0.len(), "", action.label, false); }
            if unsafe { GetMenuItemCount(target) } > count {
                unsafe { menu::set_appearance(style.map(|dir| dir.join(format!("{}.png", index + 1))), width); }
                self.0.push(Command { exe: group.exe.to_owned(), owner: group.owner, args: action.args.into_iter().map(str::to_owned).collect() });
            }
        }
        if direct { return self.0.len() != before; }
        let count = unsafe { GetMenuItemCount(parent) };
        if self.0.len() != before {
            unsafe { menu::submenu(parent, "\u{E71D}", group.label, target); }
            if unsafe { GetMenuItemCount(parent) } > count {
                unsafe { menu::set_appearance(style.map(|dir| dir.join("group.png")), None); }
                return true;
            }
        }
        self.0.truncate(before);
        unsafe { DestroyMenu(target); }
        false
    }

    pub(super) fn run(&self, h: HWND, id: i32) -> bool {
        let Some(Command { exe, owner, args }) = id.checked_sub(FIRST).and_then(|i| self.0.get(i as usize)) else { return false };
        if owner.is_none_or(Owner::alive) {
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            if !winrust_common::launch::executable_args(exe, &args) {
                warn(h, &exe.to_string_lossy());
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_registrations_are_not_crowded_out_by_stale_files() {
        let dir = env::temp_dir().join(format!("winrust-menu-scan-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for i in 0..64 {
            fs::create_dir(dir.join(format!("old-{i}.appearance"))).unwrap();
            fs::write(dir.join(format!("old-{i}.tsv")), "App\t1\t1\nC:\\app.exe\nRun").unwrap();
        }
        for i in 0..=MAX_GROUPS {
            fs::write(dir.join(format!("valid-{i:02}.tsv")), format!("App\nC:\\app.exe\nRun\t{i}")).unwrap();
        }
        unsafe {
            let parent = CreatePopupMenu();
            assert!(!parent.is_null());
            let mut choices = Menu::default();
            choices.append_from(parent, &dir);
            assert_eq!(GetMenuItemCount(parent), MAX_GROUPS as i32);
            assert_eq!(choices.0[0].args, ["0"]);
            assert_eq!(choices.0.last().unwrap().args, [(MAX_GROUPS - 1).to_string()]);
            DestroyMenu(parent);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_configured_submenus_override_width() {
        use windows_sys::Win32::UI::Controls::{MEASUREITEMSTRUCT, ODT_MENU};
        let dir = env::temp_dir().join(format!("winrust-menu-width-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(appearance_width(&dir), None);
        fs::write(dir.join("width.txt"), "9000").unwrap();
        assert_eq!(appearance_width(&dir), None);
        fs::write(dir.join("width.txt"), "240\r\n").unwrap();
        assert_eq!(appearance_width(&dir), Some(240));
        unsafe {
            let parent = CreatePopupMenu();
            assert!(!parent.is_null());
            let mut choices = Menu::default();
            let registration = "App\nC:\\app.exe\nRun\t--arg\nOther";
            assert!(choices.append_group(parent, registration, Some(&dir)));
            assert!(choices.append_group(parent, registration, None));
            let measure = |m, row| {
                let mut item = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_DATA, ..Default::default() };
                assert_ne!(GetMenuItemInfoW(m, row, 1, &mut item), 0);
                let mut measured = MEASUREITEMSTRUCT { CtlType: ODT_MENU, itemData: item.dwItemData, ..Default::default() };
                assert!(menu::message(ptr::null_mut(), WM_MEASUREITEM, &mut measured as *mut _ as LPARAM));
                (measured.itemWidth, measured.itemHeight)
            };
            let custom = measure(GetSubMenu(parent, 0), 0);
            let stock = measure(GetSubMenu(parent, 1), 0);
            assert!(custom.0 > stock.0);
            assert_eq!(custom, measure(GetSubMenu(parent, 0), 1));
            assert_eq!(custom.1, stock.1);
            assert_eq!(measure(parent, 0), measure(parent, 1));
            DestroyMenu(parent);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn direct_placement_uses_action_label_and_id_only_for_a_single_action() {
        let dir = env::temp_dir().join(format!("winrust-menu-direct-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let placement = dir.join("placement.txt");
        let one = "App\nC:\\app.exe\nOpen notes\t--open\twith spaces";
        unsafe {
            let parent = CreatePopupMenu();
            assert!(!parent.is_null());
            let mut choices = Menu::default();
            assert!(choices.append_group(parent, one, Some(&dir)));
            assert!(!GetSubMenu(parent, 0).is_null());
            fs::write(&placement, "unknown").unwrap();
            assert!(choices.append_group(parent, one, Some(&dir)));
            assert!(!GetSubMenu(parent, 1).is_null());
            fs::write(&placement, "direct\r\n").unwrap();
            assert!(choices.append_group(parent, one, Some(&dir)));
            assert!(GetSubMenu(parent, 2).is_null());
            assert_eq!(GetMenuItemID(parent, 2), (FIRST + 2) as u32);
            let mut label = [0u16; 64];
            let len = GetMenuStringW(parent, 2, label.as_mut_ptr(), label.len() as i32, MF_BYPOSITION);
            assert_eq!(String::from_utf16_lossy(&label[..len as usize]), "Open notes");
            assert_eq!(choices.0[2].args, ["--open", "with spaces"]);
            assert!(choices.append_group(parent, &format!("{one}\nExit"), Some(&dir)));
            let sub = GetSubMenu(parent, 3);
            assert_eq!(GetMenuItemCount(sub), 2);
            assert_eq!(GetMenuItemID(sub, 0), (FIRST + 3) as u32);
            DestroyMenu(parent);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn menu_omits_invalid_or_dead_groups_and_does_not_claim_other_ids() {
        unsafe {
            let parent = CreatePopupMenu();
            assert!(!parent.is_null());
            let mut choices = Menu::default();
            choices.append_group(parent, "App\t1\t1\nC:\\app.exe\nRun", None);
            choices.append_group(parent, "App\nrun.cmd\nRun", None);
            assert_eq!(GetMenuItemCount(parent), 0);
            choices.append_group(parent, "App\nC:\\app.exe\nRun\t--arg\nOther", None);
            assert_eq!(GetMenuItemCount(parent), 1);
            let sub = GetSubMenu(parent, 0);
            assert_eq!(GetMenuItemCount(sub), 2);
            assert_eq!(GetMenuItemID(sub, 1), FIRST as u32 + 1);
            assert!(!choices.run(ptr::null_mut(), 0));
            assert!(!choices.run(ptr::null_mut(), 1000));

            let hwnd = CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), 0, 0, 0, 0, 0,
                HWND_MESSAGE, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            assert!(!hwnd.is_null());
            let owned = format!("Owned App\t{}\t{}\nC:\\app.exe\nRun", std::process::id(), hwnd as usize);
            assert!(choices.append_group(parent, &owned, None));
            assert_ne!(DestroyWindow(hwnd), 0);
            // An open popup may outlive its owner. Its stale action must still be consumed.
            assert!(choices.run(ptr::null_mut(), FIRST + 2));
            DestroyMenu(parent);
        }
    }
}
