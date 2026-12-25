//! Writes archives with compilers and boards to a folder. Their checksums are known, but every path is still
//! checked and nothing is ever replaced. Links become copies, which work on every system.
use crate::{Result, libraries::zip};
use bzip2::bufread::MultiBzDecoder;
use embedded_lab::platform;
use flate2::bufread::GzDecoder;
use ruzstd::decoding::StreamingDecoder;
use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const DAMAGED: &str = "The archive is damaged.";
const BLOCK: usize = 512;

/// Writes the contents of an archive into the folder `to`. With `unwrap` it leaves out the one
/// folder that holds everything else.
pub fn unpack(name: &str, archive: &File, to: &Path, unwrap: bool, stop: &AtomicBool) -> Result<()> {
    let output = Output::new(to, unwrap, stop, archive.metadata()?.len());
    let stream = || BufReader::with_capacity(1 << 16, archive);
    let name = name.to_ascii_lowercase();
    if name.ends_with(".zip") {
        // Advice there is for people with a library.
        unzip(archive, &output).map_err(|e| e.to_string().replace(zip::UNPACK, "").trim_end().into())
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        untar(GzDecoder::new(stream()), &output)
    } else if name.ends_with(".tar.bz2") || name.ends_with(".tar.bz") {
        untar(MultiBzDecoder::new(stream()), &output)
    } else if name.ends_with(".tar.zst") {
        untar(StreamingDecoder::new(stream()).map_err(|_| DAMAGED)?, &output)
    } else {
        Err("SiFlux cannot open this kind of archive. It knows .zip, .tar.gz, .tar.bz2 and .tar.zst.".into())
    }
}

/// An archive may always unpack to this much, and beyond that to a multiple of its size that no compiler needs.
const ROOM: u64 = 1 << 30;
const MULTIPLE: u64 = 40;
/// What a file or folder takes on the disk at least.
const LEAST: u64 = 4096;

struct Output<'a> {
    to: &'a Path,
    unwrap: bool,
    stop: &'a AtomicBool,
    /// How many bytes may still come.
    room: Cell<u64>,
}

impl<'a> Output<'a> {
    fn new(to: &'a Path, unwrap: bool, stop: &'a AtomicBool, archive: u64) -> Self {
        Self { to, unwrap, stop, room: archive.saturating_mul(MULTIPLE).max(ROOM).into() }
    }

