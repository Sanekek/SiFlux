//! Without a confinement for this system no client counts as installed and none can start.
use super::Finished;
use crate::Result;
use embedded_lab::platform::linux_only;
use std::{
    io,
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command},
    sync::atomic::AtomicBool,
    time::Duration,
};

fn unavailable<T>() -> Result<T> {
    linux_only("Using a command-line assistant")?;
    Err("Command-line assistants are unavailable".into())
}

pub fn trusted(_: impl AsRef<Path>) -> bool {
    false
}

pub struct Confinement {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub connect: Vec<PathBuf>,
    pub tmp: PathBuf,
}

impl Confinement {
    pub fn new(_: &Path) -> Result<Self> {
        unavailable()
    }
    pub fn home(self, _: &[&str]) -> Result<Self> {
        unavailable()
    }
    pub fn session_bus(self) -> Self {
        self
    }
}

pub fn confined(_: impl AsRef<Path>, _: &Path, _: &Confinement) -> Result<Command> {
    unavailable()
}

pub enum Workspace {}

impl Workspace {
    pub fn new() -> Result<Self> {
        unavailable()
    }
    pub fn path(&self) -> &Path {
        match *self {}
    }
}

pub fn workspace<T>(_: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    unavailable()
}

pub fn supervise<R>(
    _: &mut Command,
    _: &str,
    _: Option<&str>,
    _: &AtomicBool,
    _: Duration,
    _: R,
) -> Result<Finished>
where
    R: FnOnce(ChildStdout, Option<ChildStdin>) -> io::Result<Vec<u8>> + Send,
{
    unavailable()
}
