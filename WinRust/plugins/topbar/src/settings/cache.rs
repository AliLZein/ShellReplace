use super::*;

// Row construction may scan themes, read hotkeys and build every section for
// search. Do that on a model change, never for a hover or animation frame.
thread_local! {
    pub(super) static PAGE: RefCell<Rc<Vec<Row>>> = RefCell::default();
    pub(super) static MENU_ROWS: RefCell<Rc<Vec<crate::barmenu::Entry>>> = RefCell::default();
    pub(super) static MEASURED: RefCell<Vec<(i32, Vec<i32>)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn clear_measurements() {
    TOPS.take();
    MEASURED.take();
}

pub(super) unsafe fn refresh_page() {
    let rows = current_rows();
    if rows.iter().any(|r| matches!(r.kind, Kind::MenuList)) {
        MENU_ROWS.set(Rc::new(crate::barmenu::order()));
    }
    PAGE.set(Rc::new(rows));
    clear_measurements();
}

pub(super) fn page() -> Rc<Vec<Row>> { PAGE.with_borrow(Rc::clone) }
