use super::*;
use crate::{
    canvas::{Canvas, Command, Live, Selection, paint::symbol_state},
    run::Contacts,
    tests::{click_events, key},
};
use eframe::egui::*;
use embedded_lab::desktop::Sample;
use serde_json::json;
use std::collections::BTreeSet;

/// The list of parts with the properties of a selection below it.
struct Sidebar {
    canvas: Canvas,
    graph: Value,
    ctx: Context,
}

impl Sidebar {
    fn new(parts: Value, selected: &[&str]) -> Self {
        let ctx = Context::default();
        crate::theme::setup(&ctx);
        let mut graph = json!({"version":2,"parts":parts,"layout":{},"wires":[]});
        graph["parts"]["uno"] = json!("Uno Rev3");
        for (i, id) in graph["parts"].clone().as_object().unwrap().keys().enumerate() {
            graph["layout"][id] = json!([200 * i, 0]);
        }
        let mut canvas = Canvas::load(&graph).unwrap();
        canvas.select(selected.iter().map(|id| id.to_string()).collect());
        let mut sidebar = Self { canvas, graph, ctx };
        sidebar.frame(vec![]);
        sidebar
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 760.)));
        let output = self.ctx.run(RawInput { screen_rect, events, ..Default::default() }, |ctx| {
            CentralPanel::default().show(ctx, |ui| self.canvas.tools(ui, &mut self.graph));
        });
        let text = output.shapes.into_iter().filter_map(|shape| match shape.shape {
            Shape::Text(text) => Some((text.galley.text().to_owned(), text.visual_bounding_rect())),
            _ => None,
        });
        text.collect()
    }

    /// The last text like this. The properties are below the list.
    fn at(&mut self, text: &str) -> Pos2 {
        let found = self.frame(vec![]).into_iter().rfind(|(shown, _)| shown == text);
        found.unwrap_or_else(|| panic!("Missing {text}")).1.center()
    }

    fn click(&mut self, text: &str) {
        let at = self.at(text);
        for event in click_events(at) {
            self.frame(vec![event]);
        }
        self.frame(vec![]);
    }

    /// Replace a number by typing, and confirm it.
    fn enter(&mut self, shown: &str, typed: &str) {
        self.click(shown);
        self.frame(vec![key(Key::A, Modifiers::COMMAND)]);
        self.frame(vec![Event::Text(typed.into())]);
        self.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        self.frame(vec![]);
    }
}

#[test]
fn a_switch_starts_as_chosen_in_the_properties() {
    let mut sidebar = Sidebar::new(json!({"SW1":"Switch","SW2":"Switch"}), &["SW1"]);
    sidebar.at("Starts");
    sidebar.click("Open");
    sidebar.click("Closed");
    assert_eq!(sidebar.graph["controls"], json!({"SW1":{"on":true}}));
    assert_eq!(sidebar.canvas.undo.len(), 1);
    // The symbol shows it before a run.
    assert!(symbol_state(&sidebar.canvas.info, "SW1", None).lit);
    assert!(!symbol_state(&sidebar.canvas.info, "SW2", None).lit);

    sidebar.canvas.select(Selection::from(["SW1".into(), "SW2".into()]));
    sidebar.click("Mixed");
    sidebar.click("Open");
    assert!(sidebar.graph.get("controls").is_none());
    sidebar.canvas.execute(&mut sidebar.graph, Command::Undo);
    assert_eq!(sidebar.graph["controls"], json!({"SW1":{"on":true}}));
}

#[test]
fn levels_and_limits_are_typed_and_make_room_for_each_other() {
    let mut sidebar = Sidebar::new(json!({"TH1":"Thermistor","PR1":"Photoresistor"}), &["TH1"]);
    sidebar.at("Starts at");
    sidebar.at("Range");
    sidebar.enter("25 °C", "30");
    assert_eq!(sidebar.graph["controls"]["TH1"], json!({"level":{"start":30,"min":-40,"max":125}}));
    sidebar.enter("-40 °C", "50");
    assert_eq!(sidebar.graph["controls"]["TH1"], json!({"level":{"start":50,"min":50,"max":125}}));
    sidebar.enter("125 °C", "80");
    assert_eq!(sidebar.graph["controls"]["TH1"], json!({"level":{"start":50,"min":50,"max":80}}));
    assert_eq!(sidebar.canvas.undo.len(), 3, "one step for each number");
    // Out of range, a number stops at the limit.
    sidebar.enter("80 °C", "900");
    assert_eq!(sidebar.graph["controls"]["TH1"], json!({"level":{"start":50,"min":50,"max":125}}));

    // A number that is still being typed counts when the project is saved or run.
    sidebar.canvas.select(Selection::from(["PR1".into()]));
    sidebar.click("50%");
    sidebar.frame(vec![key(Key::A, Modifiers::COMMAND)]);
    sidebar.frame(vec![Event::Text("70".into())]);
    assert!(sidebar.graph["controls"]["PR1"].is_null());
    assert!(sidebar.canvas.finish_fields(&mut sidebar.graph));
    assert_eq!(sidebar.graph["controls"]["PR1"], json!({"level":{"start":70,"min":0,"max":100}}));
    let setting = symbol_state(&sidebar.canvas.info, "PR1", None).setting;
    assert_eq!(setting, Some(0.7));
}

