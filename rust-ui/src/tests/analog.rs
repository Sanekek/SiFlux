use super::*;

#[test]
#[ignore = "simulator avr: Analog example in the desktop, null audio"]
fn live_analog_window() {
    assert!(std::env::var_os("SIFLUX_TOOLS").is_some());
    let (_fixture, mut app, ctx) = desktop();
    app.new_project("Analog");
    let snapshot = app.project.snapshot(named("uno"), true, None).unwrap();
    app.start_build(&ctx, snapshot);
    let until = Instant::now() + Duration::from_secs(60);
    let wait = |app: &mut App, high: bool| {
        loop {
            app.monitor.poll(&ctx);
            assert!(app.monitor.busy() && Instant::now() < until, "{}", app.monitor.data);
            let state = app.monitor.sample;
            if state.ready && state.outputs & (1 << 7) != 0 && (state.levels & (1 << 7) != 0) == high {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut app, false);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(
        labels.contains("A0") && labels.contains("RV1") && labels.contains("50%") && labels.contains("BZ1"),
        "{labels}"
    );
    dialog_click(&mut app, &ctx, "D7");
    assert_eq!(app.monitor.contacts.adc["RV1"], 500);
    app.monitor.contacts.adc.insert("RV1".into(), 1000);
    wait(&mut app, true);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("D7\nSound\nBZ1") && labels.contains("Sounds when HIGH"), "{labels}");
    app.monitor.contacts.stop = true;
    while app.monitor.busy() {
        assert!(Instant::now() < until);
        app.monitor.poll(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.monitor.result["error"].is_null(), "{}", app.monitor.data);
}

#[test]
fn analog_examples_match_the_avr_board() {
    let (_fixture, mut app, _) = desktop();
    for board in embedded_lab::desktop::all_boards() {
        if embedded_lab::desktop::check_pin(board.id) != Some("D13") {
            continue;
        }
        app.new_project("Sketch");
        app.select_board(board).unwrap();
        app.new_project("Analog");
        assert_eq!(app.board(), board);
        app.project.snapshot(board, true, None).unwrap();
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["interactive"]["adc"]["mask"], 1);
        // The display needs 5 V, so its example stays on an Uno for the others.
        app.new_project("Matrix");
        let low = embedded_lab::desktop::low_voltage(&embedded_lab::desktop::wiring_kind(board.id).unwrap());
        assert_eq!(app.board(), if low { named("uno") } else { board });
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["interactive"]["devices"]["MATRIX1"]["grid"], "1x4", "{board}: {}", info["issue"]);
        // This one works everywhere, on other pins and with less voltage.
        app.new_project("Sketch");
        app.select_board(board).unwrap();
        app.new_project("OLED");
        assert_eq!(app.board(), board);
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["interactive"]["devices"]["OLED1"]["oled"], "0x3C", "{board}: {}", info["issue"]);
        app.new_project("LCD");
        assert_eq!(app.board(), if low { named("uno") } else { board });
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["interactive"]["devices"]["LCD1"]["lcd"], "0x27", "{board}: {}", info["issue"]);
    }
    app.new_project("Light");
    assert_eq!(app.board().id, "mega2560");
    app.project.snapshot(named("mega2560"), true, None).unwrap();
    assert_eq!(app.project.check().unwrap().unwrap()["interactive"]["adc"]["mask"], 1 << 15);
}

