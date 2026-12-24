use super::*;
use crate::libraries::{Status, imported};
use std::{collections::BTreeMap, sync::Arc};

fn servo() -> crate::libraries::Imported {
    let files = BTreeMap::from([
        ("library.properties".to_owned(), "name=Servo\nversion=1.2.2\narchitectures=avr\n".to_owned()),
        ("src/Servo.h".to_owned(), "#pragma once\nvoid servo_attach(int pin);\n".to_owned()),
        ("src/avr/Servo.cpp".to_owned(), "#include \"../Servo.h\"\nvoid servo_attach(int) {}\n".to_owned()),
        ("examples/Sweep/Sweep.ino".to_owned(), "void setup() {}\nvoid loop() {}\n".to_owned()),
    ]);
    imported("Servo", files, 0).unwrap()
}

fn with_servo(book: &Book) -> Project {
    let mut project = Project::new("Sketch");
    project.rename("Arm").unwrap();
    let library = servo().library;
    book.store_library(&library).unwrap();
    project.add_library(library).unwrap();
    project
}

fn edit(project: &mut Project, path: &str, text: &str) {
    let library = project.library_mut("Servo").unwrap();
    library.make_editable().unwrap();
    library.edited.as_mut().unwrap().insert(path.into(), Arc::new(text.into()));
}

#[test]
fn projects_without_libraries_serialize_as_before() {
    let value = serde_json::to_value(Project::new("Sketch")).unwrap();
    assert!(value.get("libraries").is_none(), "trust fingerprints of existing projects must not change");
}

#[test]
fn originals_stay_in_the_store_and_edits_in_the_project() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let project = with_servo(&book);
    book.save(&project, None).unwrap();
    let dir = fixture.root().join("Arm");
    let lock = fs::read_to_string(dir.join("siflux.lock")).unwrap();
    assert!(lock.starts_with("{\n  \"schema\": 1,") && lock.ends_with("}\n"), "{lock}");
    assert!(lock.contains("\"dir\": \"Servo\"") && lock.contains(&project.libraries[0].base));
    assert!(!dir.join("libraries").exists(), "originals are not copied into the project");
    let store = fixture.root().join(".siflux-libraries").join(&project.libraries[0].base);
    assert!(store.join("files/src/avr/Servo.cpp").is_file());
    assert!(!book.names().unwrap().iter().any(|n| n.starts_with('.')));

    let opened = book.open("Arm").unwrap();
    assert_eq!(opened, project);
    assert_eq!(opened.libraries[0].status(), Status::Original);
    assert_eq!(opened.text("libraries/Servo/src/Servo.h").unwrap(), "#pragma once\nvoid servo_attach(int pin);\n");

    let mut changed = opened.clone();
    edit(&mut changed, "src/Servo.h", "#pragma once\n");
    book.save(&changed, Some(&opened)).unwrap();
    assert_eq!(fs::read_to_string(dir.join("libraries/Servo/src/Servo.h")).unwrap(), "#pragma once\n");
    assert!(dir.join("libraries/Servo/examples/Sweep/Sweep.ino").is_file(), "the whole copy is kept");
    let reopened = book.open("Arm").unwrap();
    assert_eq!(reopened, changed);
    assert_eq!(reopened.libraries[0].status(), Status::Edited(1));
    assert_eq!(
        fs::read_to_string(store.join("files/src/Servo.h")).unwrap(),
        "#pragma once\nvoid servo_attach(int pin);\n"
    );

    // Reverting removes the project copy. Removing the library removes the lock file.
    let mut reverted = reopened.clone();
    reverted.library_mut("Servo").unwrap().revert_all().unwrap();
    book.save(&reverted, Some(&reopened)).unwrap();
    assert!(!dir.join("libraries").exists());
    let mut removed = reverted.clone();
    removed.libraries.clear();
    book.save(&removed, Some(&reverted)).unwrap();
    assert!(!dir.join("siflux.lock").exists());
    assert!(store.is_dir(), "other projects may still use the original");
    assert!(!fixture.root().join(".siflux-stage").exists());
}

