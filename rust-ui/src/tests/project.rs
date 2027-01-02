use super::*;

#[test]
fn project_round_trip_and_conflict() {
    let fixture = Fixture::new();
    let book = fixture.book();
    // Multiple handles can open the same sketchbook; locking is per sketch.
    let second = Book::new(&fixture.root()).unwrap();
    let mut p = Project::new("RGB");
    p.rename("Lights").unwrap();
    p.files.insert("extra.h".into(), "// µ\r\n".into());
    book.save(&p, None).unwrap();
    let _lock = book.lock_sketch("Lights").unwrap();
    assert!(second.lock_sketch("Lights").is_err(), "same sketch cannot be locked twice");
    let mut other = Project::new("Sketch");
    other.rename("Motor").unwrap();
    second.save(&other, None).unwrap();
    let _other_lock = second.lock_sketch("Motor").unwrap();
    assert_eq!(book.open("Lights").unwrap(), p);
    assert!(book.save(&p, None).is_err());
    let mut changed = p.clone();
    changed.files.remove("extra.h");
    book.save(&changed, Some(&p)).unwrap();
    assert_eq!(book.open("Lights").unwrap(), changed);
    assert!(book.save(&p, Some(&p)).is_err());
    assert_eq!(book.open("Lights").unwrap(), changed);
    assert_eq!(book.names().unwrap(), ["Lights", "Motor"]);
    book.recoverable(Some(&p)).unwrap();
    assert_eq!(book.draft().unwrap(), Some(p));
    book.recoverable(None).unwrap();
    assert!(book.draft().unwrap().is_none());
}

/// Everything in a folder with its content, `None` for a folder.
fn listing(root: &Path) -> std::collections::BTreeMap<String, Option<Vec<u8>>> {
    fn add(dir: &Path, prefix: &str, out: &mut std::collections::BTreeMap<String, Option<Vec<u8>>>) {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let name = format!("{prefix}{}", item.file_name().to_string_lossy());
            if item.file_type().unwrap().is_dir() {
                out.insert(name.clone(), None);
                add(&item.path(), &format!("{name}/"), out);
            } else {
                out.insert(name, fs::read(item.path()).ok());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    add(root, "", &mut out);
    out
}

#[test]
fn saving_only_touches_what_changed_and_keeps_the_rest_of_the_folder() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = Project::new("RGB");
    project.rename("Lights-2.0").unwrap();
    book.save(&project, None).unwrap();
    let dir = fixture.root().join("Lights-2.0");
    // What people keep beside a sketch, and what SiFlux writes itself but in other words.
    for (path, data) in [
        (".git/HEAD", &b"ref: refs/heads/master\n"[..]),
        (".gitignore", b"build\n"),
        ("README.md", "# Größe\r\n".as_bytes()),
        ("data/index.html", b"<html>"),
        ("data/photo.png", b"\x89PNG\0"),
        ("old.txt", b"\xff\xfe"),
        ("notes.txt", b"a\0b"),
        ("src/motor/motor.cpp", b"int motor;"),
        ("src/motor/wiring.png", b"\x89PNG\0"),
        ("helper.hpp", b"#pragma once\r\n"),
        ("second.ino", b"void second() {}"),
        ("with space.h", b""),
    ] {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), data).unwrap();
    }
    let graph = serde_json::to_string_pretty(&project.graph).unwrap();
    fs::write(dir.join("circuit.json"), graph).unwrap();
    // Shared folders are refused, whatever this computer makes by default.
    let opened = book.open("Lights-2.0");
    let Ok(opened) = opened else { panic!("{:?}", opened.err().map(|e| e.to_string())) };
    let names: Vec<_> = opened.files.keys().map(String::as_str).collect();
    let expected = [
        "AGENTS.md",
        "Lights-2.0.ino",
        "README.md",
        "helper.hpp",
        "second.ino",
        "src/motor/motor.cpp",
        "with space.h",
    ];
    assert_eq!(names, expected);
    assert_eq!(book.left_alone(&opened).unwrap(), ["data", "notes.txt", "old.txt"]);
    let mut before = listing(&dir);

    let mut next = opened.clone();
    next.files.insert("helper.hpp".into(), "#pragma once\r\nint µ;\r\n".into());
    next.files.insert("src/new/deep.h".into(), "1".into());
    next.files.remove("second.ino");
    next.files.remove("src/motor/motor.cpp");
    book.save(&next, Some(&opened)).unwrap();
    assert_eq!(book.open("Lights-2.0").unwrap(), next);
    before.insert("helper.hpp".into(), Some("#pragma once\r\nint µ;\r\n".into()));
    before.insert("src/new".into(), None);
    before.insert("src/new/deep.h".into(), Some(b"1".to_vec()));
    before.remove("second.ino");
    before.remove("src/motor/motor.cpp");
    assert_eq!(listing(&dir), before, "a folder stays while something else is in it");
    // A folder goes with its last file.
    let mut last = next.clone();
    last.files.remove("src/new/deep.h");
    book.save(&last, Some(&next)).unwrap();
    assert!(!dir.join("src/new").exists() && dir.join("src/motor/wiring.png").exists());
    assert!(!fixture.root().join(".siflux-stage").exists());
}

