//! One supervised esptool 5.3.1 attempt for ESP32 multi-region uploads.
//! The physical tty stays in the parent under TIOCEXCL; esptool only sees a PTY.
use super::stage::Stage;
use super::{
    Lease, Outcome, Payload, Port, Progress, SYS, rom,
    route::{self, Route},
    serial::{self, Relay},
};
use crate::{
    Result,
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
const REGION_COUNT: usize = 4;
const VERIFIED_LINE: &str = "Hash of data verified.";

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
}

impl Backend {
    fn stage(&self, root: &Path, work: &Stage) -> Result<()> {
        match self {
            Self::Installed => {
                let path =
                    root.join("esp32/data/packages/esp32/tools/esptool_py").join(ESPTOOL_VERSION).join("esptool");
                let binary = pinned(&path, 32_000_000, ESPTOOL_SHA256)?;
                work.write("esptool", &binary, 0o500)
            }
            #[cfg(test)]
            Self::Fixture(script) | Self::Reconnects { script, .. } => work.write("esptool", script, 0o500),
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
    let mut execute = || -> Result<(usize, bool)> {
        progress(Progress::Preparing);
        control.check(deadline)?;
        let Payload::Esp32 { chip, ref boot, ref partitions, ref ota, ref app } = lease.payload else {
            return Err("Expected ESP32 firmware payload".into());
        };
        let chip_arg = chip_name(chip).ok_or("Unsupported ESP32 chip ID")?;
        let boot_addr = format!("0x{:x}", bootloader_offset(chip)?);
        let tools = live::desktop_tools(root)?;
        let stage = Stage::create(&tools.root)?;
        backend.stage(root, &stage)?;
        for (name, bytes) in [
            ("bootloader.bin", boot.as_slice()),
            ("partitions.bin", partitions.as_slice()),
            ("boot_app0.bin", ota.as_slice()),
            ("application.bin", app.as_slice()),
        ] {
            stage.write(name, bytes, 0o400)?;
            if live::read(&stage.0.join(name), bytes.len() as u64)? != bytes {
                return Err("Staged ESP32 firmware changed".into());
            }
        }
        let region_sizes = [boot.len(), partitions.len(), ota.len(), app.len()];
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
                    rom::prepare(relay.physical(), chip, authorize)?;
                    Ok(Some(relay))
                }
                Backend::Installed => Ok(Some(Relay::open_esp32(device, authorize)?)),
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
                    let relay = Relay::simulated(port.try_clone()?)?;
                    rom::prepare(relay.physical(), chip, authorize)?;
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
        let args = [
            "--chip",
            chip_arg,
            "--port",
            &port,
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
            &boot_addr,
            "bootloader.bin",
            "0x8000",
            "partitions.bin",
            "0xe000",
            "boot_app0.bin",
            "0x10000",
            "application.bin",
        ];
        progress(Progress::WritingAndVerifying);
        authorize()?;
        let mut next = Instant::now();
        stage.writing()?;
        authorize()?;
        started = true;
        let parser = std::sync::Mutex::new((EspProgress::new(region_sizes), Vec::new()));
        let on_stdout = |chunk: &[u8]| {
            if let Ok(mut g) = parser.lock() {
                let updates = g.0.feed(chunk);
                g.1.extend(updates);
            }
        };
        let logs = process::run_with_stream(
            control,
            root,
            &stage.0,
            &stage.0.join("esptool"),
            &args,
            deadline,
            Some(&on_stdout),
            None,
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
        )?;
        if let Ok(mut g) = parser.lock() {
            for update in g.1.drain(..) {
                progress(update);
            }
        }
        device.check(sys)?;
        progress(Progress::CheckingReport);
        control.check(deadline)?;
        if logs.iter().any(|log| log.discarded_bytes != 0) {
            return Err("esptool output truncated".into());
        }
        let verified = verified_regions(&logs);
        if verified != REGION_COUNT {
            return Err(format!("Expected {REGION_COUNT} verified ESP32 regions, saw {verified}").into());
        }
        let running = match relay.as_ref().map(Relay::esp32_hard_reset) {
            // The new sketch may switch the USB of its chip off as soon as it starts.
            Some(Err(_)) if native => false,
            Some(running) => running?,
            None => true,
        };
        Ok((region_sizes.iter().sum(), running))
    };
    match execute() {
        Ok((bytes, running)) => Outcome::ToolVerified { bytes, mega_marker: None, running },
        Err(error) if started => Outcome::Uncertain(error.to_string()),
        Err(error) if reset.get() => Outcome::NotStarted(format!(
            "{}. To go back to the old sketch, press RESET on the board.",
            error.to_string().trim_end_matches('.')
        )),
        Err(error) => Outcome::NotStarted(error.to_string()),
    }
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
    sizes: [usize; REGION_COUNT],
    total: usize,
    done: usize,
    region: usize,
    last_pct: u8,
    pending: String,
}

impl EspProgress {
    fn new(sizes: [usize; REGION_COUNT]) -> Self {
        let total = sizes.iter().sum::<usize>().max(1);
        Self { sizes, total, done: 0, region: 0, last_pct: 0, pending: String::new() }
    }

