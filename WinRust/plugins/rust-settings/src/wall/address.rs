//! Which addresses may be opened: links, redirects, and the picture a web page names.

use crate::*;
use windows_sys::Win32::Networking::WinInet::*;

/// Whether an http(s) address is https, and its host. WinINet takes it apart, as it does to connect. A host that is not plain
/// ASCII is refused: WinINet drops or maps some characters when it connects ("127.0.0.<U+200B>1" is 127.0.0.1), so what was
/// checked would not be what is opened. Browsers copy international names in their ASCII form (xn--).
fn parts(url: &str) -> Option<(bool, String)> {
    let mut host = [0u16; 256];
    let mut c: URL_COMPONENTSW = unsafe { std::mem::zeroed() };
    c.dwStructSize = size_of::<URL_COMPONENTSW>() as u32;
    (c.lpszHostName, c.dwHostNameLength) = (host.as_mut_ptr(), host.len() as u32);
    if unsafe { InternetCrackUrlW(wide(url).as_ptr(), 0, 0, &mut c) } == 0 || ![INTERNET_SCHEME_HTTP, INTERNET_SCHEME_HTTPS].contains(&c.nScheme) {
        return None;
    }
    let host = String::from_utf16_lossy(host.get(..c.dwHostNameLength as usize)?).to_lowercase();
    (!host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || "-._:[]".contains(c))).then_some((c.nScheme == INTERNET_SCHEME_HTTPS, host))
}

/// The address to download for `s`; None when it is not an http(s) one. Unsplash and Pexels pictures lose their size
/// parameters: the original is fetched, not a small preview.
pub(super) fn picture_url(s: &str) -> Option<String> {
    let s = s.trim();
    if s.len() > 2048 || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (_, host) = parts(s)?;
    let original = ["images.unsplash.com", "images.pexels.com"].contains(&host.as_str());
    Some(if original { s.split(['?', '#']).next()? } else { s }.to_string())
}

/// This PC or the local network, as far as the address itself says: a public name that resolves to a local address is not
/// recognized.
fn is_local(host: &str) -> bool {
    if !host.is_ascii() {
        return true; // not known to be public, see `parts`
    }
    let host = host.trim_end_matches('.');
    if let Some(v6) = host.strip_prefix('[') {
        // only 2000::/3 is public
        return v6.trim_end_matches(']').parse::<std::net::Ipv6Addr>().map_or(true, |ip| ip.segments()[0] & 0xE000 != 0x2000);
    }
    let Some((_, last)) = host.rsplit_once('.') else { return true }; // "localhost", "nas", "2130706433"
    if last.starts_with(|c: char| c.is_ascii_digit()) {
        // no public name ends in a number; "127.1" and "0x7f.0.0.1" are addresses too
        return host.parse::<std::net::Ipv4Addr>().map_or(true, |ip| {
            let [a, b, ..] = ip.octets();
            a == 0 || a >= 224 || (a, b & 0xC0) == (100, 64) || ip.is_loopback() || ip.is_private() || ip.is_link_local()
        });
    }
    [".localhost", ".local", ".internal", ".lan", ".home.arpa"].iter().any(|s| host.ends_with(s))
}

/// Where a redirect or a page at `from` leads. None when it is not http(s), goes from https to http, or from a public address
/// to a local one.
pub(super) fn follow(from: &str, to: &str) -> Option<String> {
    let (mut buf, mut n) = ([0u16; 2100], 2100);
    if unsafe { InternetCombineUrlW(wide(from).as_ptr(), wide(to.trim()).as_ptr(), buf.as_mut_ptr(), &mut n, 0) } == 0 {
        return None;
    }
    let url = picture_url(&String::from_utf16_lossy(buf.get(..n as usize)?))?;
    let ((from_tls, from_host), (tls, host)) = (parts(from)?, parts(&url)?);
    ((tls || !from_tls) && (is_local(&from_host) || !is_local(&host))).then_some(url)
}

/// The picture the page at `base` names for link previews: `<meta property="og:image" content="...">`.
pub(super) fn og_image(html: &str, base: &str) -> Option<String> {
    let low = html.to_ascii_lowercase(); // keeps byte positions
    low.match_indices("<meta").find_map(|(at, tag)| {
        let attrs = attributes(&html[at + tag.len()..]);
        let get = |name: &str| attrs.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|a| a.1);
        let kind = get("property").or_else(|| get("name"))?.trim();
        if !["og:image", "og:image:url", "og:image:secure_url"].iter().any(|k| kind.eq_ignore_ascii_case(k)) {
            return None;
        }
        follow(base, &get("content").filter(|c| !c.trim().is_empty())?.replace("&amp;", "&").replace("&#38;", "&").replace("&#x26;", "&"))
    })
}

