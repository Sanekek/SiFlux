//! Splits C++ into colored pieces and finds its brackets. It never fails: unfinished code is normal here.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Comment,
    Text,
    Number,
    Keyword,
    Type,
    Constant,
    /// `#include` and other lines for the preprocessor.
    Directive,
    Call,
    Name,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: Kind,
}

/// What the lexer knows about a text.
#[derive(Clone, Debug, Default)]
pub struct Syntax {
    /// In order. Signs and blanks between them have no token.
    pub tokens: Vec<Token>,
    /// Brackets that belong together, by the place of the first.
    pub pairs: Vec<(usize, usize)>,
}

const KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "asm",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "const_cast",
    "constexpr",
    "consteval",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "extern",
    "final",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];
const TYPES: &[&str] = &[
    "String",
    "boolean",
    "byte",
    "char16_t",
    "char32_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "int8_t",
    "intptr_t",
    "size_t",
    "ssize_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uint8_t",
    "uintptr_t",
    "wchar_t",
    "word",
];
const CONSTANTS: &[&str] = &[
    "BIN",
    "DEC",
    "FALLING",
    "HEX",
    "HIGH",
    "INPUT",
    "INPUT_ANALOG",
    "INPUT_PULLDOWN",
    "INPUT_PULLDOWN_16",
    "INPUT_PULLUP",
    "LED_BUILTIN",
    "LOW",
    "LSBFIRST",
    "MSBFIRST",
    "NULL",
    "OCT",
    "OUTPUT",
    "OUTPUT_OPEN_DRAIN",
    "PI",
    "RISING",
    "CHANGE",
    "false",
    "nullptr",
    "true",
];

fn name_kind(name: &str, after: &str) -> Kind {
    let is_pin = |name: &str| {
        name.strip_prefix('A')
            .is_some_and(|n| !n.is_empty() && n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if KEYWORDS.contains(&name) {
        Kind::Keyword
    } else if TYPES.contains(&name) {
        Kind::Type
    } else if CONSTANTS.contains(&name) || is_pin(name) {
        Kind::Constant
    } else if after.trim_start_matches([' ', '\t']).starts_with('(') {
        Kind::Call
    } else {
        Kind::Name
    }
}

/// The end of a line, not of one that goes on after a backslash.
fn line_end(text: &str, mut at: usize) -> usize {
    loop {
        let Some(end) = text[at..].find('\n').map(|i| at + i) else { return text.len() };
        if !text[..end].trim_end_matches('\r').ends_with('\\') {
            return if text[..end].ends_with('\r') { end - 1 } else { end };
        }
        at = end + 1;
    }
}

/// The end of `"text"` or `'c'` that starts here. It never leaves the line, unless a backslash does.
fn quoted_end(text: &str, at: usize) -> usize {
    let quote = text.as_bytes()[at];
    let mut chars = text[at + 1..].char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                if let Some((_, '\r')) = chars.next() {
                    chars.next();
                }
            }
            '\n' => return at + 1 + i - usize::from(text[..at + 1 + i].ends_with('\r')),
            c if c as u32 == u32::from(quote) => return at + 2 + i,
            _ => {}
        }
    }
    text.len()
}

