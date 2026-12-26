//! Per-app selection inside the `wintools` bundle: shared by the installer (GUI, CLI, install/reconfigure)
//! and `wintools.exe` (IFEO redirect filtering for shared hosts like `mmc.exe`).
use crate::assoc::{WT_REPLACES, WT_TYPES};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// File stored alongside `wintools.exe` listing the enabled tool IDs (one per line).
/// Missing file on an existing install means all 8 tools are enabled (backward compatibility).
pub const SELECTION_FILE: &str = "enabled-tools.txt";

/// One app inside the `wintools` bundle; order matches `TOOLS` in `plugins/wintools` and `WT_LINKS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum WtTool {
    Notepad = 0,
    Calc = 1,
    Regedit = 2,
    Events = 3,
    Devices = 4,
    Disks = 5,
    Player = 6,
    Notify = 7,
}

impl WtTool {
    pub const ALL: [Self; 8] = [Self::Notepad, Self::Calc, Self::Regedit, Self::Events, Self::Devices, Self::Disks, Self::Player, Self::Notify];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Notepad => "notepad",
            Self::Calc => "calc",
            Self::Regedit => "regedit",
            Self::Events => "events",
            Self::Devices => "devices",
            Self::Disks => "disks",
            Self::Player => "player",
            Self::Notify => "notify",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        let s = raw.trim();
        Self::ALL.into_iter().find(|t| t.id().eq_ignore_ascii_case(s))
    }

    pub const fn bit(self) -> u8 { 1u8 << (self as u8) }

    /// Shortcut `(ru, en)` names matching `WT_LINKS` and `common/src/tables.rs`.
    pub const fn ru_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Notepad => ("Блокнот WinRust", "WinRust Notepad"),
            Self::Calc => ("Калькулятор WinRust", "WinRust Calculator"),
            Self::Regedit => ("Редактор реестра WinRust", "WinRust Registry Editor"),
            Self::Events => ("Просмотр событий WinRust", "WinRust Event Viewer"),
            Self::Devices => ("Диспетчер устройств WinRust", "WinRust Device Manager"),
            Self::Disks => ("Управление дисками WinRust", "WinRust Disk Management"),
            Self::Player => ("Плеер WinRust", "WinRust Player"),
            Self::Notify => ("Уведомления WinRust", "WinRust Notifications"),
        }
    }

    /// Localized app name for the current UI language (without the `"WinRust"` brand prefix/suffix).
    pub fn label(self) -> &'static str {
        let (ru, en) = self.ru_en();
        strip_brand(crate::tables::extra(en, crate::t!(ru, en)))
    }

    /// Localized app name for an explicit language (useful for tests across all languages).
    pub fn label_in(self, lang: crate::Lang) -> &'static str {
        let (ru, en) = self.ru_en();
        let fallback = if lang == crate::Lang::Ru { ru } else { en };
        strip_brand(crate::tables::text(lang, en).unwrap_or(fallback))
    }

    /// The Windows executable or MMC snap-in this tool stands in for, if any.
    pub const fn replaces_hint(self) -> Option<&'static str> {
        match self {
            Self::Notepad => Some("notepad.exe"),
            Self::Calc => Some("calc.exe"),
            Self::Regedit => Some("regedit.exe"),
            Self::Events => Some("eventvwr.msc"),
            Self::Devices => Some("devmgmt.msc"),
            Self::Disks => Some("diskmgmt.msc"),
            Self::Player => Some("wmplayer.exe"),
            Self::Notify => None,
        }
    }

    /// Map an MMC `.msc` snap-in basename to its corresponding `wintools` tool.
    pub fn from_msc(msc: &str) -> Option<Self> {
        let base = msc.rsplit(['\\', '/']).next().unwrap_or(msc);
        if base.eq_ignore_ascii_case("eventvwr.msc") {
            Some(Self::Events)
        } else if base.eq_ignore_ascii_case("devmgmt.msc") {
            Some(Self::Devices)
        } else if base.eq_ignore_ascii_case("diskmgmt.msc") {
            Some(Self::Disks)
        } else {
            None
        }
    }
}

