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
pub(crate) mod tests;
