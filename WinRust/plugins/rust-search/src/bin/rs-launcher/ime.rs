use crate::*;

/// A Run-box entry ("cmd", "%appdata%", "control") as a real path the shell has an icon for: %VARIABLES% expanded and a
/// bare name looked up on PATH and in App Paths before trying an installed app's display name.
pub(crate) unsafe fn icon_path(p: &str, run: bool) -> String {
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    let e = run::expand(p);
    if e.contains(['\\', '/', ':']) {
        return e;
    }
    let mut b = [0u16; 520];
    let n = SearchPathW(null(), wide(&e).as_ptr(), wide(".exe").as_ptr(), b.len() as u32, b.as_mut_ptr(), null_mut()) as usize;
    if n > 0 && n < b.len() { return String::from_utf16_lossy(&b[..n]); }
    if !run { return e; }
    let ext = if e.as_bytes().last_chunk::<4>().is_some_and(|s| s.eq_ignore_ascii_case(b".exe")) { "" } else { ".exe" };
    for root in ["HKCU", "HKLM"] {
        let key = format!(r"{root}\Software\Microsoft\Windows\CurrentVersion\App Paths\{e}{ext}");
        if let Some(path) = winrust_common::reg::get_text(&key, "") {
            return run::expand(path.trim_matches('"'));
        }
    }
    run::app_row(p, &winrust_common::apps::catalog()).unwrap_or(e)
}

// Icons load on a worker thread: SHGetFileInfoW can hang for minutes on a cloud-only file or an offline drive,
// and on the window thread that froze the card for good (#134). Rows show without an icon until it arrives.
pub(crate) const WM_ICONS: u32 = WM_APP + 9;
pub(crate) static ICONS_DONE: std::sync::Mutex<Vec<(String, isize)>> = std::sync::Mutex::new(Vec::new());

/// Where the IME should put its composition text and its candidate list: the spot the input row draws the caret at.
///
/// The card is a borderless popup without child controls, so there is nothing for the IME to anchor to on its own: without
/// an explicit position Windows falls back to (0, 0), which put the candidate list in the screen's top-left corner. Told once
/// is not enough either — the position has to be re-stated whenever the text, the window height or the input method changes
/// (a switch drops the old one), so `ime_follow` is called from all of those places, not only at the start of a composition.
pub(crate) unsafe fn place_ime(h: HWND) {
    use windows_sys::Win32::UI::Input::Ime::{CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow};
    let (scale, font, text, cursor, extra) = st(|s| (s.scale, s.fonts[F_INPUT], s.text.clone(), s.cursor(), history_h(s)));
    let start = st(|s| s.edit.composing.as_ref().map_or(cursor, |c| c.shown.start)); // the list stays under the start of the word
    let p = |v: i32| (v as f32 * scale).round() as i32;
    let mut rc: RECT = zeroed();
    if GetClientRect(h, &mut rc) == 0 {
        return;
    }
    let dc = GetDC(h);
    let widths = editor::positions(dc, font, &text);
    ReleaseDC(h, dc);
    let left = st(|s| {
        s.edit.offset = editor::scroll(s.edit.offset, widths[cursor], *widths.last().unwrap(), rc.right - p(86));
        s.edit.offset
    });
    let x = p(58) + (widths[start] - left).max(0) + p(2);
    // the composition runs at the input row's baseline; the candidate list opens just under the whole input row, so neither
    // the card nor the typed text hides it (it used to start inside the input box, which read as "jumping to the top")
    let (top, bottom) = (p(extra + INPUT_H / 2 - 12), p(extra + INPUT_H + 6));
    let imc = ImmGetContext(h);
    if !imc.is_null() {
        let mut cf: COMPOSITIONFORM = zeroed();
        cf.dwStyle = CFS_POINT;
        cf.ptCurrentPos = POINT { x, y: top };
        ImmSetCompositionWindow(imc, &cf);
        let mut cand: CANDIDATEFORM = zeroed();
        cand.dwStyle = CFS_CANDIDATEPOS;
        cand.ptCurrentPos = POINT { x, y: bottom };
        ImmSetCandidateWindow(imc, &cand);
        ImmReleaseContext(h, imc);
    }
    // kept for the TSF fallback: `WM_IME_REQUEST` asks for these when no hIMC could be set directly (Microsoft Pinyin and
    // other TSF IMEs do that), and `WM_IME_SETCONTEXT` asks for the composition window
    st(|s| s.ime = Some((x, top, bottom)));
}

/// Restates the IME position after anything that can move the caret or hand the card to another input method.
pub(crate) unsafe fn ime_follow(h: HWND) {
    // only while the card is on screen and no dialog of ours has it: a hidden card has no caret to point at
    if IsWindowVisible(h) != 0 && st(|s| s.ta > 0.0) {
        place_ime(h);
    }
}

/// `WM_IME_COMPOSITION`: takes the text into the field, which draws it in its own font (#3236). False = not read, Windows
/// has to handle the message. True must not reach DefWindowProc: that sends the confirmed text again as WM_CHAR.
pub(crate) unsafe fn compose(h: HWND, flags: u32) -> bool {
    use windows_sys::Win32::UI::Input::Ime::{GCS_COMPATTR, GCS_COMPCLAUSE, GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext};
    unsafe fn read(imc: HIMC, kind: u32) -> Option<Vec<u16>> {
        let bytes = usize::try_from(ImmGetCompositionStringW(imc, kind, null_mut(), 0)).ok()?;
        let mut text = vec![0u16; bytes / 2];
        let got = usize::try_from(ImmGetCompositionStringW(imc, kind, text.as_mut_ptr().cast(), (text.len() * 2) as u32)).ok()?;
        text.truncate(got / 2);
        Some(text)
    }
    let imc = ImmGetContext(h);
    if imc.is_null() {
        return false;
    }
    let result = if flags & GCS_RESULTSTR != 0 { read(imc, GCS_RESULTSTR) } else { Some(vec![]) };
    let unfinished = if flags & (GCS_COMPSTR | GCS_CURSORPOS | GCS_COMPATTR | GCS_COMPCLAUSE) != 0 { read(imc, GCS_COMPSTR).unwrap_or_default() } else { vec![] };
    let caret = usize::try_from(ImmGetCompositionStringW(imc, GCS_CURSORPOS, null_mut(), 0)).unwrap_or(usize::MAX);
    ImmReleaseContext(h, imc);
    let Some(result) = result else { return false };
    compose_step(h, &result, &unfinished, caret);
    true
}

