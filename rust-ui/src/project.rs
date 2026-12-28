//! A project in memory: its files, wiring, libraries and build snapshots.
pub mod diff;
mod examples;
pub mod folder;
pub mod picker;
pub mod store;

use crate::Result;
use crate::debugger::Launch;
use crate::libraries::{self, Library};
use embedded_lab::desktop::{self, Board};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub use examples::{ESP_ANALOG_EXAMPLES, GPIO_EXAMPLES};

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub files: BTreeMap<String, String>,
    pub graph: Option<Value>,
    /// Sorted by folder ID. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<Library>,
    /// The board that the user picked, with its settings. A circuit has the last word, see [`Self::target`].
    /// Only folders from elsewhere leave it out. Once a project is open, it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Board>,
}

/// What a finished build is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum After {
    #[default]
    Nothing,
    Upload,
    /// The user gets the program as a file.
    Save,
    /// The assistant in the chat gets the result.
    Chat,
    /// An external app gets the result.
    ExternalApp,
}

/// The exact project and board shown for approval, plus the validated worker input.
#[derive(Clone)]
pub struct Snapshot {
    pub project: Project,
    pub board: Board,
    pub simulate: bool,
    pub live: bool,
    pub after: After,
    /// Build for the debugger and start it like this.
    pub debug: Option<Launch>,
    pub requirement: desktop::Requirement,
    pub bytes: Vec<u8>,
    /// Library includes to review before trusting this build, as `libraries/<dir>/<path>: why`.
    pub warnings: Vec<String>,
}

pub struct Reply {
    pub summary: String,
    pub action: String,
    pub edit: Option<(Project, Edit)>,
    /// Validated terminal commands for the user to run themselves.
    pub commands: Vec<Suggestion>,
}

/// What a reply changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Each changed file, or the wiring, with its added and removed lines.
    pub files: Vec<(String, usize, usize)>,
    pub diff: String,
}

/// A command the assistant suggests. SiFlux only shows and copies it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub command: String,
    pub purpose: String,
    pub warnings: Vec<String>,
}

/// Text beside a sketch that SiFlux opens and saves, but that no build uses.
const DOCUMENTS: &[&str] = &[
    "md", "txt", "json", "csv", "html", "css", "js", "xml", "yaml", "yml", "toml", "ini", "cfg", "py", "sh",
    "inc", "cc", "cxx", "hxx",
];
/// Files of a project folder that hold something else than text the user edits.
pub const CIRCUIT: &str = "circuit.json";
pub const LOCK: &str = "siflux.lock";
pub const SETTINGS: &str = "siflux.json";

pub fn is_document(name: &str) -> bool {
    let kind = name.rsplit_once('.').map(|(_, kind)| kind.to_ascii_lowercase());
    let known = match &kind {
        Some(kind) => DOCUMENTS.contains(&kind.as_str()),
        None => matches!(name, "README" | "LICENSE" | "Makefile"),
    };
    known && !name.contains('/') && !name.starts_with('.') && name != CIRCUIT && name != SETTINGS
}

/// Why a project cannot have a file with this name, in a few words. Nothing if it can.
fn refusal(name: &str) -> Option<String> {
    let works = |name: &str| desktop::is_source(name) || is_document(name);
    if works(name) {
        return None;
    }
    if name.split_once('/').is_some_and(|(top, _)| top != "src") {
        return Some("Folders must be inside src/".into());
    }
    if name.ends_with(' ') {
        return Some("Remove the space at the end".into());
    }
    let file = name.rsplit('/').next().unwrap_or_default();
    if file.starts_with('.') {
        return Some("Names can’t start with a dot".into());
    }
    if matches!(name, CIRCUIT | SETTINGS) {
        return Some(format!("SiFlux needs {name} itself"));
    }
    let kind = file.rsplit_once('.').map_or("", |(_, kind)| kind);
    let small = kind.to_ascii_lowercase();
    Some(if kind.is_empty() {
        "Add an ending, like .h or .cpp".into()
    } else if works(&format!("a.{kind}")) {
        format!("Put .{kind} files outside src/")
    } else if works(&format!("a.{small}")) {
        format!("Use .{small}, not .{kind}")
    } else {
        format!("SiFlux can’t edit .{kind} files")
    })
}

