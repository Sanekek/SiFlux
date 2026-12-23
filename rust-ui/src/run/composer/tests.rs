use super::*;

struct Desk {
    ctx: Context,
    composer: Composer,
    sent: Vec<Vec<u8>>,
    unavailable: Option<&'static str>,
}

impl Desk {
    fn new() -> Self {
        let ctx = Context::default();
        crate::theme::setup(&ctx);
        let mut desk = Self { ctx, composer: Composer::default(), sent: vec![], unavailable: None };
        desk.frame(vec![], true);
        desk.click("Message", true);
        desk
    }

    /// Draws the line and returns its texts.
    fn frame(&mut self, events: Vec<Event>, accept: bool) -> Vec<(String, Rect)> {
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(620., 200.)));
        let Self { ctx, composer, sent, unavailable } = self;
        let out = ctx.run(RawInput { screen_rect, events, ..Default::default() }, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let line = ui.max_rect().with_min_y(200. - COMPOSER);
                composer.show(&mut pane(ui, line, "line"), false, *unavailable, true, |bytes| {
                    sent.push(bytes.to_vec());
                    accept
                });
            });
        });
        let texts = out.shapes.into_iter().filter_map(|s| match s.shape {
            Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        });
        texts.collect()
    }

    fn click(&mut self, name: &str, accept: bool) {
        let at = self.ctx.read_response(Id::new(("serial", false, name))).unwrap().rect.center();
        self.click_at(at, accept);
    }

    fn click_at(&mut self, at: Pos2, accept: bool) {
        for event in crate::tests::click_events(at) {
            self.frame(vec![event], accept);
        }
    }

    fn write(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.into())], true);
        self.frame(vec![], true);
    }

    fn press(&mut self, key: Key, accept: bool) {
        let modifiers = Modifiers::NONE;
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }], accept);
    }

    fn shows(&mut self, text: &str) -> bool {
        self.frame(vec![], true).iter().any(|(shown, _)| shown == text)
    }

    fn choose(&mut self, from: &str, to: &str) {
        for text in [from, to] {
            self.frame(vec![], true);
            let texts = self.frame(vec![], true);
            let at = texts.iter().find(|(shown, _)| shown == text).expect(text).1.center();
            self.click_at(at, true);
        }
    }
}

#[test]
fn a_message_goes_out_once_and_stays_when_it_cannot() {
    let mut desk = Desk::new();
    assert!(desk.shows("Send a message") && desk.shows("\\n") && !desk.shows("Enter ↵"));
    desk.write("µ");
    assert!(desk.shows("Enter ↵"));
    desk.press(Key::Enter, true);
    assert!(desk.composer.message.is_empty() && desk.composer.typing);
    desk.choose("\\n", "Both");
    assert!(desk.composer.typing && desk.shows("\\r\\n"));
    desk.write("next");
    desk.click("Send", false);
    assert_eq!(desk.composer.message, "next");
    desk.press(Key::Enter, true);
    // An empty line is a message too, but nothing at all is not.
    desk.press(Key::Enter, true);
    desk.choose("\\r\\n", "Nothing");
    desk.press(Key::Enter, true);
    assert_eq!(desk.sent, ["µ\n".as_bytes(), b"next\r\n", b"next\r\n", b"\r\n"]);
}

#[test]
fn a_long_message_is_kept_whole_and_not_sent() {
    let mut desk = Desk::new();
    let long = "µ".repeat(150);
    desk.write(&long);
    assert!(desk.shows("300 / 254") && !desk.shows("Enter ↵"));
    desk.press(Key::Enter, true);
    assert_eq!(desk.composer.message, long);
    desk.composer.message = "µ".repeat(127);
    desk.press(Key::Enter, true);
    assert_eq!(desk.sent.len(), 1);
    assert_eq!(desk.sent[0].len(), 255);
}

#[test]
fn a_message_waits_until_the_sketch_can_take_it() {
    let mut desk = Desk::new();
    desk.unavailable = Some("Waiting");
    assert!(desk.shows("Waiting"));
    desk.write("soon");
    desk.press(Key::Enter, true);
    desk.click("Send", true);
    assert!(desk.sent.is_empty() && desk.composer.message == "soon");
    desk.unavailable = None;
    desk.frame(vec![], true);
    desk.click("Message", true);
    desk.press(Key::Enter, true);
    assert_eq!(desk.sent, [b"soon\n"]);
}

#[test]
fn up_and_down_bring_back_messages_and_the_draft() {
    let mut desk = Desk::new();
    for message in ["one", "two", "one"] {
        desk.write(message);
        desk.press(Key::Enter, true);
    }
    desk.write("draft");
    let walk = |desk: &mut Desk, keys: &[Key]| {
        keys.iter().for_each(|key| desk.press(*key, true));
        desk.composer.message.clone()
    };
    assert_eq!(walk(&mut desk, &[Key::ArrowUp]), "one");
    assert_eq!(walk(&mut desk, &[Key::ArrowUp, Key::ArrowUp, Key::ArrowUp]), "two");
    assert_eq!(walk(&mut desk, &[Key::ArrowDown, Key::ArrowDown, Key::ArrowDown]), "draft");
    // Writing goes on at the end, and an edited message is a new draft.
    assert_eq!(walk(&mut desk, &[Key::ArrowUp, Key::ArrowUp]), "two");
    desk.write("!");
    assert_eq!(walk(&mut desk, &[Key::ArrowUp, Key::ArrowDown]), "two!");
}

#[test]
fn the_line_is_brighter_under_the_pointer_until_it_is_used() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut composer = Composer::default();
    let mut frame = |events, live| {
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(620., COMPOSER)));
        let out = ctx.run(RawInput { screen_rect, events, ..Default::default() }, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                composer.show(ui, false, None, live, |_| true);
            });
        });
        let hover = Color32::from_white_alpha(6);
        let lit = out.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == hover));
        // Only the separator, whether the line is in use or not.
        let line = |s: &epaint::ClippedShape| match s.shape {
            Shape::LineSegment { points, stroke } if points.iter().all(|p| p.y == 0.5) => Some(stroke),
            _ => None,
        };
        assert_eq!(out.shapes.iter().filter_map(line).collect::<Vec<_>>(), [SEP]);
        lit
    };
    let [over, down, up] = crate::tests::click_events(pos2(200., COMPOSER / 2.));
    frame(vec![], true);
    assert!(!frame(vec![], true));
    frame(vec![over.clone()], true);
    assert!(frame(vec![], true));
    frame(vec![down], true);
    frame(vec![up], true);
    assert!(!frame(vec![], true), "in use");
    frame(vec![], false);
    assert!(!frame(vec![over], false), "nothing to write to");
}
