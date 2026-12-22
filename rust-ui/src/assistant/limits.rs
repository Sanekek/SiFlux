//! Account snapshots belong to the client, independent of any conversation.
use crate::{assistant::clients::codex, theme::*};
use eframe::egui::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const REFRESH: Duration = Duration::from_secs(300);

struct Window {
    label: String,
    used: u8,
    reset: Option<i64>,
}

fn parse(data: &str) -> Option<Vec<Window>> {
    let limits: serde_json::Value = serde_json::from_str(data).ok()?;
    let mut windows = Vec::new();
    for key in ["primary", "secondary"] {
        let w = &limits[key];
        if w.is_null() {
            continue;
        }
        let used = w["usedPercent"].as_f64()?;
        if !(0.0..=100.0).contains(&used) {
            return None;
        }
        let label = match w["windowDurationMins"].as_u64() {
            Some(mins @ 1..=99999) => {
                if mins % 1440 == 0 {
                    format!("{}d", mins / 1440)
                } else if mins % 60 == 0 {
                    format!("{}h", mins / 60)
                } else {
                    format!("{mins}m")
                }
            }
            _ => key.to_owned(),
        };
        let reset = w["resetsAt"].as_i64().filter(|t| (1..253402300800).contains(t));
        windows.push(Window { label, used: used.round() as u8, reset });
    }
    (!windows.is_empty()).then_some(windows)
}

fn local_time(seconds: i64) -> String {
    // SAFETY: localtime_r initializes the caller-owned tm on success.
    unsafe {
        let mut tm = std::mem::MaybeUninit::uninit();
        if libc::localtime_r(&seconds, tm.as_mut_ptr()).is_null() {
            return "unknown".into();
        }
        let t = tm.assume_init();
        format!("{:02}-{:02} {:02}:{:02}", t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min)
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

struct Snapshot {
    windows: Vec<Window>,
    updated: i64,
    due: Instant,
}

impl Snapshot {
    fn new(windows: Vec<Window>, updated: i64) -> Self {
        let delay = windows
            .iter()
            .filter_map(|w| w.reset)
            .filter(|&t| t > updated)
            .map(|t| Duration::from_secs((t - updated) as u64 + 1))
            .fold(REFRESH, Duration::min);
        Self { windows, updated, due: Instant::now() + delay }
    }
}

#[derive(Default)]
pub struct Limits {
    windows: Vec<Window>,
    updated: Option<i64>,
    failed: bool,
    due: Option<Instant>,
    stop: Arc<AtomicBool>,
    job: Option<JoinHandle<Option<Snapshot>>>,
    #[cfg(test)]
    pub scripted: Option<String>,
}

impl Drop for Limits {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            self.stop.store(true, Ordering::Relaxed);
            let _ = job.join();
        }
    }
}

