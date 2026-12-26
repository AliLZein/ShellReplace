//! Some Vulkan drivers crash while Oxid's glass is drawn (an old Intel igvk64.dll, #1727). A crash in a driver ends the
//! program, and again at the next start. So the driver's file is written down as the program goes, and as long as that
//! file is there the glass is drawn without Vulkan. A new driver has a file of its own: Vulkan gets another try.
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::PathBuf, ptr::{null, null_mut}, sync::OnceLock};
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, WriteFile};
use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW, GetProcAddress};

static NOTE: OnceLock<Vec<u16>> = OnceLock::new(); // the note's path, made in advance: a crashed program must not allocate

/// A Vulkan driver that is still installed crashed one of our programs: draw without Vulkan. From here on this program
/// is watched for such a crash too. Reads a file; call it before the GPU is started.
pub fn crashed() -> bool {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return false };
    let dir = PathBuf::from(base).join("WinRust");
    let _ = std::fs::create_dir_all(&dir);
    let note = dir.join("vulkan-crash.txt");
    if NOTE.set(note.as_os_str().encode_wide().chain([0]).collect()).is_ok() {
        unsafe { SetUnhandledExceptionFilter(Some(on_crash)) };
    }
    std::fs::read(note).ok().and_then(|b| driver_in(&b)).is_some_and(|f| f.exists())
}

/// The driver a note names: its path in UTF-16.
fn driver_in(note: &[u8]) -> Option<PathBuf> {
    let units: Vec<u16> = note.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16(&units).ok().filter(|s| !s.is_empty()).map(PathBuf::from)
}

unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
    unsafe {
        let mut file = [0u16; 1024];
        let len = driver_at((*(*info).ExceptionRecord).ExceptionAddress, &mut file);
        if let (Some(note), 1..) = (NOTE.get(), len) {
            let h = CreateFileW(note.as_ptr(), GENERIC_WRITE, 0, null(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, null_mut());
            if h != INVALID_HANDLE_VALUE {
                WriteFile(h, file.as_ptr().cast(), len * 2, &mut 0, null_mut());
                CloseHandle(h);
            }
        }
    }
    EXCEPTION_CONTINUE_SEARCH // Windows reports the crash and ends the program as ever
}

/// Puts the path of the Vulkan driver that `address` lies in into `file`, and says how long it is: 0 for any other code.
unsafe fn driver_at(address: *const c_void, file: &mut [u16]) -> u32 {
    unsafe {
        let mut module = null_mut();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        // every Vulkan driver exports this one for the loader (vulkan-1.dll)
        if GetModuleHandleExW(flags, address.cast(), &mut module) == 0 || GetProcAddress(module, c"vk_icdGetInstanceProcAddr".as_ptr().cast()).is_none() {
            return 0;
        }
        let len = GetModuleFileNameW(module, file.as_mut_ptr(), file.len() as u32);
        if len as usize >= file.len() { 0 } else { len } // cut off: no path to look for later
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_names_the_driver() {
        let path = r"C:\Windows\System32\DriverStore\FileRepository\iigd_dch.inf_amd64_59944c5032d36b90\igvk64.dll";
        let note: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(driver_in(&note), Some(PathBuf::from(path)));
        assert_eq!(driver_in(b""), None);
        assert_eq!(driver_in(&[0x00, 0xD8]), None, "half a character");
    }

    #[test]
    fn only_a_vulkan_driver_counts() {
        let mut file = [0u16; 1024];
        assert_eq!(unsafe { driver_at(driver_in as *const c_void, &mut file) }, 0, "our own code");
        assert_eq!(unsafe { driver_at(GetModuleHandleExW as *const c_void, &mut file) }, 0, "Windows' code");
        assert_eq!(unsafe { driver_at(null(), &mut file) }, 0, "no code at all");
    }
}
