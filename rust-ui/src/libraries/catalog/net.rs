//! Downloads, on request only. The index of Arduino must match its signature and every archive the size and
//! checksum in its index.
use super::{Catalog, Entry, Release, signature};
use crate::{
    Result,
    http::{self, Address, Budget, Host},
    libraries::{Finding, Imported, Reading, read_archive},
};
use eframe::egui::Context;
use ring::digest;
use std::{
    io::{Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const HOST: Host = Host::Https("downloads.arduino.cc", 443);
const BUDGET: Budget =
    Budget { connect: Duration::from_secs(10), idle: Duration::from_secs(30), total: Duration::from_secs(3600) };
const INDEX: &str = "/libraries/library_index.json.gz";
const SIGNATURE: &str = "/libraries/library_index.json.sig";
/// The compressed index is 6 MB today. This only stops a runaway response.
const MAX_PACKED: u64 = 256 << 20;

/// Shared with the window: cancellation, bytes received and whether the connection is lost.
#[derive(Default)]
pub struct Transfer {
    pub stop: AtomicBool,
    pub received: AtomicU64,
    pub lost: AtomicBool,
}

/// Work on a thread of its own that may download something.
pub struct Job<T> {
    handle: JoinHandle<std::result::Result<T, String>>,
    transfer: Arc<Transfer>,
}

impl<T: Send + 'static> Job<T> {
    pub fn start(ctx: &Context, work: impl FnOnce(&Transfer) -> Result<T> + Send + 'static) -> Self {
        let transfer = Arc::new(Transfer::default());
        let (shared, ctx) = (transfer.clone(), ctx.clone());
        let handle = std::thread::spawn(move || {
            let result = work(&shared).map_err(|e| e.to_string());
            ctx.request_repaint();
            result
        });
        Self { handle, transfer }
    }
    pub fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }
    pub fn finish(self) -> std::result::Result<T, String> {
        self.handle.join().unwrap_or_else(|_| Err("The download stopped unexpectedly".into()))
    }
}

impl<T> Job<T> {
    pub fn received(&self) -> usize {
        self.transfer.received.load(Ordering::Relaxed) as usize
    }
    pub fn stop(&self) {
        self.transfer.stop.store(true, Ordering::Relaxed);
    }
}

fn unreachable(host: Host, e: &std::io::Error) -> String {
    lost(&host.header(), e)
}

fn lost(host: &str, e: &std::io::Error) -> String {
    match e.to_string() {
        e if e == "Stopped" => e,
        e => format!("Cannot download from {host}. {e}"),
    }
}

fn send<'a>(host: Host, path: &str, from: u64, transfer: &'a Transfer) -> std::io::Result<http::Response<'a>> {
    let range = format!("bytes={from}-");
    let headers: &[(&str, &str)] = if from > 0 { &[("Range", &range)] } else { &[] };
    http::send(host, "GET", path, headers, None, &transfer.stop, BUDGET)
}

fn unexpected(host: &str, status: u16) -> String {
    format!("{host} answered with status {status}.")
}

const TOO_LARGE: &str = "The download is larger than it should be.";

/// Where a server may send a download.
#[derive(Clone, Copy)]
pub enum Redirects<'a> {
    None,
    /// The only host that has the files. The first one only says where.
    Once(Host<'a>),
    /// Any host with HTTPS. The checksum or the user vouches for what comes.
    Https,
}

/// More than any download needs.
const HOPS: usize = 5;

/// Ask for a file from byte `from` on, wherever it is. Also says who answered.
fn request<'a>(
    host: Host,
    path: &str,
    redirects: Redirects,
    from: u64,
    transfer: &'a Transfer,
) -> std::result::Result<(String, http::Response<'a>), Trouble> {
    let ask = |host: Host, path: &str| {
        send(host, path, from, transfer).map_err(|e| match unreachable(host, &e) {
            e if e == "Stopped" => Trouble::Final(e.into()),
            e => Trouble::Lost(e),
        })
    };
    let mut response = ask(host, path)?;
    let mut here = None;
    let hops = match redirects {
        Redirects::None => 0,
        Redirects::Once(_) => 1,
        Redirects::Https => HOPS,
    };
    for _ in 0..hops {
        if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            break;
        }
        let from = here.as_ref().map_or(host, Address::host);
        let next = response.location.as_deref().and_then(|location| Address::follow(from, location));
        let allowed = next.filter(|next| match redirects {
            Redirects::Once(files) => next.host() == files,
            _ => true,
        });
        let next = allowed.ok_or_else(|| format!("{} sent the download to an unknown place.", from.header()))?;
        response = ask(next.host(), &next.path)?;
        here = Some(next);
    }
    if matches!(redirects, Redirects::Once(_)) && here.is_none() {
        return Err(status(host, response.status));
    }
    Ok((here.as_ref().map_or(host, Address::host).header(), response))
}

