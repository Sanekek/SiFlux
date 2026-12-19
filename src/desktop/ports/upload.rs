//! Trusted desktop boundary for a single reset-capable open and AVR application
//! upload. No CLI, MCP, persisted grant or user-supplied lock path.
use super::{Port, connection, scan};
use crate::{
    Result,
    boards::{BOARDS, Board},
    live::firmware,
};
use serde_json::Value;
use std::{
    fs::File,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

pub mod avrdude;
pub(super) mod serial;

pub(super) const SYS: &str = "/sys";
pub(super) const TTL: Duration = Duration::from_secs(30);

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
        if inventory.truncated
            || inventory.skipped != 0
            || !inventory.ports.contains(selected)
            || selected.driver.is_none()
        {
            return Err("Incomplete or changed USB inventory. Refresh and select the board again.".into());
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

    pub(super) fn lock_usb(&self) -> Result<()> {
        self.usb.try_lock().map_err(|_| "USB device busy or exclusive locking unavailable".into())
    }
}

/// Owned bytes from a completed desktop compile. Never reconstructed from
/// mutable history files, an exported manifest, or a project-selected path.
pub struct Firmware {
    pub(crate) board: Board,
    pub(crate) hex: Vec<u8>,
    pub(crate) flash: Vec<u8>,
}

impl Firmware {
    pub fn review(&self, port: &Port) -> Result<Review> {
        Review::prepare(Path::new(SYS), port, self.board.id, &self.hex, &self.flash)
    }

    pub fn begin(&self, grant: Grant) -> Result<Lease> {
        if self.board != grant.review.board {
            return Err("Board changed after approval".into());
        }
        grant.acquire(Path::new(SYS), self.hex.clone(), &self.flash)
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
    board: Board,
    manifest: Value,
}

impl Review {
    fn prepare(sys: &Path, port: &Port, profile: &str, hex: &[u8], flash: &[u8]) -> Result<Self> {
        let board = *BOARDS.iter().find(|b| b.id == profile).ok_or("Unknown board profile")?;
        let manifest = firmware::prepare(board, hex, flash)?;
        let device = Device::identify(sys, port)?;
        device.check(sys)?;
        Ok(Self { device, board, manifest })
    }

    pub fn target(&self) -> (&Port, &str, &Value) {
        (&self.device.port, &self.device.location, &self.manifest)
    }

    /// Call only for explicit local confirmation of the physical board at
    /// this location, possible reset on open, and this exact flash request.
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
    fn acquire(self, sys: &Path, hex: Vec<u8>, flash: &[u8]) -> Result<Lease> {
        let review = &self.review;
        if firmware::prepare(review.board, &hex, flash)? != review.manifest {
            return Err("Firmware changed after approval. Review the new image.".into());
        }
        review.device.usb.try_lock().map_err(|_| "USB device busy or exclusive locking unavailable")?;
        Lease { grant: self, hex }.check(sys)
    }
}

/// Holds the per-USB-device advisory lock and the exact approved bytes.
/// Dropping the lease releases the lock. No physical operations are exposed.
#[must_use]
pub struct Lease {
    grant: Grant,
    hex: Vec<u8>,
}

impl Lease {
    /// A failed check permanently invalidates the session.
    pub fn revalidate(self) -> Result<Self> {
        self.check(Path::new(SYS))
    }

    fn check(self, sys: &Path) -> Result<Self> {
        self.validate(sys)?;
        Ok(self)
    }

    fn validate(&self, sys: &Path) -> Result<()> {
        self.grant.review.device.check(sys)?;
        // Bound the delay before use, including elapsed time across suspend.
        if self.grant.issued.elapsed() >= TTL || !matches!(self.grant.wall.elapsed(), Ok(elapsed) if elapsed < TTL)
        {
            return Err("Upload approval expired. Review the request again.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::PathBuf, process::Command};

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
            let usb = self.0.join("devices/usb1").join(name);
            let interface = usb.join(format!("{name}:1.0"));
            let target = interface.join(tty).join("tty").join(tty);
            fs::create_dir_all(&target)?;
            symlink(target, self.0.join("class/tty").join(tty))?;
            symlink("../../drivers/ch341", interface.join("driver"))?;
            fs::write(usb.join("idVendor"), "1a86\n")?;
            fs::write(usb.join("idProduct"), "7523\n")?;
            Ok(())
        }

        pub(super) fn review(&self, board: &str) -> Result<Review> {
            Review::prepare(&self.0, &scan(&self.0)?.ports[0], board, HEX, IMAGE)
        }

        pub(super) fn approve(&self) -> Result<Grant> {
            self.review("mega2560")?.decide(Decision::ConfirmBoardResetAndUpload)
        }
    }

    #[test]
    fn upload_handoff_is_single_use_and_bound_to_the_build_profile() -> Result<()> {
        let operation = crate::desktop::Operation::default();
        let image = || Firmware { board: crate::boards::UNO, hex: HEX.to_vec(), flash: IMAGE.to_vec() };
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
        assert_eq!(review.target().2["mcu"], "atmega328p");
        assert!(review.decide(Decision::Deny).is_err());
        let mut expired = sys.approve()?;
        expired.issued -= TTL;
        assert!(expired.acquire(&sys.0, HEX.to_vec(), IMAGE).is_err());
        let mut suspended = sys.approve()?;
        suspended.wall -= TTL;
        assert!(suspended.acquire(&sys.0, HEX.to_vec(), IMAGE).is_err());
        let swapped = b":020000000103FA\n:00000001FF\n";
        assert!(sys.approve()?.acquire(&sys.0, swapped.to_vec(), &[1, 3]).is_err());
        let changed = HEX.strip_suffix(b"\n").unwrap();
        assert!(sys.approve()?.acquire(&sys.0, changed.to_vec(), IMAGE).is_err());
        let mut lease = sys.approve()?.acquire(&sys.0, HEX.to_vec(), IMAGE)?;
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
        let lease = sys.approve()?.acquire(&sys.0, HEX.to_vec(), IMAGE)?;
        fs::remove_file(sys.0.join("class/tty/ttyUSB0"))?;
        assert!(lease.check(&sys.0).is_err());
        fs::remove_dir_all(sys.0.join(USB))?;
        sys.connect("1-2", "ttyUSB0")?;
        assert!(grant.acquire(&sys.0, HEX.to_vec(), IMAGE).is_err());
        let pending = sys.approve()?;
        sys.connect("1-3", "ttyUSB1")?;
        assert!(pending.acquire(&sys.0, HEX.to_vec(), IMAGE).is_err());
        assert!(sys.approve().is_err());
        for path in [USB, "devices/usb1/1-3"] {
            fs::write(sys.0.join(path).join("serial"), "same")?;
        }
        assert!(sys.approve().is_err());
        fs::write(sys.0.join(USB).join("serial"), "unique")?;
        let grant = sys.approve()?;
        fs::write(sys.0.join(USB).join("serial"), "replaced")?;
        assert!(grant.acquire(&sys.0, HEX.to_vec(), IMAGE).is_err());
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
        let lease = sys.approve()?.acquire(&sys.0, HEX.to_vec(), IMAGE)?;
        assert!(sys.approve()?.acquire(&sys.0, HEX.to_vec(), IMAGE).is_err());
        let child = Command::new(std::env::current_exe()?)
            .current_dir(&sys.0)
            .env("SIFLUX_TEST_USB_CHILD", "1")
            .args(["--exact", "desktop::ports::upload::tests::competing_clients_and_processes"])
            .output()?;
        assert!(child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        drop(lease);
        drop(sys.approve()?.acquire(&sys.0, HEX.to_vec(), IMAGE)?);
        Ok(())
    }
}
