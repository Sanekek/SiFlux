use super::*;
use crate::project::After;
use embedded_lab::desktop::{ProgramFile, added};

const BOARDS: &str = "menu.cpu=Processor\nuno.name=Arduino Uno\nuno.menu.cpu.big=Big\nuno.menu.cpu.small=Small\n\
    pico.name=Pico µ\npico.build.core=x\nother.name=Pico µ\n";

/// Adds boards of someone else to a tool folder.
fn add(root: &Path) {
    add_boards(root, BOARDS);
}

fn add_boards(root: &Path, boards: &str) {
    let platform =
        added::Platform::new("maker", "arch", "Maker Boards", "1.2.3", "https://example.com/a").unwrap();
    let folder = root.join(platform.folder());
    fs::create_dir_all(folder.join(platform.hardware())).unwrap();
    fs::write(folder.join(platform.hardware()).join("boards.txt"), boards).unwrap();
    platform.finish(&folder).unwrap();
    added::load(root);
}

#[test]
fn the_picker_keeps_added_boards_apart() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    add(&fixture.install_tools());
    dialog_click(&mut app, &ctx, "Arduino Uno");
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("31 boards") && text.contains("More boards…"), "{text}");
    dialog_click(&mut app, &ctx, "Added");
    let text = dialog_labels(&mut app, &ctx);
    assert!(
        text.contains("3 boards") && text.contains("Maker Boards 1.2.3") && text.contains("Processor"),
        "{text}"
    );
    assert_eq!(text.lines().filter(|line| *line == "Pico µ").count(), 2);
    frame(&mut app, &ctx, vec![Event::Text("maker pico".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.board().to_string(), "maker:arch:pico");

    // No wiring, simulator or upload, but a file.
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Save file") && !text.lines().any(|line| line == "Run" || line == "Upload"), "{text}");
    app.new_project("Circuit");
    assert_ne!(app.board().family(), Family::Added);
    app.dialog = Some(Dialog::Board(board_picker::Picker::new(&app)));
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("Pico µ") && !text.contains("More boards…"), "{text}");
}

#[test]
fn a_board_with_many_settings_starts_with_its_name() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    let mut many = String::from("many.name=Many of them\n");
    for n in 0..20 {
        many = format!("menu.m{n}=Operating System {n}\n{many}many.menu.m{n}.a=On\nmany.menu.m{n}.b=Off\n");
    }
    add_boards(&fixture.install_tools(), &many);
    app.select_board(named("maker:arch:many")).unwrap();
    app.dialog = Some(Dialog::Board(board_picker::Picker::new(&app)));
    dialog_labels(&mut app, &ctx);
    let shapes: Vec<_> = text_shapes(frame(&mut app, &ctx, vec![])).collect();
    let find = |text: &str| shapes.iter().rfind(|(label, ..)| label == text).unwrap();
    let (_, name, clip) = find("Many of them");
    assert!(clip.contains_rect(*name), "{name:?} {clip:?}");
    // The whole name of a setting is left of its value.
    let (_, setting, _) = find("Operating System 0");
    let value = shapes.iter().find(|(label, at, _)| label == "On" && at.y_range().intersects(setting.y_range()));
    assert!(setting.right() < value.unwrap().1.left(), "{setting:?} {value:?}");
}

#[test]
fn a_project_for_a_missing_board_opens_and_keeps_it() {
    let _alone = Alone::new();
    let (fixture, mut app, _ctx) = desktop();
    let root = fixture.install_tools();
    add(&root);
    let board = named("maker:arch:uno:cpu=small");
    app.select_board(board).unwrap();
    app.save(Some("Kept")).unwrap();
    app.save_preferences().unwrap();
    drop(app);
    fs::remove_dir_all(root.join("added+maker+arch")).unwrap();
    // SiFlux starts, and says what is missing only when it matters.
    let mut app = fixture.app();
    assert_eq!(
        (app.project.name.as_str(), app.board().to_string().as_str()),
        ("Kept", "maker:arch:uno:cpu=small")
    );
    assert!(app.board().platform().is_none() && !app.dirty());
    app.save(None).unwrap();
    add(&root);
    app.boards_changed();
    assert!(app.board() == named("maker:arch:uno:cpu=small") && app.board().platform().is_some() && !app.dirty());
}

