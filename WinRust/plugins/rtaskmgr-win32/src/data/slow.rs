//! То, что опрос читает не каждый такт или может ждать другую программу, диск или драйвер: службы, заголовки окон,
//! зависшие окна, пользователи, сведения о дисках, файлы процессов, температура GPU. Идёт в потоке опроса (`gather`), не в окне.
use crate::{gpu, hw, suspect, sys};
use std::collections::{HashMap, HashSet};
use sysinfo::System;

type Luid = (u32, i32);

/// Что помнит опрос между тактами.
#[derive(Default)]
pub struct Slow {
    /// Видеоадаптеры (LUID, производитель), чью температуру читать; пусто — не читать.
    pub(super) temps_of: Vec<(Luid, u32)>,
    ticks: u32,
    secs: f64,
    prev: f64,
    nvml: Option<hw::Nvml>,
    nvml_tried: bool,
    /// По PID: сколько проверок подряд файла нет, и секунда следующей проверки.
    files: HashMap<u32, (u8, f64)>,
    /// Набор номеров физических дисков с прошлого такта — при смене перечитываем топологию пулов.
    last_disks: Vec<u32>,
    /// Cached `(start_time, owner)` per PID; `None` is cached too so protected processes are not re-queried every tick.
    users: HashMap<u32, (u64, Option<String>)>,
    /// Last-queried drive letters per physical disk number.
    disks: HashMap<u32, String>,
}

/// `None` — на этом такте не читалось, остаётся прежнее.
#[derive(Default)]
pub(super) struct SlowSample {
    pub svcs: Option<Vec<sys::Svc>>,
    pub titles: Option<HashMap<u32, String>>,
    pub storage: Option<hw::StorageTopology>,
    pub hung: Vec<(u32, String)>,
    pub temps: HashMap<Luid, f32>,
    /// Процессы, файла которых нет.
    pub gone: HashSet<u32>,
    /// Only newly-resolved or PID-reused process owners.
    pub new_users: HashMap<u32, Option<String>>,
    /// Only newly-seen or letter-changed disk metadata.
    pub disk_meta: HashMap<u32, (hw::DiskInfo, u64)>,
}

impl Slow {
    pub(super) fn read(&mut self, dt: f64, sys: &System, disks: &[crate::perf::DiskSample]) -> SlowSample {
        self.pass(dt);
        let disks_changed = !self.last_disks.iter().copied().eq(disks.iter().map(|d| d.number));
        if disks_changed {
            self.last_disks = disks.iter().map(|d| d.number).collect();
        }
        let disk_keys: Vec<(u32, &str)> = disks.iter().map(|d| (d.number, d.letters.as_str())).collect();
        let storage = (self.every(30.0) || disks_changed).then(hw::discover_topology);
        let fmt_map = storage.as_ref().map(|t| &t.formatted_by_disk);
        let disk_meta = disk_meta_with(
            &mut self.disks,
            &disk_keys,
            |num| match fmt_map.and_then(|m| m.get(&num).copied()) {
                Some(f) => hw::disk_info_for_formatted(num, Some(f)),
                None => hw::disk_info_for(num),
            },
            hw::volumes_total,
        );
        SlowSample {
            svcs: self.every(5.0).then(sys::services),
            titles: self.every(2.0).then(sys::window_titles),
            storage,
            hung: sys::hung_windows(),
            temps: self.temps(),
            gone: self.gone(sys.processes().values().map(|p| (p.pid().as_u32(), p.exe().map(|e| e.display().to_string()).unwrap_or_default()))),
            new_users: resolve_users_with(&mut self.users, sys.processes().values().map(|p| (p.pid().as_u32(), p.start_time())), sys::process_user),
            disk_meta,
        }
    }

    fn pass(&mut self, dt: f64) {
        self.ticks += 1;
        self.prev = self.secs;
        self.secs += dt;
    }

    /// Как `Data::every`: на первом такте, и когда счёт секунд перешёл кратное `period`.
    fn every(&self, period: f64) -> bool {
        self.ticks == 1 || (self.prev / period).floor() != (self.secs / period).floor()
    }

    fn temps(&mut self) -> HashMap<Luid, f32> {
        let mut out = HashMap::new();
        for &(luid, vendor) in &self.temps_of {
            let mut t = gpu::temperature(luid);
            if t.is_none() && vendor == 0x10DE {
                // запасной путь для NVIDIA, если драйвер не отдаёт температуру через D3DKMT
                if !self.nvml_tried {
                    self.nvml_tried = true;
                    self.nvml = hw::Nvml::new();
                }
                t = self.nvml.as_ref().and_then(|n| n.temp()).map(|t| t as f32);
            }
            out.extend(t.map(|t| (luid, t)));
        }
        out
    }

