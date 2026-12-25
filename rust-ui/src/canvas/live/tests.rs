use super::*;
use crate::tests::{click_events, pointer};

struct Board {
    canvas: Canvas,
    contacts: Contacts,
    graph: Value,
    ctx: Context,
    size: Vec2,
    width: f32,
    sample: Sample,
}

impl Board {
    fn new(data: &str) -> Self {
        let ctx = Context::default();
        crate::theme::setup(&ctx);
        let graph = serde_json::from_str(data).unwrap();
        let mut canvas = Canvas::load(&graph).unwrap();
        canvas.pan = vec2(52., 40.);
        canvas.zoom = 1.2;
        let mut board = Self {
            canvas,
            graph,
            ctx,
            size: vec2(960., 660.),
            width: 300.,
            contacts: Contacts::default(),
            sample: Sample { ready: true, ..Default::default() },
        };
        board.frame(vec![]);
        board.frame(vec![]);
        board
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(input, |ctx| {
            self.canvas.inspector_visible = self.width > 0.;
            if self.sample.ready && self.canvas.inspector_visible {
                self.canvas.begin_live(&mut self.contacts);
                SidePanel::left("pins").exact_width(self.width).frame(Frame::NONE).show(ctx, |ui| {
                    self.canvas.pins(ui, self.sample, &mut self.contacts, false, &mut Default::default());
                });
            }
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                self.canvas.draw(ui, &mut self.graph, self.sample, false, &mut self.contacts);
            });
        });
        output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) => {
                    let r = Rect::from_min_size(t.pos, t.galley.size());
                    s.clip_rect.intersects(r).then(|| (t.galley.text().to_owned(), r))
                }
                _ => None,
            })
            .collect()
    }

    fn label(&mut self, name: &str) -> Rect {
        self.frame(vec![])
            .into_iter()
            .find(|(label, _)| label == name)
            .unwrap_or_else(|| panic!("Missing {name}"))
            .1
    }

    fn click(&mut self, pos: Pos2) {
        for event in click_events(pos) {
            self.frame(vec![event]);
        }
    }

    fn part(&self, id: &str) -> Pos2 {
        let bounds = Rect::from_min_max(pos2(self.width, 40.), self.size.to_pos2());
        let scale = self.canvas.zoom * (bounds.width() / 800.).min(bounds.height() / 410.);
        bounds.center() + self.canvas.pan + (self.canvas.diagram.parts[id].mid - pos2(400., 205.)) * scale
    }
}

#[test]
fn locate_hover_and_drag_leave_graph_and_editor_camera_intact() {
    let mut b = Board::new(include_str!("../../../../fixtures/analog.json"));
    let graph = b.graph.clone();
    let bz = b.label("D7");
    b.frame(vec![Event::PointerMoved(bz.center())]);
    assert_eq!(b.canvas.live.focus(), Some(1));
    let zoom = b.canvas.zoom;
    let rv = b.part("RV1");
    b.frame(vec![Event::PointerMoved(rv)]);
    assert_eq!(b.canvas.live.focus(), Some(0));
    let camera = (b.canvas.zoom, b.canvas.pan);
    b.frame(vec![pointer(rv, true)]);
    b.frame(vec![Event::PointerMoved(rv + vec2(70., 0.))]);
    assert_eq!(b.contacts.adc["RV1"], 850);
    assert_eq!(camera, (b.canvas.zoom, b.canvas.pan));
    b.frame(vec![pointer(rv + vec2(70., 0.), false)]);
    assert_eq!(b.canvas.live.selected, Some(0));
    let dock = Rect::from_min_size(Pos2::ZERO, vec2(b.width, b.size.y));
    let pct = b.label("85%");
    b.click(pos2(pct.left() - 2., pct.center().y));
    assert!(b.contacts.adc["RV1"] < 100);
    let pin = b.label("D7");
    b.click(pin.center());
    let locate = b.label("Locate");
    b.click(locate.center());
    assert_eq!(b.canvas.zoom, zoom);
    assert_eq!(b.canvas.live.selected, Some(1));
    assert!(b.part("BZ1").distance(pos2((dock.right() + b.size.x) * 0.5, dock.center().y + 20.)) < 0.1);
    b.width = 0.;
    b.frame(vec![]);
    assert!(!b.canvas.inspector_visible);
    b.sample = Sample::default();
    b.frame(vec![]);
    assert_eq!((b.canvas.zoom, b.canvas.pan), (1.2, vec2(52., 40.)));
    assert_eq!(b.graph, graph);
    assert!(b.canvas.selected.is_empty() && b.canvas.undo.is_empty());
}

