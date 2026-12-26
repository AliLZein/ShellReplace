use super::*;

pub(crate) unsafe fn endpoint() -> Option<IAudioEndpointVolume> {
    let en = AUDIO_EN.with_borrow_mut(|en| {
        if en.is_none() {
            *en = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
        }
        en.clone()
    })?;
    let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) else {
        AUDIO_EN.set(None); // audio service restarted: a new enumerator next time
        EP.set(None);
        OUTPUT_NAME.set(String::new());
        return None;
    };
    let id = winrust_common::audio::dev_id(&dev)?;
    if EP_ID.with_borrow(|cur| *cur != id) || EP.with_borrow(Option::is_none) {
        EP.set(dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok());
        OUTPUT_NAME.set(winrust_common::audio::dev_name(&dev));
        EP_ID.set(id);
    }
    EP.with_borrow(Clone::clone)
}

pub(crate) unsafe fn read_volume() {
    read_volume_here();
    TURN.fetch_add(1, Relaxed);
}

/// The volume into this thread's own `VOL` and `OUTPUT_NAME`.
unsafe fn read_volume_here() {
    let v = endpoint().and_then(|e| Some(((e.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as i32, e.GetMute().ok()?.as_bool())));
    if v.is_none() {
        EP.set(None); // device gone: look the endpoint up again next time
    }
    VOL.set(v.unwrap_or((-1, false)));
}

/// Moves on with every volume this thread read or set itself: an answer asked for before that is out of date.
static TURN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
type Answer = (u32, (i32, bool), String); // the turn it was asked in, the volume, the output device
static ANSWER: std::sync::Mutex<Option<Answer>> = std::sync::Mutex::new(None);

/// Asks the sound device once a second on a thread that stays (its endpoint is kept like the bar's own): the answer takes
/// about 5 ms, a dropped frame, and never comes while the audio service hangs. `take_volume` takes it.
/// The first reading is waited for: the bar must not start with a crossed-out symbol.
pub(crate) unsafe fn poll_volume() {
    use std::sync::mpsc::{SyncSender, sync_channel};
    thread_local!(static ASK: RefCell<Option<SyncSender<u32>>> = const { RefCell::new(None) });
    if ASK.with_borrow(Option::is_none) {
        read_volume();
        let (tx, rx) = sync_channel::<u32>(1);
        let started = crate::shared::spawn(move || {
            _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let mut last = None;
            while let Ok(turn) = rx.recv() {
                read_volume_here();
                let now = (turn, VOL.get(), OUTPUT_NAME.with_borrow(Clone::clone));
                if last.as_ref() != Some(&now) {
                    *ANSWER.lock().unwrap() = Some(now.clone());
                    last = Some(now);
                    PostMessageW(BAR.load(Relaxed) as HWND, VOLUME_READ, 0, 0);
                }
            }
        });
        if started {
            ASK.set(Some(tx));
        }
        return;
    }
    ASK.with_borrow(|a| a.as_ref().map(|tx| tx.try_send(TURN.load(Relaxed)))); // full: still at the last question
}

pub(crate) fn take_volume() {
    if let Some((turn, vol, name)) = ANSWER.lock().unwrap().take() {
        if turn == TURN.load(Relaxed) {
            VOL.set(vol);
            OUTPUT_NAME.set(name);
        }
    }
}

pub(crate) unsafe fn set_volume(v: i32) {
    let v = v.clamp(0, 100);
    if let Some(e) = endpoint() {
        let (prev_v, prev_muted) = VOL.get();
        let want_mute = v <= 0;
        let vol_ok = e.SetMasterVolumeLevelScalar(v as f32 / 100.0, null()).is_ok();
        let mute_ok = if prev_v < 0 || want_mute != prev_muted {
            e.SetMute(want_mute, null()).is_ok() // some drivers still play at 0 (#340)
        } else {
            true
        };
        if vol_ok && mute_ok {
            VOL.set((v, want_mute));
            TURN.fetch_add(1, Relaxed);
        } else {
            read_volume();
        }
    }
}

pub(crate) unsafe fn add_volume(delta: i32) {
    if let Some(e) = endpoint() {
        // from the device itself, not the last poll: it may be up to a second old or from the previous device
        let now = e.GetMasterVolumeLevelScalar().map(|f| (f * 100.0).round() as i32).unwrap_or(VOL.get().0);
        let v = (now.max(0) + delta).clamp(0, 100);
        let _ = e.SetMasterVolumeLevelScalar(v as f32 / 100.0, null());
        let _ = e.SetMute(v == 0, null());
        read_volume();
    }
}

pub(crate) unsafe fn toggle_mute() {
    if let Some(e) = endpoint() {
        let muted = e.GetMute().map(|m| m.as_bool()).unwrap_or(VOL.get().1);
        let _ = e.SetMute(!muted, null());
        read_volume();
    }
}

