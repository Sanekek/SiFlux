//! Understands code while it is typed: errors, names, uses. The work is done by clangd, which only reads
//! code. It runs in a folder of its own with a copy of the project, never in the project itself.
mod answer;
mod flags;
mod session;
#[cfg(test)]
mod tests;
mod unit;

use crate::{
    Result,
    boards::{Board, Family},
    live,
    process::Control,
};
use serde_json::Value;
use session::Session;
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The part of the tool folder with clangd.
pub const FOLDER: &str = "clangd";
/// Library files are named by this, the folder of the library and their path in it.
const LIBRARIES: &str = "libraries/";
/// Without a change or a question for this long, clangd ends and gives its memory back.
const IDLE: Duration = Duration::from_secs(600);
/// clangd starts again after a failure, but not forever.
const FAILURES: usize = 3;
/// A failure is forgotten once it ran this long.
const STABLE: Duration = Duration::from_secs(60);

pub type Files = BTreeMap<String, Arc<String>>;

/// The code to look at.
#[derive(Clone, Debug, Default)]
pub struct Project {
    /// Higher with every change.
    pub version: u64,
    /// Missing before the first project.
    pub board: Option<Board>,
    /// The file with `setup` and `loop`.
    pub main: String,
    pub files: Files,
    /// By the names of their folders.
    pub libraries: BTreeMap<String, Files>,
    /// The file that the user sees.
    pub shown: Option<String>,
}

/// Something to find out about a place in a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub file: String,
    pub at: usize,
    pub ask: Ask,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Complete,
    Signature,
    Hover,
    Define,
    Uses,
    Rename(String),
    Fix,
    /// With this many columns for a level, or with tabs.
    Format {
        width: usize,
        tabs: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    Function,
    Variable,
    Type,
    Constant,
    Word,
    #[default]
    Other,
}

