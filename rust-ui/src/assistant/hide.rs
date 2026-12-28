//! Hides passwords and keys from assistants. What looks like one becomes `***1***`, and the reply gets
//! the real value back. The numbers stay the same while SiFlux runs, because external apps and
//! Antigravity's own conversation answer much later.
use crate::Result;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use zeroize::Zeroizing;

/// Tells assistants what the stars are.
pub const GUIDANCE: &str = "SiFlux hides passwords and keys. Each one is a number between stars, such as ***1***. \
    Copy it exactly wherever the value belongs, also in edits and files that you return. SiFlux puts the real value back. \
    Never ask for it, and never write plain stars instead.";
/// What people see where an assistant mentions a hidden value.
const STARS: &str = "********";
/// WiFi passwords have at least 8 characters.
const SHORTEST: usize = 8;
/// A shorter piece of a value at the edge of what a sketch printed says nothing.
const PIECE: usize = 4;

/// How keys of well-known services start, and how much has to follow at least.
const KEYS: &[(&str, usize)] = &[
    ("sk-ant-", 20),
    ("sk-or-", 20),
    ("sk-proj-", 20),
    ("sk-svcacct-", 20),
    ("sk-admin-", 20),
    ("sk-", 40),
    ("AIza", 30),
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 30),
    ("glpat-", 20),
    ("hf_", 30),
    ("AKIA", 16),
    ("xoxb-", 20),
    ("xoxp-", 20),
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Password,
    ApiKey,
    PrivateKey,
    Secret,
    /// Text of the user that already looks like a hidden value.
    Stars,
}

/// Every value that was hidden since SiFlux started. A value's number is its place, counted from 1.
#[derive(Default)]
pub struct Hidden(Vec<(Zeroizing<String>, Kind)>);

/// Hides the values in one request.
pub struct Cover<'a> {
    hidden: &'a mut Hidden,
    /// The API keys that SiFlux uses itself.
    own: Vec<&'a str>,
    /// The user wants to send everything as it is.
    open: bool,
    /// The text is what a program printed, so a known value is there for no other reason.
    printed: bool,
    /// Which values are hidden, and where.
    found: BTreeSet<usize>,
    places: Vec<String>,
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether nothing right before or after this belongs to the same word.
fn alone(text: &str, range: &Range<usize>) -> bool {
    let bytes = text.as_bytes();
    !range.start.checked_sub(1).is_some_and(|at| word(bytes[at]))
        && !bytes.get(range.end).is_some_and(|c| word(*c))
}

/// How many bytes from here belong to a key.
fn run(text: &str, more: &[u8]) -> usize {
    text.bytes().take_while(|c| c.is_ascii_alphanumeric() || more.contains(c)).count()
}

/// How many different bytes a text has.
fn distinct(text: &str) -> usize {
    let mut seen = [false; 256];
    let mut count = 0;
    for byte in text.bytes() {
        count += usize::from(!std::mem::replace(&mut seen[usize::from(byte)], true));
    }
    count
}

/// Whether a text is as mixed as a real key. `xxxxxxxx` and words are not.
fn mixed(text: &str) -> bool {
    text.bytes().any(|c| c.is_ascii_digit()) && distinct(text) >= 8
}

/// Keys that their first characters give away, and those after `Bearer`.
fn shaped(text: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    for (start, length) in KEYS {
        // What was read once is not read again, or long text without an end would take minutes.
        let mut done = 0;
        for (at, _) in text.match_indices(start) {
            if at < done {
                continue;
            }
            let rest = &text[at + start.len()..];
            let size = run(rest, b"-_");
            let fresh = !at.checked_sub(1).is_some_and(|at| word(text.as_bytes()[at]));
            if !fresh {
                continue;
            }
            done = at + start.len() + size;
            if size >= *length && mixed(&rest[..size]) {
                out.push(at..done);
            }
        }
    }
    let lower = text.to_ascii_lowercase();
    for (at, start) in lower.match_indices("bearer ") {
        let at = at + start.len();
        let size = run(&text[at..], b"-_.~+/=");
        if size >= 20 && mixed(&text[at..at + size]) {
            out.push(at..at + size);
        }
    }
    out
}

/// Whether a message has a key of a well-known service.
pub fn has_key(text: &str) -> bool {
    !shaped(text).is_empty()
}

