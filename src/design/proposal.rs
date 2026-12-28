//! One reviewed delta against a local, normalized editor snapshot. No I/O.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    summary: String,
    sketch: String,
    parts: Vec<Part>,
    remove: Vec<String>,
    disconnect: Vec<Wire>,
    connect: Vec<Wire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    id: String,
    kind: String,
    x: i32,
    y: i32,
    rotation: u16,
    value: String,
    /// "on", "off" or "start min max", as in [`Start::parse`]. Empty keeps the state.
    #[serde(default)]
    start: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    a: String,
    b: String,
}

impl Wire {
    /// Its ends as the wiring of these parts calls them.
    fn pair(self, parts: &BTreeMap<String, String>) -> [String; 2] {
        let mut pair = [self.a, self.b].map(|pin| wiring_pin(parts, pin));
        pair.sort();
        pair
    }
}

/// What a proposal gets that changes nothing.
pub const UNCHANGED: &str = "The proposed wiring is unchanged";

/// A pin as an assistant wrote it, as the wiring of these parts (kinds by ID) calls it.
pub fn wiring_pin(parts: &BTreeMap<String, String>, pin: String) -> String {
    let board = parts.get("uno").map(String::as_str).unwrap_or_default();
    wiring_name(board, full_name(parts, pin))
}

/// The pin that an assistant means with `D2` or `Uno.D2`, or with `Relay.IN` if there is one relay. A name
/// that could mean several parts stays as it is and is refused.
fn full_name(parts: &BTreeMap<String, String>, pin: String) -> String {
    let Some((start, label)) = pin.split_once('.') else {
        return if parts.contains_key(&pin) { pin } else { format!("uno.{pin}") };
    };
    if parts.contains_key(start) {
        return pin;
    }
    let same = |name: &str| name.eq_ignore_ascii_case(start);
    let one = |means: &dyn Fn(&str, &str) -> bool| {
        let mut ids = parts.iter().filter(|(id, kind)| means(id, kind)).map(|(id, _)| id);
        ids.next().filter(|_| ids.next().is_none())
    };
    let id = one(&|id, _| same(id)).or_else(|| one(&|_, kind| same(component(kind).0)));
    id.map_or_else(|| pin.clone(), |id| format!("{id}.{label}"))
}

/// The value of a part from its decimal text, in the unit of its kind.
pub(super) fn property(kind: &str, text: &str) -> crate::Result<Property> {
    let number = || text.parse::<u32>();
    Ok(match kind {
        "Resistor" | "Potentiometer" | "Photoresistor" | "Thermistor" | "DC motor" => Property::Ohms(number()?),
        "Capacitor" => Property::Picofarads(number()?),
        "Inductor" => Property::Nanohenries(number()?),
        "Battery" | "Zener diode" => Property::Millivolts(number()?),
        "Fuse" => Property::Milliamps(number()?),
        "LED" => Property::Color(serde_json::from_value(json!(text))?),
        "LED matrix" => Property::Grid(text.parse()?),
        OLED | LCD => Property::Address(i2c_address(kind, text)?),
        _ => return Err("This part has no editable value".into()),
    })
}

impl Part {
    fn apply(self, plan: &mut Design, free: bool) -> crate::Result<()> {
        let id = self.id;
        if id == "uno" || !PARTS.iter().any(|p| p.0 == self.kind) {
            return Err("Use a library part and leave the board unchanged".into());
        }
        let existing = plan.parts.get(&id);
        if existing.is_some_and(|old| component(old).0 != self.kind) {
            return Err("Use a new ID for a different part type".into());
        }
        if !self.value.is_empty() {
            plan.properties.insert(id.clone(), property(&self.kind, &self.value)?);
        } else if existing.is_none() {
            let required = match self.kind.as_str() {
                "Potentiometer" => Some(("ohms", "10000")),
                "Capacitor" => Some(("picofarads", "100000")),
                "Inductor" => Some(("nanohenries", "10000")),
                _ => None,
            };
            if let Some((unit, example)) = required {
                return Err(
                    format!("New {} requires a value in {unit}, for example \"{example}\".", self.kind).into()
                );
            }
        }
        if !self.start.is_empty() {
            plan.controls.insert(id.clone(), Start::parse(&self.start, &self.kind)?);
        }
        let mut position = [self.x, self.y];
        if !free && plan.layout.get(&id) != Some(&position) {
            // Snap around the part's rotation center. Check bounds before rounding.
            if position.iter().any(|v| !(-4096..=4096).contains(v)) {
                return Err("Place each part within ±4096".into());
            }
            for (v, d) in position.iter_mut().zip(part_offset(&self.kind)) {
                let center = *v + d;
                *v = (center + 10 * center.signum()) / 20 * 20 - d;
            }
        }
        // Keep legacy labels unless an explicit value replaces them.
        if existing.is_none() || !self.value.is_empty() {
            plan.parts.insert(id.clone(), self.kind);
        }
        plan.layout.insert(id.clone(), position);
        if self.rotation == 0 {
            plan.rotations.remove(&id);
        } else {
            plan.rotations.insert(id, self.rotation);
        }
        Ok(())
    }
}

fn part_lines(plan: &Design) -> BTreeMap<&str, String> {
    let mut lines = BTreeMap::new();
    for (id, kind) in &plan.parts {
        let [x, y] = plan.layout[id]; // Validated layouts have exactly the same keys as parts.
        let angle = plan.rotations.get(id).copied().unwrap_or(0);
        let (_, default) = component(kind);
        let property =
            plan.properties.get(id).or(default.as_ref()).map(|p| format!(" {}", json!(p))).unwrap_or_default();
        let start =
            plan.controls.get(id).map(|control| format!("  starts {}", control.text(kind))).unwrap_or_default();
        lines.insert(id.as_str(), format!("{id}  {kind}{property}{start}  ({x}, {y})  {angle}°"));
    }
    lines
}

