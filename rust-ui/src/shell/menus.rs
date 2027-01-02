//! Menu bar and menu rows.
use super::{palette::Palette, *};

pub(super) type MenuItem<'a> = &'a dyn Fn(&mut Ui, &str, &str, bool) -> bool;

/// A menu of the top bar. The palette offers the same rows.
pub(super) struct Menu {
    pub name: &'static str,
    pub rows: fn(&mut App, &mut Ui, MenuItem),
}

pub(super) const MENUS: [Menu; 6] = [
    Menu { name: "File", rows: App::file_menu },
    Menu { name: "Edit", rows: App::edit_menu },
    Menu { name: "View", rows: App::view_menu },
    Menu { name: "Project", rows: App::project_menu },
    Menu { name: "Tools", rows: App::tools_menu },
    Menu { name: "Help", rows: App::help_menu },
];

/// Commands of the editor, by the keys that do the same.
pub(super) const CODE_KEYS: [(&str, Shortcut); 7] = [
    ("Toggle comment", Shortcut::Comment),
    ("Format file", Shortcut::Format),
    ("Go to definition", Shortcut::Definition),
    ("Find uses", Shortcut::Uses),
    ("Rename…", Shortcut::Rename),
    ("Fix problem…", Shortcut::Fix),
    ("Select next occurrence", Shortcut::NextOccurrence),
];

