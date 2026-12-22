//! The text that the compiler sees. For a sketch, that is every `.ino` file in a row with declarations of
//! its functions, as Arduino puts them together. Places go back and forth between it and the files.
use super::Files;
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    pub text: String,
    parts: Vec<Part>,
    /// Where each line starts.
    lines: Vec<usize>,
}

/// A piece of a file. What is between the pieces is in no file.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    at: usize,
    len: usize,
    file: String,
    start: usize,
}

pub fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect()
}

/// The line from 0 and the byte in it.
pub fn position(lines: &[usize], at: usize) -> (usize, usize) {
    let line = lines.partition_point(|start| *start <= at) - 1;
    (line, at - lines[line])
}

/// The byte of a place that a tool names, which can be wrong.
pub fn offset(text: &str, lines: &[usize], (line, column): (usize, usize)) -> usize {
    let Some(start) = lines.get(line) else { return text.len() };
    let end = lines.get(line + 1).map_or(text.len(), |next| next - 1);
    let at = start.saturating_add(column).min(end);
    (*start..=at).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(*start)
}

impl Unit {
    pub fn plain(file: &str, text: &str) -> Self {
        let mut unit = Self::default();
        unit.add(file, text, 0..text.len());
        unit.lines = line_starts(&unit.text);
        unit
    }

    /// `main` first and the other `.ino` files behind it.
    pub fn sketch(main: &str, files: &Files) -> Self {
        let others = files.keys().filter(|name| *name != main && name.ends_with(".ino") && !name.contains('/'));
        let tabs: Vec<_> = std::iter::once(main)
            .chain(others.map(String::as_str))
            .filter_map(|name| Some((name, files.get(name)?.as_str())))
            .collect();
        let found: Vec<_> = tabs.iter().map(|(_, text)| functions(text)).collect();
        let first = found.iter().position(|functions| !functions.is_empty());
        let mut unit = Self::default();
        for (i, (name, text)) in tabs.iter().enumerate() {
            let split = if first == Some(i) { found[i][0].before } else { text.len() };
            unit.add(name, text, 0..split);
            if split < text.len() {
                for declaration in found.iter().flatten().filter_map(|f| f.declaration.as_ref()) {
                    unit.text.push_str(declaration);
                    unit.text.push('\n');
                }
                unit.add(name, text, split..text.len());
            }
            unit.text.push('\n');
        }
        unit.lines = line_starts(&unit.text);
        unit
    }

    fn add(&mut self, file: &str, text: &str, range: Range<usize>) {
        self.parts.push(Part { at: self.text.len(), len: range.len(), file: file.into(), start: range.start });
        self.text.push_str(&text[range]);
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        let mut last = "";
        self.parts
            .iter()
            .map(|part| part.file.as_str())
            .filter(move |file| std::mem::replace(&mut last, file) != *file)
    }

    /// Where a byte of a file is.
    pub fn place(&self, file: &str, at: usize) -> Option<(usize, usize)> {
        let inside = |part: &&Part| part.file == file && (part.start..=part.start + part.len).contains(&at);
        let part = self.parts.iter().rfind(inside)?;
        Some(position(&self.lines, part.at + at - part.start))
    }

    pub fn offset(&self, place: (usize, usize)) -> usize {
        offset(&self.text, &self.lines, place)
    }

    /// The file and its bytes for a part of the text. None if it is not all in one file.
    pub fn origin(&self, range: Range<usize>) -> Option<(&str, Range<usize>)> {
        let inside = |part: &&Part| part.at <= range.start && range.end <= part.at + part.len;
        let part = self.parts.iter().rfind(inside)?;
        let back = |at: usize| at - part.at + part.start;
        Some((&part.file, back(range.start)..back(range.end)))
    }
}

/// A function that is defined outside of everything else.
#[derive(Debug, PartialEq)]
struct Function {
    /// The start of its line, or of the condition around it.
    before: usize,
    /// None where Arduino makes none either.
    declaration: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Name,
    /// A string, a number or a sign.
    Other(u8),
}

