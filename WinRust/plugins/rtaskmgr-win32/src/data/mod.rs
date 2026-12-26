//! Данные системы: процессы, службы, автозагрузка, история, правила, показатели производительности.
//! Не знает ничего об интерфейсе.
use crate::{gpu, hw, perf, net, res::ResCache, startup, store, suspect, sys};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Instant,
};
use store::Rule;
use sysinfo::{CpuRefreshKind, Networks, System};
mod assess;
mod cpu;
mod gather;
mod hints;
pub(crate) mod pools;
mod refresh;
mod slow;
mod warm;

pub use gather::{Gathered, gather};
pub use pools::PoolState;


pub const CAP: usize = 60; // точек на графиках (≈ минута)
/// Постоянная времени сглаживания нагрузки процессов, с: при такте в 1 с это прежнее «среднее за 30 замеров» (2/31).
/// Считается по времени, а не по замерам, чтобы частота обновления не меняла окно усреднения.
pub(super) const EMA_SECS: f64 = 15.0;
pub const CRITICAL: [&str; 8] = ["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe"];

#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: Option<String>,
    pub cmd: String,
    pub start_time: u64,
    pub cpu: f32, // % от всех ядер
    pub avg: f32, // среднее за ~30 с
    pub mem: u64, // private working set, as in Windows' Task Manager
    pub commit: u64, // private bytes: what the process holds of the commit charge (Windows' "Commit size", #404)
    pub disk: f64, // байт/с (чтение+запись)
    pub net: f64,  // байт/с, только при включённом ETW
    pub gpu: f32,  // %
    pub reasons: Vec<suspect::Reason>,
    pub title: Option<String>, // заголовок видимого окна (если есть)
    pub user: String,          // учётная запись; для процессов с недоступным токеном — «СИСТЕМА»
}

#[derive(Default)]
pub struct Series {
    pub cpu: VecDeque<f32>,
    pub mem: VecDeque<f32>,
    pub kernel: VecDeque<f32>, // из загрузки ЦП — доля в режиме ядра
    pub disk: VecDeque<f32>, // активность, %
    pub rd: VecDeque<f32>,   // МБ/с
    pub wr: VecDeque<f32>,
    pub rx: VecDeque<f32>, // Кбит/с
    pub tx: VecDeque<f32>,
    pub gpu: VecDeque<f32>, // общая загрузка (максимум по адаптерам)
    pub cores: Vec<VecDeque<f32>>,
    /// То же по каждому логическому процессору, но только время в режиме ядра.
    pub core_kernel: Vec<VecDeque<f32>>,
}

pub fn push(q: &mut VecDeque<f32>, v: f32) {
    if q.len() == CAP {
        q.pop_front();
    }
    q.push_back(v);
}

/// Ряды одного видеоадаптера.
#[derive(Default)]
pub struct GpuSeries {
    pub total: VecDeque<f32>,
    pub g3d: VecDeque<f32>,
    pub gcopy: VecDeque<f32>,
    pub genc: VecDeque<f32>,
    pub gdec: VecDeque<f32>,
    pub ded: VecDeque<f32>, // МБ
    pub shr: VecDeque<f32>, // МБ
}

pub struct GpuState {
    pub adapter: gpu::Adapter,
    pub reg: hw::GpuReg,
    pub util: f32,
    pub ded_used: u64,
    pub shr_used: u64,
    pub temp: Option<f32>,
    pub series: GpuSeries,
}

/// Один физический диск: сведения и ряды.
pub struct DiskState {
    pub number: u32,
    pub letters: String,
    pub info: hw::DiskInfo,
    pub formatted: u64,
    pub active: f32,
    pub rd: f64,
    pub wr: f64,
    pub ms: f32,
    pub s_active: VecDeque<f32>,
    pub s_rd: VecDeque<f32>, // МБ/с
    pub s_wr: VecDeque<f32>,
}

/// Один сетевой адаптер.
pub struct NicState {
    pub name: String,
    pub rx: f64, // байт/с
    pub tx: f64,
    pub bw: f64, // бит/с
    pub s_rx: VecDeque<f32>, // Кбит/с
    pub s_tx: VecDeque<f32>,
}

#[derive(Default)]
pub(super) struct HistAcc {
    n: u32,
    cpu: f32,
    mem: f32,
    disk: f32,
    net: f32,
}

