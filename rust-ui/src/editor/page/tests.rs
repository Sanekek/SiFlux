use super::*;

fn type_text(page: &mut Page, text: &str, time: f64) {
    for c in text.chars() {
        let change = page.view(2, |view| view.insert(&c.to_string()));
        page.commit(change, Kind::Typing, By::User, time);
    }
}

#[test]
fn undo_goes_by_words_and_puts_the_carets_back() {
    let mut page = Page::new("a.ino", "x\n");
    page.select(Carets::one(Caret::at(1)));
    type_text(&mut page, " one two", 1.);
    type_text(&mut page, "!", 9.);
    assert_eq!(page.text, "x one two!\n");
    for text in ["x one two\n", "x one \n", "x \n", "x\n"] {
        assert_eq!(page.undo(true), Some(true));
        assert_eq!(page.text, text);
    }
    assert_eq!((page.undo(true), page.carets.main()), (None, Caret::at(1)));
    for text in ["x \n", "x one \n", "x one two\n"] {
        assert_eq!((page.undo(false), page.text.as_str()), (Some(true), text));
    }
    // Another edit drops what could be done again.
    type_text(&mut page, "?", 9.);
    assert_eq!((page.undo(false), page.text.as_str()), (None, "x one two?\n"));
}

#[test]
fn an_edit_from_elsewhere_can_be_undone_and_keeps_the_caret() {
    let mut page = Page::new("a.ino", "a\nb\nc\n");
    page.select(Carets::one(Caret::at(2)));
    type_text(&mut page, "x", 1.);
    page.sync("a\nnew\nxb\nc2\n", 2.);
    assert_eq!(page.carets.main(), Caret::at(7), "it stays behind the x");
    assert_eq!((page.undo(true), page.text.as_str()), (Some(false), "a\nxb\nc\n"));
    // The own step before it could bring back what came from elsewhere too.
    assert_eq!((page.undo(true), page.text.as_str()), (Some(false), "a\nb\nc\n"));
    assert_eq!((page.undo(false), page.undo(false)), (Some(false), Some(false)));
    assert_eq!(page.text, "a\nnew\nxb\nc2\n");
}

#[test]
fn folds_hide_lines_and_follow_edits() {
    let mut page = Page::new("a.ino", "a\nvoid f() {\n  if (b) {\n    c;\n  }\n}\nd\n");
    page.toggle_fold(1);
    assert_eq!(page.rows, [0, 1, 5, 6, 7].map(Row::Line));
    assert_eq!((page.row(3), page.row(5), page.line_from(1, 1), page.line_from(6, -3)), (1, 2, Some(5), Some(0)));
    page.select(Carets::one(Caret::at(0)));
    type_text(&mut page, "\n", 1.);
    assert_eq!(page.rows, [0, 1, 2, 6, 7, 8].map(Row::Line));
    // A caret that goes into the lines opens them.
    page.select(Carets::one(Caret::at(page.text.find("c;").unwrap())));
    assert_eq!(page.rows.len(), page.lines.count());
    page.fold_all(true);
    assert_eq!(page.rows, [0, 1, 2, 6, 7, 8].map(Row::Line));
    assert_eq!(page.lines.of(page.carets.main().head), 2, "no caret is hidden");
    page.fold_all(false);
    page.select(Carets::one(Caret::at(page.text.find("c;").unwrap())));
    page.fold_here(true);
    assert_eq!(page.rows.len(), page.lines.count() - 1, "the inner block");
    page.fold_here(false);
    assert_eq!(page.rows.len(), page.lines.count());
    // Without the brace there is nothing to fold.
    page.toggle_fold(2);
    let at = page.text.find('{').unwrap();
    page.commit(
        Change { splices: vec![Splice::new(at..at + 1, "")], carets: Carets::default() },
        Kind::Command,
        By::User,
        2.,
    );
    assert_eq!(page.rows.len(), page.lines.count());
}

#[test]
fn build_problems_go_with_their_line() {
    let mut page = Page::new("a.ino", "one\ntwo\nthree\n");
    let problem =
        |range, build| Problem { range, severity: Severity::Error, message: "no".into(), fix: None, build };
    page.problems = vec![problem(4..7, true), problem(8..13, true), problem(4..7, false)];
    page.select(Carets::one(Caret::at(0)));
    type_text(&mut page, "µ", 1.);
    assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [6..9, 10..15, 6..9]);
    page.select(Carets::one(Caret::at(9)));
    type_text(&mut page, "s", 1.);
    assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [11..16, 6..9]);
}

