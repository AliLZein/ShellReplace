use std::ptr::null_mut;
use super::wide;

// ---------- статические сведения о системе ----------
#[derive(Clone, Default)]
pub struct SysInfo {
    pub base_mhz: u32,
    pub sockets: u32,
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub virt: bool,
    pub core_kinds: Option<Vec<crate::hw::CoreKind>>,
    #[cfg_attr(not(test), allow(dead_code))] // only the tests read it
    pub gpu_name: String,
}

fn reg_string(sub: &str, name: &str) -> Option<String> {
    use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE};
    let (s, n) = (wide(sub), wide(name));
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, s.as_ptr(), n.as_ptr(), 0x2 /*RRF_RT_REG_SZ*/, null_mut(), buf.as_mut_ptr() as *mut _, &mut size) };
    (rc == 0).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

fn reg_dword(sub: &str, name: &str) -> Option<u32> {
    use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE};
    let (s, n) = (wide(sub), wide(name));
    let (mut v, mut size) = (0u32, 4u32);
    let rc = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, s.as_ptr(), n.as_ptr(), 0x10 /*RRF_RT_REG_DWORD*/, null_mut(), &mut v as *mut u32 as *mut _, &mut size) };
    (rc == 0).then_some(v)
}

/// Разбор записей GetLogicalProcessorInformation: (пакетов процессора, суммарный кэш L1/L2/L3 в байтах).
fn processor_info() -> (u32, [u64; 3]) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalProcessorInformation(buf: *mut u8, len: *mut u32) -> i32;
    }
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformation(null_mut(), &mut len) };
    if len == 0 {
        return (1, [0; 3]);
    }
    let mut buf = vec![0u8; len as usize];
    if unsafe { GetLogicalProcessorInformation(buf.as_mut_ptr(), &mut len) } == 0 {
        return (1, [0; 3]);
    }
    let (mut sockets, mut cache) = (0u32, [0u64; 3]);
    // SYSTEM_LOGICAL_PROCESSOR_INFORMATION на x64 — 32 байта: маска(8), тип(4)+выравнивание(4), union(16)
    for e in buf.as_chunks::<32>().0 {
        match u32::from_le_bytes([e[8], e[9], e[10], e[11]]) {
            3 => sockets += 1, // RelationProcessorPackage
            2 => {
                // RelationCache: Level(1) Assoc(1) LineSize(2) Size(4) Type(4)
                let (level, size) = (e[16], u32::from_le_bytes([e[20], e[21], e[22], e[23]]) as u64);
                if (1..=3).contains(&level) {
                    cache[level as usize - 1] += size;
                }
            }
            _ => {}
        }
    }
    (sockets.max(1), cache)
}

/// Номинальная (базовая) частота процессора, МГц — как показывает диспетчер задач.
fn base_mhz() -> u32 {
    #[link(name = "powrprof")]
    unsafe extern "system" {
        fn CallNtPowerInformation(level: i32, input: *const u8, in_len: u32, output: *mut u8, out_len: u32) -> i32;
    }
    // PROCESSOR_POWER_INFORMATION: Number, MaxMhz, CurrentMhz, MhzLimit, MaxIdleState, CurrentIdleState (по 4 байта) на каждый логический процессор
    let mut buf = vec![0u8; 24 * 64];
    let rc = unsafe { CallNtPowerInformation(11 /*ProcessorInformation*/, std::ptr::null(), 0, buf.as_mut_ptr(), buf.len() as u32) };
    if rc == 0 {
        let max = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
        if max > 0 {
            return max;
        }
    }
    reg_dword(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz").unwrap_or(0)
}

/// Работает ли Windows поверх гипервизора (Hyper-V, VBS): тогда флаг прошивки читается как 0.
#[cfg(target_arch = "x86_64")]
fn under_hypervisor() -> bool {
    (std::arch::x86_64::__cpuid(1).ecx >> 31) & 1 == 1 // CPUID.1:ECX[31]
}

/// ARM64 has no CPUID: the kernel reports the hypervisor's vendor id ("MsHyperV"), zeros when there is none.
#[cfg(not(target_arch = "x86_64"))]
fn under_hypervisor() -> bool {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    // SYSTEM_HYPERVISOR_DETAIL_INFORMATION: seven HV_DETAILS of 16 bytes; the first is max function (4), vendor (12).
    // The kernel accepts only the exact size.
    let mut d = [0u32; 28];
    let st = unsafe { NtQuerySystemInformation(0x9F /*SystemHypervisorDetailInformation*/, d.as_mut_ptr().cast(), size_of_val(&d) as u32, null_mut()) };
    st >= 0 && d[1..4].iter().any(|&v| v != 0)
}

pub fn static_info() -> SysInfo {
    let (sockets, cache) = processor_info();
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut gpus: Vec<String> = (0..8).filter_map(|i| reg_string(&format!(r"{class}\{i:04}"), "DriverDesc")).filter(|n| !n.to_lowercase().contains("basic")).collect();
    gpus.sort_by_key(|n| {
        let l = n.to_lowercase();
        !(l.contains("nvidia") || l.contains("radeon") || l.contains("geforce")) // дискретная видеокарта — первой
    });
    SysInfo {
        base_mhz: base_mhz(),
        sockets,
        l1: cache[0],
        l2: cache[1],
        l3: cache[2],
        // «Виртуализация включена»: прошивка разрешила её либо уже работает гипервизор
        virt: unsafe { winapi::um::processthreadsapi::IsProcessorFeaturePresent(21) } != 0 || under_hypervisor(),
        core_kinds: crate::hw::cpu_core_kinds(),
        gpu_name: gpus.into_iter().next().unwrap_or_default(),
    }
}

#[derive(Clone, Copy, Default)]
pub struct MemInfo {
    pub commit_total: u64,
    pub commit_limit: u64,
    pub cache: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
}

pub fn mem_info() -> MemInfo {
    use winapi::um::psapi::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
    let mut p: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetPerformanceInfo(&mut p, std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32) };
    if ok == 0 {
        return MemInfo::default();
    }
    let page = p.PageSize as u64;
    MemInfo {
        commit_total: p.CommitTotal as u64 * page,
        commit_limit: p.CommitLimit as u64 * page,
        cache: p.SystemCache as u64 * page,
        paged: p.KernelPaged as u64 * page,
        nonpaged: p.KernelNonpaged as u64 * page,
        processes: p.ProcessCount,
        threads: p.ThreadCount,
        handles: p.HandleCount,
    }
}

pub fn uptime_secs() -> u64 {
    unsafe { winapi::um::sysinfoapi::GetTickCount64() / 1000 }
}

