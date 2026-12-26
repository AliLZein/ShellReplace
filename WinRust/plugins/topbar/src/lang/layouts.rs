use super::*;
pub(super) type Choice = (HKL, Option<profile::Profile>);

pub(super) unsafe fn choices(own: bool) -> (Vec<Choice>, Choice) {
    let (layouts, app) = layouts();
    let current = if own { GetKeyboardLayout(0) } else { app };
    let active = profile::active(current);
    let mut list = Vec::new();
    for &k in &layouts {
        // Expand only a shared Chinese layout. Preserve distinct legacy HKLs.
        if k as usize & 0x3ff == LANG_CHINESE as usize
            && layouts.iter().filter(|&&h| h as u16 == k as u16).count() == 1
        {
            let tips = profile::enabled(k as u16);
            if !tips.is_empty() && (k != current || active.is_some_and(|a| tips.contains(&a))) {
                list.extend(tips.into_iter().map(|tip| (k, Some(tip))));
                continue;
            }
        }
        list.push((k, None));
    }
    let selected = if list.contains(&(current, active)) { active } else { None };
    (list, (current, selected))
}

/// The keyboard hook takes Win+Space for the bar also next to Explorer, whose own switcher can stop reacting until Explorer
/// is restarted. Explorer keeps the key only while `choices` could not tell every input method apart.
pub(crate) static OWN_SWITCH: AtomicBool = AtomicBool::new(false);

/// `next_lang` has another input method to go to. With only one, Win+Space is left to the programs that use it (PowerToys).
pub(crate) static CAN_SWITCH: AtomicBool = AtomicBool::new(true);

/// Whether the keyboard hook keeps Win+Space: there is something to switch to, and no system switcher that has to do it.
pub(crate) fn takes_win_space(can_switch: bool, system_switcher: bool, own_front: bool, own_switch: bool) -> bool {
    can_switch && (!system_switcher || own_front || own_switch)
}

/// Every language has at most one text service (IME): several of them share a layout, and a layout request cannot pick one.
pub(super) fn one_service_each(langs: &[u16], services: impl Fn(u16) -> usize) -> bool {
    langs.iter().all(|&lang| services(lang) < 2)
}

/// Asked again when the window in front or its layout changes: an input method was added in Settings meanwhile.
pub(super) unsafe fn update_own_switch(source: (isize, isize)) {
    thread_local!(static ASKED: Cell<(isize, isize)> = const { Cell::new((0, 0)) });
    if ASKED.replace(source) != source {
        let mut langs: Vec<u16> = layouts().0.into_iter().map(|k| k as u16).collect();
        langs.sort_unstable();
        langs.dedup();
        OWN_SWITCH.store(one_service_each(&langs, |lang| profile::enabled(lang).len()), Relaxed);
        CAN_SWITCH.store(choices(false).0.len() > 1, Relaxed);
    }
}

thread_local! {
    pub(crate) static LANG_TRY: Cell<(u32, usize, usize, isize)> = const { Cell::new((0, 0, 0, 0)) }; // (thread, layout before, layout asked for, window asked) of the last switch, checked by timer 7
}
use windows_sys::Win32::{System::SystemServices::LANG_CHINESE, UI::Input::Ime::ImmGetDefaultIMEWnd};

/// The installed keyboard layouts and the one the app in front uses.
pub(crate) unsafe fn layouts() -> (Vec<HKL>, HKL) {
    let mut l: [HKL; 32] = [null_mut(); 32];
    let n = GetKeyboardLayoutList(32, l.as_mut_ptr()).clamp(0, 32) as usize;
    (l[..n].to_vec(), GetKeyboardLayout(input_thread(app_window())))
}

/// The thread whose layout window `w` types with. A console window reports the thread of the program inside it, which has no
/// layout (0): its input runs in conhost, the owner of its IME window.
pub(super) unsafe fn input_thread(w: HWND) -> u32 {
    let tid = GetWindowThreadProcessId(w, null_mut());
    if GetKeyboardLayout(tid).is_null() {
        let ime = ImmGetDefaultIMEWnd(w);
        if !ime.is_null() {
            return GetWindowThreadProcessId(ime, null_mut());
        }
    }
    tid
}

/// How an HKL points at a KLID: a direct 16-bit id (`%08X`), or a `Layout Id` to look up under Keyboard Layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KlidHint {
    Direct(u16),
    LayoutId(u16),
}

/// The KLID lookup key for an HKL's low 32 bits (no registry, no activation).
pub(crate) fn klid_hint(hkl: u32) -> KlidHint {
    let device = ((hkl >> 16) & 0xffff) as u16;
    let lang = (hkl & 0xffff) as u16;
    if device & 0xf000 == 0xf000 {
        KlidHint::LayoutId(device & 0x0fff)
    } else if device != 0 {
        KlidHint::Direct(device)
    } else {
        KlidHint::Direct(lang)
    }
}

fn klid_path(klid: &str) -> String {
    format!(r"HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\{klid}")
}

