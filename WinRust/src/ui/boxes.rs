//! Where the footer, the popups and their buttons are.
use super::*;

pub(crate) const WIN_W: f32 = DESK_W;
pub(crate) const WIN_H: f32 = DESK_H + 70.0;
pub(crate) const PAD: f32 = 20.0;
pub(crate) const UP_T: f32 = DESK_H + 12.0; // the footer's upper line: version, "new version"
pub(crate) const LINK_T: f32 = DESK_H + 36.0; // the lower one: links
pub(crate) const LINK_H: f32 = 22.0;
pub(crate) const BTN_H: f32 = 38.0;
pub(crate) const BTN_Y: f32 = DESK_H + 16.0;
pub(crate) const BTN_W: f32 = 150.0;
pub(crate) const PRIMARY_W: f32 = 200.0; // "Nothing selected" is long in some languages

pub(crate) fn primary_box() -> Box4 {
    [WIN_W - PAD - PRIMARY_W, BTN_Y, WIN_W - PAD, BTN_Y + BTN_H]
}

pub(crate) fn back_box() -> Box4 {
    let p = primary_box();
    [p[0] - 10.0 - BTN_W, p[1], p[0] - 10.0, p[3]]
}

/// The language drop-down left of the buttons.
pub(crate) fn lang_box() -> Box4 {
    let b = back_box();
    [b[0] - 10.0 - 134.0, BTN_Y + 4.0, b[0] - 10.0, BTN_Y + BTN_H - 4.0]
}

/// "Remove WinRust": plain red text at the bottom left.
pub(crate) fn rollback_box() -> Box4 {
    [PAD, LINK_T, PAD + 180.0, LINK_T + LINK_H]
}

pub(crate) fn shortcuts_box() -> Box4 {
    [PAD + 190.0, LINK_T, PAD + 340.0, LINK_T + LINK_H]
}

/// The only link of its page: "Try for 15 minutes" while nothing is installed, "WinRust Notepad as default…" when done.
pub(crate) fn wide_link_box() -> Box4 {
    [PAD, LINK_T, lang_box()[0] - 10.0, LINK_T + LINK_H]
}

/// "New version v0.6.0" after the version.
pub(crate) fn update_box() -> Box4 {
    [PAD + 130.0, UP_T, lang_box()[0] - 10.0, UP_T + LINK_H]
}

thread_local! { pub(crate) static SHOW_DEFAULT: Cell<Option<bool>> = const { Cell::new(None) }; } // computed once per job

/// After installing wintools, when the signed-in user's .txt still opens with another program: Windows lets only the user
/// pick the default, so the done page links to Settings > Default apps > WinRust Notepad, where one click sets it.
pub(crate) fn show_default_link() -> bool {
    SHOW_DEFAULT.with(|c| {
        c.get().unwrap_or_else(|| {
            let installed = RESULTS.lock().unwrap().iter().any(|(i, install, err)| *install && err.is_none() && PLUGINS[*i].name == "wintools");
            let notepad = wt_installed_selection().has(winrust_common::wintools::WtTool::Notepad);
            let v = installed && notepad && !text_default_is_ours();
            c.set(Some(v));
            v
        })
    })
}

/// The user's handler for .txt is WinRust Notepad (UserChoiceLatest on newer Windows 11, else UserChoice).
pub(crate) fn text_default_is_ours() -> bool {
    let base = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.txt";
    let choice = reg_str(&format!(r"{base}\UserChoiceLatest\ProgId"), "ProgId").or_else(|| reg_str(&format!(r"{base}\UserChoice"), "ProgId"));
    choice.is_some_and(|p| p.eq_ignore_ascii_case("WinRustText"))
}

/// On/off switch inside the settings panel's first row.
pub(crate) fn switch_box(w: f32) -> Box4 {
    let (d, _, _) = settings_boxes(w);
    let mid = d[1] + 72.0 + 32.0;
    [d[2] - 24.0 - 16.0 - 40.0, mid - 12.0, d[2] - 24.0 - 16.0, mid + 12.0]
}

pub(crate) const LANG_ITEM_H: f32 = 26.0; // one item of the open list
pub(crate) const LANG_LIST: &str = "WinRustLangList";

/// Dialog panel and its (cancel, ok) buttons. Grows with the text: warnings must not end in "...".
pub(crate) fn dialog_boxes(w: f32) -> (Box4, Box4, Box4) {
    // shortcut: lines are estimated from the length (wide scripts count double); measure the text if it still gets cut
    let lines: usize = DIALOG.with_borrow(|d| d.as_ref().map_or(0, |d| d.text.lines().map(|l| l.chars().map(|c| if c >= '\u{2E80}' { 2 } else { 1 }).sum::<usize>().div_ceil(82).max(1)).sum()));
    panel_boxes(w, (lines as f32 * 17.5 + 150.0).clamp(240.0, WIN_H - 16.0))
}

/// The settings panel (one switch) and its (unused, done) buttons: a dialog's, shorter.
pub(crate) fn settings_boxes(w: f32) -> (Box4, Box4, Box4) {
    panel_boxes(w, 210.0)
}

pub(crate) fn panel_boxes(w: f32, dh: f32) -> (Box4, Box4, Box4) {
    let dw = 640.0;
    let (l, t) = ((w - dw) / 2.0, (WIN_H - dh) / 2.0);
    let (bt, r) = (t + dh - 20.0 - BTN_H, l + dw - 20.0);
    ([l, t, l + dw, t + dh], [r - BTN_W - 8.0 - BTN_W, bt, r - BTN_W - 8.0, bt + BTN_H], [r - BTN_W, bt, r, bt + BTN_H])
}
