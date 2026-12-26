//! A number of the calculator: always an f64, and next to it the whole number while that is known to the last digit.

#[derive(Clone, Copy, Default)]
pub struct Num {
    pub v: f64,
    whole: Option<i128>,
}

impl From<f64> for Num {
    fn from(v: f64) -> Self { Self { v, whole: int(v).map(i128::from) } }
}
impl From<i128> for Num {
    fn from(i: i128) -> Self { Self { v: i as f64, whole: Some(i) } }
}

impl Num {
    /// `whole` where both are whole and the result fits, `v` otherwise.
    pub fn with(self, o: Num, v: fn(f64, f64) -> f64, whole: fn(i128, i128) -> Option<i128>) -> Num {
        self.whole.zip(o.whole).and_then(|(a, b)| whole(a, b)).map_or_else(|| v(self.v, o.v).into(), Num::from)
    }
    pub fn add(self, o: Num) -> Num { self.with(o, |a, b| a + b, i128::checked_add) }
    pub fn sub(self, o: Num) -> Num { self.with(o, |a, b| a - b, i128::checked_sub) }
    pub fn mul(self, o: Num) -> Num { self.with(o, |a, b| a * b, i128::checked_mul) }
    pub fn div(self, o: Num) -> Num { self.with(o, |a, b| a / b, |a, b| (a.checked_rem(b)? == 0).then(|| a / b)) }
    pub fn rem(self, o: Num) -> Num { self.with(o, |a, b| a % b, i128::checked_rem) }
    pub fn pow(self, o: Num) -> Num { self.with(o, f64::powf, |a, b| a.checked_pow(b.try_into().ok()?)) }

    /// Preserve an exact integer rather than round it through f64; i128::MIN falls back to f64.
    pub fn abs(self) -> Num { self.whole.and_then(i128::checked_abs).map_or_else(|| self.v.abs().into(), Num::from) }
    /// What the programmer's operators take: a whole number of 64 bits, signed or not.
    pub fn bits(self) -> Option<i128> { self.whole.filter(|i| (i64::MIN as i128..=u64::MAX as i128).contains(i)) }

    pub fn show(self) -> String { self.bits().map_or_else(|| show(self.v), |i| i.to_string()) }

    /// The result in the four bases; empty for fractions.
    pub fn bases(self) -> String {
        self.bits().map_or(String::new(), |i| {
            let b = i as u64; // two's complement
            format!("HEX  {b:X}\r\nDEC  {i}\r\nOCT  {b:o}\r\nBIN  {b:b}")
        })
    }
}

fn int(v: f64) -> Option<i64> {
    (v.fract() == 0.0 && v.abs() < 9e15).then_some(v as i64)
}

/// Whole numbers that `int` counts as exact keep every digit. Anything else gets 15 significant digits, so 0.1+0.2 reads as 0.3.
/// The output parses back in the calculator. Non-finite values return an empty string.
pub(super) fn show(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if let Some(n) = int(v) {
        return n.to_string();
    }
    let r: f64 = format!("{v:.14e}").parse().ok().filter(|x: &f64| x.is_finite()).unwrap_or(v);
    if r != 0.0 && !(1e-9..1e15).contains(&r.abs()) {
        let s = format!("{r:e}");
        if let Some((m, e)) = s.split_once('e') {
            // Split a subnormal exponent so each power of ten stays in the normal range.
            if r.is_subnormal() && let Ok(exponent) = e.parse::<i32>() {
                return format!("({m}*10^-300*10^{})", exponent + 300);
            }
            return format!("({m}*10^{e})");
        }
    }
    format!("{}", r + 0.0)
}
