//! Previa do clipe oficial, do catalogo aberto da Apple, sem login e sem som. Quem toca e o proprio Windows, na placa de video: nada de navegador.
use crate::{gpu::*, log, media::Snap};
use std::{collections::HashMap, sync::{Arc, atomic::{AtomicU8, Ordering::Relaxed}, mpsc::*}, time::{Duration, Instant}};
use windows::{Data::Json::JsonObject, Foundation::Uri, Web::Http::HttpClient, Win32::{Foundation::RECT, Globalization::*, Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Media::MediaFoundation::*, System::Com::*}, core::*};

// ---------- achar ----------

type Found = (String, Option<String>);
pub struct Videos { known: HashMap<String, String>, busy: bool, again: Option<Instant>, link: (Sender<Found>, Receiver<Found>) }

impl Videos {
    pub fn new() -> Videos { Videos { known: HashMap::new(), busy: false, again: None, link: channel() } }

    /// Endereco da previa, ou None: ainda nao se sabe ou nao tem.
    pub fn get(&mut self, m: &Snap) -> Option<String> {
        while let Ok((key, url)) = self.link.1.try_recv() {
            self.busy = false;
            match url { Some(u) => { self.known.insert(key, u); } None => self.again = Some(Instant::now() + Duration::from_secs(30)) } // sem internet, por exemplo
        }
        let key = format!("{}\t{}", m.title, m.artist);
        if let Some(u) = self.known.get(&key) { return (!u.is_empty()).then(|| u.clone()) }
        if !self.busy && self.again.is_none_or(|a| a <= Instant::now()) && !m.title.is_empty() {
            let (tx, title, artist) = (self.link.0.clone(), m.title.clone(), m.artist.clone());
            self.busy = std::thread::Builder::new().spawn(move || {
                unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
                let _ = tx.send((key, apple(&title, &artist).ok()));
            }).is_ok();
        }
        None
    }
}

/// Endereco da previa do clipe na Apple, ou vazio. So aceita o mesmo titulo e o mesmo artista: nada de ao vivo, remix ou outra musica.
pub fn apple(title: &str, artist: &str) -> Result<String> {
    let mut geo = [0u16; 8];
    unsafe { GetUserDefaultGeoName(&mut geo) };
    let country = if geo[0] >= 65 && geo[1] >= 65 && geo[2] == 0 { String::from_utf16_lossy(&geo[..2]) } else { "US".into() };
    let ask = format!("https://itunes.apple.com/search?country={country}&media=musicVideo&entity=musicVideo&limit=25&term={}", Uri::EscapeComponent(&HSTRING::from(format!("{} {artist}", short(title))))?.to_string_lossy());
    let text = HttpClient::new()?.GetStringAsync(&Uri::CreateUri(&HSTRING::from(ask))?)?.join()?;
    pick(&text.to_string_lossy(), title, artist)
}

fn pick(json: &str, title: &str, artist: &str) -> Result<String> {
    let (name, who) = (plain(&short(title)), plain(artist));
    if name.is_empty() || who.is_empty() { return Ok(String::new()) }
    let all = JsonObject::Parse(&HSTRING::from(json))?.GetNamedArray(h!("results"))?;
    // o mesmo clipe pode estar em mais de uma resolucao: fica a maior
    let wide = |url: &str| url.split('.').filter_map(|p| p.split(['w', 'x']).next()?.parse::<i32>().ok()).find(|n| (100..10000).contains(n)).unwrap_or(0);
    let mut best = String::new();
    // na segunda volta basta um dos artistas: o Spotify informa todos, a Apple as vezes so o principal
    for turn in 0..2 {
        for i in 0..all.Size()? {
            let Ok(v) = all.GetObjectAt(i) else { continue };
            let get = |k: &HSTRING| v.GetNamedString(k).map(|s| s.to_string_lossy()).unwrap_or_default();
            let by = plain(&get(h!("artistName")));
            let same = if turn == 0 { format!(" {by} ").contains(&format!(" {who} ")) } else { format!(" {who} ").contains(&format!(" {by} ")) };
            if by.is_empty() || !same || plain(&short(&get(h!("trackName")))) != name { continue }
            let url = get(h!("previewUrl"));
            let host = url.strip_prefix("https://").and_then(|u| u.split('/').next()).unwrap_or("");
            if host.ends_with(".apple.com") && (best.is_empty() || wide(&url) > wide(&best)) { best = url }
        }
        if !best.is_empty() { break }
    }
    Ok(best)
}

