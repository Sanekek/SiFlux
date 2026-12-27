//! The password store of a Linux desktop: GNOME Keyring, KWallet, KeePassXC and others that
//! offer the Secret Service of freedesktop.org.
use super::{
    Found, Outcome, Secret, Store, Trouble,
    bus::{Bus, Error, Message, Reader, Writer},
};
use std::{env, fs::File, io::Read, path::PathBuf, sync::atomic::AtomicBool, time::Duration};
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
    fn check(&self, account: &str, stop: &AtomicBool) -> Outcome<Found> {
        Vault::open(stop).and_then(|mut vault| vault.check(account)).map_err(explain)
    }
    fn read(&self, account: &str, stop: &AtomicBool) -> Outcome<Option<Secret>> {
        let key = Vault::open(stop).and_then(|mut vault| vault.read(account)).map_err(explain)?;
        key.map(|key| Secret::new(&key).map_err(|_| Trouble::from("The password store has no whole key.")))
            .transpose()
    }
    fn write(&self, account: &str, label: &str, key: &Secret, stop: &AtomicBool) -> Outcome<bool> {
        Vault::open(stop).and_then(|mut vault| vault.write(account, label, key.expose())).map_err(explain)
    }
    fn delete(&self, account: &str, stop: &AtomicBool) -> Outcome<()> {
        Vault::open(stop).and_then(|mut vault| vault.delete(account)).map_err(explain)
    }
}

/// What a person can do about it.
fn explain(error: Error) -> Trouble {
    let text = match error {
        Error::NoBus => {
            let text = "This desktop has no password store. Install GNOME Keyring or KWallet, then sign in again.";
            return Trouble { text: text.into(), absent: true };
        }
        Error::Refused(name, _) if name == LOCKED => "The password store stayed locked.".into(),
        Error::Refused(name, text) => {
            let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
            format!("The password store reported an error. {}", if text.is_empty() { name } else { text })
        }
        Error::TimedOut => "The password store did not answer.".into(),
        Error::Stopped => "SiFlux closed before the password store answered.".into(),
        Error::Broken => "The password store gave an answer that SiFlux does not understand.".into(),
    };
    Trouble { text, absent: false }
}

/// The file of a collection, if GNOME Keyring has it.
fn file(collection: &str) -> Option<PathBuf> {
    let mut name = Vec::new();
    let mut rest = collection.strip_prefix("/org/freedesktop/secrets/collection/")?.bytes();
    while let Some(byte) = rest.next() {
        // `_5f` stands for a character that a path on the bus cannot have.
        name.push(if byte == b'_' {
            let mut digit = || char::from(rest.next()?).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            byte
        });
    }
    let name = String::from_utf8(name).ok().filter(|name| !name.contains(['/', '\0']))?;
    let set = |key| env::var_os(key).filter(|value| !value.is_empty()).map(PathBuf::from);
    let data = set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))?;
    Some(data.join("keyrings").join(format!("{name}.keyring")))
}

/// GNOME Keyring writes a keyring without a password as plain text. Its first bytes tell, and
/// nothing after them is read.
fn is_plain(collection: &str) -> bool {
    let mut start = [0; 9];
    let read = file(collection).and_then(|path| File::open(path).ok()?.read_exact(&mut start).ok());
    read.is_some() && &start == b"[keyring]"
}

const LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";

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
    /// The store's address on the bus, which no other program can take over.
    owner: String,
    session: String,
}

impl<'a> Vault<'a> {
    fn open(stop: &'a AtomicBool) -> Result<Self> {
        Self::enter(Bus::connect(stop)?)
    }

    fn enter(mut bus: Bus<'a>) -> Result<Self> {
        let owner = bus.find(NAME)?.ok_or(Error::NoBus)?;
        // Keys pass the bus as they are. Only this user can listen there, and could ask the store as well.
        let answer = bus.call((&owner, ROOT), (SERVICE, "OpenSession"), "sv", |out| {
            out.text("plain").signature("s").text("");
        })?;
        let mut body = answer.body("vo")?;
        if body.signature()? != "s" {
            return Err(Error::Broken);
        }
        body.text()?;
        let session = body.text()?.to_owned();
        Ok(Self { bus, owner, session })
    }

    fn call(
        &mut self,
        path: &str,
        method: (&str, &str),
        signature: &str,
        body: impl FnOnce(&mut Writer),
    ) -> Result<Message> {
        self.bus.call((&self.owner, path), method, signature, body)
    }

    /// Lets the store ask for its password, and waits. Returns what it then answers.
    fn ask(&mut self, prompt: &str) -> Result<Option<Message>> {
        if prompt == NOTHING {
            return Ok(None);
        }
        let owner = &self.owner;
        let rule = format!("type='signal',sender='{owner}',interface='{PROMPT}',member='Completed'");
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

    /// The open and the locked entries for this key.
    fn search(&mut self, account: &str) -> Result<(Vec<String>, Vec<String>)> {
        let answer = self.call(ROOT, (SERVICE, "SearchItems"), "a{ss}", |out| attributes(out, account))?;
        let mut body = answer.body("aoao")?;
        Ok((body.texts()?, body.texts()?))
    }

    /// Looks without opening anything, so nobody is asked for a password.
    fn check(&mut self, account: &str) -> Result<Found> {
        let (open, locked) = self.search(account)?;
        // An entry stays where it is when another keyring becomes the default.
        let mut items = open.iter().chain(&locked).filter_map(|item| Some(item.rsplit_once('/')?.0));
        let saved = items.clone().next().is_some();
        let plain = items.any(is_plain) || is_plain(&self.default()?);
        Ok(Found { saved, plain })
    }

    /// The entries for this key, opened.
    fn find(&mut self, account: &str) -> Result<Vec<String>> {
        let (mut open, locked) = self.search(account)?;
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

    fn default(&mut self) -> Result<String> {
        let answer = self.call(ROOT, (SERVICE, "ReadAlias"), "s", |out| {
            out.text("default");
        })?;
        Ok(answer.body("o")?.text()?.to_owned())
    }

    /// Where new entries go. A user who never saved a password may have no such place yet.
    fn collection(&mut self) -> Result<String> {
        let path = self.default()?;
        if path != NOTHING {
            return Ok(path);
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

    /// Older entries go first, because the store would only replace one in the same keyring.
    fn write(&mut self, account: &str, label: &str, key: &str) -> Result<bool> {
        let collection = self.collection()?;
        self.unlock(std::slice::from_ref(&collection))?;
        self.delete(account)?;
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
        self.ask(body.text()?)?;
        Ok(is_plain(&collection))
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
