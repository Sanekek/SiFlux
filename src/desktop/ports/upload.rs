//! Trusted desktop boundary for a single reset-capable open and one upload. No CLI, MCP, persisted grant
//! or user-supplied lock path.
use super::Port;
#[cfg(not(target_os = "linux"))]
use super::sys::{self, Device, UsbLock};
#[cfg(target_os = "linux")]
use super::{attachment_at, connection, scan};
#[cfg(not(target_os = "linux"))]
use crate::boards::Family;
#[cfg(target_os = "linux")]
use crate::live::{esp32, esp8266};
use crate::{Result, boards::Board, live::firmware, process};
use serde_json::Value;
#[cfg(target_os = "linux")]
use std::{
    fs::File,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};
use std::{
    path::Path,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant, SystemTime},
};

mod avrdude;
#[cfg(target_os = "linux")]
mod esptool;
#[cfg(target_os = "linux")]
mod esptool3;
#[cfg(target_os = "macos")]
#[path = "upload/relay_macos.rs"]
mod relay;
#[cfg(windows)]
#[path = "upload/relay_windows.rs"]
mod relay;
mod rom;
mod route;
#[cfg(target_os = "linux")]
pub(super) mod serial;
mod stage;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use esptool::tests::check_real_tool;
use route::Route;
pub use stage::{Interrupted, recover_upload};

#[cfg(target_os = "linux")]
pub(super) const SYS: &str = "/sys";
pub(super) const TTL: Duration = Duration::from_secs(30);
/// How long a board with built-in USB may take to come back after its restart.
const RECONNECT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// How long a board has to stay connected after its restart.
const STEADY: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 1000 });

/// Whether physical board uploads are supported for `board` on this system.
pub fn check_available(board: Board) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let _ = board;
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        match board.family() {
            Family::Avr | Family::Added => Ok(()),
            Family::Esp8266 => Ok(crate::platform::linux_only("Uploading to ESP8266 boards")?),
            Family::Esp32 => Ok(crate::platform::linux_only("Uploading to ESP32 boards")?),
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) struct Device {
    pub(super) port: Port,
    pub(super) location: String,
    usb: File,
    tty: File,
}

#[cfg(target_os = "linux")]
fn directory(path: &Path) -> Result<File> {
    Ok(File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)?)
}