#[test]
fn tampered_linked_and_unlisted_library_files_are_rejected() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = with_servo(&book);
    edit(&mut project, "src/Servo.h", "#pragma once\n");
    book.save(&project, None).unwrap();
    let dir = fixture.root().join("Arm");
    let copy = dir.join("libraries/Servo/src/Servo.h");

    fs::remove_file(&copy).unwrap();
    let outside = fixture.0.join("outside");
    fs::write(&outside, "secret").unwrap();
    symlink(&outside, &copy).unwrap();
    assert!(book.open("Arm").is_err(), "links in an edited copy are not followed");
    fs::remove_file(&copy).unwrap();
    fs::write(&copy, "#pragma once\n").unwrap();
    book.open("Arm").unwrap();

    create_dir(&dir.join("libraries/Other")).unwrap();
    assert!(book.open("Arm").unwrap_err().to_string().contains("not listed in siflux.lock"));
    fs::remove_dir(dir.join("libraries/Other")).unwrap();

    // Includes that leave the library open fine and are listed for review before a build.
    fs::write(&copy, "#include \"/etc/passwd\"\n").unwrap();
    let warnings = book.open("Arm").unwrap().snapshot(named("uno"), false, None).unwrap().warnings;
    assert_eq!(warnings, ["libraries/Servo/src/Servo.h: includes the absolute path “/etc/passwd”"]);
    fs::write(&copy, "#pragma once\n").unwrap();

    let store =
        fixture.root().join(".siflux-libraries").join(&project.libraries[0].base).join("files/src/Servo.h");
    fs::write(&store, "tampered\n").unwrap();
    assert!(book.open("Arm").unwrap_err().to_string().contains("does not match its digest"));
}

#[test]
fn missing_originals_keep_projects_open_and_explain_builds() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let project = with_servo(&book);
    book.save(&project, None).unwrap();
    fs::remove_dir_all(fixture.root().join(".siflux-libraries")).unwrap();
    let opened = book.open("Arm").unwrap();
    assert_eq!(opened.libraries[0].status(), Status::Missing);
    let error = opened.snapshot(named("uno"), false, None).err().unwrap().to_string();
    assert!(error.contains("missing from this sketchbook"), "{error}");
}

#[test]
fn snapshots_carry_current_library_files() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = with_servo(&book);
    let snapshot = project.snapshot(named("uno"), false, None).unwrap();
    let data: Value = serde_json::from_slice(&snapshot.bytes).unwrap();
    assert_eq!(data["libraries"][0]["dir"], "Servo");
    assert!(data["libraries"][0]["files"]["src/avr/Servo.cpp"].is_string());
    embedded_lab::desktop::validate(&snapshot.bytes).unwrap();
    edit(&mut project, "src/Servo.h", "#pragma once\nint changed;\n");
    let edited: Value =
        serde_json::from_slice(&project.snapshot(named("uno"), false, None).unwrap().bytes).unwrap();
    assert_eq!(edited["libraries"][0]["files"]["src/Servo.h"], "#pragma once\nint changed;\n");
    assert!(!book.trusted(&project, named("uno")));
}

#[test]
fn drafts_restore_edited_libraries() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = with_servo(&book);
    edit(&mut project, "src/Servo.h", "#pragma once\n");
    book.recoverable(Some(&project)).unwrap();
    let draft = book.draft().unwrap().unwrap();
    assert_eq!(draft, project);
    assert!(draft.libraries[0].original.is_some(), "drafts reattach originals for comparison");
    assert_eq!(draft.libraries[0].status(), Status::Edited(1));
}

#[test]
fn duplicate_libraries_are_refused() {
    let fixture = Fixture::new();
    let mut project = with_servo(&fixture.book());
    let again = project.add_library(servo().library).unwrap_err().to_string();
    assert!(again.contains("already in this project"), "{again}");
    assert_eq!(project.libraries.len(), 1);
}

