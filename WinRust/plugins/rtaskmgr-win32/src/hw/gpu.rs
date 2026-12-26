use std::ptr::null_mut;
use winapi::um::libloaderapi::{FreeLibrary, GetProcAddress, LoadLibraryExW};
use super::wide;

const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;

// ======================= GPU: реестр и NVML =======================
#[derive(Clone, Default, Debug)]
pub struct GpuReg {
    pub driver_version: String,
    pub driver_date: String,
    pub vram: u64, // выделенная память, байт
}

/// `npu`: the device is of the class ComputeAccelerator, not Display.
pub fn gpu_registry(name: &str, npu: bool) -> GpuReg {
    use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE};
    let class = if npu { r"SYSTEM\CurrentControlSet\Control\Class\{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}" } else { r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}" };
    let get_str = |sub: &str, val: &str| -> Option<String> {
        let (s, v) = (wide(sub), wide(val));
        let mut buf = vec![0u16; 256];
        let mut size = (buf.len() * 2) as u32;
        let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, s.as_ptr(), v.as_ptr(), 0x2, null_mut(), buf.as_mut_ptr() as *mut _, &mut size) };
        (rc == 0).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
    };
    // every adapter the PC has had keeps its number: the one in use can be far from 0000
    for i in 0..64 {
        let sub = format!(r"{class}\{i:04}");
        if get_str(&sub, "DriverDesc").as_deref() == Some(name) {
            let (s, v) = (wide(&sub), wide("HardwareInformation.qwMemorySize"));
            let (mut q, mut size) = (0u64, 8u32);
            let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, s.as_ptr(), v.as_ptr(), 0xFFFF /*RRF_RT_ANY: у NVIDIA значение хранится как бинарное, у других — как QWORD*/, null_mut(), &mut q as *mut u64 as *mut _, &mut size) };
            return GpuReg { driver_version: get_str(&sub, "DriverVersion").unwrap_or_default(), driver_date: get_str(&sub, "DriverDate").unwrap_or_default(), vram: if rc == 0 { q } else { 0 } };
        }
    }
    GpuReg::default()
}

/// NVML (драйвер NVIDIA): температура и память видеокарты. Подгружается динамически; без NVIDIA — None.
pub struct Nvml {
    lib: usize,
    device: usize,
    get_temp: unsafe extern "C" fn(usize, u32, *mut u32) -> i32,
    shutdown: Option<unsafe extern "C" fn() -> i32>,
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            if let Some(s) = self.shutdown {
                s();
            }
            if self.lib != 0 {
                FreeLibrary(self.lib as winapi::shared::minwindef::HMODULE);
            }
        }
    }
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

impl Nvml {
    pub fn new() -> Option<Nvml> {
        unsafe {
            // System32 only: we run elevated, and without an NVIDIA driver a bare name is looked for in every folder of the user's PATH
            let mut lib = LoadLibraryExW(wide("nvml.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                lib = LoadLibraryExW(wide(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll").as_ptr(), null_mut(), 0);
            }
            if lib.is_null() {
                return None;
            }
            let sym = |n: &str| GetProcAddress(lib, format!("{n}\0").as_ptr() as *const i8);
            let (init, by_index, temp, shutdown_sym) = (
                sym("nvmlInit_v2"),
                sym("nvmlDeviceGetHandleByIndex_v2"),
                sym("nvmlDeviceGetTemperature"),
                sym("nvmlShutdown"),
            );
            if init.is_null() || by_index.is_null() || temp.is_null() {
                FreeLibrary(lib);
                return None;
            }
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(init);
            let by_index: unsafe extern "C" fn(u32, *mut usize) -> i32 = std::mem::transmute(by_index);
            let shutdown: Option<unsafe extern "C" fn() -> i32> = (!shutdown_sym.is_null()).then(|| std::mem::transmute(shutdown_sym));
            if init() != 0 {
                FreeLibrary(lib);
                return None;
            }
            let mut device = 0usize;
            if by_index(0, &mut device) != 0 {
                if let Some(s) = shutdown {
                    s();
                }
                FreeLibrary(lib);
                return None;
            }
            Some(Nvml {
                lib: lib as usize,
                device,
                get_temp: std::mem::transmute::<winapi::shared::minwindef::FARPROC, unsafe extern "C" fn(usize, u32, *mut u32) -> i32>(temp),
                shutdown,
            })
        }
    }

    /// Температура ядра GPU, °C.
    pub fn temp(&self) -> Option<u32> {
        let mut t = 0u32;
        (unsafe { (self.get_temp)(self.device, 0 /*NVML_TEMPERATURE_GPU*/, &mut t) } == 0).then_some(t)
    }
}

#[allow(dead_code)]
fn _size_check() -> usize {
    std::mem::size_of::<NvmlMemory>()
}
