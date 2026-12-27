//! Option A tabular Build output view (Summary / Log / Manifest + AI-ready Copy).
use super::{
    controls::{copy_icon, quiet},
    *,
};
use crate::shortcuts::Shortcut;
use std::fmt::Write;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum BuildTab {
    #[default]
    Summary,
    Log,
    Manifest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Diagnostic {
    pub(super) severity: Severity,
    pub(super) file: Option<String>,
    pub(super) line: Option<usize>,
    pub(super) column: Option<usize>,
    pub(super) location: String,
    pub(super) message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MemoryStat {
    pub(super) used: u64,
    pub(super) max: u64,
    pub(super) pct: u8,
    pub(super) free: Option<u64>,
    pub(super) delta: Option<i64>,
}

const DEBUGGER_BUILD: &str = "Built for the debugger. The normal build for a board is smaller.";

#[derive(Clone, Debug, Default)]
pub(super) struct BuildReport {
    pub(super) failed: bool,
    /// The build worked and the simulation then ended with an error.
    pub(super) stopped: bool,
    pub(super) error_title: Option<String>,
    pub(super) board: String,
    pub(super) core: String,
    pub(super) compile_ms: Option<u64>,
    pub(super) flash: Option<MemoryStat>,
    pub(super) ram: Option<MemoryStat>,
    pub(super) flash_only: Option<u64>,
    /// Built for the debugger, which takes more memory than the program a board gets.
    pub(super) debugger: bool,
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) clean_log: String,
    pub(super) manifest_json: String,
}

#[derive(Default)]
pub(super) struct BuildView {
    pub(super) tab: BuildTab,
    pub(super) report: Option<BuildReport>,
    pub(super) started: Option<Instant>,
    copied_at: Option<Instant>,
    prev_board: Option<String>,
    prev_flash: Option<u64>,
    prev_ram: Option<u64>,
}

impl BuildView {
    pub(super) fn preserve_history(&self) -> (BuildTab, Option<String>, Option<u64>, Option<u64>) {
        (self.tab, self.prev_board.clone(), self.prev_flash, self.prev_ram)
    }

    pub(super) fn restore_history(&mut self, saved: (BuildTab, Option<String>, Option<u64>, Option<u64>)) {
        self.tab = saved.0;
        self.prev_board = saved.1;
        self.prev_flash = saved.2;
        self.prev_ram = saved.3;
    }

    /// The build is done and its simulation goes on.
    pub(super) fn built(&mut self, value: &Value, main_tab: &str) {
        self.report = Some(self.read(value, main_tab, ""));
    }

    fn read(&self, value: &Value, main_tab: &str, fallback_log: &str) -> BuildReport {
        let board = self.prev_board.as_deref();
        BuildReport::parse(value, main_tab, board, self.prev_flash, self.prev_ram, fallback_log)
    }

    pub(super) fn update(&mut self, value: &Value, main_tab: &str, fallback_log: &str) {
        self.started = None;
        let report = self.read(value, main_tab, fallback_log);
        if !report.failed && !report.debugger && !report.board.is_empty() {
            let flash_used = report.flash.map(|m| m.used).or(report.flash_only);
            let ram_used = report.ram.map(|m| m.used);
            if flash_used.is_some() || ram_used.is_some() {
                self.prev_board = Some(report.board.clone());
                self.prev_flash = flash_used;
                self.prev_ram = ram_used;
            }
        }
        self.report = Some(report);
    }

    pub(super) fn controls(&mut self, ui: &mut Ui) {
        if self.report.is_none() {
            return;
        }
        let copied = self.copied_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1200));
        if copied {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let (name, tip) = match self.tab {
                BuildTab::Summary => ("Copy build report", "Copy compact AI-ready build report (no host paths)."),
                BuildTab::Log => ("Copy compiler log", "Copy cleaned compiler log."),
                BuildTab::Manifest => ("Copy build manifest", "Copy build manifest JSON."),
            };
            let copy = quiet(ui, name, 28., false).on_hover_text(if copied { "Copied" } else { tip });
            if copied {
                text(ui.painter(), copy.rect.center(), Align2::CENTER_CENTER, "✔", 13., TEAL);
            } else {
                copy_icon(ui.painter(), copy.rect.center(), INK);
            }
            if copy.clicked()
                && let Some(report) = &self.report
            {
                let text = match self.tab {
                    BuildTab::Summary => report.ai_report(),
                    BuildTab::Log => {
                        if report.clean_log.is_empty() {
                            report.ai_report()
                        } else {
                            report.clean_log.clone()
                        }
                    }
                    BuildTab::Manifest => report.manifest_json.clone(),
                };
                ui.ctx().copy_text(text);
                self.copied_at = Some(Instant::now());
            }

            let sep = ui.allocate_exact_size(vec2(7., 16.), Sense::hover()).0;
            ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1_f32, rgb(0x33353b)));

            for (tab, label) in
                [(BuildTab::Manifest, "Manifest"), (BuildTab::Log, "Log"), (BuildTab::Summary, "Summary")]
            {
                choice_value(ui, &mut self.tab, tab, label);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        busy: bool,
        progress: (u8, String),
        suppress_busy: bool,
        stale: bool,
        wiring: bool,
        preview: bool,
        sketch_name: &str,
        top_banner: impl FnOnce(&mut Ui),
        jump: &mut Option<(String, usize)>,
        cancel: &mut bool,
    ) {
        top_banner(ui);
        if busy {
            if !suppress_busy {
                let (pct, stage) = if progress.1.is_empty() {
                    (progress.0.max(5), "Preparing build…".to_owned())
                } else {
                    progress
                };
                let accent = if pct >= 100 { TEAL } else { SIM };
                if progress_banner(ui, pct, accent, &stage, sketch_name, self.started.map(|t| t.elapsed()), true) {
                    *cancel = true;
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(80));
            // The simulation leaves room for what is known about the build.
            if self.report.is_none() {
                return;
            }
        }
        let Some(report) = self.report.as_ref() else {
            if stale {
                ui.colored_label(AMBER, "Previous snapshot");
            }
            show_idle(ui, wiring);
            return;
        };
        match self.tab {
            BuildTab::Summary => show_summary(ui, report, stale, preview, busy, jump),
            BuildTab::Log => show_log(ui, report, stale, wiring),
            BuildTab::Manifest => show_manifest(ui, report, stale, wiring),
        }
    }
}