/// Windows gives these names to devices, whatever follows a dot.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or(stem.strip_prefix("LPT"))
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
}

pub fn check_name(name: &str) -> Result<()> {
    if !desktop::valid_name(name) || is_device(name) {
        return Err("Use 1–63 letters, digits, dashes, dots or underscores, starting with a letter or digit. Avoid device names.".into());
    }
    Ok(())
}

/// The error for a name that is in use.
pub fn taken(name: &str) -> Box<dyn std::error::Error> {
    format!("{name} already exists. Choose another name.").into()
}

/// Instructions for assistants.
pub const AGENTS: &str = "AGENTS.md";
/// Preserve the simulation restriction on previously saved standalone examples.
pub const STANDALONE_ANALOG: &str = ".siflux-standalone-analog";
const STANDALONE_ANALOG_MARKER: &str =
    "Standalone-only ESP ADC example. ESP ADC firmware simulation is unavailable.\n";
/// Shared explanation for rejecting live ESP ADC firmware simulation.
pub const ESP_ADC_SIMULATION_LIMIT: &str = "This saved example is standalone only. Use the Circuit tab or open a new ESP divider from Tools for live ADC.";

impl Project {
    pub fn new(example: &str) -> Self {
        Self::new_for(example, None)
    }
    pub fn new_for(example: &str, board: Option<&str>) -> Self {
        let (code, graph) = examples::source(example, board);
        let mut files =
            BTreeMap::from([("AGENTS.md".into(), examples::AGENTS.into()), ("Untitled.ino".into(), code)]);
        if example == "Blink" {
            files.insert("timing.h".into(), examples::BLINK_TIMING.into());
        }
        Self { name: "Untitled".into(), files, graph, libraries: vec![], board: None }
    }
    #[cfg(test)]
    pub fn legacy_divider(board: &str) -> Self {
        let mut p = Self::new_for("ESP32 Potentiometer", Some(board));
        p.graph.as_mut().unwrap().as_object_mut().unwrap().remove("esp_adc");
        p.files.insert(STANDALONE_ANALOG.into(), STANDALONE_ANALOG_MARKER.into());
        p
    }
    pub fn standalone_only(&self) -> bool {
        self.files.contains_key(STANDALONE_ANALOG)
    }
    pub fn main(&self) -> String {
        format!("{}.ino", self.name)
    }
    /// The board to build for, if the project says so. The one in the circuit counts, and has the settings
    /// that the user picked for it.
    pub fn target(&self) -> Option<Board> {
        let Some(graph) = &self.graph else { return self.board };
        let wired = graph["parts"]["uno"].as_str().and_then(desktop::wiring_board).and_then(desktop::find_board);
        let wired = wired.unwrap_or_default();
        Some(self.board.filter(|board| board.id == wired.id).unwrap_or(wired))
    }
    /// Equal in everything but the board and its settings.
    pub fn same_work(&self, other: &Self) -> bool {
        self.name == other.name
            && self.files == other.files
            && self.graph == other.graph
            && self.libraries == other.libraries
    }
    pub fn rename(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        let code = self.files.remove(&self.main()).ok_or("Missing main sketch")?;
        self.name = name.into();
        if self.files.insert(self.main(), code).is_some() {
            return Err(taken(&self.main()));
        }
        Ok(())
    }
    /// Files that the user can rename and delete. A sketch cannot do without its main file.
    pub fn is_free(&self, name: &str) -> bool {
        self.files.contains_key(name) && name != self.main() && !matches!(name, AGENTS | STANDALONE_ANALOG)
    }
    pub fn with_file_name(&self, original: Option<&str>, name: &str) -> Result<Self> {
        let mut next = self.clone();
        let text = if let Some(old) = original {
            if !self.is_free(old) {
                return Err(format!("{old} needs its name").into());
            }
            next.files.remove(old).ok_or("File no longer exists")?
        } else {
            String::new()
        };
        next.insert_file(name, text)
    }

