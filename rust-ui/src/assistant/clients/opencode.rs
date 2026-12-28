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
mod tests {
    use super::{super::stages, *};

    #[test]
    fn opencode_parses_acp_models_efforts_and_filters_disallowed_ones() {
        let server_out = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_1","configOptions":["#,
            r#"{"id":"model","category":"model","currentValue":"opencode/deepseek-v4.1-flash-free","options":["#,
            r#"{"value":"opencode/big-pickle","name":"OpenCode / Big Pickle"},"#,
            r#"{"value":"opencode/deepseek-v4.1-flash-free","name":"OpenCode / DeepSeek V4.1 Flash Free"},"#,
            r#"{"value":"ollama/qwen3.5:9b","name":"Ollama / Qwen 3.5 9B"},"#,
            r#"{"value":"claude-code/opus","name":"Claude / Opus"},"#,
            r#"{"value":"-x/y","name":"Bad"},"#,
            r#"{"value":"openai/text-embedding-3","name":"Embed"},"#,
            r#"{"value":"opencode/big-pickle","name":"OpenCode / Big Pickle"}"#,
            r#"]},"#,
            r#"{"id":"effort","category":"thought_level","currentValue":"default","options":["#,
            r#"{"value":"low","name":"Low"},{"value":"high","name":"High"},{"value":"max","name":"Max"},{"value":"default","name":"Default"}"#,
            r#"]}]}}"#,
            "\n",
            // Model 1: big-pickle has no effort option.
            r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"model","options":[]}]}}"#,
            "\n",
            // Model 3: ollama/qwen3.5:9b supports medium and high, defaulting to medium.
            r#"{"jsonrpc":"2.0","id":4,"result":{"configOptions":[{"id":"effort","currentValue":"medium","options":[{"value":"low"},{"value":"medium"},{"value":"high"}]}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"result":{}}"#,
            "\n"
        );
        let mut sent = Vec::new();
        let models = deserialize_models(survey(server_out.as_bytes(), &mut sent, "/tmp/work").unwrap());
        assert_eq!(models.len(), 3);
        assert_eq!(
            (models[0].id.as_str(), models[0].display().as_str(), models[0].preferred),
            ("opencode/big-pickle", "Big Pickle", false)
        );
        assert_eq!(models[0].default_level(), None);
        assert_eq!(
            (models[1].id.as_str(), models[1].display().as_str(), models[1].preferred, models[1].default_level()),
            ("opencode/deepseek-v4.1-flash-free", "DeepSeek V4.1 Flash Free", true, Some("high"))
        );
        assert!(models[1].accepts("low") && models[1].accepts("max") && !models[1].accepts("medium"));
        assert_eq!(
            (models[2].id.as_str(), models[2].display().as_str(), models[2].default_level()),
            ("ollama/qwen3.5:9b", "Ollama / Qwen 3.5 9B", Some("medium"))
        );
        let sent = String::from_utf8(sent).unwrap();
        assert!(sent.contains(r#""method":"session/delete""#), "{sent}");
        assert!(instructions("Do it", true).contains("All project files are already included above"));
        assert!(instructions("Do it", true).contains("Return only one JSON object"));
    }

    #[test]
    fn opencode_survey_caps_effort_probes_for_large_catalogs() {
        let count = EFFORT_PROBES + 10;
        let options: Vec<Value> =
            (0..count).map(|i| json!({"value": format!("provider/model-{i}"), "name": format!("M{i}")})).collect();
        let mut lines = vec![
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#.to_owned(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {
                    "sessionId": "ses_big",
                    "configOptions": [{"id": "model", "options": options}]
                }
            })
            .to_string(),
        ];
        for id in 3..=(2 + EFFORT_PROBES) {
            lines.push(json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":[]}}).to_string());
        }
        lines.push(json!({"jsonrpc":"2.0","id":3 + EFFORT_PROBES,"result":{}}).to_string());
        let wire = lines.join("\n") + "\n";
        let mut sent = Vec::new();
        let models = deserialize_models(survey(wire.as_bytes(), &mut sent, "/tmp/work").unwrap());
        assert_eq!(models.len(), count);
        let probes = String::from_utf8(sent)
            .unwrap()
            .lines()
            .filter(|l| l.contains(r#""session/set_config_option""#))
            .count();
        assert_eq!(probes, EFFORT_PROBES);
    }

    #[test]
    fn opencode_acp_streams_stages_declines_permissions_and_returns_final_reply() {
        let server_out = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_9"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"mode","currentValue":"siflux"}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"result":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"reading /tmp/work/sketch.ino"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"checking file"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","kind":"read"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":100,"method":"session/request_permission","params":{"options":[{"kind":"reject_once"}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":101,"method":"unknown/request","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"```json\n{\"summary\":"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"\"µ\"}\n```"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":6,"result":{"stopReason":"end_turn"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
            "\n"
        );
        let mut sent = Vec::new();
        let (reply, seen) = stages(|report| {
            exchange(
                server_out.as_bytes(),
                &mut sent,
                "/tmp/work",
                "opencode/deepseek-v4.1-flash-free",
                Some("low"),
                "prompt",
                report,
            )
        });
        assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
        assert!(seen.contains(&"Thinking".to_owned()), "{seen:?}");
        assert!(seen.contains(&"Reading project".to_owned()), "{seen:?}");
        assert!(seen.contains(&"Tool request denied".to_owned()), "{seen:?}");
        assert!(seen.contains(&"Writing reply".to_owned()), "{seen:?}");
        // Verify live thinking strips private temp paths and live reply streams only final JSON summary.
        let (thought, live) = (std::sync::Mutex::new(String::new()), std::sync::Mutex::new(String::new()));
        let _ = exchange(
            server_out.as_bytes(),
            Vec::new(),
            "/tmp/work",
            "opencode/deepseek-v4.1-flash-free",
            Some("low"),
            "prompt",
            &|event| match event {
                Progress::Thinking(t) => thought.lock().unwrap().push_str(t),
                Progress::Reply(r) => live.lock().unwrap().push_str(r),
                Progress::ResetReply => live.lock().unwrap().clear(),
                _ => {}
            },
        )
        .unwrap();
        assert_eq!(thought.into_inner().unwrap(), "reading sketch.ino");
        assert_eq!(live.into_inner().unwrap(), "µ");
        let sent: Vec<Value> =
            String::from_utf8(sent).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        let has_config = |id: &str, value: &str| {
            sent.iter().any(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == id
                    && m["params"]["value"] == value
            })
        };
        assert!(has_config("mode", "siflux"), "{sent:?}");
        assert!(has_config("model", "opencode/deepseek-v4.1-flash-free"), "{sent:?}");
        assert!(has_config("effort", "low"), "{sent:?}");
        assert!(sent.iter().any(|m| m["id"] == 99 && m["result"]["outcome"]["optionId"] == "deny"), "{sent:?}");
        assert!(
            sent.iter().any(|m| m["id"] == 100 && m["result"]["outcome"]["outcome"] == "cancelled"),
            "{sent:?}"
        );
        assert!(sent.iter().any(|m| m["id"] == 101 && m["error"]["code"] == -32601), "{sent:?}");
        assert!(sent.iter().any(|m| m["method"] == "session/delete"), "{sent:?}");
    }

    #[test]
    fn opencode_acp_enforces_mode_bounds_stop_reasons_and_deletes_on_error() {
        let prefix = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_err"}}"#,
            "\n"
        );
        // Silent fallback from siflux to build is refused and session is deleted.
        let fallback = format!(
            "{prefix}{}\n{}\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"mode","currentValue":"build"}]}}"#,
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#
        );
        let mut sent = Vec::new();
        let err = exchange(fallback.as_bytes(), &mut sent, "/tmp", "opencode/m", None, "p", &|_| {}).unwrap_err();
        assert!(err.to_string().contains("read-only agent mode"), "{err}");
        assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/delete""#));

        // 256 KiB reply cap aborts prompt, ignores trailing chunks during delete, and still deletes session.
        let huge = "a".repeat(REPLY + 1);
        let overflow = format!(
            "{prefix}{}\n{}\n{}\n{}\n{}\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
            json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":huge}}}}),
            json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"trailing"}}}}),
            r#"{"jsonrpc":"2.0","id":6,"result":{}}"#
        );
        let mut sent = Vec::new();
        let err = exchange(overflow.as_bytes(), &mut sent, "/tmp", "opencode/m", None, "p", &|_| {}).unwrap_err();
        assert!(err.to_string().contains("256 KiB"), "{err}");
        assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/delete""#));

        for (reason, expected) in
            [("max_tokens", "output limit"), ("refusal", "declined"), ("end_turn", "without an answer")]
        {
            let wire = format!(
                "{prefix}{}\n{}\n{}\n{}\n",
                r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
                r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
                json!({"jsonrpc":"2.0","id":5,"result":{"stopReason":reason}}),
                r#"{"jsonrpc":"2.0","id":6,"result":{}}"#
            );
            let mut sent = Vec::new();
            let err = exchange(wire.as_bytes(), &mut sent, "/tmp", "opencode/m", None, "p", &|_| {}).unwrap_err();
            assert!(err.to_string().contains(expected), "{reason}: {err}");
            assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/delete""#));
        }
    }

    #[test]
    fn opencode_acp_errors_hide_host_paths_and_explain_free_limit() {
        let limit =
            failed(json!({"code":-32000,"message":"Limit hit","data":{"errorName":"provider.free-limit"}}));
        assert!(limit.to_string().contains("free usage limit was reached"), "{limit}");

        let private = failed(json!({"code":-32000,"message":"cannot read /home/me/.config"}));
        assert!(!private.to_string().contains("/home/"), "{private}");

        let plain = failed(json!({"code":-32000,"message":"Model not found"}));
        assert_eq!(plain.to_string(), "OpenCode: Model not found");
    }

    #[test]
    fn opencode_agent_may_only_read_its_directory() {
        let config: Value = serde_json::from_str(CONFIG).unwrap();
        let rules = config["agent"]["siflux"]["permission"].as_object().unwrap();
        assert_eq!(rules.len(), 6);
        // OpenCode applies the last matching rule, so the catch-all deny must come first.
        let rules_text = &CONFIG[CONFIG.find("\"permission\"").unwrap()..];
        assert!(rules_text.starts_with(r#""permission":{"*":"deny","#), "{rules_text}");
        for (key, effect) in rules {
            let expected = if ["read", "glob", "grep", "list"].contains(&key.as_str()) { "allow" } else { "deny" };
            assert_eq!(effect, expected, "{key}");
        }
        assert_eq!(config["lsp"], false);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn opencode_sees_only_the_files_the_prompt_shares() {
        let files = serde_json::json!({"project":{"files":{
            "sketch.ino": "void loop() {}", "timing.h": "#pragma once", "AGENTS.md": "rules",
            "../escape.h": "x", ".hidden": "x", "dir/nested.h": "x"}}});
        let prompt = format!("You are SiFlux.\n{files}");
        sandbox::workspace(|work| {
            mirror(&prompt, work)?;
            let mut names =
                fs::read_dir(work)?.map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["AGENTS.md", "sketch.ino", "timing.h"]);
            assert_eq!(fs::read_to_string(work.join("timing.h"))?, "#pragma once");
            // Chat only shares no project, so nothing is copied.
            let empty = work.join("chat");
            fs::create_dir(&empty)?;
            mirror("Chat only.\n{\"history\":[],\"request\":\"hi\"}", &empty)?;
            assert_eq!(fs::read_dir(&empty)?.count(), 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    #[ignore = "account: one small OpenCode prompt"]
    fn live_opencode_returns_a_schema_reply() {
        let model = std::env::var("SIFLUX_OPENCODE_MODEL").unwrap_or_else(|_| "opencode/big-pickle".into());
        let stop = AtomicBool::default();
        let (reply, seen) = stages(|report| {
            request("Say hello in summary. Make no edits.", &model, None, false, &stop, report)
                .map(String::into_bytes)
                .map_err(|e| io::Error::other(e.to_string()))
        });
        eprintln!("stages {seen:?}");
        let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
        assert!(reply["summary"].is_string(), "{reply}");
    }
}
