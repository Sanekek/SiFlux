//! One supervised AVRDUDE attempt. No caller-supplied programs or flags.
//! The physical port stays in the parent. Only a temporary PTY or PID-verified loopback socket reaches AVRDUDE.
#[cfg(target_os = "linux")]
use super::SYS;
#[cfg(not(target_os = "linux"))]
use super::relay::{self, Relay};
#[cfg(target_os = "linux")]
use super::serial::{self, Relay};
use super::stage::Stage;
use super::{
    Lease, Outcome, Payload, Progress,
    route::{self, Route},
};
use crate::{
    Result,
    boards::{Board, Family},
    live::{self, firmware::Start},
    process,
};
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

pub const VERSION: &str = "8.0.0-arduino1";
#[cfg(target_os = "linux")]
const BIN_NAME: &str = "avrdude";
#[cfg(target_os = "linux")]
const BINARY: &str = "04eacdfa8a54734408be7a746cb5c725ea0817df2515c6d9013747a88ad02700";
#[cfg(target_os = "macos")]
const BIN_NAME: &str = "avrdude";
#[cfg(target_os = "macos")]
const BINARY: &str = "0da329e974fa236945cf7523db187fb5f8fd999befbbfceb27dce19c4fa19587";
#[cfg(windows)]
const BIN_NAME: &str = "avrdude.exe";
#[cfg(windows)]
const BINARY: &str = "86b83c8419c6b4f41e2b94ca73d37ac83d916dcf017adb1ca37a28f038064959";
const CONFIG: &str = "1f7de8da35b354ef4600d3fa26780bbd713f112d0658a38c3ffa85fdb0e242db";
/// What AVRDUDE calls the protocol of the Urboot bootloader, which MiniCore and its relatives use.
const URBOOT: &str = "urclock";
/// AVRDUDE only waits 25 ms for its first answers, and a USB adapter can need 16 of them.
const URBOOT_PAUSE: Duration = Duration::from_millis(1);
/// Without the time that the bytes of the program take.
const TIMEOUT: Duration = Duration::from_secs(120);
/// A Mega 2560 wrote and compared 1,900 bytes in a second.
const BYTES_PER_SECOND: u64 = 1_000;

fn pinned(path: &Path, limit: u64, digest: &str) -> Result<Vec<u8>> {
    crate::platform::check_unlinked(path).map_err(|_| {
        "Missing or linked AVRDUDE installation. Move the tool folder shown in Tools → Compiler setup (Setup details) away, then install the Arduino compiler again."
    })?;
    let bytes = live::read(path, limit)?;
    if live::sha(&bytes) != digest {
        return Err("Unexpected AVRDUDE executable or configuration. Restore the pinned installation.".into());
    }
    Ok(bytes)
}