#[test]
fn a_failed_save_changes_nothing() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = Project::new("Sketch");
    project.files.insert("a.h".into(), "a".into());
    project.files.insert("b.h".into(), "b".into());
    book.save(&project, None).unwrap();
    let dir = fixture.root().join("Untitled");
    fs::write(dir.join("photo.txt"), b"\xff").unwrap();
    let before = listing(&dir);
    let mut next = project.clone();
    next.files.remove("a.h");
    next.files.insert("b.h".into(), "changed".into());
    next.files.insert("c.h".into(), "new".into());
    // SiFlux could not read this file, so it must not replace it either.
    next.files.insert("photo.txt".into(), "text".into());
    let error = book.save(&next, Some(&project)).unwrap_err().to_string();
    assert!(error.contains("photo.txt") && error.contains("already has something else"), "{error}");
    assert_eq!(listing(&dir), before);
    assert!(!fixture.root().join(".siflux-stage").exists());
    next.files.remove("photo.txt");
    book.save(&next, Some(&project)).unwrap();
    // Only the letters of a name change, which is the same file on some computers.
    let mut renamed = next.clone();
    let text = renamed.files.remove("c.h").unwrap();
    renamed.files.insert("C.h".into(), text);
    book.save(&renamed, Some(&next)).unwrap();
    assert_eq!(book.open("Untitled").unwrap(), renamed);
}

#[test]
fn allows_standard_permissions_and_root_symlinks_but_refuses_escape_links() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let p = Project::new("Sketch");
    book.save(&p, None).unwrap();
    let path = fixture.root().join("Untitled/Untitled.ino");
    fs::write(&path, vec![b'a'; 300_000]).unwrap();
    assert_eq!(book.open("Untitled").unwrap().files["Untitled.ino"].len(), 300_000, "large sketch files open");
    fs::write(&path, &p.files["Untitled.ino"]).unwrap();
    // Standard umask (022/002) permissions on sketchbooks and sketch files are accepted.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, PermissionsExt::from_mode(0o664)).unwrap();
        assert_eq!(book.open("Untitled").unwrap(), p);
        fs::set_permissions(fixture.root(), PermissionsExt::from_mode(0o755)).unwrap();
    }
    // Hardlinked sketch files are accepted.
    let hardlink = fixture.0.join("hardlink.ino");
    fs::hard_link(&path, &hardlink).unwrap();
    assert_eq!(book.open("Untitled").unwrap(), p);
    fs::remove_file(&hardlink).unwrap();
    // A symlinked sketchbook root (e.g. ~/Arduino -> /mnt/data/Arduino) opens normally.
    drop(book);
    let linked_root = fixture.0.join("linked-book");
    symlink(fixture.root(), &linked_root).unwrap();
    let linked_book = Book::existing(&linked_root).unwrap();
    assert_eq!(linked_book.open("Untitled").unwrap(), p);
    drop(linked_book);
    remove_link(&linked_root);
    let book = fixture.book();
    // A folder of sources that leads elsewhere is never read or written.
    let sources = fixture.root().join("Untitled/src");
    symlink(&fixture.0, &sources).unwrap();
    assert!(book.open("Untitled").is_err());
    let mut deep = p.clone();
    deep.files.insert("src/x.h".into(), "x".into());
    assert!(book.save(&deep, Some(&p)).is_err());
    assert!(!fixture.0.join("x.h").exists());
    remove_link(&sources);
    fs::remove_file(&path).unwrap();
    let outside = fixture.0.join("outside");
    fs::write(&outside, "safe").unwrap();
    symlink(&outside, &path).unwrap();
    assert!(book.open("Untitled").is_err());
    assert!(book.save(&p, Some(&p)).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "safe");
    symlink(&fixture.0, fixture.root().join("Swap")).unwrap();
    for bad in ["Swap", "../outside", "/tmp", "CON", "con.old", "x/y", ".git"] {
        assert!(book.open(bad).is_err());
    }
}

