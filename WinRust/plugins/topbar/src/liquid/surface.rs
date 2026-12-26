//! Glass surface baking (`base`), alpha finishing (`finish`), layered presentation (`present`), and PNG dump.

use super::*;
use super::capture::{Area, CACHE, HOME, bar_capture_area, cut, flat, grab_for, keep, look_again, take_look, trace};
use super::fade::{Key, fade_frame};
use super::gpu::{FAILS, GpuMiss, Job, PAUSED, READY, STATE, TX, invalidate_if_visible, miss_action};
use super::tilt_fill::{TILT, show_tilted};

/// Fills the frame of a surface (`bits`: `w` x `h` BGRA pixels) with its glass: the whole client area is one shape
/// with corners of `radius` px. `live`: the surface stays on screen (the dock, its notch), so its screen copy is taken
/// again after `refresh`. The dock's copy spans the screen's width: its width changes.
pub(crate) unsafe fn base(hwnd: HWND, bits: *mut u32, w: i32, h: i32, radius: i32, mat: Mat, live: bool) {
    if bits.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let frame = std::slice::from_raw_parts_mut(bits, (w * h) as usize);
    let cfg = winrust_common::style::glass_cfg();
    let light = winrust_common::style::mac_light();
    let gpu = cfg.liquid && mat != Mat::Label;
    if gpu { warm(); } else if !cfg.liquid { super::gpu::stop_worker(); }
    let id = hwnd as isize;
    let mut wr: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut wr);
    if let Some((x, y)) = HOME.get() {
        (wr.left, wr.top) = (x, y);
    }
    let m = crate::sc(28); // room around the glass: its blur and bend read the backdrop past its edge
    let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
    let (vr, vb) = (vx + GetSystemMetrics(SM_CXVIRTUALSCREEN), vy + GetSystemMetrics(SM_CYVIRTUALSCREEN));
    let scene = Area { left: wr.left - m, top: wr.top - m, right: wr.left + w + m, bottom: wr.top + h + m };
    let need = Area { left: scene.left.max(vx), top: scene.top.max(vy), right: scene.right.min(vr), bottom: scene.bottom.min(vb) };
    let want = bar_capture_area(need, id == crate::BAR.load(Relaxed), crate::barmon::rect());
    let use_gpu = gpu && ready();
    CACHE.with_borrow_mut(|c| {
        if !c.contains_key(&id) {
            c.retain(|&k, _| IsWindow(k as HWND) != 0); // closed windows: each keeps about 5 MB of pictures
        }
    });
    if use_gpu {
        let (have, shown) = CACHE.with_borrow_mut(|c| {
            c.get_mut(&id).map_or((false, false), |e| {
                take_look(e);
                let covers = !e.cap_px.is_empty() && e.cap.left <= need.left && e.cap.right >= need.right && e.cap.top <= need.top && e.cap.bottom >= need.bottom;
                // out of date, but good enough until the new copy is there (stale again meanwhile: one more after it)
                if covers && live && e.stale && e.shown && e.look.is_none() && look_again(e, hwnd, want) {
                    e.stale = false;
                }
                (covers && (!(live && e.stale) || e.look.is_some()), e.shown)
            })
        });
        if !have {
            let t0 = std::time::Instant::now();
            let px = grab_for(hwnd, shown, want);
            trace(if shown { "capture-behind" } else { "capture" }, t0, want.right - want.left, want.bottom - want.top);
            CACHE.with_borrow_mut(|c| {
                let e = c.entry(id).or_default();
                keep(e, want, px);
                (e.stale, e.look) = (false, None);
            });
        }
    }
    CACHE.with_borrow_mut(|c| {
        let e = c.entry(id).or_default();
        e.live = live;
        let key = Key { serial: if use_gpu { e.serial } else { 0 }, x: scene.left, y: scene.top, w, h, radius, mat: mat as u8, tint: cfg.tint, clarity: cfg.clarity, light, gpu: use_gpu };
        if e.key != key || e.baked.len() != frame.len() {
            let t0 = std::time::Instant::now();
            let (sw, sh) = (w + 2 * m, h + 2 * m);
            // The glass is rendered small and stretched: it is a blur, so nothing is lost, and a panel opens in a
            // fraction of the time (a third of the size is a ninth of the pixels to upload, render and read back).
            // The bar is rendered pixel for pixel: its bend and its rim are fine detail. A panel is a deep blur:
            // rendered at half size and stretched it looks the same and opens in a quarter of the time.
            let f = if mat == Mat::Panel && crate::SCALE.get() >= 2.0 { 2 } else { 1 };
            let (lw, lh) = ((sw + f - 1) / f, (sh + f - 1) / f);
            let mut glass = None;
            // a render this surface already waited for goes on: its answer is taken even when the picture behind has changed
            // since (asked anew each time, a slow GPU would never get one through), and the next frame asks for the new one
            let same = |a: &Key| Key { serial: a.serial, x: a.x, y: a.y, ..key } == *a;
            let mut asked = e.asked.take().filter(|a| use_gpu && same(&a.0));
            let mut made = key;
            let mut send_miss = GpuMiss::Unavailable;
            if use_gpu && asked.is_none() {
                // the backdrop of the scene, cut from the copy and averaged down (black where it runs off the screen)
                let (cw, ch) = (e.cap.right - e.cap.left, e.cap.bottom - e.cap.top);
                let (ox, oy) = (scene.left - e.cap.left, scene.top - e.cap.top);
                let mut bg = vec![0u8; (lw * lh * 4) as usize];
                for ly in 0..lh {
                    for lx in 0..lw {
                        let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                        for dy in 0..f {
                            let sy = oy + ly * f + dy;
                            if sy < 0 || sy >= ch {
                                continue;
                            }
                            for dx in 0..f {
                                let sx = ox + lx * f + dx;
                                if sx < 0 || sx >= cw {
                                    continue;
                                }
                                let p = e.cap_px[(sy * cw + sx) as usize];
                                r += p >> 16 & 255;
                                g += p >> 8 & 255;
                                b += p & 255;
                                n += 1;
                            }
                        }
                        let o = ((ly * lw + lx) * 4) as usize;
                        if n > 0 {
                            bg[o] = (r / n) as u8;
                            bg[o + 1] = (g / n) as u8;
                            bg[o + 2] = (b / n) as u8;
                        }
                        bg[o + 3] = 255;
                    }
                }
                let k = 1.0 / f as f32;
                let (reply, got) = sync_channel(1);
                let job = Job { hwnd: id, w: lw as u32, h: lh as u32, ppp: crate::SCALE.get().max(0.5) * k, bg, shape: [m as f32 * k, m as f32 * k, w as f32 * k, h as f32 * k, radius as f32 * k], mat, tint: cfg.tint as f32 / 100.0, clarity: cfg.clarity as f32 / 100.0, light };
                asked = match TX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    Some(t) => match t.try_send((job, reply)) {
                        Ok(()) => Some((key, got, t0)),
                        Err(TrySendError::Disconnected(_)) => { READY.store(false, Relaxed); STATE.store(3, Relaxed); None }
                        Err(TrySendError::Full(_)) => { send_miss = GpuMiss::QueueFull; None }
                    },
                    None => None,
                };
            }
            if use_gpu {
                // On screen already: nothing waits, the old glass stays until the new one is there (the worker has the surface
                // painted again then). A surface that has nothing to show yet waits a little, or it would open plain.
                let old = e.shown && e.baked.len() == frame.len();
                let wait = std::time::Instant::now();
                let mut miss = send_miss;
                if let Some((of, got, since)) = asked {
                    made = of;
                    match got.recv_timeout(Duration::from_millis(if old { 0 } else { 150 })) {
                        Ok(px) => {
                            glass = Some(px).filter(|px| px.len() == (lw * lh * 4) as usize);
                            if glass.is_none() { miss = GpuMiss::BadReply; }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            let hung = since.elapsed() >= Duration::from_secs(1);
                            if !hung { e.asked = Some((of, got, since)); }
                            miss = GpuMiss::Pending { hung, waited_ms: wait.elapsed().as_millis().min(u32::MAX as u128) as u32 };
                        }
                        Err(RecvTimeoutError::Disconnected) => miss = GpuMiss::Superseded,
                    }
                }
                // a busy GPU (4K, capture overlays) misses a few frames: pause and try again, never give up for good (#928)
                if glass.is_some() {
                    FAILS.store(0, Relaxed);
                } else {
                    let (next_fails, pause, retry) = miss_action(miss, FAILS.load(Relaxed), ready(), IsWindowVisible(hwnd) != 0);
                    FAILS.store(next_fails, Relaxed);
                    if pause { PAUSED.store(crate::now_ms() + 30_000, Relaxed); }
                    if old {
                        e.key = Key::default();
                        trace("late", t0, w, h);
                        if retry && e.asked.is_none() { InvalidateRect(hwnd, std::ptr::null(), 0); }
                        frame.copy_from_slice(&e.baked);
                        return;
                    }
                }
            }
            let mut baked = vec![0xFF00_0000 | flat(mat, light); frame.len()];
            if let Some(px) = &glass {
                // stretched back, between the four nearest: 8-bit fixed point
                let at = |v: i32, max: i32| {
                    let u = (((v + m) * 2 + 1) * 256 / (2 * f) - 128).clamp(0, (max - 1) * 256);
                    ((u >> 8) as usize, ((u >> 8) + 1).min(max - 1) as usize, (u & 255) as u32)
                };
                let xs: Vec<(usize, usize, u32)> = (0..w).map(|x| at(x, lw)).collect();
                for y in 0..h {
                    let (y0, y1, wy) = at(y, lh);
                    let (r0, r1) = (&px[y0 * lw as usize * 4..(y0 + 1) * lw as usize * 4], &px[y1 * lw as usize * 4..(y1 + 1) * lw as usize * 4]);
                    let dst = &mut baked[(y * w) as usize..((y + 1) * w) as usize];
                    for (d, &(x0, x1, wx)) in dst.iter_mut().zip(&xs) {
                        let ch = |c: usize| {
                            let top = r0[x0 * 4 + c] as u32 * (256 - wx) + r0[x1 * 4 + c] as u32 * wx;
                            let bot = r1[x0 * 4 + c] as u32 * (256 - wx) + r1[x1 * 4 + c] as u32 * wx;
                            (top * (256 - wy) + bot * wy) >> 16
                        };
                        *d = 0xFF00_0000 | ch(0) << 16 | ch(1) << 8 | ch(2);
                    }
                }
            }
            e.spans = cut(&mut baked, w, h, radius);
            // on screen with glass of this size: the frame goes over to the new glass (see `fade_frame`)
            let old = std::mem::replace(&mut e.baked, baked);
            if e.shown && e.was.is_empty() && old.len() == e.last.len() && old.len() == frame.len() {
                e.was = old;
            }
            // a failed render is tried again on the next frame (until the GPU is given up on)
            e.key = if use_gpu && glass.is_none() { Key::default() } else { made };
            if e.key != key && glass.is_some() {
                invalidate_if_visible(hwnd);
            }
            trace(if glass.is_some() { "glass" } else { "plain" }, t0, w, h);
        }
        frame.copy_from_slice(&e.baked);
    });
}

