use super::*;
use crate::tests::{click_events, key, text_shapes};

const SIDE: f32 = 300.;

/// The library beside the wiring, as in the app.
struct Bench {
    canvas: Canvas,
    graph: Value,
    ctx: Context,
    side: f32,
}

impl Bench {
    fn new() -> Self {
        let ctx = Context::default();
        crate::theme::setup(&ctx);
        ctx.style_mut(|s| {
            s.interaction.tooltip_delay = 0.;
            s.interaction.show_tooltips_only_when_still = false;
        });
        let graph = crate::project::Project::new("Circuit").graph.unwrap();
        let mut bench = Self { canvas: Canvas::load(&graph).unwrap(), graph, ctx, side: SIDE };
        bench.frame(vec![]);
        bench.frame(vec![]);
        bench
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect, Rect)> {
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 900.)));
        let output = self.ctx.run(RawInput { screen_rect, events, ..Default::default() }, |ctx| {
            SidePanel::left("side")
                .exact_width(self.side)
                .frame(Frame::NONE)
                .show(ctx, |ui| self.canvas.tools(ui, &mut self.graph));
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                self.canvas.draw(ui, &mut self.graph, Default::default(), false, &mut Default::default())
            });
        });
        text_shapes(output).collect()
    }

    fn click(&mut self, at: Pos2) {
        for event in click_events(at) {
            self.frame(vec![event]);
        }
        self.frame(vec![]);
    }

    fn press(&mut self, pressed: Key) {
        self.frame(vec![key(pressed, Modifiers::NONE)]);
        self.release(pressed);
    }

    fn release(&mut self, key: Key) {
        let modifiers = Modifiers::NONE;
        self.frame(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }]);
    }

    /// Opens the search with its key and replaces what is in it.
    fn search(&mut self, query: &str) {
        self.press(Key::A);
        self.frame(vec![Event::Text(query.into())]);
        self.frame(vec![]);
    }

    fn part(&self, kind: &str) -> Pos2 {
        self.ctx
            .read_response(Id::new(("library-part", kind)))
            .unwrap_or_else(|| panic!("No {kind}"))
            .rect
            .center()
    }

    fn kinds(&self) -> Vec<(&str, &Value)> {
        let parts = self.graph["parts"].as_object().unwrap();
        let ids = parts.iter().filter(|(id, _)| *id != "uno");
        ids.map(|(id, kind)| (kind.as_str().unwrap(), &self.graph["properties"][id])).collect()
    }

    fn held(&self) -> Option<&str> {
        self.canvas.placement.as_ref().map(|placement| placement.kind.as_str())
    }
}

#[test]
fn a_searched_value_is_placed_with_every_click_until_escape() {
    let mut bench = Bench::new();
    bench.search("10k");
    assert_eq!(bench.canvas.shelf.query, "10k", "the key that opens the search is not typed");
    bench.press(Key::Enter);
    assert_eq!(bench.held(), Some("Resistor"));
    assert!(bench.kinds().is_empty(), "the same Enter does not place it");
    let hint = bench.frame(vec![]);
    assert!(hint.iter().any(|(text, ..)| text.starts_with("Resistor 10 kΩ   ·   R to rotate")));

    let ohms = json!({"ohms":10000});
    bench.click(pos2(800., 700.));
    bench.click(pos2(800., 700.));
    assert_eq!(bench.kinds(), [("Resistor", &ohms)], "a double click places one");
    bench.press(Key::R);
    bench.click(pos2(500., 700.));
    assert_eq!(bench.kinds(), [("Resistor", &ohms); 2]);
    assert_eq!(bench.graph["rotations"], json!({"R2":90}));
    assert_eq!(bench.canvas.selected, Selection::from(["R2".into()]));
    bench.press(Key::Escape);
    assert_eq!(bench.held(), None);
    bench.click(pos2(650., 780.));
    assert_eq!(bench.kinds().len(), 2);

    // The next search starts over, and the next resistor has the last value.
    bench.search("resi");
    assert_eq!(bench.canvas.shelf.query, "resi");
    bench.press(Key::Enter);
    assert_eq!(bench.canvas.placement.as_ref().unwrap().value, Some(ohms));
}

