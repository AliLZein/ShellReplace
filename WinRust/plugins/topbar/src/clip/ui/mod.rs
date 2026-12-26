//! topbar: pure layout, hit-testing, animation, and geometry for the Win+Shift+S snip overlay (host-tested, no Win32 calls).

mod types;
mod layout;
mod hit;

pub(crate) use types::{Mode, Tool, TopAction, SelAction, Handle, DragKind, Rect, RectF, Stroke, TopBarLayout, SelBarLayout};
pub(crate) use layout::{ease_out_cubic, anim_offset, lerp_rect, indicator_rect, top_bar_layout, selection_layout, dim_chip_rect};
pub(crate) use hit::{hit_top_bar, hit_sel_bar, top_rect, sel_tool_rect, hit_handle, apply_resize, apply_move, pin_aspect_rect, window_at, arrow_wings};

#[cfg(test)]
mod tests {
    use super::*;

    fn sel_bar_layout(sel: Rect, bounds: Rect, top: Rect, video: bool, undo: bool, scale: f32) -> SelBarLayout {
        selection_layout(sel, bounds, top, video, undo, scale, &[])
    }

    #[test]
    fn ellipse_keeps_its_anchor_when_dragged_up_and_left() {
        let mut stroke = Stroke::begin(Tool::Ellipse, (60, 40));
        stroke.extend((30, 20));
        stroke.extend((8, 4));
        assert!(matches!(stroke, Stroke::Ellipse((60, 40), (8, 4))));
    }

    #[test]
    fn shift_makes_squares_circles_and_straight_arrows() {
        let to = |tool, p| {
            let mut stroke = Stroke::begin(tool, (100, 100));
            stroke.extend_even(p);
            match stroke {
                Stroke::Rect(_, b) | Stroke::Ellipse(_, b) | Stroke::Arrow(_, b) => b,
                Stroke::Pen(v) => v[1],
                _ => unreachable!(),
            }
        };
        assert_eq!(to(Tool::Rect, (160, 130)), (160, 160));
        assert_eq!(to(Tool::Ellipse, (70, 20)), (20, 20));
        assert_eq!(to(Tool::Rect, (100, 60)), (140, 60));
        assert_eq!(to(Tool::Arrow, (200, 130)), (200, 100)); // 17 degrees: along the axis
        assert_eq!(to(Tool::Arrow, (110, 20)), (100, 20));
        assert_eq!(to(Tool::Arrow, (200, 150)), (200, 200)); // 27 degrees: the diagonal
        assert_eq!(to(Tool::Arrow, (100, 100)), (100, 100));
        assert_eq!(to(Tool::Pen, (160, 130)), (160, 130)); // drawn as it is
    }

    #[test]
    fn custom_order_moves_hit_targets_and_leaves_video_alone() {
        use SelAction::{Copy, Edit, Pin};
        let screen = Rect { left: 0, top: 0, right: 1400, bottom: 900 };
        let top = top_bar_layout(screen, 1.0).bar;
        let order = [(Copy, true), (Edit, false), (Pin, true)];
        let bar = selection_layout(screen, screen, top, false, false, 1.0, &order);
        assert!(!bar.items.iter().any(|p| p.0 == Edit));
        let i = bar.items.iter().position(|p| p.0 == Copy).unwrap();
        assert_eq!(bar.items[i + 1].0, Pin);
        let r = bar.items[i].1;
        assert_eq!(hit_sel_bar(&bar, (r.left + 1, r.top + 1)), Some(Copy));
        assert_eq!(selection_layout(screen, screen, top, true, false, 1.0, &order).items,
                   sel_bar_layout(screen, screen, top, true, false, 1.0).items);
    }

    #[test]
    fn top_bar_centers_on_primary_and_hits_every_mode() {
        let primary = Rect { left: 1920, top: 0, right: 3840, bottom: 1080 };
        let tb = top_bar_layout(primary, 1.0);
        let center_x = (tb.bar.left + tb.bar.right) / 2;
        assert!((center_x - 2880).abs() <= 1);
        for (act, r) in tb.items {
            assert_eq!(hit_top_bar(&tb, ((r.left + r.right) / 2, (r.top + r.bottom) / 2)), Some(act));
        }
        assert_eq!(hit_top_bar(&tb, (0, 0)), None);
        // nothing overlaps, and each line stands between two buttons
        assert!(tb.items.windows(2).all(|p| p[0].1.right < p[1].1.left));
        assert_eq!(tb.items[5].1.right + 6, tb.bar.right);
        for (sep, i) in tb.seps.into_iter().zip([1, 4]) {
            assert!(sep > tb.items[i].1.right && sep < tb.items[i + 1].1.left);
        }
    }

