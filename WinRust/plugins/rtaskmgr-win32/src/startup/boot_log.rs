use super::{Item, SERVICE, sources::{tag, xml_unescape}};

/// Из журнала Microsoft-Windows-Diagnostics-Performance (его ведёт сама Windows, читает только администратор).
#[derive(Default, Debug, PartialEq)]
pub struct BootLog {
    /// (дата, полная загрузка мс, основная фаза до рабочего стола мс), новые первыми
    pub boots: Vec<(String, u32, u32)>,
    /// (имя файла или службы в нижнем регистре, понятное имя, на сколько замедлил загрузку мс): по одному на имя, худшее
    pub slow: Vec<(String, String, u32)>,
}

fn data_field<'a>(ev: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("<Data Name='{name}'>");
    let rest = &ev[ev.find(&key)? + key.len()..];
    Some(&rest[..rest.find("</Data>")?])
}

pub fn parse_boot_log(xml: &str) -> BootLog {
    let mut log = BootLog::default();
    for ev in xml.split("<Event ").skip(1) {
        let id = tag(ev, "EventID").and_then(|s| s.trim().parse::<u32>().ok());
        let num = |n: &str| data_field(ev, n).and_then(|v| v.trim().parse::<u32>().ok());
        match id {
            Some(100) => {
                let date = ev.split("SystemTime='").nth(1).map(|s| s.chars().take(16).collect::<String>().replace('T', " ")).unwrap_or_default();
                if let Some(b) = num("BootTime") {
                    log.boots.push((date, b, num("MainPathBootTime").unwrap_or(0)));
                }
            }
            Some(101 | 103) => {
                let (Some(name), Some(deg)) = (data_field(ev, "Name"), num("DegradationTime")) else { continue };
                let name = xml_unescape(name).to_lowercase();
                let friendly = data_field(ev, "FriendlyName").map(xml_unescape).unwrap_or_default();
                match log.slow.iter_mut().find(|s| s.0 == name) {
                    Some(s) => s.2 = s.2.max(deg),
                    None => log.slow.push((name, friendly, deg)),
                }
            }
            _ => {}
        }
    }
    log.slow.sort_by(|a, b| b.2.cmp(&a.2));
    log
}

/// Читается один раз за запуск программы: записи меняются только с новой загрузкой Windows.
pub fn boot_log() -> &'static BootLog {
    static LOG: std::sync::OnceLock<BootLog> = std::sync::OnceLock::new();
    LOG.get_or_init(|| {
        let mut log = parse_boot_log(&events_xml("Microsoft-Windows-Diagnostics-Performance/Operational", "*[System[(EventID=100 or EventID=101 or EventID=103)]]", 200));
        for boot in &mut log.boots {
            if let Some(t) = local_time(&boot.0) { boot.0 = t; }
        }
        log
    })
}

/// "2026-07-22 20:22" of the event log, which is UTC, on this computer's clock.
fn local_time(utc: &str) -> Option<String> {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTime};
    let n: Vec<u16> = utc.split(['-', ' ', ':']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let &[y, m, d, h, min] = n.as_slice() else { return None };
    let from = SYSTEMTIME { wYear: y, wMonth: m, wDay: d, wHour: h, wMinute: min, ..Default::default() };
    let mut to = SYSTEMTIME::default();
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &from, &mut to) } != 0;
    ok.then(|| format!("{:04}-{:02}-{:02} {:02}:{:02}", to.wYear, to.wMonth, to.wDay, to.wHour, to.wMinute))
}

/// The newest `max` events of a channel as XML, one `<Event>` after another (what `wevtutil qe /f:xml /rd:true` prints).
pub(super) fn events_xml(channel: &str, query: &str, max: usize) -> String {
    use windows_sys::Win32::System::EventLog::*;
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut out = String::new();
    unsafe {
        let q = EvtQuery(0, w(channel).as_ptr(), w(query).as_ptr(), EvtQueryChannelPath | EvtQueryReverseDirection);
        if q == 0 {
            return out; // no such channel, or no right to read it
        }
        let mut buf: Vec<u16> = vec![0; 8192];
        let mut left = max;
        while left > 0 {
            let mut evs = [0isize; 32];
            let mut n = 0u32;
            if EvtNext(q, evs.len().min(left) as u32, evs.as_mut_ptr(), 2000, 0, &mut n) == 0 {
                break; // ERROR_NO_MORE_ITEMS
            }
            for &e in &evs[..n as usize] {
                let (mut used, mut props) = (0u32, 0u32);
                if EvtRender(0, e, EvtRenderEventXml, (buf.len() * 2) as u32, buf.as_mut_ptr().cast(), &mut used, &mut props) == 0 {
                    buf.resize(used as usize / 2 + 1, 0); // too small: grow once and render again
                    if EvtRender(0, e, EvtRenderEventXml, (buf.len() * 2) as u32, buf.as_mut_ptr().cast(), &mut used, &mut props) == 0 {
                        used = 0;
                    }
                }
                let len = (used as usize / 2).saturating_sub(1); // without the closing NUL
                out.push_str(&String::from_utf16_lossy(&buf[..len]));
                EvtClose(e);
            }
            left -= n as usize;
        }
        EvtClose(q);
    }
    out
}

/// Насколько элемент автозагрузки замедлил загрузку (по журналу), мс.
pub fn boot_impact(it: &Item, log: &BootLog) -> Option<u32> {
    let key = if it.source == SERVICE { it.name.to_lowercase() } else { it.exe_name()? };
    log.slow.iter().find(|s| s.0 == key).map(|s| s.2)
}
