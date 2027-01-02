// Windows would open a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assistant;
mod canvas;
mod debugger;
mod device;
mod editor;
mod http;
mod icon;
mod libraries;
mod licenses;
mod markdown;
mod more_boards;
mod project;
mod run;
mod setup;
mod shell;
mod shortcuts;
#[cfg(test)]
mod tests;
mod theme;
mod update;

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
    let launch = std::env::args_os().nth(1).filter(|arg| !arg.to_string_lossy().starts_with('-')).map(|arg| {
        let p = std::path::PathBuf::from(arg);
        if p.is_absolute() { p } else { std::env::current_dir().map(|cwd| cwd.join(&p)).unwrap_or(p) }
    });
    match desktop(launch) {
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

fn desktop(launch: Option<std::path::PathBuf>) -> eframe::Result {
    update::cleanup_old_binary();
    let (book, sketch_launch) = match launch {
        Some(path) => match project::store::detect_folder(&path) {
            Ok(project::store::FolderKind::Book(book)) => (Ok(book), None),
            Ok(project::store::FolderKind::Sketch { .. }) | Err(_) => (Book::from_env(), Some(path)),
        },
        None => (Book::from_env(), None),
    };
    let mut app =
        App::new_with_launch(book, sketch_launch).map_err(|e| eframe::Error::AppCreation(e.to_string().into()))?;
    let opts = eframe::NativeOptions {
        // Hidden workspaces can withhold frame callbacks while the UI
        // thread needs to answer compositor pings. Match winit's selection.
        vsync: !theme::wayland_no_vsync(),
        viewport: ViewportBuilder::default()
            .with_app_id("org.siflux.SiFlux")
            .with_icon(icon::window_icon())
            .with_inner_size(app.panes.layout.window)
            .with_min_inner_size([840., 550.]),
        ..Default::default()
    };
    eframe::run_native(
        "SiFlux",
        opts,
        Box::new(move |cc| {
            theme::setup(&cc.egui_ctx);
            app.pinch = app::pinch::Pinch::start(cc);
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