/// The text up to so many bytes from here, or a little less.
fn window(text: &str, size: usize) -> &str {
    let mut end = size.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// What is between the first and the last line of private keys.
fn private(text: &str) -> Vec<Range<usize>> {
    /// The largest usual keys have 16384 bits, which take less than this.
    const LONGEST: usize = 20_000;
    let mut out: Vec<Range<usize>> = vec![];
    for (at, end) in text.match_indices("PRIVATE KEY-----") {
        // The kind of a key is a short word before this.
        let mut line = at.saturating_sub(40);
        while !text.is_char_boundary(line) {
            line += 1;
        }
        let start = at + end.len();
        if !text[line..at].contains("-----BEGIN ") || out.last().is_some_and(|last| start < last.end) {
            continue;
        }
        let rest = window(&text[start..], LONGEST);
        // The next key is no part of this one. That also keeps many of them from being read again and again.
        let rest = &rest[..rest.find("-----BEGIN ").unwrap_or(rest.len())];
        let stop = rest.find("-----END ").unwrap_or_else(|| {
            // Someone copied only the first part. The lines of a key have nothing but its characters.
            let mut stop = 0;
            for line in rest.split_inclusive('\n') {
                let line_text = line.trim().trim_matches(['"', '\\']).trim_end_matches("\\n");
                if run(line_text, b"+/=") != line_text.len() {
                    break;
                }
                stop += line.len();
            }
            stop
        });
        // Code that looks for the first line of a key has no such line.
        if rest[..stop]
            .split(|c: char| !c.is_ascii_alphanumeric() && !"+/=".contains(c))
            .any(|part| part.len() >= 40)
        {
            out.push(start..start + stop);
        }
    }
    out
}

/// A text between quotes.
struct Quoted {
    /// Where the quote is, or what belongs to it before that.
    open: usize,
    value: Range<usize>,
}

/// The texts between quotes. Those of raw strings such as `R"(…)"` are looked through as well.
fn quoted(text: &str) -> Vec<Quoted> {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut raw_end = None;
    let mut raw = true;
    let mut at = 0;
    while at < bytes.len() {
        if raw_end.as_ref().is_some_and(|end: &Range<usize>| at >= end.start) {
            at = raw_end.take().map_or(at, |end| end.end.max(at));
            continue;
        }
        let quote = bytes[at];
        let open = at;
        at += 1;
        if quote == b'\\' {
            at += 1;
            continue;
        }
        let before = open.checked_sub(1).map(|at| bytes[at]);
        // The apostrophe in a word such as don't opens nothing.
        if quote != b'"' && (quote != b'\'' || before.is_some_and(word)) {
            continue;
        }
        if quote == b'"' && before == Some(b'R') && raw && raw_end.is_none() {
            let name = bytes[at..].iter().take(17).position(|c| *c == b'(');
            if let Some(size) = name.filter(|size| text.is_char_boundary(at + size)) {
                let start = at + size + 1;
                let end = format!("){}\"", &text[at..at + size]);
                match text[start..].find(&end) {
                    Some(found) => {
                        let value = start..start + found;
                        raw_end = Some(value.end..value.end + end.len());
                        out.push(Quoted { open: open - 1, value });
                        at = start;
                        continue;
                    }
                    // No later one ends either.
                    None => raw = false,
                }
            }
        }
        let limit = raw_end.as_ref().map_or(bytes.len(), |end| end.start);
        let mut end = at;
        while end < limit && bytes[end] != quote && bytes[end] != b'\n' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        if end < limit && bytes[end] == quote {
            out.push(Quoted { open, value: at..end });
            at = end + 1;
        }
    }
    // Text in text, such as JSON in a string.
    let marks: Vec<_> = text.match_indices("\\\"").map(|(at, _)| at).collect();
    let mut index = 0;
    while let [open, close, ..] = marks[index..] {
        let value = open + 2..close;
        // What leaves the string in between is code.
        if text[value.clone()].contains(['"', '\n']) {
            index += 1;
        } else {
            out.push(Quoted { open, value });
            index += 2;
        }
    }
    out
}

/// The words of a name: `WIFI_PASS2` and `wifiPass` have `wifi` and `pass`.
fn words(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut small = false;
    for c in name.chars() {
        if !c.is_ascii_alphabetic() || c.is_ascii_uppercase() && small {
            out.push(String::new());
        }
        small = c.is_ascii_lowercase();
        if c.is_ascii_alphabetic() {
            out.last_mut().unwrap().push(c.to_ascii_lowercase());
        }
    }
    out.retain(|word| !word.is_empty());
    out
}

/// What a variable, field or function with this name holds, if that is secret.
fn named(name: &str) -> Option<Kind> {
    // Texts about a password, such as `passwordPrompt`.
    const ABOUT: &[&str] = &[
        "url",
        "uri",
        "prompt",
        "label",
        "text",
        "title",
        "message",
        "msg",
        "field",
        "topic",
        "path",
        "file",
        "endpoint",
        "page",
        "error",
        "hint",
        "name",
        "type",
        "header",
        "low",
        "high",
        "band",
        "wrong",
        "invalid",
        "incorrect",
        "bad",
        "forgot",
    ];
    let words = words(name);
    if words.iter().any(|word| ABOUT.contains(&word.as_str())) {
        return None;
    }
    let whole = words.concat();
    let has = |parts: &[&str]| parts.iter().any(|part| whole.contains(part));
    let short = words.last().is_some_and(|last| ["pass", "pwd", "psk", "pw"].contains(&last.as_str()));
    if short || whole.ends_with("wifipass") || has(&["password", "passwd", "passphrase", "passcode", "passwort"]) {
        Some(Kind::Password)
    } else if has(&["apikey", "accesskey", "authkey", "secretkey"]) {
        Some(Kind::ApiKey)
    } else {
        has(&["secret", "token"]).then_some(Kind::Secret)
    }
}

/// The text without a comment at its end.
fn without_comment(text: &str) -> &str {
    let short = text.trim_end();
    if let Some(inside) = short.strip_suffix("*/") {
        return inside.rfind("/*").map_or("", |at| &inside[..at]);
    }
    let line = short.rfind('\n').map_or(0, |at| at + 1);
    match short[line..].find("//") {
        // The text that follows is in the comment itself if there is no line break.
        Some(at) if text[short.len()..].contains('\n') => &short[..line + at],
        _ => short,
    }
}

/// The name that a quoted text belongs to, as in `pass[] = "`, `"pass": "`, `doc["pass"] = "` or `setPass("`,
/// and whether it is a call.
fn name_before(text: &str) -> (&str, bool) {
    // These functions take the name as the argument before.
    const COPIES: &[&str] = &["strcpy(", "strncpy(", "strlcpy(", "strcpy_P(", "putString("];
    let mut text = without_comment(text).trim_end();
    if let Some(arguments) = text.strip_suffix(',') {
        let Some(name) = COPIES.iter().find_map(|call| Some(&arguments[arguments.rfind(call)? + call.len()..]))
        else {
            return ("", false);
        };
        let name = name.trim().trim_matches('"');
        return (if name.bytes().all(|c| word(c) || c == b'-') { name } else { "" }, false);
    }
    let mut call = false;
    loop {
        let wrappers = ["String(", "PSTR(", "F("];
        let Some(rest) = wrappers.iter().find_map(|wrapper| text.strip_suffix(wrapper)) else { break };
        text = rest.trim_end();
    }
    if let Some(rest) = text.strip_suffix(['(', '{']) {
        call = text.ends_with('(');
        text = rest.trim_end();
    }
    let assigned = text.trim_end_matches(['=', ':', '!']);
    call &= assigned.len() == text.len();
    text = without_comment(assigned).trim_end();
    for attribute in ["PROGMEM", "ICACHE_RODATA_ATTR", "DRAM_ATTR"] {
        text = text.strip_suffix(attribute).unwrap_or(text).trim_end();
    }
    if let Some(inside) = text.strip_suffix(']') {
        let Some((before, index)) = inside.rsplit_once('[') else { return ("", false) };
        text = if index.trim().ends_with(['"', '\'']) { index.trim() } else { before.trim_end() };
    }
    text = text.strip_suffix(['"', '\'']).unwrap_or(text);
    text = text.strip_suffix('\\').unwrap_or(text);
    let start = text.bytes().rposition(|c| !word(c) && c != b'-').map_or(0, |at| at + 1);
    (&text[start..], call)
}

/// Whether a quoted text is the password in a call such as `WiFi.begin("name", "`.
fn joins_wifi(text: &str) -> bool {
    if !text.trim_end().ends_with(',') {
        return false;
    }
    let starts = ["WiFi.begin(", "WiFi.softAP(", ".addAP("];
    let Some(arguments) = starts.iter().filter_map(|start| Some(text.rfind(start)? + start.len())).max() else {
        return false;
    };
    let arguments = &text[arguments..];
    let outside: String = arguments.split('"').step_by(2).collect();
    outside.matches(',').count() == 1 && !outside.contains([')', ';'])
}

/// Whether a value only shows where the real one belongs, such as `your_password` or `xxxxxxxx`.
fn example(value: &str) -> bool {
    const WORDS: &str = "placeholder password passwort network replace example passwd change secret insert \
        router enter token actual real goes ssid wifi your here pass this with fill some key api the put add set use own my me in to";
    if value.contains("***") || distinct(value) <= 2 {
        return true;
    }
    let mut rest = value.to_lowercase();
    rest.retain(char::is_alphanumeric);
    for word in WORDS.split(' ') {
        if rest.contains(word) {
            rest = rest.replace(word, " ");
            if rest.trim().is_empty() {
                return true;
            }
        }
    }
    rest.trim().is_empty()
}

/// Passwords and other secrets in quotes, known by the name before them.
fn assigned(text: &str) -> Vec<(Range<usize>, Kind)> {
    let mut out = vec![];
    for Quoted { open, value: range } in quoted(text) {
        let value = &text[range.clone()];
        if value.chars().count() < SHORTEST {
            continue;
        }
        let mut near = open.saturating_sub(300);
        while !text.is_char_boundary(near) {
            near += 1;
        }
        let before = &text[near..open];
        let (name, call) = name_before(before);
        let kind = if joins_wifi(before) { Some(Kind::Password) } else { named(name) };
        let Some(kind) = kind else { continue };
        // A password can be a sentence, but functions such as pass("…") also take texts.
        // Few texts get here, so the slow look at their words comes last.
        if call && value.contains(char::is_whitespace) || example(value) {
            continue;
        }
        // A key is no sentence, and other words are no key either.
        let plain = value.contains(char::is_whitespace)
            || value.contains("://")
            || value.len() < 16 && !value.bytes().any(|c| c.is_ascii_digit());
        if kind == Kind::Password || !plain {
            out.push((range, kind));
        }
    }
    out
}

/// Numbers between stars.
fn stars(text: &str) -> Vec<(Range<usize>, Option<usize>)> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(found) = text[at..].find("***") {
        let start = at + found;
        let digits = text[start + 3..].bytes().take_while(u8::is_ascii_digit).count();
        let end = start + 3 + digits;
        if digits > 0 && text[end..].starts_with("***") {
            out.push((start..end + 3, text[start + 3..end].parse().ok()));
            at = end + 3;
        } else {
            at = start + 1;
        }
    }
    out
}

