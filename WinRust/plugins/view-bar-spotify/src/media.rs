//! O que esta tocando, lido uma vez so para todas as barras, em uma tarefa separada.
//! O Windows avisa quando algo muda; sem aviso, nada roda.
use crate::{cover, settings, theme::Rgb};
use std::{sync::{Arc, Mutex, OnceLock, mpsc::*}, time::{Duration, Instant}};
use windows::{
    Foundation::TypedEventHandler, Media::{Control::*, MediaPlaybackAutoRepeatMode as Repeating},
    Storage::Streams::DataReader, Win32::System::{Com::*, SystemInformation::GetSystemTimeAsFileTime}, core::*,
};
use GlobalSystemMediaTransportControlsSession as Session;
use GlobalSystemMediaTransportControlsSessionManager as Manager;
use GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Repeat { #[default] Off, All, One }

/// Retrato do momento, trocado inteiro a cada mudanca.
#[derive(Clone, Default)]
pub struct Snap {
    pub id: Option<String>,
    pub playing: bool,
    pub last_play: Option<Instant>,
    pub title: String, pub artist: String, pub album: String,
    pub cover: Option<Arc<cover::Pic>>,
    pub color: Option<Rgb>,
    pub track: u32, // muda com a musica ou a capa
    position: i64, pub end: i64, at: i64, rate: f64,
    pub shuffle: bool, pub repeat: Repeat,
    pub can_shuffle: bool, pub can_repeat: bool, pub can_prev: bool, pub can_next: bool, can_seek: bool,
}

impl Snap {
    pub fn spotify(&self) -> bool { self.id.as_deref().is_none_or(is_spotify) }

    /// 0 a 1: quanto da musica ja tocou agora; 0 quando nao ha duracao (ao vivo).
    pub fn part(&self) -> f64 {
        if self.end <= 0 { return 0.0 }
        let run = if self.playing { (now() - self.at) as f64 * self.rate } else { 0.0 };
        ((self.position as f64 + run) / self.end as f64).clamp(0.0, 1.0)
    }

    /// Nome do processo do player atual, para o volume e para trazer a janela; None se nao der para saber.
    pub fn process(&self) -> Option<String> {
        let id = self.id.as_deref()?;
        let low = id.to_lowercase();
        if is_spotify(id) && !testing() { return Some("Spotify".into()) }
        for (key, name) in [("opera", "opera"), ("chrome", "chrome"), ("edge", "msedge"), ("brave", "brave"), ("firefox", "firefox"), ("308046b0af4a39cb", "firefox"), ("vivaldi", "vivaldi"), ("zunemusic", "Microsoft.Media.Player")] {
            if low.contains(key) { return Some(name.into()) }
        }
        low.ends_with(".exe").then(|| id[..id.len() - 4].rsplit(['\\', '/']).next().unwrap().to_string())
    }
}

pub enum Do { Toggle, Prev, Next, Shuffle, Repeat, Seek(f64), Again }
enum Msg { State, Track, List, Do(Do) }

static NOW: Mutex<Option<Arc<Snap>>> = Mutex::new(None);
static SEND: OnceLock<Sender<Msg>> = OnceLock::new();

pub fn snap() -> Arc<Snap> { NOW.lock().unwrap().clone().unwrap_or_default() }
pub fn send(d: Do) { if let Some(s) = SEND.get() { let _ = s.send(Msg::Do(d)); } }

/// Os testes nunca mexem nos players de verdade.
pub fn testing() -> bool { std::env::var_os("VIEWBAR_TESTE").is_some() }
fn is_spotify(id: &str) -> bool { id.to_lowercase().contains("spotify") }
fn ours(id: &str) -> bool { if testing() { id == "SpotifyTest.exe" || id == "OtherTest.exe" } else { settings::others() || is_spotify(id) } }

fn now() -> i64 { let f = unsafe { GetSystemTimeAsFileTime() }; ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64 }

/// Espera a resposta por ate 3 s: um player que fechou pode nunca responder.
macro_rules! wait {
    ($op:expr) => {{
        let op = $op?;
        let from = Instant::now();
        while op.Status()? == windows::Foundation::AsyncStatus::Started {
            if from.elapsed() > Duration::from_secs(3) { let _ = op.Cancel(); return Err(Error::empty()) }
            std::thread::sleep(Duration::from_millis(3));
        }
        op.GetResults()
    }};
}

struct Reader { manager: Manager, all: Vec<(Session, String, [i64; 3])>, id: Option<String>, owner: Option<String>, name: String, read: bool, list: bool, seek: i64, again: Option<Instant>, snap: Snap, size: u32 }

/// changed(true) quando a musica ou a capa mudou.
pub fn start(cover_size: u32, changed: impl Fn(bool) + Send + 'static) {
    let (tx, rx) = channel();
    let _ = SEND.set(tx.clone());
    std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let manager = loop {
            match request() { Ok(m) => break m, Err(_) => std::thread::sleep(Duration::from_secs(3)) }
        };
        let t = tx.clone();
        let _ = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Msg::List); Ok(()) }));
        let mut r = Reader { manager, all: vec![], id: None, owner: None, name: String::new(), read: true, list: true, seek: 0, again: None, snap: Snap::default(), size: cover_size };
        loop {
            let track = r.refresh(&tx);
            *NOW.lock().unwrap() = Some(Arc::new(r.snap.clone()));
            changed(track);
            // sem aviso, confere a cada 5 s, caso um aviso se perca; a capa chega depois do titulo
            let wait = r.again.map_or(Duration::from_secs(5), |a| a.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(wait) {
                Ok(m) => {
                    r.take(m);
                    let until = Instant::now() + Duration::from_millis(60); // junta avisos seguidos
                    while let Ok(m) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) { r.take(m) }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
            if r.again.is_some_and(|a| a <= Instant::now()) { r.again = None; r.read = true }
        }
    }).expect("media");
}