/// Titulo sem o que nao muda a gravacao: participacoes, "clipe oficial", ano da remasterizacao. Remix e ao vivo ficam: sao outra gravacao.
fn short(s: &str) -> String {
    const OUT: [&str; 13] = ["feat", "ft", "with", "com", "official", "oficial", "clipe oficial", "vídeo", "video", "music video", "4k", "hd", "explicit"];
    const KEEP: [&str; 7] = ["remix", "mix", "live", "ao vivo", "acoustic", "acústico", "acústica"];
    let word = |t: &str, w: &str| t.match_indices(w).any(|(i, _)| !t[..i].ends_with(char::is_alphanumeric) && !t[i + w.len()..].starts_with(char::is_alphanumeric));
    let year = |t: &str| t.split_once(' ').filter(|p| p.0.len() == 4 && p.0.parse::<u32>().is_ok()).map_or(t.to_string(), |p| p.1.to_string()).starts_with("remaster");
    let (mut o, mut rest) = (String::new(), s);
    while let Some(i) = rest.find(['(', '[']) {
        let Some(n) = rest[i..].find([')', ']']) else { break };
        let inside = rest[i + 1..i + n].to_lowercase();
        // "part. Fulano" sai; "Part 2" e "Part II" ficam
        let part = inside.strip_prefix("part").is_some_and(|p| !p.starts_with(char::is_alphanumeric) && !p.trim_start_matches('.').split_whitespace().next().is_some_and(|w| w.chars().all(|c| c.is_ascii_digit() || "ivx".contains(c))));
        let cut = !KEEP.iter().any(|w| word(&inside, w)) && (part || year(&inside) || OUT.iter().any(|w| inside.starts_with(w) && !inside[w.len()..].starts_with(char::is_alphanumeric)));
        o += if cut { rest[..i].trim_end() } else { &rest[..i + n + 1] };
        rest = &rest[i + n + 1..];
    }
    o += rest;
    if let Some(i) = o.find(" - ") && year(&o[i + 3..].trim().to_lowercase()) { o.truncate(i) }
    o.trim().into()
}

/// So letras e numeros, minusculos e sem acento.
fn plain(s: &str) -> String {
    let u: Vec<u16> = s.to_lowercase().encode_utf16().collect();
    let mut b = vec![0u16; u.len() * 4 + 16];
    let n = unsafe { NormalizeString(NormalizationD, &u, Some(&mut b)) };
    let s = if n > 0 { String::from_utf16_lossy(&b[..n as usize]) } else { s.to_lowercase() };
    let s: String = s.chars().filter(|c| !matches!(*c as u32, 0x300..=0x36F | 0x64B..=0x65F | 0x3099 | 0x309A)).map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------- tocar ----------

const PLAYING: u8 = 1;
const FAILED: u8 = 2;

#[implement(IMFMediaEngineNotify)]
struct Notify(Arc<AtomicU8>);
impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_PLAYING.0 as u32 { self.0.fetch_or(PLAYING, Relaxed); }
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 { self.0.fetch_or(FAILED, Relaxed); }
        Ok(())
    }
}

struct Player { engine: IMFMediaEngine, state: Arc<AtomicU8>, _manager: IMFDXGIDeviceManager, image: Option<Target>, last: i64, run: bool }
impl Drop for Player { fn drop(&mut self) { unsafe { let _ = self.engine.Shutdown(); } } }

/// A previa atual e quanto ela ja apareceu.
#[derive(Default)]
pub struct Clip { url: Option<String>, player: Option<Player>, light: f64, started: bool }

impl Clip {
    pub fn show(&mut self, gpu: &Gpu, url: Option<String>) {
        if url == self.url { return }
        (self.player, self.light) = (None, 0.0);
        self.url = url;
        if let Some(u) = &self.url {
            match open(gpu, u, &mut self.started) { Ok(p) => self.player = Some(p), Err(e) => log(&format!("clip {:?}", e.code())) }
        }
    }