/// Names and signs of C++ without comments and directives.
struct Tokens<'a> {
    text: &'a str,
    at: usize,
    /// Where the outermost open `#if` starts, and how many are open.
    condition: Option<usize>,
    depth: usize,
}

impl Tokens<'_> {
    fn rest(&self) -> &[u8] {
        &self.text.as_bytes()[self.at..]
    }
    fn end_of(&self, end: &str, from: usize) -> usize {
        let from = (self.at + from).min(self.text.len());
        self.text.as_bytes()[from..]
            .windows(end.len())
            .position(|w| w == end.as_bytes())
            .map_or(self.text.len(), |i| from + i + end.len())
    }
    /// Behind a directive with all the lines it goes on for.
    fn directive(&mut self) {
        let start = self.at;
        loop {
            let end = self.end_of("\n", 0);
            let line = self.text[self.at..end].trim_end_matches(['\n', '\r']);
            self.at = end;
            if !line.ends_with('\\') || end == self.text.len() {
                break;
            }
        }
        let name = self.text[start + 1..self.at].trim_start();
        if name.starts_with("if") {
            self.depth += 1;
            self.condition.get_or_insert(start);
        } else if name.starts_with("endif") {
            self.depth = self.depth.saturating_sub(1);
            if self.depth == 0 {
                self.condition = None;
            }
        }
    }
    fn string(&mut self, quote: u8) {
        self.at += 1;
        while let Some(&c) = self.rest().first() {
            self.at += if c == b'\\' { 2 } else { 1 };
            if c == quote || c == b'\n' {
                break;
            }
        }
        self.at = self.at.min(self.text.len());
    }
}

impl Iterator for Tokens<'_> {
    type Item = (Token, Range<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let start = self.at;
            let (&c, rest) = self.rest().split_first()?;
            let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_' || !c.is_ascii();
            let token = match c {
                b'/' if rest.first() == Some(&b'/') => {
                    self.at = self.end_of("\n", 0);
                    continue;
                }
                b'/' if rest.first() == Some(&b'*') => {
                    self.at = self.end_of("*/", 2);
                    continue;
                }
                b'#' => {
                    self.directive();
                    continue;
                }
                b'R' if rest.first() == Some(&b'"') => {
                    let mark = self.text[start + 2..].split('(').next().unwrap_or_default().to_owned();
                    self.at = self.end_of(&format!("){mark}\""), 2);
                    Token::Other(b'"')
                }
                b'"' | b'\'' => {
                    self.string(c);
                    Token::Other(c)
                }
                c if c.is_ascii_whitespace() => {
                    self.at += 1;
                    continue;
                }
                c if word(&c) => {
                    self.at += 1 + rest.iter().take_while(|c| word(c)).count();
                    if c.is_ascii_digit() { Token::Other(b'0') } else { Token::Name }
                }
                c => {
                    self.at += 1;
                    Token::Other(c)
                }
            };
            return Some((token, start..self.at));
        }
    }
}

fn functions(text: &str) -> Vec<Function> {
    let mut out = Vec::new();
    let mut tokens = Tokens { text, at: 0, condition: None, depth: 0 };
    let mut statement: Vec<(Token, Range<usize>)> = Vec::new();
    let mut condition = None;
    let mut parens = 0_usize;
    while let Some((token, range)) = tokens.next() {
        if statement.is_empty() {
            condition = tokens.condition;
        }
        match token {
            Token::Other(b';') if parens == 0 => statement.clear(),
            Token::Other(b'{') => {
                let start = (parens == 0).then(|| function(text, &statement)).flatten();
                if let Some(start) = start {
                    let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
                    let declaration = declaration(text, &statement, start);
                    out.push(Function { before: condition.unwrap_or(line), declaration });
                }
                let mut open = 1;
                while open > 0
                    && let Some((token, _)) = tokens.next()
                {
                    match token {
                        Token::Other(b'{') => open += 1,
                        Token::Other(b'}') => open -= 1,
                        _ => {}
                    }
                }
                // Values in braces are only a part of a statement.
                if start.is_some() || statement.iter().all(|(token, _)| *token != Token::Other(b'=')) {
                    statement.clear();
                    parens = 0;
                }
            }
            token => {
                match token {
                    Token::Other(b'(') => parens += 1,
                    Token::Other(b')') => parens = parens.saturating_sub(1),
                    _ => {}
                }
                statement.push((token, range));
            }
        }
    }
    out
}

