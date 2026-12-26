//! The archives are made here, byte by byte, or by Windows' own tar.exe.
use super::*;
use crate::zipx::crc32;
use std::{fs, os::windows::process::CommandExt, process::Command};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rx-tar-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn run(archive: &Path, out: &Path) -> Result<(), String> {
    extract(archive, out, &Progress::new(String::new()))
}

/// Every file under `d`, as "a/b.txt".
fn files(d: &Path) -> Vec<String> {
    let mut v = vec![];
    walk(d, PathBuf::new(), &mut v).unwrap();
    let mut v: Vec<_> = v.into_iter().filter(|e| e.2.is_some()).map(|e| e.1.to_string_lossy().replace('\\', "/")).collect();
    v.sort();
    v
}

/// An old-style TAR: (name, type, link target, data). '0' file, '1' hard link, '2' symbolic link, '5' folder.
fn tar(items: &[(&[u8], u8, &[u8], &[u8])]) -> Vec<u8> {
    let mut t = vec![];
    for &(name, kind, link, data) in items {
        let mut h = [0u8; 512];
        let mut put = |at: usize, s: &[u8]| h[at..at + s.len()].copy_from_slice(s);
        put(0, name);
        put(100, b"0000644\0");
        put(124, format!("{:011o}\0", data.len()).as_bytes());
        put(136, format!("{:011o}\0", 1_000_000_000).as_bytes());
        put(148, b"        ");
        put(156, &[kind]);
        put(157, link);
        put(257, b"ustar  \0");
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        t.extend(h);
        t.extend(data);
        t.resize(t.len().next_multiple_of(512), 0);
    }
    t.resize(t.len() + 1024, 0);
    t
}

fn vint(mut n: usize) -> Vec<u8> {
    let mut v = vec![];
    while n > 0x7F { v.push(n as u8 | 0x80); n >>= 7; }
    v.push(n as u8);
    v
}

/// RAR 5 with stored files.
fn rar5(items: &[(&str, &[u8])]) -> Vec<u8> {
    let block = |parts: &[&[u8]]| {
        let body = parts.concat();
        let body = [vint(body.len()), body].concat();
        [&crc32(0, &body).to_le_bytes()[..], &body].concat()
    };
    let mut r = [&b"Rar!\x1a\x07\x01\0"[..], &block(&[&[1, 0, 0]])].concat();
    for (name, data) in items {
        let len = vint(data.len());
        r.extend(block(&[&[2, 2], &len, &[4], &len, &[0x20], &crc32(0, data).to_le_bytes(), &[0, 0], &vint(name.len()), name.as_bytes()]));
        r.extend(*data);
    }
    r.extend(block(&[&[5, 0, 0]]));
    r
}

/// RAR 4 with stored files.
fn rar4(items: &[(&str, &[u8])]) -> Vec<u8> {
    let block = |kind: u8, flags: u16, body: &[u8]| {
        let b = [&[kind][..], &flags.to_le_bytes(), &(7 + body.len() as u16).to_le_bytes(), body].concat();
        [&(crc32(0, &b) as u16).to_le_bytes()[..], &b].concat()
    };
    let mut r = [&b"Rar!\x1a\x07\0"[..], &block(0x73, 0, &[0; 6])].concat();
    for (name, data) in items {
        let len = (data.len() as u32).to_le_bytes();
        let time = 0x5A21_0000u32.to_le_bytes();
        let name = name.replace('/', "\\");
        r.extend(block(0x74, 0x8000, &[&len[..], &len, &[2], &crc32(0, data).to_le_bytes(), &time, &[20, 0x30], &(name.len() as u16).to_le_bytes(), &0x20u32.to_le_bytes(), name.as_bytes()].concat()));
        r.extend(*data);
    }
    r.extend(block(0x7B, 0x4000, &[]));
    r
}

#[test]
fn endings_and_folder_names() {
    for (name, want) in [("a.tar", Some("a")), ("a.TAR.GZ", Some("a")), ("v1.2.tar.xz", Some("v1.2")), ("a.tgz", Some("a")), ("ü.rar", Some("ü")), ("a.gz", None), ("a.zip", None), (".tar", None), ("tar", None)] {
        assert_eq!(stem(Path::new(name)).as_deref(), want, "{name}");
        assert_eq!(is_archive(Path::new(name)), want.is_some() || name == "a.zip", "{name}");
    }
}

