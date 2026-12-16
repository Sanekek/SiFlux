//! One operator-triggered, fixed-length local tone. No device enumeration,
//! project audio files, configurable commands or automatic retries.
use super::*;
use std::io::Write;
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Buzzer {
    task: Option<JoinHandle<std::io::Result<()>>>,
    error: Option<String>,
}

fn tone() -> Vec<u8> {
    // 1 kHz at 8 kHz, 200 ms including 5 ms attack and release. The entire
    // 3200-byte write fits in one Linux pipe buffer even before a reader starts.
    (0..1600)
        .flat_map(|n: usize| {
            let envelope = n.min(1599 - n).min(40) as f32 / 40.;
            let wave = (std::f32::consts::FRAC_PI_4 * n as f32).sin();
            ((wave * envelope * 1600.) as i16).to_le_bytes()
        })
        .collect()
}

fn play() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    // Test binaries can never route this path to a physical sink.
    let pcm = if cfg!(test) { "null" } else { "pipewire" };
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let mut cmd = Command::new("/usr/bin/aplay");
    cmd.env_clear()
        .current_dir("/")
        .env("HOME", "/nonexistent")
        .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
        .env("PATH", "/usr/bin")
        .args(["-q", "-D", pcm, "-t", "raw", "-f", "S16_LE", "-r", "8000", "-c", "1", "-s", "1600"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: only async-signal-safe operations and Linux prctl before exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let result: std::io::Result<_> = (|| {
        child.stdin.take().ok_or_else(|| std::io::Error::other("Missing playback stream"))?.write_all(&tone())?;
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Err(std::io::ErrorKind::TimedOut.into())
    })();
    if result.is_err() {
        // SAFETY: this is our unreaped child and its private process group.
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
        child.wait()?;
    }
    if !result?.success() {
        return Err(std::io::Error::other("Check the PipeWire ALSA output"));
    }
    Ok(())
}

impl Buzzer {
    pub fn button(&mut self, ui: &mut Ui, active: bool) {
        if self.task.as_ref().is_some_and(|t| t.is_finished())
            && let Some(t) = self.task.take()
        {
            self.error = t
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("Playback worker stopped")))
                .err()
                .map(|e| e.to_string());
        }
        if ui
            .add_enabled(active && self.task.is_none(), Button::new("Play buzzer · 0.2 s"))
            .on_hover_text("Play one 1 kHz tone on the default PipeWire output while the virtual buzzer is on")
            .clicked()
        {
            self.error = None;
            let ctx = ui.ctx().clone();
            match std::thread::Builder::new().name("siflux-tone".into()).spawn(move || {
                let result = play();
                ctx.request_repaint();
                result
            }) {
                Ok(t) => self.task = Some(t),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if self.task.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        if let Some(error) = &self.error {
            ui.colored_label(GOLD, format!("Audio unavailable · {error}"));
        }
    }
}

#[test]
fn bounded_pcm() {
    let pcm = tone();
    assert_eq!(pcm.len(), 3200);
    let samples: Vec<_> = pcm.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
    assert_eq!((samples[0], samples[1599]), (0, 0));
    assert!(samples.iter().all(|n| n.abs() <= 1600));
    assert_eq!(samples.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count(), 200);
}

#[test]
#[ignore = "requires alsa-utils aplay, compiled only for the null PCM"]
fn silent_playback() {
    play().unwrap();
}