/// Where a function starts, if this is what stands before its body.
fn function(text: &str, statement: &[(Token, Range<usize>)]) -> Option<usize> {
    let word = |i: usize| &text[statement[i].1.clone()];
    let opening = |close: usize| {
        let mut depth = 0_usize;
        (0..=close).rev().find(|i| {
            match statement[*i].0 {
                Token::Other(b')') => depth += 1,
                Token::Other(b'(') => depth -= 1,
                _ => {}
            }
            depth == 0
        })
    };
    let attribute =
        |name: &str| matches!(name, "__attribute__" | "__declspec" | "alignas" | "decltype" | "noexcept");
    // The last pair of parentheses has the parameters, unless it belongs to an attribute.
    let mut end = statement.len();
    let name = loop {
        let close = statement[..end].iter().rposition(|(token, _)| *token == Token::Other(b')'))?;
        let name = opening(close)?.checked_sub(1)?;
        if statement[name].0 != Token::Name {
            return None;
        }
        if !attribute(word(name)) {
            break name;
        }
        end = name;
    };
    // Something like a macro without a semicolon can stand before it.
    let mut start = 0;
    let mut end = name;
    while let Some(close) = statement[..end].iter().rposition(|(token, _)| *token == Token::Other(b')')) {
        let before = opening(close)?.checked_sub(1)?;
        if !attribute(word(before)) {
            start = close + 1;
            break;
        }
        end = before;
    }
    let kind = &statement[start..name];
    let has_type = kind.iter().any(|(token, range)| *token == Token::Name && &text[range.clone()] != "extern");
    let member = kind.last().is_some_and(|(token, _)| matches!(token, Token::Other(b':' | b'~')));
    let other = kind.iter().any(|(token, range)| {
        *token == Token::Other(b'=')
            || *token == Token::Name
                && matches!(
                    &text[range.clone()],
                    "typedef" | "using" | "operator" | "namespace" | "return" | "else"
                )
    });
    (has_type && !member && !other && !matches!(word(name), "if" | "for" | "while" | "switch"))
        .then(|| statement[start].1.start)
}

