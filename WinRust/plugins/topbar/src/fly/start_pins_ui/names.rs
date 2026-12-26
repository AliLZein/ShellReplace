//! Display name resolution for pinned Start menu apps, including UWP (`shell:AppsFolder\...`) AUMIDs.

use super::*;

static SHELL_PIN_NAMES: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

fn shell_pin_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    SHELL_PIN_NAMES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns the AUMID portion of a `shell:AppsFolder\<AUMID>` path (case-insensitive prefix).
pub(in crate::fly) fn strip_apps_folder_prefix(path: &str) -> Option<&str> {
    let trimmed = path.trim();
    const PREFIX: &str = r"shell:appsfolder\";
    trimmed
        .get(..PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(PREFIX))
        .map(|_| trimmed[PREFIX.len()..].trim())
        .filter(|rest| !rest.is_empty())
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn split_camel_words(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        if c == '.' || c == '_' || c == '-' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            continue;
        }
        if i > 0 && c.is_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if (prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower))
                && !out.ends_with(' ')
            {
                out.push(' ');
            }
        }
        out.push(c);
    }
    let trimmed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    capitalize_first(&trimmed)
}

/// Offline fallback display name for an AUMID when neither the indexed app list nor the Windows Shell has it.
/// Avoids `Path::file_stem()` returning `"Microsoft"` on dotted package family names.
pub(in crate::fly) fn aumid_fallback_name(aumid: &str) -> String {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let before_bang = trimmed.split('!').next().unwrap_or(trimmed).trim();
    let pkg = if trimmed.contains('!') {
        before_bang.rsplit_once('_').map_or(before_bang, |(head, _)| head)
    } else {
        before_bang
    };
    let core = if let Some(rest) = strip_prefix_ascii_ci(pkg, "Microsoft.Windows.").filter(|r| !r.is_empty()) {
        rest
    } else if let Some(rest) = strip_prefix_ascii_ci(pkg, "Microsoft.Windows").filter(|r| !r.is_empty()) {
        rest.trim_start_matches('.')
    } else if let Some(rest) = strip_prefix_ascii_ci(pkg, "Microsoft.").filter(|r| !r.is_empty()) {
        rest
    } else if let Some((_, rest)) = pkg.split_once('.').filter(|(_, r)| !r.is_empty()) {
        rest
    } else {
        pkg
    };
    let clean = split_camel_words(core);
    if clean.is_empty() { trimmed.to_string() } else { clean }
}

/// Queries Windows Shell (`FOLDERID_AppsFolder` -> `SIGDN_NORMALDISPLAY`) for an AUMID's localized display name.
fn query_shell_apps_folder_name(aumid: &str) -> Option<String> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows::Win32::UI::Shell::{
        FOLDERID_AppsFolder, IShellItem, KF_FLAG_DEFAULT, SHCreateItemFromParsingName,
        SHCreateItemInKnownFolder, SIGDN_NORMALDISPLAY,
    };
    use windows::core::PCWSTR;
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let item = SHCreateItemInKnownFolder::<_, IShellItem>(
            &FOLDERID_AppsFolder,
            KF_FLAG_DEFAULT,
            PCWSTR(wide(aumid).as_ptr()),
        )
        .or_else(|_| {
            SHCreateItemFromParsingName::<_, _, IShellItem>(
                PCWSTR(wide(&format!(r"shell:AppsFolder\{aumid}")).as_ptr()),
                None,
            )
        })
        .ok();
        let name = item.and_then(|it| {
            let p = it.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        });
        if com {
            CoUninitialize();
        }
        name
    }
}

/// Looks up a `shell:AppsFolder\<AUMID>` display name from `APP_NAMES` or the cached Shell lookup table.
/// If `allow_shell` is true and the AUMID is not cached yet, queries the Shell once and caches the result.
fn lookup_apps_folder_name(aumid: &str, allow_shell: bool) -> Option<String> {
    let key = aumid.to_lowercase();
    if let Ok(guard) = APP_NAMES.try_lock() {
        if let Some(name) = guard.as_ref().and_then(|(_, ids)| ids.get(&key)).cloned() {
            return Some(name);
        }
    }
    if let Some(cached) = shell_pin_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned() {
        return cached;
    }
    if !allow_shell {
        return None;
    }
    let resolved = query_shell_apps_folder_name(aumid);
    shell_pin_cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, resolved.clone());
    resolved
}

/// Pre-resolves Shell display names for any pinned `shell:AppsFolder\...` entries before `APPS` is locked for paint.
pub(in crate::fly) fn warm_pin_names(items: &[crate::start_pins::StartItem]) {
    let mut paths = Vec::new();
    for item in items {
        match item {
            crate::start_pins::StartItem::App(p) => paths.push(p.as_str()),
            crate::start_pins::StartItem::Group { apps, .. } => paths.extend(apps.iter().map(String::as_str)),
        }
    }
    for path in paths {
        if let Some(aumid) = strip_apps_folder_prefix(path) {
            let _ = lookup_apps_folder_name(aumid, true);
        }
    }
}

