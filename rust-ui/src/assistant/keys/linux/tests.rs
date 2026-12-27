//! A desktop bus with a password store on it, small enough to see through.
use super::{
    super::bus::{ANSWER, FAILURE, SIGNAL},
    *,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    thread::{self, JoinHandle},
};

#[derive(Clone, Default)]
struct Desk {
    /// No program offers a store.
    none: bool,
    locked: bool,
    /// The user closes the question for the password.
    dismisses: bool,
    /// There is no default collection yet.
    fresh: bool,
    /// Another program answers before the store does.
    forged: bool,
    /// The store crashed after it said its address.
    gone: bool,
    key: Option<Vec<u8>>,
    /// An entry for the same key in another collection.
    other: bool,
    /// What was called, without the names of the interfaces.
    calls: Vec<String>,
}

fn path(body: &mut Writer, text: &str) {
    body.text(text);
}

/// Serves one client until it hangs up.
fn serve(stream: UnixStream, mut desk: Desk) -> Desk {
    let mut input = BufReader::new(stream.try_clone().unwrap());
    let mut output = stream;
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line).unwrap();
    assert!(line.starts_with(b"\0AUTH EXTERNAL 3") && line.ends_with(b"\r\n"));
    output.write_all(b"OK 1234\r\n").unwrap();
    line.clear();
    input.read_until(b'\n', &mut line).unwrap();
    assert_eq!(line, b"BEGIN\r\n");
    let mut serial = 0;
    while let Ok(call) = Message::read(|buffer| input.read_exact(buffer).map_err(|_| Error::Broken)) {
        desk.calls.push(call.member.clone());
        let mut body = Writer::default();
        let mut then = None;
        let mut error = "";
        let prompt = if desk.locked { "/prompt/1" } else { NOTHING };
        let signature = match &*call.member {
            "Hello" => "",
            "NameHasOwner" => {
                body.number(0);
                "b"
            }
            "StartServiceByName" => {
                assert_eq!(call.body("su").unwrap().text().unwrap(), NAME);
                body.number(1);
                "u"
            }
            "GetNameOwner" => {
                body.text(":1.9");
                "s"
            }
            "ListActivatableNames" => {
                body.array(4, |out| {
                    out.text(if desk.none { "org.example" } else { NAME });
                });
                "as"
            }
            "OpenSession" => {
                body.signature("s").text("").text("/session/1");
                "vo"
            }
            "SearchItems" => {
                let mut asked = call.body("a{ss}").unwrap();
                let size = asked.number().unwrap();
                let mut pairs = vec![];
                asked.align(8).unwrap();
                for _ in 0..2 {
                    asked.align(8).unwrap();
                    pairs.push((asked.text().unwrap(), asked.text().unwrap()));
                }
                assert_eq!(
                    (size > 40, &pairs[..]),
                    (true, &[("application", "siflux"), ("provider", "openai")][..])
                );
                let items = |out: &mut Writer, there: bool| {
                    out.array(4, |out| {
                        if there && desk.other {
                            out.text("/collection/2/1");
                        }
                        if there && desk.key.is_some() {
                            out.text("/collection/1/1");
                        }
                    });
                };
                items(&mut body, !desk.locked);
                items(&mut body, desk.locked);
                "aoao"
            }
            "Unlock" => {
                assert!(!call.body("ao").unwrap().texts().unwrap().is_empty());
                body.array(4, |_| ());
                path(&mut body, prompt);
                "aoo"
            }
            "AddMatch" => "",
            "Prompt" => {
                desk.locked = desk.dismisses;
                let mut result = Writer::default();
                result.number(desk.dismisses.into());
                if desk.fresh {
                    result.signature("o").text("/collection/new");
                } else {
                    result.signature("ao").array(4, |_| ());
                }
                then = Some(result);
                ""
            }
            "GetSecret" if desk.locked => {
                error = LOCKED;
                "s"
            }
            "GetSecret" => {
                assert_eq!(call.path, "/collection/1/1");
                body.text("/session/1").bytes(b"").bytes(desk.key.as_ref().unwrap()).text("text/plain");
                "(oayays)"
            }
            "ReadAlias" => {
                path(&mut body, if desk.fresh { NOTHING } else { "/collection/1" });
                "o"
            }
            "CreateCollection" => {
                desk.locked = true;
                body.text(NOTHING).text("/prompt/1");
                "oo"
            }
            "CreateItem" => {
                assert_eq!(call.path, if desk.fresh { "/collection/new" } else { "/collection/1" });
                desk.key = Some(secret_in(&call));
                body.text("/collection/1/1").text(NOTHING);
                "oo"
            }
            "Delete" => {
                if call.path == "/collection/2/1" {
                    desk.other = false;
                } else {
                    desk.key = None;
                }
                path(&mut body, NOTHING);
                "o"
            }
            other => panic!("unexpected {other}"),
        };
        serial += 1;
        let bus = "org.freedesktop.DBus";
        let mut from = if call.interface == bus { bus } else { ":1.9" };
        assert_eq!(call.to, from, "names can change hands, addresses cannot");
        if desk.gone && from != bus {
            (from, error) = (bus, "org.freedesktop.DBus.Error.ServiceUnknown");
        }
        let mut answer =
            Message { kind: ANSWER, serial, answers: call.serial, from: from.into(), ..Default::default() };
        if error.is_empty() {
            (answer.signature, answer.body) = (signature.into(), body.0);
        } else {
            (answer.kind, answer.error) = (FAILURE, error.into());
        }
        if desk.forged {
            let mut lie = Writer::default();
            let signature = match &*call.member {
                "OpenSession" => {
                    lie.signature("s").text("").text("/session/66");
                    "vo"
                }
                "GetSecret" => {
                    lie.text("/session/1").bytes(b"").bytes(b"sk-of-somebody").text("text/plain");
                    "(oayays)"
                }
                _ => "",
            };
            for (kind, error) in [(ANSWER, ""), (FAILURE, LOCKED)] {
                let forged = Message {
                    kind,
                    serial: 666,
                    answers: call.serial,
                    from: ":1.66".into(),
                    error: error.into(),
                    signature: signature.into(),
                    body: Zeroizing::new(lie.0.to_vec()),
                    ..Default::default()
                };
                output.write_all(&forged.encode().0).unwrap();
            }
        }
        output.write_all(&answer.encode().0).unwrap();
        if let Some(result) = then {
            // Another program must not be able to answer for the store.
            for (from, dismissed) in [(":1.66", true), (":1.9", false)] {
                let mut body = Writer::default();
                body.number(1).signature("s").text("");
                let signal = Message {
                    kind: SIGNAL,
                    serial: serial + 1,
                    path: "/prompt/1".into(),
                    interface: PROMPT.into(),
                    member: "Completed".into(),
                    from: from.into(),
                    signature: "bv".into(),
                    body: if dismissed { body.0 } else { Zeroizing::new(result.0.to_vec()) },
                    ..Default::default()
                };
                output.write_all(&signal.encode().0).unwrap();
            }
        }
    }
    desk
}