fn status(host: Host, status: u16) -> Trouble {
    match unexpected(&host.header(), status) {
        e if status >= 500 => Trouble::Lost(e),
        e => Trouble::Final(e.into()),
    }
}

/// Get a small file.
pub fn get(host: Host, path: &str, redirects: Redirects, limit: u64, transfer: &Transfer) -> Result<Vec<u8>> {
    let (from, mut response) = request(host, path, redirects, 0, transfer).map_err(|e| match e {
        Trouble::Lost(e) => e.into(),
        Trouble::Final(e) => e,
    })?;
    if response.status != 200 {
        return Err(unexpected(&from, response.status).into());
    }
    let mut data = Vec::new();
    let mut buf = vec![0; 64 << 10];
    loop {
        let n = response.body.read(&mut buf).map_err(|e| lost(&from, &e))?;
        if n == 0 {
            return Ok(data);
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() as u64 > limit {
            return Err(TOO_LARGE.into());
        }
        transfer.received.fetch_add(n as u64, Ordering::Relaxed);
    }
}

/// A file for [`save`].
#[derive(Clone, Copy)]
pub struct Remote<'a> {
    pub host: Host<'a>,
    pub path: &'a str,
    pub size: u64,
    pub redirects: Redirects<'a>,
}

/// How often in a row a download tries to go on after a lost connection, and how long it waits before.
const RETRIES: u32 = 100;
const PAUSE: Duration = if cfg!(test) { Duration::from_millis(1) } else { Duration::from_secs(3) };

enum Trouble {
    /// The rest may still arrive over a new connection.
    Lost(String),
    Final(Box<dyn std::error::Error>),
}

impl<E: Into<Box<dyn std::error::Error>>> From<E> for Trouble {
    fn from(e: E) -> Self {
        Self::Final(e.into())
    }
}

/// Write a file of any size to `out`. After a lost connection it goes on where it stopped, so the
/// caller has to check what arrived.
pub fn save(remote: Remote, transfer: &Transfer, out: &mut dyn Write) -> Result<()> {
    let mut have = 0;
    let mut retries = RETRIES;
    loop {
        let before = have;
        let result = receive(remote, &mut have, transfer, out);
        if have > before {
            retries = RETRIES;
        }
        match result {
            Ok(()) => return Ok(()),
            Err(Trouble::Final(e)) => return Err(e),
            // Without a network nothing ever arrives, and waiting would only hide that.
            Err(Trouble::Lost(e)) if retries == 0 || transfer.received.load(Ordering::Relaxed) == 0 => {
                return Err(e.into());
            }
            Err(Trouble::Lost(_)) => {
                retries -= 1;
                transfer.lost.store(true, Ordering::Relaxed);
                let end = Instant::now() + PAUSE;
                while Instant::now() < end {
                    if transfer.stop.load(Ordering::Relaxed) {
                        return Err(http::stopped().into());
                    }
                    std::thread::sleep(PAUSE / 30);
                }
            }
        }
    }
}

/// Get what is missing after the first `have` bytes.
fn receive(
    Remote { host, path, size, redirects }: Remote,
    have: &mut u64,
    transfer: &Transfer,
    out: &mut dyn Write,
) -> std::result::Result<(), Trouble> {
    let (from, mut response) = request(host, path, redirects, *have, transfer)?;
    if response.status != if *have > 0 { 206 } else { 200 } {
        return Err(match unexpected(&from, response.status) {
            e if response.status >= 500 => Trouble::Lost(e),
            e => Trouble::Final(e.into()),
        });
    }
    let mut buf = vec![0; 64 << 10];
    loop {
        let n = response.body.read(&mut buf).map_err(|e| match lost(&from, &e) {
            e if e == "Stopped" => Trouble::Final(e.into()),
            e => Trouble::Lost(e),
        })?;
        if n == 0 {
            break;
        }
        if *have + n as u64 > size {
            return Err(TOO_LARGE.into());
        }
        out.write_all(&buf[..n])?;
        *have += n as u64;
        transfer.lost.store(false, Ordering::Relaxed);
        transfer.received.fetch_add(n as u64, Ordering::Relaxed);
    }
    if *have < size {
        return Err(Trouble::Lost(format!("Cannot download from {from}. The connection was lost.")));
    }
    Ok(())
}

