use super::icons::{battery_color, charge_moves};
use super::surface::{FrameBuf, frame_buffer, replace_dc_bitmap};
use std::cell::Cell;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetCurrentObject, GetDC, OBJ_BITMAP, ReleaseDC, SelectObject};

#[test]
fn battery_colour_prefers_charging_and_low_over_the_power_saver() {
    let (normal, good, warn, bad) = (0x0011_2233, crate::GOOD, crate::WARN, crate::BAD);
    // plugged in: green, though the saver is on and the level is low
    assert_eq!(battery_color(80, true, true, normal), good);
    assert_eq!(battery_color(15, true, false, normal), good);
    // 15 % or less on battery: red, even with the saver on
    assert_eq!(battery_color(15, false, true, normal), bad);
    assert_eq!(battery_color(15, false, false, normal), bad);
    // the saver turns the battery yellow above the warning level
    assert_eq!(battery_color(16, false, true, normal), warn);
    assert_eq!(battery_color(80, false, true, normal), warn);
    // nothing on: the bar's text colour
    assert_eq!(battery_color(80, false, false, normal), normal);
}

#[test]
fn the_battery_moves_only_while_charging_with_the_animation_on() {
    assert!(charge_moves(0, true, true, false) && charge_moves(99, true, true, false));
    assert!(!charge_moves(100, true, true, false)); // full
    assert!(!charge_moves(80, true, false, false)); // held by a charge limit
    assert!(!charge_moves(80, false, false, false)); // on battery
    assert!(!charge_moves(-1, true, true, false)); // no battery
    assert!((-1..=100).all(|pct| !charge_moves(pct, true, true, true))); // the animation is off
}

#[test]
fn replacing_cached_bg_bitmap_swaps_safely_and_keeps_old_on_null() {
    unsafe {
        let scr = GetDC(null_mut());
        let dc = CreateCompatibleDC(scr);
        let first = CreateCompatibleBitmap(scr, 16, 16);
        let second = CreateCompatibleBitmap(scr, 32, 16);
        ReleaseDC(null_mut(), scr);
        assert!(!dc.is_null() && !first.is_null() && !second.is_null());

        let stock = SelectObject(dc, first);
        assert_eq!(replace_dc_bitmap(dc, first, null_mut()), first);
        assert_eq!(GetCurrentObject(dc, OBJ_BITMAP as u32), first);

        let active = replace_dc_bitmap(dc, first, second);
        assert_eq!(active, second);
        assert_eq!(GetCurrentObject(dc, OBJ_BITMAP as u32), second);

        SelectObject(dc, stock);
        DeleteObject(second);
        DeleteDC(dc);
    }
}

#[test]
fn frame_buffer_reuses_same_size_and_reallocates_on_change() {
    unsafe {
        let scr = GetDC(null_mut());
        let slot = Cell::new(FrameBuf::EMPTY);

        let (dc1, bits1) = frame_buffer(&slot, scr, 64, 24, false);
        assert!(!dc1.is_null() && bits1.is_null());
        let bmp1 = slot.get().bmp;

        let (dc2, bits2) = frame_buffer(&slot, scr, 64, 24, false);
        assert_eq!(dc2, dc1);
        assert!(bits2.is_null());
        assert_eq!(slot.get().bmp, bmp1);

        let (dc3, bits3) = frame_buffer(&slot, scr, 64, 24, true);
        assert_eq!(dc3, dc1);
        assert!(!bits3.is_null());
        let bmp3 = slot.get().bmp;
        assert_ne!(bmp3, bmp1);

        let (dc4, bits4) = frame_buffer(&slot, scr, 96, 24, true);
        assert_eq!(dc4, dc1);
        assert!(!bits4.is_null());
        assert_ne!(slot.get().bmp, bmp3);

        let other = Cell::new(FrameBuf::EMPTY);
        let (dc5, _) = frame_buffer(&other, scr, 120, 32, false);
        assert!(!dc5.is_null() && dc5 != dc4);
        assert_eq!(frame_buffer(&slot, scr, 96, 24, true), (dc4, bits4));
        assert_eq!(frame_buffer(&other, scr, 120, 32, false).0, dc5);
        other.get().release();
        let final_buf = slot.get();
        DeleteDC(final_buf.dc);
        DeleteObject(final_buf.bmp);
        ReleaseDC(null_mut(), scr);
    }
}

