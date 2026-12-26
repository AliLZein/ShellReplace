//! rust-settings: what a downloaded file is, and whether all of it is there. Pure: no Windows calls.

/// The formats GDI+ decodes for the desktop, by their first bytes (WebP is not one of them).
pub(super) fn image_kind(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [b'B', b'M', ..] => Some("bmp"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        _ => None,
    }
}

/// Whether a picture of this `kind` reaches its own end. The file is walked block by block, so an end mark inside it (the
/// thumbnail of a photo, a comment) does not count, and bytes after the end do no harm. The pixels are not decoded.
pub(super) fn is_whole(kind: &str, b: &[u8]) -> bool {
    match kind {
        "jpg" => jpeg_end(b),
        "png" => png_end(b),
        "gif" => gif_end(b),
        // its size is in the header
        _ => b.get(2..6).and_then(|n| n.try_into().ok()).map(u32::from_le_bytes).filter(|&n| n >= 26 && n as usize <= b.len()).map(drop),
    }
    .is_some()
}

fn jpeg_end(b: &[u8]) -> Option<()> {
    let mut i = 2;
    loop {
        // over the pixels to the next marker: FF 00 is a pixel byte, FF D0..D7 only divide them
        while !matches!(b.get(i..i + 2)?, [0xFF, 0x02..=0xCF | 0xD9..=0xFE]) {
            i += 1;
        }
        if b[i + 1] == 0xD9 {
            return Some(());
        }
        i += 2 + u16::from_be_bytes(b.get(i + 2..i + 4)?.try_into().ok()?) as usize;
    }
}

fn png_end(b: &[u8]) -> Option<()> {
    let mut i = 8;
    loop {
        // length, name, data, checksum
        let next = i + 12 + u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
        let chunk = b.get(i..next)?;
        if &chunk[4..8] == b"IEND" {
            return Some(());
        }
        i = next;
    }
}

fn gif_end(b: &[u8]) -> Option<()> {
    let colors = |flags: u8| if flags & 0x80 != 0 { 6usize << (flags & 7) } else { 0 };
    let mut i = 13 + colors(*b.get(10)?);
    loop {
        i += match b.get(i)? {
            0x3B => return Some(()),
            0x21 => 2, // an extension and its label
            0x2C => 11 + colors(*b.get(i + 9)?), // a picture: place, own colors, code size
            _ => return None,
        };
        // the data: pieces with their length in front, up to an empty one
        while *b.get(i)? != 0 {
            i += 1 + b[i] as usize;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x04IDATIENDcrc!\0\0\0\0IEND\xAE\x42\x60\x82";
    // a thumbnail with its own end inside a segment, pixels with FF 00 and a restart mark, a second scan
    const JPG: &[u8] = b"\xFF\xD8\xFF\xE1\0\x08\xFF\xD8\xFF\xDA\xFF\xD9\xFF\xDA\0\x02ab\xFF\0c\xFF\xD0d\xFF\xDA\0\x02e\xFF\xD9";
    // two colors, a comment with the end mark in it, one picture
    const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0rgbrgb\x21\xFE\x02;;\0\x2C\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0;";
    const BMP: &[u8] = b"BM\x1C\0\0\0\0\0\0\0\x1A\0\0\0\x0C\0\0\0\x01\0\x01\0\x01\0\x18\0rg";

    #[test]
    fn pictures_are_recognized_by_content() {
        for (b, kind) in [(PNG, "png"), (JPG, "jpg"), (GIF, "gif"), (BMP, "bmp")] {
            assert_eq!(image_kind(b), Some(kind));
        }
        assert_eq!((image_kind(b"RIFF\0\0\0\0WEBPVP8 "), image_kind(b"<!DOCTYPE html>"), image_kind(b"")), (None, None, None));
    }

    #[test]
    fn a_picture_cut_anywhere_is_not_whole() {
        for (b, kind) in [(PNG, "png"), (JPG, "jpg"), (GIF, "gif"), (BMP, "bmp")] {
            assert!(is_whole(kind, b), "{kind}");
            assert!(is_whole(kind, &[b, b"more"].concat()), "{kind} with bytes after it");
            for n in 0..b.len() {
                assert!(!is_whole(kind, &b[..n]), "{kind} cut at {n}");
            }
        }
    }

    #[test]
    fn a_photo_of_windows_is_whole() {
        let Ok(b) = std::fs::read(r"C:\Windows\Web\Wallpaper\Windows\img0.jpg") else { return };
        assert!(is_whole("jpg", &b) && !is_whole("jpg", &b[..b.len() / 2]));
    }
}
