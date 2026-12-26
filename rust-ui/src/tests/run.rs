use super::*;

#[test]
fn simulator_setup_prompts_preserve_projects_and_match_protocol() {
    let (fixture, mut app, ctx) = desktop();
    let root = fixture.0.join("Uno");
    let original = app.project.clone();
    let status = setup::Status::inspect(Ok(root.clone()));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let initial = dialog_labels(&mut app, &ctx);
    assert!(initial.contains("Compiler setup") && initial.contains("Install compiler"));
    dialog_click(&mut app, &ctx, "Local files");
    let local = dialog_labels(&mut app, &ctx);
    assert!(local.contains("Browse…") && local.contains("Copy download list"));
    dialog_click(&mut app, &ctx, "Install compiler");
    assert!(!dialog_labels(&mut app, &ctx).contains("Enter an absolute folder path"));
    dialog_click(&mut app, &ctx, "Copy download list");
    assert!(dialog_labels(&mut app, &ctx).contains("List copied"));
    dialog_click(&mut app, &ctx, "Setup details");
    assert!(dialog_labels(&mut app, &ctx).contains("Tool folder"));
    dialog_click(&mut app, &ctx, "Setup details");
    dialog_click(&mut app, &ctx, "Select a folder or paste its path");
    frame(&mut app, &ctx, vec![Event::Text("relative".into())]);
    dialog_click(&mut app, &ctx, "Install compiler");
    assert!(dialog_labels(&mut app, &ctx).contains("Enter an absolute folder path"));
    dialog_click(&mut app, &ctx, "Online");
    let online = dialog_labels(&mut app, &ctx);
    assert!(online.contains("Install compiler") && !online.contains("Browse…"));
    dialog_click(&mut app, &ctx, "Local files");
    assert!(dialog_labels(&mut app, &ctx).contains("relative"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(!root.exists());
    create_dir(&root).unwrap();
    fs::create_dir(root.join("data")).unwrap();
    fs::write(embedded_lab::desktop::tool(&root, "arduino-cli"), []).unwrap();
    fs::write(root.join("data/package_index.json"), []).unwrap();
    let status = setup::Status::inspect(Ok(root.clone()));
    assert!(!status.ready(Family::Avr));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let damaged = dialog_labels(&mut app, &ctx);
    assert!(damaged.contains("ready is missing") && !damaged.contains("Install compiler"), "{damaged}");
    dialog_click(&mut app, &ctx, "Close");
    fs::write(root.join("ready"), []).unwrap();
    let status = setup::Status::inspect(Ok(root));
    assert!(status.ready(Family::Avr));
    app.dialog = Some(Dialog::Setup(Box::new(status)));
    let ready = dialog_labels(&mut app, &ctx);
    assert!(ready.contains("Installed") && !ready.contains("Install compiler"), "{ready}");
    dialog_click(&mut app, &ctx, "Code helper");
    assert!(dialog_labels(&mut app, &ctx).contains("Add code helper"));
    dialog_click(&mut app, &ctx, "Close");
    assert!(app.dialog.is_none() && !app.monitor.busy());
    assert!(app.project == original);
}

#[test]
fn live_circuit_master_volume_follows_output_pause_and_stop() {
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    app.monitor.sample = embedded_lab::desktop::Sample { adc_mv: None, ready: true, levels: 1 << 7, outputs: 0 };
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("Play buzzer") && text.contains("Undriven"), "{text}");
    assert_eq!(app.sound.requested_gain(), 0);
    app.monitor.sample.outputs |= 1 << 7;
    let text = dialog_labels(&mut app, &ctx);
    for s in ["A0", "RV1", "50%", "BZ1", "D7", "Sound"] {
        assert!(text.contains(s), "{s} missing in {text}");
    }
    dialog_click(&mut app, &ctx, "D7");
    assert!(dialog_labels(&mut app, &ctx).contains("Sounds when HIGH"));
    assert_eq!(app.sound.requested_gain(), 25);
    app.monitor.sample.levels &= !(1 << 7);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), 0);
    app.monitor.sample.levels |= 1 << 7;
    let control = |name| ctx.read_response(Id::new(name)).unwrap().rect.center();
    click(&mut app, &ctx, control("circuit-mute"));
    assert_eq!(app.sound.requested_gain(), 0);
    click(&mut app, &ctx, control("circuit-mute"));
    assert_eq!(app.sound.requested_gain(), 25);
    // Pointing at the speaker shows the slider, not at once, and leaving hides it a moment later.
    let speaker = control("circuit-mute");
    let settle = |app: &mut App, at: Pos2| {
        for _ in 0..25 {
            frame(app, &ctx, vec![Event::PointerMoved(at)]);
        }
        text_shapes(frame(app, &ctx, vec![])).find(|(label, ..)| label.ends_with('%') && label != "50%")
    };
    let away = pos2(700., 400.);
    settle(&mut app, away);
    let output = frame(&mut app, &ctx, vec![Event::PointerMoved(speaker)]);
    assert!(text_shapes(output).all(|(label, ..)| label != "25%"));
    let pct = settle(&mut app, speaker).expect("the slider").1;
    assert_eq!(pct.center().x.round(), speaker.x.round());
    let track = ctx.read_response(Id::new("circuit-volume")).unwrap().rect;
    // Down to 0 mutes, and a click brings back the volume from before.
    let drag = |app: &mut App, from: Pos2, to: Pos2| {
        frame(app, &ctx, vec![Event::PointerMoved(from), pointer(from, true)]);
        for step in 1..=5 {
            frame(app, &ctx, vec![Event::PointerMoved(from.lerp(to, step as f32 / 5.))]);
        }
        frame(app, &ctx, vec![pointer(to, false)]);
    };
    drag(&mut app, track.center(), track.center_bottom());
    assert_eq!(app.sound.requested_gain(), 0);
    click(&mut app, &ctx, speaker);
    let back = app.sound.requested_gain();
    assert_eq!(back, 25);
    let wheel =
        |y| Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0., y), modifiers: Modifiers::NONE };
    frame(&mut app, &ctx, vec![Event::PointerMoved(speaker), wheel(2.)]);
    settle(&mut app, speaker);
    let gain = app.sound.requested_gain();
    assert!((back + 9..=back + 11).contains(&gain), "{back} {gain}");
    // The slider stays while it is dragged, also outside of it.
    drag(&mut app, track.center(), pos2(track.center().x + 200., track.top() - 50.));
    assert_eq!(app.sound.requested_gain(), 100);
    let gain = 100;
    assert!(settle(&mut app, away).is_none());
    tool_click(&mut app, &ctx, "Pause");
    assert_eq!(app.sound.requested_gain(), 0);
    tool_click(&mut app, &ctx, "Pause");
    assert_eq!(app.sound.requested_gain(), gain);
    app.wiring = false;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), gain);
    app.monitor.contacts.stop = true;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sound.requested_gain(), 0);
}
