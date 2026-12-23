//! Stops a simulated sketch at its lines, steps through it and shows its variables.
//!
//! The chip runs at full speed between stops. A step sets breakpoints on every line where it could
//! end and then ignores those that another call of the same function reaches.
mod stack;
#[allow(non_upper_case_globals, reason = "the names of the DWARF standard")]
mod symbols;
#[allow(non_upper_case_globals, reason = "the names of the DWARF standard")]
mod values;

use crate::Result;
use siflux_avr::Avr;
use stack::Frame as Call;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Condvar, Mutex, MutexGuard},
};
use symbols::{Line, Symbols};
use values::Values;

/// Replaces the flags of Arduino's own recipe, which merges all code and keeps few variables.
/// `-Og` keeps every statement and its variables apart and still builds delay loops correctly.
/// Forward propagation would move `return a + b;` to the closing brace. Merging a function into
/// its caller loses the variable that takes its result.
///
/// The second property allows merging again. It is for code that gives a delay its constant
/// through an inline function, which does not compile otherwise.
pub(super) const BUILD_PROPERTIES: [&str; 2] = [
    "compiler.cpp.flags=-c -g -Og -fno-forward-propagate -fno-inline {compiler.warning_flags} -std=gnu++11 -fpermissive -fno-exceptions -ffunction-sections -fdata-sections -fno-threadsafe-statics -Wno-error=narrowing -MMD",
    "compiler.cpp.extra_flags=-finline",
];

/// A source file, as the project names it, and a line from 1. `blink.ino` is the main file.
pub type Position = (String, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Continue,
    Pause,
    /// Run to the next line of this function. Before the first instruction, run to the first line.
    Over,
    /// Run to the next line, also in a function that this one calls.
    Into,
    /// Run until this function returns.
    Out,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub kind: String,
    /// Nothing if the program does not keep the value at this point.
    pub value: Option<String>,
    pub children: Vec<Variable>,
}

/// A function that has not returned yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub function: String,
    /// The current line, if it is in a file of the project.
    pub position: Option<Position>,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    Breakpoint,
    Step,
    Pause,
    /// The sketch cannot go on, with an explanation.
    Crash(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub reason: Reason,
    /// The running function first.
    pub frames: Vec<Frame>,
    /// Simulated time since the start.
    pub seconds: f64,
}

/// What the desktop shows. A new one replaces it on every change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub version: u64,
    /// Nothing while the sketch runs.
    pub stop: Option<Stop>,
    pub globals: Vec<Variable>,
    /// The line at which each breakpoint really stops, or nothing if no code follows it.
    pub breakpoints: BTreeMap<Position, Option<u32>>,
}

/// The connection between the desktop and the running sketch.
#[derive(Default)]
pub(crate) struct Link {
    exchange: Mutex<Exchange>,
    changed: Condvar,
}

#[derive(Default)]
struct Exchange {
    breakpoints: Option<BTreeSet<Position>>,
    command: Option<Command>,
    /// Something else that a stopped sketch has to look at.
    woken: bool,
    state: Arc<State>,
}

impl Link {
    fn lock(&self) -> MutexGuard<'_, Exchange> {
        // Every change is a single assignment, so a panic elsewhere cannot leave half of one.
        self.exchange.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut Exchange)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    pub fn wake(&self) {
        self.change(|e| e.woken = true);
    }

    pub fn command(&self, command: Command) {
        self.change(|e| e.command = Some(command));
    }

    pub fn set_breakpoints(&self, breakpoints: BTreeSet<Position>) {
        self.change(|e| e.breakpoints = Some(breakpoints));
    }

    pub fn state(&self) -> Arc<State> {
        self.lock().state.clone()
    }

    /// Wait until the desktop asks for something.
    pub fn wait(&self) {
        let quiet = |e: &mut Exchange| !e.woken && e.command.is_none() && e.breakpoints.is_none();
        self.changed.wait_while(self.lock(), quiet).unwrap_or_else(|e| e.into_inner()).woken = false;
    }
}

/// The name in the project of a source file in the private build folder.
fn project_file(path: &str) -> Option<String> {
    let (folder, name) = path.rsplit_once("/work/")?.1.split_once('/')?;
    let name = match folder {
        "blink" => direct(name),
        // A folder for this build, then the sketch as Arduino CLI prepared it.
        "sketches" => direct(name.split_once("/sketch/")?.1),
        "libraries" => format!("libraries/{}", direct(name)),
        _ => return None,
    };
    (name != "blink.ino.cpp").then_some(name)
}

