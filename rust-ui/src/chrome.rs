use crate::project::is_source_tab;
use crate::{App, Dialog, FileClipboard, Project, theme::*};
use eframe::egui::*;
use serde::{Deserialize, Serialize};

const RAIL: f32 = 44.;
const SECTIONS: [&str; 4] = ["Parts", "Pin inspector", "Files", "Libraries"];
pub(crate) const LIBRARIES: usize = 3;

// Paint over egui's instantaneous separator using the same resize response.
// The panel keeps ownership of hit testing, cursor changes and dragging.
fn fade_divider(ctx: &Context, panel: &str, edge: Rect) {
    let id = Id::new(panel);
    let Some(handle) = ctx.read_response(id.with("__resize")) else { return };
    let hot = handle.hovered() || handle.dragged();
    let t = ctx.animate_bool_with_time(id.with("divider-fade"), hot, 0.14);
    let color = BORDER.lerp_to_gamma(rgb(0x85888e), t);
    ctx.layer_painter(handle.layer_id).rect_filled(edge, 0., color);
}

// egui rounds rectangle radii to whole points. Sample each half-point corner
// at its two tangents and midpoint so the folder and rectangles match.
fn rail_outline(corners: &[Pos2], stroke: Stroke) -> Shape {
    const RADIUS: f32 = 0.5;
    let n = corners.len();
    let mut path = Vec::with_capacity(3 * n);
    for (i, &corner) in corners.iter().enumerate() {
        let a = (corners[(i + n - 1) % n] - corner).normalized();
        let b = (corners[(i + 1) % n] - corner).normalized();
        // The folder tab has two 45-degree turns. All other turns are 90 degrees.
        let trim = if a.dot(b) < -0.5 { RADIUS * (std::f32::consts::SQRT_2 - 1.) } else { RADIUS };
        let center = (a + b).normalized() * trim.hypot(RADIUS);
        path.push(corner + a * trim);
        path.push(corner + center - center.normalized() * RADIUS);
        path.push(corner + b * trim);
    }
    Shape::closed_line(path, stroke)
}

fn sidebar_rail(ui: &mut Ui, panes: &mut Panes, parts: bool, reviewing: bool) {
    let rail = ui.max_rect();
    let p = ui.painter();
    p.vline(rail.right() - 0.5, rail.y_range(), SEP);
    if !parts && panes.section == 0 && !reviewing {
        panes.section = 2;
    }
    let buttons = std::array::from_fn::<_, { SECTIONS.len() }, _>(|index| {
        let slot = Rect::from_min_size(rail.min + vec2(0., 3. + index as f32 * RAIL), Vec2::splat(RAIL));
        let enabled = !reviewing && (index != 0 || parts);
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let res = ui.interact(slot, Id::new(("sidebar", SECTIONS[index])), sense);
        if enabled && res.clicked() {
            panes.layout.left = !panes.layout.left || panes.section != index;
            panes.section = index;
        }
        (res, enabled)
    });
    for (index, (res, enabled)) in buttons.into_iter().enumerate() {
        let slot = res.rect;
        let name = SECTIONS[index];
        let selected = enabled && panes.layout.left && panes.section == index;
        res.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, enabled && ui.is_enabled(), selected, name)
        });
        let hot = enabled && (res.hovered() || res.has_focus());
        if selected || hot {
            p.rect(
                slot.shrink(5.),
                2.,
                if hot { BORDER } else { rgb(0x292a2d) },
                BUTTON_BORDER,
                StrokeKind::Inside,
            );
        }
        if selected {
            p.rect_filled(Rect::from_center_size(slot.left_center() + vec2(1., 0.), vec2(2., 24.)), 1., INK);
        }
        let stroke = Stroke::new(
            1.6_f32,
            if !enabled {
                rgb(0x66696e)
            } else if selected || hot {
                Color32::WHITE
            } else {
                MUTED
            },
        );
        let at = |x, y| slot.center() + vec2(x, y);
        match index {
            0 => {
                p.add(rail_outline(&[at(-6.5, -6.5), at(6.5, -6.5), at(6.5, 6.5), at(-6.5, 6.5)], stroke));
                p.circle_filled(at(-3., -3.), 1.3, stroke.color);
                for d in [-4., 0., 4.] {
                    for sign in [-1., 1.] {
                        p.line_segment([at(d, sign * 6.), at(d, sign * 10.)], stroke);
                        p.line_segment([at(sign * 6., d), at(sign * 10., d)], stroke);
                    }
                }
            }
            1 => {
                p.add(rail_outline(&[at(-10., -9.), at(10., -9.), at(10., 4.), at(-10., 4.)], stroke));
                p.line_segment([at(0., 4.), at(0., 8.5)], stroke);
                p.line_segment([at(-5., 8.5), at(5., 8.5)], stroke);
                p.add(Shape::line(
                    vec![at(-7., 0.), at(-3., 0.), at(-3., -5.), at(3., -5.), at(3., 0.), at(7., 0.)],
                    stroke,
                ));
            }
            LIBRARIES => {
                // Two books on a shelf and one leaning against them.
                for x in [-9.5, -3.5] {
                    p.add(rail_outline(&[at(x, -9.), at(x + 5., -9.), at(x + 5., 9.), at(x, 9.)], stroke));
                    p.line_segment([at(x, -4.5), at(x + 5., -4.5)], stroke);
                }
                p.add(rail_outline(&[at(3., -6.8), at(7.4, -8.2), at(11.6, 7.6), at(7.2, 9.)], stroke));
            }
            _ => {
                p.add(rail_outline(
                    &[at(-10., -8.), at(-3., -8.), at(0., -5.), at(10., -5.), at(10., 8.), at(-10., 8.)],
                    stroke,
                ));
                p.line_segment([at(-10., -1.), at(10., -1.)], stroke);
            }
        }
        if enabled {
            res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name);
        } else {
            res.on_hover_text(if reviewing {
                "Finish reviewing changes first"
            } else {
                "Parts · Available while editing wiring"
            });
        }
    }
    if reviewing {
        let slot = Rect::from_min_size(rail.min + vec2(0., 3. + SECTIONS.len() as f32 * RAIL), Vec2::splat(RAIL));
        if flat(ui, slot.shrink(5.), "±", panes.layout.left).on_hover_text("Changes").clicked() {
            panes.layout.left = !panes.layout.left;
        }
    }
}

type MenuItem<'a> = &'a dyn Fn(&mut Ui, &str, &str, bool) -> bool;
fn menu(ui: &mut Ui, name: &str, width: f32, column: f32, content: impl FnOnce(&mut Ui, MenuItem<'_>)) {
    let res = ui.button(name);
    let id = Popup::default_response_id(&res);
    if res.hovered()
        && Popup::is_any_open(ui.ctx())
        && !Popup::is_id_open(ui.ctx(), id)
        && ui.input(|i| i.pointer.delta() != Vec2::ZERO)
    {
        Popup::open_id(ui.ctx(), id);
    }
    if Popup::is_id_open(ui.ctx(), id) {
        ui.painter().rect_filled(res.rect, 3., rgb(0x484a4e));
        text(ui.painter(), res.rect.center(), Align2::CENTER_CENTER, name, 13., INK);
    }
    let x = res.rect.left() + 8.;
    ui.painter().hline(x..=x + 7., res.rect.center().y + 8., Stroke::new(1_f32, MUTED));
    Popup::menu(&res).frame(Frame::menu(ui.style())).width(width + 10.).show(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.;
        content(ui, &|ui, label, key, enabled| item(ui, label, key, enabled, column));
    });
}
pub(crate) fn item(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool, column: f32) -> bool {
    let (r, res) = ui.allocate_exact_size(
        vec2(ui.available_width(), ((ui.ctx().content_rect().height() - 64.) / 18.).clamp(25., 31.)),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let selected = enabled && (res.hovered() || res.has_focus());
    if selected {
        ui.painter().rect_filled(r, 0., rgb(0x484a4e));
    }
    let color = if selected {
        Color32::WHITE
    } else if enabled {
        INK
    } else {
        rgb(0x85878d)
    };
    let at = r.left_center() + vec2(18., 0.);
    text(ui.painter(), at, Align2::LEFT_CENTER, label, 13., color);
    text(ui.painter(), r.left_center() + vec2(column, 0.), Align2::LEFT_CENTER, shortcut, 13., color);
    if enabled && res.clicked() {
        ui.close();
        true
    } else {
        false
    }
}
pub(super) fn folder_icon(p: &Painter, center: Pos2, expanded: bool) {
    let at = |x, y| center + vec2(x, y);
    let back = rgb(0xce8e39);
    let front = rgb(0xf3c46c);
    p.add(Shape::convex_polygon(
        vec![at(-8., -3.), at(-8., -6.), at(-7., -7.), at(-2., -7.), at(1., -4.), at(1., -3.)],
        back,
        Stroke::NONE,
    ));
    p.rect_filled(Rect::from_min_max(at(-8., -4.5), at(7., 6.)), 1.5, back);
    if expanded {
        p.rect_filled(Rect::from_min_max(at(-6.5, -3.), at(5.5, 4.)), 1., rgb(0xffefd0));
        p.add(Shape::convex_polygon(
            vec![at(-8., 6.), at(-5.5, -1.), at(9.5, -1.), at(7., 6.)],
            front,
            Stroke::NONE,
        ));
    } else {
        p.rect_filled(Rect::from_min_max(at(-8., -3.), at(7., 6.)), 1.5, front);
    }
}

fn agent_icon(p: &Painter, center: Pos2) {
    let mint = rgb(0x83dfc4);
    let stroke = Stroke::new(1.3_f32, mint);
    p.line_segment([center - vec2(0., 7.), center - vec2(0., 4.)], stroke);
    p.circle_filled(center - vec2(0., 7.), 1.4, mint);
    let face = Rect::from_center_size(center + vec2(0., 1.), vec2(13., 10.));
    p.rect_stroke(face, 3., stroke, StrokeKind::Inside);
    for side in [-1., 1.] {
        p.circle_filled(face.center() + vec2(side * 2.5, 0.), 1.2, mint);
        let ear = face.center() + vec2(side * 7.5, 0.);
        p.line_segment([ear - vec2(0., 1.5), ear + vec2(0., 1.5)], stroke);
    }
}

pub(crate) fn separator(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1_f32, PANEL));
}
fn section(ui: &mut Ui, label: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::hover());
    text(ui.painter(), r.left_center() + vec2(18., 0.), Align2::LEFT_CENTER, label, 11., MUTED);
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutPrefs {
    #[serde(default)]
    pub pins: crate::canvas::PinPrefs,
    pub left: bool,
    pub right: bool,
    pub collapsed: bool,
    pub left_width: Option<f32>,
    pub right_width: Option<f32>,
    pub output_height: Option<f32>,
    pub window: [f32; 2],
}
impl Default for LayoutPrefs {
    fn default() -> Self {
        Self {
            pins: Default::default(),
            left: true,
            right: true,
            collapsed: false,
            left_width: None,
            right_width: None,
            output_height: None,
            window: [1240., 800.],
        }
    }
}

struct FileSelection {
    active: String,
    anchor: String,
    names: std::collections::BTreeSet<String>,
}

impl FileSelection {
    fn change(&mut self, rows: &[&str], index: usize, modifiers: Modifiers) {
        let key = rows[index];
        if modifiers.shift {
            let start = rows.iter().position(|&row| row == self.anchor).unwrap_or(index);
            if !modifiers.ctrl {
                self.names.clear();
            }
            self.names.extend(rows[start.min(index)..=start.max(index)].iter().map(|&row| row.to_owned()));
        } else {
            self.anchor = key.into();
            if !self.names.remove(key) {
                self.names.insert(key.into());
            }
        }
    }
}

const CORE_STARTERS: &[(&str, &str)] = &[
    ("Explain this sketch", "Explain this sketch and any connected wiring, pin by pin."),
    (
        "Find bugs & wiring issues",
        "Review this sketch and wiring for bugs, pin conflicts, missing pull-ups or resistors, and board mismatches.",
    ),
    (
        "Add Serial debug logging",
        "Add concise Serial debug logging for key state changes and readings without breaking timing.",
    ),
    ("Replace delay() with millis()", "Refactor blocking delay() calls into non-blocking millis() timing."),
];

const FUN_STARTERS: &[(&str, &str)] = &[
    (
        "Make a reaction-time game",
        "Build a reaction-time game using the built-in LED and Serial monitor: light the LED after a random pause, measure how fast I press Enter in Serial, and print the score in ms plus best time.",
    ),
    (
        "Build a Morse code blinker",
        "Build a Morse code blinker using Serial monitor and the built-in LED: read a line of text over Serial and blink it out in Morse code with clear dot/dash timing.",
    ),
    (
        "Make a number-guessing game",
        "Build a Serial number-guessing game: pick a secret number, give warmer/colder hints over Serial monitor, and celebrate a win with a pattern on the built-in LED.",
    ),
    (
        "Create a breathing LED controller",
        "Build a breathing LED effect on the built-in LED with Serial monitor commands (+, -, p) to adjust speed or pause.",
    ),
    (
        "Make a Simon-says memory game",
        "Build a Simon-says memory game using the built-in LED and Serial monitor: flash a growing sequence of patterns/codes and check my typed sequence over Serial.",
    ),
];

