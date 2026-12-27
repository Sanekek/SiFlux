//! The Debugger section of the sidebar.
use super::*;
use crate::{shell::item, shortcuts::Shortcut, theme::*};
use eframe::egui::{text::LayoutJob, *};

const STOPPED: Color32 = AMBER;
const CRASHED: Color32 = rgb(0xff8a93);
const VALUE: Color32 = rgb(0xb7d1aa);

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Run,
    Pause,
    Over,
    Into,
    Out,
    Stop,
}

impl Control {
    fn paint(self, p: &Painter, center: Pos2, color: Color32) {
        let at = |x: f32, y: f32| center + vec2(x, y);
        let stroke = Stroke::new(1.5_f32, color);
        let arrow = |tip: Pos2, direction: Vec2| {
            let side = direction.rot90();
            let ends = [direction + side, direction - side].map(|back| tip - back * 3.1);
            p.add(Shape::line(vec![ends[0], tip, ends[1]], stroke));
        };
        match self {
            Control::Run => {
                p.add(Shape::convex_polygon(vec![at(-3.5, -5.), at(5., 0.), at(-3.5, 5.)], color, Stroke::NONE));
            }
            Control::Pause => {
                for x in [-3., 3.] {
                    p.rect_filled(Rect::from_center_size(at(x, 0.), vec2(3., 10.)), 0.5, color);
                }
            }
            Control::Over => {
                let on_arc = |angle: f32| at(7. * angle.cos(), 1. + 6.5 * angle.sin());
                let (start, end) = (std::f32::consts::PI, std::f32::consts::TAU - 0.3);
                let arc = (0..=16).map(|i| on_arc(start + (end - start) * i as f32 / 16.));
                p.add(Shape::line(arc.collect(), stroke));
                // The head points where the part of the curve beside it goes, not where the curve ends.
                arrow(on_arc(end), (on_arc(end) - on_arc(end - 0.7)).normalized());
                p.circle_filled(at(0., 4.5), 1.8, color);
            }
            Control::Into | Control::Out => {
                let (tail, tip) = if self == Control::Into { (-7., 1.) } else { (1., -7.) };
                p.line_segment([at(0., tail), at(0., tip)], stroke);
                arrow(at(0., tip), if self == Control::Into { Vec2::Y } else { -Vec2::Y });
                p.circle_filled(at(0., 5.), 1.8, color);
            }
            Control::Stop => {
                p.rect_filled(Rect::from_center_size(center, Vec2::splat(9.)), 1., color);
            }
        }
    }
}

fn control(ui: &mut Ui, control: Control, name: &str, tip: &str, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (_, rect) = ui.allocate_space(vec2(29., 28.));
    let res = ui.interact(rect, Id::new(("debug", name)), sense).on_hover_text(tip);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    let hot = enabled && (res.hovered() || res.has_focus());
    let color = match control {
        _ if !enabled || !ui.is_enabled() => rgb(0x5b5e64),
        Control::Stop => rgb(0xff7b85),
        Control::Run => rgb(0x9ab2ff),
        _ => INK,
    };
    if hot {
        ui.painter().rect(rect, 2., BORDER, BUTTON_BORDER, StrokeKind::Inside);
    }
    control.paint(ui.painter(), rect.center(), color);
    res.clicked()
}

fn job(parts: &[(&str, Color32)]) -> LayoutJob {
    let mut job = LayoutJob::default();
    for &(part, color) in parts {
        job.append(part, 0., TextFormat { font_id: FontId::monospace(12.5), color, ..Default::default() });
    }
    job
}

/// A clickable line of text, cut to the width of the panel.
fn row(ui: &mut Ui, job: LayoutJob, selected: bool, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 21.), sense);
    let hot = enabled && (res.hovered() || res.has_focus());
    if selected || hot {
        ui.painter().rect_filled(rect, 2., if hot { rgb(0x2b2d31) } else { rgb(0x25272b) });
    }
    let mut child = ui.new_child(
        UiBuilder::new().max_rect(rect.shrink2(vec2(5., 0.))).layout(Layout::left_to_right(Align::Center)),
    );
    child.add(Label::new(job).truncate().selectable(false).sense(Sense::hover()));
    res
}

fn section(ui: &mut Ui, name: &str, open: bool, content: impl FnOnce(&mut Ui)) {
    CollapsingHeader::new(RichText::new(name).size(12.).color(MUTED))
        .id_salt(("debug-section", name))
        .default_open(open)
        .show_unindented(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            // The rows are as high as they say.
            ui.spacing_mut().interact_size.y = 0.;
            content(ui);
            ui.add_space(8.);
        });
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).size(12.).color(rgb(0x94979d))).wrap());
}

