//! A small blocking client for the session bus of a Linux desktop (D-Bus): calls, their answers
//! and signals. It knows only the types that the password store uses.
use std::{
    env,
    io::{ErrorKind, Read, Write},
    os::{
        fd::AsRawFd,
        linux::net::SocketAddrExt,
        unix::{
            ffi::{OsStrExt, OsStringExt},
            net::{SocketAddr, UnixStream},
        },
    },
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// The bus itself allows more, but no answer of a password store about our own keys comes close.
const MAX_MESSAGE: usize = 1 << 20;
const PATIENCE: Duration = Duration::from_secs(20);
/// The bus itself. No other program can send under this name, nor under the address of another.
const DAEMON: &str = "org.freedesktop.DBus";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// There is no bus, so there is no desktop either.
    NoBus,
    /// SiFlux closes and no longer waits.
    Stopped,
    TimedOut,
    /// The other side does not follow the protocol, or hung up.
    Broken,
    /// The name and the text of an error that the other side sent.
    Refused(String, String),
}

/// Writes the body of a message.
pub struct Writer(pub Zeroizing<Vec<u8>>);

impl Default for Writer {
    fn default() -> Self {
        // Room for every message with a key in it, so that none leaves a copy behind when it grows.
        Self(Zeroizing::new(Vec::with_capacity(8192)))
    }
}

impl Writer {
    pub fn align(&mut self, to: usize) -> &mut Self {
        while !self.0.len().is_multiple_of(to) {
            self.0.push(0);
        }
        self
    }
    pub fn byte(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }
    pub fn number(&mut self, value: u32) -> &mut Self {
        self.align(4).0.extend(value.to_le_bytes());
        self
    }
    /// Text or the path of an object.
    pub fn text(&mut self, value: &str) -> &mut Self {
        self.number(value.len() as u32).0.extend(value.as_bytes());
        self.byte(0)
    }
    pub fn signature(&mut self, value: &str) -> &mut Self {
        self.byte(value.len() as u8).0.extend(value.as_bytes());
        self.byte(0)
    }
    pub fn bytes(&mut self, value: &[u8]) -> &mut Self {
        self.number(value.len() as u32).0.extend(value);
        self
    }
    /// An array whose elements start at multiples of `to`.
    pub fn array(&mut self, to: usize, elements: impl FnOnce(&mut Self)) -> &mut Self {
        self.number(0);
        let length = self.0.len() - 4;
        self.align(to);
        let start = self.0.len();
        elements(self);
        let size = (self.0.len() - start) as u32;
        self.0[length..length + 4].copy_from_slice(&size.to_le_bytes());
        self
    }
}

/// Reads what [`Writer`] writes.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(size).ok_or(Error::Broken)?;
        let bytes = self.bytes.get(self.at..end).ok_or(Error::Broken)?;
        self.at = end;
        Ok(bytes)
    }
    pub fn align(&mut self, to: usize) -> Result<()> {
        self.take(self.at.next_multiple_of(to) - self.at).map(|_| ())
    }
    pub fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn number(&mut self) -> Result<u32> {
        self.align(4)?;
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("four bytes")))
    }
    fn words(&mut self, size: usize) -> Result<&'a str> {
        let text = std::str::from_utf8(self.take(size)?).map_err(|_| Error::Broken)?;
        if self.byte()? == 0 { Ok(text) } else { Err(Error::Broken) }
    }
    pub fn text(&mut self) -> Result<&'a str> {
        let size = self.number()? as usize;
        self.words(size)
    }
    pub fn signature(&mut self) -> Result<&'a str> {
        let size = self.byte()?.into();
        self.words(size)
    }
    pub fn bytes(&mut self) -> Result<&'a [u8]> {
        let size = self.number()? as usize;
        self.take(size)
    }
    pub fn texts(&mut self) -> Result<Vec<String>> {
        let size = self.number()? as usize;
        let end = self.at.checked_add(size).filter(|end| *end <= self.bytes.len()).ok_or(Error::Broken)?;
        let mut all = vec![];
        while self.at < end {
            all.push(self.text()?.to_owned());
        }
        if self.at == end { Ok(all) } else { Err(Error::Broken) }
    }
}

pub const CALL: u8 = 1;
pub const ANSWER: u8 = 2;
pub const FAILURE: u8 = 3;
pub const SIGNAL: u8 = 4;