#[test]
fn settled_row_requires_exact_positions_and_current_button_identities() {
    use super::bar::row_settled;
    use crate::{Btn, DragButton, Pin};
    let pins = [Pin {
        lnk: vec![65, 0], target: String::new(), args: String::new(), aumid: String::new(),
        icon: null_mut(), file_manager: false,
    }];
    let button = |pin, wins| Btn { pin, wins, icon: null_mut(), mon: 0, title: String::new() };
    let btns = [button(None, vec![]), button(Some(0), vec![]), button(None, vec![null_mut()])];
    let mut slides = [(DragButton::Pin(vec![65, 0]), 40.0), (DragButton::Window(0), 80.0)];
    let settled = |row: &[(DragButton, f32)]| row_settled(&btns, &pins, row, |i| i * 40);
    assert!(settled(&slides));
    assert!(!settled(&slides[..1]));
    assert!(!row_settled(&btns[..2], &pins, &slides, |i| i * 40));
    slides[1].1 = 79.9;
    assert!(!settled(&slides));
    slides[1].1 = 80.0;
    slides[0].0 = DragButton::Pin(vec![66, 0]);
    assert!(!settled(&slides));
    slides[0].0 = DragButton::Pin(vec![65, 0]);
    slides[1].0 = DragButton::Window(1);
    assert!(!settled(&slides));
}

