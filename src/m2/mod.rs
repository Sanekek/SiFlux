//! Single-use operator approval and bounded local transport for the Uno exercise.
mod input;
mod protocol;
mod session;

use crate::{Result, live};
use protocol::Protocol;
use serde_json::{Value, json};
use session::{ATTEMPTS, CHECK, SOURCE, Session, WINDOW};
use std::{
    fs,
    io::{self, Write},
    process::ExitCode,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn policy(expires: u64) -> Value {
    json!({"operation":"uno-delay-repair-v1","expires_unix_ms":expires,"attempts":ATTEMPTS,
        "edits":session::edits(),"baseline_required":true,
        "source_sha256":live::sha(SOURCE.as_bytes()),"check_sha256":live::sha(CHECK)})
}

fn circuit_policy(expires: u64) -> Value {
    json!({"operation":"uno-button-v1","expires_unix_ms":expires,"attempts":ATTEMPTS,
        "source_sha256":live::sha(crate::circuit::SOURCE.as_bytes()),
        "kit_sha256":live::sha(crate::circuit::KIT.as_bytes()),
        "check_sha256":live::sha(include_bytes!("../circuit.rs"))})
}

fn start(mode: &str) -> Result<()> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("M2 is restricted to Linux x86-64".into());
    }
    // The operator controls this root, its ancestors and the launcher. Neither
    // the project nor the client gets a path parameter or a grant operation.
    let tools = live::lock_root()?;
    let path = tools.root.join("m2-approval.json");
    let start = Instant::now();
    let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    if mode.starts_with("authorize-") {
        let expires = now + WINDOW * 1000;
        let approval = if mode == "authorize-circuit" {
            circuit_policy(expires)
        } else {
            policy(expires)
        };
        let mut file = fs::File::create_new(path)?;
        writeln!(file, "{approval}")?;
        file.sync_all()?;
        writeln!(io::stdout().lock(), "{approval}")?;
        return Ok(());
    }

    let data = live::read(&path, 1024)?;
    fs::remove_file(path)?;
    let approval = input::decode(&data).ok_or("invalid approval")?;
    let expires = approval["expires_unix_ms"]
        .as_u64()
        .ok_or("missing expiry")?;
    let remaining = expires.saturating_sub(now);
    let circuit = approval == circuit_policy(expires);
    if !(1..=WINDOW * 1000).contains(&remaining) || (!circuit && approval != policy(expires)) {
        return Err("expired or invalid approval".into());
    }
    let mut session = Session::new(tools, start + Duration::from_millis(remaining), circuit)?;
    serve(&mut session, Protocol::new(mode == "mcp"))
}

pub fn main(mode: &str) -> ExitCode {
    match start(mode) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if mode.starts_with("authorize-") {
                eprintln!("Cannot approve exercise: {e}");
            } else {
                eprintln!(
                    "Session unavailable. Check Linux x86-64, private tool root, one-use approval, deadline and stdio limits."
                );
            }
            ExitCode::from(3)
        }
    }
}

const MAX_INPUT: usize = 16 * 1024;
const MAX_OUTPUT: usize = 32 * 1024;
const MAX_MESSAGES: usize = 2048;

// Bound reads even without a newline. No accumulating input queue or blocked
// output can leave a build running indefinitely. The I/O threads own no tools.
fn serve(session: &mut Session, mut protocol: Protocol) -> Result<()> {
    use std::{
        io::{BufRead, Read},
        sync::mpsc,
        thread,
    };
    let (send, receive) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let mut frame = Vec::new();
            match input
                .by_ref()
                .take(MAX_INPUT as u64 + 1)
                .read_until(b'\n', &mut frame)
            {
                Ok(0) => break,
                Ok(_) if frame.last() == Some(&b'\n') && frame.len() <= MAX_INPUT => {
                    if send.send(Some(frame)).is_err() {
                        break;
                    }
                }
                _ => {
                    let _ = send.send(None);
                    break;
                }
            }
        }
    })?;
    let (out, replies) = mpsc::sync_channel::<Vec<u8>>(1);
    let (sent, ack) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        // Use a separate descriptor so a stalled reader cannot block the
        // standard library's stdout flush during process exit.
        #[cfg(unix)]
        let mut output = {
            use std::os::fd::AsFd;
            let Ok(fd) = io::stdout().as_fd().try_clone_to_owned() else {
                return;
            };
            fs::File::from(fd)
        };
        #[cfg(not(unix))]
        let mut output = io::stdout().lock();
        for line in replies {
            if output.write_all(&line).is_err() || sent.send(()).is_err() {
                break;
            }
        }
    })?;

    for _ in 0..MAX_MESSAGES {
        let remaining = session.end.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("session expired".into());
        }
        let frame = match receive.recv_timeout(remaining) {
            Ok(frame) => frame,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let response = match frame.as_deref().and_then(input::decode) {
            Some(value) => protocol.handle(session, value),
            None => Some(protocol.malformed()),
        };
        if let Some(value) = response {
            let mut line = serde_json::to_vec(&value)?;
            line.push(b'\n');
            if line.len() > MAX_OUTPUT {
                return Err("response too large".into());
            }
            out.send(line)?;
            ack.recv_timeout(
                session
                    .end
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(2)),
            )?;
        }
        if frame.is_none() {
            return Err("invalid framing".into());
        }
    }
    Err("message limit".into())
}
