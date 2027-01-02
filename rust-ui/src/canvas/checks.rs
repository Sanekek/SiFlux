//! Circuit diagnostics toolbar pill, filterable checks popover, and gentle canvas pulse state.
use super::review::REMOVED;
use super::*;
use embedded_lab::desktop::{
    Issue, IssueSeverity,
    analog::{Check, Finding, Problem, Severity},
};
use std::time::Duration;

/// Clear, readable red and amber tints for error and warning blinking.
pub(super) const ERROR_TINT: Color32 = rgb(0xff5c6c);
const WARNING_TINT: Color32 = rgb(0xf0be68);
const ERROR_PERIOD: f64 = 1.35;
const WARNING_PERIOD: f64 = 1.75;
const LOCATE_DURATION: f64 = 2.0;
const REPAINT_STEP: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Errors,
    Warnings,
    Unwired,
}

impl Filter {
    fn matches(self, severity: IssueSeverity) -> bool {
        match self {
            Self::All => true,
            Self::Errors => severity == IssueSeverity::Error,
            Self::Warnings => severity == IssueSeverity::Warning,
            Self::Unwired => severity == IssueSeverity::Incomplete,
        }
    }
}

#[derive(Default)]
pub(super) struct Checks {
    issues: Vec<Issue>,
    /// Targets of each issue resolved through `pin_aliases` onto the diagram's active pin names.
    resolved_targets: Vec<Vec<String>>,
    part_severity: BTreeMap<String, IssueSeverity>,
    pin_severity: BTreeMap<String, IssueSeverity>,
    mark_severity: BTreeMap<String, IssueSeverity>,
    mark_issue: BTreeMap<String, usize>,
    wire_severity: Vec<Option<IssueSeverity>>,
    wire_issue: Vec<Option<usize>>,
    pub open: bool,
    popup_id: Option<Id>,
    filter: Filter,
    hovered_issue: Option<usize>,
    locate: Option<(Vec<String>, f64)>,
    focus_area: Option<Rect>,
    popover_rect: Option<Rect>,
    /// Suppresses canvas click/drag until the pointer press that dismissed the popover is released.
    suppress_pointer: bool,
    /// True only while rendered in the interactive editor (not diff snapshots or live runs).
    pub active: bool,
}

fn severity_color(severity: IssueSeverity) -> Color32 {
    match severity {
        IssueSeverity::Error => REMOVED,
        IssueSeverity::Warning => AMBER,
        IssueSeverity::Incomplete => MUTED,
    }
}

fn bump(map: &mut BTreeMap<String, IssueSeverity>, key: String, severity: IssueSeverity) {
    map.entry(key).and_modify(|current| *current = (*current).max(severity)).or_insert(severity);
}

fn owner(target: &str) -> &str {
    target.split_once('.').map_or(target, |(id, _)| id)
}

/// Maps a board pin target such as `uno.D14` to its active alias (`uno.A0`) if that is what the diagram wires.
fn resolve_target(info: &Value, diagram: &Diagram, target: &str) -> String {
    if let Some(label) = target.strip_prefix("uno.")
        && !diagram.pins.contains_key(target)
        && let Some(alias) = info["pin_aliases"][label].as_str()
    {
        let aliased = format!("uno.{alias}");
        if diagram.pins.contains_key(&aliased) {
            return aliased;
        }
    }
    target.to_owned()
}

fn display_target(info: &Value, target: &str) -> String {
    if let Some(label) = target.strip_prefix("uno.") { printed(info, label).to_owned() } else { target.to_owned() }
}

/// Short label for the right-aligned locate chip of an issue row.
fn target_chip(info: &Value, targets: &[String]) -> String {
    match targets {
        [] => String::new(),
        [only] => display_target(info, only),
        [a, b] => {
            let (oa, ob) = (owner(a), owner(b));
            if oa == ob && oa != "uno" {
                oa.to_owned()
            } else {
                format!("{} · {}", display_target(info, a), display_target(info, b))
            }
        }
        many => {
            let first_owner = owner(&many[0]);
            if first_owner != "uno" && many.iter().all(|t| owner(t) == first_owner) {
                first_owner.to_owned()
            } else {
                display_target(info, &many[0])
            }
        }
    }
}

