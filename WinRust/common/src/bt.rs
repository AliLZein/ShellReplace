//! Which audio endpoint belongs to a paired Bluetooth device (the bar and Settings connect and disconnect them).

pub fn format_mac(addr: u64) -> String {
    format!("{addr:012X}")
}

pub fn matches_bt_endpoint(dev_id: &str, label: &str, mac: &str, name: &str) -> bool {
    (!mac.is_empty() && dev_id.to_ascii_uppercase().contains(mac)) || (!name.is_empty() && endpoint_name(label).eq_ignore_ascii_case(name))
}

/// The device name in an endpoint label: "Speakers (2- Buds FE Stereo)" is "Buds FE". The whole name is compared,
/// so that "Buds" does not also connect "Buds FE".
fn endpoint_name(label: &str) -> &str {
    let inner = label.split_once('(').and_then(|(_, r)| r.strip_suffix(')')).unwrap_or(label);
    let inner = match inner.split_once("- ") {
        Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => inner,
    };
    [" Hands-Free AG Audio", " Hands-Free", " Stereo"].iter().find_map(|s| inner.strip_suffix(s)).unwrap_or(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_matches_bt_endpoint_by_mac_or_name() {
        let mac = format_mac(0x0011_2233_AABB);
        assert_eq!(mac, "00112233AABB");
        let topo = r"{2}.\\?\BTHENUM#{0000111e-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002#7&1234&0&00112233aabb_C00000000#";
        assert!(matches_bt_endpoint(topo, "Renamed Headset", &mac, "Buds FE"));
        assert!(matches_bt_endpoint("other", "Speakers (Buds FE)", "FFEEDDCCBBAA", "Buds FE"));
        assert!(!matches_bt_endpoint("other", "Realtek Audio", &mac, "Buds FE"));
        assert!(matches_bt_endpoint("other", "Headset (2- Buds FE Hands-Free AG Audio)", "FFEEDDCCBBAA", "Buds FE"));
        assert!(!matches_bt_endpoint("other", "Speakers (Buds FE)", "FFEEDDCCBBAA", "Buds"));
    }
}