impl Syntax {
    pub fn new(text: &str) -> Self {
        let mut tokens = Vec::new();
        let mut signs = Vec::new();
        let bytes = text.as_bytes();
        let mut at = 0;
        let mut fresh = true;
        // Where a directive ends. Strings and comments in it keep their color.
        let mut directive = 0;
        while at < bytes.len() {
            let start = at;
            let rest = &text[at..];
            let kind = match bytes[at] {
                b'\n' => {
                    fresh = true;
                    at += 1;
                    continue;
                }
                b' ' | b'\t' | b'\r' => {
                    at += 1;
                    continue;
                }
                b'/' if rest.starts_with("//") => {
                    at = line_end(text, at);
                    Kind::Comment
                }
                b'/' if rest.starts_with("/*") => {
                    at = rest[2..].find("*/").map_or(text.len(), |i| at + i + 4);
                    Kind::Comment
                }
                b'#' if fresh => {
                    let word = rest[1..].trim_start_matches([' ', '\t']);
                    let name = word.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(word.len());
                    at += rest.len() - word.len() + name;
                    directive = line_end(text, at);
                    // `#include <SPI.h>` has no quotes.
                    if &word[..name] == "include"
                        && let Some(open) = text[at..directive].find('<')
                        && let Some(close) = text[at + open..directive].find('>')
                    {
                        tokens.push(Token { range: start..at, kind: Kind::Directive });
                        tokens.push(Token { range: at + open..at + open + close + 1, kind: Kind::Text });
                        at += open + close + 1;
                        fresh = false;
                        continue;
                    }
                    Kind::Directive
                }
                b'"' | b'\'' => {
                    at = quoted_end(text, at);
                    Kind::Text
                }
                b'0'..=b'9' => {
                    let mut last = ' ';
                    let end = rest.char_indices().find(|&(i, c)| {
                        let exponent = matches!(last, 'e' | 'E' | 'p' | 'P') && !rest.starts_with("0x")
                            || matches!(last, 'p' | 'P');
                        let on = c.is_ascii_alphanumeric()
                            || matches!(c, '.' | '_')
                            || c == '\'' && rest[i + 1..].starts_with(|c: char| c.is_ascii_hexdigit())
                            || matches!(c, '+' | '-') && exponent;
                        last = c;
                        !on
                    });
                    at += end.map_or(rest.len(), |(i, _)| i);
                    Kind::Number
                }
                _ => {
                    let c = rest.chars().next().unwrap_or_default();
                    if super::text::is_word(c) {
                        let len = rest.find(|c| !super::text::is_word(c)).unwrap_or(rest.len());
                        let name = &rest[..len];
                        let raw = matches!(name, "R" | "LR" | "uR" | "UR" | "u8R") && rest[len..].starts_with('"');
                        let mark = raw.then(|| rest[len + 1..].split_once('(')).flatten().map(|(mark, _)| mark);
                        if let Some(mark) = mark.filter(|m| m.len() <= 16 && !m.contains(['\n', ')', ' ', '\\'])) {
                            let end = format!("){mark}\"");
                            at += rest.find(&end).map_or(rest.len(), |i| i + end.len());
                            Kind::Text
                        } else {
                            at += len;
                            if start < directive && matches!(name, "defined" | "once") {
                                Kind::Directive
                            } else {
                                name_kind(name, &rest[len..])
                            }
                        }
                    } else {
                        if matches!(c, '(' | ')' | '[' | ']' | '{' | '}') {
                            signs.push((at, c));
                        }
                        at += c.len_utf8();
                        fresh = false;
                        continue;
                    }
                }
            };
            fresh = false;
            tokens.push(Token { range: start..at, kind });
        }
        Self { tokens, pairs: pairs(&signs) }
    }

    /// The tokens that touch some bytes.
    pub fn within(&self, range: &Range<usize>) -> &[Token] {
        let first = self.tokens.partition_point(|t| t.range.end <= range.start);
        let count = self.tokens[first..].partition_point(|t| t.range.start < range.end);
        &self.tokens[first..first + count]
    }

    /// The token that a byte is inside of, so that typing there goes on with it.
    pub fn inside(&self, at: usize) -> Option<&Token> {
        self.tokens.get(self.tokens.partition_point(|t| t.range.end <= at)).filter(|t| t.range.start < at)
    }

    /// Whether text typed here belongs to a comment or a string.
    pub fn is_prose(&self, text: &str, at: usize) -> bool {
        let open = |t: &Token| match t.kind {
            Kind::Comment => !text[t.range.clone()].ends_with("*/") || text[t.range.clone()].starts_with("//"),
            _ => false,
        };
        let behind = self.tokens.partition_point(|t| t.range.end < at);
        self.tokens.get(behind).is_some_and(|t| t.range.end == at && open(t))
            || self.inside(at).is_some_and(|t| matches!(t.kind, Kind::Comment | Kind::Text))
    }

    /// The pair with a bracket at this byte.
    pub fn pair_at(&self, at: usize) -> Option<(usize, usize)> {
        self.pairs.iter().copied().find(|&(open, close)| open == at || close == at)
    }
}

/// A bracket without a partner is skipped, so that the others still find theirs.
fn pairs(signs: &[(usize, char)]) -> Vec<(usize, usize)> {
    let mut open: Vec<(usize, char)> = Vec::new();
    let mut out = Vec::new();
    for &(at, c) in signs {
        let partner = match c {
            ')' => '(',
            ']' => '[',
            '}' => '{',
            _ => {
                open.push((at, c));
                continue;
            }
        };
        // A brace ends what was left open inside of it. Other brackets do not reach over a brace.
        let found = open.iter().rposition(|(_, o)| *o == partner || c != '}' && *o == '{');
        if let Some(i) = found.filter(|i| open[*i].1 == partner) {
            out.push((open[i].0, at));
            open.truncate(i);
        }
    }
    out.sort_unstable();
    out
}