/// The key inside a new entry.
fn secret_in(call: &Message) -> Vec<u8> {
    let mut body = call.body("a{sv}(oayays)b").unwrap();
    let size = body.number().unwrap() as usize;
    body.align(8).unwrap();
    for _ in 0..size {
        body.byte().unwrap();
    }
    body.align(8).unwrap();
    assert_eq!((body.text().unwrap(), body.bytes().unwrap()), ("/session/1", &b""[..]));
    let key = body.bytes().unwrap().to_vec();
    assert_eq!((body.text().unwrap(), body.number().unwrap()), ("text/plain", 1));
    key
}

fn visit<T>(desk: Desk, act: impl FnOnce(&mut Vault) -> Result<T>) -> (Result<T>, Desk) {
    let stop = AtomicBool::new(false);
    let (client, server) = UnixStream::pair().unwrap();
    let server: JoinHandle<Desk> = thread::spawn(|| serve(server, desk));
    // SAFETY: geteuid only returns a number.
    let user = unsafe { libc::geteuid() };
    let result = Bus::start(client, user, &stop).and_then(Vault::enter).and_then(|mut vault| act(&mut vault));
    (result, server.join().unwrap())
}

#[test]
fn a_key_is_written_read_and_deleted() {
    let (result, desk) = visit(Desk::default(), |vault| vault.read("openai"));
    assert_eq!(result.unwrap(), None);
    let (result, desk) = visit(desk, |vault| vault.write("openai", "SiFlux: OpenAI API key", "sk-key-1"));
    result.unwrap();
    assert_eq!(desk.key.as_deref(), Some(&b"sk-key-1"[..]));
    // Only the store itself is believed.
    let (result, mut desk) = visit(Desk { forged: true, ..desk }, |vault| vault.read("openai"));
    assert_eq!(result.unwrap().unwrap().as_str(), "sk-key-1");
    desk.forged = false;
    let (result, desk) = visit(desk, |vault| vault.delete("openai"));
    result.unwrap();
    assert!(desk.key.is_none() && !desk.calls.iter().any(|call| call == "Prompt"), "{:?}", desk.calls);
}

