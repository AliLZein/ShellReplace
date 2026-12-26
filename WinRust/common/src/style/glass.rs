//! Oxid / Liquid Glass settings, Start menu links, and dock app configuration.
use super::{Cached, data_file, now_ms, read_file, write_file};
use std::{io, path::PathBuf, sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed}};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct GlassCfg {
    /// Liquid Glass drawn by rust-glass (off: a plain dark surface).
    pub liquid: bool,
    /// 0 = clear glass .. 100 = fully tinted.
    pub tint: u8,
    /// 0 = frosted .. 100 = clear (less blur, more bend).
    pub clarity: u8,
    /// 0 = light glass with dark text, 1 = dark glass with light text, 2 = as Windows' app theme.
    pub appearance: u8,
    /// Search on the dock: 0 = none, 1 = a pill, 2 = just an icon.
    pub search: u8,
    /// A button for the window switcher and the virtual desktops (Task View).
    pub taskview: bool,
    /// A bell with the number of notifications that wait; it opens them.
    pub bell: bool,
    /// Maximized apps fill the whole screen and the dock floats over them (off: they stop above the dock). The apps
    /// in dock-apps.txt do the opposite.
    pub fill: bool,
    /// The dock stays on top of an app that fills the screen (off: it slides away there and comes back when the
    /// pointer reaches the bottom edge).
    pub float: bool,
    /// A dock that slides away leaves a notch at the screen's bottom edge: the running apps' icons and the time
    /// (off: nothing is left of it).
    pub shelf: bool,
    /// The dock's app icons, logical px (0: as the icon size setting has them, 30 to 38).
    pub icon: u8,
    /// The dock's height, logical px (0: the icon and 9 more, as before the two were set apart).
    pub dock: u8,
    /// Start shows the pinned apps as a grid of favourites over the list.
    pub favorites: bool,
    /// Rows of six in that grid, 1 to 4: the pinned apps first, the most opened ones fill up the rest.
    pub rows: u8,
    /// Dots under running apps.
    pub dots: bool,
    /// The clock shows seconds.
    pub seconds: bool,
    /// 0 = Inter, 1 = Segoe UI Variable, 2 = the system's.
    pub font: u8,
    /// Dock corner roundness, 0 = square .. 100 = capsule.
    pub round: u8,
    /// Start's list begins with this many recent apps: the newly installed, then the last used (0: A to Z only).
    pub recent: u8,
    /// The places and tools listed at the right of Start: one bit per entry of `START_LINKS` (0: no such list).
    pub links: u32,
    /// The mod store's row at the top of Start.
    pub store: bool,
    /// How often the glass looks at what is behind it while a window lies under the dock, seconds (1 to 10);
    /// 0: only when a window comes, goes or moves there. Each new look is blended in (see topbar's fade.rs).
    pub look: u8,
    /// The apps opened most fill the places the pinned ones leave in Start's grid (off: only what is pinned).
    pub mostused: bool,
}

/// What Start can list at its right, in the order shown: (symbol of the icon font, label in ru/en/ja/pt/zh, target).
/// "folder:" targets are the user's own folders, "!" ones are the bar's own actions, the rest is opened as it is.
/// A link's bit in `GlassCfg::links` is its place here: add new ones at the end.
pub const START_LINKS: [(&str, &str, &str, &str, &str, &str, &str); 22] = [
    ("\u{EC50}", "Проводник", "File Explorer", "エクスプローラー", "Explorador de Arquivos", "文件资源管理器", "shell:MyComputerFolder"),
    ("\u{E896}", "Загрузки", "Downloads", "ダウンロード", "Downloads", "下载", "folder:Downloads"),
    ("\u{E8A5}", "Документы", "Documents", "ドキュメント", "Documentos", "文档", "folder:Documents"),
    ("\u{EB9F}", "Изображения", "Pictures", "ピクチャ", "Imagens", "图片", "folder:Pictures"),
    ("\u{EC4F}", "Музыка", "Music", "ミュージック", "Música", "音乐", "folder:Music"),
    ("\u{E714}", "Видео", "Videos", "ビデオ", "Vídeos", "视频", "folder:Videos"),
    ("\u{E713}", "Параметры", "Settings", "設定", "Configurações", "设置", "ms-settings:"),
    ("\u{E719}", "Microsoft Store", "Microsoft Store", "Microsoft Store", "Microsoft Store", "Microsoft Store", "ms-windows-store:"),
    ("\u{E71D}", "Установленные приложения", "Installed apps", "インストールされているアプリ", "Aplicativos instalados", "已安装的应用", "ms-settings:appsfeatures"),
    ("\u{E756}", "Терминал", "Terminal", "ターミナル", "Terminal", "终端", "!term"),
    ("\u{E9D9}", "Диспетчер задач", "Task Manager", "タスク マネージャー", "Gerenciador de Tarefas", "任务管理器", "taskmgr.exe"),
    ("\u{E9E9}", "Панель управления", "Control Panel", "コントロール パネル", "Painel de Controle", "控制面板", "control.exe"),
    ("\u{E772}", "Диспетчер устройств", "Device Manager", "デバイス マネージャー", "Gerenciador de Dispositivos", "设备管理器", "devmgmt.msc"),
    ("\u{E774}", "Сеть", "Network", "ネットワーク", "Rede", "网络", "ms-settings:network"),
    ("\u{E945}", "Электропитание", "Power options", "電源オプション", "Opções de Energia", "电源选项", "powercfg.cpl"),
    ("\u{EDA2}", "Управление дисками", "Disk Management", "ディスクの管理", "Gerenciamento de Disco", "磁盘管理", "diskmgmt.msc"),
    ("\u{E977}", "Управление компьютером", "Computer Management", "コンピューターの管理", "Gerenciamento do Computador", "计算机管理", "compmgmt.msc"),
    ("\u{E9F9}", "Просмотр событий", "Event Viewer", "イベント ビューアー", "Visualizador de Eventos", "事件查看器", "eventvwr.msc"),
    ("\u{E7F8}", "О системе", "About this PC", "この PC について", "Sobre este PC", "关于本机", "ms-settings:about"),
    ("\u{E706}", "Центр мобильности", "Mobility Center", "モビリティ センター", "Central de Mobilidade", "移动中心", "mblctr.exe"),
    ("\u{E768}", "Выполнить", "Run", "ファイル名を指定して実行", "Executar", "运行", "!run"),
    ("\u{E74D}", "Корзина", "Recycle Bin", "ごみ箱", "Lixeira", "回收站", "shell:RecycleBinFolder"),
];
/// The links a new install starts with: File Explorer, Downloads, Documents, Settings, Microsoft Store, Installed
/// apps, Terminal and Task Manager.
pub const START_LINKS_DEFAULT: u32 = 0b111_1100_0111;

