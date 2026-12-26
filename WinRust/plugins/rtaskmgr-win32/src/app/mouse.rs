use crate::sys;
use std::cell::RefCell;
use winapi::shared::windef::HWND;
use super::*;

impl App {
    pub(super) fn hit_test(&self, ui: &Ui, x: i32, y: i32) -> Hit {
        let Some(lay) = &ui.lay else { return Hit::None };
        // открытое окно «Запустить новую задачу» забирает ввод целиком
        if ui.run {
            return if lay.run_ok.contains(x, y) {
                Hit::RunOk
            } else if lay.run_cancel.contains(x, y) {
                Hit::RunCancel
            } else if lay.run_browse.contains(x, y) {
                Hit::RunBrowse
            } else if lay.run_panel.contains(x, y) || lay.run_input.contains(x, y) {
                Hit::RunPanel
            } else {
                Hit::RunCancel // клик мимо панели закрывает, как у модального окна
            };
        }
        if lay.nav_toggle.contains(x, y) {
            return Hit::NavToggle;
        }
        if let Some(i) = lay.nav_items.iter().position(|r| r.contains(x, y)) {
            return Hit::Nav(i);
        }
        if lay.band.contains(x, y) {
            return lay.buttons.iter().find(|b| b.0.contains(x, y)).map_or(Hit::None, |b| Hit::Button(b.1));
        }
        match ui.page {
            Page::Performance => {
                if lay.perf_content_h > lay.perf_main.h() as f64 && lay.vbar.contains(x, y) && x >= lay.vbar.r - (12.0 * self.scale) as i32 {
                    return Hit::VBar;
                }
                lay.perf_items.iter().position(|r| r.contains(x, y)).map_or(Hit::None, Hit::PerfItem)
            }
            Page::Settings => lay.setting_cards.iter().position(|c| c.0.contains(x, y)).map_or(Hit::None, Hit::Setting),
            _ if ui.has_table() => {
                if lay.header.contains(x, y) {
                    let cols = columns(ui.page);
                    // сначала границы колонок: попасть в них должно быть проще, чем в заголовок (сортировку)
                    let tol = (5.0 * self.scale) as i32;
                    for i in 1..lay.col_x.len() {
                        if lay.cols.get(i - 1).and_then(|&c| cols.get(c)).is_none_or(|c| c.w == 0.0) {
                            continue; // гибкая колонка занимает остаток — тянуть её границу нечего
                        }
                        if (x - lay.col_x[i]).abs() <= tol {
                            return Hit::ColResize(i);
                        }
                    }
                    return lay.col_x.windows(2).position(|b| x >= b[0] && x < b[1]).map_or(Hit::None, Hit::Header);
                }
                if lay.rows_area.contains(x, y) {
                    let content = ui.rows.len() as f64 * (ROW_H * self.scale).round();
                    if content > lay.rows_area.h() as f64 && x >= lay.rows_area.r - (10.0 * self.scale) as i32 {
                        return Hit::VBar;
                    }
                    let i = ((y - lay.rows_area.t) as f64 + ui.scroll) / (ROW_H * self.scale).round();
                    let i = i.floor() as usize;
                    if i < ui.rows.len() {
                        let r = &ui.rows[i];
                        if r.header {
                            return Hit::None; // a section heading is no row to select
                        }
                        let chev_x = lay.col_x[0] + (12.0 * self.scale) as i32 + r.depth as i32 * (22.0 * self.scale) as i32;
                        if matches!(ui.page, Page::Processes | Page::Users) && r.expandable && x >= chev_x - (4.0 * self.scale) as i32 && x < chev_x + (22.0 * self.scale) as i32 {
                            return Hit::Chevron(i);
                        }
                        return Hit::Row(i);
                    }
                }
                Hit::None
            }
            _ => Hit::None,
        }
    }

    pub fn btn_enabled(&self, ui: &Ui, d: &Data, b: Btn) -> bool {
        enabled(ui, d, b)
    }

    /// The tip of the cell under the mouse: why a process is suspicious, or the whole text of a cell that is cut.
    fn cell_tip(&self, hwnd: HWND, ui: &Ui, lay: &Lay, row: usize, x: i32) -> Option<String> {
        let row = ui.rows.get(row)?;
        let p = (0..lay.cols.len()).find(|&p| x >= lay.col_x[p] && x < lay.col_x[p + 1])?;
        let c = lay.cols[p];
        if ui.page == Page::Processes && c == columns(ui.page).len() - 1 && !row.tip.is_empty() {
            return Some(row.tip.clone());
        }
        let text = row.cells.get(c).filter(|t| !t.is_empty())?;
        let need = unsafe {
            let dc = GetDC(hwnd);
            let g = G { dc, seen: std::ptr::null_mut(), s: self.scale, th: ui.th, fonts: &self.fonts };
            let left = if c == 0 { name_x(&g, ui.page, row) } else { g.px(8.0) };
            let w = left + g.text_w(text, Font::Ui) + g.px(8.0);
            ReleaseDC(hwnd, dc);
            w
        };
        (need > lay.col_x[p + 1] - lay.col_x[p]).then(|| tip_text(text))
    }