#[test]
fn power_buttons_at_rest_keep_translucent_bar_background() {
    const CHILD: &str = "WINRUST_POWER_BACKDROP_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let profile = std::env::temp_dir().join(format!("winrust-power-backdrop-{}", std::process::id()));
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "paint::paint_tests::power_buttons_at_rest_keep_translucent_bar_background", "--nocapture"])
            .env(CHILD, "1").env("APPDATA", &profile).env_remove("WINRUST_STYLE").output().unwrap();
        let _ = std::fs::remove_dir_all(&profile);
        assert!(result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
        return;
    }
    unsafe {
        use super::icons::fill;
        use super::surface::{back_buffer, background, composite_pixel};
        use crate::i18n::style::{OwnStyle, Style, set_own_style};
        use crate::{GdiplusStartup, GdiplusStartupInput, NONE, RECT, bar_fonts, layout, paint_power, pal, power_keys, sc};
        use windows_sys::Win32::Graphics::Gdi::{GdiFlush, SetBkMode, TRANSPARENT};

        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        inp.GdiplusVersion = 1;
        assert_eq!(GdiplusStartup(&mut tok, &inp, null_mut()), 0);

        let (w, h) = (160, 160);
        let scr = GetDC(null_mut());
        let dc = CreateCompatibleDC(scr);
        let (bmp, bits) = back_buffer(scr, w, h, true);
        ReleaseDC(null_mut(), scr);
        assert!(!dc.is_null() && !bmp.is_null() && !bits.is_null());
        let old = SelectObject(dc, bmp);
        let cr = RECT { left: 0, top: 0, right: w, bottom: h };
        let _pm = winrust_common::dwrite::premultiplied_scope(true);
        SetBkMode(dc, TRANSPARENT as i32);

        for style in [Style::Win11Light, Style::Win11Dark, Style::Normal] {
            set_own_style(OwnStyle::Fixed(style));
            // The hover drawn for the previous style fades out over time: without this its rest looks like a pill.
            crate::HV.with_borrow_mut(|m| m.clear());
            let f_glyph = bar_fonts()[2];
            let prev = SelectObject(dc, f_glyph);
            let keys = power_keys();
            assert!(keys.len() >= 2, "expected restart and shutdown buttons");
            let alpha = 128u8;
            let mut l = layout(1920);
            l.power = (16, 16 + keys.len() as i32 * sc(32));

            // Both horizontal and vertical layouts stay clear at rest (no opaque resting pill, no dark AA corners).
            let horiz = |x, len| RECT { left: x, top: 4, right: x + len, bottom: 44 };
            let vert_cell = |y, len| RECT { left: 6, top: y, right: 46, bottom: y + len };
            for (corners, span_rect, is_vert) in [
                ([(l.power.0, 4), (l.power.0 + 1, 5), (l.power.1 - 1, 4), (l.power.1 - 2, 43), (l.power.0, 43)],
                    RECT { left: l.power.0, top: 4, right: l.power.1, bottom: 44 }, false),
                ([(6, l.power.0), (7, l.power.0 + 1), (45, l.power.0), (44, l.power.1 - 1), (6, l.power.1 - 1)],
                    RECT { left: 6, top: l.power.0, right: 46, bottom: l.power.1 }, true),
            ] {
                fill(dc, cr, pal().bg, 0);
                let mut bg = Vec::new();
                background(bits, w, h, &mut bg);
                if is_vert { paint_power(dc, &l, NONE, f_glyph, vert_cell); } else { paint_power(dc, &l, NONE, f_glyph, horiz); }
                GdiFlush();
                let px = std::slice::from_raw_parts(bits, (w * h) as usize);
                let expected_bg = composite_pixel(bg[0], bg[0], alpha);
                for (x, y) in corners {
                    let idx = (y * w + x) as usize;
                    assert_eq!(composite_pixel(bg[idx], px[idx], alpha), expected_bg,
                        "style={style:?} resting power corner ({x},{y}) painted raw=0x{:08X}", px[idx]);
                }
                let drawn = (span_rect.top..span_rect.bottom)
                    .flat_map(|y| (span_rect.left..span_rect.right).map(move |x| (y * w + x) as usize))
                    .filter(|&i| px[i] != bg[i]).count();
                assert!(drawn > 0, "style={style:?} power button glyphs should still be drawn");
            }

            // Hovering one power button highlights only its cell; the neighbouring resting cell keeps the translucent bar.
            fill(dc, cr, pal().bg, 0);
            let mut bg = Vec::new();
            background(bits, w, h, &mut bg);
            paint_power(dc, &l, keys[0], f_glyph, horiz);
            GdiFlush();
            let px = std::slice::from_raw_parts(bits, (w * h) as usize);
            let expected_bg = composite_pixel(bg[0], bg[0], alpha);
            let second_corner = (4 * w + l.power.0 + sc(32)) as usize;
            assert_eq!(composite_pixel(bg[second_corner], px[second_corner], alpha), expected_bg,
                "style={style:?} non-hovered power button should keep translucent background");

            SelectObject(dc, prev);
        }

        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

#[test]
fn widget_pills_respect_bar_opacity_and_glass() {
    const CHILD: &str = "WINRUST_WIDGET_OPACITY_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let profile = std::env::temp_dir().join(format!("winrust-widget-opacity-{}", std::process::id()));
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "paint::paint_tests::widget_pills_respect_bar_opacity_and_glass", "--nocapture"])
            .env(CHILD, "1").env("APPDATA", &profile).env_remove("WINRUST_STYLE").output().unwrap();
        let _ = std::fs::remove_dir_all(&profile);
        assert!(result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
        return;
    }
    unsafe {
        use super::icons::fill;
        use super::surface::{back_buffer, background, composite_pixel};
        use crate::i18n::style::{OwnStyle, Style, set_own_style};
        use crate::{GdiplusStartup, GdiplusStartupInput, Opt, RECT, liquid, opt_vals, pal, sc, widgets};
        use std::sync::atomic::Ordering::Relaxed;
        use windows_sys::Win32::Graphics::Gdi::{GdiFlush, SetBkMode, TRANSPARENT};

        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        inp.GdiplusVersion = 1;
        assert_eq!(GdiplusStartup(&mut tok, &inp, null_mut()), 0);
        set_own_style(OwnStyle::Fixed(Style::Win11Light));

        opt_vals()[Opt::CpuWidget as usize].store(1, Relaxed);
        widgets::poll();

        let (w, h) = (240, 48);
        let scr = GetDC(null_mut());
        let dc = CreateCompatibleDC(scr);
        let (bmp, bits) = back_buffer(scr, w, h, true);
        ReleaseDC(null_mut(), scr);
        assert!(!dc.is_null() && !bmp.is_null() && !bits.is_null());
        let old = SelectObject(dc, bmp);
        let cr = RECT { left: 0, top: 0, right: w, bottom: h };
        SetBkMode(dc, TRANSPARENT as i32);

        // Translucent bar: skip the opaque resting widget pill so corners fade with the bar, while text still renders.
        fill(dc, cr, pal().bg, 0);
        let mut bg = Vec::new();
        background(bits, w, h, &mut bg);
        let _pm = winrust_common::dwrite::premultiplied_scope(true);
        widgets::paint_for(dc, 8, 4, 44, false, 128);
        GdiFlush();
        let px = std::slice::from_raw_parts(bits, (w * h) as usize);
        let corner = (8 * w + 8 + sc(4) + 2) as usize;
        assert_eq!(composite_pixel(bg[corner], px[corner], 128), composite_pixel(bg[0], bg[0], 128),
            "translucent bar widget must not paint an opaque resting pill");
        let drawn = (8..40).flat_map(|y| (8..w).map(move |x| (y * w + x) as usize))
            .filter(|&i| px[i] != bg[i]).count();
        assert!(drawn > 0, "widget text should still render on a translucent bar");

        // Opaque bar: keep the resting pill backdrop.
        drop(_pm);
        fill(dc, cr, pal().bg, 0);
        let mut bg_opaque = Vec::new();
        background(bits, w, h, &mut bg_opaque);
        widgets::paint_for(dc, 8, 4, 44, false, 255);
        GdiFlush();
        let px_opaque = std::slice::from_raw_parts(bits, (w * h) as usize);
        let pill_inside = (12 * w + 8 + sc(4) + 3) as usize;
        assert_ne!(px_opaque[pill_inside], bg_opaque[pill_inside], "opaque bar widget should keep its pill backdrop");

        // Oxid glass dock: soft translucent wash lets the underlying glass tint show through instead of a solid pill.
        set_own_style(OwnStyle::Fixed(Style::Mac));
        let glass_base = 0xFF20_60A0u32;
        std::slice::from_raw_parts_mut(bits, (w * h) as usize).fill(glass_base);
        let _frame = liquid::frame(dc, bits, w, h);
        widgets::paint_for(dc, 8, 4, 44, true, 255);
        GdiFlush();
        let px_glass = std::slice::from_raw_parts(bits, (w * h) as usize);
        let wash_px = px_glass[pill_inside];
        assert_ne!(wash_px, glass_base, "glass widget should draw a soft wash");
        let (r, g, b) = (wash_px >> 16 & 255, wash_px >> 8 & 255, wash_px & 255);
        assert!(b > g + 20 && g > r + 20, "glass widget wash must preserve underlying glass tint, got 0x{wash_px:08X}");

        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

#[test]
fn bar_alpha_and_ulw_error_predicate() {
    use super::surface::{bar_alpha_of, should_reset_layered_on_ulw_err};
    assert_eq!(bar_alpha_of(100), 255);
    assert_eq!(bar_alpha_of(85), 216);
    assert_eq!(bar_alpha_of(70), 178);
    assert_eq!(bar_alpha_of(55), 140);
    assert_eq!(bar_alpha_of(40), 102);
    assert_eq!(bar_alpha_of(0), 1); // stays clickable at 0 %
    assert_eq!(bar_alpha_of(150), 255);
    assert!(should_reset_layered_on_ulw_err(87)); // ERROR_INVALID_PARAMETER
    assert!(!should_reset_layered_on_ulw_err(0));
    assert!(!should_reset_layered_on_ulw_err(5));
}

#[test]
fn present_recovers_from_silent_opacity_switches_without_calling_layer() {
    use super::surface::{back_buffer, background, bar_alpha_of, composite_pixel, layer, layer_matches, present};
    use crate::{RECT, wide};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };
    unsafe {
        let w = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            wide("STATIC").as_ptr(), null_mut(), WS_POPUP, -30000, -30000, 64, 24,
            null_mut(), null_mut(), null_mut(), null_mut(),
        );
        assert!(!w.is_null());
        ShowWindow(w, SW_SHOWNOACTIVATE);
        // Start in constant-alpha mode (100 %), exactly like startup -> place -> layer(false).
        layer(w, false);
        assert!(layer_matches(w, false));
        let wdc = GetDC(w);
        let dc = CreateCompatibleDC(wdc);
        let (bmp, bits) = back_buffer(wdc, 64, 24, true);
        assert!(!wdc.is_null() && !dc.is_null() && !bmp.is_null() && !bits.is_null());
        let old = SelectObject(dc, bmp);
        let cr = RECT { left: 0, top: 0, right: 64, bottom: 24 };
        // Cycle opacity without calling layer(): simulates dropped WinRustStyleChanged / stale cache refresh.
        for pct in [100u8, 85, 70, 55, 40, 0, 100, 0, 100] {
            let alpha = bar_alpha_of(pct);
            let per_pixel = alpha < 255;
            std::slice::from_raw_parts_mut(bits, 64 * 24).fill(0x0012_3456);
            let mut bg = Vec::new();
            background(bits, 64, 24, &mut bg);
            *bits = 0x00EE_F2FF; // simulated drawn icon/text pixel
            assert!(present(w, wdc, dc, bits, &bg, cr, alpha, per_pixel, 0), "pct={pct} present failed");
            assert!(layer_matches(w, per_pixel), "pct={pct} layered mode mismatch");
            if pct == 0 {
                assert_eq!(composite_pixel(0x0012_3456, 0x0012_3456, alpha) >> 24, 1);
                assert_eq!(composite_pixel(0x0012_3456, 0x00EE_F2FF, alpha) >> 24, 255);
            }
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(w, wdc);
        DestroyWindow(w);
    }
}
