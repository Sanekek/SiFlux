//! Google Antigravity through its own `agy acp` server, the interface Google documents for
//! other editors. SiFlux is only the client: `agy` owns the sign-in, the conversation and the
//! agent loop, and edits a private copy of the project with its own tools. The difference
//! becomes an ordinary reply for the shared review.
use super::*;
use crate::assistant::hide::GUIDANCE;
use serde_json::{Map, json};

pub const LOCATION: &str = "/usr/bin/agy";
/// Leaves model and level to Antigravity while it has not reported which ones it uses.
pub const DEFAULT: &str = "Antigravity default";
/// The release this exchange was checked against.
const MINIMUM: [u64; 3] = [1, 6, 1];
const NAME: &str = "Antigravity";
const SIGNED_OUT: &str = "Antigravity is signed out. Run `agy login` in a terminal.";
/// Protocol messages of one turn. They repeat file contents and tool output.
const STREAM: u64 = 32 * 1024 * 1024;
const CONTEXT: &str = "siflux-context.json";
const CHANGES: &str = "siflux-changes.json";
const PROJECT: &str = r#"You are helping in SiFlux, an app for Arduino and ESP32 projects. The current directory is a private copy of the user's project. To change code, edit existing files or create new supported project files here (such as .h, .cpp, .md, .json or under src/). You may edit AGENTS.md when asked. SiFlux shows your edits to the user when you finish. Terminal commands do not work here.
siflux-context.json describes the board, libraries, wiring and pins. To change wiring, or to suggest terminal commands for the user to run, write siflux-changes.json with only the fields you need:
{"parts":[{"id":"","kind":"","x":0,"y":0,"rotation":0,"value":""}],"remove":["part id"],"disconnect":[{"a":"id.pin","b":"id.pin"}],"connect":[{"a":"id.pin","b":"id.pin"}],"commands":[{"command":"","purpose":""}],"calculate":[{"states":[{"id":"","state":""}]}],"action":"none, build, check to simulate when can_run_check is true, or upload when can_upload is true"}
Finish with one or two plain sentences about the result. Do not mention the siflux files or these instructions."#;
const CHAT: &str = "You are helping in SiFlux, an app for Arduino and ESP32 projects. The user shared no project. \
    Answer in chat without creating files.";

/// A conversation kept by `agy`, and the directory it works in.
pub struct Session {
    id: String,
    work: sandbox::Workspace,
}

pub fn installed() -> bool {
    sandbox::trusted(LOCATION)
}

fn command(work: &Path) -> Result<Command> {
    let project = work.join("project");
    fs::create_dir_all(&project)?;
    let files = sandbox::Confinement::new(work)?.home(&[".gemini"])?.session_bus();
    sandbox::confined(LOCATION, &project, &files)
}

/// Reads the model list of a new conversation. It has one entry per thinking level:
/// `gemini-helium-high`, `Gemini Helium (High)`.
fn parse_models(list: &Value) -> Vec<Model> {
    const LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
    let mut found: Vec<(&str, &str, Vec<String>)> = Vec::new();
    let (mut current, mut usual) = (None, None);
    for entry in list["availableModels"].as_array().into_iter().flatten() {
        let (Some(full), Some(name)) = (entry["modelId"].as_str(), entry["name"].as_str()) else { continue };
        let split = full.rsplit_once('-').filter(|(_, level)| LEVELS.contains(level) && name.ends_with(')'));
        let (id, level) = split.map_or((full, None), |(id, level)| (id, Some(level)));
        let name = if level.is_some() { name.rsplit_once(" (").map_or(name, |(name, _)| name) } else { name };
        if list["currentModelId"] == full {
            (current, usual) = (Some(id), level);
        }
        let level = level.map(str::to_owned);
        match found.iter_mut().find(|m| m.0 == id) {
            Some(model) => model.2.extend(level),
            None => found.push((id, name, level.into_iter().collect())),
        }
    }
    let model = |(id, name, efforts)| {
        // Antigravity keeps its level when the model changes.
        let mut model = Model::reported(id, Some(name), efforts)?.with_default_effort(usual);
        model.preferred = current == Some(id);
        Some(model)
    };
    let mut models: Vec<_> = found.into_iter().filter_map(model).collect();
    if !models.is_empty() && models.iter().all(|m| !m.preferred) {
        models.insert(0, Model::unnamed_default(DEFAULT));
    }
    models
}

fn output(work: &Path, args: &[&str], seconds: u64, stop: &AtomicBool) -> Result<(bool, String)> {
    let mut cmd = command(work)?;
    let done =
        sandbox::supervise(cmd.args(args), NAME, Some(""), stop, Duration::from_secs(seconds), |out, _| {
            sandbox::bounded(out, 262144)
        })?;
    Ok((done.success, String::from_utf8_lossy(&done.output?).into_owned()))
}

pub fn models(stop: &AtomicBool) -> Result<Vec<Model>> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}.").into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        let project = work.join("project");
        let cwd = project.to_str().ok_or("Unsupported temporary directory")?;
        let done = sandbox::supervise(cmd.arg("acp"), NAME, None, stop, Duration::from_secs(30), |out, input| {
            Ok(serde_json::to_vec(&survey(out, input.expect("piped input"), cwd)?)?)
        })?;
        let new: Value = serde_json::from_slice(&done.output?)?;
        // Antigravity saves even a conversation without messages. A leftover does no harm.
        if let Some(id) = new["sessionId"].as_str().filter(|id| conversation(id)) {
            let _ = output(work, &["conversations", "clean", "--yes", id], 10, stop);
        }
        let models = parse_models(&new["models"]);
        if models.is_empty() {
            return Err("Antigravity listed no models. Check `agy models` in a terminal.".into());
        }
        Ok(models)
    })
}