pub(super) fn menu(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui, MenuItem<'_>)) {
    let label = ui.painter().layout_no_wrap(name.into(), FontId::monospace(12.5), INK);
    let size = vec2((label.size().x + 14.).round(), 26.);
    let (rect, res) = ui.allocate_exact_size(size, Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    let id = Popup::default_response_id(&res);
    if res.hovered()
        && Popup::is_any_open(ui.ctx())
        && !Popup::is_id_open(ui.ctx(), id)
        && ui.input(|i| i.pointer.delta() != Vec2::ZERO)
    {
        Popup::open_id(ui.ctx(), id);
    }
    // On whole pixels, or its corners differ.
    let rect = emath::GuiRounding::round_to_pixels(rect, ui.pixels_per_point());
    if res.hovered() || res.has_focus() || Popup::is_id_open(ui.ctx(), id) {
        ui.painter().rect_filled(rect, 2., rgb(0x393b3f));
    }
    let at = rect.center() - label.size() / 2.;
    ui.painter().galley(at, label, INK);
    let x = rect.left() + 7.;
    ui.painter().hline(x..=x + 7., rect.center().y + 7.5, Stroke::new(1_f32, MUTED));
    show_menu(Popup::menu(&res), |ui| content(ui, &item));
}

impl App {
    pub fn attach(&mut self) -> crate::Result<()> {
        if self.project.graph.is_none() {
            let mut g = Project::new("Circuit").graph.ok_or("Missing initial wiring")?;
            g["parts"]["uno"] = embedded_lab::desktop::wiring_kind(self.board().id)
                .ok_or("Select a supported board to attach wiring.")?
                .into();
            self.canvas.replace(crate::canvas::Canvas::load(&g)?);
            self.project.graph = Some(g);
            self.edited_here();
            if self.monitor.source.is_none() {
                self.reset_monitor(true);
            }
        }
        self.wiring = true;
        self.panes.section = 0;
        self.panes.layout.left = true;
        Ok(())
    }
    pub(super) fn menus(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 7.;
        for Menu { name, rows } in MENUS {
            menu(ui, name, |ui, item| rows(self, ui, item));
        }
        if self.dev {
            menu(ui, "Dev", |ui, item| {
                section(ui, "Previews");
                for &scenario in crate::app::preview::SCENARIOS {
                    if self.ai_disabled && matches!(scenario.title, "Chat reply" | "Circuit diff" | "Source diff")
                    {
                        continue;
                    }
                    if item(ui, scenario.title, "", true) {
                        self.open_preview(scenario);
                    }
                }
                separator(ui);
                if item(ui, "Restart app", "", !self.monitor.busy() && self.agent.ready() && !self.upload_busy()) {
                    self.request_restart();
                }
            });
        }
    }
    fn file_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        let idle = !self.monitor.busy();
        let source = !self.wiring && !self.active.is_empty();
        if item(ui, "New sketch", &Shortcut::NewSketch.label(ui.ctx()), idle) {
            self.new_project("Sketch")
        }
        if item(ui, "New circuit", &Shortcut::NewCircuit.label(ui.ctx()), idle) {
            self.new_project("Circuit")
        }
        if item(ui, "Open…", &Shortcut::Open.label(ui.ctx()), idle) {
            self.open_menu()
        }
        submenu(ui, "Examples", |ui| {
            submenu(ui, "Basics", |ui| {
                for (label, kind) in [
                    ("Blink example", "Blink"),
                    ("RGB example", "RGB"),
                    ("Analog example", "Analog"),
                    ("Mega light divider", "Light"),
                ] {
                    if item(ui, label, "", idle) {
                        self.new_project(kind)
                    }
                }
            });
            submenu(ui, "Displays", |ui| {
                for (label, kind) in
                    [("LED matrix example", "Matrix"), ("OLED example", "OLED"), ("LCD example", "LCD")]
                {
                    if item(ui, label, "", idle) {
                        self.new_project(kind)
                    }
                }
            });
            submenu(ui, "GPIO", |ui| {
                for &(kind, label) in crate::project::GPIO_EXAMPLES {
                    if item(ui, label, "", idle) {
                        self.new_project(kind)
                    }
                }
            });
            submenu(ui, "ESP32 Analog", |ui| {
                for &(kind, label) in crate::project::ESP_ANALOG_EXAMPLES {
                    if item(ui, label, "", idle) {
                        self.new_project(kind)
                    }
                }
            });
            self.library_examples(ui, item);
        });
        separator(ui);
        if item(ui, "Save", &Shortcut::Save.label(ui.ctx()), true) {
            self.ask_save(false)
        }
        if item(ui, "Save as…", &Shortcut::SaveAs.label(ui.ctx()), true) {
            self.ask_save(true)
        }
        separator(ui);
        if item(ui, "Preferences…", "", true) {
            self.dialog = Some(Dialog::Preferences(Default::default()));
        }
        separator(ui);
        if item(ui, "Close tab", &Shortcut::CloseTab.label(ui.ctx()), source) {
            self.close_tab()
        }
        if item(ui, "Quit", &Shortcut::Quit.label(ui.ctx()), true) {
            self.quit(ui.ctx())
        }
    }
    fn library_examples(&mut self, ui: &mut Ui, item: MenuItem) {
        if !ui.is_visible() {
            return;
        }
        let libraries: Vec<_> = self
            .project
            .libraries
            .iter()
            .filter_map(|lib| {
                let examples = lib.examples();
                (!examples.is_empty()).then(|| {
                    let title = if lib.name.is_empty() { lib.dir.clone() } else { lib.name.clone() };
                    (title, lib.dir.clone(), examples)
                })
            })
            .collect();
        if libraries.is_empty() {
            return;
        }
        separator(ui);
        section(ui, "From libraries");
        let max_height = (ui.ctx().content_rect().height() - 120.).max(240.);
        for (title, dir, examples) in libraries {
            submenu(ui, &title, |ui| {
                let mut rows = |ui: &mut Ui| {
                    for (name, path) in &examples {
                        if item(ui, name, "", true) {
                            self.open_library_file(&dir, path);
                        }
                    }
                };
                if examples.len() > 14 {
                    ScrollArea::vertical()
                        .id_salt(("lib-examples", dir.as_str()))
                        .max_height(max_height)
                        .show(ui, rows);
                } else {
                    rows(ui);
                }
            });
        }
    }
    fn edit_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        use crate::canvas::Command;
        let idle = !self.monitor.busy();
        let source = !self.wiring && !self.active.is_empty();
        for (name, key, cmd) in [
            ("Undo", crate::shortcuts::mac_or("Ctrl+Z", "Cmd+Z"), Command::Undo),
            ("Redo", crate::shortcuts::mac_or("Ctrl+Shift+Z", "Cmd+Shift+Z"), Command::Redo),
            ("Cut", crate::shortcuts::mac_or("Ctrl+X", "Cmd+X"), Command::Cut),
            ("Copy", crate::shortcuts::mac_or("Ctrl+C", "Cmd+C"), Command::Copy),
            ("Paste", crate::shortcuts::mac_or("Ctrl+V", "Cmd+V"), Command::Paste),
            ("Select all", crate::shortcuts::mac_or("Ctrl+A", "Cmd+A"), Command::SelectAll),
        ] {
            if name == "Cut" {
                separator(ui)
            }
            let enabled = source || self.wiring && idle && self.canvas.enabled(cmd);
            if !item(ui, name, key, enabled) {
                continue;
            }
            if self.wiring {
                self.canvas.command = Some(cmd);
                continue;
            }
            self.editor.focus();
            match cmd {
                Command::Cut => ui.ctx().send_viewport_cmd(ViewportCommand::RequestCut),
                Command::Copy => ui.ctx().send_viewport_cmd(ViewportCommand::RequestCopy),
                Command::Paste => ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste),
                _ => {
                    let (key, modifiers) = match cmd {
                        Command::SelectAll => (Key::A, Modifiers::COMMAND),
                        Command::Redo => (Key::Z, Modifiers::COMMAND | Modifiers::SHIFT),
                        _ => (Key::Z, Modifiers::COMMAND),
                    };
                    self.editor.press(key, modifiers);
                }
            }
        }
        if item(ui, "Tidy up circuit", "", self.wiring && idle && self.canvas.enabled(Command::Tidy)) {
            self.canvas.command = Some(Command::Tidy);
        }
        separator(ui);
        let active = !self.active.is_empty();
        submenu(ui, "Find & Replace", |ui| {
            if item(ui, "Find in sketch", &Shortcut::Find.label(ui.ctx()), active) {
                self.wiring = false;
                self.editor.search.start(false);
            }
            if item(ui, "Replace…", &Shortcut::Replace.label(ui.ctx()), active) {
                self.wiring = false;
                self.editor.search.start_replacing();
            }
            for (label, key, back) in
                [("Find next", Shortcut::NextMatch, false), ("Find previous", Shortcut::PreviousMatch, true)]
            {
                if item(ui, label, &key.label(ui.ctx()), source) {
                    self.editor.search.again = Some(back);
                }
            }
            if item(ui, "Go to line…", &Shortcut::GoToLine.label(ui.ctx()), active) {
                self.wiring = false;
                self.editor.search.start(true);
            }
        });
        submenu(ui, "Code", |ui| {
            for (label, shortcut) in CODE_KEYS {
                if item(
                    ui,
                    label,
                    &shortcut.label(ui.ctx()),
                    source && crate::editor::syntax::is_code(&self.active),
                ) {
                    self.editor.press_for(shortcut);
                }
            }
        });
        if !self.ai_disabled {
            separator(ui);
            if item(ui, "Last circuit diff", "", idle && self.last_wiring.is_some() && !self.agent.busy()) {
                self.dialog = Some(Dialog::CircuitDiff);
            }
            if item(ui, "Undo last AI change", "", self.can_undo_edit() && idle) {
                self.undo_edit();
            }
        }
    }
    fn view_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        for (name, visible) in [("Side panel", &mut self.panes.layout.left), ("Output", &mut self.monitor.show)] {
            if item(ui, name, if *visible { "✔" } else { "" }, true) {
                *visible = !*visible;
            }
        }
        if !self.ai_disabled && item(ui, "Assistant", if self.panes.layout.right { "✔" } else { "" }, true) {
            self.panes.layout.right = !self.panes.layout.right;
        }
        separator(ui);
        for ((view, name), keys) in view_switch::VIEWS.into_iter().zip(view_switch::KEYS) {
            if item(ui, name, &keys.label(ui.ctx()), self.project.graph.is_some()) {
                self.open_view(view);
            }
        }
        separator(ui);
        submenu(ui, "Panels", |ui| {
            if item(ui, "Files", &Shortcut::Files.label(ui.ctx()), true) {
                self.panes.files()
            }
            if item(ui, "Libraries", &Shortcut::Libraries.label(ui.ctx()), true) {
                self.open_libraries(None);
            }
            if item(ui, "Pin inspector", "", true) {
                self.panes.layout.left = true;
                self.panes.section = 1;
            }
            if item(ui, "Debugger", "", true) {
                self.panes.layout.left = true;
                self.panes.section = DEBUGGER;
            }
            if self.project.graph.is_some() && item(ui, "Parts", "", true) {
                let r = self.attach();
                self.report(r);
            }
        });
        submenu(ui, "Navigation", |ui| {
            if item(ui, "Go to file…", &Shortcut::GoToFile.label(ui.ctx()), true) {
                self.palette = Some(Palette::new(false));
            }
            if item(ui, "Find a command…", &Shortcut::FindCommand.label(ui.ctx()), true) {
                self.palette = Some(Palette::new(true));
            }
            separator(ui);
            if item(ui, "Next error", &Shortcut::NextError.label(ui.ctx()), true) {
                self.next_problem(false)
            }
            for (name, key, back) in
                [("Go back", Shortcut::GoBack, true), ("Go forward", Shortcut::GoForward, false)]
            {
                if item(ui, name, &key.label(ui.ctx()), true) {
                    self.go_along(back)
                }
            }
            separator(ui);
            for (name, key, back) in
                [("Next tab", Shortcut::NextTab, false), ("Previous tab", Shortcut::PreviousTab, true)]
            {
                if item(ui, name, &key.label(ui.ctx()), !self.panes.tabs.is_empty()) {
                    self.cycle(back)
                }
            }
        });
    }
    fn project_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        use embedded_lab::desktop::debug::Command as Step;
        let idle = !self.monitor.busy();
        let source = !self.wiring && !self.active.is_empty();
        if item(ui, "New file…", "", true) {
            self.dialog = Some(Dialog::new_file())
        }
        if item(ui, "Add wiring to sketch", "", idle) {
            let r = self.attach();
            self.report(r);
        }
        submenu(ui, "Libraries", |ui| {
            if item(ui, crate::libraries::FROM_CATALOG, "", idle) {
                self.open_libraries(None);
            }
            for (label, zip) in [(crate::libraries::FROM_FOLDER, false), (crate::libraries::FROM_ZIP, true)] {
                if item(ui, label, "", idle && !self.libraries.busy()) {
                    self.add_library(ui.ctx(), zip);
                }
            }
        });
        separator(ui);
        let simulates = embedded_lab::desktop::can_simulate(self.board().id);
        if item(ui, "Build", &Shortcut::Build.label(ui.ctx()), idle) {
            self.ask_build(ui.ctx(), false)
        }
        let uploads = !self.saves_program();
        if uploads && item(ui, "Upload…", &Shortcut::Upload.label(ui.ctx()), idle && self.agent.ready()) {
            if embedded_lab::desktop::ports::upload::check_available(self.board()).is_ok() {
                self.on_board = true;
            }
            self.ask_upload(ui.ctx())
        }
        let key = if uploads { String::new() } else { Shortcut::Upload.label(ui.ctx()) };
        if self.board().family() == Family::Added && item(ui, "Save program…", &key, idle && self.agent.ready())
        {
            self.ask_program(ui.ctx())
        }
        if item(ui, "Run", &Shortcut::Run.label(ui.ctx()), idle && simulates) {
            self.use_simulator();
            self.ask_build_live(ui.ctx())
        }
        separator(ui);
        submenu(ui, "Debug", |ui| {
            let live = self.monitor.sample.ready;
            if live && self.monitor.contacts.paused {
                if item(ui, "Resume", &Shortcut::Run.label(ui.ctx()), true) {
                    self.monitor.contacts.paused = false;
                }
            } else if item(ui, "Pause", &Shortcut::Pause.label(ui.ctx()), live) {
                self.monitor.contacts.paused = true;
            }
            let stopped = self.debugger.is_stopped();
            for (label, key, step) in [
                ("Step over", Shortcut::StepOver, Step::Over),
                ("Step into", Shortcut::StepInto, Step::Into),
                ("Step out", Shortcut::StepOut, Step::Out),
            ] {
                if item(ui, label, &key.label(ui.ctx()), stopped || idle && step != Step::Out) {
                    if stopped { self.step(step) } else { self.ask_debug(ui.ctx(), Some(step)) }
                }
            }
            if item(ui, "Toggle breakpoint", &Shortcut::Breakpoint.label(ui.ctx()), source) {
                self.toggle_breakpoint_here();
            }
        });
        separator(ui);
        if item(ui, "Forget project trust", "", idle) {
            match self.book.forget_trust(&self.project.name) {
                Ok(()) => {
                    self.own = false;
                    self.vouch();
                    self.notice = "Project trust cleared".into();
                }
                Err(e) => self.notice = e.to_string(),
            }
        }
        if self.project.is_free(&self.active) && item(ui, "Delete active file", "", source) {
            self.remove_file(&self.active.clone());
        }
    }
    fn tools_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        let idle = !self.monitor.busy();
        if item(ui, "Compiler setup…", "", true) {
            self.dialog = Some(Dialog::Setup(Box::new(crate::setup::Status::new(&self.book))));
        }
        if item(ui, "More boards…", "", true) {
            crate::more_boards::open(self, ui.ctx());
        }
        separator(ui);
        if item(ui, "USB serial ports…", "", true) {
            self.dialog = Some(Dialog::Ports(crate::device::ports::Ports::load(ui.ctx())));
        }
        if item(ui, "Connect serial monitor…", "", true) {
            self.dialog = Some(Dialog::SerialConnect(Box::new(crate::device::serial::Flow::new(
                ui.ctx(),
                self.monitor.baud,
                self.selected_port.clone(),
            ))));
        }
        if item(ui, "Serial monitor", &Shortcut::SerialMonitor.label(ui.ctx()), true) {
            self.monitor.tab = 2;
            self.monitor.show = true;
        }
        if item(ui, "Serial plotter", "", true) {
            self.monitor.open_plotter();
        }
        separator(ui);
        if item(ui, "Circuit values", "", self.canvas.has_circuit() && self.project.graph.is_some()) {
            self.monitor.tab = CIRCUIT;
            self.monitor.show = true;
        }
        if item(ui, "Run history…", "", idle) {
            self.dialog = Some(Dialog::History(crate::run::history::History::load(ui.ctx(), None)));
        }
        separator(ui);
        if item(ui, "Check for Updates…", "", true) {
            self.open_updates(ui.ctx(), true);
        }
    }
    fn help_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        if item(ui, "Keyboard shortcuts", "", true) {
            self.read_shortcuts(ui.ctx());
            self.dialog = Some(Dialog::Shortcuts(Default::default()));
        }
        if item(ui, "About SiFlux", "", true) {
            self.dialog = Some(Dialog::About);
        }
    }
}