/// The attributes of a tag, up to its `>`: quoted (a `>` inside is part of the value), unquoted, or without a value.
fn attributes(mut s: &str) -> Vec<(&str, &str)> {
    let mut out = vec![];
    loop {
        s = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        let (name, rest) = s.split_at(s.find(|c: char| c.is_ascii_whitespace() || "=/>".contains(c)).unwrap_or(s.len()));
        let rest = rest.trim_ascii_start();
        let Some(value) = rest.strip_prefix('=').map(str::trim_ascii_start) else {
            if name.is_empty() {
                return out; // the end of the tag
            }
            out.push((name, ""));
            s = rest;
            continue;
        };
        let quoted = ['"', '\''].into_iter().find_map(|q| value.strip_prefix(q).map(|v| v.split_once(q)));
        let (value, rest) = match quoted {
            Some(Some(v)) => v,
            Some(None) => return out, // the page was cut inside a value
            None => value.split_at(value.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(value.len())),
        };
        out.push((name, value));
        s = rest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_are_downloaded_and_previews_become_originals() {
        assert_eq!(picture_url(" https://example.com/a.jpg "), Some("https://example.com/a.jpg".into()));
        assert_eq!(picture_url("https://images.unsplash.com/photo-1?ixlib=rb-4.0.3&w=1200&q=80").as_deref(), Some("https://images.unsplash.com/photo-1"));
        assert_eq!(picture_url("https://images.pexels.com/photos/4/p.jpeg?auto=compress&w=1260").as_deref(), Some("https://images.pexels.com/photos/4/p.jpeg"));
        assert_eq!(picture_url("https://example.com/a.jpg?w=10").as_deref(), Some("https://example.com/a.jpg?w=10")); // other sites keep theirs
        for other in ["file:///C:/x.jpg", "ftp://example.com/a.jpg", "http://127.0.0.\u{200B}1/a.jpg", "https://b\u{FC}cher.example/a.jpg", r"C:\x.jpg", "https://", "two words", ""] {
            assert_eq!(picture_url(other), None, "{other}");
        }
    }

    #[test]
    fn local_addresses_are_recognized() {
        for host in ["localhost", "localhost.", "nas", "2130706433", "127.0.0.1", "127.1", "0x7f.0.0.1", "0177.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "255.255.255.255", "[::1]", "[fe80::1]", "[fd00::1]", "[::ffff:127.0.0.1]", "router.lan", "nas.local", "127.0.0.\u{200B}1", "127.0.0.\u{2060}1", "127.0.0.\u{FE0F}1", "192.168.1.\u{200B}1", "nas.l\u{200B}an"] {
            assert!(is_local(host), "{host}");
        }
        for host in ["example.com", "1.example.com", "images.unsplash.com", "8.8.8.8", "172.32.0.1", "100.128.0.1", "[2606:4700::1111]"] {
            assert!(!is_local(host), "{host}");
        }
    }

    #[test]
    fn a_redirect_stays_on_the_web_and_does_not_lose_https() {
        let from = "https://example.com/a/page?x=1";
        assert_eq!(follow(from, "/p.jpg").as_deref(), Some("https://example.com/p.jpg"));
        assert_eq!(follow(from, "../p.jpg?b=2").as_deref(), Some("https://example.com/p.jpg?b=2"));
        assert_eq!(follow(from, "//cdn.example.com/p.jpg").as_deref(), Some("https://cdn.example.com/p.jpg"));
        for to in ["http://example.com/p.jpg", "file:///C:/x.jpg", "ftp://example.com/x", "https://localhost/x", "https://127.0.0.1/x", "https://me@192.168.1.1/x", "https://example.com@10.0.0.1/x", r"https://example.com\@10.0.0.1/x", "https://[::1]/x", "https://127.0.0.\u{200B}1/x", "https://127.0.0.\u{2060}1/x", "https://127.0.0.\u{FE0F}1/x", "https://127.0.0.%E2%80%8B1/x", "https://192.168.1.\u{200B}1/x", "//nas.l\u{200B}an/x"] {
            let got = follow(from, to);
            assert!(got.as_deref().is_none_or(|u| parts(u) == Some((true, "example.com".into()))), "{to} -> {got:?}");
        }
        assert_eq!(follow("http://example.com/", "http://example.org/p.jpg").as_deref(), Some("http://example.org/p.jpg"));
        assert_eq!(follow("http://nas.local/a", "/p.jpg").as_deref(), Some("http://nas.local/p.jpg")); // copied by the user
    }

    #[test]
    fn a_page_names_its_preview_picture() {
        let og = |html: &str| og_image(html, "https://x.io/a/page");
        let want = Some("https://x.io/i.png?a=1&b=2".to_string());
        for html in [
            r#"<head><meta name="x" content="y"><meta property="og:image" content="https://x.io/i.png?a=1&amp;b=2"></head>"#,
            "<META CONTENT = 'https://x.io/i.png?a=1&b=2' PROPERTY = 'OG:image' />",
            "<meta property=og:image content=https://x.io/i.png?a=1&b=2>",
            r#"<meta data-t="a > b" itemscope property="og:image" content="/i.png?a=1&amp;b=2">"#,
            r#"<meta property="og:image" content=""><meta name="og:image" content="//x.io/i.png?a=1&amp;b=2">"#,
        ] {
            assert_eq!(og(html), want, "{html}");
        }
        for html in ["<p>no picture</p>", r#"<meta property="og:image">"#, r#"<meta property="og:image" content="https://x"#, r#"<meta property="og:image" content="http://192.168.1.1/x.png">"#, "<meta property=og:image content=https://192.168.1.\u{200B}1/x.png>", "<meta", "<meta =", "<meta ==>"] {
            assert_eq!(og(html), None, "{html}");
        }
    }
}
