//! The battery of connected devices (mice, keyboards, headsets, controllers) beside the PC's own battery on the bar.
//! Windows' Bluetooth battery property covers most of them; a DualSense, a Logitech receiver's mouse and an Arctis Nova 7
//! keep their level in their own HID reports, asked for here.
//! Polled every 30 s on a thread: SetupAPI walks every device of the PC, too slow for the bar's 1 s tick.

use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::{Condvar, Mutex, Once},
    time::Duration,
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*, Properties::DEVPKEY_Device_FriendlyName},
        Foundation::{CloseHandle, DEVPROPKEY, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
        Storage::FileSystem::{CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile, WriteFile},
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
    core::GUID,
};

#[derive(Clone, Hash, PartialEq, Debug)]
pub(crate) struct Dev {
    pub name: String,
    pub pct: u8,
    pub glyph: &'static str, // Segoe Fluent Icons
}

static DEVS: Mutex<Vec<Dev>> = Mutex::new(Vec::new());
static WAKE: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

const BATTERY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 }; // DEVPKEY_Bluetooth_Battery
const BATTERY_UPDATED: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 7 }; // FILETIME of last battery update
const CONNECTED: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29), pid: 15 }; // a paired device's node stays "present" while it is off
const BT_ADDR: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a), pid: 1 }; // DEVPKEY_Bluetooth_DeviceAddress
const CLASS: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a), pid: 10 }; // DEVPKEY_Bluetooth_ClassOfDevice
const CLASS_ALT: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a), pid: 4 }; // ClassOfDevice on HFP/BTHENUM nodes
const CONTAINER: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 }; // DEVPKEY_Device_ContainerId
const LOCAL_CONTAINER: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

#[derive(Clone, Debug)]
struct BtNode {
    container: Option<[u8; 16]>,
    name: String,
    pct: Option<u8>,
    updated: u64,
    connected: Option<bool>,
    cod: u32,
}

/// The devices last seen with a battery level, in a stable order.
pub(crate) fn list() -> Vec<Dev> {
    if crate::opt(crate::Opt::NoDeviceBattery) != 0 {
        return Vec::new();
    }
    DEVS.lock().map(|d| d.clone()).unwrap_or_default()
}

/// Clears cached devices when hidden, or wakes the polling thread so re-enabling refreshes without waiting 30 s.
pub(crate) fn on_opt_change(hidden: bool) {
    if hidden {
        DEVS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    } else {
        let mut g = WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = g.wrapping_add(1);
        WAKE.1.notify_all();
    }
}

/// Starts the polling thread (once).
pub(crate) fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        crate::shared::spawn(|| loop {
            let tick = *WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
            if crate::opt(crate::Opt::NoDeviceBattery) == 0 {
                let mut v = unsafe { bluetooth() };
                let ds = v.iter().any(|d| d.name.contains("DualSense"));
                for d in unsafe { hid_devices(ds) } {
                    if !v.iter().any(|x| x.name == d.name) {
                        v.push(d);
                    }
                }
                let mut d = DEVS.lock().unwrap_or_else(|e| e.into_inner());
                if crate::opt(crate::Opt::NoDeviceBattery) == 0 {
                    *d = v;
                } else {
                    d.clear();
                }
            } else {
                DEVS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            let g = WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
            if *g == tick {
                let _ = WAKE.1.wait_timeout(g, Duration::from_secs(30));
            }
        });
    });
}

unsafe fn prop(set: HDEVINFO, info: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let (mut ty, mut n, mut buf) = (0u32, 0u32, [0u8; 512]);
    let ok = unsafe { SetupDiGetDevicePropertyW(set, info, key, &mut ty, buf.as_mut_ptr(), buf.len() as u32, &mut n, 0) } != 0;
    ok.then(|| buf[..n as usize].to_vec())
}

fn read_u32(b: Option<Vec<u8>>) -> u32 {
    b.and_then(|c| c.get(..4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))).unwrap_or(0)
}

fn read_u64(b: Option<Vec<u8>>) -> u64 {
    b.and_then(|c| c.get(..8).map(|x| u64::from_le_bytes([x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]))).unwrap_or(0)
}

fn valid_container(b: Option<Vec<u8>>) -> Option<[u8; 16]> {
    let raw = b?;
    let arr: [u8; 16] = raw.get(..16)?.try_into().ok()?;
    (arr != [0; 16] && arr != LOCAL_CONTAINER).then_some(arr)
}