    // ================= события мыши/клавиатуры =================
    pub fn on_mouse_move(&self, hwnd: HWND, x: i32, y: i32) {
        let mut ui = self.ui.borrow_mut();
        ui.mouse = (x, y);
        ui.hover_list = !ui.run && ui.has_table() && ui.lay.as_ref().is_some_and(|l| l.rows_area.contains(x, y));
        if self.head_move(&mut ui, x) {
            drop(ui);
            return self.invalidate();
        }
        // тянем границу колонки: ширина = начальная + сдвиг мыши
        if let Some((i, x0, w0)) = ui.col_drag {
            if let Some(lay) = ui.lay.clone() {
                let s = self.scale;
                let j = i - 1;
                // не даём колонке уехать за правый край таблицы
                let max_w = (((lay.body.r - lay.col_x[j]) as f64) / s - 8.0).clamp(COL_MIN, COL_MAX);
                let w = (w0 + (x - x0) as f64 / s).clamp(COL_MIN, max_w);
                ui.hit = Hit::ColResize(i);
                let page = ui.page;
                drop(ui);
                let Some(&c) = lay.cols.get(j) else { return };
                {
                    let mut d = self.data.borrow_mut();
                    let v = d.cfg.colw.entry(page as usize).or_insert_with(|| columns(page).iter().map(|c| c.w).collect());
                    if v.len() < c + 1 {
                        v.resize(c + 1, 0.0);
                    }
                    v[c] = w;
                }
                self.invalidate();
                return;
            }
        }
        let hit = self.hit_test(&ui, x, y);
        let mut redraw = hit != ui.hit;
        ui.hit = hit;
        if let Some((sy, s0)) = ui.drag {
            if let Some(lay) = ui.lay.clone() {
                let (content, area) = if ui.page == Page::Performance {
                    (lay.perf_content_h, lay.perf_main.h() as f64)
                } else {
                    (ui.rows.len() as f64 * (ROW_H * self.scale).round(), lay.rows_area.h() as f64)
                };
                if content > area && area > 0.0 {
                    let thumb = ((area / content) * area).max(24.0 * self.scale).min(area);
                    ui.scroll = (s0 + (y - sy) as f64 * (content - area) / (area - thumb).max(1.0)).clamp(0.0, content - area);
                    redraw = true;
                }
            }
        }
        // подсказка над ячейкой появляется после короткой паузы
        let mut want_tip: Option<(String, (i32, i32))> = None;
        if let (Hit::Row(i), Some(lay)) = (hit, &ui.lay) {
            want_tip = self.cell_tip(hwnd, &ui, lay, i, x).map(|t| (t, (x, y)));
        }
        if let (Hit::Button(b), Some(lay)) = (hit, &ui.lay) {
            let icon_w = (ICON_BTN_W * self.scale).round() as i32;
            want_tip = lay.buttons.iter().find(|x| x.1 == b && !x.2.is_empty() && x.0.w() <= icon_w).map(|x| (x.2.to_string(), (x.0.l, x.0.b)));
        }
        if ui.tip.as_ref().is_some_and(|t| want_tip.as_ref().is_none_or(|w| w.0 != t.0)) {
            ui.tip = None;
            redraw = true;
        }
        let pending = want_tip.is_some();
        drop(ui);
        unsafe {
            if pending {
                *self.pending_tip().borrow_mut() = want_tip;
                SetTimer(hwnd, 77, 350, None);
            } else {
                KillTimer(hwnd, 77);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
        }
        if redraw {
            self.invalidate();
        }
    }

    pub(super) fn pending_tip(&self) -> &'static RefCell<Option<(String, (i32, i32))>> {
        thread_local! { static P: &'static RefCell<Option<(String, (i32, i32))>> = Box::leak(Box::new(RefCell::new(None))); }
        P.with(|p| *p)
    }

    pub fn on_tip_timer(&self, hwnd: HWND) {
        unsafe { KillTimer(hwnd, 77) };
        let Some(tip) = self.pending_tip().borrow_mut().take() else { return };
        if let Some(log) = std::env::var_os("RTASKMGR_TIP_LOG").filter(|_| !sys::is_admin()) {
            let _ = std::fs::write(log, &tip.0); // только для автотестов: какой текст показала бы подсказка
        }
        self.ui.borrow_mut().tip = Some(tip);
        self.invalidate();
    }

    pub fn on_mouse_leave(&self) {
        let mut ui = self.ui.borrow_mut();
        ui.hit = Hit::None;
        ui.hover_list = false;
        ui.tip = None;
        drop(ui);
        self.invalidate();
    }

}

/// A command line can be longer than the window is high.
pub(super) fn tip_text(s: &str) -> String {
    match s.char_indices().nth(600) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.into(),
    }
}

/// Whether a button above the list can be pressed.
pub(super) fn enabled(ui: &Ui, d: &Data, b: Btn) -> bool {
    match b {
        Btn::RunTask | Btn::More => true,
        Btn::SvcStart | Btn::SvcStop | Btn::StartEnable | Btn::StartDisable => ui.rows.iter().find(|r| Some(&r.key) == ui.sel.as_ref()).is_some_and(|r| applies(d, r, b)),
        Btn::EndTask | Btn::Restart | Btn::Efficiency | Btn::RuleDelete | Btn::BoostOn | Btn::BoostOff => ui.sel.is_some(),
    }
}

/// Whether there is anything to do for these buttons: a running service cannot be started, an enabled entry not enabled.
pub(super) fn applies(d: &Data, row: &Row, b: Btn) -> bool {
    let running = row.pids.iter().any(|&p| p != 0);
    let enabled = d.startup.iter().flatten().find(|s| s.key() == row.key).map(|s| s.enabled);
    match b {
        Btn::SvcStart => !running,
        Btn::SvcStop => running,
        Btn::StartEnable => enabled == Some(false),
        Btn::StartDisable => enabled == Some(true),
        _ => true,
    }
}
