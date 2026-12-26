//! Read-only, independently routed snapshots with a shared camera.
use super::{effect::Effect, *};

pub(super) const ADDED: Color32 = rgb(0x56e09e);
pub(super) const CHANGED: Color32 = rgb(0x68b4ff);
pub(super) const REMOVED: Color32 = rgb(0xff8e97);

#[derive(Default)]
pub(super) struct Overlay {
    pub removed: bool,
    pub wires: BTreeSet<usize>,
    /// Pins that are on another supply than on the other side.
    pub supplies: BTreeSet<String>,
    pub parts: BTreeMap<String, Color32>,
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Before,
    Changes,
    After,
    Diff,
}

pub struct Review {
    before: Canvas,
    after: Canvas,
    old: Overlay,
    new: Overlay,
    mode: Mode,
    zoom: f32,
    pan: Vec2,
    sketch: bool,
    pub diff: String,
    read_only: Option<&'static str>,
    effect: Effect,
}

// describe sorts both endpoints and the wire list. Paths and wire indices can change
// between snapshots even when the connection is identical.
fn connections(side: &Canvas, other: &Canvas, touched: &mut Selection) -> Overlay {
    let mut layer = Overlay::default();
    let mut touch = |pin: &str| touched.extend(pin.split_once('.').map(|(id, _)| id.to_owned()));
    let (side, rails) = (&side.diagram, supply::rails(&other.info));
    let kept = |pin: &String| {
        side.supplied.get(pin).is_some_and(|rail| rails.get(pin).is_some_and(|rails| rails.contains(rail)))
    };
    for (i, pair) in side.wires.iter().enumerate() {
        // Another way to the same supply looks the same and changes nothing.
        let moved = side.hidden.contains(&i) && pair.iter().all(kept);
        if !moved && other.diagram.wires.binary_search(pair).is_err() {
            layer.wires.insert(i);
            pair.iter().filter(|pin| !kept(pin)).for_each(|pin| touch(pin));
        }
    }
    for pin in side.supplied.keys().filter(|pin| !kept(pin)) {
        layer.supplies.insert(pin.clone());
        touch(pin);
    }
    layer
}

impl Review {
    pub fn new(base: &crate::Project, next: &crate::Project, diff: String) -> Result<Self> {
        let before = base.graph.as_ref().map(Canvas::load).transpose()?.unwrap_or_default();
        let after = Canvas::load(next.graph.as_ref().ok_or("Missing proposed circuit")?)?;
        let mut touched = Selection::new();
        let mut old = Overlay { removed: true, ..connections(&before, &after, &mut touched) };
        let mut new = connections(&after, &before, &mut touched);
        for id in before.diagram.parts.keys() {
            if !after.diagram.parts.contains_key(id) {
                old.parts.insert(id.clone(), REMOVED);
            }
        }
        for (id, part) in &after.diagram.parts {
            let color = match before.diagram.parts.get(id) {
                None => ADDED,
                Some(prev)
                    // Automatic terminal reflow is a consequence of edits to other parts.
                    if prev.mid != part.mid
                        || prev.angle != part.angle
                        || prev.pins.iter().map(|p| &p.0).ne(part.pins.iter().map(|p| &p.0))
                        || before.info["components"][id] != after.info["components"][id]
                        || touched.contains(id) =>
                {
                    CHANGED
                }
                _ => continue,
            };
            new.parts.insert(id.clone(), color);
        }
        Ok(Self {
            before,
            after,
            old,
            new,
            mode: Mode::Changes,
            zoom: 1.,
            pan: Vec2::ZERO,
            sketch: base.files != next.files,
            diff,
            read_only: None,
            effect: Effect::default(),
        })
    }

    pub fn applied(mut self) -> Box<Self> {
        self.mode = Mode::Changes;
        self.zoom = 1.;
        self.pan = Vec2::ZERO;
        self.read_only = Some("Applied · Read only");
        Box::new(self)
    }

    pub fn preview(self) -> Box<Self> {
        let mut preview = self.applied();
        preview.read_only = Some("Preview · sample changes");
        preview
    }