unsafe fn bluetooth() -> Vec<Dev> {
    let mut nodes: Vec<BtNode> = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if set == INVALID_HANDLE_VALUE as HDEVINFO {
            return Vec::new();
        }
        let mut info: SP_DEVINFO_DATA = zeroed();
        info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set, i, &mut info) != 0 {
            i += 1;
            let pct = prop(set, &info, &BATTERY).and_then(|b| b.first().copied()).filter(|&p| p <= 100);
            if pct.is_none() && prop(set, &info, &BT_ADDR).is_none() {
                continue;
            }
            let container = valid_container(prop(set, &info, &CONTAINER));
            let connected = prop(set, &info, &CONNECTED).and_then(|c| c.first().map(|&v| v != 0));
            let updated = if pct.is_some() { read_u64(prop(set, &info, &BATTERY_UPDATED)) } else { 0 };
            let name = prop(set, &info, &DEVPKEY_Device_FriendlyName).map(|b| utf16(&b)).unwrap_or_default();
            let cod = match read_u32(prop(set, &info, &CLASS)) {
                0 => read_u32(prop(set, &info, &CLASS_ALT)),
                c => c,
            };
            nodes.push(BtNode { container, name, pct, updated, connected, cod });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    resolve_bt_nodes(&nodes)
}