#[test]
fn keys_alone_place_parts_beside_each_other() {
    let mut bench = Bench::new();
    bench.search("green led");
    bench.press(Key::Enter);
    bench.press(Key::Enter);
    bench.press(Key::Enter);
    let green = json!({"color":"green"});
    assert_eq!(bench.kinds(), [("LED", &green); 2]);
    let body = |id: &str| bench.canvas.diagram.parts[id].body();
    assert!(!body("D1").intersects(body("D2")));

    // Typing again puts the part down, so its letters turn nothing.
    let before = bench.graph.clone();
    bench.search("r");
    assert_eq!((bench.held(), bench.canvas.shelf.query.as_str()), (None, "r"));
    assert_eq!(bench.graph, before);
    bench.press(Key::Escape);
    assert_eq!(bench.canvas.shelf.query, "", "Esc empties the search");
}

#[test]
fn undo_takes_back_a_placed_part_while_holding_the_next() {
    let mut bench = Bench::new();
    let empty = bench.graph.clone();
    bench.click(bench.part("Resistor"));
    let at = pos2(700., 700.);
    for _ in 0..2 {
        bench.click(at);
        assert_eq!(bench.kinds().len(), 1, "the same place is free again");
        bench.frame(vec![key(Key::Z, Modifiers::CTRL)]);
        bench.frame(vec![]);
        assert_eq!(bench.graph["parts"], empty["parts"]);
        assert_eq!(bench.held(), Some("Resistor"));
    }
    // Delete belongs to a selection, not to the part in hand.
    bench.click(at);
    bench.press(Key::Delete);
    assert_eq!(bench.kinds().len(), 1);
}

#[test]
fn holding_enter_takes_a_part_but_places_none() {
    let mut bench = Bench::new();
    bench.search("10k");
    for _ in 0..5 {
        bench.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    }
    assert_eq!((bench.held(), bench.kinds().len()), (Some("Resistor"), 0));
    bench.release(Key::Enter);
    for _ in 0..5 {
        bench.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    }
    assert_eq!(bench.kinds().len(), 1);
}

#[test]
fn start_states_fit_at_every_width() {
    for side in [180., 210., 240., 282., 300.] {
        for kind in ["Switch", "Slide switch", "Motion sensor", "Obstacle sensor", "Touch sensor", "Thermistor"] {
            let mut bench = Bench::new();
            bench.side = side;
            bench.graph["parts"]["p"] = json!(kind);
            bench.graph["layout"]["p"] = json!([0, 0]);
            bench.canvas = Canvas::load(&bench.graph).unwrap();
            bench.canvas.select(Selection::from(["p".into()]));
            bench.frame(vec![]);
            let shown = bench.frame(vec![]);
            let from = shown.iter().position(|(text, ..)| text.starts_with("Start")).unwrap();
            let count = if kind == "Thermistor" { 5 } else { 3 };
            let texts = &shown[from..from + count];
            for (i, (text, rect, clip)) in texts.iter().enumerate() {
                assert!(rect.left() >= 13. && rect.right() <= side - 9., "{text} at {side}: {rect}");
                assert!(clip.contains_rect(*rect), "{text} at {side}");
                for (other, place, _) in &texts[..i] {
                    assert!(!rect.shrink(1.).intersects(*place), "{text} on {other} at {side}");
                }
            }
        }
    }
}

#[test]
fn arrows_move_through_the_grid_and_the_results() {
    let mut bench = Bench::new();
    bench.press(Key::A);
    bench.press(Key::Enter);
    assert_eq!(bench.held(), None, "nothing is marked yet");
    let current = |bench: &Bench| {
        let found = search::search(&bench.canvas.shelf.query, bench.canvas.shelf.group);
        found[bench.canvas.shelf.current.unwrap()].part.kind
    };
    for (pressed, kind) in [
        (Key::ArrowDown, "Resistor"),
        (Key::ArrowLeft, "Resistor"),
        (Key::ArrowRight, "Capacitor"),
        (Key::ArrowDown, "Switch"),
        (Key::ArrowDown, "Tilt switch"),
        (Key::ArrowDown, "RGB LED"),
        (Key::ArrowUp, "Tilt switch"),
    ] {
        bench.press(pressed);
        assert_eq!(current(&bench), kind, "{pressed:?}");
    }
    bench.search("10k");
    bench.press(Key::ArrowDown);
    bench.press(Key::ArrowDown);
    bench.press(Key::ArrowUp);
    bench.press(Key::Enter);
    assert_eq!(bench.held(), Some("Potentiometer"));
}