    fn description(&self, id: &str) -> String {
        let a = &self.before.info["components"][id];
        let b = &self.after.info["components"][id];
        fn kind(v: &Value) -> &str {
            v["kind"].as_str().unwrap_or_default()
        }
        let value = |v: &Value| property(kind(v)).map(|q| q.display(v)).unwrap_or_default();
        let start = |v: &Value| control::start(v).map(|start| start.text(kind(v))).unwrap_or_else(|| "—".into());
        let mut details = vec![];
        let mut name = kind(if b.is_null() { a } else { b }).to_owned();
        if let (Some(prev), Some(next)) = (self.before.diagram.parts.get(id), self.after.diagram.parts.get(id)) {
            if kind(a) != kind(b) {
                name = format!("{} → {name}", kind(a));
            }
            let (old, new) = (value(a), value(b));
            if old != new {
                details.push(format!(
                    "{} → {}",
                    if old.is_empty() { "—" } else { &old },
                    if new.is_empty() { "—" } else { &new }
                ));
            } else if a["value"] != b["value"] {
                details.push("modules rearranged".into());
            }
            let (old, new) = (start(a), start(b));
            if old != new {
                details.push(format!("starts {} → {}", old, new));
            }
            if prev.angle != next.angle {
                details.push(format!("{}° → {}°", prev.angle, next.angle));
            }
            if self.before.info["graph"]["layout"][id] != self.after.info["graph"]["layout"][id] {
                details.push("moved".into());
            }
            if details.is_empty() && a == b {
                details.push("wiring".into());
            }
        } else {
            let (part, side) = if b.is_null() { (a, &self.before) } else { (b, &self.after) };
            let v = value(part);
            if !v.is_empty() {
                details.push(v);
            }
            if !side.info["graph"]["controls"][id].is_null() {
                details.push(format!("starts {}", start(part)));
            }
        }
        let mut line = format!("{id}  ·  {name}");
        if !details.is_empty() {
            line += &format!("  ·  {}", details.join(", "));
        }
        line
    }

    fn poll(&mut self, ctx: &Context) {
        self.effect.poll(ctx, &self.before.info["graph"], &self.after.info["graph"]);
    }

