use super::*;
use crate::libraries::{Imported, read_folder};
use flate2::{Compression, write::DeflateEncoder};
use std::{fs, path::PathBuf};

/// One archive entry. Tests change fields to build unusual or hostile archives.
pub(crate) struct Item {
    name: Vec<u8>,
    data: Vec<u8>,
    flags: u16,
    method: u16,
    pub(crate) mode: u32,
    host: u8,
    size: Option<u32>,
    crc: Option<u32>,
}

pub(crate) fn item(name: &str, data: impl AsRef<[u8]>) -> Item {
    Item {
        name: name.into(),
        data: data.as_ref().into(),
        flags: 0,
        method: 8,
        mode: 0o100644,
        host: 3,
        size: None,
        crc: None,
    }
}

pub(crate) fn archive(items: &[Item], comment: &str) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    let half = |n: usize| (n as u16).to_le_bytes();
    for i in items {
        let packed = if i.method == 8 {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(&i.data).unwrap();
            encoder.finish().unwrap()
        } else {
            i.data.clone()
        };
        let mut crc = Crc::new();
        crc.update(&i.data);
        // Version, flags, method, time, date, CRC, sizes and name length, shared by both headers.
        let mut common = vec![20, 0];
        common.extend(i.flags.to_le_bytes());
        common.extend(i.method.to_le_bytes());
        common.extend([0; 4]);
        common.extend(i.crc.unwrap_or(crc.sum()).to_le_bytes());
        common.extend((packed.len() as u32).to_le_bytes());
        common.extend(i.size.unwrap_or(i.data.len() as u32).to_le_bytes());
        common.extend(half(i.name.len()));
        let at = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(half(4)); // An extra field only the local header has.
        out.extend(&i.name);
        out.extend([0; 4]);
        out.extend(packed);
        directory.extend(b"PK\x01\x02");
        directory.extend([20, i.host]);
        directory.extend(&common);
        directory.extend([0; 8]);
        directory.extend((i.mode << 16).to_le_bytes());
        directory.extend(at.to_le_bytes());
        directory.extend(&i.name);
    }
    let at = out.len() as u32;
    out.extend(&directory);
    out.extend(b"PK\x05\x06");
    out.extend([0; 4]);
    out.extend(half(items.len()));
    out.extend(half(items.len()));
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(half(comment.len()));
    out.extend(comment.as_bytes());
    out
}

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("siflux-zip-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn read(&self, bytes: &[u8], force: bool) -> Result<Reading> {
        let path = self.0.join("Servo-1.2.2.zip");
        fs::write(&path, bytes).unwrap();
        read_zip(&path, force)
    }
    fn items(&self, items: &[Item]) -> Result<Reading> {
        self.read(&archive(items, ""), true)
    }
    fn error(&self, items: &[Item]) -> String {
        self.items(items).expect_err("archive accepted").to_string()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ready(reading: Result<Reading>) -> Imported {
    match reading.unwrap() {
        Reading::Ready(imported) => imported,
        Reading::Confirm(questions) => panic!("unexpected questions {questions:?}"),
    }
}

fn paths(imported: &Imported) -> Vec<&str> {
    imported.library.files().unwrap().keys().map(String::as_str).collect()
}

#[test]
fn wrapped_archive_matches_its_folder() {
    let temp = Temp::new("wrapped");
    let files: &[(&str, &[u8])] = &[
        ("library.properties", b"name=Servo\nversion=1.2.2\n"),
        ("src/Servo.h", b"#pragma once\r\n"),
        ("src/avr/Servo.cpp", b"#include \"../Servo.h\"\n"),
        ("examples/Sweep/Sweep.ino", b"void setup(){}\nvoid loop(){}\n"),
        ("logo.png", &[0, 159]),
        ("extras/big/lib.a", b"x"),
        (".github/ci.yml", b"x"),
    ];
    let mut items = vec![item("Servo-master/", ""), item("Servo-master/src/", "")];
    for (path, data) in files {
        items.push(item(&format!("Servo-master/{path}"), data));
        let on_disk = temp.0.join("Servo-master").join(path);
        fs::create_dir_all(on_disk.parent().unwrap()).unwrap();
        fs::write(on_disk, data).unwrap();
    }
    items[3].method = 0;
    items.push(item("__MACOSX/Servo-master/src/._Servo.h", "x"));
    let zip = ready(temp.read(&archive(&items, "0123456789abcdef0123456789abcdef01234567"), false));
    assert_eq!(zip.library.label(), "Servo 1.2.2");
    assert_eq!(zip.skipped, 1, "the image");
    assert_eq!(
        paths(&zip),
        ["examples/Sweep/Sweep.ino", "library.properties", "src/Servo.h", "src/avr/Servo.cpp"]
    );
    let folder = ready(read_folder(&temp.0.join("Servo-master"), false));
    assert_eq!(zip.library, folder.library, "same files, same digest");
    assert_eq!(zip.skipped, folder.skipped);
}

#[test]
fn names_come_from_the_archive_layout() {
    let temp = Temp::new("names");
    let flat = ready(temp.items(&[item("Servo.h", ""), item("util/x.h", "")]));
    assert_eq!((flat.library.name.as_str(), paths(&flat)), ("Servo-1.2.2", vec!["Servo.h", "util/x.h"]));
    let wrapped = ready(temp.items(&[item("Tiny/Tiny.h", "")]));
    assert_eq!(wrapped.library.name, "Tiny");
    let mut windows = item("Tiny\\src\\Tiny.h", "");
    windows.host = 0;
    assert_eq!(paths(&ready(temp.items(&[windows]))), ["src/Tiny.h"]);
    for items in [
        vec![],
        vec![item("notes.txt", "")],
        vec![item("a/b/x.h", "")],
        vec![item("A/a.h", ""), item("B/b.h", "")],
    ] {
        assert!(temp.error(&items).contains("No library found"));
    }
}

#[test]
fn unusual_content_asks_once() {
    let temp = Temp::new("asks");
    let bytes = archive(
        &[
            item("src/latin1.h", [b'/', b'/', 0xa9, b'\n']),
            item("src/leak.cpp", "#include \"/etc/passwd\"\n"),
            item("src/fonts.c", "x".repeat(engine::LARGE_FILE + 1)),
        ],
        "",
    );
    let Reading::Confirm(questions) = temp.read(&bytes, false).unwrap() else { panic!("no questions") };
    let questions = questions.into_iter().map(|f| f.what).collect::<Vec<_>>().join("\n");
    for part in ["src/latin1.h is not UTF-8", "src/leak.cpp: includes the absolute path", "src/fonts.c is 4.0 MB"]
    {
        assert!(questions.contains(part), "{questions}");
    }
    let forced = ready(temp.read(&bytes, true));
    assert_eq!(forced.library.files().unwrap()["src/latin1.h"].as_str(), "//©\n");
    assert_eq!(forced.warnings.len(), 1);
}

#[test]
fn hostile_entries_are_refused_even_when_forced() {
    let temp = Temp::new("hostile");
    let with = |change: &dyn Fn(&mut Item)| {
        let mut bad = item("src/bad.h", "int a;\n".repeat(50));
        change(&mut bad);
        temp.error(&[item("src/ok.h", ""), bad])
    };
    for name in ["../x.h", "src/../../x.h", "/etc/x.h", "src//x.h", "./x.h", "docs/../../x.png"] {
        assert!(with(&|i| i.name = name.into()).contains("Unsafe path"), "{name}");
    }
    assert!(with(&|i| i.name = "src/ok.h".into()).contains("listed twice"));
    assert!(with(&|i| i.name = "src/OK.h".into()).contains("letter case"));
    assert!(with(&|i| i.name = b"src/a\\b.h".to_vec()).contains("Unsupported file name"));
    assert!(with(&|i| i.name = "src/lib.a".into()).contains("precompiled"));
    assert!(with(&|i| i.mode = 0o120777).contains("links"));
    assert!(with(&|i| i.flags = 1).contains("password-protected"));
    assert!(with(&|i| i.method = 14).contains("compression method"));
    assert!(with(&|i| i.crc = Some(1)).contains("src/bad.h: damaged"));
    assert!(with(&|i| i.size = Some(3)).contains("damaged"), "more data than stated");
    assert!(with(&|i| i.size = Some(4000)).contains("damaged"), "less data than stated");
    assert!(with(&|i| i.size = Some(MAX_SNAPSHOT as u32)).contains("damaged"));
    assert!(with(&|i| i.size = Some(MAX_SNAPSHOT as u32 + 1)).contains("more than 512 MB"));
    // Entries that are left out are never read, so their contents do not matter.
    let mut image = item("logo.png", "x");
    (image.flags, image.size, image.mode) = (1, Some(u32::MAX - 1), 0o120777);
    let mut latin = item("", "x");
    latin.name = b"src/\xe9.h".to_vec();
    assert_eq!(ready(temp.items(&[item("a.h", ""), image, latin])).skipped, 2);
}

#[test]
fn damaged_archives_never_panic() {
    let temp = Temp::new("damaged");
    let good = archive(&[item("Servo/library.properties", "name=Servo\n"), item("Servo/a.h", "int a;\n")], "");
    ready(temp.read(&good, false));
    for bytes in [&b""[..], b"PK", b"not an archive at all, just some text"] {
        assert!(temp.read(bytes, true).unwrap_err().to_string().contains("not a .zip file"));
    }
    for len in 0..good.len() {
        assert!(temp.read(&good[..len], true).is_err(), "cut at {len}");
    }
    for at in 0..good.len() {
        for value in [0, 0xff, good[at] ^ 1] {
            let mut bad = good.clone();
            bad[at] = value;
            let _ = temp.read(&bad, true);
        }
    }
    let end = good.len() - END;
    let mut zip64 = good.clone();
    zip64[end + 16..end + 20].fill(0xff);
    assert!(temp.read(&zip64, true).unwrap_err().to_string().contains("ZIP64"));
    let mut split = good.clone();
    split[end + 4] = 1;
    assert!(temp.read(&split, true).unwrap_err().to_string().contains("split"));

    let link = temp.0.join("link.zip");
    crate::tests::symlink(temp.0.join("Servo-1.2.2.zip"), &link).unwrap();
    assert!(read_zip(&link, true).is_err(), "links are never followed");
    assert!(read_zip(&temp.0, true).unwrap_err().to_string().contains("Not a regular file"));
    assert!(read_zip(&temp.0.join("missing.zip"), true).is_err());
}