fn request() -> Result<Manager> { wait!(Manager::RequestAsync()) }

impl Reader {
    fn take(&mut self, m: Msg) {
        match m {
            Msg::State => {}
            Msg::Track => self.read = true,
            Msg::List => { self.read = true; self.list = true }
            Msg::Do(d) => { let _ = self.act(d); }
        }
    }

    fn session(&self) -> Option<Session> { let id = self.id.as_ref()?; self.all.iter().find(|s| &s.1 == id).map(|s| s.0.clone()) }

    fn act(&mut self, d: Do) -> Result<()> {
        let Some(s) = self.session() else { return Ok(()) };
        match d {
            Do::Again => return Ok(()),
            Do::Toggle => wait!(s.TryTogglePlayPauseAsync()),
            Do::Prev => wait!(s.TrySkipPreviousAsync()),
            Do::Next => wait!(s.TrySkipNextAsync()),
            Do::Shuffle => wait!(s.TryChangeShuffleActiveAsync(!self.snap.shuffle)),
            Do::Repeat => wait!(s.TryChangeAutoRepeatModeAsync(match self.snap.repeat { Repeat::Off => Repeating::List, Repeat::All => Repeating::Track, Repeat::One => Repeating::None })),
            Do::Seek(part) => {
                if self.snap.end <= 0 || !self.snap.can_seek { return Ok(()) }
                let to = (self.snap.end as f64 * part.clamp(0.0, 1.0)) as i64;
                let ok = wait!(s.TryChangePlaybackPositionAsync(to));
                if ok == Ok(true) { (self.snap.position, self.snap.at, self.seek) = (to, now(), now()) }
                ok
            }
        }.map(|_| ())
    }

