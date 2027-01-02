//! Minimal HTTP/1.1 client. Plain HTTP only reaches this machine's loopback
//! interface. Remote hosts always use TLS with the system's root certificates. They are fixed names, or come
//! from a list of boards that the user chose. No proxies or cookies, and redirects are only reported.
use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host<'a> {
    Loopback(u16),
    /// A host name and port, verified over TLS.
    Https(&'a str, u16),
}

impl Host<'_> {
    pub fn header(self) -> String {
        match self {
            Self::Loopback(port) => format!("127.0.0.1:{port}"),
            Self::Https(name, 443) => name.to_owned(),
            Self::Https(name, port) => format!("{name}:{port}"),
        }
    }
}

/// A web address. Only those with HTTPS exist here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    name: String,
    port: u16,
    /// With what follows the question mark.
    pub path: String,
}

impl Address {
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.trim();
        let start = rest.get(..8).filter(|start| start.eq_ignore_ascii_case("https://"))?;
        let rest = rest[start.len()..].split('#').next()?;
        let (host, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let (name, port) = match host.split_once(':') {
            Some((name, port)) => (name, port.parse().ok().filter(|port| *port > 0)?),
            None => (host, 443),
        };
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-');
        if name.is_empty() || name.len() > 253 || !name.bytes().all(plain) || path.len() > 4096 {
            return None;
        }
        let mut out = String::from(if path.starts_with('/') { "" } else { "/" });
        for b in path.bytes() {
            if b.is_ascii_control() || b == b'\\' {
                return None;
            }
            if b.is_ascii_graphic() { out.push(b.into()) } else { out += &format!("%{b:02X}") }
        }
        Some(Self { name: name.to_ascii_lowercase(), port, path: out })
    }

    /// For people to read, and to open it again.
    pub fn url(&self) -> String {
        let port = if self.port == 443 { String::new() } else { format!(":{}", self.port) };
        format!("https://{}{port}{}", self.name, self.path)
    }

    /// Where a redirect from here goes.
    pub fn follow(host: Host, location: &str) -> Option<Self> {
        if location.starts_with('/') && !location.starts_with("//") {
            Self::parse(&format!("https://{}{location}", host.header()))
        } else {
            Self::parse(location)
        }
    }

    pub fn host(&self) -> Host<'_> {
        // Servers of the tests have no certificate.
        if cfg!(test) && self.name == "127.0.0.1" {
            return Host::Loopback(self.port);
        }
        Host::Https(&self.name, self.port)
    }
}

enum Socket {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Socket {
    fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain(s) => s,
            Self::Tls(s) => s.get_ref(),
        }
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(buf),
            Self::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}

/// TLS 1.2+ with the ring provider and the system trust store, built once.
fn tls() -> io::Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            let (added, _) = roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            if added == 0 {
                return Err("No system CA certificates found. Install ca-certificates.".into());
            }
            // rustls deprecates ring because it lacks post-quantum key exchange.
            // Classical TLS 1.2/1.3 stays supported; aws-lc-rs would add a CMake C build.
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Ok(Arc::new(config))
        })
        .clone()
        .map_err(io::Error::other)
}

// Connecting and the handshake block for at most `budget.connect` per step.
// Name resolution uses the system resolver and cannot be cancelled.
fn connect(host: Host, budget: Budget) -> io::Result<Socket> {
    let (name, port) = match host {
        Host::Loopback(port) => {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            return match TcpStream::connect_timeout(&address, budget.connect) {
                // Windows retries a closed port for about two seconds before it reports a refusal.
                // A listening port answers at once, so running out of time means the same.
                Err(e) if cfg!(windows) && e.kind() == io::ErrorKind::TimedOut => {
                    Err(io::ErrorKind::ConnectionRefused.into())
                }
                result => Ok(Socket::Plain(result?)),
            };
        }
        Host::Https(name, port) => (name, port),
    };
    let config = tls()?;
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for address in (name, port).to_socket_addrs()? {
        let mut tcp = match TcpStream::connect_timeout(&address, budget.connect) {
            Ok(tcp) => tcp,
            Err(e) => {
                last = e;
                continue;
            }
        };
        tcp.set_read_timeout(Some(budget.connect))?;
        tcp.set_write_timeout(Some(budget.connect))?;
        let server =
            ServerName::try_from(name.to_owned()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut conn = ClientConnection::new(config, server).map_err(io::Error::other)?;
        while conn.is_handshaking() {
            conn.complete_io(&mut tcp)?;
        }
        return Ok(Socket::Tls(Box::new(StreamOwned::new(conn, tcp))));
    }
    Err(last)
}

const HEADER_LINE: u64 = 8192;
const HEADERS: usize = 100;
const POLL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub struct Budget {
    pub connect: Duration,
    /// Longest silence between received bytes.
    pub idle: Duration,
    pub total: Duration,
}

pub fn stopped() -> io::Error {
    io::Error::other("Stopped")
}

pub fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "timed out")
}

// Short socket timeouts let a blocked read notice cancellation and deadlines.
// Never surface ErrorKind::Interrupted: std read loops silently retry it.
struct Conn<'a> {
    stream: Socket,
    stop: &'a AtomicBool,
    deadline: Instant,
    idle: Duration,
    last: Instant,
}

