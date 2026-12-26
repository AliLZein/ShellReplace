//! rust-explorer: search results stay on screen when a file job ends; only the hits that are gone leave the list.

use super::*;
use std::collections::HashSet;

thread_local! {
    /// What the window's title says besides the query and the count: (where, note).
    static TITLE: RefCell<(String, String)> = const { RefCell::new((String::new(), String::new())) };
    /// Hits that went while pictures were being made for a search still streaming in.
    static LATER: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

/// The window's title for a search with `n` hits; kept, so that the count follows when hits are deleted.
pub(super) fn show_title(h: HWND, q: &str, n: usize, where_: &str, more: &str, live: bool) {
    unsafe { SetWindowTextW(h, w(&search_title(q, n, where_, more, live)).as_ptr()) };
    unsafe { ui::status_dirty(h) }; // it counts the hits, too
    TITLE.set((where_.into(), more.into()));
}

/// A file job ended: a folder is read again. Search results (also one still running) stay, without the hits that are gone.
pub(crate) fn after_job(h: HWND) {
    if !ui::searching() { return reload_kept(h); }
    let hits: Vec<PathBuf> = ST.with_borrow(|st| st.rows.iter().map(|r| PathBuf::from(&r.name)).collect()); // full paths, unlike a folder's rows
    let to = h as isize;
    std::thread::spawn(move || { // hits can lie on a slow share
        let _ = wm::GONE.post(to, hits.into_iter().filter(|p| is_missing(p)).collect());
    });
}

/// Gone, or on a drive that is not there. A hit that cannot be read right now (access denied, a server that is away) stays.
fn is_missing(p: &Path) -> bool {
    fs::symlink_metadata(p).is_err_and(|e| matches!(e.raw_os_error().map(|c| c as u32), Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)))
}

/// WM_GONE: takes the hits in `gone` out of the list.
pub(crate) fn drop_hits(h: HWND, gone: HashSet<PathBuf>) {
    if !ui::searching() { return; }
    let live = search_live();
    // Pictures come back by row number. A new listing number drops those under way, but would also stop the search: wait for its end.
    if live && ST.with_borrow(|st| st.thumbs) { return LATER.with_borrow_mut(|l| l.extend(gone)); }
    let is_gone = |r: &Row| gone.contains(Path::new(&r.name));
    if !ST.with_borrow(|st| st.rows.iter().any(is_gone)) { return; }
    let (list, _, keep) = selected();
    put(list, LVM_CANCELEDITLABEL, 0, 0); // an open name box would stay where it is while the rows move, as a reload closes it
    let mark = usize::try_from(put(list, LVM_GETSELECTIONMARK, 0, 0)).ok().and_then(|i| ST.with_borrow(|st| st.rows.get(i).map(|r| r.name.clone())));
    if !live { listing::pictures::renumber(); }
    let n = ST.with_borrow_mut(|st| {
        listing::pictures::release(st.rows.extract_if(.., |r| is_gone(r)).map(|r| r.thumb).filter(|&t| t >= 0).collect());
        st.rows.iter_mut().filter(|r| r.thumb == -1).for_each(|r| r.thumb = -2); // asked for by its old number
        st.labels.clear(); // kept by row number too
        st.rows.len()
    });
    put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL
    unsafe {
        // the list keeps the selection by row number, and so the row where a Shift selection starts
        let (_, first) = set_selection(&keep, true);
        let mark = mark.and_then(|m| ST.with_borrow(|st| st.rows.iter().position(|r| r.name == m))).or(first);
        put(list, LVM_SETSELECTIONMARK, 0, mark.map_or(-1, |i| i as isize));
        InvalidateRect(list, ptr::null(), 1);
    }
    let (where_, more) = TITLE.with_borrow(|t| t.clone());
    show_title(h, &ui::search_query().unwrap_or_default(), n, &where_, &more, live);
    details::refresh();
}

/// Another view of the search results: the same hits, laid out anew. A search still running starts again, since its hits come
/// under the numbers of the old list.
pub(crate) fn relist_hits(h: HWND) {
    let q = ui::search_query().unwrap_or_default();
    if search_live() { return if ui::recent() { show_recent(h) } else { search(h, &q) }; }
    let keep = selected().2;
    let mut rows = ST.with_borrow_mut(|st| std::mem::take(&mut st.rows));
    for r in &mut rows { (r.thumb, r.icon) = (-2, r.icon.max(-1)); } // what was asked for comes under the old numbers
    let (where_, more) = TITLE.with_borrow(|t| t.clone());
    prepare_search_list(h, &q, rows, &where_, &more, false);
    unsafe { select_paths(&keep) };
}