/// Strips profile suffixes Windows appends to child service nodes (e.g. "Hands-Free AG").
fn clean_bt_name(name: &str) -> String {
    let trimmed = name.trim();
    for suffix in [" Hands-Free AG", " Hands-Free"] {
        if let Some(base) = trimmed.strip_suffix(suffix) {
            if !base.trim().is_empty() {
                return base.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Resolves raw Bluetooth PnP nodes into connected devices with their freshest battery reading.
/// Windows often marks `IsConnected = true` on the parent `BTHENUM\DEV_*` node while reporting
/// `DEVPKEY_Bluetooth_Battery` on a child HFP AG node whose own `IsConnected` is `false`.
/// Grouping by `DEVPKEY_Device_ContainerId` connects both and picks the newest battery reading.
fn resolve_bt_nodes(nodes: &[BtNode]) -> Vec<Dev> {
    let mut groups: Vec<(Option<[u8; 16]>, Vec<&BtNode>)> = Vec::new();
    for node in nodes {
        if let Some(cid) = node.container {
            if let Some(g) = groups.iter_mut().find(|(k, _)| *k == Some(cid)) {
                g.1.push(node);
                continue;
            }
        }
        groups.push((node.container, vec![node]));
    }
    let mut out: Vec<Dev> = Vec::new();
    for (_, group) in groups {
        let best = group
            .iter()
            .copied()
            .filter_map(|n| n.pct.map(|p| (n, p)))
            .max_by_key(|(n, _)| (n.updated, n.connected == Some(true)));
        let Some((bat_node, pct)) = best else { continue };
        // Connected if any node in the container says connected, or if no node reports connection state at all.
        let connected = group.iter().any(|n| n.connected == Some(true)) || group.iter().all(|n| n.connected.is_none());
        if !connected {
            continue;
        }
        let mut name = clean_bt_name(&bat_node.name);
        if name.is_empty() {
            name = group
                .iter()
                .filter(|n| !n.name.trim().is_empty())
                .max_by_key(|n| n.connected == Some(true))
                .map(|n| clean_bt_name(&n.name))
                .unwrap_or_default();
        }
        if name.is_empty() || out.iter().any(|d| d.name == name) {
            continue;
        }
        let cod = if bat_node.cod != 0 {
            bat_node.cod
        } else {
            group.iter().map(|n| n.cod).find(|&c| c != 0).unwrap_or(0)
        };
        out.push(Dev { glyph: glyph(cod, &name), name, pct });
    }
    out
}

fn utf16(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&w)
}

/// The icon by the Bluetooth class of device, else by the name.
fn glyph(cod: u32, name: &str) -> &'static str {
    let (major, minor) = ((cod >> 8) & 0x1f, (cod >> 2) & 0x3f);
    let (mouse, keyboard, pad, audio) = ("\u{E962}", "\u{E765}", "\u{E7FC}", "\u{E7F6}");
    match (major, minor & 0x30, minor & 0x0f) {
        (4, _, _) => return audio,
        (5, 0x20, _) => return mouse,
        (5, 0x10, _) => return keyboard,
        (5, _, 1 | 2) => return pad,
        _ => {}
    }
    let n = name.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| n.contains(w));
    if has(&["mouse", "souris", "mx master", "mx anywhere"]) {
        mouse
    } else if has(&["keyboard", "clavier", "keys"]) {
        keyboard
    } else if has(&["controller", "manette", "gamepad", "dualsense", "xbox"]) {
        pad
    } else if has(&["head", "casque", "buds", "airpods", "beats", "ear", "audio", "speaker", "wh-", "wf-"]) {
        audio
    } else {
        "\u{E702}" // Bluetooth
    }
}


mod hid;

use hid::hid_devices;
#[cfg(test)]
use hid::{hidpp_pair, arctis_level, battery_of_report};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_by_class_then_name() {
        assert_eq!(glyph(0x2508, "Wireless Controller"), "\u{E7FC}"); // DualSense: peripheral, gamepad
        assert_eq!(glyph(0x0580, "x"), "\u{E962}"); // peripheral, pointing
        assert_eq!(glyph(0x240404, "x"), "\u{E7F6}"); // audio, headset
        assert_eq!(glyph(0, "MX Master 3S"), "\u{E962}");
        assert_eq!(glyph(0, "LE-Will's Beats"), "\u{E7F6}");
        assert_eq!(glyph(0, "Galaxy S25+"), "\u{E702}");
    }

    #[test]
    fn bluetooth_container_links_connected_parent_and_freshest_battery() {
        let beats = Some([1u8; 16]);
        let off = Some([2u8; 16]);
        let nodes = vec![
            // Connected parent Classic BT node (no BATTERY property on itself)
            BtNode { container: beats, name: "LE-Will's Beats".into(), pct: None, updated: 0, connected: Some(true), cod: 0x240404 },
            // Stale BLE battery node in the same container
            BtNode { container: beats, name: "LE-Will's Beats".into(), pct: Some(19), updated: 100, connected: Some(false), cod: 0 },
            // Fresh HFP AG battery node in the same container whose own IsConnected is false
            BtNode { container: beats, name: "LE-Will's Beats Hands-Free AG".into(), pct: Some(10), updated: 200, connected: Some(false), cod: 0x240404 },
            // Disconnected headset: every node in its container has IsConnected = false
            BtNode { container: off, name: "onn On-Ear".into(), pct: None, updated: 0, connected: Some(false), cod: 0x240404 },
            BtNode { container: off, name: "onn On-Ear Hands-Free AG".into(), pct: Some(60), updated: 150, connected: Some(false), cod: 0x240404 },
            // Legacy device with no container and no IsConnected property
            BtNode { container: None, name: "MX Master 3S".into(), pct: Some(85), updated: 0, connected: None, cod: 0 },
        ];
        let devs = resolve_bt_nodes(&nodes);
        assert_eq!(devs, vec![
            Dev { name: "LE-Will's Beats".into(), pct: 10, glyph: "\u{E7F6}" },
            Dev { name: "MX Master 3S".into(), pct: 85, glyph: "\u{E962}" },
        ]);
    }

    #[test]
    #[ignore = "reads live Bluetooth hardware"]
    fn live_bluetooth_battery_devices() {
        let devs = unsafe { bluetooth() };
        println!("live devbat bluetooth: {devs:?}");
    }

    #[test]
    fn dualsense_report_level() {
        let mut bt = [0u8; 78];
        bt[0] = 0x31;
        bt[54] = 0x07; // discharging, level 7
        assert_eq!(battery_of_report(&bt), Some(75));
        bt[54] = 0x2a; // full
        assert_eq!(battery_of_report(&bt), Some(100));
        let mut usb = [0u8; 64];
        usb[0] = 0x01;
        usb[53] = 0x1a; // charging, level 10
        assert_eq!(battery_of_report(&usb), Some(100));
        assert_eq!(battery_of_report(&[0x01; 10]), None); // Bluetooth's short report has no battery
    }

    #[test]
    fn arctis_answer() {
        assert_eq!(arctis_level(&[0x00, 0xb0, 0x02, 0x4f, 0x00, 0x64]), Some(79)); // read from a Nova 7 Gen 2 that was on
        assert_eq!(arctis_level(&[0x00, 0xb0, 0x00, 0x00]), None); // headset off
        assert_eq!(arctis_level(&[0x00, 0xb7, 0x4f]), None); // an answer to something else
    }

    #[test]
    fn no_device_battery_hides_and_restores_list() {
        use std::sync::atomic::Ordering::Relaxed;
        struct Guard {
            prev_opt: u32,
            prev_devs: Vec<Dev>,
        }
        impl Drop for Guard {
            fn drop(&mut self) {
                crate::opt_vals()[crate::Opt::NoDeviceBattery as usize].store(self.prev_opt, Relaxed);
                if let Ok(mut d) = DEVS.lock() {
                    *d = std::mem::take(&mut self.prev_devs);
                }
            }
        }
        let slot = &crate::opt_vals()[crate::Opt::NoDeviceBattery as usize];
        let prev_opt = slot.load(Relaxed);
        let prev_devs = DEVS.lock().unwrap().clone();
        let _guard = Guard { prev_opt, prev_devs };

        let sample = vec![Dev { name: "MX Master 3S".into(), pct: 80, glyph: "\u{E962}" }];
        *DEVS.lock().unwrap() = sample.clone();

        slot.store(0, Relaxed);
        assert_eq!(list(), sample);
        slot.store(1, Relaxed);
        assert!(list().is_empty());
        on_opt_change(true);
        slot.store(0, Relaxed);
        assert!(list().is_empty());
    }

    #[test]
    fn hidpp_collections_pair_up() {
        let short = r"\\?\hid#vid_046d&pid_c547&mi_02&col01#c&1eeec483&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let long = r"\\?\hid#vid_046d&pid_c547&mi_02&col02#c&1eeec483&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let other = r"\\?\hid#vid_046d&pid_c547&mi_02&col02#c&99999999&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(hidpp_pair(short, long));
        assert!(!hidpp_pair(short, other));
        assert!(!hidpp_pair(short, short));
    }
}