#[test]
fn unpacks_what_windows_tar_packs() {
    let d = dir("packed");
    fs::create_dir_all(d.join("src/sub")).unwrap();
    fs::write(d.join("src/one.txt"), "one").unwrap();
    fs::write(d.join("src/sub/two.bin"), vec![7u8; 700_000]).unwrap();
    fs::write(d.join("src/empty"), "").unwrap();
    for (ending, how) in [("tar", "-cf"), ("tar.gz", "-czf"), ("tgz", "-czf"), ("tar.bz2", "-cjf"), ("tar.xz", "-cJf"), ("tar.zst", "--zstd")] {
        let name = format!("t.{ending}");
        let mut c = Command::new(PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\tar.exe"));
        c.creation_flags(0x0800_0000).current_dir(&d).arg(how);
        if how == "--zstd" { c.arg("-cf"); }
        if !c.args([&name, "src"]).output().unwrap().status.success() {
            assert!(!ending.contains('z') || ending.len() > 6, "tar.exe could not make {name}");
            continue; // an older Windows packs fewer kinds
        }
        let out = d.join(format!("out-{ending}"));
        run(&d.join(&name), &out).unwrap();
        assert_eq!(files(&out), ["src/empty", "src/one.txt", "src/sub/two.bin"], "{name}");
        assert_eq!(fs::read(out.join("src/sub/two.bin")).unwrap(), vec![7u8; 700_000], "{name}");
    }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn unpacks_rar_4_and_5() {
    let d = dir("rar");
    let big = vec![9u8; 300_000];
    fs::write(d.join("four.rar"), rar4(&[("a/one.txt", b"one"), ("a/b/two.bin", &big)])).unwrap();
    fs::write(d.join("five.rar"), rar5(&[("a/one.txt", b"one"), ("a/b/two.bin", &big), ("日本語/файл.txt", b"x")])).unwrap();
    run(&d.join("four.rar"), &d.join("four")).unwrap();
    run(&d.join("five.rar"), &d.join("five")).unwrap();
    assert_eq!(files(&d.join("four")), ["a/b/two.bin", "a/one.txt"]);
    assert_eq!(files(&d.join("five")), ["a/b/two.bin", "a/one.txt", "日本語/файл.txt"]);
    for v in ["four", "five"] { assert_eq!(fs::read(d.join(v).join("a/b/two.bin")).unwrap(), big); }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn names_times_and_hard_links() {
    let d = dir("names");
    let long: &[u8] = "日本語/файл é.txt".as_bytes();
    fs::write(d.join("u.tar"), tar(&[(long, b'0', b"", b"x"), (b"12:30?.log", b'0', b"", b"y"), (b"aux", b'0', b"", b"z"), (b"again.txt", b'1', long, b"")])).unwrap();
    run(&d.join("u.tar"), &d.join("u")).unwrap();
    assert_eq!(files(&d.join("u")), ["12_30_.log", "_aux", "again.txt", "日本語/файл é.txt"]);
    assert_eq!(fs::read(d.join("u/again.txt")).unwrap(), b"x");
    let time = fs::metadata(d.join("u/日本語/файл é.txt")).unwrap().modified().unwrap();
    assert_eq!(time.duration_since(UNIX_EPOCH).unwrap().as_secs(), 1_000_000_000);
    // not UTF-8: read again in the system's code page, with nothing left of the first try
    fs::write(d.join("l.tar"), tar(&[(b"first.txt", b'0', b"", b"x"), (b"caf\xE9 1.txt", b'0', b"", b"x")])).unwrap();
    run(&d.join("l.tar"), &d.join("l")).unwrap();
    let got = files(&d.join("l"));
    assert!(got.len() == 2 && got.contains(&"first.txt".to_string()) && got.iter().any(|n| n.starts_with("caf")), "{got:?}");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn nothing_lands_outside_the_folder() {
    let d = dir("hostile");
    let out = d.join("in/out");
    for (i, name) in ["../evil.txt", "ok/../../evil.txt", "..\\evil.txt"].iter().enumerate() {
        let a = d.join(format!("{i}.tar"));
        fs::write(&a, tar(&[(name.as_bytes(), b'0', b"", b"x")])).unwrap();
        assert!(run(&a, &out).is_err(), "{name}");
        fs::write(&a, rar5(&[(name, b"x")])).unwrap();
        assert!(run(&a, &out).is_err(), "{name}");
    }
    let to = d.join("evil").to_string_lossy().replace('\\', "/");
    fs::write(d.join("abs.tar"), tar(&[(format!("{to}/a.txt").as_bytes(), b'0', b"", b"x"), (b"/b.txt", b'0', b"", b"x")])).unwrap();
    run(&d.join("abs.tar"), &out).unwrap();
    fs::write(d.join("link.tar"), tar(&[(b"way", b'2', b"../../evil", b""), (b"way/c.txt", b'0', b"", b"x")])).unwrap();
    assert!(run(&d.join("link.tar"), &out).unwrap_err().contains('1'), "the user is told about the link");
    assert!(out.join("way/c.txt").is_file() && out.join("b.txt").is_file());
    assert!(files(&d).iter().all(|f| f.starts_with("in/out/") || f.ends_with(".tar")), "{:?}", files(&d));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn broken_archives_and_cancel() {
    let d = dir("broken");
    fs::write(d.join("text.rar"), "not an archive ".repeat(50)).unwrap();
    assert!(run(&d.join("text.rar"), &d.join("a")).is_err());
    let whole = rar5(&[("two.bin", &[9u8; 300_000])]);
    fs::write(d.join("half.rar"), &whole[..100_000]).unwrap();
    assert!(run(&d.join("half.rar"), &d.join("b")).is_err());
    let cut = tar(&[(b"two.bin", b'0', b"", &[9u8; 300_000])]);
    fs::write(d.join("half.tar"), &cut[..100_000]).unwrap();
    assert!(run(&d.join("half.tar"), &d.join("c")).is_err());
    fs::write(d.join("good.rar"), whole).unwrap();
    let p = Progress::new(String::new());
    extract(&d.join("good.rar"), &d.join("d"), &p).unwrap();
    assert!(p.bytes.load(Relaxed) > 300_000 && p.bytes.load(Relaxed) <= p.total_bytes.load(Relaxed));
    p.cancel.store(true, Relaxed);
    assert_eq!(extract(&d.join("good.rar"), &d.join("e"), &p).unwrap_err(), "cancelled");
    let _ = fs::remove_dir_all(&d);
}