    /// Um quadro: traz a imagem nova do video, se houver. true quando mudou algo.
    pub fn step(&mut self, gpu: &Gpu, dt: f64, run: bool) -> bool {
        let Some(p) = &mut self.player else { return false };
        let state = p.state.load(Relaxed);
        if state & FAILED != 0 { self.player = None; self.light = 0.0; return true }
        unsafe {
            if run != p.run { p.run = run; let _ = if run { p.engine.Play() } else { p.engine.Pause() }; }
            if state & PLAYING == 0 { return false }
            if p.image.is_none() {
                let (mut w, mut h) = (0, 0);
                if p.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)).is_err() || w == 0 || h == 0 { return false }
                p.image = gpu.target(w, h, false).ok();
            }
            let Some(image) = &p.image else { return false };
            let mut new = false;
            if let Ok(at) = p.engine.OnVideoStreamTick() && at != p.last && let Some(s) = Gpu::surface(image) {
                new = p.engine.TransferVideoFrame(&s, None, &RECT { left: 0, top: 0, right: image.tex.w as i32, bottom: image.tex.h as i32 }, None).is_ok();
                if new { p.last = at }
            }
            if self.light < 1.0 && p.last >= 0 { self.light = (self.light + dt / 0.8).min(1.0); new = true }
            new
        }
    }

    pub fn image(&self) -> Option<(&Tex, f64)> { self.player.as_ref().filter(|_| self.light > 0.0).and_then(|p| p.image.as_ref()).map(|t| (&t.tex, self.light)) }
}

fn open(gpu: &Gpu, url: &str, started: &mut bool) -> Result<Player> {
    unsafe {
        if !*started { MFStartup(MF_VERSION, 0)?; *started = true }
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(Error::empty)?;
        manager.ResetDevice(&gpu.dev, token)?;
        let mut a = None;
        MFCreateAttributes(&mut a, 3)?;
        let a = a.ok_or_else(Error::empty)?;
        let state = Arc::new(AtomicU8::new(0));
        let notify: IMFMediaEngineNotify = Notify(state.clone()).into();
        a.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        a.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
        a.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine = factory.CreateInstance(0, &a)?;
        engine.SetMuted(true)?; // o som e o do Spotify que ja esta tocando
        engine.SetLoop(true)?;
        engine.SetSource(&BSTR::from(url))?;
        engine.Play()?;
        Ok(Player { engine, state, _manager: manager, image: None, last: -1, run: true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles() {
        for (a, b) in [("Song (feat. X)", "Song"), ("Song (Official Video) [4K]", "Song"), ("Song - 2011 Remastered", "Song"), ("Song (Live)", "Song (Live)"), ("Song (Remix feat. X)", "Song (Remix feat. X)"), ("Song (Part 2)", "Song (Part 2)"), ("Song (part. Fulano)", "Song"), ("Song (Party)", "Song (Party)"), ("Song - Live", "Song - Live")] { assert_eq!(short(a), b, "{a}") }
        assert_eq!(plain("Águas de Março!"), "aguas de marco");
    }
    #[test]
    fn choice() {
        let j = r#"{"results":[{"trackName":"Song (Live)","artistName":"Ana","previewUrl":"https://a.apple.com/x.640x360.m4v"},{"trackName":"Song","artistName":"Ana","previewUrl":"https://a.apple.com/y.640x360.m4v"},{"trackName":"Song (Official Video)","artistName":"Ana","previewUrl":"https://a.apple.com/z.1280x720.m4v"},{"trackName":"Song","artistName":"Bia","previewUrl":"https://a.apple.com/w.m4v"},{"trackName":"Song","artistName":"Caio","previewUrl":"https://mal.com/w.m4v"}]}"#;
        assert_eq!(pick(j, "Song", "Ana").unwrap(), "https://a.apple.com/z.1280x720.m4v");
        assert_eq!(pick(j, "Song", "Bia, Léo").unwrap(), "https://a.apple.com/w.m4v");
        assert_eq!(pick(j, "Song", "Caio").unwrap(), "");
        assert_eq!(pick(j, "Other", "Ana").unwrap(), "");
    }
}
