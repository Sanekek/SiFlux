use super::*;
use crate::editor::Typed;

/// What the window does when the user comes back to it from another program.
fn come_back(app: &mut App, ctx: &Context) {
    app.disk_due = true;
    if app.dialog.is_none() {
        app.look_at_disk(false);
    }
    frame(app, ctx, vec![]);
}

fn type_at_end(app: &mut App, text: &str) {
    let tab = app.active.clone();
    let text = format!("{}{text}", app.project.files[&tab]);
    app.typed(&tab, Typed { text, own: true });
}

/// A saved project with a file beside its sketch.
fn saved() -> (Fixture, App, Context, PathBuf) {
    let (fixture, mut app, ctx) = desktop();
    app.project.files.insert("extra.h".into(), "extra".into());
    app.save(Some("Traffic")).unwrap();
    let dir = fixture.root().join("Traffic");
    (fixture, app, ctx, dir)
}

#[test]
fn changes_from_other_programs_are_taken_over() {
    let (_fixture, mut app, ctx, dir) = saved();
    frame(&mut app, &ctx, vec![]);
    app.panes.tabs = vec!["Traffic.ino".into(), "extra.h".into()];
    type_at_end(&mut app, "// mine");
    let mine = app.project.files["Traffic.ino"].clone();
    fs::write(dir.join("extra.h"), "other program").unwrap();
    fs::write(dir.join("added.cpp"), "int added;").unwrap();
    come_back(&mut app, &ctx);
    assert!(app.dialog.is_none());
    assert_eq!(app.notice, "Reloaded added.cpp and extra.h, changed outside SiFlux");
    assert_eq!(app.project.files["extra.h"], "other program");
    assert_eq!((&app.project.files["Traffic.ino"], app.dirty()), (&mine, true));
    assert_eq!(app.panes.tabs, ["Traffic.ino", "extra.h"]);
    // Nothing more to take over, and saving works.
    app.notice.clear();
    come_back(&mut app, &ctx);
    assert_eq!(app.notice, "");
    app.save(None).unwrap();
    assert_eq!(fs::read_to_string(dir.join("Traffic.ino")).unwrap(), mine);
    // An open file goes away.
    app.active = "extra.h".into();
    fs::remove_file(dir.join("extra.h")).unwrap();
    come_back(&mut app, &ctx);
    assert_eq!((app.active.as_str(), app.panes.tabs.as_slice()), ("Traffic.ino", &["Traffic.ino".to_owned()][..]));
    assert!(!app.dirty());
    // Without its folder, the project stays as it is.
    fs::rename(&dir, dir.with_file_name("Moved")).unwrap();
    come_back(&mut app, &ctx);
    assert!(app.notice.starts_with("Traffic cannot be read any more. Save a copy."), "{}", app.notice);
    assert!(app.save(None).is_err());
    app.save(Some("Copy")).unwrap();
}

#[test]
fn the_user_decides_when_both_sides_changed() {
    for keep in [true, false] {
        let (_fixture, mut app, ctx, dir) = saved();
        type_at_end(&mut app, "// mine");
        let mine = app.project.files["Traffic.ino"].clone();
        fs::write(dir.join("Traffic.ino"), "// disk").unwrap();
        fs::write(dir.join("extra.h"), "disk").unwrap();
        app.ask_save(false);
        assert_eq!(fs::read_to_string(dir.join("Traffic.ino")).unwrap(), "// disk");
        let labels = dialog_labels(&mut app, &ctx);
        assert!(labels.contains("Changed both here and on disk: Traffic.ino."), "{labels}");
        if keep {
            // Closing the question changes nothing and it comes back.
            frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
            assert!(app.dialog.is_none() && app.project.files["Traffic.ino"] == mine);
            assert!(app.save(None).unwrap_err().to_string().contains("Files changed on disk"));
            app.ask_save(false);
        }
        dialog_click(&mut app, &ctx, if keep { "Keep mine" } else { "Use the version on disk" });
        let expected = if keep { mine.as_str() } else { "// disk" };
        assert!(app.dialog.is_none());
        assert_eq!(app.project.files["Traffic.ino"], expected);
        assert_eq!(app.project.files["extra.h"], "disk");
        assert_eq!(fs::read_to_string(dir.join("Traffic.ino")).unwrap(), expected, "it was asked for a save");
        assert!(!app.dirty());
    }
}

