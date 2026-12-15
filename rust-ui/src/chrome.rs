use crate::{App, Dialog, Project, theme::*};
use eframe::egui::*;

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
pub struct Panes {
    pub section: usize,
    pub tabs: Vec<String>,
    left: bool,
    right: bool,
    draft: String,
    collapsed: bool,
    last_title: String,
}
impl Default for Panes {
    fn default() -> Self {
        Self {
            section: 2,
            tabs: vec!["Untitled.ino".into()],
            left: true,
            right: true,
            draft: String::new(),
            collapsed: false,
            last_title: String::new(),
        }
    }
}

impl Panes {
    pub fn reset_draft(&mut self) {
        self.draft.clear();
    }
    pub fn files(&mut self) {
        self.left = true;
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
                self.monitor = crate::Monitor::initial(true);
            }
        }
        self.wiring = true;
        self.panes.section = 0;
        self.panes.left = true;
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
        });
        menu(ui, "View", 260., 133., |ui, item| {
            for (name, visible) in [
                ("Side panel", &mut self.panes.left),
                ("Output", &mut self.monitor.show),
                ("Codex", &mut self.panes.right),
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
                self.panes.left = true;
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
            if item(ui, "Sample pins and UART…", "", idle && self.board == "uno") {
                self.dialog = Some(Dialog::Sample)
            }
            if item(ui, "Build", "Ctrl+B", idle) {
                self.ask_build(false, None)
            }
            if item(ui, "Run & Check", "F5", idle && self.board == "uno") {
                self.ask_build(true, None)
            }
            if (self.active.ends_with(".h") || self.active.ends_with(".cpp"))
                && item(ui, "Delete active file", "", source)
            {
                self.dialog = Some(Dialog::Delete(self.active.clone()))
            }
        });
        menu(ui, "Tools", 280., 170., |ui, item| {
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
                    self.panes.left = true;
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
                    "Rust desktop preview · Arduino sketch editor with Uno simulation.\nReview all sources before approving a build. Physical devices are disabled. Project replies are reviewed offline.",
                ));
            }
        });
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
        let end = (board.left() - 86.).min(r.left() + 368.);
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
        let mut chooser = pane(ui, board, "boards");
        chooser.visuals_mut().widgets.inactive.weak_bg_fill = FIELD;
        chooser.spacing_mut().interact_size.y = 34.;
        chooser.add_enabled_ui(!self.monitor.busy() && self.project.graph.is_none(), |ui| {
            ComboBox::from_id_salt("board")
                .width(board.width())
                .selected_text(self.board_name())
                .show_ui(ui, |ui| {
                    for (id, name) in &self.profiles {
                        ui.selectable_value(&mut self.board, id.clone(), name);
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
                self.monitor.cancel()
            }
        } else if ui
            .place(build, Button::new("Build").min_size(build.size()))
            .clicked()
        {
            self.ask_build(false, None)
        }
        let enabled = !self.monitor.busy() && self.board == "uno";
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
            self.ask_build(true, None)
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
            self.panes.collapsed = !self.panes.collapsed;
        }
        let start = root.left_center();
        let direction = if self.panes.collapsed {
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
        if !self.panes.collapsed {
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
        if self.wiring
            && let Some(g) = &mut self.project.graph
        {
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
                self.panes.left = true;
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
    fn chat(&mut self, ui: &mut Ui) {
        ui.set_min_size(ui.max_rect().size());
        let r = Rect::from_min_max(
            ui.max_rect().min + vec2(12., 10.),
            ui.max_rect().max - vec2(10., if self.wiring { 8. } else { 6. }),
        );
        let p = ui.painter().clone();
        text(
            &p,
            r.min + vec2(0., 11.),
            Align2::LEFT_CENTER,
            "Chat",
            16.,
            INK,
        );
        for (x, label) in [(54., "5h"), (133., "7d")] {
            if r.width() < x + 170. {
                continue;
            }
            text(
                &p,
                r.min + vec2(x, 11.),
                Align2::LEFT_CENTER,
                label,
                10.,
                MUTED,
            );
            p.rect(
                Rect::from_min_size(r.min + vec2(x + 16., 7.), vec2(55., 8.)),
                0.,
                rgb(0x242629),
                SEP,
                StrokeKind::Inside,
            );
        }
        let new = Rect::from_min_size(r.right_top() - vec2(95., 0.), vec2(95., 24.));
        if flat(ui, new, "+ New chat", false)
            .on_hover_text("Clear the local draft")
            .clicked()
        {
            self.panes.draft.clear();
        }
        let compose = Rect::from_min_max(r.left_bottom() - vec2(0., 121.), r.max);
        let preview =
            Rect::from_min_max(r.min + vec2(6., 22.), compose.right_top() - vec2(6., 80.));
        let mut info = pane(ui, preview, "chat-info");
        info.centered_and_justified(|ui|{
            ui.add(Label::new(RichText::new("Describe a change or a test.\n\nReview sketch and wiring together. Approve\neach build and choose which results to send\nback.").color(MUTED).size(12.)).halign(Align::Center).wrap());
        });
        let context = format!(
            "Offline review · {} · {} view",
            self.board_name(),
            if self.wiring { "Wiring" } else { "Code" }
        );
        text(
            &p,
            compose.min - vec2(0., 54.),
            Align2::LEFT_CENTER,
            &context,
            12.,
            MUTED,
        );
        let agent = Rect::from_min_size(compose.min - vec2(0., 40.), vec2(r.width() - 139., 33.));
        p.rect(agent, 2., FIELD, SEP, StrokeKind::Inside);
        text(
            &p.with_clip_rect(agent),
            agent.left_center() + vec2(11., 0.),
            Align2::LEFT_CENTER,
            "Project agent",
            13.,
            INK,
        );
        if ui
            .interact(agent, ui.id().with("review"), Sense::click())
            .on_hover_text("Review a local JSON proposal. No client connected.")
            .clicked()
        {
            self.dialog = Some(Dialog::Proposal(String::new()))
        }
        let instructions = Rect::from_min_size(agent.right_top() + vec2(7., 0.), vec2(132., 33.));
        if ui
            .place(
                instructions,
                Button::new("AGENTS.md").min_size(instructions.size()),
            )
            .clicked()
        {
            if self.project.files.contains_key("AGENTS.md") {
                self.active = "AGENTS.md".into();
                self.wiring = false;
                self.panes.section = 2;
            } else {
                self.filename = "AGENTS.md".into();
                self.dialog = Some(Dialog::Add)
            }
        }
        p.rect(
            compose,
            8.,
            rgb(0x202124),
            Stroke::new(1_f32, rgb(0x606266)),
            StrokeKind::Inside,
        );
        let draft = Rect::from_min_max(compose.min + vec2(13., 11.), compose.max - vec2(12., 42.));
        let mut input = pane(ui, draft, "draft");
        input.style_mut().override_font_id = Some(FontId::monospace(14.));
        ScrollArea::vertical().show(&mut input, |ui| {
            ui.add(
                TextEdit::multiline(&mut self.panes.draft)
                    .hint_text("Describe a change or a test…")
                    .frame(false)
                    .char_limit(65536)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3),
            );
        });
        text(
            &p,
            compose.left_bottom() + vec2(11., -26.),
            Align2::LEFT_CENTER,
            "Codex default",
            12.,
            MUTED,
        );
        text(
            &p,
            compose.right_bottom() - vec2(144., 26.),
            Align2::LEFT_CENTER,
            "Default",
            12.,
            MUTED,
        );
        p.hline(compose.shrink(8.).x_range(), compose.bottom() - 9., SEP);
        let send = Rect::from_min_size(compose.max - vec2(31., 39.), vec2(24., 25.));
        if ui
            .place(send, Button::new("↑"))
            .on_hover_text("Offline only. Preview a pasted project reply. No message is sent.")
            .clicked()
        {
            self.dialog = Some(Dialog::Proposal(self.panes.draft.clone()))
        }
    }
    fn status(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let left = r.min + vec2(8., 2.);
        let side = Rect::from_min_size(left, vec2(116., 30.));
        let chat = Rect::from_min_size(r.right_top() - vec2(85., -2.), vec2(77., 30.));
        let output = Rect::from_min_size(chat.min - vec2(89., 0.), vec2(84., 30.));
        for (rect, label, on, index) in [
            (side, "Side panel", &mut self.panes.left, 0),
            (output, "Output", &mut self.monitor.show, 1),
            (chat, "Codex", &mut self.panes.right, 2),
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
        if self.project.graph.is_some() {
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
        let width = ctx.content_rect().width();
        let side = ((width - 410.) / 2.).clamp(190., 370.);
        let right = ((width - 410.) / 2.).clamp(200., 350.);
        let frame = Frame::NONE.fill(PANEL);
        let enabled = self.dialog.is_none();
        TopBottomPanel::top("header")
            .exact_height(44.)
            .frame(frame)
            .show(ctx, |ui| {
                if !enabled {
                    ui.disable()
                }
                self.header(ui)
            });
        TopBottomPanel::bottom("status")
            .exact_height(34.)
            .frame(frame)
            .show(ctx, |ui| self.status(ui));
        if self.panes.left {
            SidePanel::left("side")
                .width_range(180. ..=side.max(width * 0.36))
                .default_width(side + 2.)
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
        }
        if self.panes.right {
            SidePanel::right("chat")
                .width_range(200. ..=right.max(width * 0.38))
                .default_width(right + 2.)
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
        }
        if self.monitor.show {
            let stale = self.stale();
            TopBottomPanel::bottom("output")
                .resizable(true)
                .default_height(197.)
                .frame(frame)
                .show(ctx, |ui| self.monitor.output(ui, stale, self.wiring));
        }
        CentralPanel::default().frame(frame).show(ctx, |ui| {
            if !enabled {
                ui.disable()
            }
            self.workspace(ui)
        });
    }
}