/// Option A compact banner with a 3px bottom-edge progress bar.
pub(crate) fn progress_banner(
    ui: &mut Ui,
    percent: u8,
    accent: Color32,
    stage: &str,
    meta: &str,
    elapsed: Option<Duration>,
    cancel_enabled: bool,
) -> bool {
    let pct = percent.min(100);
    let mut cancelled = false;
    let resp = Frame::NONE
        .fill(rgb(0x1c1e22))
        .stroke(Stroke::new(1_f32, rgb(0x31353e)))
        .corner_radius(2)
        .inner_margin(Margin { left: 12, right: 10, top: 8, bottom: 10 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.));
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.;
                    let action_label = if pct >= 100 && stage == "Simulation running" { "Stop" } else { "Cancel" };
                    if ui
                        .add_enabled(
                            cancel_enabled,
                            Button::new(RichText::new(action_label).size(11.5).color(INK))
                                .fill(rgb(0x23252a))
                                .stroke(Stroke::new(1_f32, rgb(0x3b3d44)))
                                .corner_radius(2),
                        )
                        .clicked()
                    {
                        cancelled = true;
                    }
                    if let Some(d) = elapsed {
                        ui.label(RichText::new(format!("{:.1}s", d.as_secs_f32())).size(11.5).color(MUTED));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.;
                        ui.label(RichText::new(format!("{pct}%")).size(12.5).strong().color(accent));
                        ui.add(Label::new(RichText::new(stage).size(12.).color(INK)).truncate());
                        if !meta.is_empty() {
                            ui.add(Label::new(RichText::new(meta).size(11.5).color(MUTED)).truncate());
                        }
                    });
                });
            });
        });
    let rect = resp.response.rect;
    let track = Rect::from_min_max(
        pos2(rect.left() + 1., rect.bottom() - 4.),
        pos2(rect.right() - 1., rect.bottom() - 1.),
    );
    let p = ui.painter();
    p.rect_filled(track, CornerRadius { nw: 0, ne: 0, sw: 1, se: 1 }, rgb(0x252830));
    let fill_w = (track.width() * (pct as f32 / 100.)).max(if pct > 0 { 4. } else { 0. });
    let fill = Rect::from_min_size(track.min, vec2(fill_w.min(track.width()), track.height()));
    p.rect_filled(fill, CornerRadius { nw: 0, ne: 0, sw: 1, se: if pct >= 100 { 1 } else { 0 } }, accent);
    ui.add_space(6.);
    cancelled
}

