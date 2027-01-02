//! Canvas context menus, mouse gestures, part placement, shortcuts and draw loop.
use super::*;

impl Canvas {
    pub(super) fn context_menu(&mut self, response: &Response, g: &mut Value) {
        crate::theme::context_menu(response, |ui| match &self.menu {
            Some(CanvasMenu::Pin(pin)) => {
                let pin = pin.clone();
                self.pin_menu(ui, g, &pin);
            }
            Some(CanvasMenu::Edit(at)) => {
                let at = *at;
                if self.diagram.body(at).is_some() {
                    self.part_menu(ui, g, at);
                } else {
                    self.empty_menu(ui, g, at);
                }
            }
            None => {}
        });
        if !response.context_menu_opened() {
            self.menu = None;
        }
    }
    pub(super) fn pin_menu(&mut self, ui: &mut Ui, g: &mut Value, pin: &str) {
        use crate::shell::{item, separator};
        let supply = self.diagram.supplied.get(pin);
        let wired = self.diagram.wires.iter().flatten().any(|end| end == pin);
        let on_board = pin.strip_prefix("uno.");
        let label = match supply {
            Some(rail) if on_board == Some(rail) => format!("Disconnect all from {rail}"),
            Some(rail) => format!("Disconnect from {rail}"),
            None => "Remove wires".into(),
        };
        if item(ui, &label, "", wired || supply.is_some()) {
            self.disconnect(g, pin);
        }
        if let Some(name) = on_board.filter(|_| g["version"] == 2)
            && item(ui, "Hide pin", "", !wired)
        {
            self.set_pin_visible(g, name, false);
        }
        separator(ui);
        if item(ui, "Copy pin name", "", true) {
            ui.ctx().copy_text(on_board.map_or(pin, |label| printed(&self.info, label)).into());
        }
    }
    pub(super) fn part_menu(&mut self, ui: &mut Ui, g: &mut Value, at: Pos2) {
        use crate::shell::{item, separator};
        if g["version"] == 2 && self.diagram.parts["uno"].body().contains(at) {
            if item(ui, "Add pin…", "", true) {
                self.picker = Some(board::Picker::new());
            }
            separator(ui);
        }
        let rotate = Shortcut::Rotate.label(ui.ctx());
        self.commands(
            ui,
            g,
            at,
            &[
                &[
                    ("Rotate", &rotate, Command::Rotate),
                    ("Duplicate", "", Command::Duplicate),
                    ("Remove wires", "", Command::Unwire),
                ],
                &[
                    ("Cut", crate::shortcuts::mac_or("Ctrl+X", "Cmd+X"), Command::Cut),
                    ("Copy", crate::shortcuts::mac_or("Ctrl+C", "Cmd+C"), Command::Copy),
                    ("Paste", crate::shortcuts::mac_or("Ctrl+V", "Cmd+V"), Command::Paste),
                ],
                &[("Delete", "Delete", Command::Delete)],
            ],
        );
    }
    pub(super) fn empty_menu(&mut self, ui: &mut Ui, g: &mut Value, at: Pos2) {
        use crate::shell::item;
        if item(ui, "Add part…", "A", true) {
            self.find_part = true;
        }
        self.commands(
            ui,
            g,
            at,
            &[
                &[("Paste", crate::shortcuts::mac_or("Ctrl+V", "Cmd+V"), Command::Paste)],
                &[
                    ("Undo", crate::shortcuts::mac_or("Ctrl+Z", "Cmd+Z"), Command::Undo),
                    ("Redo", crate::shortcuts::mac_or("Ctrl+Shift+Z", "Cmd+Shift+Z"), Command::Redo),
                ],
                &[
                    ("Select all", crate::shortcuts::mac_or("Ctrl+A", "Cmd+A"), Command::SelectAll),
                    ("Tidy up circuit", "", Command::Tidy),
                ],
            ],
        );
        if item(ui, "Show whole circuit", "", true) {
            self.zoom = 0.;
        }
    }
    pub(super) fn commands(&mut self, ui: &mut Ui, g: &mut Value, at: Pos2, groups: &[&[(&str, &str, Command)]]) {
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                crate::shell::separator(ui);
            }
            for &(label, key, command) in *group {
                if crate::shell::item(ui, label, key, self.enabled(command)) {
                    match command {
                        Command::Paste => self.paste_at(g, Some(at)),
                        _ => self.execute(g, command),
                    }
                }
            }
        }
    }
    pub(super) fn click(&mut self, g: &mut Value, pt: Pos2, double: bool, toggle: bool) {
        if !toggle && let Some(pin) = self.diagram.hit(pt) {
            self.error.clear();
            self.circuit.show_pin(&pin);
            if let Some(other) = self.pending.take() {
                self.connect(g, &other, &pin);
            } else {
                self.pending = Some(pin)
            }
            return;
        }
        let mut selection = if toggle { self.selected.clone() } else { Selection::new() };
        if let Some(id) = self.diagram.body(pt) {
            let part = &self.diagram.parts[&id];
            let value = part.value.contains(pt);
            let comp = &self.info["components"][&id];
            let prop = property(comp["kind"].as_str().unwrap_or_default());
            let grid = value::grid(Some(&comp["value"])).filter(|grid| double && value && grid.rows().is_none());
            if let Some(grid) = grid {
                self.arranger = Some(arrange::Arranger::new(&grid, self.free));
            } else if double && id != "uno" && (part.name.contains(pt) || value && prop.is_some()) {
                let text = if value { prop.map(|q| q.display(comp)).unwrap_or_default() } else { id.clone() };
                self.inline = Some(Inline { id: id.clone(), text, value, focus: true });
                selection.clear();
            }
            if !selection.insert(id.clone()) {
                selection.remove(&id);
            }
        }
        self.select(selection);
    }
    pub(super) fn drag(&mut self, g: &mut Value, pt: Pos2, stop: bool) {
        match &self.gesture {
            Some(Gesture::Move { start, anchor, turns }) => {
                let offset = pt - *start;
                let delta = if offset.round() == Vec2::ZERO {
                    Vec2::ZERO
                } else {
                    snap(anchor.to_vec2() + offset, self.free) - anchor.to_vec2()
                };
                let motion = (delta, *turns);
                if self.preview.as_ref().is_none_or(|preview| preview.motion != motion) {
                    self.preview_drag(g, motion);
                }
                if stop {
                    self.drop_dragged(g);
                }
            }
            Some(Gesture::Box { start, base }) => {
                let area = Rect::from_two_pos(*start, pt);
                let mut ids = base.clone();
                ids.extend(
                    self.diagram.parts.iter().filter(|(_, p)| area.intersects(p.bounds)).map(|(id, _)| id.clone()),
                );
                self.select(ids)
            }
            _ => {}
        }
        if stop {
            self.gesture = None;
        }
    }
    /// Moves on with a part that follows the pointer, which is `over` this place in the drawing.
    pub(super) fn placing(
        &mut self,
        ui: &Ui,
        g: &mut Value,
        response: &Response,
        over: Option<Vec2>,
        space: bool,
    ) {
        let Some(mut held) = self.placement.take() else { return };
        let over = over.map(|at| snap(at, self.free));
        let at = over.or(held.slot);
        self.aim(g, &mut held, at);
        if held.drag {
            if !ui.input(|i| i.pointer.primary_released()) {
                self.placement = Some(held);
            } else if let Some(at) = over {
                response.request_focus();
                self.place(g, &mut held, at);
            }
            return;
        }
        if response.secondary_clicked() {
            return;
        }
        if over.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        // Holding Enter down places only one.
        let mut enter = false;
        ui.input_mut(|i| {
            i.events.retain(|event| match event {
                Event::Key { key: Key::Enter, pressed: true, repeat, modifiers, .. } if modifiers.is_none() => {
                    enter |= !repeat;
                    false
                }
                _ => true,
            })
        });
        let at = if enter {
            over.filter(|at| held.last != Some(*at)).or(held.slot)
        } else {
            // The divider beside the code reaches over the wiring.
            let on = response.is_pointer_button_down_on();
            let pressed = !space && on && ui.input(|i| i.pointer.primary_pressed());
            over.filter(|at| pressed && held.last != Some(*at))
        };
        if let Some(at) = at {
            self.place(g, &mut held, at);
            if !self.error.is_empty() {
                // Another place may have room.
                self.placement = Some(held).filter(|held| matches!(held.aim, Some((_, None))));
                return;
            }
            // Where Enter placed a part may be out of sight.
            self.reveal = over != Some(at);
            held.last = Some(at);
            held.slot = Some(self.slot(&held.kind, held.value.as_ref()));
            let at = over.or(held.slot);
            self.aim(g, &mut held, at);
        }
        self.placement = Some(held);
    }
    /// Finds where a part that is held here lands.
    pub(super) fn aim(&self, g: &Value, held: &mut Placement, at: Option<Vec2>) {
        let name = self.next_id(g, &held.kind);
        if held.part.as_ref().is_none_or(|(id, angle, _)| *id != name || *angle != held.angle) {
            held.aim = None;
            held.part = self.sample(&held.kind, held.value.as_ref(), held.angle, &name);
        }
        // Where the last one was placed, nothing happens.
        let Some(at) = at.filter(|at| held.last != Some(*at)) else {
            held.aim = None;
            return;
        };
        if held.aim.is_none_or(|(old, _)| old != at) {
            let last = held.aim.and_then(|(_, landing)| landing);
            let part = held.part.as_ref().map(|(_, _, part)| part);
            // Under the pointer, a place out of sight would be a surprise.
            let far = held.slot == Some(at);
            held.aim = Some((at, part.map_or(Some(at), |part| self.landing(part, at, last, far))));
        }
    }
    pub(super) fn place(&mut self, g: &mut Value, held: &mut Placement, at: Vec2) {
        self.aim(g, held, Some(at));
        let Some((_, Some(at))) = held.aim else {
            self.error = apart::NO_ROOM.into();
            return;
        };
        self.edit(g, |canvas, next| canvas.add(next, &held.kind, held.value.clone(), at, held.angle));
        if let Some(value) = held.value.clone().filter(|_| self.error.is_empty()) {
            self.shelf.remember(&held.kind, value);
        }
    }
    pub(super) fn shortcuts(&mut self, ui: &Ui, g: &mut Value) {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::R)) {
            if let Some(placement) = &mut self.placement {
                placement.angle = (placement.angle + 90) % 360;
            } else if let Some(Gesture::Move { turns, .. }) = &mut self.gesture {
                *turns = (*turns + 1) % 4;
            } else if self.gesture.is_none() {
                self.command = Some(Command::Rotate);
            }
        }
        if self.gesture.is_none() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::A)) {
            self.placement = None;
            self.find_part = true;
        }
        let held = self.placement.is_some();
        if self.gesture.is_none() && self.placement.as_ref().is_none_or(|placement| !placement.drag) {
            // egui-winit suppresses the V press when the system clipboard
            // is empty. Its release still arrives for the internal clipboard.
            let command = ui.input_mut(|i| {
                // Undo also matches with Shift, so Redo comes first.
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y)
                {
                    Some(Command::Redo)
                } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                    Some(Command::Undo)
                } else if held {
                    None
                } else if i.consume_key(Modifiers::COMMAND, Key::A) {
                    Some(Command::SelectAll)
                } else if i.consume_key(Modifiers::NONE, Key::Delete) {
                    Some(Command::Delete)
                } else {
                    let mut command = None;
                    for event in &i.events {
                        match event {
                            Event::Paste(_) => {
                                self.pasted = true;
                                command = Some(Command::Paste);
                            }
                            Event::Key { key: Key::V, pressed: false, modifiers, .. } => {
                                if !std::mem::take(&mut self.pasted) && modifiers.command {
                                    command = Some(Command::Paste);
                                }
                            }
                            Event::Copy => command = Some(Command::Copy),
                            Event::Cut => command = Some(Command::Cut),
                            _ => {}
                        }
                    }
                    command
                }
            });
            if let Some(command) = command {
                self.execute(g, command)
            }
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, g: &mut Value, sample: Sample, locked: bool, contacts: &mut Contacts) {
        let running = sample.ready;
        if running {
            self.live.switch_loads(&self.info, sample);
        }
        let locked = locked || running;
        let mut bounds = self.toolbar(ui, g, locked, sample, contacts);
        if !running && bounds.is_positive() {
            bounds = self.marks_bar(ui, bounds, locked);
        }
        if !bounds.is_positive() {
            return;
        }
        let response = ui.interact(bounds, ui.id().with("board"), Sense::click_and_drag());
        let canceled = ui.input(|i| i.key_pressed(Key::Escape) || i.events.contains(&Event::WindowFocused(false)));
        if !locked && !canceled {
            self.tidied(g);
        }
        let view = self.view(ui, bounds, &response);
        #[cfg(test)]
        {
            self.test_pins =
                self.diagram.pins.iter().map(|(name, (at, _))| (name.clone(), view.point(*at))).collect();
        }
        let pos = ui.input(|i| i.pointer.interact_pos());
        let blocked = self.checks.blocks_pointer(pos);
        let pointer = pos.filter(|_| !blocked).map(|pt| view.local(pt));
        let mods = ui.input(|i| i.modifiers);
        let toggle = mods.command || mods.shift;
        let space = ui.input(|i| i.key_down(Key::Space));
        let editing = self.inline.is_some() || self.asks();
        if running {
            self.live_controls(ui, &response, &view, contacts);
        }
        let panning = locked
            && self.live.drag.is_none()
            && response.dragged()
            && (space || response.dragged_by(PointerButton::Middle));
        if panning {
            self.live.auto_fit = false;
            self.camera.clear();
            self.pan += response.drag_delta();
            ui.ctx().request_repaint();
        }
        if canceled {
            self.inspector.clear();
            self.live.selected = None;
        } else if response.clicked()
            && !space
            && (running || !toggle && !editing && !locked && self.pending.is_none())
            && let Some(pt) = pointer
        {
            self.inspect_at(pt, view.z, running);
        }
        // Keys that go into a text field must not turn or place a part.
        if ui.ctx().wants_keyboard_input()
            && !response.has_focus()
            && self.placement.as_ref().is_some_and(|placement| !placement.drag)
        {
            self.placement = None;
        }
        if locked || canceled {
            self.cancel();
            self.inline = None;
            self.command = None;
        }
        if !locked && !canceled && !editing {
            if self.placement.as_ref().is_some_and(|placement| placement.drag)
                && !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
            {
                self.placement = None;
            }
            if response.drag_started()
                && let Some(start) = ui.input(|i| i.pointer.press_origin()).map(|p| view.local(p))
            {
                self.pending = None;
                if response.dragged_by(PointerButton::Middle) || space {
                    self.gesture = Some(Gesture::Pan)
                } else if response.dragged_by(PointerButton::Primary) && self.placement.is_none() {
                    if let Some(id) = self.diagram.body(start) {
                        if !self.selected.contains(&id) {
                            let mut ids = if toggle { self.selected.clone() } else { Selection::new() };
                            ids.insert(id.clone());
                            self.select(ids);
                        }
                        self.gesture =
                            Some(Gesture::Move { start, anchor: self.diagram.parts[&id].mid, turns: 0 });
                    } else {
                        self.gesture = Some(Gesture::Box {
                            start,
                            base: if toggle { self.selected.clone() } else { Selection::new() },
                        });
                    }
                }
            }
            if !ui.ctx().wants_keyboard_input()
                || self.placement.is_some()
                || self.gesture.is_some()
                || response.has_focus()
            {
                self.shortcuts(ui, g);
            }
            if let Some(c) = self.command.take() {
                self.execute(g, c)
            }
            let over = pointer.filter(|_| response.contains_pointer()).map(Pos2::to_vec2);
            if matches!(self.gesture, Some(Gesture::Pan)) {
                self.camera.clear();
                self.pan += response.drag_delta();
                if response.drag_stopped() {
                    self.gesture = None;
                }
                ui.ctx().request_repaint();
            } else if self.placement.is_some() {
                self.placing(ui, g, &response, over, space);
            } else if let Some(pt) = pointer {
                if self.gesture.is_some() {
                    self.drag(g, pt, response.drag_stopped());
                } else if response.clicked() && !space && self.menu.is_none() {
                    self.click(g, pt, response.double_clicked(), toggle);
                } else if response.secondary_clicked() {
                    let from = self.pending.take();
                    let mark = || self.diagram.mark_at(pt).filter(|_| self.diagram.body(pt).is_none());
                    self.menu =
                        Some(if let Some(pin) = self.diagram.hit(pt).or_else(|| mark().map(str::to_owned)) {
                            CanvasMenu::Pin(pin)
                        } else {
                            if let Some(id) = self.diagram.body(pt)
                                && !self.selected.contains(&id)
                            {
                                self.select(Selection::from([id]));
                            }
                            if g["version"] == 2 && self.diagram.parts["uno"].body().contains(pt) {
                                self.pending = from;
                            }
                            CanvasMenu::Edit(pt)
                        });
                }
            }
        }
        if locked || canceled || editing || self.gesture.is_some() || self.placement.is_some() {
            self.menu = None;
        }
        if self.menu.is_some() {
            self.context_menu(&response, g);
        }
        let p = ui.painter().with_clip_rect(bounds.intersect(ui.clip_rect()));
        view.grid(&p);
        let routing = if let Some(preview) = &mut self.preview {
            preview.routes.advance(&preview.diagram)
        } else {
            self.routes.advance(&self.diagram)
        };
        if routing || self.tidying.is_some() {
            let missing = self.preview.is_none() && self.routes.missing();
            let note = if self.tidying.is_some() { "Tidying up…" } else { "Routing…" };
            view.routing(&p, (missing || self.tidying.is_some()).then_some(note));
        }
        if routing
            || panning
            || self.gesture.is_some()
            || self.pending.is_some()
            || self.inline.is_some()
            || self.asks()
            || self.placement.is_some()
            || self.preview.is_some()
            || self.live.drag.is_some()
        {
            self.trace.rest(ui.ctx());
        } else {
            let mut trace = std::mem::take(&mut self.trace);
            trace.update(ui.ctx(), self, response.hover_pos().map(|pt| view.local(pt)), view.z);
            self.trace = trace;
        }
        self.over = response.hover_pos().filter(|_| !blocked).map(|pt| (view.local(pt), view.z));
        let still = self.gesture.is_none() && self.pending.is_none() && self.placement.is_none();
        self.pointed = self
            .over
            .filter(|(pt, _)| !locked && still && self.diagram.hit(*pt).is_none())
            .and_then(|(pt, _)| self.diagram.body(pt));
        self.checks.advance(ui.ctx(), !running);
        self.glide(ui.ctx());
        let mut marks = self.marks.take();
        let overlay = marks.as_mut().filter(|_| !running).and_then(|marks| marks.show(ui, &p, view, self));
        let hovered = self.render(
            &p,
            view,
            pointer.filter(|_| !running && (response.contains_pointer() || self.gesture.is_some())),
            running.then_some(Live { sample, contacts, loads: &self.live.loads.active }),
            overlay,
        );
        self.marks = marks;
        let can_tooltip = !running
            && self.menu.is_none()
            && !self.checks.open
            && self.gesture.is_none()
            && self.placement.is_none()
            && self.pending.is_none()
            && self.inline.is_none();
        if can_tooltip && let Some(pointer_screen) = response.hover_pos().filter(|_| !blocked) {
            if let Some(pin) = hovered {
                let extra = gpio_details(&self.info, &pin, false).or_else(|| {
                    let name = pin.strip_prefix("uno.")?;
                    let alias = self.info["pin_aliases"][name].as_str();
                    if let Some(alias) = alias {
                        Some(vec![format!("{name} · also {alias}")])
                    } else if view.z < 0.85 {
                        Some(vec![name.to_owned()])
                    } else {
                        None
                    }
                });
                if let Some(issue) = self.checks.issue_for_pin(&pin) {
                    Self::show_issue_tooltip(
                        ui,
                        response.layer_id,
                        ui.id().with(("issue-pin-tooltip", &pin)),
                        pointer_screen,
                        issue,
                        extra.as_deref(),
                    );
                } else if let Some(lines) = extra {
                    let _ = Tooltip::always_open(
                        ui.ctx().clone(),
                        response.layer_id,
                        ui.id().with(("gpio-tooltip", &pin)),
                        PopupAnchor::Position(pointer_screen + vec2(16., 18.)),
                    )
                    .show(|ui| {
                        ui.strong(&lines[0]);
                        for line in &lines[1..] {
                            ui.label(line);
                        }
                    });
                }
            } else if let Some(part) = self.pointed.as_deref()
                && let Some(issue) = self.checks.issue_for_part(part)
            {
                Self::show_issue_tooltip(
                    ui,
                    response.layer_id,
                    ui.id().with(("issue-part-tooltip", part)),
                    pointer_screen,
                    issue,
                    None,
                );
            } else if let Some(pt) = pointer.filter(|_| response.contains_pointer())
                && let Some(mark_pin) = self.diagram.mark_at(pt)
                && let Some(issue) = self.checks.issue_for_mark(mark_pin)
            {
                Self::show_issue_tooltip(
                    ui,
                    response.layer_id,
                    ui.id().with(("issue-mark-tooltip", mark_pin)),
                    pointer_screen,
                    issue,
                    None,
                );
            } else if let Some(pt) = pointer.filter(|_| response.contains_pointer())
                && let Some(wire_idx) = self.checks.wire_at(&self.routes, pt, view.z)
                && let Some(issue) = self.checks.issue_for_wire(wire_idx)
            {
                Self::show_issue_tooltip(
                    ui,
                    response.layer_id,
                    ui.id().with(("issue-wire-tooltip", wire_idx)),
                    pointer_screen,
                    issue,
                    None,
                );
            }
        }
        let shaded = paint::Dark::of(&p, self.trace.shade());
        self.pin_outline(&p, view);
        drop(shaded);
        if running {
            self.live_overlay(&p, view, sample, contacts);
        } else {
            self.context_note(ui, &p, bounds);
        }
        if self.inline.is_some() {
            self.edit_label(ui, g, view);
        }
        self.pin_dialog(ui.ctx(), g);
        self.arrange_dialog(ui.ctx(), g);
        if response.clicked() || response.drag_stopped() || response.secondary_clicked() {
            ui.ctx().request_repaint();
        }
    }
}
