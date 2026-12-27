//! Menu bar and menu rows.
use super::{palette::Palette, *};

pub(super) type MenuItem<'a> = &'a dyn Fn(&mut Ui, &str, &str, bool) -> bool;

/// A menu of the top bar. The palette offers the same rows.
pub(super) struct Menu {
    pub name: &'static str,
    width: f32,
    /// Where the keys start.
    column: f32,
    pub rows: fn(&mut App, &mut Ui, MenuItem),
}

pub(super) const MENUS: [Menu; 6] = [
    Menu { name: "File", width: 220., column: 107., rows: App::file_menu },
    Menu { name: "Edit", width: 247., column: 136., rows: App::edit_menu },
    Menu { name: "View", width: 260., column: 133., rows: App::view_menu },
    Menu { name: "Project", width: 260., column: 181., rows: App::project_menu },
    Menu { name: "Tools", width: 294., column: 203., rows: App::tools_menu },
    Menu { name: "Help", width: 195., column: 0., rows: App::help_menu },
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

pub(super) fn menu(ui: &mut Ui, name: &str, width: f32, column: f32, content: impl FnOnce(&mut Ui, MenuItem<'_>)) {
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
        ui.spacing_mut().item_spacing.x = 7.25;
        ui.spacing_mut().button_padding = vec2(8., 7.);
        ui.spacing_mut().menu_margin = Margin::same(4);
        ui.visuals_mut().window_fill = rgb(0x292a2d);
        ui.visuals_mut().window_stroke = Stroke::new(1_f32, rgb(0x454649));
        ui.visuals_mut().popup_shadow = epaint::Shadow::NONE;
        ui.visuals_mut().menu_corner_radius = 2.into();
        ui.visuals_mut().widgets.open.weak_bg_fill = rgb(0x484a4e);
        ui.visuals_mut().widgets.hovered.weak_bg_fill = rgb(0x484a4e);
        for Menu { name, width, column, rows } in MENUS {
            menu(ui, name, width, column, |ui, item| rows(self, ui, item));
        }
        if self.dev {
            menu(ui, "Dev", 238., 0., |ui, item| {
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
        separator(ui);
        if item(ui, "Save", &Shortcut::Save.label(ui.ctx()), true) {
            self.ask_save(false)
        }
        if item(ui, "Save as…", &Shortcut::SaveAs.label(ui.ctx()), true) {
            self.ask_save(true)
        }
        separator(ui);
        if item(ui, "Close tab", &Shortcut::CloseTab.label(ui.ctx()), source) {
            self.close_tab()
        }
        if item(ui, "Quit", &Shortcut::Quit.label(ui.ctx()), true) {
            self.quit(ui.ctx())
        }
    }
    fn edit_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        use crate::canvas::Command;
        let idle = !self.monitor.busy();
        let source = !self.wiring && !self.active.is_empty();
        for (name, key, cmd) in [
            ("Undo", "Ctrl+Z", Command::Undo),
            ("Redo", "Ctrl+Shift+Z", Command::Redo),
            ("Cut", "Ctrl+X", Command::Cut),
            ("Copy", "Ctrl+C", Command::Copy),
            ("Paste", "Ctrl+V", Command::Paste),
            ("Select all", "Ctrl+A", Command::SelectAll),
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
        separator(ui);
        for (label, shortcut) in CODE_KEYS {
            if item(ui, label, &shortcut.label(ui.ctx()), source && crate::editor::syntax::is_code(&self.active)) {
                self.editor.press_for(shortcut);
            }
        }
        if !self.ai_disabled {
            separator(ui);
            if item(ui, "Last circuit diff", "", idle && self.last_wiring.is_some() && !self.agent.busy()) {
                self.dialog = Some(Dialog::CircuitDiff);
            }
            if item(ui, "Undo last AI change", "", self.can_undo_edit() && idle) {
                self.undo_edit();
            }
        }
        separator(ui);
        if item(ui, "Preferences…", "", true) {
            self.dialog = Some(Dialog::Preferences {
                dev: self.dev,
                ai_disabled: self.ai_disabled,
                save_chats: self.save_chats,
                hides_secrets: self.agent.hides_secrets(),
                confirm_hardware: self.confirm_hardware,
            });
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
        if item(ui, "Go to file…", &Shortcut::GoToFile.label(ui.ctx()), true) {
            self.palette = Some(Palette::new(false));
        }
        if item(ui, "Find a command…", &Shortcut::FindCommand.label(ui.ctx()), true) {
            self.palette = Some(Palette::new(true));
        }
        if item(ui, "Files", &Shortcut::Files.label(ui.ctx()), true) {
            self.panes.files()
        }
        if item(ui, "Libraries", &Shortcut::Libraries.label(ui.ctx()), true) {
            self.open_libraries(None);
        }
        if item(ui, "Next error", &Shortcut::NextError.label(ui.ctx()), true) {
            self.next_problem(false)
        }
        for (name, key, back) in [("Go back", Shortcut::GoBack, true), ("Go forward", Shortcut::GoForward, false)]
        {
            if item(ui, name, &key.label(ui.ctx()), true) {
                self.go_along(back)
            }
        }
        for (name, key, back) in
            [("Next tab", Shortcut::NextTab, false), ("Previous tab", Shortcut::PreviousTab, true)]
        {
            if item(ui, name, &key.label(ui.ctx()), !self.panes.tabs.is_empty()) {
                self.cycle(back)
            }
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
        let simulates = embedded_lab::desktop::can_simulate(self.board().id);
        if item(ui, "Build", &Shortcut::Build.label(ui.ctx()), idle) {
            self.ask_build(ui.ctx(), false)
        }
        let uploads = !self.saves_program();
        if uploads && item(ui, "Upload…", &Shortcut::Upload.label(ui.ctx()), idle && self.agent.ready()) {
            self.on_board = true;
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
        if item(ui, "Run & Check", &Shortcut::Check.label(ui.ctx()), idle && simulates) {
            self.use_simulator();
            self.ask_build(ui.ctx(), true)
        }
        separator(ui);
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
        separator(ui);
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
        if item(ui, "Run history…", "", idle) {
            self.dialog = Some(Dialog::History(crate::run::history::History::load(ui.ctx(), None)));
        }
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
        if item(ui, "Serial monitor", "", true) {
            self.monitor.tab = 2;
            self.monitor.show = true;
        }
        if item(ui, "Serial plotter", "", true) {
            self.monitor.open_plotter();
        }
        if item(ui, "Circuit values", "", self.canvas.has_circuit() && self.project.graph.is_some()) {
            self.monitor.tab = CIRCUIT;
            self.monitor.show = true;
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
            ("LED matrix example", "Matrix"),
            ("OLED example", "OLED"),
            ("LCD example", "LCD"),
        ];
        for (label, kind) in examples
            .into_iter()
            .chain(crate::project::GPIO_EXAMPLES.iter().map(|&(kind, label)| (label, kind)))
            .chain(crate::project::ESP_ANALOG_EXAMPLES.iter().map(|&(kind, label)| (label, kind)))
        {
            let key = if kind == "RGB" { Shortcut::NewRgb.label(ui.ctx()) } else { String::new() };
            if item(ui, label, &key, idle) {
                self.new_project(kind)
            }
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
