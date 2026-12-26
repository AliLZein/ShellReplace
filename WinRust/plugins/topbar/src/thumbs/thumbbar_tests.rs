//! Unit and isolated-desktop tests for thumbnail-toolbar buttons, owned HICON copies, and image lists.

use super::*;
use super::super::{CARD_H, CARD_W, MEDIA_H, preview_area_with, tb_hit, tb_rects};
use super::super::preview_draw::draw_dimmed_icon;
use super::super::preview_state::{PreviewCard, strip_flags};
use windows::core::Interface;

fn marshaled_full(buttons: &[(u32, u32, u32, u32, &str, u32)]) -> Vec<u8> {
    let mut b = vec![0u8; 4 + buttons.len() * BTN];
    b[0..4].copy_from_slice(&(buttons.len() as u32).to_le_bytes());
    for (i, &(mask, id, bitmap, icon, tip, flags)) in buttons.iter().enumerate() {
        let o = 4 + i * BTN;
        for (k, v) in [(0, mask), (4, id), (8, bitmap), (12, icon), (536, flags)] {
            b[o + k..o + k + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (j, u) in tip.encode_utf16().enumerate() {
            b[o + 16 + j * 2..o + 16 + j * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
    }
    b
}

/// Creates a real 16x16 32-bit ARGB icon filled with `bgra` in the bottom half and transparent in the top half.
unsafe fn make_argb_icon(bgra: u32) -> HICON {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 16,
            biHeight: -16,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        },
        ..zeroed()
    };
    let mut bits = null_mut();
    let color = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    assert!(!color.is_null() && !bits.is_null());
    let px = std::slice::from_raw_parts_mut(bits.cast::<u32>(), 16 * 16);
    for y in 0..16 {
        for x in 0..16 {
            px[y * 16 + x] = if y >= 8 { bgra } else { 0 };
        }
    }
    let mask_bits = [0u16; 16];
    let mask = CreateBitmap(16, 16, 1, 1, mask_bits.as_ptr().cast());
    assert!(!mask.is_null());
    let icon_info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
    let icon = CreateIconIndirect(&icon_info);
    DeleteObject(color);
    DeleteObject(mask);
    assert!(!icon.is_null());
    icon
}

unsafe fn icon_bottom_pixel(icon: HICON) -> Option<u32> {
    let mut ii: ICONINFO = zeroed();
    if GetIconInfo(icon, &mut ii) == 0 {
        return None;
    }
    let mut out = None;
    if !ii.hbmColor.is_null() {
        let dc = CreateCompatibleDC(null_mut());
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 16,
                biHeight: -16,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            ..zeroed()
        };
        let mut buf = [0u32; 16 * 16];
        if GetDIBits(dc, ii.hbmColor, 0, 16, buf.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS) > 0 {
            out = Some(buf[12 * 16 + 8]);
        }
        DeleteDC(dc);
    }
    if !ii.hbmColor.is_null() { DeleteObject(ii.hbmColor); }
    if !ii.hbmMask.is_null() { DeleteObject(ii.hbmMask); }
    out
}

unsafe fn owned_argb(bgra: u32) -> Rc<OwnedIcon> {
    OwnedIcon::from_owned(make_argb_icon(bgra)).unwrap()
}

#[test]
fn parses_icon_bitmap_flags_and_sign_extends_handles() {
    let b = marshaled_full(&[
        (THB_ICON | THB_FLAGS, 1, 0, 0x0168_069F, "Mute", 0),
        (THB_BITMAP | THB_FLAGS, 2, 3, 0, "Play", THBF_DISABLED),
        (THB_ICON, 3, 0, 0x8001_0203, "HighBit", 0),
        (0, 4, 0, 0, "Empty", 0),
    ]);
    let got = parse_buttons(&b);
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], RawButton { id: 1, bitmap: None, raw_icon: Some(0x0168_069F), flags: Some(0) });
    assert_eq!(got[1], RawButton { id: 2, bitmap: Some(3), raw_icon: None, flags: Some(THBF_DISABLED) });
    assert_eq!(got[2], RawButton { id: 3, bitmap: None, raw_icon: Some(0x8001_0203u32 as i32 as isize), flags: None });
}

