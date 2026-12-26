//! Acha a barra, a bandeja, janelas em tela cheia e o espaco livre entre os icones.
use windows::{Win32::{Foundation::*, Graphics::Gdi::*, System::Threading::*, UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*}}, core::*};

/// Barra em uso. usable = visivel, dentro da tela e sem programa em tela cheia no monitor dela.
#[derive(Clone, Copy)]
pub struct Bar { pub index: usize, pub hwnd: HWND, pub rect: RECT, pub tray: i32, pub scale: f64, pub top: bool, pub usable: bool }

fn find(class: PCWSTR) -> Option<HWND> { unsafe { FindWindowW(class, None).ok() } }
fn rect(h: HWND) -> Option<RECT> { let mut r = RECT::default(); unsafe { GetWindowRect(h, &mut r).ok()? }; Some(r) }

/// Falso quando a barra na tela e a do Windows.
pub fn winrust() -> bool { find(w!("topbar")).is_some() }

/// True when the bar is the Oxid dock: a short, floating bar that does not span the monitor.
pub fn oxid(bar: &Bar) -> bool {
    if !winrust() { return false }
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let m = unsafe { MonitorFromWindow(bar.hwnd, MONITOR_DEFAULTTONEAREST) };
    unsafe { let _ = GetMonitorInfoW(m, &mut mi); }
    let mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
    (bar.rect.right - bar.rect.left) < mon_w * 9 / 10
}

/// Barras dos outros monitores, da esquerda para a direita.
pub fn others() -> Vec<HWND> {
    let class = if winrust() { w!("topbar_second") } else { w!("Shell_SecondaryTrayWnd") };
    let (mut all, mut last) = (vec![], None);
    while let Ok(h) = unsafe { FindWindowExW(None, last, class, None) } {
        if h.is_invalid() { break }
        if let Some(r) = rect(h) { all.push((r.left, r.top, h)) }
        last = Some(h);
    }
    all.sort_by_key(|b| (b.0, b.1));
    all.into_iter().map(|b| b.2).collect()
}

fn monitor(h: HWND) -> (HMONITOR, RECT) {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let m = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    unsafe { let _ = GetMonitorInfoW(m, &mut mi); }
    (m, mi.rcMonitor)
}

/// 0 = barra principal; 1, 2... = as dos outros monitores.
pub fn get(index: usize) -> Option<Bar> {
    let shell = find(w!("Shell_TrayWnd"));
    let hwnd = if index > 0 { *others().get(index - 1)? } else { find(w!("topbar")).or(shell)? };
    let r = rect(hwnd)?;
    let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f64 / 96.0;
    let mut tray = r.right - (330.0 * scale) as i32;
    if let Some(t) = shell.and_then(|s| unsafe { FindWindowExW(Some(s), None, w!("TrayNotifyWnd"), None).ok() }).and_then(rect)
        && t.left > r.left && t.left < r.right { tray = t.left }
    let (mon, m) = monitor(hwnd);
    let inside = r.top >= m.top - 2 && r.bottom <= m.bottom + 2;
    let usable = unsafe { IsWindowVisible(hwnd).as_bool() } && inside && r.right - r.left > r.bottom - r.top && !fullscreen(mon, m);
    Some(Bar { index, hwnd, rect: r, tray, scale, top: r.top + r.bottom < m.top + m.bottom, usable })
}

fn fullscreen(mon: HMONITOR, m: RECT) -> bool {
    unsafe {
        let f = GetForegroundWindow();
        if f.is_invalid() || monitor(f).0 != mon { return false }
        let Some(r) = rect(f) else { return false };
        if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom { return false }
        let mut c = [0u16; 128];
        let n = GetClassNameW(f, &mut c) as usize;
        let shell = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "topbar", "topbar_second"].contains(&String::from_utf16_lossy(&c[..n]).as_str());
        !shell && GetWindowLongW(f, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
    }
}

/// So sobe a janela quando a barra passou para a frente dela, para nao cobrir menus.
pub fn keep_above(h: HWND, bar: HWND) {
    unsafe {
        let mut w = GetWindow(h, GW_HWNDPREV);
        while let Ok(x) = w {
            if x.is_invalid() { return }
            if x == bar { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); return }
            w = GetWindow(x, GW_HWNDPREV);
        }
    }
}

/// Traz para a frente a janela de um programa aberto.
pub fn focus(process: &str) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let (pids, found) = &mut *(l.0 as *mut (Vec<u32>, Option<HWND>));
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if !pids.contains(&pid) || !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) { return true.into() }
            *found = Some(h);
            false.into()
        }
    }
    let mut data = (crate::volume::pids(process), None);
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut data as *mut _ as isize));
        if let Some(h) = data.1 {
            if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
            let _ = SetForegroundWindow(h);
        }
    }
}

