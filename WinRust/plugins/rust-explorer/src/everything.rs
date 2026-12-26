//! Optional Everything SDK. Load only from the application directory, never the search path.
//! The SDK keeps query and result state globally, so copy results under a single lock.
use super::*;
use std::{os::windows::ffi::{OsStrExt, OsStringExt}, sync::{Mutex, OnceLock}};
use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR};

fn library() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = env::var_os("WINRUST_TEST_SDK") { return Some(path.into()); }
    let file = match env::consts::ARCH {
        "x86_64" => "Everything64.dll",
        "aarch64" => "EverythingARM64.dll",
        "x86" => "Everything32.dll",
        _ => return None,
    };
    Some(env::current_exe().ok()?.parent()?.join(file))
}

macro_rules! sdk {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Sdk { $($name: unsafe extern "system" fn($($ty),*) $(-> $ret)?,)* }
        impl Sdk {
            fn load() -> Option<Self> {
                let path = library()?;
                if !path.is_absolute() { return None; }
                let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
                // Kept loaded for the process lifetime, as long as these function pointers.
                unsafe {
                    let dll = LoadLibraryExW(name.as_ptr(), ptr::null_mut(),
                        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
                    if dll.is_null() { return None; }
                    Some(Self { $($name: std::mem::transmute::<unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn($($ty),*) $(-> $ret)?>(
                            GetProcAddress(dll, concat!(stringify!($name), "\0").as_ptr())?),)* })
                }
            }
        }
    };
}

sdk! {
    fn Everything_Reset();
    fn Everything_SetSearchW(query: *const u16);
    fn Everything_SetRequestFlags(flags: u32);
    fn Everything_SetSort(sort: u32);
    fn Everything_SetMax(n: u32);
    fn Everything_QueryW(wait: i32) -> i32;
    fn Everything_GetNumResults() -> u32;
    fn Everything_GetTotResults() -> u32;
    fn Everything_GetResultFullPathNameW(index: u32, buf: *mut u16, size: u32) -> u32;
    fn Everything_GetResultSize(index: u32, size: *mut i64) -> i32;
}

pub(super) struct Results {
    pub total: u32,
    pub items: Vec<(PathBuf, Option<u64>)>,
}

pub(super) fn query(q: &str, max: u32, sizes: bool, sort: u32) -> Option<Results> {
    static LIB: OnceLock<Option<Sdk>> = OnceLock::new();
    static LOCK: Mutex<()> = Mutex::new(());
    let sdk = LIB.get_or_init(Sdk::load).as_ref()?;
    let _guard = LOCK.lock().ok()?;
    // Keep the UTF-16 search alive until the SDK has finished copying its results.
    let search = w(q);
    let mut buf = vec![0u16; 32768];
    unsafe {
        (sdk.Everything_Reset)();
        (sdk.Everything_SetSearchW)(search.as_ptr());
        (sdk.Everything_SetRequestFlags)(if sizes { 0x13 } else { 3 }); // name + path, optional size
        (sdk.Everything_SetMax)(max);
        (sdk.Everything_SetSort)(sort);
        if (sdk.Everything_QueryW)(1) == 0 { return None; }
        let total = (sdk.Everything_GetTotResults)();
        let mut items = Vec::new();
        let count = (sdk.Everything_GetNumResults)();
        if count > max || count > total { return None; }
        for i in 0..count {
            let n = (sdk.Everything_GetResultFullPathNameW)(i, buf.as_mut_ptr(), buf.len() as u32) as usize;
            if n == 0 || n >= buf.len() - 1 { return None; }
            let mut size = -1;
            if sizes && (sdk.Everything_GetResultSize)(i, &mut size) == 0 { return None; }
            items.push((std::ffi::OsString::from_wide(&buf[..n]).into(), size.try_into().ok()));
        }
        Some(Results { total, items })
    }
}