#[test]
fn a_block_claiming_more_buttons_than_it_holds_reads_only_what_is_there() {
    let mut b = marshaled_full(&[(THB_ICON | THB_FLAGS, 1, 0, 0x168069F, "one", 0)]);
    b[0..4].copy_from_slice(&40u32.to_le_bytes());
    assert_eq!(parse_buttons(&b).len(), 1);
    assert_eq!(parse_buttons(&b[..3]).len(), 0);
    assert_eq!(parse_buttons(&[]).len(), 0);
}

#[test]
fn updates_preserve_fields_hide_disable_and_switch_bitmap_or_icon() {
    unsafe {
        let ic_play = owned_argb(0xFF00_FF00);
        let ic_pause = owned_argb(0xFF00_FFFF);
        let ic_next = owned_argb(0xFFFF_0000);
        let ic_explicit = owned_argb(0xFFAA_BBCC);
        let images = vec![Some(ic_play.clone()), Some(ic_pause.clone()), Some(ic_next.clone())];

        let mut have = from_updates(materialize(
            parse_buttons(&marshaled_full(&[
                (THB_BITMAP | THB_FLAGS, 1, 0, 0, "Play", 0),
                (THB_BITMAP | THB_FLAGS, 2, 2, 0, "Next", 0),
            ])),
            |_| None,
        ));
        let vis = shown(&have, &images);
        assert_eq!(vis.len(), 2);
        assert_eq!((vis[0].id, vis[0].icon.handle(), vis[0].enabled()), (1, ic_play.handle(), true));
        assert_eq!((vis[1].id, vis[1].icon.handle(), vis[1].enabled()), (2, ic_next.handle(), true));

        // Spotify switching Play -> Pause by changing iBitmap alone preserves flags.
        let upd_pause = materialize(parse_buttons(&marshaled_full(&[(THB_BITMAP, 1, 1, 0, "Pause", 0)])), |_| None);
        merge(&mut have, upd_pause);
        let vis = shown(&have, &images);
        assert_eq!(vis[0].icon.handle(), ic_pause.handle());

        // Flags-only update hides, disables, marks non-interactive, and brings back a button.
        let flags_upd = |id: u32, f: u32| materialize(parse_buttons(&marshaled_full(&[(THB_FLAGS, id, 0, 0, "", f)])), |_| None);
        merge(&mut have, flags_upd(2, THBF_HIDDEN));
        assert_eq!(shown(&have, &images).iter().map(|b| b.id).collect::<Vec<_>>(), [1]);
        merge(&mut have, flags_upd(2, THBF_DISABLED));
        let vis = shown(&have, &images);
        assert_eq!(vis.len(), 2);
        assert!(!vis[1].enabled() && !vis[1].interactive());
        merge(&mut have, flags_upd(2, THBF_NONINTERACTIVE | THBF_DISMISSONCLICK | THBF_NOBACKGROUND));
        let vis = shown(&have, &images);
        assert!(vis[1].enabled() && !vis[1].interactive() && vis[1].dismiss_on_click() && vis[1].no_background());
        merge(&mut have, flags_upd(2, 0));
        assert!(shown(&have, &images)[1].interactive());

        // Explicit THB_ICON overrides THB_BITMAP; clearing THB_ICON (0) falls back to iBitmap; I_IMAGENONE hides it.
        let set_ic = materialize(parse_buttons(&marshaled_full(&[(THB_ICON, 1, 0, 123, "", 0)])), |_| Some(ic_explicit.clone()));
        merge(&mut have, set_ic);
        assert_eq!(shown(&have, &images)[0].icon.handle(), ic_explicit.handle());
        let clear_ic = materialize(parse_buttons(&marshaled_full(&[(THB_ICON, 1, 0, 0, "", 0)])), |_| None);
        merge(&mut have, clear_ic);
        assert_eq!(shown(&have, &images)[0].icon.handle(), ic_pause.handle());
        let clear_bmp = materialize(parse_buttons(&marshaled_full(&[(THB_BITMAP, 1, I_IMAGENONE, 0, "", 0)])), |_| None);
        merge(&mut have, clear_bmp);
        assert_eq!(shown(&have, &images).iter().map(|b| b.id).collect::<Vec<_>>(), [2]);
    }
}