#[test]
fn a_click_holds_a_part_and_a_drag_places_one() {
    let mut bench = Bench::new();
    bench.click(bench.part("Servo"));
    assert_eq!(bench.held(), Some("Servo"));
    let at = pos2(700., 700.);
    for pressed in [true, false] {
        let button = PointerButton::Secondary;
        let event = Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        bench.frame(vec![Event::PointerMoved(at), event]);
    }
    bench.frame(vec![]);
    assert!(bench.held().is_none() && bench.canvas.menu.is_none() && bench.kinds().is_empty());

    for (target, placed) in [(pos2(150., 880.), 0), (at, 1)] {
        let start = bench.part("Pushbutton");
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        bench.frame(vec![Event::PointerMoved(start)]);
        bench.frame(vec![button(start, true)]);
        bench.frame(vec![Event::PointerMoved(start + vec2(30., 0.))]);
        bench.frame(vec![Event::PointerMoved(target)]);
        assert_eq!(bench.held(), Some("Pushbutton"));
        bench.frame(vec![button(target, false)]);
        bench.frame(vec![]);
        assert_eq!((bench.held(), bench.kinds().len()), (None, placed));
    }
}

#[test]
fn categories_filter_and_a_search_can_leave_them() {
    let mut bench = Bench::new();
    let label = |bench: &mut Bench, name: &str| {
        let shown = bench.frame(vec![]);
        shown.iter().find(|(text, ..)| text == name).unwrap_or_else(|| panic!("No {name}")).1.center()
    };
    let at = label(&mut bench, "Sensors");
    bench.click(at);
    let shown = bench.frame(vec![]);
    let names: Vec<_> = shown.iter().map(|(text, ..)| text.as_str()).collect();
    assert!(names.contains(&"SENSORS") && names.contains(&"Obstacle"), "{names:?}");
    assert!(!names.contains(&"PASSIVE") && !names.contains(&"Relay"), "{names:?}");
    bench.search("relay");
    let shown = bench.frame(vec![]);
    assert!(shown.iter().any(|(text, ..)| text == "No part matches “relay” in Sensors."));
    let at = label(&mut bench, "Show 1 in all parts");
    bench.click(at);
    assert_eq!(bench.canvas.shelf.group, None);
    bench.part("Relay");
    // A second click on a category shows all again.
    for expected in [Some(0), None] {
        let at = label(&mut bench, "Passive");
        bench.click(at);
        assert_eq!(bench.canvas.shelf.group, expected);
    }
}

#[test]
fn a_description_opens_beside_the_panel() {
    let mut bench = Bench::new();
    let at = bench.part("Distance sensor");
    let mut shown = vec![];
    for _ in 0..4 {
        shown = bench.frame(vec![Event::PointerMoved(at)]);
    }
    let find = |start: &str| shown.iter().find(|(text, ..)| text.starts_with(start)).map(|(_, rect, _)| *rect);
    for text in ["Distance sensor", "HC-SR04", "AVR boards only", "TRIG", "ECHO"] {
        assert!(find(text).unwrap_or_else(|| panic!("No {text}")).left() >= SIDE, "{text}");
    }
}

#[test]
fn every_name_fits_at_every_width() {
    for side in [146., 190., 250., 300., 326., 420.] {
        let mut bench = Bench::new();
        bench.side = side;
        let mut seen = 0;
        for (group, (_, parts)) in GROUPS.iter().enumerate() {
            bench.canvas.shelf.group = Some(group);
            bench.frame(vec![]);
            let shown = bench.frame(vec![]);
            for part in *parts {
                // The category can have the name of a part.
                let (_, rect, clip) = shown.iter().rfind(|(text, ..)| text == part.short).unwrap();
                let cell = bench.ctx.read_response(Id::new(("library-part", part.kind))).unwrap().rect;
                assert!(cell.expand(1.).contains_rect(*rect), "{} at {side}: {rect} in {cell}", part.short);
                assert!(clip.expand(1.).contains_rect(*rect), "{} at {side}", part.short);
                seen += 1;
            }
        }
        assert_eq!(seen, 34);
    }
}

#[test]
fn only_parts_with_settings_open_the_properties() {
    let mut bench = Bench::new();
    for kind in ["Relay", "Resistor", "LED", "Potentiometer", "Switch"] {
        bench.graph["parts"][kind.to_ascii_lowercase()] = json!(kind);
        bench.graph["layout"][kind.to_ascii_lowercase()] = json!([0, 0]);
    }
    let graph = bench.graph.clone();
    bench.canvas = Canvas::load(&graph).unwrap();
    for (ids, rows) in [
        (&[][..], 0.),
        (&["uno"], 0.),
        (&["relay"], 0.),
        (&["resistor", "led"], 0.),
        (&["resistor"], 1.),
        (&["led"], 1.),
        (&["switch"], 2.),
        (&["potentiometer"], 2.),
    ] {
        bench.canvas.select(ids.iter().map(|id| id.to_string()).collect());
        let height = if rows == 0. { 0. } else { 20. + rows * 28. + (rows - 1.) * 6. };
        assert_eq!(bench.canvas.properties_height(SIDE), height, "{ids:?}");
        bench.frame(vec![]);
    }
    // One click colors an LED, and the next one starts with that color.
    bench.canvas.select(Selection::from(["led".into()]));
    bench.frame(vec![]);
    bench.click(pos2(SIDE - 10. - 2.5 * 26., 900. - 48. + 23.));
    assert_eq!(bench.graph["properties"]["led"], json!({"color":"blue"}));
    assert_eq!(bench.canvas.shelf.value("LED"), Some(json!({"color":"blue"})));
}

