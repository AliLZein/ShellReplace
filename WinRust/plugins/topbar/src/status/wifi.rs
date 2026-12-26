use super::*;

static HAS_WLAN: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1); // -1 unread, 0 no Wi-Fi interface, 1 at least one
static WLAN_RADIO: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1); // -1 unread/none, 0 all off, 1 at least one on

static WLAN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0); // WLAN client handle, opened once (opening it talks to wlansvc every time)
static READ: std::sync::Mutex<Option<(i32, bool, bool)>> = std::sync::Mutex::new(None); // the last answer: WIFI, INET, WIRED

pub(crate) fn wlan_present() -> Option<bool> {
    match HAS_WLAN.load(Relaxed) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

pub(crate) fn wlan_radio_on() -> Option<bool> {
    match WLAN_RADIO.load(Relaxed) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

pub(crate) fn set_wlan_radio(on: Option<bool>) {
    WLAN_RADIO.store(match on { Some(true) => 1, Some(false) => 0, None => -1 }, Relaxed);
}

/// True when at least one PHY on the interface has both its software and hardware radios on.
pub(crate) fn phy_radio_on(st: &WLAN_RADIO_STATE) -> bool {
    let phys = &st.PhyRadioState[..(st.dwNumberOfPhys as usize).min(st.PhyRadioState.len())];
    phys.iter().any(|x| x.dot11SoftwareRadioState == dot11_radio_state_on && x.dot11HardwareRadioState == dot11_radio_state_on)
}

pub(crate) unsafe fn wlan_iface_radio_on(h: HANDLE, g: &windows_sys::core::GUID) -> Option<bool> {
    let (mut size, mut data) = (0u32, null_mut());
    if WlanQueryInterface(h, g, wlan_intf_opcode_radio_state, null(), &mut size, &mut data, null_mut()) != 0 || data.is_null() {
        return None;
    }
    let on = (size as usize >= size_of::<WLAN_RADIO_STATE>()).then(|| phy_radio_on(&*(data as *const WLAN_RADIO_STATE)));
    WlanFreeMemory(data);
    on
}

// ---- the bar's own internet probe ----
// Windows' verdict (the NCSI hint behind its tray icon) can stay "no internet" long after traffic flows
// again: what failed was the probe to msftconnecttest, not the internet (a DNS hiccup, a captive-portal
// check blocked, a proxy). While the hint is dark, a small socket probe asks the internet itself — once
// within a couple of seconds, then with a backoff that settles at one probe every 30 s; its last "yes"
// (younger than 45 s) counts as online too, so the icon follows reality instead of a stale verdict.
static PROBE_YES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); // unix ms of the last probe that reached the internet
static PROBE_STATE: std::sync::LazyLock<(std::sync::Mutex<bool>, std::sync::Condvar)> =
    std::sync::LazyLock::new(|| (std::sync::Mutex::new(false), std::sync::Condvar::new()));
static PROBE_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Online also when our own probe reached the internet recently: the hint may be wrong, the sockets are not.
fn probe_online() -> bool {
    let yes = PROBE_YES.load(Relaxed);
    yes != 0 && unix_ms().saturating_sub(yes) < 45_000 // outlasts the 30 s probe cadence, and keeps a brief blip from flipping the icon
}

/// One non-blocking TCP connect to a public anycast address: it succeeds wherever any traffic leaves the
/// machine at all, no HTTP, no DNS, nothing for a firewall to mistake. At most two addresses, 0.9 s each.
unsafe fn probe_once() -> bool {
    use windows_sys::Win32::Networking::WinSock::*;
    static STARTED: std::sync::Once = std::sync::Once::new();
    static OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    STARTED.call_once(|| {
        let mut d: WSADATA = zeroed();
        OK.store(unsafe { WSAStartup(0x0202, &mut d) == 0 }, Relaxed);
    });
    if !OK.load(Relaxed) {
        return false;
    }
    for ip in [0x0101_0101u32, 0x0808_0808] {
        // 1.1.1.1 and 8.8.8.8 (already network byte order)
        let s = socket(AF_INET as i32, SOCK_STREAM, IPPROTO_TCP);
        if s == INVALID_SOCKET {
            return false;
        }
        let mut nb: u32 = 1;
        ioctlsocket(s, FIONBIO, &mut nb);
        let mut sin: SOCKADDR_IN = zeroed();
        sin.sin_family = AF_INET; // ADDRESS_FAMILY: already u16
        sin.sin_port = 443u16.to_be();
        sin.sin_addr.S_un.S_addr = ip;
        let r = connect(s, &sin as *const SOCKADDR_IN as *const SOCKADDR, size_of::<SOCKADDR_IN>() as i32);
        let mut ok = r == 0;
        if r == SOCKET_ERROR && WSAGetLastError() == WSAEWOULDBLOCK {
            let (mut w, mut e): (FD_SET, FD_SET) = (zeroed(), zeroed());
            (w.fd_count, e.fd_count) = (1, 1);
            w.fd_array[0] = s;
            e.fd_array[0] = s;
            let tv = TIMEVAL { tv_sec: 0, tv_usec: 900_000 };
            let n = select(0, null_mut(), &mut w, &mut e, &tv);
            ok = n > 0 && w.fd_count > 0 && e.fd_count == 0; // writable and not failed: the connect went through
        }
        closesocket(s);
        if ok {
            return true;
        }
    }
    false
}

/// Updates whether the internet socket probe is needed. Lazily starts the probe worker only when the NCSI
/// hint goes dark, and parks it on a condvar with zero wakeups while Windows reports online.
fn set_probe_wanted(wanted: bool) {
    let (lock, cvar) = &*PROBE_STATE;
    {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if *guard == wanted {
            return;
        }
        *guard = wanted;
    }
    if wanted {
        start_probe();
        cvar.notify_one();
    }
}

/// The probe thread: blocks with zero wakeups while online; when the NCSI hint goes dark, probes after 2 s,
/// then backs off to 15 s and 30 s until online again.
fn start_probe() {
    if PROBE_STARTED.swap(true, Relaxed) {
        return;
    }
    let started = crate::shared::spawn(|| {
        let (lock, cvar) = &*PROBE_STATE;
        let mut wait = 2u64;
        loop {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !*guard {
                wait = 2;
                guard = cvar.wait_while(guard, |w| !*w).unwrap_or_else(|e| e.into_inner());
            }
            drop(guard);
            std::thread::sleep(std::time::Duration::from_secs(wait));
            if !*lock.lock().unwrap_or_else(|e| e.into_inner()) {
                wait = 2;
                continue;
            }
            if unsafe { probe_once() } {
                PROBE_YES.store(unix_ms(), Relaxed);
            }
            wait = match wait {
                2 => 15,
                _ => 30,
            };
        }
    });
    if !started {
        PROBE_STARTED.store(false, Relaxed);
    }
}

/// Wakes a single persistent worker thread to refresh network state (avoids creating/destroying an OS thread per poll).
fn wake_wifi_worker() {
    use std::sync::mpsc::{SyncSender, sync_channel};
    static WORKER: std::sync::Mutex<Option<SyncSender<()>>> = std::sync::Mutex::new(None);
    let mut slot = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        let (tx, rx) = sync_channel::<()>(1);
        let started = crate::shared::spawn(move || {
            while rx.recv().is_ok() {
                let net = unsafe { ask_network() };
                *READ.lock().unwrap_or_else(|e| e.into_inner()) = Some(net);
            }
        });
        if started {
            *slot = Some(tx);
        }
    }
    if let Some(tx) = slot.as_ref() {
        let _ = tx.try_send(());
    }
}

