use super::*;

/// An LED with too much current, a button that lacks a wire, and a potentiometer.
fn kit() -> Project {
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,
        "parts":{"uno":"Uno Rev3","r1":"Resistor","led":"LED","pot":"Potentiometer","btn":"Pushbutton"},
        "layout":{"uno":[60,40],"r1":[420,60],"led":[620,60],"pot":[470,200],"btn":[470,330]},
        "properties":{"r1":{"ohms":47},"pot":{"ohms":10000}},
        "wires":[["uno.D13","r1.1"],["r1.2","led.A"],["led.K","uno.GND"],["pot.1","uno.5V"],
            ["pot.2","uno.GND"],["pot.W","uno.A0"],["btn.A","uno.D2"]]}));
    project
}

/// A desktop with room for every row.
fn tall() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    app.panes.layout.output_height = Some(400.);
    (fixture, app, ctx)
}

/// Opens the kit with the Circuit tab in view.
fn circuit() -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = tall();
    app.replace(kit(), false).unwrap();
    dialog_click(&mut app, &ctx, "Circuit");
    circuit_shows(&mut app, &ctx, "130 %");
    (fixture, app, ctx)
}

/// The drawing ends here.
const BELOW: f32 = 380.;

/// Opens the menu of the pin that shows `from` first, and chooses `to`.
fn choose(app: &mut App, ctx: &Context, from: &str, to: &str) {
    click_below(app, ctx, from);
    let option = text_shapes(frame(app, ctx, vec![])).filter(|(shown, ..)| shown == to).last().unwrap();
    click(app, ctx, option.1.center());
}

/// Where a text of the bottom panel is.
fn place(app: &mut App, ctx: &Context, text: &str) -> Pos2 {
    frame(app, ctx, vec![]);
    let found = text_shapes(frame(app, ctx, vec![]));
    let mut places =
        found.filter(|(shown, rect, clip)| shown == text && rect.top() > BELOW && clip.intersects(*rect));
    places.next().unwrap_or_else(|| panic!("missing {text}")).1.center()
}

fn click_below(app: &mut App, ctx: &Context, text: &str) {
    let at = place(app, ctx, text);
    click(app, ctx, at);
}

fn value<'a>(app: &'a App, path: &str) -> &'a Value {
    app.project.graph.as_ref().unwrap().pointer(path).unwrap()
}