/// Colunas ocupadas da barra; as do proprio widget (de skip.0 a skip.1, em pixels da tela) contam como livres.
/// So a faixa da barra e lida, e nada e guardado.
fn columns(r: RECT, skip: (i32, i32)) -> Option<Vec<bool>> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(bmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, bmp.into());
            if BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).is_ok() {
                let _ = GdiFlush();
                out = Some(used(std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize), w as usize, h as usize, skip.0 - r.left, skip.1 - r.left));
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

/// O fundo de cada linha e o tom do meio dela: so conta a coluna com varios pixels longe dele.
fn used(px: &[u8], w: usize, h: usize, skip_l: i32, skip_r: i32) -> Vec<bool> {
    let inset = h / 6;
    let tone = |x: usize, y: usize| { let i = (y * w + x) * 4; ((px[i] as i32 * 29 + px[i + 1] as i32 * 150 + px[i + 2] as i32 * 77) >> 8) as usize };
    let mut back = vec![0i32; h];
    for y in inset..h - inset {
        let mut count = [0usize; 256];
        for x in 0..w { count[tone(x, y)] += 1 }
        let (mut sum, mut b) = (count[0], 0);
        while sum <= w / 2 { b += 1; sum += count[b] }
        back[y] = b as i32;
    }
    let mut used: Vec<bool> = (0..w).map(|x| {
        if (x as i32) >= skip_l && (x as i32) < skip_r { return false }
        let (mut min, mut max, mut far) = (255, 0, 0);
        for y in inset..h - inset {
            let v = tone(x, y) as i32;
            (min, max) = (min.min(v), max.max(v));
            if (v - back[y]).abs() > 30 { far += 1 }
        }
        max - min > 30 && far > h / 12
    }).collect();
    // poucas colunas e nada por perto: risco solto do fundo
    let mut x = 0;
    while x < w {
        if used[x] {
            let (mut last, mut n, mut i) = (x, 0, x);
            while i < w && i - last <= 10 { if used[i] { last = i; n += 1 } i += 1 }
            if n < h / 8 { used[x..=last].fill(false) }
            x = last;
        }
        x += 1;
    }
    used
}

/// Onde comeca o grupo da direita (relogio e bandeja) e onde terminam os icones a esquerda de anchor(grupo).
pub fn scan(bar: &Bar, skip: (i32, i32), anchor: impl Fn(i32) -> i32) -> Option<(i32, i32)> {
    let r = bar.rect;
    let mut used = columns(r, skip)?;
    // Rusty lyrics stands right beside the widget and makes room when it grows: its text is no icon to shrink for
    let mut text = None; // one on each bar
    while let Ok(h) = unsafe { FindWindowExW(None, text, w!("rusty-lyrics"), w!("Rusty lyrics")) } {
        text = Some(h);
        if let Some(l) = rect(h).filter(|l| unsafe { IsWindowVisible(h) }.as_bool() && l.top < r.bottom && l.bottom > r.top) {
            for x in l.left.max(r.left)..l.right.min(r.right) { used[(x - r.left) as usize] = false }
        }
    }
    let mut group = bar.tray;
    if bar.index > 0 {
        // as outras barras nao publicam a bandeja: vai da direita ate o primeiro vao grande
        let (mut gap, limit) = (0, (40.0 * bar.scale) as i32);
        group = r.right;
        for x in (0..used.len()).rev() {
            if gap > limit { break }
            if used[x] { group = r.left + x as i32; gap = 0 } else { gap += 1 }
        }
        if group < r.right { group -= (6.0 * bar.scale) as i32 }
    }
    let from = anchor(group).min(if skip.0 < skip.1 { skip.0 } else { i32::MAX }) - r.left - 1;
    let end = (0..=from.min(used.len() as i32 - 1)).rev().find(|x| used[*x as usize]).map_or(r.left, |x| r.left + x + 1);
    Some((group, end))
}

/// true quando este e o unico widget aberto. Espera um anterior terminar de sair ("off" e logo "on").
pub fn single(name: PCWSTR) -> bool {
    unsafe {
        let Ok(m) = CreateMutexW(None, true, name) else { return false };
        GetLastError() != ERROR_ALREADY_EXISTS || matches!(WaitForSingleObject(m, 5000), WAIT_OBJECT_0 | WAIT_ABANDONED)
    }
}

#[cfg(test)]
mod tests {
    use super::used;
    #[test]
    fn finds_icons_and_ignores_gradient() {
        let (w, h) = (300usize, 36usize);
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w { for c in 0..3 { px[(y * w + x) * 4 + c] = (y * 3) as u8 } } }
        assert!(used(&px, w, h, 0, 0).iter().all(|u| !u));
        for y in 10..26 { for x in 100..120 { for c in 0..3 { px[(y * w + x) * 4 + c] = 255 } } }
        let u = used(&px, w, h, 0, 0);
        assert!(u[100] && u[119] && !u[99] && !u[120]);
        assert!(used(&px, w, h, 90, 130).iter().all(|u| !u));
    }
}
