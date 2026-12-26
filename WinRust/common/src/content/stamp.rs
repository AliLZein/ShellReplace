//! File identity and change stamp for the content-search cache.
use std::{
    fs,
    mem::zeroed,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_FLAG_OPEN_NO_RECALL, FILE_ID_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
    },
    System::{
        IO::DeviceIoControl,
        Ioctl::{FSCTL_READ_FILE_USN_DATA, READ_FILE_USN_DATA, USN_RECORD_V2, USN_RECORD_V3},
    },
};

// 50 ms in 100 ns FILETIME ticks (> 3x the 15.625 ms Windows coarse clock tick): without an active
// USN journal, an in-place edit within the same tick can leave ChangeTime unchanged.
const RACY_TICKS: u64 = 500_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Stamp {
    pub last_write: u64,
    pub size: u64,
    pub change_time: u64,
    pub volume_serial: u64,
    pub file_id: [u8; 16],
    pub usn: u64, // > 0 when NTFS/ReFS USN journal is active; 0 when unavailable
}

impl Stamp {
    pub(super) fn is_valid(&self) -> bool {
        self.volume_serial != 0 && self.file_id != [0; 16] && self.change_time != 0
    }
}

pub(super) struct Probed {
    pub last_write: u64,
    pub stamp: Option<Stamp>,
}

/// Probes `path` once on an open handle (following symlinks, rejecting directories, oversized files,
/// and cloud-only placeholders). `stamp` is `None` if a reliable identity/change stamp cannot be read.
pub(super) fn probe(path: &str, max_size: u64, in_cloud: u32) -> Option<Probed> {
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL)
        .open(path)
        .ok()?;
    let m = file.metadata().ok()?;
    if !m.is_file() || m.len() > max_size || m.file_attributes() & in_cloud != 0 {
        return None;
    }
    let last_write = m.last_write_time();
    let stamp = read_stamp(file.as_raw_handle(), last_write, m.len());
    Some(Probed { last_write, stamp })
}

fn read_stamp(handle: *mut core::ffi::c_void, last_write: u64, size: u64) -> Option<Stamp> {
    let mut id: FILE_ID_INFO = unsafe { zeroed() };
    let ok = unsafe {
        GetFileInformationByHandleEx(handle, FileIdInfo, (&raw mut id).cast(), size_of::<FILE_ID_INFO>() as u32)
    };
    if ok == 0 {
        return None;
    }
    let mut basic: FILE_BASIC_INFO = unsafe { zeroed() };
    let ok = unsafe {
        GetFileInformationByHandleEx(handle, FileBasicInfo, (&raw mut basic).cast(), size_of::<FILE_BASIC_INFO>() as u32)
    };
    if ok == 0 || basic.ChangeTime <= 0 || basic.LastWriteTime <= 0 || basic.LastWriteTime as u64 != last_write {
        return None;
    }
    let usn = read_usn(handle);
    build_stamp(last_write, size, basic.ChangeTime as u64, id.VolumeSerialNumber, id.FileId.Identifier, usn, now_filetime())
}

fn read_usn(handle: *mut core::ffi::c_void) -> u64 {
    let req = READ_FILE_USN_DATA { MinMajorVersion: 2, MaxMajorVersion: 3 };
    let mut buf = [0u64; 128];
    let mut n = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_READ_FILE_USN_DATA,
            (&raw const req).cast(),
            size_of::<READ_FILE_USN_DATA>() as u32,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut n,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return 0;
    }
    let len = (n as usize).min(size_of_val(&buf));
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
    usn_from_record(bytes)
}

fn build_stamp(
    last_write: u64,
    size: u64,
    change_time: u64,
    volume_serial: u64,
    file_id: [u8; 16],
    usn: u64,
    now_ft: u64,
) -> Option<Stamp> {
    let stamp = Stamp { last_write, size, change_time, volume_serial, file_id, usn };
    if !stamp.is_valid() {
        return None;
    }
    if usn == 0 && now_ft < change_time.saturating_add(RACY_TICKS) {
        return None;
    }
    Some(stamp)
}