#[test]
fn the_circuit_tab_finds_problems_and_repairs_each_in_one_step() {
    let (_fixture, mut app, ctx) = tall();
    app.replace(kit(), false).unwrap();
    // The number of problems is there before anyone opens the tab.
    circuit_shows(&mut app, &ctx, "Circuit\n2");
    dialog_click(&mut app, &ctx, "Circuit");
    let text = circuit_shows(&mut app, &ctx, "Use 150 Ω");
    // Problems come first, the worst of them at the top.
    for expected in
        ["Ideal parts", "led\n39 mA\n39 mA\n30 mA\n130 %\nD13 is HIGH", "20 mA rec\n195 %", "Not connected"]
    {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    click_below(&mut app, &ctx, "Use 150 Ω");
    assert_eq!(value(&app, "/properties/r1/ohms"), 150);
    let text = circuit_shows(&mut app, &ctx, "17.3 mA");
    assert!(!text.contains("Circuit\n2") && !text.contains("Use 150 Ω"), "{text}");
    click_below(&mut app, &ctx, "Connect to GND");
    assert!(value(&app, "/wires").as_array().unwrap().contains(&json!(["btn.B", "uno.GND"])));
    assert!(!circuit_shows(&mut app, &ctx, "s").contains("Not connected"));
    for _ in 0..2 {
        dialog_click(&mut app, &ctx, "Undo");
    }
    assert_eq!(
        (value(&app, "/properties/r1/ohms"), value(&app, "/wires").as_array().unwrap().len()),
        (&json!(47), 7)
    );
    circuit_shows(&mut app, &ctx, "Circuit\n2");
}

#[test]
fn states_change_the_values_but_not_the_project() {
    let (_fixture, mut app, ctx) = circuit();
    let before = app.project.clone();
    choose(&mut app, &ctx, "HIGH", "LOW");
    // The LED is dark now. Its highest value stays.
    circuit_shows(&mut app, &ctx, "led\n0 A\n39 mA");
    choose(&mut app, &ctx, "LOW", "Input");
    let text = circuit_shows(&mut app, &ctx, "led\n0 A\n0 A");
    assert!(!text.contains("Circuit\n2"), "an input drives nothing: {text}");
    // A pin that floats is told what to do, and only the sketch can do that for real.
    choose(&mut app, &ctx, "Pull-up", "Input");
    let text = circuit_shows(&mut app, &ctx, "Use pull-up");
    assert!(text.contains("Floats"), "{text}");
    click_below(&mut app, &ctx, "Use pull-up");
    let text = circuit_shows(&mut app, &ctx, "D2\nPull-up");
    assert!(!text.contains("Floats"), "{text}");
    click_below(&mut app, &ctx, "Closed");
    circuit_shows(&mut app, &ctx, "btn");
    assert_eq!(app.project, before);
    assert!(app.dialog.is_none() && !app.monitor.busy());
    // Outputs count as HIGH at first. That must not make a buzzer sound out of nowhere.
    app.replace(Project::new("Analog"), false).unwrap();
    circuit_shows(&mut app, &ctx, "BZ1");
    assert_eq!(app.sound.requested_gain(), 0);
}

#[test]
fn a_question_waits_in_the_chat_until_it_is_sent() {
    let (_fixture, mut app, ctx) = circuit();
    app.panes.set_draft("Hello.");
    app.panes.layout.right = false;
    row_click(&mut app, &ctx, "led");
    let text = circuit_shows(&mut app, &ctx, "Kingbright");
    assert!(text.contains("led gets 39 mA when D13 is HIGH. The limit is 30 mA. Use 150 Ω for r1."), "{text}");
    assert!(text.contains("A at 2.19 V · K at 0 V · Recommended 20 mA · Maximum 30 mA"), "{text}");
    click_below(&mut app, &ctx, "Ask");
    let question = "led gets 39 mA when D13 is HIGH. The limit is 30 mA. What should I change?";
    assert_eq!(app.panes.draft(), format!("Hello.\n\n{question}"));
    assert!(app.panes.layout.right && !app.agent.busy() && app.agent.messages.is_empty());
    app.ai_disabled = true;
    assert!(!dialog_labels(&mut app, &ctx).contains("Ask"));
}

#[test]
fn rows_and_the_drawing_point_at_each_other() {
    let (_fixture, mut app, ctx) = circuit();
    let colors = |app: &mut App| {
        let output = frame(app, &ctx, vec![]);
        let frames = output.shapes.into_iter().filter_map(|shape| match shape.shape {
            Shape::Rect(rect) if rect.rect.bottom() < BELOW + 10. => Some(rect.stroke),
            _ => None,
        });
        frames.collect::<Vec<_>>()
    };
    let (red, amber, blue) = (theme::rgb(0xff8e97), theme::AMBER, theme::rgb(0x8da8ba));
    let has = |strokes: &[Stroke], color: Color32| strokes.iter().any(|stroke| stroke.color == color);
    let shown = colors(&mut app);
    assert!(has(&shown, red) && has(&shown, amber) && !has(&shown, blue), "{shown:?}");
    let row = place(&mut app, &ctx, "195 %");
    frame(&mut app, &ctx, vec![Event::PointerMoved(row)]);
    frame(&mut app, &ctx, vec![]);
    let wide =
        colors(&mut app).iter().filter(|stroke| stroke.color == amber).map(|stroke| stroke.width).sum::<f32>();
    let narrow = shown.iter().filter(|stroke| stroke.color == amber).map(|stroke| stroke.width).sum::<f32>();
    assert!(wide > narrow, "the pin under the pointer stands out");
    // Clicking a row selects the part, whose properties open beside the drawing.
    row_click(&mut app, &ctx, "led");
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("led · LED"), "{text}");
    // And a click on a pin in the drawing opens its row.
    let pin = app.canvas.test_pins["uno.D13"];
    click(&mut app, &ctx, pin);
    let text = circuit_shows(&mut app, &ctx, "ATmega328P");
    assert!(text.contains("D13 gives 39 mA when D13 is HIGH."), "{text}");
    // In another tab the drawing stays as it was.
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    dialog_click(&mut app, &ctx, "Build output");
    let hidden = colors(&mut app);
    assert!(!has(&hidden, red) && !has(&hidden, amber), "{hidden:?}");
    // The same without the panel, where nobody would keep the marks up to date.
    dialog_click(&mut app, &ctx, "Circuit");
    assert!(has(&colors(&mut app), red));
    app.monitor.show = false;
    let hidden = colors(&mut app);
    assert!(!has(&hidden, red) && !has(&hidden, amber), "{hidden:?}");
}