/// KLID whose `Layout Id` matches `layout_id` (the 0xFxxx HKL form).
fn klid_by_layout_id(layout_id: u16) -> Option<String> {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut k = null_mut();
        let path = wide(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts");
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return None;
        }
        let mut name = [0u16; 256];
        let mut i = 0u32;
        let found = loop {
            let mut nl = name.len() as u32;
            if RegEnumKeyExW(k, i, name.as_mut_ptr(), &mut nl, null_mut(), null_mut(), null_mut(), null_mut()) != 0 {
                break None;
            }
            let sub = String::from_utf16_lossy(&name[..nl as usize]);
            let lid = winrust_common::reg::get_text(&klid_path(&sub), "Layout Id").and_then(|s| u16::from_str_radix(s.trim(), 16).ok());
            if lid == Some(layout_id) {
                break Some(sub.to_ascii_uppercase());
            }
            i += 1;
        };
        RegCloseKey(k);
        found
    }
}

pub(super) fn klid_of(hkl: u32) -> Option<String> {
    match klid_hint(hkl) {
        KlidHint::Direct(id) => Some(format!("{id:08X}")),
        KlidHint::LayoutId(id) => klid_by_layout_id(id),
    }
}

/// Localized keyboard name: `Layout Display Name` via SHLoadIndirectString, else English `Layout Text`.
fn layout_label(klid: &str) -> Option<String> {
    let path = klid_path(klid);
    if let Some(indirect) = winrust_common::reg::get_text(&path, "Layout Display Name").filter(|s| !s.is_empty()) {
        let mut buf = [0u16; 256];
        let src = wide(&indirect);
        if unsafe { SHLoadIndirectString(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, null()) } >= 0 {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..n]);
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    winrust_common::reg::get_text(&path, "Layout Text").filter(|s| !s.is_empty())
}

/// Short tag for the menu/bar: language abbrev for the default layout, else from the layout DLL
/// (`KBDROPR` → `ROP` for Romanian Programmers; language `ROM` alone was wrong).
pub(crate) fn layout_short(klid: &str, lang_short: &str) -> String {
    let variant = u16::from_str_radix(klid.get(..4).unwrap_or("0"), 16).unwrap_or(0);
    if variant == 0 {
        return lang_short.to_string();
    }
    keyboard_tag(klid).unwrap_or_else(|| lang_short.to_string())
}

/// A keyboard's short tag from its layout DLL: `KBDUK` → `UK`, `KBDROPR` → `ROP`.
pub(super) fn keyboard_tag(klid: &str) -> Option<String> {
    let file = winrust_common::reg::get_text(&klid_path(klid), "Layout File").unwrap_or_default();
    let stem = file.rsplit(['\\', '/']).next().unwrap_or(&file);
    let stem = stem.strip_suffix(".dll").or_else(|| stem.strip_suffix(".DLL")).unwrap_or(stem);
    let body = stem.strip_prefix("KBD").or_else(|| stem.strip_prefix("kbd")).unwrap_or(stem);
    let tag: String = body.chars().take(3).collect::<String>().to_uppercase();
    (tag.len() >= 2).then_some(tag)
}

pub(super) fn lang_short_of(lang: u32) -> String {
    let mut b = [0u16; 16];
    let n = unsafe { GetLocaleInfoW(lang, 3, b.as_mut_ptr(), 16) }.max(1) as usize - 1; // LOCALE_SABBREVLANGNAME
    let s = String::from_utf16_lossy(&b[..n]).to_uppercase();
    if s == "ENU" { "ENG".into() } else { s }
}

/// The language's name as Windows' own switcher says it: by the tag it has in the user's language list, where a language
/// chosen without a region ("ja") is not named after one ("Japanese", not "Japanese (Japan)").
pub(super) fn language_name(lang: u16) -> String {
    let listed = winrust_common::reg::get_multi(r"HKCU\Control Panel\International\User Profile", "Languages");
    let tag = listed.into_iter().map(|t| wide(&t)).find(|t| unsafe { LocaleNameToLCID(t.as_ptr(), 0) } as u16 == lang);
    let mut b = [0u16; 128];
    let n = unsafe {
        match tag {
            Some(t) => GetLocaleInfoEx(t.as_ptr(), 2, b.as_mut_ptr(), 128), // LOCALE_SLOCALIZEDDISPLAYNAME
            None => GetLocaleInfoW(lang.into(), 2, b.as_mut_ptr(), 128),
        }
    };
    String::from_utf16_lossy(&b[..n.max(1) as usize - 1])
}

static LAYOUT_NAMES: Mutex<Vec<(usize, String, String)>> = Mutex::new(Vec::new());

/// Keyboard layout name and its short tag ("ROP", "ITA", …), cached per HKL so polling never hits the registry.
pub(crate) unsafe fn layout_names(k: HKL) -> (String, String) {
    let key = k as usize;
    if let Some((_, name, short)) = LAYOUT_NAMES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(h, _, _)| *h == key) {
        return (name.clone(), short.clone());
    }
    let bits = key as u32;
    let lang = bits & 0xffff;
    let lang_short = lang_short_of(lang);
    let get_lang_name = || {
        let mut b = [0u16; 96];
        let n = GetLocaleInfoW(lang, 2, b.as_mut_ptr(), 96).max(1) as usize - 1; // LOCALE_SLOCALIZEDDISPLAYNAME
        String::from_utf16_lossy(&b[..n])
    };
    let pair = match klid_of(bits) {
        Some(id) => {
            let name = layout_label(&id).unwrap_or_else(get_lang_name);
            let short = layout_short(&id, &lang_short);
            (name, short)
        }
        None => (get_lang_name(), lang_short),
    };
    let mut cache = LAYOUT_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if !cache.iter().any(|(h, _, _)| *h == key) {
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.push((key, pair.0.clone(), pair.1.clone()));
    }
    pair
}
