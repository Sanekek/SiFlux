//! Operator desktop history only. Protocol and evidence runs stay under runs/.
use super::*;

pub struct HistoryEntry {
    pub id: String,
    pub project: Option<String>,
    pub started: std::time::SystemTime,
    pub kept: bool,
    pub incomplete: bool,
}

fn marker(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() && m.len() == 0 && m.nlink() == 1 => Ok(true),
        Ok(_) => Err("Unexpected desktop history marker".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn entries(tools: &Tools) -> Result<Vec<HistoryEntry>> {
    let mut rows = Vec::new();
    if !tools.runs.try_exists()? {
        return Ok(rows);
    }
    validate_root(tools.runs.clone())?;
    for entry in fs::read_dir(&tools.runs)?.take(65) {
        let entry = entry?;
        let id = entry.file_name().into_string().map_err(|_| "Invalid history name")?;
        let valid = id.split_once('-').is_some_and(|(kind, nonce)| {
            matches!(kind, "desktop" | "button")
                && nonce.len() == 32
                && nonce.bytes().all(|b| b.is_ascii_hexdigit())
        });
        if !valid || !entry.file_type()?.is_dir() || rows.len() == 64 {
            return Err("Unexpected desktop history contents. Check the desktop-history folder.".into());
        }
        let dir = validate_root(entry.path())?;
        let started = match dir.join("source.ino").symlink_metadata() {
            Ok(m) if m.is_file() => m.modified()?,
            Ok(_) => return Err("Invalid history source".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => entry.metadata()?.modified()?,
            Err(e) => return Err(e.into()),
        };
        rows.push(HistoryEntry {
            id,
            project: read(&dir.join("project-name"), 32)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .filter(|n| crate::desktop::valid_base(n)),
            started,
            kept: marker(&dir.join("keep"))?,
            incomplete: marker(&dir.join("incomplete"))?,
        });
    }
    rows.sort_by(|a, b| b.started.cmp(&a.started).then(a.id.cmp(&b.id)));
    Ok(rows)
}

/// List newest first. An optional operator selection sets the persistent keep flag.
pub fn run_history(root: &Path, change: Option<(&str, bool)>) -> Result<Vec<HistoryEntry>> {
    let tools = desktop_tools(root)?;
    let mut rows = entries(&tools)?;
    if let Some((id, keep)) = change {
        let row = rows.iter_mut().find(|r| r.id == id).ok_or("Run expired. Reopen history.")?;
        let path = tools.runs.join(&row.id).join("keep");
        if keep != row.kept {
            if keep {
                fs::File::create_new(path)?;
            } else {
                fs::remove_file(path)?;
            }
            row.kept = keep;
        }
    }
    Ok(rows)
}

pub(super) fn make_room(tools: &Tools) -> Result<()> {
    let rows = entries(tools)?;
    if rows.len() == 64 {
        let oldest = rows
            .iter()
            .rev()
            .find(|row| !row.kept)
            .ok_or("All 64 runs are kept. Open Tools → Run history and uncheck Keep for one run.")?;
        fs::remove_dir_all(tools.runs.join(&oldest.id))?;
    }
    Ok(())
}

#[test]
fn rotates_only_unkept_operator_attempts() -> Result<()> {
    use std::os::unix::fs::symlink;
    let root = env::temp_dir().join(new_id("history µ")?);
    private_dir(&root)?;
    let legacy = root.join("runs");
    private_dir(&legacy)?;
    let id = |i: usize| format!("desktop-{i:032x}");
    let tools = desktop_tools(&root)?;
    for i in 0..64 {
        private_dir(&legacy.join(id(i)))?;
        let dir = tools.begin(&id(i), "desktop", b"test")?;
        fs::File::open(dir.join("source.ino"))?
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(i as u64))?;
    }
    assert!(run_history(&root, None).is_err());
    drop(tools);
    assert!(run_history(&root, Some(("../runs", true))).is_err());
    run_history(&root, Some((&id(0), true)))?;
    let tools = desktop_tools(&root)?;
    tools.begin(&id(64), "desktop", b"next")?;
    assert!(tools.runs.join(id(0)).is_dir());
    assert!(!tools.runs.join(id(1)).exists());
    assert_eq!(fs::read_dir(&legacy)?.count(), 64);
    for row in entries(&tools)? {
        fs::write(tools.runs.join(row.id).join("keep"), [])?;
    }
    assert!(tools.begin(&id(65), "desktop", b"full").is_err());
    drop(tools);
    run_history(&root, Some((&id(0), false)))?;
    let tools = desktop_tools(&root)?;
    tools.begin(&id(65), "desktop", b"released")?;
    assert!(!tools.runs.join(id(0)).exists());
    fs::remove_dir_all(tools.runs.join(id(65)))?;
    symlink(&legacy, tools.runs.join(id(65)))?;
    assert!(tools.begin(&id(66), "desktop", b"linked").is_err());
    assert_eq!(fs::read_dir(&legacy)?.count(), 64);
    fs::remove_dir_all(root)?;
    Ok(())
}
