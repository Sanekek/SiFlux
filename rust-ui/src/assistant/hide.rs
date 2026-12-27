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
    Copy it exactly wherever the value belongs, also in files that you return. SiFlux puts the real value back. \
    Never ask for it, and never write plain stars instead.";
/// What people see where an assistant mentions a hidden value.
const STARS: &str = "********";
/// WiFi passwords have at least 8 characters.
const SHORTEST: usize = 8;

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

/// Whether a text is as mixed as a real key. `xxxxxxxx` and words are not.
fn mixed(text: &str) -> bool {
    text.bytes().any(|c| c.is_ascii_digit()) && text.bytes().collect::<BTreeSet<_>>().len() >= 8
}

/// Keys that their first characters give away, and those after `Bearer`.
fn shaped(text: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    for (start, length) in KEYS {
        for (at, _) in text.match_indices(start) {
            let rest = &text[at + start.len()..];
            let size = run(rest, b"-_");
            let fresh = !at.checked_sub(1).is_some_and(|at| word(text.as_bytes()[at]));
            if fresh && size >= *length && mixed(&rest[..size]) {
                out.push(at..at + start.len() + size);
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

/// What is between the first and the last line of private keys.
fn private(text: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    for (at, end) in text.match_indices("PRIVATE KEY-----") {
        let line = text[..at].rfind('\n').map_or(0, |at| at + 1);
        if !text[line..at].contains("-----BEGIN ") {
            continue;
        }
        let start = at + end.len();
        let rest = &text[start..];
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
        if rest[..stop].bytes().filter(u8::is_ascii_alphanumeric).count() >= 40 {
            out.push(start..start + stop);
        }
    }
    out
}

/// The texts between quotes, without the quotes.
fn quoted(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut at = 0;
    while at < bytes.len() {
        let quote = bytes[at];
        at += 1;
        // The apostrophe in a word such as don't opens nothing.
        let opens = quote == b'"' || quote == b'\'' && !(at > 1 && word(bytes[at - 2]));
        if !opens {
            continue;
        }
        let mut end = at;
        while end < bytes.len() && bytes[end] != quote && bytes[end] != b'\n' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        if bytes.get(end) == Some(&quote) {
            out.push(at..end);
            at = end + 1;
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
        "url", "uri", "prompt", "label", "text", "title", "message", "msg", "field", "topic", "path", "file",
        "endpoint", "page", "error", "hint", "name", "type", "header",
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

/// The name that a quoted text belongs to, as in `pass[] = "`, `"pass": "`, `doc["pass"] = "` or `setPass("`.
fn name_before(text: &str) -> &str {
    let mut text = text.trim_end();
    for wrapper in ["String(", "F(", "(", "{"] {
        text = text.strip_suffix(wrapper).unwrap_or(text).trim_end();
    }
    text = text.trim_end_matches(['=', ':', '!']).trim_end();
    if let Some(inside) = text.strip_suffix(']') {
        let Some((before, index)) = inside.rsplit_once('[') else { return "" };
        text = if index.trim().ends_with(['"', '\'']) { index.trim() } else { before.trim_end() };
    }
    text = text.strip_suffix(['"', '\'']).unwrap_or(text);
    let start = text.bytes().rposition(|c| !word(c) && c != b'-').map_or(0, |at| at + 1);
    &text[start..]
}

/// Whether a quoted text is the password in a call such as `WiFi.begin("name", "`.
fn joins_wifi(text: &str) -> bool {
    let call = &text[text.rfind(';').map_or(0, |at| at + 1)..];
    let starts = ["WiFi.begin(", "WiFi.softAP(", ".addAP("];
    let Some(arguments) = starts.iter().find_map(|start| Some(&call[call.rfind(start)? + start.len()..])) else {
        return false;
    };
    let outside = arguments.split('"').step_by(2);
    arguments.trim_end().ends_with(',') && outside.map(|text| text.matches(',').count()).sum::<usize>() == 1
}

/// Whether a value only shows where the real one belongs, such as `your_password` or `xxxxxxxx`.
fn example(value: &str) -> bool {
    const WORDS: &[&str] = &[
        "changeme",
        "changethis",
        "placeholder",
        "password",
        "passwort",
        "passwd",
        "network",
        "example",
        "secret",
        "insert",
        "router",
        "enter",
        "token",
        "apikey",
        "ssid",
        "wifi",
        "your",
        "here",
        "pass",
        "key",
        "api",
        "the",
        "my",
    ];
    if value.contains("***") || value.bytes().collect::<BTreeSet<_>>().len() <= 2 {
        return true;
    }
    let mut rest: String = value.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    for word in WORDS {
        rest = rest.replace(word, " ");
    }
    rest.trim().is_empty()
}

/// Passwords and other secrets in quotes, known by the name before them.
fn assigned(text: &str) -> Vec<(Range<usize>, Kind)> {
    let mut out = vec![];
    for range in quoted(text) {
        let value = &text[range.clone()];
        if value.chars().count() < SHORTEST || example(value) {
            continue;
        }
        let mut near = range.start.saturating_sub(300);
        while !text.is_char_boundary(near) {
            near += 1;
        }
        let before = &text[near..range.start - 1];
        let kind = if joins_wifi(before) { Some(Kind::Password) } else { named(name_before(before)) };
        let Some(kind) = kind else { continue };
        // A password can be a sentence. A key cannot, and other words are no key either.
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

impl Hidden {
    pub fn cover<'a>(&'a mut self, own: Vec<&'a str>, open: bool) -> Cover<'a> {
        Cover { hidden: self, own, open, found: BTreeSet::new(), places: vec![] }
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

    fn fill(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.replace(text, |value| value),
            Value::Array(list) => list.iter_mut().for_each(|value| self.fill(value)),
            Value::Object(fields) => fields.values_mut().for_each(|value| self.fill(value)),
            _ => {}
        }
    }

    /// Puts the real values back into the changes of a reply. What people read keeps stars, so that
    /// chats never have more secrets than the user wrote. `files` are those of the project.
    pub fn restore(&self, reply: &str, files: &BTreeMap<String, String>) -> Result<String> {
        if self.0.is_empty() || !reply.contains("***") {
            return Ok(reply.into());
        }
        // The check of the reply explains what is wrong with it.
        let Ok(Value::Object(mut fields)) = serde_json::from_str(reply) else { return Ok(reply.into()) };
        for (name, value) in &mut fields {
            match (name.as_str(), &mut *value) {
                ("summary", Value::String(text)) => *text = self.replace(text, |_| STARS),
                ("commands", Value::Array(commands)) => {
                    for text in commands.iter_mut().filter_map(Value::as_object_mut).flat_map(|c| c.values_mut()) {
                        if let Value::String(text) = text {
                            *text = self.replace(text, |_| STARS);
                        }
                    }
                }
                _ => self.fill(value),
            }
        }
        for file in fields.get("files").and_then(Value::as_array).into_iter().flatten() {
            let (Some(name), Some(text)) = (file["name"].as_str(), file["text"].as_str()) else { continue };
            if files.get(name).is_some_and(|before| self.destroys(before, text)) {
                return Err(format!(
                    "The reply has stars instead of a password or key in {name}. Nothing applied. Send again."
                )
                .into());
            }
        }
        Ok(Value::Object(fields).to_string())
    }

    /// Whether a value is gone and the text has stars in quotes instead.
    fn destroys(&self, before: &str, after: &str) -> bool {
        let starred = |text: &str| {
            let only =
                |value: &str| value.contains("***") && value.bytes().all(|c| c == b'*' || c.is_ascii_digit());
            quoted(text).into_iter().filter(|range| only(&text[range.clone()])).count()
        };
        starred(after) > starred(before)
            && self.0.iter().any(|(value, kind)| {
                *kind != Kind::Stars && before.contains(value.as_str()) && !after.contains(value.as_str())
            })
    }
}

impl Cover<'_> {
    /// What to hide in a text, from its start to its end.
    fn find(&self, text: &str) -> Vec<(Range<usize>, Kind)> {
        if self.open {
            return vec![];
        }
        let mut found: Vec<_> = private(text).into_iter().map(|range| (range, Kind::PrivateKey)).collect();
        found.extend(shaped(text).into_iter().map(|range| (range, Kind::ApiKey)));
        for key in &self.own {
            found.extend(text.match_indices(key).map(|(at, _)| (at..at + key.len(), Kind::ApiKey)));
        }
        found.extend(assigned(text));
        found.extend(stars(text).into_iter().map(|(range, _)| (range, Kind::Stars)));
        // A password also counts where nothing names it, for example in a question about it. A word
        // could be there for another reason.
        for (value, kind) in &self.hidden.0 {
            if *kind != Kind::Stars && value.bytes().any(|c| !c.is_ascii_alphabetic() && c != b'_') {
                let places = text.match_indices(value.as_str()).map(|(at, _)| at..at + value.len());
                found.extend(places.filter(|range| alone(text, range)).map(|range| (range, *kind)));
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
        self.all("the wiring", &mut project["graph"]);
    }

    fn all(&mut self, place: &str, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.text(place, text),
            Value::Array(list) => list.iter_mut().for_each(|value| self.all(place, value)),
            Value::Object(fields) => fields.values_mut().for_each(|value| self.all(place, value)),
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
        ] {
            assert_eq!(covered(text), text);
        }
    }

    #[test]
    fn realistic_secrets_are_hidden_and_nothing_else() {
        let block = "-----BEGIN RSA PRIVATE KEY-----\\n\" \\\n\"MIIEpAIBAAKCAQEA1c7YqJ1N4nXy0m3Qk8d2\\n\" \\\n\
            \"Zt5Vv9PzKq6HhLwR4eBxTg==\\n\" \\\n\"-----END RSA PRIVATE KEY-----";
        for (text, shown) in [
            ("const char* password = \"sunny-Day42\";", "const char* password = \"***1***\";"),
            ("const char password[] PROGMEM = \"x\"; char pass[32] = {\"sunny-Day42\"};", ""),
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
            let result = covered(text);
            if shown.is_empty() {
                assert!(result.ends_with("char pass[32] = {\"***1***\"};"), "{result}");
            } else {
                assert_eq!(result, shown);
            }
        }
        let cut =
            "-----BEGIN PRIVATE KEY-----\nMIIEpAIBAAKCAQEA1c7YqJ1N4nXy0m3Qk8d2Zt5Vv9PzKq6HhLwR\nWhat is this?";
        assert_eq!(covered(cut), "-----BEGIN PRIVATE KEY-----***1***What is this?");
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
        for untouched in ["not json ***1***", "{\"files\":[]}"] {
            assert_eq!(hidden.restore(untouched, &files).unwrap(), untouched);
        }
    }

    /// A table of texts without a semicolon, as large as a prompt can be.
    #[test]
    fn large_files_take_no_time() {
        let text = format!("pass = \"sunny-Day42\";{}", "{\"abcdefgh1\", 'x'},\n".repeat(50_000));
        let began = std::time::Instant::now();
        assert!(covered(&text).starts_with("pass = \"***1***\""));
        assert!(began.elapsed() < std::time::Duration::from_secs(5), "{:?}", began.elapsed());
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
