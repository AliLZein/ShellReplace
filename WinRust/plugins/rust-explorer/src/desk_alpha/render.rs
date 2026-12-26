use super::*;
use std::result::Result::Ok;
use super::font::{label_font_px};
use super::label::{draw_crisp_marquee, ensure_label, request_render, surface_extent};
use super::edit_box::draw_edit_text;
use super::rename::{blink_on, blink_start, blink_stop, box_for_text};
use std::{mem::size_of, ptr};
use crate::{ST, WALL, desk, put, shown_name, ui, desk_icons::{self, PX_PARGB, argb, draw_rounded_rect}};

// ---------- Dirty-Rect Compositor ----------

struct RenderGuard;
impl Drop for RenderGuard { fn drop(&mut self) { RENDERING.set(false); } }

unsafe fn refresh_layout(list: HWND, cw: i32, ch: i32) {
    // Snapshot without holding ST across icon_of: SHGetFileInfoW can pump COM messages on .lnk shortcuts (#722).
    let Some((dir, mut rows_snap)) = ST.with(|c| {
        let Ok(st) = c.try_borrow() else { return None };
        let snap: Vec<(String, String, bool, bool, i32)> = st.rows.iter().map(|r| (r.name.clone(), shown_name(&r.name, true), r.dir, r.hdr, r.icon)).collect();
        Some((st.dir.clone(), snap))
    }) else { RERENDER.set(true); return; };
    let mut resolved = false;
    for (raw_name, _, is_dir, hdr, icon) in &mut rows_snap {
        if *icon < 0 && !*hdr {
            *icon = crate::icon_of(&dir.join(raw_name.as_str()), *is_dir);
            resolved = true;
        }
    }
    if resolved {
        let drifted = ST.with(|c| match c.try_borrow_mut() {
            Ok(mut st) if st.dir == dir => {
                for (i, (raw_name, _, is_dir, _, icon)) in rows_snap.iter().enumerate() {
                    if *icon >= 0 {
                        if let Some(r) = st.rows.get_mut(i).filter(|r| r.name == *raw_name && r.dir == *is_dir && r.icon < 0) {
                            r.icon = *icon;
                        }
                    }
                }
                st.rows.len() != rows_snap.len()
            }
            _ => true,
        });
        if drifted { RERENDER.set(true); }
    }
    let font_px = label_font_px();
    let icon_px = ui::sc(crate::desk_metrics::desktop_metrics(crate::desktop_scale()).0).max(1);
    let sp = put(list, LVM_GETITEMSPACING, 0, 0) as u32;
    let cell_w = ((sp & 0xFFFF) as i32).max(icon_px + ui::sc(28));
    let count = (put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize).min(rows_snap.len());
    let (pad_top, gap, pad_bot) = (ui::sc(6), ui::sc(5), ui::sc(6));

    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let mut ri = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
        let (cx, iy) = if SendMessageW(list, LVM_GETITEMRECT, i, &mut ri as *mut _ as isize) != 0 && ri.right > ri.left {
            ((ri.left + ri.right) / 2, (ri.top + ri.bottom - icon_px) / 2)
        } else {
            let mut pt = POINT { x: 0, y: 0 };
            if SendMessageW(list, LVM_GETITEMPOSITION, i, &mut pt as *mut _ as isize) == 0 { continue; }
            (pt.x + icon_px / 2, pt.y + ui::sc(4)) // the position is the icon's, not the cell's (desk::cell_inset)
        };
        let st_bits = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32;
        let (sel, drop_lit) = ((st_bits & LVIS_SELECTED) != 0, (st_bits & LVIS_DROPHILITED) != 0);
        let max_lbl_w = label_max_width(icon_px, cell_w);
        let (ref raw, ref name, is_dir, hdr, sys_idx) = rows_snap[i];
        let link = crate::desk_arrow::is_shortcut_name(raw); let clip = if hdr || !crate::clipcue::any() { crate::clipcue::NONE } else { crate::clipcue::state(&dir.join(raw.as_str())) };
        let text_h = ensure_label(name, max_lbl_w, font_px, label_lines(sel)).map_or((font_px * 1.4).ceil() as i32, |v| v.3);
        let (tile, _, lbl_top) = compute_tile_rect(cx, iy, icon_px, cell_w, text_h, pad_top, gap, pad_bot, cw, ch);
        let thumb_path = crate::desk_thumbs::thumb_path(&dir, raw, is_dir, hdr);
        items.push(ItemLayout { idx: i, name: name.clone(), sys_idx, link, thumb_path, cx, iy, lbl_top, max_lbl_w, tile, sel, drop_lit, clip });
    }
    STATE.with_borrow_mut(|s| { s.items = Rc::new(items); s.icon_px = icon_px; s.font_px = font_px; s.cw = cw; s.ch = ch; });
}

