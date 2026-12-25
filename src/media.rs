use std::{sync::Mutex, time::Duration};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};

static NOW: Mutex<(String, String, bool)> = Mutex::new((String::new(), String::new(), false));

/// Title, artist, and whether media is currently playing.
pub fn now() -> (String, String, bool) {
    NOW.lock().unwrap().clone()
}

// Runs on its own thread so waiting on Windows never freezes the bar
pub fn watch() {
    std::thread::spawn(|| loop {
        let found = read().unwrap_or_default();
        *NOW.lock().unwrap() = found;
        std::thread::sleep(Duration::from_millis(500));
    });
}

fn read() -> Option<(String, String, bool)> {
    let session = Manager::RequestAsync().ok()?.join().ok()?.GetCurrentSession().ok()?;
    let info = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let playing = session
        .GetPlaybackInfo()
        .ok()
        .and_then(|p| p.PlaybackStatus().ok())
        == Some(PlaybackStatus::Playing);
    Some((
        info.Title().ok()?.to_string(),
        info.Artist().ok()?.to_string(),
        playing,
    ))
}
