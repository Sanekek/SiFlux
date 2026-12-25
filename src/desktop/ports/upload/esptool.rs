//! One supervised esptool attempt: 5.3.1 with four files for ESP32 chips, 3.0 with one for the ESP8266.
//! The physical tty stays in the parent under TIOCEXCL; esptool only sees a PTY.
use super::stage::Stage;
use super::{
    Lease, Outcome, Payload, Port, Progress, SYS, esptool3, rom,
    route::{self, Route},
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
    #[cfg(test)]
    Fixture(&'static [u8]),
    /// The board disconnects and comes back with this port.
    #[cfg(test)]
    Reconnects {
        script: &'static [u8],
        port: std::fs::File,
        by_reset: bool,
    },
    /// An ESP8266 behind this port. The installed tool runs if there is no script.
    #[cfg(test)]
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
            Self::Installed if esp8266 => esptool3::stage(control, root, work, deadline),
            Self::Installed => {
                let path =
                    root.join("esp32/data/packages/esp32/tools/esptool_py").join(ESPTOOL_VERSION).join("esptool");
                let binary = pinned(&path, 32_000_000, ESPTOOL_SHA256)?;
                work.write("esptool", &binary, 0o500)
            }
            #[cfg(test)]
            Self::Simulated { script: None, .. } => esptool3::stage(control, root, work, deadline),
            #[cfg(test)]
            Self::Fixture(script)
            | Self::Reconnects { script, .. }
            | Self::Simulated { script: Some(script), .. } => work.write("esptool", script, 0o500),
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
    attempt(control, root, Path::new(SYS), lease, Backend::Installed, timeout, progress)
}

fn attempt(
    control: &process::Control,
    root: &Path,
    sys: &Path,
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
            stage.write(name, bytes, 0o400)?;
            if live::read(&stage.0.join(name), bytes.len() as u64)? != bytes {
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
                lease.validate(sys)
            };
            authorize()?;
            match &backend {
                Backend::Installed if native => {
                    let relay = if start {
                        Relay::open_usb_jtag(device, &reset, authorize)?
                    } else {
                        serial::wait_until_open_is_allowed(device, authorize)?;
                        Relay::open_waiting(device, libc::B115200, authorize)?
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
        };
        let mut relay = match open(&lease, true) {
            // The reset can make the chip connect again.
            Err(_) if reset.get() && left(&lease, sys, check)? => {
                let before = lease.grant.review.device.port.clone();
                lease.follow(sys, check, |port| same_chip(&before, port))?;
                open(&lease, false)?
            }
            other => other?,
        };
        let device = &lease.grant.review.device;
        let authorize = || -> Result<()> {
            check()?;
            lease.validate(sys)
        };
        let port = relay.as_ref().map_or("fixture", |r| r.name.as_str()).to_owned();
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
        let logs = process::run_with_stream(
            control,
            root,
            &stage.0,
            &stage.0.join("esptool"),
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
                    device.check(sys).map_err(|_| io::Error::other("USB connection lost or changed"))?;
                    next = Instant::now() + Duration::from_millis(100);
                }
                if let Some(relay) = &mut relay {
                    relay.pump()?;
                }
                Ok(())
            },
        );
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
            let _ = relay.hard_reset(carrier.is_some());
        }
        let logs = logs?;
        device.check(sys)?;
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
        let running = match relay.as_ref().map(|relay| relay.hard_reset(carrier.is_some())) {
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
fn check_esp8266(relay: &Relay, carrier: Carrier, authorize: impl Fn() -> Result<()>) -> Result<()> {
    rom::check_esp8266(relay.physical(), carrier, authorize).inspect_err(|_| {
        let _ = relay.hard_reset(true);
    })
}

/// Whether the board disconnected in its reset. Linux can take a moment to notice behind a USB hub.
fn left(lease: &Lease, sys: &Path, check: impl Fn() -> Result<()>) -> Result<bool> {
    let deadline = Instant::now() + Duration::from_millis(500);
    while lease.grant.review.device.check(sys).is_ok() {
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

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        boards::{self, Board},
        desktop::ports::{
            scan,
            upload::{Decision, Review, esptool3::tests::Fault, tests::Fake},
        },
    };
    use ring::digest;
    use std::{
        fs::{self, DirBuilder},
        os::unix::fs::DirBuilderExt,
        path::PathBuf,
    };

    fn esp_image(chip: u16, fill: u8, len: usize) -> Vec<u8> {
        let mut bytes = vec![fill; len];
        bytes[0] = 0xe9;
        bytes[1] = 1;
        bytes[12..14].copy_from_slice(&chip.to_le_bytes());
        bytes[23] = 1;
        let (body, hash) = bytes.split_at_mut(len - 32);
        let digest = digest::digest(&digest::SHA256, body);
        hash.copy_from_slice(digest.as_ref());
        bytes
    }

    fn esp_payload(chip: u16) -> Payload {
        let boot = esp_image(chip, 0x11, 96);
        let app = esp_image(chip, 0x5a, 128);
        let mut partitions = vec![0xff; 0xc00];
        partitions[64..76].copy_from_slice(&[0xaa, 0x50, 0, 0x10, 0, 0, 1, 0, 0, 0, 0x14, 0]);
        let ota = vec![0x33; 0x2000];
        Payload::Esp32 { chip, boot, partitions, ota, app }
    }

    /// Uploads a build with the installed tool to a simulated board.
    pub fn check_real_tool(root: &Path, firmware: &super::super::Firmware) -> Result<()> {
        let Payload::Esp8266 { image } = &firmware.payload else { return Err("Not for an ESP8266".into()) };
        let sys = Fake::new()?;
        for fault in
            [None, Some(Fault::Held), Some(Fault::Flash), Some(Fault::Chip(0x00f0_1d83)), Some(Fault::Silence)]
        {
            let (board, port, _) = super::super::serial::pseudo()?;
            let (lines, changes) = std::sync::mpsc::channel();
            let chip = std::thread::spawn(move || esptool3::tests::chip(board, &changes, fault));
            let mut phases = vec![];
            let outcome = attempt(
                &process::Control::default(),
                root,
                &sys.0,
                fixture_lease(&sys, firmware.board, firmware.payload.clone())?,
                Backend::Simulated { script: None, port, lines: Some(lines) },
                TIMEOUT,
                |phase| phases.push(phase),
            );
            let (flash, resets) = chip.join().unwrap();
            assert_eq!(resets, usize::from(!matches!(fault, Some(Fault::Flash))), "{fault:?}");
            let written = flash.iter().any(|byte| *byte != 0xff);
            match (fault, &outcome) {
                (None | Some(Fault::Held), Outcome::ToolVerified { bytes, running, .. }) => {
                    assert_eq!((*bytes, *running), (image.len(), fault.is_none()));
                    assert!(flash.starts_with(image) && flash[image.len()..].iter().all(|byte| *byte == 0xff));
                    let flashing = phases.iter().filter(|phase| matches!(phase, Progress::Flashing { .. }));
                    assert!(flashing.count() > 5, "{phases:?}");
                    assert_eq!(
                        phases[phases.len() - 2..],
                        [Progress::Verifying { percent: 97 }, Progress::CheckingReport]
                    );
                }
                (Some(Fault::Flash), Outcome::Uncertain(_)) => assert!(written),
                (Some(Fault::Chip(_)), Outcome::NotStarted(error)) => {
                    assert!(error.contains("an ESP32, not an ESP8266") && !written, "{error}");
                }
                (Some(Fault::Silence), Outcome::NotStarted(error)) => {
                    assert!(error.contains("did not answer") && !written, "{error}");
                }
                _ => panic!("{fault:?}: {outcome:?}"),
            }
            assert!(!root.join(".siflux-upload-v1").exists());
        }
        Ok(())
    }

    fn fixture_lease(sys: &Fake, board: Board, payload: Payload) -> Result<Lease> {
        let port = scan(&sys.0)?.ports[0].clone();
        let device = super::super::Device::identify(&sys.0, &port)?;
        let review =
            Review { device, route: route::find(board, &payload, &port)?, board, manifest: serde_json::json!({}) };
        Ok(Lease { grant: review.decide(Decision::ConfirmBoardResetAndUpload)?, payload, followed: false })
    }

    fn fixture_root(sys: &Fake) -> Result<PathBuf> {
        let root = sys.0.join("tools µ");
        DirBuilder::new().mode(0o700).recursive(true).create(&root)?;
        Ok(root)
    }

    #[test]
    fn esptool_runner_checks_arguments_and_four_ansi_verified_regions() -> Result<()> {
        if super::super::serial::isolated_test_parent()? {
            return Ok(());
        }
        let sys = Fake::new()?;
        let board = boards::find("esp32").unwrap();
        let payload = esp_payload(0);
        let root = fixture_root(&sys)?;
        let ok_script = br#"#!/bin/sh
set -eu
test "$#" = 26
test "$1" = "--chip" && test "$2" = "esp32"
test "$3" = "--port" && test "$4" = "fixture"
test "$5" = "--baud" && test "$6" = "115200"
test "$7" = "--before" && test "$8" = "no-reset"
test "$9" = "--after" && test "${10}" = "no-reset"
test "${11}" = "write-flash"
test "${12}" = "-z"
test "${13}" = "--flash-mode" && test "${14}" = "keep"
test "${15}" = "--flash-freq" && test "${16}" = "keep"
test "${17}" = "--flash-size" && test "${18}" = "keep"
test "${19}" = "0x1000" && test "${20}" = "bootloader.bin"
test "${21}" = "0x8000" && test "${22}" = "partitions.bin"
test "${23}" = "0xe000" && test "${24}" = "boot_app0.bin"
test "${25}" = "0x10000" && test "${26}" = "application.bin"
check_file() {
    file=$1
    expected_size=$2
    expected_sha=$3
    test "$(wc -c < "$file")" = "$expected_size"
    set -- $(sha256sum "$file")
    test "$1" = "$expected_sha"
}
check_file bootloader.bin 96 6bc257e2eb51d6b74c10ddeb35c0cd724c5b4bbcb3ecdf0d2569d5be9e17d760
check_file partitions.bin 3072 2c43de620f5613a61731eb1b055a68da607a1f7802dfb18e1c991a4fce39d441
check_file boot_app0.bin 8192 e9b571ec1b0294aea79c4a906dbf32251a3a0efc8ed1cbf21b202157b6be2eca
check_file application.bin 128 d8126fba2393ed3207e8f34c797c0513448874da1b4d77b8a08d4fde8dfc043d
esc=$(printf '\033')
printf '%s[1A%s[2KHash of data verified.\n' "$esc" "$esc"
printf '%s[1A%s[2KHash of data verified.\n' "$esc" "$esc"
printf 'Hash of data verified.\n'
printf '%s[1A%s[2KHash of data verified.\n' "$esc" "$esc"
"#;
        let mut phases = vec![];
        let out = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            fixture_lease(&sys, board, payload.clone())?,
            Backend::Fixture(ok_script),
            TIMEOUT,
            |p| phases.push(p),
        );
        assert_eq!(
            out,
            Outcome::ToolVerified { bytes: 96 + 0xc00 + 0x2000 + 128, mega_marker: None, running: true }
        );
        // Each verified region advances the percentage by its share of the image.
        assert_eq!(
            phases,
            [
                Progress::Preparing,
                Progress::WritingAndVerifying,
                Progress::Flashing { percent: 5 },
                Progress::Flashing { percent: 30 },
                Progress::Flashing { percent: 95 },
                Progress::Verifying { percent: 97 },
                Progress::CheckingReport,
            ]
        );
        assert_eq!(fs::read_dir(&root)?.count(), 0);

        let soc_script = br#"#!/bin/sh
set -eu
test "$#" = 26
test "$1" = "--chip" && test "$2" = "esp32c3"
test "$19" = "0x0" && test "$20" = "bootloader.bin"
printf 'Hash of data verified.\n%.0s' 1 2 3 4
"#;
        let out = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            fixture_lease(&sys, board, esp_payload(5))?,
            Backend::Fixture(soc_script),
            TIMEOUT,
            |_| {},
        );
        assert_eq!(
            out,
            Outcome::ToolVerified { bytes: 96 + 0xc00 + 0x2000 + 128, mega_marker: None, running: true }
        );
        assert_eq!(fs::read_dir(&root)?.count(), 0);

        let short_script = br#"#!/bin/sh
printf '\033[1A\033[2KHash of data verified.\n'
echo "Hash of data verified."
"#;
        let out = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            fixture_lease(&sys, board, payload.clone())?,
            Backend::Fixture(short_script),
            TIMEOUT,
            |_| {},
        );
        assert!(
            matches!(out, Outcome::Uncertain(msg) if msg.contains("Expected 4 verified ESP32 regions, saw 2"))
        );
        assert_eq!(fs::read_dir(&root)?.count(), 0);

        let fail_script = br#"#!/bin/sh
echo "Hash of data verified."
exit 1
"#;
        let out = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            fixture_lease(&sys, board, payload.clone())?,
            Backend::Fixture(fail_script),
            TIMEOUT,
            |_| {},
        );
        assert!(matches!(out, Outcome::Uncertain(_)));
        assert_eq!(fs::read_dir(&root)?.count(), 0);

        for (script, reason) in [
            (
                &b"#!/bin/sh
printf '\\nA fatal error occurred: This chip is ESP8266, not ESP32. Wrong chip argument?\\n' >&2
exit 2
"[..],
                Some("an ESP8266, not an ESP32"),
            ),
            (
                b"#!/bin/sh
echo 'A fatal error occurred: Failed to connect to ESP32: No serial data received.' >&2
exit 2
",
                Some("Hold BOOT"),
            ),
            // Only the state before the first write is certain.
            (
                b"#!/bin/sh
echo 'Writing at 0x00001000 [>    ]   1.0% 100/10000 bytes...'
echo 'A fatal error occurred: Failed to connect to ESP32: No serial data received.' >&2
exit 2
",
                None,
            ),
        ] {
            let out = attempt(
                &process::Control::default(),
                &root,
                &sys.0,
                fixture_lease(&sys, board, payload.clone())?,
                Backend::Fixture(script),
                TIMEOUT,
                |_| {},
            );
            match (&out, reason) {
                (Outcome::NotStarted(said), Some(reason)) => assert!(said.contains(reason), "{said}"),
                (Outcome::Uncertain(_), None) => {}
                _ => panic!("{reason:?}: {out:?}"),
            }
            assert_eq!(fs::read_dir(&root)?.count(), 0);
        }
        assert_eq!(refusal("This chip is \u{202e}evil, not ESP32. Wrong chip argument?"), None);

        let bad = esp_payload(99);
        let out = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            fixture_lease(&sys, board, bad)?,
            Backend::Fixture(ok_script),
            TIMEOUT,
            |_| {},
        );
        assert!(matches!(out, Outcome::NotStarted(msg) if msg.contains("Unsupported ESP32 chip ID")));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn an_esp8266_gets_one_file_from_the_older_tool() -> Result<()> {
        if super::super::serial::isolated_test_parent()? {
            return Ok(());
        }
        const SCRIPT: &[u8] = br#"#!/bin/sh
set -eu
touch ../started
port=$4
case $port in /dev/pts/*) ;; *) exit 3;; esac
test "$*" = "--chip esp8266 --port $port --baud 115200 --before no_reset --after no_reset write_flash -z --flash_mode keep --flash_freq keep --flash_size keep 0x0 application.bin"
test "$(wc -c < application.bin)" = 5000
printf 'Writing at 0x00000000... (50 %%)\rWriting at 0x00004000... (100 %%)\nWrote 5000 bytes\n'
printf 'Hash of data verified.\n'
"#;
        let sys = Fake::new()?;
        let root = fixture_root(&sys)?;
        let started = root.join("started");
        let control = process::Control::default();
        let upload = |id: &str, fault: Option<Fault>, adapter: bool, control: &process::Control| {
            let (board, port, _) = super::super::serial::pseudo().unwrap();
            let (lines, changes) = std::sync::mpsc::channel();
            let chip = std::thread::spawn(move || esptool3::tests::chip(board, &changes, fault));
            let payload = Payload::Esp8266 { image: vec![0xe9; 5000] };
            let lease = fixture_lease(&sys, boards::find(id).unwrap(), payload).unwrap();
            let mut phases = vec![];
            let backend = Backend::Simulated { script: Some(SCRIPT), port, lines: adapter.then_some(lines) };
            let outcome = attempt(control, &root, &sys.0, lease, backend, TIMEOUT, |phase| phases.push(phase));
            let (_, resets) = chip.join().unwrap();
            assert_eq!(fs::read_dir(&root).unwrap().count(), usize::from(started.exists()));
            (outcome, phases, resets)
        };
        for id in ["nodemcu", "d1-mini", "esp8266"] {
            // The last adapter cannot restart the chip.
            for (fault, adapter) in [(None, true), (Some(Fault::Held), true), (None, false)] {
                let (outcome, phases, resets) = upload(id, fault, adapter, &control);
                let running = fault.is_none() && adapter;
                assert_eq!(outcome, Outcome::ToolVerified { bytes: 5000, mega_marker: None, running });
                assert_eq!(resets, usize::from(adapter));
                let flashing = |percent| Progress::Flashing { percent };
                let checked = Progress::Verifying { percent: 97 };
                assert_eq!(phases[2..], [flashing(50), flashing(95), checked, Progress::CheckingReport]);
                fs::remove_file(&started)?;
            }
        }
        let cancelled = process::Control::default();
        cancelled.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        for (id, fault, control, reason) in [
            ("nodemcu", Some(Fault::Silence), &control, "Hold FLASH, upload again"),
            ("d1-mini", Some(Fault::Silence), &control, "Connect D3 to GND, press RESET"),
            ("esp8266", Some(Fault::Silence), &control, "Connect GPIO0 to GND"),
            ("nodemcu", Some(Fault::Chip(0x00f0_1d83)), &control, "has an ESP32, not an ESP8266"),
            ("nodemcu", Some(Fault::Chip(0x0000_07c6)), &control, "has an ESP32-S2, not an ESP8266"),
            ("nodemcu", Some(Fault::Chip(9)), &control, "has another chip, not an ESP8266"),
            ("nodemcu", None, &cancelled, "cancelled"),
        ] {
            let (outcome, _, resets) = upload(id, fault, true, control);
            assert!(matches!(&outcome, Outcome::NotStarted(e) if e.contains(reason)), "{outcome:?}");
            assert_eq!(resets, usize::from(fault.is_some()), "back to the old sketch");
            assert!(!started.exists());
        }
        Ok(())
    }

    #[test]
    fn the_rom_tells_whether_the_program_starts() {
        let program = "ets Jan  8 2013,rst cause:2, boot mode:(3,6)\r\n";
        let waiting = "ets Jan  8 2013,rst cause:2, boot mode:(1,6)\r\n";
        for (carrier, said, expected) in [
            (None, "ESP32 ready\r\n", true),
            (None, "", true),
            (None, "rst:0x15,boot:0x0 (DOWNLOAD(USB/UART0))\r\nwaiting for download\r\n", false),
            (Some(Carrier::NodeMcu), program, true),
            (Some(Carrier::NodeMcu), waiting, false),
            (Some(Carrier::D1Mini), waiting, false),
            // The adapter may not have the unusual speed of the ROM.
            (Some(Carrier::D1Mini), "\u{fffd}x", true),
            (Some(Carrier::Bare), program, true),
            (Some(Carrier::Bare), waiting, false),
            (Some(Carrier::Bare), "", false),
        ] {
            assert_eq!(runs(carrier, said), expected, "{carrier:?} {said}");
        }
    }

    #[test]
    fn built_in_usb_may_reconnect_once_with_the_same_serial_number() -> Result<()> {
        if super::super::serial::isolated_test_parent()? {
            return Ok(());
        }
        const ID: &str = "303a:1001";
        const SERIAL: Option<&str> = Some("AA:BB:CC:00:11:22");
        const VERIFIED: &[u8] =
            b"#!/bin/sh\ntest $2 = esp32s3 && touch ../started\nprintf 'Hash of data verified.\\n%.0s' 1 2 3 4\n";
        let sys = Fake::new()?;
        let root = fixture_root(&sys)?;
        let started = root.join("started");
        let upload = |backend: Backend, change: &(dyn Fn() + Sync)| -> Outcome {
            let _ = fs::remove_file(&started);
            sys.replace(ID, SERIAL).unwrap();
            let lease = fixture_lease(&sys, boards::find("esp32s3").unwrap(), esp_payload(9)).unwrap();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(100));
                    change();
                });
                attempt(&process::Control::default(), &root, &sys.0, lease, backend, TIMEOUT, |_| {})
            })
        };
        let good =
            |running| Outcome::ToolVerified { bytes: 96 + 0xc00 + 0x2000 + 128, mega_marker: None, running };
        assert_eq!(upload(Backend::Fixture(VERIFIED), &|| {}), good(true));
        assert!(started.exists());

        for (id, reason) in [(9, None), (5, Some("has an ESP32-C3, not an ESP32-S3"))] {
            let (board, physical, _) = super::super::serial::pseudo()?;
            let chip = std::thread::spawn(move || rom::tests::chip(board, Some(id), 0, b""));
            let backend = Backend::Reconnects { script: VERIFIED, port: physical, by_reset: true };
            let outcome = upload(backend, &|| sys.replace(ID, SERIAL).unwrap());
            let stopped = chip.join().unwrap();
            match reason {
                None => {
                    // A pseudoterminal has no RTS line, so nobody can tell whether the sketch started.
                    assert_eq!(outcome, good(false));
                    assert_eq!(stopped.len(), 6, "the watchdogs");
                }
                Some(reason) => {
                    assert!(
                        matches!(&outcome, Outcome::NotStarted(e) if e.contains(reason) && e.contains("press RESET")),
                        "{outcome:?}"
                    );
                }
            }
            assert_eq!(started.exists(), reason.is_none());
        }
        // Another chip on the same USB port, one without a serial number, and none at all.
        // The approval does not cover a board that disconnected before SiFlux restarted it.
        let changes: [(&(dyn Fn() + Sync), bool, &str); 4] = [
            (&|| sys.replace(ID, Some("AA:BB:CC:00:11:33")).unwrap(), true, "did not come back as expected"),
            (&|| sys.replace(ID, None).unwrap(), true, "did not come back as expected"),
            (&|| sys.unplug().unwrap(), true, "did not come back on its USB port"),
            (&|| sys.replace(ID, SERIAL).unwrap(), false, "The board disconnected"),
        ];
        for (change, by_reset, reason) in changes {
            let (_board, port, _) = super::super::serial::pseudo()?;
            let outcome = upload(Backend::Reconnects { script: VERIFIED, port, by_reset }, change);
            assert!(matches!(&outcome, Outcome::NotStarted(e) if e.contains(reason)), "{outcome:?}");
            assert!(!started.exists());
        }
        Ok(())
    }

    #[test]
    fn esptool_refuses_missing_changed_or_linked_tools() -> Result<()> {
        use std::os::unix::fs::symlink;
        let sys = Fake::new()?;
        let path = sys.0.join("esptool");
        assert!(pinned(&path, 64, ESPTOOL_SHA256).is_err());
        fs::write(&path, b"changed")?;
        assert!(pinned(&path, 64, ESPTOOL_SHA256).is_err());
        let digest = live::sha(b"changed");
        let link = sys.0.join("linked");
        symlink(&path, &link)?;
        assert!(pinned(&link, 64, &digest).is_err());
        Ok(())
    }

    #[test]
    fn esptool_cancel_after_launch_releases_lease_for_fresh_recovery() -> Result<()> {
        interrupted_upload(false)
    }

    #[test]
    fn esptool_rejects_replaced_tty_during_write_and_allows_fresh_recovery() -> Result<()> {
        interrupted_upload(true)
    }

    fn interrupted_upload(replace_tty: bool) -> Result<()> {
        if super::super::serial::isolated_test_parent()? {
            return Ok(());
        }
        use std::{sync::atomic::Ordering, thread};

        let sys = Fake::new()?;
        let root = fixture_root(&sys)?;
        let board = boards::find("esp32").unwrap();
        let approve = || -> Result<Lease> {
            let lease = fixture_lease(&sys, board, esp_payload(0))?;
            lease.grant.review.device.lock_usb()?;
            Ok(lease)
        };
        let first = approve()?;
        assert!(approve().is_err());
        let control = process::Control::default();
        let marker = root.join("started");
        let out = thread::scope(|scope| {
            scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(3);
                while !marker.exists() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                if replace_tty {
                    // Same path and metadata, but the original tty object is gone.
                    let target = fs::canonicalize(sys.0.join("class/tty/ttyUSB0")).unwrap();
                    fs::rename(&target, target.with_file_name("old-tty")).unwrap();
                    fs::create_dir(target).unwrap();
                } else {
                    control.cancelled.store(true, Ordering::Relaxed);
                }
            });
            attempt(
                &control,
                &root,
                &sys.0,
                first,
                Backend::Fixture(b"#!/bin/sh\necho start >> ../started\nexec sleep 10\n"),
                Duration::from_secs(5),
                |_| {},
            )
        });
        let reason = if replace_tty { "USB connection lost or changed" } else { "cancelled" };
        assert!(matches!(&out, Outcome::Uncertain(msg) if msg.contains(reason)), "{out:?}");
        assert_eq!(fs::read_to_string(&marker)?, "start\n");
        fs::remove_file(marker)?;
        assert_eq!(fs::read_dir(&root)?.count(), 0);

        let recovered = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            approve()?,
            Backend::Fixture(b"#!/bin/sh\nprintf 'Hash of data verified.\\n%.0s' 1 2 3 4\n"),
            Duration::from_secs(5),
            |_| {},
        );
        assert!(matches!(recovered, Outcome::ToolVerified { .. }), "{recovered:?}");
        Ok(())
    }

    #[test]
    fn esptool_cancel_and_timeout_are_safe() -> Result<()> {
        if super::super::serial::isolated_test_parent()? {
            return Ok(());
        }
        const BLOCK: &[u8] = b"#!/bin/sh\ntouch ../started\nsleep 20 &\nwait\n";
        let sys = Fake::new()?;
        let board = boards::find("esp32").unwrap();
        let payload = esp_payload(0);
        let root = fixture_root(&sys)?;
        let cancelled = process::Control::default();
        cancelled.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        let out = attempt(
            &cancelled,
            &root,
            &sys.0,
            fixture_lease(&sys, board, payload.clone())?,
            Backend::Fixture(BLOCK),
            TIMEOUT,
            |_| {},
        );
        assert!(matches!(out, Outcome::NotStarted(_)));
        let marker = root.join("started");
        assert!(!marker.exists());
        let out = attempt(
            &process::Control::default(),
            &root,
            &sys.0,
            fixture_lease(&sys, board, payload)?,
            Backend::Fixture(BLOCK),
            Duration::from_millis(300),
            |_| {},
        );
        assert!(matches!(out, Outcome::Uncertain(_)), "{out:?}");
        assert!(marker.exists());
        fs::remove_file(&marker)?;
        assert_eq!(fs::read_dir(&root)?.count(), 0);
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn esp_progress_tracks_weighted_regions_and_verify() {
        let mut p = EspProgress::new(vec![10_000, 3_000, 8_000, 279_000]);
        let u1 = p.feed(b"\rWriting at 0x00001000 [==============================] 100.0% 6143/6143 bytes... \nHash of data verified.\n");
        assert!(matches!(u1.last(), Some(Progress::Flashing { percent }) if (6..=12).contains(percent)));
        let _ = p.feed(b"Hash of data verified.\nHash of data verified.\n");
        let u2 =
            p.feed(b"\rWriting at 0x0008ac43 [==============>               ]  50.5% 70000/138600 bytes... \n");
        assert!(matches!(u2.last(), Some(Progress::Flashing { percent }) if (48..=58).contains(percent)));
        let u3 = p.feed(b"\rWriting at 0x00054000 [==============================] 100.0% 138600/138600 bytes... \nHash of data verified.\n");
        assert_eq!(u3.last(), Some(&Progress::Verifying { percent: 97 }));
        // Version 3 writes less. Its lines can arrive in pieces.
        let mut p = EspProgress::new(vec![100_000]);
        assert!(p.feed(b"\rWriting at 0x00008000... (4").is_empty());
        assert_eq!(p.feed(b"0 %)\r"), [Progress::Flashing { percent: 41 }]);
        assert_eq!(p.feed(b"Hash of data verified.\r\n"), [Progress::Verifying { percent: 97 }]);
    }
}
