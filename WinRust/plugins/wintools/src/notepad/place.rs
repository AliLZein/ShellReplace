//! Caret (line, column) lookup for the status bar and Go to line.
//! Unwrapped RichEdit lines match logical lines in O(1); when word wrap is on, a thread-local cache
//! avoids re-reading the whole document on every redraw or cursor move.
use crate::{gui::*, richedit::*};
use std::cell::RefCell;

pub(super) const PART: i32 = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cached {
    edit: isize,
    rev: u64,
    cp: i32,
    line: usize,
    col: usize,
}

pub(super) struct PlaceCache {
    rev: u64,
    last: Option<Cached>,
}

impl PlaceCache {
    pub(super) const fn new() -> Self {
        Self { rev: 1, last: None }
    }

    pub(super) fn invalidate(&mut self) {
        self.rev = self.rev.wrapping_add(1);
        if self.rev == 0 {
            self.rev = 1;
        }
        self.last = None;
    }

    pub(super) fn place_of(
        &mut self,
        edit: isize,
        end: i32,
        read: impl FnMut(i32, i32, &mut dyn FnMut(&[u16]) -> bool),
    ) -> (usize, usize) {
        let prev = self.last.filter(|c| c.edit == edit && c.rev == self.rev).map(|c| (c.cp, (c.line, c.col)));
        let (cp, (line, col)) = step_place(prev, end, read);
        self.last = Some(Cached { edit, rev: self.rev, cp, line, col });
        (line, col)
    }
}

thread_local! {
    static PLACE_CACHE: RefCell<PlaceCache> = const { RefCell::new(PlaceCache::new()) };
}

pub(super) fn invalidate_place() {
    PLACE_CACHE.with_borrow_mut(PlaceCache::invalidate);
}

/// The (line, column) reached from `place` over the text `part`; the edit ends its lines with a single CR.
pub(super) fn walk(place: (usize, usize), part: &[u16]) -> (usize, usize) {
    let ends = part.iter().filter(|c| **c == 13).count();
    (place.0 + ends, part.iter().rposition(|c| *c == 13).map_or(place.1 + part.len(), |i| part.len() - i - 1))
}

fn scan_forward(
    from: i32,
    to: i32,
    mut place: (usize, usize),
    read: &mut impl FnMut(i32, i32, &mut dyn FnMut(&[u16]) -> bool),
) -> (i32, (usize, usize)) {
    let mut at = from;
    read(from, to, &mut |part| {
        place = walk(place, part);
        at += part.len() as i32;
        true
    });
    (at, place)
}

/// Column at `end` when there is at least one CR before `end`: scan backwards in growing chunks until the last CR.
fn col_before(end: i32, read: &mut impl FnMut(i32, i32, &mut dyn FnMut(&[u16]) -> bool)) -> usize {
    let mut hi = end;
    let mut step: i32 = 1024;
    while hi > 0 {
        let lo = (hi - step).max(0);
        let mut last_cr: Option<i32> = None;
        let mut off = lo;
        read(lo, hi, &mut |part| {
            if let Some(i) = part.iter().rposition(|&c| c == 13) {
                last_cr = Some(off + i as i32);
            }
            off += part.len() as i32;
            true
        });
        if let Some(cr) = last_cr {
            return (end - cr - 1) as usize;
        }
        hi = lo;
        step = (step * 2).min(PART);
    }
    end as usize
}

