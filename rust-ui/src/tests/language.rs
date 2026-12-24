//! The code helper in the window. Most tests play its answers, the last one runs clangd.
use super::*;
use crate::editor::{Ask, page::Severity};
use embedded_lab::desktop::language::{
    self, Answer, Edit, Edits, Fix, Item, News, Place, Problem, Signature, State,
};
use std::sync::Arc;

const PLAIN: Modifiers = Modifiers::NONE;
const CODE: &str = "int led = 13;\r\nvoid setup() { pinMode(led, OUTPUT); }\r\nvoid loop() {}\r\n";

fn open(text: &str, at: &str) -> (Fixture, App, Context) {
    let (fixture, mut app, ctx) = desktop();
    let start = text.find(at).unwrap();
    app.project.files.insert(app.active.clone(), text.into());
    app.edited();
    frame(&mut app, &ctx, vec![]);
    app.editor.select(start..start, true);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    app.code_to_read();
    app.editor.asks.clear();
    (fixture, app, ctx)
}

fn press(app: &mut App, ctx: &Context, name: Key, modifiers: Modifiers) {
    frame(app, ctx, vec![key(name, modifiers)]);
}

/// What the editor asked last, answered.
fn answer(app: &mut App, answer: Answer) -> language::Ask {
    app.code_to_read();
    let (id, question) = app.questions().pop().expect("a question");
    app.heard(News::Answer { id, version: app.code_version(), answer });
    question.ask
}

fn edits(app: &App, edits: &[(std::ops::Range<usize>, &str)]) -> Edits {
    let edits = edits.iter().map(|(range, text)| Edit { range: range.clone(), text: (*text).into() });
    Edits::from([(app.active.clone(), edits.collect())])
}

fn problem(range: std::ops::Range<usize>, message: &str) -> Problem {
    Problem { range, severity: Severity::Error, message: message.into(), fix: None }
}

#[test]
fn problems_appear_while_typing_and_only_for_this_project() {
    let (_fixture, mut app, ctx) = open(CODE, "int");
    let main = app.active.clone();
    let news = |app: &App, version, problems| News::Problems {
        version,
        file: app.project.main(),
        text: Arc::new(CODE.into()),
        problems,
    };
    let version = app.code_version();
    // The user types on before the answer comes.
    app.project.files.insert(main.clone(), format!("// new\r\n{CODE}"));
    app.edited();
    app.heard(news(&app, version, vec![problem(4..7, "no such led")]));
    let found = |app: &App| app.editor.page_of(&main).unwrap().problems.clone();
    assert_eq!((found(&app)[0].range.clone(), found(&app)[0].build), (12..15, false));
    app.next_problem(false);
    assert!(app.notice.contains("no such led"), "{}", app.notice);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.editor.selection(&main), 12..12);
    app.heard(news(&app, version, vec![]));
    assert!(found(&app).is_empty());
    // A file that is gone, and an answer about the project before this one.
    app.heard(News::Problems { version, file: "gone.h".into(), text: Arc::default(), problems: vec![] });
    app.replace(Project::new("Sketch"), false).unwrap();
    app.code_to_read();
    app.heard(news(&app, version, vec![problem(0..1, "old")]));
    frame(&mut app, &ctx, vec![]);
    assert!(app.editor.page_of(&app.active).unwrap().problems.is_empty());
}