#[test]
fn narrow_inspector_reveals_selected_output_and_preserves_switches() {
    let mut b = Board::new(include_str!("../../../../fixtures/multi.json"));
    b.size = vec2(610., 510.);
    b.width = 190.;
    b.frame(vec![]);
    b.frame(vec![]);
    let dock = Rect::from_min_size(Pos2::ZERO, vec2(b.width, b.size.y));
    assert_eq!(dock.width(), 190.);
    let red = b.part("red");
    assert!(red.x > dock.right());
    b.click(red);
    b.frame(vec![]);
    assert!(dock.contains(b.label("LED · Red").center()));
    assert_eq!(b.canvas.live.items[b.canvas.live.selected.unwrap()].id, "red");
    b.click(b.part("b"));
    assert!(b.contacts.closed(3));
    let a = b.part("a");
    b.frame(vec![Event::PointerMoved(a)]);
    b.frame(vec![pointer(a, true)]);
    assert!(b.contacts.closed(2));
    b.contacts.release();
    assert!(!b.contacts.closed(2) && b.contacts.closed(3));
    assert!(!b.canvas.changed);
}

#[test]
fn separate_analog_controls_and_momentary_contacts() {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","RV1":"Potentiometer","RV2":"Potentiometer","pb":"Pushbutton","sw":"Switch"},
        "layout":{"uno":[350,30],"RV1":[30,50],"RV2":[30,180],"pb":[180,50],"sw":[180,180]},
        "wires":[["RV1.1","uno.GND"],["RV1.2","uno.5V"],["RV1.W","uno.A0"],
        ["RV2.1","uno.GND"],["RV2.2","uno.5V"],["RV2.W","uno.A1"],["pb.A","RV1.W"],["pb.B","uno.GND"],["sw.A","RV2.W"],["sw.B","uno.GND"]]});
    let mut b = Board::new(&graph.to_string());
    assert_eq!(b.canvas.live.items[1].detail, "A1 · 10 kΩ");
    let second = b.part("RV2");
    b.frame(vec![Event::PointerMoved(second)]);
    b.frame(vec![pointer(second, true)]);
    b.frame(vec![Event::PointerMoved(second + vec2(140., 0.))]);
    b.frame(vec![pointer(second + vec2(140., 0.), false)]);
    assert_eq!(b.contacts.adc["RV2"], 1000);
    assert_eq!(b.contacts.adc["RV1"], 500);
    b.click(b.part("sw"));
    let pb = b.part("pb");
    b.frame(vec![Event::PointerMoved(pb)]);
    b.frame(vec![pointer(pb, true)]);
    assert_eq!(b.contacts.adc["pb"], 1000);
    b.contacts.release();
    assert_eq!(b.contacts.adc["pb"], 0);
    assert_eq!(b.contacts.adc["sw"], 1000);
    assert_eq!(b.graph, graph);
}

#[test]
fn analog_only_panel_shows_solver_voltage_and_code() {
    let mut b = Board::new(
        r#"{"version":2,"parts":{"uno":"AVR fio"},"layout":{"uno":[0,0]},"wires":[["uno.A7","uno.3V3"]]}"#,
    );
    let mut mv = [0; 16];
    mv[7] = 3300;
    b.sample.adc_mv = Some(mv);
    b.label("− ANALOG INPUTS · 3.3 V");
    let a7 = b.label("A7");
    b.label("3.30 V");
    b.click(a7.center());
    b.label("3.300 V  ·  ≈ 1023/1023");
}

