//! Windows' desktop slideshow while Explorer is not the shell (#1934): its timer lives inside explorer.exe, so without it the
//! picture stood still. The pictures, the interval and the order are the ones chosen in Windows' Settings.

use super::*;
use std::{hash::{BuildHasher, RandomState}, time::{Duration, SystemTime, UNIX_EPOCH}};
use winrust_common::{files::name_key, reg, wallpaper};

const OPTIONS: &str = r"HKCU\Control Panel\Personalization\Desktop Slideshow";
/// Windows remembers when the picture changed (`LastTick`) only for intervals from five minutes up.
const KEPT: u64 = 300_000;
/// How often the settings are looked at again.
const LOOK: u64 = 60_000;

/// Runs for as long as the desktop does, away from the UI thread: the folder may be on a slow disk.
pub(super) fn start() {
    std::thread::spawn(|| {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let (mut changed, mut round) = (0, Vec::new());
        loop {
            let wait = turn(&mut changed, &mut round);
            std::thread::sleep(Duration::from_millis(wait.clamp(1000, LOOK)));
        }
    });
}

/// Changes the picture when it is time. Returns the milliseconds to the next look.
fn turn(changed: &mut u64, round: &mut Vec<PathBuf>) -> u64 {
    if !wallpaper::slideshow() { return LOOK; }
    let interval = u64::from(reg::get_dword(OPTIONS, "Interval").unwrap_or(1_800_000)).max(10_000);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    if interval >= KEPT {
        *changed = last_tick().max(*changed);
    } else if *changed == 0 {
        *changed = now;
    }
    let left = left(interval, *changed, now);
    if left > 0 { return left; }
    if winrust_common::settings::explorer_shell() { return LOOK; } // it moves the slideshow on itself
    let Some((folder, files)) = source() else { return LOOK };
    let current = wallpaper::stamp().0;
    if !ours(current.as_deref(), &folder) { return LOOK; }
    let list = if files.is_empty() { pictures(&folder) } else { files.into_iter().filter(|p| is_wallpaper_image(p)).collect() };
    let shuffle = reg::get_dword(OPTIONS, "Shuffle") == Some(1);
    let Some(p) = next(&list, current.as_deref(), shuffle, round, wallpaper::readable) else { return LOOK };
    if !wallpaper::set(&p.to_string_lossy()) { return LOOK; }
    *changed = now;
    if interval >= KEPT {
        let t = filetime(now);
        reg::set_dword(OPTIONS, "LastTickHigh", (t >> 32) as u32);
        reg::set_dword(OPTIONS, "LastTickLow", t as u32);
    }
    interval
}

/// Milliseconds since 1970 as a FILETIME (100 ns since 1601), and back.
fn filetime(ms: u64) -> u64 { (ms + 11_644_473_600_000) * 10_000 }
fn from_filetime(t: u64) -> u64 { (t / 10_000).saturating_sub(11_644_473_600_000) }

fn last_tick() -> u64 {
    let part = |name| reg::get_dword(OPTIONS, name).map_or(0, u64::from);
    from_filetime(part("LastTickHigh") << 32 | part("LastTickLow"))
}

/// Milliseconds until the picture changes; 0 = now, also when the clock was set back behind the last change.
fn left(interval: u64, changed: u64, now: u64) -> u64 {
    if changed > now { 0 } else { interval.saturating_sub(now - changed) }
}

/// Whether the picture on the desktop comes from the slideshow: one of its folder, or Explorer's own copy of it. Any other
/// was chosen since by the user or another program, and stays.
fn ours(current: Option<&Path>, folder: &Path) -> bool {
    current.is_none_or(|c| c.file_name().is_some_and(|n| n == "TranscodedWallpaper") || c.parent().is_some_and(|d| same(d, folder)))
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// The folder's own pictures in name order; like Windows, without subfolders and hidden files.
fn pictures(folder: &Path) -> Vec<PathBuf> {
    let hidden = |e: &fs::DirEntry| e.metadata().is_ok_and(|m| m.file_attributes() & 2 != 0);
    let mut v: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| !hidden(e)).map(|e| e.path()).filter(|p| is_wallpaper_image(p)).collect();
    v.sort_by_cached_key(|p| name_key(&p.file_name().unwrap_or_default().to_string_lossy()));
    v
}

