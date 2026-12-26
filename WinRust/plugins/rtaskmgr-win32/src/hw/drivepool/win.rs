//! Win32 fixed-volume enumeration and slow-cadence StableBit DrivePool discovery.
use std::{collections::{HashMap, HashSet}, ptr::null_mut};
use winapi::{
    shared::{ntdef::ULARGE_INTEGER, winerror::ERROR_MORE_DATA},
    um::{
        fileapi::{FindClose, FindFirstFileW, FindFirstVolumeW, FindNextFileW, FindNextVolumeW, FindVolumeClose, GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW, GetVolumePathNamesForVolumeNameW},
        handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
        minwinbase::WIN32_FIND_DATAW,
        winbase::DRIVE_FIXED,
        winnt::FILE_ATTRIBUTE_DIRECTORY,
    },
};
use super::{
    DiscoveredMember, DiscoveredPool, DiskExtent, PoolTopology, StorageTopology, VolumeSummary,
    assign_pool_members, disk_formatted_bytes, is_ignored_dir, is_pool_disk, is_pool_fs, is_poolpart_name,
    parse_disk_extents, parse_volume_letters, pool_display_model,
};
use crate::hw::{disk::{ioctl, open_device, query_disk_model}, wide};

const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

fn volume_letters(guid_path: &str) -> Vec<String> {
    let w = wide(guid_path);
    let mut buf = vec![0u16; 512];
    let mut needed = 0u32;
    let ok = unsafe { GetVolumePathNamesForVolumeNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, &mut needed) != 0 };
    if ok {
        return parse_volume_letters(&buf);
    }
    if unsafe { winapi::um::errhandlingapi::GetLastError() } == ERROR_MORE_DATA && needed > 0 {
        buf.resize(needed as usize, 0);
        if unsafe { GetVolumePathNamesForVolumeNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, &mut needed) != 0 } {
            return parse_volume_letters(&buf);
        }
    }
    vec![]
}

fn volume_space(guid_path: &str) -> (u64, u64) {
    unsafe {
        let (mut avail, mut total, mut free): (ULARGE_INTEGER, ULARGE_INTEGER, ULARGE_INTEGER) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
        if GetDiskFreeSpaceExW(wide(guid_path).as_ptr(), &mut avail, &mut total, &mut free) != 0 {
            return (*total.QuadPart(), *free.QuadPart());
        }
    }
    (0, 0)
}

fn volume_fs_name(guid_path: &str) -> String {
    let mut fs = [0u16; 64];
    let ok = unsafe { GetVolumeInformationW(wide(guid_path).as_ptr(), null_mut(), 0, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), fs.len() as u32) != 0 };
    if !ok {
        return String::new();
    }
    let len = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
    String::from_utf16_lossy(&fs[..len])
}

fn volume_extents(guid_path: &str) -> Vec<DiskExtent> {
    let dev = guid_path.trim_end_matches('\\');
    let Some(h) = open_device(dev) else { return vec![] };
    let mut out = [0u8; 1024];
    let ok = ioctl(h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut out);
    unsafe { CloseHandle(h) };
    if ok { parse_disk_extents(&out) } else { vec![] }
}

/// Lists direct child directory names under `dir_with_bs` (non-recursive).
fn list_subdirs(dir_with_bs: &str) -> Vec<String> {
    let mut out = Vec::new();
    let pattern = wide(&format!("{dir_with_bs}*"));
    let mut fd: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let h = unsafe { FindFirstFileW(pattern.as_ptr(), &mut fd) };
    if h == INVALID_HANDLE_VALUE {
        return out;
    }
    loop {
        if fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            let len = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
            let name = String::from_utf16_lossy(&fd.cFileName[..len]);
            if name != "." && name != ".." {
                out.push(name);
            }
        }
        if unsafe { FindNextFileW(h, &mut fd) } == 0 {
            break;
        }
    }
    unsafe { FindClose(h) };
    out
}

/// Enumerates all fixed volumes (`DRIVE_FIXED`), including letterless GUID volumes.
pub fn enumerate_fixed_volumes() -> Vec<VolumeSummary> {
    let mut vols = Vec::new();
    let mut buf = [0u16; 260];
    let h = unsafe { FindFirstVolumeW(buf.as_mut_ptr(), buf.len() as u32) };
    if h == INVALID_HANDLE_VALUE {
        return vols;
    }
    loop {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let guid_path = String::from_utf16_lossy(&buf[..len]);
        if unsafe { GetDriveTypeW(buf.as_ptr()) } == DRIVE_FIXED {
            let letters = volume_letters(&guid_path);
            let (total_bytes, free_bytes) = volume_space(&guid_path);
            let fs_name = volume_fs_name(&guid_path);
            let extents = volume_extents(&guid_path);
            vols.push(VolumeSummary { guid_path, letters, fs_name, total_bytes, free_bytes, extents });
        }
        if unsafe { FindNextVolumeW(h, buf.as_mut_ptr(), buf.len() as u32) } == 0 {
            break;
        }
    }
    unsafe { FindVolumeClose(h) };
    vols
}

