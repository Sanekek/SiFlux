use super::*;
use crate::tests::Fixture;
use std::{
    cell::RefCell,
    fs,
    sync::{Mutex, MutexGuard},
};

/// The lists of someone without saved keys.
const NONE: [Vec<String>; 2] = [Vec::new(), Vec::new()];

/// What the password store of a test has. While a test holds it, the store does not answer.
#[derive(Default)]
pub struct Shelf {
    pub keys: BTreeMap<String, String>,
    /// Why nothing works.
    pub broken: Option<&'static str>,
    /// There is no password store.
    pub absent: bool,
    pub plain: bool,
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
        if let Some(text) = shelf.broken {
            return Err(Trouble { text: text.into(), absent: shelf.absent });
        }
        Ok(shelf)
    }
}

impl Store for Fake {
    fn check(&self, account: &str, _: &AtomicBool) -> Outcome<Found> {
        self.call("check").map(|shelf| Found { saved: shelf.keys.contains_key(account), plain: shelf.plain })
    }
    fn read(&self, account: &str, _: &AtomicBool) -> Outcome<Option<Secret>> {
        Ok(self.call("read")?.keys.get(account).map(|key| Secret::new(key).unwrap()))
    }
    fn write(&self, account: &str, label: &str, key: &Secret, _: &AtomicBool) -> Outcome<bool> {
        assert!(label.starts_with("SiFlux: ") && !label.contains(key.expose()));
        let mut shelf = self.call("write")?;
        shelf.keys.insert(account.into(), key.expose().into());
        Ok(shelf.plain)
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
        if let Some(notice) = news.notice {
            all.tell(notice);
        }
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

/// The next start of SiFlux after `keys`.
fn next(keys: &Keys) -> Keys {
    let mut next = Keys::default();
    let [remembered, leaving] = keys.lists();
    next.restore(&remembered, &leaving);
    next
}

fn list(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn only_remembered_keys_reach_the_password_store() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let mut keys = Keys::default();
    settle(&mut keys, &book);
    assert!(store.shelf().calls.is_empty(), "nothing asks the store without a reason");
    keys.set(Provider::OpenAi, secret("session-only-key"), false, &book, &ctx);
    settle(&mut keys, &book);
    assert_eq!(keys.state(Provider::OpenAi), State::Session);
    // An older key that nobody remembers must not outlive the new one.
    assert_eq!(store.shelf().calls, ["delete"]);
    assert!(store.shelf().keys.is_empty());
    keys.set(Provider::Anthropic, secret("remembered-key"), true, &book, &ctx);
    assert_eq!(settle(&mut keys, &book).notice, None);
    assert_eq!(store.shelf().keys.get("anthropic").unwrap(), "remembered-key");
    assert_eq!(store.shelf().calls, ["delete", "write"]);
    assert_eq!(keys.lists(), [list(&["anthropic"]), vec![]]);

    // The next start reads a key only when it is needed.
    let mut keys = Keys::default();
    keys.restore(&list(&["anthropic", "ollama", "unknown"]), &[]);
    assert_eq!(keys.lists()[0], ["anthropic"], "local servers never have keys");
    settle(&mut keys, &book);
    assert_eq!((keys.state(Provider::Anthropic), keys.get(Provider::Anthropic)), (State::Waiting, None));
    assert_eq!(store.shelf().calls.len(), 2);
    keys.ensure(Provider::OpenAi, &ctx);
    for _ in 0..3 {
        keys.ensure(Provider::Anthropic, &ctx);
    }
    settle(&mut keys, &book);
    assert_eq!(keys.get(Provider::Anthropic).unwrap().expose(), "remembered-key");
    assert_eq!(store.shelf().calls, ["delete", "write", "read"]);

    // Without the tick the key stays for this session. Removing it takes both.
    keys.set(Provider::Anthropic, secret("remembered-key"), false, &book, &ctx);
    settle(&mut keys, &book);
    assert!(store.shelf().keys.is_empty() && keys.state(Provider::Anthropic) == State::Session);
    keys.set(Provider::OpenRouter, secret("router-key-1"), true, &book, &ctx);
    keys.remove(Provider::OpenRouter, &book, &ctx);
    settle(&mut keys, &book);
    assert!(store.shelf().keys.is_empty() && !keys.removable(Provider::OpenRouter));
    assert_eq!(keys.lists(), NONE);
}

#[test]
fn keys_that_do_not_come_or_cannot_be_saved_are_explained() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let mut keys = Keys::default();
    (store.shelf().broken, store.shelf().absent) = (Some("There is none."), true);
    keys.check(Provider::Gemini, &ctx);
    keys.set(Provider::Gemini, secret("gemini-key-1"), true, &book, &ctx);
    let news = settle(&mut keys, &book);
    assert_eq!(keys.absent.as_deref(), Some("There is none."));
    let notice = news.notice.unwrap();
    assert!(notice.contains("until you close SiFlux") && notice.contains("There is none."), "{notice}");
    assert!(!notice.contains("gemini-key-1"));
    assert_eq!(keys.state(Provider::Gemini), State::Session);
    assert_eq!(keys.lists(), NONE, "nothing can be left without a store");
    keys.remove(Provider::Gemini, &book, &ctx);
    assert_eq!(settle(&mut keys, &book).notice, None);

    // A key that did not come is asked for again only when the user wants that.
    (store.shelf().broken, store.shelf().absent) = (Some("It stayed locked."), false);
    store.shelf().keys.insert("gemini".into(), "gemini-key-1".into());
    store.shelf().calls.clear();
    let mut keys = Keys::default();
    keys.restore(&list(&["gemini"]), &[]);
    for _ in 0..2 {
        keys.ensure(Provider::Gemini, &ctx);
        settle(&mut keys, &book);
    }
    assert_eq!(keys.state(Provider::Gemini), State::Failed("It stayed locked."));
    assert_eq!(store.shelf().calls, ["read"]);
    store.shelf().broken = None;
    keys.retry(Provider::Gemini, &ctx);
    settle(&mut keys, &book);
    assert_eq!(keys.state(Provider::Gemini), State::Remembered);

    // Someone deleted the key with another program.
    store.shelf().keys.clear();
    let mut keys = next(&keys);
    keys.ensure(Provider::Gemini, &ctx);
    let news = settle(&mut keys, &book);
    assert!(news.changed && news.notice.unwrap().contains("has no Gemini key"));
    assert_eq!(keys.state(Provider::Gemini), State::Missing);
}

/// A key that has to go is never used again, and SiFlux keeps trying until it is gone.
#[test]
fn a_key_that_should_go_is_not_forgotten() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let gone = |keys: &Keys| store.shelf().keys.is_empty() && keys.lists() == NONE;
    let saved = |provider| {
        store.shelf().broken = None;
        let mut keys = Keys::default();
        keys.set(provider, secret("the-older-key"), true, &book, &ctx);
        settle(&mut keys, &book);
        keys
    };
    // The store stays locked when the user removes the key.
    let mut keys = saved(Provider::Gemini);
    store.shelf().broken = Some("It stayed locked.");
    keys.remove(Provider::Gemini, &book, &ctx);
    assert_eq!(keys.lists(), [vec![], list(&["gemini"])], "a crash from here on loses nothing");
    let notice = settle(&mut keys, &book).notice.unwrap();
    assert!(notice.contains("still in the password store"), "{notice}");
    assert!(keys.state(Provider::Gemini) == State::Missing && keys.removable(Provider::Gemini));
    // The next start tries again, and does not use the key meanwhile.
    let mut keys = next(&keys);
    keys.ensure(Provider::Gemini, &ctx);
    assert!(settle(&mut keys, &book).notice.is_some() && keys.get(Provider::Gemini).is_none());
    store.shelf().broken = None;
    let mut keys = next(&keys);
    let news = settle(&mut keys, &book);
    assert!(news.changed && news.notice.is_none() && gone(&keys));

