//! Trusted desktop boundary for a single reset-capable open and one upload. No CLI, MCP, persisted grant
//! or user-supplied lock path.
use super::{Port, attachment_at, connection, scan};
use crate::{
    Result,
    boards::Board,
    live::{esp32, esp8266, firmware},
    process,
};
use serde_json::Value;
use std::{
    fs::File,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant, SystemTime},
};

mod avrdude;
mod esptool;
mod esptool3;
mod rom;
mod route;
mod stage;
#[cfg(test)]
pub(crate) use esptool::tests::check_real_tool;
use route::Route;
pub use stage::{Interrupted, recover_upload};
pub(super) mod serial;

pub(super) const SYS: &str = "/sys";
pub(super) const TTL: Duration = Duration::from_secs(30);
/// How long a board with built-in USB may take to come back after its restart.
const RECONNECT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

pub(super) struct Device {
    pub(super) port: Port,
    pub(super) location: String,
    usb: File,
    tty: File,
}

fn directory(path: &Path) -> Result<File> {
    Ok(File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)?)
}

fn same(a: &File, b: &File) -> Result<bool> {
    let (a, b) = (a.metadata()?, b.metadata()?);
    Ok(a.nlink() != 0 && b.nlink() != 0 && (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

impl Device {
    pub(super) fn identify(sys: &Path, selected: &Port) -> Result<Self> {
        let inventory = scan(sys)?;
        if inventory.truncated || inventory.skipped != 0 || selected.driver.is_none() {
            return Err("The list of USB ports is incomplete. Refresh it and choose the port again.".into());
        }
        if !inventory.ports.contains(selected) {
            let tty = &selected.tty;
            return Err(if inventory.ports.iter().any(|port| port.tty == *tty) {
                format!("A board was connected to /dev/{tty} after you chose it. Check which one it is and choose its port again.")
            } else {
                format!("No board is on /dev/{tty} any more. Connect it and choose its port again.")
            }
            .into());
        }
        if inventory.ports.iter().any(|p| {
            p.tty != selected.tty
                && p.vendor == selected.vendor
                && p.product == selected.product
                && (p.serial.is_none() || selected.serial.is_none() || p.serial == selected.serial)
        }) {
            return Err("Indistinguishable USB bridges. Disconnect other matching devices and refresh.".into());
        }
        // Only a name already validated by scan may reach the filesystem.
        let (port, usb, tty) = connection(sys, selected.tty.clone())?;
        if port != *selected {
            return Err("USB port changed during identification".into());
        }
        let location = usb.file_name().and_then(|n| n.to_str()).ok_or("Missing USB location")?.to_owned();
        // Pin both kernel directory objects, including for bridges without a
        // serial. A new enumeration at the same path must not inherit consent.
        Ok(Self { port, location, usb: directory(&usb)?, tty: directory(&tty)? })
    }

    pub(super) fn check(&self, sys: &Path) -> Result<()> {
        let current = Self::identify(sys, &self.port)?;
        if current.location != self.location || !same(&current.usb, &self.usb)? || !same(&current.tty, &self.tty)?
        {
            return Err("USB connection replaced. Review the board again.".into());
        }
        Ok(())
    }

    /// Whether the board left its USB port, unlike `check`, which also fails if another one joins.
    pub(super) fn is_unplugged(&self, sys: &Path) -> bool {
        !connection(sys, self.port.tty.clone())
            .and_then(|(_, usb, _)| same(&directory(&usb)?, &self.usb))
            .unwrap_or(false)
    }

    pub(super) fn lock_usb(&self) -> Result<()> {
        self.usb.try_lock().map_err(|_| "USB device busy or exclusive locking unavailable".into())
    }

    /// The device that took the place of this one on the same USB port, or `None` until it is complete.
    fn successor(&self, sys: &Path, expected: impl Fn(&Port) -> bool) -> Result<Option<Self>> {
        let inventory = scan(sys)?;
        if inventory.truncated || inventory.skipped != 0 {
            // The files of a new device appear one after the other.
            return Ok(None);
        }
        for port in inventory.ports {
            let Ok((port, usb, _)) = connection(sys, port.tty) else { return Ok(None) };
            if usb.file_name() != Some(self.location.as_ref()) {
                continue;
            }
            let Ok(usb) = directory(&usb) else { return Ok(None) };
            if same(&usb, &self.usb)? {
                return Ok(None);
            }
            if !expected(&port) {
                return Err(format!(
                    "The board did not come back as expected: USB device {:04x}:{:04x} appeared on its port. Check the board and choose its port again.",
                    port.vendor, port.product
                )
                .into());
            }
            return Self::identify(sys, &port).map(Some);
        }
        Ok(None)
    }
}

/// The port to keep selected after an upload, or `None` if the board is gone. `restarted` waits for a
/// board with built-in USB to come back on the same USB port and start its sketch.
pub fn after_upload(port: &Port, board: Board, restarted: bool) -> Option<Port> {
    after_upload_at(Path::new(SYS), port, board, restarted)
}

fn after_upload_at(sys: &Path, port: &Port, board: Board, restarted: bool) -> Option<Port> {
    let Some(before) = &port.connection else { return Some(port.clone()) };
    let place = |connection: &str| connection.split_once(':').map(|(place, _)| place.to_owned());
    let deadline = Instant::now() + RECONNECT;
    loop {
        // Between two connections the list is incomplete, so look again.
        let ports = scan(sys).map(|inventory| inventory.ports).unwrap_or_default();
        let found = ports.into_iter().find(|now| {
            if !restarted {
                return now == port;
            }
            let same_type = (now.vendor, now.product) == (port.vendor, port.product);
            now.connection.as_deref().and_then(place) == place(before)
                && !route::bootloader(board, now)
                && (same_type || route::sketch(board, now))
        });
        if found.is_some() || !restarted || Instant::now() >= deadline {
            return found;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// How long a board has to stay connected after its restart.
const STEADY: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 1000 });

/// The [attachment](super::attachment) of a board that restarts, once it stays connected at the same place as
/// `before`.
pub fn settled(port: &Port, before: &str) -> Option<String> {
    settled_at(Path::new(SYS), port, before)
}

fn settled_at(sys: &Path, port: &Port, before: &str) -> Option<String> {
    let usb_port = |place: &str| place.split_once(':').map(|(usb, _)| usb.to_owned());
    let deadline = Instant::now() + RECONNECT;
    let (mut place, mut since) = (attachment_at(sys, port), Instant::now());
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
        let now = attachment_at(sys, port);
        if now != place {
            (place, since) = (now, Instant::now());
        } else if place.is_some() && since.elapsed() >= STEADY {
            return place.filter(|place| usb_port(place) == usb_port(before));
        }
    }
    None
}

#[derive(Clone)]
pub(crate) enum Payload {
    Avr { hex: Vec<u8>, flash: Vec<u8> },
    Esp32 { chip: u16, boot: Vec<u8>, partitions: Vec<u8>, ota: Vec<u8>, app: Vec<u8> },
    Esp8266 { image: Vec<u8> },
}

impl Payload {
    /// What goes over the cable, roughly.
    fn bytes(&self) -> u64 {
        match self {
            Self::Avr { flash, .. } => flash.len() as u64,
            Self::Esp32 { app, .. } => app.len() as u64,
            Self::Esp8266 { image } => image.len() as u64,
        }
    }

    fn prepare(&self, board: Board) -> Result<Value> {
        match self {
            Self::Avr { hex, flash } => firmware::prepare(board, hex, flash),
            Self::Esp32 { chip, boot, partitions, ota, app } => {
                esp32::prepare_firmware(board, *chip, boot, partitions, ota, app)
            }
            Self::Esp8266 { image } => esp8266::prepare_firmware(board, image),
        }
    }
}

/// Owned bytes from a completed desktop compile. Never reconstructed from
/// mutable history files, an exported manifest, or a project-selected path.
pub struct Firmware {
    pub(crate) board: Board,
    pub(crate) payload: Payload,
}

impl Firmware {
    pub(crate) fn avr(board: Board, hex: Vec<u8>, flash: Vec<u8>) -> Self {
        Self { board, payload: Payload::Avr { hex, flash } }
    }

    pub(crate) fn esp32(
        board: Board,
        chip: u16,
        boot: Vec<u8>,
        partitions: Vec<u8>,
        ota: Vec<u8>,
        app: Vec<u8>,
    ) -> Self {
        Self { board, payload: Payload::Esp32 { chip, boot, partitions, ota, app } }
    }

    pub(crate) fn esp8266(board: Board, image: Vec<u8>) -> Self {
        Self { board, payload: Payload::Esp8266 { image } }
    }

    /// An empty image, for tests of the desktop. No review accepts it.
    #[doc(hidden)]
    pub fn blank(board: Board) -> Self {
        Self::avr(board, vec![], vec![])
    }

    pub fn review(&self, port: &Port) -> Result<Review> {
        Review::prepare(Path::new(SYS), port, self.board, &self.payload)
    }

    pub fn begin(&self, grant: Grant) -> Result<Lease> {
        if self.board != grant.review.board {
            return Err("Board changed after approval".into());
        }
        grant.acquire(Path::new(SYS), self.payload.clone())
    }
}

impl crate::desktop::Operation {
    /// Transfer the completed image to the desktop once, after worker success.
    pub fn take_firmware(&self) -> Option<Firmware> {
        self.0.firmware.lock().ok()?.take()
    }
}

/// Present all of these details to the local operator before confirmation.
pub struct Review {
    device: Device,
    route: Route,
    board: Board,
    manifest: Value,
}

impl Review {
    fn prepare(sys: &Path, port: &Port, board: Board, payload: &Payload) -> Result<Self> {
        let manifest = payload.prepare(board)?;
        let route = route::find(board, payload, port)?;
        let device = Device::identify(sys, port)?;
        device.check(sys)?;
        Ok(Self { device, route, board, manifest })
    }

    pub fn target(&self) -> (&Port, &str, &Value) {
        (&self.device.port, &self.device.location, &self.manifest)
    }

    /// With the settings that the firmware was built for.
    pub fn board(&self) -> Board {
        self.board
    }

    /// Whether the board may disconnect and come back once during the upload. The approval covers that.
    pub fn may_reconnect(&self) -> bool {
        self.route != Route::Bridge
    }

    /// Call only for explicit local confirmation of the physical board at
    /// this location, possible reset on open, this exact flash request, and
    /// one reconnect of a board with built-in USB.
    pub fn decide(self, decision: Decision) -> Result<Grant> {
        if decision == Decision::Deny {
            return Err("Upload declined".into());
        }
        Ok(Grant {
            check_marker: decision == Decision::ConfirmUploadAndMegaMarker,
            review: self,
            issued: Instant::now(),
            wall: SystemTime::now(),
        })
    }
}

#[derive(PartialEq)]
pub enum Decision {
    Deny,
    ConfirmBoardResetAndUpload,
    /// Also allow a three-second check for the bench fixture marker on the same descriptor.
    ConfirmUploadAndMegaMarker,
}

/// Non-cloneable. Even failed attempts consume the grant.
///
/// ```compile_fail
/// use embedded_lab::desktop::ports::upload::{Grant, Firmware};
/// fn replay(image: &Firmware, grant: Grant) {
///     let _ = image.begin(grant);
///     let _ = image.begin(grant);
/// }
/// ```
pub struct Grant {
    check_marker: bool,
    review: Review,
    issued: Instant,
    wall: SystemTime,
}

impl Grant {
    fn acquire(self, sys: &Path, payload: Payload) -> Result<Lease> {
        let review = &self.review;
        if payload.prepare(review.board)? != review.manifest {
            return Err("Firmware changed after approval. Review the new image.".into());
        }
        review.device.lock_usb()?;
        Lease { grant: self, payload, followed: false }.check(sys)
    }
}

/// Holds the per-USB-device advisory lock and the exact approved bytes.
/// Dropping the lease releases the lock. No physical operations are exposed.
#[must_use]
pub struct Lease {
    grant: Grant,
    payload: Payload,
    /// The approval covers one reconnect.
    followed: bool,
}

impl Lease {
    /// A failed check permanently invalidates the session.
    fn check(self, sys: &Path) -> Result<Self> {
        self.validate(sys)?;
        Ok(self)
    }

    fn validate(&self, sys: &Path) -> Result<()> {
        self.grant.review.device.check(sys)?;
        self.fresh()
    }

    /// Bound the delay before use, including elapsed time across suspend.
    fn fresh(&self) -> Result<()> {
        if self.grant.issued.elapsed() >= TTL || !matches!(self.grant.wall.elapsed(), Ok(elapsed) if elapsed < TTL)
        {
            return Err("Upload approval expired. Review the request again.".into());
        }
        Ok(())
    }

    /// Go on with the board after its restart: only the expected device, on the same USB port, within
    /// seconds, and once.
    fn follow(
        &mut self,
        sys: &Path,
        check: impl Fn() -> Result<()>,
        expected: impl Fn(&Port) -> bool,
    ) -> Result<()> {
        if std::mem::replace(&mut self.followed, true) {
            return Err("The board disconnected again. Check its cable and choose its port again.".into());
        }
        let deadline = Instant::now() + RECONNECT;
        let device = loop {
            check()?;
            self.fresh()?;
            if let Some(device) = self.grant.review.device.successor(sys, &expected)? {
                break device;
            }
            if Instant::now() >= deadline {
                // A crashed sketch of a Leonardo or Micro ignores the request. An ESP32 chip was reset itself.
                let advice = match self.grant.review.route {
                    Route::Caterina { .. } => " Upload again and press RESET on the board a second later.",
                    _ => "",
                };
                return Err(format!(
                    "The board did not come back on its USB port within {} seconds. Nothing was written.{advice}",
                    RECONNECT.as_secs()
                )
                .into());
            }
            thread::sleep(Duration::from_millis(50));
        };
        device.lock_usb()?;
        self.grant.review.device = device;
        self.validate(sys)
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Progress {
    Preparing,
    WritingAndVerifying,
    Flashing { percent: u8 },
    Verifying { percent: u8 },
    CheckingReport,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotStarted(String),
    /// The pinned tool reported a successful comparison. No independent
    /// readback or electrical observations are implied.
    ToolVerified {
        bytes: usize,
        mega_marker: Option<bool>,
        /// `false` if the board may still wait in upload mode.
        running: bool,
    },
    /// Never retry automatically, even on cancellation or a lost port.
    Uncertain(String),
}

/// One upload with the tool for the family of the board.
#[derive(Default)]
pub struct Upload {
    control: process::Control,
}

impl Upload {
    pub fn cancel(&self) {
        self.control.cancelled.store(true, Ordering::Relaxed);
    }

    /// Run off the UI thread. An attempt consumes the lease on every path.
    pub fn run(&self, root: &Path, lease: Lease, progress: impl FnMut(Progress)) -> Outcome {
        match lease.payload {
            Payload::Avr { .. } => avrdude::run(&self.control, root, lease, progress),
            Payload::Esp32 { .. } | Payload::Esp8266 { .. } => esptool::run(&self.control, root, lease, progress),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::PathBuf, process::Command, sync::atomic::AtomicU32};

    pub(super) const HEX: &[u8] = b":020000000102FB\n:00000001FF\n";
    pub(super) const IMAGE: &[u8] = &[1, 2];
    const USB: &str = "devices/usb1/1-2";

    pub(super) struct Fake(pub(super) PathBuf);
    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fake {
        pub(super) fn new() -> Result<Self> {
            let sys = Self(std::env::temp_dir().join(crate::live::new_id("USB µ")?));
            fs::create_dir_all(sys.0.join("class/tty"))?;
            sys.connect("1-2", "ttyUSB0")?;
            Ok(sys)
        }

        fn connect(&self, name: &str, tty: &str) -> Result<()> {
            self.plug(name, tty, "1a86:7523")
        }

        fn plug(&self, name: &str, tty: &str, id: &str) -> Result<()> {
            let usb = self.0.join("devices/usb1").join(name);
            let interface = usb.join(format!("{name}:1.0"));
            let target = interface.join(tty).join("tty").join(tty);
            fs::create_dir_all(&target)?;
            let (vendor, product) = id.split_once(':').ok_or("Missing colon")?;
            fs::write(usb.join("idVendor"), vendor)?;
            fs::write(usb.join("idProduct"), product)?;
            // As in Linux, every connection gets another number.
            static NUMBER: AtomicU32 = AtomicU32::new(1);
            fs::write(usb.join("devnum"), NUMBER.fetch_add(1, Ordering::Relaxed).to_string())?;
            symlink("../../drivers/ch341", interface.join("driver"))?;
            symlink(target, self.0.join("class/tty").join(tty))?;
            Ok(())
        }

        pub(super) fn unplug(&self) -> Result<()> {
            for tty in fs::read_dir(self.0.join("class/tty"))? {
                fs::remove_file(tty?.path())?;
            }
            let devices = self.0.join("devices/usb1");
            if devices.exists() {
                fs::remove_dir_all(devices)?;
            }
            Ok(())
        }

        /// The only device goes away and another one takes its place.
        pub(super) fn replace(&self, id: &str, serial: Option<&str>) -> Result<()> {
            self.unplug()?;
            // Before the port, because a scan could see it without its serial number.
            fs::create_dir_all(self.0.join(USB))?;
            if let Some(serial) = serial {
                fs::write(self.0.join(USB).join("serial"), serial)?;
            }
            self.plug("1-2", "ttyUSB0", id)
        }

        pub(super) fn review(&self, board: &str) -> Result<Review> {
            Review::prepare(
                &self.0,
                &scan(&self.0)?.ports[0],
                crate::boards::find(board).ok_or("Unknown board")?,
                &Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() },
            )
        }

        pub(super) fn approve_for(&self, board: &str, payload: Payload) -> Result<Lease> {
            let board = crate::boards::find(board).ok_or("Unknown board")?;
            let review = Review::prepare(&self.0, &scan(&self.0)?.ports[0], board, &payload)?;
            assert!(review.may_reconnect());
            review.decide(Decision::ConfirmBoardResetAndUpload)?.acquire(&self.0, payload)
        }

        pub(super) fn approve(&self) -> Result<Grant> {
            self.review("mega2560")?.decide(Decision::ConfirmBoardResetAndUpload)
        }
    }

    #[test]
    fn upload_handoff_is_single_use_and_bound_to_the_build_profile() -> Result<()> {
        let operation = crate::desktop::Operation::default();
        let image = || Firmware::avr(crate::boards::UNO, HEX.to_vec(), IMAGE.to_vec());
        *operation.0.firmware.lock().unwrap() = Some(image());
        let uno = operation.take_firmware().unwrap();
        assert!(operation.take_firmware().is_none());
        let sys = Fake::new()?;
        let mega = sys.approve()?;
        assert!(uno.begin(mega).is_err());
        *operation.0.firmware.lock().unwrap() = Some(image());
        assert!(operation.run(b"invalid")["error"].is_string());
        assert!(operation.take_firmware().is_none());
        Ok(())
    }

    #[test]
    fn explicit_reset_consent_expiry_and_changed_payload() -> Result<()> {
        let sys = Fake::new()?;
        assert!(sys.review("leonardo").is_err());
        let review = sys.review("uno")?;
        assert!(!review.may_reconnect());
        assert_eq!(review.target().2["mcu"], "atmega328p");
        assert!(review.decide(Decision::Deny).is_err());
        let mut expired = sys.approve()?;
        expired.issued -= TTL;
        assert!(expired.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err());
        let mut suspended = sys.approve()?;
        suspended.wall -= TTL;
        assert!(suspended.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err());
        let swapped = b":020000000103FA\n:00000001FF\n";
        assert!(
            sys.approve()?.acquire(&sys.0, Payload::Avr { hex: swapped.to_vec(), flash: vec![1, 3] }).is_err()
        );
        let changed = HEX.strip_suffix(b"\n").unwrap();
        assert!(
            sys.approve()?.acquire(&sys.0, Payload::Avr { hex: changed.to_vec(), flash: IMAGE.to_vec() }).is_err()
        );
        let mut lease =
            sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
        assert_eq!(lease.grant.review.target().1, "1-2");
        assert_eq!(lease.grant.review.target().2["mcu"], "atmega2560");
        lease.grant.issued -= TTL;
        assert!(lease.check(&sys.0).is_err());
        Ok(())
    }

    #[test]
    fn disconnect_reuse_and_ambiguous_bridges() -> Result<()> {
        let sys = Fake::new()?;
        let grant = sys.approve()?;
        let lease = sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
        fs::remove_file(sys.0.join("class/tty/ttyUSB0"))?;
        assert!(lease.check(&sys.0).is_err());
        fs::remove_dir_all(sys.0.join(USB))?;
        sys.connect("1-2", "ttyUSB0")?;
        assert!(grant.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err());
        let pending = sys.approve()?;
        sys.connect("1-3", "ttyUSB1")?;
        assert!(pending.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err());
        assert!(sys.approve().is_err());
        for path in [USB, "devices/usb1/1-3"] {
            fs::write(sys.0.join(path).join("serial"), "same")?;
        }
        assert!(sys.approve().is_err());
        fs::write(sys.0.join(USB).join("serial"), "unique")?;
        let grant = sys.approve()?;
        fs::write(sys.0.join(USB).join("serial"), "replaced")?;
        assert!(grant.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err());
        Ok(())
    }

    #[test]
    fn a_selected_port_means_one_connection_of_a_board() -> Result<()> {
        let sys = Fake::new()?;
        let [uno, leonardo] = ["uno", "leonardo"].map(|id| crate::boards::find(id).unwrap());
        let review = |port: &Port| {
            let payload = Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() };
            Review::prepare(&sys.0, port, uno, &payload).map(|_| ())
        };
        let port = || scan(&sys.0).unwrap().ports.remove(0);

        // Many boards have the same USB chip without a serial number, or with the same one.
        for serial in [None, Some("0001")] {
            sys.replace("1a86:7523", serial)?;
            let chosen = port();
            review(&chosen)?;
            assert_eq!(after_upload_at(&sys.0, &chosen, uno, false).as_ref(), Some(&chosen));
            sys.unplug()?;
            let error = review(&chosen).unwrap_err().to_string();
            assert!(error.contains("No board is on /dev/ttyUSB0"), "{error}");
            assert_eq!(after_upload_at(&sys.0, &chosen, uno, false), None);
            sys.replace("1a86:7523", serial)?;
            let error = review(&chosen).unwrap_err().to_string();
            assert!(error.contains("after you chose it"), "{error}");
            assert_eq!(after_upload_at(&sys.0, &chosen, uno, false), None);
            review(&port())?;
        }
        // One of its own says that it is the same board.
        sys.replace("2341:0043", Some("7583530353835151A0B1"))?;
        let chosen = port();
        sys.replace("2341:0043", Some("7583530353835151A0B1"))?;
        review(&chosen)?;
        sys.replace("2341:0043", Some("7583530353835151A0B2"))?;
        assert!(review(&chosen).is_err());

        // The restart after an upload keeps the port selected, but only for the same board type and place.
        const SKETCH: &str = "2341:8036";
        sys.replace(SKETCH, None)?;
        let chosen = port();
        sys.replace("2341:0036", None)?;
        let bootloader = port();
        // It was chosen as a sketch for a Micro, as a sketch for a Leonardo, or as its bootloader.
        let micro = Port { product: 0x8037, ..chosen.clone() };
        for before in [&chosen, &micro, &bootloader] {
            sys.replace("2341:0036", None)?;
            let returned = thread::scope(|scope| {
                scope.spawn(|| {
                    thread::sleep(Duration::from_millis(100));
                    sys.replace(SKETCH, None).unwrap();
                });
                after_upload_at(&sys.0, before, leonardo, true)
            });
            assert!(returned.as_ref() != Some(before) && returned == Some(port()));
        }
        // Not another device there, and not the same one elsewhere.
        for (place, id) in [("1-2", "1a86:7523"), ("1-3", SKETCH)] {
            sys.unplug()?;
            sys.plug(place, "ttyUSB0", id)?;
            assert_eq!(after_upload_at(&sys.0, &chosen, leonardo, true), None);
        }
        Ok(())
    }

    #[test]
    fn an_attachment_ends_when_the_board_is_unplugged() -> Result<()> {
        let sys = Fake::new()?;
        // The port of a board with its own serial number stays the same, but not its attachment.
        for serial in [None, Some("0123456789ABCDEF")] {
            sys.replace("1a86:7523", serial)?;
            let port = scan(&sys.0)?.ports.remove(0);
            assert_eq!(port.connection.is_none(), serial.is_some());
            let first = attachment_at(&sys.0, &port).unwrap();
            assert!(first.starts_with("1-2:") && attachment_at(&sys.0, &port) == Some(first.clone()));
            sys.unplug()?;
            assert_eq!(attachment_at(&sys.0, &port), None);
            sys.replace("1a86:7523", serial)?;
            assert_ne!(attachment_at(&sys.0, &port), Some(first));
        }
        // After a restart it counts once the board stays.
        let port = scan(&sys.0)?.ports.remove(0);
        let before = attachment_at(&sys.0, &port).unwrap();
        let after = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(40));
                sys.replace("1a86:7523", Some("0123456789ABCDEF")).unwrap();
            });
            settled_at(&sys.0, &port, &before)
        });
        assert!(after.is_some() && after.as_ref() != Some(&before) && after == attachment_at(&sys.0, &port));
        // The same board on another USB port is not allowed any more.
        assert_eq!(settled_at(&sys.0, &port, "1-3:1"), None);
        sys.unplug()?;
        assert_eq!(settled_at(&sys.0, &port, &before), None);
        assert!(Firmware::blank(crate::boards::UNO).payload.prepare(crate::boards::UNO).is_err());
        Ok(())
    }

    #[test]
    fn a_restarted_board_is_followed_once_and_only_on_its_port() -> Result<()> {
        const SKETCH: &str = "2341:8036";
        const BOOTLOADER: &str = "2341:0036";
        // The lease that follows while `change` happens, and what came of it.
        let follow = |sys: &Fake, change: &(dyn Fn() + Sync)| -> Result<(Lease, Result<()>)> {
            sys.replace(SKETCH, None)?;
            let grant = sys.review("leonardo")?.decide(Decision::ConfirmBoardResetAndUpload)?;
            let mut lease = grant.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
            let result = thread::scope(|scope| {
                scope.spawn(|| {
                    thread::sleep(Duration::from_millis(100));
                    change();
                });
                let leonardo = lease.grant.review.board;
                lease.follow(&sys.0, || Ok(()), |port| route::bootloader(leonardo, port))
            });
            Ok((lease, result))
        };
        let sys = Fake::new()?;
        let fails = |change: &(dyn Fn() + Sync)| follow(&sys, change).unwrap().1.unwrap_err().to_string();

        let (mut lease, result) = follow(&sys, &|| sys.replace(BOOTLOADER, None).unwrap())?;
        result?;
        assert_eq!(lease.grant.review.target().0.product, 0x0036);
        lease.validate(&sys.0)?;
        // The lock moved to the new device, and a second restart is not covered.
        assert!(Device::identify(&sys.0, &scan(&sys.0)?.ports[0])?.lock_usb().is_err());
        sys.replace(BOOTLOADER, None)?;
        assert!(lease.validate(&sys.0).is_err());
        let again = lease.follow(&sys.0, || Ok(()), |_| true).unwrap_err().to_string();
        assert!(again.contains("disconnected again"), "{again}");
        drop(lease);

        for id in ["2341:0037", SKETCH, "1a86:7523"] {
            let error = fails(&|| sys.replace(id, None).unwrap());
            assert!(error.contains(&format!("{id} appeared")), "{error}");
        }
        let link = || {
            let target = sys.0.join(USB).join("1-2:1.0/ttyUSB0/tty/ttyUSB0");
            fs::create_dir_all(&target).unwrap();
            symlink(target, sys.0.join("class/tty/ttyUSB0")).unwrap();
        };
        // Verify the deadline timeout path once through `follow`, and check the remaining non-matching
        // port transitions directly via `Device::successor`.
        let error = fails(&|| sys.unplug().unwrap());
        assert!(error.contains("did not come back") && error.contains("Nothing was written"), "{error}");
        let no_match: [&(dyn Fn() + Sync); 3] = [
            // Nothing happens.
            &|| {},
            // The same kind of board on another USB port.
            &|| {
                sys.unplug().unwrap();
                sys.plug("1-3", "ttyUSB0", BOOTLOADER).unwrap();
            },
            // Linux never finishes it.
            &|| {
                sys.unplug().unwrap();
                link();
            },
        ];
        for change in no_match {
            sys.replace(SKETCH, None)?;
            let grant = sys.review("leonardo")?.decide(Decision::ConfirmBoardResetAndUpload)?;
            let lease = grant.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
            let leonardo = lease.grant.review.board;
            change();
            assert!(
                lease.grant.review.device.successor(&sys.0, |port| route::bootloader(leonardo, port))?.is_none()
            );
        }
        // Two boards wait on two ports. SiFlux cannot tell them apart, so it stops.
        let error = fails(&|| {
            sys.unplug().unwrap();
            sys.plug("1-3", "ttyUSB1", BOOTLOADER).unwrap();
            sys.plug("1-2", "ttyUSB0", BOOTLOADER).unwrap();
        });
        assert!(error.contains("Indistinguishable"), "{error}");
        // A device that Linux still sets up counts once it is complete.
        let (_, result) = follow(&sys, &|| {
            sys.unplug().unwrap();
            link();
            thread::sleep(Duration::from_millis(150));
            fs::write(sys.0.join(USB).join("idVendor"), "2341").unwrap();
            symlink("../../drivers/cdc_acm", sys.0.join(USB).join("1-2:1.0/driver")).unwrap();
            fs::write(sys.0.join(USB).join("devnum"), "99").unwrap();
            fs::write(sys.0.join(USB).join("idProduct"), "0036").unwrap();
        })?;
        result?;

        sys.replace(SKETCH, None)?;
        let lease = || -> Result<Lease> {
            let grant = sys.review("leonardo")?.decide(Decision::ConfirmBoardResetAndUpload)?;
            grant.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })
        };
        let mut expired = lease()?;
        expired.grant.issued -= TTL;
        let error = expired.follow(&sys.0, || Ok(()), |_| true).unwrap_err().to_string();
        assert!(error.contains("expired"), "{error}");
        drop(expired);
        let error = lease()?.follow(&sys.0, || Err("cancelled".into()), |_| true).unwrap_err().to_string();
        assert!(error.contains("cancelled"), "{error}");
        Ok(())
    }

    #[test]
    fn competing_clients_and_processes() -> Result<()> {
        if std::env::var_os("SIFLUX_TEST_USB_CHILD").is_some() {
            let dir = File::open(USB)?;
            assert!(matches!(dir.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
            return Ok(());
        }
        let sys = Fake::new()?;
        let lease = sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
        assert!(
            sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err()
        );
        let child = Command::new(std::env::current_exe()?)
            .current_dir(&sys.0)
            .env("SIFLUX_TEST_USB_CHILD", "1")
            .args(["--exact", "desktop::ports::upload::tests::competing_clients_and_processes"])
            .output()?;
        assert!(child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        drop(lease);
        drop(sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?);
        Ok(())
    }
}