#[test]
fn the_converted_value_shows_in_full_above_its_field() {
    for side in [180., 287.] {
        let mut bench = Bench::new();
        bench.side = side;
        bench.graph["parts"]["Speed"] = json!("Potentiometer");
        bench.graph["layout"]["Speed"] = json!([0, 0]);
        bench.canvas = Canvas::load(&bench.graph).unwrap();
        bench.canvas.select(Selection::from(["Speed".into()]));
        bench.frame(vec![]);
        let height = bench.canvas.properties_height(side);
        let field = pos2(side - 60., 900. - height + 24.);
        bench.click(field);
        bench.frame(vec![key(Key::A, Modifiers::COMMAND)]);
        bench.frame(vec![Event::Text("1123".into())]);
        let shown = bench.frame(vec![]);
        let (_, rect, clip) = shown.iter().find(|(text, ..)| text == "= 1.123 kΩ").expect("the converted value");
        assert!(clip.contains_rect(*rect) && rect.right() <= side && rect.bottom() < field.y - 14., "{rect}");
        // A value that is short already needs no label.
        bench.frame(vec![key(Key::A, Modifiers::COMMAND)]);
        bench.frame(vec![Event::Text("470".into())]);
        let shown = bench.frame(vec![]);
        assert!(!shown.iter().any(|(text, ..)| text.starts_with("= ")));
        bench.press(Key::Enter);
        assert_eq!(bench.graph["properties"]["Speed"]["ohms"], 470);
    }
}