#[test]
fn code_search_reaches_libraries_when_asked() {
    let (_fixture, mut app, ctx) = desktop();
    app.install_library(servo()).unwrap();
    let main = app.active.clone();
    frame(&mut app, &ctx, vec![key(Key::F, Modifiers::CTRL)]);
    frame(&mut app, &ctx, vec![Event::Text("SERVO_attach".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Nothing here. Try Libraries"));
    // The options are drawn last, after the Libraries of the file tree.
    let output = frame(&mut app, &ctx, vec![]);
    let option = text_shapes(output).filter(|(s, ..)| s == "Libraries").last().unwrap().1.center();
    click(&mut app, &ctx, option);
    frame(&mut app, &ctx, vec![]);
    let labels = dialog_labels(&mut app, &ctx);
    assert!(labels.contains("2 found") && app.active == main, "typing does not leave the file: {labels}");
    dialog_click(&mut app, &ctx, "void servo_attach(int pin);");
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!((app.active.as_str(), app.editor.line), ("libraries/Servo/src/Servo.h", 1));
    assert_eq!(app.project.libraries[0].status(), Status::Original);
}

#[test]
fn typing_in_an_original_file_asks_then_edits_this_project_only() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.install_library(servo()).unwrap();
    assert!(app.notice.contains("Added Servo 1.2.2"));
    let tree = dialog_labels(&mut app, &ctx);
    for expected in ["Libraries", "Servo 1.2.2", "Original", "src/Servo.h"] {
        assert!(tree.contains(expected), "{expected} missing from {tree}");
    }
    assert!(!tree.contains("Sweep.ino"), "examples stay out of the tree");

    app.open_library_file("Servo", "src/Servo.h");
    let tab = app.active.clone();
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Original · read-only") && view.contains("Edit for this project"), "{view}");
    assert!(view.contains("Servo/src/Servo.h"), "the tab shows the library path");

    let editor = ctx.read_response(Id::new(("source", app.editor.session, tab.as_str()))).unwrap().rect;
    click(&mut app, &ctx, editor.left_top() + vec2(4., 6.));
    frame(&mut app, &ctx, vec![key(Key::Home, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("// ".into())]);
    assert!(matches!(app.dialog, Some(Dialog::EditLibrary { .. })), "editing an original asks first");
    assert_eq!(app.project.libraries[0].status(), Status::Original, "nothing changes before confirming");
    dialog_click(&mut app, &ctx, "Make editable");
    let library = &app.project.libraries[0];
    assert_eq!(library.status(), Status::Edited(1));
    assert!(app.project.text(&tab).unwrap().starts_with("// "), "{:?}", app.project.text(&tab));
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Edited · 1") && view.contains("Compare with original"), "{view}");

    // Comparing opens a tab with line numbers and the change marked, not a modal.
    app.open_compare("Servo", None);
    let view = dialog_labels(&mut app, &ctx);
    for expected in ["Servo · diff", "1 changed file", "+1", "−1", "src/Servo.h", "Copy patch", "Revert all…"]
    {
        assert!(view.contains(expected), "{expected} missing from {view}");
    }
    assert!(app.dialog.is_none());
    let patch = app.libraries.compare.as_ref().unwrap().patch.clone();
    assert!(patch.contains("--- a/Servo/src/Servo.h\n+++ b/Servo/src/Servo.h\n"), "{patch}");
    assert!(patch.contains("\n-#pragma once\n+// #pragma once\n"), "{patch}");
    dialog_click(&mut app, &ctx, "Copy patch");
    assert!(app.notice.starts_with("Patch copied"), "{}", app.notice);

    // A header row opens that file's own comparison, which can revert it.
    frame(&mut app, &ctx, vec![]);
    let header = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter_map(|(s, r, _)| (s == "src/Servo.h").then(|| r.center()))
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap();
    click(&mut app, &ctx, header);
    assert_eq!(app.active, "compare:libraries/Servo/src/Servo.h");
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Servo.h · diff") && view.contains("Open file"), "{view}");
    dialog_click(&mut app, &ctx, "Revert file");
    assert_eq!(app.project.libraries[0].status(), Status::Edited(0));
    assert!(dialog_labels(&mut app, &ctx).contains("No differences from the original."));

    app.revert_library("Servo");
    assert_eq!(app.project.libraries[0].status(), Status::Original);
    app.remove_library("Servo");
    assert!(app.project.libraries.is_empty() && !app.panes.tabs.contains(&tab));
    assert!(!app.panes.tabs.iter().any(|t| t.starts_with("compare:")), "{:?}", app.panes.tabs);
    assert_eq!(app.active, app.project.main());
}

#[test]
fn unusual_folders_ask_once_and_add_anyway() {
    let (fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    let lib = fixture.0.join("Fonts");
    fs::create_dir_all(lib.join("src")).unwrap();
    fs::write(lib.join("library.properties"), "name=Big Fonts\nversion=2.0\n").unwrap();
    fs::write(lib.join("src/Fonts.h"), "#pragma once\n#include \"../../secret.h\"\n").unwrap();
    fs::write(lib.join("src/fonts.c"), "//\n".repeat(3 << 20)).unwrap();

    app.read_library(&ctx, lib.clone(), false);
    let settle = |app: &mut App| {
        for _ in 0..500 {
            app.poll_libraries(&ctx);
            frame(app, &ctx, vec![]);
            if !app.libraries.busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("library read did not finish");
    };
    settle(&mut app);
    let Some(Dialog::ConfirmLibrary { questions, .. }) = &app.dialog else {
        panic!("no question: {}", app.notice)
    };
    assert!(questions.iter().any(|q| q.contains("src/fonts.c is 9.0 MB")), "{questions:?}");
    assert!(questions.iter().any(|q| q.contains("leaves the library")), "{questions:?}");
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Add Fonts anyway?") && view.contains("Cancel"), "{view}");
    assert!(!view.contains("Reading library"), "status text stays out of dialogs: {view}");
    assert!(app.project.libraries.is_empty(), "nothing is added before confirming");

    dialog_click(&mut app, &ctx, "Add anyway");
    settle(&mut app);
    assert!(app.dialog.is_none());
    assert_eq!(app.project.libraries[0].label(), "Big Fonts 2.0");
    assert!(app.notice.contains("1 include to review"), "{}", app.notice);
    let snapshot = app.project.snapshot(named("uno"), false, None).unwrap();
    assert_eq!(snapshot.warnings.len(), 1, "{:?}", snapshot.warnings);

    // Large files open on request.
    app.open_library_file("Big_Fonts", "src/fonts.c");
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Opening it may be slow") && view.contains("Open anyway"), "{view}");
}

#[test]
fn zip_archives_ask_once_and_add_anyway() {
    use crate::libraries::{archive, item};
    let (fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    let zip = fixture.0.join("Tiny-1.0.zip");
    let items = [
        item("Tiny-master/library.properties", "name=Tiny\nversion=1.0\n"),
        item("Tiny-master/src/Tiny.h", b"// \xa9\n"),
    ];
    fs::write(&zip, archive(&items, "")).unwrap();
    let settle = |app: &mut App| {
        for _ in 0..500 {
            app.poll_libraries(&ctx);
            if !app.libraries.busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("library read did not finish");
    };
    app.read_library(&ctx, zip.clone(), false);
    settle(&mut app);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Add Tiny-1.0.zip anyway?") && view.contains("not UTF-8"), "{view}");
    assert!(app.project.libraries.is_empty(), "nothing is added before confirming");
    dialog_click(&mut app, &ctx, "Add anyway");
    settle(&mut app);
    assert_eq!(app.project.libraries[0].label(), "Tiny 1.0");
    assert!(app.book.store_library(&app.project.libraries[0]).is_ok());

    fs::write(&zip, "not an archive").unwrap();
    app.read_library(&ctx, zip, false);
    settle(&mut app);
    assert!(app.notice.contains("damaged or not a .zip file"), "{}", app.notice);

    // + in the Files tree opens the Libraries panel, whose own + offers both sources.
    let shapes: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![])).collect();
    let row = shapes.iter().find(|(s, ..)| s == "Libraries").unwrap().1.center().y;
    let count = shapes.iter().find(|(s, r, _)| s == "1" && (r.center().y - row).abs() < 4.).unwrap().1;
    click(&mut app, &ctx, pos2(count.right() + 20., row));
    assert_eq!(app.panes.section, crate::shell::LIBRARIES);
    let shapes: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![])).collect();
    let row = shapes.iter().find(|(s, ..)| s == "Libraries").unwrap().1.center().y;
    let side = ctx.read_response(Id::new("side").with("__resize")).unwrap().rect.center().x;
    click(&mut app, &ctx, pos2(side - 22., row));
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Add library from folder…") && view.contains("Add library from .zip…"), "{view}");
}

#[test]
fn adding_again_restores_a_missing_original() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = with_servo(&book);
    project.libraries[0].original = None;
    project.add_library(servo().library).unwrap();
    assert_eq!(project.libraries[0].status(), Status::Original);
    edit(&mut project, "src/Servo.h", "#pragma once\n");
    project.libraries[0].original = None;
    project.add_library(servo().library).unwrap();
    assert_eq!(project.libraries[0].status(), Status::Edited(1), "edits survive");
}

fn small(name: &str, version: &str) -> crate::libraries::Imported {
    let files = BTreeMap::from([
        ("library.properties".to_owned(), format!("name={name}\nversion={version}\n")),
        ("a.h".to_owned(), "#pragma once\n".to_owned()),
    ]);
    imported(name, files, 0).unwrap()
}

#[test]
fn catalog_downloads_join_together_or_not_at_all() {
    let (_fixture, mut app, _ctx) = desktop();
    app.install_libraries(vec![small("Top", "1.0"), small("Base", "1.0")], true).unwrap();
    let labels = |app: &App| app.project.libraries.iter().map(|l| l.label()).collect::<Vec<_>>();
    assert_eq!(labels(&app), ["Base 1.0", "Top 1.0"]);
    assert!(app.notice.starts_with("Added Top 1.0 and Base 1.0"), "{}", app.notice);

    // The chosen library changes version. A dependency already here stays as it is.
    app.install_libraries(vec![small("Top", "2.0"), small("Base", "9.0")], true).unwrap();
    assert_eq!(labels(&app), ["Base 1.0", "Top 2.0"]);
    // From a folder nothing is replaced, and one failure adds nothing.
    assert!(app.install_libraries(vec![small("Top", "3.0"), small("New", "1.0")], false).is_err());
    assert_eq!(labels(&app), ["Base 1.0", "Top 2.0"]);

    // Edits are never replaced, and a missing original is only restored by the same files.
    app.make_editable("Top");
    let error = app.install_libraries(vec![small("Top", "3.0")], true).unwrap_err().to_string();
    assert!(error.contains("edited in this project"), "{error}");
    app.project.library_mut("Top").unwrap().edited = None;
    app.project.library_mut("Top").unwrap().original = None;
    assert!(app.install_libraries(vec![small("Top", "3.0")], true).is_err());
    app.install_libraries(vec![small("Top", "2.0")], true).unwrap();
    assert_eq!(app.notice, "Restored the original of Top 2.0");
}

#[test]
fn libraries_panel_searches_and_shows_what_adding_does() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.panes.layout.left = false;
    sidebar_click(&mut app, &ctx, "Libraries");
    let view = dialog_labels(&mut app, &ctx);
    assert!(app.panes.layout.left && view.contains("Download catalog"), "{view}");
    assert!(view.contains("goes online only when you"), "nothing is downloaded by opening the panel: {view}");

    app.catalog.load(crate::libraries::catalog::tests::catalog());
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Most used") && view.contains("14 Nov 2023"), "{view}");
    assert!(!view.contains("Add to project"), "everything starts closed: {view}");
    // Enter opens the first result.
    frame(&mut app, &ctx, vec![Event::Text("display".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Add 3 libraries") && view.contains("Also add the 2 libraries it needs"), "{view}");
    assert!(view.contains("Adafruit GFX Library") && view.contains("Adafruit BusIO"), "{view}");
    assert!(view.contains("Wire is not in the catalog") && !view.contains("ServoEasing"), "{view}");

    // A project library opens at its own row, with its state.
    app.install_libraries(vec![small("Servo", "1.3.0")], true).unwrap();
    app.open_libraries(Some("Servo"));
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("In this project · 1") && view.contains("1 update"), "{view}");
    assert!(view.contains("Update · ") && view.contains("1.3.0 → 1.10.0"), "{view}");
    app.make_editable("Servo");
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Edited in this project") && view.contains("so no edits are lost"), "{view}");

    // The heading already says these are in the project, so rows describe the library instead.
    app.project.libraries.clear();
    app.install_libraries(vec![small("Servo", "1.10"), small("Local", "1.0")], true).unwrap();
    app.catalog.load(crate::libraries::catalog::tests::catalog());
    let view = dialog_labels(&mut app, &ctx);
    assert!(
        view.contains("Files")
            && view.contains("Edit")
            && !view.contains("Update · ")
            && !view.contains("Change version"),
        "1.10 is the catalog's 1.10.0: {view}"
    );
    assert!(!view.lines().any(|l| l == "In this project"), "{view}");

    // Among search results there is no such heading.
    app.open_libraries(None);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("servo".into())]);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("results") && view.lines().any(|l| l == "In this project"), "{view}");
    // Arrow keys open results while typing.
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    }
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Smooth movement."), "{view}");
}

