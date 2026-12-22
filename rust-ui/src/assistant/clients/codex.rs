//! Linux transport for the separately installed official client.
pub use crate::assistant::provider::{Progress, Report};
use crate::{Result, assistant::clients::sandbox, assistant::provider::Model};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

const CLIENT: &str = "/usr/lib/openai-codex/bin/codex";
/// Used until the installed client has listed what the account offers.
pub const DEFAULT: &str = "Codex default";
pub const MODELS: &[&str] = &["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra"];

/// Codex may write only its own sign-in and state in `~/.codex`.
fn command(work: &Path) -> Result<Command> {
    sandbox::confined(CLIENT, work, &sandbox::Confinement::new(work)?.home(&[".codex"])?)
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

fn read_limits(input: impl Write, output: impl Read) -> io::Result<Vec<u8>> {
    let request = r#"{"id":2,"method":"account/rateLimits/read","params":{"excludeResetCreditDetails":true}}"#;
    serde_json::to_vec(&ask(input, output, request)?["rateLimits"]).map_err(Into::into)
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
    let invalid = || {
        io::Error::other(
            "Incomplete or invalid Codex event stream. Check /usr/bin/codex login status and CLI compatibility.",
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
            "item.started" | "item.completed" if item["type"] == "reasoning" => {
                report(Progress::Stage("Thinking"))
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
    supervise(cmd, Some(input), stop, timeout, None)
}

// A missing one-shot input selects the interactive account handshake.
fn supervise(
    cmd: &mut Command,
    input: Option<&str>,
    stop: &AtomicBool,
    timeout: Duration,
    report: Option<Report<'_>>,
) -> Result<String> {
    let done = sandbox::supervise(cmd, "Codex", input, stop, timeout, move |stdout, stdin| {
        if let Some(pipe) = stdin {
            return read_limits(pipe, stdout);
        }
        if let Some(report) = report {
            return read_turn(stdout, report);
        }
        sandbox::bounded(stdout, 262144)
    })?;
    // Only expose a known category. Diagnostics may contain private data.
    let signed_out = String::from_utf8_lossy(&done.diagnostics).contains("Error: Not logged in");
    if input.is_some() && !done.success && signed_out {
        return Err("Codex is signed out. Run /usr/bin/codex login in a terminal, then retry.".into());
    }
    let bytes = done.output?;
    if bytes.len() > 262144 {
        return Err("Codex reply exceeded 256 KiB. Ask for a smaller change.".into());
    }
    if input.is_some() && !done.success {
        return Err("Codex failed. Check /usr/bin/codex login status, CLI compatibility, connectivity and model access. Try the defaults.".into());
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
    stop: &AtomicBool,
    report: Report<'_>,
) -> Result<String> {
    with_client(stop, |work, mut cmd| {
        fs::write(work.join("reply.json"), include_str!("../reply.json"))?;
        configure(&mut cmd, model, effort);
        report(Progress::Stage("Starting Codex"));
        supervise(&mut cmd, Some(prompt), stop, Duration::from_secs(120), Some(report))
    })
}

pub fn limits(stop: &AtomicBool) -> Result<String> {
    with_client(stop, |_, mut cmd| {
        serve(&mut cmd);
        supervise(&mut cmd, None, stop, Duration::from_secs(15), None)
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
        let bytes = done.output.map_err(|_| "Codex could not list models. Check /usr/bin/codex login status.")?;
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
        return Err(format!("Codex was not found at {CLIENT}. Install the openai-codex package.").into());
    }
    sandbox::workspace(|work| {
        let version = run(command(work)?.arg("--version"), "", stop, Duration::from_secs(5))?;
        if !supported(&version) {
            return Err("This preview requires packaged Codex CLI 0.177.4 or newer".into());
        }
        action(work, command(work)?)
    })
}

/// Detected when the packaged client is present and root-owned.
pub fn installed() -> bool {
    sandbox::trusted(CLIENT)
}

pub const LOCATION: &str = CLIENT;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_separates_progress_from_the_structured_reply() {
        let stream = r#"{"type":"thread.started"}
{"type":"turn.started"}
{"type":"item.completed","item":{"type":"reasoning","text":"hidden"}}
{"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"Checking pin assignments"}}
{"type":"item.completed","item":{"type":"agent_message","phase":"final_answer","text":"{\"summary\":\"µ\"}"}}
{"type":"turn.completed"}
"#;
        for events in [stream.to_owned(), stream.replace(r#""phase":"final_answer","#, "")] {
            let updates = std::sync::Mutex::new(Vec::new());
            let reply = read_turn(events.as_bytes(), &|event| {
                let text = match event {
                    Progress::Stage(s) | Progress::Commentary(s) => s,
                };
                updates.lock().unwrap().push(text.to_owned());
            })
            .unwrap();
            assert_eq!(reply, r#"{"summary":"µ"}"#.as_bytes());
            assert_eq!(
                updates.into_inner().unwrap(),
                ["Session started", "Waiting for Codex", "Thinking", "Checking pin assignments", "Reply received"]
            );
        }
    }

    #[test]
    fn session_notice_before_turn_cannot_supply_a_reply() {
        let stream = r#"{"type":"thread.started"}
{"type":"item.completed","item":{"type":"error","message":"notice"}}
{"type":"turn.started"}
{"type":"item.completed","item":{"type":"agent_message","text":"OK"}}
{"type":"turn.completed"}
"#;
        assert_eq!(read_turn(stream.as_bytes(), &|_| {}).unwrap(), b"OK");
        assert!(read_turn(stream.replace("error", "agent_message").as_bytes(), &|_| {}).is_err());
        assert!(read_turn(stream.replace("turn.completed", "turn.failed").as_bytes(), &|_| {}).is_err());
    }

    #[test]
    fn incomplete_failed_or_oversized_turns_never_return_edits() {
        let prefix = r#"{"type":"turn.started"}
{"type":"item.completed","item":{"type":"agent_message","text":"{}"}}
"#;
        for suffix in [
            "",
            "bad\n",
            r#"{"type":"turn.completed"}"#,
            "{\"type\":\"turn.failed\"}\n",
            "{\"type\":\"turn.completed\"}\n{}\n",
        ] {
            assert!(read_turn(format!("{prefix}{suffix}").as_bytes(), &|_| {}).is_err());
        }
        let commentary = prefix.replace(r#""text""#, r#""phase":"commentary","text""#);
        assert!(read_turn(format!("{commentary}{{\"type\":\"turn.completed\"}}\n").as_bytes(), &|_| {}).is_err());
        assert!(read_turn(vec![b'a'; 1048577].as_slice(), &|_| {}).unwrap_err().to_string().contains("1 MiB"));
    }

    #[test]
    fn accepts_newer_cli_versions() {
        for version in ["0.177.4", "0.177.10", "0.178.0", "0.180.0-beta.1", "1.0.0+build.123", "12.3.4"] {
            assert!(supported(&format!("codex-cli {version}\n")));
        }
        for output in [
            "codex-cli 0.177.3",
            "codex-cli 0.99.99",
            "codex-cli 1.2",
            "codex-cli 0.177.4.5",
            "codex-cli 0.177.4x",
            "codex-cli 1.0.0-",
            "other 1.0.0",
        ] {
            assert!(!supported(output));
        }
    }

    #[test]
    fn selected_model_and_effort_are_fixed_arguments() {
        // Arguments only: launching needs the installed client, which CI lacks.
        let mut cmd = Command::new(CLIENT);
        configure(&mut cmd, Some("gpt-6.2-sol"), Some("high"));
        let args = cmd.get_args().map(|s| s.to_str().unwrap()).collect::<Vec<_>>();
        assert!(args.windows(2).any(|w| w == ["--model", "gpt-6.2-sol"]));
        assert!(args.contains(&"model_reasoning_effort=\"high\""));
        assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert!(args.contains(&"--ignore-user-config"));
        assert!(args.contains(&"--json"));
        let _: serde_json::Value = serde_json::from_str(include_str!("../reply.json")).unwrap();
    }

    #[test]
    fn listed_models_keep_names_efforts_and_the_default() {
        let list = serde_json::json!([
            {"id":"gpt-6-luna","model":"gpt-6-luna","displayName":"GPT-6-Luna","isDefault":true,"hidden":false,
             "defaultReasoningEffort":"max",
             "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"max"}]},
            {"id":"gpt-7-nova","displayName":"Nova preview"},
            {"id":"gpt-secret","hidden":true},
            {"id":"--dangerous"}, {"id":"a b"}, {"id":""}, {"nothing":1}
        ]);
        let models = parse_models(&list).unwrap();
        let shown = |models: &[Model]| {
            models.iter().map(|m| (m.id.clone(), m.display(), m.preferred, m.default_level())).collect::<Vec<_>>()
        };
        let nova = ("gpt-7-nova".to_owned(), "Nova preview".to_owned(), false, None);
        assert_eq!(shown(&models), [("gpt-6-luna".into(), "Luna 6".into(), true, Some("max")), nova.clone()]);
        assert!(models[0].accepts("low") && !models[0].accepts("high"));
        // Without a named default the choice stays with Codex.
        let models = parse_models(&serde_json::json!([list[1]])).unwrap();
        assert_eq!(shown(&models), [(DEFAULT.into(), "Default".into(), true, None), nova]);
        for empty in [serde_json::json!([]), serde_json::json!(null), serde_json::json!([{"id":"-x"}])] {
            assert!(parse_models(&empty).is_err());
        }
    }

    #[test]
    #[ignore = "account: Codex, no prompt"]
    fn live_model_list() {
        let models = models(&AtomicBool::default()).unwrap();
        eprintln!("{models:#?}");
        assert!(models.len() > 1);
    }

    #[test]
    #[ignore = "host: Codex package and Landlock"]
    fn restricted_client_help() {
        let stop = AtomicBool::default();
        let work = Path::new("/tmp");
        let version = run(command(work).unwrap().arg("--version"), "", &stop, Duration::from_secs(5)).unwrap();
        assert!(supported(&version));
        let mut cmd = command(work).unwrap();
        configure(&mut cmd, Some(MODELS[0]), Some("medium"));
        let help = run(cmd.arg("--help"), "", &stop, Duration::from_secs(5)).unwrap();
        assert!(help.contains("--output-schema"));
        assert!(help.contains("--json"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn transport_bounds_and_group_cleanup() {
        use std::{os::unix::process::CommandExt, process::Stdio, time::Instant};
        let _books = crate::tests::BOOKS.write().unwrap();
        fn fixture(script: &str) -> Command {
            let mut cmd = Command::new("/usr/bin/python3");
            cmd.args(["-I", "-c", script])
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            cmd
        }
        let stop = AtomicBool::default();
        let timeout = Duration::from_secs(3);
        let mut server = fixture(
            r#"
import json,sys,time
assert json.loads(input())["method"] == "initialize"
print('{"method":"notice"}')
print('{"id":1,"result":{}}',flush=True)
assert json.loads(input()) == {"method":"initialized"}
assert json.loads(input()) == {"id":2,"method":"account/rateLimits/read","params":{"excludeResetCreditDetails":True}}
print('{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":42}}}}',flush=True)
time.sleep(10)
"#,
        );
        assert_eq!(
            supervise(&mut server, None, &stop, timeout, None).unwrap(),
            r#"{"primary":{"usedPercent":42}}"#
        );
        let mut stalled = fixture("import time;input();time.sleep(10)");
        assert!(
            supervise(&mut stalled, None, &stop, Duration::from_millis(150), None)
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        for invalid in [r#"{"id":1,"error":{}}"#, r#"{"id":2,"result":{}}"#, r#"{"id":1,"result":{}}"#] {
            assert!(read_limits(Vec::new(), format!("{invalid}\n").as_bytes()).is_err());
        }
        assert!(read_limits(Vec::new(), vec![b'a'; 262145].as_slice()).is_err());
        let mut cmd = fixture("import sys;sys.stderr.write('x'*1000000);sys.stdout.write(sys.stdin.read())");
        assert_eq!(run(&mut cmd, "hello µ", &stop, timeout).unwrap(), "hello µ");
        let mut signed_out = fixture("import sys;sys.stderr.write('private Error: Not logged in');sys.exit(1)");
        let msg = supervise(&mut signed_out, Some(""), &stop, timeout, Some(&|_| {})).unwrap_err().to_string();
        assert!(msg.contains("signed out") && !msg.contains("private"));
        let mut cmd = fixture("print('x'*262145)");
        assert!(run(&mut cmd, "", &stop, timeout).unwrap_err().to_string().contains("256 KiB"));
        let mut cmd = fixture("import os,time;os.fork();time.sleep(10)");
        let start = Instant::now();
        assert!(
            run(&mut cmd, "", &stop, Duration::from_millis(150)).unwrap_err().to_string().contains("timed out")
        );
        assert!(start.elapsed() < timeout);
        let mut cmd = fixture("import os,time;time.sleep(10) if os.fork()==0 else print('done')");
        let start = Instant::now();
        assert_eq!(run(&mut cmd, "", &stop, timeout).unwrap(), "done\n");
        assert!(start.elapsed() < timeout);
    }
}