#[test]
fn the_last_project_opens_again_with_unsaved_changes() {
    let (fixture, mut app, ctx, dir) = saved();
    app.open_line("extra.h".into(), 1);
    frame(&mut app, &ctx, vec![]);
    app.editor
        .page("extra.h", "extra")
        .select(crate::editor::text::Carets::one(crate::editor::text::Caret::new(1, 3)));
    type_at_end(&mut app, "µ");
    app.draft_due = Some(Instant::now());
    app.update_draft(&ctx);
    // As after a crash.
    drop(app);
    let app = fixture.app();
    assert_eq!((app.saved, app.dirty(), app.active.as_str()), (true, true, "extra.h"));
    assert_eq!(app.project.files["extra.h"], "extraµ");
    assert_eq!(app.clean.files["extra.h"], "extra");
    assert_eq!(app.panes.tabs, ["Traffic.ino", "extra.h"]);
    assert_eq!(app.editor.selection("extra.h"), 1..3);
    drop(app);
    // The same draft no longer fits the files, so it opens as a copy that has no folder.
    fs::write(dir.join("extra.h"), "other").unwrap();
    let mut app = fixture.app();
    assert_eq!((app.saved, app.dirty()), (false, true));
    assert_eq!(app.project.files["extra.h"], "extraµ");
    // Without a draft the project opens as it is on disk.
    app.choose(app.book.open("Traffic").unwrap(), true);
    dialog_click(&mut app, &context(), "Discard and continue");
    drop(app);
    let mut app = fixture.app();
    assert_eq!((app.saved, app.dirty(), app.project.name.as_str()), (true, false, "Traffic"));
    // A new sketch is not a project to open again.
    app.new_project("Sketch");
    drop(app);
    let app = fixture.app();
    assert_eq!((app.saved, app.project.name.as_str()), (false, "Untitled"));
}

#[test]
fn a_project_that_is_gone_does_not_stop_the_start() {
    let (fixture, app, _ctx, dir) = saved();
    drop(app);
    fs::rename(&dir, fixture.path().join("Elsewhere")).unwrap();
    let app = fixture.app();
    assert!(app.notice.starts_with("Could not open Traffic again."), "{}", app.notice);
    assert_eq!((app.saved, app.project.name.as_str()), (false, "Untitled"));
    drop(app);
    fs::write(fixture.root().join(".rust-session.json"), "{broken").unwrap();
    assert_eq!(fixture.app().project.name, "Untitled");
}

#[test]
fn trust_lasts_while_only_the_user_edits() {
    let (fixture, mut app, ctx, dir) = saved();
    assert!(!app.trusts());
    app.book.trust(&app.project, named("uno")).unwrap();
    app.keep_trust();
    // Typing, new files, other names and saving.
    type_at_end(&mut app, "// one");
    app.dialog = Some(Dialog::rename_file("extra.h"));
    if let Some(Dialog::FileName { name, .. }) = &mut app.dialog {
        *name = "other.h".into();
    }
    dialog_click(&mut app, &ctx, "Rename");
    assert!(app.trusts() && !app.book.trusted(&app.project, named("uno")));
    app.select_board(named("mega2560")).unwrap();
    assert!(!app.trusts(), "another board");
    app.select_board(named("uno")).unwrap();
    app.save(None).unwrap();
    app.save(Some("Second")).unwrap();
    assert!(app.trusts());
    drop(app);
    let mut app = fixture.app();
    assert!(app.trusts(), "it is remembered with the saved files");

    // Something else changed the project, even if the user goes on typing.
    fs::write(dir.with_file_name("Second").join("other.h"), "outside").unwrap();
    app.look_at_disk(false);
    assert_eq!(app.project.files["other.h"], "outside");
    assert!(!app.trusts());
    type_at_end(&mut app, "// two");
    assert!(!app.trusts());
    app.keep_trust();
    assert!(!app.trusts(), "nothing to keep");
    // The user looked at it again.
    app.book.trust(&app.project, named("uno")).unwrap();
    app.keep_trust();
    type_at_end(&mut app, "// three");
    assert!(app.trusts());
    let tab = app.active.clone();
    app.typed(&tab, Typed { text: "void setup() {}".into(), own: false });
    assert!(!app.trusts(), "an assistant's lines came back");
    app.book.forget_trust("Second").unwrap();
    app.vouch();
    type_at_end(&mut app, "// four");
    assert!(!app.trusts(), "forgotten");
}

