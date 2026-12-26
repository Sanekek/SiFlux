//! Compact schematic terminals. The complete catalog stays available to the inspector and validator.
use super::{supply::RAILS, *};

pub(super) type Slots = BTreeMap<String, i8>;
/// Between two pins. With the middle of the board on the grid, all its pins are.
const PITCH: f32 = GRID;
const MIN_ROWS: usize = 5;

pub(super) fn visible(g: &Value, info: &Value) -> BTreeSet<String> {
    // The keys of old manual placements still express which unused pins to show.
    let mut names = if let Some(saved) = g["board_slots"].as_object() {
        saved.keys().cloned().collect()
    } else {
        RAILS
            .into_iter()
            .filter(|rail| info["pins"]["uno"].as_array().is_some_and(|list| list.iter().any(|v| v == rail)))
            .map(String::from)
            .collect::<BTreeSet<_>>()
    };
    for wire in g["wires"].as_array().into_iter().flatten() {
        for pin in wire.as_array().into_iter().flatten() {
            if let Some(name) = pin.as_str().and_then(|s| s.strip_prefix("uno.")) {
                if let Some(alias) = info["pin_aliases"][name].as_str() {
                    names.remove(alias);
                }
                names.insert(name.into());
            }
        }
    }
    names
}

pub(super) fn order(info: &Value, name: &str) -> (usize, u8) {
    if let Some(i) = RAILS.iter().position(|&rail| name == rail) {
        return (0, i as u8);
    }
    // RX and TX come after the numbers.
    let name = printed(info, name);
    let number = name.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(u8::MAX);
    (if name.starts_with('A') { 2 } else { 1 }, number)
}

fn pin_y(row: usize) -> f32 {
    (row as f32 - 2.) * PITCH
}

fn bottom(rows: usize) -> f32 {
    pin_y(rows - 1) + 22.
}

// Compare orthogonal distances in board coordinates. A lead on the far side
// must clear the top or bottom before it can come back around the body.
fn distance(side: f32, y: f32, peer: Vec2, half: Vec2, bottom: f32) -> f32 {
    let x = half.x + crate::canvas::route::PITCH;
    let dx = side * peer.x - x;
    let dy = if dx >= 0. {
        (peer.y - y).abs()
    } else {
        let top = -half.y - crate::canvas::route::PITCH;
        (y - top + (peer.y - top).abs()).min(bottom - y + (peer.y - bottom).abs())
    };
    dx.abs() + dy
}

// A family occupies a continuous range in each column, with the low numbers
// on the left. Once the other families are placed, only try digital splits
// that fit the remaining capacity. Dense layouts have at most two such splits.
fn splits([supplies, digital, analog, ground]: [usize; 4], rows: usize) -> Vec<[usize; 4]> {
    let total = supplies + digital + analog + ground;
    let mut choices = vec![];
    // Prefer supplies, ground and analog on the left and digital on the right on ties.
    for power in (0..=supplies).rev() {
        for gnd in (0..=ground).rev() {
            for a in (0..=analog).rev() {
                let occupied = power + gnd + a;
                if occupied <= rows {
                    let min = total.saturating_sub(rows + occupied);
                    let max = (rows - occupied).min(digital);
                    choices.extend((min..=max).map(|d| [power, d, a, gnd]));
                }
            }
        }
    }
    choices
}

