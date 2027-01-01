use super::*;

const PLAIN: Modifiers = Modifiers::NONE;
const PRIMARY: &str = mac_or("Ctrl", "Cmd");

fn ctrl() -> Modifiers {
    Shortcut::Save.standard().modifiers
}
fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}
fn after(file: &str, mut events: Vec<Event>) -> Vec<Event> {
    let shortcuts = Shortcuts::read(file);
    assert_eq!(shortcuts.problems, Vec::<String>::new());
    shortcuts.translate(&mut events, &mut Vec::new());
    // Which key it was no longer matters.
    for event in &mut events {
        if let Event::Key { physical_key, .. } = event {
            *physical_key = None;
        }
    }
    events
}

#[test]
fn the_file_lists_every_command_with_its_standard_keys() {
    let file = standard_file();
    let read = Shortcuts::read(&file);
    assert!(read.is_standard(), "{read:?}");
    // Windows line ends and the mark that some editors put first.
    assert!(Shortcuts::read(&format!("\u{feff}{}", file.replace('\n', "\r\n"))).is_standard());
    assert!(Shortcuts::read("").is_standard());
    for (n, command) in COMMANDS.iter().enumerate() {
        assert!(file.contains(&format!("\n{} = {}\n", command.name, command.keys)));
        assert_eq!(STANDARD[n].to_string(), command.keys);
        assert!(!command.name.contains('=') && !command.name.starts_with('#'));
        let same = |other: &&Command| other.name.eq_ignore_ascii_case(command.name) || other.keys == command.keys;
        assert_eq!(COMMANDS.iter().filter(same).count(), 1, "{}", command.name);
    }
    assert_eq!(Shortcut::Save.standard().to_string(), format!("{PRIMARY}+S"));
    assert_eq!(Shortcut::NextTab.standard().to_string(), "Ctrl+Tab");
}

#[test]
fn other_keys_do_the_same_and_the_standard_ones_nothing() {
    let file = format!("save = {} + j\nBuild=Alt+B\nSearch parts = P\nPause = ", PRIMARY.to_ascii_lowercase());
    let save = Shortcut::Save.standard();
    assert_eq!(after(&file, vec![press(Key::J, ctrl())]), [press(Key::S, save.modifiers)]);
    assert_eq!(after(&file, vec![press(Key::S, ctrl()), press(Key::F6, PLAIN)]), []);
    // Alt also types the letter. Without Alt that is what the user wants.
    let typed = |text: &str| Event::Text(text.into());
    assert_eq!(after(&file, vec![press(Key::B, Modifiers::ALT), typed("b")]), [press(Key::B, ctrl())]);
    let search = vec![press(Key::P, PLAIN), typed("p"), press(Key::A, PLAIN), typed("a")];
    assert_eq!(after(&file, search), [press(Key::A, PLAIN), typed("p"), typed("a")]);
    // Everything else stays, also with one more key held.
    let others = vec![press(Key::J, ctrl() | Modifiers::SHIFT), press(Key::O, ctrl()), press(Key::Enter, PLAIN)];
    assert_eq!(after(&file, others.clone()), others);
}

#[test]
fn two_commands_can_swap_their_keys() {
    let events = vec![press(Key::F5, PLAIN), press(Key::F9, PLAIN)];
    let swapped = after("Run or resume = F9\nBreakpoint = F5", events);
    assert_eq!(swapped, [press(Key::F9, PLAIN), press(Key::F5, PLAIN)]);
}

#[test]
fn a_key_with_shift_is_known_by_its_place() {
    let mut events = vec![Event::Key {
        key: Key::Exclamationmark,
        physical_key: Some(Key::Num1),
        pressed: true,
        repeat: false,
        modifiers: ctrl() | Modifiers::SHIFT,
    }];
    Shortcuts::read(&format!("Build = {PRIMARY}+Shift+1")).translate(&mut events, &mut Vec::new());
    assert!(matches!(events[..], [Event::Key { key: Key::B, .. }]), "{events:?}");
    // A letter is where the keyboard layout has it.
    let mut events = vec![Event::Key {
        key: Key::A,
        physical_key: Some(Key::Q),
        pressed: true,
        repeat: false,
        modifiers: ctrl() | Modifiers::SHIFT,
    }];
    Shortcuts::read(&format!("Build = {PRIMARY}+Shift+Q")).translate(&mut events, &mut Vec::new());
    assert!(matches!(events[..], [Event::Key { key: Key::A, .. }]), "{events:?}");
}

#[test]
fn keys_can_be_symbols() {
    for (text, key) in
        [("Ctrl++", Key::Plus), ("Ctrl+=", Key::Equals), ("Ctrl+-", Key::Minus), ("Ctrl+'", Key::Quote)]
    {
        let keys = Keys::parse(text).unwrap();
        assert_eq!((keys.key, keys.to_string().as_str()), (key, text));
        assert!(Shortcuts::read(&format!("Go back =\nBuild = {text}")).problems.is_empty());
    }
    assert_eq!(Keys::parse("ctrl+pagedown").unwrap().key, Key::PageDown);
}