    #[test]
    fn video_offers_sound_microphone_and_record_only() {
        let bounds = Rect { left: 0, top: 0, right: 1280, bottom: 720 };
        let tb = top_bar_layout(bounds, 1.0);
        let sel = Rect { left: 200, top: 200, right: 600, bottom: 400 };
        // marks drawn before the switch to Video bring no Undo with them
        for has_undo in [false, true] {
            let sb = sel_bar_layout(sel, bounds, tb.bar, true, has_undo, 1.0);
            let acts: Vec<_> = sb.items.iter().map(|(a, _)| *a).collect();
            assert_eq!(acts, [SelAction::Sound, SelAction::Mic, SelAction::Record, SelAction::Clear]);
            assert_eq!((sb.bar.right, sb.items[3].1.right + 6), (sel.right, sel.right));
            for (sep, i) in sb.seps.into_iter().zip([1, 2]) {
                assert!(sep > sb.items[i].1.right && sep < sb.items[i + 1].1.left);
            }
        }
    }

    #[test]
    fn sel_bar_flips_above_and_shows_undo_conditionally() {
        let bounds = Rect { left: 0, top: 0, right: 1280, bottom: 720 };
        let tb = top_bar_layout(bounds, 1.0);

        let mid = Rect { left: 200, top: 200, right: 600, bottom: 400 };
        let sb_no_undo = sel_bar_layout(mid, bounds, tb.bar, false, false, 1.0);
        let sb_with_undo = sel_bar_layout(mid, bounds, tb.bar, false, true, 1.0);
        assert_eq!(sb_no_undo.items.len(), crate::clip::toolbar::BUTTONS.len() + 1);
        assert!(!sb_no_undo.items.iter().any(|(a, _)| *a == SelAction::Undo));
        assert_eq!(sb_with_undo.items.len(), crate::clip::toolbar::BUTTONS.len() + 2);
        assert!(sb_with_undo.items.iter().any(|(a, _)| *a == SelAction::Undo));
        assert!(sb_no_undo.bar.top > mid.bottom && !sb_no_undo.above);
        let oval = sel_tool_rect(&sb_with_undo, Tool::Ellipse).unwrap();
        assert_eq!(hit_sel_bar(&sb_with_undo, (oval.left + 1, oval.top + 1)), Some(SelAction::Tool(Tool::Ellipse)));
        // Text tool sits in the tools group, and OCR sits in the actions group between Save and Copy
        let pos = |a: SelAction| sb_no_undo.items.iter().position(|(x, _)| *x == a).unwrap();
        assert!(pos(SelAction::Tool(Tool::Arrow)) < pos(SelAction::Tool(Tool::Text)));
        assert!(pos(SelAction::Tool(Tool::Text)) < pos(SelAction::Tool(Tool::Blur)));
        assert!(pos(SelAction::Tool(Tool::Blur)) < pos(SelAction::Tool(Tool::Redact)));
        assert!(pos(SelAction::Tool(Tool::Redact)) < pos(SelAction::Scroll));
        assert!(pos(SelAction::Save) < pos(SelAction::Ocr) && pos(SelAction::Ocr) < pos(SelAction::Copy));

        let low = Rect { left: 10, top: 500, right: 200, bottom: 710 };
        let sb_low = sel_bar_layout(low, bounds, tb.bar, false, true, 1.0);
        assert!(sb_low.bar.bottom <= low.top && sb_low.above);
        assert!(sb_low.bar.left >= bounds.left);

        for &(act, r) in &sb_low.items {
            assert_eq!(hit_sel_bar(&sb_low, ((r.left + r.right) / 2, (r.top + r.bottom) / 2)), Some(act));
        }
    }

    #[test]
    fn handles_resize_move_and_anim_offset() {
        let bounds = Rect { left: 0, top: 0, right: 1000, bottom: 800 };
        let sel = Rect { left: 100, top: 100, right: 300, bottom: 250 };
        assert_eq!(hit_handle(sel, (100, 100), 8), Some(Handle::NW));
        assert_eq!(hit_handle(sel, (200, 100), 8), Some(Handle::N));
        assert_eq!(hit_handle(sel, (300, 250), 8), Some(Handle::SE));
        assert_eq!(hit_handle(sel, (200, 175), 8), None);

        let resized = apply_resize(sel, Handle::SE, (420, 350), bounds);
        assert_eq!(resized, Rect { left: 100, top: 100, right: 420, bottom: 350 });

        let moved = apply_move(sel, (150, 150), (1500, 1500), bounds);
        assert_eq!((moved.w(), moved.h()), (200, 150));
        assert_eq!((moved.right, moved.bottom), (1000, 800));

        assert_eq!(anim_offset(0.0, 160.0, -20), -20);
        assert_eq!(anim_offset(160.0, 160.0, -20), 0);
        assert!(anim_offset(80.0, 160.0, -20) > -10 && anim_offset(80.0, 160.0, -20) < 0);
    }

