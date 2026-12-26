use crate::*;

mod snapshot;

/// Compact file index. A file's slot is its MFT record number (the low 48 bits of the FRN; the sequence
/// number is dropped), so lookup is a plain Vec index. Names live in one byte arena instead of one
/// String each. ~12 bytes per slot + the name bytes, about a third of a HashMap<u64, (u64, String)>.
#[derive(Clone, Copy, Default)]
#[repr(C, packed(2))] // 10 bytes, not 12: ~3 MB less per 1.6 M slots (the snapshot file keeps its 12-byte slots)
pub(crate) struct Ent {
    pub(crate) parent: u32, // parent's record number
    pub(crate) off: u32,    // name offset in the arena
    pub(crate) len: u16,    // name length in bytes; 0 = slot unused
}

const _: () = assert!(size_of::<Ent>() == 10);

/// One more name of a file that has several (hard links). `ents` holds the first.
#[derive(Clone, Copy)]
#[repr(C, packed(2))]
pub(crate) struct Link {
    rec: u32,
    name: Ent,
}

const _: () = assert!(size_of::<Link>() == 14);

#[derive(Default)]
pub(crate) struct Index {
    pub(crate) ents: Vec<Ent>,
    pub(crate) arena: Vec<u8>,
    live: usize,
    pub(crate) garbage: usize, // arena bytes owned by deleted/renamed entries
    settled: bool,             // after shrink() or a snapshot load: grow in fixed chunks, not by half
    links: Vec<Link>,          // sorted by record
    pub(crate) doubt: Vec<u64>, // file references whose names changed in a way the journal does not tell: read again by `resolve`
    pub(crate) lost: bool,     // some names are missing for good (no room, or the links could not be read): never written to disk
    pub(crate) current: bool,  // the journal is read up to its end
}

/// Slots from here on are `links`, those below are record numbers.
const LINKS: u32 = MAX_REC as u32;

pub(crate) const REC_MASK: u64 = (1 << 48) - 1;
pub(crate) const MAX_REC: usize = 1 << 28; // ignore absurd record numbers rather than allocating for them
pub(crate) const MAX_ARENA: usize = u32::MAX as usize;

fn arena_fits(arena_len: usize, name_len: usize, limit: usize) -> bool {
    arena_len.checked_add(name_len).is_some_and(|end| end <= limit)
}

impl Index {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn len(&self) -> usize {
        self.live + self.links.len()
    }

    /// Whether every name on the drive is in here, up to what happened in the last moment.
    pub(crate) fn complete(&self) -> bool {
        self.current && !self.lost && self.doubt.is_empty()
    }

    /// The only name of a file: it takes the place of all it had.
    pub(crate) fn insert(&mut self, frn: u64, parent: u64, name: &str) {
        self.drop_links((frn & REC_MASK) as u32);
        self.insert_with_limit(frn, parent, name, MAX_ARENA);
        self.lost |= self.get((frn & REC_MASK) as u32) != Some(((parent & REC_MASK) as u32, name));
    }

    /// Where the further names of a record are in `links`.
    fn links_of(&self, rec: u32) -> std::ops::Range<usize> {
        let from = self.links.partition_point(|l| l.rec < rec);
        from..from + self.links[from..].iter().take_while(|l| l.rec == rec).count()
    }

    pub(crate) fn has_links(&self, frn: u64) -> bool {
        !self.links_of((frn & REC_MASK) as u32).is_empty()
    }

    fn drop_links(&mut self, rec: u32) {
        let at = self.links_of(rec);
        self.garbage += self.links.drain(at).map(|l| l.name.len as usize).sum::<usize>();
    }

    /// One more name of a file that is in the index; the one it has already is passed over. `sort_links` must follow.
    pub(crate) fn add_link(&mut self, frn: u64, parent: u64, name: &str) {
        let (rec, parent) = ((frn & REC_MASK) as u32, (parent & REC_MASK) as u32);
        if name.is_empty() || self.get(rec).is_none_or(|has| has == (parent, name)) {
            return;
        }
        if !arena_fits(self.arena.len(), name.len(), MAX_ARENA) {
            self.compact();
        }
        if !arena_fits(self.arena.len(), name.len(), MAX_ARENA) || self.links.len() >= (u32::MAX - LINKS) as usize {
            self.lost = true;
            return;
        }
        if self.links.len() == self.links.capacity() {
            self.links.reserve_exact(self.slack(1 << 12, self.links.len()));
        }
        let name = Ent { parent, off: self.push_name(name), len: name.len() as u16 };
        self.links.push(Link { rec, name });
    }

