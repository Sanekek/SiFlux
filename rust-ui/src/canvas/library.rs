use super::*;
use eframe::egui::text::{CCursor, CCursorRange};

fn help(kind: &str) -> &'static str {
    match kind {
        "LED" | "Diode" => "A is the anode. The bar marks K, the cathode.",
        "Resistor" => "Pins 1 and 2 are interchangeable. Select a resistor to set its value.",
        "Potentiometer" => "Pins 1 and 2 are the ends of the resistor. W is the moving contact.",
        "Pushbutton" => "Normally open. Pressing the button connects A and B.",
        "Buzzer" => "The buzzer has a positive (+) and a negative (−) terminal.",
        "Battery" => "+ is the positive terminal. Select the battery to set its voltage.",
        "Fuse" => "The fuse opens above its current rating. Select it to set the rating.",
        "Switch" => "A toggle switch connects A and B when closed.",
        "Photoresistor" => "Resistance falls as light increases. Select it to set a nominal value.",
        "Ground" => "A ground reference. Wire its terminal to the Uno GND pin.",
        "Junction" => "Connect several wires to this point. Crossings alone do not connect.",
        "Inductor" => "The coil represents inductance, measured in henries.",
        _ => "The two plates represent a nonpolarized capacitor. Either pin can go first.",
    }
}

fn combo(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    shown: &str,
    options: &[String],
    editable: bool,
) -> Option<usize> {
    let arrow = r.right_center() - vec2(8., 0.);
    let button = if editable {
        Rect::from_min_max(r.right_top() - vec2(20., 0.), r.max)
    } else {
        r
    };
    let res = ui.interact(button, ui.id().with(id), Sense::click());
    let p = ui.painter();
    p.rect(
        r,
        3.,
        if res.hovered() { rgb(0x383a3d) } else { FIELD },
        Stroke::new(1_f32, rgb(0x454649)),
        StrokeKind::Inside,
    );
    p.add(Shape::convex_polygon(
        vec![
            arrow - vec2(4., 2.),
            arrow + vec2(4., -2.),
            arrow + vec2(0., 2.),
        ],
        rgb(0x929498),
        Stroke::NONE,
    ));
    if !editable {
        text(
            &p.with_clip_rect(r.shrink2(vec2(10., 0.)).intersect(ui.clip_rect())),
            r.left_center() + vec2(11., 0.),
            Align2::LEFT_CENTER,
            shown,
            13.,
            INK,
        );
    }
    let mut chosen = None;
    Popup::menu(&res)
        .anchor(r)
        .width(r.width())
        .frame(Frame::NONE.fill(FIELD).stroke(SEP))
        .show(|ui| {
            ui.set_width(r.width() - 2.);
            ui.spacing_mut().item_spacing.y = 0.;
            ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                for (i, s) in options.iter().enumerate() {
                    let (rect, entry) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::click());
                    if entry.hovered() || s == shown {
                        ui.painter().rect_filled(rect, 0., rgb(0x484a4e));
                    }
                    text(
                        ui.painter(),
                        rect.left_center() + vec2(10., 0.),
                        Align2::LEFT_CENTER,
                        s,
                        13.,
                        INK,
                    );
                    if entry.clicked() {
                        chosen = Some(i);
                        ui.close();
                    }
                }
            });
        });
    chosen
}

