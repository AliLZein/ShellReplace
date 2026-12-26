//! Snipping overlay capture completion, video recording, mode switching, and selection actions.

use super::*;
use super::draw::{draw_stroke, press_width_scale};

/// Composites `orig` + all recorded annotations into a cropped `HBITMAP` for the selection.
unsafe fn render_selection_bitmap() -> Option<(HBITMAP, String, Rect, i32, i32)> {
    ST.with_borrow(|slot| {
        let s = slot.as_ref()?;
        let r = s.sel?;
        let (rw, rh) = (r.w(), r.h());
        if rw < 3 || rh < 3 {
            return None;
        }
        let scr = GetDC(null_mut());
        let (src, dst) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr));
        let piece = CreateCompatibleBitmap(scr, rw, rh);
        let (o1, o2) = (SelectObject(src, s.orig), SelectObject(dst, piece));
        BitBlt(dst, 0, 0, rw, rh, src, r.left, r.top, SRCCOPY);
        for st in &s.strokes {
            draw_stroke(dst, src, st, r.left, r.top, s.scale, st.ink);
        }
        let covered = redact::masks(dst, s, r.left, r.top);
        SelectObject(src, o1);
        SelectObject(dst, o2);
        DeleteDC(src);
        DeleteDC(dst);
        ReleaseDC(null_mut(), scr);
        if !covered {
            DeleteObject(piece);
            return None;
        }
        Some((piece, s.app.clone(), r, s.vx, s.vy))
    })
}

/// The selection with redactions only, as top-down BGRA rows for the OCR engine.
unsafe fn selection_pixels(s: &St) -> Option<(Vec<u8>, i32, i32)> {
    let r = s.sel?;
    let (w, h) = (r.w(), r.h());
    if w < 3 || h < 3 {
        return None;
    }
    let scr = GetDC(null_mut());
    let (src, dst) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let piece = CreateCompatibleBitmap(scr, w, h);
    let (o1, o2) = (SelectObject(src, s.orig), SelectObject(dst, piece));
    BitBlt(dst, 0, 0, w, h, src, r.left, r.top, SRCCOPY);
    let covered = redact::masks(dst, s, r.left, r.top);
    SelectObject(dst, o2); // GetDIBits wants the bitmap out of every DC
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
    let mut px = vec![0u8; w as usize * h as usize * 4];
    let lines = GetDIBits(dst, piece, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
    SelectObject(src, o1);
    DeleteObject(piece);
    DeleteDC(src);
    DeleteDC(dst);
    ReleaseDC(null_mut(), scr);
    (covered && lines == h).then_some((px, w, h))
}

pub(super) enum CompleteKind {
    Copy,
    AutoCopy,
    Save,
    Edit,
    Pin,
}

pub(super) fn auto_copy_on(video: bool) -> bool {
    crate::shot::auto_copy::should_auto_copy(crate::opt(crate::Opt::ShotAutoCopy) != 0, video)
}

pub(super) unsafe fn complete(hw: HWND, kind: CompleteKind) {
    ST.with_borrow_mut(|slot| if let Some(s) = slot.as_mut() { text_tool::commit(s); });
    let Some((piece, app, r, vx, vy)) = render_selection_bitmap() else {
        DestroyWindow(hw);
        return;
    };
    DestroyWindow(hw); // dismiss the dimmed overlay immediately before disk I/O or editor launch
    match kind {
        CompleteKind::Copy => {
            if crate::copy_bitmap(piece) {
                if let Ok(mut d) = DONE.lock() {
                    *d = Some(String::new());
                }
                PostMessageW(crate::BAR.load(Relaxed) as HWND, crate::SNIP, 2, 0);
            }
        }
        CompleteKind::AutoCopy => {
            crate::shot::auto_copy::finish(piece);
        }
        CompleteKind::Save => {
            if let Some(path) = crate::save_bitmap(piece, &app, true) {
                if let Ok(mut d) = DONE.lock() {
                    *d = Some(path);
                }
                PostMessageW(crate::BAR.load(Relaxed) as HWND, crate::SNIP, 2, 0);
            }
        }
        CompleteKind::Edit => {
            // "To a file" is off: the editor still needs one, written before the clipboard takes the bitmap
            let temp = (crate::opt(crate::Opt::ShotNoFile) != 0)
                .then(|| std::env::temp_dir().join(format!("Screenshot {}.png", std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis()))))
                .filter(|p| crate::encode(piece, p, "png"));
            if let Some(path) = crate::shotcfg::edit_file(crate::save_bitmap(piece, &app, false), temp) {
                crate::open_editor(&path);
            }
        }
        CompleteKind::Pin => {
            pin::spawn_pinned_window(piece, vx + r.left, vy + r.top, r.w(), r.h());
        }
    }
}

/// What Full selects: every monitor for a picture, one for a recording.
fn full_rect(s: &St) -> Rect {
    if s.video { s.mon } else { Rect { left: 0, top: 0, right: s.w, bottom: s.h } }
}

/// Photo or Video. The selection stays, so a picture can become a recording after all.
pub(super) unsafe fn set_video(hw: HWND, video: bool) {
    ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        if s.video == video {
            return;
        }
        s.video = video;
        s.video_anim = Some(Instant::now());
        text_tool::commit(s);
        s.tool = None;
        s.tool_anim = None;
        if s.mode == Mode::Full {
            s.sel = Some(full_rect(s));
        }
        if s.sel.is_some() {
            s.sel_bar_at = Some(Instant::now());
        }
    });
    SetTimer(hw, ANIM_TIMER, ANIM_TICK_MS, None);
    InvalidateRect(hw, null(), 0);
}

