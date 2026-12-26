use std::ptr::null;
use winapi::shared::windef::HWND;
use super::*;

/// Asks for the paint that found the state in use.
pub const REPAINT_TIMER: usize = 78;
pub const TOAST_TIMER: usize = 79;

/// A button of the header without its label: only the icon, the label is its tooltip.
pub const ICON_BTN_W: f64 = 36.0;

/// The header's buttons lose their labels from the left until together they fit in `room`, so that they never reach the search.
fn fit_buttons(widths: &mut [i32], icon: i32, room: i32) {
    for i in 0..widths.len() {
        if widths.iter().sum::<i32>() <= room {
            return;
        }
        widths[i] = widths[i].min(icon);
    }
}

impl App {
    // ================= раскладка =================
    pub fn compute_layout(&self, g: &G, ui: &Ui, d: &Data, w: i32, h: i32) -> Lay {
        let s = g.s;
        let px = |v: f64| (v * s).round() as i32;
        let nav_w = px(if ui.nav_open { NAV_W_OPEN } else { NAV_W });
        let nav = R::new(0, 0, nav_w, h);
        let nav_toggle = R::new(0, px(6.0), px(NAV_W), px(6.0 + 44.0));
        let nav_items: Vec<R> = (0..NAV.len()).map(|i| R::new(0, px(56.0 + i as f64 * 44.0), nav_w, px(56.0 + i as f64 * 44.0 + 44.0))).collect();
        let band = R::new(nav_w, 0, w, px(BAND_H));
        let title = R::new(band.l + px(20.0), 0, band.l + px(320.0), band.b);
        // кнопки справа налево
        let mut buttons = vec![];
        let mut right = band.r - px(12.0);
        // like Windows' own: with Explorer selected on "Processes" the button restarts it instead of taking the desktop away
        let restart = ui.page == Page::Processes && ui.sel.as_ref().and_then(|k| ui.rows.iter().find(|r| &r.key == k)).is_some_and(crate::restart::offered);
        let mut all = page_buttons(ui.page);
        if let Some(b) = all.iter_mut().find(|b| restart && b.0 == Btn::EndTask) {
            *b = (Btn::Restart, crate::restart::label(), '\u{E72C}');
        }
        let mut widths: Vec<i32> = all.iter().map(|b| if b.1.is_empty() { px(ICON_BTN_W) } else { g.text_w(b.1, Font::Ui) + px(48.0) }).collect();
        let search_l = title.l + (g.text_w(page_title(ui.page), Font::Title) + px(20.0)).max(px(190.0));
        let cue_w = g.text_w(search_placeholder(), Font::Ui);
        let need_search = search_min_w(cue_w, s);
        if ui.page_has_search() {
            let room = right - search_l - need_search - px(12.0) - px(4.0) * all.len() as i32;
            fit_buttons(&mut widths, px(ICON_BTN_W), room);
        }
        for ((btn, label, glyph), bw) in all.into_iter().zip(widths).rev() {
            let r = R::new(right - bw, px(10.0), right, px(10.0 + 32.0));
            buttons.push((r, btn, label, glyph));
            right -= bw + px(4.0);
        }
        buttons.reverse();
        let btn_left = buttons.first().map_or(band.r, |b| b.0.l);
        let sw = px(SEARCH_MAX_LOGICAL).max(need_search).min((btn_left - px(12.0) - search_l).max(px(SEARCH_MIN_LOGICAL)));
        let sx = ((band.l + btn_left) / 2 - sw / 2 + px(60.0)).min(btn_left - px(12.0) - sw).max(search_l);
        let search = R::new(sx, px(10.0), sx + sw, px(10.0 + 32.0));
        let search_cue = search_cue_for_width(sw, cue_w, s, lang!());
        let body = R::new(nav_w, band.b, w, h);
        let mut lay = Lay {
            client: R::new(0, 0, w, h),
            nav,
            nav_toggle,
            nav_items,
            band,
            title,
            search,
            search_cue,
            buttons,
            body,
            header: R::new(0, 0, 0, 0),
            rows_area: R::new(0, 0, 0, 0),
            cols: vec![],
            col_x: vec![],
            vbar: R::new(0, 0, 0, 0),
            perf_list: R::new(0, 0, 0, 0),
            perf_items: vec![],
            perf_main: R::new(0, 0, 0, 0),
            perf_content_h: 0.0,
            perf_last_bottom: 0,
            setting_cards: vec![],
            run_panel: R::new(0, 0, 0, 0),
            run_label: R::new(0, 0, 0, 0),
            run_input: R::new(0, 0, 0, 0),
            run_ok: R::new(0, 0, 0, 0),
            run_cancel: R::new(0, 0, 0, 0),
            run_browse: R::new(0, 0, 0, 0),
        };
        if ui.has_table() {
            let cols = columns(ui.page);
            let hh = px(if ui.page == Page::Processes { 56.0 } else { 36.0 });
            lay.header = R::new(body.l, body.t, body.r, body.t + hh);
            lay.rows_area = R::new(body.l, body.t + hh, body.r, body.b);
            lay.cols = order::shown(&order::whole(d.cfg.cols.get(&(ui.page as usize)), cols.len()));
            let fixed: f64 = lay.cols.iter().map(|&i| col_width(&d.cfg, ui.page, i, cols[i].w)).sum();
            let rest = (body.w() as f64 - fixed * s).max(px(140.0) as f64);
            let mut x = body.l;
            lay.col_x.push(x);
            for &i in &lay.cols {
                let w = col_width(&d.cfg, ui.page, i, cols[i].w);
                x += if cols[i].w == 0.0 { rest as i32 } else { px(w) };
                lay.col_x.push(x);
            }
            lay.vbar = lay.rows_area;
        }
        match ui.page {
            Page::Performance => {
                // «Сводка графиков»: список ресурсов убран, график занимает всю страницу
                if d.cfg.summary {
                    lay.perf_list = R::new(body.l, body.t, body.l, body.b);
                    lay.perf_main = R::new(body.l + px(16.0), body.t + px(8.0), body.r - px(16.0), body.b - px(8.0));
                } else {
                    let list_w = px(268.0).min((body.w() / 3).max(px(200.0)));
                    lay.perf_list = R::new(body.l, body.t, body.l + list_w, body.b);
                    let n = perf_kinds(d).len().max(1) as i32;
                    let item_h = px(76.0).min((body.h() - px(16.0)) / n); // при множестве устройств пункты сжимаются
                    lay.perf_items = (0..n).map(|i| R::new(lay.perf_list.l + px(6.0), body.t + px(8.0) + i * item_h, lay.perf_list.r - px(6.0), body.t + px(8.0) + (i + 1) * item_h)).collect();
                    lay.perf_main = R::new(lay.perf_list.r + px(24.0), body.t + px(16.0), body.r - px(24.0), body.b - px(12.0));
                    lay.vbar = R::new(lay.perf_list.r + px(1.0), lay.perf_main.t, body.r, lay.perf_main.b);
                    let pl = perf_layout(lay.perf_main, s, perf_metrics(d, ui.perf_sel));
                    lay.perf_content_h = pl.content_h as f64;
                    lay.perf_last_bottom = pl.last_bottom;
                }
            }
            Page::Settings => {
                let ids = [SettingId::Theme, SettingId::Tray, SettingId::Autostart, SettingId::Etw, SettingId::GpuTemp, SettingId::AskEnd];
                let cw = (body.w() - px(48.0)).min(px(900.0));
                lay.setting_cards = ids.iter().enumerate().map(|(i, id)| (R::new(body.l + px(24.0), body.t + px(16.0) + i as i32 * px(76.0), body.l + px(24.0) + cw, body.t + px(16.0) + i as i32 * px(76.0) + px(66.0)), *id)).collect();
            }
            _ => {}
        }
        // окно «Запустить новую задачу» — по центру рабочей области
        if ui.run {
            let w = px(560.0).min(body.w() - px(40.0));
            let h = px(196.0);
            let x = body.l + (body.w() - w) / 2;
            let y = body.t + ((body.h() - h) / 2 - px(56.0)).max(px(16.0));
            lay.run_panel = R::new(x, y, x + w, y + h);
            lay.run_label = R::new(x + px(24.0), y + px(56.0), x + px(24.0) + px(58.0), y + px(56.0) + px(30.0));
            lay.run_input = R::new(x + px(24.0) + px(66.0), y + px(56.0), x + w - px(24.0), y + px(56.0) + px(30.0));
            // кнопки справа налево: «Обзор…», «Отмена», «ОК» (как в «Выполнить»)
            let bw = px(96.0);
            let (bt, bb) = (y + h - px(26.0) - px(30.0), y + h - px(26.0));
            lay.run_browse = R::new(x + w - px(24.0) - bw, bt, x + w - px(24.0), bb);
            lay.run_cancel = R::new(lay.run_browse.l - px(12.0) - bw, bt, lay.run_browse.l - px(12.0), bb);
            lay.run_ok = R::new(lay.run_cancel.l - px(12.0) - bw, bt, lay.run_cancel.l - px(12.0), bb);
        }
        lay
    }

