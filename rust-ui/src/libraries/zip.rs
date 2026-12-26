//! Reads one library from a `.zip` archive in memory. Nothing is unpacked to
//! disk. The central directory is authoritative, every entry's name is checked
//! before any data is read, and sizes and CRCs must match.
use super::{Reading, SKIP_DIRS, Walk, finish};
use crate::Result;
use embedded_lab::{
    desktop::MAX_SNAPSHOT,
    library::{self as engine, Kind},
    platform,
};
use flate2::{Crc, bufread::DeflateDecoder};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufReader, Read, Write},
    path::Path,
};

const END: usize = 22;
const HEADER: usize = 46;
const LOCAL: usize = 30;
const DAMAGED: &str = "The archive is damaged or not a .zip file.";
/// Only helps with libraries.
pub const UNPACK: &str = "Unpack it and add the folder instead.";

pub struct Entry {
    pub name: String,
    raw: Vec<u8>,
    encrypted: bool,
    /// A link, device or other entry that is not a plain file.
    special: bool,
    /// A link, whose data is its target.
    pub link: bool,
    /// Whether the archive says that it can be started.
    pub program: bool,
    method: u16,
    crc: u32,
    packed: u64,
    size: u64,
    at: u64,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Archive bytes by position: an open file, or a download held in memory.
pub trait Archive {
    fn size(&self) -> std::io::Result<u64>;
    fn read_at(&self, buf: &mut [u8], at: u64) -> std::io::Result<usize>;
}

impl Archive for File {
    fn size(&self) -> std::io::Result<u64> {
        Ok(self.metadata()?.len())
    }
    fn read_at(&self, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
        platform::read_at(self, buf, at)
    }
}

impl Archive for Vec<u8> {
    fn size(&self) -> std::io::Result<u64> {
        Ok(self.len() as u64)
    }
    fn read_at(&self, mut buf: &mut [u8], at: u64) -> std::io::Result<usize> {
        let from = usize::try_from(at).unwrap_or(usize::MAX).min(self.len());
        buf.write(&self[from..])
    }
}

/// Archive bytes from `at` on, as a stream.
struct Section<'a, A> {
    file: &'a A,
    at: u64,
}

fn exact(file: &impl Archive, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    Section { file, at }.read_exact(buf)
}

impl<A: Archive> Read for Section<'_, A> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read_at(buf, self.at)?;
        self.at += n as u64;
        Ok(n)
    }
}

/// The central directory: every entry's name, sizes and position, in archive order.
pub fn entries(file: &impl Archive) -> Result<Vec<Entry>> {
    let len = file.size()?;
    // The end record is last, followed only by a comment of up to 64 KiB.
    let mut tail = vec![0; len.min((END + usize::from(u16::MAX)) as u64) as usize];
    let from = len - tail.len() as u64;
    exact(file, &mut tail, from)?;
    let end = (0..(tail.len() + 1).saturating_sub(END))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06") && i + END + usize::from(u16_at(&tail, i + 20)) == tail.len()
        })
        .ok_or(DAMAGED)?;
    let (count, bytes, start) = (u16_at(&tail, end + 10), u32_at(&tail, end + 12), u32_at(&tail, end + 16));
    if count == u16::MAX || bytes == u32::MAX || start == u32::MAX {
        return Err(format!("ZIP64 archives are not supported. {UNPACK}").into());
    }
    if u32_at(&tail, end + 4) != 0 || u16_at(&tail, end + 8) != count {
        return Err(format!("Archives split into parts are not supported. {UNPACK}").into());
    }
    let end = from + end as u64;
    if u64::from(start) + u64::from(bytes) > end {
        return Err(DAMAGED.into());
    }
    // Bounded by the file's own length.
    let mut directory = vec![0; bytes as usize];
    exact(file, &mut directory, start.into())?;
    let mut rest = directory.as_slice();
    let mut out = Vec::new();
    for _ in 0..count {
        if rest.len() < HEADER || !rest.starts_with(b"PK\x01\x02") {
            return Err(DAMAGED.into());
        }
        let [name, extra, comment] = [28, 30, 32].map(|at| usize::from(u16_at(rest, at)));
        let next = HEADER + name + extra + comment;
        if rest.len() < next {
            return Err(DAMAGED.into());
        }
        let raw = rest[HEADER..HEADER + name].to_vec();
        let mut name = String::from_utf8_lossy(&raw).into_owned();
        // Some old Windows tools write backslashes, which the format does not allow.
        if rest[5] == 0 && !name.contains('/') {
            name = name.replace('\\', "/");
        }
        let rights = u32_at(rest, 38) >> 16;
        let mode = rights & 0o170000;
        out.push(Entry {
            name,
            raw,
            encrypted: u16_at(rest, 8) & 1 != 0,
            special: !matches!(mode, 0 | 0o100000 | 0o040000),
            link: mode == 0o120000,
            program: mode == 0o100000 && rights & 0o100 != 0,
            method: u16_at(rest, 10),
            crc: u32_at(rest, 16),
            packed: u32_at(rest, 20).into(),
            size: u32_at(rest, 24).into(),
            at: u32_at(rest, 42).into(),
        });
        rest = &rest[next..];
    }
    Ok(out)
}

pub fn read_entry(file: &impl Archive, entry: &Entry) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    copy_entry(file, entry, &mut bytes)?;
    Ok(bytes)
}

