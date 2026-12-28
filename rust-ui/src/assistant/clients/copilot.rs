//! GitHub Copilot CLI through its own `copilot --acp` server, run without tools, MCP servers,
//! custom instructions or telemetry. SiFlux is only the client: `copilot` owns the sign-in via
//! `copilot login`, and replies are validated by the shared review like any other.
use super::*;
use crate::assistant::{provider::EFFORTS, stream::ReplyStream};
use serde_json::json;

pub const LOCATION: &str = "/usr/lib/github-copilot-cli/copilot";
/// Leaves model and thinking level to GitHub Copilot while it has not reported which ones it uses.
pub const DEFAULT: &str = "GitHub Copilot default";
/// The release this exchange was checked against.
const MINIMUM: [u64; 3] = [1, 0, 129];
const NAME: &str = "GitHub Copilot";
const SIGNED_OUT: &str = "GitHub Copilot is signed out. Run `copilot login` in a terminal.";
const MODELS: usize = 200;
/// Cap per-model reasoning-effort probes so large catalogs stay fast and well below `STREAM`.
const EFFORT_PROBES: usize = 48;
/// Protocol messages of one turn.
const STREAM: u64 = 16 * 1024 * 1024;
/// Copilot CLI's own state and extracted package cache under HOME.
const DATA: [&str; 2] = [".copilot", ".cache/copilot"];
const ACP_FLAGS: &[&str] = &[
    "--acp",
    "--disable-builtin-mcps",
    "--no-custom-instructions",
    "--no-auto-update",
    "--no-ask-user",
    "--disable-client-telemetry",
    "--disallow-temp-dir",
    "--available-tools=",
    "--log-level",
    "none",
];

pub fn installed() -> bool {
    sandbox::trusted(LOCATION)
}

/// Runs in an empty private directory (`work/project`). Landlock limits the process to system
/// files, `~/.copilot`, `~/.cache/copilot`, the user's session D-Bus socket (for `copilot login`'s
/// keyring token), and `work`. Executing other binaries such as `gh` stays denied.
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
    let files = sandbox::Confinement::new(work)?.home(&DATA)?.session_bus();
    let mut cmd = sandbox::confined(LOCATION, &project, &files)?;
    // The package wrapper sets auto-update; plugin discovery stays off so no plugin tools load.
    cmd.env("COPILOT_AUTO_UPDATE", "false").env("COPILOT_PLUGIN_DIR_ONLY", "true");
    Ok(cmd)
}

fn acp_command(work: &Path) -> Result<Command> {
    let mut cmd = command(work)?;
    cmd.args(ACP_FLAGS);
    Ok(cmd)
}

fn usable(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._:@+-[]".contains(&c))
}

/// Extracts supported thinking levels and default level from ACP `configOptions`.
fn parse_efforts(options: &Value) -> (Vec<String>, Option<String>) {
    let Some(group) = options
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["id"] == "reasoning_effort" || o["category"] == "thought_level")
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

/// Extracts enabled `(id, label)` pairs and the current model ID from a `session/new` response.
fn parse_model_entries(new: &Value) -> (Vec<(String, Option<String>)>, Option<String>) {
    let mut seen: Vec<(String, Option<String>)> = Vec::new();
    let push = |seen: &mut Vec<(String, Option<String>)>, id: &str, name: Option<&str>, meta: &Value| {
        if !usable(id)
            || meta["copilotEnablement"].as_str() == Some("disabled")
            || seen.iter().any(|(existing, _)| existing == id)
            || seen.len() >= MODELS
        {
            return;
        }
        let label = name.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
        seen.push((id.to_owned(), label));
    };

    if let Some(group) = new["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["id"] == "model" || o["category"] == "model")
    {
        let current = group["currentValue"].as_str().filter(|id| usable(id)).map(str::to_owned);
        for entry in group["options"].as_array().into_iter().flatten() {
            if let Some(id) = entry["value"].as_str() {
                push(&mut seen, id, entry["name"].as_str(), &entry["_meta"]);
            }
        }
        if !seen.is_empty() {
            return (seen, current);
        }
    }

    let current = new["models"]["currentModelId"].as_str().filter(|id| usable(id)).map(str::to_owned);
    for entry in new["models"]["availableModels"].as_array().into_iter().flatten() {
        if let Some(id) = entry["modelId"].as_str() {
            push(&mut seen, id, entry["name"].as_str(), &entry["_meta"]);
        }
    }
    (seen, current)
}

/// Finds the permissions option (`id`, `currentValue`) in `configOptions`, if advertised.
fn permission_option(options: &Value) -> Option<(&str, Option<&str>)> {
    let group = options
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["id"] == "allow_all" || o["category"] == "permissions")?;
    let id = group["id"].as_str()?;
    Some((id, group["currentValue"].as_str()))
}

