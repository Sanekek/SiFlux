use crate::Result;
use crate::libraries::{self, Library};
use embedded_lab::desktop;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub files: BTreeMap<String, String>,
    pub graph: Option<Value>,
    /// Sorted by folder ID. Omitted when empty so existing trust records still match.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<Library>,
}

/// The exact project and board shown for approval, plus the validated worker input.
#[derive(Clone)]
pub struct Snapshot {
    pub project: Project,
    pub board: String,
    pub simulate: bool,
    pub live: bool,
    pub probing: bool,
    #[cfg(target_os = "linux")]
    pub for_upload: bool,
    pub requirement: desktop::Requirement,
    pub bytes: Vec<u8>,
    /// Library includes to review before trusting this build, as `libraries/<dir>/<path>: why`.
    pub warnings: Vec<String>,
}

pub struct Reply {
    pub summary: String,
    pub action: String,
    pub edit: Option<(Project, String)>,
    /// Validated terminal commands for the user to run themselves.
    pub commands: Vec<Suggestion>,
}

/// A command the assistant suggests. SiFlux only shows and copies it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub command: String,
    pub purpose: String,
    pub warnings: Vec<String>,
}

pub fn is_source_tab(name: &str) -> bool {
    !name.contains('/') && (name.ends_with(".h") || name.ends_with(".cpp"))
}

pub fn check_name(name: &str) -> Result<()> {
    let upper = name.to_ascii_uppercase();
    if !desktop::valid_base(name)
        || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err("Use 1–63 letters, digits or underscores starting with a letter. Avoid device names.".into());
    }
    Ok(())
}

/// Preserve the simulation restriction on previously saved standalone examples.
pub const STANDALONE_ANALOG: &str = ".siflux-standalone-analog";
const STANDALONE_ANALOG_MARKER: &str =
    "Standalone-only ESP ADC example. ESP ADC firmware simulation is unavailable.\n";
/// Shared explanation for rejecting live ESP ADC firmware simulation.
pub const ESP_ADC_SIMULATION_LIMIT: &str =
    "This saved example is standalone only. Use Analog or open a new ESP divider from Tools for live ADC.";

pub const GPIO_EXAMPLES: &[(&str, &str)] = &[
    ("GPIO LED", "GPIO LED example"),
    ("GPIO Pull-up", "GPIO pull-up example"),
    ("GPIO Pull-down", "GPIO pull-down example"),
    ("ESP32 Pull-down", "ESP32 pull-down example"),
    ("GPIO Switch", "GPIO switch example"),
    ("GPIO Two Buttons", "GPIO two buttons example"),
];

/// Bundled live ESP analog example keys and their Tools menu labels.
pub const ESP_ANALOG_EXAMPLES: &[(&str, &str)] = &[
    ("ESP32 Potentiometer", "ESP32 potentiometer divider"),
    ("ESP32 Photoresistor", "ESP32 photoresistor divider"),
];

fn esp_analog_example(example: &str, board: &str) -> Option<(Value, String)> {
    let kind = embedded_lab::desktop::wiring_kind(board)?;
    if !kind.starts_with("ESP ") {
        return None;
    }
    let pin = embedded_lab::desktop::esp_adc_pin(board, embedded_lab::desktop::EspAdc { unit: 1, channel: 0 })?;
    let (parts, layout, properties, wires, description) = match example {
        "ESP32 Potentiometer" => (
            json!({"uno":kind,"RV1":"Potentiometer"}),
            json!({"uno":[321,37],"RV1":[167,78]}),
            json!({"RV1":{"ohms":10000}}),
            json!([["uno.3V3", "RV1.2"], ["RV1.1", "uno.GND"], ["RV1.W", format!("uno.GPIO{pin}")]]),
            "potentiometer wiper",
        ),
        "ESP32 Photoresistor" => (
            json!({"uno":kind,"LDR1":"Photoresistor","R1":"Resistor"}),
            json!({"uno":[325,32],"LDR1":[68,120],"R1":[68,280]}),
            json!({"LDR1":{"ohms":10000},"R1":{"ohms":10000}}),
            json!([
                ["uno.3V3", "R1.1"],
                ["R1.2", "LDR1.1"],
                ["LDR1.1", format!("uno.GPIO{pin}")],
                ["LDR1.2", "uno.GND"]
            ]),
            "photoresistor divider",
        ),
        _ => return None,
    };
    let raw =
        json!({"version":2,"parts":parts,"layout":layout,"properties":properties,"wires":wires,"esp_adc":[pin]});
    let graph = desktop::describe(&serde_json::to_vec(&raw).expect("ESP analog graph")).ok()?["graph"].take();
    let code = format!(
        "// Live {description} on GPIO{pin} (ADC1).\nvoid setup() {{\n  Serial.begin(115200);\n}}\n\nvoid loop() {{\n  Serial.println(analogRead({pin}));\n  delay(100);\n}}\n"
    );
    Some((graph, code))
}

