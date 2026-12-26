//! Pure state machine, timing, pixel darkening, and geometry helpers for idle taskbar dimming.

pub(crate) const DEFAULT_STRENGTH: u32 = 70;
pub(crate) const STRENGTH_CHOICES: [u32; 6] = [40, 50, 60, 70, 80, 90];
pub(crate) const DEFAULT_DELAY_MS: u32 = 600;
/// Stored option value for immediate dimming (`0` is reserved for the default because `set_opt(_, 0)` deletes the file).
pub(crate) const DELAY_IMMEDIATE_OPT: u32 = 1;
/// `(stored_opt_value, delay_ms)` choices shown in Bar Settings.
pub(crate) const DELAY_CHOICES: [(u32, u32); 5] = [
    (DELAY_IMMEDIATE_OPT, 0),
    (300, 300),
    (0, DEFAULT_DELAY_MS),
    (1500, 1500),
    (3000, 3000),
];

pub(crate) const DIM_FADE_MS: u64 = 400;
pub(crate) const REVEAL_FADE_MS: u64 = 150;
pub(crate) const NEAR_PX: i32 = 200;
pub(crate) const TICK_FAST_MS: u32 = 15;
pub(crate) const TICK_FAR_MS: u32 = 47;
pub(crate) const TICK_SLOW_MS: u32 = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) enabled: bool,
    pub(crate) dim_pct: u32,
    pub(crate) delay_ms: u64,
    pub(crate) animate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StepOut {
    pub(crate) amount: u8,
    pub(crate) changed: bool,
    pub(crate) animating: bool,
}

#[derive(Default, Clone, Copy, Debug)]
pub(crate) struct BarDim {
    visible: bool,
    /// Its dimming was dropped while it was hidden: the frame it comes back with is still the dimmed one.
    stale: bool,
    alpha: f32,
    applied: u8,
    target_alpha: Option<u8>,
    anim_from: f32,
    anim_to: f32,
    anim_start: u64,
    anim_dur: u64,
    animating: bool,
    reveal_hold_until: u64,
}

impl BarDim {
    pub(crate) fn applied(self) -> u8 {
        self.applied
    }

    pub(crate) fn step(&mut self, now: u64, hidden: bool, reveal: bool, cfg: Config) -> StepOut {
        if !cfg.enabled || hidden {
            let changed = self.applied != 0;
            self.visible = false;
            self.stale |= changed;
            self.alpha = 0.0;
            self.applied = 0;
            self.target_alpha = None;
            self.animating = false;
            self.reveal_hold_until = now;
            return StepOut { amount: 0, changed, animating: false };
        }

        if !self.visible {
            self.visible = true;
            self.alpha = 0.0;
            self.target_alpha = Some(0);
            self.animating = false;
            self.reveal_hold_until = now.saturating_add(cfg.delay_ms);
        }

        let dim_alpha = dim_alpha_of(cfg.dim_pct);
        if reveal {
            self.reveal_hold_until = now.saturating_add(cfg.delay_ms);
            self.set_target(0, REVEAL_FADE_MS, dim_alpha, now, cfg.animate);
        } else if now >= self.reveal_hold_until {
            self.set_target(dim_alpha, DIM_FADE_MS, dim_alpha, now, cfg.animate);
        }

        if self.animating {
            if !cfg.animate || self.anim_dur == 0 {
                self.alpha = self.anim_to;
                self.animating = false;
            } else {
                let t = (now.saturating_sub(self.anim_start) as f32 / self.anim_dur as f32).clamp(0.0, 1.0);
                if t >= 1.0 {
                    self.alpha = self.anim_to;
                    self.animating = false;
                } else {
                    let eased = t * t * (3.0 - 2.0 * t);
                    self.alpha = self.anim_from + (self.anim_to - self.anim_from) * eased;
                }
            }
        }

        let next = self.alpha.round().clamp(0.0, 255.0) as u8;
        let changed = next != self.applied || std::mem::take(&mut self.stale);
        self.applied = next;
        StepOut { amount: next, changed, animating: self.animating }
    }

