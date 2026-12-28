use super::*;

/// Text with its styles written as tags.
fn styled(source: &str) -> String {
    let job = inline(source, 13., INK);
    let mut out = String::new();
    for s in job.sections.iter().filter(|s| !s.byte_range.is_empty()) {
        let mut tags = String::new();
        for (on, tag) in [
            (s.format.font_id.family == bold_family(), 'b'),
            (s.format.italics, 'i'),
            (s.format.strikethrough != Stroke::NONE, 's'),
            (s.format.background != Color32::TRANSPARENT, 'c'),
        ] {
            if on {
                tags.push(tag);
            }
        }
        let text = &job.text[s.byte_range.clone()];
        out += &if tags.is_empty() { text.to_owned() } else { format!("<{tags}:{text}>") };
    }
    out
}

#[test]
fn styles_replace_their_marks() {
    for (source, shown) in [
        ("a **µ bold** word", "a <b:µ bold> word"),
        ("**Pin:**13 and **LED**s", "<b:Pin:>13 and <b:LED>s"),
        ("*soft* and ***both***", "<i:soft> and <bi:both>"),
        ("***a** b*", "<bi:a><i: b>"),
        ("**a *b***", "<b:a ><bi:b>"),
        ("~~old~~ ~5 V", "<s:old> ~5 V"),
        ("**use `a ** b` now**", "<b:use ><bc:a ** b><b: now>"),
        ("`` a`b ``", "<c:a`b>"),
        (r"INPUT\_PULLUP \*x\*", "INPUT_PULLUP *x*"),
        ("[**docs**](https://a.b/c)", "<b:docs> (https://a.b/c)"),
        ("[https://a.b](https://a.b)", "https://a.b"),
    ] {
        assert_eq!(styled(source), shown, "{source}");
    }
}

#[test]
fn code_and_unfinished_marks_stay_as_written() {
    for source in [
        "2 * 3 * 4 and 2*3*4",
        "int *a, *b; (*p)*2",
        "__AVR__ and _delay_ms and INPUT_PULLUP",
        "**not closed",
        "`not closed",
        "**** and `````",
        "[1] table[i](x) [x](file:///etc/passwd)",
        r"C:\Users\n",
        "",
    ] {
        assert_eq!(styled(source), source);
    }
    assert_eq!(styled("**int *p**"), "<b:int ><b:*><b:p>");
}

#[test]
fn blocks_are_recognized() {
    let text = |indent, text: &str| Block::Text { indent, text: text.into() };
    let item = |indent, marker, text| Block::Item { indent, marker, text };
    let code = |indent, text: &str| Block::Code { indent, text: text.into() };
    assert_eq!(blocks("One\r\n  two\r\n\r\nthree"), [text(0, "One\n  two"), Block::Blank, text(0, "three")]);
    assert_eq!(blocks("## Pins\n#include <x.h>"), [Block::Heading(2, "Pins"), text(0, "#include <x.h>")]);
    assert_eq!(
        blocks("- a\n  * b\n  more\n10) c\n-5 V\n---"),
        [item(0, "•", "a"), item(2, "•", "b"), text(2, "more"), item(0, "10)", "c"), text(0, "-5 V"), Block::Rule]
    );
    assert_eq!(blocks("```cpp\n# a\n\n  **b**\n```\nx"), [code(0, "# a\n\n  **b**"), text(0, "x")]);
    assert_eq!(blocks("1. a\n   ```\n   b\n     µ\n   ```"), [item(0, "1.", "a"), code(3, "b\n  µ")]);
    assert_eq!(blocks("```\nunfinished"), [code(0, "unfinished")]);
    assert_eq!(blocks("> a\n> b"), [Block::Quote("a\nb".into())]);
    assert_eq!(
        blocks("| Pin | Use |\n|:--|--|\n| `a|b` | x \\| y |\nend"),
        [Block::Table(vec![vec!["Pin", "Use"], vec!["`a|b`", "x \\| y"]]), text(0, "end")]
    );
    assert_eq!(blocks("a | b"), [text(0, "a | b")]);
}

#[test]
fn table_columns_line_up() {
    let job = table(&[vec!["Pin", "Use"], vec!["**13**", "LED"], vec!["`A0`"]], 13.);
    assert_eq!(job.text, "Pin  Use\n13   LED\nA0");
}

#[test]
fn plain_text_never_looks_like_a_change() {
    let source = "## Now\n**Faster**:\n- `D13`\n  + two\n```\n- x\n```";
    assert_eq!(plain(source), "Now\nFaster:\n• D13\n  • two\n    - x");
}

#[test]
fn links_are_extracted_for_markdown_and_bare_web_urls_only() {
    let (_, links) = inline_with_links(
        "See https://docs.github.com/en/copilot/reference/ai-models/supported-models. Also (https://a.b/c) and https://en.wikipedia.org/wiki/Foo_(bar)!",
        13.,
        INK,
        false,
    );
    let urls: Vec<&str> = links.iter().map(|(_, u)| u.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://docs.github.com/en/copilot/reference/ai-models/supported-models",
            "https://a.b/c",
            "https://en.wikipedia.org/wiki/Foo_(bar)",
        ]
    );

    let (job, links) =
        inline_with_links("[**docs**](https://a.b/c) and [https://x.y](https://x.y)", 13., INK, false);
    assert_eq!(job.text, "docs (https://a.b/c) and https://x.y");
    let spans: Vec<(String, &str)> = links
        .iter()
        .map(|(r, u)| (job.text.chars().skip(r.start).take(r.end - r.start).collect(), u.as_str()))
        .collect();
    assert_eq!(
        spans,
        [
            ("docs".into(), "https://a.b/c"),
            ("https://a.b/c".into(), "https://a.b/c"),
            ("https://x.y".into(), "https://x.y"),
        ]
    );

    // Code spans, non-HTTP schemes, empty hosts, control and bidi characters never produce clickable links.
    let (_, safe) = inline_with_links(
        "`https://code.example` file:///etc/passwd [bad](javascript:alert(1)) foohttps://no.boundary https:// https:/// https://?q https://#h https://a.\u{202e}b [x](https://a.\u{202e}b)",
        13.,
        INK,
        false,
    );
    assert!(safe.is_empty(), "{safe:?}");

    // An unclosed `[` whose `]` is consumed by code or escape must not poison later links.
    let (_, links) = inline_with_links(
        "[`x](https://a.b)` then https://good.example and [a \\](https://a.b) then https://also.good",
        13.,
        INK,
        false,
    );
    let urls: Vec<&str> = links.iter().map(|(_, u)| u.as_str()).collect();
    assert_eq!(urls, ["https://good.example", "https://a.b", "https://also.good"]);
}

#[test]
fn hostile_replies_parse_quickly() {
    let started = std::time::Instant::now();
    for part in [
        "**a ",
        "`a ``b ",
        "[",
        "[a](http://",
        "https://",
        "http:///",
        "http://a.",
        "*",
        "~~a",
        "> ",
        "|-\n",
        "\\",
    ] {
        let source = part.repeat(64 * 1024 / part.len());
        for block in blocks(&source) {
            if let Block::Text { text, .. } | Block::Quote(text) = block {
                tokens(&text);
            }
        }
        tokens(&source);
    }
    let parens = format!("https://a{}", ")".repeat(65_536));
    tokens(&parens);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}
