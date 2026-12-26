//! The taskbar Jump List of rust-explorer: the folders pinned to Quick access, in the same order (#3238). Windows keeps the
//! list with the exe's own app id, so none is set here; topbar shows the same list (its `jump.rs` reads the file).
use crate::pins;
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT},
        UI::Shell::{Common::{IObjectArray, IObjectCollection}, DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, PropertiesSystem::IPropertyStore, SHGSI_ICONLOCATION, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_FOLDER, SIID_SERVERSHARE, ShellLink},
    },
    core::{BSTR, GUID, HSTRING, Interface, PCWSTR, Result},
};
use winrust_common::launch::quoted_arg;

const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };
const LONGEST_TIP: usize = 259; // MAX_PATH without its zero

#[derive(Debug, PartialEq)]
struct Item { title: String, path: String, args: String }

/// The entries for `pins`, without those whose arguments are in `removed`: Windows refuses the whole category if an entry
/// the user has just taken off the list comes back at once.
fn items(pins: &[PathBuf], title: impl Fn(&Path) -> String, removed: &[String]) -> Vec<Item> {
    pins.iter().map(|p| {
        let path = p.to_string_lossy().into_owned();
        Item { title: title(p), args: quoted_arg(&path), path }
    }).filter(|it| !removed.iter().any(|r| r.to_lowercase() == it.args.to_lowercase())).collect()
}

/// Writes the list again, on a thread of its own. A failure only leaves the taskbar menu without the folders.
pub(crate) fn refresh() {
    let _ = std::thread::Builder::new().spawn(|| unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let _ = write();
        if com { CoUninitialize(); }
    });
}

unsafe fn write() -> Result<()> { unsafe {
    let exe = std::env::current_exe()?;
    // The pins are read inside the lock: of two writers the later one then always has the newest list.
    let _guard = pins::EditLock::named(r"Local\WinRust.RustExplorer.JumpList")?;
    let folders = pins::known_folders();
    let pins = pins::load(&folders);
    let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
    let mut slots = 0;
    let removed: IObjectArray = list.BeginList(&mut slots)?;
    let removed: Vec<String> = (0..removed.GetCount()?).filter_map(|i| removed.GetAt::<IShellLinkW>(i).ok()).map(|l| arguments(&l)).collect();
    let links: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
    for it in items(&pins, |p| pins::title(p, &folders), &removed) { links.AddObject(&link(&exe, &it)?)?; }
    // Refused when recent items are switched off in Windows. Committed even so, and without pins: no old list may stay.
    if links.GetCount()? > 0 { let _ = list.AppendCategory(&HSTRING::from(pins::heading()), &links); }
    list.CommitList()
} }

unsafe fn link(exe: &Path, it: &Item) -> Result<IShellLinkW> { unsafe {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    link.SetPath(&HSTRING::from(exe))?;
    link.SetArguments(&HSTRING::from(&it.args))?;
    if it.path.encode_utf16().count() <= LONGEST_TIP { link.SetDescription(&HSTRING::from(&it.path))?; }
    // the stock icons: a folder's own one would have to be asked from a disk that may not answer
    let mut icon = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
    if SHGetStockIconInfo(if it.path.starts_with(r"\\") { SIID_SERVERSHARE } else { SIID_FOLDER }, SHGSI_ICONLOCATION, &mut icon).is_ok() {
        link.SetIconLocation(PCWSTR(icon.szPath.as_ptr()), icon.iIcon)?;
    }
    let store: IPropertyStore = link.cast()?;
    store.SetValue(&TITLE, &PROPVARIANT::from(BSTR::from(&it.title)))?;
    store.Commit()?;
    Ok(link)
} }

unsafe fn arguments(link: &IShellLinkW) -> String {
    let mut args = vec![0u16; 32768];
    let _ = unsafe { link.GetArguments(&mut args) };
    String::from_utf16_lossy(&args[..args.iter().position(|&c| c == 0).unwrap_or(args.len())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{System::Com::{IPersistStream, STREAM_SEEK_SET, StructuredStorage::PropVariantToBSTR}, UI::Shell::SHCreateMemStream};

    fn paths(p: &[&str]) -> Vec<PathBuf> { p.iter().map(PathBuf::from).collect() }

    #[test]
    fn the_pins_keep_their_order_without_the_removed_ones() {
        let pins = paths(&[r"D:\Мои файлы", r"C:\", r"\\server\share\", r"E:\a"]);
        let args = |removed: &[String]| items(&pins, |_| String::new(), removed).into_iter().map(|i| i.args).collect::<Vec<_>>();
        assert_eq!(args(&[]), [r#""D:\Мои файлы""#, r#""C:\\""#, r#""\\server\share\\""#, r#""E:\a""#]);
        assert_eq!(args(&[r#""d:\мои ФАЙЛЫ""#.into(), r#""C:\\""#.into(), "other".into()]), [r#""\\server\share\\""#, r#""E:\a""#]);
        assert!(items(&[], |_| String::new(), &[]).is_empty());
    }

    /// Each entry's arguments, split as Windows does it, open the pinned folder.
    #[test]
    fn an_entry_opens_its_folder() {
        use windows::Win32::{Foundation::{HLOCAL, LocalFree}, UI::Shell::CommandLineToArgvW};
        for pin in paths(&[r"C:\", r"D:\Мои файлы\a, b", r"\\server", r"\\server\share\"]) {
            let line = HSTRING::from(format!("x.exe {}", items(std::slice::from_ref(&pin), |_| String::new(), &[])[0].args));
            let args: Vec<String> = unsafe {
                let mut n = 0;
                let v = CommandLineToArgvW(&line, &mut n);
                let args = (1..n as usize).map(|i| (*v.add(i)).to_string().unwrap()).collect();
                LocalFree(Some(HLOCAL(v as _)));
                args
            };
            assert_eq!(args, [pin.to_str().unwrap()]);
            assert!(pins::same_path(&pins::normalize(&crate::startup::parse_start_target(args.into_iter()).0).unwrap(), &pins::normalize(&pin).unwrap()));
        }
    }

    /// The link as Windows saves it in the list's file, read back the way topbar's `jump.rs` does.
    #[test]
    fn a_saved_entry_reads_back() {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let exe = std::env::current_exe().unwrap();
            let it = items(&paths(&[r"C:\"]), |_| "Диск".into(), &[]).remove(0);
            let stream = SHCreateMemStream(None).unwrap();
            link(&exe, &it).unwrap().cast::<IPersistStream>().unwrap().Save(&stream, true).unwrap();
            stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
            let read: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            read.cast::<IPersistStream>().unwrap().Load(&stream).unwrap();
            let title = read.cast::<IPropertyStore>().unwrap().GetValue(&TITLE).unwrap();
            assert_eq!(PropVariantToBSTR(&title).unwrap().to_string(), "Диск");
            assert_eq!(arguments(&read), r#""C:\\""#);
            let (mut path, mut icon, mut index) = ([0u16; 1024], [0u16; 1024], 0);
            read.GetPath(&mut path, std::ptr::null_mut(), 0).unwrap();
            read.GetIconLocation(&mut icon, &mut index).unwrap();
            let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap()]).to_lowercase();
            assert_eq!(text(&path), exe.to_string_lossy().to_lowercase());
            assert!(text(&icon).ends_with(".dll"));
        }
    }
}