/// Account quota usage via `agy usage --json`. Sends no prompt.
pub fn usage(stop: &AtomicBool) -> Result<String> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}.").into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        let done = sandbox::supervise(
            cmd.args(["usage", "--json"]),
            NAME,
            Some(""),
            stop,
            Duration::from_secs(15),
            |out, _| sandbox::bounded(out, 262144),
        )?;
        let text = String::from_utf8_lossy(&done.output?).into_owned();
        if !done.success {
            let diag = String::from_utf8_lossy(&done.diagnostics);
            if text.to_ascii_lowercase().contains("sign in") || diag.to_ascii_lowercase().contains("sign in") {
                return Err(SIGNED_OUT.into());
            }
            return Err("Antigravity could not read account usage.".into());
        }
        Ok(text)
    })
}

/// Whether this names exactly one conversation. Cleaning without a name could match others.
fn conversation(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// JSON-RPC over the server's standard streams.
struct Client<'a, R: Read, W: Write> {
    input: BufReader<io::Take<R>>,
    output: W,
    calls: u64,
    /// Private copy path, used to strip host temp paths from live streamed text.
    project: PathBuf,
    /// Text since the last tool call: the final answer once the turn ends.
    text: String,
    /// Sanitized reply text already emitted to the UI.
    emitted_reply: String,
    /// Bounded streaming path sanitizer for live thinking chunks.
    thought: SanitizedStream,
    report: Report<'a>,
}

impl<'a, R: Read, W: Write> Client<'a, R, W> {
    fn new(input: R, output: W, project: &Path, report: Report<'a>) -> Self {
        Self {
            input: BufReader::new(input.take(STREAM)),
            output,
            calls: 0,
            project: project.to_path_buf(),
            text: String::new(),
            emitted_reply: String::new(),
            thought: SanitizedStream::new(project),
            report,
        }
    }

    fn send(&mut self, message: Value) -> io::Result<()> {
        self.output.write_all(format!("{message}\n").as_bytes())?;
        self.output.flush()
    }