/// Converts a non-note `Bench::check` finding into a unified `Issue`, attaching connected load parts
/// from `check.lines` so pin overcurrent highlights both the pin, the wire, and the driven part.
fn finding_to_issue(check: &Check, finding: &Finding) -> Option<Issue> {
    let severity = match finding.severity {
        Severity::Error => IssueSeverity::Error,
        Severity::Warning => IssueSeverity::Warning,
        Severity::Note => return None,
    };
    if finding.problem == Problem::Unwired {
        return None;
    }
    let mut targets = vec![];
    if !finding.subject.is_empty() && finding.subject != "uno" {
        targets.push(finding.subject.clone());
    }
    if finding.problem == Problem::PinCurrent && finding.subject.starts_with("uno.") {
        for line in &check.lines {
            if line.pin.as_deref() == Some(finding.subject.as_str()) {
                for part in &line.parts {
                    let id = owner(part);
                    if id != "uno" && !targets.iter().any(|t| t == id || owner(t) == id) {
                        targets.push(id.to_owned());
                    }
                }
            }
        }
    }
    Some(Issue { severity, targets, title: finding.text.clone(), fix: finding.fix.clone() })
}

/// Merges `design::describe` issues with `Bench::check` electrical findings, dropping duplicates
/// where both systems flag the same root cause.
fn merge_issues(mut base: Vec<Issue>, bench: Option<&Check>) -> Vec<Issue> {
    let Some(check) = bench else {
        base.sort_by_key(|issue| std::cmp::Reverse(issue.severity));
        return base;
    };
    let mut electrical = vec![];
    for finding in &check.findings {
        let Some(issue) = finding_to_issue(check, finding) else { continue };
        let subject_owner = owner(&finding.subject);
        let dup_short = matches!(finding.problem, Problem::Short | Problem::Unsolved)
            && base.iter().any(|existing| {
                existing.severity == IssueSeverity::Error
                    && (finding.subject.is_empty()
                        || finding.subject == "uno"
                        || existing
                            .targets
                            .iter()
                            .any(|t| t == &finding.subject || owner(t) == subject_owner || t.starts_with("uno.")))
            });
        let dup_reverse = finding.problem == Problem::ReverseVoltage
            && base.iter().any(|existing| {
                existing.severity == IssueSeverity::Error
                    && existing.targets.iter().any(|t| owner(t) == subject_owner)
            });
        let dup_floating = finding.problem == Problem::Floating
            && base.iter().any(|existing| {
                existing.severity == IssueSeverity::Warning
                    && existing.targets.iter().any(|t| t == &finding.subject)
                    && existing.title.contains("pull")
            });
        if dup_short || dup_reverse || dup_floating {
            continue;
        }
        // If electrical analysis flags overcurrent on a pin/part, drop the less-specific
        // digital warning that only says "<part> needs a series resistor".
        if matches!(finding.problem, Problem::PinCurrent | Problem::PartCurrent) {
            base.retain(|existing| {
                !(existing.severity == IssueSeverity::Warning
                    && existing.title.ends_with("needs a series resistor")
                    && existing.targets.iter().any(|t| {
                        let id = owner(t);
                        issue.targets.iter().any(|bt| owner(bt) == id)
                    }))
            });
        }
        electrical.push(issue);
    }
    base.extend(electrical);
    base.sort_by_key(|issue| std::cmp::Reverse(issue.severity));
    base
}