    #[cfg(test)]
    pub(crate) fn links_size(&self) -> usize { self.links.capacity() * size_of::<Link>() }

    pub(crate) fn sort_links(&mut self) {
        self.links.sort_by_key(|l| l.rec);
    }

    /// All names of some files, as the disk has them now. The table is gone through once for all of them.
    pub(crate) fn set_names(&mut self, mut files: Vec<(u64, Vec<(u64, String)>)>) {
        files.sort_unstable_by_key(|f| f.0 & REC_MASK);
        let garbage = &mut self.garbage;
        self.links.retain(|l| {
            let stays = files.binary_search_by_key(&u64::from(l.rec), |f| f.0 & REC_MASK).is_err();
            if !stays { *garbage += l.name.len as usize; }
            stays
        });
        for (frn, names) in &files {
            if let Some((parent, name)) = names.first() { self.insert(*frn, *parent, name); }
        }
        for (frn, names) in &files {
            for (parent, name) in names.iter().skip(1) { self.add_link(*frn, *parent, name); }
        }
        self.sort_links();
    }

    fn push_name(&mut self, name: &str) -> u32 {
        if self.arena.capacity() - self.arena.len() < name.len() {
            self.arena.reserve_exact(self.slack(1 << 20, self.arena.len()));
        }
        let off = self.arena.len() as u32; // the callers checked MAX_ARENA
        self.arena.extend_from_slice(name.as_bytes());
        off
    }

    fn insert_with_limit(&mut self, frn: u64, parent: u64, name: &str, arena_limit: usize) {
        let rec = (frn & REC_MASK) as usize;
        if rec >= MAX_REC || name.len() > u16::MAX as usize {
            return;
        }
        let limit = arena_limit.min(MAX_ARENA);
        let old = self.ents.get(rec).map_or(0, |e| e.len as usize);
        if !arena_fits(self.arena.len(), name.len(), limit) {
            if self.garbage == 0 && old == 0 {
                return;
            }
            let live_after = self.arena.len().saturating_sub(self.garbage).saturating_sub(old);
            if !arena_fits(live_after, name.len(), limit) {
                return;
            }
            if old > 0 {
                self.ents[rec].len = 0;
                self.garbage += old;
                self.live -= 1;
            }
            self.compact();
            if !arena_fits(self.arena.len(), name.len(), limit) {
                return;
            }
        }
        if rec >= self.ents.len() {
            if rec >= self.ents.capacity() {
                self.ents.reserve_exact(rec + 1 - self.ents.len() + self.slack(1 << 16, self.ents.len()));
            }
            self.ents.resize(rec + 1, Ent::default());
        }
        let cur = self.ents[rec].len as usize;
        if cur > 0 {
            self.garbage += cur;
        } else {
            self.live += 1;
        }
        let off = self.push_name(name);
        self.ents[rec] = Ent { parent: (parent & REC_MASK) as u32, off, len: name.len() as u16 };
        // a dead name is kept until it is an eighth of the arena (was a third: ~4 MB held for nothing on a busy disk)
        if self.garbage > (2 << 20) && self.garbage * 8 > self.arena.len() {
            self.compact();
        }
    }

    /// Room to add when a Vec is full. The first scan grows by half, as each growth copies the whole Vec:
    /// fixed 1 MB steps moved ~785 MB for 1.6 M files. Once settled, a doubling Vec would double the whole index.
    fn slack(&self, chunk: usize, len: usize) -> usize {
        if self.settled { chunk } else { chunk.max(len / 2) }
    }

    pub(crate) fn remove(&mut self, frn: u64) {
        self.drop_links((frn & REC_MASK) as u32);
        if let Some(e) = self.ents.get_mut((frn & REC_MASK) as usize) {
            if e.len > 0 {
                self.garbage += e.len as usize;
                e.len = 0;
                self.live -= 1;
            }
        }
    }

