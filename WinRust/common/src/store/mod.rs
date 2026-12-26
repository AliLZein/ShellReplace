//! The WinRust Store: manifests, the approved-project index, the deny list and submission helpers.
//!
//! WinRust keeps no project data. A project carries its own `winrust.toml`, media and downloads in its
//! repository; WinRust keeps only an index of approved projects and their file hashes.

mod index;
mod install;

pub use index::{
    Blocked, IndexEntry, advisory_url, compare_url, discussion_url, fetch_deny_list, is_blocked,
    issue_tool_body, issue_url, open_in_browser, parse_deny_list, parse_index, pin_matches,
    submission_body, url_encode, write_index,
};
pub use install::{
    author_url, download, download_file_name, extract_zip, fetch_manifest, fetch_manifest_text,
    install_dir, install_project, is_installed, remove_project, safe_project_name, sha256_hex,
    sha256_read,
};

/// The categories a project can belong to.
pub const CATEGORIES: &[&str] = &[
    "Apps",
    "Themes",
    "Wallpapers",
    "Mods",
    "Tools",
    "Games",
    "Fun",
    "Productivity",
];

/// A project's manifest, read from `winrust.toml` in its repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub description: String,
    pub category: String,
    pub version: String,
    pub download: String,
    pub sha256: String,
    pub icon: String,
    pub screenshots: Vec<String>,
    pub video: Option<String>,
    pub permissions: Vec<String>,
}

impl Manifest {
    /// Parse a `winrust.toml` text into a `Manifest`. Unknown keys are ignored.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut m = Manifest {
            name: String::new(),
            description: String::new(),
            category: String::new(),
            version: String::new(),
            download: String::new(),
            sha256: String::new(),
            icon: String::new(),
            screenshots: Vec::new(),
            video: None,
            permissions: Vec::new(),
        };
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // array values may span one line only in this simple format
            let Some((key, value)) = line.split_once('=') else {
                return Err(format!("bad line: {line}"));
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "name" => m.name = parse_string(value)?,
                "description" => m.description = parse_string(value)?,
                "category" => m.category = parse_string(value)?,
                "version" => m.version = parse_string(value)?,
                "download" => m.download = parse_string(value)?,
                "sha256" => m.sha256 = parse_string(value)?,
                "icon" => m.icon = parse_string(value)?,
                "video" => m.video = Some(parse_string(value)?),
                "screenshots" => m.screenshots = parse_array(value)?,
                "permissions" => m.permissions = parse_array(value)?,
                _ => {}
            }
        }
        Ok(m)
    }

    /// Check that the manifest has the required fields and sane values.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("name is required".into());
        }
        if self.name.chars().count() > 64 {
            return Err("name is too long".into());
        }
        if self.description.trim().is_empty() {
            return Err("description is required".into());
        }
        if self.description.chars().count() > 280 {
            return Err("description is too long".into());
        }
        if !CATEGORIES.iter().any(|c| c.eq_ignore_ascii_case(&self.category)) {
            return Err(format!("unknown category: {}", self.category));
        }
        if self.version.trim().is_empty() {
            return Err("version is required".into());
        }
        if !self.download.starts_with("https://") {
            return Err("download must be an https URL".into());
        }
        if self.sha256.len() != 64 || !self.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("sha256 must be 64 hex characters".into());
        }
        if self.icon.trim().is_empty() {
            return Err("icon is required".into());
        }
        for s in &self.screenshots {
            if s.trim().is_empty() {
                return Err("empty screenshot path".into());
            }
        }
        if let Some(v) = &self.video {
            if !v.starts_with("https://") {
                return Err("video must be an https URL".into());
            }
        }
        for p in &self.permissions {
            if p.trim().is_empty() {
                return Err("empty permission".into());
            }
        }
        Ok(())
    }
}

fn parse_string(value: &str) -> Result<String, String> {
    let v = value.trim();
    if !(v.starts_with('"') && v.ends_with('"') && v.len() >= 2) {
        return Err(format!("expected a quoted string, got: {v}"));
    }
    let inner = &v[1..v.len() - 1];
    Ok(unescape(inner))
}