#[test]
fn esp_analog_examples_follow_every_profile_and_solve_standalone() {
    use embedded_lab::desktop::analog::{Analysis, Setting, analyze};
    use embedded_lab::desktop::{EspAdc, esp_adc_pin};
    let fixture = Fixture::new();
    let book = fixture.book();
    let boards: Vec<_> = embedded_lab::desktop::all_boards()
        .filter(|board| board.family() == Family::Esp32)
        .map(|board| board.id)
        .collect();
    assert!(!boards.is_empty());
    let mut checked_save = false;
    for board in &boards {
        let (pin, written) = match *board {
            // Its first channel is not at the edge.
            "xiao-c3" => (2, "D0".into()),
            "xiao-c6" => (0, "D0".into()),
            "xiao-s3" => (1, "D0".into()),
            // Here 1 is D1.
            "nano-esp32" => (1, "A0".into()),
            _ => {
                let pin = esp_adc_pin(board, EspAdc { unit: 1, channel: 0 }).unwrap();
                (pin, pin.to_string())
            }
        };
        for &(key, _) in crate::project::ESP_ANALOG_EXAMPLES {
            let mut project = Project::new_for(key, Some(board));
            let checked = project.check().unwrap().unwrap();
            assert_eq!(checked["ready"], true, "{board} {key}: {}", checked["issue"]);
            assert_eq!(checked["graph"]["parts"]["uno"], format!("ESP {board}"));
            assert_eq!(checked["interactive"]["adc"]["gpios"], json!([pin]));
            assert!(checked["interactive"]["inputs"].as_object().unwrap().is_empty());
            let source = &project.files[&project.main()];
            if key == "ESP32 Potentiometer" {
                assert!(source.contains(&format!("analogRead({written})")), "{board} {key}");
            }
            let bytes = serde_json::to_vec(&checked["graph"]).unwrap();
            let mut settings = std::collections::BTreeMap::new();
            if key == "ESP32 Potentiometer" {
                settings.insert("RV1".into(), Setting::Level(50.));
                let trace = analyze(&bytes, &settings, Analysis::Dc).unwrap();
                let net = trace.nets.iter().position(|net| net.contains(&format!("uno.GPIO{pin}"))).unwrap();
                let v = trace.samples.last().unwrap().volts[net];
                assert!((v - 1.65).abs() < 1e-4, "{board} {key}: {v}");
            } else {
                settings.insert("LDR1".into(), Setting::Level(50.));
                let trace = analyze(&bytes, &settings, Analysis::Dc).unwrap();
                let net = trace.nets.iter().position(|net| net.contains(&format!("uno.GPIO{pin}"))).unwrap();
                let v = trace.samples.last().unwrap().volts[net];
                assert!((v - 1.65).abs() < 1e-4, "{board} {key}: {v}");
            }
            assert_eq!(
                project.snapshot(named(board), true, None).unwrap().requirement,
                embedded_lab::desktop::Requirement::Esp
            );
            assert!(!project.snapshot(named(board), false, None).unwrap().simulate, "{board} {key}");
            if !checked_save {
                checked_save = true;
                project.rename("EspExample0").unwrap();
                book.save(&project, None).unwrap();
                let reopened = book.open("EspExample0").unwrap();
                assert_eq!(reopened, project);
                assert!(!reopened.standalone_only());
            }
        }
    }
    for board in [None, Some("uno"), Some("mega2560"), Some("unknown")] {
        let project = Project::new_for("ESP32 Potentiometer", board);
        assert_eq!(project.graph.unwrap()["parts"]["uno"], "ESP esp32");
    }
}

