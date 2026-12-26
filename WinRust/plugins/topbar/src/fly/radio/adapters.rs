//! Several Wi-Fi adapters at once (#1572): one list out of what each of them sees, and joining a network with a chosen one.

use super::*;
use windows_sys::core::GUID;

/// An adapter that sees a network and can still be told to join it.
#[derive(Clone)]
pub(in crate::fly) struct Way {
    pub g: GUID,
    pub name: String,            // empty with a single adapter: there is nothing to tell apart
    pub profile: Option<String>, // Windows keeps profiles per adapter: saved on one, the network can be new to the other
}

pub(in crate::fly) fn same_adapter(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// "Wi-Fi 2 · Realtek 8812BU Wireless LAN": the name Windows gives the connection, which stays readable in a short line
/// and tells two adapters of one model apart, then the model.
pub(super) fn adapter_name(g: &GUID) -> String {
    use windows_sys::Win32::NetworkManagement::IpHelper::{ConvertInterfaceGuidToLuid, GetIfEntry2, MIB_IF_ROW2};
    let mut row = MIB_IF_ROW2::default();
    unsafe {
        if ConvertInterfaceGuidToLuid(g, &mut row.InterfaceLuid) != 0 || GetIfEntry2(&mut row) != 0 {
            return format!("{:08X}", g.data1); // no name to be had: still tell it from the others
        }
    }
    [wstr(&row.Alias), wstr(&row.Description)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// The networks of all adapters (name, networks) as one list: an entry per network, of the adapter connected to it, else of
/// the one with the better signal. A network two adapters are connected to has an entry for each connection.
pub(super) fn merge(lists: Vec<(String, Vec<Net>)>) -> Vec<Net> {
    let (mut nets, mut ways): (Vec<Net>, Vec<(String, Way)>) = (vec![], vec![]);
    for (name, list) in lists {
        for mut n in list {
            if n.connected {
                n.adapter = name.clone();
            } else {
                ways.push((n.ssid.clone(), Way { g: n.g, name: name.clone(), profile: n.profile.clone() }));
            }
            match nets.iter_mut().find(|x| x.ssid == n.ssid && !(x.connected && n.connected)) {
                Some(x) => {
                    let saved = x.profile.clone().or(n.profile.clone());
                    if n.connected || (!x.connected && x.q < n.q) {
                        *x = n;
                    }
                    x.profile = x.profile.take().or(saved);
                }
                None => nets.push(n),
            }
        }
    }
    for n in &mut nets {
        n.ways = ways.iter().filter(|(ssid, _)| *ssid == n.ssid).map(|(_, w)| w.clone()).collect();
    }
    nets.sort_by_key(|n| (!n.connected, -n.q));
    nets
}

/// The row of a network now (the list reorders): its entry of adapter `g`, else any.
pub(in crate::fly) fn row_of(nets: &[Net], ssid: &str, g: &GUID) -> Option<usize> {
    nets.iter().position(|n| n.ssid == ssid && same_adapter(&n.g, g)).or_else(|| nets.iter().position(|n| n.ssid == ssid))
}

/// The menu's items from this code on are the network's `ways`.
pub(in crate::fly) const CTX_WAY: u8 = 10;

/// The menu's width: more when it names adapters.
pub(in crate::fly) fn ctx_w(items: &[(String, u8)]) -> i32 {
    if items.iter().any(|i| i.1 >= CTX_WAY) { CTX_WIDE } else { CTX_W }
}

/// Opens the menu of network `i` at (x, y), kept inside the panel.
pub(in crate::fly) unsafe fn open_ctx(i: usize, x: i32, y: i32) {
    let Some((ssid, g)) = NETS.with_borrow(|n| n.get(i).map(|n| (n.ssid.clone(), n.g))) else { return };
    let (pw, ph) = (sc(size(Kind::Wifi).0), sc(size(Kind::Wifi).1));
    let items = ctx_items(&ssid, &g);
    let mh = sc(12 + CTX_ROW * items.len() as i32);
    CTX.set(Some((ssid, g, x.min(pw - sc(ctx_w(&items)) - sc(8)).max(sc(8)), y.min(ph - mh - sc(8)).max(sc(8)), now_ms())));
}

/// Joins network `i` with the adapter `way` of its `ways`: at once when that adapter has it saved or it is open, else by
/// asking for the password.
pub(in crate::fly) unsafe fn join_with(i: usize, way: usize) {
    let found = NETS.with_borrow(|n| n.get(i).and_then(|n| Some((n.ways.get(way)?.clone(), n.auth, n.secure, n.ssid.clone()))));
    let Some((Way { g, profile, .. }, auth, secure, ssid)) = found else { return };
    if let Some(p) = profile {
        wifi_connect(&p, &g);
        start_connecting(&ssid, &g);
    } else if !secure {
        NETS.with_borrow(|l| wifi_join(&l[i], "", &g));
    } else if matches!(auth, 4 | 7 | 9) {
        PASS.set(Some((i, String::new(), g)));
    } else {
        open(&wide("ms-settings:network-wifi"));
        close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, q: i32, connected: bool, saved: bool, g: u128) -> Net {
        Net { ssid: ssid.into(), raw: ssid.as_bytes().to_vec(), q, secure: true, profile: saved.then(|| ssid.into()), connected, auth: 7, g: GUID::from_u128(g), adapter: String::new(), ways: vec![], conn: None }
    }

    const A: u128 = 0x1111_1111 << 96;
    const B: u128 = 0x2222_2222 << 96;

    fn rows(nets: &[Net]) -> Vec<(&str, u32, &str, Vec<u32>)> {
        nets.iter().map(|n| (n.ssid.as_str(), n.g.data1, n.adapter.as_str(), n.ways.iter().map(|w| w.g.data1).collect())).collect()
    }

    #[test]
    fn one_adapter_names_nothing_and_leaves_no_choice() {
        let nets = merge(vec![(String::new(), vec![net("home", 80, true, true, A), net("cafe", 30, false, false, A), net("work", 60, false, true, A)])]);
        assert_eq!(rows(&nets), [("home", 0x1111_1111, "", vec![]), ("work", 0x1111_1111, "", vec![0x1111_1111]), ("cafe", 0x1111_1111, "", vec![0x1111_1111])]);
    }

    #[test]
    fn two_adapters_show_both_connections_and_offer_both_for_the_rest() {
        let nets = merge(vec![
            ("one".into(), vec![net("home", 80, true, true, A), net("cafe", 30, false, true, A), net("work", 40, false, true, A)]),
            ("two".into(), vec![net("work", 90, true, true, B), net("home", 99, false, false, B), net("cafe", 50, false, false, B)]),
        ]);
        assert_eq!(rows(&nets), [("work", 0x2222_2222, "two", vec![0x1111_1111]), ("home", 0x1111_1111, "one", vec![0x2222_2222]), ("cafe", 0x2222_2222, "", vec![0x1111_1111, 0x2222_2222])]);
        // the stronger adapter has no profile for "cafe": the row still says it is saved, each way knows its own
        assert_eq!(nets[2].profile.as_deref(), Some("cafe"));
        assert_eq!(nets[2].ways.iter().map(|w| w.profile.is_some()).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn one_network_on_two_adapters_is_two_connections() {
        let nets = merge(vec![("one".into(), vec![net("home", 80, true, true, A)]), ("two".into(), vec![net("home", 70, true, true, B)]), ("three".into(), vec![net("home", 90, false, false, 3 << 96)])]);
        assert_eq!(rows(&nets), [("home", 0x1111_1111, "one", vec![3]), ("home", 0x2222_2222, "two", vec![3])]);
        assert_eq!(row_of(&nets, "home", &GUID::from_u128(B)), Some(1));
        assert_eq!(row_of(&nets, "home", &GUID::from_u128(7 << 96)), Some(0)); // that adapter is gone: the network is still found
        assert_eq!(row_of(&nets, "cafe", &GUID::from_u128(A)), None);
    }
}