/// The links that are switched on, as places in `START_LINKS`.
pub fn start_links(mask: u32) -> Vec<usize> {
    (0..START_LINKS.len()).filter(|i| mask & (1 << i) != 0).collect()
}

pub const GLASS_DEFAULT: GlassCfg = GlassCfg { liquid: true, tint: 35, clarity: 35, appearance: 2, search: 1, taskview: true, bell: true, fill: false, float: false, shelf: true, icon: 0, dock: 0, favorites: true, rows: 2, dots: true, seconds: false, font: 0, round: 60, recent: 6, links: START_LINKS_DEFAULT, store: false, look: 2, mostused: true };

/// The sizes the settings offer for the dock's app icons and for its height, logical px: XS to XL.
pub const DOCK_ICONS: [u8; 5] = [24, 28, 32, 35, 38];
pub const DOCK_HEIGHTS: [u8; 5] = [34, 38, 42, 44, 47];

/// The dock's app icon and its height, logical px, from the two settings. 0 is "as it was": the icon as the icon size
/// setting gives it (`old_icon`), the height 9 more than the icon. The icon leaves 7 px of the height free: air above
/// and below, and the line under a running app.
pub fn dock_sizes(icon: u8, dock: u8, old_icon: f32) -> (f32, f32) {
    let i = if icon > 0 { icon as f32 } else { old_icon };
    let d = if dock > 0 { dock as f32 } else { i + 9.0 };
    (i.min(d - 7.0), d)
}

/// How big the dock's side pieces are for a dock `dock` logical px high: the text (the clock, the language, the
/// percentage) against its 13 px, and the symbols (network, volume, battery, tray icons) against their 16 px. Both
/// follow the dock's height, not the app icons' size: the text is a third of it, a symbol's box 0.37 of it.
pub fn dock_side(dock: f32) -> (f32, f32) {
    (dock / 3.0 / 13.0, dock * 0.37 / 16.0)
}

/// Which of `sizes` is nearest to `v`.
pub fn nearest_size(sizes: &[u8], v: f32) -> usize {
    (0..sizes.len()).min_by(|&a, &b| (sizes[a] as f32 - v).abs().total_cmp(&(sizes[b] as f32 - v).abs())).unwrap_or(0)
}

pub fn glass_file() -> Option<PathBuf> {
    data_file("glass.txt")
}

/// %ProgramData%\WinRust\oxid-welcome.txt: the welcome page of Oxid's settings has been shown.
pub fn welcome_file() -> Option<PathBuf> {
    data_file("oxid-welcome.txt")
}

/// A first install: the welcome page was never shown and nothing has been chosen yet. Settings from before the page
/// existed count as chosen, so an update does not greet somebody who has been here for a while.
pub fn welcome_due() -> bool {
    welcome_due_of(welcome_file().is_some_and(|p| p.exists()), glass_file().is_some_and(|p| p.exists()))
}
pub fn welcome_due_of(shown: bool, chosen: bool) -> bool {
    !shown && !chosen
}

/// Remembers that the welcome page was shown.
pub fn welcome_seen() {
    if let Some(p) = welcome_file().filter(|p| !p.exists()) {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, "1");
    }
}

