use crate::theme::*;
use eframe::egui::{
    text::{CCursor, CCursorRange, LayoutJob},
    *,
};

#[derive(Default)]
pub struct Editor {
    query: String,
    target: String,
    pub line: usize,
    pub column: usize,
    pub go: bool,
    pub focus_find: bool,
    next: usize,
    jump: Option<(usize, usize)>,
    pub session: u64,
    pub notice: String,
}

fn highlight(mut s: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal = INK;
    while !s.is_empty() {
        let (n, color) = if s.starts_with("//") || s.starts_with('#') {
            (
                s.find('\n').unwrap_or(s.len()),
                if s.starts_with('#') {
                    rgb(0xb2bfdf)
                } else {
                    rgb(0x98a2ac)
                },
            )
        } else if let Some(rest) = s.strip_prefix('"') {
            (
                rest.find(['"', '\n']).map_or(s.len(), |i| i + 2),
                rgb(0xb7d1aa),
            )
        } else if s.as_bytes()[0].is_ascii_alphanumeric() || s.starts_with('_') {
            let n = s
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(s.len());
            let color = match &s[..n] {
                "void" | "int" | "bool" | "unsigned" | "long" | "float" | "char" | "const"
                | "constexpr" | "if" | "else" | "for" | "while" | "return" | "static" | "class"
                | "struct" => rgb(0xc6afe3),
                "HIGH" | "LOW" | "OUTPUT" | "INPUT" | "INPUT_PULLUP" | "true" | "false" => {
                    rgb(0xe0bc91)
                }
                _ if s.as_bytes()[0].is_ascii_digit() => rgb(0xe0bc91),
                _ if s[n..].starts_with('(') => rgb(0xa7cde7),
                _ => normal,
            };
            (n, color)
        } else {
            (
                s.char_indices()
                    .skip(1)
                    .find(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '#' | '"'))
                    .map_or(s.len(), |(i, _)| i),
                normal,
            )
        };
        job.append(
            &s[..n],
            0.,
            TextFormat {
                font_id: FontId::monospace(15.),
                color,
                ..Default::default()
            },
        );
        s = &s[n..];
    }
    job
}
impl Editor {
    pub fn goto(&mut self, text: &str, line: usize) {
        let start = text
            .split_inclusive('\n')
            .take(line.saturating_sub(1))
            .map(str::len)
            .sum::<usize>();
        self.jump = Some((start, start));
    }
    pub fn find(&mut self, text: &str, back: bool) {
        self.notice.clear();
        if self.query.is_empty() {
            return;
        }
        let start = if back {
            text.get(..self.next.saturating_sub(self.query.len()))
                .and_then(|s| s.rfind(&self.query))
                .or_else(|| text.rfind(&self.query))
        } else {
            text.get(self.next..)
                .and_then(|s| s.find(&self.query))
                .map(|n| n + self.next)
                .or_else(|| text.find(&self.query))
        };
        if let Some(start) = start {
            self.next = start + self.query.len();
            self.jump = Some((start, self.next));
        } else {
            self.notice = "No match".into()
        }
    }
    pub fn search(&mut self, ui: &mut Ui, r: Rect, text: &str) {
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::G)) {
            self.go = true;
            self.focus_find = true;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) {
            self.go = false;
            self.focus_find = true;
        }
        let widget = if self.go {
            TextEdit::singleline(&mut self.target)
                .hint_text("Go to line")
                .char_limit(6)
        } else {
            TextEdit::singleline(&mut self.query)
                .hint_text("Find in tab    Ctrl+F")
                .char_limit(256)
        };
        let search = ui.place(
            r,
            widget
                .desired_width(r.width())
                .margin(Margin::symmetric(6, 5)),
        );
        if self.focus_find {
            search.request_focus();
            self.focus_find = false;
        }
        if search.changed() {
            self.next = 0;
        }
        if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            || ui.input(|i| i.key_pressed(Key::F3))
        {
            if self.go {
                if let Ok(n) = self.target.parse() {
                    self.goto(text, n)
                }
                self.go = false;
            } else {
                self.find(text, ui.input(|i| i.modifiers.shift))
            }
        }
    }
    pub fn show(&mut self, ui: &mut Ui, name: &str, text: &mut String) {
        let area = ui.max_rect();
        let gutter = Rect::from_min_max(
            area.min + vec2(0., 8.),
            pos2(area.left() + 54., area.bottom() - 4.),
        );
        ui.painter().rect_filled(gutter, 0., PANEL);
        let mut body = pane(
            ui,
            Rect::from_min_max(area.min + vec2(66., 12.), area.max - vec2(6., 4.)),
            "body",
        );
        let numbers = ui.painter().with_clip_rect(gutter);
        let ui = &mut body;
        let id = Id::new(("source", self.session, name));
        ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let before = text.clone();
                let mark = ui.painter().add(Shape::Noop);
                let mut output = TextEdit::multiline(text)
                    .id(id)
                    .code_editor()
                    .frame(false)
                    .margin(0.)
                    .desired_width(f32::INFINITY)
                    .desired_rows(24)
                    .char_limit(65536)
                    .layouter(&mut |ui, s, _| ui.fonts_mut(|f| f.layout_job(highlight(s.as_str()))))
                    .show(ui);
                let cursor = output.cursor_range.map_or(0, |range| range.primary.index);
                let index = text
                    .char_indices()
                    .nth(cursor)
                    .map_or(text.len(), |(i, _)| i);
                self.line = text[..index].bytes().filter(|v| *v == b'\n').count();
                self.column = text[..index]
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .count();
                for (i, row) in output.galley.rows.iter().enumerate() {
                    let y = output.galley_pos.y + row.rect().center().y;
                    if y > gutter.bottom() + 14. {
                        break;
                    }
                    if y < gutter.top() - 14. {
                        continue;
                    }
                    if i == self.line {
                        ui.painter().set(
                            mark,
                            Shape::rect_filled(
                                Rect::from_center_size(
                                    pos2(ui.clip_rect().center().x, y),
                                    vec2(ui.clip_rect().width(), row.size.y),
                                ),
                                0.,
                                rgb(0x242629),
                            ),
                        );
                    }
                    crate::theme::text(
                        &numbers,
                        pos2(gutter.right() - 8., y),
                        Align2::RIGHT_CENTER,
                        &(i + 1).to_string(),
                        13.,
                        if i == self.line {
                            Color32::WHITE
                        } else {
                            rgb(0x85898e)
                        },
                    );
                }
                if text.len() > 65536 || text.contains('\0') {
                    *text = before;
                    self.notice = "Edit exceeds 64 KiB or contains NUL".into();
                }
                if let Some((a, b)) = self.jump.take() {
                    let cursor =
                        |n| CCursor::new(text.get(..n).unwrap_or_default().chars().count());
                    output
                        .state
                        .cursor
                        .set_char_range(Some(CCursorRange::two(cursor(a), cursor(b))));
                    output.state.store(ui.ctx(), id);
                    output.response.request_focus();
                    ui.scroll_to_rect(
                        output
                            .galley
                            .pos_from_cursor(cursor(a))
                            .translate(output.galley_pos.to_vec2()),
                        Some(Align::Center),
                    );
                }
            });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_search_and_highlighting() {
        let text = "// µ\r\nint café = 7;\n\"✓\"";
        assert_eq!(highlight(text).text, text);
        let mut editor = Editor {
            query: "é".into(),
            next: 4,
            ..Default::default()
        };
        editor.find(text, false);
        let (a, b) = editor.jump.unwrap();
        assert_eq!(&text[a..b], "é");
    }
}
