//! Bloom filter and on-disk cache for content search.
use super::stamp::Stamp;
use std::{collections::HashMap, fs, path::PathBuf};

const BLOOM_MAX: usize = 4 << 10;
// Rebuild filters that indexed numeric XML references as literal text in Office documents.
const MAGIC: &[u8; 8] = b"RSTXT005";
const RECORD_HEAD: usize = 64;
// shortcut: entries of deleted files stay; the whole cache starts over past this size.
const CACHE_MAX: u64 = 512 << 20;

/// Which three-byte sequences a text holds, one bit each: about 4 bits per different sequence, so some false yes and
/// never a false no.
pub(super) fn bloom(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return vec![]; // no phrase can be in it
    }
    if text.len() < 3 {
        // one or two bytes still hold a one- or two-byte phrase: a zeroed bloom says "maybe", an empty one would
        // say "never" and the cache would hide the file from every later search
        return vec![0u8; 16];
    }
    let mut b = vec![0u8; BLOOM_MAX];
    for t in text.as_bytes().windows(3) {
        let (byte, bit) = slot(t, b.len());
        b[byte] |= bit;
    }
    // the set bits count the different sequences; OR-ing the halves together keeps every bit where slot() looks for it
    let used: u32 = b.iter().map(|x| x.count_ones()).sum();
    let len = (used as usize / 2).next_power_of_two().clamp(16, BLOOM_MAX);
    let mut small = vec![0u8; len];
    for (i, x) in b.iter().enumerate() {
        small[i % len] |= x;
    }
    small
}

fn slot(t: &[u8], len: usize) -> (usize, u8) {
    let h = (u32::from_le_bytes([t[0], t[1], t[2], 0]).wrapping_mul(0x9E37_79B1) >> 8) as usize & (len * 8 - 1);
    (h / 8, 1 << (h % 8))
}

/// What earlier searches learned about each file, so a file that cannot hold the phrase is not opened again.
/// %LOCALAPPDATA%\rs-search\content.bin, written only after a search: nothing runs in the background.
#[derive(Default)]
pub(super) struct Cache {
    pub(super) files: HashMap<String, (Stamp, Vec<u8>)>,
    dirty: bool,
    pub(super) loaded: bool, // holds what is on disk: only then may it be written back
}

impl Cache {
    /// None: unknown or changed since. An empty bloom is a file without text.
    pub(super) fn may_hold(&self, path: &str, stamp: Stamp, phrase: &str) -> Option<bool> {
        let (at, b) = self.files.get(path)?;
        (*at == stamp).then(|| !b.is_empty() && phrase.as_bytes().windows(3).all(|t| {
            let (byte, bit) = slot(t, b.len());
            b[byte] & bit != 0
        }))
    }

    pub(super) fn put(&mut self, path: &str, stamp: Stamp, bloom: Vec<u8>) {
        self.files.insert(path.to_string(), (stamp, bloom));
        self.dirty = true;
    }

