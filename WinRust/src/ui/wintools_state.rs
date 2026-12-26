//! Pure state transitions for per-app selection inside the `wintools` bundle (tested via `[[test]] ui-wintools-state`).
use winrust_common::wintools::{WtSelection, WtTool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WtAction {
    None,
    Install,
    Reconfigure,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WtUiState {
    pub(crate) installed: WtSelection,
    pub(crate) selected: WtSelection,
    pub(crate) remembered: WtSelection,
}

impl WtUiState {
    pub(crate) const fn empty() -> Self {
        Self {
            installed: WtSelection::EMPTY,
            selected: WtSelection::EMPTY,
            remembered: WtSelection::ALL,
        }
    }

    pub(crate) fn init(installed_on_disk: bool, saved: WtSelection) -> Self {
        if installed_on_disk {
            let inst = if saved.is_empty() { WtSelection::ALL } else { saved };
            Self { installed: inst, selected: inst, remembered: inst }
        } else {
            Self::empty()
        }
    }

    /// Update the installed baseline after a background install/reconfigure/remove step finishes.
    pub(crate) fn refresh_installed(&mut self, installed_on_disk: bool, saved: WtSelection) {
        if installed_on_disk {
            let inst = if saved.is_empty() { WtSelection::ALL } else { saved };
            self.installed = inst;
            self.selected = inst;
            self.remembered = inst;
        } else {
            self.installed = WtSelection::EMPTY;
            self.selected = WtSelection::EMPTY;
        }
    }

    pub(crate) const fn bundle_checked(&self) -> bool {
        !self.selected.is_empty()
    }

    /// Toggle the whole `wintools` tile: unchecking remembers any customized subset; re-checking restores it (or all 8).
    pub(crate) fn toggle_bundle(&mut self) -> bool {
        if !self.selected.is_empty() {
            self.remembered = self.selected;
            self.selected = WtSelection::EMPTY;
            false
        } else {
            self.selected = if self.remembered.is_empty() { WtSelection::ALL } else { self.remembered };
            true
        }
    }

    /// Toggle a single app checkbox. Unchecking the last app unchecks the bundle; checking any app selects the bundle.
    pub(crate) fn toggle_tool(&mut self, tool: WtTool) -> bool {
        self.selected = self.selected.toggle(tool);
        if self.selected.is_empty() {
            self.remembered = WtSelection::ALL;
            false
        } else {
            self.remembered = self.selected;
            true
        }
    }

    pub(crate) fn select_all(&mut self) -> bool {
        self.selected = WtSelection::ALL;
        self.remembered = WtSelection::ALL;
        true
    }

    pub(crate) fn clear_all(&mut self) -> bool {
        self.selected = WtSelection::EMPTY;
        self.remembered = WtSelection::ALL;
        false
    }

    pub(crate) fn action(&self) -> WtAction {
        match (self.installed.is_empty(), self.selected.is_empty()) {
            (true, true) => WtAction::None,
            (true, false) => WtAction::Install,
            (false, true) => WtAction::Remove,
            (false, false) if self.installed == self.selected => WtAction::None,
            (false, false) => WtAction::Reconfigure,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_tile_toggle_selects_all_and_remembers_custom_subset() {
        let mut st = WtUiState::init(false, WtSelection::ALL);
        assert!(!st.bundle_checked());
        assert_eq!(st.action(), WtAction::None);

        // Checking unselected tile defaults to all 8 apps
        assert!(st.toggle_bundle());
        assert_eq!(st.selected, WtSelection::ALL);
        assert_eq!(st.action(), WtAction::Install);

        // Customize subset, then uncheck and re-check bundle tile -> restores customized subset
        assert!(!st.clear_all());
        assert!(!st.bundle_checked());
        assert!(st.toggle_tool(WtTool::Notepad));
        assert!(st.toggle_tool(WtTool::Calc));
        let subset = WtSelection::EMPTY.with(WtTool::Notepad, true).with(WtTool::Calc, true);
        assert_eq!(st.selected, subset);
        assert!(st.bundle_checked());

        assert!(!st.toggle_bundle());
        assert_eq!(st.selected, WtSelection::EMPTY);
        assert_eq!(st.action(), WtAction::None);

        assert!(st.toggle_bundle());
        assert_eq!(st.selected, subset);
        assert_eq!(st.action(), WtAction::Install);
    }

    #[test]
    fn unchecking_all_individual_apps_unchecks_bundle_and_rechecking_selects_all() {
        let mut st = WtUiState::init(false, WtSelection::ALL);
        assert!(st.toggle_bundle());
        for &tool in &WtTool::ALL[..7] {
            assert!(st.toggle_tool(tool));
            assert!(st.bundle_checked());
        }
        // Unchecking the 8th app unchecks the bundle
        assert!(!st.toggle_tool(WtTool::Notify));
        assert!(!st.bundle_checked());
        assert_eq!(st.selected, WtSelection::EMPTY);

        // Re-checking the bundle tile defaults cleanly to all 8 apps
        assert!(st.toggle_bundle());
        assert_eq!(st.selected, WtSelection::ALL);
    }

    #[test]
    fn checking_single_app_from_unselected_selects_bundle() {
        let mut st = WtUiState::init(false, WtSelection::ALL);
        assert!(st.toggle_tool(WtTool::Notify));
        assert!(st.bundle_checked());
        assert_eq!(st.selected, WtSelection::EMPTY.with(WtTool::Notify, true));
        assert_eq!(st.action(), WtAction::Install);
    }

    #[test]
    fn installed_subset_diff_detects_reconfigure_and_remove() {
        let initial = WtSelection::EMPTY.with(WtTool::Notepad, true).with(WtTool::Calc, true);
        let mut st = WtUiState::init(true, initial);
        assert!(st.bundle_checked());
        assert_eq!(st.action(), WtAction::None);

        // Adding an app marks a pending Reconfigure
        assert!(st.toggle_tool(WtTool::Events));
        assert_eq!(st.action(), WtAction::Reconfigure);

        // Reverting back to the installed subset clears the pending diff
        assert!(st.toggle_tool(WtTool::Events));
        assert_eq!(st.action(), WtAction::None);

        // Removing one of two installed apps -> Reconfigure
        assert!(st.toggle_tool(WtTool::Calc));
        assert_eq!(st.action(), WtAction::Reconfigure);

        // Removing the last remaining app -> Remove
        assert!(!st.toggle_tool(WtTool::Notepad));
        assert!(!st.bundle_checked());
        assert_eq!(st.action(), WtAction::Remove);

        // Select all -> Reconfigure (since installed was only Notepad + Calc)
        assert!(st.select_all());
        assert_eq!(st.action(), WtAction::Reconfigure);

        // Refresh after apply updates baseline
        st.refresh_installed(true, WtSelection::ALL);
        assert_eq!(st.action(), WtAction::None);
        assert_eq!(st.installed, WtSelection::ALL);
    }
}