fn show_idle(ui: &mut Ui, wiring: bool) {
    if wiring {
        ui.weak("Drag a part from the library, click two pins to wire. Run starts supported digital circuits.");
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.;
        for (key, desc) in [
            (Shortcut::Build, "Build sketch"),
            (Shortcut::Run, "Run live"),
            (Shortcut::Upload, "Program for the board"),
            (Shortcut::Check, "Check"),
        ] {
            let key = key.label(ui.ctx());
            if key.is_empty() {
                continue;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.;
                Frame::NONE
                    .fill(rgb(0x222429))
                    .stroke(Stroke::new(1_f32, rgb(0x35373d)))
                    .corner_radius(3)
                    .inner_margin(Margin::symmetric(5, 1))
                    .show(ui, |ui| {
                        ui.label(RichText::new(key).size(11.).color(rgb(0xd2d5dc)));
                    });
                ui.label(RichText::new(desc).size(12.).color(MUTED));
            });
        }
    });
}

fn show_summary(
    ui: &mut Ui,
    report: &BuildReport,
    stale: bool,
    preview: bool,
    running: bool,
    jump: &mut Option<(String, usize)>,
) {
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.;
        if running {
            // The memory fits below the banner of the simulation.
            ui.spacing_mut().item_spacing.y = 4.;
            ui.spacing_mut().interact_size.y = 20.;
        }
        let errors = report.diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
        let warnings = report.diagnostics.iter().filter(|d| d.severity == Severity::Warning).count();

        // Status line
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            if report.failed {
                let heading = if preview {
                    "Failed · sample diagnostics".to_owned()
                } else if report.stopped {
                    "✖ Simulation stopped".to_owned()
                } else if let Some(ms) = report.compile_ms {
                    format!("✖ Failed in {}", fmt_duration(ms))
                } else {
                    "✖ Build failed".to_owned()
                };
                ui.colored_label(Color32::LIGHT_RED, RichText::new(heading).strong());
                if !preview
                    && let Some(title) = &report.error_title
                    && errors == 0
                {
                    ui.colored_label(MUTED, title);
                }
            } else {
                let heading = match report.compile_ms {
                    Some(ms) => format!("✔ Built in {}", fmt_duration(ms)),
                    None => "✔ Build succeeded".to_owned(),
                };
                ui.colored_label(TEAL, RichText::new(heading).strong());
            }
            if !report.board.is_empty() {
                ui.label(RichText::new(&report.board).color(MUTED));
            }
            if errors > 0 || warnings > 0 {
                let mut parts = Vec::new();
                if errors > 0 {
                    parts.push(format!("{errors} {}", if errors == 1 { "error" } else { "errors" }));
                }
                if warnings > 0 {
                    parts.push(format!("{warnings} {}", if warnings == 1 { "warning" } else { "warnings" }));
                }
                let color = if errors > 0 { Color32::LIGHT_RED } else { rgb(0xe8b968) };
                ui.colored_label(color, parts.join(", "));
            }
            if stale {
                ui.colored_label(AMBER, "Previous snapshot");
            }
        });

        // Flash & RAM tabular rows (delta shown on hover)
        if report.flash.is_some() || report.ram.is_some() {
            ui.add_space(2.);
            if let Some(flash) = report.flash {
                memory_row(ui, "Flash", flash);
            }
            if let Some(ram) = report.ram {
                memory_row(ui, "RAM", ram);
            }
        } else if !report.failed
            && let Some(bytes) = report.flash_only
        {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Flash").color(MUTED));
                ui.label(fmt_bytes(bytes));
            });
        }
        if report.debugger {
            ui.label(RichText::new(DEBUGGER_BUILD).size(12.).color(MUTED));
        }

        // Clickable diagnostics (only when errors or warnings exist)
        if !report.diagnostics.is_empty() {
            ui.add_space(2.);
            let sep_rect = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover()).0;
            ui.painter().hline(sep_rect.x_range(), sep_rect.center().y, Stroke::new(1_f32, rgb(0x26282d)));
            ui.spacing_mut().item_spacing.y = 2.;
            for (idx, diag) in report.diagnostics.iter().enumerate() {
                let row_h = 22.;
                let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let clickable = diag.file.is_some() && diag.line.is_some();
                let res = if clickable { res.on_hover_cursor(CursorIcon::PointingHand) } else { res };
                if res.hovered() {
                    ui.painter().rect_filled(rect, 3., rgb(0x222429));
                }
                let p = ui.painter();
                let (sev_text, sev_color) = match diag.severity {
                    Severity::Error => ("error", Color32::LIGHT_RED),
                    Severity::Warning => ("warn", rgb(0xe8b968)),
                };
                let y = rect.center().y;
                text(p, pos2(rect.left() + 4., y), Align2::LEFT_CENTER, sev_text, 12., sev_color);
                let loc_x = rect.left() + 50.;
                let loc_w = if diag.location.is_empty() { 0. } else { 136_f32.min(rect.width() * 0.32) };
                if loc_w > 0. {
                    let loc_clip = Rect::from_min_max(pos2(loc_x, rect.top()), pos2(loc_x + loc_w, rect.bottom()));
                    text(
                        &p.with_clip_rect(loc_clip),
                        pos2(loc_x, y),
                        Align2::LEFT_CENTER,
                        &diag.location,
                        12.,
                        SIM,
                    );
                }
                let msg_x = loc_x + if loc_w > 0. { loc_w + 10. } else { 0. };
                let msg_clip = Rect::from_min_max(pos2(msg_x, rect.top()), pos2(rect.right() - 4., rect.bottom()));
                text(&p.with_clip_rect(msg_clip), pos2(msg_x, y), Align2::LEFT_CENTER, &diag.message, 12., INK);
                let full_tip = if diag.location.is_empty() {
                    diag.message.clone()
                } else {
                    format!("{}: {}", diag.location, diag.message)
                };
                if res.on_hover_text(full_tip).clicked()
                    && let (Some(file), Some(line)) = (&diag.file, diag.line)
                {
                    *jump = Some((file.clone(), line));
                }
                let _ = idx;
            }
        } else if report.failed && !report.clean_log.is_empty() {
            ui.add_space(2.);
            ui.add(Label::new(RichText::new(&report.clean_log).color(rgb(0xc3c5c9))).wrap());
        }
    });
}