#[test]
fn esp_dividers_show_native_codes_and_adjust_the_selected_control() {
    for (board, pin, code) in
        [("esp32", 36, "2048/4095"), ("esp32s2", 1, "4096/8191"), ("esp32c6", 0, "2048/4095")]
    {
        for (example, id, label) in
            [("ESP32 Potentiometer", "RV1", "Wiper"), ("ESP32 Photoresistor", "LDR1", "Light")]
        {
            let graph = crate::project::Project::new_for(example, Some(board)).graph.unwrap();
            let mut b = Board::new(&graph.to_string());
            let mut mv = [0; 16];
            mv[0] = 1650;
            b.sample.adc_mv = Some(mv);
            let gpio = b.label(&format!("GPIO{pin}"));
            b.label("1.65 V");
            let pct = b.label("50%");
            b.click(pos2(pct.left() - 2., pct.center().y));
            assert!(b.contacts.adc[id] < 100);
            b.click(gpio.center());
            b.label(label);
            b.label(&format!("1.650 V  ·  ≈ {code}"));
            assert_eq!(b.graph, graph);
        }
    }
}

#[test]
fn a_relay_lights_its_loads_and_sounds_its_buzzer() {
    let graph = json!({"version":2,
        "parts":{"uno":"Uno Rev3","K1":"Relay","M1":"DC motor","BZ1":"Buzzer","D1":"LED","R1":"Resistor"},
        "layout":{"uno":[350,30],"K1":[60,50],"M1":[60,250],"BZ1":[60,350],"D1":[600,50],"R1":[600,150]},
        "wires":[["K1.VCC","uno.5V"],["K1.IN","uno.D7"],["K1.GND","uno.GND"],["K1.COM","uno.5V"],
            ["K1.NO","M1.+"],["M1.-","uno.GND"],["K1.NO","BZ1.+"],["BZ1.-","uno.GND"],
            ["K1.NC","R1.1"],["R1.2","D1.A"],["D1.K","uno.GND"]]});
    let mut b = Board::new(&graph.to_string());
    let lit = |b: &Board, id: &str| {
        let live = Live { sample: b.sample, contacts: &b.contacts, loads: &b.canvas.live.loads.active };
        paint::symbol_state(&b.canvas.info, id, Some(live)).lit
    };
    let low = Sample { ready: true, outputs: 1 << 7, ..Default::default() };
    let high = Sample { levels: 1 << 7, ..low };
    for (sample, on) in [(low, false), (high, true), (low, false)] {
        b.sample = sample;
        b.frame(vec![]);
        assert_eq!([lit(&b, "K1"), lit(&b, "M1"), lit(&b, "BZ1"), lit(&b, "D1")], [on, on, on, !on]);
        assert_eq!(b.canvas.buzzer_active(sample), on);
    }
    // The buzzer is heard while the code covers the circuit.
    assert!(b.canvas.buzzer_active(high));
}

#[test]
fn an_rgb_led_lights_each_color_and_names_its_pins() {
    let graph = json!({"version":2,
        "parts":{"uno":"Uno Rev3","RGB1":"RGB LED","R1":"Resistor","R2":"Resistor"},
        "layout":{"uno":[350,30],"RGB1":[600,50],"R1":[60,50],"R2":[60,150]},
        "wires":[["R1.1","uno.D9"],["R1.2","RGB1.R"],["R2.1","uno.D10"],["R2.2","RGB1.G"],["RGB1.K","uno.GND"]]});
    let mut b = Board::new(&graph.to_string());
    b.sample = Sample { ready: true, outputs: 0b11 << 9, levels: 1 << 10, ..Default::default() };
    b.label("RGB1.R");
    b.label("RGB1.G");
    let live = Live { sample: b.sample, contacts: &b.contacts, loads: &b.canvas.live.loads.active };
    assert_eq!(paint::symbol_state(&b.canvas.info, "RGB1", Some(live)).colors, [false, true, false]);
    b.click(b.part("RGB1"));
    assert_eq!(b.canvas.live.items[b.canvas.live.selected.unwrap()].part, "RGB1");
}