/// How often a text has stars other than the frame of a comment, which has a slash beside them.
fn starred(text: &str) -> usize {
    let bytes = text.as_bytes();
    let (mut count, mut at) = (0, 0);
    while let Some(found) = text[at..].find("***") {
        let start = at + found;
        at = start + bytes[start..].iter().take_while(|c| **c == b'*').count();
        let slash = start > 0 && bytes[start - 1] == b'/' || bytes.get(at) == Some(&b'/');
        count += usize::from(!slash);
    }
    count
}

impl Hidden {
    pub fn cover<'a>(&'a mut self, own: Vec<&'a str>, open: bool) -> Cover<'a> {
        Cover { hidden: self, own, open, printed: false, found: BTreeSet::new(), places: vec![] }
    }

    fn number(&mut self, value: &str, kind: Kind) -> usize {
        let known = self.0.iter().position(|(known, _)| known.as_str() == value);
        known.unwrap_or_else(|| {
            self.0.push((Zeroizing::new(value.into()), kind));
            self.0.len() - 1
        }) + 1
    }

    fn value(&self, number: Option<usize>) -> Option<&str> {
        Some(self.0.get(number?.checked_sub(1)?)?.0.as_str())
    }

    fn replace<'a>(&'a self, text: &str, with: impl Fn(&'a str) -> &'a str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        for (range, number) in stars(text) {
            let Some(value) = self.value(number) else { continue };
            out += &text[done..range.start];
            out += with(value);
            done = range.end;
        }
        out + &text[done..]
    }