/// The search has ended (`h`), or another one starts (None).
pub(super) fn drop_waiting(h: Option<HWND>) {
    let gone = LATER.take();
    if let Some(h) = h.filter(|_| !gone.is_empty()) { drop_hits(h, gone); }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) { unsafe { DestroyWindow(self.0); } }
    }

    /// Ends a file job and handles what it posts to the window, as the window procedure does.
    fn end_job(h: HWND) {
        after_job(h);
        assert!(ui::searching(), "the results stay on screen");
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        for _ in 0..500 {
            if unsafe { PeekMessageW(&mut msg, h, wm::WM_GONE, wm::WM_GONE, PM_REMOVE) } != 0 { return drop_hits(h, unsafe { wm::GONE.take(msg.wParam) }); }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no answer about the hits");
    }

    #[test]
    fn a_finished_job_only_takes_the_deleted_hits_off_the_search_results() {
        let d = env::temp_dir().join(format!("rx-gone-finding-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let path = |n: &str| d.join(n);
        for n in ["a", "b", "c", "d"] { fs::write(path(n), n).unwrap(); }
        let hits = || ST.with_borrow(|st| st.rows.iter().map(|r| PathBuf::from(&r.name)).collect::<Vec<_>>());
        let host = unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            Window(CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), WS_POPUP, 0, 0, 300, 220, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null()))
        };
        let list = unsafe { CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | LVS_REPORT | LVS_OWNERDATA, 0, 0, 280, 200, host.0, ptr::null_mut(), ptr::null_mut(), ptr::null()) };
        let rows = ["a", "b", "c", "d"].map(|n| row(path(n).to_string_lossy().into_owned(), None)).into();
        ST.with_borrow_mut(|st| { st.list = list; st.main_list = list; st.dir = d.clone(); st.tabs.push(Tab::new(d.clone())); });
        prepare_search_list(host.0, "q", rows, "", "", true);
        let search = wm::LISTING.current();
        unsafe { select_paths(&[path("a"), path("c")]) };
        let mark = || put(list, LVM_GETSELECTIONMARK, 0, 0); // where a Shift selection starts
        put(list, LVM_SETSELECTIONMARK, 0, 2);

        fs::remove_file(path("a")).unwrap(); // while the search is still running, and it goes on
        end_job(host.0);
        assert!(ui::searching() && search_live() && wm::LISTING.is_live(search));
        assert_eq!(hits(), [path("b"), path("c"), path("d")]);
        assert_eq!((selected().2, mark()), (vec![path("c")], 1));

        put(list, LVM_SETSELECTIONMARK, 0, 2); // on the hit that goes now
        on_search_step(host.0, SearchStep { era: search, q: "q".into(), where_: String::new(), rows: vec![], done: true, cut: false, flipped: false });
        fs::remove_file(path("d")).unwrap();
        end_job(host.0);
        assert_eq!((hits(), put(list, LVM_GETITEMCOUNT, 0, 0)), (vec![path("b"), path("c")], 2));
        assert_eq!((selected().2, mark()), (vec![path("c")], 1));
        let mut title = [0u16; 200];
        unsafe { GetWindowTextW(host.0, title.as_mut_ptr(), 200) };
        assert_eq!(wstr(title.as_ptr()), search_title("q", 2, "", "", false));

        // pictures are kept by row number: with them the hits of a running search wait for its end
        ST.with_borrow_mut(|st| st.thumbs = true);
        SEARCH_LIVE.store(true, Relaxed);
        drop_hits(host.0, [path("b")].into());
        assert_eq!(hits(), [path("b"), path("c")]);
        SEARCH_LIVE.store(false, Relaxed);
        drop_waiting(Some(host.0));
        assert_eq!(hits(), [path("c")]);

        // the selected hit is scrolled out of sight, and another one goes
        ST.with_borrow_mut(|st| st.thumbs = false);
        let rows = (0..300).map(|i| row(path(&format!("f{i}")).to_string_lossy().into_owned(), None)).collect();
        prepare_search_list(host.0, "q", rows, "", "", false);
        unsafe { select_paths(&[path("f2")]) };
        put(list, LVM_ENSUREVISIBLE, 200, 0);
        let top = put(list, LVM_GETTOPINDEX, 0, 0);
        assert!(top > 100);
        drop_hits(host.0, [path("f250")].into());
        assert_eq!((hits().len(), selected().2), (299, vec![path("f2")]));
        assert_eq!(put(list, LVM_GETTOPINDEX, 0, 0), top, "the list stays where it was scrolled to");

        // another view shows the same hits
        for thumbs in [true, false] {
            let before = hits();
            ST.with_borrow_mut(|st| st.thumbs = thumbs);
            relist(host.0);
            assert!(ui::searching() && !search_live());
            assert_eq!((hits(), selected().2), (before, vec![path("f2")]));
            assert_eq!(put(list, LVM_GETVIEW, 0, 0) == LV_VIEW_DETAILS as isize, !thumbs);
        }

        // Back leads to the folder behind the results, although nothing was visited before it
        fs::write(path("e"), "e").unwrap();
        nav(host.0, true);
        assert!(!ui::searching() && cur_dir() == d);
        assert_eq!(hits(), ["b", "c", "e"].map(PathBuf::from));
        let _ = fs::remove_dir_all(&d);
    }
}