#[test]
fn a_clicked_library_opens_in_place_and_offers_its_header() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.install_libraries(vec![small("Alpha", "1.0"), small("Beta", "1.0"), small("Gamma", "1.0")], true).unwrap();
    app.catalog.load(crate::libraries::catalog::tests::catalog());
    app.open_libraries(None);
    let find = |app: &mut App, name: &str| {
        frame(app, &ctx, vec![]);
        let hit = text_shapes(frame(app, &ctx, vec![])).find(|(s, r, _)| s == name && r.left() < 400.);
        hit.unwrap_or_else(|| panic!("{name} is not shown")).1
    };
    let at = find(&mut app, "Alpha");
    click(&mut app, &ctx, at.center());
    assert_eq!(find(&mut app, "Alpha").top(), at.top());
    let gamma = find(&mut app, "Gamma");
    assert!(gamma.top() > at.top() + 150., "details push later rows down");
    // Closing Alpha above must not move Gamma from under the pointer further than the list allows.
    click(&mut app, &ctx, gamma.center());
    assert!(find(&mut app, "Gamma").top() <= gamma.top());

    let insert = find(&mut app, "Insert");
    click(&mut app, &ctx, insert.center());
    let main = app.project.main();
    assert!(app.project.files[&main].contains("#include <a.h>\n"), "{}", app.project.files[&main]);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("✔ in sketch") && view.contains("Not in Arduino’s catalog"), "{view}");
    let at_top = |app: &mut App| {
        frame(app, &ctx, vec![]);
        text_shapes(frame(app, &ctx, vec![]))
            .any(|(s, r, clip)| s.starts_with("In this project ·") && clip.contains(r.center()))
    };
    // A new search starts at its first result, wherever the list was.
    let many = (0..40).map(|i| small(&format!("Filler{i:02}"), "1.0")).collect();
    app.install_libraries(many, true).unwrap();
    let over = Event::PointerMoved(insert.center());
    let wheel =
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0., -900.), modifiers: Modifiers::NONE };
    frame(&mut app, &ctx, vec![over]);
    frame(&mut app, &ctx, vec![wheel]);
    for _ in 0..60 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(!at_top(&mut app), "scrolled away");
    app.open_libraries(None);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("l".into())]);
    assert!(at_top(&mut app), "back at the top");
    app.open_libraries(Some("Gamma"));
    dialog_labels(&mut app, &ctx);
    // Clicking the open row closes it.
    let row = find(&mut app, "Gamma");
    click(&mut app, &ctx, row.center());
    assert!(!dialog_labels(&mut app, &ctx).contains("✔ in sketch"));
}

