//! The apps' own jump lists: what the Windows taskbar shows on right-click above "Pin" and "Close" ("New incognito window"
//! in Brave or Chrome, "Recently closed" tabs, a player's "Play / Next"...). An app writes them through
//! ICustomDestinationList, and Windows keeps them in %APPDATA%\Microsoft\Windows\Recent\CustomDestinations\<appid
//! hash>.customDestinations-ms: a header, then categories; a custom category is a name and shell links, the tasks are shell
//! links, and each link is a CLSID followed by the link's own persisted stream. The file of an app is the one whose links
//! start that app's exe.
use std::{cell::RefCell, collections::HashMap, path::PathBuf, sync::Arc};
mod worker;

use windows::Win32::{
    Foundation::PROPERTYKEY,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistStream, STREAM_SEEK_CUR, STREAM_SEEK_SET, StructuredStorage::{PropVariantToBoolean, PropVariantToStringAlloc}},
    UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateMemStream, SHLoadIndirectString, ShellLink},
};
use windows::core::{GUID, Interface, PCWSTR};
use windows_sys::Win32::UI::{Shell::ExtractIconExW, WindowsAndMessaging::HICON};

#[derive(Clone)]
pub struct Item {
    pub title: String,
    pub target: String,
    pub args: String,
    pub icon: Arc<MenuIcon>,
}

// The worker owns the extracted icon until the cache and all menus release it.
#[derive(Debug)]
pub struct MenuIcon(pub usize);

impl Drop for MenuIcon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(self.0 as HICON); }
        }
    }
}

/// A custom category (`name`), or the app's tasks (`name` = None).
#[derive(Clone)]
pub struct Group {
    pub name: Option<String>,
    pub items: Vec<Item>,
}

const VERSION: u32 = 2;
const FOOTER: u32 = 0xBABF_FBAB;
const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };
const SEPARATOR: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 6 };

thread_local! {
    static ICONS: RefCell<HashMap<(String, i32), Arc<MenuIcon>>> = RefCell::new(HashMap::new());
}

fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Recent\CustomDestinations"))
}

/// The jump list of the app started by `exe` (a full path), newest file first when several match. Empty when it has none.
pub fn for_exe(exe: &str) -> Vec<Group> {
    let exe = exe.trim().trim_matches('"').to_lowercase();
    if exe.ends_with(".exe") { worker::ask(&exe) } else { vec![] }
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn guid_at(d: &[u8], o: usize) -> Option<GUID> {
    let b = d.get(o..o + 16)?;
    Some(GUID { data1: u32::from_le_bytes(b[0..4].try_into().ok()?), data2: u16::from_le_bytes([b[4], b[5]]), data3: u16::from_le_bytes([b[6], b[7]]), data4: b[8..16].try_into().ok()? })
}

/// The layout of the categories, the links themselves loaded by `load`. None for a file in another format.
pub(crate) fn walk(d: &[u8], mut load: impl FnMut(usize) -> Option<(usize, Option<Item>)>) -> Option<Vec<Group>> {
    if u32_at(d, 0)? != VERSION {
        return None;
    }
    let n = u32_at(d, 4)?;
    let mut o = 12;
    let mut out = vec![];
    for _ in 0..n.min(32) {
        let kind = u32_at(d, o)?;
        o += 4;
        let name = match kind {
            0 => {
                let len = u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as usize;
                let raw: Vec<u16> = d.get(o + 2..o + 2 + len * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                o += 2 + len * 2;
                Some(String::from_utf16_lossy(&raw))
            }
            1 => {
                o += 4; // Windows' own Recent / Frequent: kept elsewhere (AutomaticDestinations)
                if u32_at(d, o) == Some(FOOTER) {
                    o += 4;
                }
                continue;
            }
            2 => None,
            _ => break,
        };
        let count = u32_at(d, o)?;
        o += 4;
        let mut items = vec![];
        let mut whole = true;
        for _ in 0..count.min(64) {
            // only shell links: an unknown CLSID would be code from a user-written file in this (elevated) process
            if guid_at(d, o)? != ShellLink {
                whole = false;
                break;
            }
            let Some((next, it)) = load(o + 16) else { whole = false; break };
            o = next;
            items.extend(it);
        }
        out.push(Group { name, items });
        if !whole {
            break; // the rest of the file cannot be found without that item's length
        }
        if u32_at(d, o) == Some(FOOTER) {
            o += 4;
        }
    }
    Some(out)
}

fn parse(d: &[u8]) -> Option<Vec<Group>> {
    let stream = unsafe { SHCreateMemStream(Some(d)) }?;
    walk(d, |at| unsafe {
        stream.Seek(at as i64, STREAM_SEEK_SET, None).ok()?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistStream>().ok()?.Load(&stream).ok()?;
        let mut pos = 0u64;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut pos)).ok()?;
        Some((pos as usize, item(&link)))
    })
}

