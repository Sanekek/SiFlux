use super::*;
use embedded_lab::desktop::added;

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