/// One message. Empty texts are not sent.
#[derive(Default)]
pub struct Message {
    pub kind: u8,
    pub serial: u32,
    /// The call that this answers.
    pub answers: u32,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub error: String,
    pub to: String,
    pub from: String,
    pub signature: String,
    pub body: Zeroizing<Vec<u8>>,
}

impl Message {
    pub fn body(&self, signature: &str) -> Result<Reader<'_>> {
        if self.signature == signature { Ok(Reader::new(&self.body)) } else { Err(Error::Broken) }
    }

    pub fn encode(&self) -> Writer {
        let mut out = Writer::default();
        out.byte(b'l').byte(self.kind).byte(0).byte(1).number(self.body.len() as u32).number(self.serial);
        out.array(8, |out| {
            let texts = [
                (1, "o", &self.path),
                (2, "s", &self.interface),
                (3, "s", &self.member),
                (4, "s", &self.error),
                (6, "s", &self.to),
                (7, "s", &self.from),
            ];
            for (code, kind, text) in texts.into_iter().filter(|(.., text)| !text.is_empty()) {
                out.align(8).byte(code).signature(kind).text(text);
            }
            if self.answers != 0 {
                out.align(8).byte(5).signature("u").number(self.answers);
            }
            if !self.signature.is_empty() {
                out.align(8).byte(8).signature("g").signature(&self.signature);
            }
        });
        out.align(8).0.extend_from_slice(&self.body);
        out
    }

    /// Reads one message. `fill` reads exactly as many bytes as fit.
    pub fn read(mut fill: impl FnMut(&mut [u8]) -> Result<()>) -> Result<Self> {
        let mut start = [0; 16];
        fill(&mut start)?;
        let number = |at: usize| u32::from_le_bytes(start[at..at + 4].try_into().expect("four bytes")) as usize;
        let (size, fields) = (number(4), number(12));
        if start[0] != b'l' || start[3] != 1 || size > MAX_MESSAGE || fields > MAX_MESSAGE {
            return Err(Error::Broken);
        }
        let mut header = vec![0; fields.next_multiple_of(8)];
        fill(&mut header)?;
        let mut body = Zeroizing::new(vec![0; size]);
        fill(&mut body)?;
        let mut message = Self { kind: start[1], serial: number(8) as u32, body, ..Self::default() };
        let mut reader = Reader::new(&header[..fields]);
        while reader.at < fields {
            reader.align(8)?;
            let code = reader.byte()?;
            match (code, reader.signature()?) {
                (code, "s" | "o") => {
                    let text = reader.text()?.to_owned();
                    match code {
                        1 => message.path = text,
                        2 => message.interface = text,
                        3 => message.member = text,
                        4 => message.error = text,
                        6 => message.to = text,
                        7 => message.from = text,
                        _ => (),
                    }
                }
                (8, "g") => message.signature = reader.signature()?.to_owned(),
                (code, "u") => {
                    let number = reader.number()?;
                    if code == 5 {
                        message.answers = number;
                    }
                }
                _ => return Err(Error::Broken),
            }
        }
        Ok(message)
    }
}

/// Where the session bus listens.
fn addresses() -> Vec<SocketAddr> {
    let Some(list) = env::var_os("DBUS_SESSION_BUS_ADDRESS").filter(|list| !list.is_empty()) else {
        let folder = env::var_os("XDG_RUNTIME_DIR").filter(|folder| !folder.is_empty());
        return folder
            .and_then(|f| SocketAddr::from_pathname(Path::new(&f).join("bus")).ok())
            .into_iter()
            .collect();
    };
    list.as_bytes().split(|b| *b == b';').filter_map(address).collect()
}

fn address(text: &[u8]) -> Option<SocketAddr> {
    text.strip_prefix(b"unix:")?.split(|b| *b == b',').find_map(|pair| {
        let at = pair.iter().position(|b| *b == b'=')?;
        let value = unescape(&pair[at + 1..])?;
        match &pair[..at] {
            b"path" => SocketAddr::from_pathname(std::ffi::OsString::from_vec(value)).ok(),
            b"abstract" => SocketAddr::from_abstract_name(value).ok(),
            _ => None,
        }
    })
}

