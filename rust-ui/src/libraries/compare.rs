//! Comparison tabs: one library file, or every change in a library, against the original.
use super::{Change, PREFIX};
use crate::{
    App,
    project::diff::{self, Side},
    theme::*,
};
use eframe::egui::*;
use std::{ops::Range, sync::Arc};

/// Tab keys: `compare:libraries/<dir>` for a whole library, `compare:libraries/<dir>/<path>` for one file.
pub const COMPARE: &str = "compare:";
const ROW: f32 = 20.;
const CONTEXT: usize = 3;

/// A toolbar or row action run after the rows release their borrows.
type Deferred = Box<dyn FnOnce(&mut App)>;

pub fn compare_key(dir: &str, path: Option<&str>) -> String {
    match path {
        Some(path) => format!("{COMPARE}{PREFIX}{dir}/{path}"),
        None => format!("{COMPARE}{PREFIX}{dir}"),
    }
}

/// The library and optional file of a comparison tab.
pub fn target(key: &str) -> Option<(&str, Option<&str>)> {
    let rest = key.strip_prefix(COMPARE)?.strip_prefix(PREFIX)?;
    Some(match rest.split_once('/') {
        Some((dir, path)) => (dir, Some(path)),
        None => (rest, None),
    })
}

/// Text shown on an editor tab for any key.
pub fn tab_label(key: &str) -> String {
    match target(key) {
        Some((_, Some(path))) => format!("{} · diff", path.rsplit('/').next().unwrap_or(path)),
        Some((dir, None)) => format!("{dir} · diff"),
        None => key.strip_prefix(PREFIX).unwrap_or(key).to_owned(),
    }
}

/// Whether a tab shows a file or a comparison of a library.
pub fn is_tab_of(tab: &str, dir: &str) -> bool {
    tab.strip_prefix(COMPARE)
        .unwrap_or(tab)
        .strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_prefix(dir))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A comparison tab stays open while its library has an editable copy and an original.
pub fn valid(project: &crate::Project, key: &str) -> bool {
    target(key)
        .and_then(|(dir, _)| project.library(dir))
        .is_some_and(|l| l.edited.is_some() && l.original.is_some())
}

#[derive(Clone)]
enum Row {
    Space,
    Header { path: String, change: Change, added: usize, removed: usize },
    Gap { hidden: usize },
    Line { side: Side, old: Option<usize>, new: Option<usize>, text: String, mark: Option<Range<usize>> },
    Same,
}

pub struct View {
    key: String,
    revision: u64,
    whole: bool,
    rows: Arc<Vec<Row>>,
    pub patch: Arc<String>,
    added: usize,
    removed: usize,
    files: usize,
    widest: usize,
}

/// Character range that differs between a removed line and its replacement.
fn changed_span(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    (prefix..a.len() - suffix, prefix..b.len() - suffix)
}

fn file_rows(rows: &mut Vec<Row>, lines: &[diff::Line], whole: bool) {
    let ranges = if whole { std::iter::once(0..lines.len()).collect() } else { diff::hunks(lines, CONTEXT) };
    let mut shown_to = 0;
    for range in ranges {
        if range.start > shown_to {
            rows.push(Row::Gap { hidden: range.start - shown_to });
        }
        let start = rows.len();
        for line in &lines[range.clone()] {
            rows.push(Row::Line {
                side: line.side,
                old: line.old,
                new: line.new,
                text: line.text.replace('\t', "    "),
                mark: None,
            });
        }
        // Pair each removed line with the added line at the same position in its block.
        let block = &mut rows[start..];
        let mut n = 0;
        while n < block.len() {
            let removed = (n..block.len())
                .take_while(|&i| matches!(block[i], Row::Line { side: Side::Removed, .. }))
                .count();
            let added = (n + removed..block.len())
                .take_while(|&i| matches!(block[i], Row::Line { side: Side::Added, .. }))
                .count();
            for k in 0..removed.min(added) {
                let (i, j) = (n + k, n + removed + k);
                if let (Row::Line { text: old, .. }, Row::Line { text: new, .. }) = (&block[i], &block[j]) {
                    let (a, b) = changed_span(old, new);
                    // Marking everything adds nothing over the line color.
                    let whole_line = a.len() == old.chars().count() && b.len() == new.chars().count();
                    if !whole_line {
                        if let Row::Line { mark, .. } = &mut block[i] {
                            *mark = Some(a);
                        }
                        if let Row::Line { mark, .. } = &mut block[j] {
                            *mark = Some(b);
                        }
                    }
                }
            }
            n += (removed + added).max(1);
        }
        shown_to = range.end;
    }
    if shown_to < lines.len() {
        rows.push(Row::Gap { hidden: lines.len() - shown_to });
    }
}

