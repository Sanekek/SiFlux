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

/// Opens the menu of a pin by the word it shows, and chooses `to`.
fn choose(app: &mut App, ctx: &Context, from: &str, to: &str) {
    let mut at = place(app, ctx, from);
    if from == "HIGH" {
        // An output has its menu beside the switch.
        at.x += 33.;
    }
    click(app, ctx, at);
    let option = text_shapes(frame(app, ctx, vec![])).filter(|(shown, ..)| shown == to).last().unwrap();
    click(app, ctx, option.1.center());
}

/// Where a text of the bottom panel is.
fn place(app: &mut App, ctx: &Context, text: &str) -> Pos2 {
    frame(app, ctx, vec![]);
    let found = text_shapes(frame(app, ctx, vec![]));
    // The sidebar goes down beside the panel.
    let side = app.panes.layout.left_width.unwrap_or_default();
    let mut places = found.filter(|(shown, rect, clip)| {
        shown == text && rect.top() > BELOW && rect.left() > side && clip.intersects(*rect)
    });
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
fn the_circuit_tab_warns_about_pins_that_stop_an_esp8266_from_starting() {
    let mut project = Project::new("Circuit");
    project.board = Some(named("d1-mini"));
    project.graph = Some(json!({"version":2,
        "parts":{"uno":"ESP d1-mini","btn":"Pushbutton","pot":"Potentiometer"},
        "layout":{"uno":[60,40],"btn":[470,330],"pot":[470,200]},
        "wires":[["btn.A","uno.GPIO0"],["btn.B","uno.GND"],["pot.1","uno.3V3"],["pot.2","uno.GND"],
            ["pot.W","uno.A0"]]}));
    let (_fixture, mut app, ctx) = tall();
    app.replace(project.clone(), false).unwrap();
    circuit_shows(&mut app, &ctx, "Circuit\n1");
    dialog_click(&mut app, &ctx, "Circuit");
    let text = circuit_shows(&mut app, &ctx, "The board may not start with 0 V at D3 (GPIO0) when btn is closed.");
    assert!(text.contains("Use another pin, for example D1 (GPIO5)."), "{text}");
    // The row has the short name. The divider on the board takes a little of the 1.65 V at A0.
    assert!(text.lines().any(|line| line == "D3") && text.lines().any(|line| line == "523"), "{text}");

    // The same dial is too much for a module.
    let graph = project.graph.as_mut().unwrap();
    graph["parts"]["uno"] = json!("ESP esp8266");
    graph["wires"][0][1] = json!("uno.GPIO5");
    project.board = Some(named("esp8266"));
    app.replace(project, false).unwrap();
    circuit_shows(&mut app, &ctx, "The limit is 1 V.");
}

#[test]
fn the_circuit_tab_finds_problems_and_repairs_each_in_one_step() {
    let (_fixture, mut app, ctx) = tall();
    app.replace(kit(), false).unwrap();
    // The number of problems is there before anyone opens the tab.
    circuit_shows(&mut app, &ctx, "Circuit\n2");
    dialog_click(&mut app, &ctx, "Circuit");
    let text = circuit_shows(&mut app, &ctx, "Use 150 Ω");
    // The pin, its resistor and the LED take the same current, so they share a row. The worst problem
    // is at the bottom without a click.
    for expected in [
        "D13\nled\nLOW\nHIGH\n",
        "4.02 V\n39 mA\n39 mA\n130 %",
        "led gets 39 mA when D13 is HIGH. The limit is 30 mA. Use 150 Ω for r1.",
        "Not wired",
    ] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    assert!(!text.contains("Ideal parts"), "{text}");
    // The two views are at the right edge of the panel.
    let (values, over_time) = (place(&mut app, &ctx, "Values"), place(&mut app, &ctx, "Over time"));
    assert!(values.x < over_time.x && over_time.x > place(&mut app, &ctx, "Circuit").x + 200.);
    click_below(&mut app, &ctx, "Use 150 Ω");
    assert_eq!(value(&app, "/properties/r1/ohms"), 150);
    let text = circuit_shows(&mut app, &ctx, "17.3 mA");
    assert!(!text.contains("Circuit\n2") && !text.contains("Use 150 Ω"), "{text}");
    click_below(&mut app, &ctx, "Connect to GND");
    assert!(value(&app, "/wires").as_array().unwrap().contains(&json!(["btn.B", "uno.GND"])));
    let text = circuit_shows(&mut app, &ctx, "All pins together give 17.3 mA of 200 mA. 5V supplies");
    assert!(!text.contains("Not wired"), "{text}");
    for _ in 0..2 {
        tool_click(&mut app, &ctx, "Undo");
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
    click_below(&mut app, &ctx, "LOW");
    // The LED is dark now. Its highest value stays.
    circuit_shows(&mut app, &ctx, "0 V\n0 A\n39 mA\n0 %");
    click_below(&mut app, &ctx, "HIGH");
    circuit_shows(&mut app, &ctx, "4.02 V\n39 mA");
    choose(&mut app, &ctx, "HIGH", "Input");
    let text = circuit_shows(&mut app, &ctx, "D13\nled\nInput\n");
    assert!(!text.contains("Circuit\n2"), "an input drives nothing: {text}");
    // The menu only tells what a pin is. Its level has a switch.
    choose(&mut app, &ctx, "Input", "Output");
    circuit_shows(&mut app, &ctx, "D13\nled\nLOW\nHIGH\n");
    choose(&mut app, &ctx, "HIGH", "Input");
    circuit_shows(&mut app, &ctx, "D13\nled\nInput\n");
    // The pin of a button has the same switch when it is an output.
    choose(&mut app, &ctx, "Pull-up", "Output");
    circuit_shows(&mut app, &ctx, "D2\nbtn\nLOW\nHIGH\n");
    choose(&mut app, &ctx, "HIGH", "Pull-up");
    circuit_shows(&mut app, &ctx, "D2\nbtn\nPull-up");
    // A pin that floats is told what to do, and only the sketch can do that for real.
    choose(&mut app, &ctx, "Pull-up", "Input");
    let text = circuit_shows(&mut app, &ctx, "Nothing sets the voltage of D2");
    assert!(!text.contains("Pull-up"), "{text}");
    click_below(&mut app, &ctx, "Use pull-up");
    let text = circuit_shows(&mut app, &ctx, "D2\nbtn\nPull-up");
    assert!(!text.contains("Nothing sets"), "{text}");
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
    assert!(!circuit_shows(&mut app, &ctx, "Use 150 Ω").contains("Kingbright"));
    click_below(&mut app, &ctx, "led");
    let text = circuit_shows(&mut app, &ctx, "Kingbright");
    // The advice is the same for the pin and the LED, so it is there once.
    for expected in [
        "led gets 39 mA when D13 is HIGH. The limit is 30 mA. Use 150 Ω for r1.\n",
        "D13 gives 39 mA when D13 is HIGH. Up to 20 mA is recommended.\n",
        "D13 → r1 → led · Highest 39 mA (D13 is HIGH) · A at 2.19 V · K at 0 V · Recommended 20 mA · Maximum 30 mA",
        "r1 71.6 mW of 250 mW",
    ] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    click_below(&mut app, &ctx, "Ask");
    let question = "led gets 39 mA when D13 is HIGH. The limit is 30 mA. D13 gives 39 mA when D13 is HIGH. Up \
        to 20 mA is recommended. What should I change?";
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
    let row = place(&mut app, &ctx, "130 %");
    frame(&mut app, &ctx, vec![Event::PointerMoved(row)]);
    frame(&mut app, &ctx, vec![]);
    let wide =
        colors(&mut app).iter().filter(|stroke| stroke.color == amber).map(|stroke| stroke.width).sum::<f32>();
    let narrow = shown.iter().filter(|stroke| stroke.color == amber).map(|stroke| stroke.width).sum::<f32>();
    assert!(wide > narrow, "the pin under the pointer stands out");
    // Clicking a row selects the part, whose properties open beside the drawing.
    click_below(&mut app, &ctx, "led");
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("led\nLED") && text.contains("Kingbright"), "{text}");
    // A second click takes that back.
    click_below(&mut app, &ctx, "led");
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("led\nLED") && !text.contains("Kingbright"), "{text}");
    // And a click on a pin in the drawing opens its row.
    let pin = app.canvas.test_pins["uno.D13"];
    click(&mut app, &ctx, pin);
    let text = circuit_shows(&mut app, &ctx, "D13 gives 39 mA when D13 is HIGH.");
    assert!(text.contains("Kingbright"), "{text}");
    // In another tab the drawing stays as it was.
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    click_below(&mut app, &ctx, "Build");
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
    click_below(&mut app, &ctx, "Use 150 Ω");
    click_below(&mut app, &ctx, "LOW");
    click_below(&mut app, &ctx, "Pull-up");
    let text = dialog_labels(&mut app, &ctx);
    assert_eq!(text.matches("Pull-up").count(), 1, "the menu stays closed: {text}");
    assert!(app.project == before && text.contains("39 mA\n130 %"), "{text}");
    // Both work again afterwards.
    app.monitor = Monitor::initial(true);
    app.monitor.tab = crate::run::CIRCUIT;
    click_below(&mut app, &ctx, "led");
    click_below(&mut app, &ctx, "Use 150 Ω");
    assert_eq!(value(&app, "/properties/r1/ohms"), 150);
}