    // The store does not take the new key, so the older one stays in there.
    let mut keys = saved(Provider::Gemini);
    store.shelf().broken = Some("It stayed locked.");
    keys.set(Provider::Gemini, secret("the-newer-key"), true, &book, &ctx);
    settle(&mut keys, &book);
    assert_eq!(keys.get(Provider::Gemini).unwrap().expose(), "the-newer-key");
    assert_eq!(keys.lists(), [vec![], list(&["gemini"])]);
    store.shelf().broken = None;
    let mut keys = next(&keys);
    settle(&mut keys, &book);
    assert!(gone(&keys) && keys.get(Provider::Gemini).is_none());

    // SiFlux closes while the store asks for its password.
    let mut keys = saved(Provider::OpenAi);
    let shelf = store.shelf();
    keys.remove(Provider::OpenAi, &book, &ctx);
    let began = Instant::now();
    keys.finish(&book);
    assert!(began.elapsed() < FAREWELL * 3);
    let mut keys = next(&keys);
    keys.ensure(Provider::OpenAi, &ctx);
    assert_eq!((keys.state(Provider::OpenAi), keys.pending.len()), (State::Missing, 0));
    drop(shelf);
    settle(&mut keys, &book);
    assert!(gone(&keys) && !store.shelf().calls.contains(&"read".to_owned()));
    // Or it closes while a newer key is on its way there, also after a removal.
    for removed in [false, true] {
        let mut keys = saved(Provider::OpenAi);
        let shelf = store.shelf();
        if removed {
            keys.remove(Provider::OpenAi, &book, &ctx);
        }
        for newer in ["the-newer-key", "the-newest-key"] {
            keys.set(Provider::OpenAi, secret(newer), true, &book, &ctx);
        }
        assert_eq!(keys.state(Provider::OpenAi), State::Remembered);
        assert_eq!(keys.lists(), [vec![], list(&["openai"])], "the older one may still be there");
        let mut after = next(&keys);
        after.ensure(Provider::OpenAi, &ctx);
        assert_eq!((after.state(Provider::OpenAi), after.pending.len()), (State::Missing, 0));
        drop(shelf);
        settle(&mut keys, &book);
        assert_eq!(keys.lists(), [list(&["openai"]), vec![]]);
        settle(&mut after, &book);
        assert!(gone(&after) && after.get(Provider::OpenAi).is_none());
    }
    // A first key is on no list before the store has it.
    let mut keys = Keys::default();
    let shelf = store.shelf();
    keys.set(Provider::OpenAi, secret("the-first-key"), true, &book, &ctx);
    assert_eq!(keys.lists(), NONE);
    drop(shelf);
    assert!(settle(&mut keys, &book).changed && keys.lists() == [list(&["openai"]), vec![]]);
    // With an open store it is done before SiFlux closes.
    let mut keys = saved(Provider::OpenAi);
    keys.remove(Provider::OpenAi, &book, &ctx);
    keys.finish(&book);
    assert!(gone(&keys));

