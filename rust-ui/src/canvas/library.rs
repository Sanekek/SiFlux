use super::{control::Bound, *};
use eframe::egui::text::{CCursor, CCursorRange};

fn help(kind: &str) -> &'static str {
    match kind {
        "LED" | "Diode" | "Schottky diode" => {
            "A is the anode, K the cathode. The Circuit tab uses a forward knee and series resistance. F5 requires a series resistor."
        }
        "RGB LED" => {
            "Three LEDs with a common cathode. Connect K to GND and each color you use through its own resistor to a digital pin. HIGH lights the color. F5 shows each color on or off, not PWM brightness."
        }
        "Zener diode" => {
            "Conducts from K to A above its Zener voltage. Use it with a series resistor. The Circuit tab calculates it anywhere, F5 only on analog inputs or on the switched side of a relay."
        }
        "Resistor" => "Pins 1 and 2 are interchangeable. Select a resistor to set its value.",
        "Potentiometer" => {
            "The Circuit tab moves W from terminal 1 to 2. Connect W to an AVR analog pin or click a wired ESP GPIO and choose Use ADC for live analogRead. Digital mode gives two states. On C3 the installed driver restricts ADC2 (GPIO5); the Circuit tab still calculates its voltage."
        }
        "Pushbutton" => {
            "Press to connect A and B. Active-low (open HIGH, closed LOW): return B to GND and use INPUT_PULLUP, or INPUT with a pull-up resistor to the logic supply. Active-high (open LOW, closed HIGH): return B to the logic supply and use INPUT with a pull-down resistor to GND; ESP can use INPUT_PULLDOWN except on classic GPIO34–39, which require external pulls in either direction. AVR has no internal pull-down."
        }
        "Buzzer" => {
            "The Circuit tab uses a 250 Ω load and highlights it at 2 V across + and −. It sounds during a run. Use the speaker in the bottom bar to mute or adjust the volume."
        }
        "Battery" => "Set its voltage. For F5 match the board’s pull-up supply.",
        "Fuse" => "The Circuit tab opens it above its current rating. F5 assumes an intact link.",
        "Slide switch" => {
            "C connects to 1 or to 2. Wire C to a digital pin and the ends to the logic supply and GND, or use C and one end like a switch."
        }
        "Limit switch" => "Closes while something pushes its lever. Wire it like a pushbutton.",
        "Reed switch" => "Closes while a magnet is near. Wire it like a switch.",
        "Tilt switch" => "Closes when it is tilted. Wire it like a switch.",
        "Thermistor" => {
            "NTC with B = 3950. Set its resistance at 25 °C, then vary the temperature. Use a divider on an analog input. A digital pin sees only cold or hot."
        }
        "Moisture sensor" => {
            "Drives OUT from VCC when dry to GND when wet. Wire VCC to the logic supply. Read it with analogRead, or with INPUT as dry or wet."
        }
        "Water sensor" => {
            "Drives OUT from GND when dry to VCC when wet. Wire VCC to the logic supply. Read it with analogRead, or with INPUT as dry or wet."
        }
        "Motion sensor" => {
            "PIR module. OUT is HIGH while something moves. Wire VCC to the logic supply and use INPUT."
        }
        "Obstacle sensor" => {
            "Infrared module. OUT is LOW while something is in front of it. Wire VCC to the logic supply and use INPUT."
        }
        "Touch sensor" => "OUT is HIGH while it is touched. Wire VCC to the logic supply and use INPUT.",
        "Distance sensor" => {
            "HC-SR04 ultrasonic module. Hold TRIG HIGH for 10 µs, then measure ECHO with pulseIn. About 58 µs are one centimeter. Give each its own digital pin, and wire VCC to the logic supply. Works on AVR boards."
        }
        "Servo" => {
            "Turns from 0 to 180° with the Servo library. Wire SIG to a digital pin and VCC to 5V. A real servo often needs its own supply. Works on AVR boards."
        }
        "Relay" => {
            "Module with a driver. HIGH on IN connects COM to NO, otherwise COM touches NC. Wire VCC to the supply. Give the load its own supply through COM, never a digital pin."
        }
        "DC motor" => {
            "Turns above about 1 V. A digital pin cannot power it, so switch it with a relay. Set the winding resistance for its current."
        }
        "Switch" => {
            "Closing connects A and B. Active-low (open HIGH, closed LOW): return B to GND and use INPUT_PULLUP, or INPUT with a pull-up resistor to the logic supply. Active-high (open LOW, closed HIGH): return B to the logic supply and use INPUT with a pull-down resistor to GND; ESP can use INPUT_PULLDOWN except on classic GPIO34–39, which require external pulls in either direction. AVR has no internal pull-down."
        }
        "Photoresistor" => {
            "Set the midpoint resistance, then vary the light in the Circuit tab. Use a divider on an AVR analog input or click a wired ESP GPIO and choose Use ADC for live light control. On C3 the installed driver restricts ADC2 (GPIO5); the Circuit tab still calculates its voltage."
        }
        "Ground" => "All wired Ground symbols share board GND. Connect a return wire here.",
        "Junction" => "Connect several wires to this point. Crossings alone do not connect.",
        "Inductor" => "Set its inductance. The Circuit tab plots its current under Over time.",
        _ => "Nonpolarized capacitor. Set its capacitance. The Circuit tab plots how it charges under Over time.",
    }
}

