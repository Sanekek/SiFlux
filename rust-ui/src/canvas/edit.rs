//! Canvas loading, editing commands, placement slots, clipboard and undo/redo history.
use super::*;

impl Canvas {
    #[cfg(test)]
    pub fn whole(&self) -> bool {
        self.whole
    }
    #[cfg(test)]
    pub fn settle_tidy(&mut self, g: &mut Value) {
        while self.tidying.is_some() {
            self.tidied(g);
        }
    }
    /// Finishes time-sliced routing so tests do not depend on frame timing under load.
    #[cfg(test)]
    pub fn settle_routes(&mut self) {
        while self.routes.advance(&self.diagram) {}
    }
    #[cfg(test)]
    pub fn pin_at(&self, pin: &str) -> Pos2 {
        self.diagram.pins[pin].0
    }
    #[cfg(test)]
    pub fn board_size(&self) -> Vec2 {
        self.diagram.parts["uno"].bounds.size()
    }
    #[cfg(test)]
    pub fn routed(&self) -> bool {
        self.routes.done()
    }
    pub fn load(graph: &Value) -> Result<Self> {
        let info = embedded_lab::desktop::describe(&serde_json::to_vec(graph)?)?;
        Ok(Self::from_description(info))
    }
    pub fn from_description(info: Value) -> Self {
        let diagram = Diagram::new(&info["graph"], &info);
        let routes = Routes::new(&diagram);
        let colors = paint::WireColors::default().updated(&info);
        let mut checks = checks::Checks::default();
        checks.refresh(&info, &diagram, None);
        Self {
            inspector: live::Inspector::new(&info),
            info,
            checks,
            colors,
            diagram,
            routes,
            ..Default::default()
        }
    }
    /// The color of the wires on a pin of the board, such as D2, as printed there.
    pub fn wire_color(&self, pin: &str) -> Option<Color32> {
        let names = self.info["pin_names"].as_object();
        let label = names.and_then(|names| names.iter().find(|(_, name)| *name == pin)).map(|(label, _)| label);
        self.colors.of(&format!("uno.{}", label.map_or(pin, String::as_str)))
    }
    pub fn buzzer_active(&mut self, sample: Sample) -> bool {
        if !sample.ready {
            return false;
        }
        self.live.switch_loads(&self.info, sample);
        let buzzer = |id: &str| self.info["components"][id]["kind"] == "Buzzer";
        self.live.loads.active.iter().any(|id| buzzer(id))
            || self.panel()["outputs"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(id, pin)| buzzer(id) && pin.as_u64().is_some_and(|n| driven_high(sample, n)))
    }
    pub fn panel(&self) -> &Value {
        &self.info["interactive"]
    }
    pub(super) fn apply(&mut self, g: &mut Value, next: &Value, record: bool) -> Result<()> {
        let mut info = embedded_lab::desktop::describe(&serde_json::to_vec(next)?)?;
        // Keep an implicit terminal visible when its last wire is removed.
        if record && next["version"] == 2 && next["board_slots"] == g["board_slots"] {
            let existing = board::visible(g, &self.info);
            let new = board::visible(next, &info);
            if !existing.is_subset(&new) {
                let mut fixed = next.clone();
                fixed["board_slots"] = json!(self.arrange_pins(&existing, next));
                info = embedded_lab::desktop::describe(&serde_json::to_vec(&fixed)?)?;
            }
        }
        let previous = std::mem::replace(g, info["graph"].clone());
        let changed = *g != previous;
        self.changed |= changed;
        if !circuit::same_circuit(g, &previous) {
            self.circuit.changed();
        }
        let diagram = Diagram::new(g, &info);
        if let Some(apart::Preview { diagram: d, routes: r, .. }) = self.preview.take() {
            if !r.is_preview() && d.parts == diagram.parts && d.wires == diagram.wires {
                self.routes = r;
            } else if !self.routes.unchanged(&self.diagram, &diagram) {
                self.routes = r.next(&d, &diagram, false);
            }
        } else if !self.routes.unchanged(&self.diagram, &diagram) {
            self.routes = self.routes.next(&self.diagram, &diagram, false);
        }
        self.trace.changed();
        self.pin_accent = None;
        self.reveal_pin = None;
        self.menu = None;
        self.diagram = diagram;
        self.colors = self.colors.updated(&info);
        self.inspector.refresh(&info);
        self.checks.refresh(&info, &self.diagram, self.circuit.fresh_check());
        self.info = info;
        self.selected.retain(|id| g["parts"].get(id).is_some());
        // Undo can empty the place of the last part.
        if let Some(mut held) = self.placement.take() {
            held.last = None;
            held.aim = None;
            held.slot = held.slot.map(|_| self.slot(&held.kind, held.value.as_ref()));
            self.placement = Some(held);
        }
        self.field = None;
        self.level = None;
        self.inline = None;
        self.tidying = None;
        self.pending = None;
        self.gesture = None;
        self.error.clear();
        if record {
            let open = self.open();
            self.follow(&previous);
            self.remember(Step { graph: previous, open }, g);
        }
        Ok(())
    }
    /// Makes a change one step for Undo.
    pub(super) fn remember(&mut self, previous: Step, now: &Value) {
        if previous.graph != *now {
            if self.undo.len() >= 64 {
                self.undo.pop_front();
            }
            self.undo.push_back(previous);
            self.redo.clear();
        }
    }
    pub(super) fn commit(&mut self, g: &mut Value, mut next: Value) {
        if *g != next
            && let Err(e) = self.keep_apart(g, &mut next).and_then(|()| self.apply(g, &next, true))
        {
            self.error = e.to_string();
            self.selected.retain(|id| g["parts"].get(id).is_some());
            self.field = None;
            self.preview = None;
        }
    }
    pub(super) fn select(&mut self, ids: Selection) {
        if self.selected != ids {
            self.selected = ids;
            self.field = None;
            self.level = None;
        }
        self.circuit.select();
        self.error.clear();
        self.pending = None;
    }
    /// A name for a new part. A part that an assistant removed can come back, so its name is not free yet.
    pub(super) fn next_id(&self, g: &Value, kind: &str) -> String {
        let prefix = prefix(kind);
        let free =
            |id: &String| g["parts"][id].is_null() && self.base().is_none_or(|base| base["parts"][id].is_null());
        (1..=512).map(|i| format!("{prefix}{i}")).find(free).unwrap_or_default()
    }
    pub(super) fn add(&mut self, g: &mut Value, kind: &str, value: Option<Value>, at: Vec2, angle: u64) {
        let id = self.next_id(g, kind);
        g["version"] = json!(2);
        g["parts"][&id] = json!(kind);
        g["layout"][&id] = position(at - symbol::offset(kind));
        if let Some(value) = value {
            g["properties"][&id] = value;
        }
        if angle != 0 && kind != "Junction" {
            g["rotations"][&id] = json!(angle);
        }
        self.select(Selection::from([id]));
    }
    /// A free place for a new part.
    pub(super) fn slot(&self, kind: &str, value: Option<&Value>) -> Vec2 {
        let mut center = Vec2::ZERO;
        let offset = symbol::offset(kind);
        for i in 0..144 {
            center = snap(
                vec2((300 + i % 2 * 240 + i / 6 % 4 * 480) as f32, (24 + i % 6 / 2 * 112 + i / 24 * 336) as f32)
                    + offset,
                self.free,
            );
            let corner = (center - offset).to_pos2();
            let mut slot = Rect::from_min_size(corner, vec2(146., 78.)).expand2(vec2(32., 28.));
            if let Some(bounds) = symbol::display_bounds(kind, value) {
                slot = slot.union(bounds.translate(center).expand(28.));
            }
            if self.diagram.parts.values().all(|p| !p.body().intersects(slot))
                && self.diagram.marks.values().all(|mark| !mark.area.intersects(slot))
            {
                break;
            }
        }
        center
    }
    /// The selected parts without the board, with the wires between them.
    pub(super) fn copied(&self, g: &Value) -> Clipboard {
        let mut parts = BTreeMap::new();
        for id in self.selected.iter().filter(|id| *id != "uno") {
            let part = &self.diagram.parts[id];
            parts.insert(
                id.clone(),
                CopiedPart {
                    kind: self.info["components"][id]["kind"].as_str().unwrap_or_default().into(),
                    origin: origin(g, id),
                    mid: part.mid.to_vec2(),
                    label: g["parts"][id].clone(),
                    property: g["properties"][id].clone(),
                    control: g["controls"][id].clone(),
                    rotation: g["rotations"][id].clone(),
                },
            );
        }
        let internal = |pin: &String| pin.split_once('.').is_some_and(|(id, _)| parts.contains_key(id));
        let wires = self.diagram.wires.iter().filter(|w| w.iter().all(internal)).cloned().collect();
        let supplies = self.diagram.supplied.iter().filter(|(pin, _)| internal(pin));
        let supplies = supplies.map(|(pin, rail)| (pin.clone(), *rail)).collect();
        Clipboard { parts, wires, supplies }
    }
    pub(super) fn paste_at(&mut self, g: &mut Value, at: Option<Pos2>) {
        if let Some(copy) = self.copy.clone() {
            self.edit(g, |canvas, next| canvas.paste(next, &copy, at));
        }
    }
    /// Whether a pin belongs to a selected part. The board does not count.
    pub(super) fn on_selected(&self, pin: &str) -> bool {
        pin.split_once('.').is_some_and(|(id, _)| id != "uno" && self.selected.contains(id))
    }
    pub(super) fn paste(&mut self, g: &mut Value, copy: &Clipboard, at: Option<Pos2>) {
        let Some(first) = copy.parts.values().next() else { return };
        let anchor = first.mid;
        let shift = snap(at.map_or(anchor, |p| p.to_vec2()), self.free) - anchor;
        let shift = apart::inside(copy.parts.values().map(|part| part.origin), shift);
        let mut names = BTreeMap::new();
        g["version"] = json!(2);
        for (id, part) in &copy.parts {
            let name = self.next_id(g, &part.kind);
            g["parts"][&name] = part.label.clone();
            for (key, value) in
                [("properties", &part.property), ("controls", &part.control), ("rotations", &part.rotation)]
            {
                if !value.is_null() {
                    g[key][&name] = value.clone();
                }
            }
            g["layout"][&name] = position(part.origin + shift);
            names.insert(id.as_str(), name);
        }
        let map = |s: &str| {
            let (id, pin) = s.split_once('.')?;
            Some(format!("{}.{pin}", names.get(id)?))
        };
        for pair in &copy.wires {
            if let (Some(a), Some(b)) = (map(&pair[0]), map(&pair[1])) {
                wire(g, &a, &b)
            }
        }
        let supplies: Vec<_> = copy.supplies.iter().filter_map(|(pin, rail)| Some((map(pin)?, *rail))).collect();
        self.paste_supplies(g, &supplies);
        self.select(names.into_values().collect());
        self.reveal = true;
    }
    pub(super) fn turn(&self, g: &mut Value, quarters: u64) {
        for id in &self.selected {
            if g["parts"][id] == "Junction" {
                continue;
            }
            g["version"] = json!(2);
            let deg = (g["rotations"][id].as_u64().unwrap_or_default() + 90 * quarters) % 360;
            if deg != 0 {
                g["rotations"][id] = json!(deg)
            } else if let Some(map) = g.get_mut("rotations").and_then(Value::as_object_mut) {
                map.remove(id);
            }
        }
    }
    pub fn enabled(&self, c: Command) -> bool {
        match c {
            Command::Undo => !self.undo.is_empty(),
            Command::Redo => !self.redo.is_empty(),
            Command::Copy | Command::Cut | Command::Delete | Command::Duplicate => {
                self.selected.iter().any(|id| id != "uno")
            }
            Command::Rotate => self.selected.iter().any(|id| self.info["components"][id]["kind"] != "Junction"),
            Command::Paste => self.copy.is_some(),
            Command::SelectAll => true,
            Command::Unwire => self
                .diagram
                .wires
                .iter()
                .flatten()
                .chain(self.diagram.supplied.keys())
                .any(|pin| self.on_selected(pin)),
            Command::Tidy => self.diagram.parts.len() > 1 && self.tidying.is_none(),
        }
    }
    pub(super) fn execute(&mut self, g: &mut Value, c: Command) {
        if !self.enabled(c) {
            return;
        }
        if matches!(c, Command::Copy | Command::Cut) {
            self.copy = Some(self.copied(g));
        }
        match c {
            Command::Copy => (),
            Command::SelectAll => self.select(self.diagram.parts.keys().cloned().collect()),
            Command::Undo => {
                if let Some(old) = self.undo.pop_back() {
                    let current = Step { graph: g.clone(), open: self.open() };
                    match self.apply(g, &old.graph, false) {
                        Ok(()) => {
                            self.set_open(old.open);
                            self.redo.push(current);
                            self.keep_whole = self.whole;
                        }
                        Err(e) => {
                            self.undo.push_back(old);
                            self.error = e.to_string();
                        }
                    }
                }
            }
            Command::Redo => {
                if let Some(next) = self.redo.pop() {
                    let current = Step { graph: g.clone(), open: self.open() };
                    match self.apply(g, &next.graph, false) {
                        Ok(()) => {
                            self.set_open(next.open);
                            self.undo.push_back(current);
                            self.keep_whole = self.whole;
                        }
                        Err(e) => {
                            self.redo.push(next);
                            self.error = e.to_string();
                        }
                    }
                }
            }
            Command::Tidy => match neat::Tidying::start(g) {
                Ok(tidying) => {
                    self.error.clear();
                    self.pending = None;
                    self.tidying = Some(tidying);
                }
                Err(e) => self.error = e.to_string(),
            },
            Command::Rotate => self.edit(g, |canvas, next| canvas.turn(next, 1)),
            Command::Paste => self.paste_at(g, None),
            Command::Duplicate => {
                let copy = self.copied(g);
                self.edit(g, |canvas, next| canvas.paste(next, &copy, None));
            }
            Command::Unwire => self.edit(g, |canvas, next| {
                if let Some(wires) = next["wires"].as_array_mut() {
                    let cut = |end: &Value| end.as_str().is_some_and(|pin| canvas.on_selected(pin));
                    wires.retain(|pair| !cut(&pair[0]) && !cut(&pair[1]));
                }
                canvas.keep_supplies(next, |pin| canvas.on_selected(pin));
            }),
            Command::Cut | Command::Delete => self.edit(g, |canvas, next| {
                next["version"] = json!(2);
                for id in canvas.selected.iter().filter(|id| *id != "uno") {
                    remove(next, id, None)
                }
                canvas.keep_supplies(next, |_| false);
            }),
        }
    }
    /// Shows the tidy circuit when it is ready.
    pub(super) fn tidied(&mut self, g: &mut Value) {
        if self.gesture.is_some() || self.inline.is_some() || self.asks() {
            return;
        }
        let Some(result) = self.tidying.as_ref().and_then(neat::Tidying::take) else { return };
        let same = self.tidying.take().is_some_and(|tidying| tidying.graph == *g);
        match result {
            Ok(Some(next)) if same => {
                self.commit(g, next);
                // The parts can be anywhere, so the view shows all of them.
                self.zoom = 0.;
            }
            Ok(None) if same => self.error = "This circuit is tidy already.".into(),
            Err(e) => self.error = e.into(),
            _ => {}
        }
    }
    pub(super) fn edit(&mut self, g: &mut Value, change: impl FnOnce(&mut Self, &mut Value)) {
        let mut next = g.clone();
        change(self, &mut next);
        self.commit(g, next);
    }
    /// Another size of the selected LED matrices, or another order of their modules.
    pub(super) fn change_grids(&mut self, g: &mut Value, change: impl Fn(&Grid) -> Grid) {
        let mut last = None;
        self.edit(g, |canvas, next| {
            for id in &canvas.selected {
                if let Some(old) = value::grid(Some(&canvas.info["components"][id]["value"])) {
                    let new = json!({"grid":change(&old)});
                    next["version"] = json!(2);
                    next["properties"][id] = new.clone();
                    last = Some(new);
                }
            }
        });
        if let Some(last) = last.filter(|_| self.error.is_empty()) {
            self.shelf.remember(symbol::MATRIX, last);
        }
    }
    /// What was chosen or typed for the selected parts. Another size of an LED matrix keeps the order of
    /// regular rows.
    pub(super) fn change_field(&mut self, g: &mut Value, kind: &str, s: &str) {
        // A map has no x in it. It is what it says, also if its rows are regular.
        let size = s.contains(['x', 'X', '×']).then(|| s.parse::<Grid>().ok()?.rows()).flatten();
        match size {
            Some(new) if kind == symbol::MATRIX && !(new.snake || new.top) => self.change_grids(g, |old| {
                old.rows().map_or(new, |old| Rows { rows: new.rows, columns: new.columns, ..old }).into()
            }),
            _ => self.change_value(g, kind, s),
        }
    }
    pub(super) fn change_value(&mut self, g: &mut Value, kind: &str, s: &str) {
        let Some(prop) = property(kind) else { return };
        let v = match prop.read(s) {
            Ok(v) => v,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        self.edit(g, |canvas, next| {
            for id in &canvas.selected {
                next["version"] = json!(2);
                next["parts"][id] = json!(kind);
                next["properties"][id] = v.clone();
            }
        });
        if self.error.is_empty() {
            self.shelf.remember(kind, v);
        }
    }
    pub(super) fn change_start(&mut self, g: &mut Value, change: impl Fn(Start) -> Start) {
        self.edit(g, |canvas, next| {
            for id in &canvas.selected {
                if let Some(start) = control::start(&canvas.info["components"][id]) {
                    next["version"] = json!(2);
                    next["controls"][id] = json!(change(start));
                }
            }
        });
    }
    pub(super) fn rename(&mut self, g: &mut Value, id: &str, name: &str) {
        if name == id {
            return;
        }
        if name.is_empty()
            || name.len() > embedded_lab::desktop::MAX_PART_ID
            || !name.bytes().all(|b| b.is_ascii_alphanumeric())
            || g["parts"].get(name).is_some()
            || self.base().is_some_and(|base| base["parts"].get(name).is_some())
            || id == "uno"
        {
            self.error = format!(
                "Use a unique name with 1–{} ASCII letters or digits.",
                embedded_lab::desktop::MAX_PART_ID
            );
            return;
        }
        let base = self.base().cloned();
        self.edit(g, |_, next| {
            next["version"] = json!(2);
            remove(next, id, Some(name));
        });
        if g["parts"].get(name).is_some() {
            self.follow_name(base, id, name);
            self.select(Selection::from([name.into()]));
        }
    }
}