#[test]
fn the_circuit_tab_reads_analog_inputs_on_every_board() {
    let (_fixture, mut app, ctx) = desktop();
    app.panes.layout.output_height = Some(400.);
    app.select_board(named("esp32s3")).unwrap();
    app.new_project("ESP32 Potentiometer");
    assert_eq!(app.board().id, "esp32s3");
    sidebar_click(&mut app, &ctx, "Pin inspector");
    dialog_click(&mut app, &ctx, "GPIO1");
    let pins = dialog_labels(&mut app, &ctx);
    assert!(pins.contains("Analog input · analogRead") && pins.contains("ADC1 · Channel 0"), "{pins}");
    dialog_click(&mut app, &ctx, "Circuit");
    let text = circuit_shows(&mut app, &ctx, "1.65 V\n2048");
    assert!(text.contains("GPIO1\nRV1"), "{text}");

    let esp = |board: &str, parts: Value, wires: Value| {
        let mut project = Project::new_for("ESP32 Potentiometer", Some("esp32"));
        project.graph = Some(json!({"version":2,"parts":parts,"layout":{"uno":[0,0],"x":[300,0]},
            "properties":{"x":if parts["x"] == "Battery" { json!({"millivolts":6000}) } else { json!({"ohms":10000}) }},
            "wires":wires}));
        project.graph.as_mut().unwrap()["parts"]["uno"] = json!(format!("ESP {board}"));
        project
    };
    let pot = |board: &str, pin: &str| {
        let wires = json!([["uno.3V3", "x.2"], ["x.1", "uno.GND"], ["x.W", format!("uno.{pin}")]]);
        esp(board, json!({"x":"Potentiometer"}), wires)
    };
    for (project, pin, reads) in [
        (pot("esp32c3", "GPIO5"), "GPIO5", true),
        (pot("esp32", "GPIO36"), "GPIO36", true),
        // This pin has no ADC. In the middle a digital input can read either level.
        (pot("esp32", "GPIO23"), "GPIO23", false),
    ] {
        app.replace(project, false).unwrap();
        let text = circuit_shows(&mut app, &ctx, pin);
        let expected = if reads { "1.65 V\n2048" } else { "1.65 V\nunclear" };
        assert!(text.contains(expected), "{pin}: {text}");
    }
    for pin in ["GPIO23", "GPIO36"] {
        let wires = json!([[format!("uno.{pin}"), "x.+"], ["x.-", "uno.GND"]]);
        app.replace(esp("esp32", json!({"x":"Battery"}), wires), false).unwrap();
        let text = circuit_shows(&mut app, &ctx, "6 V\n");
        assert!(text.contains(&format!("{pin} gets 6 V. The limit is 3.6 V.")), "{text}");
    }
}

#[test]
fn standalone_marker_is_validated_hidden_and_cannot_run_check() {
    let (_fixture, mut app, ctx) = desktop();
    let project = Project::legacy_divider("esp32");
    assert!(project.standalone_only());
    let listed: Vec<_> = project.listed_files().map(|(name, _)| name.as_str()).collect();
    assert!(!listed.contains(&crate::project::STANDALONE_ANALOG));
    assert!(listed.contains(&"Untitled.ino") && listed.contains(&"AGENTS.md"));
    assert!(!project.firmware().any(|(name, _)| name == "AGENTS.md" || name == crate::project::STANDALONE_ANALOG));
    assert_eq!(project.firmware().count(), 1);
    let mut malformed = project.clone();
    malformed.files.insert(crate::project::STANDALONE_ANALOG.into(), "wrong".into());
    assert!(malformed.check().unwrap_err().to_string().contains("Invalid standalone Analog marker"));
    let mut avr = Project::new("Circuit");
    avr.files.insert(
        crate::project::STANDALONE_ANALOG.into(),
        project.files[crate::project::STANDALONE_ANALOG].clone(),
    );
    assert!(avr.check().unwrap_err().to_string().contains("requires an ESP circuit"));
    let mut no_graph = project.clone();
    no_graph.graph = None;
    assert!(no_graph.check().unwrap_err().to_string().contains("requires an ESP circuit"));

    for action in ["build", "none"] {
        let mut reply = answer();
        reply["action"] = json!(action);
        assert_eq!(project.response(&reply.to_string(), false, true).unwrap().action, action);
    }
    let mut check = answer();
    check["action"] = json!("check");
    assert!(project.response(&check.to_string(), false, true).is_err());
    let mut edit_marker = answer();
    edit_marker["files"] = json!([{"name": crate::project::STANDALONE_ANALOG, "text": "x"}]);
    assert!(project.response(&edit_marker.to_string(), false, true).is_err());

    app.replace(project, false).unwrap();
    assert!(app.agent.build.is_none());
    let mut check = answer();
    check["action"] = json!("check");
    assert!(app.receive_agent(&check.to_string()).is_err());
    assert!(app.agent.build.is_none() && !app.monitor.busy());
    let mut build = answer();
    build["action"] = json!("build");
    app.receive_agent(&build.to_string()).unwrap();
    assert_eq!(matches!(app.agent.build, Some((_, ref board, false)) if board.id == "esp32"), BUILDS_ESP32);
    app.agent.build = Some((app.project.clone(), app.board(), true));
    let error = app.trust_agent_build(ctx.clone()).unwrap_err().to_string();
    assert_eq!(error, crate::project::ESP_ADC_SIMULATION_LIMIT);
    assert!(!app.monitor.busy());

    app.agent.reset();
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("review", ctx.clone()).unwrap();
    assert_eq!(app.agent.activity().unwrap().scope, "esp32 · 2 files · wiring");
    finish_reply(&mut app, &ctx);
}

