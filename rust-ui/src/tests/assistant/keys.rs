use super::super::*;
use crate::{app::dialogs::ApiKey, assistant::keys::tests::Fake};

#[test]
fn api_key_services_require_a_key_and_keep_it_out_of_preferences() {
    use crate::assistant::provider::Provider;
    let (fixture, mut app, ctx) = desktop();
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    app.agent.select(Provider::Anthropic);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Add your Anthropic API key"), "{shown}");
    assert!(!app.agent.catalog.loading(), "no key, no network request");
    assert!(app.send_agent("hello", ctx.clone()).unwrap_err().to_string().contains("API key"));
    let button = find(frame(&mut app, &ctx, vec![]), "API key");
    click(&mut app, &ctx, button.center());
    let Some(Dialog::ApiKey(ApiKey { key, remember, .. })) = &mut app.dialog else { panic!("key dialog") };
    key.push_str("bad key");
    *remember = true;
    let save = find(frame(&mut app, &ctx, vec![]), "Save");
    click(&mut app, &ctx, save.center());
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Paste the whole key"));
    // The field has the focus, so typing goes on right away and Enter saves.
    let Some(Dialog::ApiKey(ApiKey { key, .. })) = &mut app.dialog else { panic!("key dialog") };
    key.clear();
    frame(&mut app, &ctx, vec![Event::Text("sk-ant-test-key-1".into())]);
    app.agent.catalog.scripted =
        Some(Ok(vec!["claude-haiku-5-5".into(), "claude-opus-5-5".into(), "claude-opus-5-6".into()]));
    frame(&mut app, &ctx, vec![super::super::key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none());
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.agent.model_name().is_none() {
        assert!(Instant::now() < deadline);
        frame(&mut app, &ctx, vec![]);
        app.poll_agent(&ctx);
    }
    // The recommended model is preselected when nothing was remembered.
    assert_eq!(app.agent.model_name().as_deref(), Some("claude-opus-5-6"));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Key ✔"));
    app.agent.effort = Some("xhigh");
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("hello", ctx.clone()).unwrap();
    finish_reply(&mut app, &ctx);
    assert_eq!(app.agent.messages[1], ("Anthropic".into(), "Hello!".into()));
    app.save_preferences().unwrap();
    let root = fixture.root();
    let preferences = fs::read_to_string(root.join(".rust-preferences.json")).unwrap();
    assert!(!preferences.contains("sk-ant") && preferences.contains("\"anthropic\""), "{preferences}");
    assert!(preferences.contains("\"effort\":\"xhigh\""), "{preferences}");
    // Windows does not let anyone read the lock file while the app is open.
    drop(app);
    let mut files = fs::read_dir(&root).unwrap().map(|file| file.unwrap().path()).filter(|path| path.is_file());
    assert!(files.all(|file| !String::from_utf8_lossy(&fs::read(file).unwrap()).contains("sk-ant")));
    // The next start waits for the password store without asking for another key.
    let store = Fake::of_this_test();
    let shelf = store.shelf();
    assert_eq!(shelf.keys["anthropic"], "sk-ant-test-key-1");
    let mut app = fixture.app();
    assert_eq!(app.agent.provider, Provider::Anthropic);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Opening key…") && !shown.contains("Add your Anthropic"), "{shown}");
    let early = app.send_agent("hello", ctx.clone()).unwrap_err().to_string();
    assert!(early.contains("has not opened your Anthropic key yet"), "{early}");
    drop(shelf);
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.agent.key().is_none() {
        assert!(Instant::now() < deadline);
        app.poll_agent(&ctx);
    }
    assert_eq!(app.agent.key().unwrap().expose(), "sk-ant-test-key-1");
    assert_eq!((app.agent.catalog.wanted.as_str(), app.agent.effort), ("claude-opus-5-6", Some("xhigh")));
    frame(&mut app, &ctx, vec![]);
    let button = find(frame(&mut app, &ctx, vec![]), "Key ✔");
    click(&mut app, &ctx, button.center());
    let remove = find(frame(&mut app, &ctx, vec![]), "Remove key");
    click(&mut app, &ctx, remove.center());
    assert!(app.dialog.is_none() && app.agent.key().is_none());
    eframe::App::on_exit(&mut app, None);
    assert!(store.shelf().keys.is_empty());
    assert!(!fs::read_to_string(root.join(".rust-preferences.json")).unwrap().contains(r#"["anthropic"]"#));
}

#[test]
fn a_password_store_that_fails_is_explained() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    let store = Fake::of_this_test();
    (store.shelf().broken, store.shelf().absent) = (Some("This desktop has no password store."), true);
    let settle = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(app) {
            assert!(Instant::now() < deadline);
            app.poll_agent(&ctx);
        }
    };
    app.agent.select(Provider::Anthropic);
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    settle(&mut app, &|app| app.agent.keys.absent.is_some());
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("No password store found."), "{shown}");
    dialog_click(&mut app, &ctx, "Remember in password store");
    let Some(Dialog::ApiKey(ApiKey { remember, .. })) = &app.dialog else { panic!("key dialog") };
    assert!(!remember, "nothing promises to remember the key");
    app.dialog = None;

    // A store that only fails for now does not turn into a removal.
    (store.shelf().broken, store.shelf().absent) = (Some("It did not answer."), false);
    store.shelf().keys.insert("anthropic".into(), "sk-ant-test-key-1".into());
    app.agent.keys.restore(&["anthropic".into()], &[]);
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    settle(&mut app, &|app| app.agent.keys.absent.is_none());
    dialog_click(&mut app, &ctx, "Save");
    assert!(app.dialog.is_none() && app.agent.keys.remembered(Provider::Anthropic));
    assert!(!store.shelf().calls.contains(&"delete".to_owned()));

    // A keyring without a password is no protection, and the window says so.
    (store.shelf().broken, store.shelf().plain) = (None, true);
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    settle(&mut app, &|app| app.agent.keys.plain);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("Not encrypted: your keyring has no password."), "{shown}");
    app.dialog = None;
    store.shelf().broken = Some("It stayed locked.");

    // A key that the store does not hand over can be asked for again. This is a new start, so that no
    // earlier answer comes late.
    app.agent.keys = Default::default();
    app.agent.keys.restore(&["anthropic".into()], &[]);
    frame(&mut app, &ctx, vec![]);
    settle(&mut app, &|app| app.agent.setup_hint().is_some());
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("Your saved Anthropic key is not available."), "{shown}");
    store.shelf().broken = None;
    let again = text_shapes(frame(&mut app, &ctx, vec![])).find(|(text, ..)| text == "Try again").unwrap().1;
    click(&mut app, &ctx, again.center());
    settle(&mut app, &|app| app.agent.key().is_some());

    // Saving without a change leaves the store alone.
    store.shelf().calls.clear();
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    dialog_click(&mut app, &ctx, "Save");
    eframe::App::on_exit(&mut app, None);
    assert!(app.dialog.is_none() && !store.shelf().calls.iter().any(|call| call == "write" || call == "delete"));
}

