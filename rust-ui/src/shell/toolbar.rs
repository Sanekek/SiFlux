//! Top bar: board, destination, build, run and upload controls.
use super::*;

/// Keys that fit on a button.
fn short(keys: &str) -> Option<&str> {
    (1..=6).contains(&keys.len()).then_some(keys)
}

#[derive(Clone, Copy)]
pub(super) enum ToolbarKind {
    Simulator,
    Upload,
    Stop,
}

pub(super) fn toolbar_secondary(
    ui: &mut Ui,
    p: &Painter,
    rect: Rect,
    id: &str,
    label: &str,
    show_icon: bool,
    enabled: bool,
) -> Response {
    let mut res = ui.interact(rect, ui.id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let down = enabled && res.is_pointer_button_down_on();
    let (fill, border, fg, icon_fg) = if !enabled {
        (rgb(0x1d1e21), rgb(0x2f3136), rgb(0x676a72), rgb(0x565960))
    } else if down {
        (rgb(0x2a2c31), rgb(0x5a5e66), Color32::WHITE, INK)
    } else if hot {
        (rgb(0x2f3237), rgb(0x4f5259), Color32::WHITE, INK)
    } else {
        (rgb(0x25272b), rgb(0x3b3d42), rgb(0xd7d9dd), rgb(0x9ea2ab))
    };
    p.rect(rect, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);
    if show_icon {
        let galley = p.layout_no_wrap(label.to_owned(), FontId::monospace(12.5), fg);
        let icon_w = 11.;
        let gap = 6.;
        let total = icon_w + gap + galley.size().x;
        let left = rect.center().x - total / 2.;
        paint_build_icon(p, pos2(left + icon_w / 2., rect.center().y), icon_fg);
        p.galley(pos2(left + icon_w + gap, rect.center().y - galley.size().y / 2.), galley, fg);
    } else {
        text(p, rect.center(), Align2::CENTER_CENTER, label, 12.5, fg);
    }
    res
}

#[allow(clippy::too_many_arguments)]
pub(super) fn toolbar_action(
    ui: &mut Ui,
    p: &Painter,
    rect: Rect,
    id: &str,
    kind: ToolbarKind,
    label: &str,
    shortcut: Option<&str>,
    enabled: bool,
) -> Response {
    let mut res = ui.interact(rect, ui.id().with(id), if enabled { Sense::click() } else { Sense::hover() });
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let down = enabled && res.is_pointer_button_down_on();
    let (fill, border, fg, icon_fg, kbd_fill, kbd_border, kbd_fg) = if !enabled {
        (rgb(0x1d1e21), rgb(0x2f3136), rgb(0x676a72), rgb(0x565960), rgb(0x232529), rgb(0x303237), rgb(0x60636b))
    } else {
        match kind {
            ToolbarKind::Simulator => (
                if down {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 51)
                } else if hot {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 61)
                } else {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 41)
                },
                if down {
                    SIM
                } else if hot {
                    Color32::from_rgba_unmultiplied(164, 184, 255, 199)
                } else {
                    Color32::from_rgba_unmultiplied(143, 168, 255, 133)
                },
                if hot { Color32::WHITE } else { rgb(0xeef2ff) },
                rgb(0x9ab2ff),
                Color32::from_rgba_unmultiplied(143, 168, 255, 41),
                Color32::from_rgba_unmultiplied(143, 168, 255, 71),
                rgb(0xc5d4ff),
            ),
            ToolbarKind::Upload => (
                if down {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 48)
                } else if hot {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 59)
                } else {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 38)
                },
                if down {
                    TEAL
                } else if hot {
                    Color32::from_rgba_unmultiplied(96, 228, 206, 199)
                } else {
                    Color32::from_rgba_unmultiplied(72, 212, 190, 133)
                },
                if hot { Color32::WHITE } else { rgb(0xe8fbf7) },
                rgb(0x5be0ca),
                Color32::from_rgba_unmultiplied(72, 212, 190, 38),
                Color32::from_rgba_unmultiplied(72, 212, 190, 71),
                rgb(0x9dece0),
            ),
            ToolbarKind::Stop => (
                if down {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 52)
                } else if hot {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 64)
                } else {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 41)
                },
                if down {
                    rgb(0xf57882)
                } else if hot {
                    Color32::from_rgba_unmultiplied(245, 120, 130, 204)
                } else {
                    Color32::from_rgba_unmultiplied(235, 97, 107, 140)
                },
                if hot { Color32::WHITE } else { rgb(0xffecef) },
                rgb(0xff7b85),
                Color32::from_rgba_unmultiplied(235, 97, 107, 41),
                Color32::from_rgba_unmultiplied(235, 97, 107, 74),
                rgb(0xffbcc2),
            ),
        }
    };
    p.rect(rect, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);

    let icon_center = pos2(rect.left() + 15., rect.center().y);
    match kind {
        ToolbarKind::Simulator => {
            p.add(Shape::convex_polygon(
                vec![icon_center + vec2(-3., -4.5), icon_center + vec2(4.5, 0.), icon_center + vec2(-3., 4.5)],
                icon_fg,
                Stroke::NONE,
            ));
        }
        ToolbarKind::Upload => {
            let stroke = Stroke::new(1.6_f32, icon_fg);
            p.line_segment([icon_center + vec2(0., 2.5), icon_center + vec2(0., -4.5)], stroke);
            p.line_segment([icon_center + vec2(-3.5, -1.), icon_center + vec2(0., -4.5)], stroke);
            p.line_segment([icon_center + vec2(3.5, -1.), icon_center + vec2(0., -4.5)], stroke);
            p.line_segment([icon_center + vec2(-4.5, 5.), icon_center + vec2(4.5, 5.)], stroke);
        }
        ToolbarKind::Stop => {
            p.rect_filled(Rect::from_center_size(icon_center, vec2(8.5, 8.5)), 1.5, icon_fg);
        }
    }

    let label_left = rect.left() + 26.;
    if let Some(key) = shortcut {
        let kbd_galley = p.layout_no_wrap(key.to_owned(), FontId::monospace(10.5), kbd_fg);
        let kbd_w = (kbd_galley.size().x + 10.).ceil();
        let kbd_rect =
            Rect::from_min_size(pos2(rect.right() - kbd_w - 7., rect.center().y - 8.5), vec2(kbd_w, 17.));
        p.rect(kbd_rect, 2., kbd_fill, Stroke::new(1_f32, kbd_border), StrokeKind::Inside);
        p.galley(kbd_rect.center() - kbd_galley.size() / 2., kbd_galley, kbd_fg);
        let label_rect =
            Rect::from_min_max(pos2(label_left, rect.top()), pos2(kbd_rect.left() - 4., rect.bottom()));
        text(&p.with_clip_rect(label_rect), label_rect.left_center(), Align2::LEFT_CENTER, label, 12.5, fg);
    } else {
        let label_rect = Rect::from_min_max(pos2(label_left, rect.top()), pos2(rect.right() - 8., rect.bottom()));
        text(&p.with_clip_rect(label_rect), label_rect.left_center(), Align2::LEFT_CENTER, label, 12.5, fg);
    }
    res
}