/// JSON-RPC over `copilot --acp`'s standard streams.
struct Client<'a, R: Read, W: Write> {
    input: BufReader<io::Take<R>>,
    output: W,
    calls: u64,
    /// Text since the last tool call: the final JSON reply once the turn ends.
    text: String,
    stream: ReplyStream,
    writing_changes: bool,
    /// Ignore trailing streaming updates while closing the session.
    closing: bool,
    report: Report<'a>,
}

impl<'a, R: Read, W: Write> Client<'a, R, W> {
    fn new(input: R, output: W, report: Report<'a>) -> Self {
        Self {
            input: BufReader::new(input.take(STREAM + 1)),
            output,
            calls: 0,
            text: String::new(),
            stream: ReplyStream::new(),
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
                return Err(io::Error::other("GitHub Copilot events exceeded 16 MiB. Ask for a smaller change."));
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
        let caps = json!({"_meta":{"github.com/copilot":{"interactive":true}}});
        let params = json!({"protocolVersion":1,"clientCapabilities":caps,"clientInfo":info});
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

    fn cancel(&mut self, session: &str) {
        let _ = self.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}));
    }

    fn close(&mut self, session: &str) {
        self.closing = true;
        self.text.clear();
        let _ = self.call("session/close", json!({"sessionId":session}));
    }

    fn receive(&mut self, message: &Value) -> io::Result<()> {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("session/update") if self.closing => return Ok(()),
            Some("session/update") => return self.update(&params["update"]),
            // Tools are disabled; any unexpected permission request is declined.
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
                    (self.report)(Progress::Thinking(text));
                }
            }
            Some("agent_message_chunk") => {
                let text = update["content"]["text"].as_str().unwrap_or_default();
                if self.text.len() + text.len() > REPLY {
                    return Err(io::Error::other(
                        "GitHub Copilot reply exceeded 256 KiB. Ask for a smaller change.",
                    ));
                }
                self.text.push_str(text);
                let report = self.report;
                let mut saw_thought = false;
                self.stream.push(
                    text,
                    |thought| {
                        saw_thought = true;
                        report(Progress::Stage("Thinking"));
                        report(Progress::Thinking(thought));
                    },
                    |reply| {
                        report(Progress::Stage("Writing reply"));
                        report(Progress::Reply(reply));
                    },
                );
                if !self.writing_changes && self.stream.writing_changes() {
                    self.writing_changes = true;
                    report(Progress::Stage("Writing changes"));
                } else if !saw_thought && !self.writing_changes {
                    report(Progress::Stage("Writing reply"));
                }
            }
            Some("tool_call") => {
                self.text.clear();
                self.stream.reset();
                self.writing_changes = false;
                (self.report)(Progress::ResetReply);
                (self.report)(Progress::Stage("Tool request denied"));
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
    let lower = text.to_ascii_lowercase();
    if error["code"] == -32000
        || lower.contains("sign in")
        || lower.contains("not authenticated")
        || lower.contains("copilot login")
    {
        return io::Error::other(SIGNED_OUT);
    }
    io::Error::other(match shown(text) {
        Some(text) => format!("{NAME}: {text}"),
        None => "GitHub Copilot reported an error. Check `copilot` in a terminal.".to_owned(),
    })
}