    fn feed(&mut self, chunk: &[u8]) -> Vec<Progress> {
        let mut updates = Vec::new();
        self.pending.push_str(&String::from_utf8_lossy(chunk));
        while let Some(pos) = self.pending.find(['\n', '\r']) {
            let line = strip_ansi(&self.pending[..pos]);
            self.pending.drain(..=pos);
            let trimmed = line.trim();
            if trimmed == VERIFIED_LINE {
                if self.region < REGION_COUNT {
                    self.done += self.sizes[self.region];
                    self.region += 1;
                }
                let pct = (5 + self.done.saturating_mul(92) / self.total).min(97) as u8;
                if pct > self.last_pct {
                    self.last_pct = pct;
                    updates.push(if self.region >= REGION_COUNT {
                        Progress::Verifying { percent: pct }
                    } else {
                        Progress::Flashing { percent: pct }
                    });
                }
            } else if let Some(rest) = trimmed.strip_prefix("Writing at 0x")
                // Such as `00011190 [==>      ]  10.6% 65536/616493 bytes...`
                && let Some((before, _)) = rest.split_once('%')
                && let Some(num) = before.split_whitespace().last()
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
mod tests {
    use super::*;
    use crate::{
        boards::{self, Board},
        desktop::ports::{
            scan,
            upload::{Decision, Review, tests::Fake},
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
            fixture_lease(&sys, board, payload)?,
            Backend::Fixture(fail_script),
            TIMEOUT,
            |_| {},
        );
        assert!(matches!(out, Outcome::Uncertain(_)));
        assert_eq!(fs::read_dir(&root)?.count(), 0);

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
        let mut p = EspProgress::new([10_000, 3_000, 8_000, 279_000]);
        let u1 = p.feed(b"\rWriting at 0x00001000 [==============================] 100.0% 6143/6143 bytes... \nHash of data verified.\n");
        assert!(matches!(u1.last(), Some(Progress::Flashing { percent }) if (6..=12).contains(percent)));
        let _ = p.feed(b"Hash of data verified.\nHash of data verified.\n");
        let u2 =
            p.feed(b"\rWriting at 0x0008ac43 [==============>               ]  50.5% 70000/138600 bytes... \n");
        assert!(matches!(u2.last(), Some(Progress::Flashing { percent }) if (48..=58).contains(percent)));
        let u3 = p.feed(b"\rWriting at 0x00054000 [==============================] 100.0% 138600/138600 bytes... \nHash of data verified.\n");
        assert_eq!(u3.last(), Some(&Progress::Verifying { percent: 97 }));
    }
}
