//! The password store of a Linux desktop: GNOME Keyring, KWallet, KeePassXC and others that
//! offer the Secret Service of freedesktop.org.
use super::{
    Secret, Store,
    bus::{Bus, Error, Message, Reader, Writer},
};
use std::{sync::atomic::AtomicBool, time::Duration};
use zeroize::Zeroizing;

const NAME: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";
/// What the store answers instead of an object that does not exist.
const NOTHING: &str = "/";
/// How long someone may take to type the password of the store.
const TYPING: Duration = Duration::from_secs(300);

type Result<T> = std::result::Result<T, Error>;

pub struct System;

impl Store for System {
    fn check(&self, stop: &AtomicBool) -> std::result::Result<(), String> {
        Bus::connect(stop).and_then(|mut bus| exists(&mut bus)).map_err(explain)
    }
    fn read(&self, account: &str, stop: &AtomicBool) -> std::result::Result<Option<Secret>, String> {
        let key = Vault::open(stop).and_then(|mut vault| vault.read(account)).map_err(explain)?;
        key.map(|key| Secret::new(&key).map_err(|_| "The password store has no whole key.".to_owned())).transpose()
    }
    fn write(
        &self,
        account: &str,
        label: &str,
        key: &Secret,
        stop: &AtomicBool,
    ) -> std::result::Result<(), String> {
        Vault::open(stop).and_then(|mut vault| vault.write(account, label, key.expose())).map_err(explain)
    }
    fn delete(&self, account: &str, stop: &AtomicBool) -> std::result::Result<(), String> {
        Vault::open(stop).and_then(|mut vault| vault.delete(account)).map_err(explain)
    }
}

/// What a person can do about it.
fn explain(error: Error) -> String {
    match error {
        Error::NoBus => {
            "This desktop has no password store. Install GNOME Keyring or KWallet, then sign in again.".into()
        }
        Error::Refused(name, _) if name == LOCKED => "The password store stayed locked.".into(),
        Error::Refused(name, text) => {
            let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
            format!("The password store reported an error. {}", if text.is_empty() { name } else { text })
        }
        Error::TimedOut => "The password store did not answer.".into(),
        Error::Stopped => "SiFlux closed before the password store answered.".into(),
        Error::Broken => "The password store gave an answer that SiFlux does not understand.".into(),
    }
}

const LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";

/// Fails if no program offers a store. One that is not running yet starts with the first call.
fn exists(bus: &mut Bus) -> Result<()> {
    let owned = bus.daemon("NameHasOwner", "s", |out| {
        out.text(NAME);
    })?;
    if owned.body("b")?.number()? != 0 {
        return Ok(());
    }
    let names = bus.daemon("ListActivatableNames", "", |_| ())?.body("as")?.texts()?;
    if names.iter().any(|name| name == NAME) { Ok(()) } else { Err(Error::NoBus) }
}

/// What the entry of a key is found by. Every program can read it, also while the store is locked.
fn attributes(out: &mut Writer, account: &str) {
    out.array(8, |out| {
        for (name, value) in [("application", "siflux"), ("provider", account)] {
            out.align(8).text(name).text(value);
        }
    });
}

struct Vault<'a> {
    bus: Bus<'a>,
    /// The store's own address on the bus.
    owner: String,
    session: String,
}

impl<'a> Vault<'a> {
    fn open(stop: &'a AtomicBool) -> Result<Self> {
        Self::enter(Bus::connect(stop)?)
    }

    fn enter(mut bus: Bus<'a>) -> Result<Self> {
        exists(&mut bus)?;
        // Keys pass the bus as they are. Only this user can listen there, and could ask the store as well.
        let answer = bus.call((NAME, ROOT), (SERVICE, "OpenSession"), "sv", |out| {
            out.text("plain").signature("s").text("");
        })?;
        let mut body = answer.body("vo")?;
        if body.signature()? != "s" {
            return Err(Error::Broken);
        }
        body.text()?;
        let session = body.text()?.to_owned();
        Ok(Self { bus, owner: answer.from, session })
    }

    fn call(
        &mut self,
        path: &str,
        method: (&str, &str),
        signature: &str,
        body: impl FnOnce(&mut Writer),
    ) -> Result<Message> {
        self.bus.call((NAME, path), method, signature, body)
    }