/// The picture after `current`, passing over those that are not `readable`. Shuffled, `round` keeps the ones still to come, so
/// that each is shown once before any comes back.
fn next(list: &[PathBuf], current: Option<&Path>, shuffle: bool, round: &mut Vec<PathBuf>, readable: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let is_current = |p: &Path| current.is_some_and(|c| same(c, p));
    if !shuffle {
        let first = list.iter().position(|p| is_current(p)).map_or(0, |i| i + 1);
        return list.iter().cycle().skip(first).take(list.len()).find(|p| readable(p)).cloned();
    }
    for refill in [false, true] {
        if refill {
            let seed = RandomState::new();
            *round = list.iter().filter(|p| !is_current(p)).cloned().collect();
            round.sort_by_cached_key(|p| seed.hash_one(p));
        }
        while let Some(p) = round.pop() {
            if list.contains(&p) && !is_current(&p) && readable(&p) { return Some(p); }
        }
    }
    None
}

/// The slideshow's folder, and its files when single pictures were chosen (none = the whole folder).
fn source() -> Option<(PathBuf, Vec<PathBuf>)> {
    let ini = PathBuf::from(env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\slideshow.ini");
    let ini = String::from_utf8_lossy(&fs::read(ini).ok()?).into_owned();
    let (root, items) = lists(&ini)?;
    Some((path_of(&root)?, items.iter().filter_map(|i| path_of(i)).collect()))
}

/// The ID lists in slideshow.ini: `ImagesRootPIDL`, then `Item0`, `Item1`… joined to it (they are stored relative to it).
fn lists(ini: &str) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
    let value = |name: &str| ini.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).and_then(|(_, v)| id_list(v.trim()));
    let root = value("ImagesRootPIDL")?;
    let items = (0..).map_while(|i| value(&format!("Item{i}"))).map(|i| [&root[..root.len() - 2], &i[..]].concat()).collect();
    Some((root, items))
}