    pub fn with_copy(&self, name: &str, text: &str) -> Result<Self> {
        self.clone().insert_file(name, text.into())
    }

    /// A free name for a copy of a file, `sensors_copy.h` for example.
    pub fn name_for_copy(&self, name: &str) -> String {
        let file = name.rfind('/').map_or(0, |slash| slash + 1);
        let dot = name[file..].rfind('.').map_or(name.len(), |dot| file + dot);
        let (stem, ending) = name.split_at(dot);
        let numbered = (2_usize..).map(|n| format!("{stem}_copy{n}{ending}"));
        let mut names = [name.to_owned(), format!("{stem}_copy{ending}")].into_iter().chain(numbered);
        names.find(|name| !self.has_name(name)).unwrap_or_default()
    }

    /// Some systems do not tell upper and lower case apart.
    fn has_name(&self, name: &str) -> bool {
        self.files.keys().any(|file| file.eq_ignore_ascii_case(name))
    }

    fn insert_file(mut self, name: &str, text: String) -> Result<Self> {
        if self.has_name(name) {
            return Err(taken(name));
        }
        if let Some(problem) = refusal(name) {
            return Err(problem.into());
        }
        self.files.insert(name.into(), text);
        self.check()?;
        Ok(self)
    }

    pub fn check(&self) -> Result<Option<Value>> {
        check_name(&self.name)?;
        let marker = self.files.get(STANDALONE_ANALOG);
        if let Some(text) = marker {
            if text != STANDALONE_ANALOG_MARKER {
                return Err("Invalid standalone Analog marker".into());
            }
            let esp = self
                .graph
                .as_ref()
                .and_then(|g| g["parts"]["uno"].as_str())
                .is_some_and(|kind| desktop::wiring_family(kind) == Some(desktop::Family::Esp32));
            if !esp {
                return Err("Standalone Analog marker requires an ESP circuit".into());
            }
        }
        let mut seen = BTreeSet::new();
        let main = self.main();
        if !self.files.contains_key(&main) {
            return Err(format!("The sketch needs {main}").into());
        }
        for (name, text) in &self.files {
            if name == STANDALONE_ANALOG {
                continue;
            }
            if name != &main && name != AGENTS {
                if let Some(problem) = refusal(name) {
                    return Err(format!("{name}: {problem}").into());
                }
                embedded_lab::library::check_path(name)?;
                if name.split('/').any(is_device) {
                    return Err(format!("{name}: Windows keeps this name for a device").into());
                }
            }
            if !seen.insert(name.to_ascii_lowercase()) || text.contains('\0') {
                return Err("Use unique filenames and files without NUL".into());
            }
        }
        let mut dirs = BTreeSet::new();
        for library in &self.libraries {
            library.check()?;
            if !dirs.insert(library.dir.to_ascii_lowercase()) {
                return Err(format!("{} is added twice", library.dir).into());
            }
        }
        if !self.libraries.is_sorted_by(|a, b| a.dir < b.dir) {
            return Err("Libraries must be sorted by folder name".into());
        }
        self.graph.as_ref().map(|graph| desktop::describe(&serde_json::to_vec(graph)?)).transpose()
    }