/// A key in a plain file is a risk also for someone who no longer uses the assistant.
#[test]
fn plain_keys_move_to_the_password_store_without_ai_features() {
    let (fixture, mut app, ctx) = desktop();
    let path = fixture.root().join(".rust-api-keys.json");
    embedded_lab::platform::create_file(&path).unwrap();
    fs::write(&path, r#"{"anthropic":"sk-ant-test-key-1"}"#).unwrap();
    app.ai_disabled = true;
    let deadline = Instant::now() + Duration::from_secs(20);
    while path.exists() {
        assert!(Instant::now() < deadline);
        app.poll_agent(&ctx);
    }
    assert!(app.notice.contains("moved"), "{}", app.notice);
    assert_eq!(Fake::of_this_test().shelf().keys["anthropic"], "sk-ant-test-key-1");
}

#[test]
fn a_typed_key_is_gone_with_its_window() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    let typed = |app: &App| match &app.dialog {
        Some(Dialog::ApiKey(ApiKey { key, .. })) => key.to_string(),
        _ => panic!("key dialog"),
    };
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("sk-ant-one".into())]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(typed(&app), "sk-ant-one");
    // As when the title bar closes SiFlux.
    app.dialog = Some(Dialog::Close(None));
    dialog_click(&mut app, &ctx, "Cancel");
    app.open_api_key_dialog(Provider::OpenAi, &ctx);
    dialog_labels(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("x".into())]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![super::super::key(Key::Z, Modifiers::COMMAND)]);
    }
    assert!(!typed(&app).contains("ant"), "{}", typed(&app));
}

#[test]
fn api_key_dialog_shows_link_remember_switch_saved_pill_and_close() {
    use crate::assistant::provider::Provider;
    let (_fixture, mut app, ctx) = desktop();
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let shown = dialog_labels(&mut app, &ctx);
    for expected in [
        "Anthropic API key",
        "platform.claude.com ↗",
        "Only sent to api.anthropic.com over TLS.",
        "Remember in password store",
        "Save",
        "Cancel",
    ] {
        assert!(shown.contains(expected), "{expected} missing from {shown}");
    }
    assert!(!shown.contains("\nSaved\n"), "no Saved pill before a key exists: {shown}");

    // Clicking Remember in password store toggles persistence.
    let before = match &app.dialog {
        Some(Dialog::ApiKey(ApiKey { remember, .. })) => *remember,
        _ => panic!("key dialog"),
    };
    dialog_click(&mut app, &ctx, "Remember in password store");
    let after = match &app.dialog {
        Some(Dialog::ApiKey(ApiKey { remember, .. })) => *remember,
        _ => panic!("key dialog"),
    };
    assert_ne!(before, after);

    // Header × closes cleanly.
    dialog_click(&mut app, &ctx, "×");
    assert!(app.dialog.is_none());

    // Saving a key (with Remember on) shows the Saved pill and Remove key on reopen;
    // toggling visibility keeps the typed key and lets Enter save right away.
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let out = frame(&mut app, &ctx, vec![]);
    let hint_rect = text_shapes(out).find(|(s, ..)| s == "Paste key…").unwrap().1;
    // Click the eye toggle button to the right of the input text, then type and hit Enter.
    let eye_pos = pos2(hint_rect.left() + 375., hint_rect.center().y);
    frame(&mut app, &ctx, vec![Event::Text("sk-ant-option-a-key".into())]);
    click(&mut app, &ctx, eye_pos);
    let Some(Dialog::ApiKey(ApiKey { key, .. })) = &app.dialog else { panic!("key dialog") };
    assert_eq!(key.as_str(), "sk-ant-option-a-key");
    frame(&mut app, &ctx, vec![super::super::key(Key::Enter, Modifiers::NONE)]);
    assert!(app.dialog.is_none(), "Enter saves even after clicking the reveal eye button");
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let reopened = dialog_labels(&mut app, &ctx);
    assert!(reopened.lines().any(|l| l == "Session only") && reopened.contains("Remove key"), "{reopened}");
    // Switching Remember on and saving updates the header pill to Saved.
    dialog_click(&mut app, &ctx, "Remember in password store");
    dialog_click(&mut app, &ctx, "Save");
    app.open_api_key_dialog(Provider::Anthropic, &ctx);
    let persisted = dialog_labels(&mut app, &ctx);
    assert!(persisted.lines().any(|l| l == "Saved") && persisted.contains("Remove key"), "{persisted}");
}