#[cfg(all(test, target_os = "linux"))]
use std::{fs::File, io::Write};
enum Backend {
    Installed,
    #[cfg(all(test, target_os = "linux"))]
    Simulated(File),
    #[cfg(all(test, target_os = "linux"))]
    Fixture(&'static [u8], File),
}

impl Backend {
    fn stage(&self, root: &Path, work: &Stage) -> Result<()> {
        match self {
            #[cfg(all(test, target_os = "linux"))]
            Self::Simulated(_) => Self::Installed.stage(root, work),
            Self::Installed => {
                let base = root.join("data/packages/arduino/tools/avrdude").join(VERSION);
                let binary = pinned(&base.join("bin").join(BIN_NAME), 8_000_000, BINARY)?;
                let config = pinned(&base.join("etc/avrdude.conf"), 1_000_000, CONFIG)?;
                work.write(BIN_NAME, &binary, true)?;
                work.write("avrdude.conf", &config, false)
            }
            #[cfg(all(test, target_os = "linux"))]
            Self::Fixture(script, _) => {
                work.write_mode(BIN_NAME, script, 0o500)?;
                work.write_mode("avrdude.conf", b"fixture", 0o400)
            }
        }
    }
}

pub(super) fn run(
    control: &process::Control,
    root: &Path,
    lease: Lease,
    progress: impl FnMut(Progress),
) -> Outcome {
    let baud = live::firmware::upload_spec(lease.grant.review.board).map_or(1, |spec| spec.baud);
    let timeout = limit(&lease.payload, baud);
    #[cfg(target_os = "linux")]
    {
        attempt(control, root, Path::new(SYS), lease, Backend::Installed, timeout, progress)
    }
    #[cfg(not(target_os = "linux"))]
    {
        attempt(control, root, lease, Backend::Installed, timeout, progress)
    }
}

fn limit(payload: &Payload, baud: u32) -> Duration {
    // Every byte goes there and back, with ten bits each.
    let cable = 20 * payload.bytes() / u64::from(baud);
    TIMEOUT + Duration::from_secs(payload.bytes() / BYTES_PER_SECOND + cable)
}

/// Whether AVRDUDE says that it compared the whole program. For Urboot it writes whole pages, clears the last one
/// below the bootloader and may change the start vector, so it counts more bytes than the program has.
fn is_verified(output: &str, bytes: usize, urboot: bool) -> bool {
    let has = |count: usize| {
        output.lines().any(|line| {
            let line = line.trim();
            line.strip_prefix("avrdude: ").unwrap_or(line) == format!("{count} bytes of flash verified")
        })
    };
    if !urboot {
        return has(bytes);
    }
    let written = output.lines().find_map(|line| {
        line.trim().strip_prefix("Writing ")?.strip_suffix(" bytes to flash")?.parse::<usize>().ok()
    });
    written.is_some_and(|written| written >= bytes && has(written))
}

/// What to do when the bootloader stays silent. AVRDUDE has not sent any part of the program then.
fn no_answer(board: Board) -> String {
    let advice = match board.id {
        "nano" => "Many Nano boards need the older version: choose ATmega328P (Old Bootloader) as the processor",
        "nano-old" => "Newer Nano boards need the other version: choose ATmega328P as the processor",
        _ if board.family() == Family::Added => {
            let urboot = live::firmware::upload_spec(board).is_some_and(|spec| spec.protocol == URBOOT);
            if urboot {
                "This board needs the Urboot bootloader. Check that it has it, check the board settings, and take \
                 parts off RX and TX"
            } else {
                "Check the board and its settings, and take parts off RX and TX"
            }
        }
        _ => "Check the board and its processor, and take parts off RX and TX",
    };
    format!("The board did not answer. Nothing was written. {advice}, then upload again.")
}

fn attempt(
    control: &process::Control,
    root: &Path,
    #[cfg(target_os = "linux")] sys: &Path,
    mut lease: Lease,
    backend: Backend,
    timeout: Duration,
    mut progress: impl FnMut(Progress),
) -> Outcome {
    let deadline = Instant::now() + timeout;
    let board = lease.grant.review.board;
    let mut started = false;
    let mut silent = false;
    let mut mega_marker = None;
    let mut execute = || -> Result<usize> {
        progress(Progress::Preparing);
        control.check(deadline)?;
        let Payload::Avr { ref hex, .. } = lease.payload else {
            return Err("Expected AVR firmware payload".into());
        };
        let tools = live::desktop_tools(root)?;
        let stage = Stage::create(&tools.root)?;
        backend.stage(root, &stage)?;
        stage.write("application.hex", hex, false)?;
        if live::read(&stage.path().join("application.hex"), hex.len() as u64)? != *hex {
            return Err("Staged firmware changed".into());
        }
        if lease.grant.review.route == (Route::Caterina { running: true }) {
            let check = || Ok(control.check(deadline)?);
            check()?;
            #[cfg(target_os = "linux")]
            {
                lease.validate(sys)?;
                if matches!(backend, Backend::Installed) {
                    serial::touch(&lease.grant.review.device, || {
                        check()?;
                        lease.validate(sys)
                    })?;
                }
                lease.follow(sys, check, |port| route::bootloader(board, port))?;
            }
            #[cfg(not(target_os = "linux"))]
            {
                lease.validate()?;
                relay::touch(&lease.grant.review.device, || {
                    check()?;
                    lease.validate()
                })?;
                lease.follow(check, |port| route::bootloader(board, port))?;
            }
        }
        let review = &lease.grant.review;
        let native = review.route != Route::Bridge;
        let spec = crate::live::firmware::upload_spec(review.board).ok_or("Unsupported AVR upload target")?;
        let urboot = spec.protocol == URBOOT;
        let part = format!("-p{}", spec.mcu);
        let protocol = format!("-c{}", spec.protocol);
        let baud = format!("-b{}", spec.baud);
        let bytes =
            review.manifest["regions"][0]["bytes_half_open"][1].as_u64().ok_or("Missing image size")? as usize;
        let device = &review.device;
        let authorize = || -> Result<()> {
            control.check(deadline)?;
            #[cfg(target_os = "linux")]
            {
                lease.validate(sys)
            }
            #[cfg(not(target_os = "linux"))]
            {
                lease.validate()
            }
        };
        authorize()?;
        #[cfg(target_os = "linux")]
        let mut relay = match &backend {
            Backend::Installed if native => {
                serial::wait_until_open_is_allowed(device, authorize)?;
                Relay::open_waiting(device, spec.baud, authorize)?
            }
            Backend::Installed => Relay::open(device, spec.start == Start::LongPulse, authorize)?,
            #[cfg(test)]
            Backend::Simulated(file) => Relay::simulated(file.try_clone()?, None)?,
            #[cfg(test)]
            Backend::Fixture(_, file) => {
                let mut relay = Relay::simulated(file.try_clone()?, None)?;
                relay.name = "fixture".into();
                relay
            }
        };
        #[cfg(target_os = "linux")]
        serial::raw_at(relay.physical(), spec.baud)?;
        #[cfg(not(target_os = "linux"))]
        let mut relay = if native {
            relay::wait_until_open_is_allowed(device, authorize)?;
            Relay::open_waiting(device, spec.baud, authorize)?
        } else {
            Relay::open(device, spec.baud, spec.start == Start::LongPulse, authorize)?
        };
        #[cfg(target_os = "linux")]
        let relay_name = relay.name.clone();
        #[cfg(target_os = "macos")]
        let relay_name = relay.name.clone();
        #[cfg(windows)]
        let relay_name = relay.name();
        let port = format!("-P{relay_name}");
        let mut args = vec!["-Cavrdude.conf", "-N", "-v", &part, &protocol, &port, &baud];
        if !native {
            // SiFlux resets the board. The protocol of Leonardo and Micro never does, and has no such option.
            args.push("-xnoautoreset");
        }
        if urboot {
            // Otherwise AVRDUDE adds a name and a date after the program.
            args.push("-xnometadata");
        }
        args.extend(["-D", "-Uflash:w:application.hex:i"]);
        progress(Progress::WritingAndVerifying);
        authorize()?;
        let mut next = Instant::now();
        stage.writing()?;
        authorize()?;
        started = true;
        let parser = std::sync::Mutex::new((AvrProgress::default(), Vec::new()));
        let on_stderr = |chunk: &[u8]| {
            if let Ok(mut g) = parser.lock()
                && let Some(update) = g.0.feed(chunk)
            {
                g.1.push(update);
            }
        };
        let mut left = false;
        let check_device = || {
            #[cfg(target_os = "linux")]
            {
                device.check(sys)
            }
            #[cfg(not(target_os = "linux"))]
            {
                device.check()
            }
        };
        #[cfg(target_os = "linux")]
        let logs = process::run_with_stream(
            control,
            root,
            stage.path(),
            &stage.path().join(BIN_NAME),
            crate::platform::Reach::Everything,
            &args,
            deadline,
            if urboot { URBOOT_PAUSE } else { process::PAUSE },
            None,
            Some(&on_stderr),
            || {
                let mut verified = false;
                if let Ok(mut g) = parser.lock() {
                    for update in g.1.drain(..) {
                        progress(update);
                    }
                    verified = g.0.verified;
                }
                if left {
                    return Ok(());
                }
                let mut link = || {
                    if Instant::now() >= next {
                        check_device().map_err(|_| io::Error::other("USB connection lost or changed"))?;
                        next = Instant::now() + Duration::from_millis(100);
                    }
                    relay.pump()
                };
                match link() {
                    // The bootloader starts the new sketch after the last request of AVRDUDE.
                    Err(_) if native && verified => {
                        left = true;
                        Ok(())
                    }
                    other => other,
                }
            },
        );
        #[cfg(not(target_os = "linux"))]
        let logs = {
            let child_pid = std::sync::atomic::AtomicU32::new(0);
            process::run_with_stream_pid(
                control,
                root,
                stage.path(),
                &stage.path().join(BIN_NAME),
                crate::platform::Reach::Everything,
                &args,
                deadline,
                if urboot { URBOOT_PAUSE } else { process::PAUSE },
                None,
                Some(&on_stderr),
                &child_pid,
                || {
                    let mut verified = false;
                    if let Ok(mut g) = parser.lock() {
                        for update in g.1.drain(..) {
                            progress(update);
                        }
                        verified = g.0.verified;
                    }
                    if left {
                        return Ok(());
                    }
                    let mut link = || {
                        if Instant::now() >= next {
                            check_device().map_err(|_| io::Error::other("USB connection lost or changed"))?;
                            next = Instant::now() + Duration::from_millis(100);
                        }
                        relay.pump(child_pid.load(std::sync::atomic::Ordering::Acquire))
                    };
                    match link() {
                        Err(_) if native && verified => {
                            left = true;
                            Ok(())
                        }
                        other => other,
                    }
                },
            )
        };
        if let Ok(mut g) = parser.lock() {
            silent = g.0.silent;
            for update in g.1.drain(..) {
                progress(update);
            }
        }
        let logs = logs?;
        if !native {
            check_device()?;
        }
        progress(Progress::CheckingReport);
        control.check(deadline)?;
        if logs.iter().any(|log| log.discarded_bytes != 0) {
            return Err("AVRDUDE output truncated".into());
        }
        if !is_verified(&String::from_utf8_lossy(&logs[1].bytes), bytes, urboot) {
            return Err("Missing full-length AVRDUDE verification report".into());
        }
        if lease.grant.check_marker {
            mega_marker = Some(
                relay
                    .mega_marker(|| {
                        control.check(deadline)?;
                        check_device()
                    })
                    .unwrap_or(false),
            );
        }
        Ok(bytes)
    };
    match execute() {
        Ok(bytes) => Outcome::ToolVerified { bytes, mega_marker, running: true },
        Err(_) if silent => Outcome::NotStarted(no_answer(board)),
        Err(e) if started => Outcome::Uncertain(e.to_string()),
        Err(e) => Outcome::NotStarted(e.to_string()),
    }
}

#[derive(Default)]
struct AvrProgress {
    /// AVRDUDE said that it compared the flash. The full report is checked at the end.
    verified: bool,
    /// AVRDUDE gave up before it could write.
    silent: bool,
    verifying: bool,
    saw_writing: bool,
    hashes: u8,
    last_pct: u8,
    tail: String,
}

impl AvrProgress {
    fn feed(&mut self, chunk: &[u8]) -> Option<Progress> {
        let text = String::from_utf8_lossy(chunk);
        self.tail.push_str(&text);
        self.verified |= self.tail.contains(" bytes of flash verified");
        if let Some((_, after)) = self.tail.split_once("Writing |") {
            self.saw_writing = true;
            self.verifying = false;
            self.hashes = 0;
            self.tail = after.to_owned();
        }
        self.silent |= !self.saw_writing && self.tail.contains("Error: unable to open port ");
        if self.saw_writing
            && let Some((_, after)) = self.tail.split_once("Reading |")
        {
            self.verifying = true;
            self.hashes = 0;
            self.tail = after.to_owned();
        }
        let added = text.bytes().filter(|&b| b == b'#').count() as u8;
        if added > 0 && (self.saw_writing || self.verifying) {
            self.hashes = self.hashes.saturating_add(added).min(50);
            let overall = if self.verifying {
                55 + (u16::from(self.hashes) * 41 / 50) as u8
            } else {
                10 + (u16::from(self.hashes) * 45 / 50) as u8
            };
            if self.tail.len() > 64 {
                let keep = self.tail.len() - 32;
                self.tail.drain(..keep);
            }
            if overall > self.last_pct {
                self.last_pct = overall;
                return Some(if self.verifying {
                    Progress::Verifying { percent: overall }
                } else {
                    Progress::Flashing { percent: overall }
                });
            }
        }
        if self.tail.len() > 128 {
            let keep = self.tail.len() - 64;
            self.tail.drain(..keep);
        }
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
