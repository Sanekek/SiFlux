//! The keys of all commands, and the text file in which the user can change them.
//!
//! The rest of SiFlux only knows the standard keys. Other keys are translated to them before anything
//! else sees them, see [`Shortcuts::translate`].
use eframe::egui::{Context, Event, Id, Key, Modifiers};
use std::{
    fmt::{self, Write},
    sync::{Arc, LazyLock},
};

pub const FILE: &str = "shortcuts.txt";
const MAC: bool = cfg!(target_os = "macos");
const INTRO: &str = "\
# Keyboard shortcuts of SiFlux
#
# Only commands you change need to be listed here. Save this file and return to SiFlux to reload.
# With nothing after the =, the command has no keys. Commented or omitted lines use the standard keys.
#
# Example: Save = Ctrl+Alt+S
";

/// Legacy command names kept working after UI renames.
const ALIASES: &[(&str, Shortcut)] = &[("Run & Check", Shortcut::Run)];

struct Command {
    group: &'static str,
    name: &'static str,
    keys: &'static str,
}

/// Returns `mac` on macOS and `other` elsewhere, for fixed non-remappable shortcut labels.
pub const fn mac_or(other: &'static str, mac: &'static str) -> &'static str {
    if MAC { mac } else { other }
}

const fn pick(keys: &'static str, mac: &[&'static str]) -> &'static str {
    if MAC && !mac.is_empty() { mac[0] } else { keys }
}

/// Each command with its standard keys, and those on macOS if they differ.
macro_rules! commands {
    ($($group:literal { $($id:ident $name:literal $keys:literal $($mac:literal)?,)* })*) => {
        /// A command that has keys.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(dead_code, reason = "some are only in the file")]
        pub enum Shortcut { $($($id,)*)* }
        const ALL: &[Shortcut] = &[$($(Shortcut::$id,)*)*];
        const COMMANDS: &[Command] =
            &[$($(Command { group: $group, name: $name, keys: pick($keys, &[$($mac)?]) },)*)*];
    };
}
commands! {
    "General" {
        NewSketch "New sketch" "Ctrl+N" "Cmd+N",
        NewCircuit "New circuit" "Ctrl+Alt+N" "Cmd+Alt+N",
        NewRgb "New RGB example" "Ctrl+Shift+N" "Cmd+Shift+N",
        Open "Open" "Ctrl+O" "Cmd+O",
        Save "Save" "Ctrl+S" "Cmd+S",
        SaveAs "Save as" "Ctrl+Shift+S" "Cmd+Shift+S",
        GoToFile "Go to a file" "Ctrl+P" "Cmd+P",
        FindCommand "Find a command" "Ctrl+Shift+P" "Cmd+Shift+P",
        Files "Files" "Ctrl+Shift+E" "Cmd+Shift+E",
        Libraries "Libraries" "Ctrl+Shift+I" "Cmd+Shift+I",
        ShowCode "Show code" "Alt+1" "Cmd+1",
        ShowWiring "Show wiring" "Alt+2" "Cmd+2",
        ShowBoth "Show both" "Alt+3" "Cmd+3",
        NextTab "Next tab" "Ctrl+Tab",
        PreviousTab "Previous tab" "Ctrl+Shift+Tab",
        CloseTab "Close tab" "Ctrl+W" "Cmd+W",
        GoBack "Go back" "Alt+Left" "Ctrl+Left",
        GoForward "Go forward" "Alt+Right" "Ctrl+Right",
        Quit "Quit" "Ctrl+Q" "Cmd+Q",
    }
    "Run" {
        Build "Build" "Ctrl+B" "Cmd+B",
        Upload "Upload" "Ctrl+U" "Cmd+U",
        SerialMonitor "Serial monitor" "Ctrl+Shift+M" "Cmd+Shift+M",
        Run "Run or resume" "F5",
        Pause "Pause" "F6",
        Breakpoint "Breakpoint" "F9",
        StepOver "Step over" "F10",
        StepInto "Step into" "F11",
        StepOut "Step out" "Shift+F11",
    }
    "Code" {
        Find "Find" "Ctrl+F" "Cmd+F",
        Replace "Replace" "Ctrl+H" "Cmd+H",
        NextMatch "Next match" "F3",
        PreviousMatch "Previous match" "Shift+F3",
        GoToLine "Go to a line" "Ctrl+G" "Cmd+G",
        NextError "Next error" "F8",
        PreviousError "Previous error" "Shift+F8",
        Definition "Go to definition" "F12",
        Uses "Find uses" "Shift+F12",
        Rename "Rename" "F2",
        Fix "Fix a problem" "Ctrl+." "Cmd+.",
        Complete "Complete" "Ctrl+Space",
        Parameters "Parameters" "Ctrl+Shift+Space",
        Format "Format" "Shift+Alt+F",
        Comment "Comment" "Ctrl+/" "Cmd+/",
        MoveUp "Move lines up" "Alt+Up",
        MoveDown "Move lines down" "Alt+Down",
        CopyUp "Copy lines up" "Shift+Alt+Up",
        CopyDown "Copy lines down" "Shift+Alt+Down",
        DeleteLines "Delete lines" "Ctrl+Shift+K" "Cmd+Shift+K",
        NextOccurrence "Select next occurrence" "Ctrl+D" "Cmd+D",
        EveryOccurrence "Select every occurrence" "Ctrl+Shift+L" "Cmd+Shift+L",
        CaretAbove "Caret above" "Ctrl+Alt+Up" "Cmd+Alt+Up",
        CaretBelow "Caret below" "Ctrl+Alt+Down" "Cmd+Alt+Down",
    }
    "Wiring" {
        FindPart "Search parts" "A",
        Rotate "Rotate a part" "R",
    }
}
static STANDARD: LazyLock<Vec<Keys>> = LazyLock::new(|| {
    COMMANDS.iter().map(|command| Keys::parse(command.keys).expect("a key that exists")).collect()
});