/// The function without its body. Arduino leaves out those with values for parameters.
fn declaration(text: &str, statement: &[(Token, Range<usize>)], start: usize) -> Option<String> {
    let mut out = String::new();
    let mut last = start;
    let mut is_auto = false;
    let mut arrow = false;
    for (token, range) in statement.iter().filter(|(_, range)| range.start >= start) {
        if *token == Token::Other(b'=') {
            return None;
        }
        is_auto |= &text[range.clone()] == "auto" && range.start == start;
        arrow |= *token == Token::Other(b'>') && text[..range.start].ends_with('-');
        if range.start > last {
            out.push(' ');
        }
        out.push_str(&text[range.clone()]);
        last = range.end;
    }
    (!is_auto || arrow).then(|| out + ";")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(text: &str) -> Vec<String> {
        functions(text).into_iter().filter_map(|f| f.declaration).collect()
    }

    #[test]
    fn functions_are_declared_as_arduino_does() {
        let text = r##"// void no() {}
#include <Servo.h>
#define EACH(x) \
  void x() { }
const char* text = "void no() {"; char quote = '{';
const char* page = R"html(void no() { )html";
int values[] = {1, 2};
struct Point { int x; int length() { return x; } };
enum Mode { ON, OFF } mode;
class Thing { public: Thing() { } void run(); };
void Thing::run() { }
Thing::Thing() : a(1) { }
namespace pins { void hidden() { } }
extern "C" { void plain() { } }
extern "C" void single(void) { }
ISR(TIMER1_OVF_vect) { }
static inline uint8_t  *find(const char *name, // the name
    int (&list)[4]) { if (name) { return 0; } }
void IRAM_ATTR button() { }
__attribute__((noinline)) int slow(int a) __attribute__((optimize("O0"))) { }
template <typename T> T twice(T x) { return x * 2; }
void with(int a = 3) { }
auto guess() { return 1; }
auto told() -> int { return 1; }
struct Point origin() { return {}; }
DECLARE(something)
void behind() { }
Point operator+(Point a, Point b) { return a; }
void loop() { for (;;) { } }
void open() {"##;
        let expected = [
            "extern \"C\" void single(void);",
            "static inline uint8_t *find(const char *name, int (&list)[4]);",
            "void IRAM_ATTR button();",
            "__attribute__((noinline)) int slow(int a) __attribute__((optimize(\"O0\")));",
            "template <typename T> T twice(T x);",
            "auto told() -> int;",
            "struct Point origin();",
            "void behind();",
            "void loop();",
            "void open();",
        ];
        assert_eq!(declared(text), expected);
        for broken in
            ["", "}", ")", "void f(", "void f() { \"", "/*", "R\"x(", "#if", "\\", "'", "void f() }{", "("]
        {
            functions(broken);
        }
    }

    #[test]
    fn declarations_go_before_the_first_function() {
        for (text, before) in [
            ("int a;\nvoid f() {}\n", 7),
            ("int a;\n#ifdef X\nint b;\nvoid f() {}\n#endif\nvoid g() {}\n", 7),
            ("#if A\n#if B\n#endif\n#endif\n  void f() {}\n", 26),
        ] {
            assert_eq!(functions(text)[0].before, before, "{text}");
        }
    }

    #[test]
    fn places_go_back_and_forth() {
        let main = "#include \"a.h\"\r\nint µ = 1;\r\nvoid setup() { go(µ); }\r\nvoid loop() {}";
        let go = "void go(int n) {}\n";
        let files = [("Main.ino", main), ("a.h", "x"), ("go.ino", go), ("src/no.ino", "no")];
        let files = files.map(|(name, text)| (name.to_owned(), std::sync::Arc::new(text.to_owned()))).into();
        let unit = Unit::sketch("Main.ino", &files);
        assert_eq!(unit.files().collect::<Vec<_>>(), ["Main.ino", "go.ino"]);
        assert!(unit.text.contains("int µ = 1;\r\nvoid setup();\nvoid loop();\nvoid go(int n);\nvoid setup() {"));
        for (file, text) in [("Main.ino", main), ("go.ino", go)] {
            for at in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
                let there = unit.offset(unit.place(file, at).unwrap());
                assert_eq!(unit.origin(there..there), Some((file, at..at)));
                assert_eq!(
                    unit.text[there..].chars().next().filter(|_| at < text.len()),
                    text[at..].chars().next()
                );
            }
        }
        // A declaration is in no file, and nothing reaches over it.
        let declaration = unit.text.find("void setup();").unwrap();
        assert_eq!(unit.origin(declaration + 1..declaration + 4), None);
        assert_eq!(unit.origin(0..unit.text.len()), None);
        assert_eq!(unit.place("other.h", 0), None);
        // Places from a tool can be anywhere.
        for place in [(0, 999), (999, 0), (1, 5), (1, usize::MAX)] {
            assert!(unit.text.is_char_boundary(unit.offset(place)));
        }
        let plain = Unit::plain("a.h", "one\ntwo");
        assert_eq!((plain.place("a.h", 5), plain.origin(4..7)), (Some((1, 1)), Some(("a.h", 4..7))));
    }
}
