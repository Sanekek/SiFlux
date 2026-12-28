//! Claude Code, run without tools, settings or saved sessions.
use super::*;
use crate::assistant::{provider::EFFORTS, stream::SummaryStream};

pub const LOCATION: &str = "/usr/lib/claude-code/claude";
/// Used until the installed client has listed its models.
pub const DEFAULT: &str = "Claude Code default";
pub const MODELS: &[&str] = &["opus", "sonnet", "haiku", "fable", "claude-opus-5-5", "claude-sonnet-5-5"];
/// Oldest release whose restriction flags were checked against its help.
const MINIMUM: [u64; 3] = [2, 1, 353];
/// Event stream bound for a turn with `--include-partial-messages`.
const STREAM: u64 = 16 * 1024 * 1024;
const NAME: &str = "Claude Code";
const SYSTEM: &str = "You answer inside the SiFlux embedded development app. Follow the user message \
    exactly and return your answer only through the structured output.";
const TOKEN: &str = "Claude Code is using a sign-in token from its environment. SiFlux does not pass \
    tokens on. Run `claude auth login` in a terminal to sign in through Anthropic, or set \
    ANTHROPIC_API_KEY before starting SiFlux.";

pub fn installed() -> bool {
    sandbox::trusted(LOCATION)
}

/// Claude Code may write only its own state: `~/.claude`, `~/.claude.json` and an
/// account directory the user chose with CLAUDE_CONFIG_DIR.
pub(super) fn command(work: &Path) -> Result<Command> {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| Path::new(d).is_absolute());
    let mut files = sandbox::Confinement::new(work)?.home(&[".claude", ".claude.json"])?;
    files.write.extend(config.iter().map(PathBuf::from));
    let mut cmd = sandbox::confined(LOCATION, work, &files)?;
    // The package wrapper sets the first two. Nothing else leaves the host.
    cmd.env("DISABLE_UPDATES", "1")
        .env("DISABLE_INSTALLATION_CHECKS", "1")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    // API billing the user configured for Claude Code, and its account directory with the
    // user's own sign-in. SiFlux never reads either.
    if let Some(key) = std::env::var_os("ANTHROPIC_API_KEY") {
        cmd.env("ANTHROPIC_API_KEY", key);
    }
    if let Some(dir) = config {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    Ok(cmd)
}

/// Anthropic lets each user sign in to the unmodified Claude Code binary with their own
/// subscription or API key; apps may not offer Claude login, handle its credentials or route
/// one account for others (code.claude.com/docs/en/legal-and-compliance, checked
/// 2026-12-21). SiFlux only launches the user's installed binary, so both own sign-ins
/// qualify. Environment tokens are refused because SiFlux never forwards them.
fn sign_in(status: &[u8]) -> Result<()> {
    let status: Value =
        serde_json::from_slice(status).map_err(|_| "Cannot read the Claude Code sign-in status.")?;
    match (status["loggedIn"].as_bool(), status["authMethod"].as_str()) {
        (Some(true), Some("api_key" | "claude.ai")) => Ok(()),
        (Some(true), Some("oauth_token")) => Err(TOKEN.into()),
        (Some(false), _) | (_, Some("none")) => Err("Claude Code is signed out. Run `claude auth login` \
            in a terminal or set ANTHROPIC_API_KEY before starting SiFlux."
            .into()),
        (_, method) => Err(format!(
            "Unsupported Claude Code sign-in ({}). Sign in with `claude auth login` or an API key.",
            method.and_then(shown).unwrap_or("unknown")
        )
        .into()),
    }
}

/// No tools, settings, extensions or saved session, for every run.
fn restrict(cmd: &mut Command) {
    cmd.args(["-p", "--output-format", "stream-json", "--verbose"])
        .args(["--tools", "", "--strict-mcp-config", "--restricted", "--safe-mode", "--disable-slash-commands"])
        .args(["--no-session-persistence", "--permission-mode", "dontAsk", "--permission-prompts", "none"]);
}

