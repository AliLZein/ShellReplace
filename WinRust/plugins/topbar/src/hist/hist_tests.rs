use super::*;
use super::layout::*;
use super::pack::*;
use super::store::*;

fn fake_dib(w: i32, h: i32, fill: u8) -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[0..4].copy_from_slice(&40u32.to_le_bytes());
    b[4..8].copy_from_slice(&w.to_le_bytes());
    b[8..12].copy_from_slice(&h.to_le_bytes());
    b[14..16].copy_from_slice(&32u16.to_le_bytes());
    b[40..].fill(fill);
    b
}

#[test]
fn history_keeps_newest_first_without_repeats() {
    let mut v = vec![];
    for s in ["a", "b", "a", " ", "c"] {
        push(&mut v, Content::Text(s.to_string()));
    }
    let texts: Vec<&str> = v.iter().map(|e| match &e.content { Content::Text(s) => s.as_str(), _ => "" }).collect();
    assert_eq!(texts, ["c", "a", "b"]);
    for i in 0..40 {
        push(&mut v, Content::Text(i.to_string()));
    }
    assert_eq!(v.len(), 25);
    assert_eq!(v[0].content, Content::Text("39".into()));
    assert_eq!(preview_text("x\n  y\tz"), "x\ny z");
    assert!(preview_text(&"й".repeat(300)).ends_with('…'));
}

#[test]
fn dib_must_hold_the_pixels_it_claims() {
    assert!(dib_complete(&fake_dib(2, -3, 1))); // 24 bytes of pixels after the header
    assert!(!dib_complete(&fake_dib(10000, 10000, 1)));
    assert!(!dib_complete(&fake_dib(2, 4, 1)));
    assert!(!dib_complete(&[0u8; 10]));
}

#[test]
fn images_are_stored_deduplicated_and_parsed() {
    let mut v = vec![];
    let d1 = fake_dib(1920, -1080, 1);
    let d2 = fake_dib(800, 600, 2);
    assert_eq!(dib_dims(&d1), Some((1920, 1080)));
    assert_eq!(dib_dims(&d2), Some((800, 600)));
    assert_eq!(dib_dims(&[0u8; 10]), None);
    assert_eq!(dib_pixel_offset(&d1), Some(40));
    assert_eq!(fit_image(1920, 1080, 200, 100), (178, 100));

    let image = || Content::Image { dib: Packed::new(d1.clone()), thumb: vec![], w: 1920, h: 1080 };
    push(&mut v, image());
    push(&mut v, Content::Text("hello".into()));
    push(&mut v, image());
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].content, image());
}

/// A DIB of `w` x `h` with `bpp` bits a pixel: a gradient, like a window with a wallpaper behind it.
fn gradient(w: i32, h: i32, bpp: u16) -> Vec<u8> {
    let stride = (w * bpp as i32).div_euclid(32) * 4 + if w * bpp as i32 % 32 != 0 { 4 } else { 0 };
    let mut b = fake_dib(w, -h, 0);
    b[12] = 1; // biPlanes: GDI draws nothing without it
    b[14..16].copy_from_slice(&bpp.to_le_bytes());
    b.resize(40, 0);
    b.extend((0..stride * h).map(|i| ((i % stride) / 16 + i / stride) as u8));
    b
}

#[test]
fn images_come_back_as_they_were_copied() {
    for dib in [gradient(301, 200, 32), gradient(301, 200, 24), gradient(7, 3, 24)] {
        assert!(dib_complete(&dib));
        let p = Packed::new(dib.clone());
        assert_eq!(p.unpack().as_ref(), Some(&dib));
        assert_eq!(p, Packed::new(dib.clone()), "a repeat is found by its packed bytes");
        assert!(dib.len() < 1000 || p.size() * 4 < dib.len(), "{} of {}", p.size(), dib.len());
    }
    // noise does not get smaller: kept as long as it was
    let mut seed = 0x2545_f491_u32;
    let noise: Vec<u8> = std::iter::repeat_with(|| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u8
    }).take(100_001).collect();
    let p = Packed::new(noise.clone());
    assert_eq!((p.size(), p.unpack()), (noise.len(), Some(noise)));
}

#[test]
fn a_thumbnail_is_a_small_picture_of_the_image() {
    let mut dib = gradient(2000, 1000, 32);
    for (i, p) in dib[40..].chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(if i / 2000 < 500 { &[0, 0, 255, 0] } else { &[255, 0, 0, 0] }); // red over blue
    }
    let t = unsafe { thumbnail(&dib, 2000, 1000) };
    let (w, h) = dib_dims(&t).unwrap();
    assert!(dib_complete(&t) && (w - 2 * h).abs() <= 1 && w < 800, "{w}x{h}");
    let px = |y: i32| &t[(40 + (y * w + w / 2) * 4) as usize..][..3];
    assert_eq!((px(h / 4), px(h * 3 / 4)), (&[0, 0, 255][..], &[255, 0, 0][..]));
    // an image smaller than the card stays as it is
    assert_eq!(dib_dims(&unsafe { thumbnail(&gradient(20, 10, 24), 20, 10) }), Some((20, 10)));
}

