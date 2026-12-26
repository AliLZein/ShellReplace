//! CPU usage sampling from kernel processor counters and the times the kernel gives for every process at once.
//! Avoids sysinfo's `.with_cpu()` (which calls `GetSystemTimes` once per process) and duplicate PDH CPU queries.
use crate::sys;
use std::collections::HashMap;

/// CPU readings gathered on the worker thread for one tick.
#[derive(Default)]
pub struct CpuSample {
    pub(super) proc_cpu: HashMap<u32, f32>,
    pub(super) total: f32,
    pub(super) kernel: f32,
    pub(super) cores: Vec<(f32, f32)>,
    pub(super) dpc_pct: f32,
    pub(super) intr_pct: f32,
    pub(super) has_prev: bool,
}

/// Previous-tick processor and process counters kept inside `Sources`.
#[derive(Default)]
pub struct CpuReader {
    /// Two buffers swapped each tick so sampling allocates no new per-core vector.
    prev: Vec<sys::Spi>,
    now: Vec<sys::Spi>,
    prev_fold: Option<sys::Spi>,
    procs: ProcCpu,
}

impl CpuReader {
    pub(super) fn read(&mut self, usage: &HashMap<u32, sys::Usage>) -> CpuSample {
        // PID 0 is the time the processors had nothing to do
        self.read_with(usage.keys().copied(), sys::cpu_times_each, |pid| usage.get(&pid).filter(|_| pid != 0).map(|u| (u.born, u.cpu)))
    }

    fn read_with(
        &mut self,
        pids: impl IntoIterator<Item = u32>,
        mut read_cores: impl FnMut(&mut Vec<sys::Spi>) -> bool,
        read_proc: impl FnMut(u32) -> Option<(u64, u64)>,
    ) -> CpuSample {
        let now = read_cores(&mut self.now).then(|| sys::fold_cpu_times(&self.now));
        let mut out = CpuSample::default();
        let mut global_delta = 0u64;
        if let (Some(fa), Some(fb)) = (self.prev_fold, now) {
            let (ta, tb) = (sys::totals(&fa), sys::totals(&fb));
            global_delta = (tb.0 - ta.0).max(0) as u64;
            (out.dpc_pct, out.intr_pct) = sys::dpc_share(ta, tb);
            (out.total, out.kernel) = sys::core_load(&fa, &fb);
            out.cores = self.prev.iter().zip(&self.now).map(|(x, y)| sys::core_load(x, y)).collect();
        }
        self.prev_fold = now;
        out.has_prev = self.prev_fold.is_some();
        std::mem::swap(&mut self.prev, &mut self.now);
        out.proc_cpu = self.procs.sample(pids, global_delta, read_proc);
        out
    }
}

/// Tracks each process's previous `(creation_time, kernel_plus_user)`.
#[derive(Default)]
struct ProcCpu {
    prev: HashMap<u32, (u64, u64)>,
}

impl ProcCpu {
    fn sample(
        &mut self,
        pids: impl IntoIterator<Item = u32>,
        global_delta: u64,
        mut read: impl FnMut(u32) -> Option<(u64, u64)>,
    ) -> HashMap<u32, f32> {
        let pids = pids.into_iter();
        let cap = pids.size_hint().0;
        let mut prev = std::mem::replace(&mut self.prev, HashMap::with_capacity(cap));
        let mut out = HashMap::with_capacity(cap);
        for pid in pids {
            let pct = match read(pid) {
                Some(now) => {
                    let p = prev.remove(&pid).map_or(0.0, |old| proc_cpu_pct(old, now, global_delta));
                    self.prev.insert(pid, now);
                    p
                }
                None => 0.0,
            };
            out.insert(pid, pct);
        }
        out
    }
}