fn wstr(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
}

unsafe fn item(link: &IShellLinkW) -> Option<Item> {
    unsafe {
        let store = link.cast::<IPropertyStore>().ok();
        if let Some(v) = store.as_ref().and_then(|s| s.GetValue(&SEPARATOR).ok())
            && PropVariantToBoolean(&v).is_ok_and(|b| b.as_bool())
        {
            return None;
        }
        let mut title = store
            .as_ref()
            .and_then(|s| s.GetValue(&TITLE).ok())
            .and_then(|v| PropVariantToStringAlloc(&v).ok())
            .map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            })
            .unwrap_or_default();
        if title.starts_with('@') {
            // "@C:\app.dll,-101": a string resource
            let mut b = [0u16; 512];
            let src: Vec<u16> = title.encode_utf16().chain([0]).collect();
            if SHLoadIndirectString(PCWSTR(src.as_ptr()), &mut b, None).is_ok() {
                title = wstr(&b);
            }
        }
        let mut p = [0u16; 1024];
        let _ = link.GetPath(&mut p, std::ptr::null_mut(), 0);
        let target = wstr(&p);
        let mut a = vec![0u16; 8192];
        let _ = link.GetArguments(&mut a);
        let args = wstr(&a);
        if title.trim().is_empty() || target.is_empty() {
            return None;
        }
        let mut ip = [0u16; 1024];
        let mut idx = 0;
        let _ = link.GetIconLocation(&mut ip, &mut idx);
        let ipath = expand(&wstr(&ip));
        let icon = if ipath.is_empty() { icon(&target, 0) } else { icon(&ipath, idx) };
        Some(Item { title, target, args, icon })
    }
}

/// `%NAME%`s of `s`. A value is not looked through again: one that names itself would never end.
fn expand(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some((before, after)) = rest.split_once('%') {
        out += before;
        rest = after;
        match after.split_once('%').and_then(|(name, tail)| Some((std::env::var_os(name).filter(|_| !name.is_empty())?, tail))) {
            Some((v, tail)) => {
                out += &v.to_string_lossy();
                rest = tail;
            }
            None => out.push('%'),
        }
    }
    out + rest
}