fn arrange(
    names: &BTreeSet<String>,
    g: &Value,
    info: &Value,
    diagram: &Diagram,
    mid: Pos2,
    angle: u64,
    half: Vec2,
) -> Slots {
    let rows = names.len().div_ceil(2).max(MIN_ROWS);
    let mut groups = [vec![], vec![], vec![], vec![]];
    let mut pins: Vec<_> = names.iter().map(String::as_str).collect();
    pins.sort_by_cached_key(|name| order(info, name));
    for (i, name) in pins.iter().enumerate() {
        groups[if *name == "GND" { 3 } else { order(info, name).0 }].push(i);
    }
    let local = |p: Pos2| rotate(p - mid, (360 - angle) % 360);
    let index = |s: &str| s.strip_prefix("uno.").and_then(|n| pins.iter().position(|&p| p == n));
    let mut peers = vec![vec![]; pins.len()];
    let mut jumpers = vec![];
    for wire in g["wires"].as_array().into_iter().flatten() {
        for i in 0..2 {
            if let Some(p) = wire[i].as_str().and_then(index)
                && let Some(other) = wire[1 - i].as_str()
            {
                if let Some(q) = index(other) {
                    if p < q {
                        jumpers.push((p, q));
                    }
                } else if let Some(&(pt, dir)) = diagram.pins.get(other) {
                    peers[p].push(local(pt + dir * crate::canvas::route::PITCH));
                }
            }
        }
    }
    let bottom = bottom(rows) + crate::canvas::route::PITCH;
    let mut blocked = vec![[false; 2]; rows];
    for (row, exits) in blocked.iter_mut().enumerate() {
        for (col, side) in [-1., 1.].into_iter().enumerate() {
            let pt = mid + rotate(vec2(side * half.x, pin_y(row)), angle);
            let end = pt + rotate(vec2(side * crate::canvas::route::PITCH, 0.), angle);
            let lead = Rect::from_two_pos(pt, end).expand(6.);
            exits[col] = diagram.parts.iter().any(|(id, part)| id != "uno" && lead.intersects(part.body()));
        }
    }

    let mut best = f32::INFINITY;
    let mut result = vec![];
    let mut slots = vec![0i8; pins.len()];
    for left in splits(groups.each_ref().map(Vec::len), rows) {
        let mut cost = 0.;
        for (group, split) in groups.iter().zip(left) {
            if split > 0 && split < group.len() {
                // Prefer one continuous bank. When a bank must wrap,
                // favor similar column lengths over a short orphaned tail.
                let imbalance = split.abs_diff(group.len() - split);
                cost += PITCH * (5. + 4. * imbalance.min(2) as f32);
            }
        }
        for (col, side) in [-1i8, 1].into_iter().enumerate() {
            let column = groups
                .iter()
                .zip(left)
                .flat_map(|(group, split)| if col == 0 { &group[..split] } else { &group[split..] });
            let mut last = None;
            for (row, &i) in column.enumerate() {
                let row = if pins[i] == "GND" { rows - 1 } else { row };
                slots[i] = side * (row as i8 + 1);
                if blocked[row][col] {
                    cost += if peers[i].is_empty() { PITCH } else { 10_000. };
                }
                let y = pin_y(row);
                for &peer in &peers[i] {
                    cost += distance(f32::from(side), y, peer, half, bottom);
                }
                // Reversed destinations on the same edge tend to cross.
                if let [peer] = peers[i].as_slice()
                    && peer.x * f32::from(side) > half.x
                {
                    if last.is_some_and(|prev| prev > peer.y) {
                        cost += PITCH;
                    }
                    last = Some(peer.y);
                }
            }
        }
        for &(p, q) in &jumpers {
            let (s, t) = (slots[p], slots[q]);
            let y = pin_y(s.unsigned_abs() as usize - 1);
            let peer = vec2(
                f32::from(t.signum()) * (half.x + crate::canvas::route::PITCH),
                pin_y(t.unsigned_abs() as usize - 1),
            );
            cost += distance(f32::from(s.signum()), y, peer, half, bottom);
        }
        if cost < best {
            best = cost;
            result.clone_from(&slots);
        }
    }
    pins.into_iter().map(str::to_owned).zip(result).collect()
}

pub(super) fn geometry(
    g: &Value,
    info: &Value,
    diagram: &Diagram,
    mid: Pos2,
    angle: u64,
) -> (Rect, Vec<(String, crate::canvas::route::Port)>) {
    let half = symbol::offset(g["parts"]["uno"].as_str().unwrap_or_default());
    let slots = arrange(&visible(g, info), g, info, diagram, mid, angle, half);
    layout(slots, mid, angle, half)
}

