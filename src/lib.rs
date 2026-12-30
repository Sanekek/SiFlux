//! Shared SiFlux engine: simulation, wiring checks and board access.
mod boards;
pub mod language;
pub mod library;
mod live;
pub mod platform;
mod process;

mod design;
pub mod desktop;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
