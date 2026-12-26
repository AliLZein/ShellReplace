//! Window state (`App`), thread-local UI state, page indices, layout constants, and custom message IDs.

use crate::{display, ext, sidebar, types::*};
use std::cell::RefCell;
use winrust_common::style::rgb;

pub(crate) const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
pub(crate) const STORAGE_SENSE: &str = r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy";
pub(crate) const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

pub(crate) const CONFIRM_SECS: u32 = 15;
pub(crate) const WM_MOUSELEAVE: u32 = 0x02A3; // not in windows-sys' enabled modules

pub(crate) const PICK_ROW: i32 = 36;
pub(crate) const PICK_MAX: usize = 8;

#[derive(Default)]
pub(crate) struct App {
    pub(crate) pages: Vec<Page>,
    pub(crate) page: usize,
    pub(crate) filled: Vec<usize>, // the pages read after the start, see FILL_TIMER
    pub(crate) home: bool, // the overview is on screen instead of `page`
    pub(crate) dpi: i32,
    pub(crate) fonts: [isize; 7], // see refresh_fonts
    pub(crate) mono: bool,        // the fonts are the monospace ones of the terminal/tiling styles
    pub(crate) pending: u32,      // seconds left to confirm a display change; 0 = nothing to confirm
    pub(crate) drag: Option<Drag>,
    pub(crate) thumb: Option<i32>, // the scroll thumb is held: the pointer's distance from its top
    pub(crate) scroll: i32,       // how far the rows are scrolled up, logical px
    pub(crate) nav_scroll: i32,   // how far the sidebar is scrolled up, logical px
    pub(crate) hover: Option<usize>, // the clickable row (or part of the overview) under the pointer
    pub(crate) keyed: Option<usize>, // the one Tab went to, see keys.rs
    pub(crate) nav_hover: Option<sidebar::Nav>,
    pub(crate) nav_query: String, // what the sidebar's search looks for
    pub(crate) prompt: Option<Prompt>, // the bottom bar asks for a Wi-Fi password or a hidden network's name
    pub(crate) edit: isize,            // its text field (HWND), 0 when no prompt
    pub(crate) app_query: String,      // lowercase search text on the Apps page
    pub(crate) found: Option<(String, String)>, // the row (section, label) a search result opened: it is marked
    pub(crate) msg: Option<String>,    // a Wi-Fi status shown in the bottom bar
    pub(crate) connecting: Option<(String, String, bool)>, // (SSID, profile, profile made just now): waiting for the result
    pub(crate) ticks: u32,             // network refreshes since start: every 8th also scans
    pub(crate) pick: Option<Pick>,     // an open drop-down list of values
    pub(crate) arr: Option<ArrDrag>,   // a display of the arrangement picture is being dragged
    pub(crate) layout: Vec<display::Mon>, // the displays as the picture shows them
    pub(crate) armed: Option<String>,  // the row (by label or a video's path) whose destructive action waits for a second click
    pub(crate) apps: Option<Vec<ext::App>>, // the installed programs, read when the page opens
}

thread_local! { pub(crate) static APP: RefCell<App> = RefCell::new(App::default()) }

/// Words that select each page, in the order of `pages()`.
pub(crate) const PAGE_KEYS: [&[&str]; 16] = [&["display"], &["sound"], &["power", "battery", "storage"], &["network", "wifi", "ethernet", "dns"], &["bluetooth", "airplane"], &["apps"], &["defaultapps", "default"], &["update"], &["personal", "color", "theme"], &["wallpaper", "lockscreen"], &["topbar", "taskbar", "barsettings"], &["contextmenu", "rightclick"], &["security", "defender"], &["shortcut", "hotkey", "keyboard"], &["winrust", "updater"], &["about"]];

