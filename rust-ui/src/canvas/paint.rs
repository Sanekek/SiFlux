use super::*;

#[derive(Clone, Copy)]
pub(super) struct View {
    pub bounds: Rect,
    pub z: f32,
    pub zero: Pos2,
}
impl View {
    pub fn point(self, p: Pos2) -> Pos2 {
        self.zero + p.to_vec2() * self.z
    }
    pub fn local(self, p: Pos2) -> Pos2 {
        ((p - self.zero) / self.z).to_pos2()
    }
    pub fn rect(self, r: Rect) -> Rect {
        Rect::from_min_max(self.point(r.min), self.point(r.max))
    }
    pub(super) fn routing(self, p: &Painter) {
        text(
            p,
            self.bounds.right_top() + vec2(-10., 8.),
            Align2::RIGHT_TOP,
            "Routing…",
            12.,
            MUTED,
        );
        p.ctx().request_repaint();
    }
    pub(super) fn grid(self, p: &Painter) {
        let bounds = self.bounds;
        let center = self.zero;
        let z = self.z;
        p.rect_filled(bounds, 0., PAPER);
        let grid = 20. * z * (3. / (20. * z)).ceil();
        // One mesh keeps single-pixel grid dots crisp even when zoomed out.
        let mut dots = Mesh::default();
        let scale = p.ctx().pixels_per_point();
        let mut x = bounds.left() + (center.x - bounds.left()).rem_euclid(grid);
        while x < bounds.right() {
            let mut y = bounds.top() + (center.y - bounds.top()).rem_euclid(grid);
            while y < bounds.bottom() {
                let pixel = pos2((x * scale).floor() / scale, (y * scale).floor() / scale);
                dots.add_colored_rect(
                    Rect::from_min_size(pixel, Vec2::splat(1. / scale)),
                    rgb(0x43464b),
                );
                y += grid;
            }
            x += grid;
        }
        p.add(dots);
    }
}
impl Canvas {
    pub(super) fn render(
        &self,
        p: &Painter,
        view: View,
        pointer: Option<Pos2>,
        sample: u32,
        overlay: Option<&review::Overlay>,
    ) {
        let z = view.z;
        let (diagram, routes) = if let Some((_, d, r)) = &self.preview {
            (d, r)
        } else {
            (&self.diagram, &self.routes)
        };
        let hovered = pointer.and_then(|pt| diagram.hit(pt));
        let mut connected = BTreeSet::new();
        let ghosts = overlay.is_some_and(|layer| layer.removed);
        let wire_color = |pair: &[String; 2]| {
            if pair.iter().any(|p| p == "uno.GND") {
                rgb(0x939ca6)
            } else if pair.iter().any(|p| p == "uno.5V" || p == "uno.3V3") {
                rgb(0xd7998c)
            } else {
                rgb(0x93b3c6)
            }
        };
        if let Some(layer) = overlay.filter(|layer| layer.removed) {
            for &index in &layer.wires {
                let points: Vec<_> = routes.paths[index]
                    .iter()
                    .map(|&pt| view.point(pt))
                    .collect();
                if points.len() >= 2 {
                    let color = wire_color(&diagram.wires[index]);
                    p.add(Shape::line(points.clone(), Stroke::new(7. * z, PAPER)));
                    p.add(Shape::line(
                        points.clone(),
                        Stroke::new(4.8 * z, review::REMOVED),
                    ));
                    p.add(Shape::line(points.clone(), Stroke::new(2. * z, PAPER)));
                    p.add(Shape::line(
                        points,
                        Stroke::new(2. * z, color.gamma_multiply(0.2)),
                    ));
                }
            }
        } else {
            for pair in &diagram.wires {
                connected.extend(pair);
            }
            for highlight in [false, true] {
                for (index, (pair, path)) in diagram.wires.iter().zip(&routes.paths).enumerate() {
                    let added = overlay.is_some_and(|layer| layer.wires.contains(&index));
                    if path.len() < 2
                        || highlight
                            != (self.pending.as_ref().is_some_and(|pin| pair.contains(pin))
                                || added)
                    {
                        continue;
                    }
                    let color = if highlight && !added {
                        GOLD
                    } else {
                        wire_color(pair)
                    };
                    let points: Vec<_> = path.iter().map(|&pt| view.point(pt)).collect();
                    p.add(Shape::line(points.clone(), Stroke::new(7. * z, PAPER)));
                    if added {
                        p.add(Shape::line(
                            points.clone(),
                            Stroke::new(4.8 * z, review::ADDED),
                        ));
                    }
                    p.add(Shape::line(points, Stroke::new(2. * z, color)));
                }
            }
            for (pin, at) in &routes.branches {
                p.circle_filled(
                    view.point(*at),
                    3.8 * z,
                    if self.pending.as_ref() == Some(pin) {
                        GOLD
                    } else {
                        rgb(0xb4c5ce)
                    },
                );
            }
            if let Some(start) = self.pending.as_ref().and_then(|id| diagram.pins.get(id))
                && let Some(end) = pointer
            {
                let to = hovered.as_ref().map_or(end, |id| diagram.pins[id].0);
                p.extend(Shape::dashed_line(
                    &[view.point(start.0), view.point(to)],
                    Stroke::new(1.5 * z, GOLD),
                    6. * z,
                    3. * z,
                ));
            }
        }
        let mut parts = p.clone();
        if ghosts {
            parts.set_opacity(0.30);
        }
        let p = &parts;
        let panel = &self.info["interactive"];
        for (id, part) in &diagram.parts {
            if let Some(layer) = overlay {
                if let Some(&accent) = layer.parts.get(id) {
                    let pad = if ghosts {
                        vec2(14., 11.)
                    } else {
                        vec2(10., 7.)
                    };
                    let r = view.rect(part.body().expand2(pad));
                    if ghosts {
                        p.rect_filled(r, 4. * z, Color32::from_rgba_unmultiplied(175, 25, 42, 140));
                        p.extend(Shape::dashed_line(
                            &[r.min, r.right_top(), r.max, r.left_bottom(), r.min],
                            Stroke::new(2. * z, accent),
                            8. * z,
                            4. * z,
                        ));
                    } else {
                        p.rect(
                            r,
                            4. * z,
                            accent.gamma_multiply(0.06),
                            Stroke::new(2. * z, accent.gamma_multiply(0.4)),
                            StrokeKind::Middle,
                        );
                    }
                } else if ghosts {
                    continue;
                }
            }
            let comp = &self.info["components"][id];
            let kind = comp["kind"].as_str().unwrap_or_default();
            let mid = view.point(part.mid);
            if self.selected.contains(id) {
                let r = view.rect(Rect::from_min_max(
                    part.bounds.min - vec2(7., 5.),
                    part.bounds.max + vec2(7., 6.),
                ));
                p.rect_filled(r, 0., Color32::from_rgba_unmultiplied(159, 190, 212, 14));
                p.extend(Shape::dashed_line(
                    &[r.min, r.right_top(), r.max, r.left_bottom(), r.min],
                    Stroke::new(z, rgb(0x8da8ba)),
                    4. * z,
                    2. * z,
                ));
            }
            let tint = match comp["value"]["color"].as_str() {
                Some("green") => rgb(0x92c9a6),
                Some("blue") => rgb(0x8dbceb),
                Some("amber") => rgb(0xf1bf76),
                Some("white") => rgb(0xf4f5f7),
                _ => rgb(0xeb9388),
            };
            let active = panel["outputs"][id]
                .as_u64()
                .is_some_and(|n| sample & (sample >> 16) & (1 << n) != 0)
                || panel["inputs"][id]["pin"]
                    .as_u64()
                    .is_some_and(|n| sample & 1 != 0 && sample & (1 << n) == 0);
            let uno = id == "uno";
            if kind != "Junction" {
                symbol::draw(
                    p,
                    mid,
                    if uno && part.pins.len() == 5 {
                        "kit"
                    } else {
                        kind
                    },
                    z,
                    part.angle,
                    active,
                    tint,
                );
            }
            if !uno && z * p.ctx().pixels_per_point() >= 0.58 {
                text(
                    p,
                    view.point(part.label.center()),
                    Align2::CENTER_CENTER,
                    &part.caption,
                    14. * z,
                    rgb(0xedeef0),
                );
            }
            for (name, (at, out)) in &part.pins {
                let pt = view.point(*at);
                let chosen = self.pending.as_ref() == Some(name);
                let color = if chosen { GOLD } else { rgb(0xd3d6da) };
                if uno {
                    p.line_segment(
                        [pt, pt - *out * 18. * z],
                        Stroke::new(2. * z, rgb(0xdadddf)),
                    );
                }
                if chosen || connected.contains(name) {
                    p.circle_filled(pt, 4.6 * z, color);
                } else {
                    p.circle(pt, 3.75 * z, PAPER, Stroke::new(1.7 * z, color));
                }
                if chosen || hovered.as_ref() == Some(name) {
                    p.circle_stroke(pt, 8.5 * z, Stroke::new(1.7 * z, color));
                }
                if z * p.ctx().pixels_per_point() >= 0.58 && !matches!(kind, "Ground" | "Junction")
                {
                    let shift = if uno {
                        -*out * 39.
                    } else if out.x == 0. {
                        vec2(14., 0.)
                    } else {
                        vec2(0., -14.)
                    };
                    let size = if uno && part.angle % 180 != 0 {
                        12.
                    } else {
                        14.
                    };
                    let ink = if uno { rgb(0xe3e5e8) } else { rgb(0xbdc1c6) };
                    text(
                        p,
                        pt + shift * z,
                        Align2::CENTER_CENTER,
                        name.split('.').next_back().unwrap_or_default(),
                        size * z,
                        ink.gamma_multiply(0.804),
                    );
                }
            }
        }
        if let Some(pt) = pointer {
            if let Some((kind, angle)) = &self.placement {
                let mut ghost = p.clone();
                ghost.set_opacity(0.8);
                symbol::draw(
                    &ghost,
                    view.point(snap(pt.to_vec2(), self.free).to_pos2()),
                    kind,
                    z,
                    *angle,
                    false,
                    rgb(0xeb9388),
                );
            } else if let Some(Gesture::Box { start, .. }) = self.gesture {
                p.rect(
                    view.rect(Rect::from_two_pos(start, pt)),
                    0.,
                    Color32::from_rgba_unmultiplied(115, 180, 225, 36),
                    Stroke::new(1_f32, rgb(0x98cbe8)),
                    StrokeKind::Middle,
                );
            } else if hovered.is_some() && self.gesture.is_none() {
                p.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
        }
    }
}
