use super::*;
use crate::project::store::chats::{Build, Header, LIMIT, Message, UNSAVED};

fn talk(app: &mut App, ctx: &Context, text: &str, reply: Value) {
    app.agent.scripted = Some(reply.to_string());
    app.send_agent(text, ctx.clone()).unwrap();
    finish_reply(app, ctx);
}

fn message(role: &str, text: &str) -> Message {
    Message {
        role: role.into(),
        text: text.into(),
        commands: vec![],
        edited: false,
        edit: None,
        build: None,
        chat_only: None,
    }
}

fn store(book: &Book, folder: &str, title: &str, used: u64, pinned: bool) -> u64 {
    let mut header = Header::new(title);
    (header.used, header.pinned, header.messages) = (used, pinned, 1);
    book.save_chat(folder, None, &header, &[message("You", title)]).unwrap()
}

fn titles(book: &Book, folder: &str) -> Vec<String> {
    book.chats(folder).unwrap().entries.into_iter().map(|e| e.header.title).collect()
}

fn files(root: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> =
        fs::read_dir(root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn chats_survive_restart_outside_the_project_and_continue() {
    let (fixture, mut app, ctx) = desktop();
    app.save(Some("Lights")).unwrap();
    let project = files(&fixture.root().join("Lights"));
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"// edited µ\r\n"}]);
    reply["commands"] = json!([{"command":"ls /dev/ttyACM*","purpose":"List ports"}]);
    talk(&mut app, &ctx, "Blink\n  faster µ", reply);
    talk(&mut app, &ctx, "Thanks", answer());
    app.agent.turbo = true;
    app.save(None).unwrap();
    assert_eq!(files(&fixture.root().join("Lights")), project, "nothing is added to the project");
    let (messages, commands) = (app.agent.messages.clone(), app.agent.commands.clone());
    let (edits, builds) = (app.agent.edits.clone(), app.agent.builds.clone());
    drop(app);

    let mut app = fixture.app();
    app.replace(app.book.open("Lights").unwrap(), true).unwrap();
    let list = app.book.chats("Lights").unwrap().entries;
    assert_eq!((list.len(), list[0].header.title.as_str(), list[0].header.messages), (1, "Blink faster µ", 4));
    app.open_chat(list[0].id).unwrap();
    assert_eq!((&app.agent.messages, &app.agent.commands), (&messages, &commands));
    assert_eq!((&app.agent.edits, &app.agent.builds), (&edits, &builds));
    assert!(edits[&1].is_some() && builds[&1] == Build::Waiting);
    assert!(!app.agent.turbo && app.agent.build.is_none() && app.agent.pending.is_none());
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Not built yet"));
    assert_eq!(text_shapes(frame(&mut app, &ctx, vec![])).filter(|(text, ..)| text == "Changes").count(), 1);
    // Continuing adds to the same chat, and the next request carries its history.
    talk(&mut app, &ctx, "More", answer());
    let list = app.book.chats("Lights").unwrap().entries;
    assert_eq!((list.len(), list[0].header.messages), (1, 6));
    assert_private(&fixture.root().join(format!(".siflux-chats/Lights/{}.jsonl", list[0].id)));
    // A new chat or another backend starts a separate one.
    app.agent.reset();
    talk(&mut app, &ctx, "Second", answer());
    assert_eq!(titles(&app.book, "Lights"), ["Second", "Blink faster µ"]);
}

#[test]
fn interrupted_and_foreign_chats_reopen_with_a_clear_status() {
    let (_fixture, mut app, ctx) = desktop();
    app.agent.chat_only = true;
    app.agent.scripted = Some(answer().to_string());
    app.send_agent("Lost reply", ctx.clone()).unwrap();
    let id = app.agent.chat.as_ref().unwrap().id;
    assert!(app.open_chat(id).is_err(), "not while a request runs");
    app.agent.cancel();
    finish_reply(&mut app, &ctx);
    app.agent.reset();
    app.agent.chat_only = false;
    app.open_chat(id).unwrap();
    assert_eq!(app.agent.status, "No reply was saved");
    assert!(app.agent.chat_only, "a chat keeps its promise not to send the project");
    talk(&mut app, &ctx, "Again", answer());
    app.agent.select(crate::assistant::provider::Provider::Ollama);
    app.open_chat(id).unwrap();
    assert_eq!(app.agent.status, "Started with Codex. If you continue, Ollama receives this chat.");
    app.ai_disabled = true;
    assert!(app.open_chat(id).is_err());
}

