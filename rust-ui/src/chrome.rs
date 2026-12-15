use crate::{App, Dialog, Project, theme::*};
use eframe::egui::*;
use serde::{Deserialize, Serialize};

type MenuItem<'a> = &'a dyn Fn(&mut Ui, &str, &str, bool) -> bool;
fn menu(
    ui: &mut Ui,
    name: &str,
    width: f32,
    column: f32,
    content: impl FnOnce(&mut Ui, MenuItem<'_>),
) {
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
        text(
            ui.painter(),
            res.rect.center(),
            Align2::CENTER_CENTER,
            name,
            13.,
            INK,
        );
    }
    let x = res.rect.left() + 8.;
    ui.painter().hline(
        x..=x + 7.,
        res.rect.center().y + 8.,
        Stroke::new(1_f32, MUTED),
    );
    Popup::menu(&res)
        .frame(Frame::menu(ui.style()))
        .width(width + 10.)
        .show(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.;
            content(ui, &|ui, label, key, enabled| {
                item(ui, label, key, enabled, column)
            });
        });
}
fn item(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool, column: f32) -> bool {
    let (r, res) = ui.allocate_exact_size(
        vec2(ui.available_width(), 31.),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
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
    text(
        ui.painter(),
        r.left_center() + vec2(column, 0.),
        Align2::LEFT_CENTER,
        shortcut,
        13.,
        color,
    );
    if enabled && res.clicked() {
        ui.close();
        true
    } else {
        false
    }
}
fn separator(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(1_f32, PANEL));
}
fn section(ui: &mut Ui, label: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::hover());
    text(
        ui.painter(),
        r.left_center() + vec2(18., 0.),
        Align2::LEFT_CENTER,
        label,
        11.,
        MUTED,
    );
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutPrefs {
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

pub struct Panes {
    pub section: usize,
    pub tabs: Vec<String>,
    pub layout: LayoutPrefs,
    draft: String,
    last_title: String,
}
impl Default for Panes {
    fn default() -> Self {
        Self {
            section: 2,
            tabs: vec!["Untitled.ino".into()],
            layout: LayoutPrefs::default(),
            draft: String::new(),
            last_title: String::new(),
        }
    }
}

impl Panes {
    pub fn reset_draft(&mut self) {
        self.draft.clear();
    }
    pub fn files(&mut self) {
        self.layout.left = true;
        self.section = 2;
    }
}
impl App {
    pub fn open_menu(&mut self) {
        match self.book.names() {
            Ok(names) => self.dialog = Some(Dialog::Open(names)),
            Err(e) => self.notice = e.to_string(),
        }
    }
    pub fn quit(&mut self, ctx: &Context) {
        if self.dirty() || self.monitor.busy() {
            self.dialog = Some(Dialog::Close)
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
        let i = tabs
            .iter()
            .position(|id| *id == self.active)
            .unwrap_or_default();
        self.active = tabs[(i + if back { tabs.len() - 1 } else { 1 }) % tabs.len()].clone();
        self.wiring = false;
        if self.panes.section == 0 {
            self.panes.files()
        }
    }
    pub fn attach(&mut self) -> crate::Result<()> {
        if self.project.graph.is_none() {
            let g = Project::new("Circuit")
                .graph
                .ok_or("Missing initial wiring")?;
            self.canvas = crate::Canvas::load(&g)?;
            self.project.graph = Some(g);
            self.board = "uno".into();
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
                self.choose(Project::new("Sketch"), false)
            }
            if item(ui, "New circuit", "", idle) {
                self.choose(Project::new("Circuit"), false)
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
                let enabled =
                    source || self.wiring && idle && cmd.is_some_and(|c| self.canvas.enabled(c));
                if item(ui, name, key, enabled) {
                    if self.wiring {
                        self.canvas.command = cmd
                    } else {
                        let id = Id::new(("source", self.editor.session, &self.active));
                        ui.memory_mut(|m| m.request_focus(id));
                        match cmd {
                            Some(Command::Cut) => {
                                ui.ctx().send_viewport_cmd(ViewportCommand::RequestCut)
                            }
                            Some(Command::Copy) => {
                                ui.ctx().send_viewport_cmd(ViewportCommand::RequestCopy)
                            }
                            Some(Command::Paste) => {
                                ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste)
                            }
                            _ => {
                                let modifiers = Modifiers::COMMAND
                                    | if cmd.is_none() {
                                        Modifiers::SHIFT
                                    } else {
                                        Modifiers::NONE
                                    };
                                let key = if matches!(cmd, Some(Command::SelectAll)) {
                                    Key::A
                                } else {
                                    Key::Z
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
                }
            }
            separator(ui);
            if item(ui, "Find", "Ctrl+F", !self.active.is_empty()) {
                self.wiring = false;
                self.editor.go = false;
                self.editor.focus_find = true;
            }
            if item(ui, "Find next", "F3", source) {
                self.editor.find(&self.project.files[&self.active], false)
            }
            if item(ui, "Find previous", "Shift+F3", source) {
                self.editor.find(&self.project.files[&self.active], true)
            }
            if item(ui, "Go to line…", "Ctrl+G", !self.active.is_empty()) {
                self.wiring = false;
                self.editor.go = true;
                self.editor.focus_find = true;
            }
            separator(ui);
            if item(
                ui,
                "Last circuit diff",
                "",
                idle && self.last_wiring.is_some() && !self.agent.busy(),
            ) {
                self.dialog = Some(Dialog::CircuitDiff);
            }
            if item(ui, "Review edits…", "", idle) {
                self.dialog = Some(Dialog::Proposal(String::new()))
            }
            let can = self
                .undo_review
                .as_ref()
                .is_some_and(|(_, after)| after == &self.project);
            if item(ui, "Undo reviewed edits", "", can && idle)
                && let Some((old, _)) = self.undo_review.take()
            {
                let r = self.install(old);
                self.report(r)
            }
            separator(ui);
            if item(ui, "Preferences…", "", true) {
                self.dialog = Some(Dialog::Preferences(self.dev));
            }
        });
        menu(ui, "View", 260., 133., |ui, item| {
            for (name, visible) in [
                ("Side panel", &mut self.panes.layout.left),
                ("Output", &mut self.monitor.show),
                ("Codex", &mut self.panes.layout.right),
            ] {
                if item(ui, name, if *visible { "✓" } else { "" }, true) {
                    *visible = !*visible;
                }
            }
            separator(ui);
            if item(ui, "Files", "Ctrl+Shift+E", true) {
                self.panes.files()
            }
            if item(ui, "Next tab", "Ctrl+Tab", !self.panes.tabs.is_empty()) {
                self.cycle(false)
            }
            if item(
                ui,
                "Previous tab",
                "Ctrl+Shift+Tab",
                !self.panes.tabs.is_empty(),
            ) {
                self.cycle(true)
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
                self.dialog = Some(Dialog::Add)
            }
            if item(ui, "Add wiring to sketch", "", idle) {
                let r = self.attach();
                self.report(r);
            }
            separator(ui);
            if item(ui, "Forget project trust", "", idle) {
                match self.book.forget_trust(&self.project.name) {
                    Ok(()) => self.notice = "Project trust cleared".into(),
                    Err(e) => self.notice = e.to_string(),
                }
            }
            if item(ui, "Sample pins and UART…", "", idle && self.board == "uno") {
                self.dialog = Some(Dialog::Sample)
            }
            if item(ui, "Build", "Ctrl+B", idle) {
                self.ask_build(ui.ctx(), false, None)
            }
            if item(ui, "Run & Check", "F5", idle && self.board == "uno") {
                self.ask_build(ui.ctx(), true, None)
            }
            if (self.active.ends_with(".h") || self.active.ends_with(".cpp"))
                && item(ui, "Delete active file", "", source)
            {
                self.dialog = Some(Dialog::Delete(self.active.clone()))
            }
        });
        menu(ui, "Tools", 280., 170., |ui, item| {
            if item(ui, "Setup and folders…", "", true) {
                self.dialog = Some(Dialog::Setup(crate::setup::Status::new(&self.book)));
            }
            if item(ui, "Serial monitor", "", true) {
                self.monitor.tab = 2;
                self.monitor.show = true;
            }
            if item(ui, "Go to first diagnostic", "F8", true) {
                self.diagnostic()
            }
            separator(ui);
            for (label, kind) in [("Blink example", "Blink"), ("RGB example", "RGB")] {
                if item(
                    ui,
                    label,
                    if kind == "RGB" { "Ctrl+Shift+N" } else { "" },
                    idle,
                ) {
                    self.choose(Project::new(kind), false)
                }
            }
            for (label, slow) in [("Replay 1 Hz", true), ("Replay 2 Hz", false)] {
                if item(ui, label, "", idle) {
                    let r = self.monitor.replay(slow);
                    self.report(r);
                    self.panes.section = 1;
                    self.panes.layout.left = true;
                }
            }
        });
        menu(ui, "Help", 195., 0., |ui, item| {
            if item(ui, "Keyboard shortcuts", "", true) {
                self.dialog = Some(Dialog::Info(
                    "Keyboard shortcuts",
                    "Ctrl+N   New sketch\nCtrl+Alt+N   New circuit\nCtrl+O   Open sketch\nCtrl+S   Save all\nCtrl+Shift+E   Show files\nCtrl+Tab   Next tab\nCtrl+F   Find\nCtrl+G   Go to line\nCtrl+B   Build\nF5   Run & Check\nEsc   Cancel build, drag or wire\nR   Rotate selection or placement\nSpace + drag   Pan\nF8   First diagnostic",
                ));
            }
            if item(ui, "About SiFlux", "", true) {
                self.dialog = Some(Dialog::Info(
                    "About SiFlux",
                    "Rust desktop preview · Arduino sketch editor with Uno simulation.\nReview all sources before approving a build. Physical devices are disabled. Send shares the indicated context with the official Codex CLI.",
                ));
            }
        });
        if self.dev {
            menu(ui, "Dev", 238., 0., |ui, item| {
                section(ui, "Previews");
                for scenario in crate::preview::Scenario::ALL {
                    if item(ui, scenario.title(), "", true) {
                        self.open_preview(scenario);
                    }
                }
                separator(ui);
                if item(
                    ui,
                    "Restart app",
                    "",
                    !self.monitor.busy() && !self.agent.busy(),
                ) {
                    self.request_restart();
                }
            });
        }
    }
    fn header(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        gradient(&p, r, rgb(0x292a2c), rgb(0x202123));
        p.hline(
            r.x_range(),
            r.bottom() - 0.5,
            Stroke::new(1_f32, rgb(0x424346)),
        );
        let run_width = if self.project.graph.is_some() {
            97.
        } else {
            159.
        };
        let run = Rect::from_min_size(
            r.right_top() - vec2(run_width + 10., -6.),
            vec2(run_width, 32.),
        );
        let build = Rect::from_min_size(run.min - vec2(78., 0.), vec2(61., 32.));
        let board_width = (r.width() - 670.).clamp(120., 216.);
        let board = Rect::from_min_size(
            build.min - vec2(board_width + 18., 1.),
            vec2(board_width, 34.),
        );
        let end = if self.dev {
            (board.left() - 4.).min(r.left() + 420.)
        } else {
            (board.left() - 86.).min(r.left() + 368.)
        };
        let menu = Rect::from_min_max(r.min + vec2(12., 6.), pos2(end, r.bottom() - 6.));
        let mut bar = pane(ui, menu, "menu");
        MenuBar::new().ui(&mut bar, |ui| self.menus(ui));
        for x in [end, board.left() - 9., build.left() - 9., run.left() - 9.] {
            p.vline(
                x + 0.5,
                r.center().y - 10. ..=r.center().y + 10.,
                Stroke::new(1_f32, rgb(0x484a4e)),
            );
        }
        let title_rect =
            Rect::from_min_max(pos2(end + 3., r.top()), board.left_bottom() - vec2(12., 0.));
        if title_rect.width() >= 24. {
            let title = format!(
                "{}{}",
                self.project.main(),
                if self.dirty() { " *" } else { "" }
            );
            text(
                &p.with_clip_rect(title_rect),
                pos2(title_rect.center().x, r.center().y),
                Align2::CENTER_CENTER,
                &title,
                13.,
                INK,
            );
        }
        let mut chooser = pane(ui, board, "boards");
        chooser.visuals_mut().widgets.inactive.weak_bg_fill = FIELD;
        chooser.spacing_mut().interact_size.y = 34.;
        chooser.add_enabled_ui(!self.monitor.busy() && self.project.graph.is_none(), |ui| {
            ComboBox::from_id_salt("board")
                .width(board.width())
                .selected_text(self.board_name())
                .show_ui(ui, |ui| {
                    for (id, name) in &self.profiles {
                        if ui
                            .selectable_value(&mut self.board, id.clone(), name)
                            .changed()
                        {
                            self.sketch_board.clone_from(id);
                        }
                    }
                });
        });
        if self.monitor.busy() {
            if self.monitor.sample & 1 != 0 {
                if ui
                    .place(run, Button::new("Stop").min_size(run.size()))
                    .clicked()
                {
                    self.monitor.contacts.stop = true;
                }
                return;
            }
            if ui.place(build, Button::new("Cancel")).clicked() {
                self.cancel_run()
            }
        } else if ui
            .place(build, Button::new("Build").min_size(build.size()))
            .clicked()
        {
            self.ask_build(ui.ctx(), false, None)
        }
        let enabled = ui.is_enabled() && !self.monitor.busy() && self.board == "uno";
        let res = ui.interact(
            run,
            ui.id().with("run"),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if enabled {
            gradient(&p, run, rgb(0xfafafa), rgb(0xc7c9cc));
            p.rect_stroke(
                run,
                3.,
                Stroke::new(1_f32, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        let color = if enabled { FIELD } else { MUTED };
        let at = run.left_center() + vec2(14., 0.);
        p.add(Shape::convex_polygon(
            vec![at - vec2(0., 7.), at + vec2(12., 0.), at + vec2(0., 7.)],
            color,
            Stroke::NONE,
        ));
        text(
            &p,
            at + vec2(15., 0.),
            Align2::LEFT_CENTER,
            if self.project.graph.is_some() {
                "Run  F5"
            } else {
                "Run & Check  F5"
            },
            13.,
            color,
        );
        if res.clicked() && enabled {
            self.ask_build(ui.ctx(), true, None)
        }
    }
    fn board_name(&self) -> &str {
        self.profiles
            .iter()
            .find(|(id, _)| id == &self.board)
            .map_or("No board", |(_, n)| n)
    }
    pub fn close_tab(&mut self) {
        self.panes.tabs.retain(|name| name != &self.active);
        self.active = self.panes.tabs.last().cloned().unwrap_or_default();
    }
    fn files(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        let list = Rect::from_min_max(r.min, r.max - vec2(0., 30.));
        p.rect_filled(list, 0., FIELD);
        let root = Rect::from_min_size(list.min, vec2(list.width(), 30.));
        if ui
            .interact(root, ui.id().with("root"), Sense::click())
            .clicked()
        {
            self.panes.layout.collapsed = !self.panes.layout.collapsed;
        }
        let start = root.left_center();
        let direction = if self.panes.layout.collapsed {
            vec2(4., 0.)
        } else {
            vec2(0., 4.)
        };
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
        p.rect_stroke(
            Rect::from_min_size(start + vec2(25., -4.), vec2(14., 10.)),
            1.,
            Stroke::new(1_f32, INK),
            StrokeKind::Inside,
        );
        text(
            &p,
            start + vec2(46., 0.),
            Align2::LEFT_CENTER,
            &self.project.name,
            13.,
            INK,
        );
        if !self.panes.layout.collapsed {
            let main = self.project.main();
            let mut keys = vec![main.clone()];
            keys.extend(self.project.files.keys().filter(|k| **k != main).cloned());
            if self.project.graph.is_some() {
                keys.push("circuit.json".into())
            }
            for (i, key) in keys.into_iter().enumerate() {
                let row = root.translate(vec2(0., 30. * (i + 1) as f32));
                let res = ui.interact(row, ui.id().with(&key), Sense::click());
                let active = if self.wiring {
                    key == "circuit.json"
                } else {
                    self.active == key
                };
                if active || res.hovered() {
                    p.rect_filled(row, 0., if active { rgb(0x303236) } else { rgb(0x242629) });
                }
                let at = row.left_center() + vec2(44., -6.);
                p.add(Shape::line(
                    vec![
                        at,
                        at + vec2(5., 0.),
                        at + vec2(9., 4.),
                        at + vec2(9., 12.),
                        at + vec2(0., 12.),
                        at,
                    ],
                    Stroke::new(1.2_f32, if key == main { rgb(0xa7cde7) } else { INK }),
                ));
                text(
                    &p,
                    row.left_center() + vec2(62., 0.),
                    Align2::LEFT_CENTER,
                    &key,
                    13.,
                    if active {
                        Color32::WHITE
                    } else {
                        rgb(0xc7c9cc)
                    },
                );
                if res.clicked() {
                    self.wiring = key == "circuit.json";
                    if self.wiring {
                        self.panes.section = 0;
                    } else {
                        self.active = key;
                    }
                }
            }
        }
        if flat(
            ui,
            Rect::from_min_max(list.left_bottom(), r.max),
            "+ New file",
            false,
        )
        .clicked()
        {
            self.dialog = Some(Dialog::Add)
        }
    }
    fn sidebar(&mut self, ui: &mut Ui) {
        ui.set_min_size(ui.max_rect().size());
        let r = ui.max_rect();
        if let Some(pending) = &self.agent.pending {
            tab(ui, 0., "Changes", 90., true);
            let mut body = pane(
                ui,
                Rect::from_min_max(r.min + vec2(16., 54.), r.max - vec2(14., 12.)),
                "change-list",
            );
            pending.review.list(&mut body);
            return;
        }
        let mut x = 0.;
        for (i, (name, w)) in [("Parts", 74.), ("Pin inspector", 137.), ("Files", 74.)]
            .into_iter()
            .enumerate()
        {
            if i == 0 && !self.wiring {
                continue;
            }
            if tab(ui, x, name, w, self.panes.section == i).clicked() {
                self.panes.section = i
            }
            x += w;
        }
        let area = Rect::from_min_max(r.min + vec2(0., 39.), r.max);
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
            let mut inspector = pane(&mut body, area.shrink(14.), "inspector");
            self.monitor.inspector(&mut inspector, self.stale());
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
            if self.last_wiring.is_some()
                && ui.max_rect().width() >= 540.
                && !self.monitor.busy()
                && !self.agent.busy()
            {
                let rect = Rect::from_min_size(ui.max_rect().min + vec2(255., 5.), vec2(122., 30.));
                if flat(ui, rect, "Circuit diff", true)
                    .on_hover_text("View the last applied wiring changes")
                    .clicked()
                {
                    self.dialog = Some(Dialog::CircuitDiff);
                }
            }
            self.canvas.draw(
                ui,
                g,
                self.monitor.sample,
                self.monitor.busy() || !ui.is_enabled(),
                &mut self.monitor.contacts,
            );
            return;
        }
        let r = ui.max_rect();
        if self.active.is_empty() {
            if flat(ui, r, "Open a project file    Ctrl+Shift+E", false).clicked() {
                self.panes.layout.left = true;
                self.panes.section = 2;
            }
            return;
        }
        self.panes
            .tabs
            .retain(|k| self.project.files.contains_key(k));
        if !self.panes.tabs.contains(&self.active) {
            self.panes.tabs.push(self.active.clone())
        }
        let search_width = (r.width() - 240.).clamp(70., 208.);
        let find = Rect::from_min_size(
            r.right_top() + vec2(-search_width - 12., 6.),
            vec2(search_width, 29.),
        );
        let add = Rect::from_min_size(find.min - vec2(72., 0.), vec2(66., 29.));
        let mut tabs = pane(
            ui,
            Rect::from_min_max(r.min, add.left_bottom() + vec2(0., 7.)),
            "tabs",
        );
        let mut x = 0.;
        let mut close = false;
        ScrollArea::horizontal()
            .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut tabs, |ui| {
                for name in &self.panes.tabs {
                    let w = (name.len() as f32 * 7.8 + 65.).round();
                    let selected = name == &self.active;
                    if tab(ui, x, name, w - 27., selected).clicked() {
                        self.active = name.clone();
                    }
                    let button = Rect::from_min_size(
                        ui.max_rect().min + vec2(x + w - 27., 0.),
                        vec2(27., 39.),
                    );
                    if selected {
                        ui.painter().rect_filled(button, 0., PAPER);
                        ui.painter().hline(
                            button.x_range(),
                            button.top() + 1.,
                            Stroke::new(2_f32, INK),
                        );
                    }
                    if ui
                        .interact(button, ui.id().with(("close", name)), Sense::click())
                        .clicked()
                    {
                        self.active = name.clone();
                        close = true
                    }
                    text(
                        ui.painter(),
                        button.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        16.,
                        INK,
                    );
                    x += w;
                }
                ui.set_min_size(vec2(x, 39.));
            });
        if close {
            self.close_tab();
            return;
        }
        if flat(ui, add, "+ File", false).clicked() {
            self.dialog = Some(Dialog::Add)
        }
        if let Some(code) = self.project.files.get_mut(&self.active) {
            self.editor.search(ui, find, code);
            let paper = Rect::from_min_max(r.min + vec2(0., 42.), r.max);
            ui.painter().rect_filled(paper, 0., PAPER);
            let mut source = pane(ui, paper, "source");
            self.editor.show(&mut source, &self.active, code);
            if self.monitor.sample & 1 != 0 && self.stale() {
                self.monitor.contacts.stop = true;
            }
        }
    }
    fn conversation(&mut self, ui: &mut Ui) {
        ui.set_width(ui.available_width());
        if self.agent.messages.is_empty() && self.agent.status.is_empty() {
            ui.add_space(16.);
            ui.strong(if self.agent.chat_only {
                "Ask about Arduino"
            } else {
                "What should we change?"
            });
            ui.add_space(5.);
            let hint = if self.agent.chat_only {
                "Ask a question without sharing project files."
            } else {
                "Describe a task. Codex edits the sketch in place. You can undo the last change."
            };
            ui.add(Label::new(RichText::new(hint).color(MUTED)).wrap());
            if !self.agent.chat_only {
                ui.add_space(10.);
                for prompt in ["Explain this sketch", "Blink the built-in LED at 2 Hz"] {
                    if ui.button(prompt).clicked() {
                        self.panes.draft = prompt.into();
                    }
                }
            }
        }
        for (role, body) in &self.agent.messages {
            ui.add_space(9.);
            ui.colored_label(if role == "You" { MUTED } else { crate::TEAL }, role);
            ui.add(Label::new(body).wrap().selectable(true));
        }
        if self.agent.busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Working…");
            });
        }
        if !self.agent.status.is_empty() {
            ui.add_space(8.);
            ui.add(Label::new(RichText::new(&self.agent.status).color(INK)).wrap());
            if self.agent.pending.is_none()
                && !self.agent.busy()
                && let Some((role, body)) = self.agent.messages.last()
                && role == "You"
                && ui.button("Restore prompt").clicked()
            {
                self.panes.draft = body.clone();
            }
        }
        if self.agent.pending.is_none()
            && self.last_wiring.is_some()
            && !self.agent.busy()
            && ui
                .add_enabled(!self.monitor.busy(), Button::new("Circuit diff"))
                .on_hover_text("View the last applied wiring changes")
                .clicked()
        {
            self.dialog = Some(Dialog::CircuitDiff);
        }
        if !self.agent.diff.is_empty() {
            ui.collapsing("Changes", |ui| {
                ui.add(Label::new(RichText::new(&self.agent.diff).monospace()).wrap());
            });
        }
        if self.agent.pending.is_none()
            && !self.agent.busy()
            && self
                .undo_review
                .as_ref()
                .is_some_and(|(_, after)| after == &self.project)
            && ui
                .add_enabled(!self.monitor.busy(), Button::new("Undo changes"))
                .clicked()
            && let Some((old, _)) = self.undo_review.take()
        {
            let result = self.install(old);
            self.report(result);
            self.agent.build = None;
            self.agent.status = "Undone".into();
        }
        if self.agent.pending.is_none()
            && let Some((base, board, simulate)) = &self.agent.build
        {
            if *base != self.project || *board != self.board {
                self.agent.build = None;
                self.agent.status = "Snapshot changed. Build request expired.".into();
            } else {
                let label = if *simulate {
                    "Trust & simulate"
                } else {
                    "Trust & build"
                };
                ui.separator();
                ui.strong(format!("{} · {}", base.name, self.board_name()));
                ui.add(
                    Label::new("Review all files. Only run trusted code and tools. No sandbox.")
                        .wrap(),
                );
                if self.agent.turbo {
                    ui.add(Label::new("Turbo sends the project and first compiler error location for one repair if compilation fails.").wrap());
                }
                ui.collapsing("Snapshot", |ui| {
                    for (name, source) in &base.files {
                        if name != "AGENTS.md" {
                            ui.colored_label(crate::TEAL, name);
                            ui.add(Label::new(RichText::new(source).monospace()).wrap());
                        }
                    }
                    if *simulate && let Some(graph) = &base.graph {
                        ui.add(Label::new(format!("{graph:#}")).wrap());
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.monitor.busy(), Button::new(label))
                        .clicked()
                        && let Err(e) = self.trust_agent_build(ui.ctx().clone())
                    {
                        self.agent.status = e.to_string()
                    }
                    if ui.button("Skip").clicked() {
                        self.agent.build = None;
                    }
                });
            }
        }
    }
    fn chat(&mut self, ui: &mut Ui) {
        ui.set_min_size(ui.max_rect().size());
        let r = ui.max_rect().shrink2(vec2(12., 10.));
        let mut header = pane(
            ui,
            Rect::from_min_size(r.min, vec2(r.width(), 32.)),
            "chat-header",
        );
        header.horizontal(|ui| {
            ui.heading("Codex");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(self.agent.pending.is_none(), Button::new("+ New chat"))
                    .clicked()
                {
                    self.agent.reset();
                    self.panes.draft.clear();
                }
            });
        });
        let compose = Rect::from_min_max(r.left_bottom() - vec2(0., 125.), r.max);
        let mut settings = pane(
            ui,
            Rect::from_min_max(compose.min - vec2(0., 62.), compose.right_top()),
            "chat-settings",
        );
        settings.horizontal(|ui| {
            let enabled =
                !self.agent.busy() && !self.agent.verifying && self.agent.pending.is_none();
            ui.add_enabled_ui(enabled, |ui| {
                let mut chat = self.agent.chat_only;
                ComboBox::from_id_salt("mode")
                    .selected_text(if chat { "Chat only" } else { "Agent" })
                    .width(104.)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut chat, false, "Agent");
                        ui.selectable_value(&mut chat, true, "Chat only");
                    });
                if chat != self.agent.chat_only {
                    self.agent.reset();
                    self.agent.chat_only = chat;
                }
                if !chat {
                    let hint =
                        "Auto-apply wiring and repair failed approved builds. Devices stay off.";
                    ui.checkbox(&mut self.agent.turbo, "Turbo")
                        .on_hover_text(hint);
                    if ui.available_width() >= 94.
                        && self.project.files.contains_key("AGENTS.md")
                        && ui.button("AGENTS.md").clicked()
                    {
                        self.active = "AGENTS.md".into();
                        self.wiring = false;
                        self.panes.section = 2;
                    }
                }
            });
        });
        let scope = if self.agent.chat_only {
            "Sends chat only".into()
        } else {
            format!(
                "Sends all tabs{} · {}",
                if self.project.graph.is_some() {
                    " + wiring"
                } else {
                    ""
                },
                self.board
            )
        };
        let label =
            settings.add(Label::new(RichText::new(scope).size(12.).color(MUTED)).truncate());
        if !self.agent.chat_only {
            let names = self
                .project
                .files
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            label.on_hover_text(format!("Includes unsaved files and chat history. Check for sensitive data before sending.\n{names}"));
        }
        let mut history = pane(
            ui,
            Rect::from_min_max(r.min + vec2(0., 36.), compose.right_top() - vec2(0., 70.)),
            "conversation",
        );
        ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(&mut history, |ui| {
                self.conversation(ui);
            });
        ui.painter().rect(
            compose,
            8.,
            rgb(0x202124),
            Stroke::new(1_f32, rgb(0x606266)),
            StrokeKind::Inside,
        );
        let mut input = pane(
            ui,
            Rect::from_min_max(compose.min + vec2(10., 9.), compose.max - vec2(10., 39.)),
            "draft",
        );
        let id = input.id().with("prompt");
        let enter = input.memory(|m| m.has_focus(id))
            && input.is_enabled() && !Popup::is_any_open(input.ctx())
            && input.input_mut(|i| {
                let mut send=false;
                i.events.retain(|event|{
                    let plain=matches!(event,Event::Key{key:Key::Enter,pressed:true,modifiers,..} if modifiers.is_none());
                    send|=plain;
                    !plain
                });
                send
            });
        ScrollArea::vertical().show(&mut input, |ui| {
            ui.add(
                TextEdit::multiline(&mut self.panes.draft)
                    .id(id)
                    .hint_text("Ask Codex…")
                    .frame(false)
                    .char_limit(65536)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3),
            );
        });
        let mut controls = pane(
            ui,
            Rect::from_min_max(
                compose.left_bottom() + vec2(6., -34.),
                compose.max - vec2(6., 3.),
            ),
            "chat-controls",
        );
        let busy = self.agent.busy() || self.agent.verifying;
        let mut send = enter;
        controls.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let width = ui.available_width() - 60.;
            for (name, list, index, w) in [
                (
                    "Model",
                    crate::codex::MODELS,
                    &mut self.agent.model,
                    width * 0.61,
                ),
                (
                    "Reasoning",
                    crate::codex::EFFORTS,
                    &mut self.agent.effort,
                    width * 0.39,
                ),
            ] {
                ui.allocate_ui_with_layout(vec2(w, 24.), Layout::top_down(Align::Min), |ui| {
                    ComboBox::from_id_salt(name)
                        .selected_text(list[*index])
                        .width(w)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for (i, label) in list.iter().enumerate() {
                                ui.selectable_value(index, i, *label);
                            }
                        })
                        .response
                        .on_hover_text(name);
                });
            }
            if busy {
                if ui.button("Stop").clicked() {
                    if self.agent.verifying {
                        self.cancel_run();
                    } else {
                        self.agent.cancel()
                    }
                }
            } else {
                send |= ui
                    .add_enabled(
                        !self.panes.draft.trim().is_empty() && self.agent.pending.is_none(),
                        Button::new("Send"),
                    )
                    .on_hover_text("Enter sends · Shift+Enter adds a line")
                    .clicked();
            }
        });
        if send && !busy && !self.panes.draft.trim().is_empty() && self.agent.pending.is_none() {
            let text = self.panes.draft.clone();
            match self.send_agent(&text, ui.ctx().clone()) {
                Ok(()) => self.panes.draft.clear(),
                Err(e) => self.agent.status = e.to_string(),
            }
        }
    }
    fn status(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let left = r.min + vec2(8., 2.);
        let side = Rect::from_min_size(left, vec2(116., 30.));
        let chat = Rect::from_min_size(r.right_top() - vec2(85., -2.), vec2(77., 30.));
        let output = Rect::from_min_size(chat.min - vec2(89., 0.), vec2(84., 30.));
        for (rect, label, on, index) in [
            (side, "Side panel", &mut self.panes.layout.left, 0),
            (output, "Output", &mut self.monitor.show, 1),
            (chat, "Codex", &mut self.panes.layout.right, 2),
        ] {
            if flat(ui, rect, &format!("  {label}"), *on).clicked() {
                *on = !*on;
            }
            let icon = Rect::from_center_size(rect.left_center() + vec2(16., 0.), vec2(12., 12.));
            let pen = Stroke::new(1.3_f32, INK);
            ui.painter().rect_stroke(icon, 0., pen, StrokeKind::Inside);
            if index == 1 {
                ui.painter().hline(icon.x_range(), icon.bottom() - 4., pen);
            } else {
                ui.painter()
                    .vline(icon.left() + 4. + index as f32 * 2., icon.y_range(), pen);
            }
        }
        let mut x = side.right() + 24.;
        if self.project.graph.is_some() && self.agent.pending.is_none() {
            let toggle = Rect::from_min_size(side.right_top() + vec2(12., 0.), vec2(108., 30.));
            if flat(
                ui,
                toggle,
                if self.wiring {
                    "Show code"
                } else {
                    "Show wiring"
                },
                true,
            )
            .clicked()
            {
                self.wiring = !self.wiring;
                self.panes.section = if self.wiring { 0 } else { 2 };
            }
            x = toggle.right() + 12.;
        }
        let info = format!(
            "Local   ·   Ln {}, Col {}   ·   UTF-8",
            self.editor.line + 1,
            self.editor.column + 1
        );
        let status = Rect::from_min_max(pos2(x, r.top()), output.left_bottom() - vec2(12., 0.));
        let p = ui.painter().with_clip_rect(status);
        if status.width() > 330. {
            text(
                &p,
                status.right_center(),
                Align2::RIGHT_CENTER,
                &info,
                12.,
                MUTED,
            );
        }
        let line = if !self.editor.notice.is_empty() {
            &self.editor.notice
        } else {
            &self.notice
        };
        text(
            &p,
            status.left_center(),
            Align2::LEFT_CENTER,
            line,
            12.,
            MUTED,
        );
        ui.interact(status, ui.id().with("status"), Sense::hover())
            .on_hover_text(line);
    }
    pub fn layout(&mut self, ctx: &Context) {
        let title = format!(
            "{}{}  —  SiFlux",
            self.project.name,
            if self.dirty() { " *" } else { "" }
        );
        if self.panes.last_title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.panes.last_title = title;
        }
        if self.wiring && std::mem::take(&mut self.canvas.show_library) {
            self.panes.section = 0;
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
        TopBottomPanel::top("header")
            .exact_height(44.)
            .frame(frame)
            .show(ctx, |ui| {
                if !enabled || reviewing {
                    ui.disable()
                }
                self.header(ui)
            });
        TopBottomPanel::bottom("status")
            .exact_height(34.)
            .frame(frame)
            .show(ctx, |ui| self.status(ui));
        if self.panes.layout.left {
            let panel = SidePanel::left("side")
                .default_width(self.panes.layout.left_width.unwrap_or(side + 2.))
                .width_range(180. ..=side.max(width * 0.36))
                .frame(frame)
                .show(ctx, |ui| {
                    if !enabled {
                        ui.disable()
                    }
                    self.sidebar(ui);
                    ui.painter().rect_filled(
                        Rect::from_min_size(
                            ui.max_rect().right_top() - vec2(2., 0.),
                            vec2(2., ui.max_rect().height()),
                        ),
                        0.,
                        BORDER,
                    );
                });
            self.panes.layout.left_width = Some(panel.response.rect.width());
        }
        if self.panes.layout.right && (!reviewing || ctx.available_rect().width() >= 604.) {
            let panel = SidePanel::right("chat")
                .default_width(self.panes.layout.right_width.unwrap_or(right + 2.))
                .width_range(
                    262. ..=if reviewing {
                        right
                            .max(width * 0.38)
                            .min(ctx.available_rect().width() - 340.)
                    } else {
                        right.max(width * 0.38)
                    },
                )
                .frame(frame)
                .show(ctx, |ui| {
                    if !enabled {
                        ui.disable()
                    }
                    self.chat(ui);
                    ui.painter().rect_filled(
                        Rect::from_min_size(ui.max_rect().min, vec2(2., ui.max_rect().height())),
                        0.,
                        BORDER,
                    );
                });
            if !reviewing {
                self.panes.layout.right_width = Some(panel.response.rect.width());
            }
        }
        if self.monitor.show {
            let stale = self.stale();
            let panel = TopBottomPanel::bottom("output")
                .resizable(true)
                .default_height(self.panes.layout.output_height.unwrap_or(197.))
                .max_height((size.y - if reviewing { 360. } else { 230. }).max(20.))
                .frame(frame)
                .show(ctx, |ui| self.monitor.output(ui, stale, self.wiring));
            if !reviewing {
                self.panes.layout.output_height = Some(panel.response.rect.height());
            }
        }
        CentralPanel::default().frame(frame).show(ctx, |ui| {
            if !enabled {
                ui.disable()
            }
            self.workspace(ui)
        });
    }
}