fn parse_array(value: &str) -> Result<Vec<String>, String> {
    let v = value.trim();
    if !v.starts_with('[') || !v.ends_with(']') {
        return Err(format!("expected an array, got: {v}"));
    }
    let inner = v[1..v.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    // split on commas that are outside quotes
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    for ch in inner.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        if ch == '\\' {
            cur.push(ch);
            esc = true;
            continue;
        }
        if ch == '"' {
            in_str = !in_str;
            cur.push(ch);
            continue;
        }
        if ch == ',' && !in_str {
            let s = cur.trim();
            if !s.is_empty() {
                out.push(parse_string(s)?);
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let s = cur.trim();
    if !s.is_empty() {
        out.push(parse_string(s)?);
    }
    Ok(out)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
name = "Deskpet"
description = "A small cat that lives on your taskbar"
category = "Fun"
version = "1.2.0"
download = "https://github.com/user/deskpet/releases/download/v1.2.0/deskpet.zip"
sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
icon = "store/icon.png"
screenshots = ["store/1.png", "store/2.png"]
video = "https://youtu.be/abc"
permissions = ["network"]
"#;

    #[test]
    fn parse_manifest() {
        let m = Manifest::parse(SAMPLE).unwrap();
        assert_eq!(m.name, "Deskpet");
        assert_eq!(m.category, "Fun");
        assert_eq!(m.screenshots, vec!["store/1.png", "store/2.png"]);
        assert_eq!(m.permissions, vec!["network"]);
        assert_eq!(m.video.as_deref(), Some("https://youtu.be/abc"));
    }

    #[test]
    fn manifest_line_endings_match_ci() {
        let text = SAMPLE.trim();
        assert!(Manifest::parse(text).unwrap().validate().is_ok());
        assert!(Manifest::parse(&text.replace('\n', "\r\n")).unwrap().validate().is_ok());
        for invalid in [text.replace('\n', "\r"), text.replacen('\n', "\r", 1)] {
            assert!(Manifest::parse(&invalid).and_then(|m| m.validate()).is_err());
        }
        let value = Manifest::parse(&text.replace("small cat", "small\rcat")).unwrap();
        assert!(value.validate().is_ok());
        assert!(value.description.contains("small\rcat"));
    }

    #[test]
    fn validate_manifest() {
        let m = Manifest::parse(SAMPLE).unwrap();
        assert!(m.validate().is_ok());
        let mut bad = m.clone();
        bad.sha256 = "zzz".into();
        assert!(bad.validate().is_err());
        let mut bad2 = m.clone();
        bad2.category = "Nope".into();
        assert!(bad2.validate().is_err());
    }

    #[test]
    fn parse_index_roundtrip() {
        let idx = "deskpet.zip | abc123 | aaaa | Deskpet | Fun | user | user/deskpet\n";
        let v = parse_index(idx);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "Deskpet");
        assert_eq!(v[0].repo, "user/deskpet");
        let out = write_index(&v);
        assert!(out.contains("Deskpet"));
        assert!(out.contains("user/deskpet"));
    }

    #[test]
    fn parse_index_accepts_missing_repo() {
        let idx = "deskpet.zip | abc123 | aaaa | Deskpet | Fun | user\n";
        let v = parse_index(idx);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].repo, "");
    }

    #[test]
    fn deny_list() {
        let t = "abc123 aaaa\n";
        let l = parse_deny_list(t);
        assert!(is_blocked(&l, "abc123", "aaaa"));
        assert!(!is_blocked(&l, "abc123", "bbbb"));
    }

    #[test]
    fn url_encode_and_issue() {
        let u = issue_url("o/r", "hi there", "line1\nline2");
        assert!(u.starts_with("https://github.com/o/r/issues/new?"));
        assert!(u.contains("title=hi+there"));
    }

    #[test]
    fn issue_tool_body_includes_versions() {
        let b = issue_tool_body("Bug", "it broke", "0.8.8", 22000, Some("log line"));
        assert!(b.contains("Type: Bug"));
        assert!(b.contains("WinRust: 0.8.8"));
        assert!(b.contains("Windows build: 22000"));
        assert!(b.contains("log line"));
    }

    #[test]
    fn fetch_manifest_rejects_empty_inputs() {
        assert!(fetch_manifest("", "c1").is_none());
        assert!(fetch_manifest("user/repo", "").is_none());
    }

    #[test]
    fn advisory_url_is_private() {
        assert_eq!(advisory_url("o/r"), "https://github.com/o/r/security/advisories/new");
    }

    #[test]
    fn project_names_cannot_escape_the_store_folder() {
        for bad in ["", "   ", ".", "..", "...", ". .", ".. .", "App.", "NUL", "com1.x", "../evil", "a/b", "a\\b", "C:evil", "a:b", "a\0b"] {
            assert!(!safe_project_name(bad), "accepted {bad:?}");
            assert!(install_dir(bad).is_none(), "install_dir accepted {bad:?}");
            assert!(remove_project(bad).is_err(), "remove_project accepted {bad:?}");
        }
        for good in ["Deskpet", "my app", "app_v2", "app-2.0"] {
            assert!(safe_project_name(good), "rejected {good:?}");
            assert!(install_dir(good).is_some());
        }
    }

    #[test]
    fn download_file_name_strips_directories() {
        assert_eq!(download_file_name("https://host/app.zip"), "app.zip");
        assert_eq!(download_file_name("https://host/"), "app.bin");
        assert_eq!(download_file_name("https://host/.."), "app.bin");
        assert_eq!(download_file_name("https://host/dir/"), "app.bin");
        let n = download_file_name("https://host/..\\..\\evil.exe");
        assert!(!n.contains('/') && !n.contains('\\'), "kept a path separator: {n:?}");
    }

    #[test]
    fn pin_matches_works() {
        let m = Manifest::parse(SAMPLE).unwrap();
        let e = IndexEntry {
            file: "deskpet.zip".into(),
            commit: "c1".into(),
            sha256: m.sha256.clone(),
            name: m.name.clone(),
            category: m.category.clone(),
            author: "user".into(),
            repo: "user/deskpet".into(),
        };
        assert!(pin_matches(&m, &e, "c1"));
        assert!(!pin_matches(&m, &e, "c2"));
    }
}