#[test]
fn copied_icon_survives_caller_destroy_and_cleans_up_on_drop() {
    unsafe {
        let orig = make_argb_icon(0xFF33_AA55);
        let raw = parse_buttons(&marshaled_full(&[(THB_ICON | THB_FLAGS, 7, 0, orig as isize as u32, "Mute", 0)]));
        let have = from_updates(materialize(raw, |h| OwnedIcon::copy_from(h as HICON)));
        // Exact Electron/Discord lifecycle: caller destroys its temporary HICON as soon as ThumbBarAddButtons returns.
        assert_ne!(DestroyIcon(orig), 0);
        assert_eq!(icon_bottom_pixel(orig), None, "caller icon must be destroyed");

        let vis = shown(&have, &[]);
        assert_eq!(vis.len(), 1);
        let copied_handle = vis[0].icon.handle();
        assert_ne!(copied_handle, orig);
        assert_eq!(icon_bottom_pixel(copied_handle), Some(0xFF33_AA55), "owned copy must preserve ARGB pixels");

        // Preview clone keeps icon alive even after stored button list is dropped, then destroys it when preview drops.
        let preview_clone = vis[0].clone();
        drop(vis);
        drop(have);
        assert_eq!(icon_bottom_pixel(copied_handle), Some(0xFF33_AA55));
        drop(preview_clone);
        assert_eq!(icon_bottom_pixel(copied_handle), None, "owned copy must be destroyed on final drop");
    }
}

#[test]
fn imagelist_stream_validation_rejects_malformed_headers() {
    assert!(wire::imagelist_stream(&[]).is_none());
    assert!(wire::imagelist_stream(&[0, 0, 0]).is_none());
    assert!(wire::imagelist_stream(&0u32.to_le_bytes()).is_none());
    assert!(wire::imagelist_stream(&100u32.to_le_bytes()).is_none());
    let mut ok = Vec::from(3u32.to_le_bytes());
    ok.extend_from_slice(&[1, 2, 3, 4, 5]);
    assert_eq!(wire::imagelist_stream(&ok), Some(&[1u8, 2, 3][..]));
}

