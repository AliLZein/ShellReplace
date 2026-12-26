//! Approved-project index, deny list, GitHub URLs, and submission/issue body formatters.
use super::Manifest;
use std::fmt::Write as _;

/// One row of the approved-project index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub file: String,
    pub commit: String,
    pub sha256: String,
    pub name: String,
    pub category: String,
    pub author: String,
    pub repo: String,
}

/// Parse the index file. Lines starting with `#` or blank are skipped.
/// Format: `file | commit | sha256 | name | category | author`
pub fn parse_index(text: &str) -> Vec<IndexEntry> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        if parts.len() < 6 {
            continue;
        }
        out.push(IndexEntry {
            file: parts[0].to_string(),
            commit: parts[1].to_string(),
            sha256: parts[2].to_string(),
            name: parts[3].to_string(),
            category: parts[4].to_string(),
            author: parts[5].to_string(),
            repo: parts.get(6).copied().unwrap_or("").to_string(),
        });
    }
    out
}

/// Write the index file.
pub fn write_index(entries: &[IndexEntry]) -> String {
    let mut s = String::from("# file | commit | sha256 | name | category | author | repo\n");
    for e in entries {
        let _ = writeln!(
            s,
            "{} | {} | {} | {} | {} | {} | {}",
            e.file, e.commit, e.sha256, e.name, e.category, e.author, e.repo
        );
    }
    s
}

/// True when a manifest's download hash matches the pinned index entry and commit.
pub fn pin_matches(manifest: &Manifest, entry: &IndexEntry, commit: &str) -> bool {
    entry.commit == commit
        && entry.sha256.eq_ignore_ascii_case(&manifest.sha256)
        && entry.file == manifest.download.rsplit('/').next().unwrap_or(&manifest.download)
}

/// A blocked entry: a (commit, sha256) pair that must never be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub commit: String,
    pub sha256: String,
}

/// Parse a deny list. Lines: `commit sha256` or `commit | sha256`.
pub fn parse_deny_list(text: &str) -> Vec<Blocked> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (c, h) = if line.contains('|') {
            let p: Vec<&str> = line.split('|').map(str::trim).collect();
            if p.len() < 2 {
                continue;
            }
            (p[0], p[1])
        } else {
            let p: Vec<&str> = line.split_whitespace().collect();
            if p.len() < 2 {
                continue;
            }
            (p[0], p[1])
        };
        out.push(Blocked {
            commit: c.to_string(),
            sha256: h.to_string(),
        });
    }
    out
}

/// Fetch a deny list from a URL and parse it. None when it could not be fetched: nobody knows then what is blocked.
pub fn fetch_deny_list(url: &str) -> Option<Vec<Blocked>> {
    crate::mods::fetch(url).map(|text| parse_deny_list(&text))
}

/// True when the given commit/hash is on the deny list.
pub fn is_blocked(list: &[Blocked], commit: &str, sha256: &str) -> bool {
    list.iter()
        .any(|b| b.commit == commit && b.sha256.eq_ignore_ascii_case(sha256))
}

/// Build a pre-filled GitHub issue URL for submitting a project.
/// `repo` is like "owner/name". `kind` is "bug", "idea", "question" or "security".
pub fn issue_url(repo: &str, title: &str, body: &str) -> String {
    let mut s = format!("https://github.com/{repo}/issues/new?");
    let _ = write!(s, "title={}", url_encode(title));
    let _ = write!(s, "&body={}", url_encode(body));
    s
}

/// Build a pre-filled GitHub pull request URL for submitting a project.
pub fn compare_url(repo: &str, branch: &str) -> String {
    format!("https://github.com/{repo}/compare/main...{branch}?expand=1")
}

/// A small percent-encoder for query values (ASCII-safe).
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{:02X}", b);
            }
        }
    }
    out
}

/// URL of a GitHub Discussion for likes/comments on a project.
pub fn discussion_url(repo: &str, number: u32) -> String {
    format!("https://github.com/{repo}/discussions/{number}")
}

/// Open a URL in the default browser. Returns true on success.
pub fn open_in_browser(url: &str) -> bool {
    crate::launch::url(url)
}

/// Build the body for the issue tool: type, description, version info, optional logs.
pub fn issue_tool_body(kind: &str, description: &str, version: &str, win_build: u32, logs: Option<&str>) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "Type: {kind}");
    let _ = writeln!(s);
    let _ = writeln!(s, "{description}");
    let _ = writeln!(s);
    let _ = writeln!(s, "---");
    let _ = writeln!(s, "WinRust: {version}");
    let _ = writeln!(s, "Windows build: {win_build}");
    if let Some(l) = logs {
        if !l.trim().is_empty() {
            let _ = writeln!(s);
            let _ = writeln!(s, "<details><summary>Logs</summary>");
            let _ = writeln!(s, "```text");
            let _ = writeln!(s, "{l}");
            let _ = writeln!(s, "```");
            let _ = writeln!(s, "</details>");
        }
    }
    s
}

/// Security reports go to the private advisory page, not a public issue.
pub fn advisory_url(repo: &str) -> String {
    format!("https://github.com/{repo}/security/advisories/new")
}

/// Build the body text for a project submission issue.
pub fn submission_body(manifest: &Manifest, repo_link: &str) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "## Submission");
    let _ = writeln!(s, "Repository: {repo_link}");
    let _ = writeln!(s);
    let _ = writeln!(s, "### Manifest");
    let _ = writeln!(s, "```toml");
    let _ = writeln!(s, "name = \"{}\"", manifest.name);
    let _ = writeln!(s, "description = \"{}\"", manifest.description);
    let _ = writeln!(s, "category = \"{}\"", manifest.category);
    let _ = writeln!(s, "version = \"{}\"", manifest.version);
    let _ = writeln!(s, "download = \"{}\"", manifest.download);
    let _ = writeln!(s, "sha256 = \"{}\"", manifest.sha256);
    let _ = writeln!(s, "icon = \"{}\"", manifest.icon);
    if !manifest.screenshots.is_empty() {
        let _ = writeln!(s, "screenshots = {:?}", manifest.screenshots);
    }
    if let Some(v) = &manifest.video {
        let _ = writeln!(s, "video = \"{v}\"");
    }
    if !manifest.permissions.is_empty() {
        let _ = writeln!(s, "permissions = {:?}", manifest.permissions);
    }
    let _ = writeln!(s, "```");
    s
}

