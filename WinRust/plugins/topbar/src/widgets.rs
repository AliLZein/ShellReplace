//! topbar: widgets: the built-in processor and memory ones (#205) and the mods'. The `widget` blocks of the mods run in rs-launcher (with the user's normal rights, never in this
//! elevated bar); their texts arrive in %LOCALAPPDATA%\WinRust\widgets.txt, one per line, rewritten only when one
//! changes. They sit as small pills between the tray icons and the system group. Not on a side bar: text does not fit.
//!
//! A pill keeps the room it was given. `Layout` takes the widgets' width off the row (`sys.0 - widgets::width()`), and the
//! tray, the button width and the start of the row are laid out from that number. Measuring the text as it is at the
//! moment made "CPU 9%" and "CPU 100%" two different widths, so the whole bar (icons included) jumped sideways every time
//! the value was repainted (#466).
use super::*;
use std::sync::Mutex;

mod draw;
mod net;
mod parts;
pub(crate) use net::island_stats;
use net::{NetUnit, Rates, format_rate, net_octets, rates};
use parts::sample;

static TEXTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STAMP: Mutex<Option<std::time::SystemTime>> = Mutex::new(None);

fn file() -> Option<PathBuf> {
    winrust_common::mods::widgets_file()
}

static OWN: Mutex<Vec<String>> = Mutex::new(Vec::new()); // the built-in ones, left of the mods'
static TIMES: Mutex<(u64, u64)> = Mutex::new((0, 0)); // (idle, total) processor time at the last look

/// Percent busy between two (idle, total) readings.
fn busy(was: (u64, u64), now: (u64, u64)) -> u64 {
    let (idle, total) = (now.0.saturating_sub(was.0), now.1.saturating_sub(was.1));
    if total == 0 { 0 } else { (total.saturating_sub(idle) * 100 + total / 2) / total }
}

/// Busy percent of the graphics card as Task Manager counts it: the processes of one engine add up, the busiest engine wins.
fn gpu_sample() -> u32 {
    use windows_sys::Win32::System::Performance::*;
    static QUERY: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
    let &Some((query, counter)) = QUERY.get_or_init(|| unsafe {
        let (mut q, mut c) = (std::ptr::null_mut(), std::ptr::null_mut());
        let path = wide(r"\GPU Engine(*)\Utilization Percentage");
        (PdhOpenQueryW(null(), 0, &mut q) == 0 && PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) == 0).then_some((q as usize, c as usize))
    }) else { return 0 };
    unsafe {
        if PdhCollectQueryData(query as _) != 0 {
            return 0;
        }
        let (mut size, mut count) = (0u32, 0u32);
        if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut()) != PDH_MORE_DATA || size == 0 {
            return 0;
        }
        let mut buf = vec![0u64; size as usize / 8 + 8]; // u64: the alignment the items need
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
            return 0;
        }
        busiest_engine((0..count as usize).filter_map(|i| {
            let it = &*items.add(i);
            if it.szName.is_null() || it.FmtValue.CStatus != 0 {
                return None;
            }
            let n = (0..).take_while(|&n| *it.szName.add(n) != 0).count();
            Some((String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n)), it.FmtValue.Anonymous.doubleValue))
        }))
    }
}

/// The GPU percent as the bar shows it: `gpu_sample` runs on a worker, this hands back the last answer. PDH costs
/// about a millisecond and grows with the number of GPU processes, so the bar's thread must not pay it every second.
fn gpu_load() -> u32 {
    static LAST: Mutex<Option<u32>> = Mutex::new(None);
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    cached_sample(&LAST, &BUSY, gpu_sample)
}

/// Hand back `last`'s cached value while a worker runs `sample` to refresh it; `busy` keeps the refreshes from
/// overlapping. The same shape as the network widget's `net_octets`: a slow system read stays off the caller's thread.
fn cached_sample(last: &'static Mutex<Option<u32>>, busy: &'static std::sync::atomic::AtomicBool, sample: impl Fn() -> u32 + Send + 'static) -> u32 {
    crate::shared::spawn_one(busy, move || {
        let v = sample();
        *last.lock().unwrap() = Some(v);
    });
    last.lock().unwrap().unwrap_or(0)
}

/// Instances are "pid_1_luid_A_B_phys_0_eng_3_engtype_3D": one engine is everything after the process id.
fn busiest_engine(items: impl Iterator<Item = (String, f64)>) -> u32 {
    let mut sum = std::collections::HashMap::new();
    for (name, v) in items {
        let engine = name.find("luid_").map_or(name.as_str(), |i| &name[i..]).to_string();
        *sum.entry(engine).or_insert(0.0) += v;
    }
    sum.into_values().fold(0.0, f64::max).clamp(0.0, 100.0).round() as u32
}