pub struct Data {
    src: Arc<Mutex<gather::Sources>>,
    /// Из последнего опроса, чтобы отрисовка не ждала идущий: память (байт), процессор.
    pub mem_used: u64,
    pub mem_total: u64,
    pub cpu_brand: String,
    pub cpu_count: usize,
    pub procs: Vec<Proc>,
    ema: HashMap<u32, f32>,
    pub svcs: Vec<sys::Svc>,
    pub svc_pids: HashMap<u32, Vec<String>>,
    /// None: not read yet (`App::load_startup` reads it in the background).
    pub startup: Option<Vec<startup::Item>>,
    pub hist: Vec<Vec<String>>,
    pub series: Series,
    pub rules: Vec<Rule>,
    rule_cnt: HashMap<(usize, u32), u32>,
    acc: HistAcc,
    pub cfg: store::Settings,
    sig: suspect::SigCache,
    assessed: assess::Assessed,
    pub net: HashMap<u32, f64>,
    pub etw: Option<net::Session>,
    /// Готовится в фоновом потоке при запуске (#1790): адаптеры и счётчики PDH.
    warm: Option<std::sync::mpsc::Receiver<warm::WarmInit>>,
    pub sample: perf::Sample,
    pub sysinfo: perf::SysInfo,
    pub meminfo: perf::MemInfo,
    pub res: ResCache,
    pub cpu_total: f32,
    /// Доля загрузки ЦП, пришедшаяся на режим ядра (счётчики ядра), % за такт.
    pub cpu_kernel: f32,
    pub mem_pct: f32,
    pub ticks: u32,
    /// Целые секунды с запуска, накопленные из длительности тактов: по ним идут периодические задачи, а не по номеру
    /// такта, иначе частота обновления ускоряла бы или замедляла их. `prev_secs` — значение до текущего такта.
    pub secs: u32,
    prev_secs: u32,
    sec_carry: f64,
    /// Период такта, мс (из частоты обновления): по нему подписан отрезок времени на графиках.
    pub tick_ms: u32,
    pub is_admin: bool,
    pub efficiency: std::collections::HashSet<u32>, // процессы, которым мы включили режим эффективности
    pub suspended: std::collections::HashSet<u32>,  // процессы, которые мы приостановили
    pub hw_mem: hw::MemHw,
    pub gpus: Vec<GpuState>,
    pub disks: Vec<DiskState>,
    pub pools: Vec<PoolState>,
    pub(super) disk_formatted: HashMap<u32, u64>,
    pub nics: Vec<NicState>,
    user_cache: HashMap<u32, Option<String>>,
    disk_meta: HashMap<u32, (hw::DiskInfo, u64)>,
    /// Температуру GPU читаем, пока открыта страница GPU (или всегда, если включено в параметрах):
    /// опрос драйвера может будить дискретную видеокарту ноутбука.
    pub want_gpu_temp: bool,
    /// Есть ли замер счётчиков процессоров с прошлого такта.
    pub(super) cpu_has_prev: bool,
    /// Доля времени ЦП в DPC и прерываниях (работа драйверов), % за последний такт
    pub dpc_pct: f32,
    pub intr_pct: f32,
    /// Зависшие окна: (PID, заголовок)
    pub hung: Vec<(u32, String)>,
}

