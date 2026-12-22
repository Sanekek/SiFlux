use super::*;

#[test]
fn project_round_trip_and_conflict() {
    let fixture = Fixture::new();
    let book = fixture.book();
    assert!(Book::new(&fixture.root()).is_err());
    let mut p = Project::new("RGB");
    p.rename("Lights").unwrap();
    p.files.insert("extra.h".into(), "// µ\r\n".into());
    book.save(&p, None).unwrap();
    assert_eq!(book.open("Lights").unwrap(), p);
    assert!(book.save(&p, None).is_err());
    let mut changed = p.clone();
    changed.files.remove("extra.h");
    book.save(&changed, Some(&p)).unwrap();
    assert_eq!(book.open("Lights").unwrap(), changed);
    assert!(book.save(&p, Some(&p)).is_err());
    assert_eq!(book.open("Lights").unwrap(), changed);
    assert_eq!(book.names().unwrap(), ["Lights"]);
    book.recoverable(Some(&p)).unwrap();
    assert_eq!(book.draft().unwrap(), Some(p));
    book.recoverable(None).unwrap();
    assert!(book.draft().unwrap().is_none());
}

#[test]
fn refuses_links_oversize_and_group_write() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let p = Project::new("Sketch");
    book.save(&p, None).unwrap();
    let path = fixture.root().join("Untitled/Untitled.ino");
    fs::write(&path, vec![b'a'; 300_000]).unwrap();
    assert_eq!(book.open("Untitled").unwrap().files["Untitled.ino"].len(), 300_000, "large sketch files open");
    fs::write(&path, "ok").unwrap();
    // The engine's platform tests cover shared files on Windows.
    #[cfg(unix)]
    {
        let shared = std::os::unix::fs::PermissionsExt::from_mode(0o660);
        fs::set_permissions(&path, shared).unwrap();
        assert!(book.open("Untitled").is_err());
    }
    fs::remove_file(&path).unwrap();
    let outside = fixture.0.join("outside");
    fs::write(&outside, "safe").unwrap();
    symlink(&outside, &path).unwrap();
    assert!(book.open("Untitled").is_err());
    assert!(book.save(&p, Some(&p)).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "safe");
    symlink(&fixture.0, fixture.root().join("Swap")).unwrap();
    for bad in ["Swap", "../outside", "/tmp", "CON", "x/y"] {
        assert!(book.open(bad).is_err());
    }
}

#[test]
fn snapshots_exclude_instructions_and_validate_board_and_contacts() {
    let p = Project::new("RGB");
    let snapshot = p.snapshot("uno", true, Some(3)).unwrap();
    let request: Value = serde_json::from_slice(&snapshot.bytes).unwrap();
    assert!(request["tabs"].get("AGENTS.md").is_none());
    assert_eq!(request["circuit"]["version"], 2);
    assert!(p.snapshot("uno", true, Some(4)).is_err());
    assert!(p.snapshot("nano", true, None).is_err());
    assert!(p.snapshot("nano", false, None).is_ok());
    assert!(p.snapshot("--help", false, None).is_err());
    let uno = Project::new("Circuit");
    assert_eq!(uno.snapshot("uno", true, None).unwrap().requirement, embedded_lab::desktop::Requirement::Avr);
    assert!(uno.snapshot("uno", true, Some(3)).is_err());
    assert!(Project::new("Sketch").snapshot("uno", true, Some(5)).is_err());
}

#[test]
fn proposal_limits_and_explicit_review() {
    let p = Project::new("Blink");
    let mut reply = json!({"summary":"change","files":[{"name":"timing.h","text":"// new"}],"parts":[],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0});
    let (next, edit) = p.review(&reply.to_string(), false).unwrap();
    assert!(edit.diff.contains("+ // new"));
    assert_ne!(next, p);
    reply["action"] = json!("build");
    assert!(p.review(&reply.to_string(), false).is_err());
    reply["action"] = json!("none");
    for key in ["AGENTS.md", "../file", "missing.h"] {
        reply["files"][0]["name"] = json!(key);
        assert!(p.review(&reply.to_string(), false).is_err());
    }
}