#[test]
fn values_over_time_show_pulses_and_the_reading_at_the_cursor() {
    let (_fixture, mut app, ctx) = tall();
    app.new_project("Analog");
    let before = app.project.clone();
    dialog_click(&mut app, &ctx, "Circuit");
    circuit_shows(&mut app, &ctx, "2.5 V\n512");
    dialog_click(&mut app, &ctx, "Over time");
    // The capacitor at the pin is not quite full yet.
    let text = circuit_shows(&mut app, &ctx, "2.45 V at 10.000 ms");
    assert!(text.contains("Voltage of A0") && text.contains("reads 502"), "{text}");
    // A pulse is LOW, HIGH and LOW again. In the middle it is HIGH.
    choose(&mut app, &ctx, "HIGH", "Pulse");
    circuit_shows(&mut app, &ctx, "D7\nBZ1\nPulse");
    dialog_click(&mut app, &ctx, "Voltage of A0");
    dialog_click(&mut app, &ctx, "Voltage of D7");
    circuit_shows(&mut app, &ctx, "0 V at 10.000 ms");
    let middle = pos2(809., 755.);
    click(&mut app, &ctx, middle);
    let text = circuit_shows(&mut app, &ctx, "4.55 V at");
    assert!(!text.contains("reads"), "D7 has no analog input: {text}");
    // The table has no pulse, and shows the pin as before.
    dialog_click(&mut app, &ctx, "Values");
    circuit_shows(&mut app, &ctx, "D7\nBZ1\nLOW\nHIGH");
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
        for expected in ["led", "Use 150 Ω"].into_iter().chain((size.x > 1000.).then_some("130 %")) {
            let visible =
                shapes.iter().any(|(text, rect, clip)| text == expected && clip.expand(1.).contains_rect(*rect));
            let near = shapes.iter().filter(|(_, rect, _)| rect.top() > size.y / 2.).collect::<Vec<_>>();
            assert!(visible, "{expected} at {size}: {near:?}");
        }
        assert!(!shapes.iter().any(|(text, ..)| text.contains("use of widget ID")), "{size}");
        // A part is close to its pin, however wide the window is.
        let place = |wanted: &str| shapes.iter().find(|(text, ..)| text == wanted).map(|(_, rect, _)| *rect);
        let (pin, part) = (place("D13").unwrap(), place("led").unwrap());
        assert!(part.left() - pin.right() < 170., "{pin:?} {part:?} at {size}");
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

/// A keypad column, a dimmer without a pin, two LEDs on one pin, and a part without wires.
fn mixed() -> Project {
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,
        "parts":{"uno":"Uno Rev3","r1":"Resistor","r2":"Resistor","red":"LED","blue":"LED","k1":"Pushbutton",
            "k2":"Pushbutton","dim":"Potentiometer","lamp":"LED","spare":"Buzzer"},
        "layout":{"uno":[60,40],"r1":[420,20],"r2":[420,80],"red":[620,20],"blue":[620,80],"k1":[420,140],
            "k2":[420,200],"dim":[420,260],"lamp":[620,260],"spare":[620,330]},
        "properties":{"r1":{"ohms":330},"r2":{"ohms":330},"dim":{"ohms":1000}},
        "wires":[["uno.D3","r1.1"],["uno.D3","r2.1"],["r1.2","red.A"],["r2.2","blue.A"],["red.K","uno.GND"],
            ["blue.K","uno.GND"],["uno.D2","k1.A"],["uno.D2","k2.A"],["k1.B","uno.GND"],["k2.B","uno.GND"],
            ["uno.5V","dim.1"],["dim.W","lamp.A"],["dim.2","uno.GND"],["lamp.K","uno.GND"]]}));
    project
}