fn layout(slots: Slots, mid: Pos2, angle: u64, half: Vec2) -> (Rect, Vec<(String, crate::canvas::route::Port)>) {
    let rows = slots.values().map(|v| v.unsigned_abs() as usize).max().unwrap_or_default().max(MIN_ROWS);
    let at = |x, y| mid + rotate(vec2(x, y), angle);
    let bounds = Rect::from_two_pos(at(-half.x, -half.y), at(half.x, bottom(rows)));
    let pins = slots
        .into_iter()
        .map(|(name, row)| {
            let side = f32::from(row.signum());
            let pt = at(side * half.x, pin_y(row.unsigned_abs() as usize - 1));
            (format!("uno.{name}"), (pt, rotate(vec2(side, 0.), angle)))
        })
        .collect();
    (bounds, pins)
}

fn title(kind: &str) -> &str {
    match embedded_lab::desktop::wiring_board(kind).unwrap_or(kind) {
        "uno" => "Uno Rev3",
        "mega2560" => "Mega 2560",
        "mega1280" => "Mega 1280",
        "nano" => "Nano",
        "nano-old" => "Nano · old",
        "nano168" => "Nano 168",
        "leonardo" => "Leonardo",
        "micro" => "Micro",
        "pro" => "Pro 328 · 16 MHz",
        "pro328-8" => "Pro 328 · 8 MHz",
        "pro168" => "Pro 168 · 16 MHz",
        "pro168-8" => "Pro 168 · 8 MHz",
        "mini" => "Mini 328",
        "mini168" => "Mini 168",
        "diecimila" => "Diecimila 328",
        "diecimila168" => "Diecimila 168",
        "lilypad" => "LilyPad 328",
        "lilypad168" => "LilyPad 168",
        "fio" => "Fio",
        "nodemcu-32s" => "NodeMCU-32S",
        "lolin32" => "LOLIN32",
        "esp32" => "ESP32",
        "esp32c3" => "ESP32-C3",
        "esp32s2" => "ESP32-S2",
        "esp32s3" => "ESP32-S3",
        "esp32c6" => "ESP32-C6",
        "esp32cam" => "ESP32-CAM",
        "esp32doit-devkit-v1" => "DOIT ESP32 V1",
        "c3-supermini" => "C3 SuperMini",
        "c6-supermini" => "C6 SuperMini",
        "xiao-c3" => "XIAO C3",
        "xiao-c6" => "XIAO C6",
        "xiao-s3" => "XIAO S3",
        "nano-esp32" => "Nano ESP32",
        "nodemcu" => "NodeMCU",
        "d1-mini" => "D1 mini",
        "esp8266" => "ESP8266",
        id => id,
    }
}

pub(super) fn draw(p: &Painter, view: paint::View, part: &geometry::Part, kind: &str, blue: f32) {
    let ink = NAME.lerp_to_gamma(SELECTED_INK, blue);
    let line = rgb(0xa5afb8).lerp_to_gamma(SELECTED_SYMBOL, blue);
    let z = view.z;
    let half = symbol::offset(kind);
    let pt = |x, y| view.point(part.mid + rotate(vec2(x, y), part.angle));
    let inset = rotate(vec2(18., 0.), part.angle).abs();
    let body = view.rect(part.bounds.shrink2(inset));
    p.rect(body, 0., rgb(0x1d1f22), Stroke::new(1.5 * z, line), StrokeKind::Middle);
    let header = Rect::from_two_pos(pt(-half.x + 19., 1. - half.y), pt(half.x - 19., 37. - half.y));
    p.rect_filled(header, 0., rgb(0x2b2f34));
    let vertical = !part.angle.is_multiple_of(180);
    let angle = if vertical { -std::f32::consts::FRAC_PI_2 } else { 0. };
    let width = if vertical { header.height() } else { header.width() };
    let label = title(kind);
    let font = (14. * z).max(10.).min(width / (label.len() as f32 * 0.65 + 0.5));
    let name = p.layout_no_wrap(label.into(), FontId::monospace(font), ink);
    let origin = header.center() - emath::Rot2::from_angle(angle) * name.size() * 0.5;
    p.add(epaint::TextShape::new(origin, name, ink).with_angle(angle));
}

pub(super) struct Picker {
    query: String,
    row: usize,
    focus: bool,
}