    fn watch(&mut self, tx: &Sender<Msg>) -> Result<()> {
        for (s, _, t) in self.all.drain(..) {
            let _ = s.RemovePlaybackInfoChanged(t[0]);
            let _ = s.RemoveTimelinePropertiesChanged(t[1]);
            let _ = s.RemoveMediaPropertiesChanged(t[2]);
        }
        for s in self.manager.GetSessions()? {
            let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
            let Ok(id) = s.SourceAppUserModelId() else { continue };
            let t = [
                s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { let _ = a.send(Msg::State); Ok(()) })).unwrap_or_default(),
                s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = b.send(Msg::State); Ok(()) })).unwrap_or_default(),
                s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = c.send(Msg::Track); Ok(()) })).unwrap_or_default(),
            ];
            self.all.push((s, id.to_string_lossy(), t));
        }
        Ok(())
    }

    fn refresh(&mut self, tx: &Sender<Msg>) -> bool {
        self.read_state(tx).unwrap_or_else(|_| {
            // o player fechou no meio da leitura
            self.id = None;
            self.list = true;
            (self.snap.id, self.snap.playing) = (None, false);
            false
        })
    }

    fn read_state(&mut self, tx: &Sender<Msg>) -> Result<bool> {
        let ids: Vec<String> = self.manager.GetSessions()?.into_iter().filter_map(|s| s.SourceAppUserModelId().ok()).map(|s| s.to_string_lossy()).collect();
        if self.list || !ids.iter().eq(self.all.iter().map(|s| &s.1)) { self.watch(tx)?; self.list = false }

        // Spotify tocando; outro player tocando; o que tocou por ultimo; Spotify parado
        let live = |s: &Session| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == Status::Playing);
        let mine: Vec<_> = self.all.iter().filter(|s| ours(&s.1)).map(|s| (s.0.clone(), s.1.clone(), live(&s.0))).collect();
        let last = |s: &&(Session, String, bool)| Some(&s.1) == self.id.as_ref();
        let on = || mine.iter().filter(|s| s.2);
        let next = on().find(|s| is_spotify(&s.1)).or(on().find(last)).or(on().next()).or(mine.iter().find(last)).or(mine.iter().find(|s| is_spotify(&s.1))).cloned();
        let id = next.as_ref().map(|s| s.1.clone());
        if id != self.id { (self.read, self.seek) = (true, 0) }
        let n = &mut self.snap;
        let mut track = false;
        // o titulo e a capa de um player nunca ficam no lugar dos de outro
        if id.is_some() && id != self.owner {
            self.owner = id.clone();
            self.name.clear();
            (n.title, n.artist, n.album, n.cover, n.color) = Default::default();
            track = true;
        }
        (self.id, n.id) = (id.clone(), id);
        let Some((s, _, _)) = next else { n.playing = false; return Ok(false) };
        let i = s.GetPlaybackInfo()?;
        n.playing = i.PlaybackStatus()? == Status::Playing;
        n.rate = i.PlaybackRate().and_then(|r| r.Value()).ok().filter(|r| *r > 0.0).unwrap_or(1.0);
        n.shuffle = i.IsShuffleActive().and_then(|r| r.Value()).unwrap_or(false);
        n.repeat = match i.AutoRepeatMode().and_then(|r| r.Value()) { Ok(Repeating::List) => Repeat::All, Ok(Repeating::Track) => Repeat::One, _ => Repeat::Off };
        let c = i.Controls()?;
        (n.can_shuffle, n.can_repeat, n.can_prev, n.can_next, n.can_seek) = (c.IsShuffleEnabled()?, c.IsRepeatEnabled()?, c.IsPreviousEnabled()?, c.IsNextEnabled()?, c.IsPlaybackPositionEnabled()?);
        if n.playing { n.last_play = Some(Instant::now()) }
        let t = s.GetTimelineProperties()?;
        let at = t.LastUpdatedTime()?.universal_time;
        // logo depois de avancar, a posicao antiga ainda pode chegar: ignora
        if at >= self.seek || now() - self.seek > 30_000_000 { (n.position, n.end, n.at) = (t.Position()?.duration, t.EndTime()?.duration, at) }
        if self.read {
            self.read = false;
            match self.read_track(&s) { Ok(t) => track |= t, Err(_) => self.read = true } // sem titulo agora: tenta de novo no proximo aviso
        }
        if track { self.snap.track += 1 }
        Ok(track)
    }

    fn read_track(&mut self, s: &Session) -> Result<bool> {
        let p = wait!(s.TryGetMediaPropertiesAsync())?;
        let (title, artist) = (p.Title()?.to_string_lossy(), p.Artist()?.to_string_lossy());
        if title.is_empty() { return Ok(false) }
        let name = format!("{title}\n{artist}");
        if name != self.name { self.again = Some(Instant::now() + Duration::from_millis(1500)) }
        self.name = name;
        let pic = read_cover(&p, self.size).ok().map(Arc::new);
        let n = &mut self.snap;
        (n.title, n.artist, n.album) = (title, artist, p.AlbumTitle()?.to_string_lossy());
        n.color = pic.as_ref().and_then(|p| p.vivid());
        n.cover = pic;
        Ok(true)
    }
}

fn read_cover(p: &GlobalSystemMediaTransportControlsSessionMediaProperties, size: u32) -> Result<cover::Pic> {
    let s = wait!(p.Thumbnail()?.OpenReadAsync())?;
    let n = s.Size()?.min(32 << 20) as u32;
    let r = DataReader::CreateDataReader(&s)?;
    wait!(r.LoadAsync(n))?;
    let mut bytes = vec![0; r.UnconsumedBufferLength()? as usize];
    r.ReadBytes(&mut bytes)?;
    let _ = r.Close();
    let _ = s.Close();
    cover::Pic::decode(&bytes, size)
}

pub fn clock(t: i64) -> String {
    let s = t / 10_000_000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