#[test]
fn limit_removes_the_oldest_and_never_pinned_or_open_chats() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let pinned = store(&book, "Lights", "pinned", 1, true);
    let open = store(&book, "Lights", "open", 2, false);
    for n in 0..LIMIT as u64 {
        store(&book, "Lights", &format!("chat {n}"), 10 + n, false);
    }
    store(&book, "Other", "other project", 1, false);
    book.prune_chats("Lights", Some(open)).unwrap();
    assert_eq!(book.chats("Lights").unwrap().entries.len(), LIMIT + 2);
    store(&book, "Lights", "newest", 1000, false);
    book.prune_chats("Lights", None).unwrap();
    let left = titles(&book, "Lights");
    assert_eq!(left.len(), LIMIT + 1);
    assert_eq!(left[..2], ["pinned", "newest"]);
    assert_eq!(left.last().unwrap(), "chat 1");
    assert_eq!(titles(&book, "Other"), ["other project"]);
    book.pin_chat("Lights", pinned, false).unwrap();
    book.prune_chats("Lights", None).unwrap();
    assert!(!titles(&book, "Lights").contains(&"pinned".into()));
}

#[test]
fn damaged_newer_and_linked_chats_are_reported_and_left_alone() {
    let fixture = Fixture::new();
    let book = fixture.book();
    let good = store(&book, "Lights", "good", 5, false);
    let cut = store(&book, "Lights", "cut", 6, false);
    let root = fixture.root().join(".siflux-chats/Lights");
    let path = |id: u64| root.join(format!("{id}.jsonl"));
    let text = fs::read_to_string(path(cut)).unwrap();
    fs::write(path(cut), text.lines().next().unwrap()).unwrap();
    fs::write(path(7), "{broken").unwrap();
    fs::write(path(8), text.replace("\"schema\":1", "\"schema\":2")).unwrap();
    fs::write(root.join("notes.txt"), "mine").unwrap();
    symlink(path(good), path(9)).unwrap();
    let list = book.chats("Lights").unwrap();
    assert_eq!((list.entries.len(), list.unreadable), (2, 3));
    assert!(book.chat("Lights", cut).unwrap_err().to_string().contains("damaged"));
    assert!(book.pin_chat("Lights", cut, true).is_err(), "a shortened chat is never rewritten");
    book.prune_chats("Lights", None).unwrap();
    assert_eq!(files(&root).len(), 6);
    for bad in ["../Lights", "Lights/..", "", "."] {
        assert!(book.chats(bad).is_err() && book.delete_chat(bad, good).is_err(), "{bad}");
    }
    // A linked folder is refused, so nothing outside the sketchbook is touched.
    symlink(&root, fixture.root().join(".siflux-chats/Swap")).unwrap();
    assert!(book.chats("Swap").is_err() && book.delete_chat("Swap", good).is_err());
}

#[test]
fn unsaved_projects_take_only_their_own_chats_and_copies_take_the_open_one() {
    let (fixture, mut app, ctx) = desktop();
    store(&app.book, UNSAVED, "abandoned", 1, false);
    talk(&mut app, &ctx, "First", answer());
    app.agent.reset();
    talk(&mut app, &ctx, "Second", answer());
    // A recovered draft still finds its chats.
    app.edited();
    app.project.files.insert("extra.h".into(), "// draft".into());
    app.book.recoverable(Some(&app.project)).unwrap();
    drop(app);
    let mut app = fixture.app();
    talk(&mut app, &ctx, "Third", answer());
    app.save(Some("Lights")).unwrap();
    assert_eq!(titles(&app.book, "Lights"), ["Third", "Second", "First"]);
    assert_eq!(titles(&app.book, UNSAVED), ["abandoned"]);
    talk(&mut app, &ctx, "Still third", answer());
    assert_eq!(titles(&app.book, "Lights").len(), 3);
    app.save(Some("Copy")).unwrap();
    talk(&mut app, &ctx, "In the copy", answer());
    assert_eq!(titles(&app.book, "Copy"), ["Third"]);
    assert_eq!(app.book.chats("Copy").unwrap().entries[0].header.messages, 6);
    assert_eq!(app.book.chats("Lights").unwrap().entries[0].header.messages, 4);
    // Another project starts empty.
    app.replace(Project::new("Sketch"), false).unwrap();
    assert!(app.agent.chat.is_none() && app.agent.messages.is_empty());
}