/// Opens and closes an empty session to list models and each model's thinking levels.
fn survey(input: impl Read, output: impl Write, cwd: &str) -> io::Result<Vec<Value>> {
    let mut client = Client::new(input, output, &|_| {});
    client.initialize()?;
    let new = client.start(cwd)?;
    let sid = new["sessionId"].as_str().ok_or_else(|| invalid(NAME))?.to_owned();
    let result = (|| {
        let (entries, current) = parse_model_entries(&new);
        if entries.is_empty() {
            // Copilot opens a session without a `model` config option when signed out or
            // when no models are enabled on the account.
            return Err(io::Error::other(SIGNED_OUT));
        }
        let current_efforts = parse_efforts(&new["configOptions"]);
        let mut probed = 0usize;
        let mut list = Vec::with_capacity(entries.len());
        for (id, label) in entries {
            let is_current = current.as_deref() == Some(id.as_str());
            let (efforts, default_effort) = if id == "auto" {
                (Vec::new(), None)
            } else if is_current {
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
    client.close(&sid);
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
    if !list.is_empty() && list.iter().all(|m| !m.preferred) {
        list.insert(0, Model::unnamed_default(DEFAULT));
    }
    list
}

pub fn models(stop: &AtomicBool) -> Result<Vec<Model>> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}.").into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = acp_command(work)?;
        let project = work.join("project");
        let cwd = project.to_str().ok_or("Unsupported temporary directory")?;
        let done = sandbox::supervise(&mut cmd, NAME, None, stop, Duration::from_secs(30), |out, input| {
            Ok(serde_json::to_vec(&survey(out, input.expect("piped input"), cwd)?)?)
        })?;
        Ok(deserialize_models(serde_json::from_slice(&done.output?)?))
    })
}

/// The client has no schema option, so the prompt carries the schema.
fn instructions(prompt: &str, calculate: bool) -> String {
    format!(
        "{prompt}\n\nReturn only one JSON object, with no other text, that matches this JSON Schema:\n{}",
        api::reply(calculate)
    )
}

/// Runs one tool-free turn via `copilot --acp`, always closing the session afterwards.
fn exchange(
    input: impl Read,
    output: impl Write,
    cwd: &str,
    model: Option<&str>,
    effort: Option<&str>,
    prompt: &str,
    report: Report<'_>,
) -> io::Result<Vec<u8>> {
    let mut client = Client::new(input, output, report);
    client.initialize()?;
    let new = client.start(cwd)?;
    let sid = new["sessionId"].as_str().ok_or_else(|| invalid(NAME))?.to_owned();
    let mut prompted = false;
    let result = (|| {
        if let Some((perm_id, current)) = permission_option(&new["configOptions"])
            && current != Some("off")
        {
            let updated = client.set_option(&sid, perm_id, "off")?.map_err(failed)?;
            if !matches!(permission_option(&updated["configOptions"]), Some((_, Some("off")))) {
                return Err(io::Error::other("GitHub Copilot refused manual permission mode."));
            }
        }
        if let Some(model) = model {
            client.set_option(&sid, "model", model)?.map_err(failed)?;
        }
        if let Some(effort) = effort {
            client.set_option(&sid, "reasoning_effort", effort)?.map_err(failed)?;
        }
        report(Progress::Stage("Waiting for GitHub Copilot"));
        client.text.clear();
        client.stream.reset();
        client.writing_changes = false;
        prompted = true;
        let done = client
            .call("session/prompt", json!({"sessionId":sid,"prompt":[{"type":"text","text":prompt}]}))?
            .map_err(failed)?;
        prompted = false;
        match done["stopReason"].as_str() {
            Some("end_turn") if !client.text.trim().is_empty() => {
                Ok(api::unwrap_reply(&client.text).as_bytes().to_vec())
            }
            Some("end_turn") => Err(io::Error::other("GitHub Copilot finished without an answer. Send again.")),
            Some("max_tokens" | "max_turn_requests") => {
                Err(io::Error::other("GitHub Copilot reply hit the model's output limit."))
            }
            Some("refusal") => Err(io::Error::other("GitHub Copilot declined the request.")),
            _ => Err(invalid(NAME)),
        }
    })();
    if prompted {
        client.cancel(&sid);
    }
    client.close(&sid);
    result
}

pub fn request(
    prompt: &str,
    model: Option<&str>,
    effort: Option<&str>,
    calculate: bool,
    stop: &AtomicBool,
    report: Report<'_>,
) -> Result<String> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}. Install the distribution package.").into());
    }
    if model.is_some_and(|m| !usable(m)) {
        return Err("Choose a GitHub Copilot model from the list.".into());
    }
    if effort.is_some_and(|level| !EFFORTS.contains(&level)) {
        return Err("Unsupported thinking level.".into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = acp_command(work)?;
        let project = work.join("project");
        let cwd = project.to_str().ok_or("Unsupported temporary directory")?;
        report(Progress::Stage("Starting GitHub Copilot"));
        let input = instructions(prompt, calculate);
        let done = sandbox::supervise(&mut cmd, NAME, None, stop, TURN, |out, pipe| {
            exchange(out, pipe.expect("piped input"), cwd, model, effort, &input, report)
        })?;
        Ok(String::from_utf8(done.output?)?)
    })
}