    /// Lets the store ask for its password, and waits. Returns what it then answers.
    fn ask(&mut self, prompt: &str) -> Result<Option<Message>> {
        if prompt == NOTHING {
            return Ok(None);
        }
        let rule = format!("type='signal',sender='{NAME}',interface='{PROMPT}',member='Completed'");
        self.bus.daemon("AddMatch", "s", |out| {
            out.text(&rule);
        })?;
        self.call(prompt, (PROMPT, "Prompt"), "s", |out| {
            out.text("");
        })?;
        let owner = &self.owner;
        let done = self.bus.signal(TYPING, |signal| {
            signal.path == prompt
                && signal.interface == PROMPT
                && signal.member == "Completed"
                && signal.from == *owner
        })?;
        let dismissed = done.body("bv")?.number()? != 0;
        if dismissed { Err(Error::Refused(LOCKED.into(), String::new())) } else { Ok(Some(done)) }
    }

    fn unlock(&mut self, objects: &[String]) -> Result<()> {
        if objects.is_empty() {
            return Ok(());
        }
        let answer = self.call(ROOT, (SERVICE, "Unlock"), "ao", |out| {
            out.array(4, |out| {
                for object in objects {
                    out.text(object);
                }
            });
        })?;
        let mut body = answer.body("aoo")?;
        body.texts()?;
        self.ask(body.text()?).map(|_| ())
    }

    /// The entries for this key, opened.
    fn find(&mut self, account: &str) -> Result<Vec<String>> {
        let answer = self.call(ROOT, (SERVICE, "SearchItems"), "a{ss}", |out| attributes(out, account))?;
        let mut body = answer.body("aoao")?;
        let (mut open, locked) = (body.texts()?, body.texts()?);
        self.unlock(&locked)?;
        open.extend(locked);
        Ok(open)
    }

    fn read(&mut self, account: &str) -> Result<Option<Zeroizing<String>>> {
        let Some(item) = self.find(account)?.into_iter().next() else { return Ok(None) };
        let session = self.session.clone();
        let answer = self.call(&item, (ITEM, "GetSecret"), "o", |out| {
            out.text(&session);
        })?;
        let mut body = answer.body("(oayays)")?;
        body.text()?;
        body.bytes()?;
        let key = std::str::from_utf8(body.bytes()?).map_err(|_| Error::Broken)?;
        Ok(Some(Zeroizing::new(key.to_owned())))
    }

    /// Where new entries go. A user who never saved a password may have no such place yet.
    fn collection(&mut self) -> Result<String> {
        let answer = self.call(ROOT, (SERVICE, "ReadAlias"), "s", |out| {
            out.text("default");
        })?;
        let path = answer.body("o")?.text()?;
        if path != NOTHING {
            return Ok(path.to_owned());
        }
        let answer = self.call(ROOT, (SERVICE, "CreateCollection"), "a{sv}s", |out| {
            out.array(8, |out| {
                out.align(8).text(&format!("{COLLECTION}.Label")).signature("s").text("Default");
            });
            out.text("default");
        })?;
        let mut body = answer.body("oo")?;
        let (path, prompt) = (body.text()?, body.text()?);
        match self.ask(prompt)? {
            Some(done) => {
                let mut body: Reader = done.body("bv")?;
                body.number()?;
                if body.signature()? != "o" {
                    return Err(Error::Broken);
                }
                Ok(body.text()?.to_owned())
            }
            None => Ok(path.to_owned()),
        }
    }

    /// Replaces the entry that this key already has.
    fn write(&mut self, account: &str, label: &str, key: &str) -> Result<()> {
        let collection = self.collection()?;
        self.unlock(std::slice::from_ref(&collection))?;
        let session = self.session.clone();
        let answer = self.call(&collection, (COLLECTION, "CreateItem"), "a{sv}(oayays)b", |out| {
            out.array(8, |out| {
                out.align(8).text(&format!("{ITEM}.Label")).signature("s").text(label);
                out.align(8).text(&format!("{ITEM}.Attributes")).signature("a{ss}");
                attributes(out, account);
            });
            out.align(8).text(&session).bytes(b"").bytes(key.as_bytes()).text("text/plain");
            out.number(1);
        })?;
        let mut body = answer.body("oo")?;
        body.text()?;
        self.ask(body.text()?).map(|_| ())
    }

    fn delete(&mut self, account: &str) -> Result<()> {
        for item in self.find(account)? {
            let answer = self.call(&item, (ITEM, "Delete"), "", |_| ())?;
            self.ask(answer.body("o")?.text()?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "linux/tests.rs"]
mod tests;