#[test]
fn a_mistake_keeps_the_standard_keys_and_says_what_to_do() {
    for (line, problem) in [
        ("Save", "Line 1: write a command, = and its keys."),
        ("Sve = Ctrl+J", "Line 1: there is no command “Sve”."),
        ("Save = Ctrl+Hello", "Line 1: there is no key “Hello”."),
        ("Save = Strg+J", "Line 1: “Strg” is not a key to hold. Use "),
        ("Save = Ctrl+", "Line 1: “+” needs a key after it."),
        ("Save = J", "Line 1: J is for typing. Add "),
        ("Save = Shift+J", "Line 1: Shift+J is for typing. Add "),
        ("Save = Alt+Enter", "Line 1: Alt+Enter always does the same. Choose other keys."),
        ("Rotate a part = F", "Line 1: F is for the plotter. Choose another key."),
        ("Rotate a part = Tab", "Line 1: Tab always does the same. Choose other keys."),
        ("Save = Ctrl+K\nsave = Ctrl+J", "Line 2: “save” is there twice. Remove one."),
    ] {
        let read = Shortcuts::read(line);
        assert!(matches!(&read.problems[..], [only] if only.starts_with(problem)), "{line}: {:?}", read.problems);
        assert_eq!(read.keys(Shortcut::Rotate), Some(Shortcut::Rotate.standard()));
    }
    let copy = if MAC { "Cmd+C" } else { "Ctrl+C" };
    assert_eq!(Shortcuts::read(&format!("Build = {copy}")).problems.len(), 1);
}

#[test]
fn keys_belong_to_one_command() {
    // The one that was changed keeps them.
    let key = format!("{PRIMARY}+N");
    let read = Shortcuts::read(&format!("New sketch = {key}\nSave = {key}"));
    assert_eq!(read.problems, [format!("“Save” and “New sketch” both have {key}. Change one of them.")]);
    assert_eq!(read.keys(Shortcut::NewSketch), None);
    assert_eq!(read.keys(Shortcut::Save), Some(Shortcut::NewSketch.standard()));
    let read = Shortcuts::read(&format!("Save = {PRIMARY}+J\nBuild = {PRIMARY}+J"));
    assert_eq!(read.problems.len(), 1);
    assert!(read.keys(Shortcut::Save).is_some() && read.keys(Shortcut::Build).is_none());
}

#[test]
fn a_key_is_released_as_what_it_was_pressed_for() {
    let event =
        |key, pressed, modifiers| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    let (shortcuts, mut down) = (Shortcuts::read(&format!("Complete = {PRIMARY}+J\nBuild =")), Vec::new());
    let mut after = |mut events: Vec<Event>| {
        shortcuts.translate(&mut events, &mut down);
        events
    };
    // Ctrl can be let go first, and the key repeats while it is held.
    let space = Shortcut::Complete.standard();
    for _ in 0..2 {
        assert_eq!(after(vec![event(Key::J, true, ctrl())]), [event(Key::Space, true, space.modifiers)]);
    }
    let (j, other) = (event(Key::J, false, PLAIN), event(Key::Space, false, PLAIN));
    assert_eq!(after(vec![j.clone()]), [j.clone(), other]);
    assert_eq!(after(vec![j.clone()]), [j]);
    // Pressed before its standard keys were taken out, it still gets released.
    let space_ev = |pressed, modifiers| event(Key::Space, pressed, modifiers);
    assert_eq!(after(vec![space_ev(true, PLAIN), space_ev(true, space.modifiers)]), [space_ev(true, PLAIN)]);
    assert_eq!(after(vec![space_ev(false, space.modifiers)]), [space_ev(false, space.modifiers)]);
    // Another window can get the release.
    after(vec![event(Key::J, true, ctrl()), Event::WindowFocused(false)]);
    assert!(down.is_empty());
}

#[test]
fn a_symbol_may_need_shift() {
    let shifted = ctrl() | Modifiers::SHIFT;
    // Plus on a US keyboard, and a slash on a German one.
    assert_eq!(after(&format!("Build = {PRIMARY}++"), vec![press(Key::Plus, shifted)]), [press(Key::B, ctrl())]);
    let file = format!("Fix a problem = {PRIMARY}+/\nComment = {PRIMARY}+K");
    let fix = Shortcut::Fix.standard();
    assert_eq!(after(&file, vec![press(Key::Slash, shifted)]), [press(fix.key, fix.modifiers)]);
    let comment = Shortcut::Comment.standard().modifiers | Modifiers::SHIFT;
    assert_eq!(after("Comment =", vec![press(Key::Slash, comment)]), []);
    // The one with Shift comes first.
    let both = format!("Build = {PRIMARY}+?\nPause = {PRIMARY}+Shift+?");
    assert_eq!(after(&both, vec![press(Key::Questionmark, shifted)]), [press(Key::F6, PLAIN)]);
    // On a Dvorak keyboard, Z is where a US one has the slash.
    let mut events = vec![Event::Key {
        key: Key::Z,
        physical_key: Some(Key::Slash),
        pressed: true,
        repeat: false,
        modifiers: shifted,
    }];
    Shortcuts::read(&format!("Build = {PRIMARY}+Shift+/")).translate(&mut events, &mut Vec::new());
    assert!(matches!(events[..], [Event::Key { key: Key::Z, .. }]), "{events:?}");
}

#[test]
fn long_mistakes_are_shortened() {
    let read = Shortcuts::read(&format!("{} = Ctrl+J", "é".repeat(9000)));
    assert!(read.problems[0].chars().count() < 100, "{}", read.problems[0]);
}

#[test]
fn legacy_command_aliases_and_overrides_file_round_trip() {
    let read = Shortcuts::read("Run & Check = F7");
    assert!(read.problems.is_empty(), "{:?}", read.problems);
    assert_eq!(read.keys(Shortcut::Run), Some(Keys::parse("F7").unwrap()));

    let updated = read.with_binding(Shortcut::Pause, None);
    let file = updated.overrides_file();
    assert!(file.contains("\nRun or resume = F7\n"), "{file}");
    assert!(file.contains("\nPause =\n"), "{file}");
    assert!(file.contains("# Save = "), "{file}");
    assert!(!file.contains("\nSave = "), "{file}");
    assert_eq!(Shortcuts::read(&file), updated);
}