#[test]
fn a_run_leaves_the_circuit_as_it_is() {
    let (_fixture, mut app, ctx) = circuit();
    let before = app.project.clone();
    app.monitor.pretend_to_debug();
    let repair = place(&mut app, &ctx, "Use 150 Ω");
    click(&mut app, &ctx, repair);
    click_below(&mut app, &ctx, "HIGH");
    let text = dialog_labels(&mut app, &ctx);
    assert!(app.project == before && !text.contains("Pull-down") && text.contains("130 %"), "{text}");
    // Both work again afterwards.
    app.monitor = Monitor::initial(true);
    app.monitor.tab = crate::run::CIRCUIT;
    click_below(&mut app, &ctx, "Use 150 Ω");
    assert_eq!(value(&app, "/properties/r1/ohms"), 150);
}

#[test]
fn values_over_time_show_pulses_and_the_reading_at_the_cursor() {
    let (_fixture, mut app, ctx) = tall();
    app.new_project("Analog");
    let before = app.project.clone();
    dialog_click(&mut app, &ctx, "Circuit");
    circuit_shows(&mut app, &ctx, "reads 512");
    dialog_click(&mut app, &ctx, "Over time");
    // The capacitor at the pin is not quite full yet.
    let text = circuit_shows(&mut app, &ctx, "2.45 V at 10.000 ms");
    assert!(text.contains("Voltage of A0") && text.contains("reads 502"), "{text}");
    // A pulse is LOW, HIGH and LOW again. In the middle it is HIGH.
    dialog_click(&mut app, &ctx, "HIGH");
    dialog_click(&mut app, &ctx, "Pulse");
    circuit_shows(&mut app, &ctx, "D7\nPulse");
    dialog_click(&mut app, &ctx, "Voltage of A0");
    dialog_click(&mut app, &ctx, "Voltage of D7");
    circuit_shows(&mut app, &ctx, "0 V at 10.000 ms");
    let middle = pos2(690., 755.);
    click(&mut app, &ctx, middle);
    let text = circuit_shows(&mut app, &ctx, "4.55 V at");
    assert!(!text.contains("reads"), "D7 has no analog input: {text}");
    // The table has no pulse, and shows the pin as before.
    dialog_click(&mut app, &ctx, "Values");
    circuit_shows(&mut app, &ctx, "D7\nHIGH");
    assert!(app.project == before && app.sound.requested_gain() == 0);
}

#[test]
fn small_windows_keep_problems_and_repairs_in_view() {
    let (_fixture, mut app, ctx) = circuit();
    for size in [vec2(900., 600.), vec2(640., 480.), vec2(1900., 1000.)] {
        let input = || RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
        let mut draw = || ctx.run(input(), |ctx| app.layout(ctx));
        draw();
        draw();
        let shapes: Vec<_> = text_shapes(draw()).collect();
        for expected in ["led", "Use 150 Ω"].into_iter().chain((size.x > 1000.).then_some("39 mA")) {
            let visible =
                shapes.iter().any(|(text, rect, clip)| text == expected && clip.expand(1.).contains_rect(*rect));
            assert!(visible, "{expected} at {size}: {shapes:#?}");
        }
        assert!(!shapes.iter().any(|(text, ..)| text.contains("use of widget ID")), "{size}");
        // A repair is close to its problem, however wide the window is.
        let place = |wanted: &str| shapes.iter().find(|(text, ..)| text == wanted).map(|(_, rect, _)| *rect);
        if let (Some(when), Some(repair)) = (place("D13 is HIGH"), place("Use 150 Ω")) {
            assert!(repair.left() - when.right() < 400., "{when:?} {repair:?} at {size}");
        }
    }
}

#[test]
fn a_sketch_has_no_circuit_and_an_empty_board_says_what_to_do() {
    let (_fixture, mut app, ctx) = circuit();
    app.replace(Project::new("Sketch"), false).unwrap();
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("Circuit\n") && app.monitor.tab == 0, "{text}");
    app.replace(Project::new("Circuit"), false).unwrap();
    dialog_click(&mut app, &ctx, "Circuit");
    circuit_shows(&mut app, &ctx, "Connect parts to the board");
}