fn memory_row(ui: &mut Ui, label: &str, stat: MemoryStat) {
    let row_h = 20.;
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
    let p = ui.painter();
    let y = rect.center().y;
    text(p, pos2(rect.left(), y), Align2::LEFT_CENTER, label, 12., MUTED);

    let bar_x = rect.left() + 52.;
    let bar_w = (rect.width() - 250.).clamp(80., 180.);
    let track = Rect::from_min_size(pos2(bar_x, y - 2.5), vec2(bar_w, 5.));
    p.rect_filled(track, 1., rgb(0x24262b));
    let fill_color = if stat.pct >= 90 {
        Color32::LIGHT_RED
    } else if stat.pct >= 75 {
        rgb(0xe8b968)
    } else {
        TEAL
    };
    let fill_w = (bar_w * (stat.pct.min(100) as f32 / 100.)).max(if stat.used > 0 { 3. } else { 0. });
    p.rect_filled(Rect::from_min_size(track.min, vec2(fill_w, 5.)), 1., fill_color);

    let pct_x = bar_x + bar_w + 12.;
    let pct_color = if stat.pct >= 75 { fill_color } else { INK };
    text(p, pos2(pct_x, y), Align2::LEFT_CENTER, &format!("{}%", stat.pct), 12., pct_color);
    let nums_x = pct_x + 40.;
    text(
        p,
        pos2(nums_x, y),
        Align2::LEFT_CENTER,
        &format!("{} / {}", fmt_bytes(stat.used), fmt_bytes(stat.max)),
        12.,
        INK,
    );

    let mut tip = format!("{} / {} bytes ({}%)", fmt_exact(stat.used), fmt_exact(stat.max), stat.pct);
    if let Some(free) = stat.free {
        let _ = write!(tip, " · {} bytes free", fmt_exact(free));
    }
    if let Some(delta) = stat.delta {
        let sign = if delta > 0 { "+" } else { "-" };
        let _ = write!(tip, " · {sign}{} vs previous build", fmt_bytes(delta.unsigned_abs()));
    }
    res.on_hover_text(tip);
}

fn show_log(ui: &mut Ui, report: &BuildReport, stale: bool, wiring: bool) {
    if stale {
        ui.colored_label(AMBER, "Previous snapshot");
    }
    let body = if report.clean_log.is_empty() { "No compiler output." } else { report.clean_log.as_str() };
    let mut area = ScrollArea::both();
    if wiring {
        area = area.scroll_bar_rect(ui.available_rect_before_wrap().shrink2(vec2(14., 0.)));
    }
    let scroll = area.auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.;
        for line in body.lines() {
            let color = if line.contains(": error:") || line.contains("fatal error:") {
                Color32::LIGHT_RED
            } else if line.contains(": warning:") {
                rgb(0xe8b968)
            } else if line.starts_with("Sketch uses ") || line.starts_with("Global variables use ") {
                TEAL
            } else {
                rgb(0xc3c5c9)
            };
            ui.add(Label::new(RichText::new(line).color(color)).extend());
        }
    });
    if wiring {
        scroll_ends(ui, scroll, false);
    }
}