#[cfg(test)]
mod gpu_tests {
    #[test]
    fn processes_of_one_engine_add_up() {
        let v = [("pid_1_luid_A_eng_0_engtype_3D", 20.0), ("pid_2_luid_A_eng_0_engtype_3D", 30.0), ("pid_1_luid_A_eng_1_engtype_Copy", 40.0)];
        assert_eq!(super::busiest_engine(v.iter().map(|&(n, x)| (n.to_string(), x))), 50);
    }

    #[test]
    fn a_slow_read_is_handed_back_from_the_cache_while_a_worker_fills_it() {
        static LAST: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);
        static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        *LAST.lock().unwrap() = Some(7); // as if an earlier sample had landed
        let start = std::time::Instant::now();
        let v = super::cached_sample(&LAST, &BUSY, || { std::thread::sleep(std::time::Duration::from_millis(60)); 9 });
        assert_eq!(v, 7, "the cached answer, not the slow sample");
        assert!(start.elapsed() < std::time::Duration::from_millis(60), "the read did not wait for the slow sampler");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while *LAST.lock().unwrap() != Some(9) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(*LAST.lock().unwrap(), Some(9), "the worker landed the slow sample in the background");
    }
}

fn net_text(mode: u32) -> String {
    static LAST: Mutex<Rates> = Mutex::new(None);
    let unit = NetUnit::from_opt(mode);
    let (down, up) = rates(&mut LAST.lock().unwrap(), net_octets()).unwrap_or((0, 0));
    format!("↓{} ↑{}", format_rate(down, unit), format_rate(up, unit))
}

const HISTORY: usize = 6;
static LOAD: Mutex<[u8; HISTORY]> = Mutex::new([0; HISTORY]);

fn record(samples: &mut [u8; HISTORY], percent: u8) -> bool {
    let before = *samples;
    samples.rotate_left(1);
    samples[HISTORY - 1] = percent;
    *samples != before
}

pub(crate) fn meter_width() -> i32 {
    if crate::opt(Opt::CpuWidget) == 2 && !vert() && !second::hides().widgets { sc(30) } else { 0 }
}

pub(crate) fn cpu_tip() -> String {
    format!("CPU {}%", LOAD.lock().unwrap()[HISTORY - 1])
}

// Six one-second samples, newest at the right. A faint full-height track shows the scale.
unsafe fn paint_meter(dc: HDC, left: i32, mid: i32, w: i32) {
    let p = pal();
    let samples = *LOAD.lock().unwrap();
    let h = sc(18);
    let start = left + (w - sc(23)) / 2;
    for (i, &pct) in samples.iter().enumerate() {
        let x = i as i32 * 4;
        let r = RECT { left: start + sc(x), right: start + sc(x + 3), top: mid - h / 2, bottom: mid - h / 2 + h };
        fill(dc, r, mix(p.bg, p.text, 0.14), sc(2));
        let height = ((h * pct as i32 + 50) / 100).max(sc(2));
        let color = if i == HISTORY - 1 { p.text } else { p.accent };
        fill(dc, RECT { top: r.bottom - height, ..r }, color, sc(2));
    }
}

/// (idle, total) processor time so far.
fn cpu_times() -> (u64, u64) {
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    let mut t: [FILETIME; 3] = unsafe { zeroed() };
    let [idle, kernel, user] = &mut t;
    unsafe { GetSystemTimes(idle, kernel, user) };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    (n(&t[0]), n(&t[1]) + n(&t[2])) // kernel time includes the idle time
}

/// Percent of the physical memory in use.
fn mem_load() -> u32 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    m.dwMemoryLoad
}

fn own() -> (Vec<String>, bool) {
    let mut changed = false;
    let mut v = Vec::new();
    let mut cpu: Option<String> = None;
    if crate::opt(Opt::CpuWidget) != 0 {
        let now = cpu_times();
        let was = std::mem::replace(&mut *TIMES.lock().unwrap(), now);
        let pct = busy(was, now) as u8;
        if crate::opt(Opt::CpuWidget) == 2 {
            changed = record(&mut LOAD.lock().unwrap(), pct);
        } else {
            cpu = Some(format!("CPU {pct}%"));
        }
    }
    let mut ram: Option<String> = None;
    if crate::opt(Opt::MemWidget) != 0 {
        ram = Some(format!("RAM {}%", mem_load()));
    }
    // compact (the default off): CPU and RAM share one pill, CPU over RAM, instead of two pills of the row
    match (cpu, ram) {
        (Some(c), Some(r)) if crate::opt(Opt::CompactStats) != 0 => v.push(format!("{c}\n{r}")),
        (c, r) => {
            v.extend(c);
            v.extend(r);
        }
    }
    if crate::opt(Opt::GpuWidget) != 0 {
        v.push(format!("GPU {}%", gpu_load()));
    }
    let net_mode = crate::opt(Opt::NetWidget);
    static LAST_NET: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if LAST_NET.swap(net_mode, std::sync::atomic::Ordering::Relaxed) != net_mode {
        SLOTS.lock().unwrap().clear();
    }
    if net_mode != 0 {
        v.push(net_text(net_mode));
    }
    (v, changed)
}