fn combo<T, S: AsRef<str>>(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    shown: &str,
    options: impl IntoIterator<Item = (T, S)>,
    editable: bool,
) -> Option<T> {
    let arrow = r.right_center() - vec2(8., 0.);
    let button = if editable { Rect::from_min_max(r.right_top() - vec2(20., 0.), r.max) } else { r };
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
        vec![arrow - vec2(4., 2.), arrow + vec2(4., -2.), arrow + vec2(0., 2.)],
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
    Popup::menu(&res).anchor(r).width(r.width()).frame(Frame::NONE.fill(FIELD).stroke(SEP)).show(|ui| {
        ui.set_width(r.width() - 2.);
        ui.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical().max_height(300.).show(ui, |ui| {
            for (option, label) in options {
                let s = label.as_ref();
                let (rect, entry) = ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::click());
                if entry.hovered() || s == shown {
                    ui.painter().rect_filled(rect, 0., rgb(0x484a4e));
                }
                text(ui.painter(), rect.left_center() + vec2(10., 0.), Align2::LEFT_CENTER, s, 13., INK);
                if entry.clicked() {
                    chosen = Some(option);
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
        output
            .state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(buf.chars().count()))));
        output.state.store(ui.ctx(), output.response.id);
    }
    if let Some(q) = property(kind) {
        let hint = q.hint(buf);
        let at = output.galley_pos + vec2(output.galley.size().x, 0.);
        child.painter().text(at, Align2::LEFT_TOP, hint, font, rgb(0x909297));
    }
    field_hover(child.painter(), r, &output.response);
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
        let kind =
            if edit.value { self.info["components"][&edit.id]["kind"].as_str().unwrap_or_default() } else { "" };
        let size =
            vec2((area.width() + 16.).max(if edit.value { 96. } else { 64. }), (area.height() + 8.).max(24.))
                .min(view.bounds.size() - Vec2::splat(4.));
        let r = Rect::from_center_size(area.center(), size);
        let r = Rect::from_min_size(
            r.min.clamp(view.bounds.min + Vec2::splat(2.), view.bounds.max - size - Vec2::splat(2.)),
            size,
        );
        ui.painter().rect(r, 3., FIELD, Stroke::new(1_f32, INK), StrokeKind::Inside);
        let response =
            field(ui, r.shrink(1.), &mut edit.text, kind, edit.focus, (14. * view.z).round().clamp(11., 20.), "");
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        let commit = !edit.focus
            && (response.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) || response.clicked_elsewhere());
        edit.focus = false;
        self.inline = Some(edit);
        if commit {
            self.finish_fields(g);
        }
    }
    pub fn finish_fields(&mut self, g: &mut Value) -> bool {
        if let Some(edit) = self.inline.take() {
            self.error.clear();
            if edit.value {
                let kind = self.info["components"][&edit.id]["kind"].as_str().unwrap_or_default().to_string();
                self.change_value(g, &kind, &edit.text)
            } else {
                self.rename(g, &edit.id, edit.text.trim())
            }
            return self.error.is_empty();
        }
        if let Some((bound, value)) = self.level.take() {
            self.error.clear();
            self.change_start(g, |start| control::moved(start, bound, value));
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
        Some((kind, if same { q.display(first) } else { String::new() }))
    }
    /// Where the selected parts start, if they are of one kind, and whether they all start alike.
    fn common_start(&self) -> Option<(&Value, Start, bool)> {
        let first = &self.info["components"][self.selected.first()?];
        let start = control::start(first)?;
        let mut same = true;
        for id in &self.selected {
            let component = &self.info["components"][id];
            if component["kind"] != first["kind"] {
                return None;
            }
            same &= component["control"] == first["control"];
        }
        Some((first, start, same))
    }
    /// How the selected parts start, and between which levels they move.
    fn start_rows(&mut self, ui: &mut Ui, g: &mut Value, row: Rect) {
        let Some((component, start, same)) = self.common_start() else { return };
        let kind = component["kind"].as_str().unwrap_or_default();
        let caption = |ui: &Ui, row: Rect, name: &str| {
            let at = row.left_center();
            let label = ui.painter().text(at, Align2::LEFT_CENTER, name, FontId::monospace(13.), INK);
            row.with_min_x(label.right() + 10.)
        };
        let Some(level) = Level::of(component) else {
            let states = control::states(kind);
            let shown = if same { states[usize::from(start == Start::On(true))] } else { "Mixed" };
            let rect = caption(ui, row, "Starts");
            if let Some(on) = combo(ui, rect, "start", shown, [(false, states[0]), (true, states[1])], false) {
                self.change_start(g, |_| Start::On(on));
            }
            return;
        };
        let range = row.translate(vec2(0., 44.));
        let first = caption(ui, row, "Starts at");
        let second = caption(ui, range, "Range");
        let (min, max) = second.split_left_right_at_fraction(0.5);
        text(ui.painter(), second.center(), Align2::CENTER_CENTER, "to", 13., MUTED);
        let limits = |a, b| if same { a..=b } else { level.low..=level.high };
        for (bound, rect, value, limits) in [
            (Bound::Start, first, level.start, limits(level.min, level.max)),
            (Bound::Min, min.with_max_x(min.right() - 15.), level.min, limits(level.low, level.max - 1)),
            (Bound::Max, max.with_min_x(max.left() + 15.), level.max, limits(level.min + 1, level.high)),
        ] {
            let editing = self.level.filter(|(edited, _)| *edited == bound).map(|(_, value)| value);
            let mut number = editing.unwrap_or(value);
            let mut field = DragValue::new(&mut number).range(limits).speed(0.5);
            field = if same || editing.is_some() {
                field.suffix(level.suffix())
            } else {
                field.custom_formatter(|_, _| "Mixed".into())
            };
            let id = ui.id().with(("level", bound as u8));
            let res = ui.push_id(id, |ui| ui.put(rect, field)).inner.on_hover_text(match bound {
                Bound::Start => "Where the part stands when a run or an analysis starts",
                Bound::Min => "The lowest level its slider reaches",
                Bound::Max => "The highest level its slider reaches",
            });
            if res.changed() {
                self.level = Some((bound, number));
            }
            if res.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.level = None;
            } else if self.level.is_some_and(|(edited, _)| edited == bound) && !res.has_focus() && !res.dragged() {
                self.finish_fields(g);
                return;
            }
        }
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
        let value_row = if self.common().is_some() { 44. } else { 0. };
        let extra = value_row
            + match self.common_start() {
                Some((_, Start::Level { .. }, _)) => 88.,
                Some(_) => 44.,
                None => 0.,
            };
        let bottom = bounds.bottom() - extra - 84. - tip.size().y;
        let area = Rect::from_min_max(
            pos2(bounds.left(), hint.rect.bottom() + 10.),
            pos2(bounds.right(), bottom.max(hint.rect.bottom() + 36.)),
        );
        ui.painter().rect(area, 0., FIELD, SEP, StrokeKind::Inside);
        let mut list = pane(ui, area.shrink(1.), "palette");
        scroll_style(&mut list);
        let mut add = None;
        let scroll =
            ScrollArea::vertical().scroll_bar_rect(list.max_rect().shrink2(vec2(0., 14.))).show(&mut list, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                let items = palette.as_array().map_or(&[][..], Vec::as_slice);
                for (i, item) in items.iter().enumerate() {
                    let kind = item.as_str().unwrap_or_default();
                    let (r, res) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click_and_drag());
                    if res.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::Grab);
                    }
                    if res.hovered() || i == self.library && res.has_focus() {
                        ui.painter().rect_filled(r, 0., rgb(0x303236));
                    }
                    if i == self.library {
                        ui.painter().vline(r.left() + 1., r.y_range(), Stroke::new(2_f32, INK));
                    }
                    symbol::icon(
                        ui.painter(),
                        r.left_center() + vec2(41., if symbol::low(kind) { -7. } else { 4. }),
                        kind,
                    );
                    text(ui.painter(), r.left_center() + vec2(75., -1.), Align2::LEFT_CENTER, kind, 13., INK);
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
                        || ui.is_enabled() && res.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                    {
                        add = Some(kind.to_owned());
                    }
                }
            });
        scroll_ends(&mut list, scroll, true);
        if let Some(kind) = add {
            self.edit(g, |canvas, next| canvas.add(next, &kind, canvas.slot(&kind), 0));
            self.reveal = true;
        }
        ui.painter().galley(area.left_bottom() + vec2(0., 10.), tip, MUTED);
        let row =
            Rect::from_min_size(pos2(bounds.left(), bounds.bottom() - 36. - extra), vec2(bounds.width(), 34.));
        text(ui.painter(), row.left_top() - vec2(0., 19.), Align2::LEFT_CENTER, "PROPERTIES", 13., INK);
        let entry = |id: &String| {
            let kind = self.info["components"][id]["kind"].as_str().unwrap_or_default();
            format!("{id} · {kind}")
        };
        let label = match self.selected.len() {
            0 => "Select a part".into(),
            1 => self.selected.first().map(entry).unwrap_or_default(),
            n => format!("{n} selected"),
        };
        if let Some(id) = combo(
            ui,
            row.with_max_x(row.right() - 79.),
            "part",
            &label,
            self.diagram.parts.keys().map(|id| (id, entry(id))),
            false,
        ) {
            self.select(Selection::from([id.clone()]));
        }
        let remove = Rect::from_min_size(row.right_top() + vec2(-69., 1.), vec2(69., 32.));
        let mut button = pane(ui, remove, "remove");
        if button
            .add_enabled(self.enabled(Command::Delete), Button::new("Remove").min_size(remove.size()))
            .on_hover_text("Remove selected parts and their wires · Delete")
            .clicked()
        {
            self.execute(g, Command::Delete)
        }
        self.start_rows(ui, g, row.translate(vec2(0., 44. + value_row)));
        if let Some((kind, shown)) = self.common()
            && let Some(q) = property(kind)
        {
            let kind = kind.to_owned();
            let row = row.translate(vec2(0., 44.));
            let label =
                ui.painter().text(row.left_center(), Align2::LEFT_CENTER, q.label, FontId::monospace(13.), INK);
            let rect = Rect::from_min_max(pos2((label.right() + 10.).min(row.right() - 52.), row.top()), row.max);
            let editable = kind != "LED";
            let choice = combo(
                ui,
                rect,
                "presets",
                if shown.is_empty() { "Mixed" } else { &shown },
                q.presets.iter().map(|&s| (s, s)),
                editable,
            );
            let mut change = choice.map(str::to_owned);
            if editable {
                let buf = self.field.get_or_insert_with(|| shown.clone());
                let res = field(
                    ui,
                    Rect::from_min_max(rect.min + vec2(8., 1.), rect.max - vec2(20., 1.)),
                    buf,
                    &kind,
                    false,
                    13.,
                    if shown.is_empty() { "Mixed" } else { q.presets[0] },
                );
                if ui.is_enabled() && res.lost_focus() {
                    if change.is_none() && *buf != shown && !ui.input(|i| i.key_pressed(Key::Escape)) {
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