/// How small and how fast: `cargo test --release -p topbar --bin topbar packing_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn packing_speed() {
    let dib = unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let scr = GetDC(null_mut());
        let dc = CreateCompatibleDC(scr);
        let (bmp, bits) = crate::back_buffer(scr, w, h, true);
        let old = SelectObject(dc, bmp);
        BitBlt(dc, 0, 0, w, h, scr, 0, 0, SRCCOPY);
        GdiFlush();
        let mut b = gradient(w, h, 32);
        b[40..].copy_from_slice(std::slice::from_raw_parts(bits.cast(), (w * h * 4) as usize));
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(null_mut(), scr);
        b
    };
    let (w, h) = dib_dims(&dib).unwrap();
    let t = std::time::Instant::now();
    let thumb = unsafe { thumbnail(&dib, w, h) };
    let t_thumb = t.elapsed();
    let t = std::time::Instant::now();
    let p = Packed::new(dib.clone());
    let t_pack = t.elapsed();
    let t = std::time::Instant::now();
    assert!(p.unpack() == Some(dib.clone()));
    println!("{w}x{h}: {} KB -> {} KB + {} KB preview; preview {t_thumb:?}, pack {t_pack:?}, unpack {:?}", dib.len() / 1024, p.size() / 1024, thumb.len() / 1024, t.elapsed());
}

#[test]
    fn pin_sorts_first_without_overwriting_independent_protection() {
        let mut v = vec![];
        for s in ["a", "b", "c"] { push(&mut v, Content::Text(s.into())); }
        toggle_protection(&mut v, 2);
        toggle_pin(&mut v, 2);
        assert!(v[0].pinned && v[0].protected);
        push(&mut v, Content::Text("d".into()));
        assert!(v[0].pinned);
        toggle_pin(&mut v, 0);
        assert!(v[3].protected && !v[3].pinned);
        toggle_pin(&mut v, 1);
        clear(&mut v);
        assert_eq!(v.len(), 2);
        assert!(v[0].pinned && v[1].protected);
    }

    #[test]
    fn protection_stays_in_place_and_survives_clear() {
    let mut v = vec![];
    push(&mut v, Content::Text("one".into()));
    push(&mut v, Content::Text("two".into()));
    push(&mut v, Content::Text("three".into()));
        // Order: three (0), two (1), one (2) -> protect "one" stays at index 2
        toggle_protection(&mut v, 2);
        assert!(v[2].protected);
    assert_eq!(v[0].content, Content::Text("three".into()));
    assert_eq!(v[2].content, Content::Text("one".into()));

        // New copy goes to index 0; protected "one" shifts down naturally and stays protected
    push(&mut v, Content::Text("four".into()));
    assert_eq!(v[0].content, Content::Text("four".into()));
    assert_eq!(v[3].content, Content::Text("one".into()));
        assert!(v[3].protected);

    // Remove "four"
    remove(&mut v, 0);
    assert_eq!(v[0].content, Content::Text("three".into()));

        // Repeated clears leave protected entries alone.
    clear(&mut v);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].content, Content::Text("one".into()));
    clear(&mut v);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].content, Content::Text("one".into()));
}

#[test]
fn can_include_in_clipboard_history_respects_dword_value() {
    assert!(!allows_history(Some(&0u32.to_le_bytes())));
    assert!(allows_history(Some(&1u32.to_le_bytes())));
    assert!(allows_history(None));
    assert!(allows_history(Some(&[0, 0])));
}

#[test]
fn clamp_to_work_keeps_panel_on_cursor_monitor() {
    // Secondary monitor to the right: x = 1920..3840, y = 0..1040
    let work = RECT { left: 1920, top: 0, right: 3840, bottom: 1040 };
    assert_eq!(clamp_to_work(2500, 400, 356, 300, work), (2500, 400));
    assert_eq!(clamp_to_work(3700, 900, 356, 300, work), (3476, 732));
    assert_eq!(clamp_to_work(1900, -20, 356, 300, work), (1928, 8));
}

#[test]
fn empty_hint_follows_snip_shortcut() {
    use winrust_common::shortcuts::{Action, MOD_ALT, MOD_SHIFT, NONE, Shortcut};
    assert!(empty_hint(Action::BarSnip.default()).contains("Win+Shift+S"));
    assert!(empty_hint(Shortcut::new(MOD_ALT | MOD_SHIFT, b'A' as u32)).contains("Alt+Shift+A"));
    let off = empty_hint(NONE);
    assert!(!off.contains("Win+Shift+S") && !off.contains("none"), "{off}");
}

/// The cut-early preview must be the one the full collapse gave: first four non-blank lines, single spaces, 240 chars.
fn preview_text_full(s: &str) -> String {
    let mut lines = Vec::new();
    for line in s.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.split_whitespace().collect::<Vec<_>>().join(" "));
            if lines.len() == 4 {
                break;
            }
        }
    }
    let joined = if lines.is_empty() { s.split_whitespace().collect::<Vec<_>>().join(" ") } else { lines.join("\n") };
    if joined.chars().count() > 240 { format!("{}…", joined.chars().take(240).collect::<String>()) } else { joined }
}

