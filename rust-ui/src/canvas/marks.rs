//! What assistants changed in the wiring, drawn over the circuit until the user keeps or undoes it. The
//! circuit stays as editable as any other.
use super::{
    effect::Effect,
    review::{ADDED, CHANGED, Overlay, compare},
    *,
};
use crate::shell::changes::{Button, KEEP, bar, decisions};

pub(super) struct Marks {
    /// The circuit without the changes that are still open. Edits of the user go into both, so what is
    /// different comes from assistants.
    before: Canvas,
    old: Overlay,
    new: Overlay,
    /// The user edited the circuit since, so what comes back may not have its place any more.
    edited: bool,
}

/// The circuit without the open changes, and whether the user edited it since.
pub(super) type Open = (Value, bool);

/// A field of the wiring, and the part, pin or wire in it.
type Place = (String, String);

/// What the wiring says at each place.
fn places(graph: &Value) -> BTreeMap<Place, &Value> {
    let mut places = BTreeMap::new();
    for (field, value) in graph.as_object().into_iter().flatten() {
        match value {
            Value::Object(items) => {
                places.extend(items.iter().map(|(id, item)| ((field.clone(), id.clone()), item)));
            }
            Value::Array(wires) if field == "wires" => {
                places.extend(wires.iter().map(|wire| ((field.clone(), wire.to_string()), wire)));
            }
            _ => drop(places.insert((field.clone(), String::new()), value)),
        }
    }
    places
}

/// Whether two circuits look and work the same. Where the board shows its pins does not count.
fn same(a: &Value, b: &Value) -> bool {
    let [a, b] = [a, b].map(|graph| {
        let mut places = places(graph);
        places.retain(|(field, _), _| field != "board_slots" && field != "version");
        places
    });
    a == b
}

fn ends(wire: &Value) -> impl Iterator<Item = (&str, &str)> {
    let pins = wire.as_array().into_iter().flatten().filter_map(Value::as_str);
    pins.filter_map(|pin| pin.split_once('.').map(|(id, _)| (id, pin)))
}

/// `base` with what the user changed from `was` to `is`.
fn followed(base: &Value, was: &Value, is: &Value) -> Value {
    let [mut next, was, is] = [base, was, is].map(places);
    let part = |id: &str| ("parts".to_owned(), id.to_owned());
    // A new part that has the name of one that an assistant removed takes its place.
    let taken: Vec<_> = is
        .keys()
        .filter(|place| place.0 == "parts" && !was.contains_key(*place) && next.contains_key(*place))
        .map(|(_, id)| id.clone())
        .collect();
    next.retain(|(field, id), value| match field.as_str() {
        "wires" => ends(value).all(|(id, _)| !taken.iter().any(|taken| taken == id)),
        _ => !taken.contains(id),
    });
    // The user took out a wire of an assistant, so where its pin goes is no longer up to the assistant.
    let unwired: BTreeSet<_> = was
        .iter()
        .filter(|(place, _)| place.0 == "wires" && !is.contains_key(*place) && !next.contains_key(*place))
        .flat_map(|(_, wire)| ends(wire))
        .filter(|(id, _)| *id != "uno")
        .map(|(_, pin)| pin)
        .collect();
    next.retain(|place, wire| {
        place.0 != "wires" || was.contains_key(place) || !ends(wire).any(|(_, pin)| unwired.contains(pin))
    });
    for place in was.keys().chain(is.keys()).filter(|place| was.get(*place) != is.get(*place)) {
        match is.get(place) {
            Some(value) => next.insert(place.clone(), value),
            None => next.remove(place),
        };
    }
    let mut graph = json!({"wires":[]});
    for ((field, id), value) in &next {
        let known = match field.as_str() {
            // The user may have wired or moved a part that is not there without the assistant.
            "wires" => ends(value).all(|(id, _)| next.contains_key(&part(id))),
            "layout" | "properties" | "controls" | "rotations" => next.contains_key(&part(id)),
            _ => true,
        };
        if !known {
            continue;
        }
        if field == "wires" {
            graph["wires"].as_array_mut().into_iter().for_each(|wires| wires.push((*value).clone()));
        } else if id.is_empty() {
            graph[field] = (*value).clone();
        } else {
            graph[field][id] = (*value).clone();
        }
    }
    graph
}

/// The circuit without the open changes. If an edit of the user does not fit to what was there, the edit wins.
fn load(mut base: Value, now: &Value) -> Result<Canvas> {
    if let Ok(canvas) = Canvas::load(&base) {
        return Ok(canvas);
    }
    base.as_object_mut().map(|graph| graph.remove("board_slots"));
    if let Ok(canvas) = Canvas::load(&base) {
        return Ok(canvas);
    }
    let kept = places(now);
    if let Some(wires) = base["wires"].as_array_mut() {
        wires.retain(|wire| kept.contains_key(&("wires".to_owned(), wire.to_string())));
    }
    Canvas::load(&base)
}

