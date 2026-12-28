use super::*;
use crate::editor::Typed;

/// What the window does when the user comes back to it from another program.
fn come_back(app: &mut App, ctx: &Context) {
    app.disk_due = true;
    if app.dialog.is_none() {
        app.look_at_disk(None);
    }
    frame(app, ctx, vec![]);
}

fn type_at_end(app: &mut App, text: &str) {
    let tab = app.active.clone();
    let text = format!("{}{text}", app.project.files[&tab]);
    app.typed(&tab, Typed { text, own: true, removed: false });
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
        assert!(labels.contains("These files changed here and on disk"), "{labels}");
        let count = |name| labels.lines().filter(|s| *s == name).count();
        assert!(count("extra.h") < count("Traffic.ino"), "only the one that needs a decision is listed: {labels}");
        if keep {
            // Closing the question changes nothing and it comes back.
            frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
            assert!(app.dialog.is_none() && app.project.files["Traffic.ino"] == mine);
            assert!(app.save(None).unwrap_err().to_string().contains("Files changed on disk"));
            app.ask_save(false);
        }
        dialog_click(&mut app, &ctx, if keep { "Keep mine" } else { "Use disk version" });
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
    dialog_click(&mut app, &context(), "Don’t save");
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
    let (fixture, app, ctx, dir) = saved();
    assert!(app.trusts(), "created and saved in SiFlux");
    app.book.forget_trust("Traffic").unwrap();
    drop(app);
    let mut app = fixture.app();
    assert!(!app.trusts(), "reopened without a trust record");
    app.book.trust(&app.project).unwrap();
    app.keep_trust();
    // Typing, new files, other names, switching boards and saving.
    type_at_end(&mut app, "// one");
    app.dialog = Some(Dialog::rename_file("extra.h"));
    if let Some(Dialog::FileName { name, .. }) = &mut app.dialog {
        name.text = "other.h".into();
    }
    dialog_click(&mut app, &ctx, "Rename");
    assert!(app.trusts() && !app.book.trusted(&app.project));
    app.select_board(named("mega2560")).unwrap();
    assert!(app.trusts(), "switching boards keeps trust");
    app.select_board(named("uno")).unwrap();
    app.save(None).unwrap();
    app.save(Some("Second")).unwrap();
    assert!(app.trusts());
    drop(app);
    let mut app = fixture.app();
    assert!(app.trusts(), "it is remembered with the saved files");

    // Something else changed the project, even if the user goes on typing.
    fs::write(dir.with_file_name("Second").join("other.h"), "outside").unwrap();
    app.look_at_disk(None);
    assert_eq!(app.project.files["other.h"], "outside");
    assert!(!app.trusts());
    type_at_end(&mut app, "// two");
    assert!(!app.trusts());
    app.keep_trust();
    assert!(!app.trusts(), "nothing to keep");
    // The user looked at it again.
    app.book.trust(&app.project).unwrap();
    app.keep_trust();
    type_at_end(&mut app, "// three");
    assert!(app.trusts());
    let tab = app.active.clone();
    app.typed(&tab, Typed { text: "void setup() {}".into(), own: false, removed: false });
    assert!(!app.trusts(), "an assistant's lines came back");
    app.book.forget_trust("Second").unwrap();
    app.vouch();
    type_at_end(&mut app, "// four");
    assert!(!app.trusts(), "forgotten");
}