/// Writes what an entry has, piece by piece. It is only good if this succeeds.
pub fn copy_entry(file: &impl Archive, entry: &Entry, out: &mut dyn Write) -> Result<()> {
    let fail = |why: &str| -> Box<dyn std::error::Error> { format!("{}: {why}", entry.name).into() };
    let damaged = || fail("damaged in the archive");
    if entry.encrypted {
        return Err(fail(&format!("password-protected archives are not supported. {UNPACK}")));
    }
    let mut local = vec![0; LOCAL + entry.raw.len()];
    exact(file, &mut local, entry.at).map_err(|_| damaged())?;
    if !local.starts_with(b"PK\x03\x04")
        || usize::from(u16_at(&local, 26)) != entry.raw.len()
        || local[LOCAL..] != entry.raw
    {
        return Err(damaged());
    }
    let at = entry.at + local.len() as u64 + u64::from(u16_at(&local, 28));
    let packed = Section { file, at }.take(entry.packed);
    let data: &mut dyn Read = match entry.method {
        0 => &mut { packed },
        8 => &mut DeflateDecoder::new(BufReader::new(packed)),
        _ => return Err(fail(&format!("this compression method is not supported. {UNPACK}"))),
    };
    // One byte past the stated size is enough to notice an entry that lies about it.
    let mut data = data.take(entry.size + 1);
    let (mut crc, mut size, mut block) = (Crc::new(), 0, vec![0; 1 << 16]);
    loop {
        let n = data.read(&mut block).map_err(|_| damaged())?;
        if n == 0 {
            break;
        }
        crc.update(&block[..n]);
        size += n as u64;
        out.write_all(&block[..n])?;
    }
    if size != entry.size || crc.sum() != entry.crc {
        return Err(damaged());
    }
    Ok(())
}

fn hidden(path: &str) -> bool {
    path.split('/').any(|c| c.starts_with('.'))
}

/// Paths under `prefix` that make it a library, as for folders.
fn looks_like_library(entries: &[Entry], prefix: &str) -> bool {
    entries.iter().filter_map(|e| e.name.strip_prefix(prefix)).any(|path| {
        path == "library.properties"
            || path.starts_with("src/")
            || !path.contains('/') && engine::kind(path) == Some(Kind::Source)
    })
}

/// Read a library from an archive chosen by the user. Runs off the UI thread.
/// Without `force`, anything unusual comes back as questions instead of a library.
pub fn read_zip(path: &Path, force: bool) -> Result<Reading> {
    let file = platform::open_file(path).map_err(|e| format!("Cannot open the archive. {e}"))?;
    read_archive(&file, path.file_stem().and_then(|n| n.to_str()).unwrap_or("Library"), force)
}

/// Read a library from an open archive. `name` is used when the archive itself names none.
pub fn read_archive(file: &impl Archive, name: &str, force: bool) -> Result<Reading> {
    let entries = entries(file)?;
    let mut seen = BTreeSet::new();
    for entry in &entries {
        let name = entry.name.strip_suffix('/').unwrap_or(&entry.name);
        if name.split('/').any(|c| matches!(c, "" | "." | "..")) {
            return Err(format!("Unsafe path “{}” in the archive.", entry.name.escape_default()).into());
        }
        if !seen.insert(name) {
            return Err(format!("{}: listed twice in the archive", entry.name).into());
        }
    }
    let mut folder_name = name.to_owned();
    let mut prefix = String::new();
    // GitHub and most release archives wrap the library in one folder.
    if !looks_like_library(&entries, "") {
        let tops: BTreeSet<&str> = entries
            .iter()
            .filter_map(|e| e.name.split_once('/').map(|(top, _)| top))
            .filter(|top| !top.starts_with('.') && *top != "__MACOSX")
            .collect();
        let only = tops.first().filter(|_| tops.len() == 1).map(|top| format!("{top}/"));
        prefix = only
            .filter(|p| looks_like_library(&entries, p))
            .ok_or("No library found. Choose an archive of one library with library.properties or src/.")?;
        folder_name = prefix.trim_end_matches('/').to_owned();
    }
    let mut w = Walk::new(force);
    let mut wanted = Vec::new();
    let mut total = 0;
    for entry in &entries {
        let Some(path) = entry.name.strip_prefix(&prefix) else { continue };
        let top = path.split_once('/').map(|(top, _)| top.to_ascii_lowercase());
        if path.is_empty()
            || path.ends_with('/')
            || hidden(path)
            || top.is_some_and(|top| top == "__macosx" || SKIP_DIRS.contains(&top.as_str()))
        {
            continue;
        }
        if std::str::from_utf8(&entry.raw).is_err() {
            w.skipped += 1;
            continue;
        }
        if !w.wanted(path)? {
            continue;
        }
        if entry.special {
            return Err(format!("{path}: links and special files are not supported in libraries").into());
        }
        engine::check_path(path)?;
        total += entry.size;
        wanted.push((path, entry));
    }
    // A library this large could never be built, so a tiny archive cannot fill memory.
    if total > MAX_SNAPSHOT as u64 {
        return Err(format!(
            "The archive unpacks to more than {} MB of text, the limit for a whole build.",
            MAX_SNAPSHOT >> 20
        )
        .into());
    }
    for (path, entry) in wanted {
        w.add(path.to_owned(), read_entry(file, entry)?);
    }
    finish(&folder_name, w)
}

#[cfg(test)]
pub(crate) mod tests {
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
        for part in
            ["src/latin1.h is not UTF-8", "src/leak.cpp: includes the absolute path", "src/fonts.c is 4.0 MB"]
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
}