pub fn timestamp() -> String {
    let (y, mo, d, h, mi, _) = sys::local_time();
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

pub fn group_key(name: &str) -> String {
    name.to_lowercase()
}

impl Data {
    /// Rule counters are indexed by rule position; edits must invalidate them.
    pub fn reset_rule_timers(&mut self) {
        self.rule_cnt.clear();
    }

    pub fn new(cfg: store::Settings) -> Data {
        let is_admin = sys::is_admin();
        let mut d = Data::new_inner(cfg, is_admin);
        // адаптеры (DXGI/D3D12) и счётчики PDH — в фоне: на UI-потоке это 0.4–0.8 с до первого кадра здесь
        // (замер на этом ПК: адаптеры 402–489 мс, холодный PDH 299 мс), #1790
        d.warm = Some(warm::start());
        d
    }

    fn new_inner(cfg: store::Settings, is_admin: bool) -> Data {
        let mut sys = System::new().expect("sysinfo");
        sys.refresh_cpu_list(CpuRefreshKind::nothing());
        let cpu_count = sys.cpus().len();
        let cpu_brand = sys.cpus().first().map_or(String::new(), |c| c.brand().trim().to_string());
        Data {
            src: Arc::new(Mutex::new(gather::Sources {
                sys,
                nets: Networks::new_with_refreshed_list().expect("сетевые интерфейсы"),
                nets_read: false,
                usage: HashMap::new(),
                moved: HashMap::new(),
                young: vec![],
                perf: None,
                prev: Instant::now(),
                cpu: Default::default(),
                slow: Default::default(),
            })),
            mem_used: 0,
            mem_total: 0,
            cpu_brand,
            cpu_count,
            procs: vec![],
            ema: HashMap::new(),
            svcs: vec![],
            svc_pids: HashMap::new(),
            startup: None,
            hist: vec![],
            series: Series::default(),
            rules: cfg.rules.clone(),
            rule_cnt: HashMap::new(),
            acc: HistAcc::default(),
            etw: if is_admin && cfg.etw { net::start() } else { None },
            cfg,
            sig: suspect::SigCache::new(),
            assessed: Default::default(),
            net: HashMap::new(),
            warm: None,
            sample: perf::Sample::default(),
            sysinfo: perf::static_info(),
            meminfo: perf::MemInfo::default(),
            res: ResCache::new(),
            cpu_total: 0.0,
            cpu_kernel: 0.0,
            mem_pct: 0.0,
            ticks: 0,
            secs: 0,
            prev_secs: 0,
            sec_carry: 0.0,
            tick_ms: 1000,
            is_admin,
            efficiency: Default::default(),
            suspended: Default::default(),
            hw_mem: hw::memory_hw(),
            gpus: vec![],
            disks: vec![],
            pools: vec![],
            disk_formatted: HashMap::new(),
            nics: vec![],
            user_cache: HashMap::new(),
            disk_meta: HashMap::new(),
            want_gpu_temp: false,
            cpu_has_prev: false,
            dpc_pct: 0.0,
            intr_pct: 0.0,
            hung: vec![],
        }
    }

    pub fn load_history(&mut self) {
        self.hist = store::read_history(3000);
    }

    /// Задача «раз в `period` секунд» пришлась на этот такт: на первом такте, и когда счёт секунд перешёл кратное `period`.
    pub fn every(&self, period: u32) -> bool {
        self.ticks == 1 || self.prev_secs / period != self.secs / period
    }

}

pub fn process_cmd(d: &Data, pid: u32) -> String {
    d.procs.iter().find(|p| p.pid == pid).map(|p| p.cmd.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only a child started by the test below runs this helper. It exits when its
    // parent's pipe closes; no existing user process is targeted by the test.
    #[test]
    #[ignore = "helper process for persistent_priority_rules_follow_processes"]
    fn priority_rule_child() {
        use std::io::Read;
        // `cargo test -- --ignored` must not leave a developer waiting on stdin.
        if std::env::var_os("WINRUST_PRIORITY_RULE_TEST_CHILD").is_none() {
            return;
        }
        let mut byte = [0];
        let _ = std::io::stdin().read(&mut byte);
    }

    #[test]
    fn persistent_priority_rules_follow_processes() {
        use std::{os::windows::process::CommandExt, process::{Child, Command, Stdio}};
        use winapi::um::winbase::{BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};
        struct TestChild(Child);
        impl Drop for TestChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let spawn = || TestChild(Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "data::tests::priority_rule_child", "--test-threads=1"])
            .env("WINRUST_PRIORITY_RULE_TEST_CHILD", "1")
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
        let image = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_string();
        let snapshot = |pid| Proc {
            pid, ppid: 0, name: image.to_uppercase(), exe: None, cmd: String::new(), start_time: 0,
            cpu: 0.0, avg: 0.0, mem: 0, commit: 0, disk: 0.0, net: 0.0,
            gpu: 0.0, reasons: vec![], title: None, user: String::new(),
        };
        let child = spawn();
        assert!(sys::set_priority(child.0.id(), NORMAL_PRIORITY_CLASS));
        assert!(!sys::ensure_priority(child.0.id(), "different-image.exe", BELOW_NORMAL_PRIORITY_CLASS));
        assert_eq!(sys::priority_name(child.0.id()), sys::PRIORITIES[2].0);
        let mut d = Data::new(store::Settings::default());
        store::set_priority_rule(&mut d.rules, &image, BELOW_NORMAL_PRIORITY_CLASS);
        // Exercise persistence, then enforce at zero CPU usage (no threshold).
        let mut cfg = store::Settings::default();
        cfg.rules = d.rules.clone();
        d.rules = store::parse(&store::render(&cfg)).rules;
        d.procs = vec![snapshot(child.0.id())];
        d.apply_rules(1);
        assert_eq!(sys::priority_name(child.0.id()), sys::PRIORITIES[1].0);
        assert_eq!(d.rules[0].hits, 1);
        d.apply_rules(5); // minimized/tray cadence, already correct: no extra hit
        assert_eq!(d.rules[0].hits, 1);
        assert!(sys::set_priority(child.0.id(), NORMAL_PRIORITY_CLASS));
        d.apply_rules(5);
        assert_eq!(d.rules[0].hits, 2); // priority drift is corrected
        d.rules[0].enabled = false;
        assert!(sys::set_priority(child.0.id(), NORMAL_PRIORITY_CLASS));
        d.apply_rules(1);
        assert_eq!(sys::priority_name(child.0.id()), sys::PRIORITIES[2].0);
        assert_eq!(d.rules[0].hits, 2);
        d.rules[0].enabled = true;
        d.procs[0].name = "lsass.exe".into();
        d.rules[0].proc = "lsass.exe".into();
        d.apply_rules(1); // protected names are excluded even in a saved rule
        assert_eq!(sys::priority_name(child.0.id()), sys::PRIORITIES[2].0);
        d.rules[0].proc = image.to_lowercase();
        let second = spawn();
        assert!(sys::set_priority(second.0.id(), NORMAL_PRIORITY_CLASS));
        d.procs = vec![snapshot(child.0.id()), snapshot(second.0.id())];
        d.apply_rules(1);
        assert_eq!(d.rules[0].hits, 4); // every matching instance, including a new PID
        assert_eq!(sys::priority_name(second.0.id()), sys::PRIORITIES[1].0);
        d.procs = vec![snapshot(u32::MAX)];
        d.apply_rules(1);
        assert_eq!(d.rules[0].hits, 4); // inaccessible/vanished process is not a success
        d.rules.clear();
        assert!(sys::set_priority(second.0.id(), NORMAL_PRIORITY_CLASS));
        d.procs = vec![snapshot(second.0.id())];
        d.apply_rules(1);
        assert_eq!(sys::priority_name(second.0.id()), sys::PRIORITIES[2].0);

        // Keep an explicit Normal rule from fighting a legacy lowering rule,
        // even when that legacy rule's CPU threshold is exceeded.
        d.rules = store::parse(&format!("rule={image}|-1|0|lower|0")).rules;
        store::set_priority_rule(&mut d.rules, &image, NORMAL_PRIORITY_CLASS);
        d.apply_rules(1);
        assert_eq!(d.rules[0].hits, 0);
        assert_eq!(sys::priority_name(second.0.id()), sys::PRIORITIES[2].0);
        d.rule_cnt.insert((0, second.0.id()), 59);
        d.reset_rule_timers();
        assert!(d.rule_cnt.is_empty());
    }

    #[test]
    fn series_keeps_only_cap_points() {
        let mut q = VecDeque::new();
        for i in 0..(CAP + 30) {
            push(&mut q, i as f32);
        }
        assert_eq!(q.len(), CAP);
        assert_eq!(*q.front().unwrap(), 30.0);
    }

    #[test]
    fn refresh_fills_processes_and_series() {
        let mut d = Data::new(store::Settings::default());
        assert!(d.cpu_count > 0);
        assert!(!d.cpu_brand.is_empty());
        d.refresh();
        assert!(d.series.cpu.is_empty());
        assert!(d.series.cores.is_empty());
        assert!(d.cpu_has_prev);
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let src = d.sources(); // as the window does it: read on another thread, taken in on this one
        let g = std::thread::spawn(move || gather(&src)).join().unwrap();
        d.apply(g);
        assert!(d.cpu_count > 0 && !d.cpu_brand.is_empty() && d.cpu_has_prev);
        assert!((0.0..=100.0).contains(&d.cpu_total) && (0.0..=100.0).contains(&d.cpu_kernel));
        assert!(d.procs.len() > 20);
        assert!(d.procs.iter().any(|p| p.pid == std::process::id()));
        assert!(d.procs.iter().all(|p| (0.0..=100.0).contains(&p.cpu)));
        assert!(d.ema.contains_key(&std::process::id()));
        assert_eq!(d.series.cpu.len(), 1); // первый замер отбрасывается
        assert_eq!(d.series.kernel.len(), 1);
        assert!(!d.series.cores.is_empty() && d.series.cores.len() == d.series.core_kernel.len());
        assert!(d.series.cores.iter().all(|q| q.len() == 1) && d.series.core_kernel.iter().all(|q| q.len() == 1));
        assert!(d.meminfo.processes > 0);
        assert!(d.hints().iter().any(|h| h.contains("DPC")));
    }
}
