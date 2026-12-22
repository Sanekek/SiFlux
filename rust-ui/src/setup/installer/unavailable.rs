//! Stands in for the installer where simulators are not supported yet. No job can exist.
use super::*;

pub(super) enum Job {}

impl Job {
    pub(super) fn start(_: &Path, _: Action, _: Option<&Path>) -> Result<Self> {
        tools()?;
        Err("Simulators are unavailable".into())
    }
    pub(super) fn cancel(&mut self) {
        match *self {}
    }
    pub(super) fn message(&self) -> String {
        match *self {}
    }
    pub(super) fn poll(&mut self) -> Result<bool> {
        match *self {}
    }
}