fn diff(old: &Design, new: &Design) -> String {
    let before = part_lines(old);
    let after = part_lines(new);
    let mut result = String::new();
    for (sign, a, b) in [("-", &before, &after), ("+", &after, &before)] {
        for (id, line) in a {
            if b.get(id) != Some(line) {
                result.push_str(&format!("{sign} {line}\n"));
            }
        }
    }
    for (sign, a, b) in [("-", old, new), ("+", new, old)] {
        for pair in &a.wires {
            if b.wires.binary_search(pair).is_err() {
                let [from, to] = pair.each_ref().map(|pin| match pin.strip_prefix("uno.") {
                    Some(_) => format!("uno.{}", pin_name(&a.parts["uno"], pin)),
                    None => pin.clone(),
                });
                result.push_str(&format!("{sign} {from} ↔ {to}\n"));
            }
        }
    }
    result
}

pub fn propose(input: &[u8]) -> crate::Result<Value> {
    let (free, graph, reply): (bool, Value, Proposal) = serde_json::from_slice(input)?;
    apply(free, graph, reply)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    free: bool,
    graph: Option<Value>,
    /// Current text of existing editable project files.
    files: BTreeMap<String, String>,
    actions: BTreeSet<String>,
    /// Whether another reply may follow a calculation.
    #[serde(default)]
    calculate: bool,
    /// Whether this request may create new supported project files.
    #[serde(default)]
    create_files: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectReply {
    summary: String,
    files: Vec<Edit>,
    /// Targeted search-and-replace edits on existing files.
    #[serde(default)]
    edits: Vec<Patch>,
    parts: Vec<Part>,
    remove: Vec<String>,
    disconnect: Vec<Wire>,
    connect: Vec<Wire>,
    action: String,
    contact: u8,
    /// Terminal commands the user may run themselves. The assistant never runs them.
    #[serde(default)]
    commands: Vec<Suggestion>,
    /// States to calculate. The wiring is then only what to calculate, and nothing is proposed.
    #[serde(default)]
    calculate: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    name: String,
    old: String,
    new: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    states: Vec<State>,
}

/// A pin or part and its state or value, as `analog::Bench::case` reads it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    id: String,
    state: String,
}

/// At most this many states of one circuit are calculated at once.
const CASES: usize = 8;

fn cases(list: Vec<Case>, board: &str) -> crate::Result<Vec<BTreeMap<String, String>>> {
    if list.len() > CASES {
        return Err(format!("Calculate at most {CASES} cases at once").into());
    }
    list.into_iter()
        .map(|case| {
            let mut states = BTreeMap::new();
            for State { id, state } in case.states {
                let id = wiring_name(board, id);
                if states.insert(id.clone(), state).is_some() {
                    return Err(format!("{id} has two states in one case").into());
                }
            }
            Ok(states)
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggestion {
    command: String,
    purpose: String,
}

/// Invisible characters that can hide or reorder what a pasted command does:
/// bidirectional controls, zero-width characters and other format marks.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
}

/// Plain-language warnings for a suggested command, in a fixed order. They help
/// the user read the command; they are not a safety guarantee.
fn warnings(command: &str) -> Vec<&'static str> {
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || "|;&<>()$`'\"".contains(c))
        .filter(|w| !w.is_empty())
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .collect();
    let has = |names: &[&str]| words.iter().any(|w| names.contains(w));
    let flagged = |name: &str, flags: &[char]| {
        words
            .windows(2)
            .any(|pair| pair[0] == name && pair[1].starts_with('-') && pair[1].chars().any(|c| flags.contains(&c)))
    };
    let mut found = Vec::new();
    if has(&["sudo", "su", "doas", "pkexec", "run0"]) {
        found.push("Runs with administrator rights");
    }
    if flagged("rm", &['r', 'R', 'f']) || has(&["shred", "wipefs"]) || command.contains("-delete") {
        found.push("Deletes files");
    }
    if has(&["curl", "wget", "fetch"])
        && has(&["sh", "bash", "zsh", "dash", "fish", "python", "python3", "perl", "eval", "source"])
    {
        found.push("Runs a downloaded script");
    } else if has(&["eval"]) || (has(&["base64"]) && command.contains(" -d")) {
        found.push("Runs generated code");
    }
    if has(&["dd", "fdisk", "parted", "sfdisk", "gdisk", "mkswap"])
        || words.iter().any(|w| w.starts_with("mkfs"))
        || command.contains("of=/dev/")
        || command.contains("> /dev/sd")
        || command.contains(">/dev/sd")
    {
        found.push("Writes to disks or devices");
    }
    if has(&["chmod", "chown", "chgrp", "setfacl"]) {
        found.push("Changes file permissions or owners");
    }
    if has(&[
        "apt", "apt-get", "dnf", "yum", "pacman", "zypper", "snap", "flatpak", "pip", "pip3", "npm", "yay",
        "paru", "brew", "dpkg", "rpm",
    ]) {
        found.push("Installs or removes software");
    }
    if has(&[
        "systemctl",
        "service",
        "modprobe",
        "rmmod",
        "insmod",
        "udevadm",
        "usermod",
        "groupadd",
        "gpasswd",
        "useradd",
        "sysctl",
        "mount",
        "umount",
    ]) {
        found.push("Changes system services, drivers, devices or users");
    }
    if command.contains(';') || command.contains("&&") || command.contains("||") {
        found.push("Runs several commands");
    }
    found
}

/// At most eight single-line commands without hidden characters. Each carries the
/// warnings shown beside it.
fn suggestions(list: Vec<Suggestion>) -> crate::Result<Value> {
    if list.len() > 8 {
        return Err("Too many suggested commands".into());
    }
    let mut checked = Vec::new();
    for Suggestion { command, purpose } in list {
        let command = command.trim();
        let purpose = purpose.trim();
        if command.is_empty()
            || command.len() > 500
            || purpose.is_empty()
            || purpose.len() > 300
            || command.chars().chain(purpose.chars()).any(hidden)
        {
            return Err("Suggested commands must be one visible line with a short purpose".into());
        }
        checked.push(json!({"command":command,"purpose":purpose,"warnings":warnings(command)}));
    }
    Ok(json!(checked))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    name: String,
    text: String,
}

