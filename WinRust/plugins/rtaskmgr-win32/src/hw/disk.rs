use std::ptr::null_mut;
use winapi::um::{
    fileapi::{CreateFileW, GetDiskFreeSpaceExW, OPEN_EXISTING},
    handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
    ioapiset::DeviceIoControl,
    winnt::{FILE_SHARE_READ, FILE_SHARE_WRITE},
};
use super::wide;

// ======================= диск =======================
#[derive(Clone, Default, Debug)]
pub struct DiskInfo {
    pub number: u32,
    pub model: String,
    pub kind: String, // SSD / HDD
    pub bus: String,  // NVMe / SATA / USB ...
    pub capacity: u64,
    pub formatted: u64,
}

/// Whether Windows has a page file on one of the volumes `letters` ("D: E:"): it can be on any of them, or nowhere.
pub fn has_page_file(letters: &str) -> bool {
    page_file_on(&winrust_common::reg::get_multi(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management", "ExistingPageFiles"), letters)
}

/// `files` as Windows lists them: `\??\D:\pagefile.sys`.
fn page_file_on(files: &[String], letters: &str) -> bool {
    files.iter().any(|f| letters.split_whitespace().any(|l| f.trim_start_matches(r"\??\").get(..l.len()).is_some_and(|d| d.eq_ignore_ascii_case(l))))
}

#[cfg(test)]
#[test]
fn page_file_is_found_on_its_own_disk() {
    let files = [r"\??\D:\pagefile.sys".to_string()];
    assert!(page_file_on(&files, "d: E:"));
    assert!(!page_file_on(&files, "C:"));
    assert!(!page_file_on(&files, ""));
    assert!(!page_file_on(&[], "C:"));
}

pub(super) fn open_device(path: &str) -> Option<winapi::um::winnt::HANDLE> {
    let h = unsafe { CreateFileW(wide(path).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null_mut(), OPEN_EXISTING, 0, null_mut()) };
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

pub(super) fn ioctl(h: winapi::um::winnt::HANDLE, code: u32, input: &[u8], out: &mut [u8]) -> bool {
    let mut ret = 0u32;
    unsafe { DeviceIoControl(h, code, input.as_ptr() as *mut _, input.len() as u32, out.as_mut_ptr() as *mut _, out.len() as u32, &mut ret, null_mut()) != 0 }
}

/// Queries the raw vendor + product model string for physical disk `number` via `IOCTL_STORAGE_QUERY_PROPERTY`.
pub(super) fn query_disk_model(number: u32) -> String {
    let Some(h) = open_device(&format!(r"\\.\PhysicalDrive{number}")) else { return String::new() };
    let q = [0u8; 12];
    let mut dev = vec![0u8; 1024];
    let ok = ioctl(h, 0x002D_1400 /*IOCTL_STORAGE_QUERY_PROPERTY*/, &q, &mut dev);
    unsafe { CloseHandle(h) };
    if !ok || dev.len() < 36 {
        return String::new();
    }
    let off = |o: usize| u32::from_le_bytes([dev[o], dev[o + 1], dev[o + 2], dev[o + 3]]);
    let (vendor, product) = (cstr_at(&dev, off(12)), cstr_at(&dev, off(16)));
    if vendor.is_empty() || product.to_lowercase().starts_with(&vendor.to_lowercase()) { product } else { format!("{vendor} {product}") }
}

fn cstr_at(buf: &[u8], off: u32) -> String {
    if off == 0 || off as usize >= buf.len() {
        return String::new();
    }
    let s = &buf[off as usize..];
    let n = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..n]).trim().to_string()
}

/// Размер форматированных томов по буквам вида «C: D:», байт.
pub fn volumes_total(letters: &str) -> u64 {
    use winapi::shared::ntdef::ULARGE_INTEGER;
    let mut sum = 0u64;
    for l in letters.split_whitespace() {
        unsafe {
            let (mut a, mut b, mut c): (ULARGE_INTEGER, ULARGE_INTEGER, ULARGE_INTEGER) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
            if GetDiskFreeSpaceExW(wide(&format!(r"{l}\")).as_ptr(), &mut a, &mut b, &mut c) != 0 {
                sum += *b.QuadPart();
            }
        }
    }
    sum
}


/// Сведения о системном диске (на котором лежит C:).
#[cfg(test)] // the app asks per disk number (disk_info_for); the hardware test checks C:
pub fn disk_info() -> DiskInfo {
    let mut number = 0;
    if let Some(v) = open_device(r"\\.\C:") {
        let mut out = [0u8; 64];
        if ioctl(v, 0x0056_0000 /*IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS*/, &[], &mut out) {
            number = u32::from_le_bytes([out[8], out[9], out[10], out[11]]);
        }
        unsafe { CloseHandle(v) };
    }
    disk_info_for(number)
}

/// Модель, тип (SSD/HDD), шина и ёмкость физического диска по его номеру.
pub fn disk_info_for(number: u32) -> DiskInfo {
    let formatted = super::drivepool::disk_formatted_bytes(number, &super::drivepool::enumerate_fixed_volumes());
    disk_info_for_formatted(number, Some(formatted))
}

/// Same as `disk_info_for`, reusing an already-discovered per-disk formatted byte count when available.
pub fn disk_info_for_formatted(number: u32, formatted: Option<u64>) -> DiskInfo {
    let mut d = DiskInfo { number, ..Default::default() };
    if let Some(h) = open_device(&format!(r"\\.\PhysicalDrive{}", d.number)) {
        // STORAGE_PROPERTY_QUERY { PropertyId, QueryType(0 = StandardQuery), 1 байт параметров }
        let query = |prop: u32| -> Vec<u8> {
            let mut q = [0u8; 12];
            q[..4].copy_from_slice(&prop.to_le_bytes());
            let mut out = vec![0u8; 1024];
            if ioctl(h, 0x002D_1400 /*IOCTL_STORAGE_QUERY_PROPERTY*/, &q, &mut out) { out } else { vec![] }
        };
        let dev = query(0); // StorageDeviceProperty
        if dev.len() >= 36 {
            let off = |o: usize| u32::from_le_bytes([dev[o], dev[o + 1], dev[o + 2], dev[o + 3]]);
            let (vendor, product) = (cstr_at(&dev, off(12)), cstr_at(&dev, off(16)));
            d.model = if vendor.is_empty() || product.to_lowercase().starts_with(&vendor.to_lowercase()) { product } else { format!("{vendor} {product}") };
            d.bus = match off(28) {
                17 => "NVMe",
                11 => "SATA",
                7 => "USB",
                8 => "RAID",
                3 => "ATA",
                1 => "SCSI",
                _ => "",
            }
            .into();
        }
        let seek = query(7); // StorageDeviceSeekPenaltyProperty
        if seek.len() >= 9 {
            d.kind = if seek[8] == 0 { "SSD" } else { "HDD" }.into();
        }
        // DISK_GEOMETRY_EX: 24 байта геометрии, затем DiskSize (i64) — размер диска без повышенных прав
        let mut geo = [0u8; 128];
        if ioctl(h, 0x0007_00A0 /*IOCTL_DISK_GET_DRIVE_GEOMETRY_EX*/, &[], &mut geo) {
            d.capacity = i64::from_le_bytes([geo[24], geo[25], geo[26], geo[27], geo[28], geo[29], geo[30], geo[31]]).max(0) as u64;
        }
        unsafe { CloseHandle(h) };
    }
    d.formatted = formatted.unwrap_or(0);
    d
}