/// Resolves `%20` and the like.
fn unescape(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut rest = text.iter();
    while let Some(byte) = rest.next() {
        out.push(if *byte == b'%' {
            let mut digit = || char::from(*rest.next()?).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            *byte
        });
    }
    Some(out)
}

/// The user that runs the other end.
fn owner(stream: &UnixStream) -> Option<libc::uid_t> {
    let mut peer = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the socket is open, and both pointers are to values of the size that is given.
    let code = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &raw mut size,
        )
    };
    (code == 0 && size as usize == size_of::<libc::ucred>()).then_some(peer.uid)
}

pub struct Bus<'a> {
    stream: UnixStream,
    stop: &'a AtomicBool,
    serial: u32,
    /// Signals that came while something else was awaited.
    signals: Vec<Message>,
}

impl<'a> Bus<'a> {
    pub fn connect(stop: &'a AtomicBool) -> Result<Self> {
        let stream = addresses().iter().find_map(|address| UnixStream::connect_addr(address).ok());
        // SAFETY: geteuid only returns a number.
        Self::start(stream.ok_or(Error::NoBus)?, unsafe { libc::geteuid() }, stop)
    }

    /// Signs in as `user`. The bus asks the system whether that is true.
    pub fn start(stream: UnixStream, user: libc::uid_t, stop: &'a AtomicBool) -> Result<Self> {
        let pause = Some(Duration::from_millis(100));
        if stream.set_read_timeout(pause).and(stream.set_write_timeout(Some(PATIENCE))).is_err() {
            return Err(Error::Broken);
        }
        let mut bus = Self { stream, stop, serial: 0, signals: vec![] };
        // An address that is no longer in use can belong to somebody else by now.
        if owner(&bus.stream) != Some(user) {
            return Err(Error::NoBus);
        }
        let user = user.to_string();
        let user: String = user.bytes().map(|digit| format!("{digit:02x}")).collect();
        bus.send(format!("\0AUTH EXTERNAL {user}\r\n").as_bytes())?;
        let (mut line, end) = (vec![], Instant::now() + PATIENCE);
        while !line.ends_with(b"\r\n") {
            let mut byte = [0];
            bus.fill(&mut byte, end)?;
            line.extend(byte);
            if line.len() > 512 {
                return Err(Error::Broken);
            }
        }
        if !line.starts_with(b"OK ") {
            return Err(Error::NoBus);
        }
        bus.send(b"BEGIN\r\n")?;
        bus.daemon("Hello", "", |_| ())?;
        Ok(bus)
    }

    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream.write_all(bytes).map_err(|_| Error::Broken)
    }

    fn fill(&mut self, mut buffer: &mut [u8], end: Instant) -> Result<()> {
        while !buffer.is_empty() {
            if self.stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            match self.stream.read(buffer) {
                Ok(0) => return Err(Error::Broken),
                Ok(size) => buffer = &mut buffer[size..],
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if Instant::now() > end {
                        return Err(Error::TimedOut);
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => (),
                Err(_) => return Err(Error::Broken),
            }
        }
        Ok(())
    }

    fn receive(&mut self, end: Instant) -> Result<Message> {
        // A program that never stops sending must not keep us here either.
        if Instant::now() > end {
            return Err(Error::TimedOut);
        }
        Message::read(|buffer| self.fill(buffer, end))
    }

    /// Calls a method and waits for its answer. `to` has to be an address and not a name: only then
    /// does the bus vouch that the answer comes from there.
    pub fn call(
        &mut self,
        (to, path): (&str, &str),
        (interface, member): (&str, &str),
        signature: &str,
        body: impl FnOnce(&mut Writer),
    ) -> Result<Message> {
        self.serial += 1;
        let mut written = Writer::default();
        body(&mut written);
        let call = Message {
            kind: CALL,
            serial: self.serial,
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            to: to.into(),
            signature: signature.into(),
            body: written.0,
            ..Message::default()
        };
        self.send(&call.encode().0)?;
        let end = Instant::now() + PATIENCE;
        loop {
            let message = self.receive(end)?;
            match message.kind {
                // The bus itself says so when the other program is gone.
                FAILURE if message.from != to && message.from != DAEMON => (),
                ANSWER if message.from != to => (),
                ANSWER if message.answers == self.serial => return Ok(message),
                FAILURE if message.answers == self.serial => {
                    let text = message.body("s").and_then(|mut body| Ok(body.text()?.to_owned()));
                    return Err(Error::Refused(message.error, text.unwrap_or_default()));
                }
                SIGNAL if self.signals.len() < 64 => self.signals.push(message),
                _ => (),
            }
        }
    }

    /// Asks the bus itself.
    pub fn daemon(&mut self, member: &str, signature: &str, body: impl FnOnce(&mut Writer)) -> Result<Message> {
        self.call((DAEMON, "/org/freedesktop/DBus"), (DAEMON, member), signature, body)
    }

    /// The address of the program with this name. It starts if it is installed and does not run yet.
    pub fn find(&mut self, name: &str) -> Result<Option<String>> {
        let named = |out: &mut Writer| {
            out.text(name);
        };
        if self.daemon("NameHasOwner", "s", named)?.body("b")?.number()? == 0 {
            let names = self.daemon("ListActivatableNames", "", |_| ())?.body("as")?.texts()?;
            if !names.iter().any(|installed| installed == name) {
                return Ok(None);
            }
            self.daemon("StartServiceByName", "su", |out| {
                out.text(name).number(0);
            })?;
        }
        Ok(Some(self.daemon("GetNameOwner", "s", named)?.body("s")?.text()?.to_owned()))
    }

    /// Waits until a signal comes that `wanted` accepts.
    pub fn signal(&mut self, patience: Duration, wanted: impl Fn(&Message) -> bool) -> Result<Message> {
        if let Some(at) = self.signals.iter().position(&wanted) {
            return Ok(self.signals.swap_remove(at));
        }
        let end = Instant::now() + patience;
        loop {
            let message = self.receive(end)?;
            if message.kind == SIGNAL && wanted(&message) {
                return Ok(message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_way_and_bad_ones_are_refused() {
        let mut body = Writer::default();
        body.array(4, |out| {
            out.text("/a").text("/länger");
        });
        body.byte(1).bytes(b"\0key");
        let sent = Message {
            kind: ANSWER,
            serial: 7,
            answers: 3,
            from: ":1.5".into(),
            signature: "aoyay".into(),
            body: body.0,
            ..Message::default()
        };
        let bytes = sent.encode().0;
        let read = |bytes: &[u8]| {
            let mut rest = bytes;
            Message::read(|buffer| rest.read_exact(buffer).map_err(|_| Error::Broken))
        };
        let got = read(&bytes).unwrap();
        assert_eq!((got.kind, got.serial, got.answers, &*got.from), (ANSWER, 7, 3, ":1.5"));
        assert!(got.body("s").is_err());
        let mut body = got.body("aoyay").unwrap();
        assert_eq!(body.texts().unwrap(), ["/a", "/länger"]);
        assert_eq!((body.byte().unwrap(), body.bytes().unwrap()), (1, &b"\0key"[..]));
        assert!(body.byte().is_err());
        // Cut or damaged anywhere, it gives an error or other values, but never a panic.
        for at in 0..bytes.len() {
            assert!(read(&bytes[..at]).is_err());
            for value in [0, 1, 0x7f, 0xff] {
                let mut bad = bytes.to_vec();
                bad[at] = value;
                if let Ok(message) = read(&bad) {
                    let mut body = Reader::new(&message.body);
                    let _ = body.texts().and_then(|_| body.byte()).and_then(|_| body.bytes());
                }
            }
        }
    }

    #[test]
    fn addresses_of_the_bus_are_understood() {
        let path = |text: &str| Some(address(text.as_bytes())?.as_pathname()?.to_str()?.to_owned());
        assert_eq!(path("unix:path=/run/user/1000/bus").unwrap(), "/run/user/1000/bus");
        assert_eq!(path("unix:guid=12,path=/tmp/a%20b%c3%bc").unwrap(), "/tmp/a bü");
        let hidden = address(b"unix:abstract=/tmp/dbus-1,guid=2").unwrap();
        assert_eq!(hidden.as_abstract_name(), Some(&b"/tmp/dbus-1"[..]));
        for bad in ["", "unix:", "tcp:host=localhost,port=1", "unix:path=/a%2", "unix:path=/a%zz"] {
            assert!(address(bad.as_bytes()).is_none(), "{bad}");
        }
    }
}