#[cfg(target_os = "linux")]
fn same(a: &File, b: &File) -> Result<bool> {
    let (a, b) = (a.metadata()?, b.metadata()?);
    Ok(a.nlink() != 0 && b.nlink() != 0 && (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

#[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    {
        after_upload_at(Path::new(SYS), port, board, restarted)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let Some(before) = &port.connection else { return Some(port.clone()) };
        let place = |connection: &str| {
            connection
                .split_once(':')
                .map(|(place, _)| place)
                .filter(|place| !place.is_empty() && *place != "usb")
                .map(str::to_owned)
        };
        let deadline = Instant::now() + RECONNECT;
        loop {
            let ports = sys::discover().map(|inventory| inventory.ports).unwrap_or_default();
            let found = ports.into_iter().find(|now| {
                if !restarted {
                    return now == port;
                }
                let Some(before_place) = place(before) else { return false };
                let same_type = (now.vendor, now.product) == (port.vendor, port.product);
                now.connection.as_deref().and_then(place).as_deref() == Some(before_place.as_str())
                    && !route::bootloader(board, now)
                    && (same_type || route::sketch(board, now))
            });
            if found.is_some() || !restarted || Instant::now() >= deadline {
                return found;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(target_os = "linux")]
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

/// The [attachment](super::attachment) of a board that restarts, once it stays connected at the same place as
/// `before`.
pub fn settled(port: &Port, before: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        settled_at(Path::new(SYS), port, before)
    }
    #[cfg(not(target_os = "linux"))]
    {
        fn usb_port(place: &str) -> Option<&str> {
            place.split_once(':').map(|(usb, _)| usb).filter(|usb| !usb.is_empty() && *usb != "usb")
        }
        let before_port = usb_port(before)?;
        let deadline = Instant::now() + RECONNECT;
        let (mut place, mut since) = (sys::attachment(port), Instant::now());
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            let now = sys::attachment(port);
            if now != place {
                (place, since) = (now, Instant::now());
            } else if place.is_some() && since.elapsed() >= STEADY {
                return place.filter(|place| usb_port(place) == Some(before_port));
            }
        }
        None
    }
}

#[cfg(target_os = "linux")]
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
    Avr {
        hex: Vec<u8>,
        flash: Vec<u8>,
    },
    Esp32 {
        #[allow(dead_code, reason = "used on Linux uploads")]
        chip: u16,
        #[allow(dead_code, reason = "used on Linux uploads")]
        boot: Vec<u8>,
        #[allow(dead_code, reason = "used on Linux uploads")]
        partitions: Vec<u8>,
        #[allow(dead_code, reason = "used on Linux uploads")]
        ota: Vec<u8>,
        app: Vec<u8>,
    },
    Esp8266 {
        image: Vec<u8>,
    },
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
            #[cfg(target_os = "linux")]
            Self::Esp32 { chip, boot, partitions, ota, app } => {
                esp32::prepare_firmware(board, *chip, boot, partitions, ota, app)
            }
            #[cfg(target_os = "linux")]
            Self::Esp8266 { image } => esp8266::prepare_firmware(board, image),
            #[cfg(not(target_os = "linux"))]
            Self::Esp32 { .. } | Self::Esp8266 { .. } => {
                Err("Uploading to ESP boards needs Linux for now.".into())
            }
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
    pub(crate) fn esp8266(board: Board, image: Vec<u8>) -> Self {
        Self { board, payload: Payload::Esp8266 { image } }
    }

    /// An empty image, for tests of the desktop. No review accepts it.
    #[doc(hidden)]
    pub fn blank(board: Board) -> Self {
        Self::avr(board, vec![], vec![])
    }

    pub fn review(&self, port: &Port) -> Result<Review> {
        check_available(self.board)?;
        #[cfg(target_os = "linux")]
        {
            Review::prepare(Path::new(SYS), port, self.board, &self.payload)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let manifest = self.payload.prepare(self.board)?;
            let route = route::find(self.board, &self.payload, port)?;
            let device = Device::identify(port)?;
            device.check()?;
            Ok(Review { device, route, board: self.board, manifest })
        }
    }

    pub fn begin(&self, grant: Grant) -> Result<Lease> {
        check_available(self.board)?;
        if self.board != grant.review.board {
            return Err("Board changed after approval".into());
        }
        #[cfg(target_os = "linux")]
        {
            grant.acquire(Path::new(SYS), self.payload.clone())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let review = &grant.review;
            if self.payload.prepare(review.board)? != review.manifest {
                return Err("Firmware changed after approval. Review the new image.".into());
            }
            let lock = review.device.lock_usb()?;
            let lease = Lease { grant, payload: self.payload.clone(), _lock: lock, followed: false };
            lease.validate()?;
            Ok(lease)
        }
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
    #[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

/// Holds the per-USB-device lock and the exact approved bytes.
/// Dropping the lease releases the lock. No physical operations are exposed.
#[must_use]
pub struct Lease {
    grant: Grant,
    payload: Payload,
    #[cfg(not(target_os = "linux"))]
    _lock: UsbLock,
    /// The approval covers one reconnect.
    followed: bool,
}

impl Lease {
    #[cfg(target_os = "linux")]
    fn check(self, sys: &Path) -> Result<Self> {
        self.validate(sys)?;
        Ok(self)
    }

    #[cfg(target_os = "linux")]
    fn validate(&self, sys: &Path) -> Result<()> {
        self.grant.review.device.check(sys)?;
        self.fresh()
    }

    #[cfg(not(target_os = "linux"))]
    fn validate(&self) -> Result<()> {
        self.grant.review.device.check()?;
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
    #[cfg(target_os = "linux")]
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

    #[cfg(not(target_os = "linux"))]
    fn follow(&mut self, check: impl Fn() -> Result<()>, expected: impl Fn(&Port) -> bool) -> Result<()> {
        if std::mem::replace(&mut self.followed, true) {
            return Err("The board disconnected again. Check its cable and choose its port again.".into());
        }
        let deadline = Instant::now() + RECONNECT;
        let device = loop {
            check()?;
            self.fresh()?;
            if let Some(device) = self.grant.review.device.successor(&expected)? {
                break device;
            }
            if Instant::now() >= deadline {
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
        if !self.grant.review.device.same_lock(&device) {
            self._lock = device.lock_usb()?;
        }
        self.grant.review.device = device;
        self.validate()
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
            #[cfg(target_os = "linux")]
            Payload::Esp32 { .. } | Payload::Esp8266 { .. } => esptool::run(&self.control, root, lease, progress),
            #[cfg(not(target_os = "linux"))]
            Payload::Esp32 { .. } | Payload::Esp8266 { .. } => {
                Outcome::NotStarted("Uploading to ESP boards needs Linux for now.".into())
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