    fn set_target(&mut self, target: u8, full_fade_ms: u64, dim_alpha: u8, now: u64, animate: bool) {
        if self.target_alpha == Some(target) {
            return;
        }
        self.target_alpha = Some(target);
        if !animate {
            self.alpha = target as f32;
            self.anim_from = self.alpha;
            self.anim_to = self.alpha;
            self.anim_dur = 0;
            self.animating = false;
            return;
        }
        self.anim_from = self.alpha;
        self.anim_to = target as f32;
        let dist = (self.anim_to - self.anim_from).abs();
        self.anim_dur = if dim_alpha > 0 && dist > 0.0 {
            ((full_fade_ms as f32 * dist) / dim_alpha as f32).round() as u64
        } else {
            0
        };
        self.anim_start = now;
        self.animating = true;
    }
}

pub(crate) fn strength_pct(opt_val: u32) -> u32 {
    if opt_val == 0 { DEFAULT_STRENGTH } else { opt_val.clamp(STRENGTH_CHOICES[0], STRENGTH_CHOICES[5]) }
}

pub(crate) fn delay_ms_of(opt_val: u32) -> u64 {
    match opt_val {
        0 => u64::from(DEFAULT_DELAY_MS),
        DELAY_IMMEDIATE_OPT => 0,
        v => u64::from(v.min(60_000)),
    }
}

pub(crate) fn dim_alpha_of(pct: u32) -> u8 {
    ((255.0 * pct.min(95) as f32) / 100.0).round() as u8
}

/// Darkens RGB channels by `amount` (`0..=255`) while keeping alpha intact (preserves premultiplied `rgb <= a`).
pub(crate) fn darken_pixels(px: &mut [u32], amount: u8) {
    if amount == 0 {
        return;
    }
    let keep = 255 - u32::from(amount);
    for p in px {
        let v = *p;
        let r = (((v >> 16) & 0xff) * keep + 127) / 255;
        let g = (((v >> 8) & 0xff) * keep + 127) / 255;
        let b = ((v & 0xff) * keep + 127) / 255;
        *p = (v & 0xff00_0000) | (r << 16) | (g << 8) | b;
    }
}

pub(crate) fn rect_contains(r: [i32; 4], x: i32, y: i32, margin: i32) -> bool {
    x >= r[0].saturating_sub(margin)
        && x < r[2].saturating_add(margin)
        && y >= r[1].saturating_sub(margin)
        && y < r[3].saturating_add(margin)
}

pub(crate) fn rect_intersects(a: [i32; 4], b: [i32; 4], margin: i32) -> bool {
    a[0] < b[2].saturating_add(margin)
        && a[2] > b[0].saturating_sub(margin)
        && a[1] < b[3].saturating_add(margin)
        && a[3] > b[1].saturating_sub(margin)
}