    pub fn list(&mut self, ui: &mut Ui) {
        self.poll(ui.ctx());
        ScrollArea::vertical().id_salt("proposal").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            self.effect.list(ui);
            ui.add_space(10.);
            for (title, color, layer) in
                [("Added", ADDED, &self.new), ("Changed", CHANGED, &self.new), ("Removed", REMOVED, &self.old)]
            {
                let mut ids = layer.parts.iter().filter(|(_, c)| **c == color).peekable();
                if ids.peek().is_some() {
                    ui.colored_label(color, RichText::new(title).strong());
                    for (id, _) in ids {
                        ui.label(self.description(id));
                    }
                    ui.add_space(10.);
                }
            }
            if !self.old.wires.is_empty() || !self.new.wires.is_empty() {
                ui.strong("Connections");
                for (side, layer, sign, color) in
                    [(&self.before, &self.old, "−", REMOVED), (&self.after, &self.new, "+", ADDED)]
                {
                    for &i in &layer.wires {
                        let [a, b] = &side.diagram.wires[i];
                        ui.colored_label(color, format!("{sign}  {a} ↔ {b}"));
                    }
                }
                ui.add_space(10.);
            }
            if self.after.info["ready"] == true {
                ui.strong("Simulation pin plan");
                ui.colored_label(MUTED, self.after.pin_plan());
            } else if let Some(issue) = self.after.info["issue"].as_str().filter(|issue| !issue.is_empty()) {
                ui.strong("Check wiring");
                ui.colored_label(MUTED, issue);
            }
            if self.sketch {
                ui.add_space(10.);
                ui.strong("Sketch included");
                ui.label(if self.read_only.is_some() {
                    "Source changes were applied too."
                } else {
                    "Accept applies the source changes too."
                });
            }
        });
    }

    fn diagram(&mut self, ui: &mut Ui, bounds: Rect) {
        let mut area = Rect::NOTHING;
        let mut routing = false;
        for side in [&mut self.before, &mut self.after] {
            routing |= side.routes.advance(&side.diagram);
            area = area.union(side.diagram.area(&side.routes));
        }
        let area = area.expand(30.);
        let fit = (bounds.width() / area.width()).min(bounds.height() / area.height()).min(1.4);
        let response = ui.interact(bounds, ui.id().with("comparison"), Sense::drag());
        if response.dragged() {
            self.pan += response.drag_delta();
        }
        if let Some(pos) = response.hover_pos() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll != 0. {
                let next = (self.zoom * 1.12_f32.powf(scroll.signum())).clamp(0.35, (2.5 / fit).min(64.));
                self.pan += (pos - bounds.center() - self.pan) * (1. - next / self.zoom);
                self.zoom = next;
            }
        }
        response.on_hover_cursor(CursorIcon::Grab);
        let z = (fit * self.zoom).min(2.5);
        let view = paint::View { bounds, z, zero: bounds.center() + self.pan - area.center().to_vec2() * z };
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(bounds));
        view.grid(&p);
        match self.mode {
            Mode::Before => {
                self.before.render(&p, view, None, None, None);
            }
            Mode::After => {
                self.after.render(&p, view, None, None, None);
            }
            Mode::Changes => {
                self.before.render(&p, view, None, None, Some(&self.old));
                self.after.render(&p, view, None, None, Some(&self.new));
            }
            Mode::Diff => {}
        }
        if routing {
            let missing = self.before.routes.missing() || self.after.routes.missing();
            view.routing(&p, missing.then_some("Routing…"));
        }
    }

    pub fn show_read_only(&mut self, ui: &mut Ui, rect: Rect, title: &str) -> bool {
        let split = rect.left() + (rect.width() * 0.29).min(350.);
        let mut side = pane(ui, rect.with_max_x(split - 14.), "review-list");
        side.heading(title);
        side.add_space(10.);
        self.list(&mut side);
        let mut board = pane(ui, rect.with_min_x(split), "review-board");
        self.show(&mut board).is_none()
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<bool> {
        self.poll(ui.ctx());
        let r = ui.max_rect();
        let mut x = r.left() + 8.;
        let combined = self.sketch && r.width() > 395.;
        for (mode, name, w) in [
            (Mode::Before, "Before", 66.),
            (Mode::Changes, "Changes", 74.),
            (Mode::After, "After", 58.),
            (Mode::Diff, if combined { "Diff + sketch" } else { "Diff" }, if combined { 122. } else { 50. }),
        ] {
            let rect = Rect::from_min_size(pos2(x, r.top() + 6.), vec2(w, 30.));
            if flat(ui, rect, name, self.mode == mode).clicked() {
                self.mode = mode;
            }
            x += 4. + w;
        }
        let fit = Rect::from_min_size(r.right_top() + vec2(-54., 6.), vec2(46., 30.));
        if self.mode != Mode::Diff
            && flat(ui, fit, "Fit", false)
                .on_hover_text("Fit both versions · Drag to pan · Scroll to zoom")
                .clicked()
        {
            self.pan = Vec2::ZERO;
            self.zoom = 1.;
        }
        let bounds = Rect::from_min_max(r.min + vec2(0., 42.), r.max - vec2(0., 74.));
        if bounds.is_positive() {
            if self.mode == Mode::Diff {
                ui.painter().rect_filled(bounds, 0., PAPER);
                let mut body = pane(ui, bounds.shrink(10.), "review-diff");
                ScrollArea::both().show(&mut body, |ui| {
                    show_diff(ui, &self.diff);
                });
            } else {
                self.diagram(ui, bounds);
            }
        }
        let added = self.new.parts.values().filter(|&&c| c == ADDED).count();
        for (dx, n, label, color) in [
            (-84., added, "added", ADDED),
            (0., self.new.parts.len() - added, "changed", CHANGED),
            (92., self.old.parts.len(), "removed", REMOVED),
        ] {
            text(
                ui.painter(),
                pos2(r.center().x + dx, r.bottom() - 59.),
                Align2::CENTER_CENTER,
                &format!("{n} {label}"),
                13.,
                color,
            );
        }
        let accept = Rect::from_min_size(r.max - vec2(80., 39.), vec2(70., 32.));
        if let Some(label) = self.read_only {
            text(ui.painter(), r.left_bottom() + vec2(10., -23.), Align2::LEFT_CENTER, label, 14., MUTED);
            return flat(ui, accept, "Close", true).clicked().then_some(false);
        }
        let undo = accept.translate(vec2(-74., 0.));
        let at = r.left_bottom() + vec2(10., -23.);
        if let Some((title, details, color)) = self.effect.warning() {
            // Also seen while the list of changes is hidden.
            text(ui.painter(), at, Align2::LEFT_CENTER, &title, 15., color);
            let area = Rect::from_min_max(at - vec2(0., 12.), pos2(undo.left() - 8., at.y + 12.));
            ui.interact(area, ui.id().with("problems"), Sense::hover()).on_hover_text(details);
        } else {
            let title = if self.sketch { "Wiring + sketch" } else { "Wiring edit" };
            text(ui.painter(), at, Align2::LEFT_CENTER, title, 15., INK);
        }
        if flat(ui, undo, "Undo", false).on_hover_text("Discard this proposal").clicked() {
            return Some(false);
        }
        let res = ui.interact(accept, ui.id().with("accept"), Sense::click());
        gradient(
            ui.painter(),
            accept,
            Color32::WHITE,
            if res.hovered() || res.has_focus() { rgb(0xeeeeee) } else { rgb(0xc7c9cc) },
        );
        text(ui.painter(), accept.center(), Align2::CENTER_CENTER, "Accept", 13., FIELD);
        res.on_hover_text("Apply to the editor without saving").clicked().then_some(true)
    }
}

