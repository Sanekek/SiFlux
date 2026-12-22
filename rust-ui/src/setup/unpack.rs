//! Writes Arduino's archives to a folder. Their checksums are pinned, but every path is still
//! checked and nothing is ever replaced. Links become copies, which work on every system.
use crate::{Result, libraries::zip};
use bzip2::bufread::MultiBzDecoder;
use embedded_lab::platform;
use flate2::bufread::GzDecoder;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const DAMAGED: &str = "The archive is damaged.";
const BLOCK: usize = 512;

/// Writes the contents of an archive into the folder `to`. With `unwrap` it leaves out the one
/// folder that holds everything else.
pub fn unpack(name: &str, bytes: Vec<u8>, to: &Path, unwrap: bool, stop: &AtomicBool) -> Result<()> {
    let output = Output { to, unwrap, stop };
    if name.ends_with(".zip") {
        for entry in zip::entries(&bytes)? {
            if let Some(folder) = entry.name.strip_suffix('/') {
                output.folder(folder)?;
            } else {
                output.file(&entry.name, false, &mut zip::read_entry(&bytes, &entry)?.as_slice())?;
            }
        }
        Ok(())
    } else if name.ends_with(".tar.gz") {
        untar(GzDecoder::new(bytes.as_slice()), &output)
    } else if name.ends_with(".tar.bz2") {
        untar(MultiBzDecoder::new(bytes.as_slice()), &output)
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

/// Reads the plain tar format with GNU's long names, which is all that Arduino uses.
fn untar(mut tar: impl Read, output: &Output) -> Result<()> {
    let mut links: Vec<(String, String)> = vec![];
    let mut long_name = None;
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
        let short = text(&header[..100])?;
        let folder = if header[257..].starts_with(b"ustar\0") { text(&header[345..500])? } else { String::new() };
        let name = long_name.take().unwrap_or(if folder.is_empty() { short } else { format!("{folder}/{short}") });
        let target = text(&header[157..257])?;
        match header[156] {
            0 | b'0' => output.file(&name, octal(&header[100..108])? & 0o100 != 0, &mut data)?,
            b'5' => output.folder(name.trim_end_matches('/'))?,
            b'1' => links.push((name, target)),
            b'2' => {
                let folder = name.rsplit_once('/').map_or("", |(folder, _)| folder);
                let target = format!("{folder}/{target}");
                links.push((name, target));
            }
            b'L' if size < 4096 => {
                let mut bytes = vec![];
                data.read_to_end(&mut bytes)?;
                long_name = Some(text(&bytes)?);
            }
            // Notes about the whole archive.
            b'g' => {}
            kind => return Err(format!("{name}: entries of kind {kind} are not supported").into()),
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