pub(crate) fn next_tick_ms(enabled: bool, any_visible: bool, any_animating: bool, any_near: bool) -> Option<u32> {
    if !enabled {
        None
    } else if !any_visible {
        Some(TICK_SLOW_MS)
    } else if any_animating || any_near {
        Some(TICK_FAST_MS)
    } else {
        Some(TICK_FAR_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(enabled: bool, dim_pct: u32, delay_ms: u64, animate: bool) -> Config {
        Config { enabled, dim_pct, delay_ms, animate }
    }

    #[test]
    fn decodes_defaults_immediate_and_clamped_options() {
        assert_eq!(strength_pct(0), 70);
        assert_eq!(strength_pct(40), 40);
        assert_eq!(strength_pct(1), 40);
        assert_eq!(strength_pct(99), 90);
        assert_eq!(delay_ms_of(0), 600);
        assert_eq!(delay_ms_of(DELAY_IMMEDIATE_OPT), 0);
        assert_eq!(delay_ms_of(1500), 1500);
        assert_eq!(delay_ms_of(999_999), 60_000);
        assert_eq!(dim_alpha_of(0), 0);
        assert_eq!(dim_alpha_of(70), 179);
        assert_eq!(dim_alpha_of(95), 242);
    }

    #[test]
    fn lifecycle_delays_fades_reverses_and_resets() {
        let mut d = BarDim::default();
        let c = cfg(true, 70, 600, true);
        // Appears revealed and stays bright through the delay.
        assert_eq!(d.step(1000, false, false, c), StepOut { amount: 0, changed: false, animating: false });
        assert_eq!(d.step(1599, false, false, c), StepOut { amount: 0, changed: false, animating: false });
        // At 600 ms the fade starts; halfway (200 ms) smoothstep is 0.5 -> ~89.
        let _ = d.step(1600, false, false, c);
        let mid = d.step(1800, false, false, c);
        assert!((88..=91).contains(&mid.amount), "mid={mid:?}");
        assert!(mid.animating);
        // Hover mid-fade reverses proportionally over REVEAL_FADE_MS (half distance -> ~75 ms).
        let rev_start = d.step(1800, false, true, c);
        assert!(rev_start.animating);
        let rev_done = d.step(1880, false, true, c);
        assert_eq!(rev_done.amount, 0);
        assert!(!rev_done.animating);
        // Completing full dim fade lands at 179.
        let _ = d.step(2480, false, false, c);
        let full = d.step(2880, false, false, c);
        assert_eq!(full.amount, 179);
        assert!(!full.animating);
        // Live strength change transitions smoothly to 90% (230).
        let c90 = cfg(true, 90, 600, true);
        let s = d.step(3000, false, false, c90);
        assert!(s.animating);
        assert_eq!(d.step(3500, false, false, c90).amount, 230);
        // Fullscreen/hidden resets immediately and re-arms delay upon return.
        assert_eq!(d.step(3600, true, false, c90), StepOut { amount: 0, changed: true, animating: false });
        // Back again: painted once more, or a frame from before it hid would still be dimmed.
        assert_eq!(d.step(3700, false, false, c90), StepOut { amount: 0, changed: true, animating: false });
        assert!(!d.step(3800, false, false, c90).changed);
        assert_eq!(d.step(4299, false, false, c90).amount, 0);
    }

    #[test]
    fn reduced_motion_and_disable_snap_immediately() {
        let mut d = BarDim::default();
        let c = cfg(true, 70, 0, false);
        let out = d.step(100, false, false, c);
        assert_eq!(out, StepOut { amount: 179, changed: true, animating: false });
        let off = d.step(200, false, false, cfg(false, 70, 0, true));
        assert_eq!(off, StepOut { amount: 0, changed: true, animating: false });
    }

    #[test]
    fn darken_pixels_preserves_alpha_and_premultiplied_invariant() {
        let mut same = [0x8040_2010u32, 0xffff_ffff];
        darken_pixels(&mut same, 0);
        assert_eq!(same, [0x8040_2010, 0xffff_ffff]);

        let mut black = [0x8040_2010u32, 0xffff_ffff, 0x0011_2233];
        darken_pixels(&mut black, 255);
        assert_eq!(black, [0x8000_0000, 0xff00_0000, 0x0000_0000]);

        let mut dimmed = [0x0000_0000, 0x0101_0101, 0x8080_4020, 0xffff_ffff];
        darken_pixels(&mut dimmed, dim_alpha_of(70));
        assert_eq!(dimmed[3], 0xff4c_4c4c);
        for p in dimmed {
            let a = (p >> 24) & 0xff;
            assert!(((p >> 16) & 0xff) <= a && ((p >> 8) & 0xff) <= a && (p & 0xff) <= a, "{p:#x}");
        }
    }

    #[test]
    fn geometry_and_adaptive_tick_rates() {
        let bar = [0, 1032, 1920, 1080];
        assert!(rect_contains(bar, 100, 1040, 0));
        assert!(!rect_contains(bar, 100, 900, 0));
        assert!(rect_contains(bar, 100, 900, NEAR_PX));
        assert!(rect_intersects([100, 900, 300, 1035], bar, 8));
        assert!(!rect_intersects([100, 500, 300, 800], bar, 8));
        assert_eq!(next_tick_ms(false, true, true, true), None);
        assert_eq!(next_tick_ms(true, false, false, false), Some(TICK_SLOW_MS));
        assert_eq!(next_tick_ms(true, true, true, false), Some(TICK_FAST_MS));
        assert_eq!(next_tick_ms(true, true, false, true), Some(TICK_FAST_MS));
        assert_eq!(next_tick_ms(true, true, false, false), Some(TICK_FAR_MS));
    }
}
