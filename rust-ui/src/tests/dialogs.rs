use super::*;
use crate::{app::dialogs::Then, shortcuts::Shortcut};

/// Makes a saved sketch look as if it was last edited this many hours ago.
fn edited(fixture: &Fixture, name: &str, hours: u64) {
    let time = std::time::SystemTime::now() - Duration::from_secs(hours * 3600 + 60);
    for file in fs::read_dir(fixture.root().join(name)).unwrap() {
        fs::OpenOptions::new().write(true).open(file.unwrap().path()).unwrap().set_modified(time).unwrap();
    }
}

/// The sketches in the open picker from top to bottom.
fn listed(app: &mut App, ctx: &Context, names: &[&str]) -> Vec<String> {
    frame(app, ctx, vec![]);
    let mut rows: Vec<_> = text_shapes(frame(app, ctx, vec![]))
        .filter(|(text, ..)| names.contains(&text.as_str()))
        .map(|(text, rect, _)| (rect.top(), text))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, text)| text).collect()
}

#[test]
fn picker_sorts_and_filters_by_circuit() {
    let (fixture, mut app, ctx) = desktop();
    let names = ["alarm", "Blink", "Clock"];
    for name in names {
        save_sketch(&app.book, name);
    }
    let mut lamp = Project::new("Circuit");
    lamp.rename("Blink").unwrap();
    fs::remove_dir_all(fixture.root().join("Blink")).unwrap();
    app.book.save(&lamp, None).unwrap();
    for (name, hours) in [("alarm", 5), ("Blink", 72), ("Clock", 1)] {
        edited(&fixture, name, hours);
    }
    app.open_menu();
    assert_eq!(listed(&mut app, &ctx, &names), ["Clock", "alarm", "Blink"]);
    let shown = dialog_labels(&mut app, &ctx);
    for text in ["1h ago", "5h ago", "3d ago", "3 sketches"] {
        assert!(shown.contains(text), "{text}: {shown}");
    }
    dialog_click(&mut app, &ctx, "Recent");
    assert_eq!(listed(&mut app, &ctx, &names), names);
    dialog_click(&mut app, &ctx, "Code only");
    assert_eq!(listed(&mut app, &ctx, &names), ["alarm", "Clock"]);
    assert!(dialog_labels(&mut app, &ctx).contains("2 of 3"));
    // The search still has the keyboard.
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("clo".into())]);
    assert_eq!(listed(&mut app, &ctx, &names), ["Clock"]);
    let circuit = text_shapes(frame(&mut app, &ctx, vec![])).filter(|(text, ..)| text == "Circuit").last();
    click(&mut app, &ctx, circuit.unwrap().1.center());
    assert!(dialog_labels(&mut app, &ctx).contains("No matching sketches"));
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND), key(Key::Backspace, Modifiers::NONE)]);
    assert_eq!(listed(&mut app, &ctx, &names), ["Blink"]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none() && app.project.name == "Blink");
}

