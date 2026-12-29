//! OpenCode through its own `opencode acp` server, limited to a read-only agent on a private
//! project copy. ACP streams live thinking/writing progress, reports each model's thinking
//! levels, and lets SiFlux delete temporary sessions once done.
use super::*;
use crate::assistant::{provider::EFFORTS, stream::ReplyStream};
use serde_json::json;

pub const LOCATION: &str = "/usr/lib/opencode/opencode";
const MINIMUM: [u64; 3] = [2, 6, 4];
const NAME: &str = "OpenCode";
const MODELS: usize = 500;
/// Cap per-model effort probes so huge catalogs stay fast and well below `STREAM`.
const EFFORT_PROBES: usize = 48;
/// Protocol messages of one turn.
const STREAM: u64 = 16 * 1024 * 1024;
/// A primary agent that may only read, search and list its working directory, and no
/// language servers. OpenCode applies the last matching rule, so shell, edits, web access,
/// subagents and every other tool stay denied. Free models serve only OpenCode agent use
/// and refuse an agent without any tool (opencode.ai/docs/zen, checked 2026-12-21).
const CONFIG: &str = r#"{"lsp":false,"agent":{"siflux":{"mode":"primary","description":"SiFlux reply from a read-only project copy","permission":{"*":"deny","read":"allow","glob":"allow","grep":"allow","list":"allow","external_directory":"deny"}}}}"#;
/// OpenCode's own data, cache and state directories under HOME.
const DATA: [&str; 3] = [".local/share/opencode", ".cache/opencode", ".local/state/opencode"];
const FREE_LIMIT: &str = "OpenCode's free usage limit was reached. Wait and try again later, or choose a \
    model from a provider connected in OpenCode, such as your local Ollama, or an OpenCode Go model.";

pub fn installed() -> bool {
    sandbox::trusted(LOCATION)
}

/// Runs in `work/project`, the only directory its tools may read. Landlock also limits the
/// process itself to system files, its own configuration and data, and `work`.
pub(super) fn command(work: &Path) -> Result<Command> {
    let project = work.join("project");
    match fs::create_dir(&project) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
        _ => {}
    }
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?);
    for dir in DATA {
        fs::create_dir_all(home.join(dir))?;
    }
    let mut files = sandbox::Confinement::new(work)?.home(&DATA)?;
    files.read.push(home.join(".config/opencode"));
    let mut cmd = sandbox::confined(LOCATION, &project, &files)?;
    cmd.env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_CONFIG_CONTENT", CONFIG);
    Ok(cmd)
}

fn usable(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (1..=128).contains(&name.len())
        && name.split_once('/').is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._:@+-[]".contains(&c))
        // Routing through another agent's subscription sign-in is not allowed.
        && !lower.starts_with("claude-code/")
        && !lower.contains("embed")
}

/// Extracts supported thinking levels and default level from ACP `configOptions`.
fn parse_efforts(options: &Value) -> (Vec<String>, Option<String>) {
    let Some(group) =
        options.as_array().into_iter().flatten().find(|o| o["id"] == "effort" || o["category"] == "thought_level")
    else {
        return (Vec::new(), None);
    };
    let mut levels = Vec::new();
    for entry in group["options"].as_array().into_iter().flatten() {
        if let Some(level) =
            entry["value"].as_str().filter(|v| EFFORTS.contains(v) && !levels.iter().any(|e| e == v))
        {
            levels.push(level.to_owned());
        }
    }
    let default = group["currentValue"].as_str().filter(|v| EFFORTS.contains(v)).map(str::to_owned);
    (levels, default)
}

