//! Menu bar and menu rows.
use super::*;

pub(super) type MenuItem<'a> = &'a dyn Fn(&mut Ui, &str, &str, bool) -> bool;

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
            g["parts"]["uno"] = embedded_lab::desktop::wiring_kind(&self.board)
                .ok_or("Select a supported board to attach wiring.")?
                .into();
            self.canvas = crate::canvas::Canvas::load(&g)?;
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
    pub(super) fn menus(&mut self, ui: &mut Ui) {
        use crate::canvas::Command;
        use embedded_lab::desktop::debug::Command as Step;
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
            if item(ui, "Find in sketch", "Ctrl+F", active) {
                self.wiring = false;
                self.editor.search.start(false);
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
                if item(ui, name, if *visible { "✔" } else { "" }, true) {
                    *visible = !*visible;
                }
            }
            if !self.ai_disabled && item(ui, "Assistant", if self.panes.layout.right { "✔" } else { "" }, true) {
                self.panes.layout.right = !self.panes.layout.right;
            }
            separator(ui);
            for (name, keys, wiring) in
                [("Code", view_switch::KEYS[0], false), ("Wiring", view_switch::KEYS[1], true)]
            {
                if item(ui, name, keys, self.project.graph.is_some()) {
                    self.open_view(wiring);
                }
            }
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
            if item(ui, "Debugger", "", true) {
                self.panes.layout.left = true;
                self.panes.section = DEBUGGER;
            }
            if self.project.graph.is_some() && item(ui, "Parts", "", true) {
                let r = self.attach();
                self.report(r);
            }
        });
        menu(ui, "Project", 260., 181., |ui, item| {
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
            if is_source_tab(&self.active) && item(ui, "Delete active file", "", source) {
                self.dialog = Some(Dialog::Delete(self.active.clone()))
            }
        });
        menu(ui, "Tools", 294., 203., |ui, item| {
            if item(ui, "Compiler setup…", "", true) {
                self.dialog = Some(Dialog::Setup(Box::new(crate::setup::Status::new(&self.book))));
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
                    "Ctrl+N   New sketch\nCtrl+Alt+N   New circuit\nCtrl+O   Open sketch\nCtrl+S   Save all\nCtrl+Shift+E   Show files\nAlt+1, Alt+2   Show code, show wiring (Cmd+1, Cmd+2 on macOS)\nCtrl+Tab   Next tab\nCtrl+F   Find in sketch\nF3   Next match\nCtrl+G   Go to line\nCtrl+B   Build\nCtrl+U   Upload to board\nF5   Run live simulation or resume\nF6   Pause\nF9   Toggle breakpoint\nF10   Step over\nF11   Step into\nShift+F11   Step out\nShift+F5   Run & Check\nEsc   Cancel build, drag or wire\nR   Rotate selection or placement\nSpace + drag   Pan\nF8   First diagnostic",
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
                if item(ui, "Restart app", "", idle && !self.agent.busy()) {
                    self.request_restart();
                }
            });
        }
    }
}
