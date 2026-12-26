//! API keys the user enters for direct provider access. Keys stay in memory for the session
//! unless the user asks to remember one. The password store of the system keeps those, and the
//! preferences only list their providers. Keys are never written to files, prompts, logs or
//! error messages.
#[cfg(target_os = "linux")]
mod bus;
#[cfg_attr(target_os = "linux", path = "keys/linux.rs")]
#[cfg_attr(target_os = "macos", path = "keys/macos.rs")]
#[cfg_attr(windows, path = "keys/windows.rs")]
mod system;
#[cfg(test)]
pub mod tests;

use crate::{Result, assistant::provider::Provider, project::store::Book};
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

/// The password store of a system. Calls can take minutes while it asks the user for a password,
/// so only the worker makes them. They end soon after `stop`.
trait Store: Send + Sync {
    /// Whether this computer has one.
    fn check(&self, stop: &AtomicBool) -> std::result::Result<(), String>;
    fn read(&self, account: &str, stop: &AtomicBool) -> std::result::Result<Option<Secret>, String>;
    fn write(
        &self,
        account: &str,
        label: &str,
        key: &Secret,
        stop: &AtomicBool,
    ) -> std::result::Result<(), String>;
    fn delete(&self, account: &str, stop: &AtomicBool) -> std::result::Result<(), String>;
}

enum Task {
    Check,
    Read(Provider),
    Write(Provider, Secret),
    Delete(Provider),
}

enum Done {
    Checked(std::result::Result<(), String>),
    Read(Provider, std::result::Result<Option<Secret>, String>),
    Written(Provider, std::result::Result<(), String>),
    Deleted(Provider, std::result::Result<(), String>),
}

