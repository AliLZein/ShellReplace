//! Transforma o nome da musica no mapa que os efeitos usam: distancia ate a borda e relevo de letra inflada.
use crate::{cover::Pic, gfx::*, theme::Rgb};

pub const W: usize = 1600;
pub const H: usize = 480;
const RANGE: f64 = 64.0;
const ROUND: f32 = 30.0;

/// Tira "(feat. ...)", "- Remastered" e parecidos, que so diminuiriam a letra.
fn short(title: &str) -> String {
    let mut s = String::new();
    let mut close = None;
    let chars: Vec<char> = title.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if close.is_none() && (c == '(' || c == '[') && chars[i..].iter().any(|c| matches!(c, ')' | ']')) { close = Some(()); while s.ends_with(' ') { s.pop(); } }
        if close.is_none() { s.push(c) }
        if matches!(c, ')' | ']') { close = None }
        i += 1;
    }
    for dash in [" - ", " – "] { if let Some(p) = s.find(dash) { s.truncate(p) } }
    let s = s.trim();
    let s = if s.is_empty() { title } else { s };
    if s.chars().count() <= 44 { return s.into() }
    let head: String = s.chars().take(43).collect();
    let cut = head.rfind(' ').filter(|c| *c > 20).unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end_matches([' ', ',', '-']))
}

pub fn make(title: &str, round: bool) -> windows::core::Result<Pic> {
    let g = Gfx::new()?;
    let font = if round { g.font(&["Arial Rounded MT Bold".into(), "Arial Rounded MT".into(), "Segoe UI".into()]) } else { "Segoe UI".into() };
    let lay = |s: &str, size: f64| g.words(s, &font, size, 900, Some(size * 0.98), 1e4, 1.0).inspect(|t| t.centre());
    // uma linha, ou duas divididas no espaco mais perto do meio: vale a que deixar a letra maior
    let text = short(title);
    let words: Vec<&str> = text.split(' ').collect();
    let mut forms = vec![text.clone()];
    if let Some(two) = (1..words.len()).map(|i| (words[..i].join(" "), words[i..].join(" "))).min_by_key(|(a, b)| a.chars().count().max(b.chars().count())) { forms.push(format!("{}\n{}", two.0, two.1)) }
    let (room_x, room_y) = ((W - 260) as f64, (H - 170) as f64);
    let fit = |s: &str| lay(s, 100.0).map_or(100.0, |t| (100.0 * (room_x / t.width.max(1.0)).min(room_y / (98.0 * s.lines().count() as f64))).min(230.0));
    let best = forms.iter().map(|s| (fit(s), s)).fold((0.0, &forms[0]), |a, b| if b.0 > a.0 { b } else { a });
    let t = lay(best.1, best.0);
    let s = Surface::new(W as i32, H as i32)?;
    g.paint(&s, 1.0, |g| {
        g.rect(rc(0.0, 0.0, W as f64, H as f64), 0.0, Rgb(0, 0, 0), 1.0);
        if let Some(l) = &t {
            let (x, y, w, h) = l.ink();
            g.write(&t, (W as f64 - w) / 2.0 - x, (H as f64 - h) / 2.0 - y, WHITE, 1.0, true);
        }
    })?;
    let mut ink: Vec<f32> = s.px().chunks_exact(4).map(|p| p[0] as f32 / 255.0).collect();
    drop(s);
    if round {
        // engorda 6 px, com os cantos redondos
        let d = signed(&ink);
        for (i, d) in ink.iter_mut().zip(d) { *i = (d as f32 + 6.5).clamp(0.0, 1.0) }
    }
    Ok(encode(&ink))
}

/// Distancia ate a borda da letra; dentro e positivo. A suavizacao do contorno entra na conta, senao a borda fica em degraus.
fn signed(ink: &[f32]) -> Vec<f64> {
    let inside = distance(ink.iter().map(|v| *v < 0.5));
    let outside = distance(ink.iter().map(|v| *v >= 0.5));
    ink.iter().zip(inside.iter().zip(&outside)).map(|(g, (i, o))| if *g > 0.0 && *g < 1.0 { *g as f64 - 0.5 } else if *i > 0.0 { *i as f64 - 0.5 } else { 0.5 - *o as f64 }).collect()
}