fn icon(path: &str, idx: i32) -> Arc<MenuIcon> {
    let key = (path.to_lowercase(), idx);
    if let Some(h) = ICONS.with_borrow(|m| m.get(&key).cloned()) {
        return h;
    }
    let w: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut big: HICON = std::ptr::null_mut();
    unsafe { ExtractIconExW(w.as_ptr(), idx, &mut big, std::ptr::null_mut(), 1) };
    let icon = Arc::new(MenuIcon(big as usize));
    if !big.is_null() {
        ICONS.with_borrow_mut(|m| {
            if m.len() >= 256 { m.retain(|_, v| Arc::strong_count(v) > 1); }
            m.insert(key, icon.clone());
        });
    }
    icon
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mentions(data: &[u8], stem: &str) -> bool {
        worker::programs(data).iter().any(|name| name == stem)
    }

    #[test]
    fn an_exe_is_found_whatever_the_case_of_its_letters() {
        let file = |name: &str| -> Vec<u8> { [7u8].into_iter().chain(format!(r"C:\Apps\{name}.exe").encode_utf16().flat_map(u16::to_le_bytes)).collect() };
        assert!(mentions(&file("Яндекс"), "яндекс") && mentions(&file("ÉDITEUR"), "éditeur"));
        assert!(mentions(&file("Telegram"), "telegram") && mentions(b"C:\\TELEGRAM.EXE", "telegram"));
        assert!(!mentions(&file("Яндекс"), "яндексы") && !mentions(&file("Telegram"), "яндекс") && !mentions(&[], "яндекс"));
    }

    #[test]
    fn variables_are_replaced_once() {
        let own = format!("WINRUST_EXPAND_{}", std::process::id());
        unsafe { std::env::set_var(&own, format!("a%{own}%")) };
        assert_eq!(expand(&format!("%{own}%\\x")), format!("a%{own}%\\x"));
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand(r"100% %no-such-winrust% %SystemRoot%\x"), format!(r"100% %no-such-winrust% {root}\x"));
        assert_eq!((expand("%%"), expand("")), ("%%".into(), String::new()));
    }

    fn le32(v: u32) -> [u8; 4] {
        v.to_le_bytes()
    }

    /// A Brave-like file: "Récemment fermés" with 2 links, Recent (known category), then 2 tasks.
    #[test]
    fn categories_are_walked() {
        let link = |d: &mut Vec<u8>| {
            let g = ShellLink; // a GUID's file layout: data1..3 little-endian, then data4
            d.extend_from_slice(&g.data1.to_le_bytes());
            d.extend_from_slice(&g.data2.to_le_bytes());
            d.extend_from_slice(&g.data3.to_le_bytes());
            d.extend_from_slice(&g.data4);
            d.extend_from_slice(&[0xAA; 10]); // the link's stream: 10 bytes here
        };
        let mut d = vec![];
        d.extend(le32(2));
        d.extend(le32(3));
        d.extend(le32(0));
        d.extend(le32(0));
        let name: Vec<u16> = "Récemment fermés".encode_utf16().collect();
        d.extend((name.len() as u16).to_le_bytes());
        name.iter().for_each(|c| d.extend(c.to_le_bytes()));
        d.extend(le32(2));
        link(&mut d);
        link(&mut d);
        d.extend(le32(FOOTER));
        d.extend(le32(1));
        d.extend(le32(1)); // Recent
        d.extend(le32(FOOTER));
        d.extend(le32(2));
        d.extend(le32(2));
        link(&mut d);
        link(&mut d);
        d.extend(le32(FOOTER));
        let mut n = 0;
        let g = walk(&d, |at| {
            assert_eq!(d[at], 0xAA);
            n += 1;
            Some((at + 10, Some(Item { title: format!("t{n}"), target: "x.exe".into(), args: String::new(), icon: Arc::new(MenuIcon(0)) })))
        })
        .unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name.as_deref(), Some("Récemment fermés"));
        assert_eq!(g[0].items.len(), 2);
        assert_eq!(g[1].name, None);
        assert_eq!(g[1].items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["t3", "t4"]);
    }

    #[test]
    fn other_files_are_refused() {
        assert!(walk(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], |_| None).is_none());
        assert!(mentions("C:\\X\\Brave.EXE".as_bytes(), "brave"));
        assert!(!mentions(b"chrome", "brave"));
        assert!(mentions(&"C:\\X\\BRAVE.exe".encode_utf16().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>(), "brave"));
        assert!(!mentions(b"brav", "brave"));
        assert!(!mentions(b"anything", ""));
    }

    /// The jump list of the app in JUMP_EXE (a full path) on this machine, and how long reading it takes: run with
    /// --ignored --nocapture.
    #[test]
    #[ignore]
    fn real_jump_lists() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let exe = std::env::var("JUMP_EXE").unwrap_or_else(|_| r"C:\Windows\explorer.exe".into());
        let t = std::time::Instant::now();
        let groups = for_exe(&exe);
        println!("{} groups in {:?}", groups.len(), t.elapsed());
        let t = std::time::Instant::now();
        let again = for_exe(&exe).len();
        println!("again, nothing changed: {again} groups in {:?}", t.elapsed());
        for g in groups {
            println!("[{}]", g.name.as_deref().unwrap_or("tasks"));
            for i in g.items {
                println!("  {} | {} {} | icon {:?}", i.title, i.target, i.args, i.icon);
            }
        }
    }
}
