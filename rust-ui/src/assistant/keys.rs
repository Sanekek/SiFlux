//! API keys the user enters for direct provider access. Keys stay in memory for the session
//! unless the user asks to remember one. The password store of the system keeps those, and the
//! preferences only list their providers. Keys are never written to files, prompts, logs or
//! error messages. The lists only count a key as remembered once the store has confirmed it, and
//! name a key that has to go before anything happens to it. So they are right also after a crash.
#[cfg(target_os = "linux")]
mod bus;
#[cfg_attr(target_os = "linux", path = "keys/linux.rs")]
#[cfg_attr(target_os = "macos", path = "keys/macos.rs")]
#[cfg_attr(windows, path = "keys/windows.rs")]
mod system;
#[cfg(test)]
pub mod tests;

use crate::{
    Result,
    assistant::provider::Provider,
    project::store::{Book, PLAIN_KEYS},
};
use eframe::egui::Context;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const NO_PASSWORD: &str = "it is not encrypted there: your keyring has no password.";
/// What a closing SiFlux gives the password store to finish.
const FAREWELL: Duration = Duration::from_secs(2);

#[derive(Clone, PartialEq)]
pub struct Secret(Zeroizing<String>);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Secret {
    pub fn new(text: &str) -> Result<Self> {
        let text = text.trim();
        if !(8..=512).contains(&text.len()) || !text.bytes().all(|c| c.is_ascii_graphic()) {
            return Err("Paste the whole key: 8–512 visible ASCII characters without spaces.".into());
        }
        Ok(Self(Zeroizing::new(text.to_owned())))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// Why the password store did not do something.
#[derive(Clone, Debug)]
struct Trouble {
    text: String,
    /// This computer has no password store.
    absent: bool,
}

impl From<&str> for Trouble {
    fn from(text: &str) -> Self {
        Self { text: text.into(), absent: false }
    }
}

type Outcome<T> = std::result::Result<T, Trouble>;

/// What the password store has, without opening it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Found {
    /// There is an entry for this key.
    saved: bool,
    /// The place of this entry or of new ones is not encrypted, because it has no password.
    plain: bool,
}

/// The password store of a system. Calls can take minutes while it asks the user for a password,
/// so only the worker makes them. They end soon after `stop`.
trait Store: Send + Sync {
    fn check(&self, account: &str, stop: &AtomicBool) -> Outcome<Found>;
    fn read(&self, account: &str, stop: &AtomicBool) -> Outcome<Option<Secret>>;
    /// Replaces every entry of this key. Returns whether the new one is not encrypted.
    fn write(&self, account: &str, label: &str, key: &Secret, stop: &AtomicBool) -> Outcome<bool>;
    /// An entry that does not exist is no error.
    fn delete(&self, account: &str, stop: &AtomicBool) -> Outcome<()>;
}

enum Task {
    Check,
    Read,
    Write(Secret),
    /// Writes a key from a plain file, unless the store has one.
    Adopt(Secret),
    Delete,
}

enum Done {
    Checked(Outcome<Found>),
    Read(Outcome<Option<Secret>>),
    /// Whether it is not encrypted.
    Written(Outcome<bool>),
    /// The key from the file, and what became of it.
    Adopted(Secret, Outcome<Home>),
    Deleted(Outcome<()>),
}

/// Where the password store has the key of a plain file now.
enum Home {
    /// It had this one before, and keeps it.
    Own(Secret),
    /// It took the key. Whether it does not encrypt it.
    New(bool),
}

impl Task {
    fn run(self, provider: Provider, store: &dyn Store, stop: &AtomicBool) -> Done {
        let id = provider.id();
        let write = |key: &Secret| store.write(id, &format!("SiFlux: {} API key", provider.label()), key, stop);
        match self {
            Self::Check => Done::Checked(store.check(id, stop)),
            Self::Read => Done::Read(store.read(id, stop)),
            Self::Write(key) => Done::Written(write(&key)),
            Self::Adopt(key) => {
                let result = store.read(id, stop).and_then(|own| match own {
                    None => write(&key).map(Home::New),
                    Some(own) => Ok(Home::Own(own)),
                });
                Done::Adopted(key, result)
            }
            Self::Delete => Done::Deleted(store.delete(id, stop)),
        }
    }

