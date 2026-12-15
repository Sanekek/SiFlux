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

pub fn check_name(name: &str) -> Result<()> {
    let upper = name.to_ascii_uppercase();
    if name.len() > 32
        || !name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err(
            "Use 1–32 letters, digits or underscores starting with a letter. Avoid device names."
                .into(),
        );
    }
    Ok(())
}

impl Project {
    pub fn new(example: &str) -> Self {
        let mut files = BTreeMap::new();
        let mut graph = None;
        let code = match example {
            "RGB" => {
                graph = Some(
                    desktop::describe(include_bytes!("../../fixtures/multi.json"))
                        .expect("tested RGB fixture")["graph"]
                        .clone(),
                );
                include_str!("../../fixtures/multi.ino")
            }
            "Blink" => {
                files.insert(
                    "timing.h".into(),
                    "#pragma once\nconstexpr unsigned HALF_PERIOD_MS = 250;\n".into(),
                );
                "#include \"timing.h\"\n\nvoid setup() {\n  pinMode(LED_BUILTIN, OUTPUT);\n  Serial.begin(9600);\n  Serial.println(\"Blink ready\");\n}\n\nvoid loop() {\n  digitalWrite(LED_BUILTIN, HIGH);\n  delay(HALF_PERIOD_MS);\n  digitalWrite(LED_BUILTIN, LOW);\n  delay(HALF_PERIOD_MS);\n}\n"
            }
            _ => {
                if example == "Circuit" {
                    graph = Some(
                        json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[61,37]},"wires":[]}),
                    );
                }
                "void setup() {\n}\n\nvoid loop() {\n}\n"
            }
        };
        files.insert("AGENTS.md".into(),r#"# Project instructions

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
"#.into());
        files.insert("Untitled.ino".into(), code.into());
        Self {
            name: "Untitled".into(),
            files,
            graph,
        }
    }
    pub fn main(&self) -> String {
        format!("{}.ino", self.name)
    }
    pub fn rename(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        let code = self
            .files
            .remove(&self.main())
            .ok_or("Missing main sketch")?;
        self.name = name.into();
        self.files.insert(self.main(), code);
        Ok(())
    }
    pub fn check(&self) -> Result<()> {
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
            if !seen.insert(name.to_ascii_lowercase()) || text.len() > 65536 || text.contains('\0')
            {
                return Err("Use unique filenames and up to 64 KiB per file without NUL".into());
            }
        }
        if let Some(graph) = &self.graph {
            desktop::describe(&serde_json::to_vec(graph)?)?;
        }
        Ok(())
    }
    pub fn snapshot(&self, board: &str, simulate: bool, probe: Option<u8>) -> Result<Vec<u8>> {
        self.check()?;
        let mut tabs = self.files.clone();
        tabs.remove("AGENTS.md");
        let source = tabs.remove(&self.main());
        let bytes = serde_json::to_vec(
            &json!({"board":board,"simulate":simulate,"probe":probe,"source":source,"tabs":tabs,
          "circuit":if simulate{self.graph.as_ref()}else{None}}),
        )?;
        desktop::validate(&bytes)?;
        Ok(bytes)
    }
    pub fn review(&self, reply: &str, free: bool) -> Result<(Self, String)> {
        let (next, diff, _) = self.response(reply, free, false)?;
        if &next == self {
            return Err("No changes".into());
        }
        Ok((next, diff))
    }
    pub fn response(&self, reply: &str, free: bool, agent: bool) -> Result<(Self, String, Value)> {
        if reply.len() > 1_000_000 {
            return Err("Proposal exceeds 1 MB".into());
        }
        let editable: Vec<_> = self.files.keys().filter(|k| *k != "AGENTS.md").collect();
        let actions = if agent {
            json!(["none", "build", "check"])
        } else {
            json!(["none"])
        };
        let scope = json!({"free":free,"graph":self.graph,"editable":editable,"actions":actions});
        let checked = desktop::project(format!("[{scope},{reply}]").as_bytes())?;
        let mut next = self.clone();
        let mut diff = format!(
            "{}\n{}",
            checked["summary"].as_str().unwrap_or_default(),
            checked["changes"].as_str().unwrap_or_default()
        );
        if let Some(graph) = checked["design"].get("graph") {
            next.graph = Some(graph.clone())
        }
        let changes: BTreeMap<String, String> = serde_json::from_value(checked["files"].clone())?;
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
        Ok((next, diff, checked))
    }
}
