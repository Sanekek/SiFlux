//! What clangd says, in the terms of SiFlux. Everything here can be missing or wrong.
use super::{Edit, Item, Problem, Signature, Sort, session::severity, unit::Unit};
use serde_json::Value;
use std::ops::Range;

/// Bound on one text that is shown.
const TEXT: usize = 4000;

type Spot = (usize, usize);

fn spot(value: &Value) -> Option<Spot> {
    let number = |name: &str| value[name].as_u64().and_then(|n| usize::try_from(n).ok());
    Some((number("line")?, number("character")?))
}

pub fn range(value: &Value) -> Option<(Spot, Spot)> {
    Some((spot(&value["start"])?, spot(&value["end"])?))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The bytes of the name at a place.
pub fn word_range(text: &str, at: usize) -> Range<usize> {
    let (Some(before), Some(after)) = (text.get(..at), text.get(at..)) else { return 0..0 };
    let start = before.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(at, |(i, _)| i);
    start..at + after.find(|c| !is_word(c)).unwrap_or(after.len())
}

pub fn word(text: &str, at: usize) -> &str {
    &text[word_range(text, at)]
}

pub fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word)
        .any(|(at, _)| !text[..at].ends_with(is_word) && !text[at + word.len()..].starts_with(is_word))
}

fn short(text: &str) -> String {
    match text.char_indices().nth(TEXT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

/// The file of a problem and what it is. None for lines that no file has and for mere advice.
pub fn problem<'a>(
    diagnostic: &Value,
    unit: &'a Unit,
    inside: impl Fn(&str) -> Result<String, String>,
) -> Option<(&'a str, Problem)> {
    // Many headers of Arduino bring in others on purpose.
    if diagnostic["code"] == "unused-includes" || diagnostic["code"] == "missing-includes" {
        return None;
    }
    // Options of a compiler that clangd does not know say nothing about the code.
    if diagnostic["code"].as_str().is_some_and(|code| code.starts_with("drv_")) {
        return None;
    }
    let (from, to) = range(&diagnostic["range"])?;
    let (from, to) = (unit.offset(from), unit.offset(to));
    let (file, range) = unit.origin(from..to.max(from)).or_else(|| unit.origin(from..from))?;
    let message = diagnostic["message"].as_str()?;
    // Fixes are offered on their own.
    let message = message.replace(" (fix available)", "").replace(" (fixes available)", "");
    let mut lines = message.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut first = lines.next()?.to_owned();
    if let Some(what) = first.strip_prefix("In included file: ") {
        let related = &diagnostic["relatedInformation"][0]["location"];
        let name = related["uri"].as_str().map(|uri| inside(uri).unwrap_or_else(|name| name));
        let name = name.map(|name| name.trim_start_matches("sketch/").to_owned());
        first = match (name, spot(&related["range"]["start"])) {
            (Some(name), Some((line, _))) => format!("{name}, line {}: {what}", line + 1),
            _ => what.into(),
        };
    }
    // Places in the code that belong to it are in lines of their own, with paths of this computer.
    let mut end = first.len();
    if let Some(option) = first.rfind(" [-W").filter(|_| first.ends_with(']')) {
        end = option;
    }
    first.truncate(end);
    let severity = severity(diagnostic["severity"].as_u64());
    Some((file, Problem { range, severity, message: short(&first), fix: None }))
}

/// Where something is missing. clangd marks what comes after it, which can be lines below.
pub fn missing(fix: &super::Fix, file: &str, text: &str, problem: &Problem) -> Option<Range<usize>> {
    let [edit] = fix.edits.get(file)?.as_slice() else { return None };
    let at = edit.range.start;
    let inserted = edit.range.is_empty() && !edit.text.trim().is_empty();
    let before = text.get(..at)?.char_indices().next_back()?.0;
    (inserted && at < problem.range.start && problem.message.starts_with("Expected")).then_some(before..at)
}

/// Names to choose from, the best first, and whether these are all of them.
pub fn items(result: &Value, unit: &Unit) -> (Vec<Item>, bool) {
    let list = if result.is_array() { result } else { &result["items"] };
    let mut found: Vec<_> = list.as_array().into_iter().flatten().collect();
    found.sort_by_key(|item| item["sortText"].as_str().unwrap_or_default());
    let mut items: Vec<Item> = Vec::new();
    for item in found {
        let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
        let edit = &item["textEdit"];
        let name = text(&item["label"]).trim_start_matches('•').trim().to_owned();
        let insert = text(if edit.is_object() { &edit["newText"] } else { &item["insertText"] });
        let insert = if insert.is_empty() { name.clone() } else { insert };
        if name.is_empty() {
            continue;
        }
        // The same name with other parameters is one entry. All of them are shown once it is called.
        if let Some(last) = items.iter_mut().find(|last| last.name == name && last.insert == insert) {
            if last.sort == Sort::Function && !last.detail.ends_with(" …") {
                last.detail.push_str(" …");
            }
            continue;
        }
        let place = range(&edit["range"]).map(|(from, to)| unit.offset(from)..unit.offset(to));
        let sort = match item["kind"].as_u64() {
            Some(2..=4) => Sort::Function,
            Some(5 | 6 | 10) => Sort::Variable,
            Some(7..=9 | 13 | 22 | 25) => Sort::Type,
            Some(12 | 20 | 21) => Sort::Constant,
            Some(14) => Sort::Word,
            _ => Sort::Other,
        };
        items.push(Item {
            name,
            detail: text(&item["labelDetails"]["detail"]),
            note: text(&item["detail"]),
            sort,
            insert,
            range: place.and_then(|place| unit.origin(place)).map(|(_, range)| range),
        });
    }
    (items, result["isIncomplete"] != true)
}

pub fn signature(result: &Value) -> Option<Signature> {
    let all = result["signatures"].as_array()?;
    let number = |value: &Value| value.as_u64().and_then(|n| usize::try_from(n).ok());
    let index = number(&result["activeSignature"]).unwrap_or_default();
    let signature = all.get(index)?;
    let label = signature["label"].as_str().filter(|label| label.len() <= TEXT)?.to_owned();
    let active = number(&signature["activeParameter"]).or_else(|| number(&result["activeParameter"]));
    let place = active.and_then(|active| {
        let place = &signature["parameters"][active]["label"];
        let place = number(&place[0])?..number(&place[1])?;
        label.get(place.clone()).map(|_| place)
    });
    Some(Signature { label, active: place, place: (index, all.len()) })
}

/// What something is: its declaration, and below it what its author wrote about it.
pub fn hover(result: &Value) -> Option<String> {
    let text = result["contents"]["value"].as_str().or(result["contents"].as_str())?;
    let mut code = Vec::new();
    let mut about = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with("```") {
            inside = !inside;
        } else if inside {
            code.push(line);
        } else {
            about.push(line);
        }
    }
    // A comment with the name of the class or file it is in.
    let code: Vec<_> = code.into_iter().filter(|line| !line.starts_with("// In ")).collect();
    let mut notes = Vec::new();
    for line in about {
        let line = line.trim().trim_end_matches("  ");
        // The name, its type and its parameters are in the declaration already.
        let known = ["###", "---", "→", "Parameters:", "Type:", "provided by", "- `"];
        if line.is_empty() || known.iter().any(|start| line.starts_with(start)) {
            continue;
        }
        notes.push(plain(line));
    }
    let code = code.join("\n");
    let both = [code.trim(), notes.join("\n").trim()].map(str::to_owned);
    let text = both.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n");
    (!text.is_empty()).then(|| short(&text))
}

