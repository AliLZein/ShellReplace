use super::*; use super::deflate::{CHUNK, Deflater, deflate}; use crate::exact as fs; use std::{io::{self, Write}, path::{Path}, time::{Duration, SystemTime, UNIX_EPOCH}};
// ---------- ZIP container: writing ----------

pub(super) const U32_MAX: u64 = 0xFFFF_FFFF;

/// A file compressed in memory by a worker thread, ready to be written.
pub struct Prepared {
    name: String,
    time: (u16, u16),
    method: u16,
    crc: u32,
    usize: u64,
    data: Vec<u8>,
}

impl Prepared {
    pub fn uncompressed_size(&self) -> u64 {
        self.usize
    }
}

/// Reads and compresses one file (the caller keeps these small: it all sits in memory).
pub fn prepare(name: String, path: &Path) -> io::Result<Prepared> {
    let raw = fs::read(path)?;
    let time = dos_time(path);
    let crc = crc32(0, &raw);
    let data = deflate(&raw);
    if raw.is_empty() || data.len() >= raw.len() {
        return Ok(Prepared { name, time, method: 0, crc, usize: raw.len() as u64, data: raw });
    }
    Ok(Prepared { name, time, method: 8, crc, usize: raw.len() as u64, data })
}

struct Cd {
    name: String,
    time: (u16, u16),
    method: u16,
    crc: u32,
    csize: u64,
    usize: u64,
    offset: u64,
    dir: bool,
    stream: bool,
}

pub struct Writer<W: Write> {
    w: W,
    pos: u64,
    cd: Vec<Cd>,
    limit: u64, // sizes and offsets from here on need ZIP64 fields
}

fn le16(v: &mut Vec<u8>, x: u16) { v.extend_from_slice(&x.to_le_bytes()); }
fn le32(v: &mut Vec<u8>, x: u32) { v.extend_from_slice(&x.to_le_bytes()); }
fn le64(v: &mut Vec<u8>, x: u64) { v.extend_from_slice(&x.to_le_bytes()); }

impl<W: Write> Writer<W> {
    pub fn new(w: W) -> Self {
        Writer { w, pos: 0, cd: vec![], limit: U32_MAX }
    }

