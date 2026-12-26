//! Synthesized StableBit DrivePool pool state and pure per-tick metric aggregation from member disks.
use std::collections::VecDeque;
use crate::{hw::PoolTopology, perf::DiskSample};
use super::push;

/// One synthesized DrivePool pool volume on the Performance page.
#[derive(Clone, Default, Debug)]
pub struct PoolState {
    pub disk_number: Option<u32>,
    pub model: String,
    pub letters: String,
    pub capacity: u64,
    pub free: u64,
    pub members: Vec<u32>,
    pub active: f32,
    pub rd: f64,
    pub wr: f64,
    pub ms: f32,
    pub s_active: VecDeque<f32>,
    pub s_rd: VecDeque<f32>, // MB/s
    pub s_wr: VecDeque<f32>, // MB/s
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct PoolTick {
    pub active: f32,
    pub rd: f64,
    pub wr: f64,
    pub ms: f32,
}

/// Aggregates a pool's per-tick metrics from its already-collected member PDH `DiskSample`s (zero extra I/O):
/// - `active`: max of member active percentages (busiest member)
/// - `rd`, `wr`: sum of member read/write bytes/sec
/// - `ms`: throughput-weighted average response time across active members (max when throughput is 0)
pub fn aggregate_pool_sample(members: &[u32], samples: &[DiskSample]) -> PoolTick {
    let mut out = PoolTick::default();
    let (mut weight_sum, mut weighted_ms, mut max_ms) = (0.0f64, 0.0f64, 0.0f32);
    for &num in members {
        let Some(ds) = samples.iter().find(|s| s.number == num) else { continue };
        out.active = out.active.max(ds.active);
        out.rd += ds.rd;
        out.wr += ds.wr;
        let w = ds.rd + ds.wr;
        if w > 0.0 {
            weight_sum += w;
            weighted_ms += w * ds.ms as f64;
        }
        if ds.active > 0.0 || ds.ms > 0.0 {
            max_ms = max_ms.max(ds.ms);
        }
    }
    out.ms = if weight_sum > 0.0 { (weighted_ms / weight_sum) as f32 } else { max_ms };
    out
}

fn same_pool(a: &PoolState, b: &PoolTopology) -> bool {
    (a.disk_number.is_some() && a.disk_number == b.disk_number)
        || (!a.letters.is_empty() && a.letters.eq_ignore_ascii_case(&b.letters))
}

/// Reconciles live `PoolState` entries with a fresh slow-cadence topology snapshot while preserving graph history.
pub(super) fn reconcile_pools(existing: &mut Vec<PoolState>, topo: &[PoolTopology]) {
    let mut old = std::mem::take(existing);
    for t in topo {
        let mut st = old.iter().position(|p| same_pool(p, t)).map(|i| old.remove(i)).unwrap_or_default();
        st.disk_number = t.disk_number;
        st.model = t.model.clone();
        st.letters = t.letters.clone();
        st.capacity = t.capacity;
        st.free = t.free;
        st.members = t.members.clone();
        existing.push(st);
    }
}

/// Updates every pool's current values and graph series from the current tick's physical disk samples.
pub(super) fn update_pools(pools: &mut [PoolState], samples: &[DiskSample]) {
    for p in pools {
        let t = aggregate_pool_sample(&p.members, samples);
        (p.active, p.rd, p.wr, p.ms) = (t.active, t.rd, t.wr, t.ms);
        push(&mut p.s_active, t.active);
        push(&mut p.s_rd, (t.rd / 1_048_576.0) as f32);
        push(&mut p.s_wr, (t.wr / 1_048_576.0) as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(number: u32, active: f32, rd: f64, wr: f64, ms: f32) -> DiskSample {
        DiskSample { number, letters: String::new(), active, rd, wr, ms }
    }

    #[test]
    fn pool_aggregation_uses_max_active_sum_throughput_and_weighted_latency() {
        let samples = vec![
            sample(0, 20.0, 100.0, 0.0, 2.0),
            sample(1, 85.0, 300.0, 0.0, 10.0),
            sample(2, 99.0, 999.0, 999.0, 50.0), // non-member disk ignored
        ];
        let agg = aggregate_pool_sample(&[0, 1], &samples);
        assert_eq!(agg.active, 85.0);
        assert_eq!(agg.rd, 400.0);
        assert_eq!(agg.wr, 0.0);
        // (100*2 + 300*10) / 400 = 8.0 ms
        assert!((agg.ms - 8.0).abs() < 1e-4, "ms={}", agg.ms);
    }

    #[test]
    fn pool_aggregation_handles_empty_missing_and_zero_throughput_members() {
        assert_eq!(aggregate_pool_sample(&[], &[]), PoolTick::default());
        let samples = vec![sample(0, 15.0, 0.0, 0.0, 4.5)];
        // Missing member 9 is ignored; zero-throughput member falls back to max latency.
        let agg = aggregate_pool_sample(&[0, 9], &samples);
        assert_eq!(agg.active, 15.0);
        assert_eq!(agg.rd, 0.0);
        assert_eq!(agg.wr, 0.0);
        assert_eq!(agg.ms, 4.5);
    }

    #[test]
    fn reconcile_preserves_history_across_topology_refreshes() {
        let mut pools = vec![PoolState {
            disk_number: Some(4),
            letters: "H:".into(),
            s_active: VecDeque::from([12.0, 34.0]),
            ..Default::default()
        }];
        let topo = vec![PoolTopology {
            disk_number: Some(4),
            model: "StableBit DrivePool".into(),
            letters: "H:".into(),
            capacity: 8 << 40,
            free: 3 << 40,
            members: vec![0, 1],
        }];
        reconcile_pools(&mut pools, &topo);
        assert_eq!(pools.len(), 1);
        assert_eq!(pools[0].s_active, VecDeque::from([12.0, 34.0]));
        assert_eq!(pools[0].members, vec![0, 1]);
        assert_eq!(pools[0].capacity, 8 << 40);
    }
}