    /// «Файла нет» подтверждаем двумя проверками подряд (через 3 с), иначе проверяем раз в минуту.
    fn gone(&mut self, procs: impl Iterator<Item = (u32, String)>) -> HashSet<u32> {
        let mut was = std::mem::take(&mut self.files); // завершившиеся процессы не переходят в новый список
        let mut gone = HashSet::new();
        for (pid, exe) in procs {
            let (mut missing, mut next) = was.remove(&pid).unwrap_or((0, 0.0));
            if self.secs >= next {
                missing = if suspect::file_missing(&exe) { missing.saturating_add(1) } else { 0 };
                next = self.secs + if missing == 1 { 3.0 } else { 60.0 };
            }
            if missing >= 2 {
                gone.insert(pid);
            }
            self.files.insert(pid, (missing, next));
        }
        gone
    }
}

fn resolve_users_with(
    cache: &mut HashMap<u32, (u64, Option<String>)>,
    procs: impl Iterator<Item = (u32, u64)>,
    mut lookup: impl FnMut(u32) -> Option<String>,
) -> HashMap<u32, Option<String>> {
    let mut prev = std::mem::take(cache);
    let mut resolved = HashMap::new();
    for (pid, start_time) in procs {
        if let Some((prev_start, user)) = prev.remove(&pid) {
            if prev_start == start_time {
                cache.insert(pid, (prev_start, user));
                continue;
            }
        }
        let user = lookup(pid);
        resolved.insert(pid, user.clone());
        cache.insert(pid, (start_time, user));
    }
    resolved
}