impl Picker {
    pub(super) fn new() -> Self {
        Self { query: String::new(), row: 0, focus: true }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        info: &Value,
        slots: &BTreeSet<String>,
        pending: Option<&str>,
    ) -> Option<(String, bool)> {
        let kind = info["graph"]["parts"]["uno"].as_str().unwrap_or_default();
        let profile = embedded_lab::desktop::wiring_board(kind).unwrap_or_default();
        ui.set_width((ui.ctx().content_rect().width() - 50.).clamp(220., 360.));
        ui.strong(format!("Add pin · {}", title(kind)));
        if let Some(from) = pending {
            ui.label(format!("Connect from {}", called(info, from)));
        }
        let id = ui.make_persistent_id("pin-search");
        let mut step = 0;
        let mut choose = false;
        let mut keep_open = ui.input(|i| i.modifiers.shift);
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                step = i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
                if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                    choose = true;
                    keep_open = true;
                } else {
                    choose = i.consume_key(Modifiers::NONE, Key::Enter);
                }
            });
        }
        let search =
            search_field(ui, id, &mut self.query, "Search pins or functions…", vec2(ui.available_width(), 34.));
        if self.focus {
            search.request_focus();
            self.focus = ui.is_sizing_pass();
        }
        let reveal = search.changed() || step != 0;
        if search.changed() {
            self.row = 0;
        }
        let query = self.query.trim().to_ascii_uppercase();
        let mut matches = vec![];
        // The pin with exactly this name, printed or not.
        let names = info["pin_names"].as_object();
        let exact = names.into_iter().flatten().find(|(_, name)| *name == &query).map_or(&query, |(pin, _)| pin);
        // An occupied exact match must never silently select another pin with the same prefix.
        let occupied =
            slots.contains(exact) || info["pin_aliases"][exact].as_str().is_some_and(|a| slots.contains(a));
        for name in info["pins"]["uno"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let alias = info["pin_aliases"][name].as_str();
            if slots.contains(name) || alias.is_some_and(|a| slots.contains(a)) {
                continue;
            }
            let detail = if name.starts_with('D') {
                alias.map_or_else(|| "Digital".into(), |a| format!("Digital · also {a}"))
            } else if name.starts_with('A') {
                let note = info["pin_notes"][name].as_str();
                alias.map_or_else(
                    || note.map_or_else(|| "Analog only".into(), |note| format!("Analog only · {note}")),
                    |d| format!("Analog · also {d}"),
                )
            } else if let Some(gpio) = name.strip_prefix("GPIO") {
                let n = gpio.parse().unwrap_or_default();
                let mut detail =
                    if embedded_lab::desktop::input_only_gpio(profile, n) { "Input only" } else { "Digital I/O" }
                        .to_owned();
                if let Some(cap) = embedded_lab::desktop::esp_adc_capability(profile, n) {
                    detail += &format!(" · ADC{} CH{}", cap.adc.unit, cap.adc.channel);
                    if cap.warning().is_some() {
                        detail += " · restricted";
                    }
                }
                if let Some(note) = info["pin_notes"][name].as_str() {
                    detail = note.into();
                }
                if printed(info, name) != name {
                    detail = format!("{name} · {detail}");
                }
                detail
            } else {
                "Power".into()
            };
            let shown = printed(info, name);
            if !occupied && (shown.contains(&query) || detail.to_ascii_uppercase().contains(&query)) {
                let starts = shown.starts_with(&query) || name.starts_with(&query);
                matches.push((name != exact, !starts, order(info, name), name, detail));
            }
        }
        matches.sort_unstable();
        self.row = self.row.saturating_add_signed(step).min(matches.len().saturating_sub(1));
        let mut result = None;
        let h = (ui.ctx().content_rect().height() - 220.).clamp(74., 300.);
        ScrollArea::vertical().max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
            if matches.is_empty() {
                if let Some(alias) = info["pin_aliases"][exact].as_str().filter(|a| slots.contains(*a)) {
                    ui.label(format!("{query} is already shown as {alias}."));
                } else if slots.contains(exact) {
                    ui.label(format!("{query} is already on the board."));
                } else if embedded_lab::desktop::flash_pin(kind, &query) {
                    ui.label(format!("The flash memory of this board needs {query}."));
                } else {
                    ui.label("No unused pins match.");
                }
            }
            for (i, (_, _, _, name, detail)) in matches.iter().enumerate() {
                let selected = self.row == i;
                let row = ui.add_sized(
                    [ui.available_width(), 27.],
                    choice(selected, printed(info, name)).right_text(detail.as_str()).truncate(),
                );
                if reveal && selected {
                    row.scroll_to_me_animation(None, style::ScrollAnimation::none());
                }
                if row.clicked() || choose && selected {
                    result = Some(((*name).to_owned(), keep_open && pending.is_none()));
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.weak(if pending.is_some() {
                "↑ ↓  Select   Enter  Connect"
            } else {
                "Enter  Add   Shift  Keep open"
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    ui.close()
                }
            });
        });
        if result.is_some() {
            search.surrender_focus();
        }
        result
    }
}

