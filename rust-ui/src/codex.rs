//! Linux transport for the separately installed official client.
use crate::Result;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const CLIENT: &str = "/usr/lib/openai-codex/bin/codex";
pub const MODELS: &[&str] = &[
    "Codex default",
    "gpt-6.3-astra",
    "gpt-6.2-sol",
    "gpt-6.1-terra",
];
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
            let rule = Rule {
                access: execute,
                fd,
            };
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
    // Indices come exclusively from the two fixed choice lists.
    if model != 0 {
        cmd.args(["--model", MODELS[model]]);
    }
    if effort != 0 {
        cmd.arg("-c")
            .arg(format!("model_reasoning_effort=\"{}\"", EFFORTS[effort]));
    }
    cmd.args(["--output-schema", "reply.json", "-"]);
}

fn run(cmd: &mut Command, input: &str, stop: &AtomicBool, timeout: Duration) -> Result<String> {
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    let mut child = cmd.spawn().map_err(|e| {
        format!("Cannot start packaged Codex. Check installation and Linux Landlock ({e})")
    })?;
    // All three streams are explicitly piped by command().
    let mut stdin = child.stdin.take().expect("piped input");
    let stdout = child.stdout.take().expect("piped output");
    let mut stderr = child.stderr.take().expect("piped diagnostics");
    let deadline = Instant::now() + timeout;
    thread::scope(|s| {
        let write = s.spawn(move || stdin.write_all(input.as_bytes()));
        let out = s.spawn(move || {
            let mut buf = Vec::new();
            stdout.take(262145).read_to_end(&mut buf).map(|_| buf)
        });
        let err = s.spawn(move || io::copy(&mut stderr, &mut io::sink()));
        let pid = child.id() as i32;
        let result = loop {
            if stop.load(Ordering::Relaxed) {
                break Err("Stopped");
            }
            if Instant::now() >= deadline {
                break Err("Codex timed out");
            }
            // SAFETY: waitid writes a siginfo_t. Keep the leader unreaped
            // until its process group is stopped, including on normal exit.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                if libc::waitid(
                    libc::P_PID,
                    pid as u32,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                ) != 0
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
        let bytes = out.join().map_err(|_| "Codex output failed")??;
        if bytes.len() > 262144 {
            return Err("Codex reply exceeded 256 KiB. Ask for a smaller change.".into());
        }
        if !status.success() {
            return Err("Codex failed. Check /usr/bin/codex login status, CLI compatibility, connectivity and model access. Try the defaults.".into());
        }
        write.join().map_err(|_| "Codex input failed")??;
        err.join().map_err(|_| "Codex diagnostics failed")??;
        Ok(String::from_utf8(bytes)?)
    })
}

fn supported(output: &str) -> bool {
    let Some(version) = output.trim().strip_prefix("codex-cli ") else {
        return false;
    };
    let core = if let Some((core, suffix)) = version.split_once(['-', '+']) {
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
        {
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

pub fn request(prompt: &str, model: usize, effort: usize, stop: &AtomicBool) -> Result<String> {
    let mut name = *b"/tmp/siflux-chat-XXXXXX\0";
    // SAFETY: writable NUL-terminated template, mkdtemp creates mode 0700.
    if unsafe { libc::mkdtemp(name.as_mut_ptr().cast()) }.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let work = Path::new(std::ffi::OsStr::from_bytes(&name[..name.len() - 1]));
    let result = (|| {
        let version = run(
            command(work)?.arg("--version"),
            "",
            stop,
            Duration::from_secs(5),
        )?;
        if !supported(&version) {
            return Err("This preview requires packaged Codex CLI 0.177.4 or newer".into());
        }
        fs::write(work.join("reply.json"), include_str!("reply.json"))?;
        let mut cmd = command(work)?;
        configure(&mut cmd, model, effort);
        run(&mut cmd, prompt, stop, Duration::from_secs(120))
    })();
    fs::remove_dir_all(work)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_newer_cli_versions() {
        for version in [
            "0.177.4",
            "0.177.10",
            "0.178.0",
            "0.180.0-beta.1",
            "1.0.0+build.123",
            "12.3.4",
        ] {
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
        let args = cmd
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect::<Vec<_>>();
        assert!(args.windows(2).any(|w| w == ["--model", "gpt-6.2-sol"]));
        assert!(args.contains(&"model_reasoning_effort=\"high\""));
        assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert!(args.contains(&"--ignore-user-config"));
        let _: serde_json::Value = serde_json::from_str(include_str!("reply.json")).unwrap();
    }

    #[test]
    #[ignore = "requires the separately installed Linux package and Landlock, no account"]
    fn restricted_client_help() {
        let stop = AtomicBool::default();
        let work = Path::new("/tmp");
        let version = run(
            command(work).unwrap().arg("--version"),
            "",
            &stop,
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(supported(&version));
        let mut cmd = command(work).unwrap();
        configure(&mut cmd, 1, 2);
        let help = run(cmd.arg("--help"), "", &stop, Duration::from_secs(5)).unwrap();
        assert!(help.contains("--output-schema"));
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
        let mut cmd =
            fixture("import sys;sys.stderr.write('x'*1000000);sys.stdout.write(sys.stdin.read())");
        assert_eq!(run(&mut cmd, "hello µ", &stop, timeout).unwrap(), "hello µ");
        let mut cmd = fixture("print('x'*262145)");
        assert!(
            run(&mut cmd, "", &stop, timeout)
                .unwrap_err()
                .to_string()
                .contains("256 KiB")
        );
        let mut cmd = fixture("import os,time;os.fork();time.sleep(10)");
        let start = Instant::now();
        assert!(
            run(&mut cmd, "", &stop, Duration::from_millis(150))
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        assert!(start.elapsed() < timeout);
        let mut cmd = fixture("import os,time;time.sleep(10) if os.fork()==0 else print('done')");
        let start = Instant::now();
        assert_eq!(run(&mut cmd, "", &stop, timeout).unwrap(), "done\n");
        assert!(start.elapsed() < timeout);
    }
}
