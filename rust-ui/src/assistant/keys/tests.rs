use super::*;
use crate::tests::Fixture;
use std::{
    cell::RefCell,
    fs,
    sync::{Mutex, MutexGuard},
};

type Outcome<T> = std::result::Result<T, String>;

/// What the password store of a test has. While a test holds it, the store does not answer.
#[derive(Default)]
pub struct Shelf {
    pub keys: BTreeMap<String, String>,
    /// Why nothing works.
    pub broken: Option<&'static str>,
    pub calls: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<Shelf>>);

thread_local! {
    static FAKE: RefCell<Fake> = RefCell::default();
}

impl Fake {
    /// The same for every start of SiFlux in one test.
    pub fn of_this_test() -> Self {
        FAKE.with_borrow(Clone::clone)
    }
    pub fn empty() {
        FAKE.take();
    }
    pub fn shelf(&self) -> MutexGuard<'_, Shelf> {
        self.0.lock().unwrap()
    }
    fn call(&self, name: &str) -> Outcome<MutexGuard<'_, Shelf>> {
        let mut shelf = self.shelf();
        shelf.calls.push(name.into());
        shelf.broken.map_or(Ok(()), |error| Err(error.to_owned()))?;
        Ok(shelf)
    }
}

impl Store for Fake {
    fn check(&self, _: &AtomicBool) -> Outcome<()> {
        self.call("check").map(|_| ())
    }
    fn read(&self, account: &str, _: &AtomicBool) -> Outcome<Option<Secret>> {
        Ok(self.call("read")?.keys.get(account).map(|key| Secret::new(key).unwrap()))
    }
    fn write(&self, account: &str, label: &str, key: &Secret, _: &AtomicBool) -> Outcome<()> {
        assert!(label.starts_with("SiFlux: ") && !label.contains(key.expose()));
        self.call("write")?.keys.insert(account.into(), key.expose().into());
        Ok(())
    }
    fn delete(&self, account: &str, _: &AtomicBool) -> Outcome<()> {
        self.call("delete")?.keys.remove(account);
        Ok(())
    }
}

fn secret(text: &str) -> Secret {
    Secret::new(text).unwrap()
}