#[test]
fn every_part_has_a_row_and_every_switch_is_there_once() {
    let (_fixture, mut app, ctx) = tall();
    app.replace(mixed(), false).unwrap();
    dialog_click(&mut app, &ctx, "Circuit");
    let text = circuit_shows(&mut app, &ctx, "Not wired");
    // The pin gives the sum, and each way from it takes its share.
    for expected in
        ["D3\ntogether\nLOW\nHIGH\n", "\nred\n", "\nblue\n", "\nlamp\n", "\nspare\nNot wired", "D2\nk1\nPull-up"]
    {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
    assert_eq!((text.matches("\nOpen\nClosed").count(), text.matches("50%").count()), (2, 1), "{text}");
    // The second button has the pin of the first. Either of them pulls it LOW.
    let mut closed = text_shapes(frame(&mut app, &ctx, vec![])).filter(|(text, ..)| text == "Closed");
    let second = closed.nth(1).unwrap().1.center();
    assert!(circuit_shows(&mut app, &ctx, "5 V\nHIGH").contains("Pull-up"));
    click(&mut app, &ctx, second);
    circuit_shows(&mut app, &ctx, "0 V\nLOW");
    // Moving the slider of a part without a pin changes its LED only.
    click_below(&mut app, &ctx, "lamp");
    let text = circuit_shows(&mut app, &ctx, "Kingbright");
    assert!(text.contains("Highest") && !text.contains("→ lamp"), "{text}");
}

#[test]
fn wide_panels_show_outputs_and_inputs_side_by_side() {
    let (_fixture, mut app, ctx) = circuit();
    let mut top = |width: f32, name: &str| {
        let input = || RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 900.))),
            ..Default::default()
        };
        let mut draw = || text_shapes(ctx.run(input(), |ctx| app.layout(ctx))).collect::<Vec<_>>();
        draw();
        let shapes = draw();
        let place = shapes.iter().rev().find(|(text, rect, _)| text == name && rect.top() > BELOW);
        place.unwrap_or_else(|| panic!("missing {name} at {width}")).1.min
    };
    let (output, input) = (top(1900., "Output"), top(1900., "State"));
    assert!((output.y - input.y).abs() < 0.1 && input.x > output.x + 500., "{output:?} {input:?}");
    let (output, input) = (top(1000., "Output"), top(1000., "State"));
    assert!(input.y > output.y + 20., "{output:?} {input:?}");
}