    pub fn library(&self, dir: &str) -> Option<&Library> {
        self.libraries.iter().find(|l| l.dir == dir)
    }
    pub fn library_mut(&mut self, dir: &str) -> Option<&mut Library> {
        self.libraries.iter_mut().find(|l| l.dir == dir)
    }
    /// Text of a sketch file or a `libraries/<dir>/<path>` tab.
    pub fn text(&self, key: &str) -> Option<&String> {
        match libraries::split_key(key) {
            Some((dir, path)) => self.library(dir)?.files()?.get(path).map(|t| &**t),
            None => self.files.get(key),
        }
    }
    pub fn has_text(&self, key: &str) -> bool {
        self.text(key).is_some()
    }
    /// Swap an unedited library for another version of it.
    pub fn replace_library(&mut self, library: Library) -> Result<()> {
        let Some(at) = self.libraries.iter().position(|l| l.dir == library.dir) else {
            return self.add_library(library);
        };
        if self.libraries[at].edited.is_some() {
            return Err(format!(
                "{} is edited in this project. Revert or remove it before changing versions.",
                self.libraries[at].label()
            )
            .into());
        }
        let old = std::mem::replace(&mut self.libraries[at], library);
        if let Err(e) = self.check() {
            self.libraries[at] = old;
            return Err(e);
        }
        Ok(())
    }
    /// Add a library in folder order. If only its original was missing, this restores it.
    pub fn add_library(&mut self, library: Library) -> Result<()> {
        if let Some(existing) = self.libraries.iter_mut().find(|l| l.dir.eq_ignore_ascii_case(&library.dir)) {
            if existing.base == library.base && existing.original.is_none() {
                existing.original = library.original;
                return Ok(());
            }
            return Err(if existing.base == library.base {
                format!("{} is already in this project", existing.label()).into()
            } else {
                format!("{} is already in this project. Remove it first to add another version.", existing.label())
                    .into()
            });
        }
        let at = self.libraries.partition_point(|l| l.dir < library.dir);
        self.libraries.insert(at, library);
        if let Err(e) = self.check() {
            self.libraries.remove(at);
            return Err(e);
        }
        Ok(())
    }

