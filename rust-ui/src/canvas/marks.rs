//! What assistants changed in the wiring, drawn over the circuit until the user keeps or undoes it. The
//! circuit stays as editable as any other.
use super::{
    effect::Effect,
    review::{ADDED, CHANGED, Overlay, compare},
    *,
};
use crate::shell::changes::{Button, bar};

pub(super) struct Marks {
    /// The wiring before the first change that is still open.
    before: Canvas,
    old: Overlay,
    new: Overlay,
    /// What the assistants touched. Edits of the user get no marks.
    parts: Selection,
    wires: BTreeSet<[String; 2]>,
    supplies: BTreeSet<String>,
    /// Every place in the wiring that assistants changed, with what was there before they did.
    replaced: BTreeMap<Place, Value>,
    effect: Effect,
    /// The wiring that the effect is about.
    calculated: Value,
}

/// A field of the wiring, and the part or wire in it.
type Place = (String, String);

/// What the wiring says at each place. Parts and wires are places of their own.
fn places(graph: &Value) -> BTreeMap<Place, Value> {
    let mut places = BTreeMap::new();
    for (field, value) in graph.as_object().into_iter().flatten() {
        match value {
            // Automatic places of board pins belong together.
            Value::Object(parts) if field != "board_slots" => {
                places.extend(parts.iter().map(|(id, part)| ((field.clone(), id.clone()), part.clone())));
            }
            Value::Array(wires) if field == "wires" => {
                places.extend(wires.iter().map(|wire| ((field.clone(), wire.to_string()), wire.clone())));
            }
            _ => drop(places.insert((field.clone(), String::new()), value.clone())),
        }
    }
    places
}

/// The wiring with the places in `replaced` as they were. Null is for what was not there.
fn restored(now: &Value, replaced: &BTreeMap<Place, Value>) -> Value {
    let mut places = places(now);
    places.extend(replaced.iter().map(|(place, value)| (place.clone(), value.clone())));
    places.retain(|_, value| !value.is_null());
    let known = |id: &str| places.contains_key(&("parts".to_owned(), id.to_owned()));
    let mut graph = json!({"wires":[]});
    for ((field, id), value) in &places {
        if field == "wires" {
            // The user may have wired a part that goes away again.
            let ends = value.as_array().into_iter().flatten().filter_map(Value::as_str);
            if ends.filter_map(|pin| pin.split_once('.')).all(|(id, _)| known(id))
                && let Some(wires) = graph["wires"].as_array_mut()
            {
                wires.push(value.clone());
            }
        } else if id.is_empty() {
            graph[field] = value.clone();
        } else if known(id) {
            graph[field][id] = value.clone();
        }
    }
    graph
}

impl Marks {
    /// The differences between the wiring before and now, as far as assistants made them.
    fn update(&mut self, now: &Canvas) {
        let (mut old, mut new) = compare(&self.before, now);
        for (layer, side) in [(&mut old, &self.before), (&mut new, now)] {
            layer.parts.retain(|id, _| self.parts.contains(id));
            layer.wires.retain(|index| self.wires.contains(&side.diagram.wires[*index]));
            layer.supplies.retain(|pin| self.supplies.contains(pin));
        }
        new.working = true;
        (self.old, self.new) = (old, new);
        let graph = &now.info["graph"];
        if !circuit::same_circuit(graph, &self.calculated) {
            self.calculated = graph.clone();
            self.effect = Effect::default();
        }
    }

    fn is_empty(&self) -> bool {
        [&self.old, &self.new]
            .iter()
            .all(|layer| layer.parts.is_empty() && layer.wires.is_empty() && layer.supplies.is_empty())
    }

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
            .unwrap_or_else(|| "Wires changed".into())
    }
}

impl Canvas {
    /// Whether the wiring has changes of assistants that the user did not keep or undo yet.
    pub fn marked(&self) -> bool {
        self.marks.is_some()
    }

