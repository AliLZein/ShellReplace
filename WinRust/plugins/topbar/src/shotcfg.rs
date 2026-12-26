//! topbar: the screenshot settings that are text (topbar-shot.txt), the file name template, the capture hotkey and the
//! upload's command line. No window and no network here, so all of it is tested on the host.

/// `%APPDATA%\topbar-shot.txt`: `key = value` lines, `#` comments.
#[derive(Default, Clone, PartialEq, Debug)]
pub(crate) struct Cfg {
    pub folder: String, // empty: Pictures\Screenshots
    pub name: String,
    pub url: String,
    pub method: String,
    pub body: String,
    pub file_field: String,
    pub fields: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub template: String, // the json / xml body
    pub link: String,     // where the picture's address is in a JSON answer ("attachments.0.url"); empty: the whole answer
}

pub(crate) const DEFAULT_NAME: &str = "Screenshot %Y-%m-%d %H-%M-%S";

pub(crate) fn parse(text: &str) -> Cfg {
    let mut c = Cfg::default();
    for line in text.lines().map(|l| l.trim_start_matches('\u{feff}').trim()).filter(|l| !l.starts_with('#')) {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim().to_string());
        match k {
            "folder" => c.folder = v,
            "name" => c.name = v,
            "url" => c.url = v,
            "method" => c.method = v.to_ascii_uppercase(),
            "body" => c.body = v.to_ascii_lowercase(),
            "file_field" => c.file_field = v,
            "template" => c.template = v,
            "link" => c.link = v,
            _ => {
                if let Some(k) = k.strip_prefix("field.") {
                    c.fields.push((k.to_string(), v));
                } else if let Some(k) = k.strip_prefix("header.") {
                    c.headers.push((k.to_string(), v));
                }
            }
        }
    }
    c
}

/// The settings file's text when its bytes say for certain what it is: UTF-16 with a byte order mark, or UTF-8.
/// Only this may be written back: a guessed text can differ from what the user typed.
pub(crate) fn exact(bytes: &[u8]) -> Option<String> {
    let units = |b: &[u8], unit: fn([u8; 2]) -> u16| {
        let text = String::from_utf16(&b.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect::<Vec<_>>()).ok();
        text.filter(|_| b.chunks_exact(2).remainder().is_empty())
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => units(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => units(rest, u16::from_be_bytes),
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

/// The settings file's text for reading: `exact`, or else the system's ANSI code page, which `ansi` decodes.
pub(crate) fn decode(bytes: &[u8], ansi: impl FnOnce(&[u8]) -> String) -> String {
    exact(bytes).unwrap_or_else(|| ansi(bytes))
}

/// The text with `key = value` in place of the key's line (or added at the end).
pub(crate) fn with_line(text: &str, key: &str, value: &str) -> String {
    let new = format!("{key} = {value}");
    let mut done = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let hit = !done && l.trim_start_matches('\u{feff}').split_once('=').is_some_and(|(k, _)| k.trim() == key);
            done |= hit;
            if hit { new.clone() } else { l.to_string() }
        })
        .collect();
    if !done {
        out.push(new);
    }
    out.join("\r\n") + "\r\n"
}

/// The file name (no extension) of the template: %Y %m %d %H %M %S, %window (the program in front), %% a percent sign.
/// `t`: year, month, day, hour, minute, second. Characters a file name cannot hold become `_`.
pub(crate) fn file_name(template: &str, t: [u16; 6], window: &str) -> String {
    let template = if template.is_empty() { DEFAULT_NAME } else { template };
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('%') {
        out += &rest[..at];
        rest = &rest[at + 1..];
        if let Some(r) = rest.strip_prefix("window") {
            out += window;
            rest = r;
            continue;
        }
        let Some(c) = rest.chars().next() else {
            out.push('%');
            break;
        };
        rest = &rest[c.len_utf8()..];
        match "YmdHMS".find(c) {
            Some(0) => out += &format!("{:04}", t[0]),
            Some(i) => out += &format!("{:02}", t[i]),
            None if c == '%' => out.push('%'),
            None => out.extend(['%', c]),
        }
    }
    out += rest;
    let out: String = out.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).take(150).collect();
    let out = out.trim().trim_end_matches('.').to_string(); // Windows drops these, and ".." must not remain
    if out.is_empty() { "Screenshot".to_string() } else { out }
}