/// Extracts usable `(id, label)` pairs and the current model ID from ACP `configOptions`.
fn parse_model_entries(options: &Value) -> (Vec<(String, Option<String>)>, Option<String>) {
    let Some(group) =
        options.as_array().into_iter().flatten().find(|o| o["id"] == "model" || o["category"] == "model")
    else {
        return (Vec::new(), None);
    };
    let current = group["currentValue"].as_str().filter(|id| usable(id)).map(str::to_owned);
    let mut seen: Vec<(String, Option<String>)> = Vec::new();
    for entry in group["options"].as_array().into_iter().flatten() {
        let Some(id) = entry["value"].as_str().filter(|id| usable(id)) else { continue };
        if seen.iter().any(|(existing, _)| existing == id) {
            continue;
        }
        let label = entry["name"]
            .as_str()
            .map(|name| name.strip_prefix("OpenCode / ").unwrap_or(name).trim())
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        seen.push((id.to_owned(), label));
        if seen.len() >= MODELS {
            break;
        }
    }
    (seen, current)
}

/// Confirms OpenCode did not silently fall back from the read-only `siflux` mode.
fn mode_is_siflux(response: &Value) -> bool {
    let Some(group) = response["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["id"] == "mode" || o["category"] == "mode")
    else {
        return true;
    };
    group["currentValue"].as_str() == Some("siflux")
}

/// JSON-RPC over `opencode acp`'s standard streams.
struct Client<'a, R: Read, W: Write> {
    input: BufReader<io::Take<R>>,
    output: W,
    calls: u64,
    /// Text since the last tool call: the final JSON reply once the turn ends.
    text: String,
    stream: ReplyStream,
    /// Strips private temp-directory paths from live thinking chunks.
    thought: SanitizedStream,
    writing_changes: bool,
    /// Ignore trailing streaming updates while tearing down the session.
    closing: bool,
    report: Report<'a>,
}

impl<'a, R: Read, W: Write> Client<'a, R, W> {
    fn new(input: R, output: W, project: &Path, report: Report<'a>) -> Self {
        Self {
            input: BufReader::new(input.take(STREAM + 1)),
            output,
            calls: 0,
            text: String::new(),
            stream: ReplyStream::new(),
            thought: SanitizedStream::new(project),
            writing_changes: false,
            closing: false,
            report,
        }
    }

    fn remaining(&self) -> u64 {
        self.input.get_ref().limit()
    }

    fn send(&mut self, message: Value) -> io::Result<()> {
        self.output.write_all(format!("{message}\n").as_bytes())?;
        self.output.flush()
    }

    /// Sends one request and handles server notifications/requests until its reply arrives.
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
            if self.remaining() == 0 {
                return Err(io::Error::other("OpenCode events exceeded 16 MiB. Ask for a smaller change."));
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

    fn set_option(
        &mut self,
        session: &str,
        config: &str,
        value: &str,
    ) -> io::Result<std::result::Result<Value, Value>> {
        self.call("session/set_config_option", json!({"sessionId":session,"configId":config,"value":value}))
    }

    fn delete(&mut self, session: &str) {
        self.closing = true;
        self.text.clear();
        let _ = self.call("session/delete", json!({"sessionId":session}));
    }

    fn receive(&mut self, message: &Value) -> io::Result<()> {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("session/update") if self.closing => return Ok(()),
            Some("session/update") => return self.update(&params["update"]),
            // Read-only tools are allowed by `CONFIG`; anything that asks for approval is declined.
            Some("session/request_permission") => {
                if !self.closing {
                    (self.report)(Progress::Stage("Tool request denied"));
                }
                let options = params["options"].as_array().into_iter().flatten();
                let decline = options.filter(|o| {
                    o["optionId"].is_string() && o["kind"].as_str().is_some_and(|k| k.starts_with("reject"))
                });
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
                let text = update["content"]["text"].as_str().unwrap_or_default();
                if self.text.len() + text.len() > REPLY {
                    return Err(io::Error::other("OpenCode reply exceeded 256 KiB. Ask for a smaller change."));
                }
                self.text.push_str(text);
                let report = self.report;
                let thought = &mut self.thought;
                let mut saw_thought = false;
                let mut replies = Vec::new();
                self.stream.push(
                    text,
                    |chunk| {
                        saw_thought = true;
                        report(Progress::Stage("Thinking"));
                        thought.push(chunk, |safe| report(Progress::Thinking(safe)));
                    },
                    |reply| {
                        replies.push(reply.to_owned());
                    },
                );
                if !replies.is_empty() {
                    thought.flush(|safe| report(Progress::Thinking(safe)));
                    report(Progress::Stage("Writing reply"));
                    for reply in &replies {
                        report(Progress::Reply(reply));
                    }
                } else if !saw_thought && !self.writing_changes {
                    thought.flush(|safe| report(Progress::Thinking(safe)));
                    report(Progress::Stage("Writing reply"));
                }
                if !self.writing_changes && self.stream.writing_changes() {
                    self.writing_changes = true;
                    report(Progress::Stage("Writing changes"));
                }
            }
            Some("tool_call") => {
                let report = self.report;
                self.thought.flush(|safe| report(Progress::Thinking(safe)));
                // Text before a tool call is draft chatter, not the final JSON reply.
                self.text.clear();
                self.stream.reset();
                self.writing_changes = false;
                (self.report)(Progress::ResetReply);
                (self.report)(Progress::Stage(match update["kind"].as_str() {
                    Some("read" | "search") => "Reading project",
                    _ => "Working",
                }));
            }
            Some("tool_call_update") if update["status"].as_str() == Some("failed") => {
                (self.report)(Progress::Stage("Tool request denied"));
            }
            _ => {}
        }
        Ok(())
    }
}

