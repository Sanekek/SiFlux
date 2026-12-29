use super::*;

/// `|` is a caret, `[` and `]` in the marks of a selection are `‹` and `›`.
fn read(marked: &str) -> (String, Carets) {
    let (mut text, mut carets, mut open) = (String::new(), Vec::new(), None);
    for c in marked.chars() {
        match c {
            '|' => carets.push(Caret::at(text.len())),
            '‹' => open = Some(text.len()),
            '›' => carets.push(Caret::new(open.take().unwrap(), text.len())),
            c => text.push(c),
        }
    }
    let main = carets.len() - 1;
    (text, Carets::new(carets, main))
}

fn show(text: &str, carets: &Carets) -> String {
    let mut marks: Vec<(usize, char)> = Vec::new();
    for caret in carets.all() {
        if caret.is_empty() {
            marks.push((caret.head, '|'));
        } else {
            marks.push((caret.range().start, '‹'));
            marks.push((caret.range().end, '›'));
        }
    }
    let mut out = text.to_owned();
    for (at, mark) in marks.into_iter().rev() {
        out.insert(at, mark);
    }
    out
}

fn run(marked: &str, code: bool, tabs: bool, act: impl FnOnce(&View) -> Option<Change>) -> String {
    let (text, carets) = read(marked);
    let (lines, syntax) = (Lines::new(&text), Syntax::new(&text));
    let style = Style { width: 2, tabs };
    let view = View { text: &text, lines: &lines, syntax: &syntax, carets: &carets, style, code };
    match act(&view) {
        Some(change) => show(&apply(&text, &change.splices), &change.carets),
        None => "nothing".into(),
    }
}

fn check(cases: &[(&str, &str)], act: impl Fn(&View) -> Option<Change>) {
    for (before, after) in cases {
        assert_eq!(run(before, true, false, &act), *after, "from {before:?}");
    }
}

#[test]
fn tab_never_deletes_code() {
    fn tab(v: &View) -> Option<Change> {
        Some(v.tab())
    }
    check(
        &[
            ("a\n‹b\n\nc\n›d", "a\n‹  b\n\n  c\n›d"),
            ("a\n  ‹b\n  c›", "a\n    ‹b\n    c›"),
            ("‹b\r\nc›", "‹  b\r\n  c›"),
            ("a|", "a |"),
            ("  |µ", "    |µ"),
            ("|a\n|b", "  |a\n  |b"),
        ],
        tab,
    );
    assert_eq!(run("a\n\t|", true, true, tab), "a\n\t\t|");
    assert_eq!(run("‹a\nb›", true, true, tab), "‹\ta\n\tb›");
    check(
        &[
            ("‹    b\n c\nd›", "‹  b\nc\nd›"),
            ("   a|", "  a|"),
            ("\ta|", "a|"),
            (" \t a|", " \ta|"),
            ("a|", "a|"),
            ("  |  a", "  |a"),
        ],
        |v| Some(v.outdent()),
    );
}

#[test]
fn enter_keeps_the_indentation_and_line_endings() {
    check(
        &[
            ("  a;|", "  a;\n  |"),
            ("if (x) {|", "if (x) {\n  |"),
            ("  f() {|}", "  f() {\n    |\n  }"),
            ("  a |  b", "  a \n  |b"),
            ("x\r\n  a|", "x\r\n  a\r\n  |"),
            ("    |", "\n    |"),
            ("  // so {|", "  // so {\n  |"),
            ("  case 1:|", "  case 1:\n    |"),
            ("  a ? b :|", "  a ? b :\n  |"),
            ("  a‹bc›d", "  a\n  |d"),
            ("  a|\n    b|", "  a\n  |\n    b\n    |"),
            ("|a", "\n|a"),
        ],
        |v| Some(v.enter()),
    );
    check(&[("  a|b {", "  ab {\n    |"), ("x|\r\ny", "x\r\n|\r\ny")], |v| Some(v.open_line(false)));
    check(&[("  a|b", "  |\n  ab")], |v| Some(v.open_line(true)));
}

#[test]
fn brackets_and_quotes_close_only_where_that_helps() {
    fn typing(c: char) -> impl Fn(&View) -> Option<Change> {
        over(c, &[])
    }
    fn over(c: char, closers: &'static [usize]) -> impl Fn(&View) -> Option<Change> {
        move |v| Some(v.type_char(c, closers).0)
    }
    check(
        &[("f|", "f(|)"), ("f|x", "f(|x"), ("f|;", "f(|);"), ("‹a b›", "(‹a b›)"), ("// |", "// (|")],
        typing('('),
    );
    check(&[("p(|)", "p(\"|\")"), ("a|", "a\"|"), ("\"a|\"", "\"a\"|\""), ("'\\|", "'\\\"|")], typing('"'));
    check(&[("don|t", "don'|t"), ("= |;", "= '|';"), ("1|000", "1'|000")], typing('\''));
    check(&[("a {\n    |", "a {\n}|"), ("{\n  b { }\n  |", "{\n  b { }\n}|"), ("a|", "a}|")], typing('}'));
    check(&[("|\n|", "{|}\n{|}"), ("‹a› ‹b›", "{‹a›} {‹b›}")], typing('{'));
    assert_eq!(run("a|", false, false, typing('(')), "a(|");
    // The bracket that was added is typed over, another one is not.
    check(&[("f(|)", "f()|")], over(')', &[2]));
    check(&[("f(|)", "f()|)")], over(')', &[]));
}