#[test]
fn an_led_matrix_has_a_size_and_an_order() {
    let mut bench = Bench::new();
    for (id, grid) in [("a", "1x4"), ("b", "2x4 snake")] {
        bench.graph["parts"][id] = json!("LED matrix");
        bench.graph["layout"][id] = json!([900, 600]);
        bench.graph["properties"][id] = json!({"grid":grid});
    }
    bench.canvas = Canvas::load(&bench.graph).unwrap();
    let select = |bench: &mut Bench, ids: &[&str]| {
        bench.canvas.select(ids.iter().map(|id| id.to_string()).collect());
        bench.frame(vec![]);
        assert_eq!(bench.canvas.properties_height(SIDE), 82.);
    };
    let grid = |bench: &Bench, id: &str| bench.graph["properties"][id]["grid"].as_str().unwrap().to_owned();

    // Another size keeps the order, and the terminals stay where they are.
    select(&mut bench, &["b"]);
    let pins = bench.canvas.diagram.parts["b"].pins.clone();
    let tall = |bench: &Bench| {
        let part = &bench.canvas.diagram.parts["b"];
        (
            (part.mid.y - part.bounds.top()) as i32,
            (part.bounds.bottom() - part.mid.y) as i32,
            part.bounds.width() as i32,
        )
    };
    assert_eq!(tall(&bench), (150, 54, 450));
    bench.canvas.change_field(&mut bench.graph, "LED matrix", "3x2");
    assert_eq!((grid(&bench, "b").as_str(), tall(&bench)), ("3x2 snake", (246, 54, 258)));
    bench.canvas.change_field(&mut bench.graph, "LED matrix", "8x8");
    assert!(bench.canvas.error.contains("up to 32 modules"), "{}", bench.canvas.error);

    // The buttons are beside each other at the right of the second row, and the last one opens a window.
    let button = |bench: &Bench, i: usize| {
        let y = bench.ctx.content_rect().bottom() - 82. + 10. + 28. + 6. + 14.;
        pos2(if i == 4 { SIDE - 43. } else { SIDE - 203. + i as f32 * 36. }, y)
    };
    for (i, order) in ["3x2", "3x2 top", "3x2 snake", "3x2 snake top"].into_iter().enumerate() {
        bench.click(button(&bench, i));
        assert_eq!(grid(&bench, "b"), order);
        assert_eq!(bench.canvas.diagram.parts["b"].pins, pins);
    }
    assert_eq!(tall(&bench), (54, 246, 258));
    // Both change at once, and the next one from the library is alike.
    select(&mut bench, &["a", "b"]);
    bench.canvas.change_field(&mut bench.graph, "LED matrix", "2x2");
    assert_eq!((grid(&bench, "a"), grid(&bench, "b")), ("2x2".into(), "2x2 snake top".into()));
    assert_eq!(bench.canvas.shelf.value("LED matrix").unwrap(), json!({"grid":"2x2 snake top"}));

    // One row has no regular order.
    bench.canvas.change_field(&mut bench.graph, "LED matrix", "1x4");
    select(&mut bench, &["b"]);
    bench.click(button(&bench, 0));
    assert_eq!(grid(&bench, "b"), "1x4");
    let text = |bench: &mut Bench, label: &str| {
        let shown = bench.frame(vec![]);
        let found = shown.iter().find(|(text, ..)| text == label);
        found.unwrap_or_else(|| panic!("No {label} in {shown:?}")).1.center()
    };
    let before = bench.graph.clone();
    for (close, saved) in [("Cancel", "1x4"), ("Done", "1x5")] {
        bench.click(button(&bench, 4));
        assert!(bench.canvas.asks());
        let more = text(&mut bench, "+");
        bench.click(more);
        // Keys belong to the window, not to the part behind it.
        bench.press(Key::Delete);
        let at = text(&mut bench, close);
        bench.click(at);
        assert!(!bench.canvas.asks());
        assert_eq!(grid(&bench, "b"), saved);
    }
    bench.canvas.execute(&mut bench.graph, Command::Undo);
    assert_eq!(bench.graph, before, "one step takes everything back");

    // Escape leaves everything as it was. A map has no size, and its value opens the window.
    bench.canvas.change_field(&mut bench.graph, "LED matrix", "1> . / . 0");
    text(&mut bench, "Custom");
    assert_eq!(bench.canvas.diagram.parts["b"].caption, "b  custom");
    assert_eq!((bench.canvas.diagram.parts["b"].pins.clone(), tall(&bench)), (pins, (150, 54, 258)));
    let value = bench.canvas.diagram.parts["b"].value.center();
    bench.canvas.click(&mut bench.graph, value, true, false);
    assert!(bench.canvas.asks() && bench.canvas.inline.is_none());
    let before = bench.graph.clone();
    bench.press(Key::Escape);
    assert!(!bench.canvas.asks());
    assert_eq!(bench.graph, before);
    // A size makes it regular again.
    bench.canvas.change_field(&mut bench.graph, "LED matrix", "2x2");
    assert_eq!(grid(&bench, "b"), "2x2");
    // A map or words are taken as they are, also on a matrix with another order.
    for (typed, saved) in
        [("2x2 snake", "2x2 snake"), ("3 2 / 1 0", "2x2"), ("2x2 snake top", "2x2 snake top"), ("1X4", "1x4")]
    {
        bench.canvas.change_field(&mut bench.graph, "LED matrix", typed);
        assert_eq!(grid(&bench, "b"), saved, "{typed}");
    }
}

#[test]
fn offscreen_library_parts_skip_painting_while_keeping_layout_and_search() {
    let mut bench = Bench::new();
    // A short viewport fits only the top categories; Power parts sit below the fold.
    let short = Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 260.)));
    let out = bench.ctx.run(RawInput { screen_rect: short, ..Default::default() }, |ctx| {
        SidePanel::left("side")
            .exact_width(bench.side)
            .frame(Frame::NONE)
            .show(ctx, |ui| bench.canvas.tools(ui, &mut bench.graph));
    });
    let painted: Vec<_> = text_shapes(out).map(|(text, ..)| text).collect();
    assert!(painted.iter().any(|t| t == "Resistor"), "visible part paints");
    assert!(
        !painted.iter().any(|t| t == "Battery" || t == "Matrix"),
        "offscreen parts skip painting: {painted:?}"
    );
    // Switching category invalidates the search cache and shows Power parts at the top.
    bench.canvas.shelf.group = Some(GROUPS.len() - 1);
    let out = bench.ctx.run(RawInput { screen_rect: short, ..Default::default() }, |ctx| {
        SidePanel::left("side")
            .exact_width(bench.side)
            .frame(Frame::NONE)
            .show(ctx, |ui| bench.canvas.tools(ui, &mut bench.graph));
    });
    let painted: Vec<_> = text_shapes(out).map(|(text, ..)| text).collect();
    assert!(painted.iter().any(|t| t == "Battery"), "category switch updates cache: {painted:?}");
}