/// Pure testable display name resolution for any pinned path (regular file/shortcut or `shell:AppsFolder\...`).
pub(super) fn resolve_pin_name_with(
    apps: &[AppEntry],
    path: &str,
    shell_lookup: impl FnOnce(&str) -> Option<String>,
) -> String {
    if let Some(a) = apps.iter().find(|a| a.path_str.eq_ignore_ascii_case(path)) {
        return a.name.clone();
    }
    if let Some(aumid) = strip_apps_folder_prefix(path) {
        if let Some(name) = shell_lookup(aumid).filter(|s| !s.trim().is_empty()) {
            return name;
        }
        return aumid_fallback_name(aumid);
    }
    let stem = std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy().to_string();
    capitalize_first(&stem)
}

/// Resolves a pinned Start item's display name: indexed `apps` first, then cached Shell display name for UWP pins,
/// then a readable AUMID fallback (never `"Microsoft"` from `file_stem()`).
pub(in crate::fly) fn app_name_for_path(apps: &[AppEntry], path: &str) -> String {
    resolve_pin_name_with(apps, path, |aumid| lookup_apps_folder_name(aumid, false))
}

/// Resolves a `shell:AppsFolder\...` pin's display name without an `apps` slice (used by macOS Start favorites/pins).
pub(in crate::fly) fn resolve_uwp_pin_name(path: &str) -> Option<String> {
    let aumid = strip_apps_folder_prefix(path)?;
    Some(lookup_apps_folder_name(aumid, true).unwrap_or_else(|| aumid_fallback_name(aumid)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_entry(name: &str, path: &str) -> AppEntry {
        AppEntry::new(name.to_string(), wide(path), false)
    }

    #[test]
    fn strip_apps_folder_prefix_is_case_insensitive() {
        assert_eq!(
            strip_apps_folder_prefix(r"shell:AppsFolder\Microsoft.WindowsStore_8wekyb3d8bbwe!App"),
            Some("Microsoft.WindowsStore_8wekyb3d8bbwe!App")
        );
        assert_eq!(
            strip_apps_folder_prefix(r"SHELL:APPSFOLDER\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
        );
        assert_eq!(strip_apps_folder_prefix(r"C:\Program Files\App\app.exe"), None);
        assert_eq!(strip_apps_folder_prefix(r"shell:AppsFolder\"), None);
    }

    #[test]
    fn aumid_fallback_extracts_readable_names_instead_of_microsoft() {
        assert_eq!(aumid_fallback_name("Microsoft.WindowsStore_8wekyb3d8bbwe!App"), "Store");
        assert_eq!(aumid_fallback_name("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), "Calculator");
        assert_eq!(aumid_fallback_name("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"), "Notepad");
        assert_eq!(aumid_fallback_name("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"), "Photos");
        assert_eq!(aumid_fallback_name("Microsoft.ScreenSketch_8wekyb3d8bbwe!App"), "Screen Sketch");
        assert_eq!(aumid_fallback_name("Microsoft.WindowsSoundRecorder_8wekyb3d8bbwe!App"), "Sound Recorder");
        assert_eq!(aumid_fallback_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify Music");
        assert_eq!(aumid_fallback_name("CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc!ubuntu"), "Ubuntu");
    }

    #[test]
    fn pin_name_prefers_indexed_app_then_shell_then_aumid_fallback() {
        let store = r"shell:AppsFolder\Microsoft.WindowsStore_8wekyb3d8bbwe!App";
        let calc = r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
        let notepad = r"shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App";
        let apps = vec![app_entry("Microsoft Store", store)];

        // 1. Indexed app match wins without touching shell lookup.
        let mut shell_called = false;
        let name = resolve_pin_name_with(&apps, store, |_| {
            shell_called = true;
            Some("Wrong".into())
        });
        assert_eq!(name, "Microsoft Store");
        assert!(!shell_called);

        // 2. Shell display name wins when not in indexed apps.
        let name = resolve_pin_name_with(&apps, calc, |aumid| {
            assert_eq!(aumid, "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
            Some("Calculator".into())
        });
        assert_eq!(name, "Calculator");

        // 3. Pure AUMID fallback when neither indexed apps nor Shell resolves it (or Shell returns blank).
        let name = resolve_pin_name_with(&apps, notepad, |_| None);
        assert_eq!(name, "Notepad");
        let name = resolve_pin_name_with(&apps, notepad, |_| Some("   ".into()));
        assert_eq!(name, "Notepad");

        // 4. Regular .lnk and .exe pins remain unaffected.
        assert_eq!(
            resolve_pin_name_with(&apps, r"C:\Users\me\Start Menu\Programs\Visual Studio Code.lnk", |_| {
                panic!("shell lookup must not run for regular files")
            }),
            "Visual Studio Code"
        );
        assert_eq!(
            resolve_pin_name_with(&apps, r"C:\Tools\mytool.exe", |_| panic!("no shell lookup")),
            "Mytool"
        );
    }
}
