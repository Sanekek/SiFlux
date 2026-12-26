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
pub(super) const CODE_KEYS: [(&str, &str, Key, Modifiers); 7] = [
    ("Toggle comment", "Ctrl+/", Key::Slash, Modifiers::COMMAND),
    ("Format file", "Shift+Alt+F", Key::F, Modifiers { alt: true, shift: true, ..Modifiers::NONE }),
    ("Go to definition", "F12", Key::F12, Modifiers::NONE),
    ("Find uses", "Shift+F12", Key::F12, Modifiers::SHIFT),
    ("Rename…", "F2", Key::F2, Modifiers::NONE),
    ("Fix problem…", "Ctrl+.", Key::Period, Modifiers::COMMAND),
    ("Select next occurrence", "Ctrl+D", Key::D, Modifiers::COMMAND),
];

/// What SiFlux is, who owns it and its license, with a note about the assistant.
macro_rules! about {
    ($assistant:literal) => {
        concat!(
            "Rust desktop preview · Arduino sketch editor with AVR and experimental ESP32 sketch simulation.\n",
            "Review all sources before approving a build. ",
            "Uploads to real boards work on Linux. Those for ESP8266 only had a simulated board so far.",
            $assistant,
            "\n\nCopyright (C) 2026 Shtaruolis Oleksandr\n",
            "Free software under the GNU GPL, version 3 or later. You may share and change it under those terms. ",
            "It comes without any warranty."
        )
    };
}

/// Everything that has a key, in groups.
const SHORTCUTS: &str = "\
Ctrl+N   New sketch
Ctrl+Alt+N   New circuit
Ctrl+O   Open
Ctrl+S   Save
Ctrl+P   Go to a file
Ctrl+Shift+P   Find a command
Ctrl+Shift+E   Files
Alt+1, Alt+2, Alt+3   Code, wiring, both (Cmd on macOS)
Ctrl+Tab   Next tab
Alt+Left, Alt+Right   Back and forward (Ctrl on macOS)

Ctrl+F, Ctrl+H   Find, replace
F3   Next match
Ctrl+G   Go to a line
F8   Next error
F12, Shift+F12   Definition, uses
F2   Rename
Ctrl+.   Fix a problem
Ctrl+Space   Complete
Shift+Alt+F   Format
Ctrl+/   Comment
Tab, Shift+Tab   Indent, outdent
Alt+Up, Alt+Down   Move lines
Ctrl+Shift+K   Delete lines
Ctrl+D   Select the next occurrence
Ctrl+Alt+Up, Ctrl+Alt+Down   Another caret
Ctrl+wheel   Text size

Ctrl+B   Build
Ctrl+U   Upload to a board
F5, F6   Run or resume, pause
Shift+F5   Run & Check
F9   Breakpoint
F10, F11, Shift+F11   Step over, into, out
Esc   Cancel a build, drag or wire, put a part down