/// Process CPU share across all logical cores (including idle), matching the old `cpu_usage() / cores`.
fn proc_cpu_pct(prev: (u64, u64), now: (u64, u64), global_delta: u64) -> f32 {
    if prev.0 != now.0 || global_delta == 0 {
        return 0.0;
    }
    let used = now.1.saturating_sub(prev.1) as f64;
    (100.0 * used / global_delta as f64).clamp(0.0, 100.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_cpu_is_share_of_all_cpus_and_ignores_new_or_reused_pids() {
        assert_eq!(proc_cpu_pct((10, 100), (10, 350), 1000), 25.0);
        assert_eq!(proc_cpu_pct((10, 100), (11, 350), 1000), 0.0); // PID reused
        assert_eq!(proc_cpu_pct((10, 100), (10, 350), 0), 0.0);
        assert_eq!(proc_cpu_pct((10, 500), (10, 400), 1000), 0.0); // backwards counter
        assert_eq!(proc_cpu_pct((10, 100), (10, 1500), 1000), 100.0); // clamped
    }

    #[test]
    fn tracker_updates_live_pids_and_forgets_dead_or_unreadable_ones() {
        let mut t = ProcCpu::default();
        let snap1 = HashMap::from([(1, (10, 100)), (2, (20, 50)), (3, (30, 80))]);
        let r1 = t.sample([1, 2, 3], 0, |pid| snap1.get(&pid).copied());
        assert_eq!(r1.get(&1), Some(&0.0));
        assert_eq!(t.prev.len(), 3);

        // PID 1 grew by 200/1000; PID 2 exited; PID 3 became unreadable; PID 4 is new.
        let snap2 = HashMap::from([(1, (10, 300)), (4, (40, 90))]);
        let r2 = t.sample([1, 3, 4], 1000, |pid| snap2.get(&pid).copied());
        assert_eq!(r2.get(&1), Some(&20.0));
        assert_eq!(r2.get(&2), None);
        assert_eq!(r2.get(&3), Some(&0.0));
        assert_eq!(r2.get(&4), Some(&0.0));
        assert!(t.prev.contains_key(&1));
        assert!(!t.prev.contains_key(&2));
        assert!(!t.prev.contains_key(&3));
        assert!(t.prev.contains_key(&4));
    }

    #[test]
    fn reader_computes_system_per_core_driver_and_process_cpu_across_ticks() {
        let spi = |idle, kernel, user, dpc, interrupt| sys::Spi { idle, kernel, user, dpc, interrupt, count: 0 };
        let mut r = CpuReader::default();

        // Tick 1 establishes a non-zero baseline (ta.0 = 1000).
        let t1_cores = [spi(500, 500, 0, 0, 0), spi(500, 500, 0, 0, 0)];
        let s1 = r.read_with(
            [1, 2],
            |buf| { buf.clear(); buf.extend_from_slice(&t1_cores); true },
            |pid| (pid == 1).then_some((10, 100)),
        );
        assert_eq!((s1.total, s1.kernel, s1.dpc_pct, s1.intr_pct, s1.has_prev), (0.0, 0.0, 0.0, 0.0, true));
        assert!(s1.cores.is_empty());
        assert_eq!(s1.proc_cpu, HashMap::from([(1, 0.0), (2, 0.0)]));

        // Tick 2: folded tb.0 = 3000, global_delta = 2000; proc 1 adds 500 (25%).
        let t2_cores = [spi(1000, 1200, 300, 20, 10), spi(500, 900, 600, 20, 10)];
        let s2 = r.read_with(
            [1, 2],
            |buf| { buf.clear(); buf.extend_from_slice(&t2_cores); true },
            |pid| (pid == 1).then_some((10, 600)),
        );
        assert_eq!((s2.total, s2.kernel, s2.dpc_pct, s2.intr_pct, s2.has_prev), (75.0, 30.0, 2.0, 1.0, true));
        assert_eq!(s2.cores, vec![(50.0, 20.0), (100.0, 40.0)]);
        assert_eq!(s2.proc_cpu, HashMap::from([(1, 25.0), (2, 0.0)]));

        // Tick 3: kernel query failure clears previous snapshot and returns zeros.
        let s3 = r.read_with([1, 2], |_| false, |pid| (pid == 1).then_some((10, 600)));
        assert_eq!((s3.total, s3.kernel, s3.dpc_pct, s3.intr_pct, s3.has_prev), (0.0, 0.0, 0.0, 0.0, false));
        assert!(s3.cores.is_empty());
        assert_eq!(s3.proc_cpu, HashMap::from([(1, 0.0), (2, 0.0)]));

        // Tick 4 re-establishes baseline; tick 5 confirms buffer swap recovers cleanly.
        let s4 = r.read_with(
            [1, 2],
            |buf| { buf.clear(); buf.extend_from_slice(&t2_cores); true },
            |pid| (pid == 1).then_some((10, 600)),
        );
        assert!(s4.has_prev && s4.cores.is_empty());

        let t5_cores = [spi(1500, 2200, 300, 30, 15), spi(500, 1400, 1100, 30, 15)];
        let s5 = r.read_with(
            [1, 2],
            |buf| { buf.clear(); buf.extend_from_slice(&t5_cores); true },
            |pid| (pid == 1).then_some((10, 800)),
        );
        assert_eq!((s5.total, s5.kernel, s5.dpc_pct, s5.intr_pct, s5.has_prev), (75.0, 50.0, 1.0, 0.5, true));
        assert_eq!(s5.cores, vec![(50.0, 50.0), (100.0, 50.0)]);
        assert_eq!(s5.proc_cpu, HashMap::from([(1, 10.0), (2, 0.0)]));
    }
}
