// ESP32, USB boards and command-line assistants only work on Linux so far. Elsewhere they say so,
// which leaves some of their helpers unused.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
// Windows would open a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assistant;
mod canvas;
mod debugger;
mod device;
mod editor;
mod http;
mod libraries;
mod licenses;
mod markdown;
mod more_boards;
mod project;
mod run;
mod setup;
mod shell;
#[cfg(test)]
mod tests;
mod theme;

use app::{App, FileClipboard, dialogs::Dialog};
use eframe::egui::ViewportBuilder;
use embedded_lab::desktop::Family;
use project::{Project, store::Book};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> std::process::ExitCode {
    // The stdio MCP server for external clients. It never opens a window.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "mcp") {
        return assistant::mcp::main();
    }
    match desktop() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("SiFlux failed: {e}");
            // Nobody sees stderr there.
            #[cfg(not(target_os = "linux"))]
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("SiFlux cannot start")
                .set_description(e.to_string())
                .show();
            std::process::ExitCode::FAILURE
        }
    }
}

fn desktop() -> eframe::Result {
    let mut app = App::new(Book::from_env()).map_err(|e| eframe::Error::AppCreation(e.to_string().into()))?;
    let opts = eframe::NativeOptions {
        // Hidden workspaces can withhold frame callbacks while the UI
        // thread needs to answer compositor pings. Match winit's selection.
        vsync: !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var(key).is_ok_and(|value| !value.is_empty())),
        viewport: ViewportBuilder::default()
            .with_app_id("siflux")
            .with_inner_size(app.panes.layout.window)
            .with_min_inner_size([840., 550.]),
        ..Default::default()
    };
    eframe::run_native(
        "SiFlux",
        opts,
        Box::new(move |cc| {
            theme::setup(&cc.egui_ctx);
            if let Ok(root) = setup::tools() {
                app.check_upload_recovery(root, cc.egui_ctx.clone());
            }
            let status = setup::Status::new(&app.book);
            app.language.tools = status.helper().map(Into::into);
            if !status.ready(Family::Avr) {
                if let Err(e) = setup::tools() {
                    app.notice = e.to_string();
                } else if !app.dirty() && app.dialog.is_none() {
                    app.dialog = Some(Dialog::Setup(Box::new(status)));
                } else {
                    app.notice = "Builds need the Arduino compiler. See Tools → Compiler setup.".into();
                }
            }
            Ok(Box::new(app))
        }),
    )
}