    // The preferences were lost. The window finds the key, and it can be removed.
    saved(Provider::Anthropic);
    let mut keys = Keys::default();
    keys.check(Provider::Anthropic, &ctx);
    while !keys.removable(Provider::Anthropic) {
        keys.poll(&book, &ctx);
    }
    keys.remove(Provider::Anthropic, &book, &ctx);
    settle(&mut keys, &book);
    assert!(gone(&keys));
}

/// Another sketchbook may have saved a key while this one uses its own.
#[test]
fn a_key_is_only_called_remembered_if_it_is_the_one_in_the_store() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let mut keys = Keys::default();
    keys.set(Provider::OpenAi, secret("the-key-of-now"), false, &book, &ctx);
    settle(&mut keys, &book);
    store.shelf().keys.insert("openai".into(), "another-key".into());
    store.shelf().calls.clear();
    keys.check(Provider::OpenAi, &ctx);
    while store.shelf().calls.is_empty() {
        thread::sleep(Duration::from_millis(1));
    }
    // This one waits for the answer to the check as well.
    keys.set(Provider::Gemini, secret("gemini-key-1"), true, &book, &ctx);
    settle(&mut keys, &book);
    assert_eq!(keys.state(Provider::OpenAi), State::Session);
    assert_eq!(keys.lists(), [list(&["gemini"]), vec![]]);
    keys.set(Provider::OpenAi, secret("the-key-of-now"), true, &book, &ctx);
    settle(&mut keys, &book);
    assert_eq!(store.shelf().keys["openai"], "the-key-of-now");
}