impl Checks {
    pub fn refresh(&mut self, info: &Value, diagram: &Diagram, bench: Option<&Check>) {
        self.issues = merge_issues(embedded_lab::desktop::issues(info), bench);
        self.resolved_targets = self
            .issues
            .iter()
            .map(|issue| issue.targets.iter().map(|t| resolve_target(info, diagram, t)).collect())
            .collect();
        self.part_severity.clear();
        self.pin_severity.clear();
        self.mark_severity.clear();
        self.mark_issue.clear();
        self.wire_severity = vec![None; diagram.wires.len()];
        self.wire_issue = vec![None; diagram.wires.len()];
        self.hovered_issue = None;
        if self.issues.is_empty() {
            self.open = false;
            self.popover_rect = None;
            self.filter = Filter::All;
            self.locate = None;
            return;
        }
        if !self.issues.iter().any(|issue| self.filter.matches(issue.severity)) {
            self.filter = Filter::All;
        }
        let nets: Vec<BTreeSet<&str>> = info["nets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .map(|net| net.iter().filter_map(Value::as_str).collect())
            .collect();

        for (index, issue) in self.issues.iter().enumerate() {
            let targets = &self.resolved_targets[index];
            if issue.severity == IssueSeverity::Incomplete {
                continue;
            }
            for target in targets {
                if target.contains('.') {
                    bump(&mut self.pin_severity, target.clone(), issue.severity);
                    let id = owner(target);
                    if id != "uno" {
                        bump(&mut self.part_severity, id.to_owned(), issue.severity);
                    }
                } else if target != "uno" {
                    bump(&mut self.part_severity, target.clone(), issue.severity);
                }
            }

            // Highlight wires on nets shared by 2+ targets (e.g. rail/pin shorts),
            // or wires directly touching a targeted endpoint or part.
            let shared_nets: Vec<usize> = nets
                .iter()
                .enumerate()
                .filter(|(_, net)| targets.iter().filter(|t| net.contains(t.as_str())).count() >= 2)
                .map(|(i, _)| i)
                .collect();

            for (wire_idx, pair) in diagram.wires.iter().enumerate() {
                let on_shared_net = shared_nets.iter().any(|&net_idx| {
                    nets[net_idx].contains(pair[0].as_str()) || nets[net_idx].contains(pair[1].as_str())
                });
                let touches_target = targets.iter().any(|target| {
                    if target.contains('.') {
                        pair[0] == *target || pair[1] == *target
                    } else {
                        target != "uno" && (owner(&pair[0]) == target || owner(&pair[1]) == target)
                    }
                });
                if on_shared_net || touches_target {
                    let replace = self.wire_severity[wire_idx].is_none_or(|cur| issue.severity > cur);
                    if replace {
                        self.wire_severity[wire_idx] = Some(issue.severity);
                        self.wire_issue[wire_idx] = Some(index);
                    }
                }
            }

            // Highlight supply marks (5V / 3V3 / GND symbols that replace single-rail wires)
            // when their terminal, part, or rail is targeted by an error/warning.
            for (pin, mark) in &diagram.marks {
                let rail_pin = format!("uno.{}", mark.rail);
                let hits_mark = targets.iter().any(|target| {
                    target == pin
                        || target == &rail_pin
                        || (!target.contains('.') && target != "uno" && owner(pin) == target)
                });
                if hits_mark {
                    let replace = self.mark_severity.get(pin).is_none_or(|&cur| issue.severity > cur);
                    if replace {
                        self.mark_severity.insert(pin.clone(), issue.severity);
                        self.mark_issue.insert(pin.clone(), index);
                    }
                }
            }
        }
    }

    pub fn close(&mut self, ctx: &Context) {
        if let Some(id) = self.popup_id {
            Popup::close_id(ctx, id);
        }
        self.open = false;
        self.hovered_issue = None;
        self.popover_rect = None;
    }

    #[cfg(test)]
    pub fn popup_id_for_test(&self) -> Option<Id> {
        self.popup_id
    }

    #[cfg(test)]
    pub fn popover_rect_for_test(&self) -> Option<Rect> {
        self.popover_rect
    }

    #[cfg(test)]
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let mut errors = 0;
        let mut warnings = 0;
        let mut incomplete = 0;
        for issue in &self.issues {
            match issue.severity {
                IssueSeverity::Error => errors += 1,
                IssueSeverity::Warning => warnings += 1,
                IssueSeverity::Incomplete => incomplete += 1,
            }
        }
        (errors, warnings, incomplete)
    }

    pub fn has_pulse(&self) -> bool {
        !self.part_severity.is_empty()
            || !self.pin_severity.is_empty()
            || !self.mark_severity.is_empty()
            || self.wire_severity.iter().any(Option::is_some)
    }