fn encode(ink: &[f32]) -> Pic {
    let d = signed(ink);
    let mut high: Vec<f32> = d.iter().map(|d| { let k = 1.0 - ((*d as f32 + 0.5).max(0.0) / ROUND).min(1.0); (1.0 - k * k).sqrt() * ROUND }).collect();
    for _ in 0..3 { high = soften(&high, 4) }
    let mut px = vec![255; W * H * 4];
    let b = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    for y in 0..H { for x in 0..W {
        let i = y * W + x;
        let nx = (high[y * W + x.saturating_sub(1)] - high[y * W + (x + 1).min(W - 1)]) as f64;
        let ny = (high[y.saturating_sub(1) * W + x] - high[(y + 1).min(H - 1) * W + x]) as f64;
        let len = (nx * nx + ny * ny + 4.0).sqrt();
        px[i * 4 + 2] = b(0.5 + d[i] / RANGE / 2.0);
        px[i * 4 + 1] = b(0.5 + nx / len / 2.0);
        px[i * 4] = b(0.5 + ny / len / 2.0);
    } }
    Pic { w: W, h: H, px }
}

/// Distancia exata de cada ponto ate o alvo mais proximo (Felzenszwalb), colunas e depois linhas.
fn distance(target: impl Iterator<Item = bool>) -> Vec<f32> {
    let mut f: Vec<f32> = target.map(|t| if t { 0.0 } else { 1e9 }).collect();
    for x in 0..W { line(&mut f, x, W, H) }
    for y in 0..H { line(&mut f, y * W, 1, W) }
    for v in &mut f { *v = v.sqrt() }
    f
}

fn line(f: &mut [f32], start: usize, step: usize, n: usize) {
    let g: Vec<f64> = (0..n).map(|i| f[start + i * step] as f64).collect();
    let (mut v, mut z) = (vec![0usize; n], vec![0.0; n + 1]);
    let mut k = 0;
    (z[0], z[1]) = (f64::NEG_INFINITY, f64::INFINITY);
    for q in 1..n {
        let mut s;
        loop {
            s = (g[q] + (q * q) as f64 - (g[v[k]] + (v[k] * v[k]) as f64)) / (2 * (q - v[k])) as f64;
            if s > z[k] { break }
            k -= 1;
        }
        k += 1;
        (v[k], z[k], z[k + 1]) = (q, s, f64::INFINITY);
    }
    k = 0;
    for q in 0..n {
        while z[k + 1] < q as f64 { k += 1 }
        let d = q as f64 - v[k] as f64;
        f[start + q * step] = (d * d + g[v[k]]) as f32;
    }
}

fn soften(a: &[f32], r: usize) -> Vec<f32> {
    let pass = |a: &[f32], step: usize, n: usize, lines: usize, next: usize| {
        let mut o = vec![0.0; a.len()];
        for l in 0..lines {
            let at = |i: isize| a[l * next + (i.clamp(0, n as isize - 1) as usize) * step];
            let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
            for i in 0..n as isize {
                o[l * next + i as usize * step] = sum / (2 * r + 1) as f32;
                sum += at(i + r as isize + 1) - at(i - r as isize);
            }
        }
        o
    };
    pass(&pass(a, 1, W, H, W), W, H, W, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(short("Midnight Circuit (Extended Mix)"), "Midnight Circuit");
        assert_eq!(short("Song [feat. X] - 2011 Remastered"), "Song");
        assert_eq!(short("(You)"), "(You)");
        assert!(short(&"palavra ".repeat(12)).chars().count() <= 44);
    }
    #[test]
    fn map() {
        let p = make("Neon", true).unwrap();
        assert_eq!((p.px[2], p.px.len()), (0, W * H * 4)); // canto: longe da letra
        assert!(p.px.chunks_exact(4).any(|p| p[2] > 160)); // miolo da letra
    }
}
