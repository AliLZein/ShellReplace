//! settings.ini ao lado do programa, no mesmo formato da versao em C#. O widget aberto percebe a mudanca sozinho.
use std::{cell::RefCell, fs, path::PathBuf, time::{Duration, Instant, SystemTime}};
use windows::{Win32::{Foundation::*, System::Threading::*}, core::w};

pub fn dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default()
}

fn file() -> PathBuf { dir().join("settings.ini") }

#[derive(Default)]
struct Cache { time: Option<SystemTime>, seen: Option<Instant>, all: Vec<(String, String)> }

thread_local!(static CACHE: RefCell<Cache> = RefCell::default());

/// None quando o arquivo existe mas esta ocupado: quem chama fica com o que ja sabia.
fn load() -> Option<Vec<(String, String)>> {
    match fs::read_to_string(file()) {
        Ok(t) => Some(t.trim_start_matches('\u{feff}').lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().into(), v.trim().into())).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(vec![]),
        Err(_) => None,
    }
}

pub fn text(key: &str) -> Option<String> {
    CACHE.with_borrow_mut(|c| {
        // o fundo le umas 25 opcoes de cada vez: olha o disco uma vez so
        if c.seen.is_none_or(|s| s.elapsed() > Duration::from_millis(50)) {
            c.seen = Some(Instant::now());
            let time = fs::metadata(file()).and_then(|m| m.modified()).ok();
            if time != c.time && let Some(all) = load() { (c.time, c.all) = (time, all) }
        }
        c.all.iter().rev().find(|p| p.0 == key).map(|p| p.1.clone())
    })
}

pub fn set(key: &str, value: Option<&str>) { set_many(&[(key, value)]) }

/// O widget e o fundo gravam o mesmo arquivo: um de cada vez, e o arquivo novo entra inteiro no lugar do antigo.
pub fn set_many(values: &[(&str, Option<&str>)]) {
    unsafe {
        let turn = CreateMutexW(None, false, w!("ViewBarSpotify.rust.settings")).ok();
        if let Some(t) = turn { WaitForSingleObject(t, 1000); }
        write(values);
        if let Some(t) = turn { let _ = ReleaseMutex(t); let _ = CloseHandle(t); }
    }
}

fn write(values: &[(&str, Option<&str>)]) {
    for _ in 0..10 {
        if let Some(mut all) = load() {
            for (key, value) in values {
                match (all.iter_mut().find(|p| p.0 == *key), value) {
                    (Some(p), Some(v)) => p.1 = v.replace(['\r', '\n'], " "),
                    (None, Some(v)) => all.push((key.to_string(), v.replace(['\r', '\n'], " "))),
                    (_, None) => all.retain(|p| p.0 != *key),
                }
            }
            let new = dir().join("settings.ini.novo");
            let t: String = all.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
            if fs::write(&new, t).and_then(|_| fs::rename(&new, file())).is_ok() {
                CACHE.with_borrow_mut(|c| (c.time, c.seen) = (None, None));
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    crate::log("settings.ini was not saved");
}

fn is(key: &str, v: &str) -> bool { text(key).as_deref() == Some(v) }
fn yes_no(key: &str, on: bool) { set(key, Some(if on { "sim" } else { "nao" })) }

pub fn glass() -> bool { is("estilo", "glass") }
pub fn set_glass(on: bool) { set("estilo", Some(if on { "glass" } else { "padrao" })) }
/// Ondas e progresso na cor da capa.
pub fn cover_color() -> bool { !is("cor", "barra") }
pub fn set_cover_color(on: bool) { set("cor", Some(if on { "capa" } else { "barra" })) }
/// Cartao com a capa grande ao passar o mouse.
pub fn preview() -> bool { !is("previa", "nao") }
pub fn set_preview(on: bool) { yes_no("previa", on) }
/// Mostrar tambem navegadores e outros players; o Spotify tem prioridade.
pub fn others() -> bool { !is("outros", "nao") }
pub fn set_others(on: bool) { yes_no("outros", on) }
pub fn hotkeys() -> bool { !is("atalhos", "nao") }
pub fn set_hotkeys(on: bool) { yes_no("atalhos", on) }
/// So a capa e as ondas; abre com o mouse em cima.
pub fn compact() -> bool { is("compacto", "sim") }
pub fn set_compact(on: bool) { yes_no("compacto", on) }
/// Segundos sem tocar ate sumir; 0 = nunca.
pub fn hide_after() -> u64 { text("sumir").and_then(|v| v.parse().ok()).unwrap_or(30) }

#[derive(Clone, Copy, PartialEq)]
pub enum Where { All, Primary, Others }
pub fn place() -> Where {
    match text("monitores").as_deref() { Some("principal") => Where::Primary, Some("outros") => Where::Others, _ => Where::All }
}
pub fn set_place(w: Where) {
    set("monitores", Some(match w { Where::All => "todos", Where::Primary => "principal", Where::Others => "outros" }))
}

fn offset_key(bar: usize) -> String { if bar == 0 { "posicao".into() } else { format!("posicao{}", bar + 1) } }
/// Distancia ate a bandeja, se o usuario arrastou o widget naquela barra.
pub fn offset(bar: usize) -> Option<i32> { text(&offset_key(bar))?.parse().ok() }
pub fn set_offset(bar: usize, v: Option<i32>) { set(&offset_key(bar), v.map(|v| v.to_string()).as_deref()) }
