//! Windows and macOS, where command-line assistants do not work yet.
//! Every way in must say so and leave the project alone.
use super::*;

#[test]
fn esp32_simulation_opens_setup_or_trust_on_every_system() {
    let (fixture, mut app, ctx) = desktop();
    app.replace(Project::new("Sketch"), false).unwrap();
    app.select_board(named("esp32")).unwrap();
    fixture.forget_tools();
    app.ask_build(&ctx, true);
    assert!(matches!(app.dialog.take(), Some(Dialog::Setup(_))), "{}", app.notice);
    fixture.install_tools();
    app.ask_build(&ctx, true);
    assert!(matches!(app.dialog.take(), Some(Dialog::Build(b, _)) if b.board.id == "esp32" && b.simulate));
    assert!(!app.monitor.busy());
}

#[test]
fn boards_and_uploads_open_on_every_system() {
    let (_fixture, mut app, ctx) = desktop();
    assert!(embedded_lab::desktop::ports::discover().is_ok());
    for board in ["uno", "esp32", "d1-mini"] {
        app.select_board(named(board)).unwrap();
        app.ask_upload(&ctx);
        assert!(matches!(app.dialog, Some(Dialog::Upload(_))), "{board}");
        app.dialog = None;
    }
}

#[test]
fn the_bridge_can_be_turned_on() {
    let (fixture, mut app, ctx) = desktop();
    let dir = fixture.plain();
    create_dir(&dir).unwrap();
    app.bridge.runtime = Some(dir);
    app.dialog = Some(Dialog::ExternalApps(Default::default()));
    let text = dialog_labels(&mut app, &ctx);
    assert!(!text.contains("needs Linux for now"), "{text}");
    click_switch(&mut app, &ctx);
    app.poll_bridge(&ctx);
    assert!(app.bridge.enabled && app.bridge.listening() && app.bridge.error.is_none());
    app.bridge.stop();
}
