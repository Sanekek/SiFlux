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
