// Shared by rs and rs-launcher: drive discovery and the pipe client.
#![allow(dead_code)]
use windows_sys::Win32::{
    Foundation::GetLastError,
    Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW},
};

pub const DRIVE_FIXED: u32 = 3;

#[allow(unused_imports)] // each binary uses its own part
pub use winrust_common::search::{ask, drive_letters, pipe_name};

/// Volume file systems supported by rust-search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeFs {
    Ntfs,
    Refs,
}

/// Maps a Windows volume filesystem name (`GetVolumeInformationW`) to a supported backend.
pub fn parse_volume_fs(fs_name: &str) -> Option<VolumeFs> {
    let name = fs_name.trim_end_matches('\0');
    if name.eq_ignore_ascii_case("NTFS") {
        Some(VolumeFs::Ntfs)
    } else if name.eq_ignore_ascii_case("ReFS") {
        Some(VolumeFs::Refs)
    } else {
        None
    }
}

/// Fixed (non-removable, non-network) NTFS or ReFS volumes are auto-indexed.
pub fn classify_fixed_volume(drive_type: u32, fs_name: &str) -> Option<VolumeFs> {
    (drive_type == DRIVE_FIXED).then(|| parse_volume_fs(fs_name)).flatten()
}

/// Queries the filesystem type of `drive` (`Ok(None)` = mounted but unsupported, e.g. FAT32/exFAT).
pub fn volume_fs(drive: char) -> Result<Option<VolumeFs>, u32> {
    let root: Vec<u16> = format!("{drive}:\\").encode_utf16().chain([0]).collect();
    let mut fs = [0u16; 32];
    let ok = unsafe {
        let null = std::ptr::null_mut();
        GetVolumeInformationW(root.as_ptr(), null, 0, null as _, null as _, null as _, fs.as_mut_ptr(), fs.len() as u32)
    };
    if ok == 0 {
        return Err(unsafe { GetLastError() });
    }
    let len = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
    Ok(parse_volume_fs(&String::from_utf16_lossy(&fs[..len])))
}

/// Fixed (non-removable, non-network) drives formatted as NTFS or ReFS: the ones the service can index.
pub fn fixed_indexed_drives() -> Vec<char> {
    drive_letters()
        .into_iter()
        .filter(|&d| {
            let root: Vec<u16> = format!("{d}:\\").encode_utf16().chain([0]).collect();
            let mut fs = [0u16; 32];
            let (ty, ok) = unsafe {
                let ty = GetDriveTypeW(root.as_ptr());
                let null = std::ptr::null_mut();
                (ty, GetVolumeInformationW(root.as_ptr(), null, 0, null as _, null as _, null as _, fs.as_mut_ptr(), fs.len() as u32))
            };
            if ok == 0 {
                return false;
            }
            let len = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
            classify_fixed_volume(ty, &String::from_utf16_lossy(&fs[..len])).is_some()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_fs_classification_accepts_ntfs_and_refs_only() {
        assert_eq!(parse_volume_fs("NTFS"), Some(VolumeFs::Ntfs));
        assert_eq!(parse_volume_fs("ntfs\0\0"), Some(VolumeFs::Ntfs));
        assert_eq!(parse_volume_fs("ReFS"), Some(VolumeFs::Refs));
        assert_eq!(parse_volume_fs("refs"), Some(VolumeFs::Refs));
        assert_eq!(parse_volume_fs("REFS\0"), Some(VolumeFs::Refs));
        assert_eq!(parse_volume_fs("FAT32"), None);
        assert_eq!(parse_volume_fs("exFAT"), None);
        assert_eq!(parse_volume_fs(""), None);
    }

    #[test]
    fn fixed_volume_filter_requires_drive_fixed() {
        assert_eq!(classify_fixed_volume(DRIVE_FIXED, "NTFS"), Some(VolumeFs::Ntfs));
        assert_eq!(classify_fixed_volume(DRIVE_FIXED, "ReFS"), Some(VolumeFs::Refs));
        assert_eq!(classify_fixed_volume(DRIVE_FIXED, "refs"), Some(VolumeFs::Refs));
        assert_eq!(classify_fixed_volume(DRIVE_FIXED, "FAT32"), None);
        assert_eq!(classify_fixed_volume(DRIVE_FIXED, "exFAT"), None);
        for non_fixed in [0, 1, 2, 4, 5, 6] {
            assert_eq!(classify_fixed_volume(non_fixed, "NTFS"), None);
            assert_eq!(classify_fixed_volume(non_fixed, "ReFS"), None);
        }
    }
}