pub(super) fn configure(cmd: &mut Command, model: Option<&str>, effort: Option<&str>, calculate: bool) {
    restrict(cmd);
    cmd.arg("--include-partial-messages").args(["--json-schema", &api::reply(calculate).to_string()]).args([
        "--max-turns",
        "4",
        "--system-prompt",
        SYSTEM,
    ]);
    // Models come from the fixed list or `Model::reported`, efforts from the fixed list.
    if let Some(model) = model {
        cmd.args(["--model", model]);
    }
    if let Some(effort) = effort {
        cmd.args(["--effort", effort]);
    }
}

/// Models the installed client offers. It answers its own handshake, so no prompt is sent.
/// The answer also describes the account; only the model list is kept.
pub fn models(stop: &AtomicBool) -> Result<Vec<Model>> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}.").into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        restrict(&mut cmd);
        cmd.args(["--input-format", "stream-json"]);
        let hello =
            "{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n";
        let done = sandbox::supervise(&mut cmd, NAME, Some(hello), stop, Duration::from_secs(20), |out, _| {
            read_models(out)
        })?;
        parse_models(&serde_json::from_slice(&done.output?)?)
    })
}

/// Account usage and rate limits via Claude Code's own `stream-json` control protocol.
/// Sends no prompt and never reads credential files.
pub fn usage(stop: &AtomicBool) -> Result<String> {
    if !installed() {
        return Err(format!("{NAME} was not found at {LOCATION}.").into());
    }
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        restrict(&mut cmd);
        cmd.args(["--input-format", "stream-json"]);
        let requests = concat!(
            "{\"type\":\"control_request\",\"request_id\":\"init\",\"request\":{\"subtype\":\"initialize\"}}\n",
            "{\"type\":\"control_request\",\"request_id\":\"usage\",\"request\":{\"subtype\":\"get_usage\"}}\n",
        );
        let done = sandbox::supervise(&mut cmd, NAME, Some(requests), stop, Duration::from_secs(20), |out, _| {
            read_usage(out)
        })?;
        Ok(String::from_utf8(done.output?)?)
    })
}

fn read_usage(output: impl Read) -> io::Result<Vec<u8>> {
    let mut payload = None;
    events(output, NAME, |mut event| {
        let answer = &mut event["response"];
        if answer["request_id"] != "usage" {
            return Ok(true);
        }
        if answer["subtype"] == "error" {
            let msg = answer["error"].as_str().and_then(shown).unwrap_or("Claude Code could not read usage.");
            return Err(io::Error::other(msg.to_owned()));
        }
        payload = Some(answer["response"].take());
        Ok(false)
    })?;
    serde_json::to_vec(&payload.ok_or_else(|| io::Error::other("Claude Code returned no usage data."))?)
        .map_err(Into::into)
}

fn read_models(output: impl Read) -> io::Result<Vec<u8>> {
    let mut list = None;
    events(output, NAME, |mut event| {
        let answer = &mut event["response"];
        if answer["request_id"] != "models" {
            return Ok(true);
        }
        list = Some(answer["response"]["models"].take());
        Ok(false)
    })?;
    serde_json::to_vec(&list.ok_or_else(|| io::Error::other("Claude Code could not list models."))?)
        .map_err(Into::into)
}