    pub(super) fn scroll_area_h(&self, ui: &Ui, lay: &Lay) -> f64 {
        match ui.page {
            Page::Performance => lay.perf_main.h() as f64,
            _ if ui.has_table() => lay.rows_area.h() as f64,
            _ => lay.body.h() as f64,
        }
    }

    pub(super) fn content_height(&self, g: &G, ui: &Ui, lay: &Lay, d: &Data) -> f64 {
        match ui.page {
            Page::Performance => lay.perf_content_h,
            Page::Insights => {
                let w = (lay.body.w() - g.px(48.0)).min(g.px(900.0));
                d.hints().iter().map(|h| (g.wrap_h(h, Font::Ui, w - g.px(32.0)) + g.px(34.0)) as f64).sum::<f64>() + g.px(32.0) as f64
            }
            _ => ui.rows.len() as f64 * g.px(ROW_H) as f64,
        }
    }

    // ================= рисование =================
    pub fn paint(&self, hwnd: HWND) {
        let (Ok(d), Ok(mut ui)) = (self.data.try_borrow(), self.ui.try_borrow_mut()) else {
            // the state is in use further up the stack: left invalid, the window would get WM_PAINT again at once, in a loop
            unsafe {
                ValidateRect(hwnd, null());
                SetTimer(hwnd, REPAINT_TIMER, 15, None);
            }
            return;
        };
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right, rc.bottom);
            if w > 0 && h > 0 {
                let mem = winapi::um::wingdi::CreateCompatibleDC(hdc);
                let bmp = winapi::um::wingdi::CreateCompatibleBitmap(hdc, w, h);
                let old = winapi::um::wingdi::SelectObject(mem, bmp as *mut _);
                let g = G { dc: mem, seen: hdc, s: self.scale, th: ui.th, fonts: &self.fonts };
                let lay = self.compute_layout(&g, &ui, &d, w, h);
                // прокрутка не должна выходить за содержимое
                let area_h = self.scroll_area_h(&ui, &lay);
                let max_scroll = (self.content_height(&g, &ui, &lay, &d) - area_h).max(0.0);
                ui.scroll = ui.scroll.clamp(0.0, max_scroll);
                ui.lay = Some(lay);
                // the wheel and the refresh move rows under a pointer that stands still
                if ui.hover_list && ui.drag.is_none() && ui.col_drag.is_none() && ui.head_drag.is_none() {
                    ui.hit = self.hit_test(&ui, ui.mouse.0, ui.mouse.1);
                }
                let ui = &*ui;
                let Some(lay) = &ui.lay else { unreachable!() };
                g.fill(R::new(ps.rcPaint.left, ps.rcPaint.top, ps.rcPaint.right, ps.rcPaint.bottom), ui.th.bg);
                match ui.page {
                    Page::Performance => self.draw_performance(&g, ui, &d, lay),
                    Page::Insights => self.draw_insights(&g, ui, &d, lay),
                    Page::Settings => self.draw_settings(&g, ui, &d, lay),
                    _ => self.draw_table(&g, ui, &d, lay),
                }
                self.draw_band(&g, ui, &d, lay);
                self.draw_nav(&g, ui, lay);
                self.draw_overlay(&g, ui, lay.client);
                self.draw_run_dialog(&g, ui, lay);
                self.keep_looks(&g, ui, &d);
                winapi::um::wingdi::BitBlt(hdc, 0, 0, w, h, mem, 0, 0, winapi::um::wingdi::SRCCOPY);
                winapi::um::wingdi::SelectObject(mem, old);
                winapi::um::wingdi::DeleteObject(bmp as *mut _);
                winapi::um::wingdi::DeleteDC(mem);
                if let Some(path) = layout_log_path() {
                    // только для автотестов: где лежат кнопки, шапка и первая строка (физические пиксели клиентской области)
                    let mut t = format!("scale={}\nrow0={:?}\nheader={:?}\n", self.scale, (lay.rows_area.l, lay.rows_area.t, lay.rows_area.r, lay.rows_area.b), (lay.header.l, lay.header.t, lay.header.r, lay.header.b));
                    for (r, b, _, _) in &lay.buttons {
                        t += &format!("{:?}={},{},{},{}\n", b, r.l, r.t, r.r, r.b);
                    }
                    for (i, r) in lay.nav_items.iter().enumerate() {
                        t += &format!("nav{i}={},{},{},{}\n", r.l, r.t, r.r, r.b);
                    }
                    t += &format!("toggle={},{},{},{}\ncols={:?}\n", lay.nav_toggle.l, lay.nav_toggle.t, lay.nav_toggle.r, lay.nav_toggle.b, lay.col_x);
                    t += &format!("run={},{},{},{}\nrunok={},{},{},{}\n", lay.run_panel.l, lay.run_panel.t, lay.run_panel.r, lay.run_panel.b, lay.run_ok.l, lay.run_ok.t, lay.run_ok.r, lay.run_ok.b);
                    if ui.page == Page::Performance {
                        t += &format!(
                            "perf_main={},{},{},{}\nperf_vbar={},{},{},{}\nperf_content_h={:.0}\nperf_scroll={:.0}\nperf_max_scroll={:.0}\nperf_last_bottom={}\n",
                            lay.perf_main.l, lay.perf_main.t, lay.perf_main.r, lay.perf_main.b,
                            lay.vbar.l, lay.vbar.t, lay.vbar.r, lay.vbar.b,
                            lay.perf_content_h, ui.scroll, max_scroll, lay.perf_last_bottom
                        );
                    }
                    let _ = std::fs::write(path, t);
                }
            }
            EndPaint(hwnd, &ps);
        }
        drop(ui);
        self.place_search();
        self.place_run_input();
    }

    /// Ставит поле поиска в шапку (оно настоящее, а рамка вокруг нарисована).
    pub fn place_search(&self) {
        let ui = self.ui.borrow();
        let Some(lay) = &ui.lay else { return };
        let show = ui.page_has_search() && !ui.run; // окно «Запустить новую задачу» убирает поиск
        let s = self.scale;
        let r = lay.search;
        if self.search_rect.get() != r || self.search.visible() != show {
            self.search_rect.set(r);
            let lg = |v: i32| (v as f64 / s).round() as i32;
            self.search.set_position(lg(r.l) + 10, lg(r.t) + 7);
            self.search.set_size((lg(r.w()) - 44).max(40) as u32, 20);
            self.search.set_visible(show);
        }
        if self.search_cue.get() != lay.search_cue {
            self.search_cue.set(lay.search_cue);
            self.search.set_placeholder_text(Some(lay.search_cue));
        }
    }

    pub fn invalidate(&self) {
        if let Some(h) = self.win.handle.hwnd() {
            unsafe { InvalidateRect(h, null(), 0) };
        }
    }

    // ================= окно «Запустить новую задачу» =================

}

#[cfg(test)]
mod tests {
    use super::fit_buttons;

    #[test]
    fn labels_go_from_the_left_until_the_buttons_fit() {
        let fit = |room| {
            let mut w = [200, 130, 190, 36];
            fit_buttons(&mut w, 36, room);
            w
        };
        assert_eq!(fit(556), [200, 130, 190, 36], "all fit");
        assert_eq!(fit(555), [36, 130, 190, 36]);
        assert_eq!(fit(300), [36, 36, 190, 36]);
        assert_eq!(fit(0), [36; 4], "never narrower than the icons");
    }
}
