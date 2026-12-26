//! rust-settings: the rows of every page.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;


mod app_meta;
mod devices;
mod layout;
mod pages;
mod system;
mod winrust_apply;
mod winrust_updates;

pub(super) use layout::{max_scroll, reveal_open_menu, row_at, row_height, row_top, row_tops};

pub(super) use devices::{
    bars, bt_rows, display_rows, network_rows, power_rows, sound_rows, toggle_row,
};
pub(super) use pages::{drive_used_text, page_visible, page_visible_with, pages, pages_for, topbar_installed};
#[cfg(test)]
pub(super) use system::apps_rows;
pub(super) use system::{dynamic, filter_apps, menu_rows, shortcuts_rows, wu_rows, wu_status};
pub(super) use winrust_apply::{run_winrust, run_winrust_apply, run_winrust_restart};
pub(super) use winrust_updates::{
    check_winrust_unelevated, maybe_auto_check_winrust, set_winrust_autoupdate,
    set_winrust_notify_only, winrust_autoupdate_on, winrust_notify_only_on, winrust_update_rows,
    winrust_version,
};

#[cfg(test)]
mod tests {
    use super::*;
    use super::devices::display_rows_for;
    use super::pages::{core_records, cpu_text, drive_used, topbar_installed};

    /// A page that asks for its rows under another page's number stays empty when it is opened.
    #[test]
    fn every_page_asks_for_its_rows_once_and_in_order() {
        let asked = std::cell::RefCell::new(vec![]);
        pages::pages_for(|page| { asked.borrow_mut().push(page); false });
        let asked = asked.into_inner();
        assert!(asked.is_sorted_by(|a, b| a < b) && asked.last() == Some(&ABOUT_PAGE), "{asked:?}");
    }

    #[test]
    fn cpu_text_shows_the_counts_that_are_known() {
        assert_eq!(cpu_text("Intel Core i7", 8, 16), "Intel Core i7 (ядер: 8, логических процессоров: 16)");
        assert_eq!(cpu_text("Intel Core i7", 8, 0), "Intel Core i7 (ядер: 8)");
        assert_eq!(cpu_text("Intel Core i7", 0, 16), "Intel Core i7 (логических процессоров: 16)");
        assert_eq!(cpu_text("Intel Core i7", 0, 0), "Intel Core i7");
        assert_eq!(cpu_text("", 0, 0), "?");
    }

    #[test]
    fn core_records_count_only_processor_cores() {
        assert_eq!(core_records(&[RelationProcessorCore, RelationProcessorCore, 2, RelationProcessorCore]), 3);
        assert_eq!(core_records(&[]), 0);
    }

    #[test]
    fn display_rows_arrange_only_several_displays() {
        let arranged = |rows: &[Row]| rows.iter().filter(|r| matches!(r, Row::Arrange(_))).count();
        for n in [0, 1] {
            let rows = display_rows_for(n);
            assert_eq!(arranged(&rows), 0);
            assert!(!rows.iter().any(|r| matches!(r, Row::Switch(_, _, Op::BarHere))));
        }
        for n in [2, 3] {
            let rows = display_rows_for(n);
            assert_eq!(arranged(&rows), 4);
            assert!(matches!(&rows[1..5], [Row::Arrange(0), Row::Arrange(1), Row::Arrange(2), Row::Arrange(3)]));
            assert_eq!(rows.len(), display_rows_for(1).len() + 4 + usize::from(topbar_installed()));
        }
    }

    #[test]
    fn drive_used_reports_the_used_share() {
        assert_eq!(drive_used(200 << 30, 500 << 30), "300.0 GB из 500.0 GB занято");
        assert_eq!(drive_used(600 << 30, 500 << 30), "0 KB из 500.0 GB занято");
    }
}
