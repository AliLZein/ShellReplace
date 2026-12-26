//! Системные показатели для страницы «Производительность»: счётчики PDH (диск, сеть, GPU),
//! сведения о процессоре/памяти и т.п.
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::System::Performance::*;

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Хэндл счётчика как usize: `Perf` создаётся в фоновом потоке и живёт в UI-потоке (#1790), а сырой указатель
/// не дал бы отправить его между потоками. Тип тот же, что у PDH_HCOUNTER.
struct Counter(usize);

pub struct Perf {
    query: usize, // PDH_HQUERY; usize по той же причине, что и у Counter
    disk_read: Option<Counter>,
    disk_write: Option<Counter>,
    disk_lat: Option<Counter>,
    disk_idle_a: Option<Counter>, // по каждому физическому диску (PhysicalDisk(*))
    disk_read_a: Option<Counter>,
    disk_write_a: Option<Counter>,
    disk_lat_a: Option<Counter>,
    mem_mod: Option<Counter>,
    mem_sb_res: Option<Counter>,
    mem_sb_norm: Option<Counter>,
    mem_sb_core: Option<Counter>,
    mem_free: Option<Counter>,
    gpu_eng: Option<Counter>,
    gpu_ded: Option<Counter>,
    gpu_shr: Option<Counter>,
    net_rx: Option<Counter>,
    net_tx: Option<Counter>,
    net_bw: Option<Counter>,
    cpu_perf: Option<Counter>,
}

#[derive(Clone, Default, Debug)]
pub struct NetIf {
    pub name: String,
    pub rx: f64, // байт/с
    pub tx: f64,
    pub bw: f64, // бит/с
}

/// Показатели одного видеоадаптера (по LUID).
#[derive(Clone, Default, Debug)]
pub struct GpuSample {
    pub types: HashMap<String, f32>, // загрузка по типам движков: 3D, Copy, VideoEncode, VideoDecode ...
    pub total: f32,
    pub ded: u64, // байт
    pub shr: u64,
}

/// Показатели одного физического диска.
#[derive(Clone, Default, Debug)]
pub struct DiskSample {
    pub number: u32,
    pub letters: String, // «C:» или «D: E:»
    pub active: f32,
    pub rd: f64,
    pub wr: f64,
    pub ms: f32,
}

#[derive(Clone, Default)]
pub struct Sample {
    pub gpus: HashMap<(u32, i32), GpuSample>,
    pub disks: Vec<DiskSample>,
    pub nics: Vec<NetIf>,
    pub mem_modified: u64,
    pub mem_standby: u64,
    pub mem_free: u64,
    pub disk_active: f32, // % of the busiest disk
    pub disk_read: f64,   // байт/с
    pub disk_write: f64,
    pub disk_ms: f32, // средний отклик, мс
    pub gpu_total: f32,
    pub gpu_types: HashMap<String, f32>, // загрузка по типам движков: 3D, Copy, VideoEncode, VideoDecode ...
    pub gpu_by_pid: HashMap<u32, f32>,
    pub gpu_ded: u64, // байт
    pub gpu_shr: u64,
    pub net: Option<NetIf>,
    pub net_util: f32, // % пропускной способности самого загруженного интерфейса
    pub cpu_perf: f32, // % от базовой частоты
}

/// LUID из имени экземпляра счётчика: `..._luid_0x00000000_0x0000E4F8_...` -> (низкая часть, высокая часть).
pub fn parse_luid(name: &str) -> Option<(u32, i32)> {
    let rest = name.split("luid_0x").nth(1)?;
    let mut it = rest.split('_');
    let high = u32::from_str_radix(it.next()?, 16).ok()?;
    let low = u32::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok()?;
    Some((low, high as i32))
}

impl Perf {
    pub fn new() -> Option<Perf> {
        unsafe {
            let mut query: PDH_HQUERY = null_mut();
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                return None;
            }
            let add = |path: &str| -> Option<Counter> {
                let mut c: PDH_HCOUNTER = null_mut();
                (PdhAddEnglishCounterW(query, wide(path).as_ptr(), 0, &mut c) == 0).then_some(Counter(c as usize))
            };
            let p = Perf {
                query: query as usize,
                disk_read: add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
                disk_write: add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
                disk_lat: add(r"\PhysicalDisk(_Total)\Avg. Disk sec/Transfer"),
                disk_idle_a: add(r"\PhysicalDisk(*)\% Idle Time"),
                disk_read_a: add(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
                disk_write_a: add(r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
                disk_lat_a: add(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer"),
                mem_mod: add(r"\Memory\Modified Page List Bytes"),
                mem_sb_res: add(r"\Memory\Standby Cache Reserve Bytes"),
                mem_sb_norm: add(r"\Memory\Standby Cache Normal Priority Bytes"),
                mem_sb_core: add(r"\Memory\Standby Cache Core Bytes"),
                mem_free: add(r"\Memory\Free & Zero Page List Bytes"),
                gpu_eng: add(r"\GPU Engine(*)\Utilization Percentage"),
                gpu_ded: add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                gpu_shr: add(r"\GPU Adapter Memory(*)\Shared Usage"),
                net_rx: add(r"\Network Interface(*)\Bytes Received/sec"),
                net_tx: add(r"\Network Interface(*)\Bytes Sent/sec"),
                net_bw: add(r"\Network Interface(*)\Current Bandwidth"),
                cpu_perf: add(r"\Processor Information(_Total)\% Processor Performance"),
            };
            PdhCollectQueryData(query); // первый сбор нужен как точка отсчёта для скоростей
            Some(p)
        }
    }

    fn value(c: &Option<Counter>) -> f64 {
        let Some(c) = c else { return 0.0 };
        unsafe {
            let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
            if PdhGetFormattedCounterValue(c.0 as PDH_HCOUNTER, PDH_FMT_DOUBLE, null_mut(), &mut v) == 0 && v.CStatus == 0 {
                v.Anonymous.doubleValue
            } else {
                0.0
            }
        }
    }

    /// Все экземпляры счётчика с подстановкой (*): (имя экземпляра, значение).
    fn array(c: &Option<Counter>) -> Vec<(String, f64)> {
        let Some(c) = c else { return vec![] };
        unsafe {
            let (mut size, mut count) = (0u32, 0u32);
            let rc = PdhGetFormattedCounterArrayW(c.0 as PDH_HCOUNTER, PDH_FMT_DOUBLE, &mut size, &mut count, null_mut());
            if rc != PDH_MORE_DATA || size == 0 {
                return vec![];
            }
            let mut buf = vec![0u64; size as usize / 8 + 8]; // u64 — выравнивание под структуры
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(c.0 as PDH_HCOUNTER, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
                return vec![];
            }
            (0..count as usize)
                .filter_map(|i| {
                    let it = &*items.add(i);
                    if it.szName.is_null() || it.FmtValue.CStatus != 0 {
                        return None;
                    }
                    let mut n = 0;
                    while *it.szName.add(n) != 0 {
                        n += 1;
                    }
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n));
                    Some((name, it.FmtValue.Anonymous.doubleValue))
                })
                .collect()
        }
    }

    pub fn sample(&mut self) -> Sample {
        unsafe { PdhCollectQueryData(self.query as PDH_HQUERY) };
        let mut s = Sample {
            disk_read: Self::value(&self.disk_read),
            disk_write: Self::value(&self.disk_write),
            disk_ms: (Self::value(&self.disk_lat) * 1000.0) as f32,
            cpu_perf: Self::value(&self.cpu_perf) as f32,
            ..Default::default()
        };
        // каждый массив GPU читается из PDH один раз: общая сводка и сводка по адаптерам берутся из одних данных
        gpu::fold(&Self::array(&self.gpu_eng), &Self::array(&self.gpu_ded), &Self::array(&self.gpu_shr), &mut s);

        disk::fold(Self::array(&self.disk_idle_a), Self::array(&self.disk_read_a), Self::array(&self.disk_write_a), Self::array(&self.disk_lat_a), &mut s);

        // состав памяти
        s.mem_modified = Self::value(&self.mem_mod) as u64;
        s.mem_standby = (Self::value(&self.mem_sb_res) + Self::value(&self.mem_sb_norm) + Self::value(&self.mem_sb_core)) as u64;
        s.mem_free = Self::value(&self.mem_free) as u64;

        let (rx, tx, bw) = (Self::array(&self.net_rx), Self::array(&self.net_tx), Self::array(&self.net_bw));
        let tx: HashMap<String, f64> = tx.into_iter().collect();
        let bw: HashMap<String, f64> = bw.into_iter().collect();
        let bad = |n: &str| {
            let l = n.to_lowercase();
            l.contains("loopback") || l.contains("isatap") || l.contains("teredo") || l.contains("pseudo") || l.contains("6to4")
        };
        let mut best: Option<NetIf> = None;
        for (name, r) in rx.into_iter().filter(|(n, _)| !bad(n)) {
            let cand = NetIf { rx: r, tx: tx.get(&name).copied().unwrap_or(0.0), bw: bw.get(&name).copied().unwrap_or(0.0), name };
            if cand.bw > 0.0 {
                s.nics.push(cand.clone());
            }
            let better = best.as_ref().is_none_or(|b| (cand.rx + cand.tx, cand.bw) > (b.rx + b.tx, b.bw));
            if better && cand.bw > 0.0 {
                best = Some(cand);
            }
        }
        if let Some(b) = &best {
            s.net_util = ((b.rx + b.tx) * 8.0 / b.bw * 100.0).clamp(0.0, 100.0) as f32;
        }
        s.net = best;
        s
    }
}

impl Drop for Perf {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query as PDH_HQUERY) };
    }
}


