//! The width of a secondary bar's clock, measured again only when what it is measured from changes.
//!
//! Every pointer move over a secondary bar hit-tests its right group, and the group starts at the clock's width: measured
//! each time, a move made a memory DC and two DirectWrite text layouts. The width follows only from the scale, the two
//! fonts as DirectWrite reads them and the two texts, so it is kept for as long as those stay the same.

use super::*;

/// A font as DirectWrite measures it (`dwrite::render::active_font`): height, weight, italic and face. Its handle is no
/// key: `bar_fonts` deletes old sets, and a new font may get a freed handle back.
pub(super) type FontId = (i32, i32, u8, [u16; 32]);

/// What the clock's width follows from: the scale's bits, the bold (time) and small (date) fonts, the time and the date.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Key {
    pub(super) scale: u32,
    pub(super) fonts: [FontId; 2],
    pub(super) texts: (String, String),
}

/// The last width and its key: `measure` runs only for a key other than the last one.
#[derive(Default)]
pub(super) struct Cache(Option<(Key, i32)>);

impl Cache {
    pub(super) fn width(&mut self, key: Key, measure: impl FnOnce(&Key) -> i32) -> i32 {
        if let Some((last, w)) = &self.0 {
            if *last == key {
                return *w;
            }
        }
        let w = measure(&key);
        self.0 = Some((key, w));
        w
    }
}

thread_local! {
    static WIDTH: RefCell<Cache> = RefCell::new(Cache::default());
}

unsafe fn font_id(f: HFONT) -> Option<FontId> {
    let mut lf: LOGFONTW = zeroed();
    let got = GetObjectW(f, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut _);
    (got >= size_of::<LOGFONTW>() as i32).then_some((lf.lfHeight, lf.lfWeight, lf.lfItalic, lf.lfFaceName))
}

/// `clock_width_for(false)` at the scale in effect: the two-line clock in the bar's fonts, measured as that does it.
pub(super) fn clock_cell() -> i32 {
    unsafe {
        let [_, f_small, _, f_bold] = bar_fonts();
        let (Some(bold), Some(small)) = (font_id(f_bold), font_id(f_small)) else {
            return clock_width_for(false); // a font that cannot be read: no key, measured as before
        };
        let key = Key { scale: SCALE.get().to_bits(), fonts: [bold, small], texts: clock_texts() };
        WIDTH.with_borrow_mut(|c| {
            c.width(key, |k| {
                let dc = CreateCompatibleDC(null_mut());
                let w = clock_cell_w(text_size(dc, f_bold, &k.texts.0).0, text_size(dc, f_small, &k.texts.1).0);
                DeleteDC(dc);
                w
            })
        })
    }
}

/// Forgets the width (the size, the theme or the monitor's DPI changed), as `clear_icons` forgets the icons.
pub(super) fn forget() {
    WIDTH.with_borrow_mut(|c| c.0 = None);
}
