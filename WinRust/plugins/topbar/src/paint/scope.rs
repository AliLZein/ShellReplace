//! Horizontal extent to restore and draw in the bar's back buffer.

pub(crate) fn strip_matches(frame_key: u64, cur_key: u64) -> bool {
    frame_key != 0 && frame_key == cur_key
}

pub(crate) fn paint_span((w, h): (i32, i32), [l, t, r, b]: [i32; 4], strip: (i32, i32)) -> (i32, i32) {
    let (left, right) = (strip.0.max(0), strip.1.min(w));
    if left <= l && l < r && r <= right && 0 <= t && t < b && b <= h {
        (left, right)
    } else {
        (0, w)
    }
}

#[cfg(test)]
mod tests {
    use super::paint_span;

    #[test]
    fn widget_tick_repaints_only_the_strip() {
        let strip = (720, 880);
        assert_eq!(paint_span((1000, 40), [720, 0, 880, 40], strip), strip);
        assert_eq!(paint_span((1000, 40), [730, 5, 800, 35], strip), strip);
    }

    #[test]
    fn changed_frame_key_rejects_partial_strip_repaint() {
        use super::strip_matches;
        assert!(!strip_matches(0, 42));
        assert!(!strip_matches(41, 42));
        assert!(strip_matches(42, 42));
    }

    #[test]
    fn mixed_or_empty_damage_repaints_the_bar() {
        for dirty in [[0, 0, 1000, 40], [719, 0, 880, 40], [720, 0, 881, 40], [750, 5, 750, 10], [750, 5, 760, 5]] {
            assert_eq!(paint_span((1000, 40), dirty, (720, 880)), (0, 1000));
        }
        assert_eq!(paint_span((1000, 40), [720, 0, 721, 40], (720, 720)), (0, 1000));
    }
}
