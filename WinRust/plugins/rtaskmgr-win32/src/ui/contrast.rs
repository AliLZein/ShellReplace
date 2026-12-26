//! Text colours that stay readable on tinted cells and selected rows.
use super::Rgb;

/// What WCAG asks of text of a normal size.
const MIN_CONTRAST: f32 = 4.5;

impl Rgb {
    fn luminance(self) -> f32 {
        let lin = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }

    /// WCAG contrast ratio, 1 (the same) to 21 (black on white).
    pub fn contrast(self, o: Rgb) -> f32 {
        let (a, b) = (self.luminance(), o.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// This colour as text on `bg`: moved towards `strong`, the main text colour, only as far as it takes to be read.
    pub fn readable_on(self, bg: Rgb, strong: Rgb) -> Rgb {
        (0..8).map(|i| self.lerp(strong, i as f32 / 8.0)).find(|c| c.contrast(bg) >= MIN_CONTRAST).unwrap_or(strong)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{heat, theme};
    use super::*;

    #[test]
    fn contrast_follows_wcag() {
        let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
        assert!((black.contrast(white) - 21.0).abs() < 0.01);
        assert_eq!(white.contrast(black), black.contrast(white));
        assert_eq!(white.contrast(white), 1.0);
    }

    #[test]
    fn secondary_text_is_readable_on_every_heat_and_row_colour() {
        for dark in [true, false] {
            let th = theme(dark);
            // the titles over busy columns: the plain secondary colour is lost there
            assert!(th.dim.contrast(heat(&th, 65.0, 100.0)) < 2.5);
            let mut backs = vec![th.bg, th.hover, th.sel];
            for load in 0..=100 {
                let h = heat(&th, load as f64, 100.0);
                backs.extend([h, h.lerp(th.text, 0.04), h.lerp(th.text, 0.07)]);
            }
            for bg in backs {
                for c in [th.dim, th.warn, th.bad] {
                    let got = c.readable_on(bg, th.text);
                    assert!(got.contrast(bg) >= MIN_CONTRAST, "dark={dark} {c:?} on {bg:?}: {got:?}");
                }
            }
        }
    }

    #[test]
    fn a_readable_colour_is_left_alone() {
        let th = theme(true);
        assert_eq!(th.dim.readable_on(th.bg, th.text), th.dim);
    }
}