    pub fn advance(&mut self, ctx: &Context, active: bool) {
        self.active = active;
        let now = ctx.input(|i| i.time);
        if self.locate.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.locate = None;
        }
        if self.suppress_pointer && !ctx.input(|i| i.pointer.any_down()) {
            self.suppress_pointer = false;
        }
        if cfg!(test) || !active {
            return;
        }
        if self.has_pulse() {
            ctx.request_repaint_after(REPAINT_STEP);
        } else if let Some((_, until)) = &self.locate {
            // Static locate highlight needs only one wakeup when it expires.
            ctx.request_repaint_after(Duration::from_secs_f64((*until - now).max(0.01)));
        }
    }

    /// Breathing blend factor (`0..=1`) and tint color for an error or warning.
    pub fn pulse(&self, time: f64, severity: IssueSeverity) -> Option<(Color32, f32)> {
        let wave = |period: f64| {
            let phase = (time * std::f64::consts::TAU / period).cos() as f32;
            0.5 - 0.5 * phase
        };
        match severity {
            IssueSeverity::Error => Some((ERROR_TINT, 0.20 + 0.62 * wave(ERROR_PERIOD))),
            IssueSeverity::Warning => Some((WARNING_TINT, 0.16 + 0.56 * wave(WARNING_PERIOD))),
            IssueSeverity::Incomplete => None,
        }
    }

    pub fn part_pulse(&self, time: f64, id: &str) -> Option<(Color32, f32)> {
        if self.is_located(time, id) {
            return match self.part_severity.get(id).copied() {
                Some(IssueSeverity::Error) => Some((ERROR_TINT, 0.85)),
                Some(IssueSeverity::Warning) => Some((WARNING_TINT, 0.78)),
                _ => Some((SELECTED, 0.65)),
            };
        }
        let &severity = self.part_severity.get(id)?;
        self.pulse(time, severity)
    }

    pub fn pin_pulse(&self, time: f64, pin: &str) -> Option<(Color32, f32)> {
        if self.is_located(time, pin) {
            return match self.pin_severity.get(pin).copied() {
                Some(IssueSeverity::Error) => Some((ERROR_TINT, 0.85)),
                Some(IssueSeverity::Warning) => Some((WARNING_TINT, 0.78)),
                _ => Some((SELECTED, 0.68)),
            };
        }
        let &severity = self.pin_severity.get(pin)?;
        self.pulse(time, severity)
    }

    pub fn mark_pulse(&self, time: f64, pin: &str) -> Option<(Color32, f32)> {
        if self.is_located(time, pin) {
            return match self.mark_severity.get(pin).copied() {
                Some(IssueSeverity::Error) => Some((ERROR_TINT, 0.85)),
                Some(IssueSeverity::Warning) => Some((WARNING_TINT, 0.78)),
                _ => Some((SELECTED, 0.65)),
            };
        }
        let &severity = self.mark_severity.get(pin)?;
        self.pulse(time, severity)
    }

    pub fn wire_pulse(&self, time: f64, wire_idx: usize) -> Option<(Color32, f32)> {
        let severity = self.wire_severity.get(wire_idx).copied().flatten()?;
        self.pulse(time, severity)
    }

    pub fn is_located(&self, now: f64, id_or_pin: &str) -> bool {
        let matches = |targets: &[String]| {
            targets.iter().any(|target| {
                target == id_or_pin
                    || (!id_or_pin.contains('.') && id_or_pin != "uno" && owner(target) == id_or_pin)
            })
        };
        if let Some(idx) = self.hovered_issue
            && let Some(targets) = self.resolved_targets.get(idx)
            && matches(targets)
        {
            return true;
        }
        self.locate.as_ref().is_some_and(|(targets, until)| now < *until && matches(targets))
    }

    pub fn take_focus_area(&mut self) -> Option<Rect> {
        self.focus_area.take()
    }

    /// True when the pointer is over the open popover or still held from dismissing it.
    pub fn blocks_pointer(&self, pos: Option<Pos2>) -> bool {
        self.suppress_pointer
            || (self.open && pos.zip(self.popover_rect).is_some_and(|(pt, rect)| rect.contains(pt)))
    }

    /// Hover tooltip lookup for a pin (errors and warnings only — unwired parts show no hover hints).
    pub fn issue_for_pin(&self, pin: &str) -> Option<&Issue> {
        self.resolved_targets
            .iter()
            .enumerate()
            .find(|(idx, targets)| {
                self.issues[*idx].severity != IssueSeverity::Incomplete && targets.iter().any(|t| t == pin)
            })
            .map(|(idx, _)| &self.issues[idx])
            .or_else(|| {
                let id = owner(pin);
                (id != "uno").then(|| self.issue_for_part(id)).flatten()
            })
    }

    /// Hover tooltip lookup for a part (errors and warnings only — unwired parts show no hover hints).
    pub fn issue_for_part(&self, id: &str) -> Option<&Issue> {
        if id == "uno" {
            return None;
        }
        self.resolved_targets
            .iter()
            .enumerate()
            .find(|(idx, targets)| {
                self.issues[*idx].severity != IssueSeverity::Incomplete
                    && targets.iter().any(|t| t == id || owner(t) == id)
            })
            .map(|(idx, _)| &self.issues[idx])
    }

    pub fn issue_for_mark(&self, pin: &str) -> Option<&Issue> {
        self.mark_issue
            .get(pin)
            .and_then(|&idx| self.issues.get(idx))
            .filter(|issue| issue.severity != IssueSeverity::Incomplete)
            .or_else(|| self.issue_for_pin(pin))
    }

    pub fn issue_for_wire(&self, wire_idx: usize) -> Option<&Issue> {
        let idx = self.wire_issue.get(wire_idx).copied().flatten()?;
        self.issues.get(idx)
    }

    /// Finds a blinking wire near `point` (in diagram space) for hover tooltips.
    pub fn wire_at(&self, routes: &Routes, point: Pos2, z: f32) -> Option<usize> {
        let reach = (8. / z).clamp(5., 18.);
        let mut best: Option<(usize, f32)> = None;
        for (idx, path) in routes.paths.iter().enumerate() {
            if self.wire_issue.get(idx).copied().flatten().is_none() || path.len() < 2 {
                continue;
            }
            if let Some(&bounds) = routes.bounds.get(idx)
                && !bounds.expand(reach).contains(point)
            {
                continue;
            }
            for seg in path.windows(2) {
                let d = segment_distance(point, seg[0], seg[1]);
                if d <= reach && best.is_none_or(|(_, prev)| d < prev) {
                    best = Some((idx, d));
                }
            }
        }
        best.map(|(idx, _)| idx)
    }
}

