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
    symlink("/etc/hostname", &copy).unwrap();
    assert!(book.open("Arm").is_err(), "links in an edited copy are not followed");
    fs::remove_file(&copy).unwrap();
    fs::write(&copy, "#pragma once\n").unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
    book.open("Arm").unwrap();

    fs::DirBuilder::new().mode(0o700).create(dir.join("libraries/Other")).unwrap();
    assert!(book.open("Arm").unwrap_err().to_string().contains("not listed in siflux.lock"));
    fs::remove_dir(dir.join("libraries/Other")).unwrap();

    // Includes that leave the library open fine and are listed for review before a build.
    fs::write(&copy, "#include \"/etc/passwd\"\n").unwrap();
    let warnings = book.open("Arm").unwrap().snapshot("uno", false, None).unwrap().warnings;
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
    let error = opened.snapshot("uno", false, None).err().unwrap().to_string();
    assert!(error.contains("missing from this sketchbook"), "{error}");
}

#[test]
fn snapshots_carry_current_library_files() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let mut project = with_servo(&book);
    let snapshot = project.snapshot("uno", false, None).unwrap();
    let data: Value = serde_json::from_slice(&snapshot.bytes).unwrap();
    assert_eq!(data["libraries"][0]["dir"], "Servo");
    assert!(data["libraries"][0]["files"]["src/avr/Servo.cpp"].is_string());
    embedded_lab::desktop::validate(&snapshot.bytes).unwrap();
    edit(&mut project, "src/Servo.h", "#pragma once\nint changed;\n");
    let edited: Value = serde_json::from_slice(&project.snapshot("uno", false, None).unwrap().bytes).unwrap();
    assert_eq!(edited["libraries"][0]["files"]["src/Servo.h"], "#pragma once\nint changed;\n");
    assert!(!book.trusted(&project, "uno"));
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
    let snapshot = app.project.snapshot("uno", false, None).unwrap();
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

    // The + button offers both sources.
    let shapes: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![])).collect();
    let row = shapes.iter().find(|(s, ..)| s == "Libraries").unwrap().1.center().y;
    let count = shapes.iter().find(|(s, r, _)| s == "1" && (r.center().y - row).abs() < 4.).unwrap().1;
    click(&mut app, &ctx, pos2(count.right() + 20., row));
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
fn catalog_tab_searches_and_shows_what_adding_does() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|s| s.animation_time = 0.);
    app.open_catalog(None);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Library catalog") && view.contains("Download catalog"), "{view}");
    assert!(view.contains("goes online only when you"), "nothing is downloaded by opening the tab: {view}");

    app.catalog.load(crate::catalog::tests::catalog());
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("14 libraries") || view.contains("14 Nov 2023"), "{view}");
    ctx.memory_mut(|m| m.request_focus(Id::new("catalog-search")));
    frame(&mut app, &ctx, vec![Event::Text("display".into())]);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Add to project with 2 more"), "{view}");
    assert!(view.contains("Also needs Adafruit GFX Library 1.12.0, Adafruit BusIO 1.9.0"), "{view}");
    assert!(view.contains("Wire is not in the catalog") && !view.contains("ServoEasing"), "{view}");

    // A project library opens at its own entry, with its state.
    app.install_libraries(vec![small("Servo", "1.3.0")], true).unwrap();
    app.open_catalog(Some("Servo"));
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Update from 1.3.0") && view.contains("1.3.0 → 1.10.0"), "{view}");
    app.make_editable("Servo");
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Edited in this project") && view.contains("so no edits are lost"), "{view}");

    app.project.libraries.clear();
    app.install_libraries(vec![small("Servo", "1.10")], true).unwrap();
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("In this project"), "1.10 is the catalog's 1.10.0: {view}");

    // Arrow keys move through results while typing.
    app.open_catalog(None);
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    let view = dialog_labels(&mut app, &ctx);
    assert!(view.contains("Smooth movement."), "{view}");
}

#[test]
fn saved_catalogs_are_verified_before_use() {
    let (_fixture, mut app, ctx) = desktop();
    assert!(app.book.catalog().unwrap().is_none());
    app.book.save_catalog(b"damaged").unwrap();
    app.book.save_catalog(b"damaged again").unwrap();
    assert_eq!(app.book.catalog().unwrap().unwrap(), b"damaged again");
    assert!(app.book.names().unwrap().is_empty(), "never listed as a project");
    app.open_catalog(None);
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
