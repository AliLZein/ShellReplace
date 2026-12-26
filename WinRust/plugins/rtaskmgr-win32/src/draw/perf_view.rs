use crate::{app::*, data::*, ui::*};
use std::collections::VecDeque;
use super::{PerfItem, device_width, graph::GraphBuffers, draw_vbar, graph_span, perf_layout::item_lines, perf_items_for, perf_layout, split_header, tile_cols};

impl App {
    pub fn draw_performance(&self, g: &G, ui: &Ui, d: &Data, lay: &Lay) {
        let th = g.th;
        let items = perf_items_for(d, Some(ui.perf_sel)); // the other items need only what the list draws
        let mut buffers = GraphBuffers::default();
        let sel_idx = items.iter().position(|i| i.kind == ui.perf_sel).unwrap_or(0);
        // «Сводка графиков»: только графики, без списка слева и без чисел под ними
        let summary = d.cfg.summary;
        g.fill(lay.perf_list, th.bg);
        for (i, r) in lay.perf_items.iter().enumerate() {
            let it = &items[i];
            let sel = sel_idx == i;
            let hov = ui.hit == Hit::PerfItem(i);
            let dx = if it.indent > 0 { g.px(18.0) * it.indent as i32 } else { 0 };
            if it.indent > 0 {
                g.vline(r.l + g.px(10.0), r.t, r.b, th.border);
            }
            let box_r = R::new(r.l + dx, r.t, r.r, r.b);
            if sel || hov {
                g.round(box_r.inset(g.px(2.0)), g.px(6.0), Some(if sel { th.sel } else { th.hover }), None);
            }
            let pad = g.px(10.0).min(r.h() / 7);
            let tw = if it.indent > 0 { g.px(56.0) } else { g.px(72.0) };
            let thumb = R::new(box_r.l + g.px(10.0), r.t + pad, box_r.l + g.px(10.0) + tw, r.b - pad);
            buffers.draw(g, thumb, it.thumb.as_deref().unwrap_or(&it.graphs[0].series), None, it.graphs[0].ymax, false, None);
            let tx = thumb.r + g.px(10.0);
            let details: Vec<&str> = [it.line1.as_str(), &it.line2].into_iter().filter(|s| !s.is_empty()).collect();
            let lines = item_lines(r.h(), g.s, details.len());
            let line = |(t, h): (i32, i32)| R::new(tx, r.t + t, r.r - g.px(6.0), r.t + t + h);
            g.text(line(lines[0]), &it.title, Font::Ui, th.text);
            // when only one detail fits, it is the last one: the load, not the model
            let dropped = details.len() + 1 - lines.len();
            for (&at, s) in lines[1..].iter().zip(&details[dropped..]) {
                g.text(line(at), s, Font::Small, th.dim);
            }
        }
        if !summary {
            g.vline(lay.perf_list.r, lay.perf_list.t, lay.perf_list.b, th.border);
        }

        let m = lay.perf_main;
        let it = &items[sel_idx];
        let gap = g.px(16.0);
        let name_w = device_width(m.w(), g.text_w(&it.big_title, Font::Huge), g.text_w(&it.device, Font::Big), gap);
        let split = m.r - name_w;
        // text_w (GetTextExtentPoint32W) меряет на несколько px шире, чем нужно DrawTextW, так что запас не нужен
        let title_r = if name_w > 0 { split - gap } else { m.r }; // нет подписи — нет и зазора

        if summary {
            g.text(R::new(m.l, m.t, title_r, m.t + g.px(48.0)), &it.big_title, Font::Huge, th.text);
            g.text_right(R::new(split, m.t + g.px(10.0), m.r, m.t + g.px(40.0)), &it.device, Font::Big, th.text);
            let block_h = (m.h() - g.px(78.0)).max(g.px(60.0));
            let block = R::new(m.l, m.t + g.px(56.0), m.r, m.t + g.px(56.0) + block_h);
            self.draw_graph_block(g, it, block, &mut buffers);
            g.text(R::new(m.l, block.b + g.px(2.0), m.l + g.px(200.0), block.b + g.px(20.0)), &graph_span(d.tick_ms), Font::Small, th.dim);
            g.text_right(R::new(m.r - g.px(100.0), block.b + g.px(2.0), m.r, block.b + g.px(20.0)), "0", Font::Small, th.dim);
            return;
        }

        let pl = perf_layout(m, g.s, it.metrics());
        let sy = ui.scroll.round() as i32;
        let shift = |r: R| R::new(r.l, r.t - sy, r.r, r.b - sy);
        let clip = R::new(lay.perf_list.r + g.px(1.0), lay.perf_main.t, lay.body.r, lay.perf_main.b);
        g.with_clip(clip, || {
            g.text(shift(R::new(m.l, m.t, title_r, m.t + g.px(48.0))), &it.big_title, Font::Huge, th.text);
            g.text_right(shift(R::new(split, m.t + g.px(10.0), m.r, m.t + g.px(40.0))), &it.device, Font::Big, th.text);

            let block = shift(pl.graph);
            self.draw_graph_block(g, it, block, &mut buffers);
            g.text(R::new(m.l, block.b + g.px(2.0), m.l + g.px(200.0), block.b + g.px(20.0)), &graph_span(d.tick_ms), Font::Small, th.dim);
            g.text_right(R::new(m.r - g.px(100.0), block.b + g.px(2.0), m.r, block.b + g.px(20.0)), "0", Font::Small, th.dim);
            if let Some((cap, segs)) = &it.composition {
                let cy = pl.comp_y - sy;
                g.text(R::new(m.l, cy, m.r, cy + g.px(18.0)), cap, Font::Small, th.dim);
                let br = R::new(m.l, cy + g.px(22.0), m.r, cy + g.px(22.0) + g.px(28.0));
                g.fill(br, th.bg.lerp(th.text, 0.06));
                let mut x = br.l;
                for (frac, color) in segs {
                    let w = (br.w() as f32 * frac) as i32;
                    g.fill(R::new(x, br.t, (x + w).min(br.r), br.b), *color);
                    x += w;
                }
                g.frame(br, th.border);
            }
            // крупные показатели слева и перечень сведений справа
            let (mut bx, mut by) = (m.l, pl.stats_y - sy);
            for (i, (label, value)) in it.stats.iter().enumerate() {
                let col_i = i % pl.stat_cols;
                if i > 0 && col_i == 0 {
                    bx = m.l;
                    by += g.px(66.0);
                }
                let lbl_r = (bx + pl.col_w).min(pl.stats_r);
                let val_r = if col_i + 1 < pl.stat_cols { (bx + pl.col_w + pl.col_gap - g.px(6.0)).min(pl.stats_r) } else { pl.stats_r };
                g.text(R::new(bx, by, lbl_r, by + g.px(18.0)), label, Font::Small, th.dim);
                g.text(R::new(bx, by + g.px(18.0), val_r, by + g.px(48.0)), value, Font::Big, th.text);
                bx += pl.col_w + pl.col_gap;
            }
            let mut ry = pl.facts_y - sy;
            for (k, v) in &it.facts {
                g.text(R::new(pl.facts_x, ry, pl.facts_x + pl.key_w, ry + g.px(22.0)), k, Font::Small, th.dim);
                g.text(R::new(pl.facts_x + pl.key_w, ry, m.r, ry + g.px(22.0)), v, Font::Small, th.text);
                ry += g.px(22.0);
            }
        });

        draw_vbar(g, lay.vbar, pl.content_h as f64, ui.scroll, ui.drag.is_some() || ui.hit == Hit::VBar);
    }