#[cfg(test)]
mod tests {
    use super::{super::stages, *};

    #[test]
    fn copilot_parses_acp_models_efforts_and_filters_disabled_ones() {
        let server_out = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1","configOptions":["#,
            r#"{"id":"model","category":"model","currentValue":"claude-sonnet-5.6","options":["#,
            r#"{"value":"auto","name":"Auto","_meta":null},"#,
            r#"{"value":"claude-sonnet-5.6","name":"Claude Sonnet 5.6","_meta":{"copilotEnablement":"enabled"}},"#,
            r#"{"value":"gpt-6.3-astra","name":"GPT-6.3 Astra","_meta":{"copilotEnablement":"enabled"}},"#,
            r#"{"value":"claude-disabled","name":"Disabled","_meta":{"copilotEnablement":"disabled"}},"#,
            r#"{"value":"--bad","name":"Bad"}"#,
            r#"]},"#,
            r#"{"id":"reasoning_effort","category":"thought_level","currentValue":"high","options":["#,
            r#"{"value":"low"},{"value":"medium"},{"value":"high"}"#,
            r#"]}]}}"#,
            "\n",
            // Probe for gpt-6.3-astra (auto is skipped, claude-sonnet-5.6 is already current).
            r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"reasoning_effort","currentValue":"medium","options":[{"value":"low"},{"value":"medium"},{"value":"high"},{"value":"xhigh"}]}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
            "\n"
        );
        let mut sent = Vec::new();
        let models = deserialize_models(survey(server_out.as_bytes(), &mut sent, "/tmp/work").unwrap());
        assert_eq!(models.len(), 3);
        assert_eq!(
            (models[0].id.as_str(), models[0].display().as_str(), models[0].default_level()),
            ("auto", "Auto", None)
        );
        assert_eq!(
            (models[1].id.as_str(), models[1].display().as_str(), models[1].preferred, models[1].default_level()),
            ("claude-sonnet-5.6", "Claude Sonnet 5.6", true, Some("high"))
        );
        assert_eq!(
            (models[2].id.as_str(), models[2].display().as_str(), models[2].preferred, models[2].default_level()),
            ("gpt-6.3-astra", "GPT-6.3 Astra", false, Some("medium"))
        );
        assert!(models[2].accepts("xhigh"));
        let sent = String::from_utf8(sent).unwrap();
        assert!(sent.contains(r#""method":"session/close""#), "{sent}");
        assert!(!sent.contains(r#""value":"auto""#), "auto must not be probed for effort: {sent}");

        // Falls back to `models.availableModels` if `configOptions` has an empty model list,
        // and never attaches thinking levels to `auto` even when `auto` is current.
        let fallback = json!({
            "configOptions": [
                {"id": "model", "currentValue": "auto", "options": []},
                {"id": "reasoning_effort", "currentValue": "high", "options": [{"value": "high"}]}
            ],
            "models": {
                "currentModelId": "auto",
                "availableModels": [
                    {"modelId": "auto", "name": "Auto"},
                    {"modelId": "gpt-6.3-astra", "name": "GPT-6.3 Astra"}
                ]
            }
        });
        let (entries, current) = parse_model_entries(&fallback);
        assert_eq!(current.as_deref(), Some("auto"));
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn copilot_reports_signed_out_when_session_lists_no_models() {
        let server_out = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s2","configOptions":[{"id":"mode","currentValue":"agent"},{"id":"allow_all","currentValue":"off"}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
            "\n"
        );
        let mut sent = Vec::new();
        let err = survey(server_out.as_bytes(), &mut sent, "/tmp/work").unwrap_err();
        assert_eq!(err.to_string(), SIGNED_OUT);
        assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/close""#));
    }

    #[test]
    fn copilot_streams_stages_declines_permissions_and_returns_final_reply() {
        let server_out = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s3","configOptions":[{"id":"allow_all","currentValue":"off"}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"thinking"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"draft"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","kind":"execute"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":100,"method":"unknown/request","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"```json\n{\"summary\":\"µ\"}\n```"}}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":6,"result":{}}"#,
            "\n"
        );
        let mut sent = Vec::new();
        let (reply, seen) = stages(|report| {
            exchange(
                server_out.as_bytes(),
                &mut sent,
                "/tmp/work",
                Some("claude-sonnet-5.6"),
                Some("medium"),
                "prompt",
                report,
            )
        });
        assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
        assert!(seen.contains(&"Thinking".to_owned()), "{seen:?}");
        assert!(seen.contains(&"Tool request denied".to_owned()), "{seen:?}");
        assert!(seen.contains(&"Writing reply".to_owned()), "{seen:?}");
        let sent: Vec<Value> =
            String::from_utf8(sent).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let has_config = |id: &str, value: &str| {
            sent.iter().any(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == id
                    && m["params"]["value"] == value
            })
        };
        assert!(has_config("model", "claude-sonnet-5.6"), "{sent:?}");
        assert!(has_config("reasoning_effort", "medium"), "{sent:?}");
        assert!(sent.iter().any(|m| m["id"] == 99 && m["result"]["outcome"]["optionId"] == "deny"), "{sent:?}");
        assert!(sent.iter().any(|m| m["id"] == 100 && m["error"]["code"] == -32601), "{sent:?}");
        assert!(sent.iter().any(|m| m["method"] == "session/close"), "{sent:?}");
    }

    #[test]
    fn copilot_enforces_manual_permissions_bounds_and_stop_reasons() {
        let prefix = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s4","configOptions":[{"id":"allow_all","currentValue":"on"}]}}"#,
            "\n"
        );
        // Refuses to run if Copilot refuses to disable allow_all or omits permissions on update.
        for bad_reply in [
            r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"allow_all","currentValue":"on"}]}}"#,
            r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
        ] {
            let bad_perm = format!("{prefix}{bad_reply}\n{}\n", r#"{"jsonrpc":"2.0","id":4,"result":{}}"#);
            let mut sent = Vec::new();
            let err = exchange(bad_perm.as_bytes(), &mut sent, "/tmp", None, None, "p", &|_| {}).unwrap_err();
            assert!(err.to_string().contains("manual permission mode"), "{err}");
            assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/close""#));
        }

        // 256 KiB reply cap cancels the in-flight prompt, ignores trailing chunks, and closes session.
        let ok_prefix = concat!(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s5","configOptions":[{"id":"allow_all","currentValue":"off"}]}}"#,
            "\n"
        );
        let huge = "a".repeat(REPLY + 1);
        let overflow = format!(
            "{ok_prefix}{}\n{}\n{}\n",
            json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":huge}}}}),
            json!({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"tail"}}}}),
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#
        );
        let mut sent = Vec::new();
        let err = exchange(overflow.as_bytes(), &mut sent, "/tmp", None, None, "p", &|_| {}).unwrap_err();
        assert!(err.to_string().contains("256 KiB"), "{err}");
        let sent = String::from_utf8(sent).unwrap();
        assert!(sent.contains(r#""method":"session/cancel""#), "{sent}");
        assert!(sent.contains(r#""method":"session/close""#), "{sent}");

        for (reason, expected) in
            [("max_tokens", "output limit"), ("refusal", "declined"), ("end_turn", "without an answer")]
        {
            let wire = format!(
                "{ok_prefix}{}\n{}\n",
                json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":reason}}),
                r#"{"jsonrpc":"2.0","id":4,"result":{}}"#
            );
            let mut sent = Vec::new();
            let err = exchange(wire.as_bytes(), &mut sent, "/tmp", None, None, "p", &|_| {}).unwrap_err();
            assert!(err.to_string().contains(expected), "{reason}: {err}");
            assert!(String::from_utf8(sent).unwrap().contains(r#""method":"session/close""#));
        }

        // Auth errors map to SIGNED_OUT and host paths are hidden.
        assert_eq!(failed(json!({"code":-32000,"message":"Authentication required"})).to_string(), SIGNED_OUT);
        let private = failed(json!({"code":-32603,"message":"cannot open /home/me/.copilot"}));
        assert!(!private.to_string().contains("/home/"), "{private}");
    }

    #[test]
    #[ignore = "account: GitHub Copilot, no prompt"]
    fn live_copilot_lists_models() {
        let models = models(&AtomicBool::default()).unwrap();
        eprintln!(
            "{:?}",
            models
                .iter()
                .map(|m| (m.id.as_str(), m.display(), m.preferred, m.default_level()))
                .collect::<Vec<_>>()
        );
        assert!(!models.is_empty());
    }
}