/// Advances or rewinds a cached `(cp, (line, col))` to `end`, returning `(actual_cp, (line, col))`.
pub(super) fn step_place(
    cached: Option<(i32, (usize, usize))>,
    end: i32,
    mut read: impl FnMut(i32, i32, &mut dyn FnMut(&[u16]) -> bool),
) -> (i32, (usize, usize)) {
    if end <= 0 {
        return (0, (0, 0));
    }
    let Some((cp, (line, col))) = cached else {
        return scan_forward(0, end, (0, 0), &mut read);
    };
    if end == cp {
        return (cp, (line, col));
    }
    if end > cp {
        return scan_forward(cp, end, (line, col), &mut read);
    }
    let back = (cp - end) as usize;
    if back <= col {
        return (end, (line, col - back));
    }
    if end <= cp - end {
        return scan_forward(0, end, (0, 0), &mut read);
    }
    // `line_start > end`, and `(line_start..cp)` holds no CRs by definition of `col`.
    let line_start = cp - col as i32;
    let mut crs = 0usize;
    read(end, line_start, &mut |part| {
        crs += part.iter().filter(|&&c| c == 13).count();
        true
    });
    let new_line = line.saturating_sub(crs);
    let new_col = if new_line == 0 { end as usize } else { col_before(end, &mut read) };
    (end, (new_line, new_col))
}

/// Hands `from..to` to `f` in chunks (up to `PART` UTF-16 units), stopping if `f` returns false or the text ends.
pub(super) fn read_range(e: HWND, from: i32, to: i32, mut f: impl FnMut(i32, &[u16]) -> bool) {
    if to <= from {
        return;
    }
    let cap = (to - from).min(PART) as usize;
    let mut stack = [0u16; 1025];
    let mut heap = Vec::new();
    let buf: &mut [u16] = if cap < stack.len() {
        &mut stack[..cap + 1]
    } else {
        heap.resize(cap + 1, 0);
        &mut heap
    };
    let mut at = from;
    while at < to {
        let want = (to - at).min(cap as i32);
        let mut part = TEXTRANGEW { chrg: CHARRANGE { cpMin: at, cpMax: at + want }, lpstrText: buf.as_mut_ptr() };
        let n = send(e, EM_GETTEXTRANGE, 0, &mut part as *mut _ as isize).clamp(0, want as isize) as usize;
        if n == 0 {
            break;
        }
        if !f(at, &buf[..n]) || (n as i32) < want {
            break;
        }
        at += n as i32;
    }
}

/// Hands the text up to `end` to `f` in parts, each with its place, until `f` says false.
pub(super) fn read(e: HWND, end: i32, f: impl FnMut(i32, &[u16]) -> bool) {
    read_range(e, 0, end, f);
}

fn place_unwrapped(e: HWND, end: i32) -> (usize, usize) {
    if end <= 0 {
        return (0, 0);
    }
    let mut line = send(e, EM_EXLINEFROMCHAR, 0, end as isize).max(0) as usize;
    let mut start = send(e, EM_LINEINDEX, line, 0).max(0) as i32;
    // RichEdit reports the previous line when `end` sits on a trailing empty line right after a final CR.
    loop {
        let next = send(e, EM_LINEINDEX, line + 1, 0);
        if next < 0 || next as i32 > end || next as i32 <= start {
            break;
        }
        line += 1;
        start = next as i32;
    }
    (line, (end - start).max(0) as usize)
}