#[test]
fn snapshots_exclude_instructions_and_validate_the_board() {
    let p = Project::new("RGB");
    let snapshot = p.snapshot(named("uno"), true).unwrap();
    let request: Value = serde_json::from_slice(&snapshot.bytes).unwrap();
    assert!(request["tabs"].get("AGENTS.md").is_none());
    assert_eq!(request["circuit"]["version"], 2);
    assert!(p.snapshot(named("nano"), true).is_err());
    assert!(p.snapshot(named("nano"), false).is_ok());
    let uno = Project::new("Circuit");
    assert_eq!(uno.snapshot(named("uno"), true).unwrap().requirement, embedded_lab::desktop::Requirement::Avr);
}

#[test]
fn proposal_limits_and_explicit_review() {
    let p = Project::new("Blink");
    let mut reply = json!({"summary":"change","files":[{"name":"timing.h","text":"// new"}],"edits":[],"parts":[],"remove":[],"connect":[],"disconnect":[],"action":"none","contact":0});
    let (next, edit) = p.review(&reply.to_string(), false).unwrap();
    assert!(edit.diff.contains("+ // new"));
    assert_ne!(next, p);
    reply["action"] = json!("build");
    assert!(p.review(&reply.to_string(), false).is_err());
    reply["action"] = json!("none");
    for allowed in ["AGENTS.md", "missing.h", "src/helper.cpp", "notes.md"] {
        reply["files"][0]["name"] = json!(allowed);
        let (next, _) = p.review(&reply.to_string(), false).unwrap();
        assert_eq!(next.files[allowed], "// new");
    }
    for key in ["../file", "circuit.json", "siflux.json", "CON.h", "bad.exe", ".hidden.h"] {
        reply["files"][0]["name"] = json!(key);
        assert!(p.review(&reply.to_string(), false).is_err(), "{key}");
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
        assert_eq!(checked["ready"], true, "{key}: {}", checked["issues"]);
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
        let snapshot = project.snapshot(named(board), true).unwrap();
        assert_eq!(snapshot.board.id, board, "{key}");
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
    assert_eq!(embedded_lab::desktop::all_boards().count(), 37);
    for board in embedded_lab::desktop::all_boards() {
        let mut project = Project::new("GPIO LED");
        let kind = embedded_lab::desktop::wiring_kind(board.id).unwrap();
        let prefix = if kind.starts_with("ESP ") { "GPIO" } else { "D" };
        // Small ESP32 boards have no GPIO13.
        let led = match board.id {
            "c3-supermini" | "c6-supermini" | "xiao-c3" | "xiao-s3" => 5,
            "xiao-c6" => 1,
            _ => 13,
        };
        project.graph.as_mut().unwrap()["parts"]["uno"] = json!(&kind);
        for wire in project.graph.as_mut().unwrap()["wires"].as_array_mut().unwrap() {
            for pin in wire.as_array_mut().unwrap() {
                if pin == "uno.D13" {
                    *pin = json!(format!("uno.{prefix}{led}"));
                }
            }
        }
        let checked = project.check().unwrap().unwrap();
        let simulates = embedded_lab::desktop::can_simulate(board.id);
        assert_eq!(checked["ready"], simulates, "{board}: {}", checked["issues"]);
        if simulates {
            assert_eq!(checked["interactive"]["outputs"]["led"], led, "{board}");
        }
        let encoded = serde_json::to_string(&project).unwrap();
        let decoded: Project = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, project, "{board}");
        assert_eq!(decoded.snapshot(board, simulates).unwrap().board, board, "{board}");
    }
}