impl Canvas {
    pub(super) fn arrange_pins(&self, names: &BTreeSet<String>, g: &Value) -> Slots {
        let board = &self.diagram.parts["uno"];
        let half = symbol::offset(g["parts"]["uno"].as_str().unwrap_or_default());
        arrange(names, g, &self.info, &self.diagram, board.mid, board.angle, half)
    }

    pub(super) fn set_pin_visible(&mut self, g: &mut Value, name: &str, show: bool) {
        let mut names = visible(g, &self.info);
        let mut next = g.clone();
        if show {
            names.insert(name.to_owned());
            if let Some(from) = self.pending.as_deref() {
                wire(&mut next, from, &format!("uno.{name}"));
            }
        } else {
            names.remove(name);
        }
        next["board_slots"] = json!(self.arrange_pins(&names, &next));
        let board = &self.diagram.parts["uno"];
        // Shift-add batches share the original camera until the picker closes.
        let previous = self.reveal_pin.as_ref().map_or(board.bounds, |(_, bounds)| *bounds);
        self.commit(g, next);
        if show && self.error.is_empty() {
            self.reveal_pin = Some((format!("uno.{name}"), previous));
        }
    }

    pub(crate) fn same_pin_catalog(&self, other: &Self) -> bool {
        self.info["pins"]["uno"] == other.info["pins"]["uno"]
            && self.info["pin_aliases"] == other.info["pin_aliases"]
    }

    /// Whether a dialog of the wiring is open.
    pub(crate) fn asks(&self) -> bool {
        self.picker.is_some() || self.arranger.is_some()
    }

