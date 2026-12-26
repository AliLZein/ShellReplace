//! Liquid Glass for the macOS style, drawn by rust-glass (vendor/rust-glass, MIT or Apache-2.0).
//!
//! rust-glass bends, blurs and lights whatever is drawn below its glass, inside its own frame. A shell's glass sits over
//! the desktop, so each surface (the dock, Start, menus, panels) is made like this:
//!
//! 1. The screen behind the window is copied, once: when the surface appears, and for the dock again only when what is
//!    behind it changed (the wallpaper, a window dragged under it). The dock's new
//!    copies and every render of a surface on screen come from other threads, which then have it painted again: the
//!    bar's own thread waits only for a surface that has nothing to show yet.
//! 2. A worker thread that owns the GPU draws that copy as the backdrop and a glass shape over it, off screen, and
//!    hands back the pixels. The GPU starts in the background: until it is ready, surfaces are a plain fill.
//! 3. The result is kept with its rounded corners cut in (soft edges, no rim, no shadow). A frame then costs one copy
//!    of that picture; the bar paints its icons and text over it with GDI as before.
//! 4. The frame is shown as a layered window with per-pixel alpha. Fills are solid: a highlight is exactly its colour.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rust_glass::headless::Headless;
use rust_glass::prelude::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Which glass a surface is made of.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Mat {
    /// The dock: clear enough to see the wallpaper through.
    Bar,
    /// Start, menus and panels: thicker, so text over busy windows stays legible.
    Panel,
    /// Small labels over the dock: a plain fill, no glass (they come and go with the pointer).
    Label,
}


mod capture;
mod fade;
mod gpu;
mod strip;
mod surface;
mod tilt_fill;
#[cfg(test)]
mod liquid_tests;

/// Optional output path for saving the rendered surface frame (`--picture`).
pub(crate) static PICTURE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Whether Liquid Glass requires the headless GPU renderer for the active style and glass config.
pub(crate) fn needs_gpu(style_glass: bool, cfg_liquid: bool) -> bool {
    style_glass && cfg_liquid
}

/// Whether Liquid Glass GPU rendering is currently active for the bar's style and config.
pub(crate) fn enabled() -> bool {
    needs_gpu(crate::style().glass(), winrust_common::style::glass_cfg().liquid)
}

pub(crate) use capture::{aside, forget, home, note, refresh};
pub(crate) use gpu::{ready, stop, sync_gpu, warm};
pub(crate) use strip::repaint_strip;
pub(crate) use surface::{base, finish, present};
pub(crate) use tilt_fill::{Span, adopt, fill, frame, release, tilt};
