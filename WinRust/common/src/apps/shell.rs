use super::App;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{
    ACTIVATEOPTIONS, AO_NOERRORUI, AO_NONE, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder, IApplicationActivationManager, IEnumShellItems, IShellItem, IShellLinkW,
    KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellLink,
};
use windows::core::{Interface, PCWSTR};

// Shell objects belong to the thread that made them; the apartment is left on every return.
struct Apartment(bool);
impl Apartment {
    fn new() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() })
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// (display name, app id) of everything in the shell's Apps folder (what the Windows Start menu lists).
pub fn apps_folder() -> Vec<(String, String)> {
    let mut out = vec![];
    unsafe {
        let _com = Apartment::new();
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut items = [None];
            let mut got = 0u32;
            if en.Next(&mut items, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(it) = items[0].take() else { break };
            let name = |k: SIGDN| {
                it.GetDisplayName(k).ok().map(|p| {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                })
            };
            if let (Some(n), Some(id)) = (name(SIGDN_NORMALDISPLAY), name(SIGDN_PARENTRELATIVEPARSING)) {
                out.push((n, id));
            }
        }
    }
    out
}

/// The app ID of a Store process, empty for a desktop program or an inaccessible process.
pub fn proc_aumid(pid: u32) -> String {
    use windows_sys::Win32::{Foundation::CloseHandle, Storage::Packaging::Appx::GetApplicationUserModelId,
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION}};
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() { return String::new(); }
        let ok = GetApplicationUserModelId(p, &mut len, buf.as_mut_ptr()) == 0;
        CloseHandle(p);
        if !ok { return String::new(); }
    }
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

/// Starts a Store app by its app id through the activation manager. This works without Explorer as the shell, where
/// `shell:AppsFolder\<id>` handed to ShellExecute fails with "class not registered". false = it did not start.
pub fn activate(aumid: &str) -> bool {
    activate_with(aumid, "", AO_NONE).is_ok()
}

/// Sign-in has no caller to dismiss activation errors. Return the PID or HRESULT to the startup worker.
pub fn activate_startup(aumid: &str, args: &str) -> Result<u32, i32> {
    activate_with(aumid, args, AO_NOERRORUI)
}

fn activate_with(aumid: &str, args: &str, options: ACTIVATEOPTIONS) -> Result<u32, i32> {
    let id: Vec<u16> = aumid.encode_utf16().chain([0]).collect();
    let args: Vec<u16> = args.encode_utf16().chain([0]).collect();
    let params = if args.len() == 1 { PCWSTR::null() } else { PCWSTR(args.as_ptr()) };
    unsafe {
        let _com = Apartment::new();
        CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_ALL)
            .and_then(|m| m.ActivateApplication(PCWSTR(id.as_ptr()), params, options))
            .map_err(|e| e.code().0)
    }
}

/// The program file the Apps folder id of a desktop app names: the id is that path, often below a known folder
/// ("{6D809377-6AF0-444B-8957-A3773F02200E}\VideoLAN\VLC\vlc.exe" is in Program Files). None for Store apps.
pub fn program_path(id: &str) -> Option<String> {
    use windows::Win32::System::Com::CLSIDFromString;
    use windows::Win32::UI::Shell::SHGetKnownFolderPath;
    if id.get(1..3) == Some(r":\") {
        return Some(id.to_string());
    }
    let (guid, rest) = id.strip_prefix('{')?.split_once(r"}\")?;
    let g: Vec<u16> = format!("{{{guid}}}").encode_utf16().chain([0]).collect();
    unsafe {
        let folder = CLSIDFromString(PCWSTR(g.as_ptr())).ok()?;
        let p = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None).ok()?;
        let base = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        Some(format!(r"{}\{rest}", base?))
    }
}

/// The .lnk files of the Start Menu programs folders, the machine's and the user's.
fn start_menu_shortcuts() -> Vec<String> {
    fn walk(dir: &std::path::Path, depth: u8, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if depth < 4 && e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&p, depth + 1, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    let mut out = vec![];
    for b in super::start_menu_bases() {
        walk(&b.join(r"Microsoft\Windows\Start Menu\Programs"), 0, &mut out);
    }
    out
}

/// The file a shortcut opens, as written in it: nothing is searched for. None when it names no file.
fn shortcut_file(lnk: &str) -> Option<String> {
    let path: Vec<u16> = lnk.encode_utf16().chain([0]).collect();
    let mut b = [0u16; 520];
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(PCWSTR(path.as_ptr()), STGM_READ).ok()?;
        link.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
    }
    let file = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?]);
    (!file.is_empty()).then_some(file)
}

/// The Start Menu shortcuts [`load`] left out, lower case: the file search still finds them.
static GONE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes the shortcuts of uninstalled programs out of the rows the file search `found`.
pub fn drop_gone(found: &mut Vec<String>) {
    let gone = GONE.lock().unwrap();
    if !gone.is_empty() {
        found.retain(|p| !gone.contains(&p.to_lowercase()));
    }
}

/// The apps worth searching for: the Start Menu shortcuts and the Apps folder (Store apps), without the ones whose program
/// was uninstalled.
pub fn load() -> Vec<App> {
    let (gone, shortcuts): (Vec<_>, Vec<_>) = {
        let _com = Apartment::new();
        start_menu_shortcuts().into_iter().partition(|p| shortcut_file(p).is_some_and(|f| super::is_gone(&f)))
    };
    *GONE.lock().unwrap() = gone.iter().map(|p| p.to_lowercase()).collect();
    super::join(shortcuts, apps_folder().into_iter().filter(|(_, id)| !program_path(id).is_some_and(|f| super::is_gone(&f))))
}

static CACHE: Mutex<Option<(Instant, Arc<Vec<App>>)>> = Mutex::new(None);
static LOADING: AtomicBool = AtomicBool::new(false);

fn store(apps: Vec<App>) -> Arc<Vec<App>> {
    let apps = Arc::new(apps);
    *CACHE.lock().unwrap() = Some((Instant::now(), apps.clone()));
    apps
}

/// The apps read last, reading them now (a few hundred ms, so never on a window thread) when nothing was read yet.
pub fn catalog() -> Arc<Vec<App>> {
    if let Some((_, apps)) = CACHE.lock().unwrap().as_ref() {
        return apps.clone();
    }
    store(load())
}

/// Reads the apps again on a thread of its own when the last read is older than `age` (apps get installed and
/// removed while the program runs). Returns at once.
pub fn refresh_if_older(age: Duration) {
    let stale = CACHE.lock().unwrap().as_ref().is_none_or(|(at, _)| at.elapsed() >= age);
    if !stale || LOADING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().spawn(|| {
        store(load());
        LOADING.store(false, Ordering::Release);
    });
    if spawned.is_err() {
        LOADING.store(false, Ordering::Release);
    }
}

/// The display name of the app search row `row`, from the apps read last.
pub fn name_of(row: &str) -> Option<String> {
    CACHE.lock().unwrap().as_ref()?.1.iter().find(|a| a.row.eq_ignore_ascii_case(row)).map(|a| a.name.clone())
}