/// Whether a tab holds C or C++.
pub fn is_code(name: &str) -> bool {
    let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind).to_ascii_lowercase();
    ["ino", "pde", "h", "hh", "hpp", "hxx", "c", "cc", "cpp", "cxx", "tpp", "ipp", "s"].contains(&kind.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(&str, Kind)> {
        Syntax::new(text).tokens.into_iter().map(|t| (&text[t.range], t.kind)).collect()
    }

    #[test]
    fn comments_and_strings_end_where_they_should() {
        use Kind::*;
        assert_eq!(read("/* if\n1 */ x"), [("/* if\n1 */", Comment), ("x", Name)]);
        assert_eq!(read("/*/ x"), [("/*/ x", Comment)]);
        assert_eq!(read(r#""a\"b" c"#), [(r#""a\"b""#, Text), ("c", Name)]);
        assert_eq!(read("'\"' + '\\'' d"), [("'\"'", Text), ("'\\''", Text), ("d", Name)]);
        assert_eq!(read("\"open\r\nint"), [("\"open", Text), ("int", Keyword)]);
        assert_eq!(read("// a \\\n b\nc"), [("// a \\\n b", Comment), ("c", Name)]);
        assert_eq!(read("R\"x(a\n\")\")x\" b"), [("R\"x(a\n\")\")x\"", Text), ("b", Name)]);
        assert_eq!(read("\"a\\\r\nb\" c"), [("\"a\\\r\nb\"", Text), ("c", Name)]);
        assert_eq!(read("// µ\r\ncafé"), [("// µ", Comment), ("café", Name)]);
        for text in ["\"", "'", "\"\\", "/*", "R\"(", "#", "#include <", "0x", "1'", "é'"] {
            let end = Syntax::new(text).tokens.last().map_or(0, |t| t.range.end);
            assert!(end <= text.len() && text.is_char_boundary(end), "{text}");
        }
    }

    #[test]
    fn names_numbers_and_directives_have_kinds() {
        use Kind::*;
        assert_eq!(
            read("switch (uint8_t n = 0xFFu + 1'000 - 1.5e-3f) digitalWrite(A0, HIGH);"),
            [
                ("switch", Keyword),
                ("uint8_t", Type),
                ("n", Name),
                ("0xFFu", Number),
                ("1'000", Number),
                ("1.5e-3f", Number),
                ("digitalWrite", Call),
                ("A0", Constant),
                ("HIGH", Constant),
            ]
        );
        assert_eq!(read("0xE-1"), [("0xE", Number), ("1", Number)]);
        assert_eq!(
            read("#include <SPI.h> // bus\n# define A 1\nx = a #b"),
            [
                ("#include", Directive),
                ("<SPI.h>", Text),
                ("// bus", Comment),
                ("# define", Directive),
                ("A", Name),
                ("1", Number),
                ("x", Name),
                ("a", Name),
                ("b", Name),
            ]
        );
    }

    #[test]
    fn brackets_find_their_partner_in_broken_code() {
        let text = "f(\")\", a[1]) { /* } */ g(; }";
        let syntax = Syntax::new(text);
        let pair = |open: usize| syntax.pair_at(open).map(|(a, b)| (&text[a..a + 1], b));
        assert_eq!(pair(1), Some(("(", 11)));
        assert_eq!(pair(13), Some(("{", text.len() - 1)));
        assert_eq!(pair(text.find("g(").unwrap() + 1), None);
        assert!(Syntax::new(")]}").pairs.is_empty());
        assert!(Syntax::new("({)}").pairs == [(1, 3)]);
    }

    #[test]
    fn prose_is_where_quotes_are_not_code() {
        let text = "a // b\n\"c d\" /* e */ f";
        let syntax = Syntax::new(text);
        let prose = |needle: &str, by: usize| syntax.is_prose(text, text.find(needle).unwrap() + by);
        assert!(prose("// b", 4) && prose("c d", 1) && prose("e */", 0));
        assert!(!prose("a //", 1) && !prose("\"c", 0) && !prose("d\" ", 2) && !prose("*/ f", 2) && !prose("f", 0));
        assert!(is_code("Sketch.INO") && is_code("libraries/a/b.hpp") && !is_code("AGENTS.md") && !is_code("x"));
    }
}