fn show_manifest(ui: &mut Ui, report: &BuildReport, stale: bool, wiring: bool) {
    if stale {
        ui.colored_label(AMBER, "Previous snapshot");
    }
    let mut area = ScrollArea::both();
    if wiring {
        area = area.scroll_bar_rect(ui.available_rect_before_wrap().shrink2(vec2(14., 0.)));
    }
    let scroll = area.auto_shrink([false, false]).show(ui, |ui| {
        ui.add(Label::new(RichText::new(&report.manifest_json).color(rgb(0xc3c5c9))).extend());
    });
    if wiring {
        scroll_ends(ui, scroll, false);
    }
}

impl BuildReport {
    pub(super) fn parse(
        value: &Value,
        main_tab: &str,
        prev_board: Option<&str>,
        prev_flash: Option<u64>,
        prev_ram: Option<u64>,
        fallback_log: &str,
    ) -> Self {
        let failed = value["error"].is_string();
        let stopped = value["stopped"] == true;
        let error_title = value["error"].as_str().map(str::to_owned);
        let board = value["board"].as_str().unwrap_or_default().to_owned();
        let core = value["core"].as_str().unwrap_or_default().to_owned();
        let compile_ms = value["compile_ms"].as_u64();
        let flash_only = value["flash_bytes"].as_u64();

        let raw_log = value["compiler_output"]
            .as_str()
            .or_else(|| value["log"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_log);
        let clean_log = rewrite_sketch_paths(raw_log, main_tab);

        let debugger = value["debugger"] == true;
        let same_board = !debugger && !board.is_empty() && prev_board == Some(board.as_str());
        let flash = parse_flash_line(&clean_log).map(|mut m| {
            if same_board
                && let Some(prev) = prev_flash
                && m.used != prev
            {
                m.delta = Some(m.used as i64 - prev as i64);
            }
            m
        });
        let ram = parse_ram_line(&clean_log).map(|mut m| {
            if same_board
                && let Some(prev) = prev_ram
                && m.used != prev
            {
                m.delta = Some(m.used as i64 - prev as i64);
            }
            m
        });
        let diagnostics = parse_diagnostics(&clean_log, main_tab);

        let mut manifest_value = value.clone();
        if let Some(obj) = manifest_value.as_object_mut() {
            obj.remove("compiler_output");
            obj.remove("build_args");
        }
        let manifest_json = format!("{manifest_value:#}");

        Self {
            failed,
            stopped,
            error_title,
            board,
            core,
            compile_ms,
            flash,
            ram,
            flash_only,
            debugger,
            diagnostics,
            clean_log,
            manifest_json,
        }
    }

    /// One line for the chat. A build that the person cancelled says nothing about the project.
    pub(super) fn outcome(&self, cancelled: bool) -> Option<Build> {
        let count = |severity, name: &str| match self.diagnostics.iter().filter(|d| d.severity == severity).count()
        {
            0 => None,
            1 => Some(format!("1 {name}")),
            n => Some(format!("{n} {name}s")),
        };
        if self.failed && !self.stopped {
            if cancelled {
                return None;
            }
            let first = self.diagnostics.iter().find(|d| d.severity == Severity::Error);
            let reason = match first {
                Some(d) if d.location.is_empty() => d.message.clone(),
                Some(d) => format!("{} {}", d.location, d.message),
                None => self.error_title.as_deref()?.lines().next()?.to_owned(),
            };
            let reason = reason.chars().take(200).collect();
            let detail: Vec<_> = count(Severity::Error, "error").into_iter().chain([reason]).collect();
            return Some(Build::Failed(detail.join(" · ")));
        }
        let warnings = count(Severity::Warning, "warning").unwrap_or_else(|| "no warnings".into());
        let stopped = (self.stopped && !cancelled).then(|| "the simulation ended with an error".to_owned());
        Some(Build::Built([warnings].into_iter().chain(stopped).collect::<Vec<_>>().join(" · ")))
    }

    pub(super) fn ai_report(&self) -> String {
        let mut out = String::new();
        if !self.board.is_empty() {
            let _ = write!(out, "Board: {}", self.board);
            if !self.core.is_empty() {
                let _ = write!(out, " ({})", self.core);
            }
            out.push('\n');
        }
        let status = match (self.failed, self.stopped) {
            (_, true) => "Simulation stopped",
            (true, _) => "Build failed",
            _ => "Build succeeded",
        };
        match self.compile_ms {
            Some(ms) => {
                let _ = writeln!(out, "Status: {status} in {}", fmt_duration(ms));
            }
            None => {
                let _ = writeln!(out, "Status: {status}");
            }
        }
        if let Some(flash) = self.flash {
            let _ =
                write!(out, "Flash: {} / {} bytes ({}%", fmt_exact(flash.used), fmt_exact(flash.max), flash.pct);
            if let Some(free) = flash.free {
                let _ = write!(out, ", {} bytes free", fmt_exact(free));
            }
            out.push_str(")\n");
        } else if let Some(bytes) = self.flash_only {
            let _ = writeln!(out, "Flash: {} bytes", fmt_exact(bytes));
        }
        if let Some(ram) = self.ram {
            let _ =
                write!(out, "RAM (globals): {} / {} bytes ({}%", fmt_exact(ram.used), fmt_exact(ram.max), ram.pct);
            if let Some(free) = ram.free {
                let _ = write!(out, ", {} bytes free", fmt_exact(free));
            }
            out.push_str(")\n");
        }
        if self.debugger {
            let _ = writeln!(out, "{DEBUGGER_BUILD}");
        }
        if !self.diagnostics.is_empty() {
            out.push_str("Diagnostics:\n");
            for d in &self.diagnostics {
                let sev = match d.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                };
                if d.location.is_empty() {
                    let _ = writeln!(out, "- {sev}: {}", d.message);
                } else {
                    let _ = writeln!(out, "- {}: {sev}: {}", d.location, d.message);
                }
            }
        } else if let Some(err) = &self.error_title {
            let _ = writeln!(out, "Error: {err}");
        }
        out.trim_end().to_owned()
    }
}