pub fn parse_glass(text: &str) -> GlassCfg {
    let mut c = GLASS_DEFAULT;
    for l in text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let Ok(n) = v.trim().parse::<u32>() else { continue };
        let pct = n.min(100) as u8;
        match k.trim() {
            "liquid" => c.liquid = n != 0,
            "tint" => c.tint = pct,
            "clarity" => c.clarity = pct,
            "appearance" => c.appearance = n.min(2) as u8,
            "search" => c.search = n.min(2) as u8,
            "taskview" => c.taskview = n != 0,
            "bell" => c.bell = n != 0,
            "fill" => c.fill = n != 0,
            "float" => c.float = n != 0,
            "shelf" => c.shelf = n != 0,
            "icon" => c.icon = if n == 0 { 0 } else { n.clamp(20, 44) as u8 },
            "dock" => c.dock = if n == 0 { 0 } else { n.clamp(30, 56) as u8 },
            "favorites" => c.favorites = n != 0,
            "rows" => c.rows = n.clamp(1, 4) as u8,
            "dots" => c.dots = n != 0,
            "seconds" => c.seconds = n != 0,
            "font" => c.font = n.min(3) as u8,
            "round" => c.round = pct,
            "recent" => c.recent = n.min(12) as u8,
            "links" => c.links = n & ((1 << START_LINKS.len()) - 1),
            "store" => c.store = n != 0,
            "look" => c.look = n.min(10) as u8,
            "mostused" => c.mostused = n != 0,
            _ => {}
        }
    }
    c
}

pub fn glass_text(c: &GlassCfg) -> String {
    format!(
        "liquid={}\ntint={}\nclarity={}\nappearance={}\nsearch={}\ntaskview={}\nbell={}\nfill={}\nfloat={}\nshelf={}\nicon={}\ndock={}\nfavorites={}\nrows={}\ndots={}\nseconds={}\nfont={}\nround={}\nrecent={}\nlinks={}\nstore={}\nlook={}\nmostused={}\n",
        c.liquid as u8, c.tint, c.clarity, c.appearance, c.search, c.taskview as u8, c.bell as u8, c.fill as u8, c.float as u8, c.shelf as u8, c.icon, c.dock, c.favorites as u8, c.rows, c.dots as u8, c.seconds as u8, c.font, c.round, c.recent, c.links, c.store as u8, c.look, c.mostused as u8
    )
}

static DOCK_APPS: Cached<Vec<String>> = Cached::new("dock-apps.txt", Vec::new());

/// The apps (exe file names, lower case) that do the opposite of `GlassCfg::fill`: %ProgramData%\WinRust\dock-apps.txt,
/// one a line. Re-read once a second.
pub fn dock_apps() -> Vec<String> {
    DOCK_APPS.get(|t| t.map(|t| t.lines().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect()).unwrap_or_default())
}

pub fn set_dock_apps(apps: &[String]) {
    if write_file("dock-apps.txt", &apps.join("\n")).is_ok() {
        DOCK_APPS.store(apps.iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect());
    }
}

/// The apps on the dock as the bar last saw them ("exe file name<TAB>name" lines, written by the bar for the Glass
/// settings app, which offers them for `dock_apps`).
pub fn dock_seen() -> Vec<(String, String)> {
    read_file("dock-seen.txt").map(|t| t.lines().filter_map(|l| l.split_once('\t')).map(|(e, n)| (e.to_string(), n.to_string())).collect()).unwrap_or_default()
}

pub fn set_dock_seen(apps: &[(String, String)]) {
    let _ = write_file("dock-seen.txt", &apps.iter().map(|(e, n)| format!("{e}\t{n}")).collect::<Vec<_>>().join("\n"));
}

pub(super) static GLASS: Cached<GlassCfg> = Cached::new("glass.txt", GLASS_DEFAULT);

/// The macOS style's glass is light (dark text on it): the appearance setting, or Windows' app theme when it follows it.
pub fn mac_light() -> bool {
    match glass_cfg().appearance {
        0 => true,
        1 => false,
        _ => {
            static V: AtomicU8 = AtomicU8::new(0);
            static AT: AtomicU64 = AtomicU64::new(0);
            if now_ms().saturating_sub(AT.load(Relaxed)) > 2000 {
                use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
                let w = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
                let (mut v, mut n) = (0u32, 4u32);
                let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, w(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(), w("AppsUseLightTheme").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as _, &mut n) } == 0;
                let light = ok && v != 0;
                V.store(light as u8, Relaxed);
                AT.store(now_ms(), Relaxed);
            }
            V.load(Relaxed) != 0
        }
    }
}


pub fn glass_cfg() -> GlassCfg {
    GLASS.get(|t| parse_glass(t.unwrap_or_default()))
}

/// Writes Oxid's `glass.txt` and refreshes the in-process cache.
pub fn save_glass(cfg: &GlassCfg) -> io::Result<()> {
    write_file("glass.txt", &glass_text(cfg))?;
    GLASS.store(*cfg);
    Ok(())
}


pub(super) fn invalidate_glass() {
    GLASS.invalidate();
    DOCK_APPS.invalidate();
}
