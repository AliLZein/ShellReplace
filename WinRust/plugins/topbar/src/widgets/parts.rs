//! How wide a widget's pill is (pure, tested): the widest a built-in text gets, and where each part of a drawn mod
//! widget goes along its pill. The parts and their line format are `winrust_common::mods::parts`; `draw.rs` paints them.

use winrust_common::mods::parts::Part;

/// The widest a built-in pill can get: a percentage is 0..100, so "CPU 100%" needs the room "CPU 9%" gets as well.
pub(super) fn sample(s: &str) -> &str {
    if s.contains('\n') {
        "CPU 100%\nRAM 100%" // the compact pill: each of its lines is measured at its own widest
    } else if s.starts_with("CPU ") {
        "CPU 100%"
    } else if s.starts_with("RAM ") {
        "RAM 100%"
    } else if s.starts_with("GPU ") {
        "GPU 100%"
    } else if s.starts_with('↓') {
        if s.contains("Mb/s") {
            "↓9999Mb/s ↑9999Mb/s"
        } else if s.contains("MB/s") {
            "↓999MB/s ↑999MB/s"
        } else {
            "↓999M ↑999M"
        }
    } else {
        s // a mod's own text: no pattern to widen it to, the latch below keeps it from wobbling
    }
}

/// Room between two parts, unscaled px.
pub(super) const GAP: i32 = 5;

/// A shape's width in unscaled px; None for a text, which is measured.
pub(super) fn shape_width(p: &Part) -> Option<i32> {
    match p {
        Part::Text(_) => None,
        Part::Graph(v) => Some(v.len().max(1) as i32 * 4 - 1), // 3 px bars, 1 px apart, like the bar's processor graph
        Part::Meter(_) => Some(28),
        Part::Ring(_) => Some(14),
        Part::Battery(..) => Some(25), // 22 px body and its nub
        Part::Icon(_) => Some(16),
    }
}

/// Each part's (x, width) from the start of the content, and the content's whole width. `text` measures a text in
/// px, `s` scales unscaled px to the screen.
pub(super) fn layout(parts: &[Part], text: impl Fn(&str) -> i32, s: impl Fn(i32) -> i32) -> (Vec<(i32, i32)>, i32) {
    let mut x = 0;
    let mut out = Vec::with_capacity(parts.len());
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            x += s(GAP);
        }
        let w = match (p, shape_width(p)) {
            (Part::Text(t), _) => text(t),
            (_, Some(w)) => s(w),
            _ => 0,
        };
        out.push((x, w));
        x += w;
    }
    (out, x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::mods::parts::Icon;

    #[test]
    fn parts_sit_side_by_side_with_a_gap() {
        let parts = [Part::Graph(vec![1, 2, 3, 4, 5, 6]), Part::Text("34%".into()), Part::Icon(Icon::Sun)];
        let (pos, w) = layout(&parts, |t| t.len() as i32 * 7, |v| v);
        assert_eq!(pos, vec![(0, 23), (28, 21), (54, 16)]);
        assert_eq!(w, 70);
    }

    #[test]
    fn shapes_scale_and_text_is_measured() {
        let (pos, w) = layout(&[Part::Meter(10), Part::Text("ab".into())], |_| 9, |v| v * 2);
        assert_eq!(pos, vec![(0, 56), (66, 9)]);
        assert_eq!(w, 75);
        assert_eq!(layout(&[], |_| 0, |v| v), (vec![], 0));
    }

    #[test]
    fn network_sample_matches_unit_width() {
        assert_eq!(sample("↓34K ↑12K"), "↓999M ↑999M");
        assert_eq!(sample("↓1.4MB/s ↑0.2MB/s"), "↓999MB/s ↑999MB/s");
        assert_eq!(sample("↓12Mb/s ↑1.6Mb/s"), "↓9999Mb/s ↑9999Mb/s");
    }
}