unsafe fn fill_bg_dirty(surf: &mut Surface, dirty: RECT, live: bool, cutouts: &[RECT]) {
    let (cw, ch) = (surf.w, surf.h);
    let (x0, x1, y0, y1) = (dirty.left.clamp(0, cw), dirty.right.clamp(0, cw), dirty.top.clamp(0, ch), dirty.bottom.clamp(0, ch));
    if x1 <= x0 || y1 <= y0 { return; }
    if live {
        let buf = std::slice::from_raw_parts_mut(surf.bits, (cw * ch) as usize);
        for y in y0..y1 { buf[(y * cw) as usize + x0 as usize..(y * cw) as usize + x1 as usize].fill(0x0100_0000); }
        for cut in cutouts {
            let (cx0, cx1, cy0, cy1) = (cut.left.clamp(x0, x1), cut.right.clamp(x0, x1), cut.top.clamp(y0, y1), cut.bottom.clamp(y0, y1));
            for y in cy0..cy1 { buf[(y * cw) as usize + cx0 as usize..(y * cw) as usize + cx1 as usize].fill(0); }
        }
    } else {
        let (bmp, bw, bh) = WALL.get();
        if bmp != 0 && bw > 0 && bh > 0 {
            struct WallDc(std::cell::Cell<isize>); impl Drop for WallDc { fn drop(&mut self) { let p = self.0.get(); if p != 0 { unsafe { DeleteDC(p as HDC); } } } }
            thread_local! { static WALL_DC: WallDc = const { WallDc(std::cell::Cell::new(0)) }; }
            let (ox, oy) = desk::list_offset();
            if x0 + ox < 0 || y0 + oy < 0 || x1 + ox > bw || y1 + oy > bh {
                let buf = std::slice::from_raw_parts_mut(surf.bits, (cw * ch) as usize);
                for y in y0..y1 { buf[(y * cw) as usize + x0 as usize..(y * cw) as usize + x1 as usize].fill(0xFF00_0000); }
            }
            let mem = WALL_DC.with(|w| match w.0.get() as HDC { p if !p.is_null() => p, _ => { let p = CreateCompatibleDC(surf.dc); w.0.set(p as isize); p } });
            if !mem.is_null() { let old = SelectObject(mem, bmp as HGDIOBJ); BitBlt(surf.dc, x0, y0, x1 - x0, y1 - y0, mem, x0 + ox, y0 + oy, SRCCOPY); SelectObject(mem, old); }
        } else {
            let bg = argb(255, GetSysColor(COLOR_BACKGROUND));
            let buf = std::slice::from_raw_parts_mut(surf.bits, (cw * ch) as usize);
            for y in y0..y1 { buf[(y * cw) as usize + x0 as usize..(y * cw) as usize + x1 as usize].fill(bg); }
        }
    }
}

/// The shortcut arrow, in the same square as the icon: its own canvas already puts it bottom-left.
unsafe fn draw_link_arrow(g: *mut GpGraphics, x: i32, y: i32, px: i32, faded: bool) {
    let arrow = crate::desk_arrow::get(px); if arrow.is_null() { return; }
    if faded { draw_faded(g, arrow, x, y, px); } else { GdipDrawImageRectI(g, arrow as *mut GpImage, x, y, px, px); }
}

/// An icon at half strength (a cut file waiting to be pasted).
unsafe fn draw_faded(g: *mut GpGraphics, gp: *mut GpBitmap, x: i32, y: i32, px: i32) {
    let mut ia: *mut GpImageAttributes = ptr::null_mut();
    if GdipCreateImageAttributes(&mut ia) != 0 || ia.is_null() { return; }
    let cm = ColorMatrix { m: [1.0,0.0,0.0,0.0,0.0, 0.0,1.0,0.0,0.0,0.0, 0.0,0.0,1.0,0.0,0.0, 0.0,0.0,0.0,0.5,0.0, 0.0,0.0,0.0,0.0,1.0] };
    GdipSetImageAttributesColorMatrix(ia, ColorAdjustTypeBitmap, 1, &cm, ptr::null(), ColorMatrixFlagsDefault);
    GdipDrawImageRectRectI(g, gp as *mut GpImage, x, y, px, px, 0, 0, px, px, UnitPixel, ia, 0, ptr::null_mut());
    GdipDisposeImageAttributes(ia);
}