    fn fail(self, trouble: Trouble) -> Done {
        match self {
            Self::Check => Done::Checked(Err(trouble)),
            Self::Read => Done::Read(Err(trouble)),
            Self::Write(_) => Done::Written(Err(trouble)),
            Self::Adopt(key) => Done::Adopted(key, Err(trouble)),
            Self::Delete => Done::Deleted(Err(trouble)),
        }
    }
}

type Order<T> = (u64, Provider, T);

/// Does one task after the other, in the order of the user's choices.
struct Worker {
    tasks: Sender<Order<Task>>,
    done: Receiver<Order<Done>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Worker {
    fn start(store: Arc<dyn Store>, ctx: Context) -> std::io::Result<Self> {
        let (tasks, orders) = mpsc::channel::<Order<Task>>();
        let (send, done) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        thread::Builder::new().name("siflux-keys".into()).spawn(move || {
            for (turn, provider, task) in orders {
                if send.send((turn, provider, task.run(provider, &*store, &flag))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        })?;
        Ok(Self { tasks, done, stop })
    }
}

/// What is known about the key of a provider.
#[derive(Debug, PartialEq)]
pub enum State<'a> {
    Missing,
    /// The password store has it and did not hand it over yet.
    Waiting,
    /// Why the password store did not hand it over.
    Failed(&'a str),
    Session,
    Remembered,
}

/// What changed behind the user's back.
#[derive(Default)]
pub struct News {
    pub notice: Option<String>,
    /// The lists for the preferences are others now.
    pub changed: bool,
}

impl News {
    fn tell(&mut self, text: String) {
        self.notice = Some(match self.notice.take() {
            Some(before) => format!("{before} {text}"),
            None => text,
        });
    }
}

pub struct Keys {
    store: Arc<dyn Store>,
    worker: Option<Worker>,
    session: BTreeMap<&'static str, Secret>,
    /// The password store has these for the next start.
    remembered: BTreeSet<&'static str>,
    /// These have to leave the password store and may still be there. Nothing uses them.
    leaving: BTreeSet<&'static str>,
    /// Remembered keys that the password store has not confirmed yet, and whether an older one may
    /// be there instead, which then has to go.
    unsure: BTreeMap<&'static str, bool>,
    failed: BTreeMap<&'static str, String>,
    /// The latest unfinished task for each provider. Results of older ones no longer matter.
    pending: BTreeMap<&'static str, u64>,
    turn: u64,
    /// Results of tasks that no worker took.
    lost: Vec<Order<Done>>,
    /// What to tell the user about the plain file of earlier versions.
    worry: Option<String>,
    /// Why this computer has no password store.
    pub absent: Option<String>,
    /// The password store does not encrypt, because it has no password.
    pub plain: bool,
    started: bool,
}

impl Default for Keys {
    fn default() -> Self {
        #[cfg(not(test))]
        let store: Arc<dyn Store> = Arc::new(system::System);
        #[cfg(test)]
        let store: Arc<dyn Store> = Arc::new(tests::Fake::of_this_test());
        Self {
            store,
            worker: None,
            session: BTreeMap::new(),
            remembered: BTreeSet::new(),
            leaving: BTreeSet::new(),
            unsure: BTreeMap::new(),
            failed: BTreeMap::new(),
            pending: BTreeMap::new(),
            turn: 0,
            lost: vec![],
            worry: None,
            absent: None,
            plain: false,
            started: false,
        }
    }
}

fn known(list: &[String]) -> BTreeSet<&'static str> {
    list.iter().filter_map(|id| Provider::from_id(id)).filter(|p| p.needs_key()).map(Provider::id).collect()
}

fn names<'a>(list: impl Iterator<Item = &'a &'static str>) -> Vec<String> {
    list.map(|id| (*id).to_owned()).collect()
}

impl Keys {
    pub fn get(&self, provider: Provider) -> Option<&Secret> {
        self.session.get(provider.id())
    }

    /// Whether a text has one of the keys that are in use.
    pub fn appear_in(&self, text: &str) -> bool {
        self.session.values().any(|key| text.contains(key.expose()))
    }

    #[cfg(test)]
    pub fn hold(&mut self, provider: Provider, key: &str) {
        self.session.insert(provider.id(), Secret::new(key).unwrap());
    }

    pub fn remembered(&self, provider: Provider) -> bool {
        self.remembered.contains(provider.id())
    }

    /// Whether there is a key anywhere that the user can remove.
    pub fn removable(&self, provider: Provider) -> bool {
        self.state(provider) != State::Missing || self.leaving.contains(provider.id())
    }

    pub fn state(&self, provider: Provider) -> State<'_> {
        let id = provider.id();
        match (self.session.contains_key(id), self.remembered.contains(id), self.failed.get(id)) {
            (true, true, _) => State::Remembered,
            (true, false, _) => State::Session,
            (false, true, None) => State::Waiting,
            (false, true, Some(error)) => State::Failed(error),
            (false, false, _) => State::Missing,
        }
    }

