//! "Do not disturb" in the bar (#1645): while it is on, nothing of the bar comes up or blinks by itself. New
//! notifications still arrive in the calendar's list, and a reminder that falls due waits until it is off.

use super::*;
use std::sync::atomic::AtomicU8;

static ON: AtomicU8 = AtomicU8::new(u8::MAX); // the switch as last read; MAX = not read yet

pub(crate) fn on() -> bool {
    match ON.load(Relaxed) {
        u8::MAX => {
            let on = winrust_common::quiet::on();
            ON.store(on as u8, Relaxed);
            on
        }
        v => v != 0,
    }
}

/// The quick settings tile.
pub(crate) unsafe fn toggle() {
    winrust_common::quiet::set(!on());
    reload();
}

/// Reads the switch again: the tile or the notification centre turned it.
pub(crate) unsafe fn reload() {
    let on = winrust_common::quiet::on() as u8;
    if ON.swap(on, Relaxed) != on {
        sync_attention(BAR.load(Relaxed) as HWND); // the marks go, or come back for what still asks
        fly::invalidate();
    }
}