pub struct Panes {
    selection: Option<FileSelection>,
    pub section: usize,
    pub tabs: Vec<String>,
    pub layout: LayoutPrefs,
    draft: String,
    model_search: String,
    fun_starter: usize,
    changes_open: bool,
    last_title: String,
    before_live: Option<(bool, usize)>,
}
impl Default for Panes {
    fn default() -> Self {
        let seed =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos()
                as usize;
        Self {
            selection: None,
            section: 2,
            tabs: vec!["Untitled.ino".into()],
            layout: LayoutPrefs::default(),
            draft: String::new(),
            model_search: String::new(),
            fun_starter: seed % FUN_STARTERS.len(),
            changes_open: false,
            last_title: String::new(),
            before_live: None,
        }
    }
}

impl Panes {
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }
    pub fn reset_draft(&mut self) {
        self.draft.clear();
        self.model_search.clear();
        self.fun_starter = (self.fun_starter + 1) % FUN_STARTERS.len();
    }
    pub fn files(&mut self) {
        self.layout.left = true;
        self.section = 2;
    }
}
fn file_tab(ui: &mut Ui, rect: Rect, name: &str, selected: bool) -> (bool, bool) {
    let id = Id::new(("file-tab", name));
    let mut label = rect;
    label.max.x -= 28.;
    let button = Rect::from_min_max(label.right_top(), rect.max);
    let open = ui.interact(label, id, Sense::click());
    let close = ui.interact(button, id.with("close"), Sense::click()).on_hover_text("Close tab");
    let hot = open.hovered() || open.has_focus() || close.hovered() || close.has_focus();
    let p = ui.painter();
    if selected || hot {
        p.rect_filled(rect, 0., if selected { rgb(0x292a2d) } else { rgb(0x212225) });
    }
    if selected {
        p.hline(rect.left() + 12. ..=rect.right() - 10., rect.bottom() - 1., Stroke::new(2_f32, rgb(0xd6d8db)));
    }
    text(
        p,
        label.left_center() + vec2(12., 0.),
        Align2::LEFT_CENTER,
        name,
        13.,
        if selected || hot { Color32::WHITE } else { MUTED },
    );
    if selected || hot {
        let c = button.center() - vec2(4., 0.);
        let highlight = close.hovered() || close.has_focus();
        if highlight {
            p.rect(Rect::from_center_size(c, Vec2::splat(20.)), 2., BORDER, BUTTON_BORDER, StrokeKind::Inside);
        }
        for d in [vec2(4., 4.), vec2(4., -4.)] {
            p.line_segment([c - d, c + d], Stroke::new(1.4_f32, if highlight { INK } else { MUTED }));
        }
    }
    (open.clicked(), close.clicked())
}