fn variables(ui: &mut Ui, path: &str, list: &[Variable], changed: &BTreeSet<String>) {
    for (n, variable) in list.iter().enumerate() {
        let path = format!("{path}/{}", variable.name);
        let value = match &variable.value {
            Some(value) => (value.as_str(), if changed.contains(&path) { AMBER } else { VALUE }),
            None => ("not available", rgb(0x85898e)),
        };
        let line = job(&[(&variable.name, INK), (" = ", MUTED), value]);
        let tip = format!("{}: {}\n{}", variable.name, variable.kind, value.0);
        if variable.children.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(18.);
                row(ui, line, false, false).on_hover_text(tip);
            });
            continue;
        }
        let id = ui.id().with(("variable", n, &path));
        let mut state = collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let head = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            let (rect, arrow) = ui.allocate_exact_size(vec2(18., 21.), Sense::click());
            let c = rect.center();
            let turn = state.openness(ui.ctx()) * std::f32::consts::FRAC_PI_2;
            let points = [vec2(-2.5, -4.), vec2(3.5, 0.), vec2(-2.5, 4.)];
            let points = points.map(|v| c + emath::Rot2::from_angle(turn) * v).to_vec();
            ui.painter().add(Shape::convex_polygon(points, MUTED, Stroke::NONE));
            arrow.clicked() | row(ui, line, false, true).on_hover_text(tip).clicked()
        });
        if head.inner {
            state.toggle(ui);
        }
        state.show_body_indented(&head.response, ui, |ui| variables(ui, &path, &variable.children, changed));
    }
}

impl App {
    fn place(&self, (file, line): &Position) -> String {
        let tab = tab_of(&self.project, file).unwrap_or_else(|| file.clone());
        format!("{}:{line}", crate::libraries::tab_label(&tab))
    }

    /// What the sketch does, in a few words.
    fn debug_status(&self) -> (String, Color32) {
        let Some(stop) = &self.debugger.state.stop else {
            return if self.monitor.debugging() && self.monitor.sample.ready {
                ("Running".into(), TEAL)
            } else if self.monitor.sample.ready {
                (
                    "This run has no debug information. Set a breakpoint and run again, or press Step over."
                        .into(),
                    MUTED,
                )
            } else if self.monitor.busy() {
                ("Starting…".into(), MUTED)
            } else {
                ("Click beside a line number to set a breakpoint, then run. Step over stops at the first line of setup().".into(), MUTED)
            };
        };
        let at = stop.frames.iter().position(|f| f.position.is_some());
        let mut place = at
            .and_then(|at| stop.frames[at].position.as_ref())
            .map_or_else(|| "outside of your code".into(), |position| self.place(position));
        if let Some(at) = at.filter(|at| *at > 0) {
            place += &format!(", inside {}()", stop.frames[at - 1].function);
        }
        match &stop.reason {
            Reason::Breakpoint => (format!("Breakpoint at {place}"), STOPPED),
            Reason::Step => (format!("Stopped at {place}"), STOPPED),
            Reason::Pause => (format!("Paused at {place}"), STOPPED),
            Reason::Crash(why) => (format!("Crashed at {place}. {why}."), CRASHED),
        }
    }

    fn debug_controls(&mut self, ui: &mut Ui) {
        let live = self.monitor.sample.ready;
        let stopped = self.debugger.is_stopped();
        let paused = self.monitor.contacts.paused;
        let idle = !self.monitor.busy() && !self.on_board;
        ui.spacing_mut().item_spacing.x = 3.;
        if live && !paused {
            if control(ui, Control::Pause, "Pause", &Shortcut::Pause.hint(ui.ctx(), "Pause"), true) {
                self.monitor.contacts.paused = true;
            }
        } else {
            let tip = Shortcut::Run.hint(ui.ctx(), if live { "Resume" } else { "Run" });
            if control(ui, Control::Run, "Run", &tip, live || idle) {
                if live { self.monitor.contacts.paused = false } else { self.ask_build_live(ui.ctx()) }
            }
        }
        let into = "Also stop in the functions that this line calls";
        for (icon, name, key, tip, step) in [
            (Control::Over, "Step over", Shortcut::StepOver, "Run to the next line", Command::Over),
            (Control::Into, "Step into", Shortcut::StepInto, into, Command::Into),
            (Control::Out, "Step out", Shortcut::StepOut, "Run until this function returns", Command::Out),
        ] {
            let starts = idle && step != Command::Out;
            let tip = format!("{}\n{tip}", key.hint(ui.ctx(), name));
            if control(ui, icon, name, &tip, stopped || starts) {
                if stopped { self.step(step) } else { self.ask_debug(ui.ctx(), Some(step)) }
            }
        }
        if control(ui, Control::Stop, "Stop", "Stop · Esc", self.monitor.busy()) {
            self.stop_run();
        }
    }

