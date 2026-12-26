//! DisplayConfig queries and mutations: topology (Win+P), per-display DPI scaling, and HDR.

use super::{Name, PREV_SCALE, PREV_TOPO, current_dm, name_text, refresh::path_refresh_rate, selected};
use std::ptr::{null, null_mut};

// ---- scale and HDR of the selected display (DisplayConfig) ----
// HDR is in winrust_common::hdr. The scale is not documented: types -3 / -4 of DisplayConfig(Get|Set)DeviceInfo are
// what Windows' own Settings app uses (stable since Windows 10 1607); the values are steps relative to the recommended scale.
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::{Foundation::{ERROR_INSUFFICIENT_BUFFER, POINT}, Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint}};

const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

fn header(ty: i32, size: usize, p: &DISPLAYCONFIG_PATH_INFO, target: bool) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    let (adapter, id) = if target { (p.targetInfo.adapterId, p.targetInfo.id) } else { (p.sourceInfo.adapterId, p.sourceInfo.id) };
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: ty, size: size as u32, adapterId: adapter, id }
}

/// The active DisplayConfig paths.
fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    paths_of(QDC_ONLY_ACTIVE_PATHS).map_or(vec![], |p| p.0)
}

/// The paths, mode info entries, and (for QDC_DATABASE_CURRENT) current screen mode for `flags`.
fn query_config(flags: u32) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>, i32)> {
    unsafe {
        for _ in 0..2 {
            let (mut np, mut nm) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) != 0 {
                return None;
            }
            let mut paths = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); np as usize];
            let mut modes = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); nm as usize];
            let mut topo: DISPLAYCONFIG_TOPOLOGY_ID = 0;
            let topo_ptr = if flags == QDC_DATABASE_CURRENT { &mut topo as *mut _ } else { null_mut() };
            let err = QueryDisplayConfig(flags, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), topo_ptr);
            if err == 0 {
                paths.truncate(np as usize);
                modes.truncate(nm as usize);
                return Some((paths, modes, topo));
            }
            if err != ERROR_INSUFFICIENT_BUFFER {
                return None;
            }
        }
        None
    }
}

/// The paths for `flags` and, for QDC_DATABASE_CURRENT, the current screen mode.
fn paths_of(flags: u32) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, i32)> {
    query_config(flags).map(|(paths, _, topo)| (paths, topo))
}

fn source_matches(p: &DISPLAYCONFIG_PATH_INFO, want: &Name) -> bool {
    unsafe {
        let mut n: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
        n.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(), p, false);
        DisplayConfigGetDeviceInfo(&mut n.header) == 0 && &n.viewGdiDeviceName == want
    }
}

/// The active DisplayConfig refresh rate `(numerator, denominator)` for GDI display `want`.
/// Queries with `QDC_VIRTUAL_REFRESH_RATE_AWARE` first (Windows 11 / WDDM 3.0+ VRR/DRR) and
/// falls back to `QDC_ONLY_ACTIVE_PATHS` on older Windows versions.
pub(super) fn refresh_rate_for(want: &Name) -> Option<(u32, u32)> {
    let (paths, modes, _) = query_config(QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_REFRESH_RATE_AWARE)
        .or_else(|| query_config(QDC_ONLY_ACTIVE_PATHS))?;
    paths.iter().filter(|p| source_matches(p, want)).find_map(|p| path_refresh_rate(p, &modes))
}

/// The active path whose source is the selected display.
pub(super) fn selected_path() -> Option<DISPLAYCONFIG_PATH_INFO> {
    let want = selected()?.0;
    active_paths().into_iter().find(|p| source_matches(p, &want))
}

#[repr(C)]
struct TargetName {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    technology: i32,
    manufacturer: u16,
    product: u16,
    connector: u32,
    friendly: [u16; 64],
    path: [u16; 128],
}

/// The monitor's own name from its EDID ("DELL U2720Q"), if it has one.
pub(super) fn friendly_name(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut t: TargetName = unsafe { std::mem::zeroed() };
    t.h = header(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size_of::<TargetName>(), p, true);
    (unsafe { DisplayConfigGetDeviceInfo(&mut t.h) } == 0).then(|| name_text(&t.friendly)).filter(|s| !s.is_empty())
}

/// The display is part of the computer (a laptop's own panel), as its connector says.
pub fn internal() -> bool {
    selected_path().is_some_and(|p| matches!(p.targetInfo.outputTechnology, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED))
}

/// The selected display's handle.
pub fn handle() -> HMONITOR {
    let pos = current_dm().map_or(POINT { x: 0, y: 0 }, |d| unsafe { POINT { x: d.Anonymous1.Anonymous2.dmPosition.x, y: d.Anonymous1.Anonymous2.dmPosition.y } });
    unsafe { MonitorFromPoint(pos, MONITOR_DEFAULTTOPRIMARY) }
}

/// The resolution the display itself prefers (its native one).
pub fn preferred() -> Option<(u32, u32)> {
    let p = selected_path()?;
    let mut m: DISPLAYCONFIG_TARGET_PREFERRED_MODE = unsafe { std::mem::zeroed() };
    m.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE, size_of::<DISPLAYCONFIG_TARGET_PREFERRED_MODE>(), &p, true);
    (unsafe { DisplayConfigGetDeviceInfo(&mut m.header) } == 0).then_some((m.width, m.height))
}

