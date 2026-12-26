//! The song playing in Spotify, from Windows' media controls. Asked on a thread of its own: an answer that takes a while
//! would hold up the animations.
use crate::lyrics::{self, State, Track};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::core::Result;

const LOOK: Duration = Duration::from_millis(250);
const SKIPPED: Duration = Duration::from_millis(400); // a song gone before this is not asked for
const RETRY: Duration = Duration::from_secs(30);

pub struct Song {
    pub track: Track,
    pub state: State,
    pub here: bool, // false: Spotify is closed
    pub playing: bool,
    pos_ms: i64,
    at: Instant, // when the song was at pos_ms
    since: Instant,
    asked: Option<Instant>,
}

pub static SONG: Mutex<Option<Song>> = Mutex::new(None);

impl Song {
    fn new(track: Track, now: Instant) -> Song {
        Song { track, state: State::Loading, here: true, playing: false, pos_ms: 0, at: now, since: now, asked: None }
    }

    /// Where the song is now.
    pub fn pos(&self) -> i64 {
        self.pos_ms + if self.playing { self.at.elapsed().as_millis() as i64 } else { 0 }
    }

    /// Whether to ask for the lyrics now: once for a song that stays, and again while there is no connection.
    fn due(&mut self, now: Instant) -> bool {
        let due = match self.asked {
            None => now - self.since >= SKIPPED,
            Some(at) => matches!(self.state, State::Offline) && now - at >= RETRY,
        };
        if due { self.asked = Some(now); }
        due
    }
}

/// Keeps an answer only while its song is still the current one and has no lyrics yet.
fn publish(slot: &Mutex<Option<Song>>, track: &Track, state: State) {
    if let Some(s) = slot.lock().unwrap().as_mut().filter(|s| s.track == *track && !matches!(s.state, State::Synced(_))) {
        s.state = state;
    }
}

fn is_spotify(s: &Session) -> bool {
    s.SourceAppUserModelId().is_ok_and(|id| id.to_string().to_lowercase().contains("spotify"))
}

/// The song, where it is (ms), and whether it plays.
fn look(s: &Session) -> Result<(Track, i64, bool)> {
    let (p, t) = (s.TryGetMediaPropertiesAsync()?.join()?, s.GetTimelineProperties()?);
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
    let since_1601 = SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64) + 11_644_473_600_000;
    let age = (since_1601 - t.LastUpdatedTime()?.UniversalTime / 10_000).max(0); // the player said it that long ago
    let track = Track { artist: p.Artist()?.to_string(), title: p.Title()?.to_string(), len_ms: t.EndTime()?.Duration / 10_000 };
    Ok((track, t.Position()?.Duration / 10_000 + if playing { age } else { 0 }, playing))
}

fn heard(slot: &mut Option<Song>, now: Instant, (track, pos_ms, playing): (Track, i64, bool)) -> Option<Track> {
    if slot.as_ref().is_none_or(|s| s.track != track) {
        *slot = Some(Song::new(track, now));
    }
    let s = slot.as_mut()?;
    (s.here, s.playing, s.pos_ms, s.at) = (true, playing, pos_ms, now);
    s.due(now).then(|| s.track.clone())
}

/// Pauses Spotify, or lets it play on. On a thread of its own, like every question to it.
pub fn toggle() {
    std::thread::spawn(|| {
        let all = Manager::RequestAsync().and_then(|a| a.join()).and_then(|m| m.GetSessions());
        if let Some(s) = all.ok().and_then(|all| all.into_iter().find(is_spotify)) { let _ = s.TryTogglePlayPauseAsync().and_then(|a| a.join()); }
    });
}

/// Keeps `SONG` up to date for as long as the program runs.
pub fn watch() {
    let mut manager: Option<Manager> = None;
    loop {
        let all = manager.as_ref().and_then(|m| m.GetSessions().ok());
        if all.is_none() {
            manager = Manager::RequestAsync().and_then(|a| a.join()).ok();
        }
        match all.and_then(|all| all.into_iter().find(is_spotify)).map(|s| look(&s)) {
            Some(Ok(seen)) => if let Some(track) = heard(&mut SONG.lock().unwrap(), Instant::now(), seen) {
                std::thread::spawn(move || publish(&SONG, &track, lyrics::lrclib(&track)));
            },
            Some(Err(_)) => {} // no answer this time: the song goes on
            None => if let Some(s) = SONG.lock().unwrap().as_mut() { s.here = false; },
        }
        std::thread::sleep(LOOK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str) -> Track {
        Track { artist: "a".into(), title: title.into(), len_ms: 1000 }
    }

    #[test]
    fn late_answer_for_a_skipped_song_is_dropped() {
        let slot = Mutex::new(Some(Song::new(track("new"), Instant::now())));
        let state = |want: fn(&State) -> bool| want(&slot.lock().unwrap().as_ref().unwrap().state);
        publish(&slot, &track("old"), State::NotFound);
        assert!(state(|s| matches!(s, State::Loading)));
        publish(&slot, &track("new"), State::NotFound);
        assert!(state(|s| matches!(s, State::NotFound)));
        // two lookups for one song: a late failure does not take away the lyrics
        publish(&slot, &track("new"), State::Synced(vec![]));
        publish(&slot, &track("new"), State::Offline);
        assert!(state(|s| matches!(s, State::Synced(_))));
    }

    #[test]
    fn only_a_song_that_stays_is_asked_for_and_only_once() {
        let (start, ms) = (Instant::now(), Duration::from_millis);
        let mut slot = None;
        let mut hear = |title: &str, at| heard(&mut slot, start + ms(at), (track(title), 0, true)).map(|t| t.title);
        assert_eq!(hear("skipped", 0), None);
        assert_eq!(hear("stays", 250), None);
        assert_eq!(hear("stays", 500), None);
        assert_eq!(hear("stays", 750), Some("stays".into()));
        assert_eq!(hear("stays", 60_000), None);
        slot.as_mut().unwrap().state = State::Offline;
        let mut hear = |at| heard(&mut slot, start + ms(at), (track("stays"), 0, true)).is_some();
        assert!(!hear(30_000) && hear(30_750) && !hear(31_000)); // once more, half a minute after it was asked for
    }

    #[test]
    fn position_runs_only_while_playing() {
        let mut s = Song::new(track("a"), Instant::now() - Duration::from_millis(500));
        s.pos_ms = 1000;
        assert_eq!(s.pos(), 1000);
        s.playing = true;
        assert!((1500..1600).contains(&s.pos()));
    }
}
