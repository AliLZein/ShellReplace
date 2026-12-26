//! Desktop menu assets: bounded local reads and transparent PNG masks loaded on first paint.
use std::{cell::OnceCell, fs, io::Read, mem::size_of, os::windows::fs::{MetadataExt, OpenOptionsExt}, path::{Path, PathBuf}, ptr};
use windows::Win32::{Graphics::Imaging::*, System::Com::*};
use windows_sys::Win32::{Graphics::Gdi::*, Storage::FileSystem::*};

pub(crate) fn is_local(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) == 0
}

pub(crate) fn open_local(path: &Path, max: u64) -> Option<fs::File> {
    let allowed = |meta: &fs::Metadata| meta.is_file() && meta.len() <= max && is_local(meta);
    if !allowed(&fs::symlink_metadata(path).ok()?) { return None; }
    let file = fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL).open(path).ok()?;
    allowed(&file.metadata().ok()?).then_some(file)
}

pub(super) struct Icon {
    path: PathBuf,
    bitmap: OnceCell<Option<Bitmap>>,
}

impl Icon {
    pub(super) fn new(path: PathBuf) -> Self { Self { path, bitmap: OnceCell::new() } }

    pub(super) fn bitmap(&self) -> HBITMAP {
        self.bitmap.get_or_init(|| png_mask(&self.path)).as_ref().map_or(ptr::null_mut(), |b| b.0)
    }
}

struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) { unsafe { DeleteObject(self.0); } }
}

fn png_mask(path: &Path) -> Option<Bitmap> {
    const MAX_PNG: u64 = 128 * 1024;
    let dir = fs::symlink_metadata(path.parent()?).ok()?;
    if !dir.is_dir() || !is_local(&dir) { return None; }
    let mut data = Vec::new();
    open_local(path, MAX_PNG)?.take(MAX_PNG + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > MAX_PNG || !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") { return None; }
    let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    if !(1..=128).contains(&width) || !(1..=128).contains(&height) { return None; }
    let mut pixels = vec![0; (width * height * 4) as usize];
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(&data).ok()?;
        let decoder = factory.CreateDecoder(&GUID_ContainerFormatPng, ptr::null()).ok()?;
        decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let convert = factory.CreateFormatConverter().ok()?;
        convert.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        convert.CopyPixels(ptr::null(), width * 4, &mut pixels).ok()?;
        if !pixels[3..].iter().step_by(4).any(|&a| a > 0) || !pixels[3..].iter().step_by(4).any(|&a| a < 255) { return None; }
        let [r, g, b, _] = crate::ui::pal().dim.to_le_bytes();
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = u16::from(pixel[3]);
            for (channel, color) in pixel.iter_mut().zip([b, g, r]) {
                *channel = ((u16::from(color) * alpha + 127) / 255) as u8;
            }
        }
        let side = width.max(height);
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: side as i32, biHeight: -(side as i32),
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..Default::default()
        }, ..Default::default() };
        let mut bits = ptr::null_mut();
        let bitmap = CreateDIBSection(ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bitmap.is_null() { return None; }
        let bitmap = Bitmap(bitmap);
        if bits.is_null() { return None; }
        let target = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (side * side * 4) as usize);
        target.fill(0);
        for (y, row) in pixels.chunks_exact((width * 4) as usize).enumerate() {
            let offset = 4 * ((y + ((side - height) / 2) as usize) * side as usize + ((side - width) / 2) as usize);
            target[offset..offset + row.len()].copy_from_slice(row);
        }
        Some(bitmap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x02\x00\x00\x00\x02\x08\x06\x00\x00\x00\x72\xb6\x0d\x24\x00\x00\x00\x10IDAT\x78\x9c\x63\x60\x40\x06\x9f\x79\x1a\xe6\x00\x00\x05\x9e\x02\x1c\xc8\x02\x8e\x1a\x00\x00\x00\x00IEND\xae\x42\x60\x82";

    #[test]
    fn icon_loads_on_demand_and_only_once() {
        let dir = std::env::temp_dir().join(format!("winrust-popup-assets-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("icon.png");
        let icon = Icon::new(path.clone());
        assert!(icon.bitmap.get().is_none());
        fs::write(&path, PNG).unwrap();
        assert!(open_local(&path, 1).is_none());
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap(); }
        let bitmap = icon.bitmap();
        assert!(!bitmap.is_null());
        fs::write(&path, b"invalid image").unwrap();
        assert!(Icon::new(path).bitmap().is_null());
        assert_eq!(icon.bitmap(), bitmap);
        drop(icon);
        unsafe { CoUninitialize(); }
        fs::remove_dir_all(dir).unwrap();
    }
}