#[test]
fn sliders_start_at_the_saved_level_and_stop_at_its_limits() {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","TH1":"Thermistor","R1":"Resistor"},
        "layout":{"uno":[350,30],"TH1":[60,50],"R1":[60,180]},
        "controls":{"TH1":{"level":{"start":20,"min":10,"max":60}}},
        "wires":[["R1.1","uno.5V"],["R1.2","TH1.1"],["TH1.1","uno.A0"],["TH1.2","uno.GND"]]});
    let mut b = Board::new(&graph.to_string());
    assert_eq!(b.contacts.adc["TH1"], 600);
    b.label("20 °C");
    let a0 = b.label("A0");
    b.click(a0.center());
    b.label("Temperature");
    b.label("20.0 °C");
    let sensor = b.part("TH1");
    b.frame(vec![Event::PointerMoved(sensor)]);
    b.frame(vec![pointer(sensor, true)]);
    b.frame(vec![Event::PointerMoved(sensor + vec2(100., 0.))]);
    assert_eq!(b.contacts.adc["TH1"], 850);
    b.frame(vec![Event::PointerMoved(sensor + vec2(400., 0.))]);
    assert_eq!(b.contacts.adc["TH1"], 1000);
    b.frame(vec![Event::PointerMoved(sensor - vec2(400., 0.))]);
    assert_eq!(b.contacts.adc["TH1"], 500);
    b.frame(vec![pointer(sensor, false)]);
    assert_eq!(b.graph, graph);
}

#[test]
fn a_servo_shows_its_angle_and_a_distance_sensor_slides() {
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","SERVO1":"Servo","SONAR1":"Distance sensor"},
        "layout":{"uno":[350,30],"SERVO1":[60,30],"SONAR1":[60,250]},
        "controls":{"SONAR1":{"level":{"start":100,"min":10,"max":210}}},
        "wires":[["SERVO1.VCC","uno.5V"],["SERVO1.SIG","uno.D9"],["SERVO1.GND","uno.GND"],
            ["SONAR1.VCC","uno.5V"],["SONAR1.TRIG","uno.D7"],["SONAR1.ECHO","uno.D8"],["SONAR1.GND","uno.GND"]]});
    let mut b = Board::new(&graph.to_string());
    assert_eq!(b.contacts.adc, [("SONAR1".to_owned(), 980)].into(), "a servo has no slider");
    for text in ["No pulses", "Idle", "100 cm", "SONAR1.TRIG", "SONAR1.ECHO"] {
        b.label(text);
    }
    let d8 = b.label("D8");
    b.click(d8.center());
    for text in ["Distance", "100.0 cm", "Not triggered yet"] {
        b.label(text);
    }
    let reading = |signal, degrees| embedded_lab::desktop::Reading { signal, degrees };
    b.contacts.readings =
        [("SERVO1".into(), reading(Signal::Good(1008.), 45.)), ("SONAR1".into(), reading(Signal::Bad(4.), 0.))]
            .into();
    b.label("45°");
    b.label("Short");
    b.label("Trigger of 4 µs is too short");
    let d9 = b.label("D9");
    b.click(d9.center());
    b.label("45° · 1008 µs");
    let live = Live { sample: b.sample, contacts: &b.contacts, loads: &b.canvas.live.loads.active };
    let state = |id| paint::symbol_state(&b.canvas.info, id, Some(live));
    assert_eq!((state("SERVO1").lit, state("SERVO1").degrees), (true, 45.));
    assert!(!state("SONAR1").lit && (state("SONAR1").setting.unwrap() - 98. / 398.).abs() < 1e-6);

    let sensor = b.part("SONAR1");
    b.frame(vec![Event::PointerMoved(sensor)]);
    b.frame(vec![pointer(sensor, true)]);
    b.frame(vec![Event::PointerMoved(sensor + vec2(50., 0.))]);
    assert_eq!(b.contacts.adc["SONAR1"], 1480);
    b.frame(vec![Event::PointerMoved(sensor + vec2(400., 0.))]);
    assert_eq!(b.contacts.adc["SONAR1"], 2080);
    b.frame(vec![pointer(sensor, false)]);
    b.click(b.part("SERVO1"));
    assert_eq!(b.contacts.adc.len(), 1);
    assert_eq!(b.graph, graph);
}