#[test]
fn names_and_parameters_show_up_at_the_caret() {
    let (_fixture, mut app, ctx) = open("void loop() {\n  Serial\n}\n", "\n}");
    for text in [".", "p"] {
        frame(&mut app, &ctx, vec![Event::Text(text.into())]);
    }
    let start = "void loop() {\n  Serial.".len();
    assert_eq!(app.editor.asks, [Ask::Complete { at: start, start }]);
    let item = Item {
        name: "print".into(),
        detail: "(int)".into(),
        sort: language::Sort::Function,
        insert: "print".into(),
        ..Item::default()
    };
    // Only a part of the list came, so the next letter asks again.
    assert_eq!(answer(&mut app, Answer::Items(vec![item], false)), language::Ask::Complete);
    frame(&mut app, &ctx, vec![Event::Text("r".into())]);
    assert!(app.editor.assist.has_list());
    assert_eq!(app.editor.asks, [Ask::Complete { at: start + 2, start }]);
    app.editor.asks.clear();
    press(&mut app, &ctx, Key::Enter, PLAIN);
    assert_eq!(app.project.files[&app.active], "void loop() {\n  Serial.print()\n}\n");
    let signature = Signature { label: "print(int n)".into(), active: Some(6..11), place: (0, 1) };
    assert_eq!(answer(&mut app, Answer::Signature(Some(signature))), language::Ask::Signature);
    assert!(app.editor.assist.has_signature());
    press(&mut app, &ctx, Key::Escape, PLAIN);
    assert!(!app.editor.assist.has_signature());
}

#[test]
fn jumps_lead_to_a_name_and_back() {
    let (_fixture, mut app, ctx) = open(CODE, "led,");
    let main = app.active.clone();
    app.project.files.insert("pins.h".into(), "extern int led;\n".into());
    app.edited();
    let from = CODE.find("led,").unwrap();
    press(&mut app, &ctx, Key::F12, PLAIN);
    let place = |file: &str, range| Place { file: file.into(), range };
    answer(&mut app, Answer::Places(vec![place("pins.h", 11..14)]));
    frame(&mut app, &ctx, vec![]);
    assert_eq!((app.active.as_str(), app.editor.selection("pins.h")), ("pins.h", 11..14));
    app.go_along(true);
    frame(&mut app, &ctx, vec![]);
    assert_eq!((app.active.clone(), app.editor.selection(&main)), (main.clone(), from..from));
    app.go_along(false);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.active, "pins.h");
    app.go_along(true);
    app.go_along(true);
    assert_eq!(app.notice, "No earlier place");
    frame(&mut app, &ctx, vec![]);

    press(&mut app, &ctx, Key::F12, Modifiers::SHIFT);
    answer(&mut app, Answer::Places(vec![place(&main, 4..7), place("pins.h", 11..14)]));
    frame(&mut app, &ctx, vec![]);
    assert!(app.editor.takes_escape(&main), "the list of uses is open");
    app.editor.asks.push(Ask::Define { at: from });
    answer(&mut app, Answer::Outside("Arduino.h".into()));
    assert_eq!(app.notice, "led comes with the board, from Arduino.h.");
}

#[test]
fn edits_of_the_code_helper_are_the_users_own_and_fit_the_text() {
    let (_fixture, mut app, ctx) = open(CODE, "led");
    app.book.trust(&app.project, named("uno")).unwrap();
    app.keep_trust();
    app.vouch();
    let main = app.active.clone();
    press(&mut app, &ctx, Key::F2, PLAIN);
    frame(&mut app, &ctx, vec![Event::Text("µled".into())]);
    press(&mut app, &ctx, Key::Enter, PLAIN);
    let at = CODE.find("led,").unwrap();
    let places = edits(&app, &[(4..7, "µled"), (at..at + 3, "µled")]);
    assert_eq!(answer(&mut app, Answer::Edits(places.clone())), language::Ask::Rename("µled".into()));
    assert_eq!(app.project.files[&main], CODE.replace("led", "µled"));
    assert_eq!(app.notice, "Renamed to µled in 2 places in 1 file");
    assert!(app.trusts(), "the user asked for it");
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
    assert_eq!(app.project.files[&main], CODE);

    // Answers about an older text change nothing.
    app.editor.asks.push(Ask::Format);
    app.code_to_read();
    let (id, _) = app.questions().pop().unwrap();
    app.project.files.insert(main.clone(), "x".into());
    app.edited();
    app.heard(News::Answer { id, version: app.code_version(), answer: Answer::Edits(places.clone()) });
    assert_eq!((app.project.files[&main].as_str(), app.notice.as_str()), ("x", "The code changed. Try again."));
    // Nor do places that no text has.
    app.editor.asks.push(Ask::Format);
    answer(&mut app, Answer::Edits(places));
    assert_eq!(app.project.files[&main], "x");
}

