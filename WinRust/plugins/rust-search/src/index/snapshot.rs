//! The index as a file, so that a start does not have to scan the drive.
use super::*;

pub(super) const MAGIC: &[u8; 8] = b"RSIDX002"; // 002: every name of a file with several
pub(super) const HEADER: usize = 8 + 7 * 8;

impl Index {
    pub(crate) fn snapshot_len(&self) -> usize {
        HEADER + 12 * self.ents.len() + 16 * self.links.len() + 8 * self.doubt.len() + self.arena.len()
    }

    /// Snapshot file: header, then the slots, the further names, the files in doubt, then the name arena. `jid`/`usn` = the
    /// journal position the snapshot is consistent with, so a later run can replay only what changed since.
    pub(crate) fn write_to(&self, w: &mut impl Write, jid: u64, usn: i64) -> io::Result<()> {
        w.write_all(MAGIC)?;
        for v in [jid, usn as u64, self.ents.len() as u64, self.arena.len() as u64, self.live as u64, self.links.len() as u64, self.doubt.len() as u64] {
            w.write_all(&v.to_le_bytes())?;
        }
        fn slot(w: &mut impl Write, e: &Ent) -> io::Result<()> {
            w.write_all(&e.parent.to_le_bytes())?;
            w.write_all(&e.off.to_le_bytes())?;
            w.write_all(&e.len.to_le_bytes())?;
            w.write_all(&[0, 0])
        }
        for e in &self.ents {
            slot(w, e)?;
        }
        for l in &self.links {
            w.write_all(&l.rec.to_le_bytes())?;
            slot(w, &{ l.name })?;
        }
        for frn in &self.doubt {
            w.write_all(&frn.to_le_bytes())?;
        }
        w.write_all(&self.arena)
    }

    /// Inverse of write_to. None for anything that is not a fully consistent snapshot: the arena is read
    /// back through `from_utf8_unchecked`, so every live name is re-validated here.
    pub(crate) fn read_from(b: &[u8]) -> Option<(Index, u64, i64)> {
        if b.len() < HEADER || &b[..8] != MAGIC {
            return None;
        }
        let num = |i: usize| u64::from_le_bytes(b[8 + i * 8..16 + i * 8].try_into().unwrap());
        let (jid, usn) = (num(0), num(1) as i64);
        let n_ents = usize::try_from(num(2)).ok()?;
        let arena_len = usize::try_from(num(3)).ok()?;
        let live = usize::try_from(num(4)).ok()?;
        let n_links = usize::try_from(num(5)).ok()?;
        let n_doubt = usize::try_from(num(6)).ok()?;
        if n_ents > MAX_REC || arena_len > MAX_ARENA || n_links > (u32::MAX - LINKS) as usize {
            return None;
        }
        let ents_end = HEADER.checked_add(n_ents.checked_mul(12)?)?;
        let links_end = ents_end.checked_add(n_links.checked_mul(16)?)?;
        let table_end = links_end.checked_add(n_doubt.checked_mul(8)?)?;
        if table_end.checked_add(arena_len) != Some(b.len()) {
            return None;
        }
        let arena = b[table_end..].to_vec();
        let (mut ents, mut links, mut used) = (Vec::with_capacity(n_ents), Vec::with_capacity(n_links), 0usize);
        let int = |c: &[u8]| u32::from_le_bytes(c.try_into().unwrap());
        let mut slot = |c: &[u8]| {
            let e = Ent { parent: int(&c[0..4]), off: int(&c[4..8]), len: u16::from_le_bytes([c[8], c[9]]) };
            let name = arena.get(e.off as usize..(e.off as usize).checked_add(e.len as usize)?);
            if e.len > 0 { std::str::from_utf8(name?).ok()?; }
            used = used.checked_add(e.len as usize)?;
            Some(e)
        };
        for c in b[HEADER..ents_end].as_chunks::<12>().0 {
            ents.push(slot(c)?);
        }
        for c in b[ents_end..links_end].as_chunks::<16>().0 {
            links.push(Link { rec: int(&c[0..4]), name: slot(&c[4..])? });
        }
        let doubt = b[links_end..table_end].as_chunks::<8>().0.iter().map(|&c| u64::from_le_bytes(c)).collect();
        let garbage = arena_len.checked_sub(used)?;
        let fits = ents.iter().filter(|e| e.len > 0).count() == live && links.is_sorted_by_key(|l| l.rec) && links.iter().all(|l| l.name.len > 0);
        fits.then_some((Index { ents, arena, live, garbage, settled: true, links, doubt, ..Self::default() }, jid, usn))
    }
}