#[test]
fn local_trust_is_private_versioned_and_revocable() {
    let fixture = Fixture::new();
    let mut project = Project::new("Circuit");
    let book = fixture.book();
    assert!(!book.trusted(&project));
    book.trust(&project).unwrap();
    drop(book);
    let book = fixture.book();
    assert!(book.trusted(&project));
    let mut edited = project.clone();
    edited.graph = None;
    assert!(!book.trusted(&edited));
    edited = project.clone();
    edited.files.get_mut("Untitled.ino").unwrap().push_str("// changed");
    assert!(!book.trusted(&edited));
    // No build uses these.
    edited = project.clone();
    edited.files.insert("README.md".into(), "text".into());
    edited.files.remove("AGENTS.md");
    assert!(book.trusted(&edited));
    book.forget_trust(&project.name).unwrap();
    assert!(!book.trusted(&project));
    let record = fixture.root().join(".rust-trust-Untitled");
    fs::write(&record, "broken").unwrap();
    assert!(!book.trusted(&project));
    book.trust(&project).unwrap();
    let moved = fixture.root().join("moved");
    fs::rename(&record, &moved).unwrap();
    symlink(&moved, &record).unwrap();
    assert!(!book.trusted(&project));
    project.name = "../escape".into();
    assert!(book.trust(&project).is_err());
}

#[test]
fn lists_circuits_and_when_sketches_changed() {
    let fixture = Fixture::new();
    let book = fixture.book();
    save_sketch(&book, "Plain");
    let mut circuit = Project::new("Circuit");
    circuit.rename("Wired").unwrap();
    book.save(&circuit, None).unwrap();
    let (plain, wired) = (fixture.root().join("Plain"), fixture.root().join("Wired"));
    let at = |hour: u64| std::time::UNIX_EPOCH + Duration::from_secs(hour * 3600);
    let change = |path: &Path, hour| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        file.set_modified(at(hour)).unwrap();
    };
    let look = || book.list().unwrap().into_iter().map(|s| (s.name, s.circuit, s.edited)).collect::<Vec<_>>();
    for dir in [&plain, &wired] {
        for file in fs::read_dir(dir).unwrap() {
            change(&file.unwrap().path(), 1);
        }
    }
    assert_eq!(look(), [("Plain".into(), false, Some(at(1))), ("Wired".into(), true, Some(at(1)))]);

    // Files in the folders that belong to a sketch count too.
    change(&plain.join("src/motor/drive µ.cpp"), 2);
    change(&wired.join("libraries/Servo/Servo.cpp"), 3);
    // Hidden files and other folders do not.
    change(&plain.join(".cache"), 9);
    change(&plain.join("build/out.bin"), 9);
    fs::create_dir(fixture.root().join("Empty")).unwrap();
    let expected = [("Empty".into(), false, None), ("Plain".into(), false, Some(at(2)))];
    assert_eq!(look()[..2], expected);
    assert_eq!(look()[2], ("Wired".into(), true, Some(at(3))));

    // Neither do links, which can lead anywhere.
    change(&fixture.path().join("outside/new.h"), 9);
    symlink(fixture.path().join("outside"), plain.join("src/linked")).unwrap();
    symlink(wired.join("circuit.json"), plain.join("circuit.json")).unwrap();
    assert_eq!(look()[..2], expected);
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
    // Opening via symlinked root works and shares identity with the real sketchbook.
    let link = source.0.join("linked");
    symlink(source.root(), &link).unwrap();
    let via_link = Book::existing(&link).unwrap();
    assert!(via_link.same(&other));
}