fn rewrite_sketch_paths(raw: &str, main_tab: &str) -> String {
    let target = if main_tab.is_empty() { "blink.ino" } else { main_tab };
    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        // Windows separates the folders of a path in its own way.
        let windows = line.starts_with("<sketch>\\") || line.starts_with("<work>\\");
        let end = line.find(": ").filter(|_| windows).unwrap_or_default();
        out.push_str(&line[..end].replace('\\', "/"));
        out.push_str(&line[end..]);
    }
    // The files of a library have the names of their tabs.
    out.replace("<sketch>/blink.ino", target).replace("<sketch>/", "").replace("<work>/libraries/", "libraries/")
}

fn parse_first_u64(s: &str) -> Option<u64> {
    s.split(|c: char| !c.is_ascii_digit()).find(|tok| !tok.is_empty())?.parse().ok()
}

fn parse_flash_line(log: &str) -> Option<MemoryStat> {
    let line = log.lines().find(|l| l.starts_with("Sketch uses "))?;
    let used = parse_first_u64(line.strip_prefix("Sketch uses ")?)?;
    let max = parse_first_u64(line.split_once("Maximum is ")?.1)?;
    if max == 0 {
        return None;
    }
    let pct = ((used.saturating_mul(100)) / max).min(100) as u8;
    Some(MemoryStat { used, max, pct, free: Some(max.saturating_sub(used)), delta: None })
}

fn parse_ram_line(log: &str) -> Option<MemoryStat> {
    let line = log.lines().find(|l| l.starts_with("Global variables use "))?;
    let used = parse_first_u64(line.strip_prefix("Global variables use ")?)?;
    let max = parse_first_u64(line.split_once("Maximum is ")?.1)?;
    if max == 0 {
        return None;
    }
    let free =
        line.split_once("leaving ").and_then(|(_, rest)| parse_first_u64(rest)).or(Some(max.saturating_sub(used)));
    let pct = ((used.saturating_mul(100)) / max).min(100) as u8;
    Some(MemoryStat { used, max, pct, free, delta: None })
}

