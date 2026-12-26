//! Cores, fonte e cantos da barra do WinRust, lidos de %ProgramData%\WinRust (os mesmos arquivos que ela usa).
use crate::bars;
use windows::{Win32::System::Registry::*, core::*};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, PartialEq, Default)]
pub struct Theme { pub bg: Rgb, pub line: Rgb, pub hover: Rgb, pub accent: Rgb, pub text: Rgb, pub dim: Rgb, pub square: bool, pub fonts: Vec<String> }

const NAMES: [&str; 6] = ["bg", "line", "hover", "accent", "text", "dim"];

// paleta de cada estilo do WinRust: bg, line, hover, accent, text, dim
const PALETTES: [(&str, [u32; 6]); 13] = [
    ("normal", [0x161618, 0x2E2E32, 0x242428, 0x0A84FF, 0xF5F5F7, 0x8E8E93]),
    ("terminal", [0x080B09, 0x1E3023, 0x101C14, 0x4ADE80, 0xCCE8D4, 0x62846C]),
    ("dock", [0x111219, 0x282A38, 0x1D1F2A, 0x7C86FF, 0xF0F1F6, 0x8A8EA0]),
    ("tiling", [0x101114, 0x26282E, 0x1B1D22, 0xF5B652, 0xE0E2E7, 0x787D8A]),
    ("road", [0xF7F5F0, 0xE2DCCF, 0xEEE9DE, 0xB08634, 0x1C1A16, 0x7C7568]),
    ("ruby", [0x1A070D, 0x481624, 0x2E0D18, 0xE83454, 0xFCEEF1, 0xB27E8B]),
    ("win98", [0xC0C0C0, 0x808080, 0xD4D0C8, 0x000080, 0x000000, 0x404040]),
    ("win7", [0x263E5C, 0x5C7A9E, 0x3A5A80, 0x70C8FF, 0xFFFFFF, 0xB8C9DE]),
    ("win7-dark", [0x12141A, 0x2E333F, 0x21252F, 0x589CFF, 0xF3F5F9, 0x969EAE]),
    ("win11-light", [0xF3F3F3, 0xE5E5E5, 0xEAEAEA, 0x0067C0, 0x1A1A1A, 0x616161]),
    ("win11-dark", [0x202020, 0x3B3B3B, 0x2A2A2A, 0x60CDFF, 0xFFFFFF, 0x9D9D9D]),
    ("oxid", [0x1E1E20, 0x3E3E42, 0x323236, 0x0A84FF, 0xF2F2F7, 0x98989E]),
    ("oxid-light", [0xECEEF2, 0xCCCED4, 0xE0E2E7, 0x007AFF, 0x1C1C1E, 0x62646C]),
];

fn palette(name: &str) -> Option<[Rgb; 6]> { PALETTES.iter().find(|p| p.0 == name).map(|p| p.1.map(rgb)) }
fn rgb(v: u32) -> Rgb { Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }

fn read(file: &str) -> String {
    let dir = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    std::fs::read(format!("{dir}\\WinRust\\{file}")).map(|b| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').trim().to_string()).unwrap_or_default()
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let m = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * t) as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn light(value: PCWSTR, normal: bool) -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, value, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) };
    if r.is_ok() { v != 0 } else { normal }
}

/// Estilo e cores na tela agora: os escolhidos, o par de "seguir o Windows" ou, sem a barra do WinRust, os da barra do Windows.
fn current() -> (String, String) {
    if !bars::winrust() { return (if light(w!("SystemUsesLightTheme"), false) { "win11-light" } else { "win11-dark" }.into(), String::new()) }
    let looks = read("windows-looks.txt");
    // tab + nome = estilo pronto; sem tab = aparencia salva em themes.txt (nome, estilo, opacidade, cores)
    let find = |key: &str| -> Option<(String, String)> {
        let name = looks.lines().filter_map(|l| l.split_once('=')).rfind(|p| p.0 == key)?.1;
        if let Some(ready) = name.strip_prefix('\t') { return palette(ready).map(|_| (ready.into(), String::new())) }
        if name.is_empty() { return None }
        read("themes.txt").lines().map(|l| l.split('\t').collect::<Vec<_>>()).find(|p| p.len() >= 3 && p[0] == name)
            .map(|p| (p[1].into(), p.get(3).copied().unwrap_or("").into()))
    };
    if let (Some(l), Some(d)) = (find("light"), find("dark")) { return if light(w!("AppsUseLightTheme"), true) { l } else { d } }
    (read("style.txt"), read("colors.txt"))
}

fn oxid_light() -> bool {
    match read("glass.txt").lines().map(str::trim).find(|l| l.starts_with("appearance=")) {
        Some("appearance=0") => true,
        Some("appearance=1") => false,
        _ => light(w!("AppsUseLightTheme"), false),
    }
}

pub fn load() -> Theme {
    let (style, colors) = current();
    let mut style = style.trim().to_lowercase();
    if style == "macos" { style = "oxid".into() }
    if palette(&style).is_none() { style = "normal".into() }
    let square = style == "win98" || match read("corners.txt").as_str() { "round" => false, "square" => true, _ => style == "terminal" };
    let p = palette(if style == "oxid" && oxid_light() { "oxid-light" } else { &style }).unwrap();
    let mut own = [None; 6];
    for (k, v) in colors.split(['\n', ';']).filter_map(|s| s.split_once('=')) {
        if let (Some(i), 6, Ok(c)) = (NAMES.iter().position(|n| *n == k.trim()), v.trim().len(), u32::from_str_radix(v.trim(), 16)) { own[i] = Some(rgb(c)) }
    }
    let (bg, text) = (own[0].unwrap_or(p[0]), own[4].unwrap_or(p[4]));
    let derive = own[0].is_some() || own[4].is_some(); // mesma regra da barra
    let pick = |i: usize, t| own[i].unwrap_or(if derive { mix(bg, text, t) } else { p[i] });
    let custom = read("ui-font.txt");
    let mut fonts: Vec<String> = match style.as_str() { "terminal" => vec!["Consolas".into()], "win98" => vec!["Tahoma".into()], _ => custom.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() };
    if style != "terminal" && style != "win98" { fonts.push("Segoe UI Variable Text".into()) }
    fonts.push("Segoe UI".into());
    Theme { bg, line: pick(1, 0.12), hover: pick(2, 0.07), accent: own[3].unwrap_or(p[3]), text, dim: pick(5, 0.55), square, fonts }
}