    /// Takes over wiring that the user did not draw, as a step that can be undone.
    pub fn take_over(&mut self, g: &mut Value, next: &Value) -> Result<()> {
        let previous = g.clone();
        self.apply(g, next, false)?;
        self.foreign = true;
        self.mixed = true;
        self.keep_whole = self.whole;
        self.remember(previous, g);
        Ok(())
    }

    /// Marks what is different since `graph`. Changes that are still open stay open.
    pub fn mark(&mut self, graph: &Value) -> Result<()> {
        let before = Self::load(graph)?;
        let (old, new) = compare(&before, self);
        let mut marks = self.marks.take().unwrap_or_else(|| {
            Box::new(Marks {
                before: Self::load(&before.info["graph"]).unwrap_or_default(),
                old: Overlay::default(),
                new: Overlay::default(),
                parts: Selection::new(),
                wires: BTreeSet::new(),
                supplies: BTreeSet::new(),
                replaced: BTreeMap::new(),
                effect: Effect::default(),
                calculated: Value::Null,
            })
        });
        for (layer, side) in [(old, &before), (new, &*self)] {
            marks.parts.extend(layer.parts.into_keys());
            marks.wires.extend(layer.wires.iter().map(|index| side.diagram.wires[*index].clone()));
            marks.supplies.extend(layer.supplies);
        }
        let (was, is) = (places(graph), places(&self.info["graph"]));
        for place in was.keys().chain(is.keys()).filter(|place| was.get(*place) != is.get(*place)) {
            // Another change of the same place still goes back to what the user had.
            marks.replaced.entry(place.clone()).or_insert_with(|| was.get(place).cloned().unwrap_or_default());
        }
        self.marks = Some(marks);
        self.refresh_marks();
        Ok(())
    }

    /// After every edit, because it can take back what was changed.
    pub(super) fn refresh_marks(&mut self) {
        if let Some(mut marks) = self.marks.take() {
            marks.update(self);
            self.marks = Some(marks).filter(|marks| !marks.is_empty());
        }
    }