#[test]
fn bundled_gpio_examples_validate_and_round_trip() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let cases = [
        ("GPIO LED", "uno", json!({"inputs":{},"outputs":{"led":13}}), "pinMode(LED_BUILTIN, OUTPUT)"),
        (
            "GPIO Pull-up",
            "uno",
            json!({"inputs":{"btn":{"pin":2,"pull":false,"toggle":false}},"outputs":{"led":13}}),
            "pinMode(2, INPUT_PULLUP)",
        ),
        (
            "GPIO Pull-down",
            "mega2560",
            json!({"inputs":{"btn":{"pin":2,"pull":true,"toggle":false,"active_high":true}},"outputs":{"led":13}}),
            "pinMode(2, INPUT)",
        ),
        (
            "ESP32 Pull-down",
            "esp32",
            json!({"inputs":{"btn":{"pin":5,"pull":false,"toggle":false,"active_high":true}},"outputs":{"led":13}}),
            "pinMode(5, INPUT_PULLDOWN)",
        ),
        (
            "GPIO Switch",
            "leonardo",
            json!({"inputs":{"sw":{"pin":2,"pull":false,"toggle":true}},"outputs":{"led":13}}),
            "pinMode(2, INPUT_PULLUP)",
        ),
        (
            "GPIO Two Buttons",
            "uno",
            json!({
                "inputs":{
                    "b1":{"pin":2,"pull":false,"toggle":false},
                    "b2":{"pin":4,"pull":false,"toggle":false}
                },
                "outputs":{"led1":13,"led2":12}
            }),
            "pinMode(4, INPUT_PULLUP)",
        ),
    ];
    assert_eq!(crate::project::GPIO_EXAMPLES.len(), cases.len());
    for (index, (key, board, plan, mode)) in cases.into_iter().enumerate() {
        assert_eq!(crate::project::GPIO_EXAMPLES[index].0, key);
        let project = Project::new(key);
        let checked = project.check().unwrap().unwrap();
        assert_eq!(checked["ready"], true, "{key}: {}", checked["issue"]);
        assert_eq!(checked["interactive"], plan, "{key}");
        assert_eq!(
            embedded_lab::desktop::wiring_board(checked["graph"]["parts"]["uno"].as_str().unwrap()),
            Some(board),
            "{key}"
        );
        let source = &project.files[&project.main()];
        assert!(source.contains(mode), "{key} missing {mode}");
        let graph = checked["graph"].clone();
        let round = embedded_lab::desktop::describe(&serde_json::to_vec(&graph).unwrap()).unwrap();
        assert_eq!(round["graph"], graph, "{key}");
        assert_eq!(round["interactive"], plan, "{key}");
        let snapshot = project.snapshot(board, true, None).unwrap();
        assert_eq!(snapshot.board, board, "{key}");
        let encoded = serde_json::to_string(&project).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&encoded).unwrap(), project, "{key}");
        let mut saved = project.clone();
        let name = format!("GpioExample{index}");
        saved.rename(&name).unwrap();
        book.save(&saved, None).unwrap();
        assert_eq!(book.open(&name).unwrap(), saved, "{key}");
    }
}

#[test]
fn every_board_profile_project_round_trips() {
    let labels = embedded_lab::desktop::board_labels();
    assert_eq!(labels.len(), 28);
    for (board, _) in labels {
        let mut project = Project::new("GPIO LED");
        let kind = embedded_lab::desktop::wiring_kind(&board).unwrap();
        let prefix = if kind.starts_with("ESP ") { "GPIO" } else { "D" };
        project.graph.as_mut().unwrap()["parts"]["uno"] = json!(&kind);
        for wire in project.graph.as_mut().unwrap()["wires"].as_array_mut().unwrap() {
            for pin in wire.as_array_mut().unwrap() {
                if pin == "uno.D13" {
                    *pin = json!(format!("uno.{prefix}13"));
                }
            }
        }
        let checked = project.check().unwrap().unwrap();
        assert_eq!(checked["ready"], true, "{board}: {}", checked["issue"]);
        assert_eq!(checked["interactive"]["outputs"]["led"], 13, "{board}");
        let encoded = serde_json::to_string(&project).unwrap();
        let decoded: Project = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, project, "{board}");
        assert_eq!(decoded.snapshot(&board, true, None).unwrap().board, board, "{board}");
    }
}

#[test]
fn local_trust_is_private_versioned_and_revocable() {
    let fixture = Fixture::new();
    let mut project = Project::new("Circuit");
    let book = fixture.book();
    assert!(!book.trusted(&project, "uno"));
    book.trust(&project, "uno").unwrap();
    drop(book);
    let book = fixture.book();
    assert!(book.trusted(&project, "uno"));
    assert!(!book.trusted(&project, "esp32"));
    let mut edited = project.clone();
    edited.graph = None;
    assert!(!book.trusted(&edited, "uno"));
    edited = project.clone();
    edited.files.get_mut("Untitled.ino").unwrap().push_str("// changed");
    assert!(!book.trusted(&edited, "uno"));
    book.forget_trust(&project.name).unwrap();
    assert!(!book.trusted(&project, "uno"));
    let record = fixture.root().join(".rust-trust-Untitled");
    fs::write(&record, "broken").unwrap();
    assert!(!book.trusted(&project, "uno"));
    book.trust(&project, "uno").unwrap();
    let moved = fixture.root().join("moved");
    fs::rename(&record, &moved).unwrap();
    symlink(&moved, &record).unwrap();
    assert!(!book.trusted(&project, "uno"));
    project.name = "../escape".into();
    assert!(book.trust(&project, "uno").is_err());
}

#[test]
fn import_preserves_original_and_never_creates_missing_source() {
    let source = Fixture::new();
    let dest = Fixture::new();
    assert!(Book::existing(&source.root()).is_err());
    assert!(!source.root().exists());
    let original = Project::new("RGB");
    source.book().save(&original, None).unwrap();
    let other = Book::existing(&source.root()).unwrap();
    let mut app = dest.app();
    app.choose(other.open("Untitled").unwrap(), false);
    assert!(!app.saved);
    app.save(Some("Copied")).unwrap();
    assert_eq!(other.names().unwrap(), ["Untitled"]);
    assert_eq!(other.open("Untitled").unwrap(), original);
    assert_eq!(app.book.names().unwrap(), ["Copied"]);
    let link = source.0.join("linked");
    symlink(source.root(), &link).unwrap();
    assert!(Book::existing(&link).is_err());
}
