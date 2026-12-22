//! Plays the tone through the default output of Windows or macOS.
#[cfg_attr(windows, path = "native/windows.rs")]
#[cfg_attr(target_os = "macos", path = "native/macos.rs")]
mod output;

use super::tone;
use std::{
    io,
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant},
};

/// Blocks of 10 ms that wait to be heard. A change of volume takes as long to arrive.
const BLOCKS: usize = 6;
/// An output that takes nothing for this long is broken.
const PATIENCE: Duration = Duration::from_secs(2);

/// Plays until the level stays at zero.
pub fn play(level: &AtomicU8) -> io::Result<()> {
    let mut output = output::Output::new()?;
    let mut gain = 0;
    let mut last_sound = Instant::now();
    loop {
        let next = level.load(Ordering::Relaxed);
        if next > 0 {
            last_sound = Instant::now();
        } else if last_sound.elapsed() >= Duration::from_millis(200) {
            return Ok(());
        }
        output.write(&tone(gain, next))?;
        gain = next;
    }
}