#[test]
fn escape_drops_a_typed_level_and_parts_without_a_state_have_no_rows() {
    let mut sidebar = Sidebar::new(json!({"RV1":"Potentiometer","R1":"Resistor"}), &["RV1"]);
    let before = sidebar.graph.clone();
    sidebar.click("50%");
    sidebar.frame(vec![Event::Text("7".into())]);
    sidebar.frame(vec![key(Key::Escape, Modifiers::NONE)]);
    sidebar.frame(vec![]);
    assert_eq!(sidebar.graph, before);
    for selected in [&["R1"][..], &["R1", "RV1"], &["uno"]] {
        sidebar.canvas.select(selected.iter().map(|id| id.to_string()).collect());
        let shown = sidebar.frame(vec![]);
        assert!(!shown.iter().any(|(text, _)| text.starts_with("Starts")), "{selected:?}");
    }
}

#[test]
fn start_states_follow_renamed_copied_and_removed_parts() {
    let mut sidebar = Sidebar::new(json!({"SW1":"Slide switch"}), &["SW1"]);
    let (canvas, graph) = (&mut sidebar.canvas, &mut sidebar.graph);
    canvas.change_start(graph, |_| Start::On(true));
    canvas.rename(graph, "SW1", "mode");
    assert_eq!(graph["controls"], json!({"mode":{"on":true}}));
    canvas.execute(graph, Command::Copy);
    canvas.execute(graph, Command::Paste);
    assert_eq!(graph["controls"], json!({"mode":{"on":true},"SW1":{"on":true}}));
    canvas.execute(graph, Command::Delete);
    assert_eq!(graph["controls"], json!({"mode":{"on":true}}));
}

#[test]
fn a_run_starts_once_from_the_saved_states() {
    let graph = json!({"version":2,
        "parts":{"uno":"Uno Rev3","sw":"Switch","sl":"Slide switch","th":"Thermistor","r":"Resistor","ts":"Touch sensor"},
        "layout":{"uno":[0,0],"sw":[0,0],"sl":[0,0],"th":[0,0],"r":[0,0],"ts":[0,0]},
        "controls":{"sw":{"on":true},"th":{"level":{"start":-10,"min":-20,"max":40}},"ts":{"on":true}},
        "wires":[["sw.A","uno.D2"],["sw.B","uno.GND"],["sl.C","uno.D3"],["sl.1","uno.GND"],["sl.2","uno.5V"],
            ["r.1","uno.5V"],["r.2","th.1"],["th.1","uno.A0"],["th.2","uno.GND"],
            ["ts.VCC","uno.5V"],["ts.OUT","uno.A1"],["ts.GND","uno.GND"]]});
    let canvas = Canvas::load(&graph).unwrap();
    assert_eq!(canvas.info["ready"], true, "{}", canvas.info["issue"]);
    let mut contacts = Contacts::default();
    contacts.place(&canvas.info);
    // The slide switch starts at 1, which is GND here.
    assert!(contacts.closed(2) && contacts.closed(3));
    assert_eq!(contacts.adc["th"], 300);
    assert_eq!(contacts.adc["ts"], 1000);
    contacts.adc.insert("th".into(), 200);
    contacts.press(&json!({"pin":2,"toggle":true}), false);
    contacts.place(&canvas.info);
    assert!(!contacts.closed(2), "a person's change stays");
    assert_eq!(contacts.adc["th"], 200);

    let loads = BTreeSet::new();
    let live = |contacts: &Contacts, id: &str| {
        let live = Live { sample: Sample::default(), contacts, loads: &loads };
        let state = symbol_state(&canvas.info, id, Some(live));
        (state.lit, state.setting)
    };
    assert_eq!(live(&contacts, "sl"), (false, None));
    contacts.press(&json!({"pin":3,"toggle":true}), false);
    assert_eq!(live(&contacts, "sl"), (true, None), "open to GND means it moved to 2");
    let (lit, setting) = live(&contacts, "th");
    assert!(!lit && (setting.unwrap() - 20. / 165.).abs() < 1e-6);
}

#[test]
fn positions_cover_the_range_of_a_part() {
    let part = json!({"kind":"Thermistor","control":{"level":{"start":-10,"min":-20,"max":40}}});
    let level = Level::of(&part).unwrap();
    for (celsius, position) in [(-20., 200), (-10., 300), (0.5, 405), (40., 800)] {
        assert_eq!(level.position(celsius), position);
        assert_eq!(level.level(position), celsius);
    }
    assert_eq!((level.position(-40.), level.position(125.)), (200, 800), "limits apply");
    assert_eq!(level.text(0.5), "0.5 °C");
    assert_eq!(start_position(&part), 300);
    assert_eq!(start_position(&json!({"kind":"Switch","control":{"on":true}})), 1000);
    assert_eq!(start_position(&json!({"kind":"Switch","control":{"on":false}})), 0);
}
