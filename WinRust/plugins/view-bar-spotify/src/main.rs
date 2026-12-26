//! View Bar Spotify, por jefimdev: o que esta tocando, dentro da barra do WinRust.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app; mod backdrop; mod bars; mod clip; mod cover; mod customize; mod design; mod gfx; mod gpu; mod hotkeys; mod media; mod mirror; mod scene; mod settings; mod theme; mod title; mod volume; mod widget;

use std::{io::Write, sync::OnceLock};
use windows::{Win32::{Globalization::GetUserDefaultUILanguage, System::Threading::*, UI::HiDpi::*}, core::*};

/// Portugues quando o Windows esta em portugues; ingles no resto.
pub fn t<'a>(en: &'a str, pt: &'a str) -> &'a str {
    static PT: OnceLock<bool> = OnceLock::new();
    if *PT.get_or_init(|| unsafe { GetUserDefaultUILanguage() } & 0x3FF == 0x16) { pt } else { en }
}

/// errors.log ao lado do programa, no maximo uns 64 KB. So o lugar do erro, nunca nome de musica ou de pasta.
pub fn log(text: &str) {
    let path = settings::dir().join("errors.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 58_000) { let _ = std::fs::remove_file(&path); }
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) { let _ = writeln!(f, "{when} v{} {text}", env!("CARGO_PKG_VERSION")); }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let back = args.iter().position(|a| a == "--fundo").map(|i| args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(0));
    unsafe {
        if args.iter().any(|a| a == "--close") {
            if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, w!("ViewBarSpotify.rust.close")) { let _ = SetEvent(e); }
            return;
        }
        if let Some(i) = args.iter().position(|a| a == "--style") { settings::set_glass(args.get(i + 1).is_some_and(|s| s == "glass")) }
        if back.is_none() && !bars::single(w!("ViewBarSpotify.rust")) { return }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let born = std::time::Instant::now();
    std::panic::set_hook(Box::new(move |p| {
        if let Some(l) = p.location() { log(&format!("panic {}:{}", l.file().rsplit(['\\', '/']).next().unwrap_or(""), l.line())) }
        // fecha e abre de novo, so se ja durou 1 min, para nao virar um ciclo
        if back.is_none() && born.elapsed().as_secs() > 60 && let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).spawn(); }
        std::process::exit(1);
    }));
    if let Err(e) = back.map_or_else(app::run, backdrop::run) { log(&format!("start {:?}", e.code())) }
}