pub(super) fn paint_build_icon(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.45_f32, color);
    p.add(Shape::line(vec![center + vec2(-3.9, 0.3), center + vec2(-1.3, 3.0), center + vec2(4.0, -2.9)], stroke));
}

impl App {
    pub(super) fn header(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        let on_board = self.on_board;
        let (bg, edge) = if on_board { (rgb(0x1c2221), rgb(0x233330)) } else { (rgb(0x1e2026), rgb(0x292e3b)) };
        p.rect_filled(r, 0., bg);
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1_f32, edge));
        let compact_run = self.project.graph.is_some() || r.width() < 1020.;
        let narrow = r.width() < 920.;
        let added = self.board().family() == Family::Added;
        let ctrl_h = 26.;
        let ctrl_y = (r.top() + (r.height() - 1. - ctrl_h) / 2.).round();
        let wide_primary = (on_board || added && !self.saves_program()) && !compact_run;
        let run_width = if wide_primary {
            154.
        } else if narrow {
            92.
        } else {
            100.
        };
        let run = Rect::from_min_size(pos2(r.right() - run_width - 10., ctrl_y), vec2(run_width, ctrl_h));
        let build_width = if narrow { 72. } else { 78. };
        let build = Rect::from_min_size(pos2(run.left() - build_width - 6., ctrl_y), vec2(build_width, ctrl_h));
        let port_width = if narrow { 96. } else { 128. };
        let min_board = if self.dev && narrow { 70. } else { 96. };
        let board_width =
            (r.width() - (if wide_primary { 752. } else { 696. }) - port_width).clamp(min_board, 186.);
        let target_width = board_width + port_width;
        let target =
            Rect::from_min_size(pos2(build.left() - target_width - 17., ctrl_y), vec2(target_width, ctrl_h));
        let board = Rect::from_min_size(target.min, vec2(board_width, ctrl_h));
        let port_rect = Rect::from_min_size(pos2(board.right(), target.top()), vec2(port_width, ctrl_h));
        let end = if self.dev {
            (target.left() - 4.).min(r.left() + 420.)
        } else {
            (target.left() - 4.).min(r.left() + 368.)
        };
        let menu = Rect::from_min_max(pos2(r.left() + 12., ctrl_y), pos2(end, ctrl_y + ctrl_h));
        let mut bar = pane(ui, menu, "menu");
        bar.spacing_mut().interact_size.y = ctrl_h;
        MenuBar::new().ui(&mut bar, |ui| self.menus(ui));
        for x in [end, target.left() - 9., build.left() - 9.] {
            p.vline(x + 0.5, r.center().y - 7. ..=r.center().y + 7., Stroke::new(1_f32, rgb(0x3d3f44)));
        }
        let title_rect = Rect::from_min_max(pos2(end + 3., r.top()), target.left_bottom() - vec2(12., 0.));
        let title = format!("{}{}", self.project.main(), if self.dirty() { " *" } else { "" });
        let galley = p.layout_no_wrap(title, FontId::monospace(13.), INK);
        // Hide the name rather than clip it; the window title still carries it.
        if title_rect.width() >= galley.size().x {
            p.galley(pos2(title_rect.center().x, r.center().y) - galley.size() / 2., galley, INK);
        }
        // Board | destination pill
        let target_enabled = !self.monitor.busy() && !self.upload_busy();
        p.rect(target, 2., FIELD, Stroke::new(1_f32, rgb(0x3c3e42)), StrokeKind::Inside);
        let board_enabled = target_enabled && !self.project.graph.as_ref().is_some_and(|g| g["version"] != 2);
        let name = self.board_name();
        let button_label = if name.contains("ATmega") {
            name.trim_start_matches("Arduino ")
                .replace("ATmega", "")
                .replace(" (Old Bootloader)", " old")
                .replace("Pro / Pro Mini", "Pro Mini")
        } else if narrow {
            name.trim_start_matches("Arduino ").to_owned()
        } else {
            name.to_owned()
        };
        let board_res = ui
            .interact(
                board,
                ui.id().with("board-pill"),
                if board_enabled { Sense::click() } else { Sense::hover() },
            )
            .on_hover_text(match self.board().summary() {
                Some(settings) => format!("Select board · {name}\n{settings}"),
                None => format!("Select board · {name}"),
            });
        if board_enabled && board_res.hovered() {
            p.rect_filled(board.shrink(1.), CornerRadius { nw: 1, sw: 1, ne: 0, se: 0 }, rgb(0x24262a));
        }
        let board_text_rect = Rect::from_min_max(board.min + vec2(9., 0.), board.max - vec2(18., 0.));
        text(
            &p.with_clip_rect(board_text_rect),
            board_text_rect.left_center(),
            Align2::LEFT_CENTER,
            &button_label,
            12.5,
            if board_enabled { INK } else { MUTED },
        );
        text(&p, board.right_center() - vec2(10., 0.), Align2::CENTER_CENTER, "›", 13., MUTED);
        if board_res.clicked() && board_enabled {
            self.dialog = Some(Dialog::Board(crate::device::board_picker::Picker::new(self)));
        }
        p.vline(board.right() + 0.5, target.top() + 4. ..=target.bottom() - 4., SEP);
        let sim_ok = embedded_lab::desktop::check_simulate(self.board().id).is_ok();
        let sim_unavailable = if sim_ok {
            None
        } else if embedded_lab::desktop::can_simulate(self.board().id) {
            Some("ESP32 simulation needs Linux for now")
        } else {
            Some("No simulator for this board")
        };
        let port_res = ui
            .interact(
                port_rect,
                ui.id().with("port-pill"),
                if target_enabled { Sense::click() } else { Sense::hover() },
            )
            .on_hover_text(match (on_board, &self.selected_port) {
                (false, _) if sim_ok => "Runs in the offline simulator. Click to pick a USB board.".into(),
                (false, _) => format!(
                    "{} · Build only. Click to pick a USB board.",
                    sim_unavailable.unwrap_or("No simulator for this board")
                ),
                (true, Some(port)) => format!(
                    "Uploads to {} ({}). Click to change.",
                    embedded_lab::desktop::ports::port_path(&port.tty),
                    crate::device::ports::friendly_bridge(port)
                ),
                (true, None) => "Choose a USB port for upload and serial monitor.".into(),
            });
        let pop_id = Popup::default_response_id(&port_res);
        let pop_open = Popup::is_id_open(ui.ctx(), pop_id);
        let hot = target_enabled && (port_res.hovered() || pop_open);
        let tint = match (on_board, self.selected_port.is_some(), hot) {
            (false, _, false) => rgb(0x1b2030),
            (false, _, true) => rgb(0x232a3d),
            (true, true, false) => rgb(0x172725),
            (true, true, true) => rgb(0x1e322f),
            (true, false, hot) => {
                if hot {
                    rgb(0x24262a)
                } else {
                    FIELD
                }
            }
        };
        p.rect_filled(port_rect.shrink(1.), CornerRadius { nw: 0, sw: 0, ne: 1, se: 1 }, tint);
        let mark = port_rect.left_center() + vec2(11., 0.);
        let live = on_board && (self.selected_port.is_some() || self.monitor.physical_active());
        if on_board {
            crate::device::ports::square(&p, mark, if live { TEAL } else { rgb(0x64676e) });
        } else {
            crate::device::ports::diamond(&p, mark, 4., if sim_ok { SIM } else { MUTED });
        }
        let port_label = if !on_board {
            if narrow { "Sim" } else { "Simulator" }
        } else {
            self.selected_port.as_ref().map(|port| port.tty.as_str()).unwrap_or(if narrow {
                "Port"
            } else {
                "No port"
            })
        };
        let ready = if on_board { self.selected_port.is_some() } else { sim_ok };
        let port_text_rect = Rect::from_min_max(port_rect.min + vec2(19., 0.), port_rect.max - vec2(16., 0.));
        text(
            &p.with_clip_rect(port_text_rect),
            port_text_rect.left_center(),
            Align2::LEFT_CENTER,
            port_label,
            12.,
            if ready && target_enabled { INK } else { MUTED },
        );
        paint_chevron_down(&p, port_rect.right_center() - vec2(10., 0.), MUTED);
        if port_res.clicked() && target_enabled {
            if !pop_open {
                self.port_popover.get_or_insert_with(crate::device::ports::Watch::new).rescan_now();
            }
            Popup::toggle_id(ui.ctx(), pop_id);
        }
        Popup::from_response(&port_res)
            .id(pop_id)
            .open_memory(None)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .align(RectAlign::BOTTOM_END)
            .frame(Frame::popup(ui.style()).inner_margin(0).corner_radius(4).fill(PANEL).stroke(BUTTON_BORDER))
            .show(|ui| {
                let ports = self.port_popover.get_or_insert_with(crate::device::ports::Watch::new);
                let current = if on_board { self.selected_port.as_ref() } else { None };
                if let Some(pick) = ports.popover(ui, !on_board, sim_unavailable, current) {
                    match pick {
                        crate::device::ports::Pick::Simulator => {
                            self.end_uploads(None);
                            self.use_simulator();
                        }
                        crate::device::ports::Pick::Port(port) => {
                            if self.selected_port.as_ref() != Some(&port) {
                                self.end_uploads(None);
                            }
                            self.selected_port = Some(port);
                            self.on_board = true;
                        }
                    }
                    Popup::close_id(ui.ctx(), pop_id);
                }
            });
        if self.monitor.busy() {
            if self.monitor.sample.ready {
                let stop = toolbar_action(
                    ui,
                    &p,
                    run,
                    "stop",
                    ToolbarKind::Stop,
                    "Stop",
                    (!compact_run).then_some("Esc"),
                    ui.is_enabled(),
                );
                if stop.on_hover_text("Stop simulation · Esc").clicked() {
                    self.stop_run();
                }
                let paused = &mut self.monitor.contacts.paused;
                let (label, key) = if *paused { ("Resume", Shortcut::Run) } else { ("Pause", Shortcut::Pause) };
                if toolbar_secondary(ui, &p, build, "pause", label, false, ui.is_enabled())
                    .on_hover_text(key.hint(ui.ctx(), label))
                    .clicked()
                {
                    *paused = !*paused;
                }
                return;
            }
            let cancel = toolbar_secondary(ui, &p, build, "cancel", "Cancel", false, ui.is_enabled());
            if cancel.on_hover_text("Cancel build · Esc").clicked() {
                self.cancel_run()
            }
        } else {
            let build_enabled = ui.is_enabled() && !self.upload_busy();
            let build_res = toolbar_secondary(ui, &p, build, "build", "Build", !narrow, build_enabled);
            if build_res.on_hover_text(Shortcut::Build.hint(ui.ctx(), "Build project")).clicked() && build_enabled
            {
                self.ask_build(ui.ctx(), false)
            }
        }
        if on_board || added {
            self.upload_primary(ui, &p, run, compact_run);
            return;
        }
        let simulates = embedded_lab::desktop::can_simulate(self.board().id);
        let enabled = ui.is_enabled() && !self.monitor.busy() && simulates;
        let key = Shortcut::Run.label(ui.ctx());
        let res = toolbar_action(ui, &p, run, "run", ToolbarKind::Simulator, "Run", short(&key), enabled);
        if res.clicked() && enabled {
            self.ask_build_live(ui.ctx())
        }
        let tip = if self.project.standalone_only() {
            crate::project::ESP_ADC_SIMULATION_LIMIT.into()
        } else {
            match simulates.then(|| self.board().family()) {
                Some(Family::Esp32) => {
                    if embedded_lab::desktop::check_simulate(self.board().id).is_err() {
                        "ESP32 simulation needs Linux for now · Use Build".into()
                    } else {
                        Shortcut::Run.hint(ui.ctx(), "Run in QEMU simulator")
                    }
                }
                Some(Family::Avr) => Shortcut::Run.hint(ui.ctx(), "Run in the simulator"),
                Some(Family::Esp8266 | Family::Added) | None => "No simulator for this board · Build only".into(),
            }
        };
        res.on_hover_text(tip);
    }
    /// The Upload primary that replaces Run while a USB board is the destination.
    pub(super) fn upload_primary(&mut self, ui: &mut Ui, p: &Painter, rect: Rect, compact: bool) {
        // Some added boards only take a file that the user copies.
        let saves = self.saves_program();
        let enabled = ui.is_enabled() && !self.monitor.busy() && !self.upload_busy() && self.agent.ready();
        let key = Shortcut::Upload.label(ui.ctx());
        let res = toolbar_action(
            ui,
            p,
            rect,
            "upload",
            ToolbarKind::Upload,
            if saves { "Save file" } else { "Upload" },
            short(&key).filter(|_| !compact && !saves),
            enabled,
        );
        let tip = match &self.selected_port {
            _ if saves => "Build and save the program for the board".into(),
            Some(port) if self.confirm_hardware => {
                format!("Build and review upload to {}", embedded_lab::desktop::ports::port_path(&port.tty))
            }
            Some(port) => format!("Build and upload to {}", embedded_lab::desktop::ports::port_path(&port.tty)),
            None => "Choose a USB port and upload".to_owned(),
        };
        if res.on_hover_text(Shortcut::Upload.hint(ui.ctx(), &tip)).clicked() && enabled {
            if !saves && embedded_lab::desktop::ports::upload::check_available(self.board()).is_ok() {
                self.on_board = true;
            }
            self.ask_upload(ui.ctx());
        }
    }
}
