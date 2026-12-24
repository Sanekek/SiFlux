//! Writes Arduino's archives to a folder. Their checksums are pinned, but every path is still
//! checked and nothing is ever replaced. Links become copies, which work on every system.
use crate::{Result, libraries::zip};
use bzip2::bufread::MultiBzDecoder;
use embedded_lab::platform;
use flate2::bufread::GzDecoder;
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const DAMAGED: &str = "The archive is damaged.";
const BLOCK: usize = 512;

/// Writes the contents of an archive into the folder `to`. With `unwrap` it leaves out the one
/// folder that holds everything else.
pub fn unpack(name: &str, archive: &File, to: &Path, unwrap: bool, stop: &AtomicBool) -> Result<()> {
    let output = Output { to, unwrap, stop };
    let stream = || BufReader::with_capacity(1 << 16, archive);
    if name.ends_with(".zip") {
        for entry in zip::entries(archive)? {
            if let Some(folder) = entry.name.strip_suffix('/') {
                output.folder(folder)?;
            } else {
                output.file(&entry.name, false, &mut zip::read_entry(archive, &entry)?.as_slice())?;
            }
        }
        Ok(())
    } else if name.ends_with(".tar.gz") {
        untar(GzDecoder::new(stream()), &output)
    } else if name.ends_with(".tar.bz2") {
        untar(MultiBzDecoder::new(stream()), &output)
    } else {
        Err("Unknown kind of archive".into())
    }
}

struct Output<'a> {
    to: &'a Path,
    unwrap: bool,
    stop: &'a AtomicBool,
}

impl Output<'_> {
    /// The place for an entry, or none for the folder that is left out.
    fn place(&self, name: &str) -> Result<Option<PathBuf>> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(crate::http::stopped().into());
        }
        let mut place = self.to.to_owned();
        for (depth, part) in name.split('/').enumerate() {
            if matches!(part, "" | "." | "..") || part.contains(['\\', ':', '\0']) {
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
        let mut path: Vec<_> = link.split('/').collect();
        path.pop();
        for part in target.split('/') {
            if part != ".." {
                path.push(part);
            } else if path.len() > usize::from(self.unwrap) {
                path.pop();
            } else {
                return Err(format!("Unsafe path “{}” in the archive.", target.escape_default()).into());
            }
        }
        Ok(path.join("/"))
    }

    fn folder(&self, name: &str) -> Result<()> {
        if let Some(place) = self.place(name)? {
            fs::create_dir_all(place)?;
        }
        Ok(())
    }

    fn file(&self, name: &str, program: bool, data: &mut impl Read) -> Result<()> {
        let place = self.place(name)?.ok_or(DAMAGED)?;
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder)?;
        }
        io::copy(data, &mut platform::create_file(&place)?)?;
        if program {
            platform::make_program(&place)?;
        }
        Ok(())
    }
}

fn text(field: &[u8]) -> Result<String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    Ok(String::from_utf8(field[..end].to_vec())?)
}

fn octal(field: &[u8]) -> Result<u64> {
    Ok(u64::from_str_radix(text(field)?.trim(), 8).map_err(|_| DAMAGED)?)
}

/// Whether the notes about an entry, such as `30 mtime=1591054374.017161964`, only give exact times.
fn only_times(mut notes: &[u8]) -> bool {
    while !notes.is_empty() {
        let digits = notes.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let length = std::str::from_utf8(&notes[..digits]).ok().and_then(|text| text.parse::<usize>().ok());
        let Some((note, rest)) = length.and_then(|length| notes.split_at_checked(length)) else { return false };
        if ![" mtime=", " atime=", " ctime="]
            .iter()
            .any(|kind| note[digits.min(note.len())..].starts_with(kind.as_bytes()))
        {
            return false;
        }
        notes = rest;
    }
    true
}

/// Reads the plain tar format with GNU's long names and exact times, which is all that the pinned archives
/// use.
fn untar(mut tar: impl Read, output: &Output) -> Result<()> {
    let mut links: Vec<(String, String)> = vec![];
    // For the next entry, whose own fields are too short.
    let (mut long_name, mut long_target) = (None, None);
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
        let size = octal(&header[124..136])?;
        let mut data = (&mut tar).take(size);
        let kind = header[156];
        if matches!(kind, b'L' | b'K') && size < 4096 {
            let mut bytes = vec![];
            data.read_to_end(&mut bytes)?;
            let long = if kind == b'L' { &mut long_name } else { &mut long_target };
            *long = Some(text(&bytes)?);
        } else if kind == b'x' && size < 4096 {
            let mut notes = vec![];
            data.read_to_end(&mut notes)?;
            if !only_times(&notes) {
                return Err(format!("{}: its notes are not supported", text(&header[..100])?).into());
            }
        } else {
            let short = text(&header[..100])?;
            let folder =
                if header[257..].starts_with(b"ustar\0") { text(&header[345..500])? } else { String::new() };
            let short = if folder.is_empty() { short } else { format!("{folder}/{short}") };
            let name = long_name.take().unwrap_or(short);
            let target = long_target.take().map_or_else(|| text(&header[157..257]), Ok)?;
            match kind {
                0 | b'0' => output.file(&name, octal(&header[100..108])? & 0o100 != 0, &mut data)?,
                b'5' => output.folder(name.trim_end_matches('/'))?,
                b'1' => links.push((name, target)),
                b'2' => {
                    let target = output.follow(&name, &target)?;
                    links.push((name, target));
                }
                // Notes about the whole archive.
                b'g' => {}
                kind => return Err(format!("{name}: entries of kind {kind} are not supported").into()),
            }
        }
        // Skip what is left, and the zeros up to the next block.
        io::copy(&mut data, &mut io::sink())?;
        if data.limit() > 0 {
            return Err(DAMAGED.into());
        }
        let padding = size.next_multiple_of(BLOCK as u64) - size;
        tar.read_exact(&mut header[..padding as usize]).map_err(|_| DAMAGED)?;
    }
    // A link can point to a link that comes later.
    while !links.is_empty() {
        let before = links.len();
        let mut waiting = vec![];
        for (name, target) in links {
            let [link, file] = [&name, &target].map(|n| output.place(n));
            let (link, file) = (link?.ok_or(DAMAGED)?, file?.ok_or(DAMAGED)?);
            if !file.is_file() {
                waiting.push((name, target));
            } else if link.symlink_metadata().is_ok() {
                return Err(format!("{name}: listed twice in the archive").into());
            } else {
                if let Some(folder) = link.parent() {
                    fs::create_dir_all(folder)?;
                }
                fs::copy(file, link)?;
            }
        }
        if waiting.len() == before {
            return Err(format!("{}: points to a missing file", waiting[0].0).into());
        }
        links = waiting;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