#[test]
fn displays_show_their_dots_and_say_what_is_wrong() {
    use embedded_lab::desktop::display::Picture::Matrix;
    use embedded_lab::desktop::display::matrix::{Module, Picture, State};
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","M1":"LED matrix","M2":"LED matrix"},
        "layout":{"uno":[700,30],"M1":[371,30],"M2":[371,250]},
        "properties":{"M1":{"grid":"1x2"},"M2":{"grid":"2x2 snake"}},
        "wires":[["M1.VCC","uno.5V"],["M1.GND","uno.GND"],["M2.VCC","uno.5V"],["M2.GND","uno.GND"],
            ["M1.CLK","uno.D13"],["M1.DIN","uno.D11"],["M1.CS","uno.D10"],
            ["M2.CLK","uno.D13"],["M2.DIN","uno.D11"],["M2.CS","uno.D9"]]});
    let mut b = Board::new(&graph.to_string());
    assert!(b.contacts.adc.is_empty(), "a display has no slider");
    for text in ["M1.DIN, M2.DIN", "M1.CLK, M2.CLK", "M1.CS", "M2.CS", "No data", "M1  1x2", "M2  2x2 snake"] {
        b.label(text);
    }
    let modules = vec![Module { rows: [0x81; 8], brightness: 0.5 }, Module::default()];
    let first = Picture { modules: modules.clone(), state: State::On(0.09) };
    let second = Picture { modules: vec![Module::default(); 4], state: State::Asleep };
    b.contacts.pictures = [("M1".into(), Matrix(first)), ("M2".into(), Matrix(second))].into();
    b.label("On");
    let check = b.label("Check");
    b.click(pos2(check.left() - 60., check.center().y));
    b.label("Still shut down. Write 1 to register 12");
    let live = Live { sample: b.sample, contacts: &b.contacts, loads: &b.canvas.live.loads.active };
    assert_eq!(paint::symbol_state(&b.canvas.info, "M1", Some(live)).modules, modules);
    // Without a run, all LEDs are dark.
    let idle = paint::symbol_state(&b.canvas.info, "M2", None);
    assert_eq!((idle.modules, idle.grid.unwrap().to_string()), (vec![], "2x2 snake".into()));
    b.click(b.part("M1") - vec2(60., 0.));
    assert_eq!(b.canvas.live.items[b.canvas.live.focus().unwrap()].part, "M1");
    assert_eq!(b.graph, graph);
}

#[test]
fn i2c_displays_name_the_pins_of_their_board() {
    use embedded_lab::desktop::display::{Picture, Silence, oled};
    let graph = json!({"version":2,"parts":{"uno":"Uno Rev3","O1":"OLED display","O2":"OLED display"},
        "layout":{"uno":[900,30],"O1":[371,30],"O2":[371,300]},"properties":{"O2":{"address":"0x3D"}},
        "wires":[["O1.VCC","uno.5V"],["O1.GND","uno.GND"],["O2.VCC","uno.5V"],["O2.GND","uno.GND"],
            ["O1.SDA","uno.A4"],["O1.SCL","uno.A5"],["O2.SDA","uno.A4"],["O2.SCL","uno.A5"]]});
    let mut b = Board::new(&graph.to_string());
    assert_eq!(b.canvas.live.items[1].detail, "SDA A4 · SCL A5 · 0x3D");
    for text in ["O1.SDA, O2.SDA", "O1.SCL, O2.SCL", "O1  0x3C", "O2  0x3D", "No data"] {
        b.label(text);
    }
    assert!(b.canvas.pin_plan().contains("O1 SDA A4 I2C"), "{}", b.canvas.pin_plan());
    let picture = |state| Picture::Oled(oled::Picture { rows: Box::new([1; 64]), brightness: 1., state });
    let wrong = oled::State::Silent(Silence::Elsewhere { asked: 0x3c, own: 0x3d });
    b.contacts.pictures = [("O1".into(), picture(oled::State::On)), ("O2".into(), picture(wrong))].into();
    // Both share the pins, so the one with a problem comes first, and a row tells about each.
    let check = b.label("Check");
    b.click(pos2(check.left() - 60., check.center().y));
    b.label("O1 · On");
    b.label("O2 · The sketch calls 0x3C, this display is 0x3D");
    b.click(b.part("O2") + vec2(0., 20.));
    assert_eq!(b.canvas.live.items[b.canvas.live.focus().unwrap()].part, "O2");
    let live = Live { sample: b.sample, contacts: &b.contacts, loads: &b.canvas.live.loads.active };
    assert_eq!(*paint::symbol_state(&b.canvas.info, "O1", Some(live)).screen.unwrap().picture.rows, [1; 64]);
    assert!(paint::symbol_state(&b.canvas.info, "O1", None).screen.is_none());
}