fn parse_models(list: &Value) -> Result<Vec<Model>> {
    let mut models = Vec::new();
    let mut default = None;
    let resolved = |entry: &Value| entry["resolvedModel"].as_str().map(str::to_owned);
    let usual = list.as_array().into_iter().flatten().find(|e| e["value"] == "default").and_then(resolved);
    for entry in list.as_array().into_iter().flatten() {
        let efforts = entry["supportedEffortLevels"].as_array().into_iter().flatten();
        let efforts = efforts.filter_map(|e| Some(e.as_str()?.to_owned())).collect();
        let id = entry["value"].as_str().unwrap_or_default();
        // Aliases may be shown without a version, so prefer the model they stand for.
        let exact = entry["resolvedModel"].as_str().and_then(Provider::claude_name);
        let label = exact.as_deref().or(entry["displayName"].as_str());
        let Some(mut model) = Model::reported(id, label, efforts) else { continue };
        if id == "default" {
            default = usual.clone().map(|id| {
                (model.id, model.preferred) = (id, true);
                model
            });
        } else {
            model.preferred =
                usual.is_some() && usual == resolved(entry) && models.iter().all(|m: &Model| !m.preferred);
            models.push(model);
        }
    }
    if models.is_empty() {
        return Err("Claude Code reported no models.".into());
    }
    if models.iter().all(|m| !m.preferred) {
        models.insert(0, default.unwrap_or_else(|| Model::unnamed_default(DEFAULT)));
    }
    // With nonessential traffic off the client lists only its aliases, but still accepts full names.
    for id in MODELS.iter().filter(|id| id.starts_with("claude-")) {
        if models.iter().all(|m| m.id != **id) {
            models.push(Model::from(*id).with_efforts(EFFORTS));
        }
    }
    Ok(models)
}

/// Only the final result's structured output may supply a reply.
pub(super) fn read_turn(output: impl Read, report: Report<'_>) -> io::Result<Vec<u8>> {
    let mut result = None;
    let mut structured_block: Option<u64> = None;
    let mut stream = SummaryStream::new();
    let mut saw_stream_event = false;
    let mut saw_thinking_delta = false;
    let mut writing_changes = false;
    events_bounded(output, NAME, STREAM, |event| {
        match event["type"].as_str() {
            Some("system") if event["subtype"] == "init" => report(Progress::Stage("Session started")),
            Some("system") if event["subtype"] == "api_retry" => {
                structured_block = None;
                stream.reset();
                saw_stream_event = false;
                saw_thinking_delta = false;
                writing_changes = false;
                report(Progress::ResetStream);
                report(Progress::Stage("Retrying"));
            }
            Some("stream_event") => {
                saw_stream_event = true;
                let inner = &event["event"];
                match inner["type"].as_str() {
                    Some("message_start") => {
                        structured_block = None;
                        saw_thinking_delta = false;
                    }
                    Some("content_block_start") => match inner["content_block"]["type"].as_str() {
                        Some("thinking" | "redacted_thinking") => report(Progress::Stage("Thinking")),
                        Some("tool_use") if inner["content_block"]["name"] == "StructuredOutput" => {
                            structured_block = inner["index"].as_u64();
                            stream.reset();
                            writing_changes = false;
                            report(Progress::ResetReply);
                            report(Progress::Stage("Writing reply"));
                        }
                        _ => {}
                    },
                    Some("content_block_delta") => match inner["delta"]["type"].as_str() {
                        Some("thinking_delta") => {
                            if let Some(text) = inner["delta"]["thinking"].as_str().filter(|t| !t.is_empty()) {
                                saw_thinking_delta = true;
                                report(Progress::Stage("Thinking"));
                                report(Progress::Thinking(text));
                            }
                        }
                        Some("input_json_delta")
                            if structured_block.is_some() && inner["index"].as_u64() == structured_block =>
                        {
                            if let Some(partial) =
                                inner["delta"]["partial_json"].as_str().filter(|t| !t.is_empty())
                            {
                                stream.push(partial, |reply| report(Progress::Reply(reply)));
                                if !writing_changes && stream.writing_changes() {
                                    writing_changes = true;
                                    report(Progress::Stage("Writing changes"));
                                }
                            }
                        }
                        _ => {}
                    },
                    Some("content_block_stop") if inner["index"].as_u64() == structured_block => {
                        structured_block = None;
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                for block in event["message"]["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("thinking") => {
                            if !saw_stream_event {
                                report(Progress::Stage("Thinking"));
                            }
                            if !saw_thinking_delta
                                && let Some(text) = block["thinking"].as_str().filter(|t| !t.is_empty())
                            {
                                report(Progress::Thinking(text));
                            }
                        }
                        Some("tool_use") => report(Progress::Stage("Reply received")),
                        _ if !saw_stream_event => report(Progress::Stage("Writing reply")),
                        _ => {}
                    }
                }
            }
            Some("result") => {
                result = Some(event);
                return Ok(false);
            }
            _ => {}
        }
        Ok(true)
    })?;
    let result = result.ok_or_else(|| invalid(NAME))?;
    if result["is_error"] != false {
        let message = match result["api_error"].as_str() {
            Some("no_credential" | "authentication_failed") => {
                "Claude Code is signed out. Run `claude auth login --console` in a terminal.".to_owned()
            }
            _ => match result["result"].as_str().and_then(shown) {
                Some(text) => format!("Claude Code: {text}"),
                None => "Claude Code failed. Check its sign-in and model access in a terminal.".to_owned(),
            },
        };
        return Err(io::Error::other(message));
    }
    match result.get("structured_output") {
        Some(reply) if reply.is_object() => serde_json::to_vec(reply).map_err(Into::into),
        _ => Err(io::Error::other(
            "Claude Code ended without a structured reply. The model may have declined or hit the turn limit.",
        )),
    }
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
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        report(Progress::Stage("Checking Claude Code sign-in"));
        let mut status = command(work)?;
        status.args(["auth", "status", "--json"]);
        let done = sandbox::supervise(&mut status, NAME, Some(""), stop, Duration::from_secs(15), |out, _| {
            sandbox::bounded(out, 65536)
        })?;
        sign_in(&done.output?)?;
        let mut cmd = command(work)?;
        configure(&mut cmd, model, effort, calculate);
        report(Progress::Stage("Starting Claude Code"));
        let done = sandbox::supervise(&mut cmd, NAME, Some(prompt), stop, TURN, |out, _| read_turn(out, report))?;
        reply(done, NAME)
    })
}