    /// Fails if the user stopped it or if the archive never seems to end.
    fn take(&self, bytes: u64) -> io::Result<()> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(crate::http::stopped());
        }
        let left = self.room.get().checked_sub(bytes);
        self.room.set(left.ok_or_else(|| io::Error::other("It unpacks to far more than its size suggests."))?);
        Ok(())
    }

    /// The place for an entry, or none for the folder that is left out.
    fn place(&self, name: &str) -> Result<Option<PathBuf>> {
        let mut place = self.to.to_owned();
        for (depth, part) in name.split('/').filter(|part| *part != ".").enumerate() {
            if matches!(part, "" | "..") || part.contains(['\\', ':', '\0']) {
                return Err(format!("Unsafe path “{}” in the archive.", name.escape_default()).into());
            }
            if depth > 0 || !self.unwrap {
                place.push(part);
            }
        }
        Ok(Some(place).filter(|p| p != self.to))
    }

    /// The entry that a link means. It can go up, but not out of the folder.
    fn follow(&self, link: &str, target: &str) -> Result<String> {
        let mut path: Vec<_> = link.split('/').filter(|part| *part != ".").collect();
        path.pop();
        for part in target.split('/').filter(|part| *part != ".") {
            if part != ".." {
                path.push(part);
            } else if path.len() > usize::from(self.unwrap) {
                path.pop();
            } else {
                return Err(format!("Unsafe path “{}” in the archive.", target.escape_default()).into());
            }
        }
        Ok(if path.is_empty() { ".".into() } else { path.join("/") })
    }

    fn folder(&self, name: &str) -> Result<()> {
        self.take(LEAST)?;
        if let Some(place) = self.place(name)? {
            fs::create_dir_all(place)?;
        }
        Ok(())
    }

    fn file(&self, name: &str, program: bool, write: impl FnOnce(&mut Sink<File>) -> Result<()>) -> Result<()> {
        self.take(LEAST)?;
        let place = self.place(name)?.ok_or(DAMAGED)?;
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder)?;
        }
        write(&mut Sink { to: platform::create_file(&place)?, output: self })?;
        if program {
            platform::make_program(&place)?;
        }
        Ok(())
    }

    /// Copies what links point to, once all files are there. Those that point to nothing are left out.
    fn links(&self, links: Vec<(String, String)>) -> Result<()> {
        let mut links = links
            .into_iter()
            .map(|(name, target)| Ok((self.place(&name)?.ok_or(DAMAGED)?, self.place(&target)?, name)))
            .collect::<Result<Vec<_>>>()?;
        loop {
            let before = links.len();
            let mut waiting = vec![];
            for (link, target, name) in links {
                match &target {
                    Some(file) if file.is_file() => self.copy(file, &link, &name)?,
                    // A link can point to a link that comes later.
                    _ => waiting.push((link, target, name)),
                }
            }
            links = waiting;
            if links.len() < before {
                continue;
            }
            // Folders come last, the ones that are complete first. None goes into itself.
            let fits = |(link, target, _): &(PathBuf, Option<PathBuf>, String)| {
                target.as_ref().is_some_and(|target| target.is_dir() && !link.starts_with(target))
            };
            let complete = |(_, target, _): &&(PathBuf, Option<PathBuf>, String)| {
                !links.iter().any(|(link, ..)| target.as_ref().is_some_and(|target| link.starts_with(target)))
            };
            let next = links.iter().position(|link| fits(link) && complete(&link));
            let Some(next) = next.or_else(|| links.iter().position(fits)) else { return Ok(()) };
            if let (link, Some(target), name) = links.remove(next) {
                self.copy(&target, &link, &name)?;
            }
        }
    }

    /// Copies a file or a folder that came out of the archive.
    fn copy(&self, from: &Path, to: &Path, name: &str) -> Result<()> {
        if to.symlink_metadata().is_ok() {
            return Err(format!("{name}: listed twice in the archive").into());
        }
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
        }
        if from.is_dir() {
            self.take(LEAST)?;
            fs::create_dir(to)?;
            for item in fs::read_dir(from)? {
                let item = item?;
                self.copy(&item.path(), &to.join(item.file_name()), name)?;
            }
        } else {
            self.take(LEAST + from.metadata()?.len())?;
            fs::copy(from, to)?;
        }
        Ok(())
    }
}

/// Where the bytes of an entry go, as long as they may.
struct Sink<'a, W> {
    to: W,
    output: &'a Output<'a>,
}

impl<W: Write> Write for Sink<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.output.take(bytes.len() as u64)?;
        self.to.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

fn unzip(archive: &File, output: &Output) -> Result<()> {
    let mut links = vec![];
    for entry in zip::entries(archive)? {
        if let Some(folder) = entry.name.strip_suffix('/') {
            output.folder(folder)?;
        } else if entry.link {
            let mut target = vec![];
            zip::copy_entry(archive, &entry, &mut Sink { to: &mut target, output })?;
            let target = output.follow(&entry.name, std::str::from_utf8(&target)?)?;
            links.push((entry.name, target));
        } else {
            output.file(&entry.name, entry.program, |out| zip::copy_entry(archive, &entry, out))?;
        }
    }
    output.links(links)
}

fn text(field: &[u8]) -> Result<String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    Ok(String::from_utf8(field[..end].to_vec())?)
}

fn octal(field: &[u8]) -> Result<u64> {
    // GNU writes big numbers in bytes after this sign.
    if field.first() == Some(&0x80) {
        let mut digits = field[1..].iter();
        return Ok(digits.try_fold(0_u64, |n, &b| n.checked_mul(256)?.checked_add(b.into())).ok_or(DAMAGED)?);
    }
    Ok(u64::from_str_radix(text(field)?.trim(), 8).map_err(|_| DAMAGED)?)
}

/// What the notes about an entry, such as `30 mtime=1591054374.017161964`, say instead of its own fields.
#[derive(Default)]
struct Notes {
    name: Option<String>,
    target: Option<String>,
    size: Option<u64>,
}