fn parse_diagnostics(log: &str, main_tab: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in log.lines() {
        let trimmed = line.trim();
        let (prefix, severity, message) = if let Some((p, m)) = trimmed.split_once(": error:") {
            (p, Severity::Error, m.trim())
        } else if let Some((p, m)) = trimmed.split_once(": fatal error:") {
            (p, Severity::Error, m.trim())
        } else if let Some((p, m)) = trimmed.split_once(": warning:") {
            (p, Severity::Warning, m.trim())
        } else {
            continue;
        };
        if message.is_empty() {
            continue;
        }
        let mut parts = prefix.split(':');
        let raw_file = embedded_lab::desktop::debug::direct(parts.next().unwrap_or_default().trim());
        let line_no = parts.next().and_then(|s| s.parse::<usize>().ok());
        let col_no = parts.next().and_then(|s| s.parse::<usize>().ok());
        let file = (!raw_file.is_empty())
            .then(|| if raw_file == "blink.ino" && !main_tab.is_empty() { main_tab.to_owned() } else { raw_file });
        let location = match (&file, line_no, col_no) {
            (Some(f), Some(l), Some(c)) => format!("{f}:{l}:{c}"),
            (Some(f), Some(l), None) => format!("{f}:{l}"),
            (Some(f), None, _) => f.clone(),
            _ => String::new(),
        };
        let diag =
            Diagnostic { severity, file, line: line_no, column: col_no, location, message: message.to_owned() };
        if out.last() != Some(&diag) {
            out.push(diag);
        }
    }
    out
}

fn fmt_duration(ms: u64) -> String {
    if ms >= 1000 { format!("{:.1}s", ms as f64 / 1000.) } else { format!("{ms}ms") }
}

pub(crate) fn fmt_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.2} MB", bytes as f64 / 1_000_000.)
    } else if bytes >= 10_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.)
    } else {
        format!("{} B", fmt_exact(bytes))
    }
}