    pub(crate) fn debug_panel(&mut self, ui: &mut Ui, area: Rect) {
        let bar = Rect::from_min_size(area.min, vec2(area.width(), 40.));
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, SEP);
        let mut controls = pane(ui, bar.shrink2(vec2(9., 6.)), "debug-controls");
        controls.horizontal(|ui| self.debug_controls(ui));
        let mut body = pane(
            ui,
            Rect::from_min_max(bar.left_bottom() + vec2(12., 10.), area.max - vec2(4., 6.)),
            "debug-body",
        );
        let (status, color) = self.debug_status();
        let state = self.debugger.state.clone();
        let mut select = None;
        let mut open = None;
        let mut remove = None;
        ScrollArea::vertical().id_salt("debugger").auto_shrink([false, false]).show(&mut body, |ui| {
            ui.set_width((ui.available_width() - ui.spacing().scroll.bar_width).max(1.));
            ui.spacing_mut().interact_size.y = 22.;
            ui.spacing_mut().item_spacing.y = 2.;
            ui.add(Label::new(RichText::new(status).size(12.5).color(color)).wrap());
            if let Some(stop) = &state.stop {
                note(ui, &format!("{:.6} s since the start", stop.seconds));
            }
            ui.add_space(6.);
            let changed = &self.debugger.changed;
            if self.monitor.debugging() {
                section(ui, "Variables", true, |ui| match self.debugger.frames().get(self.debugger.frame) {
                    Some(frame) if frame.variables.is_empty() => {
                        note(ui, &format!("{}() has no variables here.", frame.function));
                    }
                    Some(frame) => variables(ui, &frame.function, &frame.variables, changed),
                    None => note(ui, "Pause to see the variables of a function."),
                });
                section(ui, "Global variables", true, |ui| {
                    if state.globals.is_empty() {
                        note(ui, "The sketch has none.");
                    }
                    variables(ui, "", &state.globals, changed);
                });
                if let Some(stop) = &state.stop {
                    section(ui, "Call stack", true, |ui| {
                        for (n, frame) in stop.frames.iter().enumerate() {
                            let place = frame.position.as_ref().map(|p| self.place(p));
                            let color = if place.is_some() { INK } else { rgb(0x85898e) };
                            let line = job(&[
                                (&frame.function, color),
                                ("  ", MUTED),
                                (place.as_deref().unwrap_or("Arduino"), rgb(0x94979d)),
                            ]);
                            if row(ui, line, n == self.debugger.frame, place.is_some()).clicked() {
                                select = Some(n);
                            }
                        }
                    });
                }
                self.pin_levels(ui);
            }
            if !self.debugger.breakpoints.is_empty() {
                section(ui, "Breakpoints", true, |ui| {
                    for position in self.debugger.wanted(&self.project) {
                        let reachable = self.debugger.breakpoint(&position.0, position.1 as usize) == Some(true);
                        let place = self.place(&position);
                        let color = if reachable { INK } else { rgb(0x85898e) };
                        let mut res = row(ui, job(&[("    ", INK), (&place, color)]), false, true);
                        dot(ui.painter(), res.rect.left_center() + vec2(12., 0.), reachable);
                        if !reachable {
                            res = res.on_hover_text(NO_CODE);
                        }
                        if res.clicked() {
                            open = Some(position.clone());
                        }
                        res.context_menu(|ui| {
                            ui.set_width(170.);
                            if item(ui, "Remove", "", true, 0.) {
                                remove = Some(vec![position.clone()]);
                            }
                            if item(ui, "Remove all", "", true, 0.) {
                                remove = Some(self.debugger.breakpoints.iter().cloned().collect());
                            }
                        });
                    }
                });
            }
        });
        if let Some(index) = select {
            self.wiring = false;
            self.show_frame(index);
        }
        if let Some((file, line)) = open {
            self.wiring = false;
            self.show_line(&file, line);
        }
        if let Some(positions) = remove {
            self.debugger.breakpoints.retain(|p| !positions.contains(p));
            self.send_breakpoints();
        }
    }

    fn pin_levels(&self, ui: &mut Ui) {
        let sample = self.monitor.sample;
        section(ui, "Output pins", true, |ui| {
            if sample.outputs == 0 {
                note(ui, "None yet. pinMode() makes a pin an output.");
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12., 4.);
                for n in (0..128).filter(|n| sample.outputs >> n & 1 != 0) {
                    let (level, color) = if sample.levels >> n & 1 != 0 { ("HIGH", TEAL) } else { ("LOW", MUTED) };
                    ui.add(Label::new(job(&[(&format!("D{n} "), INK), (level, color)])).extend());
                }
            });
        });
    }
}

pub const NO_CODE: &str = "No code comes after this line, so the sketch cannot stop here.";

/// A breakpoint. A hollow one cannot be reached.
pub fn dot(p: &Painter, center: Pos2, reachable: bool) {
    if reachable {
        p.circle_filled(center, 4.6, rgb(0xe5535f));
    } else {
        p.circle_stroke(center, 4., Stroke::new(1.3_f32, rgb(0x8a8d93)));
    }
}