#[test]
fn one_fix_is_made_at_once_and_more_are_offered() {
    let (_fixture, mut app, ctx) = open(CODE, "led");
    let main = app.active.clone();
    let fix = |app: &App, title: &str, text: &str| Fix { title: title.into(), edits: edits(app, &[(0..3, text)]) };
    press(&mut app, &ctx, Key::Period, Modifiers::COMMAND);
    let fixes = vec![fix(&app, "use long", "long")];
    answer(&mut app, Answer::Fixes(fixes));
    assert!(app.project.files[&main].starts_with("long led") && app.notice == "Done: use long");
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Period, Modifiers::COMMAND);
    let fixes = vec![fix(&app, "use byte", "byt"), fix(&app, "use word", "wor")];
    answer(&mut app, Answer::Fixes(fixes));
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::ArrowDown, PLAIN);
    press(&mut app, &ctx, Key::Enter, PLAIN);
    app.hear_helper();
    assert!(app.project.files[&main].starts_with("worg led"), "{}", app.project.files[&main]);
    press(&mut app, &ctx, Key::Period, Modifiers::COMMAND);
    answer(&mut app, Answer::Fixes(vec![]));
    assert_eq!(app.notice, "No fix is known for this line.");
}

#[test]
fn a_missing_helper_says_where_to_get_it() {
    let (_fixture, mut app, ctx) = open(CODE, "led");
    press(&mut app, &ctx, Key::F12, PLAIN);
    app.tell_helper(&ctx);
    assert!(app.editor.notice.contains("Compiler setup"), "{}", app.editor.notice);
    app.editor.notice.clear();
    app.editor.asks.push(Ask::Hover { at: 0 });
    app.tell_helper(&ctx);
    assert!(app.editor.notice.is_empty() && app.editor.asks.is_empty(), "nobody asked for this");
    app.language.enabled = false;
    app.editor.asks.push(Ask::Format);
    app.tell_helper(&ctx);
    assert!(app.editor.notice.contains("Preferences"));
    app.heard(News::State(State::Stopped("No memory.".into())));
    assert!(app.notice.contains("No memory.") && app.language.status() == Some("Code helper off"));
}

#[test]
#[ignore = "simulator code: uses the compiler and clangd"]
fn the_window_finds_an_error_while_typing() {
    let (_fixture, mut app, ctx) = open("void setup() {\n  \n}\nvoid loop() {}\n", "\n}");
    // Nothing was told to it yet.
    app.language.stop();
    app.language.tools = std::env::var_os("SIFLUX_TOOLS").map(Into::into);
    let main = app.active.clone();
    let wait = |app: &mut App, what: &str, done: &dyn Fn(&App) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(app) {
            assert!(Instant::now() < end, "{what}: {} {:?}", app.notice, app.language.state);
            app.hear_helper();
            frame(app, &ctx, vec![]);
            app.tell_helper(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut app, "starts", &|app| app.language.is_ready());
    for c in "digitalWrite(13, HIG)".chars().filter(|c| *c != ')') {
        frame(&mut app, &ctx, vec![Event::Text(c.into())]);
        app.tell_helper(&ctx);
    }
    let problems = |app: &App| app.editor.page_of(&main).unwrap().problems.clone();
    wait(&mut app, "an error", &|app| problems(app).iter().any(|p| p.message.contains("HIG")));
    wait(&mut app, "parameters", &|app| app.editor.assist.has_signature());
    frame(&mut app, &ctx, vec![Event::Text("H".into())]);
    press(&mut app, &ctx, Key::End, PLAIN);
    frame(&mut app, &ctx, vec![Event::Text(";".into())]);
    wait(&mut app, "no error", &|app| problems(app).is_empty() && app.project.files[&main].contains("HIGH);"));
    app.editor.asks.push(Ask::Format);
    wait(&mut app, "layout", &|app| app.notice.contains("layout") || app.notice == "Formatted");
}