fn failed(error: Value) -> io::Error {
    let text = error["message"].as_str().unwrap_or_default();
    let kind = error["data"]["errorName"]
        .as_str()
        .or_else(|| error["data"]["type"].as_str())
        .or_else(|| error["type"].as_str());
    // Never retried: the free tier's own limit is the provider's decision.
    if kind == Some("provider.free-limit") || text.to_ascii_lowercase().contains("free usage limit") {
        return io::Error::other(FREE_LIMIT);
    }
    io::Error::other(match shown(text) {
        Some(text) => format!("OpenCode: {text}"),
        None => "OpenCode reported an error. Check the model's provider in a terminal.".to_owned(),
    })
}

/// Lists usable models and their available thinking levels via `opencode acp`,
/// then always deletes the empty session.
fn survey(input: impl Read, output: impl Write, cwd: &str) -> io::Result<Vec<Value>> {
    let mut client = Client::new(input, output, Path::new(cwd), &|_| {});
    client.initialize()?;
    let new = client.start(cwd)?;
    let sid = new["sessionId"].as_str().ok_or_else(|| invalid(NAME))?.to_owned();
    let result = (|| {
        let (entries, current) = parse_model_entries(&new["configOptions"]);
        let current_efforts = parse_efforts(&new["configOptions"]);
        let mut probed = 0usize;
        let mut list = Vec::with_capacity(entries.len());
        for (id, label) in entries {
            let is_current = current.as_deref() == Some(id.as_str());
            let (efforts, default_effort) = if is_current {
                current_efforts.clone()
            } else if probed < EFFORT_PROBES && client.remaining() > STREAM / 2 {
                probed += 1;
                match client.set_option(&sid, "model", &id)? {
                    Ok(res) => parse_efforts(&res["configOptions"]),
                    Err(_) => (Vec::new(), None),
                }
            } else {
                (Vec::new(), None)
            };
            list.push(json!({
                "id": id,
                "label": label,
                "efforts": efforts,
                "default": default_effort,
                "preferred": is_current,
            }));
        }
        Ok(list)
    })();
    client.delete(&sid);
    result
}

fn deserialize_models(wire: Vec<Value>) -> Vec<Model> {
    let mut list = Vec::with_capacity(wire.len());
    for entry in wire {
        let Some(id) = entry["id"].as_str() else { continue };
        let label = entry["label"].as_str();
        let efforts = entry["efforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        if let Some(mut model) = Model::reported(id, label, efforts) {
            model = model.with_default_effort(entry["default"].as_str());
            model.preferred = entry["preferred"] == true;
            list.push(model);
        }
    }
    list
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
        Ok(deserialize_models(serde_json::from_slice(&done.output?)?))
    })
}