    /// Tests: ZIP64 fields from a small size on, to exercise them without gigabytes.
    #[cfg(test)]
    pub(super) fn with_limit(mut self, limit: u64) -> Self {
        self.limit = limit;
        self
    }

    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.w.write_all(b)?;
        self.pos += b.len() as u64;
        Ok(())
    }

    pub fn add_dir(&mut self, name: &str, time: (u16, u16)) -> io::Result<()> {
        let name = format!("{}/", name.trim_end_matches('/'));
        let offset = self.pos;
        let mut h = vec![];
        local_header(&mut h, &name, time, 0, 0, 0, 0, false);
        self.put(&h)?;
        self.cd.push(Cd { name, time, method: 0, crc: 0, csize: 0, usize: 0, offset, dir: true, stream: false });
        Ok(())
    }

    pub fn add_prepared(&mut self, f: Prepared) -> io::Result<()> {
        let offset = self.pos;
        let mut h = vec![];
        local_header(&mut h, &f.name, f.time, f.method, f.crc, f.data.len() as u32, f.usize as u32, false);
        self.put(&h)?;
        self.put(&f.data)?;
        self.cd.push(Cd { name: f.name, time: f.time, method: f.method, crc: f.crc, csize: f.data.len() as u64, usize: f.usize, offset, dir: false, stream: false });
        Ok(())
    }

    /// A big file streamed from disk (sizes are unknown up front: ZIP64 data descriptor). A reader thread keeps the next chunk
    /// coming while this one is compressed. `done` is told the bytes read in each step; false stops with an Interrupted error.
    pub fn add_stream(&mut self, name: String, path: &Path, mut done: impl FnMut(u64) -> bool) -> io::Result<()> {
        let time = dos_time(path);
        let mut f = fs::File::open(path)?;
        let offset = self.pos;
        let mut h = vec![];
        local_header(&mut h, &name, time, 8, 0, U32_MAX as u32, U32_MAX as u32, true);
        self.put(&h)?;
        let (mut d, mut out) = (Deflater::new(), Vec::new());
        let (mut crc, mut total, mut csize) = (0u32, 0u64, 0u64);
        let (tx, rx) = std::sync::mpsc::sync_channel::<io::Result<Vec<u8>>>(2);
        std::thread::scope(|s| -> io::Result<()> {
            s.spawn(move || loop {
                let mut buf = vec![0u8; CHUNK];
                let mut n = 0;
                let r = loop {
                    if n == CHUNK {
                        break Ok(n);
                    }
                    match f.read(&mut buf[n..]) {
                        Ok(0) => break Ok(n),
                        Ok(k) => n += k,
                        Err(e) => break Err(e),
                    }
                };
                let last = !matches!(r, Ok(n) if n == CHUNK);
                let msg = r.map(|n| { buf.truncate(n); buf });
                if tx.send(msg).is_err() || last {
                    break; // the writer gave up, or the file ended
                }
            });
            for r in rx {
                let buf = r?;
                if buf.is_empty() {
                    break;
                }
                crc = crc32(crc, &buf);
                total += buf.len() as u64;
                out.clear();
                d.chunk(&buf, &mut out);
                csize += out.len() as u64;
                self.put(&out)?;
                if !done(buf.len() as u64) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                }
            }
            Ok(())
        })?;
        out.clear();
        d.finish(&mut out);
        csize += out.len() as u64;
        self.put(&out)?;
        let mut dd = vec![];
        le32(&mut dd, 0x0807_4b50);
        le32(&mut dd, crc);
        le64(&mut dd, csize);
        le64(&mut dd, total);
        self.put(&dd)?;
        self.cd.push(Cd { name, time, method: 8, crc, csize, usize: total, offset, dir: false, stream: true });
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        let start = self.pos;
        let mut v = vec![];
        for e in &self.cd {
            let mut x = vec![]; // zip64 extra: only the fields that do not fit 32 bits, in this order
            let (us, cs, of) = (e.usize >= self.limit, e.csize >= self.limit, e.offset >= self.limit);
            if us {
                le64(&mut x, e.usize);
            }
            if cs {
                le64(&mut x, e.csize);
            }
            if of {
                le64(&mut x, e.offset);
            }
            let big = |b: bool, v: u64| if b { U32_MAX as u32 } else { v as u32 };
            le32(&mut v, 0x0201_4b50);
            le16(&mut v, 45 | 10 << 8); // made by: 4.5, FAT
            le16(&mut v, if e.stream || !x.is_empty() { 45 } else { 20 });
            le16(&mut v, 0x0800 | if e.stream { 8 } else { 0 }); // UTF-8 names (+ data descriptor)
            le16(&mut v, e.method);
            le16(&mut v, e.time.0);
            le16(&mut v, e.time.1);
            le32(&mut v, e.crc);
            le32(&mut v, big(cs, e.csize));
            le32(&mut v, big(us, e.usize));
            le16(&mut v, e.name.len() as u16);
            le16(&mut v, if x.is_empty() { 0 } else { x.len() as u16 + 4 });
            le16(&mut v, 0);
            le16(&mut v, 0);
            le16(&mut v, 0);
            le32(&mut v, if e.dir { 0x10 } else { 0x20 }); // DOS attributes: directory / archive
            le32(&mut v, big(of, e.offset));
            v.extend_from_slice(e.name.as_bytes());
            if !x.is_empty() {
                le16(&mut v, 1);
                le16(&mut v, x.len() as u16);
                v.extend_from_slice(&x);
            }
        }
        let (n, size) = (self.cd.len() as u64, v.len() as u64);
        let z64 = n >= 0xFFFF || start >= self.limit || size >= self.limit;
        if z64 {
            let z = start + size;
            le32(&mut v, 0x0606_4b50); // zip64 end of central directory
            le64(&mut v, 44);
            le16(&mut v, 45);
            le16(&mut v, 45);
            le32(&mut v, 0);
            le32(&mut v, 0);
            le64(&mut v, n);
            le64(&mut v, n);
            le64(&mut v, size);
            le64(&mut v, start);
            le32(&mut v, 0x0706_4b50); // locator
            le32(&mut v, 0);
            le64(&mut v, z);
            le32(&mut v, 1);
        }
        le32(&mut v, 0x0605_4b50);
        le16(&mut v, 0);
        le16(&mut v, 0);
        let sat = |v: u64, m: u64| if z64 { m } else { v }; // with a ZIP64 directory the old fields hold the markers
        le16(&mut v, sat(n, 0xFFFF) as u16);
        le16(&mut v, sat(n, 0xFFFF) as u16);
        le32(&mut v, sat(size, U32_MAX) as u32);
        le32(&mut v, sat(start, U32_MAX) as u32);
        le16(&mut v, 0);
        self.put(&v)?;
        self.w.flush()?;
        Ok(self.w)
    }
}