/// Polls until the password store has done everything.
fn settle(keys: &mut Keys, book: &Book) -> News {
    let end = Instant::now() + Duration::from_secs(20);
    let mut all = News::default();
    loop {
        let news = keys.poll(book, &Context::default());
        all.changed |= news.changed;
        all.notice = news.notice.or(all.notice);
        if keys.pending.is_empty() {
            return all;
        }
        assert!(Instant::now() < end, "the password store never answered");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn secrets_are_validated_and_redacted() {
    let secret = Secret::new("  sk-ant-api03-abcdef \n").unwrap();
    assert_eq!(secret.expose(), "sk-ant-api03-abcdef");
    assert_eq!(format!("{secret:?}"), "Secret(..)");
    for bad in ["short", "has space inside", "line\r\nbreak-in-key", "ключ-ключ-ключ", &"x".repeat(513)]
    {
        assert!(Secret::new(bad).is_err(), "{bad}");
    }
}

#[test]
fn only_remembered_keys_reach_the_password_store() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let mut keys = Keys::default();
    keys.set(Provider::OpenAi, secret("session-only-key"), false, &book, &ctx).unwrap();
    settle(&mut keys, &book);
    assert_eq!(keys.state(Provider::OpenAi), State::Session);
    assert!(store.shelf().calls.is_empty(), "nothing asks the store without a reason");
    keys.set(Provider::Anthropic, secret("remembered-key"), true, &book, &ctx).unwrap();
    assert_eq!(settle(&mut keys, &book).notice, None);
    assert_eq!(store.shelf().keys.get("anthropic").unwrap(), "remembered-key");
    // The same again changes nothing.
    keys.set(Provider::Anthropic, secret("remembered-key"), true, &book, &ctx).unwrap();
    settle(&mut keys, &book);
    assert_eq!(store.shelf().calls, ["write"]);
    assert_eq!(keys.list(), ["anthropic"]);

    // The next start reads a key only when it is needed.
    let mut next = Keys::default();
    next.restore(&["anthropic".into(), "ollama".into(), "unknown".into()]);
    assert_eq!(next.list(), ["anthropic"], "local servers never have keys");
    settle(&mut next, &book);
    assert_eq!((next.state(Provider::Anthropic), next.get(Provider::Anthropic)), (State::Waiting, None));
    assert_eq!(store.shelf().calls, ["write"]);
    next.ensure(Provider::OpenAi, &ctx);
    for _ in 0..3 {
        next.ensure(Provider::Anthropic, &ctx);
    }
    settle(&mut next, &book);
    assert_eq!(next.get(Provider::Anthropic).unwrap().expose(), "remembered-key");
    assert_eq!(store.shelf().calls, ["write", "read"]);

    // Without the tick the key stays for this session. Removing it takes both.
    next.set(Provider::Anthropic, secret("remembered-key"), false, &book, &ctx).unwrap();
    settle(&mut next, &book);
    assert!(store.shelf().keys.is_empty() && next.state(Provider::Anthropic) == State::Session);
    next.set(Provider::OpenRouter, secret("router-key-1"), true, &book, &ctx).unwrap();
    next.remove(Provider::OpenRouter, &book, &ctx).unwrap();
    settle(&mut next, &book);
    assert!(store.shelf().keys.is_empty() && next.state(Provider::OpenRouter) == State::Missing);
}

#[test]
fn failures_of_the_password_store_are_told_and_lose_nothing() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let mut keys = Keys::default();
    store.shelf().broken = Some("It stayed locked.");
    keys.check(&ctx);
    keys.set(Provider::Gemini, secret("gemini-key-1"), true, &book, &ctx).unwrap();
    let news = settle(&mut keys, &book);
    assert!(keys.available.as_ref().unwrap().is_err());
    let notice = news.notice.unwrap();
    assert!(notice.contains("until you close SiFlux") && notice.contains("It stayed locked."), "{notice}");
    assert!(!notice.contains("gemini-key-1"));
    assert!(news.changed && keys.list().is_empty() && keys.state(Provider::Gemini) == State::Session);

    // A key that did not come is asked for again only when the user wants that.
    store.shelf().keys.insert("gemini".into(), "gemini-key-1".into());
    let mut next = Keys::default();
    next.restore(&["gemini".into()]);
    for _ in 0..2 {
        next.ensure(Provider::Gemini, &ctx);
        settle(&mut next, &book);
    }
    assert_eq!(next.state(Provider::Gemini), State::Failed("It stayed locked."));
    assert_eq!(store.shelf().calls.iter().filter(|call| *call == "read").count(), 1);
    store.shelf().broken = None;
    next.retry(Provider::Gemini, &ctx);
    settle(&mut next, &book);
    assert_eq!(next.state(Provider::Gemini), State::Remembered);

    // A key that could not be deleted is still shown, but not used.
    store.shelf().broken = Some("It stayed locked.");
    next.remove(Provider::Gemini, &book, &ctx).unwrap();
    let news = settle(&mut next, &book);
    assert!(news.changed && news.notice.unwrap().contains("still in the password store"));
    assert_eq!((next.list(), next.get(Provider::Gemini)), (vec!["gemini".into()], None));
    store.shelf().broken = None;
    next.remove(Provider::Gemini, &book, &ctx).unwrap();
    settle(&mut next, &book);
    assert!(store.shelf().keys.is_empty() && next.list().is_empty());

    // Someone deleted the key with another program.
    let mut next = Keys::default();
    next.restore(&["gemini".into()]);
    next.ensure(Provider::Gemini, &ctx);
    let news = settle(&mut next, &book);
    assert!(news.changed && news.notice.unwrap().contains("has no Gemini key"));
    assert_eq!(next.state(Provider::Gemini), State::Missing);
}