impl App {
    pub fn quit(&mut self, ctx: &Context) {
        if self.dirty() || self.monitor.busy() {
            self.dialog = Some(Dialog::Close(None))
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Close)
        }
    }
    pub fn request_restart(&mut self) {
        if !self.monitor.busy() && !self.agent.busy() {
            self.restart = true;
        }
    }
    pub fn cycle(&mut self, back: bool) {
        let tabs = &self.panes.tabs;
        if tabs.is_empty() {
            return;
        }
        let i = tabs.iter().position(|id| *id == self.active).unwrap_or_default();
        self.active = tabs[(i + if back { tabs.len() - 1 } else { 1 }) % tabs.len()].clone();
        self.wiring = false;
        if self.panes.section == 0 {
            self.panes.files()
        }
    }
    pub(crate) fn select_board(&mut self, id: String) -> crate::Result<()> {
        if !self.finish_fields() {
            return Err("Finish the current edit before changing boards.".into());
        }
        if let Some(graph) = &self.project.graph {
            if graph["version"] != 2 {
                return Err("The fixed button kit requires Uno.".into());
            }
            let mut next = graph.clone();
            next["parts"]["uno"] =
                embedded_lab::desktop::wiring_kind(&id).ok_or("Wiring requires a supported board.")?.into();
            // Validate connected terminals independently of any unused pins the user exposed.
            let saved = next.as_object_mut().and_then(|map| map.remove("board_slots"));
            let mut canvas = crate::Canvas::load(&next)
                .map_err(|e| format!("Cannot switch boards. Check the connected pins. {e}"))?;
            if let Some(slots) = saved
                && self.canvas.same_pin_catalog(&canvas)
            {
                next["board_slots"] = slots;
                canvas = crate::Canvas::load(&next)?;
            }
            canvas.standalone_only = self.project.standalone_only();
            self.canvas = canvas;
            self.project.graph = Some(next);
            self.last_wiring = None;
            self.undo_review = None;
            self.edited();
        } else {
            self.sketch_board.clone_from(&id);
        }
        self.board = id;
        Ok(())
    }
    pub fn attach(&mut self) -> crate::Result<()> {
        if self.project.graph.is_none() {
            let mut g = Project::new("Circuit").graph.ok_or("Missing initial wiring")?;
            g["parts"]["uno"] = embedded_lab::desktop::wiring_kind(&self.board)
                .ok_or("Select a supported board to attach wiring.")?
                .into();
            self.canvas = crate::Canvas::load(&g)?;
            self.project.graph = Some(g);
            self.edited();
            if self.monitor.source.is_none() {
                self.reset_monitor(true);
            }
        }
        self.wiring = true;
        self.panes.section = 0;
        self.panes.layout.left = true;
        Ok(())
    }
    fn menus(&mut self, ui: &mut Ui) {
        use crate::canvas::Command;
        let idle = !self.monitor.busy();
        ui.spacing_mut().item_spacing.x = 7.25;
        ui.spacing_mut().button_padding = vec2(8., 7.);
        ui.spacing_mut().menu_margin = Margin::same(4);
        ui.visuals_mut().window_fill = rgb(0x292a2d);
        ui.visuals_mut().window_stroke = Stroke::new(1_f32, rgb(0x454649));
        ui.visuals_mut().popup_shadow = epaint::Shadow::NONE;
        ui.visuals_mut().menu_corner_radius = 2.into();
        ui.visuals_mut().widgets.open.weak_bg_fill = rgb(0x484a4e);
        ui.visuals_mut().widgets.hovered.weak_bg_fill = rgb(0x484a4e);
        let source = !self.wiring && !self.active.is_empty();
        menu(ui, "File", 220., 107., |ui, item| {
            if item(ui, "New sketch", "Ctrl+N", idle) {
                self.new_project("Sketch")
            }
            if item(ui, "New circuit", "", idle) {
                self.new_project("Circuit")
            }
            if item(ui, "Open…", "Ctrl+O", idle) {
                self.open_menu()
            }
            separator(ui);
            if item(ui, "Save", "Ctrl+S", true) {
                self.ask_save(false)
            }
            if item(ui, "Save as…", "Ctrl+Shift+S", true) {
                self.ask_save(true)
            }
            separator(ui);
            if item(ui, "Close tab", "Ctrl+W", source) {
                self.close_tab()
            }
            if item(ui, "Quit", "Ctrl+Q", true) {
                self.quit(ui.ctx())
            }
        });
        menu(ui, "Edit", 247., 136., |ui, item| {
            for (name, key, cmd) in [
                ("Undo", "Ctrl+Z", Some(Command::Undo)),
                ("Redo", "Ctrl+Shift+Z", None),
                ("Cut", "Ctrl+X", Some(Command::Cut)),
                ("Copy", "Ctrl+C", Some(Command::Copy)),
                ("Paste", "Ctrl+V", Some(Command::Paste)),
                ("Select all", "Ctrl+A", Some(Command::SelectAll)),
            ] {
                if name == "Cut" {
                    separator(ui)
                }
                let enabled = source || self.wiring && idle && cmd.is_some_and(|c| self.canvas.enabled(c));
                if !item(ui, name, key, enabled) {
                    continue;
                }
                if self.wiring {
                    self.canvas.command = cmd;
                    continue;
                }
                let id = Id::new(("source", self.editor.session, &self.active));
                ui.memory_mut(|m| m.request_focus(id));
                match cmd {
                    Some(Command::Cut) => ui.ctx().send_viewport_cmd(ViewportCommand::RequestCut),
                    Some(Command::Copy) => ui.ctx().send_viewport_cmd(ViewportCommand::RequestCopy),
                    Some(Command::Paste) => ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste),
                    _ => {
                        let (key, modifiers) = match cmd {
                            Some(Command::SelectAll) => (Key::A, Modifiers::COMMAND),
                            None => (Key::Z, Modifiers::COMMAND | Modifiers::SHIFT),
                            _ => (Key::Z, Modifiers::COMMAND),
                        };
                        ui.input_mut(|i| {
                            i.events.push(Event::Key {
                                key,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers,
                            })
                        });
                    }
                }
            }
            separator(ui);
            let active = !self.active.is_empty();
            if item(ui, "Find", "Ctrl+F", active) {
                self.wiring = false;
                self.editor.search_mode(false);
            }
            for (label, key, back) in [("Find next", "F3", false), ("Find previous", "Shift+F3", true)] {
                if item(ui, label, key, source) {
                    self.editor.find(&self.project.files[&self.active], back);
                }
            }
            if item(ui, "Go to line…", "Ctrl+G", active) {
                self.wiring = false;
                self.editor.search_mode(true);
            }
            if !self.ai_disabled {
                separator(ui);
                if item(ui, "Last circuit diff", "", idle && self.last_wiring.is_some() && !self.agent.busy()) {
                    self.dialog = Some(Dialog::CircuitDiff);
                }
                if item(ui, "Review edits…", "", idle) {
                    self.dialog = Some(Dialog::Proposal(String::new()))
                }
                let can = self.undo_review.as_ref().is_some_and(|(_, after)| after == &self.project);
                if item(ui, "Undo reviewed edits", "", can && idle)
                    && let Some((old, _)) = self.undo_review.take()
                {
                    let r = self.install(old);
                    self.report(r)
                }
            }
            separator(ui);
            if item(ui, "Preferences…", "", true) {
                self.dialog = Some(Dialog::Preferences {
                    dev: self.dev,
                    ai_disabled: self.ai_disabled,
                    save_chats: self.save_chats,
                    confirm_hardware: self.confirm_hardware,
                    bridge: self.bridge.enabled,
                });
            }
        });
        menu(ui, "View", 260., 133., |ui, item| {
            for (name, visible) in
                [("Side panel", &mut self.panes.layout.left), ("Output", &mut self.monitor.show)]
            {
                if item(ui, name, if *visible { "✓" } else { "" }, true) {
                    *visible = !*visible;
                }
            }
            if !self.ai_disabled && item(ui, "Assistant", if self.panes.layout.right { "✓" } else { "" }, true) {
                self.panes.layout.right = !self.panes.layout.right;
            }
            separator(ui);
            if item(ui, "Files", "Ctrl+Shift+E", true) {
                self.panes.files()
            }
            if item(ui, "Libraries", "Ctrl+Shift+I", true) {
                self.open_libraries(None);
            }
            for (name, key, back) in [("Next tab", "Ctrl+Tab", false), ("Previous tab", "Ctrl+Shift+Tab", true)] {
                if item(ui, name, key, !self.panes.tabs.is_empty()) {
                    self.cycle(back)
                }
            }
            if item(ui, "Pin inspector", "", true) {
                self.panes.layout.left = true;
                self.panes.section = 1;
            }
            if self.project.graph.is_some() && item(ui, "Parts", "", true) {
                let r = self.attach();
                self.report(r);
            }
        });
        menu(ui, "Project", 247., 181., |ui, item| {
            if item(ui, "New file…", "", true) {
                self.dialog = Some(Dialog::new_file())
            }
            if item(ui, "Add wiring to sketch", "", idle) {
                let r = self.attach();
                self.report(r);
            }
            if item(ui, crate::libraries::FROM_CATALOG, "", idle) {
                self.open_libraries(None);
            }
            for (label, zip) in [(crate::libraries::FROM_FOLDER, false), (crate::libraries::FROM_ZIP, true)] {
                if item(ui, label, "", idle && !self.libraries.busy()) {
                    self.add_library(ui.ctx(), zip);
                }
            }
            separator(ui);
            if item(ui, "Forget project trust", "", idle) {
                match self.book.forget_trust(&self.project.name) {
                    Ok(()) => self.notice = "Project trust cleared".into(),
                    Err(e) => self.notice = e.to_string(),
                }
            }
            if item(
                ui,
                "Sample pins and UART…",
                "",
                idle && embedded_lab::desktop::wiring_kind(&self.board).is_some(),
            ) {
                self.dialog = Some(Dialog::Sample)
            }
            if item(ui, "Build", "Ctrl+B", idle) {
                self.ask_build(ui.ctx(), false, None)
            }
            #[cfg(target_os = "linux")]
            if item(ui, "Upload…", "Ctrl+U", idle && self.agent.ready()) {
                self.on_board = true;
                self.ask_upload(ui.ctx())
            }
            if item(ui, "Run", "F5", idle && embedded_lab::desktop::wiring_kind(&self.board).is_some()) {
                self.use_simulator();
                self.ask_build_live(ui.ctx())
            }
            if item(ui, "Run & Check", "Shift+F5", idle && embedded_lab::desktop::supports_run_check(&self.board))
            {
                self.use_simulator();
                self.ask_build(ui.ctx(), true, None)
            }
            if is_source_tab(&self.active) && item(ui, "Delete active file", "", source) {
                self.dialog = Some(Dialog::Delete(self.active.clone()))
            }
        });
        menu(ui, "Tools", 294., 203., |ui, item| {
            if item(ui, "Simulator setup…", "", true) {
                self.dialog = Some(Dialog::Setup(Box::new(crate::setup::Status::new(&self.book))));
            }
            if item(ui, "Run history…", "", idle) {
                self.dialog = Some(Dialog::History(crate::history::History::load(ui.ctx(), None)));
            }
            #[cfg(target_os = "linux")]
            if item(ui, "USB serial ports…", "", true) {
                self.dialog = Some(Dialog::Ports(crate::ports::Ports::load(ui.ctx())));
            }
            #[cfg(target_os = "linux")]
            if item(ui, "Connect serial monitor…", "", true) {
                self.dialog = Some(Dialog::SerialConnect(Box::new(crate::serial_port::Flow::new(
                    ui.ctx(),
                    self.monitor.baud,
                    self.selected_port.clone(),
                ))));
            }
            if item(ui, "Serial monitor", "", true) {
                self.monitor.tab = 2;
                self.monitor.show = true;
            }
            if item(ui, "Go to first diagnostic", "F8", true) {
                self.diagnostic()
            }
            separator(ui);
            for (label, slow) in [("Replay 1 Hz", true), ("Replay 2 Hz", false)] {
                if item(ui, label, "", idle) {
                    let r = self.monitor.replay(slow);
                    self.report(r);
                    self.panes.section = 1;
                    self.panes.layout.left = true;
                }
            }
            separator(ui);
            let examples = [
                ("Blink example", "Blink"),
                ("RGB example", "RGB"),
                ("Analog example", "Analog"),
                ("Mega light divider", "Light"),
            ];
            for (label, kind) in examples
                .into_iter()
                .chain(crate::project::GPIO_EXAMPLES.iter().map(|&(kind, label)| (label, kind)))
                .chain(crate::project::ESP_ANALOG_EXAMPLES.iter().map(|&(kind, label)| (label, kind)))
            {
                if item(ui, label, if kind == "RGB" { "Ctrl+Shift+N" } else { "" }, idle) {
                    self.new_project(kind)
                }
            }
        });
        menu(ui, "Help", 195., 0., |ui, item| {
            if item(ui, "Keyboard shortcuts", "", true) {
                self.dialog = Some(Dialog::Info(
                    "Keyboard shortcuts",
                    "Ctrl+N   New sketch\nCtrl+Alt+N   New circuit\nCtrl+O   Open sketch\nCtrl+S   Save all\nCtrl+Shift+E   Show files\nCtrl+Tab   Next tab\nCtrl+F   Find\nCtrl+G   Go to line\nCtrl+B   Build\nCtrl+U   Upload to board\nF5   Run live simulation\nShift+F5   Run & Check\nEsc   Cancel build, drag or wire\nR   Rotate selection or placement\nSpace + drag   Pan\nF8   First diagnostic",
                ));
            }
            if item(ui, "About SiFlux", "", true) {
                self.dialog = Some(Dialog::Info(
                    "About SiFlux",
                    if self.ai_disabled {
                        "Rust desktop preview · Arduino sketch editor with AVR and experimental ESP sketch simulation.\nReview all sources before approving a build. Classic AVR and ESP32 physical uploads are supported on Linux."
                    } else {
                        "Rust desktop preview · Arduino sketch editor with AVR and experimental ESP sketch simulation.\nReview all sources before approving a build. Classic AVR and ESP32 physical uploads are supported on Linux. Send shares the indicated context with the selected assistant."
                    },
                ));
            }
        });
        if self.dev {
            menu(ui, "Dev", 238., 0., |ui, item| {
                section(ui, "Previews");
                for &scenario in crate::preview::SCENARIOS {
                    if self.ai_disabled && matches!(scenario.title, "Chat reply" | "Circuit diff" | "Source diff")
                    {
                        continue;
                    }
                    if item(ui, scenario.title, "", true) {
                        self.open_preview(scenario);
                    }
                }
                separator(ui);
                if item(ui, "Restart app", "", idle && !self.agent.busy()) {
                    self.request_restart();
                }
            });
        }
    }
    fn header(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(r, 0., rgb(0x1f2023));
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1_f32, BORDER));
        let compact_run = self.project.graph.is_some() || r.width() < 1020.;
        let narrow = r.width() < 920.;
        #[cfg(target_os = "linux")]
        let on_board = self.on_board;
        let ctrl_h = 30.;
        let ctrl_y = r.center().y - ctrl_h / 2.;
        #[cfg(target_os = "linux")]
        let wide_primary = on_board && !compact_run;
        #[cfg(not(target_os = "linux"))]
        let wide_primary = false;
        let run_width = if wide_primary {
            154.
        } else if narrow {
            92.
        } else {
            100.
        };
        let run = Rect::from_min_size(pos2(r.right() - run_width - 10., ctrl_y), vec2(run_width, ctrl_h));
        let build_width = if narrow { 72. } else { 78. };
        let build = Rect::from_min_size(pos2(run.left() - build_width - 6., ctrl_y), vec2(build_width, ctrl_h));
        #[cfg(target_os = "linux")]
        let port_width = if narrow { 96. } else { 128. };
        #[cfg(not(target_os = "linux"))]
        let port_width = 0.;
        let min_board = if self.dev && narrow { 70. } else { 96. };
        let board_width =
            (r.width() - (if wide_primary { 752. } else { 696. }) - port_width).clamp(min_board, 186.);
        let target_width = board_width + port_width;
        let target =
            Rect::from_min_size(pos2(build.left() - target_width - 17., ctrl_y), vec2(target_width, ctrl_h));
        let board = Rect::from_min_size(target.min, vec2(board_width, ctrl_h));
        #[cfg(target_os = "linux")]
        let port_rect = Rect::from_min_size(pos2(board.right(), target.top()), vec2(port_width, ctrl_h));
        let end = if self.dev {
            (target.left() - 4.).min(r.left() + 420.)
        } else {
            (target.left() - 4.).min(r.left() + 368.)
        };
        let menu = Rect::from_min_max(r.min + vec2(12., 6.), pos2(end, r.bottom() - 6.));
        let mut bar = pane(ui, menu, "menu");
        MenuBar::new().ui(&mut bar, |ui| self.menus(ui));
        for x in [end, target.left() - 9., build.left() - 9.] {
            p.vline(x + 0.5, r.center().y - 9. ..=r.center().y + 9., Stroke::new(1_f32, rgb(0x3d3f44)));
        }
        let title_rect = Rect::from_min_max(pos2(end + 3., r.top()), target.left_bottom() - vec2(12., 0.));
        let title = format!("{}{}", self.project.main(), if self.dirty() { " *" } else { "" });
        let galley = p.layout_no_wrap(title, FontId::monospace(13.), INK);
        // Hide the name rather than clip it; the window title still carries it.
        if title_rect.width() >= galley.size().x {
            p.galley(pos2(title_rect.center().x, r.center().y) - galley.size() / 2., galley, INK);
        }
        // Board | destination pill
        let target_enabled = !self.monitor.busy() && !self.upload_busy();
        p.rect(target, 2., FIELD, Stroke::new(1_f32, rgb(0x3c3e42)), StrokeKind::Inside);
        let board_enabled = target_enabled && !self.project.graph.as_ref().is_some_and(|g| g["version"] != 2);
        let name = self.board_name();
        let button_label = if name.contains("ATmega") {
            name.trim_start_matches("Arduino ")
                .replace("ATmega", "")
                .replace(" (Old Bootloader)", " old")
                .replace("Pro / Pro Mini", "Pro Mini")
        } else if narrow {
            name.trim_start_matches("Arduino ").to_owned()
        } else {
            name.to_owned()
        };
        let board_res = ui
            .interact(
                board,
                ui.id().with("board-pill"),
                if board_enabled { Sense::click() } else { Sense::hover() },
            )
            .on_hover_text(format!("Select board · {name}"));
        if board_enabled && board_res.hovered() {
            p.rect_filled(board.shrink(1.), CornerRadius { nw: 1, sw: 1, ne: 0, se: 0 }, rgb(0x24262a));
        }
        let board_text_rect = Rect::from_min_max(board.min + vec2(9., 0.), board.max - vec2(18., 0.));
        text(
            &p.with_clip_rect(board_text_rect),
            board_text_rect.left_center(),
            Align2::LEFT_CENTER,
            &button_label,
            12.5,
            if board_enabled { INK } else { MUTED },
        );
        text(&p, board.right_center() - vec2(10., 0.), Align2::CENTER_CENTER, "›", 13., MUTED);
        if board_res.clicked() && board_enabled {
            self.dialog = Some(Dialog::Board(crate::board_picker::Picker::new(self)));
        }
        #[cfg(target_os = "linux")]
        {
            p.vline(board.right() + 0.5, target.top() + 5. ..=target.bottom() - 5., SEP);
            let sim_ok = embedded_lab::desktop::supports_run_check(&self.board);
            let port_res = ui
                .interact(
                    port_rect,
                    ui.id().with("port-pill"),
                    if target_enabled { Sense::click() } else { Sense::hover() },
                )
                .on_hover_text(match (on_board, &self.selected_port) {
                    (false, _) if sim_ok => "Runs in the offline simulator. Click to pick a USB board.".into(),
                    (false, _) => "No simulator for this board · Build only. Click to pick a USB board.".into(),
                    (true, Some(port)) => format!(
                        "Uploads to /dev/{} ({}). Click to change.",
                        port.tty,
                        crate::ports::friendly_bridge(port)
                    ),
                    (true, None) => "Choose a USB port for upload and serial monitor.".into(),
                });
            let pop_id = Popup::default_response_id(&port_res);
            let pop_open = Popup::is_id_open(ui.ctx(), pop_id);
            let hot = target_enabled && (port_res.hovered() || pop_open);
            let tint = match (on_board, self.selected_port.is_some(), hot) {
                (false, _, false) => rgb(0x1b2030),
                (false, _, true) => rgb(0x232a3d),
                (true, true, false) => rgb(0x172725),
                (true, true, true) => rgb(0x1e322f),
                (true, false, hot) => {
                    if hot {
                        rgb(0x24262a)
                    } else {
                        FIELD
                    }
                }
            };
            p.rect_filled(port_rect.shrink(1.), CornerRadius { nw: 0, sw: 0, ne: 1, se: 1 }, tint);
            let mark = port_rect.left_center() + vec2(11., 0.);
            let live = on_board && (self.selected_port.is_some() || self.monitor.physical_active());
            if on_board {
                crate::ports::square(&p, mark, if live { crate::TEAL } else { rgb(0x64676e) });
            } else {
                crate::ports::diamond(&p, mark, 4., if sim_ok { SIM } else { MUTED });
            }
            let port_label = if !on_board {
                if narrow { "Sim" } else { "Simulator" }
            } else {
                self.selected_port.as_ref().map(|port| port.tty.as_str()).unwrap_or(if narrow {
                    "Port"
                } else {
                    "No port"
                })
            };
            let ready = if on_board { self.selected_port.is_some() } else { sim_ok };
            let port_text_rect = Rect::from_min_max(port_rect.min + vec2(19., 0.), port_rect.max - vec2(16., 0.));
            text(
                &p.with_clip_rect(port_text_rect),
                port_text_rect.left_center(),
                Align2::LEFT_CENTER,
                port_label,
                12.,
                if ready && target_enabled { INK } else { MUTED },
            );
            text(&p, port_rect.right_center() - vec2(9., 0.), Align2::CENTER_CENTER, "▾", 11., MUTED);
            // A thin accent under the header names the destination from anywhere in the window.
            let accent = if on_board { crate::TEAL } else { SIM };
            p.hline(r.x_range(), r.bottom() - 1., Stroke::new(2_f32, accent.gamma_multiply(0.45)));
            if port_res.clicked() && target_enabled {
                if !pop_open {
                    self.port_popover.get_or_insert_with(crate::ports::Watch::new).rescan_now();
                }
                Popup::toggle_id(ui.ctx(), pop_id);
            }
            Popup::from_response(&port_res)
                .id(pop_id)
                .open_memory(None)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .align(RectAlign::BOTTOM_END)
                .frame(Frame::popup(ui.style()).inner_margin(0).corner_radius(4).fill(PANEL).stroke(BUTTON_BORDER))
                .show(|ui| {
                    let ports = self.port_popover.get_or_insert_with(crate::ports::Watch::new);
                    let current = if on_board { self.selected_port.as_ref() } else { None };
                    if let Some(pick) = ports.popover(ui, !on_board, sim_ok, current) {
                        match pick {
                            crate::ports::Pick::Simulator => self.use_simulator(),
                            crate::ports::Pick::Port(port) => {
                                self.selected_port = Some(port);
                                self.on_board = true;
                            }
                        }
                        Popup::close_id(ui.ctx(), pop_id);
                    }
                });
        }
        if self.monitor.busy() {
            if self.monitor.sample.ready {
                let stop = toolbar_action(
                    ui,
                    &p,
                    run,
                    "stop",
                    ToolbarKind::Stop,
                    "Stop",
                    (!compact_run).then_some("Esc"),
                    ui.is_enabled(),
                );
                if stop.on_hover_text("Stop simulation · Esc").clicked() {
                    self.monitor.contacts.stop = true;
                }
                return;
            }
            let cancel = toolbar_secondary(ui, &p, build, "cancel", "Cancel", false, ui.is_enabled());
            if cancel.on_hover_text("Cancel build · Esc").clicked() {
                self.cancel_run()
            }
        } else {
            let build_enabled = ui.is_enabled() && !self.upload_busy();
            let build_res = toolbar_secondary(ui, &p, build, "build", "Build", !narrow, build_enabled);
            if build_res.on_hover_text("Build project · Ctrl+B").clicked() && build_enabled {
                self.ask_build(ui.ctx(), false, None)
            }
        }
        #[cfg(target_os = "linux")]
        if on_board {
            self.upload_primary(ui, &p, run, compact_run);
            return;
        }
        let sim_kind = embedded_lab::desktop::wiring_kind(&self.board);
        let enabled = ui.is_enabled() && !self.monitor.busy() && sim_kind.is_some();
        let res = toolbar_action(ui, &p, run, "run", ToolbarKind::Simulator, "Run", Some("F5"), enabled);
        if res.clicked() && enabled {
            self.ask_build_live(ui.ctx())
        }
        let tip = if self.project.standalone_only() {
            crate::project::ESP_ADC_SIMULATION_LIMIT
        } else if sim_kind.as_deref().is_some_and(|kind| kind.starts_with("ESP ")) {
            "Run in QEMU simulator · F5"
        } else if sim_kind.is_some() {
            "Run in simavr simulator · F5"
        } else {
            "No simulator for this board · Build only"
        };
        res.on_hover_text(tip);
    }
    /// The Upload primary that replaces Run while a USB board is the destination.
    #[cfg(target_os = "linux")]
    fn upload_primary(&mut self, ui: &mut Ui, p: &Painter, rect: Rect, compact: bool) {
        let supported = embedded_lab::desktop::supports_upload(&self.board);
        let enabled =
            ui.is_enabled() && supported && !self.monitor.busy() && !self.upload_busy() && self.agent.ready();
        let res = toolbar_action(
            ui,
            p,
            rect,
            "upload",
            ToolbarKind::Upload,
            "Upload",
            (!compact).then_some("Ctrl+U"),
            enabled,
        );
        let tip = match (&self.selected_port, supported) {
            (_, false) => "Upload unavailable for this board. Pick a classic AVR or ESP32 board.".into(),
            (Some(port), _) if self.confirm_hardware => {
                format!("Build and review upload to /dev/{} · Ctrl+U", port.tty)
            }
            (Some(port), _) => format!("Build and upload to /dev/{} · Ctrl+U", port.tty),
            (None, _) => "Choose a USB port and upload · Ctrl+U".into(),
        };
        if res.on_hover_text(tip).clicked() && enabled {
            self.ask_upload(ui.ctx());
        }
    }
    pub(super) fn board_name(&self) -> &str {
        self.profiles.iter().find(|(id, _)| id == &self.board).map_or("No board", |(_, n)| n)
    }
    pub fn close_tab(&mut self) {
        self.panes.tabs.retain(|name| name != &self.active);
        self.active = self.panes.tabs.last().cloned().unwrap_or_default();
    }
    fn file_paths(book: &crate::Book, project: &str, names: &[&str]) -> crate::Result<String> {
        let dir = book.location()?.join(project);
        let paths = names
            .iter()
            .map(|name| dir.join(name).into_os_string().into_string())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Cannot copy a non-UTF-8 path as text")?;
        Ok(paths.join("\n"))
    }
    fn files(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        let list = Rect::from_min_max(r.min, r.max - vec2(0., 30.));
        p.rect_filled(list, 0., FIELD);
        let root = Rect::from_min_size(list.min, vec2(list.width(), 30.));
        let rows = if self.panes.layout.collapsed {
            0
        } else {
            self.project.listed_files().count() + usize::from(self.project.graph.is_some())
        };
        let mut folder = ui.interact(root, ui.id().with("root"), Sense::click());
        let libraries_top = root.bottom() + root.height() * rows as f32;
        let libraries_height = if self.panes.layout.collapsed { 0. } else { self.library_height() };
        let libraries = Rect::from_min_max(
            pos2(list.left(), libraries_top),
            pos2(list.right(), (libraries_top + libraries_height).min(list.bottom())),
        );
        let blank = Rect::from_min_max(pos2(list.left(), libraries.bottom()), list.max);
        let mut toggle = folder.clicked();
        if blank.is_positive() {
            folder = folder.union(ui.interact(blank, ui.id().with("blank"), Sense::click()));
        }
        let paste = |ui: &mut Ui, clipboard: &Option<FileClipboard>, dialog: &mut Option<Dialog>| {
            if let Some(file) = clipboard
                && item(ui, "Paste As…", "", true, 0.)
            {
                *dialog = Some(file.paste());
            }
        };
        folder.context_menu(|ui| {
            ui.set_width(160.);
            let label = if self.panes.layout.collapsed { "Expand" } else { "Collapse" };
            toggle |= item(ui, label, "", true, 0.);
            paste(ui, &self.file_clipboard, &mut self.dialog);
            if item(ui, "New file…", "", true, 0.) {
                self.dialog = Some(Dialog::new_file());
            }
        });
        if toggle {
            self.panes.layout.collapsed = !self.panes.layout.collapsed;
        }
        let start = root.left_center();
        let direction = if self.panes.layout.collapsed { vec2(4., 0.) } else { vec2(0., 4.) };
        let a = start + vec2(8., 0.);
        p.add(Shape::convex_polygon(
            vec![
                a + direction * 0.5,
                a - direction * 0.5 + direction.rot90(),
                a - direction * 0.5 - direction.rot90(),
            ],
            MUTED,
            Stroke::NONE,
        ));
        folder_icon(&p, start + vec2(32., 0.), !self.panes.layout.collapsed);
        text(&p, start + vec2(46., 0.), Align2::LEFT_CENTER, &self.project.name, 13., INK);
        if !self.panes.layout.collapsed {
            let main = self.project.main();
            let files = self.project.listed_files().map(|(name, _)| name.as_str());
            let current = if self.wiring { "circuit.json" } else { self.active.as_str() };
            if self.panes.selection.as_ref().is_some_and(|s| s.active != current) {
                self.panes.clear_selection();
            }
            let keys: Vec<_> = std::iter::once(main.as_str())
                .chain(files.filter(|&name| name != main))
                .chain(self.project.graph.as_ref().map(|_| "circuit.json"))
                .collect();
            let modifiers = ui.input(|input| input.modifiers);
            let mut target = None;
            for (i, &key) in keys.iter().enumerate() {
                let row = root.translate(vec2(0., 30. * (i + 1) as f32));
                let res = ui.interact(row, ui.id().with(key), Sense::click());
                let selection = self.panes.selection.as_ref();
                let active = selection.map_or(key == current, |s| s.names.contains(key));
                if active || res.hovered() || res.context_menu_opened() {
                    p.rect_filled(row, 0., if active { rgb(0x303236) } else { rgb(0x242629) });
                }
                if !self.ai_disabled && key == "AGENTS.md" {
                    agent_icon(&p, row.left_center() + vec2(48.5, 0.));
                } else {
                    let at = row.left_center() + vec2(44., -6.);
                    p.add(Shape::line(
                        vec![at, at + vec2(5., 0.), at + vec2(9., 4.), at + vec2(9., 12.), at + vec2(0., 12.), at],
                        Stroke::new(1.2_f32, if key == main { rgb(0xa7cde7) } else { INK }),
                    ));
                }
                text(
                    &p,
                    row.left_center() + vec2(62., 0.),
                    Align2::LEFT_CENTER,
                    key,
                    13.,
                    if active { Color32::WHITE } else { rgb(0xc7c9cc) },
                );
                let mut open = false;
                res.context_menu(|ui| {
                    ui.set_width(160.);
                    open |= item(ui, "Open", "", true, 0.);
                    let group = selection.filter(|s| active && s.names.len() > 1);
                    let names = group.map_or_else(
                        || vec![key],
                        |group| keys.iter().copied().filter(|k| group.names.contains(*k)).collect(),
                    );
                    let source = group.is_none() && is_source_tab(key);
                    separator(ui);
                    if item(ui, "Cut", "", source, 0.) {
                        self.file_clipboard = Some(FileClipboard::Cut(key.into()));
                        self.notice = format!("Cut {key}. Choose Paste As… to move it.");
                    }
                    if item(ui, "Copy", "", group.is_none(), 0.) {
                        let text = if let Some(text) = self.project.files.get(key) {
                            text.clone()
                        } else {
                            self.project.graph.as_ref().map(ToString::to_string).unwrap_or_default()
                        };
                        ui.ctx().copy_text(text.clone());
                        self.file_clipboard = source.then(|| FileClipboard::Copy(key.into(), text));
                        self.notice = format!("Copied {key}");
                    }
                    paste(ui, &self.file_clipboard, &mut self.dialog);
                    separator(ui);
                    if item(ui, "Copy Path", "", self.saved, 0.) {
                        match Self::file_paths(&self.book, &self.project.name, &names) {
                            Ok(paths) => ui.ctx().copy_text(paths),
                            Err(e) => self.notice = e.to_string(),
                        }
                    }
                    if item(ui, "Copy Relative Path", "", true, 0.) {
                        ui.ctx().copy_text(names.join("\n"));
                    }
                    if item(ui, "New file…", "", true, 0.) {
                        self.dialog = Some(Dialog::new_file());
                    }
                    if source {
                        separator(ui);
                        if item(ui, "Rename…", "", true, 0.) {
                            self.dialog = Some(Dialog::rename_file(key));
                        }
                        if item(ui, "Delete…", "", true, 0.) {
                            self.dialog = Some(Dialog::Delete(key.into()));
                        }
                    }
                });
                if open || res.clicked() {
                    target = Some((i, open));
                }
            }
            if let Some((index, menu_open)) = target {
                if !menu_open && (modifiers.ctrl || modifiers.shift) {
                    let selection = self.panes.selection.get_or_insert_with(|| FileSelection {
                        active: current.into(),
                        anchor: current.into(),
                        names: keys.iter().filter(|&&row| row == current).map(|&row| row.into()).collect(),
                    });
                    selection.change(&keys, index, modifiers);
                    ui.ctx().request_repaint();
                } else {
                    let key = keys[index];
                    self.panes.clear_selection();
                    self.wiring = key == "circuit.json";
                    if !self.wiring {
                        self.active = key.into();
                    }
                }
            }
            if libraries.is_positive() {
                self.library_tree(ui, libraries);
            }
        }
        if flat(ui, Rect::from_min_max(list.left_bottom(), r.max).shrink(3.), "+ New file", false).clicked() {
            self.dialog = Some(Dialog::new_file())
        }
    }
    fn sidebar(&mut self, ui: &mut Ui) {
        ui.set_min_size(ui.max_rect().size());
        let r = ui.max_rect();
        if let Some(pending) = &self.agent.pending {
            tab(ui, 0., "Changes", 90., true);
            let mut body =
                pane(ui, Rect::from_min_max(r.min + vec2(16., 54.), r.max - vec2(14., 12.)), "change-list");
            pending.review.list(&mut body);
            return;
        }
        let heading = Rect::from_min_size(r.min, vec2(r.width(), 39.));
        text(
            ui.painter(),
            heading.left_center() + vec2(14., 0.),
            Align2::LEFT_CENTER,
            SECTIONS[self.panes.section],
            13.,
            INK,
        );
        ui.painter().hline(heading.x_range(), heading.bottom() - 0.5, SEP);
        let area = Rect::from_min_max(heading.left_bottom(), r.max);
        if self.panes.section == LIBRARIES {
            self.library_heading(ui, heading);
            self.library_panel(ui, area);
            return;
        }
        let mut body = pane(ui, area, "side");
        if self.panes.section == 0
            && self.wiring
            && let Some(g) = &mut self.project.graph
        {
            let mut lib = pane(
                &mut body,
                Rect::from_min_max(area.min + vec2(14., 14.), area.max - vec2(16., 14.)),
                "library",
            );
            lib.add_enabled_ui(!self.monitor.busy(), |ui| self.canvas.tools(ui, g));
        } else if self.panes.section == 1 {
            let mut inspector = pane(&mut body, area.shrink(9.), "inspector");
            let stale = self.stale();
            let measured = self.monitor.result["measurement"].is_object();
            if self.monitor.analyzer.available() && inspector.button("Open logic analyzer").clicked() {
                self.monitor.show = true;
                self.monitor.tab = 3;
            }
            if self.project.graph.is_some() {
                if measured {
                    let kind = if self.monitor.source.is_none() {
                        "Replay"
                    } else if stale {
                        "Previous snapshot"
                    } else {
                        "Check"
                    };
                    if inspector.button(format!("{kind} · Open trace")).clicked() {
                        self.monitor.show = true;
                        self.monitor.tab = 1;
                    }
                }
                self.canvas.pins(
                    &mut inspector,
                    self.monitor.sample,
                    &mut self.monitor.contacts,
                    stale,
                    &mut self.panes.layout.pins,
                    &mut self.monitor.analyzer,
                );
                if std::mem::take(&mut self.monitor.analyzer.open) {
                    self.monitor.show = true;
                    self.monitor.tab = 3;
                }
                if self.canvas.locating() {
                    self.wiring = true;
                }
            } else if measured {
                if self.monitor.source.is_none() {
                    inspector.strong("Replay");
                }
                ScrollArea::vertical()
                    .id_salt("trace-inspector")
                    .show(&mut inspector, |ui| self.monitor.inspector(ui, stale));
            } else if self.monitor.analyzer.available() {
                if stale {
                    inspector.colored_label(Color32::YELLOW, "Previous snapshot");
                }
                inspector.strong("Sampled GPIO");
                inspector.label("Choose pins in Signals. Host samples can miss pulses. Unwired inputs may float.");
            } else {
                inspector.strong("No circuit");
                inspector.label(
                    "Use Project → Add wiring to sketch to inspect pins, or Tools → Replay to view a saved trace.",
                );
            }
        } else {
            self.files(&mut body)
        }
    }
    fn workspace(&mut self, ui: &mut Ui) {
        if let Some(pending) = &mut self.agent.pending {
            if let Some(accept) = pending.review.show(ui) {
                self.decide_wiring(accept);
                ui.ctx().request_repaint();
            }
            return;
        }
        if self.wiring
            && let Some(g) = &mut self.project.graph
        {
            self.canvas.diff_available = self.last_wiring.is_some() && !self.monitor.busy() && !self.agent.busy();
            self.canvas.draw(
                ui,
                g,
                self.monitor.sample,
                self.monitor.busy() || !ui.is_enabled(),
                &mut self.monitor.contacts,
            );
            if std::mem::take(&mut self.canvas.show_diff) {
                self.dialog = Some(Dialog::CircuitDiff);
            }
            return;
        }
        let r = ui.max_rect();
        if self.active.is_empty() {
            let button = Rect::from_center_size(r.center(), r.size().min(vec2(300., 32.)));
            if flat(ui, button, "Open a project file    Ctrl+Shift+E", false).clicked() {
                self.panes.files();
            }
            return;
        }
        let open = |project: &crate::Project, k: &str| {
            project.has_text(k) || crate::libraries::compare::valid(project, k)
        };
        self.panes.tabs.retain(|k| open(&self.project, k));
        if !open(&self.project, &self.active) {
            self.active = self.project.main();
        }
        if !self.panes.tabs.contains(&self.active) {
            self.panes.tabs.push(self.active.clone())
        }
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 37.));
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, SEP);
        let comparing = self.active.starts_with(crate::libraries::COMPARE);
        let find = if comparing {
            Rect::from_min_max(pos2(bar.right(), bar.top()), bar.max)
        } else {
            let Some(code) = self.project.text(&self.active) else { return };
            self.editor.search(ui, bar, code)
        };
        let strip = Rect::from_min_max(bar.min + vec2(3., 0.), pos2(find.left() - 33., bar.bottom()));
        let mut tabs = pane(ui, strip, "tabs");
        let mut x = 0.;
        let mut close = false;
        ScrollArea::horizontal().scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden).show(
            &mut tabs,
            |ui| {
                for name in &self.panes.tabs {
                    let label = crate::libraries::tab_label(name);
                    let label = label.as_str();
                    let w = ui.painter().layout_no_wrap(label.into(), FontId::monospace(13.), INK).size().x.ceil()
                        + 52.;
                    let rect = Rect::from_min_size(ui.max_rect().min + vec2(x, 0.), vec2(w, bar.height()));
                    let (open, dismiss) = file_tab(ui, rect, label, name == &self.active);
                    if open || dismiss {
                        self.active = name.clone();
                        close = dismiss;
                    }
                    x += w + 3.;
                }
                ui.set_min_size(vec2(x, bar.height()));
            },
        );
        if close {
            self.close_tab();
            return;
        }
        let center = pos2((strip.left() + x).min(strip.right()) + 15., bar.center().y);
        let add = Rect::from_center_size(center, Vec2::splat(30.));
        let new = ui.interact(add, Id::new("new-file-tab"), Sense::click()).on_hover_text("New file");
        if new.hovered() || new.has_focus() {
            ui.painter().rect(add, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
        }
        for d in [vec2(6., 0.), vec2(0., 6.)] {
            ui.painter().line_segment([center - d, center + d], Stroke::new(1.4_f32, MUTED));
        }
        if new.clicked() {
            self.dialog = Some(Dialog::new_file())
        }
        if comparing {
            self.compare_view(ui, Rect::from_min_max(bar.left_bottom(), r.max));
        } else if crate::libraries::split_key(&self.active).is_some() {
            self.library_editor(ui, Rect::from_min_max(bar.left_bottom(), r.max));
        } else if let Some(code) = self.project.files.get_mut(&self.active) {
            let paper = Rect::from_min_max(bar.left_bottom(), r.max);
            ui.painter().rect_filled(paper, 0., PAPER);
            let mut source = pane(ui, paper, "source");
            if self.editor.show(&mut source, &self.active, code) {
                self.edited();
            }
            if self.monitor.sample.ready && self.stale() {
                self.monitor.contacts.stop = true;
            }
        }
    }
    fn open_api_key_dialog(&mut self, provider: crate::provider::Provider) {
        self.dialog = Some(Dialog::ApiKey {
            provider,
            key: Default::default(),
            remember: self.agent.keys.remembered(provider),
            error: String::new(),
        });
    }
    fn provider_meta(&self, provider: crate::provider::Provider) -> (&'static str, Color32) {
        if provider.client().is_some() {
            if self.agent.missing.contains(&provider) {
                ("Not installed", rgb(0x6c6e74))
            } else {
                ("Installed", MUTED)
            }
        } else if provider.needs_key() {
            if self.agent.keys.get(provider).is_some() {
                if self.agent.keys.remembered(provider) { ("Key saved", GREEN) } else { ("Session key", GREEN) }
            } else {
                ("Needs key", AMBER)
            }
        } else if provider == self.agent.provider
            && self.agent.catalog.checked()
            && self.agent.choices().is_empty()
        {
            ("No models", AMBER)
        } else {
            ("Local", MUTED)
        }
    }
    fn conversation(&mut self, ui: &mut Ui) {
        ui.set_width(ui.available_width());
        if self.agent.messages.is_empty() && self.agent.status.is_empty() {
            ui.add_space(14.);
            ui.strong(if self.agent.chat_only { "Ask about Arduino" } else { "What should we change?" });
            ui.add_space(4.);
            let hint = if self.agent.chat_only {
                "Ask a question without sharing project files."
            } else {
                "Describe a task. Edits apply to the sketch in place with one-click Undo."
            };
            ui.add(Label::new(RichText::new(hint).size(12.).color(MUTED)).wrap());
            if let Some(setup) = self.agent.setup_hint() {
                ui.add_space(10.);
                let provider = self.agent.provider;
                let needs_key = provider.needs_key() && self.agent.key().is_none();
                Frame::new()
                    .inner_margin(Margin::symmetric(9, 8))
                    .corner_radius(3)
                    .fill(rgb(0x211e1a))
                    .stroke(Stroke::new(1_f32, rgb(0x66553e)))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(Label::new(RichText::new(setup).size(12.).color(INK)).wrap());
                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            if needs_key {
                                if chat_button(
                                    ui,
                                    "Add API key…",
                                    ChatBtnStyle::Amber,
                                    self.agent.ready(),
                                    28.,
                                    None,
                                    false,
                                    None,
                                )
                                .clicked()
                                {
                                    self.open_api_key_dialog(provider);
                                }
                            } else if provider.builtin().is_empty()
                                && chat_button(
                                    ui,
                                    "Detect models",
                                    ChatBtnStyle::Default,
                                    !self.agent.catalog.loading() && self.agent.ready(),
                                    28.,
                                    Some(ChatIcon::Refresh),
                                    false,
                                    None,
                                )
                                .clicked()
                            {
                                self.agent.refresh_models(ui.ctx());
                            }
                        });
                    });
            }
            if !self.agent.chat_only {
                ui.add_space(12.);
                let fun = FUN_STARTERS[self.panes.fun_starter % FUN_STARTERS.len()];
                for (label, prompt) in CORE_STARTERS.iter().copied().chain(std::iter::once(fun)) {
                    let width = ui.available_width();
                    let (rect, res) = ui.allocate_exact_size(vec2(width, 32.), Sense::click());
                    let res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(prompt);
                    let hovered = res.hovered() || res.has_focus();
                    let stroke = if hovered { Stroke::new(1_f32, crate::TEAL) } else { SEP };
                    let fill = if hovered { rgb(0x222428) } else { PANEL };
                    let fg = if hovered { Color32::WHITE } else { INK };
                    let p = ui.painter();
                    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
                    let arrow_fg = if hovered { crate::TEAL } else { rgb(0x6c6e74) };
                    text(p, pos2(rect.right() - 9., rect.center().y), Align2::RIGHT_CENTER, "↵", 13., arrow_fg);
                    let text_rect = Rect::from_min_max(
                        pos2(rect.left() + 9., rect.top()),
                        pos2(rect.right() - 26., rect.bottom()),
                    );
                    let font = FontId::monospace(13.);
                    let shown = fit_label(p, label, &font, text_rect.width().max(12.));
                    let galley = p.layout_no_wrap(shown, font, fg);
                    p.with_clip_rect(text_rect.intersect(ui.clip_rect())).galley(
                        pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5),
                        galley,
                        fg,
                    );
                    if res.clicked() {
                        self.panes.draft = prompt.into();
                    }
                    ui.add_space(4.);
                }
            }
        }
        for (index, (role, body)) in self.agent.messages.iter().enumerate() {
            chat_message(ui, role, body);
            if let Some(commands) = self.agent.commands.get(&index) {
                crate::theme::suggested_commands(ui, commands);
            }
            // The latest change has its own box below while its diff is available.
            let latest = index + 1 == self.agent.messages.len() && !self.agent.diff.is_empty();
            if self.agent.edits.contains(&index) && !latest {
                ui.add_space(4.);
                ui.label(RichText::new("Changed the project").size(12.).color(MUTED));
            }
        }
        if let Some(activity) = self.agent.activity() {
            ui.add_space(10.);
            let frame = Frame::new()
                .inner_margin(Margin { left: 10, right: 8, top: 7, bottom: 7 })
                .corner_radius(3)
                .fill(rgb(0x181a1d))
                .stroke(SEP)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(activity.scope).size(11.5).color(MUTED)).wrap());
                    for update in activity.updates {
                        ui.add_space(3.);
                        ui.add(Label::new(RichText::new(update).size(12.).color(INK)).wrap().selectable(true));
                    }
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Spinner::new().size(13.).color(crate::TEAL));
                        ui.colored_label(crate::TEAL, activity.stage);
                        ui.colored_label(MUTED, format!("· {}s", activity.started.elapsed().as_secs()));
                    });
                });
            let bar = Rect::from_min_max(
                frame.response.rect.min,
                pos2(frame.response.rect.left() + 2., frame.response.rect.bottom()),
            );
            ui.painter().rect_filled(bar, 1., crate::TEAL);
        }
        if !self.agent.status.is_empty() {
            ui.add_space(8.);
            let status = self.agent.status.as_str();
            let quiet = matches!(status, "Undone" | "Stopped" | "waiting" | "No reply was saved")
                || status.starts_with("Started with")
                || status.starts_with("Applied")
                || status.starts_with("Review");
            let (fill, stroke, text_color) = if quiet {
                (PANEL, SEP, MUTED)
            } else {
                (rgb(0x24191b), Stroke::new(1_f32, rgb(0x6e353d)), rgb(0xf0b4b6))
            };
            Frame::new().inner_margin(Margin::symmetric(9, 7)).corner_radius(3).fill(fill).stroke(stroke).show(
                ui,
                |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(status).size(12.).color(text_color)).wrap());
                    if self.agent.pending.is_none()
                        && !self.agent.busy()
                        && let Some((role, body)) = self.agent.messages.last()
                        && role == "You"
                    {
                        ui.add_space(5.);
                        if chat_button(ui, "Restore prompt", ChatBtnStyle::Default, true, 26., None, false, None)
                            .clicked()
                        {
                            self.panes.draft = body.clone();
                        }
                    }
                },
            );
        }
        let has_diff = !self.agent.diff.is_empty();
        let can_circuit_diff = self.agent.pending.is_none() && self.last_wiring.is_some() && !self.agent.busy();
        let can_undo = self.agent.pending.is_none()
            && !self.agent.busy()
            && self.undo_review.as_ref().is_some_and(|(_, after)| after == &self.project);
        if has_diff || can_circuit_diff || can_undo {
            let diff_open = self.panes.changes_open;
            ui.add_space(8.);
            Frame::new().inner_margin(Margin::ZERO).corner_radius(3).fill(PANEL).stroke(SEP).show(ui, |ui| {
                ui.set_width(ui.available_width());
                Frame::new().inner_margin(Margin::symmetric(8, 6)).fill(rgb(0x202124)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if has_diff {
                            let (adds, dels) = diff_counts(&self.agent.diff);
                            let arrow = if diff_open { "▾" } else { "▸" };
                            let arrow_clicked =
                                chat_button(ui, arrow, ChatBtnStyle::Quiet, true, 26., None, false, None)
                                    .clicked();
                            let title_clicked =
                                chat_button(ui, "Changes", ChatBtnStyle::Quiet, true, 26., None, false, None)
                                    .clicked();
                            if arrow_clicked || title_clicked {
                                self.panes.changes_open = !diff_open;
                                ui.ctx().request_repaint();
                            }
                            if adds > 0 {
                                ui.colored_label(rgb(0xb1e5c2), format!("+{adds}"));
                            }
                            if dels > 0 {
                                ui.colored_label(rgb(0xf0b4b6), format!("-{dels}"));
                            }
                        } else {
                            ui.strong("Applied changes");
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if can_undo
                                && chat_button(
                                    ui,
                                    "Undo changes",
                                    ChatBtnStyle::Default,
                                    !self.monitor.busy(),
                                    26.,
                                    None,
                                    false,
                                    None,
                                )
                                .clicked()
                                && let Some((old, _)) = self.undo_review.take()
                            {
                                let result = self.install(old);
                                self.report(result);
                                self.agent.build = None;
                                self.agent.status = "Undone".into();
                                if has_diff && self.agent.edits.remove(&(self.agent.messages.len() - 1)) {
                                    self.save_chat();
                                }
                            }
                            if can_circuit_diff
                                && chat_button(
                                    ui,
                                    "Circuit diff",
                                    ChatBtnStyle::Default,
                                    !self.monitor.busy(),
                                    26.,
                                    None,
                                    false,
                                    None,
                                )
                                .on_hover_text("View the last applied wiring changes")
                                .clicked()
                            {
                                self.dialog = Some(Dialog::CircuitDiff);
                            }
                        });
                    });
                });
                if has_diff && diff_open {
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), SEP);
                    Frame::new().inner_margin(Margin::symmetric(4, 4)).fill(FIELD).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        show_diff(ui, &self.agent.diff);
                    });
                }
            });
        }
        let mut trust_action: Option<bool> = None;
        if self.agent.pending.is_none()
            && let Some((base, board, simulate)) = &self.agent.build
        {
            if *base != self.project || *board != self.board {
                self.agent.build = None;
                self.agent.status = "Snapshot changed. Build request expired.".into();
            } else {
                let label = if *simulate { "Trust & simulate" } else { "Trust & build" };
                let title = format!("{} · {}", base.name, self.board_name());
                let turbo = self.agent.turbo;
                let monitor_busy = self.monitor.busy();
                ui.add_space(8.);
                Frame::new()
                    .inner_margin(Margin::ZERO)
                    .corner_radius(3)
                    .fill(PANEL)
                    .stroke(Stroke::new(1_f32, rgb(0x46577d)))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        Frame::new().inner_margin(Margin::symmetric(8, 6)).fill(rgb(0x1d212b)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.colored_label(SIM, RichText::new(title).strong());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new("No sandbox").size(11.).color(MUTED));
                                });
                            });
                        });
                        Frame::new().inner_margin(Margin::symmetric(8, 7)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                Label::new(
                                    RichText::new("Review all files. Only run trusted code and tools.")
                                        .size(12.)
                                        .color(MUTED),
                                )
                                .wrap(),
                            );
                            if turbo {
                                ui.add_space(3.);
                                ui.add(
                                    Label::new(
                                        RichText::new(
                                            "Turbo sends the project and first compiler error location for one repair if compilation fails.",
                                        )
                                        .size(11.5)
                                        .color(AMBER),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(4.);
                            ui.collapsing("Snapshot", |ui| {
                                for (name, source) in base.firmware() {
                                    ui.colored_label(crate::TEAL, name);
                                    ui.add(Label::new(RichText::new(source).monospace()).wrap());
                                }
                                if *simulate && let Some(graph) = &base.graph {
                                    ui.add(Label::new(format!("{graph:#}")).wrap());
                                }
                            });
                            ui.add_space(6.);
                            ui.horizontal(|ui| {
                                if chat_button(ui, label, ChatBtnStyle::Primary, !monitor_busy, 28., None, false, None)
                                    .clicked()
                                {
                                    trust_action = Some(true);
                                }
                                if chat_button(ui, "Skip", ChatBtnStyle::Quiet, true, 28., None, false, None).clicked() {
                                    trust_action = Some(false);
                                }
                            });
                        });
                    });
            }
        }
        match trust_action {
            Some(true) => {
                if let Err(e) = self.trust_agent_build(ui.ctx().clone()) {
                    self.agent.status = e.to_string();
                }
            }
            Some(false) => self.agent.build = None,
            None => {}
        }
        ui.add_space(8.);
    }
    fn chat(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        ui.set_min_size(panel.size());
        self.agent.ensure_models(ui.ctx());

        // Top header bar (single crisp 44px workbench rail matching app scale)
        let header_rect = Rect::from_min_size(panel.min, vec2(panel.width(), 44.));
        ui.painter().rect_filled(header_rect, 0., PANEL);
        ui.painter().hline(panel.x_range(), header_rect.bottom(), SEP);
        let mut header = pane(ui, header_rect.shrink2(vec2(10., 7.)), "chat-header");
        let mut refreshed = false;
        // Codex usage bars need the room of the longer label.
        let narrow = panel.width() < if self.agent.provider.has_limits() { 390. } else { 310. };
        header.horizontal_centered(|ui| {
            let mut provider = self.agent.provider;
            let title = format!("{}▾", provider.label());
            let button = chat_button(
                ui,
                &title,
                ChatBtnStyle::Default,
                self.agent.ready(),
                28.,
                Some(ChatIcon::Provider(provider)),
                false,
                None,
            )
            .on_hover_text("Choose assistant backend");
            if button.clicked() {
                self.agent.detect_clients();
            }
            Popup::menu(&button).width(284.).show(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for (g_idx, group) in crate::provider::ProviderGroup::ALL.iter().enumerate() {
                    if g_idx > 0 {
                        ui.add_space(4.);
                        ui.separator();
                    }
                    ui.label(RichText::new(group.label()).size(12.).color(MUTED));
                    for &choice in crate::provider::Provider::ALL.iter().filter(|p| p.group() == *group) {
                        let found = !self.agent.missing.contains(&choice);
                        let (meta, meta_color) = self.provider_meta(choice);
                        let selected = provider == choice;
                        let mut res = chat_menu_row(
                            ui,
                            choice.label(),
                            Some((meta, meta_color)),
                            Some(choice),
                            selected,
                            found,
                            false,
                        );
                        res = match choice.client() {
                            Some(path) if !found => res.on_disabled_hover_text(format!("Not installed at {path}")),
                            Some(path) => res.on_hover_text(format!("Installed at {path}")),
                            None => res,
                        };
                        if res.clicked() {
                            provider = choice;
                        }
                    }
                }
            });
            if provider != self.agent.provider {
                self.agent.select(provider);
                self.panes.reset_draft();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if narrow { "+" } else { "+ New" };
                if chat_button(
                    ui,
                    label,
                    ChatBtnStyle::Default,
                    self.agent.pending.is_none(),
                    28.,
                    None,
                    false,
                    None,
                )
                .on_hover_text("New chat")
                .clicked()
                {
                    self.agent.reset();
                    self.panes.reset_draft();
                }
                self.chat_history(ui);
                if self.agent.provider.has_limits() {
                    refreshed = self.agent.limits.show(ui);
                }
                let provider = self.agent.provider;
                if provider.needs_key() {
                    let (label, hint, style) = match (self.agent.key(), self.agent.keys.remembered(provider)) {
                        (None, _) => ("API key", "Add an API key", ChatBtnStyle::Amber),
                        (Some(_), true) => (
                            "Key ✓",
                            "Key saved on this computer. Click to change or remove.",
                            ChatBtnStyle::Default,
                        ),
                        (Some(_), false) => (
                            "Key ✓",
                            "Key kept for this session. Click to change or remove.",
                            ChatBtnStyle::Default,
                        ),
                    };
                    if chat_button(ui, label, style, self.agent.ready(), 28., None, false, None)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.open_api_key_dialog(provider);
                    }
                }
            });
        });

        // Unified docked composer at the bottom (native 13pt / 28px controls, zero clipping)
        let composer_height = (panel.height() - 150.).clamp(150., 172.);
        let composer_rect = Rect::from_min_max(panel.left_bottom() - vec2(0., composer_height), panel.max);
        ui.painter().rect_filled(composer_rect, 0., PANEL);
        ui.painter().hline(panel.x_range(), composer_rect.top(), SEP);

        // Conversation stream occupies the recessed PAPER region between header and composer
        let stream_rect = Rect::from_min_max(
            pos2(panel.left(), header_rect.bottom() + 1.),
            pos2(panel.right(), composer_rect.top()),
        );
        ui.painter().rect_filled(stream_rect, 0., PAPER);
        let mut history = pane(ui, stream_rect.shrink2(vec2(10., 2.)), "conversation");
        if self.agent.diff.is_empty() {
            self.panes.changes_open = false;
        }
        ScrollArea::vertical().stick_to_bottom(!self.panes.changes_open).auto_shrink([false, false]).show(
            &mut history,
            |ui| {
                self.conversation(ui);
            },
        );

        // Composer inner layout: [top strip: Agent|Chat left, Turbo + AGENTS.md right] [input box + controls]
        let inner = composer_rect.shrink2(vec2(10., 8.));
        let strip_rect = Rect::from_min_size(inner.min, vec2(inner.width(), 30.));
        let mut strip = pane(ui, strip_rect, "chat-settings");
        strip.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let enabled = self.agent.ready();
            let mut chat = self.agent.chat_only;
            let scope_tip = (!chat).then(|| {
                let names =
                    self.project.listed_files().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
                format!(
                    "Sent to {}\nIncludes unsaved files and chat history. Check for sensitive data before sending.\n{names}",
                    self.agent.provider.destination()
                )
            });
            Frame::new().inner_margin(Margin::same(1)).corner_radius(2).fill(FIELD).stroke(SEP).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 1.;
                for (text_label, is_chat) in [("Agent", false), ("Chat", true)] {
                    let active = chat == is_chat;
                    let w = (ui
                        .painter()
                        .layout_no_wrap(text_label.to_owned(), FontId::monospace(13.), INK)
                        .size()
                        .x
                        + 14.)
                        .ceil();
                    let (rect, mut res) = ui.allocate_exact_size(
                        vec2(w, 24.),
                        if enabled { Sense::click() } else { Sense::hover() },
                    );
                    if enabled {
                        res = res.on_hover_cursor(CursorIcon::PointingHand);
                    }
                    if !is_chat
                        && let Some(tip) = &scope_tip
                    {
                        res = res.on_hover_text(tip);
                    } else if is_chat {
                        res = res.on_hover_text("Chat only without sharing project files");
                    }
                    let hovered = enabled && (res.hovered() || res.has_focus());
                    let fill = if active {
                        rgb(0x2f3137)
                    } else if hovered {
                        rgb(0x232529)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let fg = if !enabled {
                        rgb(0x6c6e74)
                    } else if active || hovered {
                        Color32::WHITE
                    } else {
                        MUTED
                    };
                    if fill != Color32::TRANSPARENT {
                        ui.painter().rect_filled(rect, 1., fill);
                    }
                    text(ui.painter(), rect.center(), Align2::CENTER_CENTER, text_label, 13., fg);
                    if res.clicked() {
                        chat = is_chat;
                    }
                }
            });
            if chat != self.agent.chat_only {
                self.agent.reset();
                self.agent.chat_only = chat;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                if !chat {
                    if panel.width() >= 290.
                        && self.project.files.contains_key("AGENTS.md")
                        && chat_button(ui, "AGENTS.md", ChatBtnStyle::Default, enabled, 28., None, false, None)
                            .on_hover_text("Open project instructions")
                            .clicked()
                    {
                        self.active = "AGENTS.md".into();
                        self.wiring = false;
                        self.panes.section = 2;
                    }
                    let hint = "Auto-apply wiring and repair failed approved builds. Devices stay off.";
                    let (turbo_label, turbo_style) = if self.agent.turbo {
                        ("Turbo ON", ChatBtnStyle::Amber)
                    } else {
                        ("Turbo", ChatBtnStyle::Default)
                    };
                    if chat_button(
                        ui,
                        turbo_label,
                        turbo_style,
                        enabled,
                        28.,
                        Some(ChatIcon::Turbo),
                        false,
                        None,
                    )
                    .on_hover_text(hint)
                    .clicked()
                    {
                        self.agent.turbo = !self.agent.turbo;
                    }
                }
            });
        });

        // Recessed prompt input box + bottom control bar inside one framed unit
        let box_rect = Rect::from_min_max(pos2(inner.left(), strip_rect.bottom() + 6.), inner.max);
        let input_rect = Rect::from_min_max(box_rect.min + vec2(8., 6.), box_rect.max - vec2(8., 38.));
        let mut input = pane(ui, input_rect, "draft");
        let id = input.id().with("prompt");
        let focused = input.memory(|m| m.has_focus(id));
        let box_stroke = if focused { Stroke::new(1_f32, crate::TEAL) } else { BUTTON_BORDER };
        ui.painter().rect(box_rect, 2., FIELD, box_stroke, StrokeKind::Inside);

        let enter = focused
            && input.is_enabled()
            && !Popup::is_any_open(input.ctx())
            && input.input_mut(|i| {
                // consume_key ignores extra Shift modifiers, which would eat newlines.
                let before = i.events.len();
                i.events.retain(|event| {
                    !matches!(event,
                        Event::Key { key: Key::Enter, pressed: true, modifiers, .. }
                            if modifiers.is_none()
                    )
                });
                i.events.len() != before
            });
        ScrollArea::vertical().show(&mut input, |ui| {
            ui.add(
                TextEdit::multiline(&mut self.panes.draft)
                    .id(id)
                    .hint_text(format!("Ask {}…", self.agent.provider.label()))
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            );
        });
        if refreshed {
            input.memory_mut(|m| m.request_focus(id));
        }

        let mut controls = pane(
            ui,
            Rect::from_min_max(box_rect.left_bottom() + vec2(6., -35.), box_rect.max - vec2(6., 4.)),
            "chat-controls",
        );
        let busy = self.agent.busy() || self.agent.verifying;
        let can_send = self.agent.ready() && !self.panes.draft.trim().is_empty();
        let mut send = enter;
        controls.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let efforts = self.agent.provider.efforts();
            let models = self.agent.choices();
            // The menu keeps its layout for models without levels; those offer the default only.
            let has_effort = efforts.len() > 1;
            let current_effort_raw = efforts.get(self.agent.effort).copied().unwrap_or("Default");
            let current_effort_disp = crate::provider::Provider::display_effort(current_effort_raw);
            let font13 = FontId::monospace(13.);
            let send_text = if busy { "Stop" } else { "Send" };
            let send_w =
                (ui.painter().layout_no_wrap(send_text.to_owned(), font13.clone(), INK).size().x + 36.).ceil();
            let refresh_w = 34.;
            let model_max_w = (ui.available_width() - send_w - refresh_w - 8.).max(80.);

            if models.is_empty() {
                let note = if self.agent.catalog.loading() {
                    "Detecting…"
                } else if self.agent.provider.needs_key() && self.agent.key().is_none() {
                    "Add API key"
                } else {
                    "No models"
                };
                chat_button(ui, note, ChatBtnStyle::Default, false, 28., None, false, Some(model_max_w));
            } else {
                let current = models.get(self.agent.model);
                let current_raw = current.map_or("", |m| m.id.as_str());
                let current_display = current.map(|m| m.display()).unwrap_or_default();
                let btn_label = if has_effort && self.agent.effort > 0 {
                    format!("{current_display} · {current_effort_disp}")
                } else {
                    current_display.clone()
                };
                let tip = if has_effort {
                    format!("Model: {current_display} ({current_raw})\nThinking Level: {current_effort_disp}")
                } else if current_display == current_raw {
                    current_raw.to_owned()
                } else {
                    format!("{current_display} ({current_raw})")
                };
                let model_btn = chat_button(
                    ui,
                    &btn_label,
                    ChatBtnStyle::Default,
                    self.agent.ready(),
                    28.,
                    None,
                    true,
                    Some(model_max_w),
                )
                .on_hover_text(tip);
                let pop_id = Popup::default_response_id(&model_btn);
                if model_btn.clicked() {
                    self.panes.model_search.clear();
                }
                let popup_w = if has_effort { 436. } else { 286. };
                let left_w = if has_effort { 246. } else { 270. };
                let right_w = 166.;
                let show_search = models.len() > 4 || self.agent.provider.builtin().is_empty();
                Popup::from_toggle_button_response(&model_btn)
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .width(popup_w)
                    .show(|ui| {
                        let query = self.panes.model_search.trim().to_ascii_lowercase();
                        let matched_count = models
                            .iter()
                            .filter(|model| {
                                query.is_empty()
                                    || model.id.to_ascii_lowercase().contains(&query)
                                    || model.display().to_ascii_lowercase().contains(&query)
                            })
                            .count();
                        let list_h = (matched_count as f32 * 30.).clamp(30., 260.);
                        let search_h = if show_search { 37. } else { 0. };
                        let right_h = if has_effort { 36. + efforts.len() as f32 * 30. } else { 0. };
                        let col_h = (search_h + list_h).max(right_h);

                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            // Left column: searchable model list filling its full slot.
                            ui.allocate_ui_with_layout(vec2(left_w, col_h), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(left_w);
                                ui.spacing_mut().item_spacing.y = 3.;
                                if show_search {
                                    let search_id = ui.id().with("model-filter");
                                    let (srect, _) = ui.allocate_exact_size(vec2(left_w, 30.), Sense::hover());
                                    let focused = ui.memory(|m| m.has_focus(search_id));
                                    paint_search_icon(
                                        ui.painter(),
                                        pos2(srect.left() + 10., srect.center().y),
                                        if focused { crate::TEAL } else { MUTED },
                                    );
                                    let field_rect = Rect::from_min_max(
                                        pos2(srect.left() + 24., srect.top() + 3.),
                                        pos2(srect.right() - 4., srect.bottom() - 4.),
                                    );
                                    let resp = pane(ui, field_rect, "model-search-pane").add(
                                        TextEdit::singleline(&mut self.panes.model_search)
                                            .id(search_id)
                                            .hint_text(RichText::new("Search models…").color(MUTED))
                                            .frame(false)
                                            .desired_width(field_rect.width()),
                                    );
                                    if model_btn.clicked() {
                                        resp.request_focus();
                                    }
                                    let line_color = if focused { SIM } else { BORDER };
                                    ui.painter().hline(
                                        srect.x_range(),
                                        srect.bottom() - 1.,
                                        Stroke::new(if focused { 1.5_f32 } else { 1_f32 }, line_color),
                                    );
                                    ui.add_space(4.);
                                }
                                let mut any = false;
                                let avail_list_h = (col_h - search_h).max(list_h);
                                let mut draw_list = |ui: &mut Ui| {
                                    ui.set_width(left_w);
                                    ui.spacing_mut().item_spacing.y = 2.;
                                    for (idx, model) in models.iter().enumerate() {
                                        let (raw, display) = (&model.id, model.display());
                                        if !query.is_empty()
                                            && !raw.to_ascii_lowercase().contains(&query)
                                            && !display.to_ascii_lowercase().contains(&query)
                                        {
                                            continue;
                                        }
                                        any = true;
                                        let selected = idx == self.agent.model;
                                        let mut row =
                                            chat_menu_row(ui, &display, None, None, selected, true, true);
                                        if display != *raw {
                                            row = row.on_hover_text(raw);
                                        }
                                        if row.clicked() {
                                            self.agent.choose_model(idx);
                                            self.panes.model_search.clear();
                                            if !has_effort {
                                                Popup::close_id(ui.ctx(), pop_id);
                                            }
                                        }
                                    }
                                    if !any {
                                        ui.label(RichText::new("No matching models").size(12.).color(MUTED));
                                    }
                                };
                                if matched_count > 8 {
                                    ScrollArea::vertical()
                                        .id_salt("model-list")
                                        .max_height(avail_list_h)
                                        .auto_shrink([false, false])
                                        .show(ui, draw_list);
                                } else {
                                    draw_list(ui);
                                }
                            });

                            // Right column: Thinking Level (when supported by this provider)
                            if has_effort {
                                let sep_x = ui.cursor().left() + 1.;
                                let top = ui.cursor().top();
                                ui.painter().vline(sep_x, top..=(top + col_h), SEP);
                                ui.add_space(4.);
                                ui.allocate_ui_with_layout(
                                    vec2(right_w, col_h),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(right_w);
                                        ui.spacing_mut().item_spacing.y = 2.;
                                        let (hrect, _) =
                                            ui.allocate_exact_size(vec2(right_w, 30.), Sense::hover());
                                        text(
                                            ui.painter(),
                                            pos2(hrect.left() + 6., hrect.center().y),
                                            Align2::LEFT_CENTER,
                                            "Thinking Level",
                                            12.,
                                            MUTED,
                                        );
                                        ui.painter().hline(hrect.x_range(), hrect.bottom() - 1., SEP);
                                        ui.add_space(4.);
                                        for (idx, &effort) in efforts.iter().enumerate() {
                                            if !models.get(self.agent.model).is_none_or(|m| m.accepts(effort)) {
                                                continue;
                                            }
                                            let selected = self.agent.effort == idx;
                                            let label = crate::provider::Provider::display_effort(effort);
                                            if chat_menu_row(ui, label, None, None, selected, true, true).clicked()
                                            {
                                                self.agent.effort = idx;
                                            }
                                        }
                                    },
                                );
                            }
                        });
                    });
            }

            let refresh_tip = match &self.agent.catalog.error {
                Some(error) if !self.agent.provider.builtin().is_empty() => {
                    format!("Detect models again. Showing the built-in list. {error}")
                }
                _ => "Detect models again".into(),
            };
            if chat_button(
                ui,
                "",
                ChatBtnStyle::Default,
                !self.agent.catalog.loading() && self.agent.ready(),
                28.,
                Some(ChatIcon::Refresh),
                false,
                None,
            )
            .on_hover_text(refresh_tip)
            .clicked()
            {
                self.agent.refresh_models(ui.ctx());
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if chat_button(ui, "Stop", ChatBtnStyle::Danger, true, 28., Some(ChatIcon::Stop), false, None)
                        .clicked()
                    {
                        if self.agent.verifying {
                            self.cancel_run();
                        } else {
                            self.agent.cancel();
                        }
                    }
                } else {
                    let style = if can_send { ChatBtnStyle::Primary } else { ChatBtnStyle::Default };
                    send |= chat_button(ui, "Send", style, can_send, 28., Some(ChatIcon::Send), false, None)
                        .on_hover_text("Enter sends · Shift+Enter adds a line")
                        .clicked();
                }
            });
        });
        if send && can_send {
            let text = std::mem::take(&mut self.panes.draft);
            if let Err(e) = self.send_agent(&text, ui.ctx().clone()) {
                self.panes.draft = text;
                self.agent.status = e.to_string();
            }
        }
    }
    fn status(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let left = r.min + vec2(8., 2.);
        let chat = Rect::from_min_size(r.right_top() - vec2(92., -2.), vec2(84., 30.));
        let output =
            Rect::from_min_size(chat.min - vec2(if self.ai_disabled { 7. } else { 89. }, 0.), vec2(84., 30.));
        for (rect, label, on, is_chat) in [
            (output, "Output", &mut self.monitor.show, false),
            (chat, "Agents", &mut self.panes.layout.right, true),
        ] {
            if is_chat && self.ai_disabled {
                continue;
            }
            if flat(ui, rect, &format!("  {label}"), *on).clicked() {
                *on = !*on;
            }
            let icon = Rect::from_center_size(rect.left_center() + vec2(16., 0.), vec2(12., 12.));
            let pen = Stroke::new(1.3_f32, INK);
            ui.painter().rect_stroke(icon, 0., pen, StrokeKind::Inside);
            if !is_chat {
                ui.painter().hline(icon.x_range(), icon.bottom() - 4., pen);
            } else {
                ui.painter().vline(icon.right() - 4., icon.y_range(), pen);
            }
        }
        let mut x = left.x + 6.;
        if self.project.graph.is_some() && self.agent.pending.is_none() {
            let toggle = Rect::from_min_size(left, vec2(108., 30.));
            let label = if self.wiring { "Show code" } else { "Show wiring" };
            if flat(ui, toggle, label, true).clicked() {
                self.wiring = !self.wiring;
                self.panes.section = if self.monitor.sample.ready {
                    1
                } else if self.wiring {
                    0
                } else {
                    2
                };
            }
            x = toggle.right() + 12.;
        }
        let mut status = Rect::from_min_max(pos2(x, r.top()), output.left_bottom() - vec2(12., 0.));
        if self.project.graph.is_some() {
            let volume = Rect::from_min_size(output.min - vec2(66., 0.), vec2(56., 30.));
            self.sound.control(ui, volume);
            status.max.x = volume.left() - 14.;
        }
        let p = ui.painter().with_clip_rect(status);
        let line = if self.editor.notice.is_empty() { &self.notice } else { &self.editor.notice };
        let notice = p.layout_no_wrap(line.clone(), FontId::monospace(12.), MUTED);
        if status.width() > notice.size().x + 300. {
            let (line, col) = (self.editor.line + 1, self.editor.column + 1);
            let place = if self.bridge.listening() { "Local · MCP bridge on" } else { "Local" };
            let info = format!("{place}   ·   Ln {line}, Col {col}   ·   UTF-8");
            text(&p, status.right_center(), Align2::RIGHT_CENTER, &info, 12., MUTED);
        }
        p.galley(status.left_center() - vec2(0., notice.size().y / 2.), notice, MUTED);
        ui.interact(status, ui.id().with("status"), Sense::hover()).on_hover_text(line);
    }
    fn output_panel(&mut self, ctx: &Context, frame: Frame, size: Vec2, reviewing: bool, wide_capture: bool) {
        #[cfg(target_os = "linux")]
        {
            use crate::run::Destination;
            let tty = self.selected_port.as_ref().map(|port| port.tty.as_str());
            let current = match &self.monitor.destination {
                Destination::Board(selected) => self.on_board && selected.as_deref() == tty,
                Destination::Simulator => !self.on_board,
            };
            if !current {
                self.monitor.destination = if self.on_board {
                    Destination::Board(tty.map(str::to_owned))
                } else {
                    Destination::Simulator
                };
            }
        }
        if self.monitor.show {
            let stale = self.stale();
            #[cfg(target_os = "linux")]
            let mut inline_action = crate::upload::InlineAction::None;
            let sketch = self.project.main();
            let panel = TopBottomPanel::bottom("output")
                .resizable(true)
                .default_height(self.panes.layout.output_height.unwrap_or(197.))
                .min_height(if self.monitor.tab == 3 { (size.y * 0.32).min(280.) } else { 20. })
                .max_height((size.y - if reviewing || wide_capture { 360. } else { 230. }).max(20.))
                .frame(frame)
                .show(ctx, |ui| {
                    #[cfg(target_os = "linux")]
                    {
                        let suppress_busy = matches!(self.upload, Some(crate::upload::InlineUpload::Building));
                        let build_progress = self.monitor.build_progress();
                        let build_elapsed = self.monitor.build_elapsed();
                        self.monitor.output_with(ui, stale, self.wiring, suppress_busy, |ui| {
                            inline_action = crate::upload::show_inline_banner(
                                ui,
                                &mut self.upload,
                                &sketch,
                                self.selected_port.as_ref(),
                                build_progress,
                                build_elapsed,
                            );
                        });
                    }
                    #[cfg(not(target_os = "linux"))]
                    {
                        let _ = &sketch;
                        self.monitor.output(ui, stale, self.wiring);
                    }
                });
            #[cfg(target_os = "linux")]
            self.apply_inline_action(ctx, inline_action);
            if let Some((file, line)) = self.monitor.jump.take()
                && let Some(text) = self.project.files.get(&file)
            {
                self.wiring = false;
                self.editor.goto(text, line);
                self.active = file;
                if !self.panes.tabs.contains(&self.active) {
                    self.panes.tabs.push(self.active.clone());
                }
            }
            fade_divider(ctx, "output", panel.response.rect.with_max_y(panel.response.rect.top() + 2.));
            if !reviewing {
                self.panes.layout.output_height = Some(panel.response.rect.height());
            }
        }
    }
    pub fn layout(&mut self, ctx: &Context) {
        let title = format!("{}{}  —  SiFlux", self.project.name, if self.dirty() { " *" } else { "" });
        if self.panes.last_title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.panes.last_title = title;
        }
        if self.monitor.sample.ready && self.project.graph.is_some() {
            if self.panes.before_live.is_none() {
                self.panes.before_live = Some((self.panes.layout.left, self.panes.section));
                self.panes.section = 1;
                self.panes.layout.left = true;
            }
            self.canvas.begin_live(&mut self.monitor.contacts);
        } else {
            self.canvas.end_live();
            if let Some((open, section)) = self.panes.before_live.take() {
                self.panes.layout.left = open;
                self.panes.section = if !self.wiring && section == 0 { 2 } else { section };
            }
        }
        if self.wiring && std::mem::take(&mut self.canvas.show_library) && self.panes.section != 1 {
            self.panes.section = 0;
        }
        if std::mem::take(&mut self.canvas.show_inspector) {
            self.panes.section = 1;
            self.panes.layout.left = true;
        }
        let size = ctx.content_rect().size();
        if size.x >= 840.
            && size.y >= 550.
            && ctx.input(|i| {
                let v = i.viewport();
                v.maximized != Some(true) && v.fullscreen != Some(true)
            })
        {
            self.panes.layout.window = size.into();
        }
        let width = size.x;
        let side = ((width - 410.) / 2.).clamp(190., 370.);
        let right = ((width - 410.) / 2.).clamp(200., 350.);
        let frame = Frame::NONE.fill(PANEL);
        let enabled = self.dialog.is_none();
        let reviewing = self.agent.pending.is_some();
        TopBottomPanel::top("header").exact_height(44.).frame(frame).show(ctx, |ui| {
            if !enabled || reviewing {
                ui.disable()
            }
            self.header(ui)
        });
        TopBottomPanel::bottom("status").exact_height(34.).frame(frame).show(ctx, |ui| self.status(ui));
        // Reserve enough horizontal space for both cursors and export controls.
        // Keep the same dock across tabs so switching views doesn't move the tabs.
        let layout = &self.panes.layout;
        let parts = self.wiring && !self.monitor.sample.ready && self.project.graph.is_some();
        let min_left = 180. + RAIL;
        let left_width = if layout.left { layout.left_width.unwrap_or(side + 2.).max(min_left) } else { RAIL };
        let right_width =
            if layout.right && !self.ai_disabled { layout.right_width.unwrap_or(right + 2.) } else { 0. };
        let wide_capture = self.monitor.analyzer.available() && width - left_width - right_width < 620.;
        if wide_capture {
            self.output_panel(ctx, frame, size, reviewing, wide_capture);
        }
        SidePanel::left("sidebar-rail")
            .resizable(false)
            .exact_width(RAIL)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(PAPER))
            .show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                let shown = |panes: &Panes| panes.layout.left && panes.section == LIBRARIES;
                let before = shown(&self.panes);
                sidebar_rail(ui, &mut self.panes, parts, reviewing);
                if !before && shown(&self.panes) {
                    self.open_libraries(None);
                }
            });
        // Saved widths include the rail, so existing layouts keep their divider position.
        for left in [true, false] {
            let layout = &self.panes.layout;
            let available = ctx.available_rect().width();
            let panel = if left && layout.left {
                SidePanel::left("side")
                    .default_width(layout.left_width.unwrap_or(side + 2.) - RAIL)
                    .width_range(180. ..=(side.max(width * 0.36) - RAIL).max(180.))
            } else if !left && !self.ai_disabled && layout.right && (!reviewing || available >= 604.) {
                let max = right.max(width * 0.38);
                SidePanel::right("chat")
                    .default_width(layout.right_width.unwrap_or(right + 2.))
                    .width_range(262. ..=if reviewing { max.min(available - 340.) } else { max })
            } else {
                continue;
            };
            let panel = panel.frame(frame).show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                if left { self.sidebar(ui) } else { self.chat(ui) }
            });
            let rect = panel.response.rect;
            if left {
                fade_divider(ctx, "side", rect.with_min_x(rect.right() - 2.));
                self.panes.layout.left_width = Some(rect.width() + RAIL);
            } else {
                fade_divider(ctx, "chat", rect.with_max_x(rect.left() + 2.));
                if !reviewing {
                    self.panes.layout.right_width = Some(rect.width());
                }
            }
        }
        if !wide_capture {
            self.output_panel(ctx, frame, size, reviewing, wide_capture);
        }
        if let Some(format) = self.monitor.analyzer.export.take()
            && self.export.is_none()
        {
            match self.book.export_trace(format, self.monitor.analyzer.export_job(format)) {
                Ok(job) => {
                    self.export = Some(job);
                    self.monitor.analyzer.message = "Exporting…".into();
                }
                Err(e) => self.monitor.analyzer.message = e.to_string(),
            }
        }
        if self.export.as_ref().is_some_and(|job| job.is_finished())
            && let Some(job) = self.export.take()
        {
            self.notice = job.join().unwrap_or_else(|_| "Trace export interrupted".into());
            self.monitor.analyzer.message.clear();
            ctx.request_repaint();
        } else if self.export.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        self.canvas.inspector_visible = self.panes.layout.left && self.panes.section == 1;
        CentralPanel::default().frame(frame).show(ctx, |ui| {
            if !enabled {
                ui.disable()
            }
            self.workspace(ui)
        });
        let contacts = &self.monitor.contacts;
        let live = self.monitor.sample.ready;
        let active = !self.closing
            && (!live || !(contacts.stop || contacts.restart || contacts.paused))
            && self.canvas.buzzer_active(self.monitor.sample, self.wiring && !reviewing && !self.monitor.busy());
        self.sound.sync(ctx, active);
    }
}

