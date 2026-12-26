//! Asking an installed font what it can draw.

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWriteCreateFactory, IDWriteFactory, IDWriteFont,
};
use windows::core::{HSTRING, Result};

fn font(face: &str) -> Result<Option<IDWriteFont>> {
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut fonts = None;
        factory.GetSystemFontCollection(&mut fonts, false)?;
        let Some(fonts) = fonts else { return Ok(None) };
        let (mut index, mut there) = (0, Default::default());
        fonts.FindFamilyName(&HSTRING::from(face), &mut index, &mut there)?;
        if !there.as_bool() { return Ok(None) }
        let family = fonts.GetFontFamily(index)?;
        family.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).map(Some)
    }
}

/// Those of `chars` the font `face` of this Windows has no picture for. None of them when the font cannot be asked.
pub fn missing_glyphs(face: &str, chars: impl IntoIterator<Item = char>) -> Vec<char> {
    if !super::engine::dwrite_dlls_present() { return Vec::new() }
    let Ok(Some(font)) = font(face) else { return Vec::new() };
    chars.into_iter().filter(|c| unsafe { font.HasCharacter(*c as u32) }.is_ok_and(|has| !has.as_bool())).collect()
}

#[test]
fn a_font_tells_what_it_lacks() {
    assert_eq!(missing_glyphs("Arial", ['a', 'é', '\u{1F980}']), ['\u{1F980}']);
    assert!(missing_glyphs("No such font", ['a', '\u{1F980}']).is_empty());
}