    pub(super) fn pin_dialog(&mut self, ctx: &Context, g: &mut Value) {
        let Some(mut picker) = self.picker.take() else { return };
        let slots = visible(g, &self.info);
        let response = Modal::new(Id::new("board-pin-picker"))
            .show(ctx, |ui| picker.show(ui, &self.info, &slots, self.pending.as_deref()));
        if response.should_close() {
            self.pending = None;
        } else if let Some((pin, keep_open)) = response.inner {
            self.set_pin_visible(g, &pin, true);
            if keep_open && self.error.is_empty() {
                picker.query.clear();
                picker.focus = true;
                self.picker = Some(picker);
            }
        } else {
            self.picker = Some(picker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_defaults_and_slot_growth_for_every_profile() {
        for p in embedded_lab::desktop::all_boards() {
            let Some(kind) = embedded_lab::desktop::wiring_kind(p.id) else { continue };
            let mut g = json!({"version":2,"parts":{"uno":kind},"layout":{"uno":[0,0]},"wires":[]});
            let mut canvas = Canvas::load(&g).unwrap();
            let before = canvas.diagram.clone();
            assert_eq!(before.parts["uno"].bounds.size(), vec2(200., 152.));
            assert_eq!(before.pins.len(), if embedded_lab::desktop::low_voltage(&kind) { 2 } else { 3 });
            let names = canvas.info["pins"]["uno"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .filter(|n| order(&canvas.info, n).0 == 1)
                .take(11 - before.pins.len())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            for name in names.iter().rev() {
                canvas.set_pin_visible(&mut g, name, true);
                assert!(canvas.error.is_empty(), "{}", canvas.error);
                let count = canvas.diagram.pins.len();
                assert_eq!(canvas.diagram.parts["uno"].bounds.height(), if count <= 10 { 152. } else { 172. });
            }
            let mut sorted = names.clone();
            sorted.sort_by_key(|n| order(&canvas.info, n));
            let mut displayed = names;
            displayed.sort_by_key(|n| {
                let p = canvas.diagram.pins[&format!("uno.{n}")].0;
                (p.x as i32, p.y as i32)
            });
            assert_eq!(displayed, sorted);
            assert_eq!(canvas.diagram.parts["uno"].bounds.height(), 172.);
            assert_eq!(canvas.diagram.pins, Canvas::load(&g).unwrap().diagram.pins);
            canvas.execute(&mut g, Command::Undo);
            assert_eq!(canvas.diagram.parts["uno"].bounds, before.parts["uno"].bounds);
        }
    }

    #[test]
    fn the_pins_are_on_the_grid_if_the_board_is() {
        for angle in [0, 90, 180, 270] {
            let g = json!({"version":2,"parts":{"uno":"AVR mega2560"},"layout":{"uno":[60,30]},"wires":[],
                "rotations":{"uno":angle},"board_slots":{"D2":1,"D3":2,"D4":3,"D5":4,"D6":5,"D7":6,
                "D8":7,"D9":8,"A0":9,"5V":10,"3V3":11,"GND":12}});
            let canvas = Canvas::load(&g).unwrap();
            assert_eq!(canvas.diagram.pins.len(), 12);
            for (pin, (at, _)) in &canvas.diagram.pins {
                assert_eq!(snap(at.to_vec2(), false), at.to_vec2(), "{pin} at {angle}°");
            }
        }
    }

    #[test]
    fn a_growing_board_pushes_parts_away_and_keeps_an_unplaced_alias() {
        let mut g = json!({"version":2,"parts":{"uno":"AVR mega2560","j":"Junction"},
            "layout":{"uno":[0,0],"j":[65,158]},"board_slots":{"A0":1,"D3":2,"D4":3,"D5":4,"D6":5,"D7":6,"D8":7,"D9":8,"D10":9,"D11":10},
            "wires":[["uno.D54","j.J"]]});
        let mut canvas = Canvas::load(&g).unwrap();
        assert!(!canvas.diagram.pins.contains_key("uno.A0"));

        let before = canvas.diagram.parts.clone();
        canvas.set_pin_visible(&mut g, "D53", true);
        assert!(canvas.error.is_empty());
        let now = &canvas.diagram.parts;
        assert!(
            now["uno"].bounds.intersects(before["j"].body()) && !now["uno"].bounds.intersects(now["j"].body())
        );
        assert_eq!(now["uno"].mid, before["uno"].mid);
        assert!(g["board_slots"]["D54"].is_number());
        assert!(g["board_slots"]["A0"].is_null());
        assert_eq!(g["wires"], json!([["j.J", "uno.D54"]]));
    }

    #[test]
    fn mixed_pin_families_ignore_old_manual_rows_and_add_order() {
        let mut g = json!({"version":2,"parts":{"uno":"AVR mega2560"},"layout":{"uno":[0,0]},"wires":[],
            "board_slots":{"D10":-80,"D2":4,"D5":-7,"D1":51,"D53":1,"D9":3,"A15":2,"A7":-3,"A0":-2,"GND":-4,"5V":-1}});
        let old = Canvas::load(&g).unwrap();
        let pins = &old.diagram.pins;
        assert_eq!(old.diagram.parts["uno"].bounds.height(), 172.);
        let rank = |pin: &str| {
            let pt = pins[&format!("uno.{pin}")].0;
            (pt.x as i32, pt.y as i32)
        };
        assert!(["D1", "D2", "D5", "D9", "D10", "D53"].map(rank).is_sorted());
        assert!(["A0", "A7", "A15"].map(rank).is_sorted());
        assert_eq!(rank("5V").1, 50);
        assert_eq!(rank("GND").1, 150);
        g["board_slots"] = json!({});
        let mut fresh = Canvas::load(&g).unwrap();
        for name in ["D53", "D1", "A7", "D5", "A0", "D2", "D10", "D9", "5V", "GND", "A15"] {
            fresh.set_pin_visible(&mut g, name, true);
        }
        assert_eq!(&fresh.diagram.pins, pins);
        fresh.set_pin_visible(&mut g, "D2", false);
        assert_eq!(fresh.diagram.parts["uno"].bounds.height(), 152.);
        fresh.execute(&mut g, Command::Undo);
        assert_eq!(&fresh.diagram.pins, pins);
    }

    #[test]
    fn peer_motion_reflows_preview_and_release_in_board_coordinates() {
        for angle in [0, 90, 180, 270] {
            let axis = rotate(Vec2::X, angle);
            let center = vec2(100., 90.);
            let mut g = json!({"version":2,"parts":{"uno":"ESP esp32","j":"Junction"},
                "layout":{"uno":[0,0],"j":position(center - axis * 280. - symbol::offset("Junction"))},
                "rotations":{"uno":angle},"board_slots":{"GPIO10":1},"wires":[["j.J","uno.GPIO10"]]});
            let mut canvas = Canvas::load(&g).unwrap();
            assert_eq!(canvas.diagram.pins["uno.GPIO10"].1, -axis);
            let start = canvas.diagram.parts["j"].mid;
            canvas.free = true;
            canvas.select(Selection::from(["j".to_owned()]));
            canvas.gesture = Some(Gesture::Move { start, anchor: start, turns: 0 });
            let end = start + axis * 560.;
            canvas.drag(&mut g, end, false);
            let preview = canvas.preview.as_ref().unwrap().diagram.pins.clone();
            assert_eq!(preview["uno.GPIO10"].1, axis);
            canvas.drag(&mut g, end, true);
            assert_eq!(canvas.diagram.pins, preview);
            assert_eq!(Canvas::load(&g).unwrap().diagram.pins, preview);
            canvas.execute(&mut g, Command::Undo);
            assert_eq!(canvas.diagram.pins["uno.GPIO10"].1, -axis);
        }
    }

    #[test]
    fn opposing_peers_get_direct_exits_and_avoid_an_obstruction() {
        let mut g = json!({"version":2,"parts":{"uno":"AVR mega2560","l":"Junction","r":"Junction"},
            "layout":{"uno":[0,0],"l":[-227,17],"r":[373,17]},"board_slots":{},
            "wires":[["l.J","uno.D1"],["r.J","uno.D10"]]});
        let mut canvas = Canvas::load(&g).unwrap();
        while canvas.routes.advance(&canvas.diagram) {}
        assert!(canvas.routes.paths.iter().all(|p| p.len() == 2));
        g["parts"]["block"] = json!("Junction");
        g["layout"]["block"] = json!([192, 17]);
        g["wires"] = json!([["r.J", "uno.D10"]]);
        let mut canvas = Canvas::load(&g).unwrap();
        assert_eq!(canvas.diagram.pins["uno.D10"].1, -Vec2::X);
        canvas.edit(&mut g, |_, next| next["wires"] = json!([]));
        assert!(canvas.diagram.pins.contains_key("uno.D10"));
        canvas.execute(&mut g, Command::Undo);
        assert_eq!(g["wires"], json!([["r.J", "uno.D10"]]));
    }

    #[test]
    fn batch_growth_keeps_a_visible_board_above_the_hint() {
        let mut g = json!({"version":2,"parts":{"uno":"AVR mega2560"},"layout":{"uno":[300,115]},"wires":[]});
        let mut canvas = Canvas::load(&g).unwrap();
        let ctx = Context::default();
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(600., 320.));
        canvas.zoom = 1. / view_fit(bounds);
        for n in 0..20 {
            canvas.set_pin_visible(&mut g, &format!("D{n}"), true);
        }
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let response = ui.interact(bounds, Id::new("board"), Sense::click_and_drag());
                let view = canvas.view(ui, bounds, &response);
                let rect = view.rect(canvas.diagram.parts["uno"].bounds);
                assert!(bounds.contains_rect(rect));
                assert!(rect.bottom() <= bounds.bottom() - 36.);
                assert_eq!(canvas.pin_accent.as_ref().unwrap().0, "uno.D19");
            });
        });
    }
}