#[test]
fn imagelist_roundtrip_extracts_distinct_icons_and_handles_out_of_bounds() {
    unsafe {
        let comctl = wire::load_comctl32_for_test();
        assert!(!comctl.is_null());
        let create: unsafe extern "system" fn(i32, i32, u32, i32, i32) -> HANDLE = std::mem::transmute(GetProcAddress(comctl, c"ImageList_Create".as_ptr().cast()).unwrap());
        let replace: unsafe extern "system" fn(HANDLE, i32, HICON) -> i32 = std::mem::transmute(GetProcAddress(comctl, c"ImageList_ReplaceIcon".as_ptr().cast()).unwrap());
        let write: unsafe extern "system" fn(HANDLE, *mut core::ffi::c_void) -> i32 = std::mem::transmute(GetProcAddress(comctl, c"ImageList_Write".as_ptr().cast()).unwrap());
        let destroy: unsafe extern "system" fn(HANDLE) -> i32 = std::mem::transmute(GetProcAddress(comctl, c"ImageList_Destroy".as_ptr().cast()).unwrap());

        let colors = [0xFF00_00FF, 0xFF00_FF00, 0xFFFF_0000];
        let himl = create(16, 16, 0x20 | 0x01, 3, 1); // ILC_COLOR32 | ILC_MASK
        assert!(!himl.is_null());
        for &c in &colors {
            let ic = make_argb_icon(c);
            assert!(replace(himl, -1, ic) >= 0);
            DestroyIcon(ic);
        }
        let stm = windows::Win32::UI::Shell::SHCreateMemStream(None).unwrap();
        assert_ne!(write(himl, stm.as_raw()), 0);
        destroy(himl);

        let mut stat = zeroed();
        stm.Stat(&mut stat, windows::Win32::System::Com::STATFLAG_NONAME).unwrap();
        let len = stat.cbSize as usize;
        stm.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None).unwrap();
        let mut raw = vec![0u8; len];
        let mut read = 0u32;
        let _ = stm.Read(raw.as_mut_ptr().cast(), len as u32, Some(&mut read));
        let extracted = wire::decode_imagelist(&raw[..read as usize]).expect("decode_imagelist");
        assert_eq!(extracted.len(), 3);
        for (i, &want) in colors.iter().enumerate() {
            let ic = extracted[i].as_ref().expect("icon");
            assert_eq!(icon_bottom_pixel(ic.handle()), Some(want));
        }

        // Buttons referencing valid and out-of-bounds indices.
        let btns = from_updates(materialize(
            parse_buttons(&marshaled_full(&[
                (THB_BITMAP | THB_FLAGS, 10, 0, 0, "Prev", 0),
                (THB_BITMAP | THB_FLAGS, 11, 2, 0, "Next", 0),
                (THB_BITMAP | THB_FLAGS, 12, 99, 0, "OOB", 0),
            ])),
            |_| None,
        ));
        let vis = shown(&btns, &extracted);
        assert_eq!(vis.iter().map(|b| b.id).collect::<Vec<_>>(), [10, 11]);
        assert_eq!(icon_bottom_pixel(vis[0].icon.handle()), Some(colors[0]));
        assert_eq!(icon_bottom_pixel(vis[1].icon.handle()), Some(colors[2]));
    }
}

