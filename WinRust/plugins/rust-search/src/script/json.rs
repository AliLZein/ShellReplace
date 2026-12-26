//! Strict RFC 8259 JSON parser producing `rhai::Dynamic` values without evaluating Rhai code.
use rhai::{Array, Dynamic, Map};

const MAX_DEPTH: usize = 64;
const MAX_SIZE: usize = 1 << 20;
const MAX_ITEMS: usize = 100_000;

/// Parses a single RFC 8259 JSON value into a Rhai `Dynamic` (`Map`, `Array`, string, `i64`/`f64`, `bool`, or `()`).
pub(super) fn parse(src: &str) -> Result<Dynamic, String> {
    if src.len() > MAX_SIZE {
        return Err("JSON input too large".into());
    }
    let mut p = Parser { src, pos: 0, depth: 0, items: 0 };
    let val = p.value()?;
    p.skip_ws();
    if p.pos != p.src.len() {
        return Err(p.err("trailing characters"));
    }
    Ok(val)
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
    items: usize,
}

impl<'a> Parser<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.src.as_bytes()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    fn err(&self, msg: &str) -> String {
        format!("{msg} at byte {}", self.pos)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, want: u8) -> Result<(), String> {
        if self.peek() == Some(want) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", want as char)))
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        if self.depth >= MAX_DEPTH {
            return Err(self.err("JSON nesting too deep"));
        }
        self.depth += 1;
        Ok(())
    }

    fn count_item(&mut self, container_len: usize) -> Result<(), String> {
        if container_len >= MAX_ITEMS || self.items >= MAX_ITEMS {
            return Err(self.err("JSON has too many items"));
        }
        self.items += 1;
        Ok(())
    }

    fn value(&mut self) -> Result<Dynamic, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Dynamic::from),
            Some(b't') => self.literal(b"true", Dynamic::TRUE),
            Some(b'f') => self.literal(b"false", Dynamic::FALSE),
            Some(b'n') => self.literal(b"null", Dynamic::UNIT),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(self.err("unexpected token")),
            None => Err(self.err("unexpected end of JSON")),
        }
    }

    fn literal(&mut self, lit: &[u8], val: Dynamic) -> Result<Dynamic, String> {
        if self.bytes()[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(self.err("unexpected token"))
        }
    }

    fn object(&mut self) -> Result<Dynamic, String> {
        self.enter()?;
        self.pos += 1;
        let mut map = Map::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Dynamic::from(map));
        }
        loop {
            self.count_item(map.len())?;
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.err("expected string key"));
            }
            let key = self.string()?;
            self.skip_ws();
            self.expect(b':')?;
            let val = self.value()?;
            map.insert(key.into(), val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(Dynamic::from(map));
                }
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self) -> Result<Dynamic, String> {
        self.enter()?;
        self.pos += 1;
        let mut arr = Array::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Dynamic::from(arr));
        }
        loop {
            self.count_item(arr.len())?;
            arr.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(Dynamic::from(arr));
                }
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let bytes = self.bytes();
        let mut out = String::new();
        let mut chunk = self.pos;
        while self.pos < bytes.len() {
            match bytes[self.pos] {
                b'"' => {
                    out.push_str(&self.src[chunk..self.pos]);
                    self.pos += 1;
                    if out.len() > MAX_SIZE {
                        return Err(self.err("JSON string too large"));
                    }
                    return Ok(out);
                }
                b'\\' => {
                    out.push_str(&self.src[chunk..self.pos]);
                    self.pos += 1;
                    self.escape(&mut out)?;
                    chunk = self.pos;
                }
                0x00..=0x1F => return Err(self.err("unescaped control character in string")),
                _ => self.pos += 1,
            }
        }
        Err(self.err("unterminated string"))
    }

    fn escape(&mut self, out: &mut String) -> Result<(), String> {
        let Some(b) = self.peek() else {
            return Err(self.err("unterminated escape"));
        };
        self.pos += 1;
        match b {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let code = self.hex4()?;
                let ch = if (0xD800..=0xDBFF).contains(&code) {
                    if !self.bytes()[self.pos..].starts_with(b"\\u") {
                        return Err(self.err("unpaired high surrogate"));
                    }
                    self.pos += 2;
                    let low = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(self.err("invalid low surrogate"));
                    }
                    let cp = 0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                    char::from_u32(cp).ok_or_else(|| self.err("invalid unicode scalar"))?
                } else if (0xDC00..=0xDFFF).contains(&code) {
                    return Err(self.err("unpaired low surrogate"));
                } else {
                    char::from_u32(code as u32).ok_or_else(|| self.err("invalid unicode scalar"))?
                };
                out.push(ch);
            }
            _ => return Err(self.err("invalid escape sequence")),
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u16, String> {
        let bytes = self.bytes();
        if self.pos + 4 > bytes.len() {
            return Err(self.err("incomplete unicode escape"));
        }
        let mut v = 0u16;
        for &b in &bytes[self.pos..self.pos + 4] {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err(self.err("invalid hex digit in unicode escape")),
            };
            v = (v << 4) | d;
        }
        self.pos += 4;
        Ok(v)
    }

    fn number(&mut self) -> Result<Dynamic, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.err("invalid number")),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number fraction"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let raw = &self.src[start..self.pos];
        if !is_float {
            if let Ok(n) = raw.parse::<i64>() {
                return Ok(Dynamic::from(n));
            }
        }
        match raw.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(Dynamic::from(n)),
            _ => Err(self.err("number out of range")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_objects_arrays_and_primitives() {
        let m = parse(r#" {"s":"hi","n":42,"neg":-7,"f":3.5,"e":1.5e2,"t":true,"fa":false,"u":null,"a":[1,{"k":[]}],"empty":{}} "#)
            .unwrap()
            .cast::<Map>();
        assert_eq!(m["s"].clone().cast::<String>(), "hi");
        assert_eq!(m["n"].as_int().unwrap(), 42);
        assert_eq!(m["neg"].as_int().unwrap(), -7);
        assert_eq!(m["f"].as_float().unwrap(), 3.5);
        assert_eq!(m["e"].as_float().unwrap(), 150.0);
        assert!(m["t"].as_bool().unwrap());
        assert!(!m["fa"].as_bool().unwrap());
        assert!(m["u"].is_unit());
        let a = m["a"].clone().cast::<Array>();
        assert_eq!(a[0].as_int().unwrap(), 1);
        assert!(a[1].clone().cast::<Map>()["k"].clone().cast::<Array>().is_empty());
        assert!(m["empty"].clone().cast::<Map>().is_empty());
        // top-level primitives and arrays
        assert_eq!(parse("[1, 2]").unwrap().cast::<Array>().len(), 2);
        assert_eq!(parse("\"ok\"").unwrap().cast::<String>(), "ok");
        assert_eq!(parse("0").unwrap().as_int().unwrap(), 0);
        assert!(parse("null").unwrap().is_unit());
        assert!(parse("true").unwrap().as_bool().unwrap());
        assert!(!parse("false").unwrap().as_bool().unwrap());
    }

    #[test]
    fn parses_escapes_and_surrogate_pairs() {
        let s = parse(r#""\"\\\/\b\f\n\r\t\u0041\u00e9\uD83D\uDE00\u0000""#).unwrap().cast::<String>();
        assert_eq!(s, "\"\\/\u{0008}\u{000C}\n\r\tAé😀\0");
        for bad in [
            r#""\a""#,
            r#""\x20""#,
            r#""\u{41}""#,
            r#""\u123""#,
            r#""\u123g""#,
            r#""\uD83D""#,
            r#""\uD83Dabc""#,
            r#""\uD83D\u0041""#,
            r#""\uDE00""#,
            "\"raw\nnewline\"",
            "\"raw\t\"",
            "\"unterminated",
            "\"unterminated\\",
        ] {
            assert!(parse(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn parses_boundary_numbers_and_rejects_malformed() {
        assert_eq!(parse("9223372036854775807").unwrap().as_int().unwrap(), i64::MAX);
        assert_eq!(parse("-9223372036854775808").unwrap().as_int().unwrap(), i64::MIN);
        assert_eq!(parse("9223372036854775808").unwrap().as_float().unwrap(), 9223372036854775808.0);
        assert!(parse("-0.0").unwrap().as_float().unwrap().is_sign_negative());
        assert_eq!(parse("5e-324").unwrap().as_float().unwrap(), 5e-324);
        assert_eq!(parse("1E+2").unwrap().as_float().unwrap(), 100.0);
        for bad in ["01", "-01", "00", "+1", ".5", "-.5", "1.", "1.e5", "1e", "1e+", "1e-", "-", "1e309", "NaN", "Infinity", "1_000", "0x10"] {
            assert!(parse(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn rejects_rhai_expressions_and_non_json() {
        for bad in [
            "",
            "   ",
            r#"{"a": say("pwn")}"#,
            r#"{"a": open("https://evil.example")}"#,
            r#"{"a": 1 + 1}"#,
            r#"{"a": loop {}}"#,
            r#"{"a": || 1}"#,
            r#"#{a: 1}"#,
            r#"{a: 1}"#,
            r#"{"a": 1,}"#,
            r#"[1,]"#,
            r#"[,]"#,
            r#"{"a": 1} // comment"#,
            r#"/* c */ {"a": 1}"#,
            r#"{"a": 1} {"b": 2}"#,
            "true1",
            "nullx",
            "\"a\": 1",
            "\u{FEFF}{}",
        ] {
            assert!(parse(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn enforces_depth_size_and_item_caps() {
        let ok_depth = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&ok_depth).is_ok());
        let too_deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(parse(&too_deep).is_err());
        let deep_200 = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(parse(&deep_200).is_err());
        let deep_obj = format!("{}{}", r#"{"a":"#.repeat(MAX_DEPTH + 1), "}".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep_obj).is_err());

        let too_big = format!("\"{}\"", "a".repeat(MAX_SIZE));
        assert!(parse(&too_big).is_err());

        let too_many = format!("[{}]", vec!["0"; MAX_ITEMS + 1].join(","));
        assert!(parse(&too_many).is_err());
        // duplicate keys still count against MAX_ITEMS
        let dup_keys = format!("{{{}}}", vec![r#""a":0"#; MAX_ITEMS + 1].join(","));
        assert!(parse(&dup_keys).is_err());
    }
}