#[test]
fn a_store_without_a_password_is_named_once_it_is_known() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    store.shelf().plain = true;
    let mut keys = Keys::default();
    keys.set(Provider::OpenAi, secret("the-first-key"), true, &book, &ctx);
    let notice = settle(&mut keys, &book).notice.unwrap();
    assert!(notice.contains("OpenAI key is saved, but it is not encrypted"), "{notice}");
    // From now on the window has told it before.
    keys.set(Provider::OpenAi, secret("the-second-key"), true, &book, &ctx);
    assert_eq!(settle(&mut keys, &book).notice, None);
}

#[test]
fn a_late_answer_does_not_undo_a_newer_choice() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    store.shelf().keys.insert("openai".into(), "the-older-key".into());
    let mut keys = Keys::default();
    keys.restore(&list(&["openai"]), &[]);
    let shelf = store.shelf();
    keys.check(Provider::OpenAi, &ctx);
    keys.ensure(Provider::OpenAi, &ctx);
    keys.set(Provider::OpenAi, secret("the-newer-key"), true, &book, &ctx);
    drop(shelf);
    settle(&mut keys, &book);
    assert_eq!(keys.get(Provider::OpenAi).unwrap().expose(), "the-newer-key");
    assert_eq!(store.shelf().keys["openai"], "the-newer-key");
    // What the store had before a removal does not bring the key back.
    let shelf = store.shelf();
    keys.check(Provider::OpenAi, &ctx);
    keys.remove(Provider::OpenAi, &book, &ctx);
    drop(shelf);
    settle(&mut keys, &book);
    assert_eq!((keys.lists(), keys.state(Provider::OpenAi)), (NONE, State::Missing));
}