fn fmt_exact(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_esp32_memory_deltas_and_diagnostics() {
        let log = "\
<sketch>/blink.ino:9:3: warning: unused variable 'x' [-Wunused-variable]
<sketch>/sensor.cpp:42:9: error: 'foo' was not declared in this scope
Sketch uses 269424 bytes (20%) of program storage space. Maximum is 1310720 bytes.
Global variables use 20288 bytes (6%) of dynamic memory, leaving 307392 bytes for local variables. Maximum is 327680 bytes.";
        let val = json!({
            "board": "esp32:esp32:esp32",
            "core": "esp32:esp32@3.3.12",
            "compile_ms": 1824,
            "flash_bytes": 269424,
            "compiler_output": log,
        });
        let report =
            BuildReport::parse(&val, "Untitled.ino", Some("esp32:esp32:esp32"), Some(269012), Some(20320), "");
        assert!(!report.failed);
        assert_eq!(report.flash.unwrap().used, 269424);
        assert_eq!(report.flash.unwrap().pct, 20);
        assert_eq!(report.flash.unwrap().delta, Some(412));
        assert_eq!(report.ram.unwrap().used, 20288);
        assert_eq!(report.ram.unwrap().free, Some(307392));
        assert_eq!(report.ram.unwrap().delta, Some(-32));
        assert_eq!(report.diagnostics.len(), 2);
        assert_eq!(report.diagnostics[0].location, "Untitled.ino:9:3");
        assert_eq!(report.diagnostics[0].severity, Severity::Warning);
        assert_eq!(report.diagnostics[1].location, "sensor.cpp:42:9");
        assert_eq!(report.diagnostics[1].severity, Severity::Error);
        assert!(!report.manifest_json.contains("compiler_output"));
        let ai = report.ai_report();
        assert!(ai.contains("Board: esp32:esp32:esp32 (esp32:esp32@3.3.12)"), "{ai}");
        assert!(ai.contains("Flash: 269,424 / 1,310,720 bytes (20%"), "{ai}");
        assert!(ai.contains("Untitled.ino:9:3: warning: unused variable 'x'"), "{ai}");
        assert!(!ai.contains("<sketch>"), "{ai}");
    }

    #[test]
    fn places_are_tabs_of_the_project() {
        let log = "<work>/libraries/Servo/src/Servo.cpp:3:1: error: one\n\
            <work>\\libraries\\Servo\\src\\a.h:4:2: warning: two \\ three\n<sketch>\\blink.ino:5:6: error: four\n\
            <sketch>/src/deep/../../pins.hpp:7:8: error: five\n<tools>/core/Arduino.h:9:9: note: C:\\x\n";
        let clean = rewrite_sketch_paths(log, "Lamp.ino");
        let places: Vec<_> = parse_diagnostics(&clean, "Lamp.ino")
            .into_iter()
            .map(|d| (d.file.unwrap(), d.line.unwrap(), d.column.unwrap(), d.message))
            .collect();
        let expected = [
            ("libraries/Servo/src/Servo.cpp", 3, 1, "one"),
            ("libraries/Servo/src/a.h", 4, 2, "two \\ three"),
            ("Lamp.ino", 5, 6, "four"),
            ("pins.hpp", 7, 8, "five"),
        ];
        assert_eq!(places, expected.map(|(file, line, column, text)| (file.into(), line, column, text.into())));
        assert!(clean.ends_with("C:\\x\n"));
    }

    #[test]
    fn a_debugger_build_is_not_compared_with_normal_ones() {
        let build = |debugger: bool, used: u64| {
            json!({"board":"arduino:avr:uno","debugger":debugger,"compiler_output":format!(
                "Sketch uses {used} bytes (3%) of program storage space. Maximum is 32256 bytes.")})
        };
        let mut view = BuildView::default();
        let mut change = |value: &Value| {
            view.update(value, "Untitled.ino", "");
            let report = view.report.as_ref().unwrap();
            assert_eq!(report.ai_report().contains(DEBUGGER_BUILD), value["debugger"] == true);
            report.flash.unwrap().delta
        };
        assert_eq!(change(&build(false, 1000)), None);
        assert_eq!(change(&build(true, 1600)), None);
        assert_eq!(change(&build(false, 1010)), Some(10));
    }

    #[test]
    fn a_running_simulation_stands_above_the_memory_of_its_build() {
        let built = json!({"board":"arduino:avr:uno","compile_ms":1700,"compiler_output":
            "Sketch uses 7096 bytes (21%) of program storage space. Maximum is 32256 bytes.\n\
             Global variables use 314 bytes (15%) of dynamic memory, leaving 1734 bytes for local variables. \
             Maximum is 2048 bytes."});
        let mut view = BuildView { started: Some(Instant::now()), ..BuildView::default() };
        (view.prev_board, view.prev_flash) = (Some("arduino:avr:uno".into()), Some(7000));
        let ctx = Context::default();
        setup(&ctx);
        let texts = |view: &mut BuildView, percent, stage: &str| {
            // The room in the panel at its first height.
            let room = Rect::from_min_size(Pos2::ZERO, vec2(838., 132.));
            let out = ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let ui = &mut pane(ui, room, "output-body");
                    let progress = (percent, stage.to_owned());
                    let (jump, cancel) = (&mut None, &mut false);
                    view.show(ui, true, progress, false, false, false, false, "Lamp.ino", |_| {}, jump, cancel);
                });
            });
            let texts = crate::tests::text_shapes(out).filter(|(_, at, clip)| clip.contains_rect(*at));
            texts.map(|(text, ..)| text).collect::<Vec<_>>().join("\n")
        };
        let text = texts(&mut view, 60, "Compiling libraries…");
        assert!(text.contains("Compiling libraries…") && !text.contains("Flash"), "{text}");
        view.built(&built, "Lamp.ino");
        let text = texts(&mut view, 100, "Simulation running");
        let expected = ["Simulation running", "Stop", "✔ Built in 1.7s", "Flash", "21%", "RAM", "15%"];
        assert!(expected.iter().all(|part| text.contains(part)), "{text}");
        assert!(view.started.is_some(), "the time goes on");
        // The end of the run still compares with the build before it.
        view.update(&built, "Lamp.ino", "");
        assert_eq!(view.report.unwrap().flash.unwrap().delta, Some(96));
    }

    #[test]
    fn a_stopped_simulation_is_not_called_a_failed_build() {
        let report = |stopped: bool| {
            let value = json!({"error":"Floating input on D2.","log":"","stopped":stopped});
            BuildReport::parse(&value, "Untitled.ino", None, None, None, "").ai_report()
        };
        assert_eq!(report(true), "Status: Simulation stopped\nError: Floating input on D2.");
        assert_eq!(report(false), "Status: Build failed\nError: Floating input on D2.");
    }

    #[test]
    fn a_cancelled_build_says_nothing_but_a_cancelled_simulation_was_built() {
        let outcome = |value: Value, cancelled| {
            BuildReport::parse(&value, "Untitled.ino", None, None, None, "").outcome(cancelled)
        };
        let stop = |stopped| json!({"error":"cancelled","log":"","stopped":stopped});
        assert_eq!(outcome(stop(false), true), None);
        assert_eq!(outcome(stop(true), true), Some(Build::Built("no warnings".into())));
        assert_eq!(outcome(stop(false), false), Some(Build::Failed("cancelled".into())));
        let long = outcome(json!({"error":"µ".repeat(5000)}), false);
        assert!(matches!(long, Some(Build::Failed(text)) if text.chars().count() == 200));
    }
}
