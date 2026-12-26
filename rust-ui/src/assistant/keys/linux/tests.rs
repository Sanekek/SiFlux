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
    key: Option<Vec<u8>>,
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
                        if there {
                            out.text("/item/1");
                        }
                    });
                };
                items(&mut body, desk.key.is_some() && !desk.locked);
                items(&mut body, desk.key.is_some() && desk.locked);
                "aoao"
            }
            "Unlock" => {
                assert_eq!(call.body("ao").unwrap().texts().unwrap().len(), 1);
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
                body.text("/item/1").text(NOTHING);
                "oo"
            }
            "Delete" => {
                desk.key = None;
                path(&mut body, NOTHING);
                "o"
            }
            other => panic!("unexpected {other}"),
        };
        serial += 1;
        let from = if call.to == NAME { ":1.9" } else { "org.freedesktop.DBus" };
        let mut answer =
            Message { kind: ANSWER, serial, answers: call.serial, from: from.into(), ..Default::default() };
        if error.is_empty() {
            (answer.signature, answer.body) = (signature.into(), body.0);
        } else {
            (answer.kind, answer.error) = (FAILURE, error.into());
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
    let result = Bus::start(client, &stop).and_then(Vault::enter).and_then(|mut vault| act(&mut vault));
    (result, server.join().unwrap())
}

#[test]
fn a_key_is_written_read_and_deleted() {
    let (result, desk) = visit(Desk::default(), |vault| vault.read("openai"));
    assert_eq!(result.unwrap(), None);
    let (result, desk) = visit(desk, |vault| vault.write("openai", "SiFlux: OpenAI API key", "sk-key-1"));
    result.unwrap();
    assert_eq!(desk.key.as_deref(), Some(&b"sk-key-1"[..]));
    let (result, desk) = visit(desk, |vault| vault.read("openai"));
    assert_eq!(result.unwrap().unwrap().as_str(), "sk-key-1");
    let (result, desk) = visit(desk, |vault| vault.delete("openai"));
    result.unwrap();
    assert!(desk.key.is_none() && !desk.calls.iter().any(|call| call == "Prompt"), "{:?}", desk.calls);
}

#[test]
fn a_locked_store_asks_for_its_password_first() {
    let locked = Desk { locked: true, key: Some(b"sk-key-1".to_vec()), ..Desk::default() };
    let (result, _) = visit(locked.clone(), |vault| vault.read("openai"));
    assert_eq!(result.unwrap().unwrap().as_str(), "sk-key-1");
    let (result, desk) = visit(locked.clone(), |vault| vault.write("openai", "label", "sk-key-2"));
    result.unwrap();
    assert_eq!(desk.key.as_deref(), Some(&b"sk-key-2"[..]));
    let closed = Desk { dismisses: true, ..locked };
    for desk in [
        visit(closed.clone(), |vault| vault.read("openai").map(|_| ())),
        visit(closed.clone(), |vault| vault.write("openai", "label", "sk-key-2")),
        visit(closed, |vault| vault.delete("openai")),
    ] {
        assert_eq!(explain(desk.0.unwrap_err()), "The password store stayed locked.");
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
    assert!(explain(result.unwrap_err()).contains("Install GNOME Keyring or KWallet"));
    assert!(!desk.calls.iter().any(|call| call == "OpenSession"));
}

#[test]
fn a_store_that_never_answers_does_not_keep_siflux_open() {
    let stop = AtomicBool::new(false);
    let (client, _server) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        let waiting = scope.spawn(|| Bus::start(client, &stop).map(|_| ()));
        thread::sleep(Duration::from_millis(50));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(waiting.join().unwrap(), Err(Error::Stopped));
    });
}
