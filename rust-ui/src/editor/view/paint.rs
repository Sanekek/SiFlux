//! Editor viewport painting, diff hunk buttons, hover tooltips and context menu.
use super::*;

impl Editor {
    /// Draw everything in view. Returns where the main caret is.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        ui: &Ui,
        name: &str,
        page: &mut Page,
        marks: &Marks,
        margins: &Margins,
        response: &Response,
        origin: Pos2,
        font: &FontId,
        height: f32,
        cell: f32,
    ) -> Rect {
        let tab = self.tab_width;
        let clip = ui.clip_rect();
        let painter = ui.painter();
        let first = ((clip.top() - origin.y) / height).floor().max(0.) as usize;
        let last = (((clip.bottom() - origin.y) / height).ceil().max(0.) as usize).min(page.rows.len());
        let main = page.carets.main();
        let main_line = page.lines.of(main.head);
        let band = |y: f32| Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + height));
        let (mut back, mut front) = (Vec::new(), Vec::new());
        let mut shown = Vec::new();
        for row in first.min(last)..last {
            let y = origin.y + row as f32 * height;
            match page.rows[row] {
                Row::Line(line) => {
                    let range = page.lines.range(&page.text, line);
                    let code = &page.text[range.clone()];
                    let composing = (line == main_line && !self.composing.is_empty())
                        .then(|| (main.head - range.start, self.composing.as_str()));
                    let job = job(code, range.start, page.syntax.within(&range), font, tab, composing);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    shown.push(Shown { line, range, y, galley });
                }
                Row::Gone(index) => {
                    back.push(Shape::rect_filled(band(y), 0., REMOVED));
                    let old = page.gone[index].replace('\t', &" ".repeat(tab));
                    let galley = painter.layout_no_wrap(old, font.clone(), rgb(0xc99a9d));
                    front.push(Shape::galley(pos2(origin.x, y), galley, INK));
                    text(
                        &margins.numbers,
                        pos2(margins.gutter.right() - 8., y + height / 2.),
                        Align2::RIGHT_CENTER,
                        "−",
                        13.,
                        ERROR,
                    );
                }
            }
        }
        let pointed = margins.margin.as_ref().and_then(|res| Some((res.hover_pos()?.y, res.clicked())));
        let current = marks.file.as_deref().and_then(|file| marks.debugger.line(file));
        let style = Style::of(&page.text, tab);
        let mut hint = None;
        let stop_here = Shortcut::Breakpoint.hint(ui.ctx(), "Stop here");
        let selections: Vec<_> = page.carets.all().iter().filter(|c| !c.is_empty()).map(Caret::range).collect();
        let selected_word = Some(main.range()).filter(|r| !r.is_empty() && word(&page.text, r.start) == *r);
        let pair = page.view(tab, |v| v.other_bracket()).map(|other| {
            let at = main.head;
            let own = if page.syntax.pair_at(at).is_some() { at } else { at - 1 };
            [own, other]
        });
        let mut guide = 0;
        for part in &shown {
            let (line, y) = (part.line, part.y);
            let code = &page.text[part.range.clone()];
            let to_cell =
                |at: usize| column(code, at.clamp(part.range.start, part.range.end) - part.range.start, tab);
            let area = |range: &Range<usize>| {
                let (from, to) = (part.x(to_cell(range.start)), part.x(to_cell(range.end)));
                Rect::from_min_max(pos2(origin.x + from, y), pos2(origin.x + to, y + height))
            };
            if page.hunks.iter().any(|h| h.lines.contains(&line)) {
                back.push(Shape::rect_filled(band(y), 0., ADDED));
                text(
                    &margins.numbers,
                    pos2(margins.strip.right() - 4., y + height / 2.),
                    Align2::RIGHT_CENTER,
                    "+",
                    12.,
                    GREEN,
                );
            }
            if line == main_line {
                back.push(Shape::rect_filled(
                    band(y),
                    0.,
                    if page.reviewing() { WHITE_HAZE } else { rgb(0x242629) },
                ));
            }
            let here = current.filter(|(at, _)| *at == line + 1).map(|(_, here)| here);
            if let Some(here) = here {
                back.push(Shape::rect_filled(band(y), 0., if here { rgb(0x453a22) } else { rgb(0x2b3428) }));
            }
            // Thin lines at each step of the indentation. An empty line goes on with those above.
            if !code.trim().is_empty() {
                let blank = indent(code);
                guide = column(blank, blank.len(), tab).div_ceil(style.width.max(1));
            }
            for step in 1..guide {
                let x = origin.x + (step * style.width) as f32 * cell;
                back.push(Shape::vline(x, y..=y + height, Stroke::new(1_f32, rgb(0x25272a))));
            }
            for range in &selections {
                if range.start <= part.range.end && range.end >= part.range.start {
                    let mut rect = area(range);
                    // The line ending is selected too.
                    if range.end > part.range.end {
                        rect.max.x += cell / 2.;
                    }
                    back.push(Shape::rect_filled(rect, 0., SELECTED));
                }
            }
            if let Some(chosen) = &selected_word {
                for (i, hit) in code.match_indices(&page.text[chosen.clone()]) {
                    let range = part.range.start + i..part.range.start + i + hit.len();
                    if range != *chosen && word(&page.text, range.start) == range {
                        back.push(Shape::rect_filled(area(&range), 2., SAME));
                    }
                }
            }
            // A key in this frame can have moved them.
            let whole = |range: &&Range<usize>| page.text.get((*range).clone()).is_some();
            let inside = |r: &&Range<usize>| part.range.start <= r.start && r.end <= part.range.end;
            for range in marks.pins.iter().filter(inside).filter(whole) {
                let edge = Stroke::new(1_f32, TEAL.gamma_multiply(0.55));
                back.push(Shape::rect_filled(area(range), 2., TEAL.gamma_multiply(0.16)));
                back.push(Shape::rect_stroke(area(range), 2., edge, StrokeKind::Outside));
            }
            for (_, range, color) in self.search.marks(name).filter(|(at, ..)| *at == line) {
                back.push(Shape::rect_filled(area(&range), 2., color));
            }
            for at in pair.into_iter().flatten().filter(|at| part.range.contains(at)) {
                let edge = Stroke::new(1_f32, rgb(0x70747b));
                back.push(Shape::rect_stroke(area(&(at..at + 1)), 1., edge, StrokeKind::Inside));
            }
            front.push(Shape::galley(pos2(origin.x, y), part.galley.clone(), INK));
            let mut worst = None;
            for problem in &page.problems {
                if problem.range.start > part.range.end || problem.range.end < part.range.start {
                    continue;
                }
                // Something at the end of a line still needs a place to point at.
                let mut rect = area(&problem.range);
                if rect.width() < cell {
                    rect.max.x = rect.min.x + cell;
                }
                if problem.range.end > part.range.start || problem.range.is_empty() {
                    let from = pos2(rect.left(), rect.bottom() - 2.);
                    front.push(squiggle(from, rect.right(), severity_color(problem.severity)));
                    worst = worst.max(Some(problem.severity));
                }
            }
            if page.is_folded(line) && page.fold_at(line).is_some() {
                let at = pos2(origin.x + part.galley.size().x + 8., y + 3.);
                let dots = Rect::from_min_size(at, vec2(26., height - 6.));
                front.push(Shape::rect_filled(dots, 2., rgb(0x303236)));
                for i in 0..3 {
                    front.push(Shape::circle_filled(dots.center() + vec2((i as f32 - 1.) * 5., 0.), 1.4, MUTED));
                }
            }

            // The margin.
            let middle = y + height / 2.;
            let numbers = &margins.numbers;
            let left = pos2(margins.gutter.left() + 9., middle);
            let over = |at: f32| (at - middle).abs() <= height / 2.;
            if let Some(reachable) = marks.file.as_ref().and_then(|f| marks.debugger.breakpoint(f, line + 1)) {
                panel::dot(numbers, left, reachable);
                if !reachable && pointed.is_some_and(|(at, _)| over(at)) {
                    hint = Some(panel::NO_CODE);
                }
            } else if pointed.is_some_and(|(at, _)| over(at)) {
                numbers.circle_filled(left, 4.6, rgb(0x6b3a40));
                hint = Some(stop_here.as_str());
            }
            if pointed.is_some_and(|(at, clicked)| clicked && over(at)) {
                self.toggled = Some(line + 1);
                self.grab = true;
            }
            let folded = page.is_folded(line);
            if page.fold_at(line).is_some() && (folded || margins.near) && here.is_none() {
                let c = pos2(margins.strip.center().x, middle);
                let hot = margins.folder.hover_pos().is_some_and(|pos| over(pos.y));
                let v = if folded { vec2(2.4, 0.) } else { vec2(0., 2.4) };
                let points = vec![c - v + v.rot90() * 1.6, c + v, c - v - v.rot90() * 1.6];
                numbers.add(Shape::line(points, Stroke::new(1.4_f32, if hot { INK } else { rgb(0x85898e) })));
            }
            let color = match worst {
                Some(Severity::Error) => ERROR,
                Some(Severity::Warning) => AMBER,
                _ if line == main_line => Color32::WHITE,
                _ => rgb(0x85898e),
            };
            let at = pos2(margins.gutter.right() - 8., middle);
            text(numbers, at, Align2::RIGHT_CENTER, &(line + 1).to_string(), 13., color);
            if let Some(here) = here {
                // Beside a breakpoint, the arrow covers the end of the margin.
                let tip = pos2(margins.gutter.right() + 7., middle);
                let arrow = [tip - vec2(8., 5.), tip, tip - vec2(8., -5.)];
                let color = if here { AMBER } else { GREEN };
                numbers.add(Shape::convex_polygon(arrow.to_vec(), color, Stroke::NONE));
            }
        }
        if margins.folder.clicked()
            && let Some(pos) = margins.folder.interact_pointer_pos()
            && let Some(part) = shown.iter().find(|part| part.y <= pos.y && pos.y < part.y + height)
        {
            page.toggle_fold(part.line);
            self.grab = true;
            ui.ctx().request_repaint();
        }
        if let (Some(res), Some(hint)) = (&margins.margin, hint) {
            res.clone().on_hover_text_at_pointer(hint);
        }
        painter.extend(back);
        painter.extend(front);

        // The carets, also of lines that are not in view.
        let typing = self.composing.chars().count();
        let place = |caret: &Caret| {
            let line = page.lines.of(caret.head);
            let y = origin.y + page.row(line) as f32 * height;
            let range = page.lines.range(&page.text, line);
            let cells = column(&page.text[range.clone()], caret.head - range.start, tab);
            let part = shown.iter().find(|part| part.line == line);
            let cells = cells + if line == main_line { typing } else { 0 };
            let x = part.map_or(cells as f32 * cell, |part| part.x(cells));
            Rect::from_min_size(pos2(origin.x + x, y), vec2(1., height))
        };
        let caret = place(&main);
        if response.has_focus() && ui.is_enabled() {
            let since = ui.input(|i| i.time) - self.moved_at;
            if ui.input(|i| i.focused) {
                for other in page.carets.all() {
                    paint_text_cursor(ui, painter, place(other), since);
                }
            }
            let global = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or_default();
            let ime = output::IMEOutput { rect: global * clip, cursor_rect: global * caret };
            ui.ctx().output_mut(|o| o.ime = Some(ime));
        }
        caret
    }

    /// Buttons to decide about the changes that are in view.
    pub(super) fn hunk_buttons(&self, ui: &Ui, page: &Page, origin: Pos2, height: f32) -> Option<(usize, bool)> {
        let clip = ui.clip_rect();
        let mut decided = None;
        for (index, row) in page.hunk_rows.iter().enumerate() {
            let y = origin.y + *row as f32 * height;
            if y + height < clip.top() || y > clip.bottom() {
                continue;
            }
            // The line fades out below the words.
            let color = match page.rows.get(*row) {
                Some(Row::Gone(_)) => REMOVED,
                Some(Row::Line(line)) if *line == page.lines.of(page.carets.main().head) => {
                    ADDED.blend(WHITE_HAZE)
                }
                _ => ADDED,
            };
            let (end, solid) = (clip.right() - 14., clip.right() - 122.);
            let band = |from: f32, to: f32| Rect::from_x_y_ranges(from..=to, y..=y + height);
            let mut fade = Mesh::default();
            for (x, color) in [(solid - 28., Color32::TRANSPARENT), (solid, color)] {
                fade.colored_vertex(pos2(x, y), color);
                fade.colored_vertex(pos2(x, y + height), color);
            }
            fade.add_triangle(0, 1, 2);
            fade.add_triangle(1, 2, 3);
            ui.painter().add(fade);
            ui.painter().rect_filled(band(solid, clip.right()), 0., color);
            let undo_tip = if page.created && page.hunks.len() == 1 {
                "Remove this new file"
            } else {
                "Bring the old lines back"
            };
            for (label, tip, keep, rect) in [
                ("Keep", "Accept this change", true, band(end - 100., end - 50.)),
                ("Undo", undo_tip, false, band(end - 50., end)),
            ] {
                let res = ui.interact(rect, ui.id().with(("hunk", index, keep)), Sense::click());
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
                let hot = res.hovered() || res.has_focus();
                if hot {
                    ui.painter().rect_filled(rect.shrink2(vec2(2., 1.)), 2., Color32::from_white_alpha(22));
                }
                let color = if hot { INK } else { MUTED };
                text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 12., color);
                if res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                    decided = Some((index, keep));
                }
            }
        }
        decided
    }

    /// What the pointer is on: a problem, a value of the stopped sketch, or a name.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn tips(
        &mut self,
        ui: &Ui,
        page: &Page,
        marks: &Marks,
        response: &Response,
        origin: Pos2,
        height: f32,
        font: &FontId,
        now: f64,
    ) {
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let over = response.hover_pos().filter(|_| !ui.input(|i| i.pointer.any_down())).and_then(|pos| {
            let row = ((pos.y - origin.y) / height).floor();
            let Some(Row::Line(line)) = page.rows.get(if row < 0. { usize::MAX } else { row as usize }) else {
                return None;
            };
            let range = page.lines.range(&page.text, *line);
            let code = &page.text[range.clone()];
            let job = job(code, range.start, &[], font, self.tab_width, None);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let x = pos.x - origin.x;
            (x <= galley.size().x + 12.).then(|| {
                let index = (0..galley.job.text.chars().count())
                    .find(|i| galley.pos_from_cursor(CCursor::new(i + 1)).min.x > x)
                    .unwrap_or(galley.job.text.chars().count());
                let at = range.start + at_column(code, index, self.tab_width);
                (at, pos2(origin.x, origin.y + row * height), range, galley)
            })
        });
        self.over = over.as_ref().map(|(at, ..)| *at);
        let Some((at, corner, range, galley)) = over else {
            (self.assist.resting, self.assist.hover) = (None, None);
            return;
        };
        let mut tips: Vec<(String, Color32)> = Vec::new();
        let fix_key = Some(Shortcut::Fix.label(ui.ctx())).filter(|key| !key.is_empty());
        let fix_key = fix_key.map(|key| key + "  ").unwrap_or_default();
        for problem in &page.problems {
            if problem.range.start <= at && at < problem.range.end.max(problem.range.start + 1) {
                tips.push((problem.message.clone(), severity_color(problem.severity)));
                tips.extend(problem.fix.as_ref().map(|fix| (format!("{fix_key}{fix}"), MUTED)));
            }
        }
        if marks.debugger.is_stopped()
            && let Some(value) =
                super::super::variable_at(&page.text, at).and_then(|name| marks.debugger.value(name))
        {
            tips.push((value, INK));
        }
        let named = name_at(page, at).filter(|range| page.code && range.contains(&at));
        if self.assist.resting.as_ref().map(|(range, ..)| range) != named.as_ref() {
            self.assist.hover = None;
            self.assist.resting = named.clone().map(|range| (range, now, false));
        }
        if let Some((_, since, asked)) = &mut self.assist.resting
            && !*asked
        {
            if now - *since >= REST {
                *asked = true;
                self.asks.push(Ask::Hover { at });
            } else {
                ui.ctx().request_repaint_after_secs((REST - (now - *since)) as f32 + 0.01);
            }
        }
        if let Some(name) = named.filter(|_| ui.input(|i| i.modifiers.command)) {
            // It is a link now.
            let line = &page.text[range.clone()];
            let x = |at: usize| {
                galley.pos_from_cursor(CCursor::new(column(line, at - range.start, self.tab_width))).min.x
            };
            let y = corner.y + height - 2.;
            ui.painter().hline(corner.x + x(name.start)..=corner.x + x(name.end), y, Stroke::new(1_f32, INK));
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if let Some((_, about)) = &self.assist.hover {
            tips.push((about.clone(), INK));
        }
        if tips.is_empty() || self.assist.has_list() || response.context_menu_opened() {
            return;
        }
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(620.);
            for (index, (tip, color)) in tips.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                let tip: String = tip.lines().take(24).collect::<Vec<_>>().join("\n");
                ui.add(Label::new(RichText::new(tip).monospace().size(12.5).color(*color)).wrap());
            }
        });
    }

    pub(super) fn menu(&mut self, ui: &Ui, page: &Page, response: &Response) {
        let head = page.carets.main().head;
        context_menu(response, |ui| {
            let clipboard = [
                ("Cut", crate::shortcuts::mac_or("Ctrl+X", "Cmd+X"), ViewportCommand::RequestCut),
                ("Copy", crate::shortcuts::mac_or("Ctrl+C", "Cmd+C"), ViewportCommand::RequestCopy),
                ("Paste", crate::shortcuts::mac_or("Ctrl+V", "Cmd+V"), ViewportCommand::RequestPaste),
            ];
            for (label, key, request) in clipboard {
                if item(ui, label, key, true) {
                    self.grab = true;
                    ui.ctx().send_viewport_cmd(request);
                }
            }
            if item(ui, "Select all", crate::shortcuts::mac_or("Ctrl+A", "Cmd+A"), true) {
                self.press(Key::A, Modifiers::COMMAND);
            }
            if !page.code {
                return;
            }
            separator(ui);
            let named = name_at(page, head);
            let asks = [
                ("Go to definition", Shortcut::Definition, Ask::Define { at: head }),
                ("Find uses", Shortcut::Uses, Ask::Uses { at: head }),
            ];
            for (label, key, ask) in asks {
                if item(ui, label, &key.label(ui.ctx()), named.is_some()) {
                    self.asks.push(ask);
                }
            }
            if item(ui, "Rename…", &Shortcut::Rename.label(ui.ctx()), named.is_some()) {
                self.press(Key::F2, Modifiers::NONE);
            }
            let line = page.lines.range(&page.text, page.lines.of(head));
            let here = |p: &Problem| p.range.start <= line.end && line.start <= p.range.end;
            let fixable = page.problems.iter().any(|p| p.fix.is_some() && here(p));
            if item(ui, "Fix problem…", &Shortcut::Fix.label(ui.ctx()), fixable) {
                self.press(Key::Period, Modifiers::COMMAND);
            }
            separator(ui);
            if item(ui, "Toggle comment", &Shortcut::Comment.label(ui.ctx()), true) {
                self.press(Key::Slash, Modifiers::COMMAND);
            }
            if item(ui, "Format file", &Shortcut::Format.label(ui.ctx()), true) {
                self.asks.push(Ask::Format);
            }
        });
        let _ = ui;
    }
}