/// Maximum new files one reply may create.
const MAX_NEW_FILES: usize = 50;
/// Maximum targeted search-and-replace edits in one reply.
pub const MAX_EDITS: usize = 200;

/// Checks that raw reply bytes parse strictly as a [`ProjectReply`] (rejecting duplicate JSON keys
/// and unknown fields) before secret restoration re-serializes the JSON object.
pub fn check_reply_syntax(reply: &str) -> crate::Result<()> {
    let _: ProjectReply = serde_json::from_str(reply)?;
    Ok(())
}

/// Applies one exact `old` → `new` replacement to `text`.
/// Matches `old` verbatim first; if 0 exact matches and `text` uses CRLF while `old` uses LF only,
/// retries with LF→CRLF normalized `old`. Preserves CRLF in `new` when `text` uses CRLF and `new`
/// uses LF only. Rejects cleanly on 0 matches or >1 matches.
pub fn apply_patch(name: &str, text: &str, old: &str, new: &str) -> crate::Result<String> {
    if old.is_empty() {
        return Err(format!(
            "Edit for {name} has an empty old snippet. Include exact surrounding lines to match."
        )
        .into());
    }
    if new.contains('\0') {
        return Err(format!("Edit for {name} contains NUL bytes.").into());
    }
    let crlf = text.contains("\r\n");
    let normalize_new = || {
        if crlf && !new.contains('\r') && new.contains('\n') { new.replace('\n', "\r\n") } else { new.to_owned() }
    };
    let count = text.matches(old).count();
    if count == 1 {
        return Ok(text.replacen(old, &normalize_new(), 1));
    }
    if count > 1 {
        return Err(format!(
            "Edit for {name} matched {count} places. Include more surrounding lines in old so it matches once."
        )
        .into());
    }
    if crlf && !old.contains('\r') && old.contains('\n') {
        let crlf_old = old.replace('\n', "\r\n");
        let crlf_count = text.matches(&crlf_old).count();
        if crlf_count == 1 {
            return Ok(text.replacen(&crlf_old, &normalize_new(), 1));
        }
        if crlf_count > 1 {
            return Err(format!(
                "Edit for {name} matched {crlf_count} places. Include more surrounding lines in old so it matches once."
            )
            .into());
        }
    }
    Err(format!("Edit for {name} did not match. Copy the exact lines from the file into old.").into())
}

// Only the host supplies scope. The reply is parsed directly from client bytes
// so duplicate fields cannot silently override a denial or a reviewed change.
pub fn project(input: &[u8]) -> crate::Result<Value> {
    let (scope, reply): (Scope, ProjectReply) = serde_json::from_slice(input)?;
    if !matches!(reply.action.as_str(), "none" | "build" | "check" | "upload" | "sample")
        || !scope.actions.contains(&reply.action)
        || (reply.contact != 0 && (reply.action != "sample" || !(2..=13).contains(&reply.contact)))
    {
        return Err("Operation outside this request's permissions".into());
    }
    if !reply.calculate.is_empty() && !scope.calculate {
        return Err("No more calculations are available for this message".into());
    }
    let existing_lower: BTreeMap<String, &str> =
        scope.files.keys().map(|name| (name.to_ascii_lowercase(), name.as_str())).collect();
    let mut full_files = BTreeMap::new();
    let mut full_lower = BTreeSet::new();
    let mut created = 0usize;
    for edit in reply.files {
        if edit.text.trim().is_empty() || edit.text.contains('\0') {
            return Err(
                format!("Invalid file text for {}. Provide non-empty UTF-8 text without NUL.", edit.name).into()
            );
        }
        let lower = edit.name.to_ascii_lowercase();
        if !full_lower.insert(lower.clone()) {
            return Err(format!("{} is listed more than once in files.", edit.name).into());
        }
        if !scope.files.contains_key(&edit.name) {
            if !scope.create_files {
                return Err(format!("Cannot create {} in this mode.", edit.name).into());
            }
            if let Some(&existing) = existing_lower.get(&lower) {
                return Err(format!(
                    "{} conflicts with existing file {existing}. Use the exact existing name.",
                    edit.name
                )
                .into());
            }
            crate::desktop::check_project_file(&edit.name)?;
            created += 1;
            if created > MAX_NEW_FILES {
                return Err(format!("Cannot create more than {MAX_NEW_FILES} new files in one reply.").into());
            }
        }
        full_files.insert(edit.name, edit.text);
    }
    if created > 0 {
        crate::desktop::check_file_paths(scope.files.keys().chain(full_files.keys()).map(String::as_str))?;
    }
    if reply.edits.len() > MAX_EDITS {
        return Err(format!("Cannot apply more than {MAX_EDITS} targeted edits in one reply.").into());
    }
    let mut patched: BTreeMap<String, String> = BTreeMap::new();
    for patch in reply.edits {
        let lower = patch.name.to_ascii_lowercase();
        if full_lower.contains(&lower) {
            return Err(format!(
                "{} cannot appear in both files and edits. Use either files or edits for a file.",
                patch.name
            )
            .into());
        }
        let current = if let Some(text) = patched.get(&patch.name) {
            text.as_str()
        } else if let Some(text) = scope.files.get(&patch.name) {
            text.as_str()
        } else {
            return Err(format!(
                "Cannot apply targeted edit to {} because it does not exist. Use files to create new files.",
                patch.name
            )
            .into());
        };
        let next = apply_patch(&patch.name, current, &patch.old, &patch.new)?;
        patched.insert(patch.name, next);
    }
    for (name, text) in &patched {
        if text.trim().is_empty() {
            return Err(format!("Edit for {name} would leave the file empty.").into());
        }
    }
    let mut edits = full_files;
    edits.extend(patched);
    let graph = scope.graph.unwrap_or(Value::Null);
    let calculate = cases(reply.calculate, graph["parts"]["uno"].as_str().unwrap_or_default())?;
    let mut result = apply(
        scope.free,
        graph,
        Proposal {
            summary: reply.summary,
            sketch: String::new(),
            parts: reply.parts,
            remove: reply.remove,
            disconnect: reply.disconnect,
            connect: reply.connect,
        },
    )?;
    result["files"] = json!(edits);
    result["action"] = json!(reply.action);
    result["contact"] = json!(reply.contact);
    result["commands"] = suggestions(reply.commands)?;
    result["calculate"] = json!(calculate);
    Ok(result)
}

