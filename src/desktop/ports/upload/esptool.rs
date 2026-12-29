//! One supervised esptool attempt: 5.3.1 with four files for ESP32 chips, 3.0 with one for the ESP8266.
//! The physical port stays in the parent. Only a temporary PTY or PID-verified loopback socket reaches esptool.
#[cfg(not(target_os = "linux"))]
use super::relay::{self, Relay};
use super::stage::Stage;
use super::{
    Lease, Outcome, Payload, Port, Progress, rom,
    route::{self, Route},
};
#[cfg(target_os = "linux")]
use super::{
    SYS, esptool3,
    serial::{self, Relay},
};
use crate::{
    Result,
    boards::{Carrier, Pins},
    live::{
        self,
        esp32::{ESPTOOL_SHA256, ESPTOOL_VERSION, bootloader_offset, chip_name},
    },
    process,
};
use std::{
    cell::Cell,
    io,
    path::Path,
    time::{Duration, Instant},
};

const BIN_NAME: &str = if cfg!(windows) { "esptool.exe" } else { "esptool" };

/// Without the time that the bytes of the program take.
const TIMEOUT: Duration = Duration::from_secs(360);
/// What 115200 baud carries in a second, with some spare.
const BYTES_PER_SECOND: u64 = 8_000;
/// Far more than esptool says when it cannot begin.
const MAX_ERROR: usize = 4096;
const VERIFIED_LINE: &str = "Hash of data verified.";
/// The ROM of an ESP32 chip says this when it starts in upload mode instead of the program.
const WAITING: &str = "waiting for download";
/// The same for the ESP8266. The number is what its pins select, 3 stands for the program.
const ESP8266_WAITING: &str = "boot mode:(1,";
const ESP8266_PROGRAM: &str = "boot mode:(3,";

/// The chip as esptool calls it, and what goes where.
type Plan<'a> = (&'static str, Vec<(usize, &'static str, &'a [u8])>);

fn plan(payload: &Payload) -> Result<Plan<'_>> {
    match payload {
        Payload::Esp32 { chip, boot, partitions, ota, app } => Ok((
            chip_name(*chip).ok_or("Unsupported ESP32 chip ID")?,
            vec![
                (bootloader_offset(*chip)?, "bootloader.bin", boot),
                (0x8000, "partitions.bin", partitions),
                (0xe000, "boot_app0.bin", ota),
                (0x10000, "application.bin", app),
            ],
        )),
        Payload::Esp8266 { image } => Ok(("esp8266", vec![(0, "application.bin", image)])),
        Payload::Avr { .. } => Err("Expected firmware for an ESP chip".into()),
    }
}

