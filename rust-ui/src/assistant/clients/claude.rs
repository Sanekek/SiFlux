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

fn candidates() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        vec![PathBuf::from(LOCATION)]
    }
    #[cfg(target_os = "macos")]
    {
        let mut paths = Vec::new();
        if let Some(home) = std::env::var_os("HOME") {
            paths.push(PathBuf::from(home).join(".local/bin/claude"));
        }
        paths.push(PathBuf::from("/opt/homebrew/bin/claude"));
        paths.push(PathBuf::from("/usr/local/bin/claude"));
        paths
    }
    #[cfg(windows)]
    {
        let mut paths = Vec::new();
        if let Some(home) = std::env::var_os("USERPROFILE") {
            paths.push(PathBuf::from(home).join(r".local\bin\claude.exe"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            paths.push(PathBuf::from(local).join(r"Programs\claude\claude.exe"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            paths.push(PathBuf::from(pf).join(r"Claude\claude.exe"));
        }
        paths
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Vec::new()
    }
}

fn locate() -> Option<PathBuf> {
    candidates().into_iter().find(|path| sandbox::trusted(path))
}

pub fn installed() -> bool {
    locate().is_some()
}

/// Claude Code may write only its own state: `~/.claude`, `~/.claude.json` and an
/// account directory the user chose with CLAUDE_CONFIG_DIR.
pub(super) fn command(work: &Path) -> Result<Command> {
    let binary = locate().ok_or("Claude Code was not found. Install the official Claude Code CLI.")?;
    let config = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| Path::new(d).is_absolute());
    let mut files = sandbox::Confinement::new(work)?.home(&[".claude", ".claude.json"])?;
    files.write.extend(config.iter().map(PathBuf::from));
    let mut cmd = sandbox::confined(&binary, work, &files)?;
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
        return Err(format!("{NAME} was not found. Install the official {NAME} CLI.").into());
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
        return Err(format!("{NAME} was not found. Install the official {NAME} CLI.").into());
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
mod tests;
