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
pub(crate) mod tests {
    use super::*;
    use crate::{
        libraries::catalog::tests::{INDEX as JSON, KEY, SIGNATURE as SIG, catalog, packed},
        libraries::{archive, item},
    };
    use std::{
        io::Write,
        net::{Ipv4Addr, TcpListener},
        thread,
    };

    fn ok(body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), body].concat()
    }

    /// Answers one connection per reply, in order, and returns the requested paths, each with the
    /// range of bytes if there is one.
    fn server(replies: Vec<Vec<u8>>) -> (Host<'static>, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let host = Host::Loopback(listener.local_addr().unwrap().port());
        let handle = thread::spawn(move || {
            let mut paths = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap();
                let text = String::from_utf8_lossy(&request[..n]);
                let path = text.split(' ').nth(1).unwrap();
                let range = text.lines().find_map(|line| line.strip_prefix("Range: ")).map(|r| format!(" {r}"));
                paths.push(path.to_owned() + &range.unwrap_or_default());
                let _ = stream.write_all(&reply);
            }
            paths
        });
        (host, handle)
    }

    #[test]
    fn index_is_verified_retried_once_and_never_goes_back() {
        let good = || vec![ok(SIG), ok(&packed(JSON))];
        let transfer = Transfer::default();
        let (host, server_) = server(good());
        let (c, bytes) = index(host, KEY, 0, &transfer).unwrap();
        assert_eq!(server_.join().unwrap(), [SIGNATURE, INDEX]);
        assert_eq!(c.entries.len(), catalog().entries.len());
        assert_eq!(transfer.received.load(Ordering::Relaxed), (SIG.len() + packed(JSON).len()) as u64);
        // The saved copy is checked against Arduino's own key, not whatever was used here.
        assert!(saved(&bytes).unwrap_err().to_string().contains("not signed by Arduino"));
        for damaged in [&b""[..], b"\0\0", b"\xff\xff\xff\xffx"] {
            assert!(saved(damaged).unwrap_err().to_string().contains("damaged"));
        }

        let stale = [vec![ok(SIG), ok(&packed(b"{}"))], good()].concat();
        assert!(index(server(stale).0, KEY, 0, &transfer).is_ok(), "files replaced mid-download");
        let forged = [vec![ok(SIG), ok(&packed(b"{}"))], vec![ok(SIG), ok(&packed(b"{}"))]].concat();
        assert!(index(server(forged).0, KEY, 0, &transfer).unwrap_err().to_string().contains("not signed"));
        assert!(index(server(good()).0, KEY, u64::MAX, &transfer).unwrap_err().to_string().contains("older"));
        let missing = vec![b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()];
        assert!(index(server(missing).0, KEY, 0, &transfer).unwrap_err().to_string().contains("status 404"));
        let stopped = Transfer::default();
        stopped.stop.store(true, Ordering::Relaxed);
        assert_eq!(index(HOST, KEY, 0, &stopped).unwrap_err().to_string(), "Stopped");
    }

    pub fn pick(name: &str, zip: &[u8]) -> Pick {
        let sha = digest::digest(&digest::SHA256, zip);
        Pick {
            label: format!("{name} 1.0.0"),
            release: Release {
                version: "1.0.0".into(),
                path: format!("/libraries/{name}.zip"),
                size: zip.len() as u64,
                sha256: sha.as_ref().iter().map(|b| format!("{b:02x}")).collect(),
                dependencies: vec![],
            },
        }
    }

    #[test]
    fn archives_must_match_the_catalog() {
        let plain = archive(
            &[
                item("A-1.0.0/library.properties", "name=A\nversion=1.0.0\n"),
                item("A-1.0.0/a.h", "#include \"/etc/passwd\"\n"),
            ],
            "",
        );
        let latin = archive(&[item("B-1.0.0/b.h", b"// \xa9\n")], "");
        let picks = [pick("A", &plain), pick("B", &latin)];
        let (host, paths) = server(vec![ok(&plain), ok(&latin)]);
        let fetched = libraries(host, &picks, &Transfer::default()).unwrap();
        assert_eq!(paths.join().unwrap(), ["/libraries/A.zip", "/libraries/B.zip"]);
        let labels: Vec<_> = fetched.imported.iter().map(|i| i.library.label()).collect();
        assert_eq!(labels, ["A 1.0.0", "B-1.0.0"]);
        assert_eq!(fetched.findings.len(), 1, "includes are left to the trust prompt");
        assert_eq!(fetched.imported[0].warnings.len(), 1);
        assert!(fetched.findings[0].what == "B 1.0.0: b.h is not UTF-8", "{:?}", fetched.findings);

        let refused = |reply: Vec<u8>| {
            let (host, _server) = server(vec![reply]);
            libraries(host, &picks[..1], &Transfer::default()).unwrap_err().to_string()
        };
        let mut changed = plain.clone();
        changed[40] ^= 1;
        assert!(refused(ok(&changed)).contains("does not match"));
        assert!(refused(ok(&plain[..plain.len() - 1])).contains("does not match"));
        assert!(refused(ok(&[&plain[..], b"x"].concat())).contains("larger than"));
        assert!(refused(b"HTTP/1.1 302 Found\r\nLocation: https://x/\r\n\r\n".to_vec()).contains("status 302"));
    }

    fn to(location: &str) -> Vec<u8> {
        format!("HTTP/1.1 302 Found\r\nContent-Length: 2\r\nLocation: {location}\r\n\r\nno").into_bytes()
    }

    fn saved_from(host: Host, files: Option<Host>, transfer: &Transfer) -> (Vec<u8>, Option<String>) {
        let mut out = vec![];
        let redirects = files.map_or(Redirects::None, Redirects::Once);
        let result = save(Remote { host, path: "/x", size: 4, redirects }, transfer, &mut out);
        (out, result.err().map(|e| e.to_string()))
    }

    #[test]
    fn a_redirect_is_only_followed_to_the_known_host() {
        let (files, paths) = server(vec![ok(b"tool")]);
        let place = format!("https://{}/a?sig=x%2F", files.header());
        let transfer = Transfer::default();
        assert_eq!(saved_from(server(vec![to(&place)]).0, Some(files), &transfer), (b"tool".to_vec(), None));
        assert_eq!(paths.join().unwrap(), ["/a?sig=x%2F"]);
        assert_eq!(transfer.received.load(Ordering::Relaxed), 4);
        for wrong in ["https://evil.example/a", "", &format!("https://{}.evil/a", files.header())] {
            let (_, error) = saved_from(server(vec![to(wrong)]).0, Some(files), &transfer);
            assert!(error.as_ref().unwrap().contains("unknown place"), "{wrong}: {error:?}");
        }
        let (_, error) = saved_from(server(vec![ok(b"tool")]).0, Some(files), &transfer);
        assert!(error.unwrap().contains("status 200"));
    }

    #[test]
    fn a_download_goes_on_after_a_lost_connection() {
        let part = |body: &str| {
            format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
        };
        let busy = b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n".to_vec();
        let mut cut = ok(b"tool");
        cut.truncate(cut.len() - 2);
        // The place of the file is only good for a while, so it is asked for again.
        let (files, paths) = server(vec![cut.clone(), busy.clone(), part("o"), part("l")]);
        let place = to(&format!("https://{}/a", files.header()));
        let (host, asked) = server(vec![place; 4]);
        let transfer = Transfer::default();
        assert_eq!(saved_from(host, Some(files), &transfer), (b"tool".to_vec(), None));
        assert_eq!(asked.join().unwrap(), ["/x", "/x bytes=2-", "/x bytes=2-", "/x bytes=3-"]);
        assert_eq!(paths.join().unwrap(), ["/a", "/a bytes=2-", "/a bytes=2-", "/a bytes=3-"]);
        assert!(!transfer.lost.load(Ordering::Relaxed));
        assert_eq!(transfer.received.load(Ordering::Relaxed), 4);

        // Every bit of progress gives it all its patience back.
        let away = vec![busy.clone(); RETRIES as usize - 1];
        let replies = [vec![cut.clone()], away.clone(), vec![part("o")], away, vec![part("l")]].concat();
        assert_eq!(saved_from(server(replies).0, None, &transfer), (b"tool".to_vec(), None));

        // It ends when the server starts again from the beginning, sends too much or stays away.
        let missing = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec();
        for (next, expected) in [
            (vec![ok(b"tool")], "status 200"),
            (vec![part("ols")], "larger"),
            (vec![missing], "status 404"),
            (vec![busy; RETRIES as usize], "status 503"),
        ] {
            let replies = [vec![cut.clone()], next].concat();
            let (out, error) = saved_from(server(replies).0, None, &transfer);
            assert!(out == b"to" && error.as_ref().unwrap().contains(expected), "{expected}: {error:?}");
            assert!(transfer.lost.load(Ordering::Relaxed));
        }

        // Without a network there is no point in waiting.
        let gone = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        let (_, error) = saved_from(Host::Loopback(gone), None, &Transfer::default());
        assert!(error.unwrap().contains("Cannot download"));
        let stopped = Transfer::default();
        stopped.stop.store(true, Ordering::Relaxed);
        assert_eq!(saved_from(Host::Loopback(gone), None, &stopped).1.unwrap(), "Stopped");

        // A full disk is no reason to ask again.
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (host, asked) = server(vec![ok(b"tool")]);
        let remote = Remote { host, path: "/x", size: 4, redirects: Redirects::None };
        assert_eq!(save(remote, &transfer, &mut Full).unwrap_err().to_string(), "disk full");
        assert_eq!(asked.join().unwrap(), ["/x"]);
    }

    #[test]
    #[ignore = "network: downloads.arduino.cc"]
    fn live_catalog_and_popular_libraries() {
        let transfer = Transfer::default();
        let (c, bytes) = index(HOST, signature::ARDUINO, 0, &transfer).unwrap();
        println!("{} libraries, {} KB", c.entries.len(), bytes.len() / 1024);
        assert_eq!(saved(&bytes).unwrap().signed, c.signed);
        let mut failed = 0;
        for i in c.search("", "", "avr").into_iter().take(30) {
            let entry = &c.entries[i];
            let result = libraries(HOST, &[Pick::new(entry, entry.newest())], &transfer);
            match result {
                Ok(f) => {
                    let l = &f.imported[0].library;
                    let same = l.name == entry.name && l.version == entry.releases[entry.newest()].version;
                    println!("{} · same={same} · {:?}", l.label(), f.findings);
                }
                Err(e) => {
                    failed += 1;
                    println!("FAILED {}: {e}", entry.name);
                }
            }
        }
        assert!(failed <= 3, "{failed} of 30 failed");
    }
}
