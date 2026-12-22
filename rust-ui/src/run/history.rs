use eframe::egui::*;
use embedded_lab::desktop::{HistoryEntry, run_history};
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Rows = Result<Vec<HistoryEntry>, String>;
pub enum History {
    Loading(Receiver<Rows>),
    Ready(Rows),
}

impl History {
    pub fn load(ctx: &Context, change: Option<(String, bool)>) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        match std::thread::Builder::new().name("run-history".into()).spawn(move || {
            let result = crate::setup::tools()
                .and_then(|root| run_history(&root, change.as_ref().map(|(id, keep)| (id.as_str(), *keep))));
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        }) {
            Ok(_) => Self::Loading(rx),
            Err(e) => Self::Ready(Err(e.to_string())),
        }
    }
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.heading("Run history");
        ui.label("At 64 attempts, the next build removes the oldest unchecked run, including incomplete attempts. Keep protects a run across restarts.");
        if let Self::Loading(rx) = self {
            match rx.try_recv() {
                Ok(rows) => *self = Self::Ready(rows),
                Err(TryRecvError::Disconnected) => *self = Self::Ready(Err("History unavailable".into())),
                Err(TryRecvError::Empty) => {
                    ui.spinner();
                    return true;
                }
            }
        }
        let mut change = None;
        match self {
            Self::Ready(Ok(rows)) => {
                ui.strong(format!(
                    "{} / 64 attempts   ·   {} kept   ·   newest first",
                    rows.len(),
                    rows.iter().filter(|r| r.kept).count()
                ));
                ScrollArea::vertical().max_height((ui.ctx().content_rect().height() * 0.48).min(400.)).show(
                    ui,
                    |ui| {
                        for row in rows {
                            ui.push_id(&row.id, |ui| {
                                ui.horizontal(|ui| {
                                    let mut kept = row.kept;
                                    if ui.checkbox(&mut kept, "Keep").changed() {
                                        change = Some((row.id.clone(), kept));
                                    }
                                    let name = row.project.as_deref().unwrap_or(&row.id);
                                    ui.add_sized([200., 21.], Label::new(name).truncate())
                                        .on_hover_text(format!("{name}\n{}", row.id));
                                    let secs = row.started.elapsed().unwrap_or_default().as_secs();
                                    ui.label(if secs < 60 {
                                        format!("{secs}s ago")
                                    } else if secs < 3600 {
                                        format!("{}m ago", secs / 60)
                                    } else {
                                        format!("{}h ago", secs / 3600)
                                    });
                                    if row.incomplete {
                                        ui.colored_label(Color32::LIGHT_RED, "Incomplete");
                                    }
                                })
                            });
                        }
                    },
                );
            }
            Self::Ready(Err(e)) => {
                ui.colored_label(Color32::LIGHT_RED, e.as_str());
            }
            Self::Loading(_) => {}
        }
        if change.is_some() {
            *self = Self::load(ui.ctx(), change);
            return true;
        }
        !ui.button("Close").clicked() && !ui.input(|i| i.key_pressed(Key::Escape))
    }
}
