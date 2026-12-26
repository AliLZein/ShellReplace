//! Which top-level windows may stand for an app on the bar, and when a pin with no visible window shows a hidden
//! main window or launches the app. Pure rules: the Win32 callbacks in `exe.rs` read the facts and ask here.

use winrust_common::window_list::{app_style, listed, owner_allows, WS_EX_APPWINDOW};

const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

const WS_CHILD: u32 = 0x4000_0000;
const WS_DISABLED: u32 = 0x0800_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;

/// VCL's hidden application window (Delphi/C++Builder): it is visible and carries `WS_EX_APPWINDOW`, but has no
/// real frame. The app's forms are owned by it; those forms are the windows the bar lists for the app.
pub(crate) fn is_vcl_proxy_window(class: &str, ex: u32) -> bool {
    class == "TApplication" && ex & WS_EX_APPWINDOW != 0
}

/// Facts read from one top-level window by the Win32 callbacks.
#[derive(Clone, Copy, Default)]
pub(crate) struct WinFacts<'a> {
    pub(crate) class: &'a str,
    pub(crate) title: &'a str,
    pub(crate) has_title: bool,
    pub(crate) ex: u32,
    pub(crate) style: u32,
    pub(crate) owned: bool,
    /// Owned by a visible VCL `TApplication` proxy (see `is_vcl_proxy_window`): the real form stands for the app.
    pub(crate) owner_vcl_proxy: bool,
    pub(crate) cloaked: bool,
    pub(crate) skipped: bool,
    pub(crate) iconic: bool,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) hung: bool,
}

/// Message sinks, overlays, tray callbacks and shell internals that are never an app's own window: they must not get
/// a taskbar button (#1816) and must never be force-shown to stand for a pinned app (#1787, #1607).
pub(crate) fn is_helper_window(class: &str, title: &str) -> bool {
    matches!(
        class,
        "TApplication"
            | "topbar"
            | "QTrayIconMessageWindow"
            | "Chrome_MessageWindow"
            | "Default IME"
            | "MSCTFIME UI"
            | "CicMarshalWndClass"
            | "GDI+ Hook Window Class"
            | "OleMainThreadWndClass"
            | "Intermediate D3D Window"
            | "DummyDWMListenerWindow"
            | "WorkerW"
            | "Progman"
            | "Dwm"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
    ) || class.contains("TrayIconMessageWindow")
        || class.contains("QEventDispatcherWin32")
        || class.contains("QWindowTool")
        || class.starts_with(".NET-BroadcastEventWindow") // .NET's message window, seen on the bar for WhatsApp (#1913)
        || matches!(title, "QTrayIconMessageWindow" | "Default IME" | "MSCTFIME UI" | "DWM Notification Window")
}

/// A visible top-level window belongs on the bar (and in Alt+Tab / Win+D).
pub(crate) fn visible_listable(f: &WinFacts<'_>) -> bool {
    if f.cloaked || f.skipped || is_helper_window(f.class, f.title) {
        return false;
    }
    if !app_style(f.ex) || !(owner_allows(f.owned, f.ex) || (f.owned && f.owner_vcl_proxy)) {
        return false;
    }
    // non-activatable transparent overlays (without WS_EX_APPWINDOW) are not app buttons
    if (f.ex & (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT)) != 0 && (f.ex & WS_EX_APPWINDOW) == 0 {
        return false;
    }
    listed(f.has_title, f.ex, f.style)
}

/// Effectively invisible helper windows (0x0 or 1x1) unless minimized.
pub(crate) fn too_small(f: &WinFacts<'_>) -> bool {
    !f.iconic && (f.width <= 1 || f.height <= 1)
}

/// #1948: whether this hidden window is a tray app's real main window. Such an app (Rust `tray-icon`
/// + GPUI, e.g. class `tray_icon_app`) keeps its only top-level window hidden as an overlay-style
/// `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` (often `WS_EX_TRANSPARENT`) window with no title and no
/// `WS_EX_APPWINDOW`, so `hidden_app_score` would otherwise reject it and the pin's click launches a
/// second instance that forwards to the hidden one and shows nothing. It is still clearly the app's
/// own main window when it carries a real frame and a real size, so it is accepted and flagged.
pub(crate) fn is_tray_main_window(f: &WinFacts<'_>) -> bool {
    (f.ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT)) != 0
        && !f.has_title
        && (f.ex & WS_EX_APPWINDOW) == 0
        && (f.style & (WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX)) != 0
        && (f.style & (WS_CHILD | WS_DISABLED)) == 0
        && f.width >= 100
        && f.height >= 60
}