/// The index as kept in the sketchbook: signature length, signature, compressed index.
fn join(signature: &[u8], packed: &[u8]) -> Vec<u8> {
    [&(signature.len() as u32).to_be_bytes(), signature, packed].concat()
}

/// Read and verify a saved index again, exactly as if it had just arrived.
pub fn saved(bytes: &[u8]) -> Result<Catalog> {
    let parts = bytes
        .split_first_chunk::<4>()
        .and_then(|(n, rest)| rest.split_at_checked(usize::try_from(u32::from_be_bytes(*n)).ok()?));
    let (signature, packed) = parts.ok_or("The saved library catalog is damaged. Download it again.")?;
    Catalog::read(packed, signature, signature::ARDUINO)
}

/// Download the signed index. Returns it with the bytes to save.
pub fn index(host: Host, key: &str, newer_than: u64, transfer: &Transfer) -> Result<(Catalog, Vec<u8>)> {
    let attempt = || -> Result<_> {
        transfer.received.store(0, Ordering::Relaxed);
        let signature = get(host, SIGNATURE, Redirects::None, signature::LIMIT as u64, transfer)?;
        let packed = get(host, INDEX, Redirects::None, MAX_PACKED, transfer)?;
        Ok((Catalog::read(&packed, &signature, key), join(&signature, &packed)))
    };
    let (mut catalog, mut bytes) = attempt()?;
    // Arduino replaces the two files one after the other, so a mismatch can be a passing one.
    if catalog.is_err() {
        (catalog, bytes) = attempt()?;
    }
    let catalog = catalog?;
    if catalog.signed < newer_than {
        return Err("Arduino’s server offered an older catalog. Kept the one you have.".into());
    }
    Ok((catalog, bytes))
}

/// One release to download.
#[derive(Clone, Debug)]
pub struct Pick {
    pub label: String,
    release: Release,
}

impl Pick {
    pub fn new(entry: &Entry, release: usize) -> Self {
        let release = entry.releases[release].clone();
        Self { label: format!("{} {}", entry.name, release.version), release }
    }
}

/// Libraries ready to add, with anything the user should look at first.
#[derive(Debug)]
pub struct Fetched {
    pub imported: Vec<Imported>,
    pub findings: Vec<Finding>,
}

/// Download, check and read every pick. One failure adds nothing.
pub fn libraries(host: Host, picks: &[Pick], transfer: &Transfer) -> Result<Fetched> {
    let mut out = Fetched { imported: vec![], findings: vec![] };
    for Pick { label, release } in picks {
        let bytes = get(host, &release.path, Redirects::None, release.size, transfer)
            .map_err(|e| format!("{label}: {e}"))?;
        let sha: String =
            digest::digest(&digest::SHA256, &bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if bytes.len() as u64 != release.size || sha != release.sha256 {
            return Err(
                format!("{label}: the download does not match Arduino’s catalog. Nothing was added.").into()
            );
        }
        let read = |force| read_archive(&bytes, label, force).map_err(|e| format!("{label}: {e}"));
        let imported = match read(false)? {
            Reading::Ready(imported) => imported,
            Reading::Confirm(findings) => {
                let named = |f: Finding| match picks.len() {
                    ..=1 => f,
                    _ => Finding { what: format!("{label}: {}", f.what), ..f },
                };
                // Adding runs nothing, and the trust prompt lists these includes before the first build.
                out.findings.extend(findings.into_iter().filter(|f| !f.include).map(named));
                match read(true)? {
                    Reading::Ready(imported) => imported,
                    Reading::Confirm(_) => return Err(format!("{label}: cannot be read").into()),
                }
            }
        };
        out.imported.push(imported);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests;