#[test]
fn includes_join_the_unconditional_ones() {
    use crate::libraries::{includes, with_include};
    let add = |s: &str| with_include(s, "X.h");
    assert_eq!(add(""), "#include <X.h>\n");
    assert_eq!(add("void setup() {}\n"), "#include <X.h>\n\nvoid setup() {}\n");
    assert_eq!(add("// Hi\n#include <A.h>\nint a;\n"), "// Hi\n#include <A.h>\n#include <X.h>\nint a;\n");
    assert_eq!(add("#include \"a.h\""), "#include \"a.h\"\n#include <X.h>\n");
    let guarded = "#include <A.h>\n#ifdef Y\n#include <B.h>\n#endif\n/*\n#include <C.h>\n*/\n";
    assert_eq!(add(guarded), guarded.replacen("<A.h>\n", "<A.h>\n#include <X.h>\n", 1));
    assert!(includes("  # include < X.h >\n", "X.h") && includes("#include \"X.h\"", "X.h"));
    assert!(!includes("// #include <X.h>\n#include <XX.h>", "X.h"));
}

#[test]
fn libraries_name_their_headers_and_examples() {
    let files = [
        ("library.properties", "name=DHT sensor\nversion=1\n"),
        ("src/A.h", ""),
        ("src/DHT_Sensor.h", ""),
        ("src/inner/B.h", ""),
        ("examples/Test/Test.ino", ""),
        ("examples/ESP32/Web/Web.ino", ""),
        ("examples/Test/util.h", ""),
    ];
    let files: BTreeMap<_, _> = files.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    let library = imported("DHT", files.clone(), 0).unwrap().library;
    assert_eq!(library.headers(), ["DHT_Sensor.h", "A.h"]);
    let names: Vec<_> = library.examples().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["ESP32/Web", "Test"]);
    let mut listed = files;
    listed.get_mut("library.properties").unwrap().push_str("includes=B.h, A.h\n");
    assert_eq!(imported("DHT", listed, 0).unwrap().library.headers(), ["B.h", "A.h"]);
}