pub(super) unsafe fn render_core(list: HWND, dirty_opt: Option<RECT>, paint_dc: Option<HDC>) {
    // Whatever path exits below, the posted WM_DESK_RENDER is handled here (or superseded by this synchronous render):
    // never leave `s.pending` latched. It is also cleared in WM_DESK_RENDER before calling us.
    struct ClearPendingOnExit;
    impl Drop for ClearPendingOnExit {
        fn drop(&mut self) { STATE.with_borrow_mut(|s| s.pending = false); }
    }
    let _clear_pending = ClearPendingOnExit;
    if list.is_null() || IsWindowVisible(list) == 0 { return; }
    if RENDERING.replace(true) { RERENDER.set(true); return; }
    {
    let _guard = RenderGuard;
    let live = LIVE_MODE.get();
    let (cw, ch) = surface_extent(list, live);
    if cw <= 0 || ch <= 0 { return; }
    let lv_count = put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
    let items_stale = STATE.with_borrow(|s| s.items.len() != lv_count);
    let need_full = dirty_opt.is_none() || SURFACE_DIRTY.get() || items_stale || !SURFACE.with(|s| s.try_borrow().is_ok_and(|s| s.ready && s.w == cw && s.h == ch)) || STATE.with_borrow(|s| s.cw != cw || s.ch != ch);
    if need_full { refresh_layout(list, cw, ch); }

    let edit_hwnd = if live { SendMessageW(list, LVM_GETEDITCONTROL, 0, 0) as HWND } else { ptr::null_mut() };
    let edit_live = !edit_hwnd.is_null() && IsWindowVisible(edit_hwnd) != 0; if edit_live { blink_start(list); } else { blink_stop(list); }
    let edit_snap = edit_live.then(|| {
        let n = GetWindowTextLengthW(edit_hwnd).max(0) as usize;
        let mut tb = vec![0u16; n + 1];
        GetWindowTextW(edit_hwnd, tb.as_mut_ptr(), (n + 1) as i32);
        let txt = String::from_utf16_lossy(&tb[..n]);
        let (mut s0, mut s1) = (0u32, 0u32); SendMessageW(edit_hwnd, EM_GETSEL, &mut s0 as *mut u32 as usize, &mut s1 as *mut u32 as isize);
        // Keep the native EDIT on the box wrapped like the labels: the list view can shift it while typing.
        let br = match box_for_text(&txt) {
            Some(er) => {
                let mut wr: RECT = std::mem::zeroed();
                if GetWindowRect(edit_hwnd, &mut wr) != 0 {
                    let (mut tl, mut rb) = (POINT { x: wr.left, y: wr.top }, POINT { x: wr.right, y: wr.bottom });
                    ScreenToClient(list, &mut tl); ScreenToClient(list, &mut rb);
                    if tl.x != er.left || tl.y != er.top || rb.x != er.right || rb.y != er.bottom {
                        SetWindowPos(edit_hwnd, ptr::null_mut(), er.left, er.top, er.right - er.left, er.bottom - er.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
                er
            }
            None => {
                let mut er: RECT = std::mem::zeroed(); if GetWindowRect(edit_hwnd, &mut er) == 0 { return None; }
                let (mut tl, mut rb) = (POINT { x: er.left, y: er.top }, POINT { x: er.right, y: er.bottom });
                ScreenToClient(list, &mut tl); ScreenToClient(list, &mut rb);
                RECT { left: tl.x, top: tl.y, right: rb.x, bottom: rb.y }
            }
        };
        HideCaret(edit_hwnd);
        Some((br, txt, s0 as usize, s1 as usize))
    }).flatten();

    let (items, cutouts, hot, marquee, drag_ghost, icon_px, font_px) = STATE.with_borrow_mut(|s| {
        if need_full { s.pending = false; }
        (Rc::clone(&s.items), s.cutouts.clone(), s.hot, s.marquee, s.drag_ghost.clone(), s.icon_px.max(1), s.font_px.max(10.0))
    });
    let full = RECT { left: 0, top: 0, right: cw, bottom: ch };
    let dirty = if need_full || SURFACE_DIRTY.get() { full } else { rect_clamp(dirty_opt.unwrap_or(full), cw, ch) };
    if !rect_empty(dirty) {
    // Pre-warm shell icons before borrowing SURFACE: SHGetImageList / GetIcon can pump COM messages (#722).
    // Files with a thumbnail are asked for it here; the system icon stays as fallback until it arrives (#1109).
    for it in items.iter() {
        if rects_intersect(rect_inflate(it.tile, 6), dirty) {
            let thumb = it.thumb_path.as_ref().map_or(ptr::null_mut(), |p| crate::desk_thumbs::get(p, icon_px));
            if thumb.is_null() { let _ = desk_icons::ensure_cached(it.sys_idx, icon_px); }
            if it.link { let _ = crate::desk_arrow::ensure(icon_px); }
            if let Some(p) = &it.thumb_path { crate::desk_thumbs::ensure(list, p, icon_px); }
        }
    }
    if let Some(ghost) = &drag_ghost {
        for icon in &ghost.icons {
            let _ = desk_icons::ensure_cached(icon.sys_idx, icon_px);
        }
        if ghost.icons.iter().any(|i| i.link) { let _ = crate::desk_arrow::ensure(icon_px); }
    }

    let pre_dirty = SURFACE_DIRTY.replace(false);
    if pre_dirty && !need_full { RERENDER.set(true); }
    SURFACE.with(|cell| {
        let Ok(mut surf) = cell.try_borrow_mut() else { RERENDER.set(true); return; };
        let surf = &mut *surf;
        if !surf.ensure(cw, ch) { return; }
        let was_ready = surf.ready && !pre_dirty;
        let eff = if !was_ready { full } else { dirty };
        fill_bg_dirty(surf, eff, live, &cutouts);

        let mut gpbmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(cw, ch, cw * 4, PX_PARGB, surf.bits as *mut u8, &mut gpbmp) == 0 && !gpbmp.is_null() {
            let mut g: *mut GpGraphics = ptr::null_mut();
            if GdipGetImageGraphicsContext(gpbmp as *mut GpImage, &mut g) == 0 && !g.is_null() {
                GdipSetClipRectI(g, eff.left, eff.top, eff.right - eff.left, eff.bottom - eff.top, CombineModeReplace);
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
                let (accent, rad) = (ui::pal().accent, ui::sc(4) as f32);

                // Draw expanded labels over the neighbouring rows, without disturbing index order.
                for it in items.iter().filter(|it| !it.sel).chain(items.iter().filter(|it| it.sel)) {
                    if !rects_intersect(rect_inflate(it.tile, 6), eff) { continue; }
                    let is_hot = hot == it.idx as isize;
                    if it.drop_lit { draw_rounded_rect(g, it.tile, rad, argb(96, accent), Some((argb(215, accent), 1.5))); }
                    else if it.sel && is_hot { draw_rounded_rect(g, it.tile, rad, 0x4DFF_FFFF, Some((0x9EFF_FFFF, 1.0))); }
                    else if it.sel { draw_rounded_rect(g, it.tile, rad, 0x3DFF_FFFF, Some((0x7AFF_FFFF, 1.0))); }
                    else if is_hot { draw_rounded_rect(g, it.tile, rad, 0x24FF_FFFF, Some((0x3DFF_FFFF, 1.0))); }

                    let (ix, iy) = (it.cx - icon_px / 2, it.iy);
                    let gp_thumb = it.thumb_path.as_ref().map_or(ptr::null_mut(), |p| crate::desk_thumbs::get(p, icon_px));
                    let gp_icon = if gp_thumb.is_null() { desk_icons::get_cached(it.sys_idx, icon_px) } else { gp_thumb };
                    if !gp_icon.is_null() && it.clip == crate::clipcue::CUT {
                        draw_faded(g, gp_icon, ix, iy, icon_px); // cut: half-faded, like Explorer
                        if it.link { draw_link_arrow(g, ix, iy, icon_px, true); }
                    }
                    else if !gp_icon.is_null() {
                        GdipDrawImageRectI(g, gp_icon as *mut GpImage, ix, iy, icon_px, icon_px);
                        if it.link { draw_link_arrow(g, ix, iy, icon_px, false); }
                    }
                    if it.clip == crate::clipcue::COPY { draw_rounded_rect(g, it.tile, rad, 0, Some((argb(150, accent), 1.0))); } // copied: a thin accent outline
                    if !(edit_snap.is_some() && it.sel) {
                        if let Some((lbl, lw, lh, _, pad)) = ensure_label(&it.name, it.max_lbl_w, font_px, label_lines(it.sel)) {
                            GdipDrawImageRectI(g, lbl as *mut GpImage, it.cx - lw / 2, it.lbl_top - pad, lw, lh);
                        }
                    }
                }
                if let Some((a, b)) = marquee {
                    let mr = norm_rect(a, b);
                    if rects_intersect(rect_inflate(mr, 2), eff) { draw_crisp_marquee(g, mr, accent); }
                }
                if let Some(ghost) = &drag_ghost {
                    let mut ia: *mut GpImageAttributes = ptr::null_mut();
                    if GdipCreateImageAttributes(&mut ia) == 0 && !ia.is_null() {
                        let cm = ColorMatrix { m: [1.0,0.0,0.0,0.0,0.0, 0.0,1.0,0.0,0.0,0.0, 0.0,0.0,1.0,0.0,0.0, 0.0,0.0,0.0,0.72,0.0, 0.0,0.0,0.0,0.0,1.0] };
                        GdipSetImageAttributesColorMatrix(ia, ColorAdjustTypeBitmap, 1, &cm, ptr::null(), ColorMatrixFlagsDefault);
                        for icon in ghost.icons.iter().rev() {
                            let gp = desk_icons::get_cached(icon.sys_idx, icon_px);
                            if !gp.is_null() {
                                GdipDrawImageRectRectI(g, gp as *mut GpImage, icon.x, icon.y, icon_px, icon_px, 0, 0, icon_px, icon_px, UnitPixel, ia, 0, ptr::null_mut());
                            }
                            if icon.link {
                                let arrow = crate::desk_arrow::get(icon_px);
                                if !arrow.is_null() {
                                    GdipDrawImageRectRectI(g, arrow as *mut GpImage, icon.x, icon.y, icon_px, icon_px, 0, 0, icon_px, icon_px, UnitPixel, ia, 0, ptr::null_mut());
                                }
                            }
                        }
                        GdipDisposeImageAttributes(ia);
                    }
                }
                if let Some((br, ref txt, s0, s1)) = edit_snap {
                    draw_rounded_rect(g, br, 3.0, 0xEE1E_1E1E, Some((argb(235, accent), 1.5)));
                    draw_edit_text(g, txt, br, s0, s1, accent, blink_on());
                }
                GdipResetClip(g); GdipDeleteGraphics(g);
            }
            GdipDisposeImage(gpbmp as *mut GpImage);
        }
        surf.ready = true;

        if live {
            let (scr, pt0, sz) = (GetDC(ptr::null_mut()), POINT { x: 0, y: 0 }, SIZE { cx: cw, cy: ch });
            let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let partial = was_ready && (eff.left > 0 || eff.top > 0 || eff.right < cw || eff.bottom < ch);
            let (x, y) = desk::list_offset();
            let dst = POINT { x, y };
            let ulwi = UPDATELAYEREDWINDOWINFO { cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32, hdcDst: scr, pptDst: &dst, psize: &sz, hdcSrc: surf.dc, pptSrc: &pt0, crKey: 0, pblend: &bf, dwFlags: ULW_ALPHA, prcDirty: &eff };
            if !partial || UpdateLayeredWindowIndirect(list, &ulwi) == 0 {
                UpdateLayeredWindow(list, scr, &dst, &sz, surf.dc, &pt0, 0, &bf, ULW_ALPHA);
            }
            ReleaseDC(ptr::null_mut(), scr);
        } else {
            let (dx, dy, dw, dh) = (eff.left, eff.top, eff.right - eff.left, eff.bottom - eff.top);
            if let Some(hdc) = paint_dc { BitBlt(hdc, dx, dy, dw, dh, surf.dc, dx, dy, SRCCOPY); }
            else { let hdc = GetDC(list); if !hdc.is_null() { BitBlt(hdc, dx, dy, dw, dh, surf.dc, dx, dy, SRCCOPY); ReleaseDC(list, hdc); } }
        }
    });
    }
    }
    if (SURFACE_DIRTY.get() || RERENDER.replace(false)) && IsWindowVisible(list) != 0 { request_render(list); }
}
