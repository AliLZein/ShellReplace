//! topbar: widgets: the network speed, read away from the bar's thread.
use super::{busy, cpu_times, mem_load};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NetUnit {
    Auto,
    MegaBytes,
    MegaBits,
}

impl NetUnit {
    pub(super) fn from_opt(v: u32) -> Self {
        match v {
            2 => Self::MegaBytes,
            3 => Self::MegaBits,
            _ => Self::Auto,
        }
    }
}

/// Format a transfer rate (bytes/sec) in the chosen unit, keeping width bounded for `sample`.
pub(super) fn format_rate(bytes: u64, unit: NetUnit) -> String {
    let b = bytes as f64;
    match unit {
        NetUnit::Auto => {
            if bytes < 1000 { format!("{bytes}B") }
            else if b < 1000.0 * 1024.0 { format!("{:.0}K", b / 1024.0) }
            else if b < 10.0 * 1048576.0 { format!("{:.1}M", b / 1048576.0) }
            else { format!("{:.0}M", (b / 1048576.0).min(999.0)) }
        }
        NetUnit::MegaBytes => {
            let mb = b / 1_048_576.0;
            if mb < 9.95 { format!("{mb:.1}MB/s") }
            else { format!("{:.0}MB/s", mb.min(999.0)) }
        }
        NetUnit::MegaBits => {
            let mbps = b * 8.0 / 1_000_000.0;
            if mbps < 9.95 { format!("{mbps:.1}Mb/s") }
            else { format!("{:.0}Mb/s", mbps.min(9999.0)) }
        }
    }
}

pub(super) type Octets = (std::time::Instant, u64, u64); // when, bytes in, bytes out
pub(super) type Rates = Option<(Octets, Option<(u64, u64)>)>; // a reader's last octets and the rates (in, out) it showed with them

/// The last octets. Windows takes 20 to 35 ms to list the adapters: a worker does it, and this asks it for the next ones.
pub(super) fn net_octets() -> Option<Octets> {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static LAST: Mutex<Option<Octets>> = Mutex::new(None);
    crate::shared::spawn_one(&BUSY, || {
        let (rx, tx) = read_octets();
        *LAST.lock().unwrap() = Some((std::time::Instant::now(), rx, tx));
    });
    *LAST.lock().unwrap()
}

/// Bytes a second since the reader's last look; None until there were two. No newer octets yet: the same rates again.
pub(super) fn rates(last: &mut Rates, now: Option<Octets>) -> Option<(u64, u64)> {
    let (t, rx, tx) = now?;
    match *last {
        Some(((t0, r0, x0), _)) if t > t0 => {
            let per_s = |b: u64, a: u64| (b.saturating_sub(a) as f64 / (t - t0).as_secs_f64()) as u64;
            *last = Some(((t, rx, tx), Some((per_s(rx, r0), per_s(tx, x0)))));
        }
        None => *last = Some(((t, rx, tx), None)),
        _ => {}
    }
    last.and_then(|l| l.1)
}