    pub(crate) fn name(&self, e: &Ent) -> &str {
        // SAFETY: the arena only ever receives bytes of a &str, and (off, len) always span one whole name.
        unsafe { std::str::from_utf8_unchecked(&self.arena[e.off as usize..e.off as usize + e.len as usize]) }
    }

    /// (parent record, name) of a live slot: a record number, or a further name of a file as `par_filter_map` gives it.
    pub(crate) fn get(&self, slot: u32) -> Option<(u32, &str)> {
        let e = match slot.checked_sub(LINKS) {
            Some(i) => self.links.get(i as usize).map(|l| l.name),
            None => self.ents.get(slot as usize).copied(),
        };
        e.filter(|e| e.len > 0).map(|e| (e.parent, self.name(&e)))
    }

    /// `f(slot, name)` over every live name, split across all cores; results keep the order of the slots.
    pub(crate) fn par_filter_map<T: Send>(&self, f: impl Fn(u32, &str) -> Option<T> + Sync) -> Vec<T> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
        let chunk = self.ents.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            let f = &f;
            let mut jobs: Vec<_> = self
                .ents
                .chunks(chunk)
                .enumerate()
                .map(|(ci, c)| {
                    s.spawn(move || {
                        let live = c.iter().enumerate().filter(|(_, e)| e.len > 0);
                        live.filter_map(|(i, e)| f((ci * chunk + i) as u32, self.name(e))).collect::<Vec<T>>()
                    })
                })
                .collect();
            jobs.extend(self.links.chunks(chunk).enumerate().map(|(ci, c)| {
                s.spawn(move || c.iter().enumerate().filter_map(|(i, l)| f(LINKS + (ci * chunk + i) as u32, self.name(&{ l.name }))).collect())
            }));
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        })
    }

    pub(crate) fn compact(&mut self) {
        let mut arena = Vec::with_capacity(self.arena.len().saturating_sub(self.garbage));
        // references into the packed table are fine: `Ent` has the same packing
        for e in self.ents.iter_mut().filter(|e| e.len > 0).chain(self.links.iter_mut().map(|l| &mut l.name)) {
            let s = e.off as usize;
            let off = u32::try_from(arena.len()).expect("live arena fits in u32");
            arena.extend_from_slice(&self.arena[s..s + e.len as usize]);
            e.off = off;
        }
        self.arena = arena;
        self.garbage = 0;
    }

    /// Drop the slack left by growth; call once after the initial scan.
    pub(crate) fn shrink(&mut self) {
        self.compact();
        self.ents.shrink_to_fit();
        self.arena.shrink_to_fit();
        self.links.shrink_to_fit();
        self.settled = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{*, snapshot::{HEADER, MAGIC}};

    #[test]
    fn scan_grows_by_half_then_in_chunks() {
        let (mut idx, mut grows, mut cap) = (Index::new(), 0, (0, 0));
        for rec in 0..1_000_000u64 {
            idx.insert(rec | (7 << 48), 5, &format!("f{rec}.txt"));
            if (idx.ents.capacity(), idx.arena.capacity()) != cap {
                cap = (idx.ents.capacity(), idx.arena.capacity());
                grows += 1;
            }
        }
        // each growth copies the whole Vec: fixed steps took 26 here, growing by half 14
        assert!(grows <= 16, "{grows} growths");
        assert_eq!((idx.len(), idx.get(999_999)), (1_000_000, Some((5, "f999999.txt"))));
        idx.shrink();
        assert_eq!((idx.ents.capacity(), idx.arena.capacity()), (idx.ents.len(), idx.arena.len()));
        idx.insert(1_000_000, 5, "new.txt");
        assert_eq!(idx.ents.capacity(), 1_000_001 + (1 << 16));
        assert_eq!(idx.arena.capacity(), idx.arena.len() - 7 + (1 << 20));
        assert_eq!(idx.get(1_000_000), Some((5, "new.txt")));
    }

    fn raw_snapshot(n_ents: u64, arena_len: u64, live: u64, ents: &[(u32, u32, u16)], arena: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(MAGIC);
        for v in [1u64, 2, n_ents, arena_len, live, 0, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for &(parent, off, len) in ents {
            b.extend_from_slice(&parent.to_le_bytes());
            b.extend_from_slice(&off.to_le_bytes());
            b.extend_from_slice(&len.to_le_bytes());
            b.extend_from_slice(&[0, 0]);
        }
        b.extend_from_slice(arena);
        b
    }

    #[test]
    fn read_from_rejects_overflowing_arena_len() {
        assert!(Index::read_from(&raw_snapshot(0, u64::MAX, 0, &[], &[])).is_none());
        assert!(Index::read_from(&raw_snapshot(0, (usize::MAX - HEADER + 1) as u64, 0, &[], &[])).is_none());
        // HEADER + 1 * 12 + (usize::MAX - 11) wraps to HEADER == b.len() under unchecked arithmetic
        assert!(Index::read_from(&raw_snapshot(1, (usize::MAX - 11) as u64, 0, &[], &[])).is_none());
        assert!(Index::read_from(&raw_snapshot(0, u32::MAX as u64 + 1, 0, &[], &[])).is_none());
    }

    #[test]
    fn read_from_rejects_entry_offset_overflow_and_overlap() {
        let bad_off = raw_snapshot(1, 16, 1, &[(0, u32::MAX, 10)], b"0123456789abcdef");
        assert!(Index::read_from(&bad_off).is_none());

        let overlap = raw_snapshot(2, 10, 2, &[(0, 0, 10), (0, 0, 10)], b"0123456789");
        assert!(Index::read_from(&overlap).is_none());
    }

    #[test]
    fn arena_fits_checks_bounds_and_overflow() {
        assert!(arena_fits(0, 10, 10));
        assert!(!arena_fits(10, 1, 10));
        assert!(!arena_fits(usize::MAX, 1, usize::MAX));
        assert!(arena_fits(MAX_ARENA, 0, MAX_ARENA));
        assert!(!arena_fits(MAX_ARENA, 1, MAX_ARENA));
    }

    #[test]
    fn insert_respects_arena_limit_and_reclaims_garbage() {
        let mut idx = Index::new();
        idx.insert_with_limit(1, 0, "aaaa", 10);
        idx.insert_with_limit(2, 0, "bbbb", 10);
        assert_eq!((idx.len(), idx.garbage, idx.arena.len()), (2, 0, 8));

        // exceeds limit with no garbage: must not mutate ents, live, or garbage
        idx.insert_with_limit(3, 0, "ccc", 10);
        assert_eq!((idx.len(), idx.garbage, idx.ents.len()), (2, 0, 3));
        assert_eq!((idx.get(1), idx.get(2), idx.get(3)), (Some((0, "aaaa")), Some((0, "bbbb")), None));

        // replacing rec 1 with 7 bytes still exceeds limit (4 + 7 > 10): rec 1 stays intact
        idx.insert_with_limit(1, 0, "ddddddd", 10);
        assert_eq!((idx.len(), idx.garbage, idx.get(1)), (2, 0, Some((0, "aaaa"))));

        // replacing rec 1 with 6 bytes fits once rec 1's old 4 bytes are compacted away
        idx.insert_with_limit(1, 0, "dddddd", 10);
        assert_eq!((idx.len(), idx.garbage, idx.arena.len()), (2, 0, 10));
        assert_eq!((idx.get(1), idx.get(2)), (Some((0, "dddddd")), Some((0, "bbbb"))));

        // remove rec 2 to leave 4 bytes of garbage
        idx.remove(2);
        assert_eq!((idx.len(), idx.garbage, idx.arena.len()), (1, 4, 10));

        // 6 live + 5 new > 10: still refused without corrupting counts
        idx.insert_with_limit(3, 0, "eeeee", 10);
        assert_eq!((idx.len(), idx.garbage, idx.get(3)), (1, 4, None));

        // 6 live + 4 new == 10: compact() reclaims the 4 bytes of garbage and insert succeeds
        idx.insert_with_limit(3, 0, "eeee", 10);
        assert_eq!((idx.len(), idx.garbage, idx.arena.len()), (2, 0, 10));
        assert_eq!((idx.get(1), idx.get(2), idx.get(3)), (Some((0, "dddddd")), None, Some((0, "eeee"))));
    }
}