impl Shortcut {
    /// Display name of this command.
    pub fn name(self) -> &'static str {
        COMMANDS[self as usize].name
    }
    /// Whether this command belongs to the Wiring group (allowing bare letter keys).
    pub fn is_wiring(self) -> bool {
        COMMANDS[self as usize].group == "Wiring"
    }
    /// The keys that the rest of SiFlux waits for.
    pub fn standard(self) -> Keys {
        STANDARD[self as usize]
    }
    /// Its keys as text, empty if the user took them away.
    pub fn label(self, ctx: &Context) -> String {
        current(ctx).keys(self).map(|keys| keys.to_string()).unwrap_or_default()
    }
    /// What a button says about itself when the pointer rests on it.
    pub fn hint(self, ctx: &Context, text: &str) -> String {
        match self.label(ctx) {
            keys if keys.is_empty() => text.into(),
            keys => format!("{text} · {keys}"),
        }
    }
}

/// A key with those held for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl Keys {
    fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        // The key itself can be a plus.
        let (held, name) = match text.strip_suffix('+') {
            Some("") => ("", "+"),
            Some(held) => (held.trim_end().strip_suffix('+').ok_or("“+” needs a key after it")?, "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut modifiers = Modifiers::NONE;
        for word in held.split('+').map(str::trim).filter(|_| !held.is_empty()) {
            modifiers |= match word.to_ascii_lowercase().as_str() {
                "ctrl" if MAC => Modifiers::CTRL,
                "ctrl" => Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
                "cmd" if MAC => Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE },
                "alt" => Modifiers::ALT,
                "option" if MAC => Modifiers::ALT,
                "shift" => Modifiers::SHIFT,
                _ => {
                    return Err(format!(
                        "{} is not a key to hold. Use {}",
                        quoted(word),
                        if MAC { "Cmd, Ctrl, Alt or Shift" } else { "Ctrl, Alt or Shift" }
                    ));
                }
            };
        }
        let name = name.trim();
        let key = Key::from_name(name)
            .or_else(|| Key::ALL.iter().copied().find(|key| key.name().eq_ignore_ascii_case(name)))
            .ok_or_else(|| format!("there is no key {}", quoted(name)))?;
        Ok(Self { key, modifiers })
    }

    /// Constructs normalized keys from a live egui key event.
    pub fn from_event(key: Key, raw: Modifiers) -> Self {
        let mut modifiers = Modifiers::NONE;
        if raw.alt {
            modifiers |= Modifiers::ALT;
        }
        if raw.shift {
            modifiers |= Modifiers::SHIFT;
        }
        if MAC {
            if raw.ctrl {
                modifiers |= Modifiers::CTRL;
            }
            if raw.mac_cmd || raw.command {
                modifiers |= Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
            }
        } else if raw.ctrl || raw.command {
            modifiers |= Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        }
        Self { key, modifiers }
    }

    /// Validates whether `shortcut` may be bound to these keys.
    pub fn validate_for(self, shortcut: Shortcut) -> Result<(), String> {
        if self == shortcut.standard() {
            return Ok(());
        }
        self.check(shortcut.is_wiring())
    }

    /// Whether a command that is no part of the wiring, or one that is, can have these keys.
    fn check(self, wiring: bool) -> Result<(), String> {
        use Key::*;
        let Self { key, modifiers: Modifiers { alt, ctrl, command, .. } } = self;
        let held = ctrl || command;
        let moves = matches!(
            key,
            ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End | PageUp | PageDown | Tab | Space | Insert
        );
        if matches!(key, Escape | Enter | Backspace | Delete | Copy | Cut | Paste)
            || command && matches!(key, C | V | X)
            || held && !alt && matches!(key, A | Y | Z)
            || moves && !alt && !(held && matches!(key, Tab | Space))
        {
            return Err(format!("{self} always does the same. Choose other keys"));
        }
        let function = key.name().len() > 1 && key.name().starts_with('F');
        if !held && !alt && !function && !wiring {
            return Err(format!("{self} is for typing. Add {} or Alt", if MAC { "Cmd, Ctrl" } else { "Ctrl" }));
        }
        if !held && !alt && matches!(key, F | L | Plus | Minus | Equals) {
            return Err(format!("{self} is for the plotter. Choose another key"));
        }
        Ok(())
    }

    /// Whether this is what was pressed. `loosely` also takes a symbol that this keyboard only types with Shift.
    fn pressed(self, key: Key, physical: Option<Key>, held: Modifiers, loosely: bool) -> bool {
        let symbol = is_symbol(self.key);
        // With Shift, a key such as 1 or / arrives as the character that it types.
        let typed = held.shift && symbol && is_symbol(key) && physical == Some(self.key);
        let shifted = Modifiers { shift: true, ..self.modifiers };
        self.modifiers == held && (self.key == key || typed)
            || loosely && symbol && self.key == key && shifted == held
    }

    /// The keys to hold, then the other one, as they are printed on a keyboard.
    pub fn caps(self) -> (Vec<&'static str>, &'static str) {
        let Modifiers { alt, ctrl, shift, mac_cmd, .. } = self.modifiers;
        let held = [(mac_cmd, "Cmd"), (ctrl, "Ctrl"), (shift, "Shift"), (alt, "Alt")];
        let key = match self.key {
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::Minus => "-",
            Key::Quote => "'",
            key => key.symbol_or_name(),
        };
        (held.into_iter().filter_map(|(on, name)| on.then_some(name)).collect(), key)
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (held, key) = self.caps();
        held.iter().try_for_each(|name| write!(f, "{name}+"))?;
        f.write_str(key)
    }
}