#[test]
fn picker_filters_scrolls_and_opens_from_the_keyboard() {
    let (fixture, mut app, ctx) = desktop();
    save_sketch(&app.book, "Alpha");
    for n in 0..9 {
        save_sketch(&app.book, &format!("Lamp_{n}"));
        edited(&fixture, &format!("Lamp_{n}"), n);
    }
    app.open_menu();
    assert!(dialog_labels(&mut app, &ctx).contains("10 sketches"));
    let filtered = labels(frame(&mut app, &ctx, vec![Event::Text("aMP".into())]));
    assert!(filtered.contains("9 of 10") && !filtered.contains("Alpha"), "{filtered}");
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    }
    assert!(
        text_shapes(frame(&mut app, &ctx, vec![]))
            .any(|(s, rect, clip)| s == "Lamp_8" && clip.contains_rect(rect))
    );
    frame(&mut app, &ctx, vec![key(Key::ArrowUp, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none() && app.saved);
    assert_eq!(app.project.name, "Lamp_7");
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("lamp_7".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Current"));
}

#[test]
fn picker_empty_filter_cancel_and_read_failure_preserve_edits() {
    let (fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    let draft = app.project.clone();
    app.open_menu();
    assert!(dialog_labels(&mut app, &ctx).contains("No saved sketches"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    save_sketch(&app.book, "Valid");
    fs::create_dir(fixture.root().join("Broken")).unwrap();
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    // It has no files and so no date, which puts it last.
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(dialog_labels(&mut app, &ctx).contains("Cannot open Broken"));
    frame(&mut app, &ctx, vec![Event::Text("absent".into())]);
    let empty = dialog_labels(&mut app, &ctx);
    assert!(empty.contains("No matching sketches") && !empty.contains("Cannot open Broken"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(matches!(app.dialog, Some(Dialog::Open(_))));
    let clear = text_shapes(frame(&mut app, &ctx, vec![]))
        .filter_map(|(s, rect, _)| (s == "×").then(|| rect.center()))
        .last()
        .unwrap();
    click(&mut app, &ctx, clear);
    dialog_click(&mut app, &ctx, "Valid");
    assert!(matches!(app.dialog, Some(Dialog::Open(_))));
    dialog_click(&mut app, &ctx, "Open");
    assert!(
        matches!(app.dialog, Some(Dialog::Replace(ref to, _)) if to.saved && !to.blank && to.project.name == "Valid")
    );
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && app.project == draft);
}

#[test]
fn picker_switches_books_and_opens_only_an_unsaved_copy() {
    // Declare `other` before `app` so `app.sketch_book` drops before `other`'s temp dir is removed on Windows.
    let other = Fixture::new();
    let (_fixture, mut app, ctx) = desktop();
    save_sketch(&other.book(), "Imported");
    save_sketch(&app.book, "Local");
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("loc".into())]);
    let select = |app: &mut App, result| {
        let Some(Dialog::Open(picker)) = &mut app.dialog else { panic!("Expected sketch picker") };
        picker.selected_folder(result);
    };
    select(&mut app, Ok(None));
    assert!(dialog_labels(&mut app, &ctx).contains("1 of 1"));
    select(&mut app, Ok(Some(other.root().join("missing"))));
    assert!(dialog_labels(&mut app, &ctx).contains("Cannot read this sketchbook"));
    for back in [true, false] {
        select(&mut app, Ok(Some(other.root())));
        let found = dialog_labels(&mut app, &ctx);
        assert!(found.contains("Imported"), "{found}");
        // Browsing another sketchbook does not lock it.
        assert!(Book::existing(&other.root()).is_ok());
        if back {
            dialog_click(&mut app, &ctx, "← Sketchbook");
            let local = dialog_labels(&mut app, &ctx);
            assert!(local.contains("1 of 1"), "{local}");
        }
    }
    dialog_click(&mut app, &ctx, "Imported");
    dialog_click(&mut app, &ctx, "Imported");
    assert!(app.dialog.is_none() && app.saved);
    assert_eq!(app.project.name, "Imported");
    assert!(app.sketch_book.as_ref().is_some_and(|b| b.same(&other.book())));
    assert_eq!(app.book.names().unwrap(), ["Local"]);
    assert!(other.book().open("Imported").unwrap().same_work(&app.project));

    // Picking a single sketch folder directly opens it in place without an extra list step.
    save_sketch(&other.book(), "Direct");
    app.open_menu();
    dialog_labels(&mut app, &ctx);
    select(&mut app, Ok(Some(other.root().join("Direct"))));
    dialog_labels(&mut app, &ctx);
    assert!(app.dialog.is_none() && app.saved);
    assert_eq!(app.project.name, "Direct");
    assert!(app.sketch_book.as_ref().is_some_and(|b| b.same(&other.book())));
}

#[test]
fn close_dialog_offers_save_recovery_and_cancel() {
    let (_fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    app.notice = "Unrelated status".into();
    app.dialog = Some(Dialog::Close(None));
    let labels = dialog_labels(&mut app, &ctx);
    assert_eq!(labels.matches("Unrelated status").count(), 1);
    for expected in [
        "Save changes before quitting?",
        "Untitled.ino has unsaved changes.",
        "Save and quit",
        "Don’t save",
        "Cancel",
    ] {
        assert!(labels.contains(expected), "{expected} missing from {labels}");
    }
    let mut shapes = text_shapes(frame(&mut app, &ctx, vec![]));
    let title = shapes.find(|(s, ..)| s == "Save changes before quitting?").unwrap().1;
    let action = shapes.find(|(s, ..)| s == "Save and quit").unwrap().1;
    assert!((50. ..90.).contains(&(action.center().y - title.center().y)), "{title:?} {action:?}");
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none());
    assert!(!app.closing);
}

#[test]
fn close_dialog_quit_keeps_recovery_copy() {
    let (fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Don’t save");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.draft().unwrap(), Some(app.project.clone()));

    let draft = app.project.clone();
    drop(app);
    let reopened = fixture.app();
    assert!(reopened.dialog.is_none());
    assert!(reopened.dirty());
    assert!(!reopened.saved);
    assert_eq!(reopened.project, draft);
    assert_eq!(reopened.book.draft().unwrap(), Some(draft));
}

#[test]
fn close_dialog_save_new_project_asks_for_name_then_quits() {
    let (_fixture, mut app, ctx) = desktop();
    edit_draft(&mut app);
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(!app.closing);
    assert!(matches!(app.dialog, Some(Dialog::Save(_, Then::Quit))));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.open("Untitled").unwrap(), app.project);
    assert!(app.book.draft().unwrap().is_none());
}

#[test]
fn another_project_opens_with_or_without_the_changes_saved() {
    let (fixture, mut app, ctx) = desktop();
    save_sketch(&app.book, "Valid");
    let valid = app.book.open("Valid").unwrap();
    edit_draft(&mut app);
    let draft = app.project.clone();
    app.choose(valid.clone(), true);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Save changes before opening Valid?") && !shown.contains("chats"), "{shown}");
    // It has no name yet.
    dialog_click(&mut app, &ctx, "Save and open");
    assert!(matches!(app.dialog, Some(Dialog::Save(_, Then::Switch(_)))) && app.project == draft);
    dialog_click(&mut app, &ctx, "Save and open");
    assert!(app.dialog.is_none() && app.project.name == "Valid" && !app.dirty());
    assert!(app.book.open("Untitled").unwrap().same_work(&draft));

    // With a name it is saved at once, unless that fails.
    edit_draft(&mut app);
    let edited = app.project.clone();
    app.new_project("Circuit");
    assert!(dialog_labels(&mut app, &ctx).contains("Save changes before starting a new circuit?"));
    fs::write(fixture.root().join("Valid/Valid.ino"), "// changed on disk").unwrap();
    let (folder, away) = (fixture.root().join("Valid"), fixture.root().join("Away"));
    fs::rename(&folder, &away).unwrap();
    dialog_click(&mut app, &ctx, "Save and start");
    assert!(dialog_labels(&mut app, &ctx).contains("Valid cannot be read any more") && app.project == edited);
    fs::rename(&away, &folder).unwrap();
    // It goes on after the choice between two versions, and not without one.
    dialog_click(&mut app, &ctx, "Save and start");
    dialog_click(&mut app, &ctx, "Cancel");
    assert!(app.dialog.is_none() && app.project == edited);
    app.new_project("Circuit");
    dialog_click(&mut app, &ctx, "Save and start");
    assert!(matches!(app.dialog, Some(Dialog::Clash(_))));
    dialog_click(&mut app, &ctx, "Keep mine");
    assert!(app.dialog.is_none() && app.project.graph.is_some() && !app.saved);
    assert!(app.book.open("Valid").unwrap().same_work(&edited));

    // The project that is open already keeps what was just saved.
    app.choose(app.book.open("Valid").unwrap(), true);
    app.project.files.insert("more.h".into(), "// more".into());
    app.choose(app.book.open("Valid").unwrap(), true);
    dialog_click(&mut app, &ctx, "Save and open");
    assert!(app.project.files.contains_key("more.h") && !app.dirty() && app.saved);
    app.project.files.insert("lost.h".into(), "// lost".into());
    app.choose(app.book.open("Valid").unwrap(), true);
    dialog_click(&mut app, &ctx, "Don’t save");
    assert!(!app.project.files.contains_key("lost.h") && !app.dirty());
}

#[test]
fn close_dialog_save_failure_stays_open_and_keeps_recovery_option() {
    let (fixture, mut app, ctx) = desktop();
    app.save(Some("Blink")).unwrap();
    edit_draft(&mut app);
    fs::rename(fixture.root().join("Blink"), fixture.root().join("Away")).unwrap();
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(!app.closing);
    assert!(app.notice.contains("Blink cannot be read any more"));
    app.notice = "Ready".into();
    assert!(dialog_labels(&mut app, &ctx).contains("Blink cannot be read any more"));
    dialog_click(&mut app, &ctx, "Don’t save");
    assert!(app.closing);
    assert!(app.dialog.is_none());
    assert_eq!(app.book.draft().unwrap(), Some(app.project.clone()));
}

#[test]
fn quitting_goes_on_after_a_choice_between_two_versions() {
    let (fixture, mut app, ctx) = desktop();
    app.save(Some("Blink")).unwrap();
    edit_draft(&mut app);
    fs::write(fixture.root().join("Blink/Blink.ino"), "// changed on disk").unwrap();
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Save and quit");
    assert!(!app.closing && matches!(app.dialog, Some(Dialog::Clash(_))));
    dialog_click(&mut app, &ctx, "Use disk version");
    assert!(app.closing && app.dialog.is_none());
    assert_eq!(app.book.open("Blink").unwrap().files["Blink.ino"], "// changed on disk");
}

#[test]
fn saving_shows_the_place_and_says_when_a_name_is_taken() {
    let (_fixture, mut app, ctx) = desktop();
    save_sketch(&app.book, "Lamp");
    app.project.files.insert("second.ino".into(), "// second".into());
    let project = app.project.clone();
    app.ask_save(false);
    assert!(dialog_labels(&mut app, &ctx).contains("Sketchbook / Untitled / Untitled.ino"));
    for (name, error) in [
        ("Lamp", "Lamp already exists. Choose another name."),
        // Another file of the sketch has the name that the main one would get.
        ("second", "second.ino already exists. Choose another name."),
        ("a/b", "Use 1–128 characters"),
    ] {
        // The name is selected at first, and selected here again.
        frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND), Event::Text(name.into())]);
        let shown = dialog_labels(&mut app, &ctx);
        assert!(shown.contains(&format!("Sketchbook / {name} / {name}.ino")), "{shown}");
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        let shown = dialog_labels(&mut app, &ctx);
        assert!(shown.contains(error) && !shown.contains("Sketchbook /"), "{shown}");
        assert!(app.project.same_work(&project) && !app.saved);
    }
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND), Event::Text("Lamp-2.ino".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Sketchbook / Lamp-2 / Lamp-2.ino"));
    dialog_click(&mut app, &ctx, "Save");
    assert!(app.dialog.is_none() && app.saved && app.project.name == "Lamp-2");
    assert_eq!(app.book.open("Lamp-2").unwrap().files["second.ino"], "// second");
}

/// A frame as the window system asks for it.
pub(super) fn whole_frame(app: &mut App, ctx: &Context, events: Vec<Event>) -> String {
    let mut input = RawInput { events, ..Default::default() };
    eframe::App::raw_input_hook(app, ctx, &mut input);
    let _ = ctx.run(input.take(), |ctx| {
        if app.dialog.is_none() {
            app.shortcuts(ctx);
        }
    });
    dialog_labels(app, ctx)
}

#[test]
fn shortcuts_follow_their_file() {
    let (fixture, mut app, ctx) = desktop();
    let file = fixture.root().join("shortcuts.txt");
    let ctrl = Shortcut::GoToFile.standard().modifiers;
    let palette = |app: &mut App, name| {
        whole_frame(app, &ctx, vec![key(name, ctrl)]);
        app.palette.take().is_some()
    };
    let go = Shortcut::GoToFile.standard().to_string();
    let primary = crate::shortcuts::mac_or("Ctrl", "Cmd");
    let custom = format!("{primary}+J");
    assert!(palette(&mut app, Key::P) && !palette(&mut app, Key::J));
    app.dialog = Some(Dialog::Shortcuts(Default::default()));
    let shown = dialog_labels(&mut app, &ctx);
    for text in ["General", "Go to a file", go.as_str(), "Wiring", "Space+drag", "Open file…", "Reset"] {
        assert!(shown.contains(text), "{text}: {shown}");
    }
    // Nothing differs yet.
    dialog_click(&mut app, &ctx, "Reset");
    assert!(!file.exists());

    // The first time it gets an overrides template with commented defaults.
    assert_eq!(app.book.shortcuts_to_edit().unwrap(), app.book.location().unwrap().join("shortcuts.txt"));
    assert_private(&file);
    let mine = format!("Go to a file = {custom}\nSave = {primary}+Hello");
    fs::write(&file, &mine).unwrap();
    assert_eq!(app.book.shortcuts_to_edit().map(|_| fs::read_to_string(&file).unwrap()).unwrap(), mine);
    let shown = whole_frame(&mut app, &ctx, vec![Event::WindowFocused(true)]);
    assert!(shown.contains(&custom) && !shown.contains(&go), "{shown}");
    assert!(shown.contains("Line 2: there is no key “Hello”."), "{shown}");
    app.dialog = None;
    assert!(palette(&mut app, Key::J) && !palette(&mut app, Key::P));

    app.dialog = Some(Dialog::Shortcuts(Default::default()));
    dialog_click(&mut app, &ctx, "Reset");
    assert_eq!(fs::read_to_string(&file).unwrap(), crate::shortcuts::Shortcuts::default().overrides_file());
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains(&go) && !shown.contains("Hello") && !shown.contains(&custom), "{shown}");
    dialog_click(&mut app, &ctx, "Undo reset");
    assert_eq!(fs::read_to_string(&file).unwrap(), mine);
    assert!(dialog_labels(&mut app, &ctx).contains(&custom));

    // An edit after the reset is not lost to Undo.
    dialog_click(&mut app, &ctx, "Reset");
    fs::write(&file, "Save = Ctrl+K").unwrap();
    let shown = whole_frame(&mut app, &ctx, vec![Event::WindowFocused(true)]);
    assert!(shown.contains("Ctrl+K") && !shown.contains("Undo reset"), "{shown}");
}