fn disk_meta_with(
    known: &mut HashMap<u32, String>,
    disks: &[(u32, &str)],
    mut read_info: impl FnMut(u32) -> hw::DiskInfo,
    mut read_vols: impl FnMut(&str) -> u64,
) -> HashMap<u32, (hw::DiskInfo, u64)> {
    if disks.is_empty() {
        return HashMap::new();
    }
    known.retain(|n, _| disks.iter().any(|&(num, _)| num == *n));
    let mut out = HashMap::new();
    for &(num, letters) in disks {
        if known.get(&num).map(String::as_str) == Some(letters) {
            continue;
        }
        let info = read_info(num);
        let formatted = read_vols(letters);
        known.insert(num, letters.to_string());
        out.insert(num, (info, formatted));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_users_caches_by_pid_and_start_time_and_drops_exited() {
        let mut cache = HashMap::new();
        let mut calls = Vec::new();

        // First pass resolves both Some and None owners.
        let r1 = resolve_users_with(&mut cache, [(10, 100), (20, 200)].into_iter(), |pid| {
            calls.push(pid);
            if pid == 10 { Some("alice".into()) } else { None }
        });
        assert_eq!(r1, HashMap::from([(10, Some("alice".into())), (20, None)]));
        assert_eq!(calls, vec![10, 20]);

        // Same (pid, start_time) performs zero lookups (including cached None).
        calls.clear();
        let r2 = resolve_users_with(&mut cache, [(10, 100), (20, 200)].into_iter(), |pid| {
            calls.push(pid);
            Some("unexpected".into())
        });
        assert!(r2.is_empty());
        assert!(calls.is_empty());

        // PID reuse (changed start_time) re-queries only reused PIDs.
        let r3 = resolve_users_with(&mut cache, [(10, 101), (20, 201)].into_iter(), |pid| {
            calls.push(pid);
            if pid == 10 { None } else { Some("bob".into()) }
        });
        assert_eq!(r3, HashMap::from([(10, None), (20, Some("bob".into()))]));
        assert_eq!(calls, vec![10, 20]);

        // Exited PID 10 is dropped, so when it reappears with the same start_time it is re-queried.
        calls.clear();
        let r4 = resolve_users_with(&mut cache, [(20, 201)].into_iter(), |pid| {
            calls.push(pid);
            Some("unexpected".into())
        });
        assert!(r4.is_empty() && calls.is_empty());

        let r5 = resolve_users_with(&mut cache, [(10, 101), (20, 201)].into_iter(), |pid| {
            calls.push(pid);
            Some("carol".into())
        });
        assert_eq!(r5, HashMap::from([(10, Some("carol".into()))]));
        assert_eq!(calls, vec![10]);
    }

    #[test]
    fn disk_meta_queries_new_changed_and_replugged_disks_only() {
        let mut known = HashMap::new();
        let mut info_calls = Vec::new();
        let mut vol_calls = Vec::new();
        let mk_info = |n: u32, model: &str| hw::DiskInfo { number: n, model: model.into(), ..Default::default() };

        let m1 = disk_meta_with(
            &mut known,
            &[(0, "C:"), (1, "D:")],
            |n| { info_calls.push(n); mk_info(n, &format!("d{n}")) },
            |l| { vol_calls.push(l.to_string()); l.len() as u64 * 10 },
        );
        assert_eq!(info_calls, vec![0, 1]);
        assert_eq!(vol_calls, vec!["C:", "D:"]);
        assert_eq!(m1[&0].0.model, "d0");
        assert_eq!(m1[&0].1, 20);
        assert_eq!(m1[&1].0.model, "d1");
        assert_eq!(m1[&1].1, 20);

        // Unchanged disks perform zero queries.
        info_calls.clear();
        vol_calls.clear();
        let m2 = disk_meta_with(
            &mut known,
            &[(0, "C:"), (1, "D:")],
            |n| { info_calls.push(n); mk_info(n, "bad") },
            |l| { vol_calls.push(l.to_string()); 0 },
        );
        assert!(m2.is_empty() && info_calls.is_empty() && vol_calls.is_empty());

        // Letter change re-queries only that disk.
        let m3 = disk_meta_with(
            &mut known,
            &[(0, "C: E:"), (1, "D:")],
            |n| { info_calls.push(n); mk_info(n, "d0-new") },
            |l| { vol_calls.push(l.to_string()); 500 },
        );
        assert_eq!(info_calls, vec![0]);
        assert_eq!(vol_calls, vec!["C: E:"]);
        assert_eq!(m3.len(), 1);
        assert_eq!(m3[&0].0.model, "d0-new");
        assert_eq!(m3[&0].1, 500);

        // Transient empty PDH sample preserves known disks.
        info_calls.clear();
        vol_calls.clear();
        let m4 = disk_meta_with(&mut known, &[], |n| { info_calls.push(n); mk_info(n, "bad") }, |l| { vol_calls.push(l.to_string()); 0 });
        assert!(m4.is_empty() && info_calls.is_empty() && vol_calls.is_empty());
        let m5 = disk_meta_with(
            &mut known,
            &[(0, "C: E:"), (1, "D:")],
            |n| { info_calls.push(n); mk_info(n, "bad") },
            |l| { vol_calls.push(l.to_string()); 0 },
        );
        assert!(m5.is_empty() && info_calls.is_empty() && vol_calls.is_empty());

        // Unplugging disk 1 forgets it so re-plugging re-queries only disk 1.
        let m6 = disk_meta_with(
            &mut known,
            &[(0, "C: E:")],
            |n| { info_calls.push(n); mk_info(n, "bad") },
            |l| { vol_calls.push(l.to_string()); 0 },
        );
        assert!(m6.is_empty() && info_calls.is_empty() && vol_calls.is_empty());
        let m7 = disk_meta_with(
            &mut known,
            &[(0, "C: E:"), (1, "D:")],
            |n| { info_calls.push(n); mk_info(n, "d1-replugged") },
            |l| { vol_calls.push(l.to_string()); 777 },
        );
        assert_eq!(info_calls, vec![1]);
        assert_eq!(vol_calls, vec!["D:"]);
        assert_eq!(m7.len(), 1);
        assert_eq!(m7[&1].0.model, "d1-replugged");
        assert_eq!(m7[&1].1, 777);
    }

    #[test]
    fn periods_count_seconds_not_ticks() {
        let mut s = Slow::default();
        s.pass(0.5);
        assert!(s.every(2.0), "the first tick reads everything");
        let read: Vec<bool> = (0..6).map(|_| { s.pass(0.5); s.every(2.0) }).collect();
        assert_eq!(read, [false, false, true, false, false, false]);
    }

    #[test]
    fn a_missing_file_takes_two_looks() {
        let procs = || [(7, r"C:\no\such\file.exe".to_string()), (8, String::new())].into_iter();
        let mut s = Slow::default();
        s.pass(1.0);
        assert!(s.gone(procs()).is_empty());
        s.pass(1.0);
        assert!(s.gone(procs()).is_empty(), "not looked again yet");
        s.pass(3.0);
        assert_eq!(s.gone(procs()), HashSet::from([7]));
        s.gone(std::iter::empty());
        assert!(s.files.is_empty());
    }
}
