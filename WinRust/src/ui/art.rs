//! The pictures inside the desktop windows.
use super::*;

// ---------- the pictures inside the windows ----------

/// A 160 x 100 canvas fitted into a window's body.
pub(crate) struct Pic<'a> {
    pub(crate) ui: &'a Ui,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) k: f32,
}
impl Pic<'_> {
    pub(crate) unsafe fn rect(&self, x: f32, y: f32, w: f32, h: f32, c: u32, a: u8) {
        self.round(x, y, w, h, 2.0, c, a);
    }
    pub(crate) unsafe fn round(&self, x: f32, y: f32, w: f32, h: f32, rad: f32, c: u32, a: u8) {
        let (l, t) = (self.x + x * self.k, self.y + y * self.k);
        self.ui.shape([l, t, l + w * self.k, t + h * self.k], rad * self.k, argb(c, a));
    }
    pub(crate) unsafe fn poly(&self, pts: &[(f32, f32)], c: u32, a: u8) {
        self.ui.polygon(&self.map(pts), argb(c, a));
    }
    pub(crate) unsafe fn line(&self, pts: &[(f32, f32)], w: f32, c: u32) {
        self.ui.polyline(&self.map(pts), w * self.k, argb(c, 255));
    }
    pub(crate) fn map(&self, pts: &[(f32, f32)]) -> Vec<(f32, f32)> {
        pts.iter().map(|&(x, y)| (self.x + x * self.k, self.y + y * self.k)).collect()
    }
}

pub(crate) unsafe fn art(ui: &Ui, plugin: &Plugin, b: Box4, on: bool) {
    let name = plugin.name;
    let k = ((b[2] - b[0]) / 160.0).min((b[3] - b[1]) / 100.0);
    let p = Pic { ui, x: (b[0] + b[2] - 160.0 * k) / 2.0, y: (b[1] + b[3] - 100.0 * k) / 2.0, k };
    let c = if on { tile_color(name) } else { GREY };
    let (n, white) = (rgb(138, 143, 152), rgb(255, 255, 255));
    match name {
        "rust-search" => {
            p.rect(14.0, 12.0, 132.0, 20.0, c, 255);
            p.round(21.0, 17.0, 10.0, 10.0, 5.0, white, 255);
            p.round(23.0, 19.0, 6.0, 6.0, 3.0, c, 255);
            for (y, w) in [(46.0, 104.0), (60.0, 87.0), (74.0, 98.0), (88.0, 80.0)] {
                p.rect(22.0, y, w, 5.0, n, 153);
            }
        }
        "rtaskmgr-win32" => {
            let g = [(12.0, 70.0), (30.0, 58.0), (44.0, 66.0), (60.0, 34.0), (78.0, 52.0), (96.0, 24.0), (112.0, 48.0), (130.0, 40.0), (148.0, 56.0)];
            p.rect(12.0, 12.0, 136.0, 76.0, c, 45);
            p.poly(&[&g[..], &[(148.0, 88.0), (12.0, 88.0)]].concat(), c, 90);
            p.line(&g, 3.0, c);
        }
        "rust-explorer" => {
            p.rect(4.0, 4.0, 38.0, 92.0, n, 77);
            for x in [54.0, 90.0, 126.0] {
                for y in [18.0, 58.0] {
                    p.rect(x, y, 12.0, 8.0, c, 255);
                    p.rect(x, y + 4.0, 26.0, 20.0, c, 255);
                }
            }
        }
        "rust-explorer-app" => {
            p.rect(8.0, 6.0, 144.0, 14.0, c, 255);
            for y in [30.0, 46.0, 62.0, 78.0] {
                p.rect(12.0, y, 9.0, 9.0, c, 255);
                p.rect(28.0, y + 2.0, 60.0, 5.0, n, 153);
                p.rect(116.0, y + 2.0, 28.0, 5.0, n, 102);
            }
        }
        "wiztree" => {
            for (x, y, w, h, a) in [(8.0, 8.0, 70.0, 84.0, 255), (81.0, 8.0, 44.0, 48.0, 178), (128.0, 8.0, 24.0, 48.0, 115), (81.0, 59.0, 28.0, 33.0, 128), (112.0, 59.0, 40.0, 16.0, 217), (112.0, 78.0, 40.0, 14.0, 77)] {
                p.rect(x, y, w, h, c, a);
            }
        }
        "photoview" => {
            p.rect(12.0, 8.0, 136.0, 84.0, c, 64);
            p.round(102.0, 20.0, 20.0, 20.0, 10.0, if on { rgb(255, 214, 10) } else { white }, 255);
            p.poly(&[(12.0, 92.0), (58.0, 38.0), (86.0, 70.0), (104.0, 54.0), (148.0, 92.0)], c, 255);
        }
        "rust-settings" => {
            for (y, up) in [(20.0, true), (48.0, false), (76.0, true)] {
                p.rect(14.0, y, 74.0, 6.0, n, 178);
                p.round(112.0, y - 5.0, 32.0, 16.0, 8.0, if up && on { ACCENT } else { GREY }, 255);
                p.round(if up { 130.0 } else { 114.0 }, y - 3.0, 12.0, 12.0, 6.0, white, 255);
            }
        }
        "rust-shortcuts" => {
            for (x, y, w) in [(14.0, 16.0, 40.0), (60.0, 16.0, 40.0), (106.0, 16.0, 40.0), (14.0, 54.0, 26.0), (46.0, 54.0, 74.0), (126.0, 54.0, 20.0)] {
                p.round(x, y + 4.0, w, 28.0, 4.0, c, 115);
                p.round(x, y, w, 28.0, 4.0, c, 255);
            }
        }
        "wintools" => {
            p.rect(10.0, 10.0, 70.0, 80.0, n, 64);
            for (y, w) in [(20.0, 54.0), (33.0, 37.0), (46.0, 50.0), (59.0, 33.0), (72.0, 46.0)] {
                p.rect(18.0, y, w, 5.0, n, 153);
            }
            p.rect(90.0, 10.0, 60.0, 80.0, c, 77);
            p.rect(96.0, 16.0, 48.0, 13.0, c, 255);
            for y in [36.0, 53.0, 70.0] {
                for x in [96.0, 113.0, 130.0] {
                    p.rect(x, y, 14.0, 13.0, c, 204);
                }
            }
        }
        "debloat" => {
            p.poly(&[(80.0, 6.0), (120.0, 20.0), (120.0, 50.0), (112.0, 70.0), (98.0, 85.0), (80.0, 95.0), (62.0, 85.0), (48.0, 70.0), (40.0, 50.0), (40.0, 20.0)], c, 255);
            p.line(&[(62.0, 50.0), (76.0, 64.0), (100.0, 36.0)], 7.0, rgb(20, 40, 52));
        }
        "purge" => {
            for x in [14.0, 64.0, 114.0] {
                for y in [12.0, 56.0] {
                    p.round(x, y, 34.0, 34.0, 4.0, n, 90);
                    p.line(&[(x + 9.0, y + 9.0), (x + 25.0, y + 25.0)], 4.0, c);
                    p.line(&[(x + 25.0, y + 9.0), (x + 9.0, y + 25.0)], 4.0, c);
                }
            }
        }
        // a component without its own picture yet
        _ => ui.text_in(plugin.glyph, b, 40.0, 400, c, DT_CENTER | DT_VCENTER | DT_SINGLELINE, winrust_common::style::icon_face()),
    }
}