    /// Puts the real values back into the files of a reply. What people read keeps stars, so that chats
    /// never have more secrets than the user wrote. `files` are those of the project.
    pub fn restore(&self, reply: &str, files: &BTreeMap<String, String>) -> Result<String> {
        if self.0.is_empty() || !reply.contains("***") {
            return Ok(reply.into());
        }
        // The check of the reply explains what is wrong with it.
        let Ok(Value::Object(mut fields)) = serde_json::from_str(reply) else { return Ok(reply.into()) };
        let mut after = files.clone();
        for (field, value) in &mut fields {
            match field.as_str() {
                "summary" | "commands" => self.star(value),
                "files" => {
                    for file in value.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
                        let name = file.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
                        if stars(&name).iter().any(|(_, number)| self.value(*number).is_some()) {
                            return Err(
                                "The reply uses a hidden password or key outside of a file. Nothing applied. Send again."
                                    .into(),
                            );
                        }
                        let Some(Value::String(text)) = file.get_mut("text") else { continue };
                        *text = self.replace(text, |value| value);
                        after.insert(name, text.clone());
                    }
                }
                "edits" => {
                    let list = value.as_array_mut().into_iter().flatten();
                    if list.size_hint().0 > embedded_lab::desktop::MAX_EDITS {
                        return Err(format!(
                            "Cannot apply more than {} targeted edits in one reply.",
                            embedded_lab::desktop::MAX_EDITS
                        )
                        .into());
                    }
                    for edit in list.filter_map(Value::as_object_mut) {
                        let name = edit.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
                        if stars(&name).iter().any(|(_, number)| self.value(*number).is_some()) {
                            return Err(
                                "The reply uses a hidden password or key outside of a file. Nothing applied. Send again."
                                    .into(),
                            );
                        }
                        if !edit.get("old").is_some_and(Value::is_string)
                            || !edit.get("new").is_some_and(Value::is_string)
                        {
                            continue;
                        }
                        let old = {
                            let Value::String(text) = edit.get_mut("old").unwrap() else { unreachable!() };
                            *text = self.replace(text, |value| value);
                            text.clone()
                        };
                        let new = {
                            let Value::String(text) = edit.get_mut("new").unwrap() else { unreachable!() };
                            *text = self.replace(text, |value| value);
                            text.clone()
                        };
                        if let Some(current) = after.get_mut(&name)
                            && let Ok(patched) = embedded_lab::desktop::apply_patch(&name, current, &old, &new)
                        {
                            *current = patched;
                        }
                    }
                }
                // SiFlux would show these in errors and drawings.
                _ if stars(&value.to_string()).iter().any(|(_, number)| self.value(*number).is_some()) => {
                    return Err(
                        "The reply uses a hidden password or key outside of a file. Nothing applied. Send again."
                            .into(),
                    );
                }
                _ => {}
            }
        }
        if let Some(name) = self.destroyed(files, &after) {
            return Err(format!(
                "The reply has stars instead of a password or key in {name}. Nothing applied. Send again."
            )
            .into());
        }
        Ok(Value::Object(fields).to_string())
    }

    fn star(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.replace(text, |_| STARS),
            Value::Array(list) => list.iter_mut().for_each(|value| self.star(value)),
            Value::Object(fields) => fields.values_mut().for_each(|value| self.star(value)),
            _ => {}
        }
    }

    /// The first file with new stars that stand for a value: with a number that nothing has, or while a
    /// value is there less often than before.
    fn destroyed<'a>(
        &self,
        before: &BTreeMap<String, String>,
        after: &'a BTreeMap<String, String>,
    ) -> Option<&'a str> {
        let count = |files: &BTreeMap<String, String>, value: &str| -> usize {
            files.values().map(|text| text.matches(value).count()).sum()
        };
        let mut values = self.0.iter().filter(|(_, kind)| *kind != Kind::Stars);
        let lost = values.any(|(value, _)| count(after, value) < count(before, value));
        let known: BTreeSet<_> = before.values().flat_map(|text| stars(text)).map(|(_, number)| number).collect();
        let empty = String::new();
        let mut changed = after.iter().filter(|(name, text)| before.get(*name) != Some(*text));
        let found = changed.find(|(name, text)| {
            let old = before.get(*name).unwrap_or(&empty);
            stars(text).iter().any(|(_, number)| !known.contains(number)) || lost && starred(text) > starred(old)
        });
        found.map(|(name, _)| name.as_str())
    }
}