impl Read for Conn<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            match self.stream.read(buf) {
                Ok(n) => {
                    self.last = Instant::now();
                    return Ok(n);
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    let now = Instant::now();
                    if now >= self.deadline || now.duration_since(self.last) >= self.idle {
                        return Err(timed_out());
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

struct Chunked<R> {
    inner: R,
    left: u64,
    done: bool,
}

impl<R: BufRead> Chunked<R> {
    fn line(&mut self) -> io::Result<Vec<u8>> {
        let mut line = Vec::new();
        (&mut self.inner).take(HEADER_LINE).read_until(b'\n', &mut line)?;
        if line.pop() != Some(b'\n') {
            return Err(invalid());
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(line)
    }
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let line = self.line()?;
            let size = line.split(|&c| c == b';').next().unwrap_or_default();
            let size = std::str::from_utf8(size).map_err(|_| invalid())?.trim();
            self.left = u64::from_str_radix(size, 16).map_err(|_| invalid())?;
            if self.left == 0 {
                // Discard trailers up to the terminating blank line.
                for _ in 0..HEADERS {
                    if self.line()?.is_empty() {
                        self.done = true;
                        return Ok(0);
                    }
                }
                return Err(invalid());
            }
        }
        let want = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        if self.left == 0 && !self.line()?.is_empty() {
            return Err(invalid());
        }
        Ok(n)
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP response")
}

pub struct Response<'a> {
    pub status: u16,
    /// Where it is instead, as the server says.
    pub location: Option<String>,
    pub content_length: Option<u64>,
    pub body: Box<dyn BufRead + 'a>,
}

struct Head {
    status: u16,
    chunked: bool,
    length: Option<u64>,
    location: Option<String>,
}

fn head<R: BufRead>(reader: &mut R) -> io::Result<Head> {
    let mut line = Vec::new();
    let mut next = |line: &mut Vec<u8>| -> io::Result<()> {
        line.clear();
        reader.take(HEADER_LINE).read_until(b'\n', line)?;
        if line.pop() != Some(b'\n') {
            return Err(invalid());
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(())
    };
    loop {
        next(&mut line)?;
        let text = std::str::from_utf8(&line).map_err(|_| invalid())?;
        let mut parts = text.splitn(3, ' ');
        let (Some(version), Some(code)) = (parts.next(), parts.next()) else {
            return Err(invalid());
        };
        if !version.starts_with("HTTP/1.") || code.len() != 3 {
            return Err(invalid());
        }
        let status: u16 = code.parse().map_err(|_| invalid())?;
        let (mut chunked, mut length, mut location) = (false, None, None);
        let mut count = 0;
        loop {
            next(&mut line)?;
            if line.is_empty() {
                break;
            }
            count += 1;
            if count > HEADERS {
                return Err(invalid());
            }
            let text = std::str::from_utf8(&line).map_err(|_| invalid())?;
            let (name, value) = text.split_once(':').ok_or_else(invalid)?;
            let value = value.trim();
            if name.eq_ignore_ascii_case("transfer-encoding") {
                chunked = value.rsplit(',').next().is_some_and(|v| v.trim().eq_ignore_ascii_case("chunked"));
                if !chunked {
                    return Err(invalid());
                }
            } else if name.eq_ignore_ascii_case("content-length") {
                let n = value.parse().map_err(|_| invalid())?;
                if length.is_some_and(|old| old != n) {
                    return Err(invalid());
                }
                length = Some(n);
            } else if name.eq_ignore_ascii_case("location") {
                location = Some(value.to_owned());
            }
        }
        // Interim responses carry no body.
        if (100..200).contains(&status) {
            continue;
        }
        if chunked && length.is_some() {
            return Err(invalid());
        }
        return Ok(Head { status, chunked, length, location });
    }
}

/// Sends one request with `Connection: close` and returns the framed body.
/// Header values may hold credentials; the request buffer is wiped after use.
pub fn send<'a>(
    host: Host,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    stop: &'a AtomicBool,
    budget: Budget,
) -> io::Result<Response<'a>> {
    debug_assert!(path.starts_with('/') && !path.contains(['\r', '\n', ' ']));
    if headers
        .iter()
        .any(|(k, v)| !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') || v.contains(['\r', '\n']))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if stop.load(Ordering::Relaxed) {
        return Err(stopped());
    }
    let mut stream = connect(host, budget)?;
    stream.tcp().set_write_timeout(Some(budget.connect.max(Duration::from_secs(5))))?;
    let line = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: siflux\r\nAccept: */*\r\nConnection: close\r\n",
        host.header()
    );
    // Room for all of it, so that the buffer never moves and leaves a copy of a key behind.
    let size: usize = headers.iter().map(|(name, value)| name.len() + value.len() + 4).sum();
    let mut request = Vec::with_capacity(line.len() + size + 128);
    request.extend_from_slice(line.as_bytes());
    for text in headers.iter().flat_map(|(name, value)| [*name, ": ", *value, "\r\n"]) {
        request.extend_from_slice(text.as_bytes());
    }
    if let Some(body) = body {
        request.extend_from_slice(
            format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()).as_bytes(),
        );
    }
    request.extend_from_slice(b"\r\n");
    let written = stream.write_all(&request);
    request.zeroize();
    written?;
    if let Some(body) = body {
        stream.write_all(body)?;
    }
    stream.flush()?;
    stream.tcp().set_read_timeout(Some(POLL))?;
    let now = Instant::now();
    let conn = Conn { stream, stop, deadline: now + budget.total, idle: budget.idle, last: now };
    let mut reader = BufReader::new(conn);
    let Head { status, chunked, length, location } = head(&mut reader)?;
    let body: Box<dyn BufRead + 'a> = if chunked {
        Box::new(BufReader::new(Chunked { inner: reader, left: 0, done: false }))
    } else if let Some(n) = length {
        Box::new(reader.take(n))
    } else {
        Box::new(reader)
    };
    Ok(Response { status, location, content_length: length, body })
}

/// Reads at most `limit` bytes of a complete body.
pub fn read_all(body: &mut dyn BufRead, limit: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    body.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::Error::other("response too large"));
    }
    Ok(data)
}

#[cfg(test)]
pub mod tests;