    pub(super) fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for (path, (stamp, b)) in &self.files {
            out.extend((path.len() as u32).to_le_bytes());
            out.extend((b.len() as u32).to_le_bytes());
            out.extend(stamp.last_write.to_le_bytes());
            out.extend(stamp.size.to_le_bytes());
            out.extend(stamp.change_time.to_le_bytes());
            out.extend(stamp.volume_serial.to_le_bytes());
            out.extend(stamp.file_id);
            out.extend(stamp.usn.to_le_bytes());
            out.extend(path.as_bytes());
            out.extend(b);
        }
        out
    }

    /// A damaged file only loses what follows the damage.
    pub(super) fn from_bytes(data: &[u8]) -> Cache {
        let mut c = Cache::default();
        let Some(mut d) = data.strip_prefix(MAGIC) else { return c };
        while let Some((head, rest)) = d.split_at_checked(RECORD_HEAD) {
            let u32_at = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
            let u64_at = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
            let (plen, blen) = (u32_at(0) as usize, u32_at(4) as usize);
            let stamp = Stamp {
                last_write: u64_at(8),
                size: u64_at(16),
                change_time: u64_at(24),
                volume_serial: u64_at(32),
                file_id: head[40..56].try_into().unwrap(),
                usn: u64_at(56),
            };
            let Some((path, rest)) = rest.split_at_checked(plen) else { break };
            let Some((b, rest)) = rest.split_at_checked(blen) else { break };
            // slot() needs a power of two up to BLOOM_MAX; zeroed or incomplete stamps are never trusted
            if !stamp.is_valid() || !(b.is_empty() || (b.len().is_power_of_two() && b.len() <= BLOOM_MAX)) {
                break;
            }
            c.files.insert(String::from_utf8_lossy(path).into_owned(), (stamp, b.to_vec()));
            d = rest;
        }
        c
    }

    fn file() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"rs-search\content.bin"))
    }

    pub(super) fn load() -> Cache {
        Cache { loaded: true, ..Self::read() }
    }

    fn read() -> Cache {
        let read = |f: PathBuf| fs::metadata(&f).is_ok_and(|m| m.len() <= CACHE_MAX).then(|| fs::read(f).ok()).flatten();
        Self::file().and_then(read).map_or_else(Cache::default, |d| Self::from_bytes(&d))
    }

    /// Temp file and rename: a crash never leaves a torn cache.
    pub(super) fn save(&mut self) {
        let (true, Some(f)) = (self.dirty && self.loaded, Self::file()) else { return };
        if crate::style::write_atomic_bytes(&f, &self.to_bytes()).is_ok() {
            self.dirty = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stamp() -> Stamp {
        Stamp {
            last_write: 100,
            size: 200,
            change_time: 300,
            volume_serial: 400,
            file_id: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            usn: 500,
        }
    }

    #[test]
    fn round_trips_stamp_and_bloom() {
        let s = sample_stamp();
        let mut c = Cache::default();
        c.put(r"C:\doc.txt", s, bloom("needle in haystack"));
        let back = Cache::from_bytes(&c.to_bytes());
        assert_eq!(back.files.get(r"C:\doc.txt").map(|(st, _)| *st), Some(s));
        assert_eq!(back.may_hold(r"C:\doc.txt", s, "needle"), Some(true));
        assert_eq!(back.may_hold(r"C:\doc.txt", s, "orange"), Some(false));
        let mut other = s;
        other.file_id[0] ^= 1;
        assert_eq!(back.may_hold(r"C:\doc.txt", other, "needle"), None);
        let mut other_usn = s;
        other_usn.usn += 1;
        assert_eq!(back.may_hold(r"C:\doc.txt", other_usn, "needle"), None);
    }

    #[test]
    fn rejects_old_cache_versions() {
        let mut c = Cache::default();
        c.put(r"C:\doc.txt", sample_stamp(), bloom("needle"));
        let mut saved = c.to_bytes();
        assert_eq!(Cache::from_bytes(&saved).files.len(), 1);
        for old in [b"RSTXT001", b"RSTXT002", b"RSTXT003", b"RSTXT004"] {
            saved[..8].copy_from_slice(old);
            assert!(Cache::from_bytes(&saved).files.is_empty());
        }
    }

    #[test]
    fn stops_cleanly_on_truncation() {
        let mut c = Cache::default();
        c.put(r"C:\doc.txt", sample_stamp(), bloom("needle"));
        let saved = c.to_bytes();
        for cut in [0, 4, 8, 8 + RECORD_HEAD - 1, 8 + RECORD_HEAD + 2, saved.len() - 1] {
            assert!(Cache::from_bytes(&saved[..cut]).files.is_empty(), "cut at {cut}");
        }
    }

    #[test]
    fn rejects_invalid_stamp_and_bad_bloom_length() {
        let mut bad_stamp = sample_stamp();
        bad_stamp.volume_serial = 0;
        let mut c = Cache::default();
        c.put(r"C:\zero-vol.txt", bad_stamp, bloom("needle"));
        assert!(Cache::from_bytes(&c.to_bytes()).files.is_empty());

        let mut bad_id = sample_stamp();
        bad_id.file_id = [0; 16];
        let mut c = Cache::default();
        c.put(r"C:\zero-id.txt", bad_id, bloom("needle"));
        assert!(Cache::from_bytes(&c.to_bytes()).files.is_empty());

        let mut bad_ct = sample_stamp();
        bad_ct.change_time = 0;
        let mut c = Cache::default();
        c.put(r"C:\zero-ct.txt", bad_ct, bloom("needle"));
        assert!(Cache::from_bytes(&c.to_bytes()).files.is_empty());

        let mut c = Cache::default();
        c.put(r"C:\bad-bloom.txt", sample_stamp(), vec![1, 2, 3]);
        assert!(Cache::from_bytes(&c.to_bytes()).files.is_empty());

        let mut c = Cache::default();
        c.put(r"C:\huge-bloom.txt", sample_stamp(), vec![0; BLOOM_MAX * 2]);
        assert!(Cache::from_bytes(&c.to_bytes()).files.is_empty());
    }
}
