//! No sound on this system yet.
use std::{io, sync::atomic::AtomicU8};

pub fn play(_: &AtomicU8) -> io::Result<()> {
    embedded_lab::platform::linux_only("Sound").map_err(io::Error::other)
}