/// The keys in use.
#[derive(Debug, PartialEq, Eq)]
pub struct Shortcuts {
    keys: Vec<Option<Keys>>,
    /// What is wrong with the file, one sentence each.
    pub problems: Vec<String>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self { keys: STANDARD.iter().copied().map(Some).collect(), problems: Vec::new() }
    }
}

impl Shortcuts {
    /// Reads the file. A line with a mistake leaves the standard keys and says why.
    pub fn read(text: &str) -> Self {
        let mut read = Self::default();
        let mut seen = vec![false; COMMANDS.len()];
        for (line, text) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let text = text.trim();
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            if let Err(problem) = read.line(text, &mut seen) {
                read.problems.push(format!("Line {}: {problem}.", line + 1));
            }
        }
        read.share();
        read
    }

    fn line(&mut self, text: &str, seen: &mut [bool]) -> Result<(), String> {
        let (name, keys) = text.split_once('=').ok_or("write a command, = and its keys")?;
        let name = name.trim();
        let at = COMMANDS
            .iter()
            .position(|command| command.name.eq_ignore_ascii_case(name))
            .or_else(|| {
                ALIASES.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(name)).map(|(_, s)| *s as usize)
            })
            .ok_or_else(|| format!("there is no command {}", quoted(name)))?;
        if std::mem::replace(&mut seen[at], true) {
            return Err(format!("{} is there twice. Remove one", quoted(name)));
        }
        if keys.trim().is_empty() {
            self.keys[at] = None;
            return Ok(());
        }
        let keys = Keys::parse(keys)?;
        if keys != STANDARD[at] {
            keys.check(COMMANDS[at].group == "Wiring")?;
        }
        self.keys[at] = Some(keys);
        Ok(())
    }

    /// Two commands cannot have the same keys. One that the user gave them to comes first.
    fn share(&mut self) {
        let changed = |at: &usize| self.keys[*at] != Some(STANDARD[*at]);
        let (mut order, rest): (Vec<_>, Vec<_>) = (0..COMMANDS.len()).partition(changed);
        order.extend(rest);
        for (n, &at) in order.iter().enumerate() {
            let Some(keys) = self.keys[at] else { continue };
            if let Some(&first) = order[..n].iter().find(|first| self.keys[**first] == Some(keys)) {
                let (first, second) = (COMMANDS[first].name, COMMANDS[at].name);
                self.problems.push(format!("“{first}” and “{second}” both have {keys}. Change one of them."));
                self.keys[at] = None;
            }
        }
    }

    /// The standard keys, because the file could not be read.
    pub fn unread(problem: String) -> Self {
        Self { problems: vec![problem], ..Self::default() }
    }

    pub fn keys(&self, shortcut: Shortcut) -> Option<Keys> {
        self.keys[shortcut as usize]
    }

    pub fn is_standard(&self) -> bool {
        *self == Self::default()
    }

    pub fn is_custom(&self, shortcut: Shortcut) -> bool {
        self.keys[shortcut as usize] != Some(STANDARD[shortcut as usize])
    }

    /// Returns another command currently bound to `keys`, if any.
    pub fn conflict(&self, shortcut: Shortcut, keys: Keys) -> Option<Shortcut> {
        let target = shortcut as usize;
        self.keys
            .iter()
            .enumerate()
            .find(|&(idx, bound)| idx != target && *bound == Some(keys))
            .map(|(idx, _)| ALL[idx])
    }

    /// Returns a copy with `shortcut` rebound to `keys`, unbinding any conflicting command.
    pub fn with_binding(&self, shortcut: Shortcut, keys: Option<Keys>) -> Self {
        let mut next = self.keys.clone();
        let target = shortcut as usize;
        if let Some(k) = keys {
            for (idx, bound) in next.iter_mut().enumerate() {
                if idx != target && *bound == Some(k) {
                    *bound = None;
                }
            }
        }
        next[target] = keys;
        Self { keys: next, problems: Vec::new() }
    }

    /// Serializes only customized overrides as active lines, followed by commented defaults for reference.
    pub fn overrides_file(&self) -> String {
        let mut text = INTRO.to_owned();
        let mut wrote_custom = false;
        for (idx, command) in COMMANDS.iter().enumerate() {
            if self.keys[idx] != Some(STANDARD[idx]) {
                if !wrote_custom {
                    text.push_str("\n# Custom shortcuts\n");
                    wrote_custom = true;
                }
                match self.keys[idx] {
                    Some(keys) => {
                        let _ = writeln!(text, "{} = {keys}", command.name);
                    }
                    None => {
                        let _ = writeln!(text, "{} =", command.name);
                    }
                }
            }
        }
        text.push_str("\n# Defaults (uncomment a line to change it)");
        let mut group = "";
        for command in COMMANDS {
            if group != command.group {
                group = command.group;
                let _ = write!(text, "\n# {group}\n");
            }
            let _ = writeln!(text, "# {} = {}", command.name, command.keys);
        }
        text
    }

    /// Turns the user's keys into the standard ones, and takes out standard ones that do nothing now.
    /// `down` has those that are still held.
    pub fn translate(&self, events: &mut Vec<Event>, down: &mut Vec<Down>) {
        let mut at = 0;
        while let Some(event) = events.get(at) {
            at += 1;
            if *event == Event::WindowFocused(false) {
                down.clear();
            }
            let &Event::Key { key, physical_key, pressed, repeat, modifiers } = event else { continue };
            let cap = physical_key.unwrap_or(key);
            if !pressed {
                // By now other keys can be held with it, so only this says what it was.
                if let Some(held) = down.iter().position(|down| down.cap == cap) {
                    let key = down.swap_remove(held).key;
                    events.insert(at, Event::Key { key, physical_key: Some(key), pressed, repeat, modifiers });
                    at += 1;
                }
                continue;
            }
            if modifiers.alt && types_character(key) {
                continue;
            }
            let hit = |keys: &Keys, loosely| keys.pressed(key, physical_key, modifiers, loosely);
            let find = |loosely| self.keys.iter().position(|keys| keys.as_ref().is_some_and(|k| hit(k, loosely)));
            let to = match find(false).or_else(|| find(true)) {
                Some(command) if self.keys[command] == Some(STANDARD[command]) => continue,
                Some(command) => Some(STANDARD[command]),
                None if STANDARD.iter().any(|keys| hit(keys, true)) => None,
                None => continue,
            };
            // Alt with a letter also types it.
            if modifiers.alt && matches!(events.get(at), Some(Event::Text(_))) {
                events.remove(at);
            }
            let Some(Keys { key, modifiers }) = to else {
                at -= 1;
                events.remove(at);
                continue;
            };
            events[at - 1] = Event::Key { key, physical_key: Some(key), pressed, repeat, modifiers };
            if !down.contains(&Down { cap, key }) {
                down.push(Down { cap, key });
            }
        }
    }
}