/// The picture Edit opens: the saved file (`saved` is "" when none was kept), else the copy in the temp folder.
pub(crate) fn edit_file(saved: Option<String>, temp: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    saved.filter(|p| !p.is_empty()).map(Into::into).or(temp)
}

// ---------- the hotkey ----------

pub(crate) const CTRL: u32 = 0x100;
pub(crate) const SHIFT: u32 = 0x200;
pub(crate) const ALT: u32 = 0x400;
pub(crate) const WIN: u32 = 0x800;
pub(crate) const PRTSC: u32 = 0x2C;

/// Converts `shotcfg`'s packed `vk | modifiers` (0: default `PrtSc`) into a `Shortcut`.
pub(crate) fn to_shortcut(set: u32) -> crate::i18n::shortcuts::Shortcut {
    use crate::i18n::shortcuts::{Action, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, Shortcut};
    if set == 0 {
        return Action::BarScreenshot.default();
    }
    let mut mods = 0;
    if set & CTRL != 0 { mods |= MOD_CONTROL; }
    if set & SHIFT != 0 { mods |= MOD_SHIFT; }
    if set & ALT != 0 { mods |= MOD_ALT; }
    if set & WIN != 0 { mods |= MOD_WIN; }
    Shortcut::new(mods, set & 0xFF)
}

/// What a key press captures with the hotkey `set` (vk | modifiers, 0: PrtSc): None, not ours; Some(false), the screen;
/// Some(true), the active window (Alt on top of the hotkey).
#[cfg(test)]
pub(crate) fn hotkey(set: u32, vk: u32, mods: u32) -> Option<bool> {
    let set = if set == 0 { PRTSC } else { set };
    if vk != set & 0xFF {
        return None;
    }
    let want = set & !0xFF;
    if mods == want {
        return Some(false);
    }
    (mods == want | ALT).then_some(true)
}

#[cfg(test)]
pub(crate) fn key_label(set: u32) -> String {
    let set = if set == 0 { PRTSC } else { set };
    let mut s = String::new();
    for (bit, name) in [(WIN, "Win+"), (CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+")] {
        if set & bit != 0 {
            s += name;
        }
    }
    s + &match set & 0xFF {
        PRTSC => "PrtSc".to_string(),
        0x91 => "ScrollLock".to_string(),
        0x13 => "Pause".to_string(),
        0x2D => "Insert".to_string(),
        v @ 0x70..=0x87 => format!("F{}", v - 0x6F),
        v @ (0x30..=0x39 | 0x41..=0x5A) => char::from(v as u8).to_string(),
        v => format!("0x{v:02X}"),
    }
}

/// A key the user may not take alone: it types or moves, and the bar would swallow it everywhere.
pub(crate) fn hotkey_allowed(set: u32) -> bool {
    let vk = set & 0xFF;
    set & (CTRL | ALT | WIN) != 0 || matches!(vk, PRTSC | 0x13 | 0x91 | 0x70..=0x87)
}

// ---------- after the capture ----------

/// What `save_bitmap` hands back: the file's path ("": none wanted) when anything worked. Err: a file was wanted and not
/// written; it holds whether the picture is on the clipboard all the same.
pub(crate) fn outcome(file_wanted: bool, saved: String, clip: bool, sent: bool) -> Result<Option<String>, bool> {
    if file_wanted && saved.is_empty() {
        return Err(clip);
    }
    Ok((!saved.is_empty() || clip || sent).then_some(saved))
}

// ---------- upload ----------

fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The arguments of curl.exe for this upload and what goes to its standard input. The bar runs elevated and the settings
/// file is the user's to write, so nothing from it may make curl read a local file or speak anything but HTTP(S).
pub(crate) fn upload(c: &Cfg, name: &str, mime: &str, picture: &[u8]) -> Result<(Vec<String>, Vec<u8>), &'static str> {
    let method = if c.method.is_empty() { "POST" } else { &c.method };
    if !["GET", "POST", "PUT", "PATCH"].contains(&method) {
        return Err("method");
    }
    let url = c.url.replace("%name", &name.replace('%', "%25").replace(' ', "%20").replace('#', "%23").replace('?', "%3F").replace('&', "%26"));
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("url");
    }
    // -q first: no .curlrc from the user's profile
    let mut a: Vec<String> = ["-q", "-sS", "--fail-with-body", "--max-time", "60", "--proto", "=http,https", "--globoff", "-X", method].map(String::from).to_vec();
    let header = |a: &mut Vec<String>, k: &str, v: &str| {
        if !k.starts_with('@') {
            a.extend(["-H".to_string(), format!("{k}: {v}")]);
        }
    };
    for (k, v) in &c.headers {
        header(&mut a, k, v);
    }
    let body = if c.body.is_empty() { "multipart" } else { &c.body };
    let fill = |v: &str| if v.contains("%base64") { v.replace("%base64", &base64(picture)).replace("%name", name) } else { v.replace("%name", name) };
    let mut stdin = Vec::new();
    match body {
        _ if method == "GET" => {}
        "multipart" => {
            for (k, v) in &c.fields {
                a.extend(["--form-string".to_string(), format!("{k}={}", v.replace("%name", name))]);
            }
            let field = if c.file_field.is_empty() { "file" } else { &c.file_field };
            if field.contains(['=', ';']) {
                return Err("file_field");
            }
            let safe = name.replace(['"', ';', ','], "_");
            a.extend(["-F".to_string(), format!("{field}=@-;filename=\"{safe}\";type={mime}")]);
            stdin = picture.to_vec();
        }
        "form" | "json" | "xml" | "binary" => {
            let kind = match body {
                "form" => "application/x-www-form-urlencoded",
                "json" => "application/json",
                "xml" => "application/xml",
                _ => mime,
            };
            if !c.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
                header(&mut a, "Content-Type", kind);
            }
            stdin = match body {
                "binary" => picture.to_vec(),
                "form" => c.fields.iter().map(|(k, v)| format!("{}={}", percent(k), percent(&fill(v)))).collect::<Vec<_>>().join("&").into_bytes(),
                _ => fill(&c.template).into_bytes(),
            };
            a.extend(["--data-binary".to_string(), "@-".to_string()]);
        }
        _ => return Err("body"),
    }
    a.extend(["--url".to_string(), url]);
    Ok((a, stdin))
}

fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: [u16; 6] = [2026, 12, 17, 15, 51, 0];

    #[test]
    fn names() {
        assert_eq!(file_name("%Y-%m-%d_%H-%M-%S_%window", T, "Discord"), "2026-12-17_15-51-00_Discord");
        assert_eq!(file_name("", T, "x"), "Screenshot 2026-12-17 15-51-00");
        assert_eq!(file_name(r"..\..\a:b %q %% %", T, ""), ".._.._a_b %q % %");
        assert_eq!(file_name("..", T, ""), "Screenshot");
        assert_eq!(file_name("%window", T, "a/b"), "a_b");
    }

    #[test]
    fn edit_opens_a_temp_copy_when_no_file_is_saved() {
        let temp = || Some(std::path::PathBuf::from(r"C:\t\snip.png"));
        assert_eq!(edit_file(Some(r"C:\s\a.png".into()), None), Some(r"C:\s\a.png".into()));
        assert_eq!(edit_file(Some(String::new()), temp()), temp()); // "To a file" is off: clipboard only
        assert_eq!(edit_file(None, temp()), temp()); // the clipboard was busy as well
        assert_eq!(edit_file(Some(String::new()), None), None); // the temp copy could not be written
    }

    #[test]
    fn config_round_trip() {
        let text = "\u{feff}# c\nname = %window\nmethod=put\nfield.reqtype = fileupload\nheader.X = a=b\n";
        let c = parse(text);
        assert_eq!((c.name.as_str(), c.method.as_str()), ("%window", "PUT"));
        assert_eq!(c.fields, [("reqtype".into(), "fileupload".into())]);
        assert_eq!(c.headers, [("X".into(), "a=b".into())]);
        assert_eq!(parse(&with_line(text, "name", "n")).name, "n");
        assert_eq!(parse(&with_line(text, "folder", r"D:\s")).folder, r"D:\s");
    }

    #[test]
    fn settings_saved_as_utf16_or_ansi_are_read() {
        let text = "folder = D:\\Снимки\nurl = https://x.test\n";
        let utf16 = |unit: fn(u16) -> [u8; 2]| "\u{feff}".encode_utf16().chain(text.encode_utf16()).flat_map(unit).collect::<Vec<u8>>();
        let latin1 = |b: &[u8]| b.iter().map(|&b| b as char).collect::<String>(); // stands for the ANSI code page
        for bytes in [text.into(), format!("\u{feff}{text}").into_bytes(), utf16(u16::to_le_bytes), utf16(u16::to_be_bytes)] {
            assert_eq!(parse(&decode(&bytes, latin1)), parse(text), "{:?}", &bytes[..4]);
        }
        let c = parse(&decode(b"folder = D:\\Espa\xf1a\nurl = https://x.test\n", latin1));
        assert_eq!((c.folder.as_str(), c.url.as_str()), ("D:\\España", "https://x.test"));
    }

    #[test]
    fn settings_not_read_exactly_are_not_written_back() {
        let ansi = b"name = Caf\xe9\nurl = https://x.test\n";
        assert_eq!(parse(&decode(ansi, |b| String::from_utf8_lossy(b).into())).url, "https://x.test"); // read all the same
        assert_eq!(exact(ansi), None);
        assert_eq!(exact("name = Снимок\n# é\n".as_bytes()).as_deref(), Some("name = Снимок\n# é\n"));
        assert_eq!(exact(&["name = Снимок\n# ".as_bytes(), b"\xe9\n"].concat()), None); // UTF-8 but for one byte
        assert_eq!(exact(b"\xff\xfea\0=\0b\0").as_deref(), Some("a=b"));
        assert_eq!(exact(b"\xff\xfea\0=\0\x00\xd8"), None); // half a surrogate pair
        assert_eq!(exact(b"\xff\xfea\0=\0b"), None); // half a character
    }

    #[test]
    fn hotkeys() {
        assert_eq!(hotkey(0, PRTSC, 0), Some(false));
        assert_eq!(hotkey(0, PRTSC, ALT), Some(true)); // Alt+PrtSc: the window only
        assert_eq!(hotkey(0, PRTSC, WIN), None);
        assert_eq!(hotkey(CTRL | 0x41, 0x41, CTRL), Some(false));
        assert_eq!(hotkey(CTRL | 0x41, 0x41, CTRL | ALT), Some(true));
        assert_eq!(hotkey(CTRL | 0x41, 0x41, 0), None);
        assert_eq!(key_label(CTRL | SHIFT | 0x34), "Ctrl+Shift+4");
        assert!(hotkey_allowed(0x7B) && hotkey_allowed(CTRL | 0x41));
        assert!(!hotkey_allowed(0x41) && !hotkey_allowed(SHIFT | 0x41));
    }

    #[test]
    fn a_file_that_was_not_written_is_not_a_screenshot_taken() {
        let s = String::from;
        // file wanted, its path, on the clipboard, uploading
        assert_eq!(outcome(true, s(""), true, false), Err(true));
        assert_eq!(outcome(true, s(""), false, false), Err(false));
        assert_eq!(outcome(true, s(r"C:\s\a.png"), true, false), Ok(Some(s(r"C:\s\a.png"))));
        assert_eq!(outcome(false, s(""), true, false), Ok(Some(s("")))); // "To a file" is off
        assert_eq!(outcome(false, s(""), false, true), Ok(Some(s(""))));
        assert_eq!(outcome(false, s(""), false, false), Ok(None));
    }

    #[test]
    fn uploads() {
        assert_eq!(base64(b"Ma"), "TWE=");
        let c = parse("url = https://x.test/u?n=%name\nfile_field = fileToUpload\nfield.userhash = @C:\\secret");
        let (a, stdin) = upload(&c, "a b.png", "image/png", b"PNG").unwrap();
        assert!(a.windows(2).any(|w| w == ["--form-string", "userhash=@C:\\secret"])); // never read as a file
        assert!(a.contains(&"fileToUpload=@-;filename=\"a b.png\";type=image/png".to_string()));
        assert!(a.contains(&"https://x.test/u?n=a%20b.png".to_string()));
        assert_eq!(stdin, b"PNG");
        assert!(upload(&parse("url = file:///c:/x"), "a", "image/png", b"").is_err());
        assert!(upload(&parse("url = https://x.test\nmethod = DELETE"), "a", "image/png", b"").is_err());
        let j = parse("url = https://x.test\nbody = json\ntemplate = {\"i\":\"%base64\"}\nheader.@f = x");
        let (a, stdin) = upload(&j, "a", "image/png", b"Ma").unwrap();
        assert_eq!(stdin, b"{\"i\":\"TWE=\"}");
        assert!(!a.iter().any(|x| x.starts_with("@f")));
    }
}