#[test]
fn new_sketch_and_circuit_clear_unsaved_chats_only() {
    let (_fixture, mut app, ctx) = desktop();
    store(&app.book, "Lights", "saved project", 1, false);
    for kind in ["Sketch", "Circuit"] {
        store(&app.book, UNSAVED, "pinned", 2, true);
        talk(&mut app, &ctx, "About the old one", answer());
        app.new_project("RGB");
        assert_eq!(titles(&app.book, UNSAVED), ["pinned", "About the old one"], "examples keep them");
        // Nothing is lost before the person agrees to discard the project.
        app.project.files.insert("extra.h".into(), "// draft".into());
        app.new_project(kind);
        assert_eq!(titles(&app.book, UNSAVED).len(), 2);
        assert!(dialog_labels(&mut app, &ctx).contains("Chats from unsaved projects are deleted too."));
        dialog_click(&mut app, &ctx, "Discard and continue");
        assert_eq!(titles(&app.book, UNSAVED), ["pinned"]);
        assert!(app.agent.messages.is_empty() && app.notice == "Ready", "{}", app.notice);
        app.book.delete_chat(UNSAVED, app.book.chats(UNSAVED).unwrap().entries[0].id).unwrap();
    }
    assert_eq!(titles(&app.book, "Lights"), ["saved project"]);
}

#[test]
fn mode_changes_keep_one_chat_and_reopen_with_each_message_in_its_mode() {
    let (_fixture, mut app, ctx) = desktop();
    talk(&mut app, &ctx, "With project", answer());
    app.agent.set_chat_only(true);
    talk(&mut app, &ctx, "Without", answer());
    let id = app.agent.chat.as_ref().unwrap().id;
    assert_eq!((app.agent.messages.len(), titles(&app.book, UNSAVED).len()), (4, 1));
    app.agent.reset();
    app.agent.chat_only = false;
    app.open_chat(id).unwrap();
    assert!(app.agent.chat_only && app.agent.chat_questions.iter().eq(&[2]));
    // Chats from before messages had a mode count as one mode.
    for chat_only in [false, true] {
        let mut header = Header::new("Old");
        (header.chat_only, header.messages) = (chat_only, 1);
        let id = app.book.save_chat(UNSAVED, None, &header, &[message("You", "Old")]).unwrap();
        app.open_chat(id).unwrap();
        assert_eq!(app.agent.chat_questions.len(), usize::from(chat_only));
    }
}

#[test]
fn builds_are_kept_with_the_reply_they_belong_to() {
    let (_fixture, mut app, ctx) = desktop();
    let mut reply = answer();
    reply["files"] = json!([{"name":app.active,"text":"int x\n"}]);
    reply["action"] = json!("build");
    talk(&mut app, &ctx, "Break it", reply);
    let saved = |app: &App| {
        let id = app.agent.chat.as_ref().unwrap().id;
        app.book.chat(UNSAVED, id).unwrap().1[1].build.clone().unwrap()
    };
    assert_eq!(saved(&app), Build::Waiting);
    let failed = json!({"error":"Compile failed","log":"<sketch>/blink.ino:1:6: error: expected initializer"});
    let built = json!({"board":"uno","compiler_output":"<sketch>/blink.ino:1:1: warning: unused"});
    let run = |app: &mut App, result: &Value| {
        app.monitor.pretend_result(&app.project, &app.board, result.clone());
        app.note_build(true);
    };
    // Another project says nothing about this reply.
    let left = app.project.clone();
    app.project.files.insert("extra.h".into(), String::new());
    run(&mut app, &failed);
    assert_eq!(saved(&app), Build::Waiting);
    app.project = left;
    run(&mut app, &failed);
    assert_eq!(saved(&app), Build::Failed("1 error · Untitled.ino:1:6 expected initializer".into()));
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("Build failed · 1 error"));
    // The last build counts, also after another message.
    talk(&mut app, &ctx, "Thanks", answer());
    run(&mut app, &built);
    assert_eq!(saved(&app), Build::Built("1 warning".into()));
    run(&mut app, &json!({"error":"Time limit","stopped":true}));
    assert_eq!(saved(&app), Build::Built("no warnings · the simulation ended with an error".into()));
    let id = app.agent.chat.as_ref().unwrap().id;
    app.open_chat(id).unwrap();
    assert!(labels(frame(&mut app, &ctx, vec![])).contains("✔ Built · no warnings"));
}