#[test]
fn deleting_takes_pairs_steps_and_whole_characters() {
    check(
        &[
            ("f(|)", "f|"),
            ("f(|x)", "f|x)"),
            ("    |a", "  |a"),
            ("   |a", "  |a"),
            ("a\r\n|b", "a|b"),
            ("👩‍🚀|", "|"),
            ("‹ab›c", "|c"),
            ("a|b|c", "|c"),
            ("|a", "|a"),
        ],
        |v| Some(v.delete(true, false)),
    );
    check(&[("int  foo|", "int  |"), ("a.b|", "a.|")], |v| Some(v.delete(true, true)));
    check(&[("|ab", "|b"), ("a|\r\nb", "a|b"), ("a|", "a|")], |v| Some(v.delete(false, false)));
    check(&[("a|b\nc", "|c"), ("a\n|b", "a|"), ("‹a\nb›\nc", "|c"), ("|a", "|")], |v| Some(v.delete_lines()));
}

#[test]
fn lines_move_and_copy_with_their_carets() {
    check(
        &[("a\nb|\nc", "b|\na\nc"), ("a|\nb", "nothing"), ("a\nb|", "b|\na"), ("a\r\n‹b\r\nc›", "‹b\r\nc›\r\na")],
        |v| v.move_lines(true),
    );
    check(
        &[("a|\nb\nc", "b\na|\nc"), ("a|\nb", "b\na|"), ("a\nb|", "nothing"), ("|a\nb\n|c\nd", "b\n|a\nd\n|c")],
        |v| v.move_lines(false),
    );
    check(&[("a|\nb", "a\na|\nb"), ("a\nb|", "a\nb\nb|")], |v| Some(v.copy_lines(false)));
    check(&[("a|\nb", "a|\na\nb"), ("‹a\nb›\nc", "‹a\nb›\na\nb\nc")], |v| Some(v.copy_lines(true)));
    let copied = |marked: &str| {
        let (text, carets) = read(marked);
        let (lines, syntax, style) = (Lines::new(&text), Syntax::default(), Style { width: 2, tabs: false });
        View { text: &text, lines: &lines, syntax: &syntax, carets: &carets, style, code: true }.copied()
    };
    assert_eq!(copied("a\n b|"), (" b\n".into(), true));
    assert_eq!(copied("‹a› ‹b›|"), ("a\nb".into(), false));
    check(&[("a|b\nc", "x\na|b\nc")], |v| Some(v.insert_lines("x")));
    check(&[("a|b|", "a1|b2|"), ("‹a›", "1\n2|")], |v| Some(v.insert("1\n2")));
    check(&[("a\r\n|", "a\r\n1\r\n2|")], |v| Some(v.insert("1\n2")));
}

#[test]
fn comments_come_and_go_in_one_column() {
    check(
        &[
            ("‹  a\n    b\n\n›c", "‹  // a\n  //   b\n\n›c"),
            ("  // a|\n", "  a|\n"),
            ("‹//a\n// b›", "‹a\nb›"),
            ("‹// a\nb›", "‹// // a\n// b›"),
            ("|", "// |"),
        ],
        |v| v.comment(),
    );
    assert_eq!(run("a|", false, false, |v| v.comment()), "nothing");
}

#[test]
fn the_same_text_gets_more_carets() {
    let step = |marked: &str, all: bool| {
        let (text, carets) = read(marked);
        let (lines, syntax, style) = (Lines::new(&text), Syntax::new(&text), Style { width: 2, tabs: false });
        let view = View { text: &text, lines: &lines, syntax: &syntax, carets: &carets, style, code: true };
        let carets = if all { view.all_same() } else { view.next_same() };
        carets.map_or("nothing".into(), |carets| show(&text, &carets))
    };
    assert_eq!(step("led = le|d2; led", false), "led = ‹led2›; led");
    assert_eq!(step("led = ‹led›2; led", false), "led = ‹led›2; ‹led›");
    assert_eq!(step("led = led2; ‹led›", false), "‹led› = led2; ‹led›");
    assert_eq!(step("‹led› = ‹led›", false), "nothing");
    assert_eq!(step("le|d = led2; led", true), "‹led› = led2; ‹led›");
    assert_eq!(step("‹led› = led2", true), "‹led› = ‹led›2");
    assert_eq!(step(" | ", true), "nothing");
}

#[test]
fn blocks_and_comments_fold() {
    let text = "/* a\n b */\nvoid f() {\n  if (x) {\n    y;\n  } else {\n    z;\n  }\n}\nint a[] = { 1 };\n";
    let folds = folds(text, &Lines::new(text), &Syntax::new(text));
    assert_eq!(folds, [(0, 1), (2, 7), (3, 4), (5, 6)]);
    assert_eq!(Style::of("a\n\tb\n\tc\n  d", 4), Style { width: 4, tabs: true });
    assert_eq!(Style::of("", 2), Style { width: 2, tabs: false });
}