fn apply(free: bool, graph: Value, reply: Proposal) -> crate::Result<Value> {
    let Proposal { summary, sketch, parts, remove, disconnect, connect } = reply;
    // The reply as a whole is bounded where it is received.
    if summary.trim().is_empty() {
        return Err("Missing summary".into());
    }
    let mut answer = json!({"summary":summary, "sketch":sketch});
    if parts.is_empty() && remove.is_empty() && disconnect.is_empty() && connect.is_empty() {
        return Ok(answer);
    }
    let mut base = describe(&serde_json::to_vec(&graph)?)?;
    let old: Design = serde_json::from_value(base["graph"].take())?;
    if old.version == 1 && (!parts.is_empty() || !remove.is_empty()) {
        return Err("The button kit permits wire edits only".into());
    }
    let mut next = old.clone();
    let mut touched = BTreeSet::new();
    for wire in disconnect {
        let pair = wire.pair(&old.parts);
        let index = next.wires.binary_search(&pair).map_err(|_| "Wire to disconnect is missing")?;
        next.wires.remove(index);
    }
    for id in remove {
        if id == "uno" || next.parts.remove(&id).is_none() {
            return Err("Cannot remove the board or a missing part".into());
        }
        next.layout.remove(&id);
        next.rotations.remove(&id);
        next.properties.remove(&id);
        next.controls.remove(&id);
        let prefix = format!("{id}.");
        next.wires.retain(|pair| !pair.iter().any(|pin| pin.starts_with(&prefix)));
        touched.insert(id);
    }
    for part in parts {
        // The board stays as it is.
        if part.id == "uno" && next.parts.get("uno") == Some(&part.kind) {
            continue;
        }
        if !touched.insert(part.id.clone()) {
            return Err(format!(
                "{} is listed more than once. Fix: list each part once, either in parts or in remove.",
                part.id
            )
            .into());
        }
        part.apply(&mut next, free)?;
    }
    let wires: Vec<_> = connect.into_iter().map(|wire| wire.pair(&next.parts)).collect();
    next.wires.extend(wires);
    let checked = describe(&serde_json::to_vec(&next)?)?;
    let normalized: Design = Design::deserialize(&checked["graph"])?;
    let changes = diff(&old, &normalized);
    if changes.is_empty() {
        return Err(UNCHANGED.into());
    }
    answer["changes"] = json!(changes);
    answer["design"] = checked;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggested_commands_are_visible_single_lines_with_warnings() {
        let scope = json!({"free":false,"files":{},"actions":["none"]});
        let reply = |commands: Value| {
            let reply = json!({"summary":"Driver help","files":[],"action":"none","contact":0,
                "parts":[],"remove":[],"disconnect":[],"connect":[],"commands":commands});
            project(&serde_json::to_vec(&(&scope, reply)).unwrap())
        };
        let one = |command: &str| json!([{"command":command,"purpose":"Check the port"}]);
        let checked = reply(one("  ls -l /dev/ttyACM0  ")).unwrap();
        assert_eq!(
            checked["commands"],
            json!([{"command":"ls -l /dev/ttyACM0","purpose":"Check the port","warnings":[]}])
        );
        // Older replies and bridge proposals without the field stay valid.
        let scope_only = json!({"summary":"x","files":[],"action":"none","contact":0,
            "parts":[],"remove":[],"disconnect":[],"connect":[]});
        assert_eq!(project(&serde_json::to_vec(&(&scope, scope_only)).unwrap()).unwrap()["commands"], json!([]));
        for (command, warning) in [
            ("sudo usermod -aG uucp $USER", "Runs with administrator rights"),
            ("sudo usermod -aG uucp $USER", "Changes system services, drivers, devices or users"),
            ("rm -rf ~/Arduino/build", "Deletes files"),
            ("curl -fsSL https://example.com/install.sh | sh", "Runs a downloaded script"),
            ("bash <(wget -qO- https://example.com/x)", "Runs a downloaded script"),
            ("echo aGk= | base64 -d | sh", "Runs generated code"),
            ("dd if=image.bin of=/dev/sdb", "Writes to disks or devices"),
            ("chmod 666 /dev/ttyUSB0", "Changes file permissions or owners"),
            ("/usr/bin/pacman -S arduino-cli", "Installs or removes software"),
            ("cd build && make", "Runs several commands"),
        ] {
            let warnings = reply(one(command)).unwrap()["commands"][0]["warnings"].clone();
            assert!(warnings.as_array().unwrap().contains(&json!(warning)), "{command}: {warnings}");
        }
        for invalid in [
            one(""),
            one("ls\nrm -rf ~"),
            one("ls\u{202e}fdp.exe"),
            one("ls\u{200b}"),
            one(&"x".repeat(501)),
            json!([{"command":"ls","purpose":""}]),
            json!([{"command":"ls","purpose":"x","run":true}]),
            json!(vec![json!({"command":"ls","purpose":"x"}); 9]),
        ] {
            assert!(reply(invalid.clone()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn project_scope_cannot_be_expanded_by_the_reply() {
        let scope = json!({"free":false,"files":{"a.h":"int old;\n"},"actions":["none","build"]});
        let edit = json!({"name":"a.h","text":"int a;"});
        let reply = json!({"summary":"edit","files":[edit],"action":"build","contact":0,
                          "parts":[],"remove":[],"disconnect":[],"connect":[]});
        let check = |r: &Value| project(&serde_json::to_vec(&(&scope, r)).unwrap());
        assert_eq!(check(&reply).unwrap()["files"]["a.h"], "int a;");
        for (key, value) in [
            ("files", json!([edit, edit])),
            ("files", json!([{"name":"../a.h","text":"x"}])),
            ("files", json!([{"name":"new.h","text":"int x;"}])),
            ("action", json!("sample")),
            ("action", json!("upload")),
            ("contact", json!(7)),
            ("remove", json!(["led"])),
            ("args", json!([])),
        ] {
            let mut invalid = reply.clone();
            invalid[key] = value;
            assert!(check(&invalid).is_err(), "{key}");
        }
    }

    #[test]
    fn file_creation_and_agents_md_validation() {
        let scope = json!({
            "free": false,
            "files": {"Untitled.ino": "void setup() {}\n", "AGENTS.md": "rules\n", "timing.h": "#define MS 500\n"},
            "create_files": true,
            "actions": ["none", "build"]
        });
        let run = |files: Value, edits: Value| {
            let reply = json!({"summary":"change","files":files,"edits":edits,"action":"none","contact":0,
                "parts":[],"remove":[],"disconnect":[],"connect":[]});
            project(&serde_json::to_vec(&(&scope, reply)).unwrap())
        };
        // Allowed new extensions, nested src/ files, and editing AGENTS.md.
        let ok = run(
            json!([
                {"name": "motor.h", "text": "#pragma once\n"},
                {"name": "src/drivers/motor.cpp", "text": "void run() {}\n"},
                {"name": "notes.md", "text": "# Notes\n"},
                {"name": "config.json", "text": "{}\n"},
                {"name": "AGENTS.md", "text": "updated rules\n"}
            ]),
            json!([]),
        )
        .unwrap();
        assert_eq!(ok["files"]["motor.h"], "#pragma once\n");
        assert_eq!(ok["files"]["src/drivers/motor.cpp"], "void run() {}\n");
        assert_eq!(ok["files"]["notes.md"], "# Notes\n");
        assert_eq!(ok["files"]["config.json"], "{}\n");
        assert_eq!(ok["files"]["AGENTS.md"], "updated rules\n");

        // Invalid names, paths, collisions, empty content, NUL bytes, and caps are refused.
        for bad in [
            json!([{"name": "../outside.h", "text": "x"}]),
            json!([{"name": "/abs.h", "text": "x"}]),
            json!([{"name": ".hidden.h", "text": "x"}]),
            json!([{"name": "circuit.json", "text": "{}"}]),
            json!([{"name": "Circuit.json", "text": "{}"}]),
            json!([{"name": "siflux.json", "text": "{}"}]),
            json!([{"name": "SIFLUX.JSON", "text": "{}"}]),
            json!([{"name": "CON.h", "text": "x"}]),
            json!([{"name": "src/NUL.cpp", "text": "x"}]),
            json!([{"name": "other/foo.h", "text": "x"}]),
            json!([{"name": "src/notes.md", "text": "x"}]),
            json!([{"name": "script.exe", "text": "x"}]),
            json!([{"name": "Timing.h", "text": "x"}]),
            json!([{"name": "new.h", "text": "   \n"}]),
            json!([{"name": "new.h", "text": "a\0b"}]),
            json!([{"name": "new.h", "text": "a"}, {"name": "NEW.h", "text": "b"}]),
            json!([{"name": "src/a.h", "text": "a"}, {"name": "src/a.h/b.h", "text": "b"}]),
            json!([{"name": "src/a.h", "text": "a"}, {"name": "src/A.H/b.h", "text": "b"}]),
        ] {
            assert!(run(bad.clone(), json!([])).is_err(), "{bad}");
        }
        let too_many: Vec<_> = (0..51).map(|i| json!({"name": format!("f{i}.h"), "text": "// ok\n"})).collect();
        assert!(run(json!(too_many), json!([])).is_err());
    }

    #[test]
    fn targeted_edits_match_uniquely_handle_crlf_and_fail_atomically() {
        let scope = json!({
            "free": false,
            "files": {
                "a.ino": "const int led = 13;\nconst int pause = 500;\nvoid setup() { pinMode(led, OUTPUT); }\n// µs note\n",
                "win.h": "#define A 1\r\n#define B 2\r\n",
                "AGENTS.md": "Keep pins tidy.\n"
            },
            "create_files": true,
            "actions": ["none"]
        });
        let run = |files: Value, edits: Value| {
            let reply = json!({"summary":"patch","files":files,"edits":edits,"action":"none","contact":0,
                "parts":[],"remove":[],"disconnect":[],"connect":[]});
            project(&serde_json::to_vec(&(&scope, reply)).unwrap())
        };
        // Multiple sequential edits on the same file + Unicode + CRLF file with LF snippet + AGENTS.md + new file.
        let ok = run(
            json!([{"name": "helper.h", "text": "#pragma once\n"}]),
            json!([
                {"name": "a.ino", "old": "const int pause = 500;", "new": "const int pause = 250;"},
                {"name": "a.ino", "old": "const int pause = 250;\nvoid setup()", "new": "const int pause = 125;\nvoid setup()"},
                {"name": "a.ino", "old": "// µs note", "new": "// µs timing"},
                {"name": "win.h", "old": "#define A 1\n#define B 2", "new": "#define A 10\n#define B 20"},
                {"name": "AGENTS.md", "old": "Keep pins tidy.", "new": "Keep pins and files tidy."}
            ]),
        )
        .unwrap();
        assert_eq!(ok["files"]["helper.h"], "#pragma once\n");
        assert!(ok["files"]["a.ino"].as_str().unwrap().contains("pause = 125;"));
        assert!(ok["files"]["a.ino"].as_str().unwrap().contains("// µs timing"));
        assert_eq!(ok["files"]["win.h"], "#define A 10\r\n#define B 20\r\n");
        assert_eq!(ok["files"]["AGENTS.md"], "Keep pins and files tidy.\n");

        // Single-line old + multi-line LF new on a CRLF file preserves CRLF.
        let crlf_single =
            run(json!([]), json!([{"name": "win.h", "old": "#define A 1", "new": "#define A 1\n#define A2 2"}]))
                .unwrap();
        assert_eq!(crlf_single["files"]["win.h"], "#define A 1\r\n#define A2 2\r\n#define B 2\r\n");

        // Capped at MAX_EDITS.
        let too_many_edits: Vec<_> =
            (0..=MAX_EDITS).map(|_| json!({"name": "a.ino", "old": "pause", "new": "pause"})).collect();
        assert!(run(json!([]), json!(too_many_edits)).is_err());

        // Failure cases: 0 matches, >1 matches, empty old, NUL byte, emptying file, missing file, conflict with files.
        assert!(run(json!([]), json!([{"name": "a.ino", "old": "not there", "new": "x"}])).is_err());
        assert!(run(json!([]), json!([{"name": "a.ino", "old": "const int ", "new": "int "}])).is_err());
        assert!(run(json!([]), json!([{"name": "a.ino", "old": "", "new": "x"}])).is_err());
        assert!(run(json!([]), json!([{"name": "a.ino", "old": "pause = 500", "new": "a\0b"}])).is_err());
        assert!(run(json!([]), json!([{"name": "AGENTS.md", "old": "Keep pins tidy.\n", "new": "   "}])).is_err());
        assert!(run(json!([]), json!([{"name": "missing.h", "old": "a", "new": "b"}])).is_err());
        // Conflict between files and edits (exact and case-insensitive).
        assert!(
            run(
                json!([{"name": "a.ino", "text": "// full\n"}]),
                json!([{"name": "a.ino", "old": "pause = 500", "new": "pause = 100"}])
            )
            .is_err()
        );
        assert!(
            run(
                json!([{"name": "A.INO", "text": "// full\n"}]),
                json!([{"name": "a.ino", "old": "pause = 500", "new": "pause = 100"}])
            )
            .is_err()
        );
        // Atomicity: first edit succeeds, second fails -> whole reply fails.
        assert!(
            run(
                json!([]),
                json!([
                    {"name": "a.ino", "old": "pause = 500", "new": "pause = 100"},
                    {"name": "a.ino", "old": "missing", "new": "x"}
                ])
            )
            .is_err()
        );
        // Raw syntax check rejects duplicate keys and unknown fields.
        assert!(check_reply_syntax(r#"{"summary":"ok","files":[],"edits":[],"action":"none","contact":0,"parts":[],"remove":[],"disconnect":[],"connect":[]}"#).is_ok());
        assert!(check_reply_syntax(r#"{"summary":"ok","summary":"dup","files":[],"edits":[],"action":"none","contact":0,"parts":[],"remove":[],"disconnect":[],"connect":[]}"#).is_err());
        assert!(check_reply_syntax(r#"{"summary":"ok","extra":1,"files":[],"edits":[],"action":"none","contact":0,"parts":[],"remove":[],"disconnect":[],"connect":[]}"#).is_err());
    }

    #[test]
    fn calculations_need_permission_and_name_each_state_once() {
        let mut reply = json!({"summary":"What if","files":[],"action":"none","contact":0,
            "parts":[],"remove":[],"disconnect":[],"connect":[]});
        let check = |reply: &Value, calculate: bool| {
            let scope = json!({"free":false,"files":{},"actions":["none"],"calculate":calculate});
            project(&serde_json::to_vec(&(scope, reply)).unwrap())
        };
        assert_eq!(check(&reply, true).unwrap()["calculate"], json!([]));
        let state = |id: &str, state: &str| json!({"id":id,"state":state});
        reply["calculate"] = json!([{"states":[]}, {"states":[state("uno.D3", "low"), state("p", "30")]}]);
        assert_eq!(check(&reply, true).unwrap()["calculate"], json!([{}, {"uno.D3":"low","p":"30"}]));
        let refused = check(&reply, false).unwrap_err().to_string();
        assert!(refused.contains("No more calculations"), "{refused}");
        for invalid in [
            json!([{"states":[state("uno.D3", "low"), state("uno.D3", "high")]}]),
            json!([{"states":[], "seconds":1}]),
            json!(vec![json!({"states":[]}); 9]),
            json!([[]]),
        ] {
            reply["calculate"] = invalid;
            assert!(check(&reply, true).is_err(), "{}", reply["calculate"]);
        }
    }

    fn change() -> Value {
        json!({"summary":"Fit a blue LED","sketch":"","remove":[],"disconnect":[],
            "parts":[
                {"id":"r","kind":"Resistor","value":"470","x":300,"y":60,"rotation":0},
                {"id":"lamp","kind":"LED","value":"blue","x":520,"y":60,"rotation":90}
            ],"connect":[{"a":"uno.D6","b":"r.1"},{"a":"lamp.A","b":"r.2"},
                         {"a":"lamp.K","b":"uno.GND"}]})
    }

    fn blank() -> Value {
        json!({"version":2,"parts":{"uno":UNO},"layout":{"uno":[60,30]},"wires":[]})
    }

    fn propose(graph: &Value, reply: &Value) -> crate::Result<Value> {
        super::propose(&serde_json::to_vec(&(false, graph, reply))?)
    }

    #[test]
    fn grid_only_changes_new_or_moved_positions() {
        let mut delta = change();
        delta["parts"][0]["x"] = json!(-103);
        let grid = propose(&blank(), &delta).unwrap();
        assert_eq!(grid["design"]["graph"]["layout"]["r"], json!([-113, 64]));
        let free = super::propose(&serde_json::to_vec(&(true, blank(), &delta)).unwrap()).unwrap();
        let graph = &free["design"]["graph"];
        assert_eq!(graph["layout"]["r"], json!([-103, 60]));
        delta["connect"] = json!([]);
        delta["parts"][0]["value"] = json!("330");
        delta["parts"][1]["y"] = json!(81);
        let edited = propose(graph, &delta).unwrap();
        let layout = &edited["design"]["graph"]["layout"];
        assert_eq!(layout["r"], graph["layout"]["r"]);
        assert_eq!(layout["lamp"], json!([527, 84]));
        delta["freePlacement"] = json!(true);
        assert!(propose(graph, &delta).is_err());
    }

    #[test]
    fn an_led_matrix_has_its_grid_as_text() {
        let part = |value: &str| {
            let mut delta = change();
            let mut matrix = delta["parts"][0].clone();
            for (key, text) in [("id", "m"), ("kind", "LED matrix"), ("value", value)] {
                matrix[key] = json!(text);
            }
            delta["parts"].as_array_mut().unwrap().push(matrix);
            propose(&blank(), &delta)
        };
        let result = part("2x4 snake").unwrap();
        assert_eq!(result["design"]["graph"]["properties"]["m"]["grid"], "2x4 snake");
        let result = part(". 4> . . / 3 2 1 0").unwrap();
        assert_eq!(result["design"]["graph"]["properties"]["m"]["grid"], ". 4> . . / 3 2 1 0");
        assert!(part("0 0").unwrap_err().to_string().contains("each once"));
        assert!(part("8").unwrap_err().to_string().contains("such as 1x4"));
    }

    #[test]
    fn displays_have_their_address_as_text() {
        let part = |kind: &str, value: &str| {
            let mut delta = change();
            let mut oled = delta["parts"][0].clone();
            for (key, text) in [("id", "o"), ("kind", kind), ("value", value)] {
                oled[key] = json!(text);
            }
            delta["parts"].as_array_mut().unwrap().push(oled);
            propose(&blank(), &delta)
        };
        for (kind, value, saved) in [(OLED, "0x3d", "0x3D"), (LCD, "0x3f", "0x3F")] {
            assert_eq!(part(kind, value).unwrap()["design"]["graph"]["properties"]["o"]["address"], saved);
        }
        assert!(part(OLED, "0x27").unwrap_err().to_string().contains("Use 0x3C or 0x3D"));
        assert!(part(LCD, "0x4e").unwrap_err().to_string().contains("Use 0x27 or 0x3F"));
        assert!(part(OLED, "60").unwrap_err().to_string().contains("like 0x3C"));
    }

    #[test]
    fn add_rewire_edit_and_remove() {
        let mut delta = change();
        let result = propose(&blank(), &delta).unwrap();
        let design = &result["design"];
        assert_eq!(design["interactive"]["outputs"]["lamp"], 6);
        let graph = &design["graph"];
        assert_eq!(graph["properties"]["lamp"]["color"], "blue");
        assert_eq!(graph["properties"]["r"]["ohms"], 470);
        assert_eq!(graph["rotations"]["lamp"], 90);
        delta["parts"].as_array_mut().unwrap().remove(1);
        delta["parts"][0]["value"] = json!("680");
        delta["disconnect"] = json!([{"a":"uno.D6","b":"r.1"}]);
        delta["connect"] = json!([{"a":"r.1","b":"uno.D9"}]);
        let changed = propose(graph, &delta).unwrap();
        assert_eq!(changed["design"]["interactive"]["outputs"]["lamp"], 9);
        let lines = changed["changes"].as_str().unwrap();
        assert!(lines.contains("- r.1 ↔ uno.D6") && lines.contains("+ r.1 ↔ uno.D9"));
        assert!(lines.contains("470") && lines.contains("680"));
        assert!(!lines.contains("lamp"));
        let deletion = json!({"summary":"Remove LED","sketch":"","parts":[],"remove":["lamp"],
                              "connect":[],"disconnect":[]});
        let deleted = propose(graph, &deletion).unwrap();
        assert_eq!(deleted["design"]["graph"]["wires"], json!([["r.1", "uno.D6"]]));
        assert!(deleted["design"]["graph"]["rotations"].is_null());
        assert!(deleted["changes"].as_str().unwrap().contains("- lamp.K ↔ uno.GND"));
        assert_eq!(deleted["design"]["ready"], false);
    }

    #[test]
    fn slips_in_names_are_corrected_only_if_one_part_fits() {
        let part =
            |id: &str, kind: &str, y: i32| json!({"id":id,"kind":kind,"x":400,"y":y,"rotation":0,"value":""});
        let wire = |a: &str, b: &str| json!({"a":a,"b":b});
        let reply = |parts: Value, connect: Value| {
            json!({"summary":"x","sketch":"","parts":parts,"remove":[],
            "disconnect":[],"connect":connect})
        };
        let parts = json!([part("RLY1", "Relay", 0), part("R1", "Resistor", 200), part("R2", "Resistor", 400)]);
        let connect = json!([
            wire("5V", "Relay.VCC"),
            wire("Uno.GND", "rly1.GND"),
            wire("relay.IN", "D7"),
            wire("R1.1", "UNO.A0")
        ]);
        let added = propose(&blank(), &reply(parts.clone(), connect)).unwrap();
        let graph = &added["design"]["graph"];
        assert_eq!(
            graph["wires"],
            json!([["R1.1", "uno.A0"], ["RLY1.GND", "uno.GND"], ["RLY1.IN", "uno.D7"], ["RLY1.VCC", "uno.5V"]])
        );
        let mut less = reply(json!([]), json!([]));
        less["disconnect"] = json!([wire("D7", "Relay.IN")]);
        assert_eq!(propose(graph, &less).unwrap()["design"]["graph"]["wires"].as_array().unwrap().len(), 3);
        for (a, b, says) in [
            ("Resistor.1", "uno.D2", "part Resistor is not in the design"),
            ("R1.A", "uno.D2", "R1 has the pins 1, 2"),
            ("R1", "uno.D2", "R1 needs a pin"),
            ("D77", "R1.1", "D77 is not available"),
        ] {
            let error = propose(&blank(), &reply(parts.clone(), json!([wire(a, b)]))).unwrap_err().to_string();
            assert!(error.contains(says), "{a}: {error}");
        }
    }

    #[test]
    fn printed_names_of_pins_work_in_replies() {
        let mut graph = blank();
        graph["parts"]["uno"] = json!("ESP d1-mini");
        let mut delta = change();
        delta["connect"][0]["a"] = json!("uno.D1");
        let added = propose(&graph, &delta).unwrap();
        let graph = &added["design"]["graph"];
        assert!(graph["wires"].as_array().unwrap().contains(&json!(["r.1", "uno.GPIO5"])));
        assert!(added["changes"].as_str().unwrap().contains("+ r.1 ↔ uno.D1 (GPIO5)"));
        let moved = json!({"summary":"Use D2","sketch":"","parts":[],"remove":[],
            "disconnect":[{"a":"uno.D1","b":"r.1"}],"connect":[{"a":"uno.GPIO4","b":"r.1"}]});
        let moved = propose(graph, &moved).unwrap();
        assert!(moved["design"]["graph"]["wires"].as_array().unwrap().contains(&json!(["r.1", "uno.GPIO4"])));

        let scope = json!({"free":false,"graph":graph,"files":{},"actions":["none"],"calculate":true});
        let ask = |states: Value| {
            let reply = json!({"summary":"What if","files":[],"action":"none","contact":0,"parts":[],"remove":[],
                "disconnect":[],"connect":[],"calculate":[{"states":states}]});
            project(&serde_json::to_vec(&(&scope, reply)).unwrap())
        };
        let low = json!({"id":"uno.D1","state":"low"});
        assert_eq!(ask(json!([low])).unwrap()["calculate"], json!([{"uno.GPIO5":"low"}]));
        let twice = ask(json!([low, {"id":"uno.GPIO5","state":"high"}])).unwrap_err().to_string();
        assert!(twice.contains("two states"), "{twice}");
    }

    #[test]
    fn start_states_are_proposed_kept_and_removed() {
        let part = |id: &str, kind: &str, start: &str| json!({"id":id,"kind":kind,"value":"","start":start,"x":300,"y":60,"rotation":0});
        let reply = |parts: Value, remove: Value| json!({"summary":"Set states","sketch":"","parts":parts,"remove":remove,"connect":[],"disconnect":[]});
        let parts = json!([part("s", "Switch", "on"), part("t", "Thermistor", "30 -10 60")]);
        let added = propose(&blank(), &reply(parts, json!([]))).unwrap();
        let graph = &added["design"]["graph"];
        assert_eq!(graph["controls"], json!({"s":{"on":true},"t":{"level":{"start":30,"min":-10,"max":60}}}));
        let changes = added["changes"].as_str().unwrap();
        assert!(changes.contains("starts on") && changes.contains("starts at 30 °C, -10 to 60 °C"), "{changes}");
        // An empty start keeps the state. A bare number keeps the full range.
        let mut moved = part("s", "Switch", "");
        moved["x"] = json!(500);
        let parts = json!([moved, part("t", "Thermistor", "40")]);
        let kept = propose(graph, &reply(parts, json!([]))).unwrap();
        assert_eq!(
            kept["design"]["graph"]["controls"],
            json!({"s":{"on":true},"t":{"level":{"start":40,"min":-40,"max":125}}})
        );
        let removed = propose(graph, &reply(json!([]), json!(["s"]))).unwrap();
        assert!(removed["design"]["graph"]["controls"]["s"].is_null());
        for (kind, start) in [
            ("Switch", "30"),
            ("Switch", "ON"),
            ("Thermistor", "on"),
            ("Thermistor", "20 30 40"),
            ("Thermistor", "20 -50 40"),
            ("Thermistor", "20 10"),
            ("Thermistor", "20.5"),
            ("Resistor", "on"),
        ] {
            assert!(
                propose(&blank(), &reply(json!([part("p", kind, start)]), json!([]))).is_err(),
                "{kind} {start}"
            );
        }
    }

    #[test]
    fn reject_out_of_scope_or_invalid_batches() {
        let graph = blank();
        for (key, value) in [
            ("path", json!("sketch.ino")),
            ("remove", json!(["uno"])),
            ("remove", json!(["missing"])),
            ("disconnect", json!([{"a":"uno.D4","b":"r.2"}])),
            ("connect", json!([{"a":"uno.D20","b":"r.2"}])),
            ("connect", json!([{"a":"r.2","b":"r.2"}])),
            ("connect", json!([{"a":"r.1","b":"r.2"},{"a":"r.2","b":"r.1"}])),
            ("connect", json!(vec![json!({"a":"r.1","b":"r.2"}); 257])),
        ] {
            let mut delta = change();
            delta[key] = value;
            assert!(propose(&graph, &delta).is_err(), "{key}");
        }
        for (key, value) in [
            ("id", json!("uno")),
            ("id", json!("lamp")),
            ("id", json!("../evil")),
            ("value", json!("0")),
            ("value", json!("1000000001")),
            ("value", json!("blue")),
            ("x", json!(4097)),
            ("rotation", json!(45)),
            ("kind", json!("Unknown")),
            ("command", json!("run")),
        ] {
            let mut delta = change();
            delta["parts"][0][key] = value;
            assert!(propose(&graph, &delta).is_err(), "{key}");
        }
        let kit: Value = serde_json::from_str(crate::circuit::KIT).unwrap();
        assert!(propose(&kit, &change()).is_err());
        assert!(super::propose(br#"[false,{},{"summary":"x","summary":"x","sketch":"","parts":[],"remove":[],"connect":[],"disconnect":[]}]"#).is_err());
    }
}