#[cfg(test)]
mod tests {
    use super::{super::stages, *};
    use std::sync::Mutex;

    #[test]
    fn claude_code_accepts_only_the_users_own_sign_in() {
        assert!(sign_in(br#"{"loggedIn":true,"authMethod":"api_key"}"#).is_ok());
        assert!(sign_in(br#"{"loggedIn":true,"authMethod":"claude.ai","email":"private"}"#).is_ok());
        for (status, expected) in [
            (r#"{"loggedIn":true,"authMethod":"oauth_token","email":"private"}"#, "token"),
            (r#"{"loggedIn":false,"authMethod":"none"}"#, "signed out"),
            (r#"{"loggedIn":true,"authMethod":"future"}"#, "Unsupported Claude Code sign-in (future)"),
            (r#"{"loggedIn":true}"#, "(unknown)"),
            ("not json", "Cannot read"),
        ] {
            let message = sign_in(status.as_bytes()).unwrap_err().to_string();
            assert!(message.contains(expected) && !message.contains("private"), "{message}");
        }
    }

    #[test]
    fn claude_code_runs_without_tools_settings_or_sessions() {
        let mut cmd = Command::new("/bin/false");
        configure(&mut cmd, Some("opus"), Some("high"), true);
        let args = cmd.get_args().map(|a| a.to_str().unwrap()).collect::<Vec<_>>();
        for pair in [["--tools", ""], ["--model", "opus"], ["--effort", "high"], ["--permission-mode", "dontAsk"]]
        {
            assert!(args.windows(2).any(|w| w == pair), "{pair:?}");
        }
        for flag in [
            "--include-partial-messages",
            "--strict-mcp-config",
            "--restricted",
            "--safe-mode",
            "--no-session-persistence",
            "-p",
        ] {
            assert!(args.contains(&flag), "{flag}");
        }
        let schema = args[args.iter().position(|a| *a == "--json-schema").unwrap() + 1];
        let _: Value = serde_json::from_str(schema).unwrap();
        let mut cmd = Command::new("/bin/false");
        configure(&mut cmd, None, None, false);
        assert!(!cmd.get_args().any(|a| a == "--model" || a == "--effort"));
    }

    #[test]
    fn claude_code_reply_comes_only_from_structured_output() {
        let stream = r#"{"type":"system","subtype":"init","tools":["StructuredOutput"]}
{"type":"assistant","message":{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"Checking pins"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","name":"StructuredOutput","input":{"summary":"µ"}}]}}
{"type":"result","subtype":"success","is_error":false,"result":"ignored","structured_output":{"summary":"µ"}}
"#;
        let (reply, seen) = stages(|report| read_turn(stream.as_bytes(), report));
        assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
        assert_eq!(seen, ["Session started", "Thinking", "Writing reply", "Reply received"]);
        let missing = stream.replace(r#","structured_output":{"summary":"µ"}"#, "");
        let error = read_turn(missing.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(error.contains("without a structured reply"));
        let signed_out =
            r#"{"type":"result","is_error":true,"api_error":"no_credential","result":"Not logged in"}"#;
        assert!(read_turn(signed_out.as_bytes(), &|_| {}).unwrap_err().to_string().contains("signed out"));
        let private = r#"{"type":"result","is_error":true,"result":"denied for /home/me/key"}"#;
        let error = read_turn(private.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(!error.contains("/home/") && error.contains("failed"));
        let limit = r#"{"type":"result","is_error":true,"result":"Rate limited"}"#;
        assert_eq!(read_turn(limit.as_bytes(), &|_| {}).unwrap_err().to_string(), "Claude Code: Rate limited");
        for bad in ["", "{\"type\":\"system\"}\n", "not json\n"] {
            assert!(read_turn(bad.as_bytes(), &|_| {}).is_err());
        }
        let flood = format!("{}\n", " ".repeat(STREAM as usize + 1));
        assert!(read_turn(flood.as_bytes(), &|_| {}).unwrap_err().to_string().contains("16 MiB"));
    }

    #[test]
    fn claude_code_streams_partial_thinking_and_structured_summary() {
        let stream = concat!(
            r#"{"type":"system","subtype":"init"}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Checking "}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"pins"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"summary\":\"All "}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"good!\"}"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_stop","index":1}}"#,
            "\n",
            r#"{"type":"result","subtype":"success","is_error":false,"structured_output":{"summary":"All good!"}}"#,
            "\n",
        );
        let thinking = Mutex::new(String::new());
        let reply = Mutex::new(String::new());
        let out = read_turn(stream.as_bytes(), &|event| match event {
            Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
            Progress::Reply(r) => reply.lock().unwrap().push_str(r),
            Progress::ResetReply => reply.lock().unwrap().clear(),
            _ => {}
        })
        .unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), r#"{"summary":"All good!"}"#);
        assert_eq!(thinking.into_inner().unwrap(), "Checking pins");
        assert_eq!(reply.into_inner().unwrap(), "All good!");

        // api_retry resets prior partial thinking and reply so retried output never concatenates.
        let retried = concat!(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"stale"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"summary\":\"stale"}}}"#,
            "\n",
            r#"{"type":"system","subtype":"api_retry"}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"fresh"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"StructuredOutput"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"summary\":\"ok\"}"}}}"#,
            "\n",
            r#"{"type":"result","subtype":"success","is_error":false,"structured_output":{"summary":"ok"}}"#,
            "\n",
        );
        let thinking = Mutex::new(String::new());
        let reply = Mutex::new(String::new());
        read_turn(retried.as_bytes(), &|event| match event {
            Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
            Progress::Reply(r) => reply.lock().unwrap().push_str(r),
            Progress::ResetReply => reply.lock().unwrap().clear(),
            Progress::ResetStream => {
                thinking.lock().unwrap().clear();
                reply.lock().unwrap().clear();
            }
            _ => {}
        })
        .unwrap();
        assert_eq!(thinking.into_inner().unwrap(), "fresh");
        assert_eq!(reply.into_inner().unwrap(), "ok");
    }

    #[test]
    fn claude_code_lists_its_models_without_a_prompt() {
        let stream = concat!(
            r#"{"type":"system","subtype":"notice"}"#,
            "\n",
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"models","response":{"account":{"email":"private"},"models":[{"value":"default","displayName":"Default (recommended)","supportedEffortLevels":["low","max"]},{"value":"opus","resolvedModel":"claude-opus-9-1","displayName":"Opus","supportedEffortLevels":["low"]},{"value":"claude-old","displayName":"Old\u0007"},{"value":"--bad"}]}}}"#,
            "\n",
        );
        let list = read_models(stream.as_bytes()).unwrap();
        assert!(!String::from_utf8_lossy(&list).contains("private"));
        let models = parse_models(&serde_json::from_slice(&list).unwrap()).unwrap();
        let shown = models.iter().map(|m| (m.id.as_str(), m.display())).collect::<Vec<_>>();
        assert_eq!(
            shown,
            [
                (DEFAULT, "Default".into()),
                ("opus", "Opus 9.1".into()),
                ("claude-old", "claude-old".into()),
                ("claude-opus-5-5", "Opus 5.5".into()),
                ("claude-sonnet-5-5", "Sonnet 5.5".into())
            ]
        );
        assert_eq!(models.iter().filter(|m| m.preferred).count(), 1);
        assert_eq!(
            models.iter().map(Model::default_level).collect::<Vec<_>>()[..4],
            [None, Some("low"), None, Some("medium")]
        );
        // The model behind the default is preselected, listed or not.
        let named = |default: &str| {
            let list = serde_json::json!([
                {"value":"default","resolvedModel":default,"supportedEffortLevels":["low","high"]},
                {"value":"sonnet","resolvedModel":"claude-sonnet-9","supportedEffortLevels":["max"]},
                {"value":"opus","resolvedModel":"claude-opus-9-1","supportedEffortLevels":["low"]}
            ]);
            let models = parse_models(&list).unwrap();
            assert!(models.iter().all(|m| m.display() != "Default"));
            let mut preferred = models.into_iter().filter(|m| m.preferred);
            let model = preferred.next().unwrap();
            assert!(preferred.next().is_none());
            (model.id.clone(), model.display(), model.default_level())
        };
        assert_eq!(named("claude-opus-9-1"), ("opus".into(), "Opus 9.1".into(), Some("low")));
        assert_eq!(named("claude-fable-9"), ("claude-fable-9".into(), "Fable 9".into(), Some("high")));
        for bad in ["", "{\"type\":\"system\"}\n", "nope\n"] {
            assert!(read_models(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(parse_models(&Value::Null).is_err());
    }

    #[test]
    fn claude_code_reads_usage_from_control_response() {
        let stream = concat!(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"init","response":{}}}"#,
            "\n",
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"usage","response":{"subscription_type":"pro","rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":45,"resets_at":"2026-12-25T17:50:00+00:00"}}}}}"#,
            "\n",
        );
        let raw = read_usage(stream.as_bytes()).unwrap();
        let data: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(data["subscription_type"], "pro");
        assert_eq!(data["rate_limits"]["five_hour"]["utilization"], 45);
        let err_stream = r#"{"type":"control_response","response":{"subtype":"error","request_id":"usage","error":"Not logged in"}}"#;
        assert!(read_usage(err_stream.as_bytes()).unwrap_err().to_string().contains("Not logged in"));
        assert!(read_usage("".as_bytes()).is_err());
    }

    #[test]
    #[ignore = "account: Claude Code, no prompt"]
    fn live_claude_code_model_list() {
        let models = models(&AtomicBool::default()).unwrap();
        eprintln!("{models:#?}");
        assert!(models.len() > 1);
    }

    #[test]
    #[ignore = "account: one small Claude Code prompt"]
    fn live_claude_code_returns_a_schema_reply() {
        let stop = AtomicBool::default();
        let (seen, result) = {
            let seen = Mutex::new(Vec::new());
            let result = request("Say hello in summary. Make no edits.", None, None, false, &stop, &|event| {
                if let Progress::Stage(text) | Progress::Commentary(text) = event {
                    seen.lock().unwrap().push(text.to_owned());
                }
            });
            (seen.into_inner().unwrap(), result.map_err(|e| e.to_string()))
        };
        eprintln!("stages {seen:?} result {result:?}");
        assert!(serde_json::from_str::<Value>(&result.unwrap()).unwrap()["summary"].is_string());
    }
}