/// Does one task after the other, in the order of the user's choices.
struct Worker {
    tasks: Sender<(u64, Task)>,
    done: Receiver<(u64, Done)>,
    stop: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Worker {
    fn start(store: Arc<dyn Store>, ctx: Context) -> std::io::Result<Self> {
        let (tasks, orders) = mpsc::channel();
        let (send, done) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        thread::Builder::new().name("siflux-keys".into()).spawn(move || {
            for (turn, task) in orders {
                let result = match task {
                    Task::Check => Done::Checked(store.check(&flag)),
                    Task::Read(p) => Done::Read(p, store.read(p.id(), &flag)),
                    Task::Write(p, key) => {
                        let label = format!("SiFlux: {} API key", p.label());
                        Done::Written(p, store.write(p.id(), &label, &key, &flag))
                    }
                    Task::Delete(p) => Done::Deleted(p, store.delete(p.id(), &flag)),
                };
                if send.send((turn, result)).is_err() {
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
    /// The list of remembered keys is another one now.
    pub changed: bool,
}

pub struct Keys {
    store: Arc<dyn Store>,
    worker: Option<Worker>,
    session: BTreeMap<&'static str, Secret>,
    remembered: BTreeSet<&'static str>,
    failed: BTreeMap<&'static str, String>,
    /// The latest unfinished task for each provider. Results of older ones no longer matter.
    pending: BTreeMap<&'static str, u64>,
    turn: u64,
    /// Results of tasks that no worker took.
    lost: Vec<(u64, Done)>,
    /// Whether this computer has a password store, once that is known.
    pub available: Option<std::result::Result<(), String>>,
    adopted: bool,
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
            failed: BTreeMap::new(),
            pending: BTreeMap::new(),
            turn: 0,
            lost: vec![],
            available: None,
            adopted: false,
        }
    }
}

impl Keys {
    pub fn get(&self, provider: Provider) -> Option<&Secret> {
        self.session.get(provider.id())
    }

    pub fn remembered(&self, provider: Provider) -> bool {
        self.remembered.contains(provider.id())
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

    /// The providers whose keys are in the password store, for the preferences.
    pub fn list(&self) -> Vec<String> {
        self.remembered.iter().map(|id| (*id).to_owned()).collect()
    }

    pub fn restore(&mut self, list: &[String]) {
        let known = list.iter().filter_map(|id| Provider::from_id(id)).filter(|p| p.needs_key());
        self.remembered = known.map(Provider::id).collect();
    }

    fn order(&mut self, task: Task, ctx: &Context) {
        self.turn += 1;
        let provider = match &task {
            Task::Check => None,
            Task::Read(p) | Task::Write(p, _) | Task::Delete(p) => Some(*p),
        };
        if self.worker.is_none() {
            self.worker = Worker::start(self.store.clone(), ctx.clone()).ok();
        }
        if let Some(provider) = provider {
            self.pending.insert(provider.id(), self.turn);
        }
        let lost = match &self.worker {
            Some(worker) => worker.tasks.send((self.turn, task)).err().map(|error| error.0.1),
            None => Some(task),
        };
        if let Some(task) = lost {
            // The system is out of threads or the worker crashed. The next task starts another.
            self.worker = None;
            let error = Err("SiFlux could not reach the password store.".to_owned());
            let result = match task {
                Task::Check => return,
                Task::Read(p) => Done::Read(p, error.map(|()| None)),
                Task::Write(p, _) => Done::Written(p, error),
                Task::Delete(p) => Done::Deleted(p, error),
            };
            self.lost.push((self.turn, result));
        }
    }

    /// Asks whether this computer has a password store.
    pub fn check(&mut self, ctx: &Context) {
        self.order(Task::Check, ctx);
    }

    /// Fetches a remembered key when it is first needed. The store may then ask for its password.
    pub fn ensure(&mut self, provider: Provider, ctx: &Context) {
        if self.state(provider) == State::Waiting && !self.pending.contains_key(provider.id()) {
            self.order(Task::Read(provider), ctx);
        }
    }

    pub fn retry(&mut self, provider: Provider, ctx: &Context) {
        self.failed.remove(provider.id());
        self.ensure(provider, ctx);
    }

    /// Uses a key from now on, and puts it in the password store when `remember` is set.
    pub fn set(
        &mut self,
        provider: Provider,
        key: Secret,
        remember: bool,
        book: &Book,
        ctx: &Context,
    ) -> Result<()> {
        let id = provider.id();
        book.forget_plain_key(id)?;
        self.failed.remove(id);
        let same = self.session.get(id) == Some(&key);
        self.session.insert(id, key.clone());
        if remember {
            if !self.remembered.insert(id) && same {
                return Ok(());
            }
            self.order(Task::Write(provider, key), ctx);
        } else if self.remembered.remove(id) {
            self.order(Task::Delete(provider), ctx);
        }
        Ok(())
    }

    pub fn remove(&mut self, provider: Provider, book: &Book, ctx: &Context) -> Result<()> {
        let id = provider.id();
        book.forget_plain_key(id)?;
        self.failed.remove(id);
        self.session.remove(id);
        if self.remembered.remove(id) {
            self.order(Task::Delete(provider), ctx);
        }
        Ok(())
    }

    /// Takes over what the password store answered.
    pub fn poll(&mut self, book: &Book, ctx: &Context) -> News {
        let mut news = News::default();
        if !std::mem::replace(&mut self.adopted, true)
            && let Err(e) = self.adopt(book, ctx, &mut news)
        {
            news.notice = Some(format!("Saved API keys unavailable. {e}"));
        }
        for done in std::mem::take(&mut self.lost) {
            self.take(done, book, &mut news);
        }
        while let Some(done) = self.worker.as_ref().and_then(|worker| worker.done.try_recv().ok()) {
            self.take(done, book, &mut news);
        }
        news
    }

    /// Moves keys that are still in a plain file of the sketchbook into the password store.
    fn adopt(&mut self, book: &Book, ctx: &Context, news: &mut News) -> Result<()> {
        for (id, key) in book.plain_keys()? {
            let provider = Provider::from_id(&id).filter(|p| p.needs_key());
            let (Some(provider), Ok(key)) = (provider, Secret::new(&key)) else {
                book.forget_plain_key(&id)?;
                continue;
            };
            self.session.insert(provider.id(), key.clone());
            self.remembered.insert(provider.id());
            self.order(Task::Write(provider, key), ctx);
            news.changed = true;
        }
        Ok(())
    }

    fn take(&mut self, (turn, done): (u64, Done), book: &Book, news: &mut News) {
        let provider = match &done {
            Done::Checked(result) => {
                self.available = Some(result.clone());
                return;
            }
            Done::Read(p, _) | Done::Written(p, _) | Done::Deleted(p, _) => *p,
        };
        let (id, label) = (provider.id(), provider.label());
        if self.pending.get(id) != Some(&turn) {
            return;
        }
        self.pending.remove(id);
        match done {
            Done::Read(_, Ok(Some(key))) => {
                self.session.insert(id, key);
            }
            Done::Read(_, Ok(None)) => {
                self.remembered.remove(id);
                news.changed = true;
                news.notice = Some(format!("The password store has no {label} key. Add it again."));
            }
            Done::Read(_, Err(e)) => {
                self.failed.insert(id, e);
            }
            Done::Written(_, Ok(())) => {
                if let Err(e) = book.forget_plain_key(id) {
                    news.notice = Some(format!("The {label} key is still in a plain file as well. {e}"));
                }
            }
            Done::Written(_, Err(e)) => {
                self.remembered.remove(id);
                news.changed = true;
                let plain = book.plain_keys().is_ok_and(|keys| keys.contains_key(id));
                news.notice = Some(if plain {
                    format!("The {label} key is still in a plain file of your sketchbook. {e}")
                } else {
                    format!("The {label} key works until you close SiFlux, but it is not saved. {e}")
                });
            }
            Done::Deleted(_, Ok(())) | Done::Checked(_) => (),
            Done::Deleted(_, Err(e)) => {
                self.remembered.insert(id);
                news.changed = true;
                news.notice = Some(format!("The {label} key is still in the password store. {e}"));
                // It must not come back into use by itself.
                self.failed.insert(id, e);
            }
        }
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
        // What did not finish is a key that may still be there, also if it should go.
        self.remembered.extend(self.pending.keys());
        if let Some(notice) = news.notice {
            eprintln!("{notice}");
        }
    }
}