    /// Files shown in the workspace, excluding the hidden standalone marker.
    pub fn listed_files(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter().filter(|(name, _)| *name != STANDALONE_ANALOG)
    }
    /// Files that a build uses.
    pub fn firmware(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter().filter(|(name, _)| desktop::is_source(name))
    }
    /// Whether both versions build the same firmware on the same wiring.
    pub fn builds_like(&self, other: &Self) -> bool {
        self.name == other.name
            && self.graph == other.graph
            && self.libraries == other.libraries
            && self.firmware().eq(other.firmware())
    }
    /// Files that an assistant receives. Other documents stay here.
    pub fn shared_files(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter().filter(|(name, _)| *name == AGENTS || desktop::is_source(name))
    }
    pub fn snapshot(&self, board: Board, simulate: bool) -> Result<Snapshot> {
        self.snapshot_with(board, simulate, false, None)
    }
    pub fn snapshot_live(&self, board: Board, debug: Option<Launch>) -> Result<Snapshot> {
        self.snapshot_with(board, true, true, debug)
    }
    fn snapshot_with(&self, board: Board, simulate: bool, live: bool, debug: Option<Launch>) -> Result<Snapshot> {
        self.check()?;
        if simulate && self.standalone_only() {
            return Err(ESP_ADC_SIMULATION_LIMIT.into());
        }
        let main = self.main();
        let tabs: BTreeMap<_, _> = self.firmware().filter(|(name, _)| **name != main).collect();
        let libraries = self.libraries.iter().map(Library::source).collect::<Result<Vec<_>>>()?;
        let warnings = libraries
            .iter()
            .flat_map(|l| {
                embedded_lab::library::warnings(&l.files).into_iter().map(|w| format!("libraries/{}/{w}", l.dir))
            })
            .collect();
        let bytes = serde_json::to_vec(&json!({
            "board":board, "simulate":simulate, "live":live, "debug":debug.is_some(),
            "source":self.files[&main], "tabs":tabs, "libraries":libraries,
            "circuit":if simulate { self.graph.as_ref() } else { None }
        }))?;
        let requirement = desktop::simulator_requirement(&bytes)?;
        Ok(Snapshot {
            project: self.clone(),
            board,
            simulate,
            live,
            after: After::Nothing,
            debug,
            requirement,
            bytes,
            warnings,
        })
    }
    /// Whether any library in this project has include-path warnings that need review before building.
    pub fn has_library_warnings(&self) -> bool {
        self.libraries.iter().any(|l| {
            l.files().is_some_and(|files| !embedded_lab::library::warnings(&libraries::plain(files)).is_empty())
        })
    }
    pub fn review(&self, reply: &str, free: bool) -> Result<(Self, Edit)> {
        self.response(reply, free, false)?.edit.ok_or_else(|| "No changes".into())
    }
    /// Validates a reply against what it may change. `calculate` allows it to ask for a calculation.
    fn checked(&self, reply: &str, free: bool, agent: bool, calculate: bool) -> Result<Value> {
        if reply.len() > 1_000_000 {
            return Err("Reply exceeds 1 MB".into());
        }
        let editable: Vec<_> = self.firmware().map(|(name, _)| name).collect();
        let actions = if agent {
            if self.standalone_only() {
                json!(["none", "build"])
            } else {
                json!(["none", "build", "check", "upload"])
            }
        } else {
            json!(["none"])
        };
        let scope = json!({"free":free,"graph":self.graph,"editable":editable,"actions":actions,
            "calculate":calculate});
        desktop::project(format!("[{scope},{reply}]").as_bytes())
    }
    /// The circuit and states that a reply asks to calculate. None of it is applied.
    pub fn calculation(&self, reply: &str, free: bool) -> Result<(Value, Vec<BTreeMap<String, String>>)> {
        let mut checked = self.checked(reply, free, true, true)?;
        let graph = checked["design"].get_mut("graph").map(Value::take).or_else(|| self.graph.clone());
        let graph = graph.ok_or("This project has no circuit to calculate")?;
        Ok((graph, serde_json::from_value(checked["calculate"].take())?))
    }
    /// The same reply with better places for its new parts, if some are on others or turned the wrong way.
    fn tidied(&self, reply: &str, design: &Value) -> Result<Option<String>> {
        let old = self.graph.as_ref().map(|graph| &graph["parts"]);
        let parts = design["graph"]["parts"].as_object().into_iter().flat_map(|parts| parts.keys());
        let new = parts.map(String::as_str).filter(|id| old.is_none_or(|old| old[*id].is_null())).collect();
        let places = crate::canvas::tidy(design, &new);
        if places.is_empty() {
            return Ok(None);
        }
        let mut reply: Value = serde_json::from_str(reply)?;
        for part in reply["parts"].as_array_mut().into_iter().flatten() {
            if let Some(([x, y], angle)) = part["id"].as_str().and_then(|id| places.get(id)) {
                (part["x"], part["y"], part["rotation"]) = (json!(x), json!(y), json!(angle));
            }
        }
        Ok(Some(reply.to_string()))
    }
    pub fn response(&self, reply: &str, free: bool, agent: bool) -> Result<Reply> {
        let mut checked = self.checked(reply, free, agent, false)?;
        if let Some(tidy) = self.tidied(reply, &checked["design"])? {
            checked = self.checked(&tidy, free, agent, false)?;
        }
        let mut response = Reply {
            summary: serde_json::from_value(checked["summary"].take())?,
            action: serde_json::from_value(checked["action"].take())?,
            edit: None,
            commands: serde_json::from_value(checked["commands"].take())?,
        };
        let changes: BTreeMap<String, String> = serde_json::from_value(checked["files"].take())?;
        let graph = checked["design"].get_mut("graph").map(Value::take);
        if graph.is_none() && changes.is_empty() {
            return Ok(response);
        }
        let mut next = self.clone();
        let summary = crate::markdown::plain(&response.summary);
        let wiring = checked["changes"].as_str().unwrap_or_default();
        let mut diff = format!("{summary}\n{wiring}");
        let mut files = Vec::new();
        if graph.is_some() {
            let count = |sign| wiring.lines().filter(|line| line.starts_with(sign)).count();
            if !wiring.is_empty() {
                files.push(("Wiring".into(), count('+'), count('-')));
            }
            next.graph = graph;
        }
        for (name, text) in changes {
            let lines = diff::lines(&self.files[&name], &text);
            let (added, removed) = diff::counts(&lines);
            if added + removed > 0 {
                diff.push_str(&format!("\n{name}\n{}", diff::changes(&lines)));
                files.push((name.clone(), added, removed));
            }
            next.files.insert(name, text);
        }
        next.check()?;
        if &next != self {
            response.edit = Some((next, Edit { files, diff }));
        }
        Ok(response)
    }
}