#[test]
fn keys_from_a_plain_file_move_to_the_password_store() {
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, store) = (dir.book(), Fake::of_this_test());
    let path = dir.root().join(PLAIN_KEYS);
    let plain = r#"{"anthropic":"plain-key-1","openai":"plain-key-2","ollama":"local-key-1","gemini":"bad key"}"#;
    let write = |text: &str| {
        let _ = fs::remove_file(&path);
        embedded_lab::platform::create_file(&path).unwrap();
        fs::write(&path, text).unwrap();
    };
    write(plain);
    // Without a password store they keep working, and stay where they are.
    (store.shelf().broken, store.shelf().absent) = (Some("There is none."), true);
    let mut keys = Keys::default();
    let notice = settle(&mut keys, &book).notice.unwrap();
    assert!(notice.contains("Anthropic key is still plain text in .rust-api-keys.json"), "{notice}");
    assert!(notice.contains("OpenAI key is still plain text"), "{notice}");
    assert_eq!(keys.get(Provider::Anthropic).unwrap().expose(), "plain-key-1");
    let left = fs::read_to_string(&path).unwrap();
    assert!(left.contains("plain-key-1") && left.contains("plain-key-2") && !left.contains("local"), "{left}");
    crate::tests::assert_private(&path);
    // Removing one takes it out of the file at once.
    keys.remove(Provider::OpenAi, &book, &ctx);
    assert!(!fs::read_to_string(&path).unwrap().contains("plain-key-2"));
    drop(keys);

    (store.shelf().broken, store.shelf().absent) = (None, false);
    let mut keys = Keys::default();
    let news = settle(&mut keys, &book);
    assert!(news.changed && news.notice.unwrap().contains("Anthropic key moved") && !path.exists());
    assert_eq!(store.shelf().keys, BTreeMap::from([("anthropic".into(), "plain-key-1".into())]));
    assert_eq!(
        (keys.lists(), keys.state(Provider::Anthropic)),
        ([list(&["anthropic"]), vec![]], State::Remembered)
    );

    // A file from an old backup does not replace a newer key, nor bring back a removed one.
    write(r#"{"anthropic":"an-older-key","openai":"plain-key-2"}"#);
    let mut keys = Keys::default();
    keys.restore(&list(&["anthropic"]), &list(&["openai"]));
    let notice = settle(&mut keys, &book).notice.unwrap();
    assert!(notice.contains("deleted an old Anthropic key"), "{notice}");
    assert_eq!(keys.get(Provider::Anthropic).unwrap().expose(), "plain-key-1");
    assert_eq!(store.shelf().keys, BTreeMap::from([("anthropic".into(), "plain-key-1".into())]));
    assert!(keys.get(Provider::OpenAi).is_none() && !path.exists());

    // While the store is closed, the old key does not stand in for the newer one.
    let older = r#"{"anthropic":"an-older-key"}"#;
    write(older);
    store.shelf().broken = Some("It stayed locked.");
    let mut keys = Keys::default();
    keys.restore(&list(&["anthropic"]), &[]);
    let notice = settle(&mut keys, &book).notice.unwrap();
    assert!(notice.contains("Anthropic key is still plain text"), "{notice}");
    assert_eq!(keys.state(Provider::Anthropic), State::Failed("It stayed locked."));
    assert_eq!((keys.lists(), fs::read_to_string(&path).unwrap()), ([list(&["anthropic"]), vec![]], older.into()));
    store.shelf().broken = None;
    keys.retry(Provider::Anthropic, &ctx);
    settle(&mut keys, &book);
    assert_eq!(keys.get(Provider::Anthropic).unwrap().expose(), "plain-key-1");

    // A store without a password is no better than the file, and the user has to know.
    store.shelf().keys.clear();
    store.shelf().plain = true;
    let notice = settle(&mut Keys::default(), &book).notice.unwrap();
    assert!(notice.contains("moved") && notice.contains("not encrypted there"), "{notice}");
    assert_eq!(store.shelf().keys["anthropic"], "an-older-key");

    // An interrupted write can leave keys without the file itself.
    fs::write(dir.root().join(".rust-api-keys.tmp"), plain).unwrap();
    settle(&mut Keys::default(), &book);
    assert!(!dir.root().join(".rust-api-keys.tmp").exists() && !path.exists());

    // A damaged file goes with the next key.
    write("{");
    let mut keys = Keys::default();
    assert!(settle(&mut keys, &book).notice.unwrap().contains("cannot read the API keys"));
    keys.set(Provider::Anthropic, secret("another-key"), true, &book, &ctx);
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn a_plain_file_that_siflux_does_not_trust_is_kept_and_named() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (dir, ctx) = (Fixture::new(), Context::default());
    let (book, path, other) = (dir.book(), dir.root().join(PLAIN_KEYS), dir.path().join("other.json"));
    let plain = r#"{"openai":"plain-key-2"}"#;
    fs::write(&other, plain).unwrap();
    for link in [true, false] {
        if link {
            symlink(&other, &path).unwrap();
        } else {
            fs::write(&path, plain).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        }
        let mut keys = Keys::default();
        assert!(settle(&mut keys, &book).notice.unwrap().contains(PLAIN_KEYS));
        keys.set(Provider::Anthropic, secret("another-key"), true, &book, &ctx);
        let notice = settle(&mut keys, &book).notice.unwrap();
        assert!(notice.contains("may still have a key as plain text"), "{notice}");
        assert_eq!(fs::read_to_string(&path).unwrap(), plain);
        fs::remove_file(&path).unwrap();
    }
}

/// Uses the real password store under a name of its own. `tests/key_store.py` runs it on a private
/// desktop bus.
#[test]
#[ignore = "host: writes to the password store of this account"]
fn the_password_store_of_the_system_keeps_a_key() {
    let (store, stop) = (system::System, AtomicBool::new(false));
    let name = "test-of-siflux";
    let look = || store.check(name, &stop).unwrap();
    println!("before: {:?}", look());
    for key in ["sk-first-key-1".to_owned(), "k".repeat(512)] {
        let plain = store.write(name, "SiFlux: test", &secret(&key), &stop).unwrap();
        assert_eq!(look(), Found { saved: true, plain });
        assert_eq!(store.read(name, &stop).unwrap().unwrap().expose(), key);
    }
    println!("after: {:?}", look());
    assert!(store.read("another-test-of-siflux", &stop).unwrap().is_none());
    // Someone may look into the file of the store now.
    if let Some(hook) = std::env::var_os("SIFLUX_KEY_HOOK") {
        assert!(std::process::Command::new(hook).status().unwrap().success());
    }
    store.delete(name, &stop).unwrap();
    assert!(!look().saved && store.read(name, &stop).unwrap().is_none());
}