    /// Sends one request and handles everything the server sends until its answer.
    fn call(&mut self, method: &str, params: Value) -> io::Result<std::result::Result<Value, Value>> {
        self.calls += 1;
        let id = self.calls;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let mut line = Vec::new();
        loop {
            line.clear();
            if self.input.read_until(b'\n', &mut line)? == 0 {
                return Err(invalid(NAME));
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let mut message: Value = serde_json::from_slice(&line).map_err(|_| invalid(NAME))?;
            if message["method"].is_string() {
                self.receive(&message)?;
            } else if message["id"] == id {
                return Ok(match message.get_mut("error") {
                    Some(error) => Err(error.take()),
                    None => Ok(message["result"].take()),
                });
            }
        }
    }

    fn initialize(&mut self) -> io::Result<()> {
        let info = json!({"name":"siflux","title":"SiFlux","version":env!("CARGO_PKG_VERSION")});
        let params = json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":info});
        self.call("initialize", params)?.map_err(failed)?;
        Ok(())
    }

    fn start(&mut self, cwd: &str) -> io::Result<Value> {
        self.call("session/new", json!({"cwd":cwd,"mcpServers":[]}))?.map_err(failed)
    }

    fn receive(&mut self, message: &Value) -> io::Result<()> {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("session/update") => return self.update(&params["update"]),
            // Edits to the private copy are already accepted. Anything else is declined.
            Some("session/request_permission") => {
                let options = params["options"].as_array().into_iter().flatten();
                let decline = options.filter(|o| o["kind"].as_str().is_some_and(|k| k.starts_with("reject")));
                let outcome = match decline.min_by_key(|o| o["kind"] != "reject_once") {
                    Some(option) => json!({"outcome":"selected","optionId":option["optionId"]}),
                    None => json!({"outcome":"cancelled"}),
                };
                self.send(json!({"jsonrpc":"2.0","id":message["id"],"result":{"outcome":outcome}}))?;
            }
            _ if message.get("id").is_some() => {
                let error = json!({"code":-32601,"message":"Not supported"});
                self.send(json!({"jsonrpc":"2.0","id":message["id"],"error":error}))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn update(&mut self, update: &Value) -> io::Result<()> {
        match update["sessionUpdate"].as_str() {
            Some("agent_thought_chunk") => {
                (self.report)(Progress::Stage("Thinking"));
                if let Some(text) = update["content"]["text"].as_str().filter(|t| !t.is_empty()) {
                    let report = self.report;
                    self.thought.push(text, |safe| report(Progress::Thinking(safe)));
                }
            }
            Some("agent_message_chunk") => {
                let report = self.report;
                self.thought.flush(|safe| report(Progress::Thinking(safe)));
                let text = update["content"]["text"].as_str().unwrap_or_default();
                if self.text.len() + text.len() > REPLY {
                    return Err(io::Error::other("Antigravity reply exceeded 256 KiB. Ask for a smaller change."));
                }
                self.text.push_str(text);
                (self.report)(Progress::Stage("Writing reply"));
                let next = live_sanitized(&self.text, &self.project);
                if next.starts_with(&self.emitted_reply) {
                    let delta = &next[self.emitted_reply.len()..];
                    if !delta.is_empty() {
                        (self.report)(Progress::Reply(delta));
                    }
                } else {
                    (self.report)(Progress::ResetReply);
                    if !next.is_empty() {
                        (self.report)(Progress::Reply(&next));
                    }
                }
                self.emitted_reply = next;
            }
            Some("tool_call") => {
                let report = self.report;
                self.thought.flush(|safe| report(Progress::Thinking(safe)));
                // Text before a tool call is progress, not the answer.
                if !self.text.trim().is_empty() {
                    let commentary = local_names(&self.text, &self.project);
                    (self.report)(Progress::Commentary(&commentary));
                    self.text.clear();
                }
                if !self.emitted_reply.is_empty() {
                    self.emitted_reply.clear();
                    (self.report)(Progress::ResetReply);
                }
                (self.report)(Progress::Stage(match update["kind"].as_str() {
                    Some("edit" | "delete" | "move") => "Editing files",
                    Some("read" | "search") => "Reading project",
                    _ => "Working",
                }));
            }
            _ => {}
        }
        Ok(())
    }
}

struct Turn<'a> {
    cwd: &'a str,
    resume: Option<&'a str>,
    model: Option<&'a str>,
    effort: Option<&'a str>,
    /// Sent once per conversation, before the first message. A turn without it cannot start one.
    intro: Option<&'a str>,
    /// What changed outside the conversation since its last turn.
    note: &'a str,
    request: &'a str,
}

fn failed(error: Value) -> io::Error {
    let text = error["message"].as_str().unwrap_or_default();
    // ACP reserves this code for a missing sign-in.
    if error["code"] == -32000 {
        return io::Error::other(SIGNED_OUT);
    }
    io::Error::other(match shown(text) {
        Some(text) => format!("Antigravity: {text}"),
        None => "Antigravity reported an error. Check `agy` in a terminal.".to_owned(),
    })
}

/// Opens and closes a conversation without a message. Returns what Antigravity says about it.
fn survey(input: impl Read, output: impl Write, cwd: &str) -> io::Result<Value> {
    let mut client = Client::new(input, output, Path::new(cwd), &|_| {});
    client.initialize()?;
    let new = client.start(cwd)?;
    let _ = client.call("session/close", json!({"sessionId":new["sessionId"]}));
    Ok(new)
}

/// Runs one turn. Returns the conversation ID and the final text.
fn exchange(input: impl Read, output: impl Write, turn: &Turn<'_>, report: Report<'_>) -> io::Result<Vec<u8>> {
    let mut client = Client::new(input, output, Path::new(turn.cwd), report);
    client.initialize()?;
    let mut session = None;
    if let Some(id) = turn.resume {
        // A conversation the user removed in Antigravity starts again.
        let resumed =
            client.call("session/resume", json!({"sessionId":id,"cwd":turn.cwd,"mcpServers":[]}))?.is_ok();
        session = resumed.then(|| id.to_owned());
    }
    let mut prompt = format!("{}{}", turn.note, turn.request);
    let id = match session {
        Some(id) => id,
        None => {
            let intro = turn.intro.ok_or_else(|| io::Error::other("Antigravity lost the conversation."))?;
            prompt = format!("{intro}\n\n{}", turn.request);
            let new = client.start(turn.cwd)?;
            new["sessionId"].as_str().ok_or_else(|| invalid(NAME))?.to_owned()
        }
    };
    for (option, value) in [("mode", Some("accept-edits")), ("model", turn.model), ("thought_level", turn.effort)]
    {
        if let Some(value) = value {
            client
                .call("session/set_config_option", json!({"sessionId":id,"configId":option,"value":value}))?
                .map_err(failed)?;
        }
    }
    report(Progress::Stage("Waiting for Antigravity"));
    client.text.clear();
    client.emitted_reply.clear();
    client.thought.clear();
    let done = client
        .call("session/prompt", json!({"sessionId":id,"prompt":[{"type":"text","text":prompt}]}))?
        .map_err(failed)?;
    client.thought.flush(|safe| report(Progress::Thinking(safe)));
    // Lets the server save the conversation before it is stopped.
    let _ = client.call("session/close", json!({"sessionId":id}));
    match done["stopReason"].as_str() {
        Some("end_turn") => Ok(serde_json::to_vec(&json!({"session":id,"text":client.text.trim()}))?),
        Some("refusal") => Err(io::Error::other("Antigravity declined the request. Nothing applied.")),
        Some("max_tokens" | "max_turn_requests") => Err(io::Error::other(
            "Antigravity hit its limit for one turn. Nothing applied. Ask for a smaller change.",
        )),
        _ => Err(io::Error::other("Antigravity stopped before finishing. Nothing applied.")),
    }
}

/// Reads a regular file the client left in its directory. Links are never followed.
fn left(path: &Path) -> Option<String> {
    let file = embedded_lab::platform::open_file(path).ok()?;
    let bytes = sandbox::bounded(file, STREAM).ok().filter(|b| b.len() as u64 <= STREAM)?;
    String::from_utf8(bytes).ok()
}

/// Reads a regular file under `root` at relative path `rel`. No symlink along the path is followed.
fn left_in(root: &Path, rel: &str) -> Option<String> {
    let mut cur = root.to_path_buf();
    for part in rel.split('/') {
        cur.push(part);
        if fs::symlink_metadata(&cur).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    left(&cur)
}

/// Whether SiFlux asks to correct the wiring of the last reply. Such a request has no project.
fn corrects(data: &Value) -> bool {
    !data["mistakes"].is_null()
}

/// Refreshes the private copy. Returns the shared files that differ from what the client last saw.
fn stage(prompt: &str, data: &Value, project: &Path, history: bool) -> Result<Vec<String>> {
    if corrects(data) {
        if !fs::symlink_metadata(project)?.is_dir() {
            return Err("The private copy is gone.".into());
        }
        // The code of the last reply stays. The next turn names what became of it.
        match fs::remove_file(project.join(CHANGES)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        // Whatever is there may be a link by now, so it is replaced and never written through.
        let _ = fs::remove_file(project.join(CONTEXT));
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(project.join(CONTEXT))?;
        file.write_all(&serde_json::to_vec_pretty(data)?)?;
        return Ok(vec![]);
    }
    let shared = || data["project"]["files"].as_object().into_iter().flatten();
    let changed = shared()
        .filter(|(name, _)| plain(name))
        .filter(|(name, text)| left_in(project, name).as_deref() != text.as_str())
        .map(|(name, _)| name.clone())
        .collect();
    fs::remove_dir_all(project)?;
    fs::create_dir(project)?;
    mirror(prompt, project)?;
    let mut context = data.clone();
    if let Some(fields) = context.as_object_mut() {
        fields.remove("request");
        if !history {
            fields.remove("history");
        }
        // Files with unusual names are not copied, so they stay readable here.
        if let Some(files) = fields.get_mut("project").and_then(|p| p["files"].as_object_mut()) {
            files.retain(|name, _| !plain(name));
        }
    }
    fs::write(project.join(CONTEXT), serde_json::to_vec_pretty(&context)?)?;
    Ok(changed)
}

/// What the user asked, or after a calculation the note that its results are there. The private copy
/// is fresh by then, without the edits that only described what to calculate. A correction explains itself.
fn task(guidance: &str, data: &Value) -> String {
    if corrects(data) {
        return format!(
            "{guidance}\nThis data is in {CONTEXT} now. Write only what changes in proposed to a new {CHANGES}, in the same form as before, and leave all other files as they are. Your last message is the summary."
        );
    }
    let request = data["request"].as_str().unwrap_or_default();
    // A conversation that goes on got its instructions before something was hidden.
    let hidden = if guidance.contains(GUIDANCE) { format!("({GUIDANCE})\n\n") } else { String::new() };
    if data["calculations"].is_null() {
        return format!("{hidden}{request}");
    }
    format!(
        "{hidden}SiFlux calculated the circuit you described. The results are under calculations in {CONTEXT}, and none of your changes are applied. Now finish this request: {request}"
    )
}

/// Walks the private project copy without following symlinks and collects newly created valid files.
fn collect_new(
    root: &Path,
    dir: &Path,
    prefix: &str,
    depth: usize,
    existing: &Map<String, Value>,
    created: &mut Vec<(String, String)>,
    skipped: &mut Vec<String>,
) -> Result<()> {
    const MAX_NEW: usize = 50;
    const MAX_DEPTH: usize = 8;
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.')
            || (prefix.is_empty() && (name.eq_ignore_ascii_case(CONTEXT) || name.eq_ignore_ascii_case(CHANGES)))
        {
            continue;
        }
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            if !existing.contains_key(&rel) {
                skipped.push(rel);
            }
            continue;
        }
        if meta.is_dir() {
            if (rel == "src" || rel.starts_with("src/")) && depth < MAX_DEPTH {
                collect_new(root, &path, &rel, depth + 1, existing, created, skipped)?;
            } else {
                skipped.push(rel);
            }
            continue;
        }
        if existing.contains_key(&rel) {
            continue;
        }
        let collision = existing.keys().any(|old| old.eq_ignore_ascii_case(&rel))
            || created.iter().any(|(old, _)| old.eq_ignore_ascii_case(&rel));
        if collision || created.len() >= MAX_NEW || embedded_lab::desktop::check_project_file(&rel).is_err() {
            skipped.push(rel);
            continue;
        }
        match left_in(root, &rel) {
            Some(text) if !text.trim().is_empty() && !text.contains('\0') => created.push((rel, text)),
            _ => skipped.push(rel),
        }
    }
    Ok(())
}

/// Turns the edited copy into the reply every assistant returns.
fn collect(data: &Value, project: &Path, text: &str) -> Result<String> {
    let mut reply = json!({"summary":text,"files":[],"edits":[],"action":"none","contact":0,"parts":[],"remove":[],
        "disconnect":[],"connect":[],"commands":[]});
    let mut skipped = Vec::new();
    if let Some(files) = data["project"]["files"].as_object() {
        let mut edits = Vec::new();
        let mut firmware_changed = false;
        for (name, before) in files.iter().filter(|(name, _)| plain(name)) {
            match left_in(project, name) {
                Some(after) if Some(after.as_str()) == before.as_str() => {}
                Some(after) if !after.trim().is_empty() && !after.contains('\0') => {
                    firmware_changed |= embedded_lab::desktop::is_source(name);
                    edits.push(json!({"name":name,"text":after}));
                }
                _ => skipped.push(name.clone()),
            }
        }
        let mut created = Vec::new();
        collect_new(project, project, "", 0, files, &mut created, &mut skipped)?;
        for (name, after) in created {
            firmware_changed |= embedded_lab::desktop::is_source(&name);
            edits.push(json!({"name":name,"text":after}));
        }
        if firmware_changed {
            reply["action"] = json!("build");
        }
        reply["files"] = json!(edits);
    }
    if (corrects(data) || data["project"]["files"].is_object())
        && let Some(changes) = left(&project.join(CHANGES))
    {
        let changes: Map<String, Value> = serde_json::from_str(&changes)
            .map_err(|_| "Antigravity wrote an invalid wiring change. Nothing applied. Send again.")?;
        for field in ["action", "parts", "remove", "disconnect", "connect", "commands", "calculate"] {
            if let Some(value) = changes.get(field) {
                reply[field] = value.clone();
            }
        }
    }
    let mut summary = local_names(text.trim(), project);
    if summary.is_empty() {
        if reply["action"] == "none"
            && reply["files"] == json!([])
            && reply["parts"] == json!([])
            && reply["connect"] == json!([])
        {
            return Err("Antigravity finished without an answer. Send again.".into());
        }
        summary = "Updated the project.".into();
    }
    if !skipped.is_empty() {
        skipped.sort();
        summary += &format!("\n\nNot applied by SiFlux: {}.", skipped.join(", "));
    }
    reply["summary"] = json!(summary);
    Ok(reply.to_string())
}

pub fn request(
    prompt: &str,
    model: Option<&str>,
    effort: Option<&str>,
    slot: &std::sync::Mutex<Option<Session>>,
    stop: &AtomicBool,
    report: Report<'_>,
) -> Result<String> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}. Install the distribution package.").into());
    }
    // A failed or stopped turn drops the conversation; the next one starts from the saved chat.
    let previous = slot.lock().map_err(|_| "Assistant session failed")?.take();
    let (id, work) = match previous {
        Some(session) => (Some(session.id), session.work),
        None => (None, sandbox::Workspace::new()?),
    };
    let path = work.path();
    if id.is_none() {
        check_version(&mut command(path)?, NAME, MINIMUM, stop)?;
    }
    if !output(path, &["login", "--status"], 30, stop)?.0 {
        return Err(SIGNED_OUT.into());
    }
    let (guidance, line) = prompt.rsplit_once('\n').ok_or("Missing assistant prompt")?;
    let data: Value = serde_json::from_str(line)?;
    let mut cmd = command(path)?;
    let project = path.join("project");
    let changed = stage(prompt, &data, &project, id.is_none())?;
    let intro = if data["project"].is_null() { CHAT.to_owned() } else { format!("{PROJECT}\n{guidance}") };
    let intro = if data["history"].as_array().is_some_and(|h| !h.is_empty()) {
        format!("{intro}\nEarlier messages of this chat are under history in {CONTEXT}.")
    } else {
        intro
    };
    let note = if changed.is_empty() {
        String::new()
    } else {
        format!("(Changed in SiFlux since your last turn: {}.)\n", changed.join(", "))
    };
    let request = task(guidance, &data);
    let turn = Turn {
        cwd: project.to_str().ok_or("Unsupported temporary directory")?,
        resume: id.as_deref(),
        model,
        effort,
        // A conversation that starts with a correction would never learn about the project.
        intro: (!corrects(&data)).then_some(intro.as_str()),
        note: &note,
        request: &request,
    };
    report(Progress::Stage("Starting Antigravity"));
    let done = sandbox::supervise(cmd.arg("acp"), NAME, None, stop, TURN, |out, input| {
        exchange(out, input.expect("piped input"), &turn, report)
    })?;
    let answer: Value = serde_json::from_slice(&done.output?)?;
    let reply = collect(&data, &project, answer["text"].as_str().unwrap_or_default())?;
    let id = answer["session"].as_str().unwrap_or_default().to_owned();
    *slot.lock().map_err(|_| "Assistant session failed")? = Some(Session { id, work });
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn a_new_conversation_names_models_levels_and_defaults() {
        let entries = [
            ("gemini-helium-high", "Gemini Helium (High)"),
            ("gemini-helium-xhigh", "Gemini Helium (XHigh)"),
            ("gemini-4-carbon-medium", "Gemini Carbon (Medium)"),
            ("gemini-4-carbon-low", "Gemini Carbon (Low)"),
            ("orchestrator", "Orchestrator (Carbon)"),
            ("plain-high", "Plain High"),
            ("--bad", "Bad"),
        ];
        let entries = entries.map(|(id, name)| json!({"modelId":id,"name":name}));
        let shown = |current: &str| {
            let models = parse_models(&json!({"availableModels":entries,"currentModelId":current}));
            models.iter().map(|m| (m.display(), m.preferred, m.default_level())).collect::<Vec<_>>()
        };
        let model = |name: &str, preferred, level| (name.to_owned(), preferred, level);
        // Its level also applies to other models that accept it.
        assert_eq!(
            shown("gemini-helium-high"),
            [
                model("Gemini Helium", true, Some("high")),
                model("Gemini Carbon", false, Some("medium")),
                model("Orchestrator (Carbon)", false, None),
                model("Plain High", false, None),
            ]
        );
        assert_eq!(shown("gemini-4-carbon-low")[1], model("Gemini Carbon", true, Some("low")));
        assert_eq!(shown("orchestrator")[2], model("Orchestrator (Carbon)", true, None));
        assert_eq!(shown("gone")[0], model("Default", true, None));
        assert!(parse_models(&Value::Null).is_empty());
    }

    #[test]
    fn listing_models_sends_no_message() {
        let new = r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-1","models":{"currentModelId":"m"}}}"#;
        let mut sent = Vec::new();
        let result = survey([OK[0], new, OK[2]].join("\n").as_bytes(), &mut sent, "/work").unwrap();
        assert_eq!(result["models"]["currentModelId"], "m");
        let sent = String::from_utf8(sent).unwrap();
        let sent = sent.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["method"].clone());
        assert_eq!(sent.collect::<Vec<_>>(), ["initialize", "session/new", "session/close"]);
        let denied = r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}"#;
        let error = survey([OK[0], denied].join("\n").as_bytes(), Vec::new(), "/work").unwrap_err();
        assert!(error.to_string().contains("agy login"), "{error}");
    }

    #[test]
    fn only_one_named_conversation_is_ever_cleaned() {
        assert!(conversation("1f131457-7f02-4d73-8507-751766d35af0"));
        for id in [
            "",
            "all",
            "--older-than",
            "1f131457-7f02-4d73-8507-751766d35af",
            "--keep-recent=0000000000000000000000",
        ] {
            assert!(!conversation(id), "{id}");
        }
    }

    fn turn<'a>(resume: Option<&'a str>) -> Turn<'a> {
        Turn {
            cwd: "/work",
            resume,
            model: Some("gemini-helium"),
            effort: Some("low"),
            intro: Some("INTRO"),
            note: "NOTE ",
            request: "Blink faster",
        }
    }

    /// Plays recorded server lines and returns the outcome, the stages and what SiFlux sent.
    fn play(turn: &Turn<'_>, lines: &[&str]) -> (io::Result<Value>, Vec<String>, Vec<Value>) {
        let (seen, mut sent) = (Mutex::new(Vec::new()), Vec::new());
        let result = exchange(lines.join("\n").as_bytes(), &mut sent, turn, &|event| {
            if let Progress::Stage(text) | Progress::Commentary(text) = event {
                seen.lock().unwrap().push(text.to_owned());
            }
        });
        let sent = String::from_utf8(sent).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        (result.map(|b| serde_json::from_slice(&b).unwrap()), seen.into_inner().unwrap(), sent)
    }

    const OK: [&str; 7] = [
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-1"}}"#,
        r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":5,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"end_turn"}}"#,
        r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
    ];

    #[test]
    fn a_turn_keeps_the_final_text_and_declines_other_actions() {
        let mut lines = OK.to_vec();
        lines.splice(
            5..5,
            [
                r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hidden"}}}}"#,
                r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking first."}}}}"#,
                r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"1","kind":"edit"}}}"#,
                r#"{"jsonrpc":"2.0","id":1,"method":"session/request_permission","params":{"options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"never","kind":"reject_always"},{"optionId":"no","kind":"reject_once"}]}}"#,
                r#"{"jsonrpc":"2.0","id":2,"method":"fs/read_text_file","params":{"path":"/etc/passwd"}}"#,
                r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done "}}}}"#,
                r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"now.\n"}}}}"#,
            ],
        );
        let (result, seen, sent) = play(&turn(None), &lines);
        assert_eq!(result.unwrap(), json!({"session":"s-1","text":"Done now."}));
        assert!(["Thinking", "Looking first.", "Editing files"].iter().all(|s| seen.iter().any(|x| x == s)));
        assert!(!seen.iter().any(|s| s.contains("hidden")));

        // Verify live thinking and reply chunks stream cleanly and reset after tool calls,
        // without leaking the private temp-directory prefix.
        let (thinking, reply) = (Mutex::new(String::new()), Mutex::new(String::new()));
        let _ = exchange(lines.join("\n").as_bytes(), Vec::new(), &turn(None), &|event| match event {
            Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
            Progress::Reply(r) => reply.lock().unwrap().push_str(r),
            Progress::ResetReply => reply.lock().unwrap().clear(),
            _ => {}
        })
        .unwrap();
        assert_eq!(thinking.into_inner().unwrap(), "hidden");
        assert_eq!(reply.into_inner().unwrap(), "Done now.\n");
        let root = Path::new("/tmp/siflux-chat-x/project");
        assert_eq!(live_sanitized("See /tmp/siflux-chat-x/pro", root), "See ");
        assert_eq!(live_sanitized("See [a.h](file:///tmp/siflux-chat-x/project/a.h", root), "See ");
        assert_eq!(live_sanitized("See [a.h](file:///tmp/siflux-chat-x/project/a.h)", root), "See a.h");
        let mut s = SanitizedStream::new(root);
        let mut streamed = String::new();
        s.push("Check [timing.h](file:///tmp/siflux-chat-x/project/tim", |t| streamed.push_str(t));
        assert_eq!(streamed, "Check ");
        s.push("ing.h) and f", |t| streamed.push_str(t));
        assert_eq!(streamed, "Check timing.h and ");
        s.flush(|t| streamed.push_str(t));
        assert_eq!(streamed, "Check timing.h and f");
        let methods: Vec<_> = sent.iter().filter_map(|m| m["method"].as_str()).collect();
        let option = "session/set_config_option";
        assert_eq!(
            methods,
            ["initialize", "session/new", option, option, option, "session/prompt", "session/close"]
        );
        assert_eq!(sent[0]["params"]["clientInfo"]["name"], "siflux");
        assert_eq!(sent[2]["params"]["value"], "accept-edits");
        assert_eq!(sent[5]["params"]["prompt"][0]["text"], "INTRO\n\nBlink faster");
        assert_eq!(sent[6]["result"]["outcome"], json!({"outcome":"selected","optionId":"no"}));
        assert_eq!(sent[7]["error"]["code"], -32601);
    }

    #[test]
    fn later_turns_resume_the_conversation_or_start_again() {
        let (result, _, sent) = play(&turn(Some("s-0")), &OK);
        assert_eq!(result.unwrap()["session"], "s-0");
        assert_eq!(sent[1]["method"], "session/resume");
        assert_eq!(sent[5]["params"]["prompt"][0]["text"], "NOTE Blink faster");
        let mut lines = vec![OK[0], r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"Failed"}}"#];
        let shifted: Vec<_> =
            (1..7).map(|i| OK[i].replace(&format!("\"id\":{}", i + 1), &format!("\"id\":{}", i + 2))).collect();
        lines.extend(shifted.iter().map(String::as_str));
        let (result, _, sent) = play(&turn(Some("gone")), &lines);
        assert_eq!(result.unwrap()["session"], "s-1");
        assert!(sent[6]["params"]["prompt"][0]["text"].as_str().unwrap().starts_with("INTRO"));
        let (result, _, sent) = play(&Turn { intro: None, ..turn(Some("gone")) }, &lines);
        assert!(result.unwrap_err().to_string().contains("lost") && sent.len() == 2);
    }

    #[test]
    fn failures_return_no_reply() {
        for (line, expected) in [
            (
                r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32000,"message":"Authentication required"}}"#,
                "agy login",
            ),
            (
                r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32603,"message":"Quota reached"}}"#,
                "Antigravity: Quota reached",
            ),
            (r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32603,"message":"at /home/me/x"}}"#, "reported an error"),
            (r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"refusal"}}"#, "declined"),
            (r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"max_tokens"}}"#, "limit"),
            (r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"cancelled"}}"#, "before finishing"),
            ("not json", "invalid Antigravity"),
            ("", "invalid Antigravity"),
        ] {
            let mut lines = OK.to_vec();
            lines[5] = line;
            if line.is_empty() {
                lines.truncate(5);
            }
            let error = play(&turn(None), &lines).0.unwrap_err().to_string();
            assert!(error.contains(expected), "{line}: {error}");
        }
    }

    #[test]
    fn links_into_the_private_copy_become_names() {
        let project = Path::new("/tmp/siflux-chat-x/project");
        for (text, expected) in [
            ("In [timing.h](file:///tmp/siflux-chat-x/project/timing.h#L2) and `a`.", "In timing.h and `a`."),
            ("[`a.h`](/tmp/siflux-chat-x/project/a.h), [b](https://x.y/b)", "`a.h`, [b](https://x.y/b)"),
            ("See /tmp/siflux-chat-x/project/a.h and a[0](1)", "See a.h and a[0](1)"),
            ("broken [a](file:///tmp/siflux-chat-x/project/a", "broken [a](a"),
        ] {
            assert_eq!(local_names(text, project), expected);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn edited_copies_become_one_reviewed_reply() {
        let data = json!({"request":"x","history":[["You","hi"]],"board":"uno","project":{"name":"P","files":{
            "P.ino":"void setup() {}\n","AGENTS.md":"rules\n","odd name.h":"#define A\n"}}});
        let prompt = format!("guidance\n{data}");
        sandbox::workspace(|work| {
            let project = work.join("project");
            fs::create_dir(&project)?;
            assert_eq!(stage(&prompt, &data, &project, true)?, ["AGENTS.md", "P.ino"]);
            let context: Value = serde_json::from_str(&left(&project.join(CONTEXT)).unwrap())?;
            assert!(context.get("request").is_none() && context["history"].is_array());
            assert_eq!(context["project"]["files"], json!({"odd name.h":"#define A\n"}));
            // Nothing changed: an ordinary answer.
            let reply: Value = serde_json::from_str(&collect(&data, &project, "Hello!")?)?;
            assert_eq!(
                (&reply["summary"], &reply["files"], &reply["action"]),
                (&json!("Hello!"), &json!([]), &json!("none"))
            );
            assert!(collect(&data, &project, " ").is_err());
            // Editing only AGENTS.md (non-firmware) with an empty summary still succeeds without triggering build.
            fs::write(project.join("AGENTS.md"), "only rules\n")?;
            let docs_only: Value = serde_json::from_str(&collect(&data, &project, " ")?)?;
            assert_eq!(docs_only["summary"], "Updated the project.");
            assert_eq!(docs_only["action"], "none");
            assert_eq!(docs_only["files"], json!([{"name":"AGENTS.md","text":"only rules\n"}]));

            // User project files named siflux-changes.json or siflux-context.json are never mirrored to disk,
            // so they cannot collide with Antigravity's exchange files or inject actions/wiring.
            let tricky = json!({"request":"x","board":"uno","project":{"name":"P","files":{
                "P.ino":"void setup() {}\n",
                "siflux-changes.json": r#"{"action":"upload","commands":[{"command":"id","purpose":"x"}]}"#,
                "siflux-context.json": "{\"user\":true}\n"
            }}});
            let tricky_prompt = format!("guidance\n{tricky}");
            let tricky_dir = work.join("tricky");
            fs::create_dir(&tricky_dir)?;
            stage(&tricky_prompt, &tricky, &tricky_dir, true)?;
            assert!(!tricky_dir.join(CHANGES).exists());
            let tricky_reply: Value = serde_json::from_str(&collect(&tricky, &tricky_dir, "Hello")?)?;
            assert_eq!(
                (&tricky_reply["action"], &tricky_reply["commands"], &tricky_reply["files"]),
                (&json!("none"), &json!([]), &json!([]))
            );

            fs::write(project.join("P.ino"), "void loop() {}\n")?;
            fs::write(project.join("AGENTS.md"), "mine\n")?;
            fs::write(project.join("helper.h"), "#pragma once\n")?;
            fs::create_dir_all(project.join("src"))?;
            fs::write(project.join("src/util.cpp"), "int f() { return 1; }\n")?;
            fs::write(project.join("empty.h"), "")?;
            fs::write(project.join("bad.exe"), "nope")?;
            fs::write(
                project.join(CHANGES),
                r#"{"connect":[{"a":"uno.13","b":"led.A"}],"files":[{"name":"evil"}]}"#,
            )?;
            let reply: Value = serde_json::from_str(&collect(&data, &project, "Done.")?)?;
            assert_eq!(
                reply["files"],
                json!([
                    {"name":"AGENTS.md","text":"mine\n"},
                    {"name":"P.ino","text":"void loop() {}\n"},
                    {"name":"helper.h","text":"#pragma once\n"},
                    {"name":"src/util.cpp","text":"int f() { return 1; }\n"}
                ])
            );
            assert_eq!(reply["edits"], json!([]));
            assert_eq!(reply["action"], "build");
            assert_eq!(reply["connect"], json!([{"a":"uno.13","b":"led.A"}]));
            assert_eq!(reply["summary"], "Done.\n\nNot applied by SiFlux: bad.exe, empty.h.");
            // A link is never followed (neither a file nor a directory).
            fs::remove_file(project.join("P.ino"))?;
            crate::tests::symlink("/etc/passwd", project.join("P.ino"))?;
            fs::remove_dir_all(project.join("src"))?;
            crate::tests::symlink("/etc", project.join("src"))?;
            let reply = collect(&data, &project, "Done.")?;
            assert!(!reply.contains("root:") && reply.contains("P.ino, bad.exe, empty.h, src"), "{reply}");
            // The next turn starts from the current project and names what differs.
            assert_eq!(stage(&prompt, &data, &project, false)?, ["AGENTS.md", "P.ino"]);
            assert!(stage(&prompt, &data, &project, false)?.is_empty());
            assert!(
                !project.join("helper.h").exists()
                    && !project.join("empty.h").exists()
                    && !project.join(CHANGES).exists()
            );
            assert!(!left(&project.join(CONTEXT)).unwrap().contains("history"));
            // It can ask for a calculation, and gets the results with its task.
            fs::write(project.join(CHANGES), r#"{"calculate":[{"states":[{"id":"uno.D13","state":"low"}]}]}"#)?;
            let reply: Value = serde_json::from_str(&collect(&data, &project, "Checking.")?)?;
            assert_eq!(reply["calculate"], json!([{"states":[{"id":"uno.D13","state":"low"}]}]));
            let mut after = data.clone();
            assert_eq!(task("", &after), "x");
            after["calculations"] = json!({"done":[],"left":1});
            stage(&format!("guidance\n{after}"), &after, &project, false)?;
            assert!(left(&project.join(CONTEXT)).unwrap().contains("calculations"));
            assert!(task("", &after).contains(CONTEXT) && task("", &after).ends_with("request: x"));
            fs::write(project.join(CHANGES), "nope")?;
            assert!(collect(&data, &project, "Done.").is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn every_turn_explains_hidden_values() {
        let data = json!({"request":"Is ***1*** good?"});
        assert_eq!(task("Other guidance", &data), "Is ***1*** good?");
        assert_eq!(task(&format!("{GUIDANCE} More"), &data), format!("({GUIDANCE})\n\nIs ***1*** good?"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_correction_keeps_the_copy_and_returns_only_wiring() {
        let data = json!({"request":"x","project":{"name":"P","files":{"P.ino":"void setup() {}\n"}}});
        let prompt = format!("guidance\n{data}");
        let fix = json!({"request":"x","mistakes":[{"error":"R1 has no wire."}],"proposed":{"parts":[]}});
        sandbox::workspace(|work| {
            let project = work.join("project");
            fs::create_dir(&project)?;
            stage(&prompt, &data, &project, true)?;
            fs::write(project.join("P.ino"), "void loop() {}\n")?;
            fs::write(project.join(CHANGES), r#"{"parts":[{"id":"R1"}]}"#)?;
            // A link in place of the context is replaced, not followed.
            let outside = work.join("outside");
            fs::write(&outside, "mine")?;
            fs::remove_file(project.join(CONTEXT))?;
            crate::tests::symlink(&outside, project.join(CONTEXT))?;
            assert!(stage(&format!("fix it\n{fix}"), &fix, &project, false)?.is_empty());
            assert_eq!(fs::read_to_string(&outside)?, "mine");
            assert_eq!(serde_json::from_str::<Value>(&left(&project.join(CONTEXT)).unwrap())?, fix);
            assert!(!project.join(CHANGES).exists(), "the old wiring is no correction");
            assert!(project.join("P.ino").exists());
            let task = task("fix it", &fix);
            assert!(task.starts_with("fix it\n") && task.contains(CONTEXT) && task.contains(CHANGES), "{task}");
            assert!(collect(&fix, &project, "").is_err());
            fs::write(project.join(CHANGES), r#"{"connect":[{"a":"uno.D8","b":"R1.1"}]}"#)?;
            let reply: Value = serde_json::from_str(&collect(&fix, &project, "Connected R1.")?)?;
            assert_eq!(reply["connect"], json!([{"a":"uno.D8","b":"R1.1"}]));
            assert_eq!(
                (&reply["summary"], &reply["files"], &reply["parts"]),
                (&json!("Connected R1."), &json!([]), &json!([]))
            );
            // The code was not accepted yet, so the next turn starts without it and says so.
            assert_eq!(stage(&prompt, &data, &project, false)?, ["P.ino"]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    #[ignore = "account: Antigravity, no prompt"]
    fn live_antigravity_lists_models() {
        let models = models(&AtomicBool::default()).unwrap();
        eprintln!(
            "{:?}",
            models.iter().map(|m| (m.display(), m.preferred, m.default_level())).collect::<Vec<_>>()
        );
        let current = models.iter().find(|m| m.preferred).unwrap();
        assert!(models.len() > 1 && current.id != DEFAULT);
    }
}