#[test]
fn an_added_board_gets_its_program_as_a_file() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    add(&fixture.install_tools());
    app.select_board(named("maker:arch:pico")).unwrap();
    dialog_click(&mut app, &ctx, "Save file");
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Trust this project?") && text.contains("Build and save the program"), "{text}");
    dialog_click(&mut app, &ctx, "Cancel");

    let files = ["uf2", "hex"].map(|kind| ProgramFile { kind: kind.into(), bytes: vec![1; 2000] });
    app.monitor.source = Some((app.project.clone(), app.board()));
    app.monitor.program = files.to_vec().into();
    app.upload = Some(upload::InlineUpload::Building(After::Save));
    app.poll_inline_upload(&ctx);
    assert!(app.upload.is_none());
    let text = dialog_labels(&mut app, &ctx);
    for shown in ["Save program", ".uf2 · 2 kB", ".hex · 2 kB", "drive that the board shows", "Save to folder…"]
    {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    dialog_click(&mut app, &ctx, "Close");
    // A program of other code is not offered.
    edit_draft(&mut app);
    app.ask_upload(&ctx);
    assert!(matches!(&app.dialog, Some(Dialog::Build(..))));
    // A failed build says so itself.
    app.dialog = None;
    app.monitor.source = Some((app.project.clone(), app.board()));
    app.monitor.program = Default::default();
    app.upload = Some(upload::InlineUpload::Building(After::Save));
    app.poll_inline_upload(&ctx);
    assert!(app.dialog.is_none() && app.upload.is_none());
}

/// Some boards have a bootloader that SiFlux knows. Their files are still there for a programmer.
#[cfg(target_os = "linux")]
#[test]
fn an_added_board_with_a_known_bootloader_uploads() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    let boards = "red.name=Red\nred.upload.tool=avrdude\nred.upload.protocol=arduino\nred.upload.speed=115200\n\
        red.upload.maximum_size=32256\nred.build.mcu=atmega328p\nmenu.boot=Bootloader\nred.menu.boot.yes=Yes\n\
        red.menu.boot.no=No\nred.menu.boot.no.upload.protocol=\n";
    add_boards(&fixture.install_tools(), boards);
    app.select_board(named("maker:arch:red")).unwrap();
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.lines().any(|line| line == "Upload") && !text.contains("Save file"), "{text}");
    dialog_click(&mut app, &ctx, "Upload");
    assert!(app.on_board && matches!(app.dialog, Some(Dialog::Upload(_))));
    app.dialog = None;
    app.selected_port = Some(embedded_lab::desktop::ports::Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    });
    app.ask_upload(&ctx);
    assert!(matches!(&app.dialog, Some(Dialog::Build(snapshot, _)) if snapshot.after == After::Upload));
    app.dialog = None;

    app.ask_program(&ctx);
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Build and save the program"), "{text}");
    app.dialog = None;
    app.monitor.source = Some((app.project.clone(), app.board()));
    app.monitor.program = vec![ProgramFile { kind: "hex".into(), bytes: vec![1; 2000] }].into();
    app.upload = Some(upload::InlineUpload::Building(After::Save));
    // The assistant may be at work by the time the build ends.
    app.agent.verifying = true;
    app.poll_inline_upload(&ctx);
    app.agent.verifying = false;
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Save program") && text.contains("Upload puts the program on the board"), "{text}");
    app.dialog = None;

    // Without the bootloader only the file is left.
    app.select_board(named("maker:arch:red:boot=no")).unwrap();
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Save file") && !text.lines().any(|line| line == "Upload"), "{text}");
}