    /// Says what changed, above the circuit. Returns the room that is left.
    pub(super) fn marks_bar(&mut self, ui: &mut Ui, g: &mut Value, area: Rect, locked: bool) -> Rect {
        let Some(marks) = &mut self.marks else { return area };
        marks.effect.poll(ui.ctx(), &marks.before.info["graph"], &marks.calculated);
        let mut label = marks.summary();
        if !self.elsewhere.is_empty() {
            label += &format!(" · {}", self.elsewhere);
        }
        let mut buttons = vec![
            Button { label: "Keep all", tip: "Accept all changes in the wiring", enabled: !locked },
            Button {
                label: "Undo all",
                tip: "Take the changes back. What you changed elsewhere stays.",
                enabled: !locked,
            },
        ];
        if !self.elsewhere.is_empty() {
            buttons.push(Button { label: "Next", tip: "Go to the changes in the code", enabled: true });
        }
        let (rest, pressed) = bar(ui, area, &label, marks.effect.warning(), &buttons);
        match pressed {
            Some("Keep all") => self.marks = None,
            Some("Undo all") => {
                let before = restored(g, &marks.replaced);
                match self.take_over(g, &before) {
                    Ok(()) => self.marks = None,
                    Err(e) => self.error = e.to_string(),
                }
            }
            Some(_) => self.next_change = true,
            None => {}
        }
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circuit() -> (Canvas, Value) {
        let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","r":"Resistor","s":"Resistor","l":"LED"},
            "layout":{"uno":[0,0],"r":[400,100],"s":[400,300],"l":[600,100]},
            "properties":{"r":{"ohms":330},"s":{"ohms":330},"l":{"color":"red"}},
            "wires":[["l.A","r.2"],["l.K","uno.GND"],["r.1","uno.D13"],["s.1","uno.D2"],["s.2","uno.GND"]]});
        let canvas = Canvas::load(&graph).unwrap();
        let graph = canvas.info["graph"].clone();
        (canvas, graph)
    }

    /// What an assistant does.
    fn changed(canvas: &mut Canvas, g: &mut Value, change: impl FnOnce(&mut Value)) {
        let (before, mut next) = (g.clone(), g.clone());
        change(&mut next);
        canvas.take_over(g, &next).unwrap();
        canvas.mark(&before).unwrap();
    }

    fn undo_all(canvas: &Canvas, g: &Value) -> Value {
        let graph = restored(g, &canvas.marks.as_ref().unwrap().replaced);
        Canvas::load(&graph).unwrap().info["graph"].clone()
    }

    fn wires(g: &mut Value) -> &mut Vec<Value> {
        g["wires"].as_array_mut().unwrap()
    }

    #[test]
    fn undo_all_gives_back_exactly_what_was_there() {
        let (mut canvas, mut g) = circuit();
        let base = g.clone();
        changed(&mut canvas, &mut g, |next| {
            remove(next, "s", None);
            next["properties"]["r"]["ohms"] = json!(470);
            next["parts"]["d"] = json!("LED");
            next["layout"]["d"] = json!([600, 300]);
            next["rotations"] = json!({"l":90});
            // The same supply by another way shows as no change, but the part in it goes away again.
            wires(next).retain(|wire| *wire != json!(["l.K", "uno.GND"]));
            wires(next).extend([json!(["d.K", "l.K"]), json!(["d.K", "uno.GND"]), json!(["d.A", "uno.D5"])]);
        });
        changed(&mut canvas, &mut g, |next| next["properties"]["r"]["ohms"] = json!(1000));
        assert_ne!(g, base);
        assert_eq!(undo_all(&canvas, &g), base);
    }

    #[test]
    fn undo_all_keeps_what_the_user_changed() {
        let (mut canvas, mut g) = circuit();
        changed(&mut canvas, &mut g, |next| {
            next["parts"]["d"] = json!("LED");
            next["layout"]["d"] = json!([600, 300]);
            wires(next).extend([json!(["d.K", "uno.GND"]), json!(["d.A", "uno.D5"])]);
        });
        canvas.edit(&mut g, |_, next| {
            next["properties"]["r"]["ohms"] = json!(12000);
            next["parts"]["mine"] = json!("Resistor");
            next["layout"]["mine"] = json!([800, 300]);
            next["properties"]["mine"] = json!({"ohms":220});
            wires(next).extend([json!(["d.A", "mine.1"]), json!(["mine.2", "uno.D6"])]);
        });
        assert_eq!(canvas.error, "");
        // No marks for the user's own edits, but on the new LED and the board they stay.
        let marked = canvas.marks.as_ref().unwrap();
        assert_eq!(marked.new.parts.keys().collect::<Vec<_>>(), ["d", "uno"]);
        changed(&mut canvas, &mut g, |next| next["properties"]["r"]["ohms"] = json!(1000));
        let back = undo_all(&canvas, &g);
        assert_eq!(back["properties"]["r"]["ohms"], 12000, "what the user had set");
        assert!(back["parts"].get("d").is_none() && back["properties"]["mine"]["ohms"] == 220);
        let wires = back["wires"].as_array().unwrap();
        assert!(
            wires.contains(&json!(["mine.2", "uno.D6"])) && !wires.iter().any(|w| w.to_string().contains("d."))
        );
    }

    #[test]
    fn marks_go_away_with_the_last_difference() {
        let (mut canvas, mut g) = circuit();
        changed(&mut canvas, &mut g, |next| wires(next).retain(|wire| *wire != json!(["s.1", "uno.D2"])));
        assert!(canvas.marked() && !canvas.marks.as_ref().unwrap().summary().is_empty());
        canvas.edit(&mut g, |_, next| wires(next).push(json!(["s.1", "uno.D2"])));
        assert!(!canvas.marked());
    }
}