/// Closes the overlay and leaves the selection to be recorded by `run`. Nothing selected yet: nothing happens.
pub(super) unsafe fn record(hw: HWND) {
    let ready = ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return false };
        let Some(sel) = s.sel.filter(|r| s.drag.is_none() && r.w() >= 12 && r.h() >= 12) else { return false };
        // a window taken as it is comes to the front; after a resize it is just an area
        let win = if s.mode == Mode::Window { s.windows.iter().position(|w| *w == sel).map_or(0, |i| s.handles[i]) } else { 0 };
        let r = crate::rec::plan::grow((sel.left, sel.top, sel.right, sel.bottom), (0, 0, s.w, s.h));
        s.film = Some((Rect { left: r.0, top: r.1, right: r.2, bottom: r.3 }.offset(s.vx, s.vy), win));
        true
    });
    if ready {
        DestroyWindow(hw);
    }
}

pub(super) unsafe fn set_mode(hw: HWND, mode: Mode) {
    let mut start_anim = false;
    ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        if s.mode != mode {
            s.mode_anim = Some((s.mode, Instant::now()));
            start_anim = true;
        }
        s.mode = mode;
        s.tool = None;
        s.tool_anim = None;
        s.sel_pressed = false;
        s.sel_press_anim = None;
        s.strokes.clear();
        s.undone.clear();
        s.active_stroke = None;
        s.drag = None;
        s.sel = if mode == Mode::Full { Some(full_rect(s)) } else { None };
        s.sel_bar_at = if s.sel.is_some() {
            start_anim = true;
            Some(Instant::now())
        } else {
            None
        };
    });
    if start_anim {
        SetTimer(hw, ANIM_TIMER, ANIM_TICK_MS, None);
    }
    InvalidateRect(hw, null(), 0);
}

pub(super) unsafe fn handle_sel_action(hw: HWND, act: SelAction) {
    match act {
        SelAction::Tool(t) => {
            ST.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    text_tool::commit(s);
                    let prev = s.tool;
                    s.tool = if prev == Some(t) { None } else { Some(t) };
                    s.tool_anim = Some((prev, Instant::now()));
                    let cur = press_width_scale(s.sel_press_anim);
                    s.sel_pressed = true;
                    s.sel_press_anim = Some((cur, 0.55, Instant::now()));
                }
            });
            SetCapture(hw);
            SetTimer(hw, ANIM_TIMER, ANIM_TICK_MS, None);
            InvalidateRect(hw, null(), 0);
        }
        SelAction::Undo => history_step(hw, false),
        SelAction::Clear => {
            ST.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    s.sel = None;
                    s.drag = None;
                    s.sel_bar_at = None;
                    s.strokes.clear();
                    s.undone.clear();
                    s.active_stroke = None;
                    s.tool = None;
                    s.tool_anim = None;
                    s.sel_pressed = false;
                    s.sel_press_anim = None;
                }
            });
            InvalidateRect(hw, null(), 0);
        }
        SelAction::Sound => {
            crate::set_opt(crate::Opt::RecNoSound, sound_on() as u32);
            InvalidateRect(hw, null(), 0);
        }
        SelAction::Mic => {
            crate::set_opt(crate::Opt::RecMic, !mic_on() as u32);
            InvalidateRect(hw, null(), 0);
        }
        SelAction::Record => record(hw),
        SelAction::Copy => complete(hw, CompleteKind::Copy),
        SelAction::Save => complete(hw, CompleteKind::Save),
        SelAction::Edit => complete(hw, CompleteKind::Edit),
        SelAction::Scroll => scroll::start(hw),
        SelAction::Pin => complete(hw, CompleteKind::Pin),
        SelAction::Ocr => {
            let pixels = ST.with_borrow(|slot| slot.as_ref().and_then(|s| unsafe { selection_pixels(s) }));
            DestroyWindow(hw);
            if let Some((px, w, h)) = pixels {
                text::start(crate::BAR.load(Relaxed) as HWND, w, h, px);
            }
        }
    }
}

/// OCR of the selection is done: the bar says above the taskbar how it went (the text is already on the clipboard).
pub(crate) unsafe fn text_notice(bar: HWND) {
    text::notice(bar);
}


fn transfer(from: &mut Vec<ink::Mark>, to: &mut Vec<ink::Mark>) -> bool {
    let Some(stroke) = from.pop() else { return false };
    to.push(stroke);
    true
}

pub(super) unsafe fn history_step(hw: HWND, redo: bool) {
    let changed = ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return false };
        if s.active_stroke.is_some() || s.drag.is_some() { return false; }
        if redo { transfer(&mut s.undone, &mut s.strokes) }
        else { transfer(&mut s.strokes, &mut s.undone) }
    });
    if changed { InvalidateRect(hw, null(), 0); }
}

#[test]
fn redo_replays_strokes_in_original_order() {
    let first = ink::Ink::default();
    let second = ink::Ink { color: rgb(22, 126, 247), width: 5.0 };
    let mut strokes = vec![
        ink::Mark { stroke: Stroke::Pen(Vec::new()), ink: first },
        ink::Mark { stroke: Stroke::Rect((0,0), (20,10)), ink: second },
    ];
    let mut undone = Vec::new();
    assert!(transfer(&mut strokes, &mut undone));
    assert!(transfer(&mut strokes, &mut undone));
    assert!(transfer(&mut undone, &mut strokes));
    assert!(matches!(strokes[0].stroke, Stroke::Pen(_)));
    assert_eq!(strokes[0].ink, first);
    assert!(transfer(&mut undone, &mut strokes));
    assert!(matches!(strokes[1].stroke, Stroke::Rect(..)));
    assert_eq!(strokes[1].ink, second);
    assert!(!transfer(&mut undone, &mut strokes));
}