    /// For the preferences: whose keys are in the password store, and whose have to leave it.
    pub fn lists(&self) -> [Vec<String>; 2] {
        let older = self.unsure.iter().filter(|(_, older)| **older).map(|(id, _)| id);
        [
            names(self.remembered.iter().filter(|id| !self.unsure.contains_key(*id))),
            names(self.leaving.iter().chain(older)),
        ]
    }

    pub fn restore(&mut self, remembered: &[String], leaving: &[String]) {
        self.leaving = known(leaving);
        self.remembered = &known(remembered) - &self.leaving;
    }

    fn order(&mut self, provider: Provider, task: Task, ctx: &Context) {
        self.turn += 1;
        if self.worker.is_none() {
            self.worker = Worker::start(self.store.clone(), ctx.clone()).ok();
        }
        if !matches!(task, Task::Check) {
            self.pending.insert(provider.id(), self.turn);
        }
        let lost = match &self.worker {
            Some(worker) => worker.tasks.send((self.turn, provider, task)).err().map(|error| error.0.2),
            None => Some(task),
        };
        if let Some(task) = lost {
            // The system is out of threads or the worker crashed. The next task starts another.
            self.worker = None;
            let trouble = "SiFlux could not reach the password store.".into();
            self.lost.push((self.turn, provider, task.fail(trouble)));
        }
    }

    /// Looks whether this computer has a password store, and whether this key is in it.
    pub fn check(&mut self, provider: Provider, ctx: &Context) {
        self.order(provider, Task::Check, ctx);
    }

    /// Fetches a remembered key when it is first needed. The store may then ask for its password.
    pub fn ensure(&mut self, provider: Provider, ctx: &Context) {
        if self.state(provider) == State::Waiting && !self.pending.contains_key(provider.id()) {
            self.order(provider, Task::Read, ctx);
        }
    }

    pub fn retry(&mut self, provider: Provider, ctx: &Context) {
        self.failed.remove(provider.id());
        self.ensure(provider, ctx);
    }

    fn forget_plain(&mut self, id: &str, book: &Book) {
        if let Err(e) = book.forget_plain_key(id) {
            self.worry = Some(format!("{PLAIN_KEYS} in your sketchbook may still have a key as plain text. {e}"));
        }
    }

    /// Uses a key from now on, and puts it in the password store when `remember` is set.
    pub fn set(&mut self, provider: Provider, key: Secret, remember: bool, book: &Book, ctx: &Context) {
        let id = provider.id();
        self.failed.remove(id);
        self.session.insert(id, key.clone());
        if !remember {
            return self.discard(provider, book, ctx);
        }
        self.forget_plain(id, book);
        let older = self.leaving.remove(id) | !self.remembered.insert(id);
        *self.unsure.entry(id).or_default() |= older;
        self.order(provider, Task::Write(key), ctx);
    }

    pub fn remove(&mut self, provider: Provider, book: &Book, ctx: &Context) {
        self.failed.remove(provider.id());
        self.session.remove(provider.id());
        self.discard(provider, book, ctx);
    }

    /// Takes a key out of the password store, also if the preferences know nothing of it.
    fn discard(&mut self, provider: Provider, book: &Book, ctx: &Context) {
        let id = provider.id();
        self.forget_plain(id, book);
        self.unsure.remove(id);
        if self.remembered.remove(id) {
            self.leaving.insert(id);
        }
        self.order(provider, Task::Delete, ctx);
    }

    /// Takes over what the password store answered.
    pub fn poll(&mut self, book: &Book, ctx: &Context) -> News {
        let mut news = News::default();
        if !std::mem::replace(&mut self.started, true) {
            for provider in self.leaving.clone().into_iter().filter_map(Provider::from_id) {
                self.order(provider, Task::Delete, ctx);
            }
            if let Err(e) = self.adopt(book, ctx) {
                news.tell(format!("SiFlux cannot read the API keys in {PLAIN_KEYS} of your sketchbook. {e}"));
            }
        }
        for done in std::mem::take(&mut self.lost) {
            self.take(done, book, &mut news);
        }
        while let Some(done) = self.worker.as_ref().and_then(|worker| worker.done.try_recv().ok()) {
            self.take(done, book, &mut news);
        }
        if let Some(worry) = self.worry.take() {
            news.tell(worry);
        }
        news
    }

