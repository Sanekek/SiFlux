//! Passive Linux USB serial inventory. These fields are display hints only.
//! Never open a tty, query a USB endpoint, or derive authority from a row.
use crate::{Result, live::read};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

const ENTRY_LIMIT: usize = 4096;
const PORT_LIMIT: usize = 128;
/// Shorter serial numbers, such as `0001`, are the same on many boards.
const OWN_SERIAL: usize = 12;
/// How long a board with built-in USB may take to come back after a restart.
const RECONNECT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

pub mod monitor;
pub mod upload;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub tty: String,
    pub vendor: u16,
    pub product: u16,
    pub driver: Option<String>,
    pub serial: Option<String>,
    /// USB place and device number, such as `3-1:14`. Connecting a board again changes it, so another
    /// board does not pass as this one. `None` if the serial number tells boards apart.
    pub connection: Option<String>,
}

#[derive(Default)]
pub struct Inventory {
    pub ports: Vec<Port>,
    pub skipped: usize,
    pub truncated: bool,
}

pub fn discover() -> Result<Inventory> {
    static SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SCAN.try_lock().map_err(|_| "USB inventory busy. Refresh in a moment.")?;
    scan(Path::new("/sys"))
}

/// The port to keep selected after an upload, or `None` if the board is gone. `restarted` waits for a
/// board with built-in USB to come back on the same USB port.
pub fn after_upload(port: &Port, restarted: bool) -> Option<Port> {
    after_upload_at(Path::new("/sys"), port, restarted)
}

