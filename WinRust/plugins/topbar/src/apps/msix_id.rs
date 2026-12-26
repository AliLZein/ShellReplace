//! Which app of an MSIX package an exe is: the rule that picks one Apps folder entry of a package, kept apart
//! from the Win32 code so the rule is pure and tested.

/// The Apps folder id of the app an exe of MSIX package `family` runs.
///
/// A package can hold several app entries that start the same program: OpenAI.Codex lists `!App` (ChatGPT) and
/// `!Skydive` (ChatGPT.exe with Skydive's arguments), and the Apps folder lists them in no useful order - Skydive
/// first on some PCs (#2072). So the id is never simply the first entry of the family:
///
/// 1. `known` - the AppUserModelID a shortcut carries or a window names in PKEY_AppUserModel_ID - is the app itself:
///    when it is an app of this family, it decides.
/// 2. A package with one entry (WhatsApp, Calculator) needs no choice: that entry is the app.
/// 3. Otherwise the exe's own names (`names`: its file name and stem, FileDescription, ProductName) are compared with
///    the display names of the package's entries; a single entry that names the exe is the app.
/// 4. Nothing names it: the package's plain `!App` entry is its own app, if it has one.
/// 5. Otherwise None - no app of the package is named by the exe: it keeps its own icon, and a shortcut opens
///    through the shell as written.
///
/// `entries` is the Apps folder as listed: (display name, app id).
pub(crate) fn pick_app_id(family: &str, known: &str, names: &[String], entries: &[(String, String)]) -> Option<String> {
    let family = family.trim().to_lowercase();
    if family.is_empty() {
        return None;
    }
    let prefix = format!("{family}!");
    let of_family: Vec<(&str, &str)> = entries
        .iter()
        .filter(|(_, id)| id.to_lowercase().starts_with(&prefix))
        .map(|(name, id)| (name.as_str(), id.as_str()))
        .collect();
    let known_trimmed = known.trim();
    let known = known_trimmed.to_lowercase();
    if known.starts_with(&prefix) && !known_trimmed.contains(['\\', '/', '\0']) {
        // the shortcut or the window names its app itself: that is the answer, listed or not
        return Some(of_family.iter().find(|(_, id)| id.to_lowercase() == known).map_or_else(|| known_trimmed.to_string(), |(_, id)| id.to_string()));
    }
    if of_family.len() == 1 {
        return Some(of_family[0].1.to_string());
    }
    let wanted: Vec<String> = names.iter().map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()).collect();
    let named: Vec<&str> = of_family.iter().filter(|(name, _)| wanted.contains(&name.trim().to_lowercase())).map(|(_, id)| *id).collect();
    if named.len() == 1 {
        return Some(named[0].to_string());
    }
    // nothing names the exe: the package's plain `!App` entry is its own app; a second one (Skydive) has a name of its own
    let plain: Vec<&str> = of_family.iter().filter(|(_, id)| id.to_lowercase().ends_with("!app")).map(|(_, id)| *id).collect();
    if plain.len() == 1 {
        return Some(plain[0].to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODEX: &str = "openai.codex_2p2nqsd0c76g0";
    const CHATGPT: &str = "OpenAI.Codex_2p2nqsd0c76g0!App";
    const SKYDIVE: &str = "OpenAI.Codex_2p2nqsd0c76g0!Skydive";

    /// As the Apps folder lists the OpenAI.Codex package on the reporter's PC: Skydive before ChatGPT, both ChatGPT.exe.
    fn codex() -> Vec<(String, String)> {
        vec![
            ("Skydive".to_string(), SKYDIVE.to_string()),
            ("ChatGPT".to_string(), CHATGPT.to_string()),
        ]
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    /// ChatGPT and Skydive are two entries of one package running ChatGPT.exe; the Apps folder lists Skydive first,
    /// but the exe names ChatGPT: its pin and window get the ChatGPT icon, not Skydive's (#2072).
    #[test]
    fn the_exe_names_its_app_in_a_package_of_several() {
        assert_eq!(pick_app_id(CODEX, "", &names(&["chatgpt"]), &codex()), Some(CHATGPT.to_string()));
        // the FileDescription/ProductName, whatever its case and spacing
        assert_eq!(pick_app_id(CODEX, "", &names(&[" ChatGPT "]), &codex()), Some(CHATGPT.to_string()));
        // an exe named like the second entry finds that one
        assert_eq!(pick_app_id(CODEX, "", &names(&["skydive"]), &codex()), Some(SKYDIVE.to_string()));
    }

    /// A shortcut's AppUserModelID or a window's PKEY_AppUserModel_ID names the app itself: it wins over the exe's
    /// names, which are the same for every entry of the package.
    #[test]
    fn a_known_app_id_decides() {
        assert_eq!(pick_app_id(CODEX, SKYDIVE, &names(&["chatgpt"]), &codex()), Some(SKYDIVE.to_string()));
        assert_eq!(pick_app_id(CODEX, &SKYDIVE.to_lowercase(), &[], &codex()), Some(SKYDIVE.to_string()));
        // an app id of another package is no answer for this one
        assert_eq!(pick_app_id(CODEX, "Other.App_123!App", &names(&["chatgpt"]), &codex()), Some(CHATGPT.to_string()));
        // it holds even when the Apps folder lists nothing (not read yet, or not listed)
        assert_eq!(pick_app_id(CODEX, SKYDIVE, &names(&["chatgpt"]), &[]), Some(SKYDIVE.to_string()));
    }

    /// A package with one app entry (WhatsApp, Calculator) needs no choice: the exe's names may say nothing at all.
    #[test]
    fn a_single_entry_package_is_its_own_app() {
        let id = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";
        let whatsapp = vec![("WhatsApp".to_string(), id.to_string())];
        let family = "5319275a.whatsappdesktop_cv1g1gvanyjgm";
        assert_eq!(pick_app_id(family, "", &names(&["whatsapp.root"]), &whatsapp), Some(id.to_string()));
        assert_eq!(pick_app_id(family, "", &[], &whatsapp), Some(id.to_string()));
    }

    /// Nothing to go on: no app id, no entry named like the exe, no plain `!App` entry. None leaves the exe its own
    /// icon instead of another app's.
    #[test]
    fn nothing_naming_the_app_picks_nothing() {
        assert_eq!(pick_app_id("", "", &names(&["chatgpt"]), &codex()), None);
        assert_eq!(pick_app_id(CODEX, "", &[], &[]), None);
        let two = vec![("One".to_string(), "Pkg_x!One".to_string()), ("Two".to_string(), "Pkg_x!Two".to_string())];
        assert_eq!(pick_app_id("pkg_x", "", &names(&["pkg"]), &two), None);
        assert_eq!(pick_app_id("pkg_x", "", &names(&["Other.Pkg_y!App"]), &two), None);
        // entries of another package are no candidates at all
        assert_eq!(pick_app_id("other_x", "", &[], &two), None);
    }

    /// Without a name that matches, the package's plain `!App` entry is its own app: a second one (Skydive) is not.
    #[test]
    fn the_plain_app_entry_is_the_default_without_a_name() {
        assert_eq!(pick_app_id(CODEX, "", &[], &codex()), Some(CHATGPT.to_string()));
        assert_eq!(pick_app_id(CODEX, "", &names(&["something else"]), &codex()), Some(CHATGPT.to_string()));
    }
}
