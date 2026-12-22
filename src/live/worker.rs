//! Simulator workers. Setup compiles `tools/<name>.c` into `<name>-<source SHA-256>/`, so a new
//! source needs a new build and an existing one is never overwritten.
use super::*;

pub(super) const OBSERVE: (&str, &[u8]) = ("observe", include_bytes!("../../tools/observe.c"));
pub(super) const BUTTON: (&str, &[u8]) = ("button", include_bytes!("../../tools/button.c"));
pub(super) const INTERACTIVE: (&str, &[u8]) = ("interactive", include_bytes!("../../tools/interactive.c"));

#[derive(Debug)]
pub(super) struct Worker {
    pub path: PathBuf,
    pub source: String,
    pub digest: String,
    pub compiler: String,
}

fn find(root: &Path, (name, source): (&str, &[u8])) -> Result<Option<Worker>> {
    let source = sha(source);
    let folder = format!("{name}-{source}");
    let dir = root.join(&folder);
    match dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        meta => meta?,
    };
    let load = || -> Result<Worker> {
        let dir = validate_root(dir)?;
        let path = tool(&dir, name);
        check_unlinked(&path)?;
        let digest = String::from_utf8(read(&dir.join("sha256"), 64)?)?;
        if sha(&read(&path, 8 * 1024 * 1024)?) != digest {
            return Err("checksum mismatch".into());
        }
        let compiler = String::from_utf8(read(&dir.join("compiler"), 512).unwrap_or_default())?;
        Ok(Worker { path, source, digest, compiler })
    };
    load().map(Some).map_err(|e| {
        format!("The simulator is damaged ({e}). Delete {folder} from the tool folder, then update the simulator.")
            .into()
    })
}

pub(super) fn worker(root: &Path, kind: (&str, &[u8])) -> Result<Worker> {
    find(root, kind)?.ok_or_else(|| {
        "The simulator is missing or outdated. Choose Tools → Simulator setup → Update simulator.".into()
    })
}

/// True when every worker is built and intact. Reads files only: no process, lock or download.
pub fn simulator_ready(root: &Path) -> Result<bool> {
    validate_root(root.to_owned())?;
    for kind in [OBSERVE, BUTTON, INTERACTIVE] {
        if find(root, kind)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Lay out a tool folder with stub workers.
#[cfg(test)]
pub(crate) fn stub_workers(root: &Path) -> Result<()> {
    for (name, source) in [OBSERVE, BUTTON, INTERACTIVE] {
        let dir = root.join(format!("{name}-{}", sha(source)));
        create_dir(&dir)?;
        fs::write(tool(&dir, name), b"worker")?;
        fs::write(dir.join("sha256"), sha(b"worker"))?;
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn workers_match_their_source_and_checksum() -> Result<()> {
        let root = env::temp_dir().join(new_id("Uno µ")?);
        create_dir(&root)?;
        assert!(!simulator_ready(&root)?);
        assert!(worker(&root, OBSERVE).unwrap_err().to_string().contains("Update simulator"));
        // A worker built from any other source is never used.
        create_dir(&root.join(format!("observe-{}", sha(b"older"))))?;
        assert!(!simulator_ready(&root)?);
        stub_workers(&root)?;
        assert!(simulator_ready(&root)?);
        let found = worker(&root, INTERACTIVE)?;
        assert_eq!((found.source, found.digest), (sha(INTERACTIVE.1), sha(b"worker")));
        fs::write(&found.path, b"changed")?;
        assert!(simulator_ready(&root).unwrap_err().to_string().contains("Delete interactive-"));
        fs::remove_file(&found.path)?;
        assert!(worker(&root, INTERACTIVE).is_err());
        symlink(worker(&root, OBSERVE)?.path, &found.path)?;
        assert!(worker(&root, INTERACTIVE).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
