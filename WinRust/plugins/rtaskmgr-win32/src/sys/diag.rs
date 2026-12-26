use std::{collections::HashMap, mem::size_of};

/// Is a visible window one the user has open? `cloak` is DWMWA_CLOAKED, `uwp` a Store app's frame or core window.
/// The shell cloaks windows on other virtual desktops (they count) and Store apps it suspended (they do not);
/// `elsewhere` tells the two apart for a Store app.
fn is_open(cloak: u32, ex_style: u32, uwp: bool, elsewhere: impl FnOnce() -> bool) -> bool {
    use winapi::um::winuser::{WS_EX_APPWINDOW, WS_EX_TOOLWINDOW};
    const DWM_CLOAKED_SHELL: u32 = 2;
    ex_style & (WS_EX_TOOLWINDOW | WS_EX_APPWINDOW) != WS_EX_TOOLWINDOW && (cloak == 0 || cloak == DWM_CLOAKED_SHELL && (!uwp || elsewhere()))
}

/// Заголовки открытых окон верхнего уровня по PID (без окон-владельцев, скрытых оболочкой и пустых заголовков).
pub fn window_titles() -> HashMap<u32, String> {
    use winapi::shared::{minwindef::{BOOL, LPARAM}, windef::HWND};
    use winapi::um::winuser::{EnumWindows, FindWindowExW, GetClassNameW, GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, GW_OWNER};
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(h: HWND, attr: u32, out: *mut u32, size: u32) -> i32;
    }
    const CORE: &str = "Windows.UI.Core.CoreWindow";
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let (map, desktops) = &mut *(l as *mut (HashMap<u32, String>, super::desktops::Desktops));
            if IsWindowVisible(h) == 0 || !GetWindow(h, GW_OWNER).is_null() {
                return 1;
            }
            let mut buf = [0u16; 256];
            let n = GetClassNameW(h, buf.as_mut_ptr(), 256).max(0) as usize;
            let class = String::from_utf16_lossy(&buf[..n]);
            let frame = class == "ApplicationFrameWindow";
            let mut cloak = 0u32;
            DwmGetWindowAttribute(h, 14 /*DWMWA_CLOAKED*/, &mut cloak, 4);
            if !is_open(cloak, GetWindowLongW(h, GWL_EXSTYLE) as u32, frame || class == CORE, || desktops.on_another(h)) {
                return 1;
            }
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 256);
            if n > 0 {
                // a Store app's window belongs to ApplicationFrameHost; the app itself owns the core window inside
                let core = if frame { FindWindowExW(h, std::ptr::null_mut(), super::wide(CORE).as_ptr(), std::ptr::null()) } else { std::ptr::null_mut() };
                let mut pid = 0u32;
                GetWindowThreadProcessId(if core.is_null() { h } else { core }, &mut pid);
                map.entry(pid).or_insert_with(|| String::from_utf16_lossy(&buf[..n as usize]));
            }
        }
        1
    }
    let mut found = (HashMap::new(), super::desktops::Desktops::default());
    unsafe { EnumWindows(Some(cb), &mut found as *mut _ as LPARAM) };
    found.0
}

// ---------- диагностика ----------

/// Сумма по всем ядрам: (время ЦП всего, DPC, прерывания), в 100-нс единицах.
pub type CpuTimes = (i64, i64, i64);

/// Счётчики одного логического процессора, в 100-нс единицах, как их отдаёт ядро.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Spi {
    pub idle: i64,
    pub kernel: i64, // включает idle
    pub user: i64,
    pub dpc: i64,
    pub interrupt: i64,
    pub count: u32,
}

/// Счётчики по каждому логическому процессору (их порядок — порядок номеров ЦП), в `buf`, который переиспользуется
/// между тактами; false — ядро не ответило.
///
/// Класс 8 (SystemProcessorPerformanceInformation) отдаёт только группу процессоров вызывающего потока, то есть не больше
/// 64 логических процессоров: на машинах с несколькими группами плитки и общая загрузка видят только её. Для всех групп
/// нужен SystemProcessorPerformanceInformationEx (класс 100) по каждой группе.
pub fn cpu_times_each(buf: &mut Vec<Spi>) -> bool {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, ret: *mut u32) -> i32;
    }
    const GROUP_MAX: usize = 64; // больше одна группа не вмещает
    buf.clear();
    buf.resize(GROUP_MAX, Spi::default());
    let mut ret = 0u32;
    let st = unsafe { NtQuerySystemInformation(8 /*SystemProcessorPerformanceInformation*/, buf.as_mut_ptr() as *mut _, (buf.len() * size_of::<Spi>()) as u32, &mut ret) };
    if st < 0 {
        return false;
    }
    buf.truncate(ret as usize / size_of::<Spi>());
    true
}

/// Счётчики всех процессоров, сложенные в один: так же считается загрузка системы целиком.
pub fn fold_cpu_times(v: &[Spi]) -> Spi {
    v.iter().fold(Spi::default(), |mut a, c| {
        (a.idle, a.kernel, a.user, a.dpc, a.interrupt) = (a.idle + c.idle, a.kernel + c.kernel, a.user + c.user, a.dpc + c.dpc, a.interrupt + c.interrupt);
        a
    })
}

