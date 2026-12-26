use super::*;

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