A   Search the parts beside the wiring
R   Rotate a part
Space+drag   Pan the wiring";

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
                if item(ui, "Restart app", "", !self.monitor.busy() && !self.agent.busy()) {
                    self.request_restart();
                }
            });
        }
    }
    fn file_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        let idle = !self.monitor.busy();
        let source = !self.wiring && !self.active.is_empty();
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
        if item(ui, "Find in sketch", "Ctrl+F", active) {
            self.wiring = false;
            self.editor.search.start(false);
        }
        if item(ui, "Replace…", "Ctrl+H", active) {
            self.wiring = false;
            self.editor.search.start_replacing();
        }
        for (label, key, back) in [("Find next", "F3", false), ("Find previous", "Shift+F3", true)] {
            if item(ui, label, key, source) {
                self.editor.search.again = Some(back);
            }
        }
        if item(ui, "Go to line…", "Ctrl+G", active) {
            self.wiring = false;
            self.editor.search.start(true);
        }
        separator(ui);
        for (label, keys, key, modifiers) in CODE_KEYS {
            if item(ui, label, keys, source && crate::editor::syntax::is_code(&self.active)) {
                self.editor.press(key, modifiers);
            }
        }
        if !self.ai_disabled {
            separator(ui);
            if item(ui, "Last circuit diff", "", idle && self.last_wiring.is_some() && !self.agent.busy()) {
                self.dialog = Some(Dialog::CircuitDiff);
            }
            if item(ui, "Review edits…", "", idle) {
                self.dialog = Some(Dialog::Proposal(String::new()))
            }
            if item(ui, "Undo reviewed edits", "", self.can_undo_edit() && idle) {
                self.undo_edit();
            }
        }
        separator(ui);
        if item(ui, "Preferences…", "", true) {
            self.dialog = Some(Dialog::Preferences {
                dev: self.dev,
                ai_disabled: self.ai_disabled,
                save_chats: self.save_chats,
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
            if item(ui, name, keys, self.project.graph.is_some()) {
                self.open_view(view);
            }
        }
        if item(ui, "Go to file…", "Ctrl+P", true) {
            self.palette = Some(Palette::new(false));
        }
        if item(ui, "Find a command…", "Ctrl+Shift+P", true) {
            self.palette = Some(Palette::new(true));
        }
        if item(ui, "Files", "Ctrl+Shift+E", true) {
            self.panes.files()
        }
        if item(ui, "Libraries", "Ctrl+Shift+I", true) {
            self.open_libraries(None);
        }
        if item(ui, "Next error", "F8", true) {
            self.next_problem(false)
        }
        for (name, back) in [("Go back", true), ("Go forward", false)] {
            if item(ui, name, crate::app::along_label(ui.ctx(), back), true) {
                self.go_along(back)
            }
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
        if item(ui, "Sample pins and UART…", "", idle && simulates) {
            self.dialog = Some(Dialog::Sample)
        }
        if item(ui, "Build", "Ctrl+B", idle) {
            self.ask_build(ui.ctx(), false, None)
        }
        let uploads = !self.saves_program();
        if uploads && item(ui, "Upload…", "Ctrl+U", idle && self.agent.ready()) {
            self.on_board = true;
            self.ask_upload(ui.ctx())
        }
        let key = if uploads { "" } else { "Ctrl+U" };
        if self.board().family() == Family::Added && item(ui, "Save program…", key, idle && self.agent.ready()) {
            self.ask_program(ui.ctx())
        }
        if item(ui, "Run", "F5", idle && simulates) {
            self.use_simulator();
            self.ask_build_live(ui.ctx())
        }
        if item(ui, "Run & Check", "Shift+F5", idle && simulates) {
            self.use_simulator();
            self.ask_build(ui.ctx(), true, None)
        }
        separator(ui);
        let live = self.monitor.sample.ready;
        if live && self.monitor.contacts.paused {
            if item(ui, "Resume", "F5", true) {
                self.monitor.contacts.paused = false;
            }
        } else if item(ui, "Pause", "F6", live) {
            self.monitor.contacts.paused = true;
        }
        let stopped = self.debugger.is_stopped();
        for (label, key, step) in [
            ("Step over", "F10", Step::Over),
            ("Step into", "F11", Step::Into),
            ("Step out", "Shift+F11", Step::Out),
        ] {
            if item(ui, label, key, stopped || idle && step != Step::Out) {
                if stopped { self.step(step) } else { self.ask_debug(ui.ctx(), Some(step)) }
            }
        }
        if item(ui, "Toggle breakpoint", "F9", source) {
            self.toggle_breakpoint_here();
        }
        separator(ui);
        if self.project.is_free(&self.active) && item(ui, "Delete active file", "", source) {
            self.dialog = Some(Dialog::Delete(self.active.clone()))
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
            if item(ui, label, if kind == "RGB" { "Ctrl+Shift+N" } else { "" }, idle) {
                self.new_project(kind)
            }
        }
    }
    fn help_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        if item(ui, "Keyboard shortcuts", "", true) {
            self.dialog = Some(Dialog::Info("Keyboard shortcuts", SHORTCUTS));
        }
        if item(ui, "About SiFlux", "", true) {
            self.dialog = Some(Dialog::About(if self.ai_disabled {
                about!("")
            } else {
                about!(" Send shares the indicated context with the selected assistant.")
            }));
        }
    }
}
