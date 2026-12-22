//! Separately installed command-line agents besides Codex. SiFlux only runs
//! the distribution package binary and never signs in for it. Client tools are
//! disabled, except that Antigravity edits a private copy of the project. Replies are validated by the shared review like any other.
use crate::{
    Result,
    client::{self, Finished},
    provider::{Model, Progress, Provider, Report},
};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

/// Request bound for both clients, including retries inside the client.
const TURN: Duration = Duration::from_secs(600);
/// Event stream bound. Replies themselves are limited to 256 KiB.
const EVENTS: u64 = 4 * 1024 * 1024;
const REPLY: usize = 256 * 1024;

/// A short client message that is safe to show, or nothing.
fn shown(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()
        && text.len() <= 300
        && !text.chars().any(char::is_control)
        && !crate::agent::sensitive(text))
    .then_some(text)
}

fn invalid(name: &str) -> io::Error {
    io::Error::other(format!("Incomplete or invalid {name} event stream. Check the client version and sign-in."))
}

/// One JSON event per line, bounded overall.
fn events(output: impl Read, name: &str, mut each: impl FnMut(Value) -> io::Result<bool>) -> io::Result<()> {
    let mut stream = BufReader::new(output.take(EVENTS + 1));
    let mut line = Vec::new();
    loop {
        line.clear();
        if stream.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if stream.get_ref().limit() == 0 {
            return Err(io::Error::other(format!("{name} events exceeded 4 MiB. Ask for a smaller change.")));
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let event = serde_json::from_slice(&line).map_err(|_| invalid(name))?;
        if !each(event)? {
            return Ok(());
        }
    }
}

fn check_version(cmd: &mut Command, name: &str, minimum: [u64; 3], stop: &AtomicBool) -> Result<()> {
    let done =
        client::supervise(cmd.arg("--version"), name, Some(""), stop, Duration::from_secs(10), |out, _| {
            client::bounded(out, 4096)
        })?;
    let version = String::from_utf8(done.output?)?;
    if !done.success || !client::version_at_least(&version, minimum) {
        let [a, b, c] = minimum;
        return Err(format!("SiFlux requires {name} {a}.{b}.{c} or newer from the distribution package.").into());
    }
    Ok(())
}

fn reply(done: Finished, name: &str) -> Result<String> {
    let bytes = done.output?;
    if !done.success {
        return Err(
            format!("{name} failed. Check its sign-in, connectivity and model access in a terminal.").into()
        );
    }
    done.input?;
    if bytes.len() > REPLY {
        return Err(format!("{name} reply exceeded 256 KiB. Ask for a smaller change.").into());
    }
    Ok(String::from_utf8(bytes)?)
}

pub mod antigravity;

pub mod claude {
    use super::*;

    pub const LOCATION: &str = "/usr/lib/claude-code/claude";
    /// Used until the installed client has listed its models.
    pub const MODELS: &[&str] =
        &["Claude Code default", "opus", "sonnet", "haiku", "fable", "claude-opus-5-5", "claude-sonnet-5-5"];
    pub const EFFORTS: &[&str] = &["Default", "low", "medium", "high", "xhigh", "max"];
    /// Oldest release whose restriction flags were checked against its help.
    const MINIMUM: [u64; 3] = [2, 1, 353];
    const NAME: &str = "Claude Code";
    const SYSTEM: &str = "You answer inside the SiFlux embedded development app. Follow the user message \
        exactly and return your answer only through the structured output.";
    const TOKEN: &str = "Claude Code is using a sign-in token from its environment. SiFlux does not pass \
        tokens on. Run `claude auth login` in a terminal to sign in through Anthropic, or set \
        ANTHROPIC_API_KEY before starting SiFlux.";

    pub fn installed() -> bool {
        client::trusted(LOCATION)
    }

    /// Claude Code may write only its own state: `~/.claude`, `~/.claude.json` and an
    /// account directory the user chose with CLAUDE_CONFIG_DIR.
    pub(super) fn command(work: &Path) -> Result<Command> {
        let config = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| Path::new(d).is_absolute());
        let mut files = client::Confinement::new(work)?.home(&[".claude", ".claude.json"])?;
        files.write.extend(config.iter().map(PathBuf::from));
        let mut cmd = client::confined(LOCATION, work, &files)?;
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
    pub(super) fn sign_in(status: &[u8]) -> Result<()> {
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
            .args([
                "--tools",
                "",
                "--strict-mcp-config",
                "--restricted",
                "--safe-mode",
                "--disable-slash-commands",
            ])
            .args(["--no-session-persistence", "--permission-mode", "dontAsk", "--permission-prompts", "none"]);
    }

    pub(super) fn configure(cmd: &mut Command, model: Option<&str>, effort: Option<&str>) {
        restrict(cmd);
        cmd.args(["--json-schema", include_str!("reply.json")]).args([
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
        client::workspace(|work| {
            check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
            let mut cmd = command(work)?;
            restrict(&mut cmd);
            cmd.args(["--input-format", "stream-json"]);
            let hello = "{\"type\":\"control_request\",\"request_id\":\"models\",\"request\":{\"subtype\":\"initialize\"}}\n";
            let done = client::supervise(&mut cmd, NAME, Some(hello), stop, Duration::from_secs(20), |out, _| {
                read_models(out)
            })?;
            parse_models(&serde_json::from_slice(&done.output?)?)
        })
    }

    pub(super) fn read_models(output: impl Read) -> io::Result<Vec<u8>> {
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

    pub(super) fn parse_models(list: &Value) -> Result<Vec<Model>> {
        let mut models = Vec::new();
        let mut default = Model::from(MODELS[0]);
        for entry in list.as_array().into_iter().flatten() {
            let efforts = entry["supportedEffortLevels"].as_array().into_iter().flatten();
            let efforts = efforts.filter_map(|e| Some(e.as_str()?.to_owned())).collect();
            let id = entry["value"].as_str().unwrap_or_default();
            // Aliases may be shown without a version, so prefer the model they stand for.
            let exact = entry["resolvedModel"].as_str().and_then(Provider::claude_name);
            let label = exact.as_deref().or(entry["displayName"].as_str());
            let Some(model) = Model::reported(id, label, efforts) else { continue };
            if id == "default" {
                default = model.as_default(MODELS[0]);
            } else {
                models.push(model);
            }
        }
        if models.is_empty() {
            return Err("Claude Code reported no models.".into());
        }
        models.insert(0, default);
        // With nonessential traffic off the client lists only its aliases, but still accepts full names.
        for id in MODELS.iter().filter(|id| id.starts_with("claude-")) {
            if models.iter().all(|m| m.id != **id) {
                models.push(Model::from(*id));
            }
        }
        Ok(models)
    }

    /// Only the final result's structured output may supply a reply.
    pub(super) fn read_turn(output: impl Read, report: Report<'_>) -> io::Result<Vec<u8>> {
        let mut result = None;
        events(output, NAME, |event| {
            match event["type"].as_str() {
                Some("system") if event["subtype"] == "init" => report(Progress::Stage("Session started")),
                Some("system") if event["subtype"] == "api_retry" => report(Progress::Stage("Retrying")),
                Some("assistant") => {
                    for block in event["message"]["content"].as_array().into_iter().flatten() {
                        report(Progress::Stage(match block["type"].as_str() {
                            Some("thinking") => "Thinking",
                            Some("tool_use") => "Reply received",
                            _ => "Writing reply",
                        }));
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
        stop: &AtomicBool,
        report: Report<'_>,
    ) -> Result<String> {
        if !installed() {
            return Err(format!("{NAME} was not found at {LOCATION}. Install the distribution package.").into());
        }
        client::workspace(|work| {
            check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
            report(Progress::Stage("Checking Claude Code sign-in"));
            let mut status = command(work)?;
            status.args(["auth", "status", "--json"]);
            let done = client::supervise(&mut status, NAME, Some(""), stop, Duration::from_secs(15), |out, _| {
                client::bounded(out, 65536)
            })?;
            sign_in(&done.output?)?;
            let mut cmd = command(work)?;
            configure(&mut cmd, model, effort);
            report(Progress::Stage("Starting Claude Code"));
            let done =
                client::supervise(&mut cmd, NAME, Some(prompt), stop, TURN, |out, _| read_turn(out, report))?;
            reply(done, NAME)
        })
    }
}

pub mod opencode {
    use super::*;

    pub const LOCATION: &str = "/usr/lib/opencode/opencode";
    const MINIMUM: [u64; 3] = [2, 6, 4];
    const NAME: &str = "OpenCode";
    const MODELS: usize = 500;
    /// A primary agent that may only read, search and list its working directory, and no
    /// language servers. OpenCode applies the last matching rule, so shell, edits, web access,
    /// subagents and every other tool stay denied. Free models serve only OpenCode agent use
    /// and refuse an agent without any tool (opencode.ai/docs/zen, checked 2026-12-21).
    pub(super) const CONFIG: &str = r#"{"lsp":false,"agent":{"siflux":{"mode":"primary","description":"SiFlux reply from a read-only project copy","permission":{"*":"deny","read":"allow","glob":"allow","grep":"allow","list":"allow","external_directory":"deny"}}}}"#;
    /// OpenCode's own data, cache and state directories under HOME.
    const DATA: [&str; 3] = [".local/share/opencode", ".cache/opencode", ".local/state/opencode"];

    pub fn installed() -> bool {
        client::trusted(LOCATION)
    }

    /// Runs in `work/project`, the only directory its tools may read. Landlock also limits the
    /// process itself to system files, its own configuration and data, and `work`.
    fn command(work: &Path) -> Result<Command> {
        let project = work.join("project");
        match fs::create_dir(&project) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?);
        for dir in DATA {
            fs::create_dir_all(home.join(dir))?;
        }
        let mut files = client::Confinement::new(work)?.home(&DATA)?;
        files.read.push(home.join(".config/opencode"));
        let mut cmd = client::confined(LOCATION, &project, &files)?;
        cmd.env("OPENCODE_DISABLE_AUTOUPDATE", "1")
            .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
            .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
            .env("OPENCODE_CONFIG_CONTENT", CONFIG);
        Ok(cmd)
    }

    fn usable(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        name.len() <= 200
            && name.split_once('/').is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty())
            && !name.starts_with('-')
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._:@+-".contains(&c))
            // Routing through another agent's subscription sign-in is not allowed.
            && !lower.starts_with("claude-code/")
            && !lower.contains("embed")
    }

    pub(super) fn parse_models(text: &str) -> Vec<String> {
        let mut names = text.lines().map(str::trim).filter(|n| usable(n)).map(str::to_owned).collect::<Vec<_>>();
        names.sort();
        names.dedup();
        names.truncate(MODELS);
        names
    }

    pub fn models(stop: &AtomicBool) -> Result<Vec<String>> {
        if !installed() {
            return Err(format!("{NAME} was not found at {LOCATION}.").into());
        }
        client::workspace(|work| {
            check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
            let mut cmd = command(work)?;
            cmd.args(["models", "--standalone"]);
            let done = client::supervise(&mut cmd, NAME, Some(""), stop, Duration::from_secs(30), |out, _| {
                client::bounded(out, 262144)
            })?;
            let text = String::from_utf8_lossy(&done.output?).into_owned();
            if !done.success {
                return Err(format!("{NAME} could not list models.").into());
            }
            Ok(parse_models(&text))
        })
    }

    /// Names that are safe to create in the private copy.
    pub(super) fn plain(name: &str) -> bool {
        (1..=128).contains(&name.len())
            && !name.starts_with('.')
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    }

    /// Copies exactly the files the prompt already shares, so the read-only tools see nothing
    /// more. Unusual names stay in the prompt only.
    pub(super) fn mirror(prompt: &str, project: &Path) -> Result<()> {
        let data: Value =
            prompt.lines().last().and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
        for (name, text) in data["project"]["files"].as_object().into_iter().flatten() {
            if let Some(text) = text.as_str().filter(|_| plain(name)) {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(project.join(name))?
                    .write_all(text.as_bytes())?;
            }
        }
        Ok(())
    }

    /// The client has no schema option, so the prompt carries the schema.
    pub(super) fn instructions(prompt: &str) -> String {
        format!(
            "{prompt}\n\nAny project files above are also in the current directory, read-only. Return only one JSON object, with no other text, that matches this JSON Schema:\n{}",
            include_str!("reply.json")
        )
    }

    /// Collects text of the last assistant message. The run must finish with `stop`.
    pub(super) fn read_run(output: impl Read, report: Report<'_>) -> io::Result<Vec<u8>> {
        let mut text = String::new();
        let mut message = String::new();
        let mut finish = None;
        events(output, NAME, |event| {
            let part = &event["part"];
            match event["type"].as_str() {
                Some("step_start") => report(Progress::Stage("Waiting for OpenCode")),
                Some("reasoning") => report(Progress::Stage("Thinking")),
                Some("retry") => report(Progress::Stage("Retrying")),
                Some("tool_use") => report(Progress::Stage("Tool request denied")),
                Some("text") => {
                    let (Some(id), Some(chunk)) = (part["messageID"].as_str(), part["text"].as_str()) else {
                        return Err(invalid(NAME));
                    };
                    if id != message {
                        message = id.to_owned();
                        text.clear();
                    }
                    if text.len() + chunk.len() > REPLY {
                        return Err(io::Error::other(
                            "OpenCode reply exceeded 256 KiB. Ask for a smaller change.",
                        ));
                    }
                    text.push_str(chunk);
                    report(Progress::Stage("Writing reply"));
                }
                Some("step_finish") => finish = part["reason"].as_str().map(str::to_owned),
                // Never retried: the free tier's own limit is the provider's decision.
                Some("error") if event["error"]["type"] == "provider.free-limit" => {
                    return Err(io::Error::other(
                        "OpenCode's free usage limit was reached. Wait and try again later, or choose a \
                         model from a provider connected in OpenCode, such as your local Ollama, or an \
                         OpenCode Go model.",
                    ));
                }
                Some("error") => {
                    let detail = event["error"]["message"].as_str().and_then(shown);
                    return Err(io::Error::other(match detail {
                        Some(detail) => format!("OpenCode: {detail}"),
                        None => "OpenCode reported an error. Check the model's provider in a terminal.".to_owned(),
                    }));
                }
                _ => {}
            }
            Ok(true)
        })?;
        match finish.as_deref() {
            Some("stop") if !text.trim().is_empty() => Ok(crate::llm::unwrap_reply(&text).as_bytes().to_vec()),
            Some("length") => Err(io::Error::other("OpenCode reply hit the model's output limit.")),
            Some("content-filter") => Err(io::Error::other("The model declined the request.")),
            _ => Err(invalid(NAME)),
        }
    }

    pub fn request(prompt: &str, model: &str, stop: &AtomicBool, report: Report<'_>) -> Result<String> {
        if !installed() {
            return Err(format!("{NAME} was not found at {LOCATION}. Install the distribution package.").into());
        }
        if !usable(model) {
            return Err("Choose an OpenCode model from the list.".into());
        }
        client::workspace(|work| {
            check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
            let mut cmd = command(work)?;
            mirror(prompt, &work.join("project"))?;
            cmd.args(["run", "--standalone", "--format", "json", "--archived", "--agent", "siflux", "-m", model]);
            report(Progress::Stage("Starting OpenCode"));
            let input = instructions(prompt);
            let done =
                client::supervise(&mut cmd, NAME, Some(&input), stop, TURN, |out, _| read_run(out, report))?;
            reply(done, NAME)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn stages(run: impl FnOnce(Report<'_>) -> io::Result<Vec<u8>>) -> (io::Result<String>, Vec<String>) {
        let seen = Mutex::new(Vec::new());
        let result = run(&|event| {
            let (Progress::Stage(text) | Progress::Commentary(text)) = event;
            seen.lock().unwrap().push(text.to_owned());
        });
        (result.map(|b| String::from_utf8(b).unwrap()), seen.into_inner().unwrap())
    }

    #[test]
    fn claude_code_accepts_only_the_users_own_sign_in() {
        assert!(claude::sign_in(br#"{"loggedIn":true,"authMethod":"api_key"}"#).is_ok());
        assert!(claude::sign_in(br#"{"loggedIn":true,"authMethod":"claude.ai","email":"private"}"#).is_ok());
        for (status, expected) in [
            (r#"{"loggedIn":true,"authMethod":"oauth_token","email":"private"}"#, "token"),
            (r#"{"loggedIn":false,"authMethod":"none"}"#, "signed out"),
            (r#"{"loggedIn":true,"authMethod":"future"}"#, "Unsupported Claude Code sign-in (future)"),
            (r#"{"loggedIn":true}"#, "(unknown)"),
            ("not json", "Cannot read"),
        ] {
            let message = claude::sign_in(status.as_bytes()).unwrap_err().to_string();
            assert!(message.contains(expected) && !message.contains("private"), "{message}");
        }
    }

    #[test]
    fn claude_code_runs_without_tools_settings_or_sessions() {
        let mut cmd = Command::new("/bin/false");
        claude::configure(&mut cmd, Some("opus"), Some("high"));
        let args = cmd.get_args().map(|a| a.to_str().unwrap()).collect::<Vec<_>>();
        for pair in [["--tools", ""], ["--model", "opus"], ["--effort", "high"], ["--permission-mode", "dontAsk"]]
        {
            assert!(args.windows(2).any(|w| w == pair), "{pair:?}");
        }
        for flag in ["--strict-mcp-config", "--restricted", "--safe-mode", "--no-session-persistence", "-p"] {
            assert!(args.contains(&flag), "{flag}");
        }
        let schema = args[args.iter().position(|a| *a == "--json-schema").unwrap() + 1];
        let _: Value = serde_json::from_str(schema).unwrap();
        let mut cmd = Command::new("/bin/false");
        claude::configure(&mut cmd, None, None);
        assert!(!cmd.get_args().any(|a| a == "--model" || a == "--effort"));
    }

    #[test]
    fn claude_code_reply_comes_only_from_structured_output() {
        let stream = r#"{"type":"system","subtype":"init","tools":["StructuredOutput"]}
{"type":"assistant","message":{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"Checking pins"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","name":"StructuredOutput","input":{"summary":"µ"}}]}}
{"type":"result","subtype":"success","is_error":false,"result":"ignored","structured_output":{"summary":"µ"}}
"#;
        let (reply, seen) = stages(|report| claude::read_turn(stream.as_bytes(), report));
        assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
        assert_eq!(seen, ["Session started", "Thinking", "Writing reply", "Reply received"]);
        let missing = stream.replace(r#","structured_output":{"summary":"µ"}"#, "");
        let error = claude::read_turn(missing.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(error.contains("without a structured reply"));
        let signed_out =
            r#"{"type":"result","is_error":true,"api_error":"no_credential","result":"Not logged in"}"#;
        assert!(claude::read_turn(signed_out.as_bytes(), &|_| {}).unwrap_err().to_string().contains("signed out"));
        let private = r#"{"type":"result","is_error":true,"result":"denied for /home/me/key"}"#;
        let error = claude::read_turn(private.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(!error.contains("/home/") && error.contains("failed"));
        let limit = r#"{"type":"result","is_error":true,"result":"Rate limited"}"#;
        assert_eq!(
            claude::read_turn(limit.as_bytes(), &|_| {}).unwrap_err().to_string(),
            "Claude Code: Rate limited"
        );
        for bad in ["", "{\"type\":\"system\"}\n", "not json\n"] {
            assert!(claude::read_turn(bad.as_bytes(), &|_| {}).is_err());
        }
        let flood = format!("{}\n", " ".repeat(EVENTS as usize + 1));
        assert!(claude::read_turn(flood.as_bytes(), &|_| {}).unwrap_err().to_string().contains("4 MiB"));
    }

    #[test]
    fn opencode_lists_plain_model_names() {
        let listed = "opencode/big-pickle\nollama/qwen3.5:9b\nclaude-code/opus\n-x/y\nbad name/x\nnoslash\n\
            openai/text-embedding-3\nopencode/big-pickle\n";
        assert_eq!(opencode::parse_models(listed), ["ollama/qwen3.5:9b", "opencode/big-pickle"]);
        assert!(opencode::instructions("Do it").starts_with("Do it\n\nAny project files above"));
        assert!(opencode::instructions("Do it").contains("Return only one JSON object"));
    }

    #[test]
    fn opencode_reply_is_the_last_message_after_a_clean_stop() {
        let stream = r#"{"type":"step_start","part":{"type":"step-start"}}
{"type":"text","part":{"messageID":"m1","type":"text","text":"draft"}}
{"type":"tool_use","part":{"type":"tool","tool":"bash","state":{"status":"error"}}}
{"type":"step_finish","part":{"reason":"tool-calls"}}
{"type":"step_start","part":{"type":"step-start"}}
{"type":"text","part":{"messageID":"m2","type":"text","text":"```json\n{\"summary\":"}}
{"type":"text","part":{"messageID":"m2","type":"text","text":"\"µ\"}\n```"}}
{"type":"step_finish","part":{"reason":"stop"}}
"#;
        let (reply, seen) = stages(|report| opencode::read_run(stream.as_bytes(), report));
        assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
        assert!(seen.contains(&"Tool request denied".to_owned()));
        let cut = stream.replace(r#""reason":"stop""#, r#""reason":"length""#);
        assert!(opencode::read_run(cut.as_bytes(), &|_| {}).unwrap_err().to_string().contains("output limit"));
        let unfinished = stream.lines().take(7).collect::<Vec<_>>().join("\n");
        assert!(opencode::read_run(unfinished.as_bytes(), &|_| {}).is_err());
        // Observed from OpenCode 2.6.4 when its free tier was exhausted.
        let limit = r#"{"type":"step_start","part":{}}
{"type":"error","error":{"type":"provider.free-limit","message":"Free usage limit reached. Connect a provider or subscribe to OpenCode Go to keep going, or switch models.","status":429}}
"#;
        let error = opencode::read_run(limit.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(error.contains("free usage limit was reached"), "{error}");
        let other = limit.replace("provider.free-limit", "provider.other");
        let error = opencode::read_run(other.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(error.starts_with("OpenCode: Free usage limit reached"));
        let private = r#"{"type":"error","error":{"message":"cannot read /home/me/.config"}}"#;
        let error = opencode::read_run(private.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(!error.contains("/home/"));
        let huge = format!(
            "{{\"type\":\"text\",\"part\":{{\"messageID\":\"m\",\"text\":\"{}\"}}}}\n",
            "a".repeat(REPLY + 1)
        );
        assert!(opencode::read_run(huge.as_bytes(), &|_| {}).unwrap_err().to_string().contains("256 KiB"));
    }

    #[test]
    fn claude_code_lists_its_models_without_a_prompt() {
        let stream = concat!(
            r#"{"type":"system","subtype":"notice"}"#,
            "\n",
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"models","response":{"account":{"email":"private"},"models":[{"value":"default","displayName":"Default (recommended)","supportedEffortLevels":["low","max"]},{"value":"opus","resolvedModel":"claude-opus-9-1","displayName":"Opus","supportedEffortLevels":["low"]},{"value":"claude-old","displayName":"Old\u0007"},{"value":"--bad"}]}}}"#,
            "\n",
        );
        let list = claude::read_models(stream.as_bytes()).unwrap();
        assert!(!String::from_utf8_lossy(&list).contains("private"));
        let models = claude::parse_models(&serde_json::from_slice(&list).unwrap()).unwrap();
        let shown = models.iter().map(|m| (m.id.as_str(), m.display())).collect::<Vec<_>>();
        assert_eq!(
            shown,
            [
                ("Claude Code default", "Default".into()),
                ("opus", "Opus 9.1".into()),
                ("claude-old", "claude-old".into()),
                ("claude-opus-5-5", "Opus 5.5".into()),
                ("claude-sonnet-5-5", "Sonnet 5.5".into())
            ]
        );
        assert!(models[0].accepts("max") && !models[1].accepts("max") && !models[2].accepts("low"));
        for bad in ["", "{\"type\":\"system\"}\n", "nope\n"] {
            assert!(claude::read_models(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(claude::parse_models(&Value::Null).is_err());
    }

    #[test]
    #[ignore = "asks the installed Claude Code for its model list, no prompt"]
    fn live_claude_code_model_list() {
        let models = claude::models(&AtomicBool::default()).unwrap();
        eprintln!("{models:#?}");
        assert!(models.len() > 1);
    }

    #[test]
    #[ignore = "sends one small prompt without project data through the signed-in Claude Code"]
    fn live_claude_code_returns_a_schema_reply() {
        let stop = AtomicBool::default();
        let (seen, result) = {
            let seen = Mutex::new(Vec::new());
            let result = claude::request("Say hello in summary. Make no edits.", None, None, &stop, &|event| {
                let (Progress::Stage(text) | Progress::Commentary(text)) = event;
                seen.lock().unwrap().push(text.to_owned());
            });
            (seen.into_inner().unwrap(), result.map_err(|e| e.to_string()))
        };
        eprintln!("stages {seen:?} result {result:?}");
        assert!(serde_json::from_str::<Value>(&result.unwrap()).unwrap()["summary"].is_string());
    }

    #[test]
    fn opencode_agent_may_only_read_its_directory() {
        let config: Value = serde_json::from_str(opencode::CONFIG).unwrap();
        let rules = config["agent"]["siflux"]["permission"].as_object().unwrap();
        assert_eq!(rules.len(), 6);
        // OpenCode applies the last matching rule, so the catch-all deny must come first.
        let rules_text = &opencode::CONFIG[opencode::CONFIG.find("\"permission\"").unwrap()..];
        assert!(rules_text.starts_with(r#""permission":{"*":"deny","#), "{rules_text}");
        for (key, effect) in rules {
            let expected = if ["read", "glob", "grep", "list"].contains(&key.as_str()) { "allow" } else { "deny" };
            assert_eq!(effect, expected, "{key}");
        }
        assert_eq!(config["lsp"], false);
    }

    #[test]
    fn opencode_sees_only_the_files_the_prompt_shares() {
        let files = serde_json::json!({"project":{"files":{
            "sketch.ino": "void loop() {}", "timing.h": "#pragma once", "AGENTS.md": "rules",
            "../escape.h": "x", ".hidden": "x", "dir/nested.h": "x"}}});
        let prompt = format!("You are SiFlux.\n{files}");
        client::workspace(|work| {
            opencode::mirror(&prompt, work)?;
            let mut names =
                fs::read_dir(work)?.map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["AGENTS.md", "sketch.ino", "timing.h"]);
            assert_eq!(fs::read_to_string(work.join("timing.h"))?, "#pragma once");
            // Chat only shares no project, so nothing is copied.
            let empty = work.join("chat");
            fs::create_dir(&empty)?;
            opencode::mirror("Chat only.\n{\"history\":[],\"request\":\"hi\"}", &empty)?;
            assert_eq!(fs::read_dir(&empty)?.count(), 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    #[ignore = "sends one small prompt without project data through OpenCode"]
    fn live_opencode_returns_a_schema_reply() {
        let model = std::env::var("SIFLUX_OPENCODE_MODEL").unwrap_or_else(|_| "opencode/big-pickle".into());
        let stop = AtomicBool::default();
        let (reply, seen) = stages(|report| {
            opencode::request("Say hello in summary. Make no edits.", &model, &stop, report)
                .map(String::into_bytes)
                .map_err(|e| io::Error::other(e.to_string()))
        });
        eprintln!("stages {seen:?}");
        let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
        assert!(reply["summary"].is_string(), "{reply}");
    }

    #[test]
    #[ignore = "requires the Claude Code and OpenCode distribution packages and Landlock, no request"]
    fn installed_clients_start_under_restrictions() {
        let stop = AtomicBool::default();
        assert!(claude::installed() && opencode::installed());
        client::workspace(|work| {
            check_version(&mut claude::command(work)?, "Claude Code", [2, 1, 353], &stop)?;
            let mut status = claude::command(work)?;
            status.args(["auth", "status", "--json"]);
            let done = client::supervise(
                &mut status,
                "Claude Code",
                Some(""),
                &stop,
                Duration::from_secs(15),
                |o, _| client::bounded(o, 65536),
            )?;
            let status: Value = serde_json::from_slice(&done.output?)?;
            assert!(status["authMethod"].is_string());
            Ok(())
        })
        .unwrap();
        // The full restricted request with an empty account directory stops
        // at the missing sign-in before anything is sent.
        let reply = client::workspace(|work| {
            std::fs::create_dir(work.join("account"))?;
            let mut cmd = claude::command(work)?;
            cmd.env_remove("ANTHROPIC_API_KEY").env("CLAUDE_CONFIG_DIR", work.join("account"));
            claude::configure(&mut cmd, Some("opus"), Some("low"));
            let done = client::supervise(
                &mut cmd,
                "Claude Code",
                Some("Say ok"),
                &stop,
                Duration::from_secs(30),
                |o, _| claude::read_turn(o, &|_| {}),
            )?;
            Ok(done.output)
        })
        .unwrap();
        assert!(reply.unwrap_err().to_string().contains("signed out"));
        // Listing models reads OpenCode's configuration and its public model catalog only.
        let models = opencode::models(&stop).unwrap();
        assert!(models.iter().all(|m| m.contains('/')));
        // An unknown provider fails inside OpenCode, after Landlock and flag parsing.
        let error = opencode::request("Say ok", "siflux-missing/none", &stop, &|_| {}).unwrap_err().to_string();
        assert!(!error.contains("Cannot start"), "{error}");
    }
}
