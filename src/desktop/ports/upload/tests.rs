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
    assert!(sys.approve()?.acquire(&sys.0, Payload::Avr { hex: swapped.to_vec(), flash: vec![1, 3] }).is_err());
    let changed = HEX.strip_suffix(b"\n").unwrap();
    assert!(
        sys.approve()?.acquire(&sys.0, Payload::Avr { hex: changed.to_vec(), flash: IMAGE.to_vec() }).is_err()
    );
    let mut lease = sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() })?;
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
        assert!(lease.grant.review.device.successor(&sys.0, |port| route::bootloader(leonardo, port))?.is_none());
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
    assert!(sys.approve()?.acquire(&sys.0, Payload::Avr { hex: HEX.to_vec(), flash: IMAGE.to_vec() }).is_err());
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