#[test]
fn preview_text_matches_the_full_collapse() {
    let mut cases: Vec<String> = ["", " ", "\n\n", "a", " a ", "a\r\nb", "a\rb", "\u{3000}x\u{a0}y\u{2028}z", "1\n2\n3\n4\n5", "\n \t\n a  b \n\n c"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for n in 236..=244 {
        cases.push("й".repeat(n));
        cases.push(format!("{}\nb", "a".repeat(n)));
        cases.push(format!("{} b", "a".repeat(n)));
        cases.push(format!("x\n{}", "😀".repeat(n - 2)));
    }
    let atoms = ["w", "й", "😀", " ", "  ", "\t", "\n", "\r\n", "\u{a0}", "\u{3000}"];
    let mut seed = 0x2545_f491_u32;
    for _ in 0..3000 {
        let mut s = String::new();
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        for _ in 0..seed % 400 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            s.push_str(atoms[seed as usize % atoms.len()]);
        }
        cases.push(s);
    }
    for s in &cases {
        assert_eq!(preview_text(s), preview_text_full(s), "{s:?}");
    }
}

#[test]
fn preview_text_of_a_huge_copy_stays_short() {
    let one_line = "word ".repeat(200_000);
    let p = preview_text(&one_line);
    assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
    assert!(p.ends_with('…'));
    assert_eq!(p, preview_text_full(&one_line));
}

#[test]
fn pins_do_not_count_toward_history_limit_or_get_truncated() {
    let mut v = vec![];
    for i in 0..25 {
        let text = format!("pin-{i}");
        push(&mut v, Content::Text(text.clone()));
        let idx = v.iter().position(|e| e.content == Content::Text(text.clone())).unwrap();
        toggle_pin(&mut v, idx);
    }
    for i in 0..30 {
        push(&mut v, Content::Text(format!("item-{i}")));
    }
    assert_eq!(v.len(), 50);
    assert_eq!(v.iter().filter(|e| e.pinned).count(), 25);
    let ordinary: Vec<_> = v.iter().filter(|e| !e.kept()).collect();
    assert_eq!(ordinary.len(), 25);
    assert_eq!(ordinary[0].content, Content::Text("item-29".into()));
    assert_eq!(ordinary[24].content, Content::Text("item-5".into()));

    let mut all_pins = vec![];
    for i in 0..30 {
        let text = format!("p-{i}");
        push(&mut all_pins, Content::Text(text.clone()));
        let idx = all_pins.iter().position(|e| e.content == Content::Text(text.clone())).unwrap();
        toggle_pin(&mut all_pins, idx);
    }
    push(&mut all_pins, Content::Text("p-0".into()));
    assert_eq!(all_pins.len(), 30);
    assert!(all_pins.iter().all(|e| e.pinned));
}

#[test]
fn repushing_a_pinned_entry_preserves_pin_order() {
    let mut v = vec![];
    for s in ["a", "b", "c"] {
        push(&mut v, Content::Text(s.into()));
    }
    for _ in 0..3 {
        toggle_pin(&mut v, 2);
    }
    let pinned_order = |v: &[Entry]| -> Vec<String> {
        v.iter().filter(|e| e.pinned).map(|e| match &e.content { Content::Text(s) => s.clone(), _ => String::new() }).collect()
    };
    assert_eq!(pinned_order(&v), ["c", "b", "a"]);
    push(&mut v, Content::Text("a".into()));
    assert_eq!(pinned_order(&v), ["c", "b", "a"]);

    push(&mut v, Content::Text("x".into()));
    toggle_protection(&mut v, 3);
    push(&mut v, Content::Text("y".into()));
    push(&mut v, Content::Text("x".into()));
    assert_eq!(v[3].content, Content::Text("x".into()));
    assert!(v[3].protected && !v[3].pinned);
    assert_eq!(v[4].content, Content::Text("y".into()));
}

#[test]
fn home_end_and_pages_move_the_selection() {
    let spans: Vec<(i32, i32)> = (0..10).map(|i| (2 + 84 * i, 78 + 84 * i)).collect();
    let to = |sel, vk| jump(&spans, 410, sel, vk); // four whole cards in view
    assert_eq!((to(5, VK_HOME), to(5, VK_END)), (0, 9));
    assert_eq!((to(0, VK_NEXT), to(4, VK_NEXT), to(8, VK_NEXT), to(9, VK_NEXT)), (3, 7, 9, 9));
    assert_eq!((to(9, VK_PRIOR), to(5, VK_PRIOR), to(1, VK_PRIOR), to(0, VK_PRIOR)), (6, 2, 0, 0));
    assert_eq!(jump(&spans, 10, 3, VK_NEXT), 4); // a card taller than the view
    assert_eq!(jump(&spans, 10, 3, VK_PRIOR), 2);
}
