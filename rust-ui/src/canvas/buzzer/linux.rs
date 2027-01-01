//! Plays the tone with ALSA's `aplay` on PipeWire.
use super::tone;
use embedded_lab::platform;
use std::{
    io::{self, Write},
    os::fd::AsRawFd,
    process::{Command, Stdio},
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant},
};

/// Plays until the level stays at zero.
pub fn play(level: &AtomicU8) -> io::Result<()> {
    // Test binaries can never route this path to a physical sink.
    let pcm = if cfg!(test) { "null" } else { "default" };
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let aplay = platform::find_program("aplay")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "aplay not found in PATH"))?;
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| format!("/run/user/{uid}").into());
    let mut cmd = Command::new(aplay);
    cmd.env_clear()
        .current_dir("/")
        .env("HOME", "/nonexistent")
        .env("XDG_RUNTIME_DIR", runtime_dir)
        .env("PATH", "/usr/bin:/bin:/usr/local/bin");
    for key in ["PULSE_SERVER", "PIPEWIRE_RUNTIME_DIR"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.args([
        "-q", "-D", pcm, "-t", "raw", "-f", "S16_LE", "-r", "8000", "-c", "1", "-F", "10000", "-B", "40000",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    platform::own_group(&mut cmd);
    let mut child = cmd.spawn()?;
    let result = (|| {
        let mut pipe = child.stdin.take().ok_or_else(|| io::Error::other("Missing playback stream"))?;
        // SAFETY: the worker owns this open pipe. A stalled player must never
        // block a stop request. Writes are smaller than Linux PIPE_BUF.
        if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
        let mut gain = 0;
        let mut tick = Instant::now();
        let mut progress = tick;
        let mut last_sound = tick;
        loop {
            let next = level.load(Ordering::Relaxed);
            let now = Instant::now();
            if next > 0 {
                last_sound = now;
            } else if now.duration_since(last_sound) >= Duration::from_millis(200) {
                return Ok(());
            }
            if child.try_wait()?.is_some() {
                return Err(io::Error::other("Check the PipeWire ALSA output"));
            }
            match pipe.write_all(&tone(gain, next)) {
                Ok(()) => {
                    gain = next;
                    progress = now;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if now.duration_since(progress) >= Duration::from_secs(2) {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                }
                Err(e) => return Err(e),
            }
            tick = (tick + Duration::from_millis(10)).max(now);
            std::thread::sleep(tick.saturating_duration_since(Instant::now()));
        }
    })();
    if child.try_wait()?.is_none() {
        platform::kill_group(&child, libc::SIGKILL);
        child.wait()?;
    }
    result
}