/// Asks Windows about the network again, on a persistent worker: the WLAN service takes 6 to 26 ms, a dropped frame
/// on the bar's own thread. `show_wifi` takes the answer. Only the first reading is waited for.
pub(crate) fn read_wifi() {
    let first = READ.lock().unwrap_or_else(|e| e.into_inner()).is_none();
    if first {
        let net = unsafe { ask_network() };
        *READ.lock().unwrap_or_else(|e| e.into_inner()) = Some(net);
    } else {
        wake_wifi_worker();
    }
    show_wifi();
}

/// Gives the last answer to the icon and the panels.
pub(crate) fn show_wifi() {
    if let Some((wifi, inet, wired)) = *READ.lock().unwrap() {
        WIFI.set(wifi);
        INET.set(inet);
        WIRED.set(wired);
    }
}

unsafe fn ask_network() -> (i32, bool, bool) {
    let mut h: HANDLE = WLAN.load(Relaxed) as HANDLE;
    let mut q = -1;
    if h.is_null() {
        let mut ver = 0u32;
        if !winrust_common::wlan_api() || WlanOpenHandle(2, null(), &mut ver, &mut h) != 0 {
            h = null_mut();
            HAS_WLAN.store(0, Relaxed);
            set_wlan_radio(None);
        }
        WLAN.store(h as usize, Relaxed);
    }
    if !h.is_null() {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
        if WlanEnumInterfaces(h, null(), &mut list) != 0 {
            WlanCloseHandle(h, null()); // stale handle (service restarted): reopen next time
            WLAN.store(0, Relaxed);
        } else {
            let l = &*list;
            HAS_WLAN.store(if l.dwNumberOfItems > 0 { 1 } else { 0 }, Relaxed);
            let mut radio: Option<bool> = None;
            for i in 0..l.dwNumberOfItems as usize {
                let ifc = &*l.InterfaceInfo.as_ptr().add(i);
                if let Some(on) = wlan_iface_radio_on(h, &ifc.InterfaceGuid) {
                    radio = Some(radio.unwrap_or(false) || on);
                }
                let (mut size, mut data) = (0u32, null_mut());
                if ifc.isState != wlan_interface_state_connected {
                    continue;
                }
                if WlanQueryInterface(h, &ifc.InterfaceGuid, wlan_intf_opcode_current_connection, null(), &mut size, &mut data, null_mut()) == 0 {
                    q = (*(data as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.wlanSignalQuality as i32;
                    WlanFreeMemory(data);
                } else {
                    // the details need the location permission (Windows 11 24H2): still Wi-Fi, never "cable" (#174)
                    q = q.max(100);
                }
            }
            set_wlan_radio(radio);
            WlanFreeMemory(list as *const _);
        }
    }
    // Windows' own verdict (the same one its tray icon shows): a connection without internet is not "online"
    use windows_sys::Win32::{Foundation::FARPROC, Networking::WinSock::{NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintConstrainedInternetAccess, NetworkConnectivityLevelHintInternetAccess}};
    type Hint = unsafe extern "system" fn(*mut NL_NETWORK_CONNECTIVITY_HINT) -> u32;
    // looked up at run time: before Windows 10 2004 a static import stops the whole bar from loading (#318)
    static HINT: std::sync::OnceLock<FARPROC> = std::sync::OnceLock::new();
    let get = *HINT.get_or_init(|| GetProcAddress(LoadLibraryW(wide("iphlpapi.dll").as_ptr()), c"GetNetworkConnectivityHint".as_ptr().cast()));
    let mut hint: NL_NETWORK_CONNECTIVITY_HINT = zeroed();
    // a failed call (old Windows) counts as online: never show "no internet" on a guess
    let hint_online = get.is_none_or(|f| std::mem::transmute::<_, Hint>(f)(&mut hint) != 0) || {
        let lvl = hint.ConnectivityLevel;
        lvl == NetworkConnectivityLevelHintInternetAccess || lvl == NetworkConnectivityLevelHintConstrainedInternetAccess
    };
    // the hint is Windows' own probe's verdict; while it is dark, our socket probe asks the internet itself,
    // so a verdict that is wrong or late does not hang on the icon (see the probe above)
    set_probe_wanted(!hint_online);
    (q, hint_online || probe_online(), wired_in_use())
}

/// What the network icon shows: the connection in use (see `link`).
pub(crate) fn net() -> Link {
    link(WIFI.get(), INET.get(), WIRED.get())
}

/// True when a physical non-Wi-Fi adapter carries the default route; a VPN must not override the Wi-Fi reading.
/// A cable in use still outranks connected Wi-Fi (#555).
fn wired_in_use() -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry2, IF_TYPE_IEEE80211, MIB_IF_ROW2};
    let mut idx = 0u32;
    // no route at all: keep the Wi-Fi reading rather than claim a cable
    if unsafe { GetBestInterface(0, &mut idx) } != 0 { return false; }
    let mut row = MIB_IF_ROW2 { InterfaceIndex: idx, ..Default::default() };
    unsafe { GetIfEntry2(&mut row) == 0 && wired_route(row.Type == IF_TYPE_IEEE80211, row.InterfaceAndOperStatusFlags._bitfield & 1 != 0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(n: u32, phys: &[(DOT11_RADIO_STATE, DOT11_RADIO_STATE)]) -> WLAN_RADIO_STATE {
        let mut st: WLAN_RADIO_STATE = unsafe { zeroed() };
        st.dwNumberOfPhys = n;
        for (i, &(soft, hard)) in phys.iter().enumerate() {
            st.PhyRadioState[i] = WLAN_PHY_RADIO_STATE {
                dwPhyIndex: i as u32,
                dot11SoftwareRadioState: soft,
                dot11HardwareRadioState: hard,
            };
        }
        st
    }

    #[test]
    fn phy_radio_on_requires_both_software_and_hardware_on_and_clamps_count() {
        assert!(!phy_radio_on(&state(0, &[])));
        assert!(phy_radio_on(&state(1, &[(dot11_radio_state_on, dot11_radio_state_on)])));
        assert!(!phy_radio_on(&state(1, &[(dot11_radio_state_off, dot11_radio_state_on)])));
        assert!(!phy_radio_on(&state(1, &[(dot11_radio_state_on, dot11_radio_state_off)])));
        assert!(!phy_radio_on(&state(1, &[(dot11_radio_state_off, dot11_radio_state_off)])));
        assert!(phy_radio_on(&state(2, &[(dot11_radio_state_off, dot11_radio_state_on), (dot11_radio_state_on, dot11_radio_state_on)])));
        assert!(phy_radio_on(&state(99, &[(dot11_radio_state_on, dot11_radio_state_on)])));
        assert!(!phy_radio_on(&state(u32::MAX, &[])));
    }
}