fn fixture_graph(bytes: &[u8]) -> Value {
    desktop::describe(bytes).expect("tested example fixture")["graph"].take()
}

impl Project {
    pub fn new(example: &str) -> Self {
        Self::new_for(example, None)
    }
    pub fn new_for(example: &str, board: Option<&str>) -> Self {
        let mut files = BTreeMap::new();
        let mut graph = None;
        let code: String = if example == "ESP32 Potentiometer" || example == "ESP32 Photoresistor" {
            let target = board
                .filter(|board| {
                    embedded_lab::desktop::wiring_kind(board).is_some_and(|kind| kind.starts_with("ESP "))
                })
                .unwrap_or("esp32");
            let (built, source) = esp_analog_example(example, target)
                .or_else(|| esp_analog_example(example, "esp32"))
                .expect("built-in ESP32 ADC mapping");
            graph = Some(built);
            source
        } else {
            match example {
                "RGB" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/multi.json")));
                    include_str!("../../fixtures/multi.ino").into()
                }
                "Light" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/avr-light.json")));
                    include_str!("../../fixtures/avr-light.ino").into()
                }
                "Analog" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/analog.json")));
                    include_str!("../../fixtures/analog.ino").into()
                }
                "Blink" => {
                    files.insert(
                        "timing.h".into(),
                        "#pragma once\nconstexpr unsigned HALF_PERIOD_MS = 250;\n".into(),
                    );
                    "#include \"timing.h\"\n\nvoid setup() {\n  pinMode(LED_BUILTIN, OUTPUT);\n  Serial.begin(9600);\n  Serial.println(\"Blink ready\");\n}\n\nvoid loop() {\n  digitalWrite(LED_BUILTIN, HIGH);\n  delay(HALF_PERIOD_MS);\n  digitalWrite(LED_BUILTIN, LOW);\n  delay(HALF_PERIOD_MS);\n}\n".into()
                }
                "GPIO LED" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-led.json")));
                    include_str!("../../fixtures/gpio-led.ino").into()
                }
                "GPIO Pull-up" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-pullup.json")));
                    include_str!("../../fixtures/gpio-pullup.ino").into()
                }
                "GPIO Pull-down" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-pulldown.json")));
                    include_str!("../../fixtures/gpio-pulldown.ino").into()
                }
                "ESP32 Pull-down" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-esp-pulldown.json")));
                    include_str!("../../fixtures/gpio-esp-pulldown.ino").into()
                }
                "GPIO Switch" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-switch.json")));
                    include_str!("../../fixtures/gpio-switch.ino").into()
                }
                "GPIO Two Buttons" => {
                    graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-two-buttons.json")));
                    include_str!("../../fixtures/gpio-two-buttons.ino").into()
                }
                _ => {
                    if example == "Circuit" {
                        graph = Some(
                            json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[61,37]},"wires":[]}),
                        );
                    }
                    "void setup() {\n}\n\nvoid loop() {\n}\n".into()
                }
            }
        };
        files.insert(
            "AGENTS.md".into(),
            r#"# Project instructions

## Workflow
- Inspect the available code and wiring before editing.
- Keep firmware and wiring consistent. Preserve unrelated work.

## Verification
- Request a build after firmware changes. If it fails, diagnose the errors, fix them and request another build.
- Request simulation when it can check the intended behavior.
- Say what passed, what failed and what remains unverified.

## Code and communication
- Use descriptive names and simple code. Prefer non-blocking timing where practical.
- Avoid unnecessary dependencies.
- Explain changes briefly and describe errors in beginner-friendly language.
"#
            .into(),
        );
        files.insert("Untitled.ino".into(), code);
        Self { name: "Untitled".into(), files, graph, libraries: vec![] }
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
    pub fn rename(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        let code = self.files.remove(&self.main()).ok_or("Missing main sketch")?;
        self.name = name.into();
        self.files.insert(self.main(), code);
        Ok(())
    }
    pub fn with_file_name(&self, original: Option<&str>, name: &str) -> Result<Self> {
        let mut next = self.clone();
        let text = if let Some(old) = original {
            if !is_source_tab(old) || !is_source_tab(name) {
                return Err("Only .h and .cpp files can be renamed".into());
            }
            next.files.remove(old).ok_or("File no longer exists")?
        } else {
            String::new()
        };
        next.insert_file(name, text)
    }

    pub fn with_copy(&self, name: &str, text: &str) -> Result<Self> {
        if !is_source_tab(name) {
            return Err("Paste into a .h or .cpp file".into());
        }
        self.clone().insert_file(name, text.into())
    }

    fn insert_file(mut self, name: &str, text: String) -> Result<Self> {
        if self.files.insert(name.into(), text).is_some() {
            return Err("File exists".into());
        }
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
                .is_some_and(|kind| kind.starts_with("ESP "));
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
            if name != &main && name != "AGENTS.md" {
                let Some((base, "h" | "cpp")) = name.split_once('.') else {
                    return Err("Expected .h, .cpp or AGENTS.md".into());
                };
                check_name(base)?;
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

    /// Source files shown in the workspace, excluding the hidden standalone marker.
    pub fn listed_files(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter().filter(|(name, _)| *name != STANDALONE_ANALOG)
    }
    pub fn firmware(&self) -> impl Iterator<Item = (&String, &String)> {
        self.listed_files().filter(|(name, _)| *name != "AGENTS.md")
    }
    pub fn snapshot(&self, board: &str, simulate: bool, probe: Option<u8>) -> Result<Snapshot> {
        self.snapshot_with(board, simulate, false, probe)
    }
    pub fn snapshot_live(&self, board: &str) -> Result<Snapshot> {
        self.snapshot_with(board, true, true, None)
    }
    fn snapshot_with(&self, board: &str, simulate: bool, live: bool, probe: Option<u8>) -> Result<Snapshot> {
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
            "board":board, "simulate":simulate, "live":live, "probe":probe,
            "source":self.files[&main], "tabs":tabs, "libraries":libraries,
            "circuit":if simulate { self.graph.as_ref() } else { None }
        }))?;
        let requirement = desktop::simulator_requirement(&bytes)?;
        Ok(Snapshot {
            project: self.clone(),
            board: board.into(),
            simulate,
            live,
            probing: probe.is_some(),
            #[cfg(target_os = "linux")]
            for_upload: false,
            requirement,
            bytes,
            warnings,
        })
    }
    pub fn review(&self, reply: &str, free: bool) -> Result<(Self, String)> {
        self.response(reply, free, false)?.edit.ok_or_else(|| "No changes".into())
    }
    pub fn response(&self, reply: &str, free: bool, agent: bool) -> Result<Reply> {
        if reply.len() > 1_000_000 {
            return Err("Proposal exceeds 1 MB".into());
        }
        let editable: Vec<_> = self.firmware().map(|(name, _)| name).collect();
        let actions = if agent {
            if self.standalone_only() { json!(["none", "build"]) } else { json!(["none", "build", "check"]) }
        } else {
            json!(["none"])
        };
        let scope = json!({"free":free,"graph":self.graph,"editable":editable,"actions":actions});
        let mut checked = desktop::project(format!("[{scope},{reply}]").as_bytes())?;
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
        let mut diff = format!("{}\n{}", response.summary, checked["changes"].as_str().unwrap_or_default());
        if graph.is_some() {
            next.graph = graph;
        }
        for (name, text) in changes {
            let old = &self.files[&name];
            diff.push_str(&format!(
                "\n{name}\n- {}\n+ {}\n",
                old.replace('\n', "\n- "),
                text.replace('\n', "\n+ ")
            ));
            next.files.insert(name, text);
        }
        next.check()?;
        if &next != self {
            response.edit = Some((next, diff));
        }
        Ok(response)
    }
}
