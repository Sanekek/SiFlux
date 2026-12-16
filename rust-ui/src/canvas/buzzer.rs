//! One shared tone for all active simulated buzzers. No device enumeration,
//! project audio files, configurable commands or automatic retries on failure.
use super::*;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) struct Buzzer {
    volume: u8,
    muted: bool,
    level: Arc<AtomicU8>,
    task: Option<JoinHandle<io::Result<()>>>,
    error: Option<String>,
}

impl Default for Buzzer {
    fn default() -> Self {
        Self { volume: 25, muted: false, level: Arc::default(), task: None, error: None }
    }
}

impl Drop for Buzzer {
    fn drop(&mut self) {
        self.level.store(0, Ordering::Relaxed);
    }
}

// Ten complete 1 kHz cycles at 8 kHz. Ramp gain over 5 ms to suppress clicks.
fn tone(from: u8, to: u8) -> [u8; 160] {
    let mut pcm = [0; 160];
    for (n, bytes) in pcm.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let gain = from as f32 + (to as f32 - from as f32) * (n + 1).min(40) as f32 / 40.;
        let wave = (std::f32::consts::FRAC_PI_4 * (n % 8) as f32).sin();
        bytes.copy_from_slice(&((wave * gain * 64.) as i16).to_le_bytes());
    }
    pcm
}

fn play(level: &AtomicU8) -> io::Result<()> {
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
        .args([
            "-q", "-D", pcm, "-t", "raw", "-f", "S16_LE", "-r", "8000", "-c", "1", "-F", "10000", "-B", "40000",
        ])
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
        // SAFETY: this is our unreaped child and its private process group.
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
        child.wait()?;
    }
    result
}

impl Buzzer {
    fn volume(&self) -> u8 {
        if self.muted { 0 } else { self.volume }
    }

    fn set_volume(&mut self, value: u8) {
        self.muted = value == 0;
        if !self.muted {
            self.volume = value;
        }
    }

    pub fn sync(&mut self, ctx: &Context, active: bool) {
        if self.task.as_ref().is_some_and(|t| t.is_finished())
            && let Some(t) = self.task.take()
        {
            self.error = t
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("Playback worker stopped")))
                .err()
                .map(|e| e.to_string());
        }
        let level = if active { self.volume() } else { 0 };
        self.level.store(level, Ordering::Relaxed);
        if level == 0 || self.task.is_some() || self.error.is_some() || cfg!(test) {
            return;
        }
        let gain = Arc::clone(&self.level);
        let ctx = ctx.clone();
        match std::thread::Builder::new().name("siflux-tone".into()).spawn(move || {
            let result = play(&gain);
            ctx.request_repaint_after(Duration::from_millis(25));
            result
        }) {
            Ok(t) => self.task = Some(t),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn control(&mut self, ui: &mut Ui, rect: Rect) {
        let icon = Rect::from_min_size(rect.min, vec2(34., rect.height()));
        let options = Rect::from_min_max(icon.right_top(), rect.max);
        let toggle = ui.interact(icon, Id::new("circuit-mute"), Sense::click()).on_hover_text(if self.muted {
            "Unmute circuit"
        } else {
            "Mute circuit"
        });
        if toggle.clicked() {
            self.muted = !self.muted;
        }
        let menu = ui.interact(options, Id::new("circuit-volume"), Sense::click()).on_hover_text(
            if self.error.is_some() { "Audio unavailable · open to retry" } else { "Circuit volume" },
        );
        let p = ui.painter();
        for response in [&toggle, &menu] {
            if response.hovered() || response.has_focus() {
                p.rect_filled(response.rect, 4., BORDER);
            }
        }
        let c = icon.center();
        let color = if self.error.is_some() {
            GOLD
        } else if self.muted {
            MUTED
        } else {
            INK
        };
        let pen = Stroke::new(1.6_f32, color);
        p.rect_filled(Rect::from_center_size(c - vec2(6., 0.), vec2(6., 7.)), 1., color);
        p.add(Shape::convex_polygon(
            vec![c - vec2(5., 3.), c - vec2(0., 8.), c + vec2(0., 8.), c + vec2(-5., 3.)],
            color,
            Stroke::NONE,
        ));
        if self.muted {
            for s in [-1., 1.] {
                p.line_segment([c + vec2(4., -3. * s), c + vec2(10., 3. * s)], pen);
            }
        } else {
            for r in [5., 9.] {
                if r < 9. || self.volume > 40 {
                    p.add(Shape::line((-4..=4).map(|i| c + Vec2::angled(i as f32 * 0.18) * r).collect(), pen));
                }
            }
        }
        let at = options.center();
        p.add(Shape::convex_polygon(
            vec![at - vec2(4., 2.), at + vec2(4., -2.), at + vec2(0., 3.)],
            color,
            Stroke::NONE,
        ));
        Popup::from_toggle_button_response(&menu)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(218.)
            .show(|ui| {
                ui.strong("Circuit volume");
                let mut value = self.volume();
                ui.spacing_mut().slider_width = 145.;
                ui.visuals_mut().selection.bg_fill = rgb(0x88bdff);
                if ui
                    .add(
                        Slider::new(&mut value, 0..=100)
                            .suffix("%")
                            .trailing_fill(true)
                            .handle_shape(style::HandleShape::Circle),
                    )
                    .changed()
                {
                    self.set_volume(value);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(GOLD, format!("Audio unavailable · {error}"));
                    if ui.button("Retry audio").clicked() {
                        self.error = None;
                    }
                }
            });
    }
}

#[test]
fn bounded_pcm() {
    for level in [0, 25, 100] {
        let pcm = tone(level, level);
        let samples: Vec<_> = pcm.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
        assert_eq!(samples.iter().copied().max(), Some(i16::from(level) * 64));
        assert_eq!(samples.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count(), if level == 0 { 0 } else { 10 });
    }
    assert!(tone(25, 0)[80..].iter().all(|v| *v == 0));
}

#[test]
#[ignore = "requires alsa-utils aplay, compiled only for the null PCM"]
fn silent_playback() {
    let level = AtomicU8::new(25);
    std::thread::scope(|s| {
        let task = s.spawn(|| play(&level));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!task.is_finished());
        level.store(0, Ordering::Relaxed);
        task.join().unwrap().unwrap();
    });
}

#[cfg(test)]
impl Buzzer {
    pub(crate) fn requested_gain(&self) -> u8 {
        self.level.load(Ordering::Relaxed)
    }
}

#[test]
fn mute_preserves_volume_and_drop_stops_playback() {
    let ctx = Context::default();
    let mut b = Buzzer::default();
    let level = Arc::clone(&b.level);
    b.set_volume(72);
    b.sync(&ctx, true);
    assert_eq!(b.requested_gain(), 72);
    b.set_volume(0);
    b.sync(&ctx, true);
    assert_eq!(b.requested_gain(), 0);
    b.muted = false;
    b.sync(&ctx, true);
    assert_eq!(b.requested_gain(), 72);
    drop(b);
    assert_eq!(level.load(Ordering::Relaxed), 0);
}