fn strip_brand(name: &str) -> &str {
    name.strip_prefix("WinRust ").or_else(|| name.strip_suffix(" WinRust")).unwrap_or(name)
}

/// Bitmask of enabled apps inside `wintools`. Default is all 8 enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WtSelection(u8);

impl Default for WtSelection {
    fn default() -> Self { Self::ALL }
}

impl WtSelection {
    pub const EMPTY: Self = Self(0);
    pub const ALL: Self = Self(0xFF);

    pub const fn from_bits(bits: u8) -> Self { Self(bits) }
    pub const fn bits(self) -> u8 { self.0 }
    pub const fn is_empty(self) -> bool { self.0 == 0 }
    pub const fn is_all(self) -> bool { self.0 == 0xFF }
    pub const fn count(self) -> usize { self.0.count_ones() as usize }
    pub const fn has(self, tool: WtTool) -> bool { self.0 & tool.bit() != 0 }
    pub fn has_id(self, id: &str) -> bool { WtTool::from_id(id).is_some_and(|t| self.has(t)) }
    pub const fn with(self, tool: WtTool, on: bool) -> Self { if on { Self(self.0 | tool.bit()) } else { Self(self.0 & !tool.bit()) } }
    pub const fn toggle(self, tool: WtTool) -> Self { Self(self.0 ^ tool.bit()) }
    pub fn tools(self) -> Vec<WtTool> { WtTool::ALL.into_iter().filter(|&t| self.has(t)).collect() }
    pub fn ids(self) -> Vec<&'static str> { self.tools().into_iter().map(WtTool::id).collect() }

    /// Format as one canonical tool ID per line (for `enabled-tools.txt`).
    pub fn format_lines(self) -> String {
        self.tools().into_iter().map(|t| format!("{}\n", t.id())).collect()
    }

    /// Format as a comma-separated list of canonical tool IDs.
    pub fn format_csv(self) -> String { self.ids().join(",") }

    /// Parse a saved `enabled-tools.txt` (newline/comma/whitespace separated).
    pub fn parse_saved(text: &str) -> Self {
        let mut sel = Self::EMPTY;
        for token in text.split(|c: char| c.is_whitespace() || c == ',').map(str::trim).filter(|s| !s.is_empty()) {
            if token.eq_ignore_ascii_case("all") {
                return Self::ALL;
            }
            if let Some(tool) = WtTool::from_id(token) {
                sel = sel.with(tool, true);
            }
        }
        sel
    }

    /// Strict parser for CLI `--wintools=...`: comma-separated tool IDs (or `"all"`).
    /// Returns `Err(bad_token)` on empty input, empty item, or unknown tool name.
    pub fn parse_list(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(String::new());
        }
        let mut sel = Self::EMPTY;
        for part in trimmed.split(',') {
            let token = part.trim();
            if token.is_empty() {
                return Err(String::new());
            } else if token.eq_ignore_ascii_case("all") {
                sel = Self::ALL;
            } else if let Some(tool) = WtTool::from_id(token) {
                sel = sel.with(tool, true);
            } else {
                return Err(token.to_string());
            }
        }
        Ok(sel)
    }

    /// Subset of [`WT_REPLACES`] that must have an IFEO `Debugger` redirect for this selection.
    pub fn ifeo_targets(self) -> Vec<&'static str> {
        WT_REPLACES.into_iter().filter(|&exe| match exe {
            "notepad.exe" => self.has(WtTool::Notepad),
            "calc.exe" => self.has(WtTool::Calc),
            "regedit.exe" => self.has(WtTool::Regedit),
            "mmc.exe" => self.has(WtTool::Events) || self.has(WtTool::Devices) || self.has(WtTool::Disks),
            "wmplayer.exe" => self.has(WtTool::Player),
            _ => false,
        }).collect()
    }

    /// Subset of [`WT_TYPES`] ("Open with" / `RegisteredApplications`) for this selection.
    pub fn open_with_tools(self) -> Vec<(&'static str, &'static str, &'static str, &'static str, &'static [&'static str])> {
        WT_TYPES.into_iter().filter(|&(_, _, tool, _, _)| self.has_id(tool)).collect()
    }

    /// Selected tools that should have Start Menu shortcuts, in canonical `WT_LINKS` order.
    pub fn shortcut_tools(self) -> Vec<WtTool> { self.tools() }

    /// Whether an `mmc.exe` `.msc` snap-in should be intercepted by `wintools.exe` rather than passed through.
    pub fn mmc_snapin_enabled(self, msc: &str) -> bool { WtTool::from_msc(msc).is_some_and(|t| self.has(t)) }

    /// Whether any tool in this selection installs a Windows IFEO replacement.
    pub fn replaces_windows(self) -> bool { !self.ifeo_targets().is_empty() }
}