/// How the displays work together: the four modes of Win+P.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Topo {
    Extend,
    Duplicate,
    PcOnly,
    SecondOnly,
}

impl Topo {
    pub const ALL: [Topo; 4] = [Topo::Extend, Topo::Duplicate, Topo::PcOnly, Topo::SecondOnly];
    /// DISPLAYCONFIG_TOPOLOGY_* (also the SDC_TOPOLOGY_* flag value).
    pub(super) fn id(self) -> i32 {
        match self {
            Topo::PcOnly => 1,
            Topo::Duplicate => 2,
            Topo::Extend => 4,
            Topo::SecondOnly => 8,
        }
    }
    pub(super) fn of(id: i32) -> Option<Topo> {
        Topo::ALL.into_iter().find(|t| t.id() == id)
    }
}

pub fn topology() -> Option<Topo> {
    Topo::of(paths_of(QDC_DATABASE_CURRENT)?.1)
}

/// How many screens are plugged in and usable, whether or not they are switched on now.
pub fn connected() -> usize {
    let Some((paths, _)) = paths_of(QDC_ALL_PATHS) else { return 0 };
    let mut ids: Vec<(u32, i32, u32)> = paths.iter().filter(|p| p.targetInfo.targetAvailable != 0).map(|p| (p.targetInfo.adapterId.LowPart, p.targetInfo.adapterId.HighPart, p.targetInfo.id)).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

pub(super) fn set_topology(id: i32) -> bool {
    unsafe { SetDisplayConfig(0, null(), 0, null(), SDC_APPLY | id as u32) == 0 }
}

/// Switches to screen mode `t`. The old mode is kept so that `revert()` can go back: the caller asks the user to confirm,
/// as with a resolution.
pub fn set_topology_to(t: Topo) -> bool {
    let (Some(cur), true) = (topology(), connected() > 1) else { return false };
    if cur == t {
        return false;
    }
    let ok = set_topology(t.id());
    if ok && PREV_TOPO.get().is_none() { // a second switch during the countdown keeps the first mode
        PREV_TOPO.set(Some(cur.id()));
    }
    ok
}

#[repr(C)]
struct DpiGet {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    min: i32,
    cur: i32,
    max: i32,
}

#[repr(C)]
struct DpiSet {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    rel: i32,
}

/// (minimum, current, maximum) step relative to the recommended scale.
fn dpi_steps(p: &DISPLAYCONFIG_PATH_INFO) -> Option<(i32, i32, i32)> {
    let mut g = DpiGet { h: header(-3, size_of::<DpiGet>(), p, false), min: 0, cur: 0, max: 0 };
    (unsafe { DisplayConfigGetDeviceInfo(&mut g.h) } == 0).then_some((g.min, g.cur, g.max))
}

/// The scale in percent for a step `rel` when the smallest step is `min` (the recommended one is step 0).
pub(super) fn percent(min: i32, rel: i32) -> Option<u32> {
    SCALES.get(usize::try_from(rel - min).ok()?).copied()
}


/// Scale of the selected display in percent.
pub fn scale() -> Option<u32> {
    let (min, cur, _) = dpi_steps(&selected_path()?)?;
    percent(min, cur)
}

/// The scales the selected display offers in percent, and the index of the current one.
pub fn scales() -> Option<(Vec<u32>, usize)> {
    let (min, cur, max) = dpi_steps(&selected_path()?)?;
    Some(((min..=max).filter_map(|r| percent(min, r)).collect(), (cur - min).max(0) as usize))
}

/// Sets the scale to entry `i` of `scales()`. Windows applies it to open windows by itself. False when the scale is already
/// `i` or Windows refuses the change. The step in use before is remembered, so an unconfirmed choice can be undone.
pub fn set_scale_index(i: usize) -> bool {
    let Some(p) = selected_path() else { return false };
    let Some((min, cur, max)) = dpi_steps(&p) else { return false };
    let rel = (min + i as i32).min(max);
    if rel == cur {
        return false;
    }
    let s = DpiSet { h: header(-4, size_of::<DpiSet>(), &p, false), rel };
    if unsafe { DisplayConfigSetDeviceInfo(&s.h) } != 0 {
        return false;
    }
    if PREV_SCALE.get().is_none() {
        PREV_SCALE.set(Some(cur)); // keep the first step when the choice is changed again during the countdown
    }
    true
}

/// HDR of the selected display: None = it cannot do HDR, else on or off.
pub fn hdr() -> Option<bool> {
    winrust_common::hdr::state(&selected_path()?)
}

pub fn set_hdr(on: bool) -> bool {
    selected_path().is_some_and(|p| winrust_common::hdr::set(&p, on))
}

/// Sets the scale of the selected display to the raw step `rel` (relative to the recommended scale).
pub(super) fn set_scale_rel(rel: i32) -> bool {
    let Some(p) = selected_path() else { return false };
    let s = DpiSet { h: header(-4, size_of::<DpiSet>(), &p, false), rel };
    unsafe { DisplayConfigSetDeviceInfo(&s.h) == 0 }
}