/// Markdown without its signs.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next_if(|c| c.is_ascii_punctuation()).unwrap_or('\\')),
            '`' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn edits(result: &Value, unit: &Unit) -> Vec<Edit> {
    let edits = result.as_array().into_iter().flatten();
    let mut out: Vec<_> = edits
        .filter_map(|edit| {
            let (from, to) = range(&edit["range"])?;
            let (_, range) = unit.origin(unit.offset(from)..unit.offset(to))?;
            Some(Edit { range, text: edit["newText"].as_str()?.into() })
        })
        .collect();
    sort(&mut out);
    out
}

/// In the order of the text, and each one once.
pub fn sort(edits: &mut Vec<Edit>) {
    edits.sort_by(|a, b| (a.range.start, a.range.end, &a.text).cmp(&(b.range.start, b.range.end, &b.text)));
    edits.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn place(line: usize, from: usize, to: usize) -> Value {
        json!({"start": {"line": line, "character": from}, "end": {"line": line, "character": to}})
    }

    #[test]
    fn problems_name_the_place_and_leave_out_paths() {
        let unit = Unit::plain("a.h", "µ x;\nint y\n");
        let read = |value: Value| problem(&value, &unit, |uri| Ok(format!("sketch/{uri}")));
        let (file, found) = read(json!({
            "range": place(0, 3, 4), "severity": 2,
            "message": "Unused variable 'x' [-Wunused] (fix available)\n\n/tmp/siflux-1/a.h:1:1:\nnote: here"
        }))
        .unwrap();
        assert_eq!(file, "a.h");
        let severity = super::super::Severity::Warning;
        assert_eq!(found, Problem { range: 3..4, severity, message: "Unused variable 'x'".into(), fix: None });
        let (_, found) = read(json!({
            "range": place(1, 0, 3), "message": "In included file: expected ';'",
            "relatedInformation": [{"location": {"uri": "pins.h", "range": place(6, 0, 1)}}]
        }))
        .unwrap();
        assert_eq!(found.message, "pins.h, line 7: expected ';'");
        assert_eq!(read(json!({"range": place(0, 0, 1), "code": "unused-includes", "message": "x"})), None);
        assert_eq!(read(json!({"range": place(0, 0, 1), "code": "drv_unknown", "message": "x"})), None);
        for broken in [json!({}), json!({"range": 1}), json!({"range": place(9, 9, 9), "message": ""})] {
            assert_eq!(read(broken), None);
        }
    }

    #[test]
    fn what_is_missing_is_marked_where_it_belongs() {
        let problem = |message: &str| Problem {
            range: 9..12,
            severity: super::super::Severity::Error,
            message: message.into(),
            fix: None,
        };
        let fix = |range, text: &str| {
            let edits = vec![Edit { range, text: text.into() }];
            super::super::Fix { title: "insert".into(), edits: [("a.h".into(), edits)].into() }
        };
        let expected = problem("Expected ';' after expression");
        let text = "a = µ\n\n  b = 1";
        assert_eq!(missing(&fix(6..6, ";"), "a.h", text, &expected), Some(4..6));
        assert_eq!(missing(&fix(6..6, ";"), "b.h", text, &expected), None);
        assert_eq!(missing(&fix(5..5, ";"), "a.h", text, &expected), None, "inside of a letter");
        assert_eq!(missing(&fix(4..6, ";"), "a.h", text, &expected), None);
        assert_eq!(missing(&fix(9..9, ";"), "a.h", text, &expected), None);
        assert_eq!(missing(&fix(6..6, "#include"), "a.h", text, &problem("Unknown type")), None);
    }

    #[test]
    fn names_are_in_order_and_each_is_there_once() {
        let unit = Unit::plain("a.h", "Serial.pr");
        let item = |label: &str, sort: &str, detail: &str| {
            json!({"label": label, "sortText": sort, "kind": 2, "detail": "size_t", "labelDetails": {"detail": detail},
                "textEdit": {"range": place(0, 7, 9), "newText": label}})
        };
        let list = json!({"isIncomplete": true, "items": [
            item(" println", "2", "()"), item(" print", "1", "(int)"), item(" print", "1", "(char)"), {"label": ""}
        ]});
        let (items, complete) = items(&list, &unit);
        assert!(!complete);
        let print = Item {
            name: "print".into(),
            detail: "(int) …".into(),
            note: "size_t".into(),
            sort: Sort::Function,
            insert: "print".into(),
            range: Some(7..9),
        };
        assert_eq!(items[0], print);
        assert_eq!((items[1].name.as_str(), items.len()), ("println", 2));
        assert_eq!(super::items(&Value::Null, &unit), (vec![], true));
    }

    #[test]
    fn hover_has_the_declaration_and_what_the_author_says() {
        let text = "### function `pinMode`  \n\n---\n→ `void`  \nParameters:  \n- `uint8_t pin`\n\nSets a \\*pin\\*.  \n\n---\n```cpp\n// In Arduino.h\nvoid pinMode(uint8_t pin)\n```";
        let result = json!({"contents": {"kind": "markdown", "value": text}});
        assert_eq!(hover(&result).as_deref(), Some("void pinMode(uint8_t pin)\n\nSets a *pin*."));
        assert_eq!(hover(&Value::Null), None);
        let long = json!({"contents": "x".repeat(TEXT * 2)});
        assert_eq!(hover(&long).unwrap().chars().count(), TEXT + 1);
    }

    #[test]
    fn the_parameter_to_type_is_marked() {
        let result = json!({"activeSignature": 1, "activeParameter": 1, "signatures": [{}, {
            "label": "tone(int pin, int hz) -> void",
            "parameters": [{"label": [5, 12]}, {"label": [14, 20]}]
        }]});
        let found = signature(&result).unwrap();
        assert_eq!((&found.label[found.active.unwrap()], found.place), ("int hz", (1, 2)));
        let odd = json!({"signatures": [{"label": "µ", "parameters": [{"label": [1, 9]}]}], "activeParameter": 0});
        assert_eq!(signature(&odd).unwrap().active, None);
        assert_eq!(signature(&Value::Null), None);
    }

    #[test]
    fn words_are_whole() {
        assert_eq!(word("a µled_1+", 4), "µled_1");
        assert_eq!((word("a", 9), word("a b", 1), word("+", 1)), ("", "a", ""));
        assert!(has_word("x = led;", "led") && !has_word("leds = oled;", "led"));
    }
}