fn arguments(chip: &str, port: &str, files: Vec<String>) -> Vec<String> {
    let mut args = [
        "--chip",
        chip,
        "--port",
        port,
        "--baud",
        "115200",
        "--before",
        "no-reset",
        "--after",
        "no-reset",
        "write-flash",
        "-z",
        "--flash-mode",
        "keep",
        "--flash-freq",
        "keep",
        "--flash-size",
        "keep",
    ]
    .map(String::from)
    .to_vec();
    if chip == "esp8266" {
        // Version 3 has the same words with underscores in them.
        for arg in &mut args {
            let word = arg.trim_start_matches('-');
            *arg = format!("{}{}", &arg[..arg.len() - word.len()], word.replace('-', "_"));
        }
    }
    args.extend(files);
    args
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.clone().next() == Some('[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn verified_regions(logs: &[process::Log]) -> usize {
    logs.iter()
        .map(|log| {
            String::from_utf8_lossy(&log.bytes)
                .lines()
                .filter(|line| strip_ansi(line).trim() == VERIFIED_LINE)
                .count()
        })
        .sum()
}

fn pinned(path: &Path, limit: u64, digest: &str) -> Result<Vec<u8>> {
    crate::platform::check_unlinked(path)
        .map_err(|_| "Missing or linked esptool installation. Check the private ESP32 tool folder.")?;
    let bytes = live::read(path, limit)?;
    if live::sha(&bytes) != digest {
        return Err("Unexpected esptool executable. Restore the pinned ESP32 installation.".into());
    }
    Ok(bytes)
}

/// Why esptool never began to write, from what it said when it stopped.
fn refusal(said: &str) -> Option<String> {
    // Such as `This chip is ESP8266, not ESP32. Wrong chip argument?`
    let chips = said.split_once("This chip is ").and_then(|(_, rest)| rest.split_once(", not "));
    if let Some((found, rest)) = chips {
        let wanted = rest.split('.').next().unwrap_or(rest);
        let chip = |name: &str| {
            name.starts_with("ESP")
                && name.len() <= 16
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        return (chip(found) && chip(wanted)).then(|| {
            format!(
                "The board has an {found}, not an {wanted}. Nothing was written. Choose a board with that chip."
            )
        });
    }
    said.contains("Failed to connect to ").then(|| {
        "The board did not answer. Nothing was written. Hold BOOT, upload again and release it when the upload says Flashing."
            .into()
    })
}

enum Backend {
    Installed,
    #[cfg(all(test, target_os = "linux"))]
    Fixture(&'static [u8]),
    /// The board disconnects and comes back with this port.
    #[cfg(all(test, target_os = "linux"))]
    Reconnects {
        script: &'static [u8],
        port: std::fs::File,
        by_reset: bool,
    },
    /// An ESP8266 behind this port. The installed tool runs if there is no script.
    #[cfg(all(test, target_os = "linux"))]
    Simulated {
        script: Option<&'static [u8]>,
        port: std::fs::File,
        lines: Option<serial::Lines>,
    },
}

impl Backend {
    fn stage(
        &self,
        control: &process::Control,
        root: &Path,
        work: &Stage,
        esp8266: bool,
        deadline: Instant,
    ) -> Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Installed if esp8266 => esptool3::stage(control, root, work, deadline),
            #[cfg(not(target_os = "linux"))]
            Self::Installed if esp8266 => {
                let _ = (control, deadline);
                Err("Uploading to ESP8266 boards needs Linux for now.".into())
            }
            Self::Installed => {
                let _ = (control, deadline);
                let path =
                    root.join("esp32/data/packages/esp32/tools/esptool_py").join(ESPTOOL_VERSION).join(BIN_NAME);
                let binary = pinned(&path, 32_000_000, ESPTOOL_SHA256)?;
                work.write(BIN_NAME, &binary, true)
            }
            #[cfg(all(test, target_os = "linux"))]
            Self::Simulated { script: None, .. } => esptool3::stage(control, root, work, deadline),
            #[cfg(all(test, target_os = "linux"))]
            Self::Fixture(script)
            | Self::Reconnects { script, .. }
            | Self::Simulated { script: Some(script), .. } => work.write_mode(BIN_NAME, script, 0o500),
        }
    }
}

pub(super) fn run(
    control: &process::Control,
    root: &Path,
    lease: Lease,
    progress: impl FnMut(Progress),
) -> Outcome {
    let timeout = TIMEOUT + Duration::from_secs(lease.payload.bytes() / BYTES_PER_SECOND);
    #[cfg(target_os = "linux")]
    {
        attempt(control, root, Path::new(SYS), lease, Backend::Installed, timeout, progress)
    }
    #[cfg(not(target_os = "linux"))]
    {
        attempt(control, root, lease, Backend::Installed, timeout, progress)
    }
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
    let reset = Cell::new(false);
    let mut started = false;
    let mut refused = None;
    let mut execute = || -> Result<(usize, bool)> {
        progress(Progress::Preparing);
        control.check(deadline)?;
        let (chip_arg, regions) = plan(&lease.payload)?;
        let board = lease.grant.review.board;
        let carrier = match board.pins {
            Pins::Esp8266(carrier) => Some(carrier),
            _ => None,
        };
        let tools = live::desktop_tools(root)?;
        let stage = Stage::create(&tools.root)?;
        backend.stage(control, root, &stage, carrier.is_some(), deadline)?;
        let mut files = Vec::new();
        let mut sizes = Vec::new();
        for (offset, name, bytes) in regions {
            stage.write(name, bytes, false)?;
            if live::read(&stage.path().join(name), bytes.len() as u64)? != bytes {
                return Err("Staged firmware changed".into());
            }
            files.extend([format!("0x{offset:x}"), name.into()]);
            sizes.push(bytes.len());
        }
        let bytes = sizes.iter().sum();
        let count = sizes.len();
        // Only for the ROM behind built-in USB.
        let chip = match lease.payload {
            Payload::Esp32 { chip, .. } => chip,
            _ => 0,
        };
        let native = lease.grant.review.route == Route::UsbJtag;
        let check = || Ok(control.check(deadline)?);
        let open = |lease: &Lease, start: bool| -> Result<Option<Relay>> {
            let device = &lease.grant.review.device;
            let authorize = || -> Result<()> {
                check()?;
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
            match &backend {
                Backend::Installed if native => {
                    let relay = if start {
                        Relay::open_usb_jtag(device, &reset, authorize)?
                    } else {
                        serial::wait_until_open_is_allowed(device, authorize)?;
                        Relay::open_waiting(device, 115_200, authorize)?
                    };
                    rom::prepare(relay.physical(), chip, rom::by_hand(board), authorize)?;
                    Ok(Some(relay))
                }
                Backend::Installed => {
                    let relay = Relay::open_esp(device, carrier.is_some(), authorize)?;
                    if let Some(carrier) = carrier {
                        check_esp8266(&relay, carrier, authorize)?;
                    }
                    Ok(Some(relay))
                }
                #[cfg(test)]
                Backend::Fixture(_) => Ok(None),
                #[cfg(test)]
                Backend::Reconnects { by_reset, .. } if start => {
                    reset.set(*by_reset);
                    while device.check(sys).is_ok() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err("The board disconnected".into())
                }
                #[cfg(test)]
                Backend::Reconnects { port, .. } => {
                    let relay = Relay::simulated(port.try_clone()?, None)?;
                    rom::prepare(relay.physical(), chip, rom::by_hand(board), authorize)?;
                    Ok(Some(relay))
                }
                #[cfg(test)]
                Backend::Simulated { port, lines, .. } => {
                    let relay = Relay::simulated(port.try_clone()?, lines.clone())?;
                    check_esp8266(&relay, carrier.ok_or("Not an ESP8266")?, authorize)?;
                    Ok(Some(relay))
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = &backend;
                if carrier.is_some() {
                    return Err("Uploading to ESP8266 boards needs Linux for now.".into());
                }
                let relay = if native {
                    let relay = if start {
                        Relay::open_usb_jtag(device, &reset, authorize)?
                    } else {
                        relay::wait_until_open_is_allowed(device, authorize)?;
                        #[cfg(windows)]
                        {
                            Relay::open_esp_waiting(device, 115_200, authorize)?
                        }
                        #[cfg(target_os = "macos")]
                        {
                            Relay::open_waiting(device, 115_200, authorize)?
                        }
                    };
                    rom::prepare(relay.physical(), chip, rom::by_hand(board), authorize)?;
                    relay
                } else {
                    Relay::open_esp(device, authorize)?
                };
                Ok(Some(relay))
            }
        };
        let mut relay = match open(&lease, true) {
            // The reset can make the chip connect again.
            #[cfg(target_os = "linux")]
            Err(_) if reset.get() && left(&lease, sys, check)? => {
                let before = lease.grant.review.device.port.clone();
                lease.follow(sys, check, |port| same_chip(&before, port))?;
                open(&lease, false)?
            }
            #[cfg(not(target_os = "linux"))]
            Err(_) if reset.get() && left(&lease, check)? => {
                let before = lease.grant.review.device.port.clone();
                lease.follow(check, |port| same_chip(&before, port))?;
                open(&lease, false)?
            }
            other => other?,
        };
        let device = &lease.grant.review.device;
        let authorize = || -> Result<()> {
            check()?;
            #[cfg(target_os = "linux")]
            {
                lease.validate(sys)
            }
            #[cfg(not(target_os = "linux"))]
            {
                lease.validate()
            }
        };
        #[cfg(not(windows))]
        let port = relay.as_ref().map_or("fixture", |r| r.name.as_str()).to_owned();
        #[cfg(windows)]
        let port = relay.as_ref().map_or_else(|| "fixture".to_owned(), Relay::socket_url);
        let args = arguments(chip_arg, &port, files);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        progress(Progress::WritingAndVerifying);
        authorize()?;
        let mut next = Instant::now();
        stage.writing()?;
        authorize()?;
        started = true;
        let parser = std::sync::Mutex::new((EspProgress::new(sizes), Vec::new()));
        let on_stdout = |chunk: &[u8]| {
            if let Ok(mut g) = parser.lock() {
                let updates = g.0.feed(chunk);
                g.1.extend(updates);
            }
        };
        // esptool stops with one short error if it cannot begin.
        let errors = std::sync::Mutex::new(Vec::new());
        let on_stderr = |chunk: &[u8]| {
            if let Ok(mut errors) = errors.lock() {
                let room = MAX_ERROR.saturating_sub(errors.len());
                errors.extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
        };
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
            process::PAUSE,
            Some(&on_stdout),
            Some(&on_stderr),
            || {
                if let Ok(mut g) = parser.lock() {
                    for update in g.1.drain(..) {
                        progress(update);
                    }
                }
                if Instant::now() >= next {
                    check_device().map_err(|_| io::Error::other("USB connection lost or changed"))?;
                    next = Instant::now() + Duration::from_millis(100);
                }
                if let Some(relay) = &mut relay {
                    relay.pump()?;
                }
                Ok(())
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
                process::PAUSE,
                Some(&on_stdout),
                Some(&on_stderr),
                &child_pid,
                || {
                    if let Ok(mut g) = parser.lock() {
                        for update in g.1.drain(..) {
                            progress(update);
                        }
                    }
                    if Instant::now() >= next {
                        check_device().map_err(|_| io::Error::other("USB connection lost or changed"))?;
                        next = Instant::now() + Duration::from_millis(100);
                    }
                    if let Some(relay) = &mut relay {
                        relay.pump(child_pid.load(std::sync::atomic::Ordering::Acquire))?;
                    }
                    Ok(())
                },
            )
        };
        if let Ok(mut g) = parser.lock() {
            for update in g.1.drain(..) {
                progress(update);
            }
            if logs.is_err()
                && !g.0.writing
                && let Ok(errors) = errors.lock()
            {
                refused = refusal(&strip_ansi(&String::from_utf8_lossy(&errors)));
            }
        }
        if refused.is_some()
            && !native
            && let Some(relay) = &relay
        {
            // Back to the old sketch.
            #[cfg(target_os = "linux")]
            let _ = relay.hard_reset(carrier.is_some());
            #[cfg(not(target_os = "linux"))]
            let _ = relay.hard_reset();
        }
        let logs = logs?;
        check_device()?;
        progress(Progress::CheckingReport);
        control.check(deadline)?;
        if logs.iter().any(|log| log.discarded_bytes != 0) {
            return Err("esptool output truncated".into());
        }
        let verified = verified_regions(&logs);
        if verified != count {
            let family = board.family().name();
            return Err(format!("Expected {count} verified {family} regions, saw {verified}").into());
        }
        #[cfg(target_os = "linux")]
        let reset_result = relay.as_ref().map(|relay| relay.hard_reset(carrier.is_some()));
        #[cfg(not(target_os = "linux"))]
        let reset_result = relay.as_ref().map(Relay::hard_reset);
        let running = match reset_result {
            // The new sketch may switch the USB of its chip off as soon as it starts. Someone has to restart
            // an ESP8266 whose adapter cannot.
            Some(Err(_)) if native || carrier.is_some() => false,
            Some(said) => runs(carrier, &String::from_utf8_lossy(&said?)),
            None => true,
        };
        Ok((bytes, running))
    };
    let result = execute();
    if let Some(reason) = refused {
        return Outcome::NotStarted(reason);
    }
    match result {
        Ok((bytes, running)) => Outcome::ToolVerified { bytes, mega_marker: None, running },
        Err(error) if started => Outcome::Uncertain(error.to_string()),
        Err(error) if reset.get() => Outcome::NotStarted(format!(
            "{}. To go back to the old sketch, press RESET on the board.",
            error.to_string().trim_end_matches('.')
        )),
        Err(error) => Outcome::NotStarted(error.to_string()),
    }
}

/// Whether a chip starts its program, from what its ROM says after a reset.
fn runs(esp8266: Option<Carrier>, said: &str) -> bool {
    match esp8266 {
        None => !said.contains(WAITING),
        // Nothing may connect the reset line of a module, and then it says nothing.
        Some(Carrier::Bare) => said.contains(ESP8266_PROGRAM),
        Some(Carrier::NodeMcu | Carrier::D1Mini) => !said.contains(ESP8266_WAITING),
    }
}

/// Make sure that an ESP8266 waits for a program. Otherwise the board goes back to its old sketch.
#[cfg(target_os = "linux")]
fn check_esp8266(relay: &Relay, carrier: Carrier, authorize: impl Fn() -> Result<()>) -> Result<()> {
    rom::check_esp8266(relay.physical(), carrier, authorize).inspect_err(|_| {
        let _ = relay.hard_reset(true);
    })
}

/// Whether the board disconnected in its reset. The OS can take a moment to notice behind a USB hub.
fn left(lease: &Lease, #[cfg(target_os = "linux")] sys: &Path, check: impl Fn() -> Result<()>) -> Result<bool> {
    let deadline = Instant::now() + Duration::from_millis(500);
    let present = || {
        #[cfg(target_os = "linux")]
        {
            lease.grant.review.device.check(sys).is_ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            lease.grant.review.device.check().is_ok()
        }
    };
    while present() {
        check()?;
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}

/// The USB of an ESP32 chip has the hardware address of the chip as its serial number.
fn same_chip(before: &Port, port: &Port) -> bool {
    route::usb_jtag(port) && port.serial.is_some() && port.serial == before.serial
}

struct EspProgress {
    /// esptool reported a write, or that it finished one.
    writing: bool,
    sizes: Vec<usize>,
    total: usize,
    done: usize,
    region: usize,
    last_pct: u8,
    pending: String,
}

impl EspProgress {
    fn new(sizes: Vec<usize>) -> Self {
        let total = sizes.iter().sum::<usize>().max(1);
        Self { writing: false, sizes, total, done: 0, region: 0, last_pct: 0, pending: String::new() }
    }

    fn feed(&mut self, chunk: &[u8]) -> Vec<Progress> {
        let mut updates = Vec::new();
        self.pending.push_str(&String::from_utf8_lossy(chunk));
        while let Some(pos) = self.pending.find(['\n', '\r']) {
            let line = strip_ansi(&self.pending[..pos]);
            self.pending.drain(..=pos);
            let trimmed = line.trim();
            self.writing |= trimmed == VERIFIED_LINE || trimmed.starts_with("Writing at 0x");
            if trimmed == VERIFIED_LINE {
                if let Some(size) = self.sizes.get(self.region) {
                    self.done += size;
                    self.region += 1;
                }
                let pct = (5 + self.done.saturating_mul(92) / self.total).min(97) as u8;
                if pct > self.last_pct {
                    self.last_pct = pct;
                    updates.push(if self.region >= self.sizes.len() {
                        Progress::Verifying { percent: pct }
                    } else {
                        Progress::Flashing { percent: pct }
                    });
                }
            } else if let Some(rest) = trimmed.strip_prefix("Writing at 0x")
                // Such as `00011190 [==>      ]  10.6% 65536/616493 bytes...` or `00008000... (7 %)`
                && let Some((before, _)) = rest.split_once('%')
                && let Some(num) = before.split_whitespace().last().map(|num| num.trim_start_matches('('))
                && let Ok(reg_pct) = num.split('.').next().unwrap_or(num).parse::<usize>()
            {
                let cur = self.sizes.get(self.region).copied().unwrap_or(0);
                let written = self.done + cur.saturating_mul(reg_pct.min(100)) / 100;
                let pct = (5 + written.saturating_mul(90) / self.total).min(95) as u8;
                if pct > self.last_pct {
                    self.last_pct = pct;
                    updates.push(Progress::Flashing { percent: pct });
                }
            }
        }
        updates
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) mod tests;
