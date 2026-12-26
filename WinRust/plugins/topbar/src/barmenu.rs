//! topbar: the right-click menu of an empty spot of the bar: which items it has, in what order, and where its
//! dividers stand.
//!
//! The whole menu is the user's to arrange: every item of the catalog can be shown or hidden, the shown ones
//! stand in the saved order, and a divider can be put between any two rows. The order lives in
//! `%APPDATA%\topbar-barmenu.txt`, one line per shown entry in menu order — an item's key (`close`), a run of
//! dashes (`---`) for a divider, `-` before a key hides it (`-close`). A missing key normally stands
//! last. Opt-in commands such as closing the bar must be explicitly enabled. Without the file
//! the menu is the Windows 10-like default below. Pure here: parsing, defaults, the order math and the
//! on-screen collapse are tested on the host.

use super::*;

pub(crate) use winrust_common::barmenu::{CATALOG, Entry, Item, default_order, divided, has_divider_above, parse, serialize, shifted, shown};

pub(crate) fn file() -> PathBuf {
    appdata_file("topbar-barmenu.txt")
}

pub(crate) fn order() -> Vec<Entry> {
    parse(&std::fs::read_to_string(file()).unwrap_or_default())
}

pub(crate) fn save(entries: &[Entry]) {
    let _ = std::fs::write(file(), serialize(entries));
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::barmenu::OFF;
    use Item::*;

    /// The items of a saved order, dividers left out.
    fn items(v: &[Entry]) -> Vec<Item> {
        v.iter().filter_map(|e| match e { Entry::Item(i) => Some(*i), _ => None }).collect()
    }

    /// The saved order the file's text makes (dividers and all).
    fn of(text: &str) -> Vec<Entry> {
        parse(text)
    }

    #[test]
    fn close_requires_opt_in_and_survives_an_explicit_save() {
        for text in ["", "  ", "bars\n", "# old profile\nbars\n", "-close\n"] {
            assert!(!items(&of(text)).contains(&CloseBar));
        }
        let opted = of("close\n---\nbars\n");
        assert_eq!(items(&opted)[0], CloseBar);
        assert_eq!(parse(&serialize(&opted)), opted);
        assert_ne!(default_order().last(), Some(&Entry::Divider));
    }

    #[test]
    fn default_order_has_section_breaks() {
        let s = shown(&default_order(), |_| true);
        assert_eq!(items(&default_order()), CATALOG.iter().copied().filter(|i| !OFF.contains(i)).collect::<Vec<_>>());
        // Default breaks before bar settings and before the destructive tools.
        assert_eq!(s.iter().filter(|(_, sep)| *sep).count(), 2);
        for i in [BarSettings, Purge] {
            assert!(s.iter().find(|(x, _)| *x == i).unwrap().1, "{i:?} keeps its break");
        }
        assert!(!s[0].1); // no divider over the first row
        assert_eq!(parse(""), default_order()); // no file: the breaks are there
    }

    #[test]
    fn file_order_wins_and_minus_hides() {
        let v = of("bars\ncascade\n-close\nstacked\n");
        assert_eq!(items(&v), vec![BarSettings, Cascade, Stacked, TaskMgr, QuickSettings, WinSettings, Personalization, DiskCleaner, Hardware, Oxid, Purge]);
    }

    #[test]
    fn a_hidden_item_stays_hidden_and_unknown_lines_are_skipped() {
        let v = of("-close\n# a comment\n\n-winset\nnope\nlock\n");
        let shown_items = items(&v);
        assert!(!shown_items.contains(&CloseBar));
        assert!(!shown_items.contains(&WinSettings));
        assert_eq!(shown_items[0], Lock);
        assert_eq!(shown_items.len(), CATALOG.len() - OFF.len()); // lock is named, so it is on
        // a later line wins: the same item hidden and then named is shown
        assert!(of("-close\nclose\n").iter().any(|e| matches!(e, Entry::Item(x) if *x == CloseBar)));
        assert!(!of("close\n-close\n").iter().any(|e| matches!(e, Entry::Item(x) if *x == CloseBar)));
    }

    #[test]
    fn dividers_stand_where_the_file_puts_them() {
        let v = of("lock\n---\nbars\n");
        assert_eq!(v[0], Entry::Item(Lock));
        assert_eq!(v[1], Entry::Divider);
        assert_eq!(v[2], Entry::Item(BarSettings));
        // the unmentioned items follow whole, after the named block
        assert_eq!(v[3], Entry::Item(TaskMgr));
        let s = shown(&v, |_| true);
        assert_eq!(s[0], (Lock, false));
        assert_eq!(s[1], (BarSettings, true));
        assert_eq!(s[2], (TaskMgr, false));
    }

    #[test]
    fn round_trip_keeps_the_dividers_and_the_hidden() {
        let v = of("-oxid\nlock\n---\nbars\n");
        assert!(!items(&v).contains(&Oxid));
        let text = serialize(&v);
        assert_eq!(parse(&text), v);
        assert!(text.starts_with("lock\n---\nbars\n"));
        assert!(text.contains("-oxid\n"));
        assert_eq!(text.lines().last(), Some("-close"));
        // an item the file never mentions stands last, shown (a version that adds one puts it on the menu)
        let mut v = of("lock\n");
        assert_eq!(v.pop(), Some(Entry::Item(Purge)));
        assert_eq!(v[0], Entry::Item(Lock));
    }

    #[test]
    fn a_divider_that_cannot_show_drops_on_the_way_to_the_screen() {
        // at the top, doubled, after the last row: none of them shows
        let s = shown(&of("---\nlock\n---\n---\nbars\n---\n"), |_| true);
        assert_eq!(s[0], (Lock, false));
        assert_eq!(s[1], (BarSettings, true));
        // a divider above an item that is not on this bar goes with it, the next one keeps its own
        let s = shown(&of("lock\n---\noxid\n---\nbars\n"), |i| i != Oxid);
        assert_eq!(s[0], (Lock, false));
        assert_eq!(s[1], (BarSettings, true));
        assert_eq!(s[2], (TaskMgr, false));
    }

    /// The whole catalog with its breaks: what a menu looks like once every item is switched on.
    fn whole_menu() -> Vec<Entry> {
        let mut v = Vec::new();
        for i in CATALOG {
            if matches!(i, Lock | BarSettings | Purge | CloseBar) { v.push(Entry::Divider); }
            v.push(Entry::Item(i));
        }
        v
    }

    #[test]
    fn shift_moves_items_past_the_dividers_and_wraps() {
        let mut v = of("cascade\n---\nstacked\n");
        assert!(shifted(&mut v, Cascade, false));
        assert_eq!(&v[..3], &[Entry::Item(Stacked), Entry::Divider, Entry::Item(Cascade)]);
        assert!(shifted(&mut v, Cascade, true));
        assert_eq!(&v[..3], &[Entry::Item(Cascade), Entry::Divider, Entry::Item(Stacked)]);
        // the first item moved up wraps to the end, the dividers stay in their gaps
        let mut w = whole_menu();
        assert!(shifted(&mut w, Cascade, true));
        assert_eq!(w[0], Entry::Item(CloseBar));
        assert_eq!(w[1], Entry::Item(Stacked));
        assert_eq!(w[18], Entry::Divider);
        assert_eq!(w[19], Entry::Item(Cascade));
        // the last item moved down wraps to the front
        let mut u = whole_menu();
        assert!(shifted(&mut u, CloseBar, false));
        assert_eq!(u[0], Entry::Item(CloseBar));
        assert_eq!(u[1], Entry::Item(Stacked));
        // an item that is not shown does not move
        let mut h = of("-lock\n");
        assert!(!shifted(&mut h, Lock, true));
        assert!(!items(&h).contains(&Lock));
    }

    #[test]
    fn the_divider_toggle_puts_one_above_and_takes_it_back() {
        let mut v = of("lock\nbars\n");
        assert!(divided(&mut v, BarSettings));
        assert_eq!(&v[..3], &[Entry::Item(Lock), Entry::Divider, Entry::Item(BarSettings)]);
        assert!(has_divider_above(&v, BarSettings));
        assert!(!has_divider_above(&v, Lock));
        assert!(!divided(&mut v, BarSettings)); // the same toggle takes it away
        assert!(!v.contains(&Entry::Divider));
        // the first row takes none: a divider there would never show
        assert!(!divided(&mut v, Lock));
        assert_eq!(v, of("lock\nbars\n"));
        // one the file already carries is seen, and the toggle takes it away
        let mut w = of("lock\n---\nbars\n");
        assert!(has_divider_above(&w, BarSettings));
        assert!(!divided(&mut w, BarSettings));
        assert!(!w.contains(&Entry::Divider));
    }

    #[test]
    fn serialize_leaves_a_divider_out_where_it_would_never_show() {
        // leading and doubled dividers get no line; the breaks that stand between rows keep their own —
        // the file's last one stands before the items the file does not mention, which follow whole
        let text = serialize(&of("---\nlock\n---\n---\nbars\n---\n"));
        assert!(text.starts_with("lock\n---\nbars\n"));
        assert!(!text.contains("---\n---"));
        assert_eq!(text.matches("---").count(), 2);
        // a divider after the very last row of a whole order cannot show and gets no line
        let mut whole = whole_menu();
        whole.push(Entry::Divider);
        assert_eq!(serialize(&whole).matches("---").count(), 4);
    }
}
