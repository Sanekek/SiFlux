//! One shared tone for all active simulated buzzers. No device enumeration,
//! project audio files, configurable commands or automatic retries on failure.
#[cfg_attr(target_os = "linux", path = "buzzer/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "buzzer/native.rs")]
mod player;

use super::*;
use std::io;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
use std::thread::JoinHandle;
use std::time::Duration;

pub(crate) struct Buzzer {
    volume: u8,
    muted: bool,
    level: Arc<AtomicU8>,
    task: Option<JoinHandle<io::Result<()>>>,
    error: Option<String>,
    /// What unmuting brings back after the slider went down to 0.
    kept: u8,
    /// Scrolled less than one percent so far.
    scrolled: f32,
    /// The slider is shown, and when the pointer last agreed with that.
    open: bool,
    settled: f64,
}

impl Default for Buzzer {
    fn default() -> Self {
        Self {
            volume: 25,
            muted: false,
            level: Arc::default(),
            task: None,
            error: None,
            kept: 25,
            scrolled: 0.,
            open: false,
            settled: 0.,
        }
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
            let result = player::play(&gain);
            ctx.request_repaint_after(Duration::from_millis(25));
            result
        }) {
            Ok(t) => self.task = Some(t),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// The speaker: a click mutes, and pointing at it shows the slider above it.
    pub fn control(&mut self, ui: &mut Ui, rect: Rect) {
        let mut speaker = ui.interact(rect, Id::new("circuit-mute"), Sense::click());
        if let Some(error) = &self.error {
            speaker = speaker.on_hover_text(format!("Audio unavailable · {error}\nClick to try again"));
        }
        if speaker.clicked() && self.error.take().is_none() {
            self.muted = !self.muted;
        }
        let hint = match (&self.error, self.muted) {
            (Some(_), _) => "Retry audio",
            (_, true) => "Unmute circuit",
            (_, false) => "Mute circuit",
        };
        speaker.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));

        let mut wanted = speaker.contains_pointer() || speaker.has_focus();
        if self.open && self.error.is_none() {
            wanted |= self.slider(ui, rect);
        }
        if speaker.has_focus() {
            let keys = EventFilter { vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(speaker.id, keys));
        }
        if self.error.is_none() && wanted {
            self.nudge(ui, speaker.has_focus());
        }
        self.settle(ui, wanted && self.error.is_none());

        let lit = speaker.hovered() || speaker.has_focus() || self.open;
        if lit {
            ui.painter().rect_filled(rect, 3., rgb(0x2c2e33));
        }
        self.paint_speaker(ui.painter(), rect.center(), lit);
    }

    /// Opens or closes the slider, but not for a pointer that only passes by or leaves for a moment.
    fn settle(&mut self, ui: &Ui, wanted: bool) {
        let now = ui.input(|i| i.time);
        if wanted == self.open {
            self.settled = now;
            return;
        }
        let left = self.settled + if wanted { 0.1 } else { 0.25 } - now;
        if left > 0. {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(left));
            return;
        }
        self.open = wanted;
        self.settled = now;
        self.kept = self.volume;
        ui.ctx().request_repaint();
    }

    /// The mouse wheel, and the arrow keys while the speaker has the focus.
    fn nudge(&mut self, ui: &Ui, focus: bool) {
        // One notch of the wheel is 5 percent.
        self.scrolled += ui.input(|i| i.smooth_scroll_delta.y) / (crate::theme::LINE_SCROLL_SPEED / 5.);
        let mut by = self.scrolled.trunc();
        self.scrolled -= by;
        if focus {
            let pressed = |key| ui.input(|i| i.num_presses(key)) as f32;
            by += 5. * (pressed(Key::ArrowUp) - pressed(Key::ArrowDown));
        }
        if by != 0. {
            self.slide(f32::from(self.volume()) + by);
        }
    }

    fn slide(&mut self, to: f32) {
        self.set_volume(to.round().clamp(0., 100.) as u8);
        if self.muted {
            self.volume = self.kept;
        }
    }

    /// Draws the slider above the speaker. Returns whether it is in use.
    fn slider(&mut self, ui: &Ui, speaker: Rect) -> bool {
        let size = vec2(38., 132.);
        let place = pos2(speaker.center().x - size.x / 2., speaker.top() - size.y);
        let area = Area::new(Id::new("circuit-volume-box")).order(Order::Foreground).fixed_pos(place);
        let shown = area.show(ui.ctx(), |ui| {
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            let slot = Rect::from_min_max(r.min + vec2(0., 28.), r.max);
            let track = Rect::from_center_size(slot.center() - vec2(0., 3.), vec2(3., slot.height() - 18.));
            let drag = ui.interact(slot, Id::new("circuit-volume"), Sense::click_and_drag());
            if drag.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                self.kept = self.volume;
            }
            if let Some(at) = drag.interact_pointer_pos() {
                self.slide((track.bottom() - at.y) / track.height() * 100.);
            }
            let value = self.volume();
            drag.widget_info(|| WidgetInfo::slider(true, f64::from(value), "Circuit volume"));

            let p = ui.painter();
            p.add(ui.style().visuals.popup_shadow.as_shape(r, 4.));
            p.rect(r, 4., HEADER, BUTTON_BORDER, StrokeKind::Inside);
            text(p, pos2(r.center().x, r.top() + 16.), Align2::CENTER_CENTER, &format!("{value}%"), 11., INK);
            let knob = pos2(track.center().x, track.bottom() - track.height() * f32::from(value) / 100.);
            p.rect_filled(track, 1.5, rgb(0x3a3c41));
            p.rect_filled(Rect::from_min_max(pos2(track.left(), knob.y), track.max), 1.5, SIM);
            let lit = drag.hovered() || drag.is_pointer_button_down_on();
            p.circle_filled(knob, if lit { 6. } else { 5. }, INK);
            drag.is_pointer_button_down_on()
        });
        shown.inner || shown.response.contains_pointer()
    }

    fn paint_speaker(&self, p: &Painter, c: Pos2, lit: bool) {
        let color = if self.error.is_some() {
            GOLD
        } else if lit && !self.muted {
            INK
        } else {
            ICON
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
#[ignore = "host: a sound output, silent on Linux"]
fn silent_playback() {
    let level = AtomicU8::new(25);
    std::thread::scope(|s| {
        let task = s.spawn(|| player::play(&level));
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
