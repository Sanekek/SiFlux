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
                    self.canvas.pins(
                        ui,
                        self.sample,
                        &mut self.contacts,
                        false,
                        &mut Default::default(),
                        &mut Default::default(),
                    );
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
    b.label("85.0%");
    let dock = Rect::from_min_size(Pos2::ZERO, vec2(b.width, b.size.y));
    let slider = b.label("Wiper");
    b.click(pos2(dock.left() + 26., slider.center().y + 23.));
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
    assert!(dock.contains(b.label("red · D13 · Red").center()));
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
    b.label("ADC inputs · 3.3 V reference");
    b.label("A7");
    b.label("3.300 V");
    b.label("≈ 1023/1023");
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
            b.label(&format!("GPIO{pin}"));
            b.label("1.650 V");
            b.label(&format!("≈ {code}"));
            let slider = b.label(label);
            let dock = Rect::from_min_size(Pos2::ZERO, vec2(b.width, b.size.y));
            b.click(pos2(dock.left() + 26., slider.center().y + 23.));
            assert!(b.contacts.adc[id] < 100);
            assert_eq!(b.graph, graph);
        }
    }
}