#[test]
fn saving_can_be_turned_off_and_failures_never_block_the_chat() {
    let (fixture, mut app, ctx) = desktop();
    app.apply_preferences(false, false, false, false, false).unwrap();
    talk(&mut app, &ctx, "Private", answer());
    assert!(!fixture.root().join(".siflux-chats").exists() && app.agent.chat.is_none());
    drop(app);
    let mut app = fixture.app();
    assert!(!app.save_chats);
    app.apply_preferences(false, false, true, false, false).unwrap();
    fs::write(fixture.root().join(".siflux-chats"), "in the way").unwrap();
    talk(&mut app, &ctx, "Hello", answer());
    assert!(app.notice.starts_with("Chat not saved."), "{}", app.notice);
    assert_eq!(app.agent.messages.len(), 2);
}

#[test]
fn history_menu_opens_pins_and_deletes() {
    let (_fixture, mut app, ctx) = desktop();
    ctx.style_mut(|style| style.animation_time = 0.);
    for (n, title) in ["Older chat", "Newer chat"].into_iter().enumerate() {
        store(&app.book, UNSAVED, title, 10 + n as u64, false);
    }
    let find = |out: FullOutput, label: &str| {
        text_shapes(out).find(|(text, ..)| text == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    app.agent.select(crate::assistant::provider::Provider::ClaudeCode);
    let new = find(frame(&mut app, &ctx, vec![]), "+ New");
    let button = pos2(new.left() - 30., new.center().y);
    click(&mut app, &ctx, button);
    let row = find(frame(&mut app, &ctx, vec![]), "Older chat");
    assert!(find(frame(&mut app, &ctx, vec![]), "Newer chat").top() < row.top());
    // Icons sit at fixed places at the right end of the row.
    let edge = find(frame(&mut app, &ctx, vec![]), "Older chat").left() - 38. + 330.;
    let icon = |n: f32, row: Rect| pos2(edge - 24. - n * 28., row.center().y + 8.);
    click(&mut app, &ctx, icon(0., row));
    assert_eq!(titles(&app.book, UNSAVED), ["Older chat", "Newer chat"]);
    let shown = labels(frame(&mut app, &ctx, vec![]));
    assert!(shown.contains("PINNED") && shown.contains("RECENT"), "{shown}");
    let row = find(frame(&mut app, &ctx, vec![]), "Newer chat");
    click(&mut app, &ctx, icon(1., row));
    assert_eq!(titles(&app.book, UNSAVED).len(), 2, "deleting asks first");
    let yes = find(frame(&mut app, &ctx, vec![]), "Delete");
    click(&mut app, &ctx, yes.center());
    assert_eq!(titles(&app.book, UNSAVED), ["Older chat"]);
    let row = find(frame(&mut app, &ctx, vec![]), "Older chat");
    click(&mut app, &ctx, row.center());
    assert_eq!(app.agent.messages, [("You".into(), "Older chat".into())]);
    assert!(!labels(frame(&mut app, &ctx, vec![])).contains("PINNED"), "opening a chat closes the menu");
    click(&mut app, &ctx, button);
    for label in ["Delete all…", "Delete all"] {
        let rect = find(frame(&mut app, &ctx, vec![]), label);
        click(&mut app, &ctx, rect.center());
    }
    assert!(titles(&app.book, UNSAVED).is_empty() && app.agent.messages.is_empty());
}