mod disk;
mod gpu;
mod sysinfo;
pub use sysinfo::{MemInfo, SysInfo, mem_info, static_info, uptime_secs};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luid_is_parsed_from_counter_instance_names() {
        assert_eq!(parse_luid("pid_4_luid_0x00000000_0x0000E4F8_phys_0_eng_0_engtype_3D"), Some((0xE4F8, 0)));
        assert_eq!(parse_luid("luid_0x00000001_0x0000F4C0_phys_0"), Some((0xF4C0, 1)));
        assert_eq!(parse_luid("no luid here"), None);
    }

    #[test]
    fn pdh_counters_work_and_system_info_is_sane() {
        let mut p = Perf::new().expect("PDH доступен");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let s = p.sample();
        assert!((0.0..=100.0).contains(&s.disk_active));
        assert!((0.0..=100.0).contains(&s.gpu_total));
        let i = static_info();
        assert!(i.base_mhz > 500 && i.sockets >= 1 && i.l2 > 0, "base={} sockets={} l2={}", i.base_mhz, i.sockets, i.l2);
        let m = mem_info();
        assert!(m.processes > 10 && m.threads > m.processes && m.commit_limit > 0);
        assert!(uptime_secs() > 10);
        assert!(!s.disks.is_empty(), "PhysicalDisk(*) должен вернуть хотя бы один диск");
        assert!(s.disks.iter().any(|d| d.letters.contains("C:")), "{:?}", s.disks);
        assert!(s.mem_free > 0 && s.mem_standby > 0, "состав памяти: free={} standby={}", s.mem_free, s.mem_standby);
        eprintln!("disks={:?}\nnics={:?}\ngpus={:?}\nmem mod={}MB standby={}MB free={}MB", s.disks, s.nics.iter().map(|n| &n.name).collect::<Vec<_>>(), s.gpus, s.mem_modified >> 20, s.mem_standby >> 20, s.mem_free >> 20);
        eprintln!("base={}MHz perf={:.0}% sockets={} L1={}K L2={}K L3={}K virt={} gpu='{}'", i.base_mhz, s.cpu_perf, i.sockets, i.l1 / 1024, i.l2 / 1024, i.l3 / 1024, i.virt, i.gpu_name);
        eprintln!("disk active={:.0}% rd={:.0} wr={:.0} lat={:.2}ms | gpu={:.0}% ded={}MB shr={}MB pids={} | net={:?} util={:.2}%", s.disk_active, s.disk_read, s.disk_write, s.disk_ms, s.gpu_total, s.gpu_ded >> 20, s.gpu_shr >> 20, s.gpu_by_pid.len(), s.net, s.net_util);
        eprintln!("commit={}/{}MB cache={}MB paged={}MB nonpaged={}MB procs={} threads={} handles={}", m.commit_total >> 20, m.commit_limit >> 20, m.cache >> 20, m.paged >> 20, m.nonpaged >> 20, m.processes, m.threads, m.handles);
    }
}