pub fn totals(s: &Spi) -> CpuTimes {
    (s.kernel + s.user, s.dpc, s.interrupt)
}

#[cfg(test)]
pub fn cpu_times() -> Option<CpuTimes> {
    let mut buf = vec![];
    cpu_times_each(&mut buf).then(|| totals(&fold_cpu_times(&buf)))
}

/// Загрузка одного ядра между двумя замерами: (всего %, из них в режиме ядра %).
/// `kernel` счётчика включает простой, поэтому занятость — это (kernel + user) − idle, а «время ядра» — kernel − idle.
pub fn core_load(a: &Spi, b: &Spi) -> (f32, f32) {
    let span = (b.kernel + b.user - a.kernel - a.user) as f64;
    if span <= 0.0 {
        return (0.0, 0.0);
    }
    let idle = (b.idle - a.idle) as f64;
    let busy = (span - idle).clamp(0.0, span);
    let krnl = ((b.kernel - a.kernel) as f64 - idle).clamp(0.0, busy);
    ((busy / span * 100.0) as f32, (krnl / span * 100.0) as f32)
}

/// (DPC %, прерывания %) между двумя замерами.
pub fn dpc_share(a: CpuTimes, b: CpuTimes) -> (f32, f32) {
    let total = (b.0 - a.0) as f64;
    if total <= 0.0 {
        return (0.0, 0.0);
    }
    (((b.1 - a.1) as f64 / total * 100.0) as f32, ((b.2 - a.2) as f64 / total * 100.0) as f32)
}

/// Видимые окна верхнего уровня, которые Windows считает зависшими (не обрабатывают сообщения 5 с).
pub fn hung_windows() -> Vec<(u32, String)> {
    use winapi::shared::{minwindef::{BOOL, LPARAM}, windef::HWND};
    use winapi::um::winuser::{EnumWindows, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, GW_OWNER};
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let v = &mut *(l as *mut Vec<(u32, String)>);
            if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() && IsHungAppWindow(h) != 0 {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(h, buf.as_mut_ptr(), 256).max(0) as usize;
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, &mut pid);
                if n > 0 && !v.iter().any(|x| x.0 == pid) {
                    v.push((pid, String::from_utf16_lossy(&buf[..n])));
                }
            }
        }
        1
    }
    let mut v: Vec<(u32, String)> = vec![];
    unsafe { EnumWindows(Some(cb), &mut v as *mut _ as LPARAM) };
    v
}


#[cfg(test)]
mod diag_tests {
    use super::*;

    #[test]
    fn core_load_splits_busy_time_into_kernel_and_user() {
        let z = Spi::default();
        // счётчик kernel включает простой: занято 500 из 1000, из них 200 в режиме ядра
        let b = Spi { idle: 500, kernel: 700, user: 300, ..z };
        assert_eq!(core_load(&z, &b), (50.0, 20.0));
        // ядро простаивало весь интервал
        assert_eq!(core_load(&z, &Spi { idle: 1000, kernel: 1000, user: 0, ..z }), (0.0, 0.0));
        // всё время в режиме ядра
        assert_eq!(core_load(&z, &Spi { idle: 0, kernel: 800, user: 200, ..z }), (100.0, 80.0));
        // два одинаковых замера (счётчики не сдвинулись) не делят на ноль
        assert_eq!(core_load(&b, &b), (0.0, 0.0));
        // время ядра никогда не больше занятости: при рассинхроне счётчиков его обрезает
        let (total, kernel) = core_load(&z, &Spi { idle: 900, kernel: 950, user: 50, ..z });
        assert!(kernel <= total, "kernel {kernel} > total {total}");
    }

    #[test]
    fn suspended_store_apps_and_tool_windows_are_not_open() {
        let open = |cloak, ex, uwp| is_open(cloak, ex, uwp, || false);
        assert!(open(0, 0, false) && open(0, 0, true));
        assert!(open(2, 0, false), "on another virtual desktop");
        assert!(!open(2, 0, true), "a suspended Store app");
        assert!(is_open(2, 0, true, || true), "a Store app on another virtual desktop");
        assert!(!open(1, 0, false), "hidden by the program itself");
        assert!(!open(0, 0x80, false), "a tool window");
        assert!(open(0, 0x80 | 0x40000, false), "a tool window with a taskbar button");
    }

    #[test]
    fn dpc_share_and_times() {
        assert_eq!(dpc_share((0, 0, 0), (1000, 20, 10)), (2.0, 1.0));
        assert_eq!(dpc_share((5, 0, 0), (5, 1, 1)), (0.0, 0.0));
        let t = cpu_times().expect("NtQuerySystemInformation(8)");
        assert!(t.0 > 0 && t.1 >= 0 && t.2 >= 0);
        let _ = hung_windows();
    }
}