fn usn_from_record(buf: &[u8]) -> u64 {
    if buf.len() < 8 {
        return 0;
    }
    let major = u16::from_le_bytes([buf[4], buf[5]]);
    let usn = if major == 2 && buf.len() >= size_of::<USN_RECORD_V2>() {
        unsafe { ptr::read_unaligned(buf.as_ptr().cast::<USN_RECORD_V2>()) }.Usn
    } else if major == 3 && buf.len() >= size_of::<USN_RECORD_V3>() {
        unsafe { ptr::read_unaligned(buf.as_ptr().cast::<USN_RECORD_V3>()) }.Usn
    } else {
        return 0;
    };
    if usn > 0 { usn as u64 } else { 0 }
}

fn now_filetime() -> u64 {
    const WINDOWS_EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let Ok(d) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return 0;
    };
    d.as_secs()
        .saturating_add(WINDOWS_EPOCH_DIFF_SECS)
        .saturating_mul(10_000_000)
        .saturating_add(u64::from(d.subsec_nanos() / 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_stamp_enforces_identity_and_racy_window() {
        let id = [1u8; 16];
        let ct = 10_000_000;
        // Active USN bypasses the non-USN racy window.
        let with_usn = build_stamp(1, 2, ct, 99, id, 42, ct).unwrap();
        assert_eq!(with_usn.usn, 42);
        assert!(build_stamp(1, 2, ct, 99, id, 42, ct - 1).is_some());
        // Settled non-USN succeeds at and beyond the boundary.
        assert!(build_stamp(1, 2, ct, 99, id, 0, ct + RACY_TICKS).is_some());
        assert!(build_stamp(1, 2, ct, 99, id, 0, ct + RACY_TICKS + 1).is_some());
        // Racily-fresh non-USN and backwards clock skew are rejected.
        assert_eq!(build_stamp(1, 2, ct, 99, id, 0, ct + RACY_TICKS - 1), None);
        assert_eq!(build_stamp(1, 2, ct, 99, id, 0, ct), None);
        assert_eq!(build_stamp(1, 2, ct, 99, id, 0, ct - 1), None);
        assert_eq!(build_stamp(1, 2, ct, 99, id, 0, 0), None);
        // Zero identity or change_time is always rejected.
        assert_eq!(build_stamp(1, 2, ct, 0, id, 42, ct + RACY_TICKS), None);
        assert_eq!(build_stamp(1, 2, ct, 99, [0; 16], 42, ct + RACY_TICKS), None);
        assert_eq!(build_stamp(1, 2, 0, 99, id, 42, ct + RACY_TICKS), None);
    }

    #[test]
    fn usn_from_record_parses_v2_v3_and_rejects_invalid() {
        let make_v2 = |major: u16, usn: i64| {
            let mut rec: USN_RECORD_V2 = unsafe { zeroed() };
            rec.RecordLength = size_of::<USN_RECORD_V2>() as u32;
            rec.MajorVersion = major;
            rec.Usn = usn;
            let mut buf = vec![0u8; size_of::<USN_RECORD_V2>()];
            unsafe { ptr::copy_nonoverlapping((&raw const rec).cast::<u8>(), buf.as_mut_ptr(), buf.len()) };
            buf
        };
        let make_v3 = |major: u16, usn: i64| {
            let mut rec: USN_RECORD_V3 = unsafe { zeroed() };
            rec.RecordLength = size_of::<USN_RECORD_V3>() as u32;
            rec.MajorVersion = major;
            rec.Usn = usn;
            let mut buf = vec![0u8; size_of::<USN_RECORD_V3>()];
            unsafe { ptr::copy_nonoverlapping((&raw const rec).cast::<u8>(), buf.as_mut_ptr(), buf.len()) };
            buf
        };

        let v2 = make_v2(2, 123_456_789);
        assert_eq!(usn_from_record(&v2), 123_456_789);
        assert_eq!(usn_from_record(&v2[..v2.len() - 1]), 0);

        let v3 = make_v3(3, 987_654_321);
        assert_eq!(usn_from_record(&v3), 987_654_321);
        assert_eq!(usn_from_record(&v3[..v3.len() - 1]), 0);

        assert_eq!(usn_from_record(&[]), 0);
        assert_eq!(usn_from_record(&[0; 7]), 0);
        assert_eq!(usn_from_record(&make_v2(2, 0)), 0);
        assert_eq!(usn_from_record(&make_v2(2, -1)), 0);
        assert_eq!(usn_from_record(&make_v3(3, i64::MIN)), 0);
        assert_eq!(usn_from_record(&make_v2(1, 55)), 0);
        assert_eq!(usn_from_record(&make_v3(4, 55)), 0);
    }
}