/// Something that can be typed for the user.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub name: String,
    /// What follows the name in a list, such as its parameters.
    pub detail: String,
    /// Its type.
    pub note: String,
    pub sort: Sort,
    pub insert: String,
    /// Bytes that it takes the place of, if that is not just the word.
    pub range: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub label: String,
    /// The parameter to type next, in bytes of the label.
    pub active: Option<Range<usize>>,
    /// How many calls have this name, and which one this is.
    pub place: (usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

/// Edits by file.
pub type Edits = BTreeMap<String, Vec<Edit>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub title: String,
    pub edits: Edits,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub file: String,
    pub range: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Names, and whether these are all of them.
    Items(Vec<Item>, bool),
    Signature(Option<Signature>),
    Hover(Option<String>),
    Places(Vec<Place>),
    /// It is defined in this file of the board support, which is not in the project.
    Outside(String),
    Edits(Edits),
    Fixes(Vec<Fix>),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Hint,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: String,
    /// What the first fix does, if there is one.
    pub fix: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Starting,
    Ready,
    /// Not needed for a while. It starts again with the next change.
    Resting,
    /// It cannot go on.
    Stopped(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    State(State),
    /// Everything that is wrong with a file that had this text.
    Problems {
        version: u64,
        file: String,
        text: Arc<String>,
        problems: Vec<Problem>,
    },
    /// The answer to a question about this version of the project.
    Answer {
        id: u64,
        version: u64,
        answer: Answer,
    },
}

/// Runs beside the window and never makes it wait.
pub struct Helper {
    events: Sender<Event>,
    news: Receiver<News>,
    control: Arc<Control>,
    worker: Option<JoinHandle<()>>,
}

enum Event {
    Project(Box<Project>),
    Ask(u64, Question),
    /// From the run of clangd with this number.
    Message(u64, Value),
    Closed(u64),
    End,
}

/// Whether the tools have what this needs for any board.
pub fn is_installed(tools: &Path) -> bool {
    program(tools).is_file()
}

fn program(tools: &Path) -> PathBuf {
    live::tool(&tools.join(FOLDER).join("bin"), "clangd")
}

impl Helper {
    /// `wake` is called whenever there are news.
    pub fn start(tools: &Path, wake: impl Fn() + Send + 'static) -> Self {
        Self::with(Program { tools: tools.into(), arguments: Vec::new(), flags: None }, wake)
    }

    fn with(program: Program, wake: impl Fn() + Send + 'static) -> Self {
        let (events, received) = mpsc::channel();
        let (sender, news) = mpsc::channel();
        let control = Arc::new(Control::default());
        let mut worker = Worker {
            program,
            tell: Box::new(move |news| {
                // The window may be gone already.
                let _ = sender.send(news);
                wake();
            }),
            events: events.clone(),
            control: control.clone(),
            project: Project::default(),
            session: None,
            flags: BTreeMap::new(),
            runs: 0,
            failures: 0,
            stopped: false,
            used: Instant::now(),
        };
        let worker = std::thread::spawn(move || worker.run(&received));
        Self { events, news, control, worker: Some(worker) }
    }

    pub fn show(&self, project: Project) {
        let _ = self.events.send(Event::Project(Box::new(project)));
    }
    /// The answer has the same number.
    pub fn ask(&self, id: u64, question: Question) {
        let _ = self.events.send(Event::Ask(id, question));
    }
    pub fn news(&self) -> impl Iterator<Item = News> + '_ {
        self.news.try_iter()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.control.cancelled.store(true, Ordering::Relaxed);
        let _ = self.events.send(Event::End);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// What to run. Tests have a program and flags of their own.
struct Program {
    tools: PathBuf,
    arguments: Vec<String>,
    flags: Option<flags::Flags>,
}

struct Worker {
    program: Program,
    tell: Box<dyn Fn(News) + Send>,
    /// For the threads that read what clangd says.
    events: Sender<Event>,
    control: Arc<Control>,
    project: Project,
    session: Option<Session>,
    flags: BTreeMap<String, Arc<flags::Flags>>,
    runs: u64,
    failures: usize,
    stopped: bool,
    /// When the user last did something.
    used: Instant,
}

impl Worker {
    fn run(&mut self, events: &Receiver<Event>) {
        loop {
            let due = self.session.as_ref().map(|session| session.due(self.used + IDLE));
            let first = match due {
                None => events.recv().ok(),
                Some(due) => match events.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    Err(RecvTimeoutError::Timeout) => {
                        self.tick();
                        continue;
                    }
                    event => event.ok(),
                },
            };
            let Some(first) = first else { return };
            let mut queue = VecDeque::from([first]);
            queue.extend(events.try_iter());
            while let Some(event) = queue.pop_front() {
                match event {
                    Event::End => return,
                    Event::Project(project) => {
                        // While this was busy, the user typed on. Only the last text matters, unless there
                        // is a question about one before it.
                        let newer = queue.iter().find_map(|event| match event {
                            Event::Project(_) => Some(true),
                            Event::Ask(..) => Some(false),
                            _ => None,
                        });
                        if newer != Some(true) {
                            self.show(*project);
                        }
                    }
                    Event::Ask(id, question) => self.ask(id, question),
                    Event::Message(run, message) if run == self.runs => self.message(&message),
                    Event::Closed(run) if run == self.runs => self.failed("The code helper ended unexpectedly."),
                    Event::Message(..) | Event::Closed(_) => {}
                }
            }
            // Work that never pauses must not keep a hung request alive.
            self.tick();
        }
    }

    fn tick(&mut self) {
        let Some(session) = &mut self.session else { return };
        let now = Instant::now();
        if now >= self.used + IDLE && !session.is_busy() {
            self.session = None;
            (self.tell)(News::State(State::Resting));
        } else if session.tick(now).is_err() {
            self.failed("The code helper did not answer in time.");
        }
    }

    fn show(&mut self, project: Project) {
        self.used = Instant::now();
        if project.board != self.project.board {
            self.end(None);
            // What stopped it may only be missing for the other board.
            (self.stopped, self.failures) = (false, 0);
        }
        self.project = project;
        self.update();
    }

    /// Bring clangd up to date, and start it if it does not run. False if it cannot.
    fn update(&mut self) -> bool {
        if self.stopped || self.project.board.is_none() {
            return false;
        }
        if self.session.is_none() {
            (self.tell)(News::State(State::Starting));
            match self.open() {
                Ok(session) => self.session = Some(session),
                Err(e) => {
                    self.stop(e.to_string());
                    return false;
                }
            }
        }
        let shown = self.session.as_mut().is_some_and(|session| session.show(&self.project, &*self.tell).is_ok());
        if !shown {
            self.failed("The code helper could not write its files.");
        }
        shown
    }

    fn open(&mut self) -> Result<Session> {
        let board = self.project.board.ok_or("No project yet")?;
        let folder = session::Folder::new()?;
        // The files of an added board can change under its name.
        let known = self.flags.get(&board.to_string()).filter(|_| board.family() != Family::Added);
        let flags = match known {
            Some(flags) => flags.clone(),
            None => {
                let flags = match &self.program.flags {
                    Some(flags) => flags.clone(),
                    None => flags::read(&self.control, &self.program.tools, board, folder.path())?,
                };
                let flags = Arc::new(flags);
                self.flags.insert(board.to_string(), flags.clone());
                flags
            }
        };
        self.runs += 1;
        let run = self.runs;
        let events = self.events.clone();
        let large = match board.family() {
            Family::Esp32 | Family::Esp8266 | Family::Added => true,
            Family::Avr => false,
        };
        Session::start(
            &program(&self.program.tools),
            &self.program.arguments,
            flags,
            folder,
            large,
            move |message| {
                let event = message.map_or(Event::Closed(run), |message| Event::Message(run, message));
                events.send(event).is_ok()
            },
        )
    }

    fn ask(&mut self, id: u64, question: Question) {
        self.used = Instant::now();
        let version = self.project.version;
        let running = self.session.is_some() || self.update();
        match &mut self.session {
            Some(session) if running => session.ask(id, question, &self.project, &*self.tell),
            _ => {
                let answer = Answer::Failed("The code helper is not running.".into());
                (self.tell)(News::Answer { id, version, answer });
            }
        }
    }

    fn message(&mut self, message: &Value) {
        let Some(session) = &mut self.session else { return };
        if let Err(e) = session.message(message, &self.project, &*self.tell) {
            self.failed(&e.to_string());
        } else if session.started.elapsed() > STABLE {
            self.failures = 0;
        }
    }

    /// End clangd. Questions that wait for it get an answer.
    fn end(&mut self, why: Option<&str>) {
        if let Some(session) = self.session.take() {
            for (id, version) in session.questions() {
                let answer = Answer::Failed(why.unwrap_or("The code helper starts again.").into());
                (self.tell)(News::Answer { id, version, answer });
            }
        }
    }

    /// Start again with the next change, or give up.
    fn failed(&mut self, why: &str) {
        self.end(Some(why));
        self.failures += 1;
        if self.failures >= FAILURES {
            self.stop(format!("{why} It was started {FAILURES} times."));
        } else if self.failures == 1 {
            self.update();
        } else {
            (self.tell)(News::State(State::Resting));
        }
    }

    fn stop(&mut self, why: String) {
        self.stopped = true;
        (self.tell)(News::State(State::Stopped(why)));
    }
}