#[test]
fn catalog_headers_show_all_with_copy_and_drawers_expand_on_click() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    let files = BTreeMap::from([
        (
            "library.properties".to_owned(),
            "name=MultiHdr\nversion=1.0.0\nincludes=One.h, Two.h, Three.h, Four.h, Five.h, Six.h\n".to_owned(),
        ),
        ("src/One.h".to_owned(), "#pragma once\n".to_owned()),
        ("examples/esp32/Client/Client.ino".to_owned(), "void setup() {}\nvoid loop() {}\n".to_owned()),
    ]);
    app.install_library(imported("MultiHdr", files, 0).unwrap()).unwrap();
    app.catalog.load(crate::libraries::catalog::tests::catalog());
    app.open_libraries(Some("MultiHdr"));

    let view = dialog_labels(&mut app, &ctx);
    for header in ["<One.h>", "<Two.h>", "<Three.h>", "<Four.h>", "<Five.h>", "<Six.h>"] {
        assert!(view.contains(header), "{header} should be shown without expanding: {view}");
    }
    assert!(view.contains("Examples") && view.contains("1 sketch"), "{view}");
    assert!(!view.contains("Client"), "examples start collapsed: {view}");

    let find = |app: &mut App, label: &str| {
        frame(app, &ctx, vec![]);
        text_shapes(frame(app, &ctx, vec![]))
            .find(|(s, r, _)| s == label && r.left() < 400.)
            .unwrap_or_else(|| panic!("{label} is not shown"))
            .1
    };
    let ex = find(&mut app, "Examples");
    click(&mut app, &ctx, ex.center());
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Client") && view.contains("esp32"), "examples expand with board tag: {view}");

    // Opening a catalog-only library shows a clickable Copy button beside its header.
    let gfx = find(&mut app, "Adafruit GFX Library");
    click(&mut app, &ctx, gfx.center());
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("<Adafruit_GFX.h>") && view.contains("Copy"), "{view}");
    let copy = find(&mut app, "Copy");
    click(&mut app, &ctx, copy.center());
    assert_eq!(app.notice, "Copied #include <Adafruit_GFX.h>");
    assert!(dialog_labels(&mut app, &ctx).contains("✔ Copied"));

    // Details start collapsed and expand on click.
    assert!(!dialog_labels(&mut app, &ctx).contains("Used by"));
    let details = find(&mut app, "Details");
    click(&mut app, &ctx, details.center());
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Board") && view.contains("Used by"), "{view}");
}

#[test]
fn saved_catalogs_are_verified_before_use() {
    let (_fixture, mut app, ctx) = desktop();
    assert!(app.book.catalog().unwrap().is_none());
    app.book.save_catalog(b"damaged").unwrap();
    app.book.save_catalog(b"damaged again").unwrap();
    assert_eq!(app.book.catalog().unwrap().unwrap(), b"damaged again");
    assert!(app.book.names().unwrap().is_empty(), "never listed as a project");
    app.open_libraries(None);
    for _ in 0..200 {
        frame(&mut app, &ctx, vec![]);
        app.poll_catalog(&ctx);
        if dialog_labels(&mut app, &ctx).contains("is damaged. Download it again.") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("no error shown");
}