#[derive(Clone, Copy)]
enum ToolbarKind {
    Simulator,
    #[cfg(target_os = "linux")]
    Upload,
    Stop,
}

fn toolbar_secondary(
    ui: &mut Ui,
    p: &Painter,
    rect: Rect,
    id: &str,
    label: &str,
    show_icon: bool,
    enabled: bool,
) -> Response {
    let mut res = ui.interact(rect, ui.id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let down = enabled && res.is_pointer_button_down_on();
    let (fill, border, fg, icon_fg) = if !enabled {
        (rgb(0x1d1e21), rgb(0x2f3136), rgb(0x676a72), rgb(0x565960))
    } else if down {
        (rgb(0x2a2c31), rgb(0x5a5e66), Color32::WHITE, INK)
    } else if hot {
        (rgb(0x2f3237), rgb(0x4f5259), Color32::WHITE, INK)
    } else {
        (rgb(0x25272b), rgb(0x3b3d42), rgb(0xd7d9dd), rgb(0x9ea2ab))
    };
    p.rect(rect, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);
    if show_icon {
        let galley = p.layout_no_wrap(label.to_owned(), FontId::monospace(12.5), fg);
        let icon_w = 11.;
        let gap = 6.;
        let total = icon_w + gap + galley.size().x;
        let left = rect.center().x - total / 2.;
        paint_build_icon(p, pos2(left + icon_w / 2., rect.center().y), icon_fg);
        p.galley(pos2(left + icon_w + gap, rect.center().y - galley.size().y / 2.), galley, fg);
    } else {
        text(p, rect.center(), Align2::CENTER_CENTER, label, 12.5, fg);
    }
    res
}

#[allow(clippy::too_many_arguments)]
fn toolbar_action(
    ui: &mut Ui,
    p: &Painter,
    rect: Rect,
    id: &str,
    kind: ToolbarKind,
    label: &str,
    shortcut: Option<&str>,
    enabled: bool,
) -> Response {
    let mut res = ui.interact(rect, ui.id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let down = enabled && res.is_pointer_button_down_on();
    let (fill, border, fg, icon_fg, kbd_fill, kbd_border, kbd_fg) = if !enabled {
        (rgb(0x1d1e21), rgb(0x2f3136), rgb(0x676a72), rgb(0x565960), rgb(0x232529), rgb(0x303237), rgb(0x60636b))
    } else {
        match kind {
            ToolbarKind::Simulator => (
                if down {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 51)
                } else if hot {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 61)
                } else {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 41)
                },
                if down {
                    SIM
                } else if hot {
                    Color32::from_rgba_unmultiplied(164, 184, 255, 199)
                } else {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 133)
                },
                if hot { Color32::WHITE } else { rgb(0xeef2ff) },
                rgb(0x9ab2ff),
                Color32::from_rgba_unmultiplied(143, 168, 255, 41),
                Color32::from_rgba_unmultiplied(143, 168, 255, 71),
                rgb(0xc5d4ff),
            ),
            #[cfg(target_os = "linux")]
            ToolbarKind::Upload => (
                if down {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 48)
                } else if hot {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 59)
                } else {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 38)
                },
                if down {
                    crate::TEAL
                } else if hot {
                    Color32::from_rgba_unmultiplied(96, 228, 206, 199)
                } else {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 133)
                },
                if hot { Color32::WHITE } else { rgb(0xe8fbf7) },
                rgb(0x5be0ca),
                Color32::from_rgba_unmultiplied(72, 212, 190, 38),
                Color32::from_rgba_unmultiplied(72, 212, 190, 71),
                rgb(0x9dece0),
            ),
            ToolbarKind::Stop => (
                if down {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 52)
                } else if hot {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 64)
                } else {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 41)
                },
                if down {
                    rgb(0xf57882)
                } else if hot {
                    Color32::from_rgba_unmultiplied(245, 120, 130, 204)
                } else {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 140)
                },
                if hot { Color32::WHITE } else { rgb(0xffecef) },
                rgb(0xff7b85),
                Color32::from_rgba_unmultiplied(235, 97, 107, 41),
                Color32::from_rgba_unmultiplied(235, 97, 107, 74),
                rgb(0xffbcc2),
            ),
        }
    };
    p.rect(rect, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);

    let icon_center = pos2(rect.left() + 15., rect.center().y);
    match kind {
        ToolbarKind::Simulator => {
            p.add(Shape::convex_polygon(
                vec![icon_center + vec2(-3., -4.5), icon_center + vec2(4.5, 0.), icon_center + vec2(-3., 4.5)],
                icon_fg,
                Stroke::NONE,
            ));
        }
        #[cfg(target_os = "linux")]
        ToolbarKind::Upload => {
            let stroke = Stroke::new(1.6_f32, icon_fg);
            p.line_segment([icon_center + vec2(0., 2.5), icon_center + vec2(0., -4.5)], stroke);
            p.line_segment([icon_center + vec2(-3.5, -1.), icon_center + vec2(0., -4.5)], stroke);
            p.line_segment([icon_center + vec2(3.5, -1.), icon_center + vec2(0., -4.5)], stroke);
            p.line_segment([icon_center + vec2(-4.5, 5.), icon_center + vec2(4.5, 5.)], stroke);
        }
        ToolbarKind::Stop => {
            p.rect_filled(Rect::from_center_size(icon_center, vec2(8.5, 8.5)), 1.5, icon_fg);
        }
    }

    let label_left = rect.left() + 26.;
    if let Some(key) = shortcut {
        let kbd_galley = p.layout_no_wrap(key.to_owned(), FontId::monospace(10.5), kbd_fg);
        let kbd_w = (kbd_galley.size().x + 10.).ceil();
        let kbd_rect =
            Rect::from_min_size(pos2(rect.right() - kbd_w - 7., rect.center().y - 9.), vec2(kbd_w, 18.));
        p.rect(kbd_rect, 2., kbd_fill, Stroke::new(1_f32, kbd_border), StrokeKind::Inside);
        p.galley(kbd_rect.center() - kbd_galley.size() / 2., kbd_galley, kbd_fg);
        let label_rect =
            Rect::from_min_max(pos2(label_left, rect.top()), pos2(kbd_rect.left() - 4., rect.bottom()));
        text(&p.with_clip_rect(label_rect), label_rect.left_center(), Align2::LEFT_CENTER, label, 12.5, fg);
    } else {
        let label_rect = Rect::from_min_max(pos2(label_left, rect.top()), pos2(rect.right() - 8., rect.bottom()));
        text(&p.with_clip_rect(label_rect), label_rect.left_center(), Align2::LEFT_CENTER, label, 12.5, fg);
    }
    res
}

fn paint_build_icon(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    // Minimal diagonal wrench: shaft + open jaw at top-right.
    p.line_segment([center + vec2(-3.8, 3.8), center + vec2(1.2, -1.2)], stroke);
    p.line_segment([center + vec2(0.2, -3.8), center + vec2(2.6, -3.8)], stroke);
    p.line_segment([center + vec2(3.8, -0.2), center + vec2(3.8, -2.6)], stroke);
    p.line_segment([center + vec2(0.2, -3.8), center + vec2(1.2, -1.2)], stroke);
    p.line_segment([center + vec2(3.8, -0.2), center + vec2(1.2, -1.2)], stroke);
}

fn diff_counts(diff: &str) -> (usize, usize) {
    let mut adds = 0;
    let mut dels = 0;
    for line in diff.lines() {
        match line.as_bytes() {
            [b'+', b' ', ..] => adds += 1,
            [b'-', b' ', ..] => dels += 1,
            _ => {}
        }
    }
    (adds, dels)
}