    /// Графики страницы: один большой, два друг под другом или сетка 2×N.
    fn draw_graph_block(&self, g: &G, it: &PerfItem, r: R, buffers: &mut GraphBuffers) {
        let gap = g.px(10.0);
        let mut one = |gs: &GraphSpec, rr: R| {
            let lab = g.px(18.0);
            let (lbl_r, rhs_l) = split_header(rr.l, rr.r, g.text_w(&gs.label, Font::Small) + g.px(4.0), g.text_w(&gs.right, Font::Small) + g.px(4.0), g.px(8.0));
            g.text(R::new(rr.l, rr.t, lbl_r, rr.t + lab), &gs.label, Font::Small, g.th.dim);
            g.text_right(R::new(rhs_l, rr.t, rr.r, rr.t + lab), &gs.right, Font::Small, g.th.dim);
            buffers.draw(g, R::new(rr.l, rr.t + lab + g.px(2.0), rr.r, rr.b), &gs.series, gs.shade, gs.ymax, true, gs.tag);
        };
        match it.layout {
            GLayout::Single => one(&it.graphs[0], r),
            GLayout::Stack => {
                let h1 = (r.h() as f32 * 0.62) as i32;
                one(&it.graphs[0], R::new(r.l, r.t, r.r, r.t + h1 - gap / 2));
                if let Some(g2) = it.graphs.get(1) {
                    one(g2, R::new(r.l, r.t + h1 + gap / 2, r.r, r.b));
                }
            }
            GLayout::Grid => {
                let n = it.graphs.len() as i32;
                let rows = (n + 1) / 2;
                let (cw, ch) = ((r.w() - gap) / 2, (r.h() - gap * (rows - 1)) / rows);
                for (i, gs) in it.graphs.iter().enumerate() {
                    let (cx, cy) = (r.l + (i as i32 % 2) * (cw + gap), r.t + (i as i32 / 2) * (ch + gap));
                    one(gs, R::new(cx, cy, cx + cw, cy + ch));
                }
            }
            GLayout::Tiles => {
                // подпись одна на всю сетку, у плиток её нет: иначе на 32 процессорах от графика ничего не останется
                let lab = g.px(18.0);
                let head = it.graphs.first();
                let left_s = head.map_or("", |h| h.label.as_str());
                let right_s = head.map_or("", |h| h.right.as_str());
                let left_w = g.text_w(left_s, Font::Small) + g.px(4.0);
                let right_w = g.text_w(right_s, Font::Small) + g.px(4.0);
                let (lbl_r, rhs_l) = split_header(r.l, r.r, left_w, right_w, g.px(8.0));
                g.text(R::new(r.l, r.t, lbl_r, r.t + lab), left_s, Font::Small, g.th.dim);
                g.text_right(R::new(rhs_l, r.t, r.r, r.t + lab), right_s, Font::Small, g.th.dim);
                if !it.legend.is_empty() {
                    let mut x = r.l + left_w + g.px(12.0);
                    let max_x = rhs_l - g.px(8.0);
                    let sw = g.px(8.0).max(4);
                    let sw_y = r.t + (lab - sw) / 2;
                    for &(color, text) in &it.legend {
                        if x + sw + g.px(4.0) + g.px(18.0) > max_x {
                            break;
                        }
                        g.fill(R::new(x, sw_y, x + sw, sw_y + sw), color);
                        let tx = x + sw + g.px(4.0);
                        let tr = (tx + g.text_w(text, Font::Small) + g.px(2.0)).min(max_x);
                        g.text(R::new(tx, r.t, tr, r.t + lab), text, Font::Small, g.th.dim);
                        x = tr + g.px(12.0);
                    }
                }
                let area = R::new(r.l, r.t + lab + g.px(2.0), r.r, r.b);
                let n = it.graphs.len() as i32;
                let tgap = g.px(4.0);
                let cols = tile_cols(n, area.w(), area.h());
                let rows = (n + cols - 1) / cols;
                let (cw, ch) = ((area.w() - tgap * (cols - 1)) / cols, (area.h() - tgap * (rows - 1)) / rows);
                for (i, gs) in it.graphs.iter().enumerate() {
                    let (cx, cy) = (area.l + (i as i32 % cols) * (cw + tgap), area.t + (i as i32 / cols) * (ch + tgap));
                    buffers.draw(g, R::new(cx, cy, cx + cw, cy + ch), &gs.series, gs.shade, gs.ymax, false, gs.tag);
                }
            }
        }
    }

    // ---------------- подсказка и уведомление ----------------
    // ---------------- окно «Запустить новую задачу» ----------------
}

pub struct GraphSpec<'a> {
    pub label: String,
    pub right: String,
    pub series: Vec<(&'a VecDeque<f32>, Rgb)>,
    /// Слой одной заливкой под линиями: время ядра у ЦП («Показать время ядра»).
    pub shade: Option<(&'a VecDeque<f32>, Rgb)>,
    pub ymax: f32,
    /// Необязательная метка типа ядра в левом верхнем углу плитки («P», «E», «LP»).
    pub tag: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GLayout {
    Single,
    Stack,
    Grid,
    /// Плитки одного размера под общей подписью: по графику на логический процессор.
    Tiles,
}