/// The alpha of a frame painted over `base` put right (see `present`, which also shows it): for a window that shows
/// its frame itself (the dock's notch, which adds its feet and fades).
pub(crate) unsafe fn finish(hwnd: HWND, bits: *mut u32, w: i32, h: i32) {
    if bits.is_null() || w <= 0 || h <= 0 {
        return;
    }
    GdiFlush();
    let frame = std::slice::from_raw_parts_mut(bits, (w * h) as usize);
    CACHE.with_borrow_mut(|c| {
        let e = c.entry(hwnd as isize).or_default();
        if e.baked.len() == frame.len() && e.spans.len() == h as usize {
            for y in 0..h as usize {
                let (a, b) = e.spans[y];
                let row = &mut frame[y * w as usize..(y + 1) * w as usize];
                let cut = &e.baked[y * w as usize..(y + 1) * w as usize];
                row[..a as usize].copy_from_slice(&cut[..a as usize]);
                row[b as usize..].copy_from_slice(&cut[b as usize..]);
                for p in &mut row[a as usize..b as usize] {
                    *p |= 0xFF00_0000;
                }
            }
        } else {
            frame.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        }
        e.shown = true;
    });
}

/// Shows the frame painted over `base`: GDI leaves alpha at 0 where it drew, so the solid part of each row is made
/// opaque again and the soft corners are put back as they were cut.
pub(crate) unsafe fn present(hwnd: HWND, dc: HDC, bits: *mut u32, w: i32, h: i32) {
    if bits.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let t0 = std::time::Instant::now();
    finish(hwnd, bits, w, h);
    let frame = std::slice::from_raw_parts_mut(bits, (w * h) as usize);
    if let Some(file) = PICTURE.get() {
        picture(file, frame, w, h);
        return; // never handed to Windows: the panel stays unseen and clicks pass through where it would be
    }
    // the dock that lies down and stands up keeps its frame, to lean it without painting again
    let lean = TILT.with_borrow_mut(|m| {
        let Some(t) = m.get_mut(&(hwnd as isize)) else { return 0.0 };
        t.frame.clear();
        t.frame.extend_from_slice(frame);
        (t.w, t.h) = (w, h);
        t.k
    });
    // new glass that comes while the dock slides is simply there: no going over to it
    let sliding = (hwnd as isize == crate::BAR.load(Relaxed) && crate::bar_sliding()) || crate::second::dock_sliding(hwnd);
    fade_frame(hwnd, frame, w, h, lean > 0.0 || sliding);
    if lean > 0.0 {
        show_tilted(hwnd);
        trace("present", t0, w, h);
        return;
    }
    let dim_k = crate::dim::amount(hwnd);
    if dim_k > 0 {
        crate::dim::darken_pixels(frame, dim_k);
    }
    let mut wr: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut wr);
    let size = SIZE { cx: w, cy: h };
    let src = POINT { x: 0, y: 0 };
    let dst = POINT { x: wr.left, y: wr.top };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    UpdateLayeredWindow(hwnd, null_mut(), &dst, &size, dc, &src, 0, &blend, ULW_ALPHA);
    trace("present", t0, w, h);
}

/// `topbar --preview <panel>` with OXID_PREVIEW_SHOT=<file.bmp>: every frame is written to that file instead of
/// A frame as a 32-bit BMP, top row first (the alpha is the glass's own).
pub(super) fn picture(file: &std::path::Path, frame: &[u32], w: i32, h: i32) {
    let bytes = frame.len() as u32 * 4;
    let mut out = Vec::with_capacity(54 + bytes as usize);
    out.extend_from_slice(b"BM");
    for v in [54 + bytes, 0, 54, 40, w as u32, (-h) as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[1, 0, 32, 0]); // one plane, 32 bits
    for v in [0u32, bytes, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend(frame.iter().flat_map(|p| p.to_le_bytes()));
    let _ = std::fs::write(file, out);
}