/// Compilers name an included file from the folder of the file that includes it: `src/a/../b.h`.
pub fn direct(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match (part, parts.last()) {
            ("..", Some(&last)) if last != ".." => drop(parts.pop()),
            (".", _) => {}
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// Where a step ends.
enum Goal {
    /// At one of these lines in the call with this base, in a function that it calls, or where it returns to.
    Call { base: u16, lines: BTreeSet<u32>, entries: BTreeSet<u32>, back: Option<u32>, interrupted: bool },
    /// At any line of the sketch.
    Sketch { lines: BTreeSet<u32>, interrupted: bool },
}

/// One function as the user sees it, which can be a part of the machine code of another one.
struct Seen {
    function: usize,
    /// The merged calls around it, and the blocks with its variables.
    calls: Vec<usize>,
    blocks: Vec<usize>,
    name: String,
    line: Option<Line>,
}

pub(super) struct Debugger<'a> {
    symbols: Symbols<'a>,
    link: &'a Link,
    wanted: BTreeSet<Position>,
    places: BTreeMap<Position, Option<u32>>,
    breakpoints: BTreeSet<u32>,
    goal: Option<Goal>,
    /// The cycle at which the last stop ended.
    resumed: Option<u64>,
    /// Blocks since the desktop last saw the global variables.
    quiet: u32,
}

impl<'a> Debugger<'a> {
    /// Take over a chip that has not run yet.
    pub fn new(elf: &'a [u8], link: &'a Link, avr: &mut Avr) -> Result<Self> {
        Self::with_names(elf, link, avr, &project_file)
    }

    fn with_names(
        elf: &'a [u8],
        link: &'a Link,
        avr: &mut Avr,
        names: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let symbols = Symbols::load(elf, names)?;
        let mut debugger = Self {
            symbols,
            link,
            wanted: BTreeSet::new(),
            places: BTreeMap::new(),
            breakpoints: BTreeSet::new(),
            goal: None,
            resumed: None,
            quiet: 0,
        };
        let first = link.lock().command.take();
        if matches!(first, Some(Command::Over | Command::Into | Command::Pause)) {
            let lines = match debugger.symbols.entry_of("setup") {
                Some(start) => BTreeSet::from([start]),
                None => debugger.symbols.sketch_lines(),
            };
            debugger.goal = Some(Goal::Sketch { lines, interrupted: false });
        }
        debugger.arm(avr);
        debugger.update(avr);
        debugger.publish(avr, None);
        Ok(debugger)
    }

    /// Set the breakpoints of the user and those of the current step.
    fn arm(&self, avr: &mut Avr) {
        let mut all = self.breakpoints.clone();
        match &self.goal {
            Some(Goal::Call { lines, entries, back, .. }) => all.extend(lines.iter().chain(entries).chain(back)),
            Some(Goal::Sketch { lines, .. }) => all.extend(lines),
            None => {}
        }
        avr.set_breakpoints(&all);
    }

    /// Take over changed breakpoints.
    fn update(&mut self, avr: &mut Avr) -> bool {
        let Some(wanted) = self.link.lock().breakpoints.take() else { return false };
        self.wanted = wanted;
        self.breakpoints.clear();
        self.places.clear();
        for position in &self.wanted {
            let found = self.symbols.locate(&position.0, position.1);
            self.places.insert(position.clone(), found.as_ref().map(|(line, _)| *line));
            self.breakpoints.extend(found.into_iter().flat_map(|(_, at)| at));
        }
        self.arm(avr);
        true
    }

    /// Look at the desktop between two blocks. Returns true if the sketch should pause.
    pub fn poll(&mut self, avr: &mut Avr) -> bool {
        self.quiet += 1;
        if self.update(avr) || self.quiet >= 10 {
            self.publish(avr, None);
        }
        self.link.lock().command.take() == Some(Command::Pause)
    }

    /// Follow the desktop while the sketch is stopped. Returns true if it should run again.
    pub fn follow(&mut self, avr: &mut Avr) -> bool {
        if self.update(avr) {
            let stop = self.link.state().stop.clone();
            self.publish(avr, stop);
        }
        let Some(command) = self.link.lock().command.take() else { return false };
        self.goal = match command {
            Command::Pause => return false,
            Command::Continue => None,
            step => Some(self.step(avr, step)),
        };
        self.resumed = Some(avr.cycle());
        self.arm(avr);
        self.publish(avr, None);
        true
    }

    fn step(&self, avr: &Avr, step: Command) -> Goal {
        let calls = Call::top(avr).all(&self.symbols, avr);
        let interrupted = self.interrupted(&calls);
        let into = step == Command::Into;
        // A sketch usually pauses inside delay(). What the user sees is the line that calls it.
        let current = calls.iter().enumerate().find_map(|(depth, call)| {
            let seen = self.seen(call).into_iter().find(|seen| seen.line.is_some())?;
            Some((depth, call, seen))
        });
        let Some((depth, call, seen)) = current else {
            return Goal::Sketch { lines: self.symbols.sketch_lines(), interrupted };
        };
        let function = &self.symbols.functions[seen.function];
        let lines = match (step, seen.calls.split_last()) {
            (Command::Out, None) => BTreeSet::new(),
            (Command::Out, Some((_, outer))) => self.symbols.next_lines(function, outer, None, call.at, false),
            _ => self.symbols.next_lines(function, &seen.calls, seen.line, call.at, into),
        };
        Goal::Call {
            base: call.base,
            lines,
            entries: if into { self.symbols.sketch_entries() } else { BTreeSet::new() },
            back: calls.get(depth + 1).map(|caller| caller.pc),
            interrupted,
        }
    }

    /// The chip met a breakpoint. Returns why the user should see it, or nothing to go on.
    pub fn reached(&mut self, avr: &mut Avr) -> Option<Reason> {
        let pc = avr.pc();
        if self.resumed == Some(avr.cycle()) {
            // Nothing happened since the last stop.
            return None;
        }
        if self.breakpoints.contains(&pc) {
            return Some(Reason::Breakpoint);
        }
        let fresh = |interrupted: bool| interrupted || !self.interrupted(&Call::top(avr).all(&self.symbols, avr));
        let done = match self.goal.as_ref()? {
            Goal::Sketch { lines, interrupted } => lines.contains(&pc) && fresh(*interrupted),
            Goal::Call { base, back, .. } if *back == Some(pc) && avr.sp() >= *base => {
                if self.symbols.line_at(pc).is_none() {
                    // It returned to code that the user did not write, which calls loop() again.
                    let interrupted = self.interrupted(&Call::top(avr).all(&self.symbols, avr));
                    self.goal = Some(Goal::Sketch { lines: self.symbols.sketch_lines(), interrupted });
                    self.arm(avr);
                    return None;
                }
                true
            }
            Goal::Call { base, lines, entries, interrupted, .. } => {
                let calls = Call::top(avr).all(&self.symbols, avr);
                lines.contains(&pc) && calls[0].base == *base || entries.contains(&pc) && fresh(*interrupted)
            }
        };
        done.then_some(Reason::Step)
    }

    fn interrupted(&self, calls: &[Call]) -> bool {
        let functions = calls.iter().filter_map(|c| self.symbols.function_at(c.at));
        functions.into_iter().any(|f| self.symbols.functions[f].is_interrupt())
    }

    /// The functions of the source that one call on the stack stands for, the innermost first.
    fn seen(&self, call: &Call) -> Vec<Seen> {
        let mut line = self.symbols.line_at(call.at);
        let Some(index) = self.symbols.function_at(call.at) else { return vec![] };
        let function = &self.symbols.functions[index];
        let mut seen = vec![];
        let (mut calls, mut blocks) = (function.calls(call.at), vec![]);
        for block in function.chain(call.at).into_iter().rev() {
            blocks.push(block);
            let (name, outer) = match &function.blocks[block].merged {
                Some((name, line)) => (name.clone(), *line),
                None if block == 0 => (function.name.clone(), None),
                None => continue,
            };
            let mut blocks = std::mem::take(&mut blocks);
            blocks.reverse();
            seen.push(Seen { function: index, calls: calls.clone(), blocks, name, line });
            calls.pop();
            line = outer;
        }
        seen
    }

    fn position(&self, line: Line) -> Position {
        (self.symbols.files[line.file].clone(), line.number)
    }

    /// Everything about the place where the sketch is.
    pub fn stop(&self, avr: &Avr, reason: Reason, at: Option<u32>) -> Stop {
        let mut top = Call::top(avr);
        if let Some(at) = at {
            (top.pc, top.at) = (at, at);
        }
        let calls = top.all(&self.symbols, avr);
        let mut values = Values::new(&self.symbols, avr);
        let mut frames = vec![];
        for (depth, call) in calls.iter().enumerate() {
            for seen in self.seen(call) {
                let function = &self.symbols.functions[seen.function];
                let mut variables = vec![];
                // Nobody looks for variables in the code behind delay().
                for block in seen.blocks.iter().filter(|_| seen.line.is_some()) {
                    let block = &function.blocks[*block];
                    variables.extend(values.read(&block.variables, block.span(), &calls[depth..]));
                }
                let function = match seen.name.strip_prefix("__vector_") {
                    Some(number) => format!("ISR (vector {number})"),
                    None => seen.name,
                };
                frames.push(Frame { function, position: seen.line.map(|l| self.position(l)), variables });
            }
        }
        Stop { reason, frames, seconds: avr.cycle() as f64 / f64::from(avr.clock_hz()) }
    }

    /// Show the desktop what changed.
    pub fn publish(&mut self, avr: &Avr, stop: Option<Stop>) {
        self.quiet = 0;
        let globals = Values::new(&self.symbols, avr).read(&self.symbols.globals, None, &[Call::top(avr)]);
        let mut exchange = self.link.lock();
        let version = exchange.state.version + 1;
        exchange.state = Arc::new(State { version, stop, globals, breakpoints: self.places.clone() });
    }
}

#[cfg(test)]
pub(super) mod tests;
