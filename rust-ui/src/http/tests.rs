use super::*;
use std::{net::TcpListener, thread};

pub const QUICK: Budget =
    Budget { connect: Duration::from_secs(1), idle: Duration::from_millis(600), total: Duration::from_secs(3) };

fn serve_connection(stream: &mut std::net::TcpStream, reply: &[u8]) -> Vec<u8> {
    stream.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let mut request = Vec::new();
    let mut buf = [0; 65536];
    // Read the head, then any announced body, so Windows never sends TCP RST on close.
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        request.extend_from_slice(&buf[..n]);
        if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .map_or(0, |n| n.trim().parse::<usize>().unwrap());
            if request.len() >= end + 4 + length {
                break;
            }
        }
    }
    for part in reply.split_inclusive(|&c| c == 0xff) {
        let part = part.strip_suffix(&[0xff]).unwrap_or(part);
        if stream.write_all(part).is_err() {
            break;
        }
        // 0xff never occurs in UTF-8 and marks a pause in tests.
        if part.len() < reply.len() {
            thread::sleep(Duration::from_millis(200));
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Write);
    request
}

/// Serves one connection with a canned reply and returns the received request.
pub fn serve(reply: impl Into<Vec<u8>>) -> (u16, thread::JoinHandle<Vec<u8>>) {
    let reply = reply.into();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        serve_connection(&mut stream, &reply)
    });
    (port, handle)
}

/// Serves a sequence of connections with canned replies and returns each received request.
pub fn serve_all(replies: Vec<Vec<u8>>) -> (u16, thread::JoinHandle<Vec<Vec<u8>>>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let mut requests = Vec::with_capacity(replies.len());
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            requests.push(serve_connection(&mut stream, &reply));
        }
        requests
    });
    (port, handle)
}

fn body(reply: &str, limit: u64) -> io::Result<(u16, Vec<u8>)> {
    let (port, server) = serve(reply);
    let stop = AtomicBool::default();
    let result = send(Host::Loopback(port), "GET", "/x", &[], None, &stop, QUICK).and_then(|mut r| {
        let data = read_all(&mut r.body, limit)?;
        Ok((r.status, data))
    });
    let request = String::from_utf8(server.join().unwrap()).unwrap();
    assert!(request.starts_with("GET /x HTTP/1.1\r\nHost: 127.0.0.1:"));
    result
}

#[test]
fn only_plain_https_addresses_count() {
    let read = |url: &str| Address::parse(url).map(|a| (a.host().header(), a.path));
    let is = |url: &str, host: &str, path: &str| assert_eq!(read(url), Some((host.into(), path.into())), "{url}");
    is("https://example.org/a/b.json", "example.org", "/a/b.json");
    is(" HTTPS://Example.org:8443 \n", "example.org:8443", "/");
    is("https://example.org?x=1&y=%20#part", "example.org", "/?x=1&y=%20");
    is("https://example.org/a b/µ", "example.org", "/a%20b/%C2%B5");
    // What people read opens the same place again.
    for (typed, url) in [
        (" HTTPS://Example.org:443?x=1#part", "https://example.org/?x=1"),
        ("https://example.org:8443/a b/%20", "https://example.org:8443/a%20b/%20"),
    ] {
        let address = Address::parse(typed).unwrap();
        assert_eq!(address.url(), url);
        assert_eq!(Address::parse(url), Some(address));
    }
    for odd in [
        "",
        "https://",
        "http://example.org/",
        "example.org/a",
        "file:///etc/passwd",
        "https://a@example.org/",
        "https://exämple.org/",
        "https://example.org:x/",
        "https://example.org:0/",
        "https://example.org:/",
        "https://example.org/\r\nHost: x",
        "https://example.org/a\\b",
        "https:///a",
        "µµµµhttps://",
    ] {
        assert_eq!(read(odd), None, "{odd}");
    }
    let long = format!("https://example.org/{}", "a".repeat(5000));
    assert_eq!(read(&long), None);
    let from = Address::parse("https://example.org:444/a").unwrap();
    let follow = |to: &str| Address::follow(from.host(), to).map(|a| a.host().header() + &a.path);
    assert_eq!(follow("/b").unwrap(), "example.org:444/b");
    assert_eq!(follow("https://other.org/b?c").unwrap(), "other.org/b?c");
    for odd in ["//other.org/b", "http://other.org/b", "b", "ftp://x/"] {
        assert_eq!(follow(odd), None, "{odd}");
    }
}