/// One step of the composition; all empty = it is over, and what was not confirmed goes.
pub(crate) unsafe fn compose_step(h: HWND, result: &[u16], unfinished: &[u16], caret: usize) {
    if st(|s| s.menu.is_some() || s.purge.is_some()) {
        return; // the field takes no typing under them
    }
    if st(|s| { s.caret = true; s.compose(result, unfinished, caret) }) {
        text_changed(h);
    } else {
        ime_follow(h);
        InvalidateRect(h, null(), 0);
    }
}

/// Has the input method confirm its unfinished text, before the caret goes elsewhere or the card closes.
pub(crate) unsafe fn finish_ime(h: HWND) {
    use windows_sys::Win32::UI::Input::Ime::{CPS_COMPLETE, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR};
    if st(|s| s.edit.composing.is_none()) {
        return;
    }
    let imc = ImmGetContext(h);
    if !imc.is_null() {
        ImmNotifyIME(imc, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
        ImmReleaseContext(h, imc);
    }
}

/// `WM_IME_REQUEST`: a TSF input method asks where its text and its list belong. `wParam` names the question, `lParam` the
/// struct to fill in; a non-zero result means "answered". TSF IMEs (Microsoft Pinyin among them) prefer this to `hIMC`, and
/// the card has no `hIMC` to give them when none is attached yet, so answering here is what keeps the list at the caret.
pub(crate) unsafe fn ime_request(h: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use windows_sys::Win32::UI::Input::Ime::{CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM, IMR_CANDIDATEWINDOW, IMR_COMPOSITIONWINDOW};
    let _ = h;
    let Some((x, top, bottom)) = st(|s| s.ime) else { return 0 };
    if lp == 0 {
        return 0;
    }
    match wp as u32 {
        IMR_COMPOSITIONWINDOW => {
            let cf = lp as usize as *mut COMPOSITIONFORM;
            (*cf).dwStyle = CFS_POINT;
            (*cf).ptCurrentPos = POINT { x, y: top };
            1
        }
        IMR_CANDIDATEWINDOW => {
            let cand = lp as usize as *mut CANDIDATEFORM;
            (*cand).dwIndex = 0;
            (*cand).dwStyle = CFS_CANDIDATEPOS;
            (*cand).ptCurrentPos = POINT { x, y: bottom };
            1
        }
        _ => 0,
    }
}

pub(crate) unsafe fn ensure_icons(h: HWND) {
    st(|s| {
        if s.icons.len() > 300 {
            for (_, i) in s.icons.drain() {
                if i != 0 {
                    DestroyIcon(i as _);
                }
            }
        }
    });
    // a pending path is cached as 0 at once, so it is asked for only once even if its worker never returns
    let need: Vec<String> = st(|s| {
        let need: Vec<String> = s.results.iter().skip(s.top).take(MAX_ROWS).filter(|p| !s.icons.contains_key(*p) && quick::split(p).is_none()).cloned().collect();
        need.iter().for_each(|p| _ = s.icons.insert(p.clone(), 0));
        need
    });
    if need.is_empty() {
        return;
    }
    let run = st(|s| s.run);
    let hw = h as isize;
    std::thread::spawn(move || unsafe {
        let _com = ComStaGuard::enter();
        for p in need {
            let path = icon_path(&p, run);
            let mut fi: SHFILEINFOW = zeroed();
            if winrust_common::apps::id_of(&path).is_some() {
                fi.hIcon = shell_item_icon(&path) as _;
            } else if run {
                fi.hIcon = run::alias_row(&path).map_or(0, |row| shell_item_icon(&row)) as _;
            }
            if fi.hIcon.is_null() {
                let path = wide(&path);
                SHGetFileInfoW(path.as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
                if fi.hIcon.is_null() {
                    // no icon of its own (unregistered type, vanished file): the generic one for that extension
                    SHGetFileInfoW(path.as_ptr(), 0x80, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES);
                }
            }
            ICONS_DONE.lock().unwrap().push((p, fi.hIcon as isize));
            PostMessageW(hw as HWND, WM_ICONS, 0, 0); // each icon shows as soon as it is ready
        }
    });
}

/// The icon of a shell item that is no file ("shell:AppsFolder\<app id>"): the path form of SHGetFileInfoW does not
/// parse it, its item id list does. 0 = none. Runs on the icon worker (COM is initialized there).
pub(crate) unsafe fn shell_item_icon(name: &str) -> isize {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::{SHGFI_PIDL, SHParseDisplayName}};
    let mut pidl = null_mut();
    if SHParseDisplayName(wide(name).as_ptr(), null_mut(), &mut pidl, 0, null_mut()) != 0 || pidl.is_null() {
        return 0;
    }
    let mut fi: SHFILEINFOW = zeroed();
    SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON);
    CoTaskMemFree(pidl as *const _);
    fi.hIcon as isize
}