/// A key of the user that is held, and the one that SiFlux took it for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Down {
    cap: Key,
    key: Key,
}

/// Digits and punctuation, which keyboards have in different places.
fn is_symbol(key: Key) -> bool {
    let arrow = matches!(key, Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight);
    let digit = key.name().starts_with(|c: char| c.is_ascii_digit());
    !arrow && (digit || key == Key::Quote || key.symbol_or_name() != key.name())
}

/// Alt with the number pad types characters on Windows, such as Ω with Alt+234.
#[cfg(windows)]
pub fn types_character(key: Key) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_NUMPAD0};
    let Ok(digit) = key.name().parse::<u16>() else { return false };
    // SAFETY: only reads the state of one key. The sign says that it is down.
    unsafe { GetAsyncKeyState((VK_NUMPAD0 + digit).into()) < 0 }
}
#[cfg(not(windows))]
pub fn types_character(_: Key) -> bool {
    false
}

/// What the user wrote, for a message.
fn quoted(text: &str) -> String {
    let mut short: String = text.chars().take(40).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    format!("“{short}”")
}

/// What the file says before the user changes it.
#[cfg(test)]
pub fn standard_file() -> String {
    let mut text = INTRO.to_owned();
    let mut group = "";
    for command in COMMANDS {
        if group != command.group {
            group = command.group;
            let _ = write!(text, "\n# {group}\n");
        }
        let _ = writeln!(text, "{} = {}", command.name, command.keys);
    }
    text
}

fn place() -> Id {
    Id::new("shortcuts")
}
/// Those in use, for everything that shows keys.
pub fn current(ctx: &Context) -> Arc<Shortcuts> {
    static UNCHANGED: LazyLock<Arc<Shortcuts>> = LazyLock::new(Default::default);
    ctx.data(|data| data.get_temp(place())).unwrap_or_else(|| UNCHANGED.clone())
}
/// Uses these from now on. Returns whether they differ from those before.
pub fn use_now(ctx: &Context, shortcuts: Shortcuts) -> bool {
    let differs = *current(ctx) != shortcuts;
    ctx.data_mut(|data| data.insert_temp(place(), Arc::new(shortcuts)));
    differs
}

#[cfg(test)]
mod tests;
