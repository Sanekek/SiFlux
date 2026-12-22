//! Downloads from fixed hosts, on request only. The index of Arduino must
//! match its signature and every archive the size and SHA-256 in that index.
use super::{Catalog, Entry, Release, signature};
use crate::{
    Result,
    http::{self, Budget, Host},
    libraries::{Imported, REVIEW, Reading, read_archive},
};
use ring::digest;
use std::{
    io::Read,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};

pub const HOST: Host = Host::Https("downloads.arduino.cc", 443);
const BUDGET: Budget =
    Budget { connect: Duration::from_secs(10), idle: Duration::from_secs(30), total: Duration::from_secs(3600) };
const INDEX: &str = "/libraries/library_index.json.gz";
const SIGNATURE: &str = "/libraries/library_index.json.sig";
/// The compressed index is 6 MB today. This only stops a runaway response.
const MAX_PACKED: u64 = 256 << 20;

/// Shared with the window: cancellation and bytes received.
#[derive(Default)]
pub struct Transfer {
    pub stop: AtomicBool,
    pub received: AtomicU64,
}

fn unreachable(host: Host, e: &std::io::Error) -> String {
    match e.to_string() {
        e if e == "Stopped" => e,
        e => format!("Cannot download from {}. {e}", host.header()),
    }
}

fn ask<'a>(host: Host, path: &str, transfer: &'a Transfer) -> Result<http::Response<'a>> {
    Ok(http::send(host, "GET", path, &[], None, &transfer.stop, BUDGET).map_err(|e| unreachable(host, &e))?)
}

/// Get a file that `host` keeps on `other`, and nowhere else.
pub fn get_redirected(host: Host, other: Host, path: &str, limit: u64, transfer: &Transfer) -> Result<Vec<u8>> {
    let response = ask(host, path, transfer)?;
    if response.status != 302 {
        return Err(format!("{} answered with status {}.", host.header(), response.status).into());
    }
    let start = format!("https://{}", other.header());
    let location = response.location.as_deref().and_then(|location| location.strip_prefix(&start));
    let path = location.filter(|path| path.starts_with('/') && path.bytes().all(|b| b.is_ascii_graphic()));
    let path = path.ok_or_else(|| format!("{} sent the download to an unknown place.", host.header()))?;
    get(other, path, limit, transfer)
}

pub fn get(host: Host, path: &str, limit: u64, transfer: &Transfer) -> Result<Vec<u8>> {
    let mut response = ask(host, path, transfer)?;
    if response.status != 200 {
        return Err(format!("{} answered with status {}.", host.header(), response.status).into());
    }
    let mut data = Vec::new();
    let mut buf = vec![0; 64 << 10];
    loop {
        let n = response.body.read(&mut buf).map_err(|e| unreachable(host, &e))?;
        if n == 0 {
            return Ok(data);
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() as u64 > limit {
            return Err("The download is larger than it should be.".into());
        }
        transfer.received.fetch_add(n as u64, Ordering::Relaxed);
    }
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
        let signature = get(host, SIGNATURE, signature::LIMIT as u64, transfer)?;
        let packed = get(host, INDEX, MAX_PACKED, transfer)?;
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
    pub questions: Vec<String>,
}

/// Download, check and read every pick. One failure adds nothing.
pub fn libraries(host: Host, picks: &[Pick], transfer: &Transfer) -> Result<Fetched> {
    let mut out = Fetched { imported: vec![], questions: vec![] };
    for Pick { label, release } in picks {
        let bytes = get(host, &release.path, release.size, transfer).map_err(|e| format!("{label}: {e}"))?;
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
            Reading::Confirm(questions) => {
                let named = |q| if picks.len() > 1 { format!("{label}: {q}") } else { q };
                // Adding runs nothing, and the trust prompt lists these includes before the first build.
                let questions = questions.into_iter().filter(|q| !q.starts_with(REVIEW));
                out.questions.extend(questions.map(named));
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

    /// Answers one connection per reply, in order, and returns the requested paths.
    fn server(replies: Vec<Vec<u8>>) -> (Host, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let host = Host::Loopback(listener.local_addr().unwrap().port());
        let handle = thread::spawn(move || {
            let mut paths = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap();
                let text = String::from_utf8_lossy(&request[..n]);
                paths.push(text.split(' ').nth(1).unwrap().to_owned());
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
        assert_eq!(fetched.questions.len(), 1, "includes are left to the trust prompt");
        assert_eq!(fetched.imported[0].warnings.len(), 1);
        assert!(fetched.questions[0].starts_with("B 1.0.0: b.h is not UTF-8"), "{:?}", fetched.questions);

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

    #[test]
    fn a_redirect_is_only_followed_to_the_known_host() {
        let to = |location: &str| {
            format!("HTTP/1.1 302 Found\r\nContent-Length: 2\r\nLocation: {location}\r\n\r\nno").into_bytes()
        };
        let (files, paths) = server(vec![ok(b"tool")]);
        let place = format!("https://{}/a?sig=x%2F", files.header());
        let transfer = Transfer::default();
        assert_eq!(get_redirected(server(vec![to(&place)]).0, files, "/x", 9, &transfer).unwrap(), b"tool");
        assert_eq!(paths.join().unwrap(), ["/a?sig=x%2F"]);
        assert_eq!(transfer.received.load(Ordering::Relaxed), 4);
        for wrong in [
            "https://evil.example/a",
            "/a",
            "",
            &format!("https://{}.evil/a", files.header()),
            &format!("{place} b"),
        ] {
            let error = get_redirected(server(vec![to(wrong)]).0, files, "/x", 9, &transfer).unwrap_err();
            assert!(error.to_string().contains("unknown place"), "{wrong}: {error}");
        }
        let error = get_redirected(server(vec![ok(b"tool")]).0, files, "/x", 9, &transfer).unwrap_err();
        assert!(error.to_string().contains("status 200"));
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
                    println!("{} · same={same} · {:?}", l.label(), f.questions);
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
