use crate::Result;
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
}

/// The exact project and board shown for approval, plus the validated worker input.
#[derive(Clone)]
pub struct Snapshot {
    pub project: Project,
    pub board: String,
    pub simulate: bool,
    pub probing: bool,
    pub requirement: desktop::Requirement,
    pub bytes: Vec<u8>,
}

pub struct Reply {
    pub summary: String,
    pub action: String,
    pub edit: Option<(Project, String)>,
}

pub fn is_source_tab(name: &str) -> bool {
    name.ends_with(".h") || name.ends_with(".cpp")
}

pub fn check_name(name: &str) -> Result<()> {
    let upper = name.to_ascii_uppercase();
    if !desktop::valid_base(name)
        || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err("Use 1–32 letters, digits or underscores starting with a letter. Avoid device names.".into());
    }
    Ok(())
}

/// Bundled GPIO example keys and their Tools menu labels.
pub const GPIO_EXAMPLES: &[(&str, &str)] = &[
    ("GPIO LED", "GPIO LED example"),
    ("GPIO Pull-up", "GPIO pull-up example"),
    ("GPIO Pull-down", "GPIO pull-down example"),
    ("ESP32 Pull-down", "ESP32 pull-down example"),
    ("GPIO Switch", "GPIO switch example"),
    ("GPIO Two Buttons", "GPIO two buttons example"),
];

fn fixture_graph(bytes: &[u8]) -> Value {
    desktop::describe(bytes).expect("tested example fixture")["graph"].take()
}

impl Project {
    pub fn new(example: &str) -> Self {
        let mut files = BTreeMap::new();
        let mut graph = None;
        let code = match example {
            "RGB" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/multi.json")));
                include_str!("../../fixtures/multi.ino")
            }
            "Light" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/avr-light.json")));
                include_str!("../../fixtures/avr-light.ino")
            }
            "Analog" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/analog.json")));
                include_str!("../../fixtures/analog.ino")
            }
            "Blink" => {
                files.insert("timing.h".into(), "#pragma once\nconstexpr unsigned HALF_PERIOD_MS = 250;\n".into());
                "#include \"timing.h\"\n\nvoid setup() {\n  pinMode(LED_BUILTIN, OUTPUT);\n  Serial.begin(9600);\n  Serial.println(\"Blink ready\");\n}\n\nvoid loop() {\n  digitalWrite(LED_BUILTIN, HIGH);\n  delay(HALF_PERIOD_MS);\n  digitalWrite(LED_BUILTIN, LOW);\n  delay(HALF_PERIOD_MS);\n}\n"
            }
            "GPIO LED" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-led.json")));
                include_str!("../../fixtures/gpio-led.ino")
            }
            "GPIO Pull-up" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-pullup.json")));
                include_str!("../../fixtures/gpio-pullup.ino")
            }
            "GPIO Pull-down" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-pulldown.json")));
                include_str!("../../fixtures/gpio-pulldown.ino")
            }
            "ESP32 Pull-down" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-esp-pulldown.json")));
                include_str!("../../fixtures/gpio-esp-pulldown.ino")
            }
            "GPIO Switch" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-switch.json")));
                include_str!("../../fixtures/gpio-switch.ino")
            }
            "GPIO Two Buttons" => {
                graph = Some(fixture_graph(include_bytes!("../../fixtures/gpio-two-buttons.json")));
                include_str!("../../fixtures/gpio-two-buttons.ino")
            }
            _ => {
                if example == "Circuit" {
                    graph =
                        Some(json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[61,37]},"wires":[]}));
                }
                "void setup() {\n}\n\nvoid loop() {\n}\n"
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
        files.insert("Untitled.ino".into(), code.into());
        Self { name: "Untitled".into(), files, graph }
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
        let mut seen = BTreeSet::new();
        let main = self.main();
        if !self.files.contains_key(&main)
            || self.files.len() > 8 + usize::from(self.files.contains_key("AGENTS.md"))
        {
            return Err("Use one matching .ino file and up to seven .h or .cpp tabs".into());
        }
        for (name, text) in &self.files {
            if name != &main && name != "AGENTS.md" {
                let Some((base, "h" | "cpp")) = name.split_once('.') else {
                    return Err("Expected .h, .cpp or AGENTS.md".into());
                };
                check_name(base)?;
            }
            if !seen.insert(name.to_ascii_lowercase()) || text.len() > 65536 || text.contains('\0') {
                return Err("Use unique filenames and up to 64 KiB per file without NUL".into());
            }
        }
        self.graph.as_ref().map(|graph| desktop::describe(&serde_json::to_vec(graph)?)).transpose()
    }
    pub fn firmware(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter().filter(|(name, _)| *name != "AGENTS.md")
    }
    pub fn snapshot(&self, board: &str, simulate: bool, probe: Option<u8>) -> Result<Snapshot> {
        self.check()?;
        let main = self.main();
        let tabs: BTreeMap<_, _> = self.firmware().filter(|(name, _)| **name != main).collect();
        let bytes = serde_json::to_vec(&json!({
            "board":board, "simulate":simulate, "probe":probe,
            "source":self.files[&main], "tabs":tabs,
            "circuit":if simulate { self.graph.as_ref() } else { None }
        }))?;
        let requirement = desktop::simulator_requirement(&bytes)?;
        Ok(Snapshot {
            project: self.clone(),
            board: board.into(),
            simulate,
            probing: probe.is_some(),
            requirement,
            bytes,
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
        let actions = if agent { json!(["none", "build", "check"]) } else { json!(["none"]) };
        let scope = json!({"free":free,"graph":self.graph,"editable":editable,"actions":actions});
        let mut checked = desktop::project(format!("[{scope},{reply}]").as_bytes())?;
        let mut response = Reply {
            summary: serde_json::from_value(checked["summary"].take())?,
            action: serde_json::from_value(checked["action"].take())?,
            edit: None,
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