#[test]
fn click_to_rebind_saves_only_overrides_and_handles_conflicts() {
    let (fixture, mut app, ctx) = desktop();
    let file = fixture.root().join("shortcuts.txt");
    let ctrl = Shortcut::GoToFile.standard().modifiers;
    let primary = crate::shortcuts::mac_or("Ctrl", "Cmd");
    app.dialog = Some(Dialog::Shortcuts(Default::default()));
    let _ = dialog_labels(&mut app, &ctx);

    // Click "Go to a file" row to start capturing, then press Ctrl+J (Cmd+J on macOS).
    dialog_click(&mut app, &ctx, "Go to a file");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Press keys…"), "{shown}");
    frame(&mut app, &ctx, vec![key(Key::J, ctrl)]);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains(&format!("{primary}+J")), "{shown}");
    let saved = fs::read_to_string(&file).unwrap();
    assert!(saved.contains(&format!("\nGo to a file = {primary}+J\n")), "{saved}");
    assert!(saved.contains("# Save = "), "{saved}");
    assert!(!saved.contains("\nSave = "), "{saved}");

    // Press Esc while capturing cancels capture without closing the dialog.
    dialog_click(&mut app, &ctx, "Upload to a board");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(matches!(app.dialog, Some(Dialog::Shortcuts(_))));

    // Binding Upload to Save's key asks to replace, then unbinds Save on Replace.
    dialog_click(&mut app, &ctx, "Upload to a board");
    frame(&mut app, &ctx, vec![key(Key::S, ctrl)]);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("already used by “Save”"), "{shown}");
    dialog_click(&mut app, &ctx, "Replace");
    let current = crate::shortcuts::current(&ctx);
    assert_eq!(current.keys(Shortcut::Upload), Some(Shortcut::Save.standard()));
    assert_eq!(current.keys(Shortcut::Save), None);
}