fn segment_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 <= 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0., 1.);
    p.distance(a + ab * t)
}

fn paint_chevron(p: &Painter, center: Pos2, open: bool, color: Color32) {
    let dy = if open { -1.8 } else { 1.8 };
    let stroke = Stroke::new(1.3_f32, color);
    p.add(Shape::line(vec![center + vec2(-3.5, -dy), center + vec2(0., dy), center + vec2(3.5, -dy)], stroke));
}

impl Canvas {
    /// Structured diagnostics for the current circuit.
    #[cfg(test)]
    pub fn issues(&self) -> &[Issue] {
        self.checks.issues()
    }

    /// Toolbar status pill (centered in `area`) and its clickable checks popover.
    pub(super) fn checks_pill(&mut self, ui: &mut Ui, area: Rect) {
        if self.checks.issues.is_empty() || area.width() < 44. {
            self.checks.close(ui.ctx());
            return;
        }
        let (errors, warnings, incomplete) = self.checks.counts();
        let worst = self.checks.issues[0].severity;
        let font = FontId::monospace(11.5);
        let text_width = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), INK).size().x;

        let build_segments = |short: bool| -> Vec<(Color32, String)> {
            let mut segs = vec![];
            if errors > 0 {
                let label = if short {
                    format!("{errors} err")
                } else if errors == 1 {
                    "1 error".into()
                } else {
                    format!("{errors} errors")
                };
                segs.push((REMOVED, label));
            }
            if warnings > 0 {
                let label = if short {
                    format!("{warnings} warn")
                } else if warnings == 1 {
                    "1 warning".into()
                } else {
                    format!("{warnings} warnings")
                };
                segs.push((AMBER, label));
            }
            if incomplete > 0 {
                let label = if short { format!("{incomplete}") } else { format!("{incomplete} unwired") };
                segs.push((MUTED, label));
            }
            segs
        };

        let measure = |segs: &[(Color32, String)]| -> f32 {
            let body: f32 = segs.iter().map(|(_, s)| 11. + text_width(s)).sum();
            let seps = segs.len().saturating_sub(1) as f32 * 14.;
            16. + body + seps + 14.
        };

        let full = build_segments(false);
        let compact = build_segments(true);
        let total = self.checks.issues.len();
        let minimal = vec![(severity_color(worst), format!("{total}"))];

        let full_w = measure(&full);
        let compact_w = measure(&compact);
        let minimal_w = measure(&minimal);
        let (segs, width, show_chevron) = if full_w <= area.width() {
            (full, full_w, true)
        } else if compact_w <= area.width() {
            (compact, compact_w, true)
        } else if minimal_w <= area.width() {
            (minimal, minimal_w, true)
        } else {
            (minimal, area.width(), false)
        };

        let pill_rect = Rect::from_center_size(area.center(), vec2(width, 25.));
        let id = ui.id().with("circuit-checks-pill");
        let res = ui.interact(pill_rect, id, Sense::click());
        res.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                ui.is_enabled(),
                format!("Circuit checks: {} issues", self.checks.issues.len()),
            )
        });
        let popup_id = Popup::default_response_id(&res);
        self.checks.popup_id = Some(popup_id);
        let was_open = self.checks.open;
        let is_open = Popup::is_id_open(ui.ctx(), popup_id);

        let hot = res.hovered() || res.has_focus() || is_open;
        let (fill, border) = match (worst, hot) {
            (IssueSeverity::Error, true) => (REMOVED.gamma_multiply(0.16), REMOVED.gamma_multiply(0.50)),
            (IssueSeverity::Error, false) => (REMOVED.gamma_multiply(0.10), REMOVED.gamma_multiply(0.32)),
            (IssueSeverity::Warning, true) => (AMBER.gamma_multiply(0.16), AMBER.gamma_multiply(0.50)),
            (IssueSeverity::Warning, false) => (AMBER.gamma_multiply(0.10), AMBER.gamma_multiply(0.32)),
            (IssueSeverity::Incomplete, true) => (rgb(0x28292d), BUTTON_BORDER.color),
            (IssueSeverity::Incomplete, false) => (rgb(0x202124), BORDER),
        };
        let p = ui.painter().with_clip_rect(pill_rect.intersect(ui.clip_rect()));
        p.rect(pill_rect, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);

        let mut x = pill_rect.left() + 9.;
        let cy = pill_rect.center().y;
        for (i, (color, label)) in segs.iter().enumerate() {
            if i > 0 {
                text(&p, pos2(x + 7., cy), Align2::CENTER_CENTER, "·", 11.5, rgb(0x565960));
                x += 14.;
            }
            p.circle_filled(pos2(x + 3., cy), 3.0, *color);
            x += 11.;
            let galley = p.layout_no_wrap(label.clone(), font.clone(), *color);
            let w = galley.size().x;
            p.galley(pos2(x, cy - galley.size().y * 0.5), galley, *color);
            x += w;
        }
        if show_chevron {
            paint_chevron(&p, pos2(pill_rect.right() - 10., cy), is_open, ICON);
        }

        let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Circuit checks");
        self.checks_popover(ui.ctx(), &res, pill_rect, was_open);
    }

    fn checks_popover(&mut self, ctx: &Context, button: &Response, pill_rect: Rect, was_open: bool) {
        let popup_id = Popup::default_response_id(button);
        if ctx.input(|i| i.events.contains(&Event::WindowFocused(false))) {
            Popup::close_id(ctx, popup_id);
        }
        let width = 410_f32.min((ctx.content_rect().width() - 24.).max(220.));
        let max_list_h = (ctx.content_rect().bottom() - pill_rect.bottom() - 60.).clamp(160., 360.);
        let (errors, warnings, incomplete) = self.checks.counts();
        let total = self.checks.issues.len();
        let mut clicked_issue: Option<usize> = None;
        let mut hovered_row: Option<usize> = None;

        let shown = Popup::from_toggle_button_response(button)
            .id(popup_id)
            .frame(menu_frame())
            .align(RectAlign::BOTTOM)
            .gap(6.)
            .width(width)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(width);
                edge_rows(ui, |ui| {
                    // Header row (rounded top corners automatically via edge_rows + fill_row)
                    let compact_head = width < 380.;
                    let header_h = if compact_head { 50. } else { 30. };
                    let (header_rect, _) = ui.allocate_exact_size(vec2(width, header_h), Sense::hover());
                    fill_row(ui, header_rect, HEADER);
                    let mut h_ui = ui.new_child(UiBuilder::new().max_rect(header_rect.shrink2(vec2(10., 5.))));
                    let mut draw_filters = |ui: &mut Ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        let mut filter_btn = |label: &str, f: Filter, show: bool| {
                            if !show {
                                return;
                            }
                            let on = self.checks.filter == f;
                            let w =
                                ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.), INK).size().x
                                    + 12.;
                            let (rect, _) = ui.allocate_exact_size(vec2(w, 20.), Sense::hover());
                            let res = ui.interact(rect, ui.id().with(("checks-filter", label)), Sense::click());
                            let lit = res.hovered() || res.has_focus();
                            let (fill, border, ink) = match (on, lit) {
                                (true, false) => (rgb(0x26324f), rgb(0x5a72ad), SIM),
                                (true, true) => (rgb(0x2e3c5e), SIM, SIM),
                                (false, false) => (Color32::TRANSPARENT, Color32::TRANSPARENT, MUTED),
                                (false, true) => (rgb(0x28292d), BUTTON_BORDER.color, INK),
                            };
                            ui.painter().rect(rect, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);
                            text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 11., ink);
                            if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                self.checks.filter = f;
                            }
                        };
                        if compact_head {
                            filter_btn("All", Filter::All, true);
                            filter_btn("Errors", Filter::Errors, errors > 0);
                            filter_btn("Warnings", Filter::Warnings, warnings > 0);
                            filter_btn("Unwired", Filter::Unwired, incomplete > 0);
                        } else {
                            filter_btn("Unwired", Filter::Unwired, incomplete > 0);
                            filter_btn("Warnings", Filter::Warnings, warnings > 0);
                            filter_btn("Errors", Filter::Errors, errors > 0);
                            filter_btn("All", Filter::All, true);
                        }
                    };
                    if compact_head {
                        h_ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.;
                            ui.label(RichText::new(format!("Circuit checks ({total})")).size(11.5).color(MUTED));
                            ui.horizontal(|ui| draw_filters(ui));
                        });
                    } else {
                        h_ui.horizontal_centered(|ui| {
                            ui.label(RichText::new(format!("Circuit checks ({total})")).size(11.5).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| draw_filters(ui));
                        });
                    }
                    ui.painter().hline(header_rect.x_range(), header_rect.bottom() - 0.5, SEP);

                    // Pre-layout filtered rows so ScrollArea never collapses to egui's 64 px default inside Popup.
                    let filter = self.checks.filter;
                    let mut prepared = Vec::new();
                    let mut total_rows_h = 0_f32;
                    for (idx, issue) in self.checks.issues.iter().enumerate() {
                        if !filter.matches(issue.severity) {
                            continue;
                        }
                        let chip = target_chip(&self.info, &self.checks.resolved_targets[idx]);
                        let chip_w = if chip.is_empty() {
                            0.
                        } else {
                            ui.painter().layout_no_wrap(chip.clone(), FontId::monospace(10.5), MUTED).size().x
                                + 14.
                        };
                        let text_w = (width - 34. - chip_w).max(80.);
                        let title_color = match issue.severity {
                            IssueSeverity::Error => REMOVED,
                            IssueSeverity::Warning => AMBER,
                            IssueSeverity::Incomplete => INK,
                        };
                        let title_galley =
                            ui.painter().layout(issue.title.clone(), FontId::monospace(12.), title_color, text_w);
                        let fix_galley = (!issue.fix.is_empty()).then(|| {
                            ui.painter().layout(issue.fix.clone(), FontId::monospace(11.), MUTED, text_w)
                        });
                        let content_h =
                            title_galley.size().y + fix_galley.as_ref().map_or(0., |g| g.size().y + 2.);
                        let row_h = (content_h + 14.).max(32.);
                        total_rows_h += row_h;
                        prepared.push((
                            idx,
                            issue.severity,
                            title_color,
                            title_galley,
                            fix_galley,
                            chip,
                            chip_w,
                            row_h,
                        ));
                    }
                    let list_h = total_rows_h.min(max_list_h);

                    ScrollArea::vertical()
                        .id_salt("checks-popover-list")
                        .min_scrolled_height(list_h)
                        .max_height(max_list_h)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            for (idx, severity, title_color, title_galley, fix_galley, chip, chip_w, row_h) in
                                prepared
                            {
                                let (rect, res) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
                                let hot = res.hovered() || res.has_focus();
                                if hot {
                                    fill_row(ui, rect, HOT);
                                    hovered_row = Some(idx);
                                }
                                let p = ui.painter();
                                p.circle_filled(
                                    pos2(rect.left() + 14., rect.top() + 13.),
                                    3.2,
                                    severity_color(severity),
                                );
                                let tx = rect.left() + 25.;
                                let ty = rect.top() + 7.;
                                p.galley(pos2(tx, ty), title_galley.clone(), title_color);
                                if let Some(fix_galley) = fix_galley {
                                    p.galley(pos2(tx, ty + title_galley.size().y + 2.), fix_galley, MUTED);
                                }
                                if !chip.is_empty() {
                                    let chip_rect = Rect::from_min_size(
                                        pos2(rect.right() - chip_w - 8., rect.top() + 7.),
                                        vec2(chip_w, 19.),
                                    );
                                    let (c_border, c_ink) =
                                        if hot { (rgb(0x5a72ad), SIM) } else { (BORDER, MUTED) };
                                    p.rect(
                                        chip_rect,
                                        2.,
                                        rgb(0x222326),
                                        Stroke::new(1_f32, c_border),
                                        StrokeKind::Inside,
                                    );
                                    text(p, chip_rect.center(), Align2::CENTER_CENTER, &chip, 10.5, c_ink);
                                }
                                p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1_f32, rgb(0x26272b)));
                                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    clicked_issue = Some(idx);
                                }
                            }
                        });
                });
            });

        if let Some(idx) = clicked_issue {
            self.locate_issue(ctx, idx);
            Popup::close_id(ctx, popup_id);
            self.checks.open = false;
            self.checks.hovered_issue = None;
            self.checks.popover_rect = None;
            self.checks.suppress_pointer = true;
            return;
        }

        let now_open = shown.is_some() && Popup::is_id_open(ctx, popup_id);
        if was_open && !now_open {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            }
            if ctx.input(|i| i.pointer.any_down() || i.pointer.any_pressed()) {
                // Clicking outside dismissed the popover: do not let that same press select or drag on the canvas.
                self.checks.suppress_pointer = true;
            }
        }
        self.checks.open = now_open;
        self.checks.hovered_issue = if now_open { hovered_row } else { None };
        self.checks.popover_rect = shown.filter(|_| now_open).map(|inner| inner.response.rect);
    }

    /// Selects affected parts, focuses the camera on the issue's bounding area, and starts a locate highlight.
    pub(super) fn locate_issue(&mut self, ctx: &Context, idx: usize) {
        let Some(targets) = self.checks.resolved_targets.get(idx).cloned() else { return };
        let now = ctx.input(|i| i.time);
        self.checks.locate = Some((targets.clone(), now + LOCATE_DURATION));

        let mut area = Rect::NOTHING;
        let mut parts = Selection::new();
        for target in &targets {
            let id = owner(target);
            if id != "uno"
                && let Some(part) = self.diagram.parts.get(id)
            {
                parts.insert(id.to_owned());
                area = area.union(part.body());
            }
            if let Some(&(point, _)) = self.diagram.pins.get(target.as_str()) {
                area = area.union(Rect::from_center_size(point, vec2(40., 40.)));
            }
            if let Some(mark) = self.diagram.marks.get(target.as_str()) {
                area = area.union(mark.area);
            }
        }
        // Include any routed wire belonging to this issue (e.g. rail or MCU pin short).
        for (wire_idx, &owner_idx) in self.checks.wire_issue.iter().enumerate() {
            if owner_idx == Some(idx)
                && let Some(&wire_bounds) = self.routes.bounds.get(wire_idx)
                && wire_bounds.is_finite()
            {
                area = area.union(wire_bounds);
            }
        }
        if !parts.is_empty() {
            self.select(parts);
        }
        if area.is_positive() {
            self.checks.focus_area = Some(area);
        }
        ctx.request_repaint();
    }

    /// Paints an issue hover tooltip offset cleanly away from the pointer cursor.
    pub(super) fn show_issue_tooltip(
        ui: &Ui,
        layer: LayerId,
        id: Id,
        pointer_screen: Pos2,
        issue: &Issue,
        extra_lines: Option<&[String]>,
    ) {
        let color = match issue.severity {
            IssueSeverity::Error => REMOVED,
            IssueSeverity::Warning => AMBER,
            IssueSeverity::Incomplete => INK,
        };
        let anchor = PopupAnchor::Position(pointer_screen + vec2(16., 18.));
        let _ = Tooltip::always_open(ui.ctx().clone(), layer, id, anchor).show(|ui| {
            ui.set_max_width(280.);
            ui.colored_label(color, RichText::new(&issue.title).strong());
            if !issue.fix.is_empty() {
                ui.label(RichText::new(&issue.fix).color(MUTED));
            }
            if let Some(lines) = extra_lines {
                ui.add_space(4.);
                for line in lines {
                    ui.label(RichText::new(line).size(11.5).color(MUTED));
                }
            }
        });
    }
}