/// Discovers per-disk formatted capacities and any StableBit DrivePool pools + member disks.
/// Performs zero `PoolPart.*` directory scans when no DrivePool pool disk/volume exists.
pub fn discover_topology() -> StorageTopology {
    let volumes = enumerate_fixed_volumes();
    let mut disk_nums: Vec<u32> = volumes.iter().flat_map(|v| v.extents.iter().map(|e| e.disk_number)).collect();
    disk_nums.sort_unstable();
    disk_nums.dedup();
    let formatted_by_disk: HashMap<u32, u64> = disk_nums.iter().map(|&n| (n, disk_formatted_bytes(n, &volumes))).collect();

    let models: HashMap<u32, String> = disk_nums.iter().map(|&n| (n, query_disk_model(n))).collect();
    let mut pool_vol_indices = Vec::new();
    let mut discovered_pools = Vec::new();
    for (idx, v) in volumes.iter().enumerate() {
        let pool_ext = v.extents.iter().find(|e| models.get(&e.disk_number).is_some_and(|m| is_pool_disk(m)));
        if pool_ext.is_some() || is_pool_fs(&v.fs_name) {
            let disk_number = pool_ext.map(|e| e.disk_number).or_else(|| v.extents.first().map(|e| e.disk_number));
            let raw_model = disk_number.and_then(|n| models.get(&n)).map_or("", String::as_str);
            pool_vol_indices.push(idx);
            discovered_pools.push(DiscoveredPool {
                disk_number,
                model: pool_display_model(raw_model),
                letters: v.letters.join(" "),
                capacity: v.total_bytes,
                free: v.free_bytes,
                root_dirs: vec![],
            });
        }
    }
    if discovered_pools.is_empty() {
        return StorageTopology { formatted_by_disk, pools: vec![] };
    }

    let multi_pool = discovered_pools.len() > 1;
    if multi_pool {
        for (p, &v_idx) in discovered_pools.iter_mut().zip(&pool_vol_indices) {
            p.root_dirs = list_subdirs(&volumes[v_idx].guid_path).into_iter().filter(|d| !is_ignored_dir(d)).collect();
        }
    }

    let lettered_disks: HashSet<u32> = volumes
        .iter()
        .enumerate()
        .filter(|(i, v)| !pool_vol_indices.contains(i) && !v.letters.is_empty())
        .flat_map(|(_, v)| v.extents.iter().map(|e| e.disk_number))
        .collect();

    let mut members = Vec::new();
    for (idx, v) in volumes.iter().enumerate() {
        if pool_vol_indices.contains(&idx) || v.extents.is_empty() {
            continue;
        }
        let mut vol_disks: Vec<u32> = v.extents.iter().map(|e| e.disk_number).collect();
        vol_disks.sort_unstable();
        vol_disks.dedup();
        for dir in list_subdirs(&v.guid_path) {
            if !is_poolpart_name(&dir) {
                continue;
            }
            let poolpart_dirs = if multi_pool {
                list_subdirs(&format!("{}{dir}\\", v.guid_path)).into_iter().filter(|d| !is_ignored_dir(d)).collect()
            } else {
                vec![]
            };
            for &disk_number in &vol_disks {
                members.push(DiscoveredMember {
                    disk_number,
                    poolpart_dirs: poolpart_dirs.clone(),
                    has_own_letter: lettered_disks.contains(&disk_number),
                });
            }
        }
    }

    let assigned = assign_pool_members(&discovered_pools, &members);
    let mut pools: Vec<PoolTopology> = discovered_pools
        .into_iter()
        .zip(assigned)
        .map(|(p, members)| PoolTopology { disk_number: p.disk_number, model: p.model, letters: p.letters, capacity: p.capacity, free: p.free, members })
        .collect();
    pools.sort_by(|a, b| a.letters.cmp(&b.letters).then_with(|| a.disk_number.cmp(&b.disk_number)));
    StorageTopology { formatted_by_disk, pools }
}
