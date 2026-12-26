//! Pure StableBit DrivePool detection predicates, Win32 buffer parsers, per-disk formatted math, and member attribution.
use std::collections::{HashMap, HashSet};

mod win;
pub use win::{discover_topology, enumerate_fixed_volumes};

const IGNORED_DIRS: [&str; 3] = ["$recycle.bin", "system volume information", ".covefs"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskExtent {
    pub disk_number: u32,
    pub length: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VolumeSummary {
    pub guid_path: String,
    pub letters: Vec<String>,
    pub fs_name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub extents: Vec<DiskExtent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoveredPool {
    pub disk_number: Option<u32>,
    pub model: String,
    pub letters: String,
    pub capacity: u64,
    pub free: u64,
    pub root_dirs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoveredMember {
    pub disk_number: u32,
    pub poolpart_dirs: Vec<String>,
    pub has_own_letter: bool,
}

/// Cached DrivePool pool topology refreshed on the slow hardware cadence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolTopology {
    pub disk_number: Option<u32>,
    pub model: String,
    pub letters: String,
    pub capacity: u64,
    pub free: u64,
    pub members: Vec<u32>,
}

/// Slow-cadence snapshot of per-disk formatted capacities and any DrivePool pools.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageTopology {
    pub formatted_by_disk: HashMap<u32, u64>,
    pub pools: Vec<PoolTopology>,
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    !n.is_empty() && h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// True when a disk's vendor/product/model string identifies a StableBit DrivePool virtual disk.
pub fn is_pool_disk(model: &str) -> bool {
    contains_ascii_ci(model, "covecube") || contains_ascii_ci(model, "covefsdisk")
}

/// True when a volume's file system name identifies StableBit DrivePool's CoveFS.
pub fn is_pool_fs(fs_name: &str) -> bool {
    fs_name.eq_ignore_ascii_case("covefs")
}

/// True for a StableBit DrivePool member root folder (`PoolPart.<GUID>`).
pub fn is_poolpart_name(name: &str) -> bool {
    name.len() > 9 && name.as_bytes()[..9].eq_ignore_ascii_case(b"poolpart.")
}

/// Metadata folders ignored when comparing top-level directories across multiple pools.
pub fn is_ignored_dir(name: &str) -> bool {
    name == "." || name == ".." || IGNORED_DIRS.iter().any(|d| name.eq_ignore_ascii_case(d))
}

/// Friendly display model for a DrivePool pool volume.
pub fn pool_display_model(raw: &str) -> String {
    let trimmed = raw.replace('_', " ");
    let trimmed = trimmed.trim();
    if trimmed.is_empty() || is_pool_disk(raw) { "StableBit DrivePool".into() } else { trimmed.into() }
}

/// Decodes a raw `VOLUME_DISK_EXTENTS` IOCTL response buffer.
pub fn parse_disk_extents(buf: &[u8]) -> Vec<DiskExtent> {
    if buf.len() < 8 {
        return vec![];
    }
    let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let fit = (buf.len() - 8) / 24;
    (0..count.min(fit))
        .map(|i| {
            let off = 8 + i * 24;
            let disk_number = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
            let length = i64::from_le_bytes([buf[off + 16], buf[off + 17], buf[off + 18], buf[off + 19], buf[off + 20], buf[off + 21], buf[off + 22], buf[off + 23]]).max(0) as u64;
            DiskExtent { disk_number, length }
        })
        .collect()
}

/// Parses a Win32 NUL-separated UTF-16 multi-string from `GetVolumePathNamesForVolumeNameW` into drive letters (`"H:"`).
pub fn parse_volume_letters(multi_sz: &[u16]) -> Vec<String> {
    let mut letters = Vec::new();
    for chunk in multi_sz.split(|&c| c == 0) {
        if chunk.is_empty() {
            break;
        }
        let path = String::from_utf16_lossy(chunk);
        let b = path.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || (b.len() == 3 && b[2] == b'\\')) {
            letters.push(format!("{}:", (b[0] as char).to_ascii_uppercase()));
        }
    }
    letters.sort();
    letters.dedup();
    letters
}

/// Sums the formatted volume bytes belonging to physical disk `number`.
pub fn disk_formatted_bytes(number: u32, volumes: &[VolumeSummary]) -> u64 {
    let mut sum = 0u64;
    for v in volumes {
        if v.total_bytes == 0 || v.extents.is_empty() {
            continue;
        }
        if v.extents.iter().all(|e| e.disk_number == number) {
            sum = sum.saturating_add(v.total_bytes);
        } else {
            let on_disk: u64 = v.extents.iter().filter(|e| e.disk_number == number).map(|e| e.length).sum();
            sum = sum.saturating_add(on_disk.min(v.total_bytes));
        }
    }
    sum
}

/// Attributes discovered `PoolPart.*` member disks to DrivePool pools.
/// Single pool: direct attribution. Multiple pools: strict highest overlap on top-level directory names (ties stay unattributed).
pub fn assign_pool_members(pools: &[DiscoveredPool], members: &[DiscoveredMember]) -> Vec<Vec<u32>> {
    if pools.is_empty() {
        return vec![];
    }
    let mut assigned: Vec<Vec<u32>> = vec![vec![]; pools.len()];
    if pools.len() == 1 {
        assigned[0] = members.iter().map(|m| m.disk_number).collect();
    } else {
        let pool_sets: Vec<HashSet<String>> = pools
            .iter()
            .map(|p| p.root_dirs.iter().filter(|d| !is_ignored_dir(d)).map(|d| d.to_ascii_lowercase()).collect())
            .collect();
        for m in members {
            let member_dirs: HashSet<String> = m.poolpart_dirs.iter().filter(|d| !is_ignored_dir(d)).map(|d| d.to_ascii_lowercase()).collect();
            let (mut best_score, mut winner, mut tied) = (0usize, None, false);
            for (idx, pset) in pool_sets.iter().enumerate() {
                let score = member_dirs.iter().filter(|d| pset.contains(*d)).count();
                if score > best_score {
                    (best_score, winner, tied) = (score, Some(idx), false);
                } else if score > 0 && score == best_score {
                    tied = true;
                }
            }
            if best_score > 0 && !tied {
                if let Some(idx) = winner {
                    assigned[idx].push(m.disk_number);
                }
            }
        }
    }
    for list in &mut assigned {
        list.sort_unstable();
        list.dedup();
    }
    assigned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_disk_and_poolpart_predicates_match_case_insensitively() {
        assert!(is_pool_disk("COVECUBE CoveFsDisk_____"));
        assert!(is_pool_disk("covecube"));
        assert!(is_pool_disk("covefsdisk_0"));
        assert!(!is_pool_disk("Samsung SSD 980 PRO 1TB"));
        assert!(!is_pool_disk("WDC WD40EFAX-68JH4N1"));
        assert!(!is_pool_disk(""));

        assert!(is_pool_fs("CoveFS"));
        assert!(is_pool_fs("covefs"));
        assert!(!is_pool_fs("NTFS"));

        assert!(is_poolpart_name("PoolPart.12345678-90ab-cdef-1234-567890abcdef"));
        assert!(is_poolpart_name("poolpart.abc"));
        assert!(!is_poolpart_name("PoolPart."));
        assert!(!is_poolpart_name("PoolPart"));
        assert!(!is_poolpart_name("Windows"));

        assert_eq!(pool_display_model("COVECUBE CoveFsDisk_____"), "StableBit DrivePool");
        assert_eq!(pool_display_model(""), "StableBit DrivePool");
    }

    #[test]
    fn parses_disk_extents_and_volume_letters() {
        let mut buf = vec![0u8; 8 + 2 * 24];
        buf[0..4].copy_from_slice(&2u32.to_le_bytes());
        buf[8..12].copy_from_slice(&1u32.to_le_bytes());
        buf[24..32].copy_from_slice(&1000i64.to_le_bytes());
        buf[32..36].copy_from_slice(&3u32.to_le_bytes());
        buf[48..56].copy_from_slice(&2000i64.to_le_bytes());
        assert_eq!(parse_disk_extents(&buf), vec![DiskExtent { disk_number: 1, length: 1000 }, DiskExtent { disk_number: 3, length: 2000 }]);
        assert!(parse_disk_extents(&[0; 4]).is_empty());

        let multi: Vec<u16> = "h:\\\0C:\\Mount\\Pool\\\0d:\\\0\0".encode_utf16().collect();
        assert_eq!(parse_volume_letters(&multi), vec!["D:", "H:"]);
    }

    #[test]
    fn disk_formatted_bytes_counts_each_disk_independently() {
        let vols = vec![
            VolumeSummary { total_bytes: 500 << 30, extents: vec![DiskExtent { disk_number: 0, length: 500 << 30 }], ..Default::default() },
            VolumeSummary { total_bytes: 1000 << 30, extents: vec![DiskExtent { disk_number: 1, length: 1000 << 30 }], ..Default::default() },
            VolumeSummary { total_bytes: 2000 << 30, extents: vec![DiskExtent { disk_number: 1, length: 2000 << 30 }], ..Default::default() },
            VolumeSummary {
                total_bytes: 300 << 30,
                extents: vec![DiskExtent { disk_number: 2, length: 100 << 30 }, DiskExtent { disk_number: 3, length: 200 << 30 }],
                ..Default::default()
            },
        ];
        assert_eq!(disk_formatted_bytes(0, &vols), 500 << 30);
        assert_eq!(disk_formatted_bytes(1, &vols), 3000 << 30);
        assert_eq!(disk_formatted_bytes(2, &vols), 100 << 30);
        assert_eq!(disk_formatted_bytes(3, &vols), 200 << 30);
        assert_eq!(disk_formatted_bytes(9, &vols), 0);
    }

    #[test]
    fn single_pool_attributes_all_members_directly() {
        let pools = vec![DiscoveredPool { letters: "H:".into(), ..Default::default() }];
        let members = vec![
            DiscoveredMember { disk_number: 2, ..Default::default() },
            DiscoveredMember { disk_number: 0, ..Default::default() },
            DiscoveredMember { disk_number: 2, ..Default::default() },
        ];
        assert_eq!(assign_pool_members(&pools, &members), vec![vec![0, 2]]);
    }

    #[test]
    fn multi_pool_uses_strict_highest_overlap_and_leaves_ties_unattributed() {
        let s = |xs: &[&str]| xs.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        let pools = vec![
            DiscoveredPool { letters: "H:".into(), root_dirs: s(&["Movies", "TV", "Shared", "$RECYCLE.BIN"]), ..Default::default() },
            DiscoveredPool { letters: "I:".into(), root_dirs: s(&["Backups", "Photos", "Shared", "$RECYCLE.BIN"]), ..Default::default() },
        ];
        let members = vec![
            DiscoveredMember { disk_number: 0, poolpart_dirs: s(&["movies", "shared", "$RECYCLE.BIN", ".covefs"]), has_own_letter: false },
            DiscoveredMember { disk_number: 1, poolpart_dirs: s(&["Backups"]), has_own_letter: false },
            DiscoveredMember { disk_number: 2, poolpart_dirs: s(&["Shared", "$RECYCLE.BIN"]), has_own_letter: false },
            DiscoveredMember { disk_number: 3, poolpart_dirs: s(&["Unknown"]), has_own_letter: false },
        ];
        assert_eq!(assign_pool_members(&pools, &members), vec![vec![0], vec![1]]);
    }
}