#[test]
fn a_new_key_replaces_those_in_every_keyring() {
    let desk = Desk { key: Some(b"sk-key-1".to_vec()), other: true, ..Desk::default() };
    let (result, desk) = visit(desk, |vault| vault.write("openai", "label", "sk-key-2"));
    assert!(!result.unwrap() && !desk.other);
    let (result, _) = visit(desk, |vault| vault.read("openai"));
    assert_eq!(result.unwrap().unwrap().as_str(), "sk-key-2");
}

#[test]
fn a_locked_store_asks_for_its_password_first() {
    let locked = Desk { locked: true, key: Some(b"sk-key-1".to_vec()), ..Desk::default() };
    let (result, desk) = visit(locked.clone(), |vault| vault.check("openai"));
    assert_eq!(result.unwrap(), Found { saved: true, plain: false });
    assert!(!desk.calls.iter().any(|call| call == "Unlock"), "looking opens nothing");
    let (result, _) = visit(locked.clone(), |vault| vault.read("openai"));
    assert_eq!(result.unwrap().unwrap().as_str(), "sk-key-1");
    let (result, desk) = visit(locked.clone(), |vault| vault.write("openai", "label", "sk-key-2"));
    result.unwrap();
    assert_eq!(desk.key.as_deref(), Some(&b"sk-key-2"[..]));
    let closed = Desk { dismisses: true, ..locked };
    for desk in [
        visit(closed.clone(), |vault| vault.read("openai").map(|_| ())),
        visit(closed.clone(), |vault| vault.write("openai", "label", "sk-key-2").map(|_| ())),
        visit(closed, |vault| vault.delete("openai")),
    ] {
        let trouble = explain(desk.0.unwrap_err());
        assert_eq!((&*trouble.text, trouble.absent), ("The password store stayed locked.", false));
        assert_eq!(desk.1.key.as_deref(), Some(&b"sk-key-1"[..]));
    }
}

#[test]
fn a_new_store_and_none_at_all() {
    let fresh = Desk { fresh: true, ..Desk::default() };
    let (result, desk) = visit(fresh, |vault| vault.write("openai", "label", "sk-key-1"));
    result.unwrap();
    assert_eq!(desk.key.as_deref(), Some(&b"sk-key-1"[..]));
    let (result, desk) = visit(Desk { none: true, ..Desk::default() }, |vault| vault.read("openai"));
    let trouble = explain(result.unwrap_err());
    assert!(trouble.absent && trouble.text.contains("Install GNOME Keyring or KWallet"));
    assert!(!desk.calls.iter().any(|call| call == "OpenSession"));
    let began = std::time::Instant::now();
    let (result, _) = visit(Desk { gone: true, ..Desk::default() }, |vault| vault.read("openai"));
    assert!(!explain(result.unwrap_err()).absent && began.elapsed() < Duration::from_secs(10));
}

/// The address of a bus that ended can belong to another user by now.
#[test]
fn nothing_is_said_to_the_bus_of_another_user() {
    let (client, mut server) = UnixStream::pair().unwrap();
    // SAFETY: geteuid only returns a number.
    let other = unsafe { libc::geteuid() } + 1;
    assert_eq!(Bus::start(client, other, &AtomicBool::new(false)).map(|_| ()), Err(Error::NoBus));
    let mut heard = vec![];
    server.read_to_end(&mut heard).unwrap();
    assert!(heard.is_empty());
}

#[test]
fn a_store_that_never_answers_does_not_keep_siflux_open() {
    let stop = AtomicBool::new(false);
    let (client, _server) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            // SAFETY: geteuid only returns a number.
            Bus::start(client, unsafe { libc::geteuid() }, &stop).map(|_| ())
        });
        thread::sleep(Duration::from_millis(50));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(waiting.join().unwrap(), Err(Error::Stopped));
    });
}

#[test]
fn the_file_of_a_keyring_is_found_from_its_path() {
    let name = |path: &str| Some(file(path)?.file_name()?.to_str()?.to_owned());
    let start = "/org/freedesktop/secrets/collection/";
    assert_eq!(name(&format!("{start}Default_5fkeyring")).unwrap(), "Default_keyring.keyring");
    assert_eq!(name(&format!("{start}login")).unwrap(), "login.keyring");
    for bad in ["/", "/other/login", &format!("{start}_2e_2e_2fx"), &format!("{start}a_5"), &format!("{start}_zz")]
    {
        assert!(file(bad).is_none(), "{bad}");
    }
}
