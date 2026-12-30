//! Shared SiFlux engine: simulation, wiring checks and board access.
// Some sandboxing and platform helpers are only used on specific targets.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod boards;
pub mod language;
pub mod library;
mod live;
pub mod platform;
mod process;

mod design;
pub mod desktop;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
