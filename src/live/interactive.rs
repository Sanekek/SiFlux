//! Select the worker that speaks this application's panel protocol.
//! A side-by-side update leaves the original ready record usable by older apps.
use super::*;

const WIDE: &str = "d927aa9deab458c6e6a52a316c51017fdf22ddafa1d1146b91d2a174f021ad34";
const UNO_SERIAL: &str = "ce89490fe6a78ce81b8acfd06b990a544df15a51902334334110d72716b8ee1d";
const OUTPUT_ONLY: &str = "e6a88b945575e3e6f140646bf374a456f15f1e5b36c6f42e317795c36081a137";
const GPIO_ONLY: &str = "39942121a6a73adcdbf972ee07038609f8bfe40d11222644662f2a74552c0f89";

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum Simulator {
    Current,
    Wide,
    UnoSerial,
    OutputOnly,
    DigitalOnly,
    Missing,
}

struct Worker {
    path: PathBuf,
    digest: String,
    support: Simulator,
}

fn verify(dir: &Path, expected: &str, support: Simulator) -> Result<Worker> {
    let path = dir.join("interactive");
    check_path(&path)?;
    let meta = path.metadata()?;
    if meta.mode() & 0o100 == 0 || sha(&read(&path, 8 * 1024 * 1024)?) != expected {
        return Err("Simulator executable or checksum mismatch".into());
    }
    Ok(Worker { path, digest: expected.into(), support })
}

fn select(root: &Path) -> Result<Option<Worker>> {
    let record: Observer = serde_json::from_slice(&read(&root.join("ready"), 2048)?)
        .map_err(|_| "Invalid Uno installation record. Choose a fresh tool folder.")?;
    let revision = sha(include_bytes!("../../tools/interactive.c"));
    for (source, support) in [
        (revision.as_str(), Simulator::Current),
        (WIDE, Simulator::Wide),
        (UNO_SERIAL, Simulator::UnoSerial),
        (OUTPUT_ONLY, Simulator::OutputOnly),
    ] {
        let updated = root.join(format!("interactive-{source}"));
        match updated.symlink_metadata() {
            Ok(_) => {
                validate_root(updated.clone())?;
                let digest = read(&updated.join("sha256"), 64)?;
                return verify(&updated, std::str::from_utf8(&digest)?, support).map(Some);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    let support = match record.interactive_source.as_deref() {
        Some(src) if src == revision => Simulator::Current,
        Some(WIDE) => Simulator::Wide,
        Some(UNO_SERIAL) => Simulator::UnoSerial,
        Some(OUTPUT_ONLY) => Simulator::OutputOnly,
        Some(GPIO_ONLY) => Simulator::DigitalOnly,
        _ => return Ok(None),
    };
    Ok(record.interactive_binary.and_then(|hash| verify(root, &hash, support).ok()))
}

/// Bounded local check only. No process, lock, download or compilation.
pub fn simulator(root: &Path) -> Result<Simulator> {
    validate_root(root.to_owned())?;
    Ok(select(root)?.map_or(Simulator::Missing, |w| w.support))
}

pub(super) fn required(root: &Path, adc: bool, wide: bool) -> Result<(PathBuf, String, Simulator)> {
    let worker = select(root)?
        .ok_or("Missing or outdated simulator. Choose Tools → Setup and folders → Update simulator.")?;
    if adc && worker.support == Simulator::DigitalOnly {
        return Err(
            "Analog inputs require a newer simulator. Choose Tools → Setup and folders → Update simulator.".into(),
        );
    }
    if wide && !matches!(worker.support, Simulator::Current | Simulator::Wide) {
        return Err("AVR GPIO requires Tools → Setup and folders → Update simulator.".into());
    }
    Ok((worker.path, worker.digest, worker.support))
}

#[test]
fn worker_upgrades_are_versioned_and_checked() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = env::temp_dir().join(new_id("Uno µ")?);
    private_dir(&root)?;
    let base = root.join("interactive");
    let stub = |path: &Path, bytes: &[u8]| -> Result<()> {
        fs::write(path, bytes)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        Ok(())
    };
    let record = |source: &str| {
        fs::write(
            root.join("ready"),
            json!({
                "observer_source":"", "observer_binary":"", "simavr_archive":"",
                "interactive_source":source, "interactive_binary":sha(b"original"),
            })
            .to_string(),
        )
    };
    let revision = sha(include_bytes!("../../tools/interactive.c"));
    record(&revision)?;
    assert_eq!(simulator(&root)?, Simulator::Missing);
    stub(&base, b"original")?;
    assert_eq!(simulator(&root)?, Simulator::Current);
    record("unknown")?;
    assert!(required(&root, false, false).is_err());
    record(WIDE)?;
    assert_eq!(required(&root, true, true)?.2, Simulator::Wide);
    record(UNO_SERIAL)?;
    assert_eq!(simulator(&root)?, Simulator::UnoSerial);
    assert!(required(&root, false, true).is_err());
    assert!(required(&root, true, false).is_ok());
    record(OUTPUT_ONLY)?;
    assert_eq!(simulator(&root)?, Simulator::OutputOnly);
    assert!(required(&root, true, false).is_ok());
    record(GPIO_ONLY)?;
    assert_eq!(simulator(&root)?, Simulator::DigitalOnly);
    assert_eq!(required(&root, false, false)?.0, base);
    assert!(required(&root, true, false).unwrap_err().to_string().contains("Update simulator"));
    let overlay = root.join(format!("interactive-{revision}"));
    private_dir(&overlay)?;
    assert!(simulator(&root).is_err());
    let path = overlay.join("interactive");
    stub(&path, b"new")?;
    fs::write(overlay.join("sha256"), sha(b"new"))?;
    assert_eq!(required(&root, true, false)?, (path.clone(), sha(b"new"), Simulator::Current));
    assert_eq!(simulator(&root)?, Simulator::Current);
    stub(&path, b"changed")?;
    assert!(required(&root, true, false).is_err());
    fs::remove_file(&path)?;
    symlink(&base, &path)?;
    fs::write(overlay.join("sha256"), sha(b"original"))?;
    assert!(required(&root, false, false).is_err());
    assert_eq!(read(&base, 8)?, b"original");
    fs::remove_dir_all(root)?;
    Ok(())
}
