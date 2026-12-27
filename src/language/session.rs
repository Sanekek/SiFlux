//! One run of clangd: its files, the documents it has open and the requests it has not answered.
use super::{
    Answer, Ask, Files, Fix, LIBRARIES, News, Project, Question, Severity, State, answer, flags::Flags, unit::Unit,
};
use crate::{
    Result, library, live,
    platform::{self, Reach, Tool},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

/// clangd reads the sketch under this name. No file of a project starts with a dot.
const SKETCH: &str = "sketch/.sketch.cpp";
/// Code to format. It is apart from the rest, so nothing it includes is read.
const FORMAT: &str = "format.cpp";
/// Bound on one message.
const MAX: u64 = 32 << 20;
/// clangd hangs if an answer takes longer.
const PATIENCE: Duration = Duration::from_secs(30);
/// Files that change while the user types are only read again after a pause.
const PAUSE: Duration = Duration::from_millis(400);
/// Names from headers take a moment after the start. Until then, a list without any is not the truth.
const YOUNG: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_millis(300);
/// Files that are read at the same time to find the uses of a name.
const AT_ONCE: usize = 2;

type Tell<'a> = &'a dyn Fn(News);

/// A private folder that goes away with its owner.
pub struct Folder {
    path: PathBuf,
    name: String,
}

impl Folder {
    pub fn new() -> Result<Self> {
        let name = live::new_id("siflux-code")?;
        // By its real path: macOS keeps this folder behind a link, and clangd loses names if it is told that one.
        let path = platform::Dir::open(&env::temp_dir().canonicalize()?)?.location()?.join(&name);
        platform::create_dir(&path)?;
        Ok(Self { path, name })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// The path below this folder. clangd may write the one above in another way.
    fn inside(&self, uri: &str) -> std::result::Result<String, String> {
        let path = decode(uri);
        match path.split_once(&format!("/{}/", self.name)) {
            Some((_, inside)) => Ok(inside.into()),
            None => Err(path.rsplit('/').next().unwrap_or_default().into()),
        }
    }
    fn uri(&self, inside: &str) -> String {
        encode(&format!("{}/{inside}", self.path.to_string_lossy()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // It is in the temporary folder, which the system empties.
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn encode(path: &str) -> String {
    let path = if cfg!(windows) { format!("/{}", path.replace('\\', "/")) } else { path.into() };
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(b.into());
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(uri: &str) -> String {
    let mut out = Vec::new();
    let mut rest = uri.strip_prefix("file://").unwrap_or(uri).as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| b == b'%').and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(b) => {
                out.push(b);
                rest = &after[2..];
            }
            None => {
                out.push(b);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Document {
    version: u64,
    /// The version of the project with this text.
    project: u64,
    unit: Arc<Unit>,
    /// The files in it as they were.
    files: Files,
    /// When it was last shown.
    shown: Instant,
    /// clangd has not said anything about this version since then.
    since: Option<Instant>,
    /// Lines and what would help there.
    fixes: Vec<(String, std::ops::Range<usize>, Fix)>,
    /// Only open to find uses of a name.
    brief: bool,
}

struct Request {
    question: (u64, Question),
    version: u64,
    unit: Arc<Unit>,
    step: Step,
    since: Instant,
}

#[derive(PartialEq)]
enum Step {
    Answer,
    /// Find out where a name comes from before it gets another one.
    Origin,
}

/// A question about the whole project. clangd first has to read the files with the name.
struct Search {
    question: (u64, Question),
    version: u64,
    files: Vec<String>,
}

pub struct Session {
    pub started: Instant,
    tool: Tool,
    out: Option<Sender<Vec<u8>>>,
    folder: Folder,
    flags: Arc<Flags>,
    /// What is on disk, by the path below the folder.
    disk: Files,
    /// How many files were written so far.
    writes: u64,
    includes: Vec<String>,
    documents: BTreeMap<String, Document>,
    /// How many of them stay open.
    room: usize,
    requests: BTreeMap<u64, Request>,
    /// The first request, which tells whether this works at all.
    greeting: Option<Instant>,
    search: Option<Search>,
    last: u64,
    /// When to say that other files have changed.
    save: Option<Instant>,
    retry: Option<(Instant, u64, Question, u64)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.out.take());
        if let Err(e) = self.tool.stop() {
            eprintln!("The code helper did not stop. {e}");
        }
    }
}

/// Read messages until the end. Anything else ends it too.
fn read(from: impl Read, mut each: impl FnMut(Option<Value>) -> bool) {
    let mut from = BufReader::new(from);
    let mut next = || -> io::Result<Value> {
        let mut length = None;
        loop {
            let mut line = Vec::new();
            if from.by_ref().take(4096).read_until(b'\n', &mut line)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let line = String::from_utf8_lossy(&line);
            match line.trim().split_once(':') {
                Some((name, value)) if name.eq_ignore_ascii_case("content-length") => {
                    length = value.trim().parse::<u64>().ok().filter(|length| *length <= MAX);
                    if length.is_none() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                }
                None if line.trim().is_empty() && length.is_some() => break,
                _ => {}
            }
        }
        let mut body = Vec::new();
        from.by_ref().take(length.unwrap_or_default()).read_to_end(&mut body)?;
        Ok(serde_json::from_slice(&body)?)
    };
    loop {
        let message = next().ok();
        let end = message.is_none();
        if !each(message) || end {
            return;
        }
    }
}

impl Session {
    /// `each` gets every message, and nothing at the end. It says whether to go on.
    pub fn start(
        program: &Path,
        arguments: &[String],
        flags: Arc<Flags>,
        folder: Folder,
        large: bool,
        each: impl FnMut(Option<Value>) -> bool + Send + 'static,
    ) -> Result<Self> {
        if !program.is_file() {
            return Err("clangd is missing. Add it in Tools → Compiler setup.".into());
        }
        platform::check_unlinked(program)?;
        for name in ["home", "sketch", "libraries"] {
            fs::create_dir(folder.path().join(name))?;
        }
        let compilers = [&flags.cpp, &flags.c].map(|command| command.first().cloned().unwrap_or_default());
        let mut tool = Tool::start(program, &folder.path().join("home"), Reach::Everything, |cmd| {
            cmd.args(arguments);
            cmd.args([
                // Settings of the user or of the project change what it does, and can start programs.
                "--enable-config=false",
                "--background-index=false",
                "--clang-tidy=false",
                "--header-insertion=never",
                "--pch-storage=memory",
                "--limit-results=200",
                "--log=error",
                "-j=2",
                &format!("--query-driver={}", compilers.join(",")),
            ]);
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        })
        .map_err(|e| format!("Cannot start clangd. {e}"))?;
        let (stdout, stdin) = (tool.child.stdout.take(), tool.child.stdin.take());
        let (Some(stdout), Some(mut stdin)) = (stdout, stdin) else {
            return Err("clangd has no pipes".into());
        };
        // clangd may stop reading while it writes, so neither waits for the other here.
        thread::spawn(move || read(stdout, each));
        let (out, messages) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            while let Ok(message) = messages.recv() {
                if stdin.write_all(&message).and_then(|()| stdin.flush()).is_err() {
                    return;
                }
            }
        });
        let mut session = Self {
            started: Instant::now(),
            tool,
            out: Some(out),
            folder,
            flags,
            disk: Files::new(),
            writes: 0,
            includes: Vec::new(),
            documents: BTreeMap::new(),
            room: if large { 2 } else { 5 },
            requests: BTreeMap::new(),
            greeting: Some(Instant::now()),
            search: None,
            last: 0,
            save: None,
            retry: None,
        };
        session.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": session.folder.uri("sketch"),
                "capabilities": {
                    "general": {"positionEncodings": ["utf-8"]},
                    "offsetEncoding": ["utf-8"],
                    "textDocument": {
                        "completion": {"completionItem": {"labelDetailsSupport": true}, "editsNearCursor": true},
                        "signatureHelp": {"signatureInformation": {"parameterInformation": {"labelOffsetSupport": true}}},
                        "hover": {"contentFormat": ["markdown"]},
                        "publishDiagnostics": {"codeActionsInline": true, "relatedInformation": true},
                    },
                },
            }),
        );
        session.notify("initialized", json!({}));
        Ok(session)
    }

    fn send(&self, mut message: Value) {
        message["jsonrpc"] = json!("2.0");
        let body = message.to_string();
        let message = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        // If nobody takes it, clangd has ended, which the other thread reports.
        let _ = self.out.as_ref().map(|out| out.send(message.into_bytes()));
    }
    fn notify(&self, method: &str, params: Value) {
        self.send(json!({"method": method, "params": params}));
    }
    fn request(&mut self, method: &str, params: Value) -> u64 {
        self.last += 1;
        self.send(json!({"id": self.last, "method": method, "params": params}));
        self.last
    }

    pub fn is_busy(&self) -> bool {
        !self.requests.is_empty() || self.search.is_some()
    }

    /// Questions without an answer, with the version they are about.
    pub fn questions(&self) -> Vec<(u64, u64)> {
        let requests = self.requests.values().map(|request| (request.question.0, request.version));
        let search = self.search.iter().map(|search| (search.question.0, search.version));
        let retry = self.retry.iter().map(|(_, id, _, version)| (*id, *version));
        requests.chain(search).chain(retry).collect()
    }

    fn oldest(&self) -> Option<Instant> {
        let documents = self.documents.values().filter_map(|document| document.since);
        documents.chain(self.requests.values().map(|request| request.since)).chain(self.greeting).min()
    }

    /// When something is to do, at the latest.
    pub fn due(&self, idle: Instant) -> Instant {
        let retry = self.retry.as_ref().map(|retry| retry.0);
        [self.oldest().map(|at| at + PATIENCE), self.save, retry].into_iter().flatten().fold(idle, Instant::min)
    }

    /// Do what is due. An error says that clangd hangs.
    pub fn tick(&mut self, now: Instant) -> Result<()> {
        if self.oldest().is_some_and(|at| now >= at + PATIENCE) {
            return Err("clangd does not answer".into());
        }
        if self.save.take_if(|at| now >= *at).is_some() {
            // It then looks whether what the open documents include has changed.
            if let Some(name) = self.documents.keys().next() {
                self.notify("textDocument/didSave", json!({"textDocument": {"uri": self.folder.uri(name)}}));
            }
        }
        if let Some((_, id, question, version)) = self.retry.take_if(|(at, ..)| now >= *at) {
            self.ask_about(id, question, version, "textDocument/completion", json!({}), Step::Answer);
        }
        Ok(())
    }

    /// Bring the files and documents to the state of the project.
    pub fn show(&mut self, project: &Project, tell: Tell) -> Result<()> {
        let is_moved = self.write(project)?;
        let now = Instant::now();
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        if project.files.contains_key(&project.main) {
            wanted.insert(SKETCH.into());
        }
        if let Some(name) = project.shown.as_ref().and_then(|file| document(file))
            && self.has(&name, project)
        {
            if let Some(document) = self.documents.get_mut(&name) {
                (document.shown, document.brief) = (now, false);
            }
            wanted.insert(name);
        }
        // Other files stay open while there is room, so their errors stay up to date.
        let mut others: Vec<_> = self
            .documents
            .iter()
            .filter(|(name, document)| !document.brief && !wanted.contains(*name) && self.has(name, project))
            .map(|(name, document)| (document.shown, name.clone()))
            .collect();
        others.sort();
        wanted.extend(others.into_iter().rev().take(self.room.saturating_sub(wanted.len())).map(|(_, name)| name));
        // Whoever waits for the uses of a name asks about files that are different now.
        if self.search.as_ref().is_some_and(|search| search.version != project.version)
            && let Some(search) = self.search.take()
        {
            let answer = Answer::Failed("The code changed. Try again.".into());
            tell(News::Answer { id: search.question.0, version: search.version, answer });
        }
        for name in self.documents.keys().filter(|name| !wanted.contains(*name)).cloned().collect::<Vec<_>>() {
            self.close(&name, tell);
        }
        for name in wanted {
            self.open(&name, project, false, is_moved);
        }
        Ok(())
    }

    fn has(&self, name: &str, project: &Project) -> bool {
        if name == SKETCH { project.files.contains_key(&project.main) } else { self.disk.contains_key(name) }
    }

    /// Write what has changed. True if other folders have headers now.
    fn write(&mut self, project: &Project) -> Result<bool> {
        let mut wanted = Files::new();
        for (name, text) in &project.files {
            if crate::desktop::is_source(name) && library::check_path(name).is_ok() {
                wanted.insert(format!("sketch/{name}"), text.clone());
            }
        }
        let mut includes = vec![format!("-I{}", self.folder.path().join("sketch").to_string_lossy())];
        for (dir, files) in project.libraries.iter().filter(|(dir, _)| library::valid_dir(dir)) {
            let is_code = |path: &str| {
                library::kind(path).is_some_and(|kind| kind == library::Kind::Source)
                    && library::check_path(path).is_ok()
            };
            for (path, text) in files.iter().filter(|(path, _)| is_code(path)) {
                wanted.insert(format!("{LIBRARIES}{dir}/{path}"), text.clone());
            }
            let has = |folder: &str| files.keys().any(|path| path.starts_with(folder));
            let folders: &[&str] = match (has("src/"), has("utility/")) {
                (true, _) => &["src"],
                (false, true) => &["", "utility"],
                (false, false) => &[""],
            };
            let root = self.folder.path().join("libraries").join(dir);
            includes.extend(folders.iter().map(|folder| format!("-I{}", root.join(folder).to_string_lossy())));
        }
        let gone: Vec<_> = self.disk.keys().filter(|name| !wanted.contains_key(*name)).cloned().collect();
        let mut changed = !gone.is_empty();
        for name in gone {
            fs::remove_file(self.folder.path().join(&name))?;
            self.disk.remove(&name);
        }
        for (name, text) in wanted {
            let old = self.disk.get(&name);
            if old.is_some_and(|old| Arc::ptr_eq(old, &text) || *old == text) {
                continue;
            }
            let path = self.folder.path().join(&name);
            if let Some(parent) = path.parent().filter(|_| old.is_none()) {
                fs::create_dir_all(parent)?;
            }
            let mut target = fs::File::create(path)?;
            target.write_all(text.as_bytes())?;
            // clangd tells versions of a file apart by their length and their time in whole seconds, so each
            // one gets a second of its own.
            self.writes += 1;
            target.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000 + self.writes))?;
            // The sketch itself is only read as a document.
            changed |= !name.ends_with(".ino");
            self.disk.insert(name, text);
        }
        if changed {
            self.save = Some(Instant::now() + PAUSE);
        }
        let is_moved = std::mem::replace(&mut self.includes, includes) != self.includes;
        Ok(is_moved)
    }

    fn command(&self, name: &str) -> Vec<String> {
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        let is_c = ending == "c";
        let mut command = if is_c { self.flags.c.clone() } else { self.flags.cpp.clone() };
        command.extend(self.includes.iter().chain(&self.flags.bundled).cloned());
        let is_header = !matches!(ending, "c" | "cc" | "cpp" | "cxx");
        let kind = if is_c {
            "c"
        } else if is_header {
            "c++-header"
        } else {
            "c++"
        };
        command.extend(["-x", kind].map(Into::into));
        // Arduino adds it to the sketch. A header is read after the code that includes it did.
        if name == SKETCH || is_header {
            command.extend(["-include", "Arduino.h"].map(Into::into));
        }
        command.push(self.folder.path().join(name).to_string_lossy().into_owned());
        command
    }

    fn configure(&self, name: &str, command: &[String]) {
        let path = self.folder.path().join(name).to_string_lossy().into_owned();
        let folder = self.folder.path().join("home").to_string_lossy().into_owned();
        let change = json!({path: {"workingDirectory": folder, "compilationCommand": command}});
        self.notify(
            "workspace/didChangeConfiguration",
            json!({"settings": {"compilationDatabaseChanges": change}}),
        );
    }

    /// Open a document or give it the text that it has now.
    fn open(&mut self, name: &str, project: &Project, brief: bool, is_moved: bool) {
        let (unit, files) = if name == SKETCH {
            let unit = Unit::sketch(&project.main, &project.files);
            let files =
                unit.files().filter_map(|file| Some((file.into(), project.files.get(file)?.clone()))).collect();
            (unit, files)
        } else {
            let (Some(file), Some(text)) = (file(name), self.disk.get(name)) else { return };
            (Unit::plain(file, text), Files::from([(file.into(), text.clone())]))
        };
        let uri = self.folder.uri(name);
        let now = Instant::now();
        let is_open = self.documents.contains_key(name);
        if !is_open || is_moved {
            self.configure(name, &self.command(name));
        }
        if let Some(document) = self.documents.get_mut(name) {
            document.project = project.version;
            if document.unit.text != unit.text {
                document.version += 1;
                document.since = Some(now);
                let version = document.version;
                let text = json!([{"text": unit.text}]);
                let params = json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": text});
                self.notify("textDocument/didChange", params);
            }
            if let Some(document) = self.documents.get_mut(name) {
                (document.unit, document.files) = (Arc::new(unit), files);
            }
            return;
        }
        let kind = if name.ends_with(".c") { "c" } else { "cpp" };
        // Numbers go on after a document was closed, so nothing about the old one fits the new one.
        self.last += 1;
        let text = json!({"uri": uri, "languageId": kind, "version": self.last, "text": unit.text});
        self.notify("textDocument/didOpen", json!({"textDocument": text}));
        self.documents.insert(
            name.into(),
            Document {
                version: self.last,
                project: project.version,
                unit: Arc::new(unit),
                files,
                shown: now,
                since: Some(now),
                fixes: Vec::new(),
                brief,
            },
        );
    }

    fn close(&mut self, name: &str, tell: Tell) {
        let Some(document) = self.documents.remove(name) else { return };
        self.notify("textDocument/didClose", json!({"textDocument": {"uri": self.folder.uri(name)}}));
        if !document.brief {
            for (file, text) in document.files {
                tell(News::Problems { version: document.project, file, text, problems: Vec::new() });
            }
        }
    }

    pub fn ask(&mut self, id: u64, question: Question, project: &Project, tell: Tell) {
        let version = project.version;
        let same = |old: &Question| std::mem::discriminant(&old.ask) == std::mem::discriminant(&question.ask);
        // Only the last question of a kind matters.
        let old: Vec<_> = self.requests.iter().filter(|(_, r)| same(&r.question.1)).map(|(id, _)| *id).collect();
        let mut dropped = Vec::new();
        for request in old {
            self.notify("$/cancelRequest", json!({"id": request}));
            dropped.extend(self.requests.remove(&request).map(|r| (r.question.0, r.version)));
        }
        dropped.extend(self.retry.take_if(|(_, _, old, _)| same(old)).map(|(_, id, _, version)| (id, version)));
        dropped.extend(self.search.take_if(|search| same(&search.question.1)).map(|s| (s.question.0, s.version)));
        for (id, version) in dropped {
            tell(News::Answer { id, version, answer: Answer::Failed(String::new()) });
        }
        let sent = match &question.ask {
            Ask::Complete => {
                self.ask_about(id, question, version, "textDocument/completion", json!({}), Step::Answer)
            }
            Ask::Signature => {
                self.ask_about(id, question, version, "textDocument/signatureHelp", json!({}), Step::Answer)
            }
            Ask::Hover => self.ask_about(id, question, version, "textDocument/hover", json!({}), Step::Answer),
            Ask::Fix => {
                tell(News::Answer { id, version, answer: Answer::Fixes(self.fixes(&question)) });
                true
            }
            Ask::Format { width, tabs } => self.format(id, &question, version, (*width, *tabs)),
            Ask::Define | Ask::Uses | Ask::Rename(_) => {
                self.search =
                    Some(Search { files: self.files_with_name(&question), question: (id, question), version });
                self.search_on(project);
                return;
            }
        };
        if !sent {
            tell(News::Answer { id, version, answer: Answer::Failed("Nothing is known about this file.".into()) });
        }
    }

    /// Send a request about a place. False if its file is not open.
    fn ask_about(
        &mut self,
        id: u64,
        question: Question,
        version: u64,
        method: &str,
        mut params: Value,
        step: Step,
    ) -> bool {
        let name = document(&question.file);
        let Some((name, document)) = name.and_then(|name| self.documents.get_key_value(&name)) else {
            return false;
        };
        let Some((line, column)) = document.unit.place(&question.file, question.at) else { return false };
        params["textDocument"] = json!({"uri": self.folder.uri(name)});
        params["position"] = json!({"line": line, "character": column});
        let unit = document.unit.clone();
        let request = self.request(method, params);
        let since = Instant::now();
        self.requests.insert(request, Request { question: (id, question), version, unit, step, since });
        true
    }

    fn fixes(&self, question: &Question) -> Vec<Fix> {
        let document = document(&question.file).and_then(|name| self.documents.get(&name));
        let here = document.into_iter().flat_map(|document| &document.fixes);
        here.filter(|(file, lines, _)| *file == question.file && (lines.start..=lines.end).contains(&question.at))
            .map(|(.., fix)| fix.clone())
            .collect()
    }

    fn format(&mut self, id: u64, question: &Question, version: u64, (width, tabs): (usize, bool)) -> bool {
        let Some(text) = document(&question.file)
            .and_then(|name| self.documents.get(&name))
            .and_then(|document| document.files.get(&question.file))
            .cloned()
        else {
            return false;
        };
        let style = json!({
            "BasedOnStyle": "LLVM",
            "IndentWidth": width,
            "TabWidth": width,
            "UseTab": if tabs { "Always" } else { "Never" },
            "AccessModifierOffset": -i64::try_from(width).unwrap_or_default(),
            "ContinuationIndentWidth": 2 * width,
            // Only the user knows where a line should end, and which order headers need.
            "ColumnLimit": 0,
            "ReflowComments": false,
            "SortIncludes": "Never",
            "SortUsingDeclarations": false,
            "DerivePointerAlignment": true,
            "AlignEscapedNewlines": "DontAlign",
            "AllowShortBlocksOnASingleLine": "Always",
            "AllowShortCaseLabelsOnASingleLine": true,
            "AllowShortFunctionsOnASingleLine": "All",
            "AllowShortIfStatementsOnASingleLine": "AllIfsAndElse",
            "AllowShortLoopsOnASingleLine": true,
            "IndentCaseLabels": true,
            "MaxEmptyLinesToKeep": 2,
        });
        if fs::write(self.folder.path().join(".clang-format"), style.to_string()).is_err() {
            return false;
        }
        let path = self.folder.path().join(FORMAT).to_string_lossy().into_owned();
        self.configure(FORMAT, &["clang++", "-nostdinc", "-fsyntax-only", &path].map(Into::into));
        let uri = self.folder.uri(FORMAT);
        self.last += 1;
        let document = json!({"uri": uri, "languageId": "cpp", "version": self.last, "text": *text});
        self.notify("textDocument/didOpen", json!({"textDocument": document}));
        let options = json!({"tabSize": width, "insertSpaces": !tabs});
        let request =
            self.request("textDocument/formatting", json!({"textDocument": {"uri": uri}, "options": options}));
        self.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
        let unit = Arc::new(Unit::plain(&question.file, &text));
        let question = (id, question.clone());
        let since = Instant::now();
        self.requests.insert(request, Request { question, version, unit, step: Step::Answer, since });
        true
    }

    /// Files of the project that have the name in question and are not open.
    fn files_with_name(&self, question: &Question) -> Vec<String> {
        let text = document(&question.file)
            .and_then(|name| self.documents.get(&name))
            .and_then(|document| document.files.get(&question.file));
        let Some(name) = text.map(|text| answer::word(text, question.at)).filter(|name| !name.is_empty()) else {
            return Vec::new();
        };
        self.disk
            .iter()
            .filter(|(path, _)| path.starts_with("sketch/") && !path.ends_with(".ino") && !path.ends_with(".S"))
            .filter(|(path, text)| !self.documents.contains_key(*path) && answer::has_word(text, name))
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Read the next files, or ask the question once all are read.
    fn search_on(&mut self, project: &Project) {
        while self.documents.values().filter(|document| document.brief).count() < AT_ONCE {
            let Some(name) = self.search.as_mut().and_then(|search| search.files.pop()) else { break };
            self.open(&name, project, true, false);
        }
        // A file that is not read yet may be the one that has the answer.
        if self.search.is_some() && self.documents.values().all(|document| document.since.is_none()) {
            self.search_ends();
        }
    }

    fn search_ends(&mut self) {
        let Some(Search { question: (id, question), version, .. }) = self.search.take() else { return };
        let (method, params, step) = match &question.ask {
            Ask::Uses => {
                ("textDocument/references", json!({"context": {"includeDeclaration": true}}), Step::Answer)
            }
            Ask::Rename(_) => ("textDocument/definition", json!({}), Step::Origin),
            _ => ("textDocument/definition", json!({}), Step::Answer),
        };
        self.ask_about(id, question, version, method, params, step);
    }

    pub fn message(&mut self, message: &Value, project: &Project, tell: Tell) -> Result<()> {
        match (message["method"].as_str(), message["id"].as_u64()) {
            (Some("textDocument/publishDiagnostics"), _) => self.problems(&message["params"], project, tell),
            // It asks for nothing that it would need to go on.
            (Some(_), Some(_)) => {
                let error = json!({"code": -32601, "message": "not supported"});
                self.send(json!({"id": message["id"], "error": error}));
            }
            (Some(_), None) => {}
            (None, Some(1)) if self.greeting.is_some() => {
                self.greeting = None;
                let encoding = &message["result"]["offsetEncoding"];
                let position = &message["result"]["capabilities"]["positionEncoding"];
                if encoding != "utf-8" && position != "utf-8" {
                    return Err("This clangd counts letters in another way.".into());
                }
                tell(News::State(State::Ready));
            }
            (None, Some(id)) => {
                if let Some(request) = self.requests.remove(&id) {
                    self.answered(request, message, project, tell);
                }
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn problems(&mut self, params: &Value, project: &Project, tell: Tell) {
        let Ok(name) = self.folder.inside(params["uri"].as_str().unwrap_or_default()) else { return };
        let Some(document) = self.documents.get_mut(&name) else { return };
        if params["version"].as_u64().is_some_and(|version| version != document.version) {
            return;
        }
        document.since = None;
        if document.brief {
            self.close(&name, tell);
            self.search_on(project);
            return;
        }
        let Some(document) = self.documents.get(&name) else { return };
        let unit = document.unit.clone();
        let mut found: BTreeMap<_, _> = document.files.keys().map(|file| (file.clone(), Vec::new())).collect();
        let mut fixes = Vec::new();
        for diagnostic in params["diagnostics"].as_array().into_iter().flatten() {
            let Some((file, mut problem)) = answer::problem(diagnostic, &unit, |uri| self.folder.inside(uri))
            else {
                continue;
            };
            let actions = diagnostic["codeActions"].as_array().into_iter().flatten();
            let helpful: Vec<_> = actions
                .filter_map(|action| {
                    let title = action["title"].as_str().unwrap_or_default().to_owned();
                    let edits = self.edits(&action["edit"], &unit).ok().filter(|edits| !edits.is_empty())?;
                    Some(Fix { title, edits })
                })
                .collect();
            problem.fix = helpful.first().map(|fix| fix.title.clone());
            let Some(text) = document.files.get(file) else { continue };
            if let Some(at) = helpful.first().and_then(|fix| answer::missing(fix, file, text, &problem)) {
                problem.range = at;
            }
            let line = text[..problem.range.start].rfind('\n').map_or(0, |i| i + 1);
            let end = text[problem.range.end..].find('\n').map_or(text.len(), |i| problem.range.end + i);
            fixes.extend(helpful.into_iter().map(|fix| (file.to_owned(), line..end, fix)));
            found.entry(file.to_owned()).or_default().push(problem);
        }
        if let Some(document) = self.documents.get_mut(&name) {
            document.fixes = fixes;
            for (file, problems) in found {
                let Some(text) = document.files.get(&file).cloned() else { continue };
                tell(News::Problems { version: document.project, file, text, problems });
            }
        }
        self.search_on(project);
    }

    /// The bytes that a place in a document means. Err has the name of a file outside of the project.
    fn place(&self, uri: &str, range: &Value, sketch: &Unit) -> std::result::Result<Option<super::Place>, String> {
        let name = self.folder.inside(uri)?;
        let Some((from, to)) = answer::range(range) else { return Ok(None) };
        if name == SKETCH {
            let range = sketch.offset(from)..sketch.offset(to);
            let origin = (range.start <= range.end).then(|| sketch.origin(range)).flatten();
            return Ok(origin.map(|(file, range)| super::Place { file: file.into(), range }));
        }
        // Some systems do not tell apart names that differ in case.
        let found = self
            .disk
            .get_key_value(&name)
            .or_else(|| self.disk.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)));
        let Some((name, text)) = found else { return Err(name.rsplit('/').next().unwrap_or_default().into()) };
        let lines = super::unit::line_starts(text);
        let (from, to) = (super::unit::offset(text, &lines, from), super::unit::offset(text, &lines, to));
        Ok(file(name).filter(|_| from <= to).map(|file| super::Place { file: file.into(), range: from..to }))
    }

    /// Edits by file, without those in lines that no file has.
    fn edits(&self, edit: &Value, sketch: &Unit) -> std::result::Result<super::Edits, String> {
        let mut out = super::Edits::new();
        for (uri, edits) in edit["changes"].as_object().into_iter().flatten() {
            for edit in edits.as_array().into_iter().flatten() {
                if let Some(place) = self.place(uri, &edit["range"], sketch)? {
                    let text = edit["newText"].as_str().unwrap_or_default().to_owned();
                    out.entry(place.file).or_default().push(super::Edit { range: place.range, text });
                }
            }
        }
        out.values_mut().for_each(answer::sort);
        Ok(out)
    }

    fn answered(&mut self, request: Request, message: &Value, project: &Project, tell: Tell) {
        let Request { question: (id, question), version, unit, step, .. } = request;
        let result = &message["result"];
        let done = |answer| tell(News::Answer { id, version, answer });
        if let Some(error) = message["error"]["message"].as_str() {
            let error = error.lines().next().unwrap_or_default();
            return done(Answer::Failed(format!("clangd says: {error}")));
        }
        let whole = matches!(question.ask, Ask::Define | Ask::Uses | Ask::Rename(_) | Ask::Format { .. });
        if whole && version != project.version {
            return done(Answer::Failed("The code changed. Try again.".into()));
        }
        // clangd names the sketch as a whole in answers about other files too.
        let sketch = self.documents.get(SKETCH).map_or(unit.clone(), |document| document.unit.clone());
        done(match &question.ask {
            Ask::Complete => {
                let (items, complete) = answer::items(result, &unit);
                if items.is_empty() && self.started.elapsed() < YOUNG {
                    if version == project.version {
                        self.retry = Some((Instant::now() + RETRY, id, question, version));
                        return;
                    }
                    return done(Answer::Items(items, false));
                }
                Answer::Items(items, complete)
            }
            Ask::Signature => Answer::Signature(answer::signature(result)),
            Ask::Hover => Answer::Hover(answer::hover(result)),
            Ask::Define | Ask::Uses | Ask::Rename(_) if step == Step::Origin || result.is_array() => {
                let mut places = Vec::new();
                let mut outside = None;
                let found = result.as_array().map(Vec::as_slice).unwrap_or_default();
                for location in found {
                    match self.place(location["uri"].as_str().unwrap_or_default(), &location["range"], &sketch) {
                        Ok(Some(place)) => places.push(place),
                        // A declaration that only the build has. The place itself is what it declares.
                        Ok(None) if question.ask != Ask::Uses => {
                            let text = project.files.get(&question.file).map(|text| text.as_str());
                            let range = answer::word_range(text.unwrap_or_default(), question.at);
                            places.push(super::Place { file: question.file.clone(), range });
                        }
                        Ok(None) => {}
                        Err(name) => outside = Some(name),
                    }
                }
                places.sort_by(|a, b| (&a.file, a.range.start).cmp(&(&b.file, b.range.start)));
                places.dedup();
                if let Ask::Rename(name) = &question.ask {
                    let foreign = places.iter().find(|place| place.file.starts_with(LIBRARIES));
                    let owner = outside.or_else(|| foreign.map(|place| place.file.clone()));
                    if let Some(owner) = owner {
                        done(Answer::Failed(format!(
                            "This name comes from {owner}, so it cannot be renamed here."
                        )));
                    } else if places.is_empty() {
                        done(Answer::Failed("Put the caret on a name of your own to rename it.".into()));
                    } else {
                        let params = json!({"newName": name});
                        self.ask_about(id, question, version, "textDocument/rename", params, Step::Answer);
                    }
                    return;
                }
                match outside {
                    Some(name) if places.is_empty() => Answer::Outside(name),
                    _ => Answer::Places(places),
                }
            }
            Ask::Define | Ask::Uses => Answer::Places(Vec::new()),
            Ask::Rename(_) => match self.edits(result, &sketch) {
                Ok(edits) if edits.keys().any(|file| file.starts_with(LIBRARIES)) => {
                    Answer::Failed("A library uses this name too, so it cannot be renamed here.".into())
                }
                Ok(edits) => Answer::Edits(edits),
                Err(name) => Answer::Failed(format!("{name} uses this name too, so it cannot be renamed here.")),
            },
            Ask::Format { .. } => {
                let edits = answer::edits(result, &unit);
                Answer::Edits(super::Edits::from([(question.file.clone(), edits)]))
            }
            Ask::Fix => return,
        });
    }
}

/// The document that has a file. None if it is not code.
fn document(file: &str) -> Option<String> {
    let ending = file.rsplit_once('.').map_or("", |(_, ending)| ending);
    match ending {
        "ino" => Some(SKETCH.into()),
        "S" | "s" => None,
        _ if file.starts_with(LIBRARIES) => {
            (library::kind(file.splitn(3, '/').nth(2)?) == Some(library::Kind::Source)).then(|| file.into())
        }
        _ => crate::desktop::is_source(file).then(|| format!("sketch/{file}")),
    }
}

/// The file of a document that has only one.
fn file(document: &str) -> Option<&str> {
    if document.starts_with(LIBRARIES) { Some(document) } else { document.strip_prefix("sketch/") }
}

/// How bad clangd finds something.
pub fn severity(number: Option<u64>) -> Severity {
    match number {
        Some(1) | None => Severity::Error,
        Some(2) => Severity::Warning,
        _ => Severity::Hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_uris_and_back() {
        for path in ["/tmp/siflux/a b/µ+#%41.cpp", "/tmp/x[1].h"] {
            let uri = encode(path);
            assert!(uri.is_ascii() && !uri.contains([' ', '#', '+', '[']), "{uri}");
            assert_eq!(decode(&uri).trim_start_matches('/'), path.trim_start_matches('/'));
        }
        assert_eq!(decode("file:///a%"), "/a%");
        assert_eq!(decode("file:///a%zz%4"), "/a%zz%4");
        let folder = Folder::new().unwrap();
        let uri = folder.uri("sketch/pins.h");
        assert_eq!(folder.inside(&uri), Ok("sketch/pins.h".into()));
        // Some systems have more than one path to the temporary folder.
        assert_eq!(folder.inside(&uri.replacen("file://", "file:///private", 1)), Ok("sketch/pins.h".into()));
        assert_eq!(folder.inside("file:///tools/core/Arduino.h"), Err("Arduino.h".into()));
        let path = folder.path().to_owned();
        assert!(path.is_dir());
        drop(folder);
        assert!(!path.exists());
    }

    #[test]
    fn messages_are_read_one_by_one_and_bounded() {
        let all = |input: &str| {
            let mut out = Vec::new();
            read(input.as_bytes(), |message| {
                out.push(message);
                true
            });
            out
        };
        let two = "noise\n\nContent-Length: 9\r\nContent-Type: x\r\n\r\n{\"a\":\"µ\"}Content-Length: 2\r\n\r\n{}";
        assert_eq!(all(&two.replace("9", "10")), [Some(json!({"a": "µ"})), Some(json!({})), None]);
        for broken in [
            "",
            "Content-Length: 99999999999\r\n\r\n{}",
            "Content-Length: x\r\n\r\n",
            "Content-Length: 1\r\n\r\n{",
        ] {
            assert_eq!(all(broken), [None], "{broken}");
        }
    }

    #[test]
    fn every_kind_of_file_has_its_document() {
        for (file, expected) in [
            ("Main.ino", Some(SKETCH)),
            ("pins.h", Some("sketch/pins.h")),
            ("src/deep/a.cpp", Some("sketch/src/deep/a.cpp")),
            ("start.S", None),
            ("README.md", None),
            ("libraries/Servo/src/Servo.h", Some("libraries/Servo/src/Servo.h")),
            ("libraries/Servo/library.properties", None),
            ("libraries/Servo", None),
        ] {
            assert_eq!(document(file).as_deref(), expected, "{file}");
        }
    }
}