fn after_upload_at(sys: &Path, port: &Port, restarted: bool) -> Option<Port> {
    let Some(before) = &port.connection else { return Some(port.clone()) };
    let place = |connection: &str| connection.split_once(':').map(|(place, _)| place.to_owned());
    let deadline = Instant::now() + RECONNECT;
    loop {
        // Between two connections the list is incomplete, so look again.
        let ports = scan(sys).map(|inventory| inventory.ports).unwrap_or_default();
        let found = ports.into_iter().find(|now| {
            let same = now.connection == port.connection;
            let returned = now.connection.as_deref().and_then(place) == place(before);
            (now.vendor, now.product) == (port.vendor, port.product) && (same || restarted && returned)
        });
        if found.is_some() || !restarted || Instant::now() >= deadline {
            return found;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn scan(sys: &Path) -> Result<Inventory> {
    let mut inventory = Inventory::default();
    let mut candidates = Vec::new();
    for (index, entry) in fs::read_dir(sys.join("class/tty"))?.enumerate() {
        if index == ENTRY_LIMIT {
            inventory.truncated = true;
            break;
        }
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        if let Some(number) = name.strip_prefix("ttyACM").or_else(|| name.strip_prefix("ttyUSB"))
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            candidates.push(name);
        }
    }
    candidates.sort_unstable();
    inventory.truncated |= candidates.len() > PORT_LIMIT;
    for tty in candidates.into_iter().take(PORT_LIMIT) {
        match inspect(sys, tty) {
            Ok(port) => inventory.ports.push(port),
            Err(_) => inventory.skipped += 1,
        }
    }
    Ok(inventory)
}

fn usb_id(path: &Path) -> Result<u16> {
    let raw = read(path, 6)?;
    let value = std::str::from_utf8(&raw)?.trim_end();
    if value.len() != 4 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid USB identifier".into());
    }
    Ok(u16::from_str_radix(value, 16)?)
}

// Do not display control characters, bidi overrides or partial identifiers.
fn display_text(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?.trim_end_matches(['\r', '\n']);
    (!text.is_empty() && text.len() <= 128 && text.bytes().all(|b| b.is_ascii_graphic() || b == b' '))
        .then(|| text.to_owned())
}

fn inspect(sys: &Path, tty: String) -> Result<Port> {
    Ok(connection(sys, tty)?.0)
}

fn connection(sys: &Path, tty: String) -> Result<(Port, std::path::PathBuf, std::path::PathBuf)> {
    let link = sys.join("class/tty").join(&tty);
    let target = link.canonicalize()?;
    let devices = sys.join("devices");
    if !target.starts_with(&devices) || target.file_name() != Some(tty.as_ref()) {
        return Err("Unexpected tty location".into());
    }
    // CDC ACM and USB serial drivers have different tty nesting depths.
    // The USB interface (e.g. 1-2:1.0) sits directly under its device (1-2).
    let interface = target
        .ancestors()
        .take(8)
        .find(|dir| {
            let Some((device, _)) = dir.file_name().and_then(|s| s.to_str()).and_then(|s| s.split_once(':'))
            else {
                return false;
            };
            device.contains('-') && dir.parent().and_then(Path::file_name) == Some(device.as_ref())
        })
        .ok_or("Missing USB interface")?;
    let usb = interface.parent().ok_or("Missing USB device")?;
    let vendor = usb_id(&usb.join("idVendor"))?;
    let product = usb_id(&usb.join("idProduct"))?;
    let driver = fs::read_link(interface.join("driver"))
        .ok()
        .and_then(|path| display_text(path.file_name()?.as_encoded_bytes()));
    let serial = read(&usb.join("serial"), 130).ok().and_then(|raw| display_text(&raw));
    let connection = if serial.as_ref().is_some_and(|serial| serial.len() >= OWN_SERIAL) {
        None
    } else {
        let number: u32 = std::str::from_utf8(&read(&usb.join("devnum"), 12)?)?.trim_end().parse()?;
        let place = usb.file_name().and_then(|name| name.to_str()).ok_or("Missing USB location")?;
        Some(format!("{place}:{number}"))
    };
    if link.canonicalize()? != target {
        return Err("Port changed during discovery".into());
    }
    Ok((Port { tty, vendor, product, driver, serial, connection }, usb.to_owned(), target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn refresh_handles_usb_interfaces_duplicates_and_port_reuse() -> Result<()> {
        let root = std::env::temp_dir().join(crate::live::new_id("ports µ")?);
        let class = root.join("class/tty");
        fs::create_dir_all(&class)?;
        fs::create_dir(class.join("ttyS0"))?;
        fs::create_dir(class.join("ttyUSBwrong"))?;
        assert!(scan(&root)?.ports.is_empty());
        for (path, name, driver) in [("1-2", "ttyUSB0", "ch341"), ("1-3", "ttyACM0", "cdc_acm")] {
            let usb = root.join("devices/usb1").join(path);
            let interface = usb.join(format!("{path}:1.0"));
            let parent = if driver == "ch341" { interface.join(name) } else { interface.clone() };
            let target = parent.join("tty").join(name);
            fs::create_dir_all(&target)?;
            symlink(&target, class.join(name))?;
            symlink(format!("../../drivers/{driver}"), interface.join("driver"))?;
            fs::write(usb.join("idVendor"), "2341\r\n")?;
            fs::write(usb.join("idProduct"), "0043\n")?;
            fs::write(usb.join("serial"), "duplicate\n")?;
            fs::write(usb.join("devnum"), "14\n")?;
        }
        let rows = scan(&root)?;
        assert_eq!(rows.skipped, 0);
        assert_eq!(rows.ports.len(), 2);
        assert_eq!(rows.ports[0].tty, "ttyACM0");
        assert_eq!(rows.ports[0].driver.as_deref(), Some("cdc_acm"));
        assert_eq!(rows.ports[1].driver.as_deref(), Some("ch341"));
        assert_eq!(rows.ports[1].serial.as_deref(), Some("duplicate"));
        assert_eq!(rows.ports[0].connection.as_deref(), Some("1-3:14"));
        assert_eq!((rows.ports[0].vendor, rows.ports[0].product), (0x2341, 0x43));
        fs::remove_file(class.join("ttyUSB0"))?;
        let usb = root.join("devices/usb1/1-3");
        fs::remove_file(usb.join("serial"))?;
        assert!(scan(&root)?.ports[0].serial.is_none());
        fs::write(usb.join("serial"), "bad\x1b[0m")?;
        assert!(scan(&root)?.ports[0].serial.is_none());
        let replacement = root.join("devices/usb1/1-2");
        let target = replacement.join("1-2:1.0/tty/ttyACM0");
        fs::create_dir_all(&target)?;
        fs::write(replacement.join("serial"), "0123456789AB")?;
        fs::remove_file(class.join("ttyACM0"))?;
        symlink(target, class.join("ttyACM0"))?;
        let refreshed = scan(&root)?;
        assert_eq!(refreshed.ports.len(), 1);
        assert_eq!(refreshed.ports[0].serial.as_deref(), Some("0123456789AB"));
        assert!(refreshed.ports[0].connection.is_none());
        let usb = replacement;
        fs::write(usb.join("idVendor"), "bad!")?;
        assert_eq!(scan(&root)?.skipped, 1);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn missing_tree_escaped_links_and_truncation_are_visible() -> Result<()> {
        let root = std::env::temp_dir().join(crate::live::new_id("ports")?);
        assert!(scan(&root).is_err());
        let class = root.join("class/tty");
        fs::create_dir_all(&class)?;
        let outside = root.join("outside/ttyUSB0");
        fs::create_dir_all(&outside)?;
        symlink(outside, class.join("ttyUSB0"))?;
        for i in 1..=PORT_LIMIT {
            symlink("missing", class.join(format!("ttyUSB{i}")))?;
        }
        let rows = scan(&root)?;
        assert!(rows.truncated && rows.ports.is_empty());
        assert_eq!(rows.skipped, PORT_LIMIT);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