impl Notes {
    fn read(mut notes: &[u8]) -> Option<Self> {
        let mut out = Self::default();
        while !notes.is_empty() {
            let digits = notes.iter().take_while(|byte| byte.is_ascii_digit()).count();
            let length = std::str::from_utf8(&notes[..digits]).ok()?.parse().ok()?;
            let (note, rest) = notes.split_at_checked(length)?;
            let note = std::str::from_utf8(note.get(digits..)?.strip_prefix(b" ")?.strip_suffix(b"\n")?).ok()?;
            let (kind, value) = note.split_once('=')?;
            match kind {
                "path" => out.name = Some(value.into()),
                "linkpath" => out.target = Some(value.into()),
                "size" => out.size = Some(value.parse().ok()?),
                // Files with holes have another format.
                kind if kind.starts_with("GNU.sparse") => return None,
                // Times, owners and other things that do not matter here.
                _ => {}
            }
            notes = rest;
        }
        Some(out)
    }
}

/// Longer than any path or note that makes sense.
const MAX_NOTES: u64 = 64 << 10;

/// Reads the plain tar format with the long names of GNU and POSIX.
fn untar(mut tar: impl Read, output: &Output) -> Result<()> {
    let mut links: Vec<(String, String)> = vec![];
    // About the next entry.
    let mut notes = Notes::default();
    loop {
        let mut header = [0; BLOCK];
        tar.read_exact(&mut header).map_err(|_| DAMAGED)?;
        if header == [0; BLOCK] {
            break;
        }
        let sum: u64 =
            header.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { b.into() }).sum();
        if octal(&header[148..156])? != sum {
            return Err(DAMAGED.into());
        }
        let kind = header[156];
        // These come before the entry that they are about.
        let about = matches!(kind, b'L' | b'K' | b'x' | b'g');
        let size = notes.size.filter(|_| !about).map_or_else(|| octal(&header[124..136]), Ok)?;
        let mut data = (&mut tar).take(size);
        if about && size > MAX_NOTES {
            return Err(DAMAGED.into());
        }
        if matches!(kind, b'L' | b'K') {
            let mut bytes = vec![];
            data.read_to_end(&mut bytes)?;
            let long = if kind == b'L' { &mut notes.name } else { &mut notes.target };
            *long = Some(text(&bytes)?);
        } else if kind == b'x' {
            let mut bytes = vec![];
            data.read_to_end(&mut bytes)?;
            let read = Notes::read(&bytes);
            notes = read.ok_or_else(|| {
                format!(
                    "{}: its notes are not supported",
                    String::from_utf8_lossy(&header[..100]).trim_matches('\0')
                )
            })?;
        } else if kind != b'g' {
            let short = text(&header[..100])?;
            let folder =
                if header[257..].starts_with(b"ustar\0") { text(&header[345..500])? } else { String::new() };
            let short = if folder.is_empty() { short } else { format!("{folder}/{short}") };
            let Notes { name, target, .. } = std::mem::take(&mut notes);
            let name = name.unwrap_or(short);
            let target = target.map_or_else(|| text(&header[157..257]), Ok)?;
            match kind {
                0 | b'0' | b'7' => output.file(&name, octal(&header[100..108])? & 0o100 != 0, |out| {
                    io::copy(&mut data, out)?;
                    Ok(())
                })?,
                b'5' => output.folder(name.trim_end_matches('/'))?,
                b'1' => links.push((name, target)),
                b'2' => {
                    let target = output.follow(&name, &target)?;
                    links.push((name, target));
                }
                kind => return Err(format!("{name}: entries of kind {kind} are not supported").into()),
            }
        }
        // Skip what is left, and the zeros up to the next block.
        io::copy(&mut data, &mut Sink { to: io::sink(), output })?;
        if data.limit() > 0 {
            return Err(DAMAGED.into());
        }
        let padding = size.next_multiple_of(BLOCK as u64) - size;
        tar.read_exact(&mut header[..padding as usize]).map_err(|_| DAMAGED)?;
    }
    output.links(links)
}

#[cfg(test)]
mod tests;