fn field(
    ui: &mut Ui,
    r: Rect,
    buf: &mut String,
    kind: &str,
    focus: bool,
    size: f32,
    placeholder: &str,
) -> Response {
    let mut child = pane(ui, r, "quantity");
    let font = FontId::monospace(size);
    let mut output = TextEdit::singleline(buf)
        .char_limit(32)
        .hint_text(placeholder)
        .font(font.clone())
        .desired_width(r.width())
        .min_size(r.size())
        .frame(false)
        .vertical_align(Align::Center)
        .margin(Margin::symmetric(4, 0))
        .show(&mut child);
    if focus {
        output.response.request_focus();
        output.state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(buf.chars().count()),
        )));
        output.state.store(ui.ctx(), output.response.id);
    }
    if let Some(q) = property(kind) {
        let hint = q.hint(buf);
        let at = output.galley_pos + vec2(output.galley.size().x, 0.);
        child
            .painter()
            .text(at, Align2::LEFT_TOP, hint, font, rgb(0x909297));
    }
    output.response
}
impl Canvas {
    pub(super) fn edit_label(&mut self, ui: &mut Ui, g: &mut Value, view: paint::View) {
        if view.bounds.width() <= 8. || view.bounds.height() <= 8. {
            self.inline = None;
            return;
        }
        let Some(mut edit) = self.inline.take() else {
            return;
        };
        let Some(part) = self.diagram.parts.get(&edit.id) else {
            return;
        };
        let area = view.rect(if edit.value { part.value } else { part.name });
        let kind = if edit.value {
            self.info["components"][&edit.id]["kind"]
                .as_str()
                .unwrap_or_default()
        } else {
            ""
        }
        .to_owned();
        let size = vec2(
            (area.width() + 16.).max(if edit.value { 96. } else { 64. }),
            (area.height() + 8.).max(24.),
        )
        .min(view.bounds.size() - Vec2::splat(4.));
        let r = Rect::from_center_size(area.center(), size);
        let r = Rect::from_min_size(
            r.min.clamp(
                view.bounds.min + Vec2::splat(2.),
                view.bounds.max - size - Vec2::splat(2.),
            ),
            size,
        );
        ui.painter()
            .rect(r, 3., FIELD, Stroke::new(1_f32, INK), StrokeKind::Inside);
        let response = field(
            ui,
            r.shrink(1.),
            &mut edit.text,
            &kind,
            edit.focus,
            (14. * view.z).round().clamp(11., 20.),
            "",
        );
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        if !edit.focus
            && (response.lost_focus()
                || ui.input(|i| i.key_pressed(Key::Enter))
                || response.clicked_elsewhere())
        {
            self.inline = Some(edit);
            self.finish_fields(g);
        } else {
            edit.focus = false;
            self.inline = Some(edit);
        }
    }
    pub fn finish_fields(&mut self, g: &mut Value) -> bool {
        if let Some(edit) = self.inline.take() {
            self.error.clear();
            if edit.value {
                let kind = self.info["components"][&edit.id]["kind"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.change_value(g, &kind, &edit.text)
            } else {
                self.rename(g, &edit.id, edit.text.trim())
            }
            return self.error.is_empty();
        }
        if let Some(text) = self.field.take()
            && let Some((kind, shown)) = self.common()
            && text != shown
        {
            let kind = kind.to_owned();
            self.error.clear();
            self.change_value(g, &kind, &text);
            return self.error.is_empty();
        }
        true
    }
    fn common(&self) -> Option<(&str, String)> {
        let first = &self.info["components"][self.selected.first()?];
        let kind = first["kind"].as_str()?;
        let q = property(kind)?;
        let mut same = true;
        for id in &self.selected {
            let component = &self.info["components"][id];
            if component["kind"] != kind {
                return None;
            }
            same &= first["value"] == component["value"];
        }
        Some((
            kind,
            if same {
                q.display(first)
            } else {
                String::new()
            },
        ))
    }
    pub fn tools(&mut self, ui: &mut Ui, g: &mut Value) {
        let bounds = ui.max_rect();
        let hint=ui.add(Label::new(RichText::new("Drag onto the schematic · R to rotate · Enter to place · Double-click a label to edit its value or name").size(12.).color(MUTED)).wrap());
        let palette = &self.info["palette"];
        let tip = ui.painter().layout(
            help(palette[self.library].as_str().unwrap_or_default()).into(),
            FontId::monospace(12.),
            MUTED,
            bounds.width(),
        );
        let extra = if self.common().is_some() { 44. } else { 0. };
        let bottom = bounds.bottom() - extra - 84. - tip.size().y;
        let area = Rect::from_min_max(
            pos2(bounds.left(), hint.rect.bottom() + 10.),
            pos2(bounds.right(), bottom.max(hint.rect.bottom() + 36.)),
        );
        ui.painter().rect(area, 0., FIELD, SEP, StrokeKind::Inside);
        let mut list = pane(ui, area.shrink(1.), "palette");
        scroll_style(&mut list);
        let mut add = None;
        let scroll = ScrollArea::vertical()
            .scroll_bar_rect(list.max_rect().shrink2(vec2(0., 14.)))
            .show(&mut list, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                let items = palette.as_array().map_or(&[][..], Vec::as_slice);
                for (i, item) in items.iter().enumerate() {
                    let kind = item.as_str().unwrap_or_default();
                    let (r, res) = ui.allocate_exact_size(
                        vec2(ui.available_width(), 42.),
                        Sense::click_and_drag(),
                    );
                    if res.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::Grab);
                    }
                    if res.hovered() || i == self.library && res.has_focus() {
                        ui.painter().rect_filled(r, 0., rgb(0x303236));
                    }
                    if i == self.library {
                        ui.painter()
                            .vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, INK));
                    }
                    symbol::icon(
                        ui.painter(),
                        r.left_center() + vec2(41., if kind == "Potentiometer" { -7. } else { 4. }),
                        kind,
                    );
                    text(
                        ui.painter(),
                        r.left_center() + vec2(75., -1.),
                        Align2::LEFT_CENTER,
                        kind,
                        13.,
                        INK,
                    );
                    if res.clicked() || res.drag_started() {
                        self.library = i;
                        res.request_focus();
                    }
                    if res.drag_started() {
                        self.placement = Some((kind.into(), 0));
                    }
                    if res.has_focus() && ui.is_enabled() {
                        let step = ui.input_mut(|i| {
                            i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                                - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize
                        });
                        if step != 0 {
                            self.library = i.saturating_add_signed(step).min(items.len() - 1);
                            res.surrender_focus();
                            ui.data_mut(|d| d.insert_temp(Id::new("focus-part"), self.library));
                            ui.ctx().request_repaint();
                        }
                    }
                    if ui.data(|d| d.get_temp::<usize>(Id::new("focus-part"))) == Some(i) {
                        res.request_focus();
                        res.scroll_to_me(None);
                        ui.data_mut(|d| d.remove::<usize>(Id::new("focus-part")));
                    }
                    if res.double_clicked()
                        || ui.is_enabled()
                            && res.has_focus()
                            && ui.input(|i| i.key_pressed(Key::Enter))
                    {
                        add = Some(kind.to_owned());
                    }
                }
            });
        scroll_ends(&mut list, scroll, true);
        if let Some(kind) = add {
            let mut next = g.clone();
            self.add(&mut next, &kind, self.slot(&kind), 0);
            self.commit(g, next);
            self.reveal = true;
        }
        ui.painter()
            .galley(area.left_bottom() + vec2(0., 10.), tip, MUTED);
        let row = Rect::from_min_size(
            pos2(bounds.left(), bounds.bottom() - 36. - extra),
            vec2(bounds.width(), 34.),
        );
        text(
            ui.painter(),
            row.left_top() - vec2(0., 19.),
            Align2::LEFT_CENTER,
            "PROPERTIES",
            13.,
            INK,
        );
        let ids: Vec<_> = self.diagram.parts.keys().cloned().collect();
        let entries: Vec<_> = ids
            .iter()
            .map(|id| {
                format!(
                    "{id} · {}",
                    self.info["components"][id]["kind"]
                        .as_str()
                        .unwrap_or_default()
                )
            })
            .collect();
        let label = match self.selected.len() {
            0 => "Select a part".into(),
            1 => ids
                .iter()
                .position(|id| self.selected.contains(id))
                .map(|n| entries[n].clone())
                .unwrap_or_default(),
            n => format!("{n} selected"),
        };
        if let Some(i) = combo(
            ui,
            Rect::from_min_max(row.min, row.max - vec2(79., 0.)),
            "part",
            &label,
            &entries,
            false,
        ) {
            self.select(Selection::from([ids[i].clone()]));
        }
        let remove = Rect::from_min_size(row.right_top() + vec2(-69., 1.), vec2(69., 32.));
        let mut button = pane(ui, remove, "remove");
        if button
            .add_enabled(
                self.enabled(Command::Delete),
                Button::new("Remove").min_size(remove.size()),
            )
            .on_hover_text("Remove selected parts and their wires · Delete")
            .clicked()
        {
            self.execute(g, Command::Delete)
        }
        if extra > 0.
            && let Some((kind, shown)) = self.common()
            && let Some(q) = property(kind)
        {
            let kind = kind.to_owned();
            let row = row.translate(vec2(0., 44.));
            let label = ui.painter().text(
                row.left_center(),
                Align2::LEFT_CENTER,
                q.label,
                FontId::monospace(13.),
                INK,
            );
            let rect = Rect::from_min_max(
                pos2((label.right() + 10.).min(row.right() - 52.), row.top()),
                row.max,
            );
            let options: Vec<_> = q.presets.iter().map(|s| s.to_string()).collect();
            let editable = kind != "LED";
            let choice = combo(
                ui,
                rect,
                "presets",
                if shown.is_empty() { "Mixed" } else { &shown },
                &options,
                editable,
            );
            let mut change = choice.map(|i| options[i].clone());
            if editable {
                let buf = self.field.get_or_insert_with(|| shown.clone());
                let res = field(
                    ui,
                    Rect::from_min_max(rect.min + vec2(8., 1.), rect.max - vec2(20., 1.)),
                    buf,
                    &kind,
                    false,
                    13.,
                    if shown.is_empty() {
                        "Mixed"
                    } else {
                        q.presets[0]
                    },
                );
                if ui.is_enabled() && res.lost_focus() {
                    if change.is_none()
                        && *buf != shown
                        && !ui.input(|i| i.key_pressed(Key::Escape))
                    {
                        change = Some(buf.clone())
                    }
                    self.field = None;
                }
            }
            if let Some(s) = change {
                self.change_value(g, &kind, &s)
            }
        }
    }
}