#[test]
fn projects_created_in_siflux_and_clean_libraries_need_no_trust_prompt() {
    let (fixture, mut app, ctx) = desktop();
    // Brand-new sketch created at startup or via File -> New is trusted automatically.
    assert!(app.trusts());
    app.new_project("Circuit");
    assert!(app.trusts());
    app.select_board(named("mega2560")).unwrap();
    assert!(app.trusts());

    // Adding, editing and removing a clean library in SiFlux keeps trust.
    let clean_files = std::collections::BTreeMap::from([
        ("library.properties".to_owned(), "name=Clean\nversion=1.0.0\n".to_owned()),
        ("src/Clean.h".to_owned(), "#pragma once\nint ok = 1;\n".to_owned()),
    ]);
    let clean = crate::libraries::imported("Clean", clean_files, 0).unwrap();
    app.install_library(clean).unwrap();
    assert!(app.trusts(), "clean library added in SiFlux keeps trust");
    assert!(app.copy_library("Clean"));
    assert!(app.trusts(), "making a library editable keeps trust");
    app.remove_library("Clean");
    assert!(app.trusts(), "removing a library keeps trust");

    // Adding a library with suspicious include-path warnings DOES require review.
    let risky_files = std::collections::BTreeMap::from([
        ("library.properties".to_owned(), "name=Risky\nversion=1.0.0\n".to_owned()),
        ("src/Risky.h".to_owned(), "#include \"/etc/passwd\"\n".to_owned()),
    ]);
    let risky = crate::libraries::imported("Risky", risky_files, 0).unwrap();
    app.install_library(risky).unwrap();
    assert!(!app.trusts(), "unreviewed library include warning asks for trust");
    fixture.install_tools();
    app.ask_build(&ctx, false);
    assert!(matches!(app.dialog, Some(Dialog::Build(..))));
    let labels = dialog_labels(&mut app, &ctx);
    assert!(
        labels.contains("Review library includes before trusting") && labels.contains("/etc/passwd"),
        "{labels}"
    );
    // Once explicitly trusted, subsequent user edits to the sketch keep trust.
    app.dialog = None;
    app.book.trust(&app.project).unwrap();
    app.vouch();
    assert!(app.trusts());
    type_at_end(&mut app, "// safe edit");
    assert!(app.trusts());

    // Saving a project created in SiFlux remembers trust across restarts, until changed externally.
    app.remove_library("Risky");
    app.save(Some("OwnProject")).unwrap();
    drop(app);
    let mut app = fixture.app();
    assert!(app.trusts(), "saved own project stays trusted on reopen");
    let main = fixture.root().join("OwnProject").join("OwnProject.ino");
    fs::write(&main, "// changed outside\n").unwrap();
    app.look_at_disk(None);
    assert!(!app.trusts(), "external edit on disk revokes trust");

    // Project -> Forget project trust also clears trust on a project created in SiFlux.
    app.new_project("Sketch");
    assert!(app.trusts());
    frame(&mut app, &ctx, vec![]);
    let pos = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, clip)| (text == "Project" && clip.contains_rect(rect)).then(|| rect.center()))
        .expect("Project menu");
    click(&mut app, &ctx, pos);
    frame(&mut app, &ctx, vec![]);
    let pos = text_shapes(frame(&mut app, &ctx, vec![]))
        .find_map(|(text, rect, _)| (text == "Forget project trust").then(|| rect.center()))
        .expect("Forget project trust item");
    click(&mut app, &ctx, pos);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.trusts(), "Forget project trust revokes in-memory trust too");
}

#[test]
fn edits_of_an_assistant_keep_trust() {
    let (_fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.book.trust(&app.project).unwrap();
    app.vouch();
    let main = app.active.clone();
    let mut reply = answer();
    reply["files"] = json!([{"name": main, "text": "void setup() {}\nvoid loop() { tick(); }\n"}]);
    frame(&mut app, &ctx, vec![]);
    app.receive_agent(&reply.to_string()).unwrap();
    frame(&mut app, &ctx, vec![]);
    assert!(app.trusts() && !app.book.trusted(&app.project));
    app.keep_trust();
    assert!(app.book.trusted(&app.project), "it is remembered with the next build");
    // Switching boards keeps trust.
    app.select_board(named("mega2560")).unwrap();
    assert!(app.trusts());
    app.select_board(named("uno")).unwrap();
    // An assistant can't get around the question about a project that is not trusted.
    app.book.forget_trust(&app.project.name).unwrap();
    app.vouch();
    reply["files"][0]["text"] = json!("void setup() {}\nvoid loop() {}\n");
    app.receive_agent(&reply.to_string()).unwrap();
    assert!(!app.trusts());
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

#[test]
fn a_project_opens_with_a_fitting_panel_and_keeps_the_one_in_use() {
    let (fixture, mut app, ctx) = desktop();
    app.new_project("RGB");
    assert_eq!((app.wiring, app.panes.section), (true, 0));
    app.save(Some("Lights")).unwrap();
    app.wiring = false;
    app.save_session().unwrap();
    drop(app);
    let mut app = fixture.app();
    assert_eq!((app.wiring, app.panes.section), (false, 2), "its code opens with the files");

    // Another program changes the circuit.
    app.panes.section = crate::shell::LIBRARIES;
    let file = fixture.root().join("Lights").join("circuit.json");
    let mut graph: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    graph["layout"]["r1"] = json!([1000, 1000]);
    fs::write(&file, graph.to_string()).unwrap();
    come_back(&mut app, &ctx);
    assert_eq!(app.project.graph.as_ref().unwrap()["layout"]["r1"], json!([1000, 1000]));
    assert_eq!(app.panes.section, crate::shell::LIBRARIES);
}

#[test]
fn the_tab_of_a_file_that_was_only_looked_at_comes_back_as_one() {
    let (fixture, mut app, _ctx, _dir) = saved();
    app.panes.visit("AGENTS.md");
    app.save_session().unwrap();
    drop(app);
    let app = fixture.app();
    assert_eq!(app.panes.passing.as_deref(), Some("AGENTS.md"));
    assert!(app.panes.tabs.iter().any(|tab| tab == "AGENTS.md"));
}
