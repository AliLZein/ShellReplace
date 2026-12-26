//! Сводка счётчиков GPU за один проход: каждый массив PDH читается один раз за такт.
//!
//! An adapter has many engines, each with its own 0–100% (3D, Copy, two of VideoEncode ...), and the counter has an instance
//! per process and engine. As in Windows' Task Manager the load is that of the busiest engine: only the shares of the
//! processes within one engine are added, never two engines or two adapters.
use super::*;

/// Заполняет поля GPU в `s` из экземпляров `GPU Engine(*)`, `GPU Adapter Memory(*)\Dedicated Usage` и `...\Shared Usage`.
pub(super) fn fold(eng: &[(String, f64)], ded: &[(String, f64)], shr: &[(String, f64)], s: &mut Sample) {
    // "luid_0x00000000_0x0000E4F8_phys_0_eng_3_engtype_Copy" names an engine
    let mut engines: HashMap<&str, f64> = HashMap::new();
    for (name, v) in eng {
        *engines.entry(&name[name.find("luid_").unwrap_or(0)..]).or_default() += v;
        if let Some(pid) = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok()) {
            let e = s.gpu_by_pid.entry(pid).or_insert(0.0);
            *e = e.max(v.min(100.0) as f32);
        }
    }
    let raise = |m: &mut HashMap<String, f32>, ty: &str, v: f32| match m.get_mut(ty) {
        Some(e) => *e = e.max(v),
        None => {
            m.insert(ty.to_string(), v);
        }
    };
    for (engine, v) in engines {
        let (ty, v) = (engine.rsplit("engtype_").next().unwrap_or(""), v.min(100.0) as f32);
        s.gpu_total = s.gpu_total.max(v);
        raise(&mut s.gpu_types, ty, v);
        if let Some(l) = parse_luid(engine) {
            let g = s.gpus.entry(l).or_default();
            g.total = g.total.max(v);
            raise(&mut g.types, ty, v);
        }
    }
    s.gpu_ded = ded.iter().map(|x| x.1).sum::<f64>() as u64;
    s.gpu_shr = shr.iter().map(|x| x.1).sum::<f64>() as u64;
    for (name, v) in ded {
        if let Some(l) = parse_luid(name) {
            s.gpus.entry(l).or_default().ded += *v as u64;
        }
    }
    for (name, v) in shr {
        if let Some(l) = parse_luid(name) {
            s.gpus.entry(l).or_default().shr += *v as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NVIDIA: &str = "luid_0x00000000_0x0000E4F8";
    const INTEL: &str = "luid_0x00000000_0x0001A2B3";

    fn eng(pid: u32, luid: &str, n: u32, ty: &str, v: f64) -> (String, f64) {
        (format!("pid_{pid}_{luid}_phys_0_eng_{n}_engtype_{ty}"), v)
    }

    #[test]
    fn processes_add_up_within_one_engine_only() {
        let mut s = Sample::default();
        fold(&[
            eng(4, NVIDIA, 0, "3D", 40.0), eng(9, NVIDIA, 0, "3D", 20.0),
            eng(9, NVIDIA, 6, "VideoEncode", 30.0), eng(9, NVIDIA, 7, "VideoEncode", 50.0), // two encoders of one card
            eng(4, INTEL, 0, "3D", 45.0), // the 3D engine of the other card
        ], &[], &[], &mut s);
        assert_eq!(s.gpu_total, 60.0); // adding both cards said 105, cut to 100
        assert_eq!((s.gpu_types["3D"], s.gpu_types["VideoEncode"]), (60.0, 50.0));
        assert_eq!((s.gpu_by_pid[&4], s.gpu_by_pid[&9]), (45.0, 50.0));
        let (nvidia, intel) = (&s.gpus[&(0xE4F8, 0)], &s.gpus[&(0x1A2B3, 0)]);
        assert_eq!((nvidia.total, nvidia.types["3D"], nvidia.types["VideoEncode"]), (60.0, 60.0, 50.0));
        assert_eq!((intel.total, intel.types.len()), (45.0, 1));
    }

    #[test]
    fn values_are_cut_at_100_and_odd_names_do_no_harm() {
        let mut s = Sample::default();
        fold(&[eng(9, NVIDIA, 0, "3D", 250.0), ("garbage without fields".into(), 3.5), ("pid_x_luid_bad_engtype_3D".into(), 1.25)], &[], &[], &mut s);
        assert_eq!((s.gpu_total, s.gpu_by_pid[&9]), (100.0, 100.0));
        assert_eq!((s.gpus.len(), s.gpu_by_pid.len()), (1, 1));
    }

    #[test]
    fn memory_is_summed_per_adapter() {
        let mut s = Sample::default();
        let part = |luid: &str, v: f64| (format!("{luid}_phys_0"), v);
        fold(&[], &[part(NVIDIA, 1.9e9), part(INTEL, 5.5e8), ("nope".into(), 12.0)], &[part(NVIDIA, 3.3e8), part(NVIDIA, 2.0)], &mut s);
        assert_eq!((s.gpu_ded, s.gpu_shr), (2_450_000_012, 330_000_002));
        assert_eq!((s.gpus[&(0xE4F8, 0)].ded, s.gpus[&(0xE4F8, 0)].shr), (1_900_000_000, 330_000_002));
        assert_eq!(s.gpus[&(0x1A2B3, 0)].ded, 550_000_000);
    }

    #[test]
    fn empty_counters_give_an_empty_sample() {
        let mut s = Sample::default();
        fold(&[], &[], &[], &mut s);
        assert_eq!((s.gpu_total, s.gpu_ded, s.gpu_shr), (0.0, 0, 0));
        assert!(s.gpu_types.is_empty() && s.gpu_by_pid.is_empty() && s.gpus.is_empty());
    }
}