#[test]
fn standalone_esp_analog_rejects_every_live_ui_path_and_keeps_build_analog() {
    let (fixture, mut app, ctx) = desktop();
    fixture.install_tools();
    app.replace(Project::legacy_divider("esp32c3"), false).unwrap();
    let limit = crate::project::ESP_ADC_SIMULATION_LIMIT;
    let output = frame(&mut app, &ctx, vec![]);
    assert!(labels(output).contains(limit), "canvas hint should explain limit");
    let input = RawInput { events: vec![key(Key::F5, Modifiers::NONE)], ..Default::default() };
    let _ = ctx.run(input, |ctx| app.shortcuts(ctx));
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    app.notice.clear();
    frame(&mut app, &ctx, vec![]);
    let run = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, clip)| (text == "Run" && clip.contains_rect(rect)).then(|| rect.center()))
        .expect("Run toolbar button");
    click(&mut app, &ctx, run);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    let menu_click = |app: &mut App, ctx: &Context, menu: &str, item: &str| {
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, clip)| (text == menu && clip.contains_rect(rect)).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing menu {menu}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
        let pos = text_shapes(frame(app, ctx, vec![]))
            .find_map(|(text, rect, _)| (text == item).then(|| rect.center()))
            .unwrap_or_else(|| panic!("missing menu item {item}"));
        click(app, ctx, pos);
        frame(app, ctx, vec![]);
    };

    app.notice.clear();
    menu_click(&mut app, &ctx, "Project", "Run & Check");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    menu_click(&mut app, &ctx, "Project", "Sample pins and UART…");
    assert!(matches!(app.dialog, Some(Dialog::Sample)));
    let sample = dialog_labels(&mut app, &ctx);
    assert!(sample.contains(limit), "{sample}");
    dialog_click(&mut app, &ctx, "Observe only");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    app.notice.clear();
    app.dialog = Some(Dialog::Sample);
    let sample = dialog_labels(&mut app, &ctx);
    assert!(sample.contains("Pulse RV1 · GPIO0"), "{sample}");
    dialog_click(&mut app, &ctx, "Pulse RV1 · GPIO0");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, limit);
    assert!(app.dialog.is_none() && !app.monitor.busy());

    if BUILDS_ESP32 {
        menu_click(&mut app, &ctx, "Project", "Build");
        assert!(matches!(app.dialog, Some(Dialog::Build(ref b, _)) if !b.simulate));
        let build = dialog_labels(&mut app, &ctx);
        assert!(build.contains("Build only · standalone project"), "{build}");
        assert!(build.contains(limit), "{build}");
        dialog_click(&mut app, &ctx, "Cancel");
        assert!(app.dialog.is_none() && !app.monitor.busy());
    }

    frame(&mut app, &ctx, vec![]);
    dialog_click(&mut app, &ctx, "Circuit");
    circuit_shows(&mut app, &ctx, "1.65 V\n2048");
}

#[test]
fn esp_adc_pin_mode_round_trip() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new_for("ESP32 Potentiometer", Some("esp32")), false).unwrap();
    for action in ["Use digital · GPIO36", "Use ADC · GPIO36"] {
        frame(&mut app, &ctx, vec![]);
        let pos = app.canvas.test_pins["uno.GPIO36"];
        click(&mut app, &ctx, pos);
        frame(&mut app, &ctx, vec![]);
        dialog_click(&mut app, &ctx, action);
        let info = app.project.check().unwrap().unwrap();
        assert_eq!(info["ready"], true, "{}", info["issue"]);
        if action.starts_with("Use digital") {
            assert!(info["interactive"].get("adc").is_none());
            assert_eq!(info["interactive"]["inputs"]["RV1"]["pin"], 36);
        } else {
            assert_eq!(info["interactive"]["adc"]["gpios"], json!([36]));
            assert_eq!(info["interactive"]["adc"]["controls"]["RV1"], "Potentiometer");
        }
    }
}