/// (line, column) of the character `end`, from 0. Counted by the line ends of the text: the edit's own lines are those on
/// screen, and it wraps the long ones.
pub(super) fn place_of(e: HWND, end: i32) -> (usize, usize) {
    if !super::wrap::on() {
        return place_unwrapped(e, end);
    }
    PLACE_CACHE.with_borrow_mut(|c| {
        c.place_of(e as isize, end, |from, to, sink| {
            read_range(e, from, to, |_, part| sink(part));
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    fn slice_reader<'a>(doc: &'a [u16], chunk: usize, calls: &'a std::cell::Cell<usize>) -> impl FnMut(i32, i32, &mut dyn FnMut(&[u16]) -> bool) + 'a {
        move |from, to, sink| {
            let lo = (from.max(0) as usize).min(doc.len());
            let hi = (to.max(0) as usize).min(doc.len());
            if hi <= lo {
                return;
            }
            let mut at = lo;
            while at < hi {
                let end = (at + chunk).min(hi);
                calls.set(calls.get() + 1);
                if !sink(&doc[at..end]) {
                    break;
                }
                at = end;
            }
        }
    }

    #[test]
    fn place_cache_matches_walk_for_every_move_and_caches_hits() {
        let text: Vec<u16> = "first\rsecond line\r\rthird🙂\rfourth\r".encode_utf16().collect();
        let len = text.len() as i32;
        let mut cache = PlaceCache::new();
        let calls = std::cell::Cell::new(0usize);

        // Sweep forward, hit every position twice (second must do 0 reads), then sweep backward.
        for pos in 0..=len {
            let expected = walk((0, 0), &text[..pos as usize]);
            assert_eq!(cache.place_of(1, pos, slice_reader(&text, 7, &calls)), expected, "forward pos {pos}");
            let before = calls.get();
            assert_eq!(cache.place_of(1, pos, slice_reader(&text, 7, &calls)), expected, "repeat pos {pos}");
            assert_eq!(calls.get(), before, "repeated query at {pos} should do zero reads");
        }
        for pos in (0..=len).rev() {
            let expected = walk((0, 0), &text[..pos as usize]);
            assert_eq!(cache.place_of(1, pos, slice_reader(&text, 7, &calls)), expected, "backward pos {pos}");
        }

        // All pairs of jumps (from -> to) verified against reference walk.
        for from in 0..=len {
            for to in 0..=len {
                let mut c = PlaceCache::new();
                c.place_of(1, from, slice_reader(&text, 5, &calls));
                let got = c.place_of(1, to, slice_reader(&text, 5, &calls));
                let expected = walk((0, 0), &text[..to as usize]);
                assert_eq!(got, expected, "jump {from} -> {to}");
            }
        }
    }

    #[test]
    fn place_cache_same_line_backward_move_does_zero_reads() {
        let text: Vec<u16> = "line0\rabcdefghij".encode_utf16().collect();
        let mut cache = PlaceCache::new();
        let calls = std::cell::Cell::new(0usize);
        assert_eq!(cache.place_of(1, 16, slice_reader(&text, 64, &calls)), (1, 10));
        let before = calls.get();
        assert_eq!(cache.place_of(1, 10, slice_reader(&text, 64, &calls)), (1, 4));
        assert_eq!(cache.place_of(1, 6, slice_reader(&text, 64, &calls)), (1, 0));
        assert_eq!(calls.get(), before, "moving backward within the same line needs no reads");
    }

    #[test]
    fn place_cache_invalidation_and_tab_switch_recompute() {
        let mut text: Vec<u16> = "aaa\rbbb\rccc".encode_utf16().collect();
        let other: Vec<u16> = "one_long_line".encode_utf16().collect();
        let mut cache = PlaceCache::new();
        let calls = std::cell::Cell::new(0usize);

        assert_eq!(cache.place_of(10, 9, slice_reader(&text, 64, &calls)), (2, 1));
        // Switching edit HWND misses cache and computes for the other document.
        assert_eq!(cache.place_of(20, 9, slice_reader(&other, 64, &calls)), (0, 9));
        // Back to edit 10, then simulate EN_CHANGE removing the CRs.
        assert_eq!(cache.place_of(10, 9, slice_reader(&text, 64, &calls)), (2, 1));
        text = "aaabbbccc!!".encode_utf16().collect();
        cache.invalidate();
        assert_eq!(cache.place_of(10, 9, slice_reader(&text, 64, &calls)), (0, 9));
    }

    #[test]
    fn place_cache_handles_multi_chunk_documents_incrementally() {
        // > 65536 UTF-16 code units: 2000 lines of 40 chars + CR = 82_000 units.
        let mut text = Vec::with_capacity(82_000);
        for _ in 0..2000 {
            text.extend(std::iter::repeat_n(b'a' as u16, 40));
            text.push(13);
        }
        text.extend(std::iter::repeat_n(b'z' as u16, 20));
        let len = text.len() as i32;
        let mut cache = PlaceCache::new();
        let calls = std::cell::Cell::new(0usize);

        // Initial query near end scans in PART chunks.
        let start_pos = len - 5;
        assert_eq!(cache.place_of(1, start_pos, slice_reader(&text, PART as usize, &calls)), walk((0, 0), &text[..start_pos as usize]));

        // Repeated query: 0 reads.
        let before = calls.get();
        assert_eq!(cache.place_of(1, start_pos, slice_reader(&text, PART as usize, &calls)), (2000, 15));
        assert_eq!(calls.get(), before);

        // Forward 3 chars: 1 read.
        assert_eq!(cache.place_of(1, start_pos + 3, slice_reader(&text, PART as usize, &calls)), (2000, 18));
        assert_eq!(calls.get(), before + 1);

        // Backward one line (crossing a single CR near end of 82K doc): at most 2 small reads.
        let prev_line = start_pos + 3 - 41;
        let before_up = calls.get();
        assert_eq!(cache.place_of(1, prev_line, slice_reader(&text, PART as usize, &calls)), walk((0, 0), &text[..prev_line as usize]));
        assert!(calls.get() - before_up <= 2, "expected <= 2 reads on Up, got {}", calls.get() - before_up);

        // Also test a very long line (> 5000 chars) crossing backward into it.
        let mut long_doc = Vec::with_capacity(75_000);
        long_doc.extend(std::iter::repeat_n(b'x' as u16, 70_000));
        long_doc.push(13);
        long_doc.extend(std::iter::repeat_n(b'y' as u16, 5_000));
        long_doc.push(13);
        long_doc.extend(std::iter::repeat_n(b'z' as u16, 10));
        let mut c2 = PlaceCache::new();
        let p_end = long_doc.len() as i32;
        assert_eq!(c2.place_of(2, p_end, slice_reader(&long_doc, PART as usize, &calls)), (2, 10));
        let p_mid = 70_001 + 4_500;
        assert_eq!(c2.place_of(2, p_mid, slice_reader(&long_doc, PART as usize, &calls)), walk((0, 0), &long_doc[..p_mid as usize]));
    }

    #[test]
    fn unwrapped_richedit_matches_logical_lines_even_on_long_lines() {
        unsafe {
            LoadLibraryW(w("Msftedit.dll").as_ptr());
            let e = ctl(HWND_MESSAGE, "RICHEDIT50W", "", WS_VSCROLL | WS_HSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL) as u32, 0, 1);
            assert!(!e.is_null());
            place(e, 0, 0, 120, 120);
            send(e, EM_SETTEXTMODE, TM_PLAINTEXT as usize, 0);
            send(e, EM_SETTARGETDEVICE, 0, 1); // word wrap OFF

            for sample in ["", "\r\n", "\r\n\r\n\r\n", "\r\na\r\n\r\n🙂b\r\n", "no_eol"] {
                set_text(e, sample);
                let total = super::super::state::length(e) as i32;
                let mut full = Vec::new();
                read(e, total, |_, part| {
                    full.extend_from_slice(part);
                    true
                });
                for pos in 0..=total {
                    assert_eq!(place_unwrapped(e, pos), walk((0, 0), &full[..pos as usize]), "sample {sample:?} pos {pos}");
                }
            }

            let long = format!("a\r\n{}\r\n🙂b\r\n", "w".repeat(12_000));
            set_text(e, &long);
            let total = super::super::state::length(e) as i32;
            let mut full = Vec::new();
            read(e, total, |_, part| {
                full.extend_from_slice(part);
                true
            });
            for pos in [0, 1, 2, 100, 6_000, 12_001, 12_002, 12_003, total - 2, total - 1, total] {
                assert_eq!(place_unwrapped(e, pos), walk((0, 0), &full[..pos as usize]), "long pos {pos}");
            }
            DestroyWindow(e);
        }
    }
}