#[test]
fn a_late_answer_does_not_undo_a_newer_choice() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    store.shelf().keys.insert("openai".into(), "the-older-key".into());
    let mut keys = Keys::default();
    keys.restore(&["openai".into()]);
    let shelf = store.shelf();
    keys.ensure(Provider::OpenAi, &ctx);
    keys.set(Provider::OpenAi, secret("the-newer-key"), true, &book, &ctx).unwrap();
    drop(shelf);
    settle(&mut keys, &book);
    assert_eq!(keys.get(Provider::OpenAi).unwrap().expose(), "the-newer-key");
    assert_eq!(store.shelf().keys["openai"], "the-newer-key");

    // SiFlux waits a moment for the store when it closes, but not for ever. The next start still
    // knows of a key that did not go.
    keys.remove(Provider::OpenAi, &book, &ctx).unwrap();
    keys.finish(&book);
    assert!(store.shelf().keys.is_empty() && keys.list().is_empty());
    keys.set(Provider::OpenAi, secret("the-newer-key"), true, &book, &ctx).unwrap();
    settle(&mut keys, &book);
    let shelf = store.shelf();
    keys.remove(Provider::OpenAi, &book, &ctx).unwrap();
    keys.finish(&book);
    assert_eq!(keys.list(), ["openai"]);
    drop(shelf);
}

#[test]
fn keys_from_a_plain_file_move_to_the_password_store() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let path = dir.root().join(".rust-api-keys.json");
    let plain = r#"{"anthropic":"plain-key-1","openai":"plain-key-2","ollama":"local-key-1","gemini":"bad key"}"#;
    fs::write(&path, plain).unwrap();
    // Without a password store they keep working, and stay where they are.
    store.shelf().broken = Some("There is none.");
    let mut keys = Keys::default();
    let notice = settle(&mut keys, &book).notice.unwrap();
    assert!(notice.contains("still in a plain file of your sketchbook"), "{notice}");
    assert_eq!(keys.get(Provider::Anthropic).unwrap().expose(), "plain-key-1");
    let left = fs::read_to_string(&path).unwrap();
    assert!(left.contains("plain-key-1") && left.contains("plain-key-2") && !left.contains("local"), "{left}");
    crate::tests::assert_private(&path);
    // Removing one takes it out of the file at once.
    keys.remove(Provider::OpenAi, &book, &ctx).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("plain-key-2"));
    drop(keys);

    store.shelf().broken = None;
    let mut keys = Keys::default();
    let news = settle(&mut keys, &book);
    assert!(news.changed && news.notice.is_none() && !path.exists());
    assert_eq!(store.shelf().keys, BTreeMap::from([("anthropic".into(), "plain-key-1".into())]));
    assert_eq!((keys.list(), keys.state(Provider::Anthropic)), (vec!["anthropic".into()], State::Remembered));

    // A damaged file does not stop anyone from saving a key.
    fs::write(&path, "{").unwrap();
    let mut keys = Keys::default();
    assert!(settle(&mut keys, &book).notice.unwrap().contains("unavailable"));
    keys.set(Provider::Anthropic, secret("another-key"), true, &book, &ctx).unwrap();
    assert!(!path.exists());
}

/// Uses the real password store under a name of its own. `tests/key_store.py` runs it on a private
/// desktop bus.
#[test]
#[ignore = "host: writes to the password store of this account"]
fn the_password_store_of_the_system_keeps_a_key() {
    let (store, stop) = (system::System, AtomicBool::new(false));
    let name = "test-of-siflux";
    store.check(&stop).unwrap();
    store.delete(name, &stop).unwrap();
    assert_eq!(store.read(name, &stop).unwrap(), None);
    for key in ["sk-first-key-1".to_owned(), "k".repeat(512)] {
        store.write(name, "SiFlux: test", &secret(&key), &stop).unwrap();
        assert_eq!(store.read(name, &stop).unwrap().unwrap().expose(), key);
    }
    assert_eq!(store.read("another-test-of-siflux", &stop).unwrap(), None);
    store.delete(name, &stop).unwrap();
    assert_eq!(store.read(name, &stop).unwrap(), None);
}
