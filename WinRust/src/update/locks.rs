use crate::*;


/// Process-wide lock so overlapping manual, scheduled and stage-2 apply runs never race on staging files or plugins.txt.
pub(super) struct UpdateLock(HANDLE);

impl UpdateLock {
    pub(super) fn acquire() -> Option<Self> {
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let name = wide(r"Global\WinRust-AutoUpdate");
        let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Self(handle)),
            _ => {
                unsafe { CloseHandle(handle) };
                None
            }
        }
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::ReleaseMutex;
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}