/// Recent 7-day usage statistics via `opencode stats --json --days 7`.
pub fn usage(stop: &AtomicBool) -> Result<String> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}.").into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        cmd.args(["stats", "--json", "--days", "7"]);
        let done = sandbox::supervise(&mut cmd, NAME, Some(""), stop, Duration::from_secs(15), |out, _| {
            sandbox::bounded(out, 262144)
        })?;
        if !done.success {
            return Err(format!("{NAME} could not read usage statistics.").into());
        }
        Ok(String::from_utf8(done.output?)?)
    })
}

/// The client has no schema option, so the prompt carries the schema.
fn instructions(prompt: &str, calculate: bool) -> String {
    format!(
        "{prompt}\n\nAll project files are already included above. Do not call tools unless you need to check something in the read-only current directory. Return only one JSON object, with no other text, that matches this JSON Schema:\n{}",
        api::reply(calculate)
    )
}

/// Runs one read-only turn via `opencode acp`, always deleting the temporary session afterwards.
fn exchange(
    input: impl Read,
    output: impl Write,
    cwd: &str,
    model: &str,
    effort: Option<&str>,
    prompt: &str,
    report: Report<'_>,
) -> io::Result<Vec<u8>> {
    let mut client = Client::new(input, output, Path::new(cwd), report);
    client.initialize()?;
    let new = client.start(cwd)?;
    let sid = new["sessionId"].as_str().ok_or_else(|| invalid(NAME))?.to_owned();
    let result = (|| {
        let mode = client.set_option(&sid, "mode", "siflux")?.map_err(failed)?;
        if !mode_is_siflux(&mode) {
            return Err(io::Error::other("OpenCode refused SiFlux's read-only agent mode."));
        }
        client.set_option(&sid, "model", model)?.map_err(failed)?;
        if let Some(effort) = effort {
            client.set_option(&sid, "effort", effort)?.map_err(failed)?;
        }
        report(Progress::Stage("Waiting for OpenCode"));
        client.text.clear();
        client.stream.reset();
        client.thought.clear();
        client.writing_changes = false;
        let done = client
            .call("session/prompt", json!({"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}))?
            .map_err(failed)?;
        client.thought.flush(|safe| report(Progress::Thinking(safe)));
        match done["stopReason"].as_str() {
            Some("end_turn") if !client.text.trim().is_empty() => {
                Ok(api::unwrap_reply(&client.text).as_bytes().to_vec())
            }
            Some("end_turn") => Err(io::Error::other("OpenCode finished without an answer. Send again.")),
            Some("max_tokens" | "max_turn_requests") => {
                Err(io::Error::other("OpenCode reply hit the model's output limit."))
            }
            Some("refusal") => Err(io::Error::other("The model declined the request.")),
            _ => Err(invalid(NAME)),
        }
    })();
    client.delete(&sid);
    result
}

pub fn request(
    prompt: &str,
    model: &str,
    effort: Option<&str>,
    calculate: bool,
    stop: &AtomicBool,
    report: Report<'_>,
) -> Result<String> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}. Install the distribution package.").into());
    }
    if !usable(model) {
        return Err("Choose an OpenCode model from the list.".into());
    }
    if effort.is_some_and(|level| !EFFORTS.contains(&level)) {
        return Err("Unsupported thinking level.".into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        let project = work.join("project");
        mirror(prompt, &project)?;
        let cwd = project.to_str().ok_or("Unsupported temporary directory")?;
        report(Progress::Stage("Starting OpenCode"));
        let input = instructions(prompt, calculate);
        let done = sandbox::supervise(cmd.arg("acp"), NAME, None, stop, TURN, |out, pipe| {
            exchange(out, pipe.expect("piped input"), cwd, model, effort, &input, report)
        })?;
        Ok(String::from_utf8(done.output?)?)
    })
}

#[cfg(test)]
mod tests;