#[test]
fn an_old_build_only_marks_what_is_still_there() {
    let mut page = Page::new("a.ino", "new\none\nTWO\nthree\n");
    let problem =
        |range, build| Problem { range, severity: Severity::Error, message: "no".into(), fix: None, build };
    page.problems = vec![problem(0..3, true), problem(0..3, false)];
    page.built("one\ntwo\nthree\n", vec![problem(8..13, true), problem(4..7, true), problem(0..3, true)]);
    assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [0..3, 4..7, 12..17]);
}

#[test]
fn the_code_helper_may_be_a_little_behind() {
    let mut page = Page::new("a.ino", "new\none\ntwo\n");
    let problem =
        |range, build| Problem { range, severity: Severity::Error, message: "no".into(), fix: None, build };
    page.problems = vec![problem(0..3, true), problem(0..3, false)];
    page.checked("one\ntwo\n", vec![problem(4..7, false), problem(0..3, false)]);
    assert_eq!(page.problems.iter().map(|p| p.range.clone()).collect::<Vec<_>>(), [0..3, 4..7, 8..11]);
    page.checked("new\none\ntwo\n", vec![]);
    assert_eq!(page.problems.len(), 1);
}

#[test]
fn changes_are_kept_or_undone_one_by_one() {
    let old = "a\nb\nc\nd\ne\n";
    let mut page = Page::new("a.ino", old);
    page.revise("a\nB\nB2\nc\ne\nf", false, 1.);
    let hunks: Vec<_> = page.hunks.iter().map(|h| h.lines.clone()).collect();
    assert_eq!((hunks, page.gone.clone()), (vec![1..3, 4..4, 5..6], vec!["b".to_owned(), "d".into()]));
    use Row::*;
    assert_eq!(page.rows, [Line(0), Gone(0), Line(1), Line(2), Line(3), Gone(1), Line(4), Line(5)]);
    page.decide(Some(0), true, 2.);
    assert_eq!((page.hunks.len(), page.text.as_str()), (2, "a\nB\nB2\nc\ne\nf"));
    page.decide(Some(0), false, 2.);
    assert_eq!((page.hunks.len(), page.text.as_str()), (1, "a\nB\nB2\nc\nd\ne\nf"));
    page.decide(None, false, 4.);
    assert_eq!((page.text.as_str(), page.reviewing()), ("a\nB\nB2\nc\nd\ne\n", false));
    assert_eq!(page.undo(true), Some(true), "an assistant's edit keeps the trust");
    page.undo(false);
    // Everything that was removed at the end is still shown.
    page.revise("", false, 5.);
    assert_eq!((page.gone.len(), page.rows.len()), (6, 7));
    page.decide(None, true, 6.);
    assert!(!page.reviewing() && page.rows == [Line(0)]);
}

#[test]
fn typing_beside_a_change_is_not_part_of_it() {
    let mut page = Page::new("a.ino", "a\nb\nc\nd\ne");
    page.revise("a\nB\nc\ne!", false, 1.);
    let hunks = |page: &Page| page.hunks.iter().map(|h| h.lines.clone()).collect::<Vec<_>>();
    assert_eq!(hunks(&page), [1..2, 3..4]);
    // Above, right behind and in between.
    for (at, text) in [(0, "µ\n"), (7, "x\n"), (9, "y")] {
        page.select(Carets::one(Caret::at(at)));
        type_text(&mut page, text, at as f64 + 10.);
    }
    assert_eq!(page.text, "µ\na\nB\nx\nyc\ne!");
    assert_eq!(hunks(&page), [2..3, 5..6]);
    // In a changed line it belongs to the change, also at the end of the file.
    for at in [6, page.text.len() + 1] {
        page.select(Carets::one(Caret::at(at)));
        type_text(&mut page, "+", at as f64 + 30.);
    }
    assert_eq!((page.text.as_str(), hunks(&page)), ("µ\na\nB+\nx\nyc\ne!+", vec![2..3, 5..6]));
    page.undo(true);
    page.undo(true);
    page.undo(true);
    assert_eq!((page.text.as_str(), hunks(&page)), ("µ\na\nB\nx\nc\ne!", vec![2..3, 5..6]));
    page.decide(None, false, 90.);
    assert_eq!((page.text.as_str(), page.reviewing()), ("µ\na\nb\nx\nc\nd\ne", false));
}

#[test]
fn typing_across_a_change_joins_it() {
    let mut page = Page::new("a.ino", "a\nb\nc\nd\n");
    page.revise("a\nc\nd\n", false, 1.);
    page.select(Carets::one(Caret::new(1, 3)));
    type_text(&mut page, "-", 2.);
    assert_eq!(page.text, "a-\nd\n");
    page.decide(None, false, 3.);
    assert_eq!((page.text.as_str(), page.reviewing()), ("a\nb\nc\nd\n", false));
}