pub(crate) const NET_PAGE: usize = 3;
pub(crate) const BT_PAGE: usize = 4;
pub(crate) const APPS_PAGE: usize = 5;
pub(crate) const DEFAULT_APPS_PAGE: usize = 6;
pub(crate) const WU_PAGE: usize = 7;
pub(crate) const PERSONAL_PAGE: usize = 8;
pub(crate) const WALL_PAGE: usize = 9;
pub(crate) const TOPBAR_PAGE: usize = 10;
pub(crate) const MENU_PAGE: usize = 11;
pub(crate) const SECURITY_PAGE: usize = 12;
pub(crate) const SHORTCUTS_PAGE: usize = 13;
pub(crate) const WINRUST_UPDATE_PAGE: usize = 14;
pub(crate) const ABOUT_PAGE: usize = 15;

thread_local! { pub(crate) static EXPANDED: RefCell<Option<String>> = const { RefCell::new(None) } } // the adapter whose details show
thread_local! { pub(crate) static RADIO: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) } }

/// The order of the installed programs; a click on "Sort by" goes to the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppOrder { Name, Date, Size }

impl AppOrder {
    pub(crate) fn next(self) -> Self {
        match self { Self::Name => Self::Date, Self::Date => Self::Size, Self::Size => Self::Name }
    }
}

pub(crate) static APP_ORDER: std::sync::Mutex<AppOrder> = std::sync::Mutex::new(AppOrder::Name);

/// Icon and tile colour of each page, in the order of `pages()` (the coloured squares of macOS' System Settings).
pub(crate) const ICONS: [(&str, u32); 16] = [
    ("\u{E7F4}", rgb(10, 132, 255)),
    ("\u{E767}", rgb(255, 55, 95)),
    ("\u{E7E8}", rgb(48, 209, 88)),
    ("\u{E774}", rgb(50, 173, 230)),
    ("\u{E702}", rgb(0, 122, 255)),
    ("\u{E71D}", rgb(255, 159, 10)),
    ("\u{E8FB}", rgb(88, 86, 214)),
    ("\u{E895}", rgb(52, 199, 89)),
    ("\u{E771}", rgb(191, 90, 242)),
    ("\u{E91B}", rgb(255, 100, 130)),
    ("\u{E8A9}", rgb(88, 86, 214)),
    ("\u{E8FD}", rgb(255, 159, 10)),
    ("\u{E83D}", rgb(48, 176, 199)),
    ("\u{E765}", rgb(50, 173, 230)),
    ("\u{E896}", rgb(118, 185, 0)),
    ("\u{E946}", rgb(142, 142, 147)),
];

pub(crate) const ROW_H: i32 = 52;
pub(crate) const DETAIL_H: i32 = 34; // an expanded detail line of the Right-click menu page
pub(crate) const DETAIL_INDENT: i32 = 26; // its extra left indent
pub(crate) const HEAD_GAP: i32 = 14; // the space between two cards, inside the height of a header row
pub(crate) const HEAD: i32 = 100; // the strip above the page: title and caption buttons
pub(crate) const ROWS_TOP: i32 = 106;
pub(crate) const COL_MAX: i32 = 860;
pub(crate) const SIDE: i32 = 264; // the sidebar

pub(crate) const FILL_TIMER: usize = 6;
pub(crate) const MSG_TIMER: usize = 5;
pub(crate) const MSG_MS: u32 = 2500;

pub(crate) const WM_NOTE: u32 = 0x8000 + 3; // WM_APP + 3: lParam is a Box<String> for the bottom bar
pub(crate) const WM_REFRESH: u32 = 0x8000 + 4; // WM_APP + 4: a thread finished, read the page again

pub(crate) const WM_NAV_KEY: u32 = 0x8000 + 6; // WM_APP + 6: Enter, Esc or an arrow in the sidebar's search (wParam = the key)
pub(crate) const WM_EDIT_KEY: u32 = 0x8000 + 2; // WM_APP + 2: Enter or Esc in the prompt's field (wParam = the key)
pub(crate) const APP_SEARCH: i32 = 101;
pub(crate) const EM_LIMITTEXT: u32 = 0xC5;
pub(crate) const EM_SETSEL: u32 = 0xB1;
pub(crate) const EM_SETMARGINS: u32 = 0xD3;