/// What the bar being drawn or measured shows: nothing on another monitor's dock whose widgets are hidden.
fn texts() -> Vec<String> {
    if second::hides().widgets {
        return Vec::new();
    }
    let mut v = OWN.lock().unwrap().clone();
    v.extend(TEXTS.lock().unwrap().iter().cloned());
    v
}

/// Once a second: true when a widget's text changed.
pub(crate) fn poll() -> bool {
    let (new, meter_changed) = own();
    let changed = std::mem::replace(&mut *OWN.lock().unwrap(), new.clone()) != new;
    poll_mods() | changed | meter_changed
}

/// Reads the file again when it changed; true when the texts did.
fn poll_mods() -> bool {
    let Some(f) = file() else { return false };
    let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
    if *STAMP.lock().unwrap() == stamp {
        return false;
    }
    *STAMP.lock().unwrap() = stamp;
    let new = parse(&std::fs::read_to_string(&f).unwrap_or_default());
    let mut t = TEXTS.lock().unwrap();
    let changed = *t != new;
    *t = new;
    changed
}

/// At most 6 widgets of at most 40 characters: a mod must not push the tray off the bar.
fn parse(s: &str) -> Vec<String> {
    winrust_common::mods::parse_widgets(s)
}

const PAD: i32 = 10; // inside a pill, each side
const GAP: i32 = 4;

type Latched = std::collections::BTreeMap<i32, Vec<i32>>;
/// The pill widths by the digit cell they were latched at: bars on monitors of different scales must not reset each other's.
static SLOTS: Mutex<Latched> = Mutex::new(Latched::new());

/// The entry of `cell` for `n` pills, measured afresh for a new scale or face, or another set of widgets.
fn latched(all: &mut Latched, cell: i32, n: usize) -> &mut Vec<i32> {
    let widths = all.entry(cell).or_default();
    if widths.len() != n {
        *widths = vec![0; n];
    }
    widths
}

/// Pill widths for these texts: whole digit cells, and never smaller than a pill has already been in this run, so a value
/// that gains or loses a digit (or a mod that rewrites its text) cannot resize anything on the bar.
fn slots(dc: HDC, f: HFONT, t: &[String]) -> Vec<i32> {
    let cell = unsafe { text_size(dc, f, "0").0.max(1) };
    let mut all = SLOTS.lock().unwrap();
    let widths = latched(&mut all, cell, t.len());
    for (i, s) in t.iter().enumerate() {
        let sam = sample(s);
        let want = if let Some(p) = winrust_common::mods::parts::decode(s) {
            (unsafe { draw::content_width(dc, f, &p) }) + 2 * sc(PAD)
        } else if sam.contains('\n') {
            sam.lines().map(|l| unsafe { text_size(dc, f, l).0 }).max().unwrap_or(0) + 2 * sc(PAD)
        } else {
            (unsafe { text_size(dc, f, sam).0 }) + 2 * sc(PAD)
        };
        let want = (want + cell - 1) / cell * cell; // a digit more is a whole cell, never half of one
        widths[i] = widths[i].max(want);
    }
    widths.clone()
}

/// The width the widgets take on the bar (0 without any, or on a side bar).
pub(crate) fn width() -> i32 {
    let t = texts();
    if t.is_empty() || vert() {
        return meter_width();
    }
    unsafe {
        let [_, f_small, _, _] = bar_fonts();
        let dc = CreateCompatibleDC(null_mut());
        let w: i32 = slots(dc, f_small, &t).iter().map(|w| w + sc(GAP)).sum::<i32>() + sc(GAP);
        DeleteDC(dc);
        w + meter_width()
    }
}

pub(crate) unsafe fn paint(dc: HDC, x0: i32, top: i32, bot: i32) {
    if !vert() { paint_for(dc, x0, top, bot, style().glass(), bar_alpha()); }
}