/// A hidden window that can stand for the app's own main window, scored so the largest real app frame wins.
/// None for message sinks, helper classes, tiny or hung windows; a tool/noactivate overlay is accepted only
/// when it is clearly a tray app's main window (#1948, see `is_tray_main_window`).
pub(crate) fn hidden_app_score(f: &WinFacts<'_>) -> Option<u64> {
    if f.cloaked || f.skipped || f.hung || is_helper_window(f.class, f.title) {
        return None;
    }
    // #1948: a tray app's real main window is an overlay-style, untitled window that still has a real
    // frame and size. Accept it (flagged via `is_tray_main_window`) so its pin can show it directly
    // instead of launching a second instance that forwards to the hidden one and shows nothing.
    if is_tray_main_window(f) {
        return Some(hidden_score(f));
    }
    if (f.ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT)) != 0 {
        return None;
    }
    if !app_style(f.ex) || !(owner_allows(f.owned, f.ex) || (f.owned && f.owner_vcl_proxy)) {
        return None;
    }
    if (f.style & (WS_CHILD | WS_DISABLED)) != 0 {
        return None;
    }
    // require a real app frame rather than a bare popup/message sink
    let app_frame = (f.style & (WS_SYSMENU | WS_MINIMIZEBOX)) == (WS_SYSMENU | WS_MINIMIZEBOX);
    let captioned = (f.style & (WS_CAPTION | WS_SYSMENU)) == (WS_CAPTION | WS_SYSMENU);
    if !app_frame && !captioned && (f.ex & WS_EX_APPWINDOW) == 0 {
        return None;
    }
    if !f.has_title && (f.ex & WS_EX_APPWINDOW) == 0 {
        return None;
    }
    if f.width < 100 || f.height < 60 {
        return None;
    }
    Some(hidden_score(f))
}