#[test]
fn a_shortcut_file_that_cannot_be_read_leaves_the_standard_keys() {
    let (fixture, mut app, ctx) = desktop();
    let file = fixture.root().join("shortcuts.txt");
    app.book.save_shortcuts(&"# long\n".repeat(20_000)).unwrap();
    app.notice = "Something important".into();
    whole_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.notice, "Something important");
    app.book.save_shortcuts("Save").unwrap();
    app.notice = "Ready".into();
    whole_frame(&mut app, &ctx, vec![Event::WindowFocused(true)]);
    app.book.save_shortcuts(&"# long\n".repeat(20_000)).unwrap();
    whole_frame(&mut app, &ctx, vec![Event::WindowFocused(true)]);
    assert_eq!(app.notice, "shortcuts.txt has a mistake. See Help → Keyboard shortcuts.");
    app.dialog = Some(Dialog::Shortcuts(Default::default()));
    let shown = dialog_labels(&mut app, &ctx);
    let go = Shortcut::GoToFile.standard().to_string();
    assert!(shown.contains("SiFlux can't read shortcuts.txt") && shown.contains(&go), "{shown}");
    // A reset replaces it. Nothing readable was there to bring back.
    dialog_click(&mut app, &ctx, "Reset");
    assert_eq!(fs::read_to_string(&file).unwrap(), crate::shortcuts::Shortcuts::default().overrides_file());
    let shown = dialog_labels(&mut app, &ctx);
    assert!(!shown.contains("can't read") && !shown.contains("Undo reset"), "{shown}");
}
