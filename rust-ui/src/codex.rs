//! Linux transport for the separately installed official client.
use crate::Result;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const CLIENT: &str = "/usr/lib/openai-codex/bin/codex";
pub const MODELS: &[&str] = &["Codex default", "gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra"];
pub const EFFORTS: &[&str] = &["Default", "low", "medium", "high", "xhigh"];

fn command(work: &Path) -> Result<Command> {
    let mut cmd = Command::new(CLIENT);
    cmd.current_dir(work)
        .env_clear()
        .env("HOME", std::env::var_os("HOME").ok_or("Missing HOME")?)
        .env("PATH", "/usr/bin")
        .env("LANG", "C.UTF-8")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let parent = std::process::id() as i32;
    let binary = std::ffi::CString::new(CLIENT)?;
    // SAFETY: only system calls after fork. Linux Landlock ABI v1, execute
    // permission only, packed path_beneath_attr. Fail closed before exec.
    unsafe {
        cmd.pre_exec(move || {
            #[repr(C, packed)]
            struct Rule {
                access: u64,
                fd: i32,
            }
            let execute = 1u64;
            let rules = libc::syscall(libc::SYS_landlock_create_ruleset, &execute, 8usize, 0);
            let fd = libc::open(binary.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            let rule = Rule { access: execute, fd };
            if rules < 0
                || fd < 0
                || libc::syscall(libc::SYS_landlock_add_rule, rules, 1, &rule, 0) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(libc::SYS_landlock_restrict_self, rules, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            {
                return Err(io::Error::last_os_error());
            }
            libc::close(fd);
            libc::close(rules as i32);
            if libc::getppid() != parent {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

fn configure(cmd: &mut Command, model: usize, effort: usize) {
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
    // Indices come exclusively from the two fixed choice lists.
    if model != 0 {
        cmd.args(["--model", MODELS[model]]);
    }
    if effort != 0 {
        cmd.arg("-c").arg(format!("model_reasoning_effort=\"{}\"", EFFORTS[effort]));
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

fn read_limits(mut input: impl Write, output: impl Read) -> io::Result<Vec<u8>> {
    let mut frames = BufReader::new(output.take(262144));
    for (id, request) in [
        (1, r#"{"id":1,"method":"initialize","params":{"clientInfo":{"name":"siflux","version":"0.1.0"}}}"#),
        (
            2,
            concat!(
                r#"{"method":"initialized"}"#,
                "\n",
                r#"{"id":2,"method":"account/rateLimits/read","params":{"excludeResetCreditDetails":true}}"#
            ),
        ),
    ] {
        writeln!(input, "{request}")?;
        input.flush()?;
        loop {
            let mut line = Vec::new();
            frames.read_until(b'\n', &mut line)?;
            if line.last() != Some(&b'\n') {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let frame: serde_json::Value = serde_json::from_slice(&line)?;
            if frame.get("id").is_none() && frame["method"].is_string() {
                continue;
            }
            if frame["id"] != id || !frame["result"].is_object() || frame.get("error").is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if id == 2 {
                return serde_json::to_vec(&frame["result"]["rateLimits"]).map_err(Into::into);
            }
            break;
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

pub enum Progress<'a> {
    Stage(&'static str),
    Commentary(&'a str),
}

type Report<'a> = &'a (dyn Fn(Progress<'_>) + Sync);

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
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Cannot start packaged Codex. Check installation and Linux Landlock ({e})"))?;
    // All three streams are explicitly piped by command().
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("piped output");
    let mut stderr = child.stderr.take().expect("piped diagnostics");
    let deadline = Instant::now() + timeout;
    thread::scope(|s| {
        let write = input.map(|text| {
            let mut pipe = stdin.take().expect("piped input");
            s.spawn(move || pipe.write_all(text.as_bytes()))
        });
        let out = s.spawn(move || {
            if let Some(pipe) = stdin {
                return read_limits(pipe, stdout);
            }
            if let Some(report) = report {
                return read_turn(stdout, report);
            }
            let mut buf = Vec::new();
            stdout.take(262145).read_to_end(&mut buf).map(|_| buf)
        });
        let err = s.spawn(move || -> io::Result<bool> {
            // Only expose a known category. Diagnostics may contain private data.
            let mut prefix = Vec::new();
            stderr.by_ref().take(16384).read_to_end(&mut prefix)?;
            io::copy(&mut stderr, &mut io::sink())?;
            Ok(String::from_utf8_lossy(&prefix).contains("Error: Not logged in"))
        });
        let pid = child.id() as i32;
        let result = loop {
            if stop.load(Ordering::Relaxed) {
                break Err("Stopped");
            }
            if Instant::now() >= deadline {
                break Err("Codex timed out");
            }
            // The app server stays alive after a response. Stop its group
            // as soon as the bounded exchange finishes, even on protocol error.
            if input.is_none() && out.is_finished() {
                break Ok(());
            }
            // SAFETY: waitid writes a siginfo_t. Keep the leader unreaped
            // until its process group is stopped, including on normal exit.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                if libc::waitid(libc::P_PID, pid as u32, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT)
                    != 0
                {
                    if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                        break Err("Cannot supervise Codex");
                    }
                } else if info.si_pid() != 0 {
                    break Ok(());
                }
            }
            thread::sleep(Duration::from_millis(20));
        };
        // SAFETY: process_group(0) created this group and its leader is unreaped.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        let status = child.wait()?;
        result?;
        let signed_out = err.join().map_err(|_| "Codex diagnostics failed")??;
        if input.is_some() && !status.success() && signed_out {
            return Err("Codex is signed out. Run /usr/bin/codex login in a terminal, then retry.".into());
        }
        let bytes = out.join().map_err(|_| "Codex output failed")??;
        if bytes.len() > 262144 {
            return Err("Codex reply exceeded 256 KiB. Ask for a smaller change.".into());
        }
        if input.is_some() && !status.success() {
            return Err("Codex failed. Check /usr/bin/codex login status, CLI compatibility, connectivity and model access. Try the defaults.".into());
        }
        if let Some(write) = write {
            write.join().map_err(|_| "Codex input failed")??;
        }

        Ok(String::from_utf8(bytes)?)
    })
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
    model: usize,
    effort: usize,
    stop: &AtomicBool,
    report: Report<'_>,
) -> Result<String> {
    with_client(stop, |work, mut cmd| {
        fs::write(work.join("reply.json"), include_str!("reply.json"))?;
        configure(&mut cmd, model, effort);
        report(Progress::Stage("Starting Codex"));
        supervise(&mut cmd, Some(prompt), stop, Duration::from_secs(120), Some(report))
    })
}

pub fn limits(stop: &AtomicBool) -> Result<String> {
    with_client(stop, |_, mut cmd| {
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
        disable_tools(&mut cmd);
        supervise(&mut cmd, None, stop, Duration::from_secs(15), None)
    })
}

fn with_client(stop: &AtomicBool, action: impl FnOnce(&Path, Command) -> Result<String>) -> Result<String> {
    let mut name = *b"/tmp/siflux-chat-XXXXXX\0";
    // SAFETY: writable NUL-terminated template, mkdtemp creates mode 0700.
    if unsafe { libc::mkdtemp(name.as_mut_ptr().cast()) }.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let work = Path::new(std::ffi::OsStr::from_bytes(&name[..name.len() - 1]));
    let result = (|| {
        let version = run(command(work)?.arg("--version"), "", stop, Duration::from_secs(5))?;
        if !supported(&version) {
            return Err("This preview requires packaged Codex CLI 0.177.4 or newer".into());
        }
        action(work, command(work)?)
    })();
    fs::remove_dir_all(work)?;
    result
}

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
        let mut cmd = command(Path::new("/tmp")).unwrap();
        configure(&mut cmd, 2, 3);
        let args = cmd.get_args().map(|s| s.to_str().unwrap()).collect::<Vec<_>>();
        assert!(args.windows(2).any(|w| w == ["--model", "gpt-6.2-sol"]));
        assert!(args.contains(&"model_reasoning_effort=\"high\""));
        assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert!(args.contains(&"--ignore-user-config"));
        assert!(args.contains(&"--json"));
        let _: serde_json::Value = serde_json::from_str(include_str!("reply.json")).unwrap();
    }

    #[test]
    #[ignore = "requires the separately installed Linux package and Landlock, no account"]
    fn restricted_client_help() {
        let stop = AtomicBool::default();
        let work = Path::new("/tmp");
        let version = run(command(work).unwrap().arg("--version"), "", &stop, Duration::from_secs(5)).unwrap();
        assert!(supported(&version));
        let mut cmd = command(work).unwrap();
        configure(&mut cmd, 1, 2);
        let help = run(cmd.arg("--help"), "", &stop, Duration::from_secs(5)).unwrap();
        assert!(help.contains("--output-schema"));
        assert!(help.contains("--json"));
    }

    #[test]
    fn transport_bounds_and_group_cleanup() {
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