    #[test]
    fn pin_aspect_ratio_and_dim_chip_outside_vs_fullscreen() {
        let r = pin_aspect_rect(8, Rect { left: 10, top: 20, right: 414, bottom: 300 }, 400, 200);
        assert_eq!((r.w(), r.h()), (404, 204));
        let size = |w: i32, (sw, sh)| {
            let r = pin_aspect_rect(8, Rect { left: 0, top: 0, right: w, bottom: 40 }, sw, sh);
            (r.w() - 4, r.h() - 4)
        };
        assert_eq!(size(604, (1200, 60)), (1200, 60)); // a line of text keeps its shape instead of growing to 64 px high
        assert_eq!(size(10, (400, 200)), (128, 64));
        assert_eq!(size(10, (20, 10)), (64, 32));

        let bounds = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
        let tb = top_bar_layout(bounds, 1.0);

        let win = Rect { left: 100, top: 200, right: 900, bottom: 700 };
        let c_win = dim_chip_rect(win, bounds, tb.bar, 1.0);
        assert!(c_win.bottom <= win.top); // outside above

        let top_win = Rect { left: 100, top: 0, right: 900, bottom: 700 };
        let c_top = dim_chip_rect(top_win, bounds, tb.bar, 1.0);
        assert!(c_top.top >= top_win.bottom); // outside below

        let full = bounds;
        let c_full = dim_chip_rect(full, bounds, tb.bar, 1.0);
        assert!(c_full.left >= full.left && c_full.top >= full.top && c_full.bottom <= full.bottom); // inside
        assert!(c_full.w() > dim_chip_rect(Rect { left: 100, top: 200, right: 180, bottom: 260 }, bounds, tb.bar, 1.0).w());
    }

    #[test]
    fn rect_normalization_and_window_hit_order() {
        let r = Rect::from_corners((300, 200), (100, 50));
        assert_eq!(r, Rect { left: 100, top: 50, right: 300, bottom: 200 });
        assert_eq!((r.w(), r.h()), (200, 150));

        let front = Rect { left: 100, top: 100, right: 300, bottom: 300 };
        let back = Rect { left: 50, top: 50, right: 400, bottom: 400 };
        assert_eq!(window_at(&[front, back], (150, 150)), Some(front));
        assert_eq!(window_at(&[front, back], (70, 70)), Some(back));
        assert_eq!(window_at(&[front, back], (10, 10)), None);
    }

    #[test]
    fn arrow_wings_point_backwards_from_tip() {
        let [w1, w2] = arrow_wings((0, 0), (100, 0), 12.0);
        assert!(w1.0 < 100.0 && w2.0 < 100.0);
        assert!((w1.1 + w2.1).abs() < 0.01);
    }

    #[test]
    fn segmented_indicator_glides_stretches_and_compresses_on_press() {
        let a = Rect { left: 100, top: 10, right: 180, bottom: 42 };
        let b = Rect { left: 184, top: 10, right: 264, bottom: 42 };
        assert!((lerp_rect(a, b, 0.0).left - a.left as f32).abs() < 0.01);
        assert!((lerp_rect(a, b, 1.0).left - b.left as f32).abs() < 0.01);
        let mid = lerp_rect(a, b, 0.5);
        assert!(mid.left > a.left as f32 && mid.left < b.left as f32);

        let rest = indicator_rect(Some(b), Some(b), 1.0, 1.0, 1.0).unwrap();
        let pressed = indicator_rect(Some(b), Some(b), 1.0, 0.55, 1.0).unwrap();
        let flying = indicator_rect(Some(a), Some(b), 0.5, 1.0, 1.0).unwrap();
        assert!(pressed.w() < rest.w());
        assert!(flying.w() > rest.w());
        assert!(indicator_rect(Some(a), None, 1.0, 1.0, 1.0).is_none());
        assert!(indicator_rect(None, Some(b), 1.0, 1.0, 1.0).is_some());
    }
}
