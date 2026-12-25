//! OpenCode, limited to a read-only agent on a private project copy.
use super::*;

pub const LOCATION: &str = "/usr/lib/opencode/opencode";
const MINIMUM: [u64; 3] = [2, 6, 4];
const NAME: &str = "OpenCode";
const MODELS: usize = 500;
/// A primary agent that may only read, search and list its working directory, and no
/// language servers. OpenCode applies the last matching rule, so shell, edits, web access,
/// subagents and every other tool stay denied. Free models serve only OpenCode agent use
/// and refuse an agent without any tool (opencode.ai/docs/zen, checked 2026-12-21).
const CONFIG: &str = r#"{"lsp":false,"agent":{"siflux":{"mode":"primary","description":"SiFlux reply from a read-only project copy","permission":{"*":"deny","read":"allow","glob":"allow","grep":"allow","list":"allow","external_directory":"deny"}}}}"#;
/// OpenCode's own data, cache and state directories under HOME.
const DATA: [&str; 3] = [".local/share/opencode", ".cache/opencode", ".local/state/opencode"];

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
    name.len() <= 200
        && name.split_once('/').is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty())
        && !name.starts_with('-')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"/._:@+-".contains(&c))
        // Routing through another agent's subscription sign-in is not allowed.
        && !lower.starts_with("claude-code/")
        && !lower.contains("embed")
}

fn parse_models(text: &str) -> Vec<String> {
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
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        cmd.args(["models", "--standalone"]);
        let done = sandbox::supervise(&mut cmd, NAME, Some(""), stop, Duration::from_secs(30), |out, _| {
            sandbox::bounded(out, 262144)
        })?;
        let text = String::from_utf8_lossy(&done.output?).into_owned();
        if !done.success {
            return Err(format!("{NAME} could not list models.").into());
        }
        Ok(parse_models(&text))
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
        "{prompt}\n\nAny project files above are also in the current directory, read-only. Return only one JSON object, with no other text, that matches this JSON Schema:\n{}",
        api::reply(calculate)
    )
}

/// Collects text of the last assistant message. The run must finish with `stop`.
fn read_run(output: impl Read, report: Report<'_>) -> io::Result<Vec<u8>> {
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
                    return Err(io::Error::other("OpenCode reply exceeded 256 KiB. Ask for a smaller change."));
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
        Some("stop") if !text.trim().is_empty() => {
            Ok(crate::assistant::api::unwrap_reply(&text).as_bytes().to_vec())
        }
        Some("length") => Err(io::Error::other("OpenCode reply hit the model's output limit.")),
        Some("content-filter") => Err(io::Error::other("The model declined the request.")),
        _ => Err(invalid(NAME)),
    }
}

pub fn request(
    prompt: &str,
    model: &str,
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
    sandbox::workspace(|work| {
        check_version(&mut command(work)?, NAME, MINIMUM, stop)?;
        let mut cmd = command(work)?;
        mirror(prompt, &work.join("project"))?;
        cmd.args(["run", "--standalone", "--format", "json", "--archived", "--agent", "siflux", "-m", model]);
        report(Progress::Stage("Starting OpenCode"));
        let input = instructions(prompt, calculate);
        let done = sandbox::supervise(&mut cmd, NAME, Some(&input), stop, TURN, |out, _| read_run(out, report))?;
        reply(done, NAME)
    })
}

#[cfg(test)]
mod tests {
    use super::{super::stages, *};

    #[test]
    fn opencode_lists_plain_model_names() {
        let listed = "opencode/big-pickle\nollama/qwen3.5:9b\nclaude-code/opus\n-x/y\nbad name/x\nnoslash\n\
            openai/text-embedding-3\nopencode/big-pickle\n";
        assert_eq!(parse_models(listed), ["ollama/qwen3.5:9b", "opencode/big-pickle"]);
        assert!(instructions("Do it", true).starts_with("Do it\n\nAny project files above"));
        assert!(instructions("Do it", true).contains("Return only one JSON object"));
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
        let (reply, seen) = stages(|report| read_run(stream.as_bytes(), report));
        assert_eq!(reply.unwrap(), r#"{"summary":"µ"}"#);
        assert!(seen.contains(&"Tool request denied".to_owned()));
        let cut = stream.replace(r#""reason":"stop""#, r#""reason":"length""#);
        assert!(read_run(cut.as_bytes(), &|_| {}).unwrap_err().to_string().contains("output limit"));
        let unfinished = stream.lines().take(7).collect::<Vec<_>>().join("\n");
        assert!(read_run(unfinished.as_bytes(), &|_| {}).is_err());
        // Observed from OpenCode 2.6.4 when its free tier was exhausted.
        let limit = r#"{"type":"step_start","part":{}}
{"type":"error","error":{"type":"provider.free-limit","message":"Free usage limit reached. Connect a provider or subscribe to OpenCode Go to keep going, or switch models.","status":429}}
"#;
        let error = read_run(limit.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(error.contains("free usage limit was reached"), "{error}");
        let other = limit.replace("provider.free-limit", "provider.other");
        let error = read_run(other.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(error.starts_with("OpenCode: Free usage limit reached"));
        let private = r#"{"type":"error","error":{"message":"cannot read /home/me/.config"}}"#;
        let error = read_run(private.as_bytes(), &|_| {}).unwrap_err().to_string();
        assert!(!error.contains("/home/"));
        let huge = format!(
            "{{\"type\":\"text\",\"part\":{{\"messageID\":\"m\",\"text\":\"{}\"}}}}\n",
            "a".repeat(REPLY + 1)
        );
        assert!(read_run(huge.as_bytes(), &|_| {}).unwrap_err().to_string().contains("256 KiB"));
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
            request("Say hello in summary. Make no edits.", &model, false, &stop, report)
                .map(String::into_bytes)
                .map_err(|e| io::Error::other(e.to_string()))
        });
        eprintln!("stages {seen:?}");
        let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
        assert!(reply["summary"].is_string(), "{reply}");
    }
}