#[test]
fn real_itaskbarlist3_imagelist_and_destroyed_icons_work_on_isolated_desktop() {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{ITaskbarList3, THUMBBUTTON, THUMBBUTTONFLAGS, THUMBBUTTONMASK, TaskbarList};
    use windows_sys::Win32::{
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::Input::Ime::ImmDisableIME,
    };

    // Run on a dedicated thread with a private desktop so real Shell_TrayWnd is never touched.
    std::thread::spawn(|| unsafe {
        let original = GetThreadDesktop(GetCurrentThreadId());
        let desk_name = wide(&format!("WinRustTbTest-{}", std::process::id()));
        let desk = CreateDesktopW(desk_name.as_ptr(), null(), null(), 0, DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null());
        assert!(!desk.is_null());
        assert_ne!(SetThreadDesktop(desk), 0);
        ImmDisableIME(GetCurrentThreadId());

        let hi = GetModuleHandleW(null());
        let cls = wide("Shell_TrayWnd");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(crate::tray::tray_proc), hInstance: hi, lpszClassName: cls.as_ptr(), ..zeroed() });
        let tray = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, cls.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), hi, null());
        assert!(!tray.is_null());
        assert_ne!(SetPropW(tray, wide("TaskbandHWND").as_ptr(), tray), 0);

        let spotify = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Spotify").as_ptr(), WS_POPUP, 0, 0, 100, 100, null_mut(), null_mut(), hi, null());
        let discord = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Discord").as_ptr(), WS_POPUP, 0, 0, 100, 100, null_mut(), null_mut(), hi, null());
        let late_il = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("LateIL").as_ptr(), WS_POPUP, 0, 0, 100, 100, null_mut(), null_mut(), hi, null());
        assert!([spotify, discord, late_il].iter().all(|w| !w.is_null()));

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let tbl: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).expect("TaskbarList");
        tbl.HrInit().expect("HrInit");

        // Build a v6 image list with 4 distinct colors: Prev, Play, Next, Pause.
        let comctl = wire::load_comctl32_for_test();
        let create: unsafe extern "system" fn(i32, i32, u32, i32, i32) -> HANDLE = std::mem::transmute(GetProcAddress(comctl, c"ImageList_Create".as_ptr().cast()).unwrap());
        let replace: unsafe extern "system" fn(HANDLE, i32, HICON) -> i32 = std::mem::transmute(GetProcAddress(comctl, c"ImageList_ReplaceIcon".as_ptr().cast()).unwrap());
        let destroy: unsafe extern "system" fn(HANDLE) -> i32 = std::mem::transmute(GetProcAddress(comctl, c"ImageList_Destroy".as_ptr().cast()).unwrap());
        let himl = create(16, 16, 0x20 | 0x01, 4, 1);
        let palette = [0xFF11_22CC, 0xFF22_CC11, 0xFFCC_2211, 0xFF11_CCCC];
        for &c in &palette {
            let ic = make_argb_icon(c);
            assert!(replace(himl, -1, ic) >= 0);
            DestroyIcon(ic);
        }

        let to_hwnd = |h: HWND| windows::Win32::Foundation::HWND(h);
        // Call ITaskbarList3::ThumbBarSetImageList (vtable slot 17) directly so no extra windows feature is needed.
        let set_imagelist = |hwnd: HWND, il: HANDLE| -> i32 {
            let vtbl = *(tbl.as_raw() as *const *const usize);
            let f: unsafe extern "system" fn(*mut core::ffi::c_void, HWND, HANDLE) -> i32 = std::mem::transmute(*vtbl.add(17));
            f(tbl.as_raw(), hwnd, il)
        };

        // 1. Spotify order: ThumbBarSetImageList BEFORE ThumbBarAddButtons, then Play -> Pause update.
        assert_eq!(set_imagelist(spotify, himl), 0, "ThumbBarSetImageList failed");
        let mut s_btns: [THUMBBUTTON; 3] = zeroed();
        for (i, b) in s_btns.iter_mut().enumerate() {
            b.dwMask = THUMBBUTTONMASK((THB_BITMAP | THB_FLAGS) as i32);
            b.iId = 100 + i as u32;
            b.iBitmap = i as u32;
            b.dwFlags = THUMBBUTTONFLAGS(0);
        }
        tbl.ThumbBarAddButtons(to_hwnd(spotify), &s_btns).expect("ThumbBarAddButtons spotify");
        let got = buttons_of(spotify);
        assert_eq!(got.len(), 3);
        for (i, b) in got.iter().enumerate() {
            assert_eq!(b.id, 100 + i as u32);
            assert_eq!(icon_bottom_pixel(b.icon.handle()), Some(palette[i]));
        }
        let mut upd: THUMBBUTTON = zeroed();
        upd.dwMask = THUMBBUTTONMASK(THB_BITMAP as i32);
        upd.iId = 101;
        upd.iBitmap = 3; // Pause
        tbl.ThumbBarUpdateButtons(to_hwnd(spotify), &[upd]).expect("ThumbBarUpdateButtons spotify");
        assert_eq!(icon_bottom_pixel(buttons_of(spotify)[1].icon.handle()), Some(palette[3]));

        // 2. Reverse order: ThumbBarAddButtons BEFORE ThumbBarSetImageList.
        tbl.ThumbBarAddButtons(to_hwnd(late_il), &s_btns[..1]).expect("ThumbBarAddButtons late_il");
        assert!(buttons_of(late_il).is_empty(), "no image list yet");
        assert_eq!(set_imagelist(late_il, himl), 0, "ThumbBarSetImageList late_il failed");
        assert_eq!(icon_bottom_pixel(buttons_of(late_il)[0].icon.handle()), Some(palette[0]));

        // 3. Discord/Electron flow: THB_ICON with temporary HICON destroyed immediately after COM call.
        let mute_icon = make_argb_icon(0xFF44_88FF);
        let mut d_btn: THUMBBUTTON = zeroed();
        d_btn.dwMask = THUMBBUTTONMASK((THB_ICON | THB_FLAGS) as i32);
        d_btn.iId = 1;
        d_btn.hIcon = windows::Win32::UI::WindowsAndMessaging::HICON(mute_icon);
        d_btn.dwFlags = THUMBBUTTONFLAGS(0);
        tbl.ThumbBarAddButtons(to_hwnd(discord), &[d_btn]).expect("ThumbBarAddButtons discord");
        DestroyIcon(mute_icon);
        let d_got = buttons_of(discord);
        assert_eq!(d_got.len(), 1);
        assert_eq!(icon_bottom_pixel(d_got[0].icon.handle()), Some(0xFF44_88FF));

        drop(tbl);
        CoUninitialize();
        destroy(himl);
        DestroyWindow(spotify);
        DestroyWindow(discord);
        DestroyWindow(late_il);
        DestroyWindow(tray);
        UnregisterClassW(cls.as_ptr(), hi);
        // Pruning dead windows frees their stored buttons and image lists.
        assert!(buttons_of(spotify).is_empty());
        assert!(buttons_of(discord).is_empty());
        SetThreadDesktop(original);
        CloseDesktop(desk);
    })
    .join()
    .expect("isolated desktop test panicked");
}