#[test]
fn frames_length_chunked_and_closed_bodies() {
    let ok = |reply: &str| body(reply, 64).unwrap();
    assert_eq!(ok("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello world"), (200, b"hello".to_vec()));
    assert_eq!(
        ok(
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5;x=1\r\nhello\r\n6\r\n world\r\n0\r\nT: 1\r\n\r\n"
        ),
        (200, b"hello world".to_vec())
    );
    assert_eq!(ok("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.0 404 Not Found\r\n\r\nµ"), (404, "µ".into()));
}

#[test]
fn rejects_malformed_ambiguous_and_oversized_responses() {
    for reply in [
        "garbage\r\n\r\n",
        "HTTP/1.1 2000 OK\r\n\r\n",
        "HTTP/2 200 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nno colon\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab",
        "HTTP/1.1 200 OK\r\n\r\nthis body is longer than sixty-four bytes, so the bounded read must reject it",
    ] {
        assert!(body(reply, 64).is_err(), "{reply}");
    }
    let long = format!("HTTP/1.1 200 OK\r\nX: {}\r\n\r\n", "a".repeat(9000));
    assert!(body(&long, 64).is_err());
}

#[test]
fn stops_and_times_out_while_waiting() {
    let (port, server) = serve(b"HTTP/1.1 200 OK\r\n\xff\xff\xff\xff\xff\r\n".to_vec());
    let start = Instant::now();
    let stop = AtomicBool::default();
    let budget = Budget { idle: Duration::from_millis(100), ..QUICK };
    let headers = [("x-api-key", "secret")];
    let error = send(Host::Loopback(port), "POST", "/slow", &headers, Some(b"{}"), &stop, budget).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(start.elapsed() < Duration::from_secs(1));
    let request = String::from_utf8(server.join().unwrap()).unwrap();
    assert!(request.contains("Content-Length: 2\r\n") && request.ends_with("\r\n\r\n{}"));
    assert!(request.contains("\r\nx-api-key: secret\r\n"));
    for bad in [[("x-api-key", "a\r\nX: 1")], [("bad header", "1")]] {
        let error = send(Host::Loopback(port), "GET", "/", &bad, None, &stop, QUICK).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    let stop = AtomicBool::new(true);
    assert_eq!(
        send(Host::Loopback(port), "GET", "/", &[], None, &stop, QUICK).err().unwrap().to_string(),
        "Stopped"
    );
    // Nothing listens on a port that was just released.
    let unused = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let stop = AtomicBool::default();
    let error = send(Host::Loopback(unused), "GET", "/", &[], None, &stop, QUICK).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
}

#[test]
fn remote_hosts_require_a_verified_tls_handshake() {
    assert!(tls().is_ok(), "system CA certificates are required");
    assert_eq!(Host::Https("api.example.org", 443).header(), "api.example.org");
    // A plain HTTP server never satisfies a TLS host, and nothing falls back.
    let (port, server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
    let stop = AtomicBool::default();
    let error =
        send(Host::Https("localhost", port), "GET", "/", &[("x-api-key", "k")], None, &stop, QUICK).err().unwrap();
    assert_ne!(error.kind(), io::ErrorKind::ConnectionRefused, "{error}");
    let request = server.join().unwrap();
    assert!(!String::from_utf8_lossy(&request).contains("x-api-key"));
}