impl Limits {
    pub fn cancel(&mut self) {
        self.due = None;
        self.windows.clear();
        self.updated = None;
        self.failed = false;
        if self.job.is_some() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn schedule_refresh(&mut self) {
        // A read started before this turn finished may miss its usage.
        self.due = Some(Instant::now());
    }

    fn start(&mut self, ctx: &Context) {
        if self.job.is_some() {
            return;
        }
        self.due = None;
        let stop = self.stop.clone();
        #[cfg(test)]
        let scripted = self.scripted.take();
        self.job = thread::Builder::new()
            .name("siflux-limits".into())
            .spawn(move || {
                let read = || codex::limits(&stop).ok();
                #[cfg(test)]
                let data = {
                    let _ = read;
                    scripted
                };
                #[cfg(not(test))]
                let data = read();
                Some(Snapshot::new(parse(&data?)?, unix_now()))
            })
            .ok();
        if self.job.is_none() {
            self.failed = true;
        }
        ctx.request_repaint();
    }

    fn update(&mut self, ctx: &Context) {
        if let Some(job) = &self.job {
            if !job.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            let result = self.job.take().and_then(|job| job.join().ok().flatten());
            // A disabled panel may reopen before its cancelled worker exits.
            let cancelled = self.stop.swap(false, Ordering::Relaxed);
            self.failed = !cancelled && result.is_none();
            if let Some(snapshot) = result.filter(|_| !cancelled) {
                self.windows = snapshot.windows;
                self.updated = Some(snapshot.updated);
                self.due.get_or_insert(snapshot.due);
            }
        }
        if ctx.input(|i| i.focused)
            && let Some(due) = self.due
        {
            let delay = due.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                self.start(ctx);
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let now = unix_now();
        self.update(ui.ctx());
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().min(166.), 28.), Sense::click());
        if response.clicked() {
            self.start(ui.ctx());
        }
        let loading = self.job.is_some();
        let stale = self.failed || self.windows.iter().any(|w| w.reset.is_some_and(|t| t <= now));
        let mut tip = String::from("Codex account limits");
        if let Some(t) = self.updated {
            tip.push_str(&format!(" · updated {}", local_time(t)));
        }
        let count = if self.windows.is_empty() { 2 } else { self.windows.len() };
        let gap = if count == 2 { 4. } else { 0. };
        let width = (rect.width() - gap) / count as f32;
        for i in 0..count {
            let window = self.windows.get(i);
            let label = window.map_or(["5h", "7d"][i], |w| w.label.as_str());
            let left = window.map(|w| 100 - w.used);
            let x = rect.left() + i as f32 * (width + gap) + 4.;
            let y = rect.center().y;
            let color = match left {
                _ if stale => MUTED,
                Some(0..=10) => rgb(0xe6555d),
                Some(11..=25) => rgb(0xeb8b4c),
                Some(26..=50) => rgb(0xe6c84f),
                _ => rgb(0x52dc99),
            };
            let value = match left {
                _ if loading => "…".into(),
                _ if stale => "!".into(),
                Some(n) => format!("{n}%"),
                None => "—".into(),
            };
            let short = if label.len() > 4 && width < 82. { if i == 0 { "1" } else { "2" } } else { label };
            text(ui.painter(), pos2(x, y - 5.), Align2::LEFT_CENTER, short, 11., MUTED);
            text(
                ui.painter(),
                pos2(x + width - 8., y - 5.),
                Align2::RIGHT_CENTER,
                &value,
                11.,
                if stale { rgb(0xeb8b4c) } else { INK },
            );
            let mut bar = Rect::from_min_size(pos2(x, y + 5.), vec2(width - 8., 5.));
            ui.painter().rect_filled(bar, 0., if response.hovered() { rgb(0x55585d) } else { BORDER });
            if let Some(w) = window {
                let remaining = 100 - w.used;
                bar.set_width(bar.width() * remaining as f32 / 100.);
                if remaining > 0 {
                    ui.painter().rect_filled(bar, 0., color);
                }
                tip.push_str(&format!("\n{label} · {remaining}% left ({}% used)", w.used));
                if let Some(reset) = w.reset {
                    tip.push_str(&format!(" · resets {}", local_time(reset)));
                }
            }
        }
        if loading {
            tip.push_str("\nRefreshing…");
        } else {
            if stale {
                tip.push_str("\nStale or unavailable");
            }
            if self.failed {
                tip.push_str(" · Check Codex sign-in and connectivity.");
            }
            tip.push_str("\nClick to refresh via Codex using local settings.");
        }
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), &tip));
        response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_reported_windows() {
        let windows = parse(r#"{"secondary":{"usedPercent":0,"windowDurationMins":15,"resetsAt":-1}}"#).unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].label, "15m");
        assert_eq!(windows[0].reset, None);
        for bad in ["{}", "null", r#"{"primary":{"usedPercent":101}}"#, r#"{"primary":{"usedPercent":"35"}}"#] {
            assert!(parse(bad).is_none());
        }
    }

    #[test]
    fn cancelled_read_cannot_restore_usage_or_restart_updates() {
        let ctx = Context::default();
        let mut limits = Limits::default();
        limits.scripted = Some(r#"{"primary":{"usedPercent":35}}"#.into());
        limits.start(&ctx);
        limits.cancel();
        let deadline = Instant::now() + Duration::from_secs(2);
        while limits.job.is_some() {
            assert!(Instant::now() < deadline);
            limits.update(&ctx);
            thread::yield_now();
        }
        assert!(limits.windows.is_empty() && limits.updated.is_none() && limits.due.is_none());
        assert!(!limits.failed && !limits.stop.load(Ordering::Relaxed));
    }

    #[test]
    fn clicks_coalesce_and_turn_during_refresh_schedules_one_followup() {
        let ctx = Context::default();
        let _ = ctx.run(RawInput { focused: false, ..Default::default() }, |_| {});
        let mut limits = Limits::default();
        let data = r#"{"primary":{"usedPercent":35,"windowDurationMins":300,"resetsAt":1001}}"#;
        limits.scripted = Some(data.into());
        limits.start(&ctx);
        limits.scripted = Some(data.into());
        limits.start(&ctx);
        assert!(limits.scripted.is_some());
        limits.schedule_refresh();
        let deadline = Instant::now() + Duration::from_secs(2);
        while limits.job.is_some() {
            assert!(Instant::now() < deadline);
            limits.update(&ctx);
            thread::yield_now();
        }
        assert!(limits.scripted.is_some());
        let _ = ctx.run(RawInput::default(), |ctx| limits.update(ctx));
        assert!(limits.scripted.is_none());
        while limits.job.is_some() {
            assert!(Instant::now() < deadline);
            limits.update(&ctx);
            thread::yield_now();
        }
        let updated = limits.updated;
        let snapshot = Snapshot::new(parse(data).unwrap(), 1000);
        assert!(snapshot.due <= Instant::now() + Duration::from_secs(2));
        assert_eq!(limits.windows[0].used, 35);
        limits.start(&ctx);
        while limits.job.is_some() {
            assert!(Instant::now() < deadline);
            limits.update(&ctx);
            thread::yield_now();
        }
        assert!(limits.failed && limits.due.is_none());
        assert_eq!(limits.updated, updated);
    }
}