impl App {
    fn compare_rows(&self, key: &str, whole: bool) -> Option<View> {
        let (dir, only) = target(key)?;
        let library = self.project.library(dir)?;
        let (Some(edited), Some(original)) = (&library.edited, &library.original) else { return None };
        let mut rows = Vec::new();
        let mut patch = String::new();
        let (mut added, mut removed, mut files) = (0, 0, 0);
        let empty = Arc::new(String::new());
        for (path, change) in library.changes() {
            if only.is_some_and(|o| o != path) {
                continue;
            }
            let old = original.get(&path).unwrap_or(&empty);
            let new = edited.get(&path).unwrap_or(&empty);
            let lines = diff::lines(old, new);
            let (a, r) = diff::counts(&lines);
            (added, removed, files) = (added + a, removed + r, files + 1);
            if only.is_none() {
                if !rows.is_empty() {
                    rows.push(Row::Space);
                }
                rows.push(Row::Header { path: path.clone(), change, added: a, removed: r });
            }
            file_rows(&mut rows, &lines, whole);
            let from = if change == Change::Added { "/dev/null".into() } else { format!("a/{dir}/{path}") };
            let to = if change == Change::Removed { "/dev/null".into() } else { format!("b/{dir}/{path}") };
            patch.push_str(&diff::unified(old, new, &from, &to));
        }
        if rows.is_empty() {
            rows.push(Row::Same);
        }
        let widest = rows
            .iter()
            .map(|r| match r {
                Row::Line { text, .. } => text.chars().count(),
                Row::Header { path, .. } => path.chars().count() + 30,
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        Some(View {
            key: key.into(),
            revision: self.libraries.revision,
            whole,
            rows: Arc::new(rows),
            patch: Arc::new(patch),
            added,
            removed,
            files,
            widest,
        })
    }

    pub(crate) fn open_compare(&mut self, dir: &str, path: Option<&str>) {
        let key = compare_key(dir, path);
        if !valid(&self.project, &key) {
            self.notice = "Nothing to compare: the original is not in this sketchbook".into();
            return;
        }
        self.panes.clear_selection();
        self.wiring = false;
        self.active = key;
    }

    /// Draw the comparison for the active `compare:` tab below the tab bar.
    pub(crate) fn compare_view(&mut self, ui: &mut Ui, area: Rect) {
        let key = self.active.clone();
        let Some((dir, only)) = target(&key) else { return };
        let (dir, only) = (dir.to_owned(), only.map(str::to_owned));
        let whole = self.libraries.whole.contains(&key);
        let fresh = self
            .libraries
            .compare
            .as_ref()
            .is_some_and(|v| v.key == key && v.revision == self.libraries.revision && v.whole == whole);
        if !fresh {
            self.libraries.compare = self.compare_rows(&key, whole);
        }
        let Some(view) = &self.libraries.compare else {
            self.active = self.project.main();
            return;
        };
        let (rows, patch) = (view.rows.clone(), view.patch.clone());
        let (added, removed, files, widest) = (view.added, view.removed, view.files, view.widest);
        let label = self.project.library(&dir).map_or_else(|| dir.to_owned(), super::Library::label);

        // Toolbar: what is compared, totals and actions.
        let bar = Rect::from_min_size(area.min, vec2(area.width(), 38.));
        let p = ui.painter().clone();
        p.rect_filled(bar, 0., rgb(0x1c1d20));
        p.hline(bar.x_range(), bar.bottom() - 0.5, SEP);
        let mut x = bar.right() - 8.;
        let mut button = |ui: &mut Ui, label: &str, width: f32, on: bool| {
            let r = Rect::from_min_size(pos2(x - width, bar.top() + 7.), vec2(width, 24.));
            x -= width + 6.;
            flat(ui, r, label, on).clicked()
        };
        let mut action: Option<Deferred> = None;
        if let Some(path) = &only {
            if button(ui, "Revert file", 98., false) {
                let (dir, path) = (dir.clone(), path.clone());
                action = Some(Box::new(move |app| app.revert_file(&dir, &path)));
            }
            if button(ui, "Open file", 88., false) {
                let (dir, path) = (dir.clone(), path.clone());
                action = Some(Box::new(move |app| app.open_library_file(&dir, &path)));
            }
        } else if button(ui, "Revert all…", 104., false) {
            let dir = dir.clone();
            action = Some(Box::new(move |app| app.ask_revert(&dir)));
        }
        if button(ui, "Copy patch", 96., false) {
            ui.ctx().copy_text((*patch).clone());
            self.notice = "Patch copied. Apply it with git apply or patch -p1.".into();
        }
        if button(ui, if whole { "Changes only" } else { "Whole file" }, 108., false) {
            if whole {
                self.libraries.whole.remove(&key);
            } else {
                self.libraries.whole.insert(key.clone());
            }
        }
        let title = match &only {
            Some(path) => path.clone(),
            None => format!("{files} changed file{}", if files == 1 { "" } else { "s" }),
        };
        let mut at = bar.left_center() + vec2(12., 0.);
        let room = x - at.x - 8.;
        let font = FontId::monospace(13.);
        let title = fit_label(&p, &title, &font, room * 0.5);
        at.x += p.text(at, Align2::LEFT_CENTER, &title, font, INK).width() + 10.;
        at.x +=
            p.text(at, Align2::LEFT_CENTER, format!("+{added}"), FontId::monospace(12.), rgb(0x7fd6a0)).width()
                + 6.;
        at.x +=
            p.text(at, Align2::LEFT_CENTER, format!("−{removed}"), FontId::monospace(12.), rgb(0xf0a0a4)).width()
                + 10.;
        // Use the longest description that fits instead of cutting it off.
        let font = FontId::monospace(12.);
        let fits = |t: &String| p.layout_no_wrap(t.clone(), font.clone(), MUTED).size().x <= x - at.x - 8.;
        let notes =
            [format!("{label} original → this project"), "original → this project".into(), "vs original".into()];
        if let Some(note) = notes.into_iter().find(fits) {
            p.text(at, Align2::LEFT_CENTER, note, font.clone(), MUTED);
        }

        // Rows: virtualized, so whole files stay cheap to show.
        let body = Rect::from_min_max(bar.left_bottom(), area.max);
        p.rect_filled(body, 0., PAPER);
        let mut inner = pane(ui, body, "compare-body");
        // show_rows sizes rows with the spacing of this ui, so it must already be zero.
        inner.spacing_mut().item_spacing = Vec2::ZERO;
        let glyph = inner.painter().layout_no_wrap("0".into(), FontId::monospace(13.), INK).size().x;
        let text_x = 112.;
        let width = (text_x + widest as f32 * glyph + 24.).max(body.width());
        let mut expand = false;
        ScrollArea::both().id_salt(("compare", &key)).auto_shrink([false, false]).show_rows(
            &mut inner,
            ROW,
            rows.len(),
            |ui, range| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for row in &rows[range] {
                    let (rect, res) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
                    let p = ui.painter();
                    let left = rect.left_center();
                    match row {
                        Row::Space => {}
                        Row::Same => {
                            p.text(
                                left + vec2(16., 0.),
                                Align2::LEFT_CENTER,
                                "No differences from the original.",
                                FontId::monospace(13.),
                                MUTED,
                            );
                        }
                        Row::Header { path, change, added, removed } => {
                            p.rect_filled(rect, 0., rgb(0x202124));
                            p.hline(rect.x_range(), rect.bottom() - 0.5, SEP);
                            let (badge, color) = match change {
                                Change::Modified => ("M", AMBER),
                                Change::Added => ("A", rgb(0x7fd6a0)),
                                Change::Removed => ("D", rgb(0xf0a0a4)),
                            };
                            p.text(
                                left + vec2(14., 0.),
                                Align2::LEFT_CENTER,
                                badge,
                                FontId::monospace(12.),
                                color,
                            );
                            let w = p
                                .text(left + vec2(32., 0.), Align2::LEFT_CENTER, path, FontId::monospace(13.), INK)
                                .width();
                            let counts = format!("+{added} −{removed}");
                            p.text(
                                left + vec2(44. + w, 0.),
                                Align2::LEFT_CENTER,
                                counts,
                                FontId::monospace(11.),
                                MUTED,
                            );
                            let res = res.on_hover_text("Open this comparison on its own");
                            if res.clicked() {
                                let (dir, path) = (dir.clone(), path.clone());
                                action = Some(Box::new(move |app| app.open_compare(&dir, Some(&path))));
                            }
                        }
                        Row::Gap { hidden } => {
                            p.rect_filled(rect, 0., rgb(0x18191b));
                            let label =
                                format!("⋯ {hidden} unchanged line{}", if *hidden == 1 { "" } else { "s" });
                            let color = if res.hovered() { INK } else { MUTED };
                            p.text(
                                left + vec2(text_x, 0.),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::monospace(12.),
                                color,
                            );
                            if res.on_hover_text("Show whole files").clicked() {
                                expand = true;
                            }
                        }
                        Row::Line { side, old, new, text, mark } => {
                            let (bg, strong, fg, sign) = match side {
                                Side::Removed => (rgb(0x33201f), rgb(0x5a2b2e), rgb(0xf3c6c8), "−"),
                                Side::Added => (rgb(0x16301f), rgb(0x235236), rgb(0xc4ecd1), "+"),
                                Side::Same => (Color32::TRANSPARENT, Color32::TRANSPARENT, rgb(0xc7c9cc), ""),
                            };
                            p.rect_filled(rect, 0., bg);
                            let number = |n: &Option<usize>| n.map(|n| n.to_string()).unwrap_or_default();
                            let muted = rgb(0x85898e);
                            p.text(
                                left + vec2(42., 0.),
                                Align2::RIGHT_CENTER,
                                number(old),
                                FontId::monospace(12.),
                                muted,
                            );
                            p.text(
                                left + vec2(84., 0.),
                                Align2::RIGHT_CENTER,
                                number(new),
                                FontId::monospace(12.),
                                muted,
                            );
                            p.text(left + vec2(96., 0.), Align2::LEFT_CENTER, sign, FontId::monospace(13.), fg);
                            if let Some(span) = mark {
                                let from = left.x + text_x + span.start as f32 * glyph;
                                let r = Rect::from_x_y_ranges(
                                    from..=from + (span.len().max(1)) as f32 * glyph,
                                    rect.y_range(),
                                );
                                p.rect_filled(r.shrink2(vec2(0., 1.)), 2., strong);
                            }
                            p.text(left + vec2(text_x, 0.), Align2::LEFT_CENTER, text, FontId::monospace(13.), fg);
                        }
                    }
                }
            },
        );
        if expand {
            self.libraries.whole.insert(key);
        }
        if let Some(action) = action {
            action(self);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_labels_and_spans() {
        assert_eq!(compare_key("Servo", Some("src/Servo.h")), "compare:libraries/Servo/src/Servo.h");
        assert_eq!(target("compare:libraries/Servo/src/Servo.h"), Some(("Servo", Some("src/Servo.h"))));
        assert_eq!(target("compare:libraries/Servo"), Some(("Servo", None)));
        assert_eq!(target("libraries/Servo/x.h"), None);
        assert_eq!(tab_label("compare:libraries/Servo/src/Servo.h"), "Servo.h · diff");
        assert_eq!(tab_label("compare:libraries/Servo"), "Servo · diff");
        assert_eq!(tab_label("libraries/Servo/src/Servo.h"), "Servo/src/Servo.h");
        assert_eq!(tab_label("Sketch.ino"), "Sketch.ino");
        assert_eq!(changed_span("int a = 1;", "int a = 22;"), (8..9, 8..10));
        assert_eq!(changed_span("é1", "é2"), (1..2, 1..2));
    }

    #[test]
    fn rows_collapse_unchanged_runs_and_mark_changes() {
        let old: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        let lines = diff::lines(&old, &new);
        let mut rows = Vec::new();
        file_rows(&mut rows, &lines, false);
        assert!(matches!(rows[0], Row::Gap { hidden: 6 }));
        assert!(matches!(rows.last(), Some(Row::Gap { hidden: 7 })));
        let marks: Vec<_> = rows
            .iter()
            .filter_map(|r| if let Row::Line { mark: Some(m), .. } = r { Some(m.clone()) } else { None })
            .collect();
        assert_eq!(marks, [5..7, 5..8]);
        let mut whole = Vec::new();
        file_rows(&mut whole, &lines, true);
        assert_eq!(whole.len(), 21, "20 lines with one replaced line shown as two");
        assert!(!whole.iter().any(|r| matches!(r, Row::Gap { .. })));
    }
}