#[test]
fn drawing_owned_argb_icon_on_preview_dib_is_visible_and_dimmed_when_disabled() {
    unsafe {
        let ic = owned_argb(0xFF00_FF00); // bottom half bright green, top half transparent
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 16,
                biHeight: -16,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            },
            ..zeroed()
        };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, bmp);
        let px = std::slice::from_raw_parts_mut(bits.cast::<u32>(), 16 * 16);

        // Enabled icon draw: transparent half stays background (0x202020), opaque half becomes 0x00FF00.
        px.fill(0x0020_2020);
        assert_ne!(DrawIconEx(dc, 0, 0, ic.handle(), 16, 16, 0, null_mut(), DI_NORMAL), 0);
        GdiFlush();
        assert_eq!(px[2 * 16 + 8] & 0x00FF_FFFF, 0x0020_2020);
        assert_eq!(px[12 * 16 + 8] & 0x00FF_FFFF, 0x0000_FF00);

        // Disabled icon draw: transparent half stays background, green channel is dimmed between 0x20 and 0xFF.
        px.fill(0x0020_2020);
        draw_dimmed_icon(dc, 0, 0, ic.handle(), 16);
        GdiFlush();
        assert_eq!(px[2 * 16 + 8] & 0x00FF_FFFF, 0x0020_2020);
        let dimmed_g = (px[12 * 16 + 8] >> 8) & 0xFF;
        assert!(dimmed_g > 0x40 && dimmed_g < 0xB0, "expected dimmed green, got {dimmed_g:#x}");

        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

#[test]
fn button_strip_sits_in_the_strip_area_below_the_preview() {
    let card = RECT { left: 10, top: 10, right: 10 + CARD_W, bottom: 10 + CARD_H + MEDIA_H };
    let pv = preview_area_with(&card, true);
    for n in 1..=5usize {
        let btns = tb_rects(&card, n);
        assert_eq!(btns.len(), n);
        for (i, b) in btns.iter().enumerate() {
            assert!(b.top >= pv.bottom, "button {i} overlaps the preview area");
            assert!(b.bottom <= card.bottom && b.left >= card.left && b.right <= card.right);
            if i > 0 {
                assert!(btns[i - 1].right <= b.left, "buttons {i} overlap");
            }
            assert_eq!(tb_hit(&card, n, (b.left + b.right) / 2, (b.top + b.bottom) / 2), Some(i as u8));
        }
    }
    assert_eq!(tb_hit(&card, 3, card.left + 2, card.top + 2), None);
}

#[test]
fn a_card_with_buttons_gets_the_bottom_strip_and_a_group_never_does() {
    let cards = vec![
        PreviewCard::Window(1usize as HWND),
        PreviewCard::Group { members: Vec::new(), work: RECT::default(), focus: null_mut() },
    ];
    let icon = unsafe { owned_argb(0xFF00_88FF) };
    let tb = vec![vec![TbButton { id: 1, icon, flags: 0 }], vec![]];
    assert_eq!(strip_flags(&cards, &tb), vec![true, false]);
    let plain = vec![vec![], vec![]];
    assert_eq!(strip_flags(&cards, &plain), vec![false, false]);
}
