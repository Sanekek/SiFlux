//! Separately installed command-line agents besides Codex. SiFlux only runs
//! the distribution package binary and never signs in for it. Client tools are
//! disabled, except that Antigravity edits a private copy of the project. Replies are validated by the shared review like any other.
pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod opencode;
pub mod sandbox;

use crate::{
    Result,
    assistant::{
        api,
        provider::{Model, Progress, Provider, Report},
    },
};
use sandbox::Finished;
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
        && !crate::assistant::sensitive(text))
    .then_some(text)
}

fn invalid(name: &str) -> io::Error {
    io::Error::other(format!("Incomplete or invalid {name} event stream. Check the client version and sign-in."))
}

/// One JSON event per line, bounded by `EVENTS`.
fn events(output: impl Read, name: &str, each: impl FnMut(Value) -> io::Result<bool>) -> io::Result<()> {
    events_bounded(output, name, EVENTS, each)
}

/// One JSON event per line, bounded overall by `limit` bytes.
fn events_bounded(
    output: impl Read,
    name: &str,
    limit: u64,
    mut each: impl FnMut(Value) -> io::Result<bool>,
) -> io::Result<()> {
    let mut stream = BufReader::new(output.take(limit + 1));
    let mut line = Vec::new();
    loop {
        line.clear();
        if stream.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if stream.get_ref().limit() == 0 {
            let mib = limit / (1024 * 1024);
            return Err(io::Error::other(format!("{name} events exceeded {mib} MiB. Ask for a smaller change.")));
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
        sandbox::supervise(cmd.arg("--version"), name, Some(""), stop, Duration::from_secs(10), |out, _| {
            sandbox::bounded(out, 4096)
        })?;
    let version = String::from_utf8(done.output?)?;
    if !done.success || !sandbox::version_at_least(&version, minimum) {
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

/// Names that are safe to create in the private copy (root files or inside `src/`),
/// excluding internal Antigravity exchange filenames so user files never collide with them.
fn plain(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && !name.eq_ignore_ascii_case("siflux-context.json")
        && !name.eq_ignore_ascii_case("siflux-changes.json")
        && embedded_lab::desktop::check_project_file(name).is_ok()
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
}

/// Copies exactly the files the prompt already shares, so the read-only tools see nothing
/// more. Unusual names stay in the prompt only.
fn mirror(prompt: &str, project: &Path) -> Result<()> {
    let data: Value = prompt.lines().last().and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
    for (name, text) in data["project"]["files"].as_object().into_iter().flatten() {
        if let Some(text) = text.as_str().filter(|_| plain(name)) {
            let target = project.join(name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::OpenOptions::new().write(true).create_new(true).open(target)?.write_all(text.as_bytes())?;
        }
    }
    Ok(())
}

/// Links to a private project copy become plain names: `[a.h](file:///tmp/…/a.h#L2)` → `a.h`.
fn local_names(text: &str, project: &Path) -> String {
    let root = format!("{}/", project.display());
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let (before, link) = rest.split_at(at);
        let target = &link[2..];
        let local = target.trim_start_matches("file://").starts_with(&root);
        match (local, before.rfind('['), target.find(')')) {
            (true, Some(open), Some(close)) => {
                out += &before[..open];
                out += &before[open + 1..];
                rest = &target[close + 1..];
            }
            _ => {
                out += before;
                out += "](";
                rest = target;
            }
        }
    }
    out += rest;
    out.replace(&format!("file://{root}"), "").replace(&root, "")
}

/// Safe prefix length in `raw` that cannot still become part of a private temp-directory path
/// or markdown link (`[a.h](file:///tmp/.../a.h)`) when the next chunk arrives.
fn safe_path_split(raw: &str, project: &Path) -> usize {
    const MAX_HOLD: usize = 512;
    let root = format!("{}/", project.display());
    let file_root = format!("file://{root}");
    let mut cut = raw.len();
    if let Some(at) = raw.rfind("](") {
        let tail = &raw[at + 2..];
        if !tail.contains(')')
            && tail.len() < MAX_HOLD
            && (file_root.starts_with(tail)
                || root.starts_with(tail)
                || tail.starts_with(&file_root)
                || tail.starts_with(&root))
        {
            let before = &raw[..at];
            let hold = before
                .rfind('[')
                .filter(|&open| at - open < MAX_HOLD && !before[open..].contains('\n'))
                .unwrap_or(at);
            cut = cut.min(hold);
        }
    }
    // Hold back a trailing `[label]` or `[label]` + `]` right before `(` arrives if short.
    let head = &raw[..cut];
    if let Some(open) = head.rfind('[')
        && head.len() - open < 128
        && !head[open..].contains('\n')
        && (head.ends_with(']') || head.ends_with("]("))
    {
        cut = cut.min(open);
    }
    let head = &raw[..cut];
    for prefix in [file_root.as_str(), root.as_str()] {
        let max = head.len().min(prefix.len().saturating_sub(1));
        for len in (1..=max).rev() {
            if head.as_bytes().ends_with(&prefix.as_bytes()[..len]) {
                cut = cut.min(head.len() - len);
                break;
            }
        }
    }
    cut
}

/// Like [`local_names`], holding back trailing partial paths/links so host temp paths never flash
/// into the live chat before the next chunk completes them.
fn live_sanitized(raw: &str, project: &Path) -> String {
    let split = safe_path_split(raw, project);
    local_names(&raw[..split], project)
}

/// Bounded streaming sanitizer for private project copy paths (used for live thinking in
/// Antigravity and OpenCode).
struct SanitizedStream {
    project: PathBuf,
    pending: String,
}

impl SanitizedStream {
    const MAX_PENDING: usize = 4096;

    fn new(project: &Path) -> Self {
        Self { project: project.to_path_buf(), pending: String::new() }
    }

    fn clear(&mut self) {
        self.pending.clear();
    }

    fn push(&mut self, chunk: &str, mut emit: impl FnMut(&str)) {
        if chunk.is_empty() {
            return;
        }
        self.pending.push_str(chunk);
        let mut split = safe_path_split(&self.pending, &self.project);
        if self.pending.len().saturating_sub(split) > Self::MAX_PENDING {
            split = self.pending.len();
        }
        if split > 0 {
            let clean = local_names(&self.pending[..split], &self.project);
            self.pending.drain(..split);
            if !clean.is_empty() {
                emit(&clean);
            }
        }
    }

    fn flush(&mut self, mut emit: impl FnMut(&str)) {
        if !self.pending.is_empty() {
            let clean = local_names(&self.pending, &self.project);
            self.pending.clear();
            if !clean.is_empty() {
                emit(&clean);
            }
        }
    }
}

#[cfg(test)]
fn stages(run: impl FnOnce(Report<'_>) -> io::Result<Vec<u8>>) -> (io::Result<String>, Vec<String>) {
    let seen = std::sync::Mutex::new(Vec::new());
    let result = run(&|event| {
        if let Progress::Stage(text) | Progress::Commentary(text) = event {
            seen.lock().unwrap().push(text.to_owned());
        }
    });
    (result.map(|b| String::from_utf8(b).unwrap()), seen.into_inner().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "host: Claude Code and OpenCode packages, Landlock"]
    fn installed_clients_start_under_restrictions() {
        let stop = AtomicBool::default();
        assert!(claude::installed() && opencode::installed());
        sandbox::workspace(|work| {
            check_version(&mut claude::command(work)?, "Claude Code", [2, 1, 353], &stop)?;
            let mut status = claude::command(work)?;
            status.args(["auth", "status", "--json"]);
            let done = sandbox::supervise(
                &mut status,
                "Claude Code",
                Some(""),
                &stop,
                Duration::from_secs(15),
                |o, _| sandbox::bounded(o, 65536),
            )?;
            let status: Value = serde_json::from_slice(&done.output?)?;
            assert!(status["authMethod"].is_string());
            Ok(())
        })
        .unwrap();
        // The full restricted request with an empty account directory stops
        // at the missing sign-in before anything is sent.
        let reply = sandbox::workspace(|work| {
            std::fs::create_dir(work.join("account"))?;
            let mut cmd = claude::command(work)?;
            cmd.env_remove("ANTHROPIC_API_KEY").env("CLAUDE_CONFIG_DIR", work.join("account"));
            claude::configure(&mut cmd, Some("opus"), Some("low"), true);
            let done = sandbox::supervise(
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
        assert!(models.iter().all(|m| m.id.contains('/')));
        // An unknown provider fails inside OpenCode, after Landlock and flag parsing.
        let error = opencode::request("Say ok", "siflux-missing/none", None, false, &stop, &|_| {})
            .unwrap_err()
            .to_string();
        assert!(!error.contains("Cannot start"), "{error}");
        if copilot::installed() {
            sandbox::workspace(|work| {
                check_version(&mut copilot::command(work)?, "GitHub Copilot", [1, 0, 129], &stop)
            })
            .unwrap();
            if let Err(error) = copilot::models(&stop) {
                let text = error.to_string();
                assert!(!text.contains("Cannot start") && !text.contains("SiFlux requires"), "{text}");
            }
        }
    }
}