/// Bytes received and sent by the physical adapters that are up (virtual ones would count the same traffic twice).
fn read_octets() -> (u64, u64) {
    use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    let (mut rx, mut tx) = (0u64, 0u64);
    unsafe {
        if GetIfTable2(&mut t) != 0 || t.is_null() {
            return (0, 0);
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        for r in rows.iter().filter(|r| r.OperStatus == 1 && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0) {
            rx += r.InOctets;
            tx += r.OutOctets;
        }
        FreeMibTable(t as _);
    }
    (rx, tx)
}

#[test]
fn rates_need_two_readings_and_stay_until_the_next() {
    let t = std::time::Instant::now();
    let at = |s, rx, tx| Some((t + std::time::Duration::from_secs(s), rx, tx));
    let mut last = None;
    assert_eq!(rates(&mut last, None), None); // the worker has not answered yet
    assert_eq!(rates(&mut last, at(0, 1000, 500)), None);
    assert_eq!(rates(&mut last, at(2, 5000, 700)), Some((2000, 100)));
    assert_eq!(rates(&mut last, at(2, 5000, 700)), Some((2000, 100))); // the same octets: not a sudden zero
    assert_eq!(rates(&mut last, at(3, 0, 700)), Some((0, 0))); // an adapter went away
}

/// The island's line, "CPU 12%  RAM 40%  ↓2K ↑15K", read at most once a second. It keeps its own last readings: the
/// bar's pills keep theirs, and two readers of one pair would each measure only part of the interval.
pub(crate) fn island_stats() -> String {
    type Last = (std::time::Instant, (u64, u64), NetUnit, String);
    static NET: Mutex<Rates> = Mutex::new(None);
    static LAST: Mutex<Option<Last>> = Mutex::new(None);
    let unit = NetUnit::from_opt(crate::opt(crate::Opt::NetWidget));
    let mut last = LAST.lock().unwrap();
    let now = std::time::Instant::now();
    if let Some(l) = last.as_ref().filter(|l| l.2 == unit && now.duration_since(l.0).as_millis() < 1000) {
        return l.3.clone();
    }
    let (cpu, net, mem) = (cpu_times(), rates(&mut NET.lock().unwrap(), net_octets()), mem_load());
    // a rate needs two readings
    let load = last.as_ref().map_or("–".into(), |l| format!("{}%", busy(l.1, cpu)));
    let (down, up) = net.map_or(("–".into(), "–".into()), |(d, u)| (format_rate(d, unit), format_rate(u, unit)));
    let text = format!("CPU {load}   RAM {mem}%   ↓{down} ↑{up}");
    *last = Some((now, cpu, unit, text.clone()));
    text
}

#[cfg(test)]
mod unit_tests {
    use super::{NetUnit, format_rate};

    #[test]
    fn net_unit_opt_mapping_preserves_legacy_on_value() {
        assert_eq!(NetUnit::from_opt(0), NetUnit::Auto);
        assert_eq!(NetUnit::from_opt(1), NetUnit::Auto);
        assert_eq!(NetUnit::from_opt(2), NetUnit::MegaBytes);
        assert_eq!(NetUnit::from_opt(3), NetUnit::MegaBits);
        assert_eq!(NetUnit::from_opt(99), NetUnit::Auto);
    }

    #[test]
    fn format_rate_supports_auto_mb_per_s_and_mbits_per_s() {
        assert_eq!(format_rate(0, NetUnit::Auto), "0B");
        assert_eq!(format_rate(34 * 1024, NetUnit::Auto), "34K");
        assert_eq!(format_rate(1_500_000, NetUnit::Auto), "1.4M");

        assert_eq!(format_rate(0, NetUnit::MegaBytes), "0.0MB/s");
        assert_eq!(format_rate(524_288, NetUnit::MegaBytes), "0.5MB/s");
        assert_eq!(format_rate(1_500_000, NetUnit::MegaBytes), "1.4MB/s");
        assert_eq!(format_rate(10_433_331, NetUnit::MegaBytes), "9.9MB/s");
        assert_eq!(format_rate(10_433_332, NetUnit::MegaBytes), "10MB/s");
        assert_eq!(format_rate(120 * 1_048_576, NetUnit::MegaBytes), "120MB/s");
        assert_eq!(format_rate(u64::MAX, NetUnit::MegaBytes), "999MB/s");

        assert_eq!(format_rate(0, NetUnit::MegaBits), "0.0Mb/s");
        assert_eq!(format_rate(500_000, NetUnit::MegaBits), "4.0Mb/s");
        assert_eq!(format_rate(1_243_749, NetUnit::MegaBits), "9.9Mb/s");
        assert_eq!(format_rate(1_243_750, NetUnit::MegaBits), "10Mb/s");
        assert_eq!(format_rate(125_000_000, NetUnit::MegaBits), "1000Mb/s");
        assert_eq!(format_rate(u64::MAX, NetUnit::MegaBits), "9999Mb/s");
    }
}