#[allow(clippy::too_many_arguments)]
fn local_header(h: &mut Vec<u8>, name: &str, time: (u16, u16), method: u16, crc: u32, csize: u32, usize: u32, stream: bool) {
    le32(h, 0x0403_4b50);
    le16(h, if stream { 45 } else { 20 });
    le16(h, 0x0800 | if stream { 8 } else { 0 });
    le16(h, method);
    le16(h, time.0);
    le16(h, time.1);
    le32(h, crc);
    le32(h, csize);
    le32(h, usize);
    le16(h, name.len() as u16);
    le16(h, if stream { 20 } else { 0 });
    h.extend_from_slice(name.as_bytes());
    if stream {
        le16(h, 1); // zip64 extra: the real sizes follow in the data descriptor
        le16(h, 16);
        le64(h, 0);
        le64(h, 0);
    }
}

/// (DOS time, DOS date) of the file's modification, in local time.
pub fn dos_time(p: &Path) -> (u16, u16) {
    use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    let t = fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let Some(t) = t else { return (0, 0x21) };
    let ft100 = t.as_secs() * 10_000_000 + (t.subsec_nanos() / 100) as u64 + 116_444_736_000_000_000;
    let (ft, mut utc, mut st) = (FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 }, unsafe { std::mem::zeroed::<SYSTEMTIME>() }, unsafe { std::mem::zeroed::<SYSTEMTIME>() });
    unsafe {
        // the offset of that day, as in the list: summer time differs from today's in winter
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut st) == 0 || st.wYear < 1980 {
            return (0, 0x21);
        }
    }
    ((st.wHour << 11) | (st.wMinute << 5) | (st.wSecond / 2), ((st.wYear - 1980) << 9) | (st.wMonth << 5) | st.wDay)
}

/// The moment a (DOS time, DOS date) pair stands for (local time); None for "no time" (date 0 or the 1980-01-01 placeholder).
pub(super) fn from_dos(t: (u16, u16)) -> Option<SystemTime> {
    use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime}};
    let (tm, dt) = t;
    if dt == 0 || (dt == 0x21 && tm == 0) {
        return None;
    }
    let st = SYSTEMTIME { wYear: (dt >> 9) + 1980, wMonth: (dt >> 5) & 15, wDayOfWeek: 0, wDay: dt & 31, wHour: tm >> 11, wMinute: (tm >> 5) & 63, wSecond: (tm & 31) * 2, wMilliseconds: 0 };
    let (mut day, mut utc) = unsafe { (std::mem::zeroed::<SYSTEMTIME>(), std::mem::zeroed::<FILETIME>()) };
    unsafe {
        if TzSpecificLocalTimeToSystemTime(std::ptr::null(), &st, &mut day) == 0 || SystemTimeToFileTime(&day, &mut utc) == 0 {
            return None;
        }
    }
    let t100 = (utc.dwHighDateTime as u64) << 32 | utc.dwLowDateTime as u64;
    t100.checked_sub(116_444_736_000_000_000).map(|x| UNIX_EPOCH + Duration::from_nanos(x * 100))
}

pub(crate) fn set_mtime(path: &Path, t: SystemTime) {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_FLAG_BACKUP_SEMANTICS lets a folder be opened too
    if let Ok(f) = fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(fs::exact(path)) {
        let _ = f.set_modified(t);
    }
}