pub(crate) unsafe fn paint_for(dc: HDC, x0: i32, top: i32, bot: i32, glass: bool, alpha: u8) {
    let meter = meter_width();
    if meter > 0 { paint_meter(dc, x0, (top + bot) / 2, meter); }
    let t = texts();
    if t.is_empty() { return; }
    let [_, f_small, _, _] = bar_fonts();
    let ws = slots(dc, f_small, &t); // the widths `width()` gave the layout: a pill keeps its size when it is repainted
    let mut x = x0 + meter + sc(GAP);
    let (pt, pb) = (top + sc(4), bot - sc(4));
    for (i, s) in t.iter().enumerate() {
        let w = ws.get(i).copied().unwrap_or(0);
        let r = RECT { left: x, top: pt, right: x + w, bottom: pb };
        let pill = mix(pal().bg, pal().hover, 0.8);
        if glass { crate::mac::wash(dc, r, 0.1, sc(8)); } else if alpha == 255 { fill(dc, r, pill, sc(8)); }
        SelectObject(dc, f_small);
        if let Some(p) = winrust_common::mods::parts::decode(s) {
            draw::pill(dc, f_small, &p, RECT { left: x + sc(PAD), top: pt, right: x + w - sc(PAD), bottom: pb }, pill);
        } else if s.contains('\n') {
            // the compact pill: one line per reading, each centred in its own half, never overlapping
            let slot = (pb - pt) / s.lines().count() as i32;
            for (k, l) in s.lines().enumerate() {
                let lt = pt + k as i32 * slot;
                text(dc, l, RECT { top: lt, bottom: lt + slot, ..r }, pal().text, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
        } else {
            text(dc, s, r, pal().text, DT_CENTER);
        }
        x = r.right + sc(GAP);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rates_are_short() {
        let rate = |b| super::format_rate(b, super::NetUnit::Auto);
        assert_eq!(rate(0), "0B");
        assert_eq!(rate(999), "999B");
        assert_eq!(rate(1000), "1K");
        assert_eq!(rate(34 * 1024), "34K");
        assert_eq!(rate(1_500_000), "1.4M");
        assert_eq!(rate(120 * 1048576), "120M");
        assert_eq!(rate(u64::MAX), "999M");
    }

    #[test]
    fn processor_load_is_the_share_not_idle() {
        assert_eq!(super::busy((100, 200), (150, 400)), 75);
        assert_eq!(super::busy((0, 0), (0, 0)), 0);
    }

    #[test]
    fn meter_keeps_six_samples_and_stops_repainting_at_rest() {
        let mut samples = [0; super::HISTORY];
        for v in [100, 0, 25, 50, 75, 99, 30] {
            assert!(super::record(&mut samples, v));
        }
        assert_eq!(samples, [0, 25, 50, 75, 99, 30]);
        for _ in 0..5 { assert!(super::record(&mut samples, 30)); }
        assert!(!super::record(&mut samples, 30));
    }

    #[test]
    fn caps() {
        let many = (0..9).map(|i| format!("w{i}")).collect::<Vec<_>>().join("\n");
        assert_eq!(super::parse(&many).len(), 6);
        assert_eq!(super::parse(&"x".repeat(80))[0].chars().count(), 40);
        assert_eq!(super::parse("\n  \nCPU 5%\n"), vec!["CPU 5%"]);
    }

    #[test]
    fn a_built_in_pill_is_measured_at_its_widest() {
        // 9% and 100% must be the same pill: the layout takes its width, so the value must not move the tray
        assert_eq!(super::sample("CPU 9%"), "CPU 100%");
        assert_eq!(super::sample("RAM 7%"), "RAM 100%");
        assert_eq!(super::sample("CPU 100%"), "CPU 100%");
        assert_eq!(super::sample("12:30"), "12:30"); // a mod's own text is taken as it is
    }

    #[test]
    fn bars_of_different_scales_keep_their_own_widths() {
        let mut all = super::Latched::new();
        super::latched(&mut all, 7, 2)[0] = 70;
        super::latched(&mut all, 10, 2)[0] = 100;
        assert_eq!(*super::latched(&mut all, 7, 2), [70, 0], "the other bar's scale leaves these alone");
        assert_eq!(*super::latched(&mut all, 7, 3), [0, 0, 0], "another set of widgets");
        assert_eq!(*super::latched(&mut all, 10, 2), [100, 0]);
    }

    #[test]
    fn the_compact_pill_is_measured_at_both_lines_widest() {
        assert_eq!(super::sample("CPU 9%\nRAM 7%"), "CPU 100%\nRAM 100%");
        assert!(super::sample("CPU 9%\nRAM 7%").lines().all(|l| super::sample(l) == l)); // each line already stands at its widest
    }
}