/// Area-based score with bonuses for a taskbar-button window and a resizable frame, so the largest
/// real app frame wins when several hidden windows are candidates.
fn hidden_score(f: &WinFacts<'_>) -> u64 {
    let mut score = (f.width as u64).saturating_mul(f.height as u64);
    if (f.ex & WS_EX_APPWINDOW) != 0 {
        score = score.saturating_add(1_000_000_000);
    }
    if (f.style & WS_THICKFRAME) != 0 {
        score = score.saturating_add(500_000_000);
    }
    score
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinAction {
    Launch,
    ShowHidden,
}

/// A pin with no visible window. A real hidden main window is shown for apps that do not live in the tray (#1193).
/// An app with a tray icon is launched through its shortcut instead, so the app restores its own window rather than
/// us force-showing a helper, an off-screen tray window or an unrendered Chromium/CEF frame (#1787, #1405, #1607).
/// The exception (#1948): when the hidden window found *is* that tray app's real main window, it is shown
/// directly, because launching a single-instance tray app only forwards to the hidden instance and shows nothing.
pub(crate) fn hidden_pin_action(has_hidden_window: bool, has_tray_icon: bool, hidden_is_tray_main: bool) -> PinAction {
    if has_hidden_window && (!has_tray_icon || hidden_is_tray_main) { PinAction::ShowHidden } else { PinAction::Launch }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
    // WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX
    const APP_FRAME: u32 = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;

    fn visible<'a>(class: &'a str, title: &'a str, ex: u32, style: u32) -> WinFacts<'a> {
        WinFacts { class, title, has_title: !title.is_empty(), ex, style, ..Default::default() }
    }

    fn hidden<'a>(class: &'a str, title: &'a str, ex: u32, style: u32, w: i32, h: i32) -> WinFacts<'a> {
        WinFacts { class, title, has_title: !title.is_empty(), ex, style, width: w, height: h, ..Default::default() }
    }

    #[test]
    fn helper_classes_and_titles_are_rejected() {
        assert!(is_helper_window("QTrayIconMessageWindow", ""));
        assert!(is_helper_window("", "QTrayIconMessageWindow"));
        assert!(is_helper_window("WxTrayIconMessageWindow", "WeChat"), "WeChat/Qt tray sink (#1405)");
        assert!(is_helper_window("Chrome_MessageWindow", ""));
        // Chrome_WidgetWin_0 is also WeChat 4's WeChatAppEx browser window (公众号/小程序). It often has no window
        // title of its own (the tabs are drawn in the page); keep it, while the real message sinks are popup/tool
        // windows without an app frame and are still dropped by visible_listable/hidden_app_score.
        assert!(!is_helper_window("Chrome_WidgetWin_0", ""), "WeChatAppEx's untitled browser window");
        assert!(!is_helper_window("Chrome_WidgetWin_0", "微信"), "WeChatAppEx's browser window while its title is 微信");
        let wechat_article = visible("Chrome_WidgetWin_0", "", 0, APP_FRAME);
        assert!(visible_listable(&wechat_article), "WeChat 4 公众号 tab window is listed even without a title");
        let chrome_sink = visible("Chrome_WidgetWin_0", "", WS_EX_TOOLWINDOW, WS_POPUP);
        assert!(!visible_listable(&chrome_sink), "Chromium's tool message sink stays out of the bar");
        assert!(is_helper_window("Default IME", ""));
        assert!(is_helper_window("MSCTFIME UI", ""));
        assert!(is_helper_window("Qt51514QWindowTool", ""));
        assert!(is_helper_window("Qt6QWindowToolSaveBits", ""));
        assert!(is_helper_window("QEventDispatcherWin32", ""));
        assert!(is_helper_window("Dwm", "DWM Notification Window"), "dwm.exe (#1816)");
        assert!(is_helper_window("Dwm", ""));
        assert!(is_helper_window(".NET-BroadcastEventWindow.4.0.0.0.141b42a.0", ""), "(#1913)");
        assert!(is_helper_window("", "DWM Notification Window"));
        assert!(is_helper_window("DummyDWMListenerWindow", ""));
        assert!(is_helper_window("WorkerW", ""));
        assert!(is_helper_window("Progman", ""));
        assert!(is_helper_window("topbar", ""));
        assert!(is_helper_window("OleMainThreadWndClass", ""));
        assert!(is_helper_window("CicMarshalWndClass", ""));
        assert!(is_helper_window("GDI+ Hook Window Class", ""));
        assert!(is_helper_window("Intermediate D3D Window", ""));
        assert!(is_helper_window("Shell_TrayWnd", ""));
        assert!(is_helper_window("Shell_SecondaryTrayWnd", ""));
    }

    #[test]
    fn real_app_window_classes_are_kept() {
        assert!(!is_helper_window("Qt51514QWindowIcon", "微信"));
        assert!(!is_helper_window("Chrome_WidgetWin_1", "Telegram"));
        assert!(!is_helper_window("ApplicationFrameWindow", "Settings"));
        assert!(!is_helper_window("Notepad", "notes.txt - Notepad"));
        assert!(!is_helper_window("CiceroUIWndFrame", "Run"));
        assert!(!is_helper_window("", "Media viewer"));
    }

    #[test]
    fn visible_taskbar_window_requires_a_real_app_frame_or_appwindow() {
        let app = visible("Notepad", "notes.txt - Notepad", 0, APP_FRAME);
        assert!(visible_listable(&app));

        // a titled toolwindow without WS_EX_APPWINDOW gets no button
        let tool = visible("SomeTool", "Tool", WS_EX_TOOLWINDOW, APP_FRAME);
        assert!(!visible_listable(&tool));
        // a toolwindow that asks for a button is listed
        let appwin_tool = visible("SomeTool", "Tool", WS_EX_TOOLWINDOW | WS_EX_APPWINDOW, APP_FRAME);
        assert!(visible_listable(&appwin_tool));
        // dialogs (owned without WS_EX_APPWINDOW) are not buttons
        let dialog = WinFacts { owned: true, ..app };
        assert!(!visible_listable(&dialog));
        let appwin_owned = WinFacts { owned: true, ex: WS_EX_APPWINDOW, ..app };
        assert!(visible_listable(&appwin_owned));
        // cloaked UWP windows and windows their app took off the taskbar are not listed
        assert!(!visible_listable(&WinFacts { cloaked: true, ..app }));
        assert!(!visible_listable(&WinFacts { skipped: true, ..app }));
        // helper windows never become taskbar buttons (#1816), even when visible
        let dwm = visible("Dwm", "DWM Notification Window", 0, WS_POPUP);
        assert!(!visible_listable(&dwm));
        let qtray = visible("QTrayIconMessageWindow", "QTrayIconMessageWindow", 0, APP_FRAME);
        assert!(!visible_listable(&qtray));
        // non-activatable transparent overlays need WS_EX_APPWINDOW to be listed
        let overlay_ex = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        assert!(!visible_listable(&visible("Overlay", "Overlay", overlay_ex, APP_FRAME)));
        assert!(visible_listable(&visible("Overlay", "Overlay", overlay_ex | WS_EX_APPWINDOW, APP_FRAME)));
        // an untitled plain popup has no button; an untitled app frame (wxWidgets) does
        assert!(!visible_listable(&visible("Splash", "", 0, WS_POPUP)));
        assert!(visible_listable(&visible("Anycubic", "", 0, WS_POPUP | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX)));
    }

    #[test]
    fn a_vcl_form_owned_by_the_tapplication_proxy_is_listed() {
        // Delphi/C++Builder: the real form is owned by the visible, zero-height `TApplication` window that asks
        // for a taskbar button; the form itself has no WS_EX_APPWINDOW. The form, not the proxy, is the button.
        let form = WinFacts {
            owned: true,
            owner_vcl_proxy: true,
            ..visible("TFormMain", "БАЗИС-Мебельщик 2025.12.25 (64-bit) - [ExportTest.fr3d]", 0x0001_0110, APP_FRAME)
        };
        assert!(visible_listable(&form));
        assert!(is_helper_window("TApplication", "БАЗИС-Мебельщик"), "the proxy window itself is not a button");
        assert!(is_vcl_proxy_window("TApplication", WS_EX_APPWINDOW));
        assert!(!is_vcl_proxy_window("TApplication", 0));
        assert!(!is_vcl_proxy_window("TFormMain", WS_EX_APPWINDOW));
        // an ordinary owned dialog is still not a taskbar button, even next to a VCL form
        let dialog = WinFacts { owned: true, ..visible("TFormDialog", "Dialog", 0, APP_FRAME) };
        assert!(!visible_listable(&dialog));
        assert!(!visible_listable(&WinFacts { owner_vcl_proxy: false, ..form }), "an owned form needs the VCL proxy owner or WS_EX_APPWINDOW");
    }

    #[test]
    fn tiny_non_iconic_windows_are_dropped_but_minimized_ones_are_not() {
        let tiny = WinFacts { width: 1, height: 1, ..Default::default() };
        assert!(too_small(&tiny));
        let zero = WinFacts { width: 0, height: 40, ..Default::default() };
        assert!(too_small(&zero));
        let minimized = WinFacts { iconic: true, width: 1, height: 1, ..Default::default() };
        assert!(!too_small(&minimized), "a minimized window reports a tiny frame rect");
        let normal = WinFacts { width: 400, height: 300, ..Default::default() };
        assert!(!too_small(&normal));
    }

    #[test]
    fn hidden_main_window_is_a_candidate_but_helpers_and_overlays_are_not() {
        let main = hidden("Qt51514QWindowIcon", "微信", 0, APP_FRAME, 900, 700);
        assert!(hidden_app_score(&main).is_some());
        // OpenCode-style hidden main window (#1193)
        let opencode = hidden("Chrome_WidgetWin_1", "OpenCode", 0, APP_FRAME, 1200, 800);
        assert!(hidden_app_score(&opencode).is_some());

        // Qt/WeChat tray sink (#1405, #1607), even with a title and large rect
        let sink = hidden("QTrayIconMessageWindow", "QTrayIconMessageWindow", 0, APP_FRAME, 900, 700);
        assert_eq!(hidden_app_score(&sink), None);
        let sink_no_title = hidden("QTrayIconMessageWindow", "", 0, APP_FRAME, 900, 700);
        assert_eq!(hidden_app_score(&sink_no_title), None);
        // dwm.exe notification window (#1816)
        let dwm = hidden("Dwm", "DWM Notification Window", 0, WS_POPUP, 900, 700);
        assert_eq!(hidden_app_score(&dwm), None);
        // a bare WS_POPUP / message sink without an app frame or WS_EX_APPWINDOW
        let popup = hidden("SomeSink", "Hidden Sink", 0, WS_POPUP, 500, 400);
        assert_eq!(hidden_app_score(&popup), None);
        // tool, noactivate and transparent windows are not app main windows
        let tool = hidden("SomeTool", "Tool", WS_EX_TOOLWINDOW, APP_FRAME, 500, 400);
        assert_eq!(hidden_app_score(&tool), None);
        let noactive = hidden("Overlay", "Overlay", WS_EX_NOACTIVATE, APP_FRAME, 500, 400);
        assert_eq!(hidden_app_score(&noactive), None);
        let transparent = hidden("Overlay", "Overlay", WS_EX_TRANSPARENT, APP_FRAME, 500, 400);
        assert_eq!(hidden_app_score(&transparent), None);
        // a hidden dialog (owned, no WS_EX_APPWINDOW) is not the app's main window
        let dialog = WinFacts { owned: true, ..main };
        assert_eq!(hidden_app_score(&dialog), None);
        // a hidden VCL form owned by the TApplication proxy is the app's real window; the zero-height proxy is not
        let vcl_form = WinFacts { owned: true, owner_vcl_proxy: true, ..hidden("TFormMain", "БАЗИС-Мебельщик", 0x0001_0110, APP_FRAME, 1200, 800) };
        assert!(hidden_app_score(&vcl_form).is_some());
        let proxy = hidden("TApplication", "БАЗИС-Мебельщик", WS_EX_APPWINDOW, WS_POPUP, 0, 0);
        assert_eq!(hidden_app_score(&proxy), None);
        // hung windows and tiny placeholders are skipped
        assert_eq!(hidden_app_score(&WinFacts { hung: true, ..main }), None);
        assert_eq!(hidden_app_score(&hidden("Qt51514QWindowIcon", "微信", 0, APP_FRAME, 80, 50)), None);
        // cloaked / DeleteTab'd / child windows too
        assert_eq!(hidden_app_score(&WinFacts { cloaked: true, ..main }), None);
        assert_eq!(hidden_app_score(&WinFacts { skipped: true, ..main }), None);
        assert_eq!(hidden_app_score(&hidden("Qt51514QWindowIcon", "微信", 0, APP_FRAME | WS_CHILD, 900, 700)), None);
    }

    #[test]
    fn hidden_main_window_prefers_a_real_app_frame_and_larger_area() {
        let main = hidden("Qt51514QWindowIcon", "Telegram", 0, APP_FRAME, 1200, 800);
        let media = hidden("Qt51514QWindowIcon", "Media viewer", 0, APP_FRAME, 300, 200);
        assert!(hidden_app_score(&main) > hidden_app_score(&media));
        // WS_EX_APPWINDOW wins over a bigger plain window; thickframe wins over a non-resizable one
        let appwin = hidden("App", "App", WS_EX_APPWINDOW, WS_POPUP, 200, 150);
        let plain = hidden("App", "App", 0, APP_FRAME, 1000, 700);
        assert!(hidden_app_score(&appwin) > hidden_app_score(&plain));
        let thick = hidden("App", "App", 0, APP_FRAME | WS_THICKFRAME, 200, 150);
        let fixed = hidden("App", "App", 0, WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 200, 150);
        assert!(hidden_app_score(&thick) > hidden_app_score(&fixed));
    }

    #[test]
    fn a_pin_without_a_visible_window_shows_a_hidden_main_window_or_launches() {
        // no hidden candidate at all (only helper windows exist): launch the program (#1787, #1607)
        assert_eq!(hidden_pin_action(false, false, false), PinAction::Launch);
        // hidden real main window and no tray icon: restore it (#1193)
        assert_eq!(hidden_pin_action(true, false, false), PinAction::ShowHidden);
        assert_eq!(hidden_pin_action(true, false, true), PinAction::ShowHidden);
        // app lives in the tray (Telegram, Steam, browsers): launch so it restores its own window
        assert_eq!(hidden_pin_action(true, true, false), PinAction::Launch);
        assert_eq!(hidden_pin_action(false, true, false), PinAction::Launch);
        assert_eq!(hidden_pin_action(false, true, true), PinAction::Launch);
        // #1948: a tray app whose only hidden window is its real (tray) main window is shown, not launched
        assert_eq!(hidden_pin_action(true, true, true), PinAction::ShowHidden);
    }

    #[test]
    fn a_tray_apps_hidden_main_window_is_a_candidate_and_flagged() {
        // #1948: Rust tray-icon + GPUI apps hide their real main window as an overlay-style, untitled
        // window with no app frame (class tray_icon_app, WS_CAPTION only, 960x547).
        let tray_main = hidden("tray_icon_app", "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, WS_CAPTION, 960, 547);
        assert!(hidden_app_score(&tray_main).is_some(), "the app's real main window must be a candidate");
        assert!(is_tray_main_window(&tray_main), "and it must be flagged as a tray main window");
        // overlay-style but no real frame, or too small, is not the main window
        assert!(!is_tray_main_window(&hidden("tray_icon_app", "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, 960, 547)));
        assert!(!is_tray_main_window(&hidden("tray_icon_app", "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_CAPTION, 13, 13)));
        // a titled overlay is still an overlay, not the hidden main window
        assert!(!is_tray_main_window(&hidden("SomeTool", "Tool", WS_EX_TOOLWINDOW, WS_CAPTION, 500, 400)));
    }
}