#[test]
fn moving_and_rotating_does_not_change_connections() {
    let base = crate::Project::new("RGB");
    let mut next = base.clone();
    let graph = next.graph.as_mut().unwrap();
    graph["layout"]["r1"] = json!([420, 300]);
    graph["rotations"] = json!({"red":90});
    let review = Review::new(&base, &next, String::new()).unwrap();
    assert!(review.old.wires.is_empty() && review.new.wires.is_empty());
    assert_eq!(review.new.parts.len(), 2);
    assert!(review.description("red").contains("0° → 90°"));
    assert!(review.description("r1").contains("moved"));
}

#[test]
fn camera_survives_mode_changes_and_fit_resets_it() {
    let base = crate::Project::new("Circuit");
    let mut review = Review::new(&base, &base, String::new()).unwrap();
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let frame = |review: &mut Review, events| {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 500.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    review.show(ui);
                });
            },
        );
    };
    let click = |review: &mut Review, pos| {
        for event in crate::tests::click_events(pos) {
            frame(review, vec![event]);
        }
    };
    frame(&mut review, vec![]);
    frame(
        &mut review,
        vec![
            Event::PointerMoved(pos2(230., 210.)),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., 20.), modifiers: Modifiers::NONE },
        ],
    );
    let camera = (review.zoom, review.pan);
    assert!(camera.0 > 1. && camera.1 != Vec2::ZERO);
    click(&mut review, pos2(35., 20.));
    assert!(review.mode == Mode::Before);
    click(&mut review, pos2(177., 20.));
    assert!(review.mode == Mode::After);
    assert_eq!(camera, (review.zoom, review.pan));
    click(&mut review, pos2(565., 20.));
    assert_eq!((1., Vec2::ZERO), (review.zoom, review.pan));
}

#[test]
fn another_way_to_the_same_supply_is_no_change() {
    let graph = |wires: Value| {
        let mut project = crate::Project::new("Circuit");
        project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3","a":"LED","b":"LED","c":"LED"},
            "layout":{"uno":[0,0],"a":[300,0],"b":[300,140],"c":[300,280]},"wires":wires}));
        project
    };
    let chain = graph(json!([["a.K", "b.K"], ["b.K", "uno.GND"]]));
    let star = graph(json!([["a.K", "uno.GND"], ["b.K", "uno.GND"]]));
    let more = graph(json!([["a.K", "b.K"], ["b.K", "c.K"], ["c.K", "uno.GND"]]));
    let review = Review::new(&chain, &star, String::new()).unwrap();
    for layer in [&review.old, &review.new] {
        assert!(layer.parts.is_empty() && layer.supplies.is_empty() && layer.wires.is_empty());
    }
    let review = Review::new(&chain, &more, String::new()).unwrap();
    assert_eq!(review.new.parts.keys().collect::<Vec<_>>(), ["c"]);
    assert_eq!(review.new.supplies, BTreeSet::from(["c.K".to_owned()]));
    let review = Review::new(&more, &chain, String::new()).unwrap();
    assert_eq!(review.old.supplies, BTreeSet::from(["c.K".to_owned()]));

    // A short shows its wires, so the one that causes it is the change.
    let short = graph(json!([["a.K", "b.K"], ["b.K", "uno.GND"], ["b.K", "uno.5V"]]));
    for (before, after) in [(&chain, &short), (&short, &chain)] {
        let review = Review::new(before, after, String::new()).unwrap();
        assert_eq!(review.old.wires.len() + review.new.wires.len(), 1);
        assert!(!review.new.parts.contains_key("a"));
        assert!(!review.new.supplies.contains("a.K") && !review.old.supplies.contains("a.K"));
    }
}