#[test]
fn external_sketch_opens_in_place_and_resumes_session() {
    let main_book = Fixture::new();
    let external = Fixture::new();
    let mut sketch = Project::new("Sketch");
    sketch.rename("Blink").unwrap();
    sketch.files.insert("Blink.ino".into(), "void setup() {}\nvoid loop() {}\n".into());
    external.book().save(&sketch, None).unwrap();

    // Auto-detect single sketch folder and .ino file.
    let sketch_dir = external.root().join("Blink");
    let ino_file = sketch_dir.join("Blink.ino");
    assert!(matches!(
        crate::project::store::detect_folder(&sketch_dir).unwrap(),
        crate::project::store::FolderKind::Sketch { ref name, .. } if name == "Blink"
    ));
    assert!(matches!(
        crate::project::store::detect_folder(&ino_file).unwrap(),
        crate::project::store::FolderKind::Sketch { ref name, .. } if name == "Blink"
    ));
    assert!(matches!(
        crate::project::store::detect_folder(&external.root()).unwrap(),
        crate::project::store::FolderKind::Book(_)
    ));

    // Launch directly with the external sketch folder, edit, and save in place.
    let mut app = App::new_with_launch(Book::new(&main_book.root()), Some(sketch_dir.clone())).unwrap();
    assert!(app.saved);
    assert_eq!(app.project.name, "Blink");
    assert!(app.sketch_book.as_ref().is_some_and(|b| b.same(&external.book())));
    assert!(external.book().lock_sketch("Blink").is_err(), "open external sketch is locked");
    app.project.files.insert("Blink.ino".into(), "// edited in place\nvoid setup() {}\nvoid loop() {}\n".into());
    app.save(None).unwrap();
    assert_eq!(
        external.book().open("Blink").unwrap().files["Blink.ino"],
        "// edited in place\nvoid setup() {}\nvoid loop() {}\n"
    );
    assert!(main_book.book().names().unwrap().is_empty(), "main sketchbook stays untouched");
    drop(app);

    // Reopening SiFlux resumes the external sketch in place from the saved session.
    let reopened = App::new(Book::new(&main_book.root())).unwrap();
    assert!(reopened.saved);
    assert_eq!(reopened.project.name, "Blink");
    assert!(reopened.sketch_book.as_ref().is_some_and(|b| b.same(&external.book())));
    assert_eq!(reopened.project.files["Blink.ino"], "// edited in place\nvoid setup() {}\nvoid loop() {}\n");
}

#[test]
fn config_sketchbook_round_trip() {
    let fixture = Fixture::new();
    let cfg_path = fixture.0.join("cfg").join("config.json");
    assert_eq!(crate::app::config::load_from(&cfg_path).unwrap().sketchbook, None);
    let target = fixture.root();
    crate::app::config::save_sketchbook_to(&cfg_path, &target).unwrap();
    assert_eq!(crate::app::config::load_from(&cfg_path).unwrap().sketchbook, Some(target));
}

#[test]
fn relaxed_sketch_names_and_case_insensitive_ino_open_and_save() {
    let fixture = Fixture::new();
    let book = fixture.book();
    for (folder, ino) in
        [("My Blink", "My Blink.ino"), ("_01_test", "_01_test.ino"), ("my_sketch", "My_Sketch.ino")]
    {
        let dir = fixture.root().join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(ino), "void setup() {}\nvoid loop() {}\n").unwrap();
        let mut opened = book.open(folder).unwrap();
        assert_eq!(opened.main(), ino);
        let base = opened.clone();
        opened.files.insert(ino.into(), "// updated\nvoid setup() {}\nvoid loop() {}\n".into());
        book.save(&opened, Some(&base)).unwrap();
        assert_eq!(fs::read_to_string(dir.join(ino)).unwrap(), "// updated\nvoid setup() {}\nvoid loop() {}\n");
    }
}

#[test]
fn build_opt_header_warns_instead_of_refusing_build() {
    let mut project = Project::new("Sketch");
    project.files.insert("build_opt.h".into(), "-DCUSTOM_FLAG=1\n".into());
    let esp32 = embedded_lab::desktop::find_board("esp32s3").unwrap();
    let uno = embedded_lab::desktop::find_board("uno").unwrap();
    assert!(project.has_build_flag_warnings(esp32));
    assert!(!project.has_build_flag_warnings(uno));
    let snapshot = project.snapshot(esp32, false).unwrap();
    assert!(snapshot.warnings.iter().any(|w| w.contains("build_opt.h")));
}