#[test]
fn an_edit_of_an_assistant_asks_for_trust_again() {
    let (_fixture, mut app, ctx) = desktop();
    app.book.trust(&app.project, named("uno")).unwrap();
    app.vouch();
    let main = app.active.clone();
    let before = app.project.files[&main].clone();
    let mut reply = answer();
    reply["files"] = json!([{"name": main, "text": "void setup() { evil(); }\nvoid loop() {}\n"}]);
    frame(&mut app, &ctx, vec![]);
    app.receive_agent(&reply.to_string()).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert!(!app.trusts());
    // Taking it out again is the version that was trusted. What can come back is not.
    app.project.files.insert(main.clone(), before);
    app.edited_here();
    frame(&mut app, &ctx, vec![]);
    assert!(app.trusts());
    app.keep_trust();
    app.editor.press(Key::Z, Modifiers::COMMAND);
    frame(&mut app, &ctx, vec![]);
    assert!(app.project.files[&main].contains("evil"), "{}", app.project.files[&main]);
    assert!(!app.trusts());
}

#[test]
fn many_files_scroll_and_stay_above_the_libraries() {
    let (_fixture, mut app, ctx) = desktop();
    for n in 0..60 {
        app.project.files.insert(format!("part{n:02}.h"), String::new());
    }
    let shown = |app: &mut App| {
        frame(app, &ctx, vec![]);
        let texts = text_shapes(frame(app, &ctx, vec![]));
        texts.filter(|(_, rect, clip)| clip.contains_rect(*rect)).map(|(text, ..)| text).collect::<Vec<_>>()
    };
    let has = |texts: &[String], text: &str| texts.iter().any(|shown| shown == text);
    let texts = shown(&mut app);
    assert!(has(&texts, "part05.h") && !has(&texts, "part59.h") && has(&texts, "Libraries"), "{texts:?}");
    let wheel =
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., -9000.), modifiers: Modifiers::NONE };
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(90., 250.)), wheel]);
    std::thread::sleep(Duration::from_millis(5));
    for _ in 0..60 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = shown(&mut app);
    assert!(has(&texts, "part59.h") && !has(&texts, "part05.h") && has(&texts, "Libraries"), "{texts:?}");
    dialog_click(&mut app, &ctx, "part59.h");
    assert_eq!(app.active, "part59.h");
}

#[test]
fn an_unreadable_draft_is_kept_and_does_not_stop_the_start() {
    let (fixture, mut app, _ctx, _dir) = saved();
    type_at_end(&mut app, "// mine");
    app.save_session().unwrap();
    drop(app);
    let draft = fixture.root().join(".rust-draft");
    let graph =
        json!({"version": 2, "parts": {"R1": "Resistor"}, "wires": [], "properties": {"R1": {"future": 4}}});
    let unknown = json!({"name": "Mine", "files": {"Mine.ino": "// µ"}, "graph": graph}).to_string();
    for (n, text) in [unknown.as_str(), "{\"name\":", ""].into_iter().enumerate() {
        fs::write(&draft, text).unwrap();
        let app = fixture.app();
        let name = format!("Unreadable draft {}.json", n + 1);
        assert!(app.notice.contains(&format!("kept it in the sketchbook folder as {name}.")), "{}", app.notice);
        // The saved project is still there, and the next draft replaces nothing.
        assert_eq!((app.project.name.as_str(), app.dirty()), ("Traffic", false));
        app.book.recoverable(Some(&app.project)).unwrap();
        assert_eq!(fs::read_to_string(fixture.root().join(name)).unwrap(), text);
        app.book.recoverable(None).unwrap();
    }
    assert_eq!(fixture.app().notice, "Ready");
}