/// An ID list as Windows writes it to an .ini: its size in two bytes, then the list, in the Base64 alphabet but with the lowest
/// six bits first. None = damaged: the shell trusts the sizes inside, so they are checked here.
fn id_list(s: &str) -> Option<Vec<u8>> {
    let (mut bytes, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in s.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None };
        acc |= u32::from(v) << bits;
        bits += 6;
        if bits >= 8 {
            bytes.push(acc as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    let word = |b: &[u8], at: usize| b.get(at..at + 2).map(|w| usize::from(u16::from_le_bytes([w[0], w[1]])));
    let list = bytes.get(2..2 + word(&bytes, 0)?)?;
    let mut at = 0;
    loop {
        match word(list, at)? {
            0 => return Some(list[..at + 2].to_vec()),
            n if n < 2 => return None,
            n => at += n,
        }
    }
}

fn path_of(list: &[u8]) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{GPFIDL_DEFAULT, SHGetPathFromIDListEx};
    let mut b = [0u16; 1024];
    // SAFETY: `id_list` checked that the list ends inside the slice.
    if !unsafe { SHGetPathFromIDListEx(list.as_ptr().cast(), &mut b, GPFIDL_DEFAULT) }.as_bool() { return None; }
    let len = b.iter().position(|&c| c == 0).filter(|&n| n > 0)?;
    Some(PathBuf::from(String::from_utf16_lossy(&b[..len])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "This PC", then the drive C:.
    const DRIVE: &str = "vAAFA8BUg/E0gouOpBhoYjAArADMdmBAvMkOcBAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn files(names: &[&str]) -> Vec<PathBuf> { names.iter().map(|n| Path::new(r"C:\Pics").join(n)).collect() }

    #[test]
    fn reads_the_folder_windows_stored() {
        let list = id_list(DRIVE).unwrap();
        assert_eq!((list.len(), &list[..4], &list[20..26]), (47, &[0x14, 0, 0x1F, 0x50][..], &[0x19, 0, b'/', b'C', b':', b'\\'][..]));
        assert_eq!(path_of(&list), Some(PathBuf::from(r"C:\")));
        assert_eq!(lists(&format!("[Slideshow]\r\nImagesRootPIDL={DRIVE}\r\n")), Some((list, vec![])));
    }

    #[test]
    fn a_damaged_or_empty_file_is_no_slideshow() {
        assert_eq!(lists(""), None); // Windows empties the file when the slideshow ends
        for s in ["", "v", "!!!!", &DRIVE[..40], "EAw//DAA", "EAQAAAAA"] { assert_eq!(id_list(s), None, "{s}"); }
    }

    #[test]
    fn single_pictures_follow_the_folder() {
        // an item of four bytes: 04 00 'a' 'b', then the end
        let ini = format!("[Slideshow]\nImagesRootPIDL={DRIVE}\nItem0=GAABAEmYAAA\nItem2=GAABAEmYAAA\n");
        let (root, items) = lists(&ini).unwrap();
        assert_eq!(items, [[&root[..45], &[4, 0, b'a', b'b', 0, 0]].concat()]);
    }

    #[test]
    fn in_order_the_next_picture_comes_after_the_current_one() {
        let v = files(&["1.jpg", "2.jpg", "3.jpg"]);
        let go = |cur: Option<&str>| next(&v, cur.map(Path::new), false, &mut vec![], |p| !p.ends_with("2.jpg"));
        assert_eq!(go(None), Some(v[0].clone()));
        assert_eq!(go(Some(r"c:\pics\1.JPG")), Some(v[2].clone())); // 2 cannot be read
        assert_eq!(go(Some(r"C:\Pics\3.jpg")), Some(v[0].clone()));
        assert_eq!(next(&[], None, false, &mut vec![], |_| true), None);
    }

    #[test]
    fn shuffled_every_picture_comes_once_in_a_round() {
        let v = files(&["1.jpg", "2.jpg", "3.jpg", "4.jpg", "5.jpg"]);
        let (mut round, mut cur, mut seen) = (vec![], v[0].clone(), vec![]);
        for _ in 0..4 {
            cur = next(&v, Some(&cur), true, &mut round, |_| true).unwrap();
            seen.push(cur.clone());
        }
        seen.sort();
        assert_eq!(seen, v[1..]);
        assert_ne!(next(&v, Some(&cur), true, &mut round, |_| true), Some(cur));
        assert_eq!(next(&v, None, true, &mut vec![], |_| false), None);
    }

    #[test]
    fn a_picture_chosen_by_hand_stays() {
        let folder = Path::new(r"C:\Pics");
        assert!(ours(None, folder));
        assert!(ours(Some(Path::new(r"c:\pics\a.jpg")), folder));
        assert!(ours(Some(Path::new(r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper")), folder));
        assert!(!ours(Some(Path::new(r"C:\Other\a.jpg")), folder));
    }

    #[test]
    fn the_interval_counts_from_the_last_change() {
        assert_eq!(left(60_000, 1_000_000, 1_020_000), 40_000);
        assert_eq!(left(60_000, 1_000_000, 9_000_000), 0);
        assert_eq!(left(60_000, 2_000_000, 1_000_000), 0);
        assert_eq!(filetime(0), 116_444_736_000_000_000);
        assert_eq!((from_filetime(filetime(1_766_000_000_123)), from_filetime(0)), (1_766_000_000_123, 0));
    }
}