    /// Moves keys that are still in a plain file of the sketchbook into the password store.
    fn adopt(&mut self, book: &Book, ctx: &Context) -> Result<()> {
        book.clear_plain_keys()?;
        for (id, key) in book.plain_keys()? {
            let provider = Provider::from_id(&id).filter(|p| p.needs_key() && !self.leaving.contains(p.id()));
            let (Some(provider), Ok(key)) = (provider, Secret::new(&key)) else {
                self.forget_plain(&id, book);
                continue;
            };
            if self.remembered.insert(provider.id()) {
                self.unsure.insert(provider.id(), false);
            }
            self.order(provider, Task::Adopt(key), ctx);
        }
        Ok(())
    }

    fn take(&mut self, (turn, provider, done): Order<Done>, book: &Book, news: &mut News) {
        let (id, label) = (provider.id(), provider.label());
        if let Done::Checked(result) = done {
            self.absent = result.as_ref().err().filter(|e| e.absent).map(|e| e.text.clone());
            let Ok(found) = result else { return };
            self.plain = found.plain;
            // Another version of SiFlux or another sketchbook may have saved it. While a key is in
            // use, it can be a different one.
            let unknown = !self.pending.contains_key(id) && !self.leaving.contains(id);
            if found.saved && unknown && !self.session.contains_key(id) && self.remembered.insert(id) {
                news.changed = true;
            }
            return;
        }
        if self.pending.get(id) != Some(&turn) {
            return;
        }
        self.pending.remove(id);
        let before = self.lists();
        let unsure = self.unsure.remove(id);
        match done {
            Done::Checked(_) => (),
            Done::Read(Ok(Some(key))) => {
                self.session.insert(id, key);
            }
            Done::Read(Ok(None)) => {
                self.remembered.remove(id);
                news.tell(format!("The password store has no {label} key. Add it again."));
            }
            Done::Read(Err(e)) => {
                self.failed.insert(id, e.text);
            }
            Done::Written(Ok(plain)) => {
                // The window says so as well, but only once the store has told it.
                if plain && !std::mem::replace(&mut self.plain, plain) {
                    news.tell(format!("The {label} key is saved, but {NO_PASSWORD}"));
                }
            }
            Done::Written(Err(e)) => {
                self.remembered.remove(id);
                // An older key must not come back, and a write without an answer may have worked.
                if unsure == Some(true) || !e.absent {
                    self.leaving.insert(id);
                }
                news.tell(format!(
                    "The {label} key works until you close SiFlux, but it is not saved. {}",
                    e.text
                ));
            }
            Done::Adopted(key, Ok(home)) => {
                self.forget_plain(id, book);
                let moved = format!("Your {label} key moved from a plain file to the password store");
                let (key, text) = match home {
                    Home::Own(own) if own != key => (
                        own,
                        format!(
                            "SiFlux deleted an old {label} key from a plain file and uses the one in the password \
                             store."
                        ),
                    ),
                    Home::New(true) => (key, format!("{moved}, but {NO_PASSWORD}")),
                    Home::Own(_) | Home::New(false) => (key, format!("{moved}.")),
                };
                news.tell(text);
                self.session.insert(id, key);
            }
            Done::Adopted(key, Err(e)) => {
                if unsure.is_some() {
                    self.remembered.remove(id);
                    self.session.insert(id, key);
                } else {
                    // The store has a key that is newer than the one in the file.
                    self.failed.insert(id, e.text.clone());
                }
                news.tell(format!(
                    "The {label} key is still plain text in {PLAIN_KEYS} of your sketchbook. {}",
                    e.text
                ));
            }
            Done::Deleted(Ok(())) => {
                self.leaving.remove(id);
            }
            Done::Deleted(Err(e)) => {
                // Without a store there is only something left if there was one before.
                if !e.absent {
                    self.leaving.insert(id);
                }
                if self.leaving.contains(id) {
                    news.tell(format!(
                        "The {label} key is still in the password store, but SiFlux no longer uses it. It tries \
                         again to remove it at the next start. {}",
                        e.text
                    ));
                }
            }
        }
        news.changed |= self.lists() != before;
    }

    /// Gives the password store a moment for what the user just decided, before SiFlux closes.
    pub fn finish(&mut self, book: &Book) {
        let end = Instant::now() + FAREWELL;
        let mut news = News::default();
        while !self.pending.is_empty()
            && let Some(worker) = &self.worker
            && let Ok(done) = worker.done.recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            self.take(done, book, &mut news);
        }
        if let Some(notice) = news.notice {
            eprintln!("{notice}");
        }
    }
}