impl Marks {
    /// The wiring that is gone, below the one that is there. Returns what to draw over that.
    pub fn show(&mut self, ui: &Ui, p: &Painter, view: paint::View, now: &Canvas) -> Option<&Overlay> {
        // While parts move, the wires can be others for a moment.
        let moving = now.preview.as_ref().is_some_and(|shown| shown.diagram.wires != now.diagram.wires);
        if moving {
            return None;
        }
        if !self.old.parts.is_empty() || !self.old.wires.is_empty() || !self.old.supplies.is_empty() {
            if self.before.routes.advance(&self.before.diagram) {
                request_animation_frame(ui.ctx());
            }
            self.before.render(p, view, None, None, Some(&self.old));
        }
        Some(&self.new)
    }

    fn summary(&self) -> String {
        let added = self.new.parts.values().filter(|color| **color == ADDED).count();
        let changed = self.new.parts.values().filter(|color| **color == CHANGED).count();
        [(added, "added"), (changed, "changed"), (self.old.parts.len(), "removed")]
            .iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, what)| format!("{count} {what}"))
            .reduce(|line, more| format!("{line} · {more}"))
            // Another way to the same supply looks the same.
            .unwrap_or_else(|| "Wires changed".into())
    }
}

impl Canvas {
    /// Whether the wiring has changes of assistants that the user did not keep or undo yet.
    pub fn marked(&self) -> bool {
        self.marks.is_some()
    }

    /// For another project.
    pub fn forget_marks(&mut self) {
        self.marks = None;
    }

    /// The circuit without the changes that are still open.
    pub(super) fn base(&self) -> Option<&Value> {
        self.marks.as_ref().map(|marks| &marks.before.info["graph"])
    }

    pub(super) fn open(&self) -> Option<Open> {
        self.marks.as_ref().map(|marks| (marks.before.info["graph"].clone(), marks.edited))
    }

    /// Marks what is different from there, if anything is.
    pub(super) fn set_open(&mut self, open: Option<Open>) {
        self.unchecked = true;
        let now = &self.info["graph"];
        let (base, edited) = open.map_or((None, false), |(base, edited)| (Some(base), edited));
        let base = base.filter(|base| !same(base, now)).and_then(|base| load(base, now).ok());
        self.marks = base.filter(|before| !same(&before.info["graph"], now)).map(|before| {
            let (old, mut new) = compare(&before, self);
            new.working = true;
            Box::new(Marks { before, old, new, edited })
        });
    }

    /// The user changed the circuit from `was` to what it is now.
    pub(super) fn follow(&mut self, was: &Value) {
        if let Some(base) = self.base().map(|base| followed(base, was, &self.info["graph"])) {
            self.set_open(Some((base, true)));
        }
    }

    /// The user gave a part another name.
    pub(super) fn follow_name(&mut self, base: Option<Value>, id: &str, name: &str) {
        if let Some(mut base) = base {
            remove(&mut base, id, Some(name));
            self.set_open(Some((base, true)));
        }
    }

    /// Takes over wiring that the user did not draw, as a step that can be undone. With `mark`, the user
    /// sees what is different. Changes that are still open stay open.
    pub fn take_over(&mut self, g: &mut Value, next: &Value, mark: bool) -> Result<()> {
        let step = Step { graph: g.clone(), open: self.open() };
        let open = step.open.clone().or_else(|| mark.then(|| (self.info["graph"].clone(), false)));
        self.apply(g, next, false)?;
        self.keep_whole = self.whole;
        self.remember(step, g);
        self.set_open(open);
        Ok(())
    }

    /// Keeps or undoes every change that is still marked.
    pub fn decide(&mut self, g: &mut Value, keep: bool) -> Result<()> {
        let Some(marks) = &self.marks else { return Ok(()) };
        if keep {
            self.marks = None;
            self.undo.iter_mut().chain(&mut self.redo).for_each(|step| step.open = None);
            return Ok(());
        }
        let (mut before, edited) = (marks.before.info["graph"].clone(), marks.edited);
        if edited {
            // Something else may be in that place by now. Without room, parts are on each other.
            self.select(Selection::new());
            let _ = self.keep_apart(g, &mut before);
        }
        self.take_over(g, &before, false)?;
        self.marks = None;
        Ok(())
    }

    /// Says what changed, above the circuit. Returns the room that is left.
    pub(super) fn marks_bar(&mut self, ui: &mut Ui, area: Rect, locked: bool) -> Rect {
        let mut label = match &self.marks {
            Some(marks) => {
                // One calculation at a time, because large circuits take a while.
                if self.unchecked && !matches!(self.effect, Effect::Running(_)) {
                    (self.unchecked, self.effect) = (false, Effect::default());
                }
                self.effect.poll(ui.ctx(), &marks.before.info["graph"], &self.info["graph"]);
                marks.summary()
            }
            None if self.elsewhere.is_empty() => return area,
            None => "Changes to review".into(),
        };
        let warning = self.effect.warning().filter(|_| self.marked() && !self.unchecked);
        if !self.elsewhere.is_empty() {
            label += &format!(" · {}", self.elsewhere);
        }
        let mut buttons = decisions(!locked).to_vec();
        if !self.elsewhere.is_empty() {
            buttons.push(Button { label: "Next", tip: "Go to the changes in the code", enabled: true });
        }
        let (rest, pressed) = bar(ui, area, &label, warning, &buttons);
        match pressed {
            Some("Next") => self.next_change = true,
            Some(decision) => self.decided = Some(decision == KEEP),
            None => {}
        }
        rest
    }
}

#[cfg(test)]
mod tests;