impl Cover<'_> {
    /// What to hide in a text, from its start to its end.
    fn find(&self, text: &str) -> Vec<(Range<usize>, Kind)> {
        // The user's own stars must not get a value that was hidden before.
        let known = |number: Option<usize>| !self.open || self.hidden.value(number).is_some();
        let stars = stars(text).into_iter().filter(|(_, number)| known(*number));
        let stars = stars.map(|(range, _)| (range, Kind::Stars));
        if self.open {
            return stars.collect();
        }
        let mut found: Vec<_> = private(text).into_iter().map(|range| (range, Kind::PrivateKey)).collect();
        found.extend(shaped(text).into_iter().map(|range| (range, Kind::ApiKey)));
        for key in &self.own {
            found.extend(text.match_indices(key).map(|(at, _)| (at..at + key.len(), Kind::ApiKey)));
        }
        found.extend(assigned(text));
        found.extend(stars);
        // A password also counts where nothing names it, for example in a question about it. A word
        // could be there for another reason.
        for (value, kind) in self.values_to_hide() {
            if self.printed || value.bytes().any(|c| !c.is_ascii_alphabetic() && c != b'_') {
                let places = text.match_indices(value).map(|(at, _)| at..at + value.len());
                let counts = |range: &Range<usize>| self.printed || alone(text, range);
                found.extend(places.filter(counts).map(|range| (range, kind)));
            }
        }
        found.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
        let mut end = 0;
        found.retain(|(range, _)| {
            range.start >= end && {
                end = range.end;
                true
            }
        });
        found
    }

    fn values_to_hide(&self) -> impl Iterator<Item = (&str, Kind)> {
        let values = self.hidden.0.iter().filter(|(_, kind)| *kind != Kind::Stars);
        values.map(|(value, kind)| (value.as_str(), *kind))
    }

    /// Covers every text of what a build or a sketch printed.
    pub fn printed(&mut self, place: &str, value: &mut Value) {
        self.printed = true;
        self.values(place, value);
        self.printed = false;
    }

    /// Takes away pieces of values at both ends of a text, which can start and end in the middle of one.
    pub fn trim(&self, text: &mut String) {
        if self.open {
            return;
        }
        let longest = |fits: &dyn Fn(&str, usize) -> bool| {
            let values = self.values_to_hide();
            values.filter_map(|(v, _)| (PIECE..v.len()).rev().find(|size| fits(v, *size))).max()
        };
        let end = longest(&|v, size| v.get(..size).is_some_and(|piece| text.ends_with(piece)));
        if let Some(size) = end {
            text.replace_range(text.len() - size.., "…");
        }
        let start = longest(&|v, size| v.get(v.len() - size..).is_some_and(|piece| text.starts_with(piece)));
        if let Some(size) = start {
            text.replace_range(..size, "…");
        }
    }

    /// Gets to know the values of a text before others are covered that have them, too.
    pub fn learn(&mut self, text: &str) {
        for (range, kind) in self.find(text) {
            self.hidden.number(&text[range], kind);
        }
    }

    /// The text with a number between stars instead of each value.
    pub fn text(&mut self, place: &str, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        for (range, kind) in self.find(text) {
            let number = self.hidden.number(&text[range.clone()], kind);
            out += &text[done..range.start];
            out += &format!("***{number}***");
            done = range.end;
            if kind != Kind::Stars {
                self.found.insert(number);
                if !self.places.iter().any(|known| known == place) {
                    self.places.push(place.into());
                }
            }
        }
        out + &text[done..]
    }

    /// Covers all texts of the project data that assistants get.
    pub fn project(&mut self, data: &mut Value) {
        let project = &mut data["project"];
        for text in project["files"].as_object().into_iter().flatten().filter_map(|(_, text)| text.as_str()) {
            self.learn(text);
        }
        for (name, text) in project["files"].as_object_mut().into_iter().flatten() {
            if let Value::String(text) = text {
                *text = self.text(name, text);
            }
        }
        self.values("the wiring", &mut project["graph"]);
    }

    /// Covers every text in a value.
    pub fn values(&mut self, place: &str, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.text(place, text),
            Value::Array(list) => list.iter_mut().for_each(|value| self.values(place, value)),
            Value::Object(fields) => fields.values_mut().for_each(|value| self.values(place, value)),
            _ => {}
        }
    }

    pub fn any(&self) -> bool {
        !self.found.is_empty()
    }

    /// For the user: what was hidden, and where.
    pub fn note(&self) -> Option<String> {
        let kinds: BTreeSet<_> = self.found.iter().map(|number| self.hidden.0[number - 1].1).collect();
        let name = match (kinds.first()?, kinds.len()) {
            (Kind::Password, 1) => "password",
            (Kind::ApiKey, 1) => "API key",
            (Kind::PrivateKey, 1) => "private key",
            _ => "secret",
        };
        let count = self.found.len();
        let places = match self.places.as_slice() {
            [one] => one.clone(),
            [one, two] => format!("{one} and {two}"),
            [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
            [] => return None,
        };
        Some(format!("Hid {count} {name}{} in {places}", if count == 1 { "" } else { "s" }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn covered(text: &str) -> String {
        Hidden::default().cover(vec![], false).text("your message", text)
    }

    #[test]
    fn harmless_text_stays_as_it_is() {
        for text in [
            "token = 5",
            "int token = 5; password = readPassword();",
            "String token = nextToken(\"a,b\");",
            "const char* password = \"\";",
            "const char* password = \"your_password\";",
            "#define WIFI_PASS \"YOUR-WIFI-PASSWORD-HERE\"",
            "password = \"xxxxxxxxxxxx\"; pass = \"<password>\";",
            "Serial.println(\"Password: \"); Serial.println(\"temperature 25 C\");",
            "String secretMessage = \"Meet me at 10 o'clock\"; token = \"temperature\";",
            "const char* tokenUrl = \"https://example.com/oauth2/token\";",
            "passwordPrompt = \"Type 8 characters or more\";",
            "Look in /home/ada/Arduino/blink, ~/x or C:/Users/ada and /dev/ttyUSB0.",
            "Use task-or-event-driven-code-without-delays-123456, sk-ant-… or AIza keys?",
            "sk-ant-api03-xxxxxxxxxxxxxxxxxxxxxxxx",
            "A file starts with -----BEGIN PRIVATE KEY----- if it has a private key.",
            "WiFi.begin(ssid, password); lcd.begin(\"abcdefgh1\", \"abcdefgh2\");",
            "Don't store the user's password. It's bad.",
            "Bearer tokens are long.",
            "#define PASS \"REPLACE_WITH_YOUR_PASSWORD\"\n#define PASS2 \"PUT_YOUR_PASSWORD_HERE\"",
            "password = \"your password goes here\";",
            "pass(\"Test 1 passed\"); lowPass = \"cutoff 100 Hz\"; wrongPassword(\"Access denied 1\");",
            "if (l == \"-----BEGIN PRIVATE KEY-----\") { readTheWholeKeyFromTheFile(l); } if (l == \"-----END PRIVATE KEY-----\") {}",
            "\"{\\\"password\\\":\\\"\" + pass + \"\\\",\\\"id\\\":1234567890}\"",
            "// password\nString page = \"index-1234.html\";",
        ] {
            assert_eq!(covered(text), text);
        }
    }

    #[test]
    fn realistic_secrets_are_hidden_and_nothing_else() {
        let block = "-----BEGIN RSA PRIVATE KEY-----\\n\" \\\n\"MIIEpAIBAAKCAQEA1c7YqJ1N4nXy0m3Qk8d2Zt5Vv9PzKq6HhLwR\\n\" \\\n\
            \"Zt5Vv9PzKq6HhLwR4eBxTg==\\n\" \\\n\"-----END RSA PRIVATE KEY-----";
        for (text, shown) in [
            ("const char* password = \"sunny-Day42\";", "const char* password = \"***1***\";"),
            ("const char password[] PROGMEM = \"sunny-Day42\";", "const char password[] PROGMEM = \"***1***\";"),
            ("char pass[32] = {\"sunny-Day42\"};", "char pass[32] = {\"***1***\"};"),
            ("password = PSTR(\"sunny-Day42\");", "password = PSTR(\"***1***\");"),
            ("password = String(F(\"sunny-Day42\"));", "password = String(F(\"***1***\"));"),
            ("password = R\"(sunny-Day42)\"; x = \"a\";", "password = R\"(***1***)\"; x = \"a\";"),
            ("password = /* home */ \"sunny-Day42\";", "password = /* home */ \"***1***\";"),
            ("password = // home\n  \"sunny-Day42\";", "password = // home\n  \"***1***\";"),
            ("// password: \"sunny-Day42\"", "// password: \"***1***\""),
            ("\"{\\\"password\\\":\\\"sunny-Day42\\\"}\"", "\"{\\\"password\\\":\\\"***1***\\\"}\""),
            ("j = R\"x({\"password\":\"sunny-Day42\"})x\";", "j = R\"x({\"password\":\"***1***\"})x\";"),
            ("strlcpy(wifi_pass, \"sunny-Day42\", 32);", "strlcpy(wifi_pass, \"***1***\", 32);"),
            ("prefs.putString(\"password\", \"sunny-Day42\");", "prefs.putString(\"password\", \"***1***\");"),
            ("WiFi.begin(\"Home;2\", \"sunny-Day42\");", "WiFi.begin(\"Home;2\", \"***1***\");"),
            ("#define WIFI_PASS \"correct horse battery\"", "#define WIFI_PASS \"***1***\""),
            ("{\"password\": \"sunny-Day42\"}", "{\"password\": \"***1***\"}"),
            ("doc[\"token\"] = \"9f8e7d6c5b4a\";", "doc[\"token\"] = \"***1***\";"),
            ("password =\n  'schöner Tag 1'", "password =\n  '***1***'"),
            ("if (wifiPass == String(\"sunny-Day42\"))", "if (wifiPass == String(\"***1***\"))"),
            ("WiFi.begin(\"Home, 2nd floor\", \"sunny-Day42\");", "WiFi.begin(\"Home, 2nd floor\", \"***1***\");"),
            ("Is sk-ant-api03-Ab3-dE_fGh1jKlMn0pQ ok?", "Is ***1*** ok?"),
            ("sk-or-v1-0123456789abcdef0123456789abcdef", "***1***"),
            ("(AIzaSyA1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6)", "(***1***)"),
            ("Authorization: Bearer eyJhbGciOi.JIUzI1NiIs/InR5", "Authorization: Bearer ***1***"),
            (block, "-----BEGIN RSA PRIVATE KEY-----***1***-----END RSA PRIVATE KEY-----"),
        ] {
            assert_eq!(covered(text), shown);
        }
        let cut =
            "-----BEGIN PRIVATE KEY-----\nMIIEpAIBAAKCAQEA1c7YqJ1N4nXy0m3Qk8d2Zt5Vv9PzKq6HhLwR\nWhat is this?";
        assert_eq!(covered(cut), "-----BEGIN PRIVATE KEY-----***1***What is this?");
        // A cut key does not take the text up to the end of the next one.
        let both = covered(&format!("{cut}\n{cut}\n-----END PRIVATE KEY-----"));
        assert!(both.starts_with("-----BEGIN PRIVATE KEY-----***1***What is this?\n-----BEGIN"), "{both}");
        assert!(!both.contains("MIIE"), "{both}");
    }

    #[test]
    fn a_value_has_one_number_everywhere() {
        let mut hidden = Hidden::default();
        let mut data = json!({"project":{"files":{
            "a.ino":"join(\"sunny-Day42\"); // sunny-Day42x\n","b.h":"#define PASS \"sunny-Day42\"\r\n",
            "c.h":"String password = \"mountain\"; int mountain = 1;"},"graph":null}});
        let mut cover = hidden.cover(vec!["any-key-of-ours"], false);
        cover.project(&mut data);
        assert_eq!(data["project"]["files"]["a.ino"], "join(\"***1***\"); // sunny-Day42x\n");
        assert_eq!(data["project"]["files"]["b.h"], "#define PASS \"***1***\"\r\n");
        assert_eq!(data["project"]["files"]["c.h"], "String password = \"***2***\"; int mountain = 1;");
        assert_eq!(cover.text("your message", "Is sunny-Day42 good?"), "Is ***1*** good?");
        assert_eq!(cover.note().unwrap(), "Hid 2 passwords in a.ino, b.h and 2 more");
        assert_eq!(cover.text("your message", "<any-key-of-ours>"), "<***3***>");
        assert_eq!(cover.note().unwrap(), "Hid 3 secrets in a.ino, b.h and 2 more");
        // Later requests keep the numbers.
        let mut cover = hidden.cover(vec![], false);
        assert_eq!(cover.text("x.h", "PASS \"mountain\""), "PASS \"***2***\"");
        assert_eq!(cover.note().unwrap(), "Hid 1 password in x.h");
        assert_eq!(hidden.cover(vec![], false).note(), None);
    }

    #[test]
    fn replies_get_the_values_back() {
        let mut hidden = Hidden::default();
        // The user's own stars are no hidden value.
        let old = "// ***1***\nString password = \"sunny\\\"-Day42\";\n";
        let sent = hidden.cover(vec![], false).text("a.ino", old);
        assert_eq!(sent, "// ***1***\nString password = \"***2***\";\n");
        let files = BTreeMap::from([("a.ino".to_owned(), old.to_owned())]);
        let reply = |text: &str| {
            json!({"summary":"Kept ***2***.","files":[{"name":"a.ino","text":text}],
                "commands":[{"command":"x ***2***","purpose":"y"}]})
            .to_string()
        };
        let back: Value = serde_json::from_str(&hidden.restore(&reply(&sent), &files).unwrap()).unwrap();
        assert_eq!(back["files"][0]["text"], old);
        assert_eq!(
            (&back["summary"], &back["commands"][0]["command"]),
            (&json!("Kept ********."), &json!("x ********"))
        );
        // Stars must not replace a password. Taking it out is fine.
        for stars in ["***", "********", "***7***"] {
            let error = hidden.restore(&reply(&sent.replace("***2***", stars)), &files).unwrap_err().to_string();
            assert!(error.contains("a.ino") && error.contains("Nothing applied"), "{error}");
        }
        let without = hidden.restore(&reply("// ***1***\n/****/\n"), &files).unwrap();
        assert!(without.contains("// ***1***\\n/****/"), "{without}");
        // Also inside of longer texts, for one of two, or in another file.
        let two = "a = \"Bearer sunny1-Day42abcdefgh\";\nPASS \"sunny-Day42\"\nPASS2 \"sunny-Day42\"\n";
        let sent = hidden.cover(vec![], false).text("a.ino", two);
        let files = BTreeMap::from([("a.ino".to_owned(), two.to_owned()), ("b.h".into(), String::new())]);
        assert!(hidden.restore(&reply(&sent), &files).is_ok());
        for wrong in [sent.replacen("***3***", "***", 1), sent.replacen("***4***", "********", 1)] {
            assert_ne!(wrong, sent);
            assert!(hidden.restore(&reply(&wrong), &files).is_err(), "{wrong}");
        }
        let moved = json!({"files":[{"name":"a.ino","text":""},{"name":"b.h","text":"PASS \"********\""}]});
        assert!(hidden.restore(&moved.to_string(), &files).unwrap_err().to_string().contains("b.h"));
        let moved = json!({"files":[{"name":"a.ino","text":""},{"name":"b.h","text":"PASS \"***4***\""}]});
        assert!(hidden.restore(&moved.to_string(), &files).unwrap().contains("sunny-Day42"));
        // Values only go into files.
        let wired = json!({"connect":[{"a":"***4***","b":"uno.D2"}]}).to_string();
        assert!(!hidden.restore(&wired, &files).unwrap_err().to_string().contains("sunny"));
        // Turned off, the user's own stars still get no value of before.
        let own = "// ***4*** and ***99***";
        let sent = hidden.cover(vec![], true).text("a.ino", own);
        let files = BTreeMap::from([("a.ino".to_owned(), own.to_owned())]);
        assert!(hidden.restore(&reply(&sent), &files).unwrap().contains(own));
        for untouched in ["not json ***1***", "{\"files\":[]}"] {
            assert_eq!(hidden.restore(untouched, &files).unwrap(), untouched);
        }
    }

    #[test]
    fn targeted_edits_restore_secrets_and_reject_destroyed_stars() {
        let mut hidden = Hidden::default();
        let old = "String password = \"sunny-Day42\";\nvoid setup() { delay(100); }\n";
        let sent = hidden.cover(vec![], false).text("a.ino", old);
        assert_eq!(sent, "String password = \"***1***\";\nvoid setup() { delay(100); }\n");
        let files = BTreeMap::from([("a.ino".to_owned(), old.to_owned())]);

        // Editing around the secret preserves it and restores both old and new.
        let edit_reply = json!({
            "summary": "Kept ***1*** and sped up blink.",
            "files": [],
            "edits": [{"name": "a.ino", "old": "String password = \"***1***\";\nvoid setup() { delay(100); }", "new": "String password = \"***1***\";\nvoid setup() { delay(50); }"}]
        });
        let restored: Value =
            serde_json::from_str(&hidden.restore(&edit_reply.to_string(), &files).unwrap()).unwrap();
        assert_eq!(restored["summary"], "Kept ******** and sped up blink.");
        assert_eq!(
            restored["edits"][0]["old"],
            "String password = \"sunny-Day42\";\nvoid setup() { delay(100); }"
        );
        assert_eq!(restored["edits"][0]["new"], "String password = \"sunny-Day42\";\nvoid setup() { delay(50); }");

        // Replacing the secret with plain stars or bogus numbered stars is refused.
        for bad in ["***", "********", "***9***"] {
            let reply = json!({
                "summary": "Update",
                "files": [],
                "edits": [{"name": "a.ino", "old": "password = \"***1***\";", "new": format!("password = \"{bad}\";")}]
            });
            let error = hidden.restore(&reply.to_string(), &files).unwrap_err().to_string();
            assert!(error.contains("a.ino") && error.contains("Nothing applied"), "{bad}: {error}");
        }

        // Moving a secret from an existing file (via edits) to a new file (via files) succeeds.
        let moved = json!({
            "summary": "Split secrets",
            "files": [{"name": "secrets.h", "text": "#define WIFI_PASS \"***1***\"\n"}],
            "edits": [{"name": "a.ino", "old": "String password = \"***1***\";", "new": "#include \"secrets.h\"\nString password = WIFI_PASS;"}]
        });
        let restored: Value = serde_json::from_str(&hidden.restore(&moved.to_string(), &files).unwrap()).unwrap();
        assert_eq!(restored["files"][0]["text"], "#define WIFI_PASS \"sunny-Day42\"\n");
        assert_eq!(restored["edits"][0]["old"], "String password = \"sunny-Day42\";");

        // Using a hidden value in a filename is refused.
        let bad_name = json!({
            "summary": "Bad name",
            "files": [{"name": "***1***.h", "text": "// ok"}],
            "edits": []
        });
        assert!(hidden.restore(&bad_name.to_string(), &files).is_err());
    }

    /// As large as a prompt can be, and as hard to read.
    #[test]
    fn large_text_takes_no_time() {
        for part in [
            "{\"abcdefgh1\", 'x'},\n",
            "{\\\"id\\\":12,",
            "sk-",
            "R\"(",
            "\"",
            "\\\"",
            "'",
            "/*",
            "***1",
            "-----BEGIN PRIVATE KEY-----\n",
            "password = \"",
            "WiFi.begin(\"",
            "[",
        ] {
            let text = format!("pass = \"sunny-Day42\";\n{}", part.repeat(1_000_000 / part.len()));
            let began = std::time::Instant::now();
            assert!(covered(&text).starts_with("pass = \"***1***\""));
            assert!(began.elapsed() < std::time::Duration::from_secs(4), "{part}: {:?}", began.elapsed());
        }
    }

    #[test]
    fn odd_text_never_fails() {
        for text in [
            "\"",
            "'",
            "\"\\",
            "password=\"\\",
            "***",
            "***1",
            "***99999999999999999999***",
            "ä\"ü",
            "[\"]=\"abcdefgh1\"",
        ] {
            covered(text);
            let mut hidden = Hidden::default();
            hidden.cover(vec![], false).learn("pass = \"sunny-Day42\"");
            hidden.replace(text, |value| value);
        }
    }
}
