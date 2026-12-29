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
mod tests;
