//! Physical disks from the instances of `PhysicalDisk(*)`: "0 C:", "1 D: E:" and `_Total`.
use super::*;

/// Active time: the share of the time in which the disk had something to do. `% Disk Time` is not that: it is the average
/// queue length times 100, so several requests at once made a half busy disk look like 80 or 100%.
fn active(idle: f64) -> f32 {
    (100.0 - idle).clamp(0.0, 100.0) as f32
}

pub(super) fn fold(idle: Vec<(String, f64)>, rd: Vec<(String, f64)>, wr: Vec<(String, f64)>, lat: Vec<(String, f64)>, s: &mut Sample) {
    let [rd, wr, lat] = [rd, wr, lat].map(|v| v.into_iter().collect::<HashMap<String, f64>>());
    for (name, idle) in idle {
        let (num, letters) = name.split_once(' ').unwrap_or((&name, ""));
        let Ok(number) = num.parse::<u32>() else { continue }; // _Total
        s.disks.push(DiskSample {
            number,
            letters: letters.to_string(),
            active: active(idle),
            rd: rd.get(&name).copied().unwrap_or(0.0),
            wr: wr.get(&name).copied().unwrap_or(0.0),
            ms: (lat.get(&name).copied().unwrap_or(0.0) * 1000.0) as f32,
        });
    }
    s.disks.sort_by_key(|d| d.number);
    // the busiest disk, not the average of `_Total`: an idle second disk must not hide one that is full
    s.disk_active = s.disks.iter().map(|d| d.active).fold(0.0, f32::max);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_time_is_what_is_left_of_the_idle_time() {
        assert_eq!([48.75, 0.0, 100.0].map(active), [51.25, 100.0, 0.0]);
        assert_eq!([100.4, -0.3].map(active), [0.0, 100.0]); // the counter overshoots a little
    }

    #[test]
    fn the_busiest_disk_is_the_total() {
        let v = |v: &[(&str, f64)]| v.iter().map(|(n, x)| (n.to_string(), *x)).collect::<Vec<_>>();
        let mut s = Sample::default();
        fold(v(&[("1 D: E:", 100.0), ("0 C:", 10.0), ("_Total", 55.0), ("2", 60.0)]), v(&[("0 C:", 5e6), ("_Total", 5e6)]), v(&[("1 D: E:", 7.0)]), v(&[("0 C:", 0.004)]), &mut s);
        assert_eq!(s.disk_active, 90.0);
        let got: Vec<_> = s.disks.iter().map(|d| (d.number, d.letters.as_str(), d.active, d.rd, d.wr, d.ms)).collect();
        assert_eq!(got, [(0, "C:", 90.0, 5e6, 0.0, 4.0), (1, "D: E:", 0.0, 0.0, 7.0, 0.0), (2, "", 40.0, 0.0, 0.0, 0.0)]);
    }

    #[test]
    fn no_counters_mean_no_load() {
        let mut s = Sample::default();
        fold(vec![], vec![], vec![], vec![], &mut s);
        assert!(s.disks.is_empty() && s.disk_active == 0.0);
    }
}
