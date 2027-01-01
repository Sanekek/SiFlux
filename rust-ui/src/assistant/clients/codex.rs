//! Transport for the separately installed official Codex CLI.
pub use crate::assistant::provider::{Progress, Report};
use crate::{
    Result,
    assistant::{api, clients::sandbox, provider::Model},
};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

const CLIENT: &str = "/usr/lib/openai-codex/bin/codex";
/// Used until the installed client has listed what the account offers.
pub const DEFAULT: &str = "Codex default";
pub const MODELS: &[&str] = &["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra"];

fn candidates() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        vec![PathBuf::from(CLIENT)]
    }
    #[cfg(target_os = "macos")]
    {
        let mut paths = vec![PathBuf::from("/opt/homebrew/bin/codex"), PathBuf::from("/usr/local/bin/codex")];
        if let Some(home) = std::env::var_os("HOME") {
            paths.push(PathBuf::from(home).join(".local/bin/codex"));
        }
        paths
    }
    #[cfg(windows)]
    {
        let mut paths = Vec::new();
        if let Some(home) = std::env::var_os("USERPROFILE") {
            paths.push(PathBuf::from(home).join(r".local\bin\codex.exe"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            paths.push(PathBuf::from(local).join(r"Programs\codex\codex.exe"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            paths.push(PathBuf::from(pf).join(r"OpenAI\Codex\codex.exe"));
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

/// Codex may write only its own sign-in and state in `~/.codex`.
fn command(work: &Path) -> Result<Command> {
    let binary = locate().ok_or("Codex was not found. Install the official Codex CLI.")?;
    sandbox::confined(&binary, work, &sandbox::Confinement::new(work)?.home(&[".codex"])?)
}

fn configure(cmd: &mut Command, model: Option<&str>, effort: Option<&str>) {
    cmd.args([
        "exec",
        "--json",
        "--ephemeral",
        "--ignore-user-config",
        "--ignore-rules",
        "--skip-git-repo-check",
        "--sandbox",
        "read-only",
        "--color",
        "never",
        "-c",
        "approval_policy=\"never\"",
        "-c",
        "web_search=\"disabled\"",
        "-c",
        "project_doc_max_bytes=0",
        "--enable",
        "skip_host_skill_discovery",
    ]);
    disable_tools(cmd);
    // Models come from the fixed list or `Model::reported`, efforts from the fixed list.
    if let Some(model) = model {
        cmd.args(["--model", model]);
    }
    if let Some(effort) = effort {
        cmd.arg("-c").arg(format!("model_reasoning_effort=\"{effort}\""));
    }
    cmd.args(["--output-schema", "reply.json", "-"]);
}

fn disable_tools(cmd: &mut Command) {
    for feature in [
        "shell_tool",
        "unified_exec",
        "shell_snapshot",
        "hooks",
        "apps",
        "plugins",
        "multi_agent",
        "browser_use",
        "computer_use",
        "view_image",
        "image_generation",
    ] {
        cmd.args(["--disable", feature]);
    }
}

/// One read-only request to the app server after its handshake. It must use ID 2.
fn ask(mut input: impl Write, output: impl Read, request: &str) -> io::Result<serde_json::Value> {
    let mut frames = BufReader::new(output.take(262144));
    for (id, request) in [
        (1, r#"{"id":1,"method":"initialize","params":{"clientInfo":{"name":"siflux","version":"0.1.0"}}}"#),
        (2, &format!("{{\"method\":\"initialized\"}}\n{request}")),
    ] {
        writeln!(input, "{request}")?;
        input.flush()?;
        loop {
            let mut line = Vec::new();
            frames.read_until(b'\n', &mut line)?;
            if line.last() != Some(&b'\n') {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let mut frame: serde_json::Value = serde_json::from_slice(&line)?;
            if frame.get("id").is_none() && frame["method"].is_string() {
                continue;
            }
            if frame["id"] != id || !frame["result"].is_object() || frame.get("error").is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if id == 2 {
                return Ok(frame["result"].take());
            }
            break;
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

// Only a completed turn may supply the structured reply. Never forward raw
// events, reasoning, diagnostics or partial edits to the conversation.
fn read_turn(output: impl Read, report: Report<'_>) -> io::Result<Vec<u8>> {
    const LIMIT: u64 = 1024 * 1024;
    let mut stream = BufReader::new(output.take(LIMIT + 1));
    let mut line = Vec::new();
    let mut reply = None;
    let mut started = false;
    let mut completed = false;
    let mut saw_reasoning = false;
    let invalid = || {
        io::Error::other(
            "Incomplete or invalid Codex event stream. Check `codex` login status and CLI compatibility.",
        )
    };
    loop {
        line.clear();
        if stream.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if stream.get_ref().limit() == 0 {
            return Err(io::Error::other("Codex events exceeded 1 MiB. Ask for a smaller change."));
        }
        if completed || line.last() != Some(&b'\n') {
            return Err(invalid());
        }
        let event: serde_json::Value = serde_json::from_slice(&line).map_err(|_| invalid())?;
        let item = &event["item"];
        match event["type"].as_str().ok_or_else(invalid)? {
            "thread.started" => report(Progress::Stage("Session started")),
            "turn.started" => {
                if started {
                    return Err(invalid());
                }
                started = true;
                report(Progress::Stage("Waiting for Codex"));
            }
            // The CLI may publish session notices before the actual turn.
            // Never treat pre-turn items as replies or progress.
            "item.completed" if !started && item["type"] == "error" => continue,
            "item.started" | "item.completed" | "turn.completed" if !started => return Err(invalid()),
            "item.started" if item["type"] == "reasoning" => {
                report(Progress::Stage("Thinking"));
            }
            "item.completed" if item["type"] == "reasoning" => {
                report(Progress::Stage("Thinking"));
                if let Some(text) = item["text"].as_str().filter(|t| !t.is_empty()) {
                    if saw_reasoning {
                        report(Progress::Thinking("\n\n"));
                    }
                    saw_reasoning = true;
                    report(Progress::Thinking(text));
                }
            }
            "item.completed" if item["type"] == "agent_message" => {
                let text = item["text"].as_str().ok_or_else(invalid)?;
                reply = None;
                if item["phase"] == "commentary" {
                    report(Progress::Commentary(text));
                } else if item["phase"].is_null() || item["phase"] == "final_answer" {
                    reply = Some(text.as_bytes().to_vec());
                    report(Progress::Stage("Reply received"));
                }
            }
            "error" => report(Progress::Stage("Codex reported an error")),
            "turn.completed" => completed = true,
            "turn.failed" => {
                return Err(io::Error::other("Codex turn failed. Check connectivity and model access."));
            }
            _ => {}
        }
    }
    reply.filter(|_| completed).ok_or_else(invalid)
}

fn run(cmd: &mut Command, input: &str, stop: &AtomicBool, timeout: Duration) -> Result<String> {
    supervise(cmd, input, stop, timeout, None)
}

fn supervise(
    cmd: &mut Command,
    input: &str,
    stop: &AtomicBool,
    timeout: Duration,
    report: Option<Report<'_>>,
) -> Result<String> {
    let done = sandbox::supervise(cmd, "Codex", Some(input), stop, timeout, move |stdout, _| {
        if let Some(report) = report {
            return read_turn(stdout, report);
        }
        sandbox::bounded(stdout, 262144)
    })?;
    // Only expose a known category. Diagnostics may contain private data.
    let signed_out = String::from_utf8_lossy(&done.diagnostics).contains("Error: Not logged in");
    if !done.success && signed_out {
        return Err("Codex is signed out. Run `codex login` in a terminal, then retry.".into());
    }
    let bytes = done.output?;
    if bytes.len() > 262144 {
        return Err("Codex reply exceeded 256 KiB. Ask for a smaller change.".into());
    }
    if !done.success {
        return Err(
            "Codex failed. Check `codex` login status, CLI compatibility, connectivity and model access. Try the defaults."
                .into(),
        );
    }
    done.input?;
    Ok(String::from_utf8(bytes)?)
}

fn supported(output: &str) -> bool {
    let Some(version) = output.trim().strip_prefix("codex-cli ") else {
        return false;
    };
    let core = if let Some((core, suffix)) = version.split_once(['-', '+']) {
        if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c)) {
            return false;
        }
        core
    } else {
        version
    };
    let mut parts = core.split('.');
    let mut numbers = [0u64; 3];
    for number in &mut numbers {
        let Some(field) = parts.next() else {
            return false;
        };
        if !field.bytes().all(|c| c.is_ascii_digit()) {
            return false;
        }
        let Ok(n) = field.parse() else { return false };
        *number = n;
    }
    parts.next().is_none() && numbers >= [0, 177, 4]
}

pub fn request(
    prompt: &str,
    model: Option<&str>,
    effort: Option<&str>,
    calculate: bool,
    stop: &AtomicBool,
    report: Report<'_>,
) -> Result<String> {
    with_client(stop, |work, mut cmd| {
        fs::write(work.join("reply.json"), api::reply(calculate).to_string())?;
        configure(&mut cmd, model, effort);
        report(Progress::Stage("Starting Codex"));
        supervise(&mut cmd, prompt, stop, Duration::from_secs(120), Some(report))
    })
}

/// Account rate limits for the signed-in Codex account, fetched on demand.
pub fn limits(stop: &AtomicBool) -> Result<String> {
    with_client(stop, |_, mut cmd| {
        serve(&mut cmd);
        let done = sandbox::supervise(&mut cmd, "Codex", None, stop, Duration::from_secs(15), |output, input| {
            let input = input.ok_or(io::ErrorKind::BrokenPipe)?;
            let request =
                r#"{"id":2,"method":"account/rateLimits/read","params":{"excludeResetCreditDetails":true}}"#;
            serde_json::to_vec(&ask(input, output, request)?["rateLimits"]).map_err(Into::into)
        })?;
        let bytes = done.output?;
        if bytes.len() > 262144 {
            return Err("Codex usage reply exceeded 256 KiB.".into());
        }
        done.input?;
        Ok(String::from_utf8(bytes)?)
    })
}

/// Models the signed-in account can choose. Sends no prompt.
pub fn models(stop: &AtomicBool) -> Result<Vec<Model>> {
    let list = with_client(stop, |_, mut cmd| {
        serve(&mut cmd);
        let done = sandbox::supervise(&mut cmd, "Codex", None, stop, Duration::from_secs(15), |output, input| {
            let input = input.ok_or(io::ErrorKind::BrokenPipe)?;
            let request = r#"{"id":2,"method":"model/list","params":{"limit":100}}"#;
            serde_json::to_vec(&ask(input, output, request)?["data"]).map_err(Into::into)
        })?;
        let bytes = done.output.map_err(|_| "Codex could not list models. Check `codex` login status.")?;
        Ok(String::from_utf8(bytes)?)
    })?;
    parse_models(&serde_json::from_str(&list)?)
}

fn parse_models(list: &serde_json::Value) -> Result<Vec<Model>> {
    let mut models = Vec::new();
    for entry in list.as_array().into_iter().flatten().filter(|m| m["hidden"] != true) {
        let efforts = entry["supportedReasoningEfforts"].as_array().into_iter().flatten();
        let efforts = efforts.filter_map(|e| Some(e["reasoningEffort"].as_str()?.to_owned())).collect();
        let id = entry["model"].as_str().or(entry["id"].as_str()).unwrap_or_default();
        let label = entry["displayName"].as_str().map(short_name);
        let Some(model) = Model::reported(id, label.as_deref(), efforts) else { continue };
        let mut model = model.with_default_effort(entry["defaultReasoningEffort"].as_str());
        model.preferred = entry["isDefault"] == true;
        models.push(model);
    }
    if models.is_empty() {
        return Err("Codex reported no models.".into());
    }
    if models.iter().all(|m| !m.preferred) {
        models.insert(0, Model::unnamed_default(DEFAULT));
    }
    Ok(models)
}

/// `GPT-6.3-Astra` → `Astra 6.3`, like the built-in names. Others stay as reported.
fn short_name(name: &str) -> String {
    match name.split(['-', ' ']).collect::<Vec<_>>()[..] {
        ["GPT", version, word] if version.starts_with(|c: char| c.is_ascii_digit()) => format!("{word} {version}"),
        _ => name.to_owned(),
    }
}

fn serve(cmd: &mut Command) {
    cmd.args([
        "app-server",
        "--stdio",
        "-c",
        r#"model_provider="openai""#,
        "-c",
        "analytics.enabled=false",
        "-c",
        r#"sandbox_mode="read-only""#,
        "-c",
        r#"approval_policy="never""#,
        "--enable",
        "skip_host_skill_discovery",
    ]);
    disable_tools(cmd);
}

fn with_client(stop: &AtomicBool, action: impl FnOnce(&Path, Command) -> Result<String>) -> Result<String> {
    if !installed() {
        return Err("Codex was not found. Install the official Codex CLI.".into());
    }
    sandbox::workspace(|work| {
        let version = run(command(work)?.arg("--version"), "", stop, Duration::from_secs(5))?;
        if !supported(&version) {
            return Err("This preview requires Codex CLI 0.177.4 or newer".into());
        }
        action(work, command(work)?)
    })
}

/// Detected when a trusted official client binary is present.
pub fn installed() -> bool {
    locate().is_some()
}

pub const LOCATION: &str = CLIENT;

#[cfg(test)]
mod tests;