/// Default path of `enabled-tools.txt` in `Program Files\wintools\`.
pub fn selection_path() -> PathBuf {
    PathBuf::from(crate::launch::program_files_dir()).join("wintools").join(SELECTION_FILE)
}

/// Load a saved selection from `path`. If the file does not exist (legacy install), defaults to [`WtSelection::ALL`].
pub fn load_from(path: &Path) -> WtSelection {
    match std::fs::read_to_string(path) {
        Ok(text) => WtSelection::parse_saved(&text),
        Err(e) if e.kind() == ErrorKind::NotFound => WtSelection::ALL,
        Err(_) => WtSelection::ALL,
    }
}

/// Load the installed `wintools` selection from `Program Files\wintools\enabled-tools.txt`.
pub fn load_installed() -> WtSelection { load_from(&selection_path()) }

/// Load the selection file next to the running `wintools.exe`, falling back to `Program Files\wintools\enabled-tools.txt`.
pub fn load_beside_exe() -> WtSelection {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(SELECTION_FILE);
            if p.is_file() {
                return load_from(&p);
            }
        }
    }
    load_installed()
}

/// Persist `sel` to `path` (creating parent directories if needed).
pub fn save_to(path: &Path, sel: WtSelection) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, sel.format_lines()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lang;

    #[test]
    fn default_and_round_trip_serialization() {
        assert_eq!(WtSelection::default(), WtSelection::ALL);
        assert_eq!(WtSelection::ALL.count(), 8);
        assert!(WtSelection::EMPTY.is_empty());

        let sub = WtSelection::EMPTY
            .with(WtTool::Notepad, true)
            .with(WtTool::Events, true)
            .with(WtTool::Notify, true);
        assert_eq!(sub.count(), 3);
        assert_eq!(sub.format_csv(), "notepad,events,notify");
        assert_eq!(sub.format_lines(), "notepad\nevents\nnotify\n");
        assert_eq!(WtSelection::parse_saved(&sub.format_lines()), sub);
        assert_eq!(WtSelection::parse_list(&sub.format_csv()), Ok(sub));
        assert_eq!(WtSelection::parse_list("ALL"), Ok(WtSelection::ALL));
        assert_eq!(WtSelection::parse_list(" Notepad , CALC "), Ok(WtSelection::EMPTY.with(WtTool::Notepad, true).with(WtTool::Calc, true)));
        assert_eq!(WtSelection::parse_saved(""), WtSelection::EMPTY);
    }

    #[test]
    fn parse_list_rejects_empty_and_unknown_names() {
        assert_eq!(WtSelection::parse_list(""), Err(String::new()));
        assert_eq!(WtSelection::parse_list("   "), Err(String::new()));
        assert_eq!(WtSelection::parse_list("notepad,"), Err(String::new()));
        assert_eq!(WtSelection::parse_list(",calc"), Err(String::new()));
        assert_eq!(WtSelection::parse_list("notepad,paint"), Err("paint".into()));
    }

    #[test]
    fn ifeo_targets_cover_every_combination() {
        // notify-only: zero IFEO redirects
        let notify_only = WtSelection::EMPTY.with(WtTool::Notify, true);
        assert!(notify_only.ifeo_targets().is_empty());
        assert!(!notify_only.replaces_windows());

        // events-only: mmc.exe only
        let events_only = WtSelection::EMPTY.with(WtTool::Events, true);
        assert_eq!(events_only.ifeo_targets(), vec!["mmc.exe"]);

        // devices-only and disks-only also need mmc.exe
        assert_eq!(WtSelection::EMPTY.with(WtTool::Devices, true).ifeo_targets(), vec!["mmc.exe"]);
        assert_eq!(WtSelection::EMPTY.with(WtTool::Disks, true).ifeo_targets(), vec!["mmc.exe"]);

        // notepad + calc: notepad.exe + calc.exe only
        let np_calc = WtSelection::EMPTY.with(WtTool::Notepad, true).with(WtTool::Calc, true);
        assert_eq!(np_calc.ifeo_targets(), vec!["notepad.exe", "calc.exe"]);

        // regedit + player
        let reg_pl = WtSelection::EMPTY.with(WtTool::Regedit, true).with(WtTool::Player, true);
        assert_eq!(reg_pl.ifeo_targets(), vec!["regedit.exe", "wmplayer.exe"]);

        // empty -> none, all 8 -> all 5 WT_REPLACES in order
        assert!(WtSelection::EMPTY.ifeo_targets().is_empty());
        assert_eq!(WtSelection::ALL.ifeo_targets(), WT_REPLACES.to_vec());
    }

    #[test]
    fn mmc_snapin_filtering_checks_individual_snapin() {
        let events_only = WtSelection::EMPTY.with(WtTool::Events, true);
        assert!(events_only.mmc_snapin_enabled("eventvwr.msc"));
        assert!(events_only.mmc_snapin_enabled(r"C:\Windows\System32\EVENTVWR.MSC"));
        assert!(!events_only.mmc_snapin_enabled("devmgmt.msc"));
        assert!(!events_only.mmc_snapin_enabled("diskmgmt.msc"));
        assert!(!events_only.mmc_snapin_enabled("services.msc"));

        let dev_disk = WtSelection::EMPTY.with(WtTool::Devices, true).with(WtTool::Disks, true);
        assert!(!dev_disk.mmc_snapin_enabled("eventvwr.msc"));
        assert!(dev_disk.mmc_snapin_enabled("devmgmt.msc"));
        assert!(dev_disk.mmc_snapin_enabled("diskmgmt.msc"));
    }

    #[test]
    fn open_with_and_shortcuts_filter_accurately() {
        let only_calc = WtSelection::EMPTY.with(WtTool::Calc, true);
        assert!(only_calc.open_with_tools().is_empty());
        assert_eq!(only_calc.shortcut_tools(), vec![WtTool::Calc]);

        let np_only = WtSelection::EMPTY.with(WtTool::Notepad, true);
        let ow = np_only.open_with_tools();
        assert_eq!(ow.len(), 1);
        assert_eq!(ow[0].2, "notepad");

        let pl_only = WtSelection::EMPTY.with(WtTool::Player, true);
        let ow = pl_only.open_with_tools();
        assert_eq!(ow.len(), 1);
        assert_eq!(ow[0].2, "player");

        assert_eq!(WtSelection::ALL.open_with_tools().len(), WT_TYPES.len());
        assert_eq!(WtSelection::ALL.shortcut_tools(), WtTool::ALL.to_vec());
    }

    #[test]
    fn missing_file_defaults_to_all_and_save_round_trips() {
        let dir = std::env::temp_dir().join(format!("winrust-wt-sel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(SELECTION_FILE);

        assert_eq!(load_from(&path), WtSelection::ALL);

        let sub = WtSelection::EMPTY.with(WtTool::Notepad, true).with(WtTool::Calc, true);
        save_to(&path, sub).unwrap();
        assert_eq!(load_from(&path), sub);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_tool_has_clean_label_in_every_language() {
        let mut lang = Lang::En;
        loop {
            for tool in WtTool::ALL {
                let label = tool.label_in(lang);
                assert!(!label.is_empty(), "{tool:?} empty in {lang:?}");
                assert!(!label.contains("WinRust"), "{tool:?} still has brand in {lang:?}: {label}");
            }
            lang = lang.next();
            if lang == Lang::En { break; }
        }
    }
}
