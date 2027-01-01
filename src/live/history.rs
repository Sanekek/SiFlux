//! Bounded run storage. Desktop runs live in `desktop-history/`, command-line runs in `runs/`.
//! Both keep the newest attempts and drop the oldest one that is not marked to keep.
use super::*;

const LIMIT: usize = 64;

pub struct HistoryEntry {
    pub id: String,
    pub project: Option<String>,
    pub started: std::time::SystemTime,
    pub kept: bool,
    pub incomplete: bool,
}

fn marker(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() && m.len() == 0 => Ok(true),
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
    check_unlinked(&tools.runs)?;
    let _runs = Dir::open(&tools.runs)?;
    for entry in fs::read_dir(&tools.runs)?.take(LIMIT + 1) {
        let entry = entry?;
        let id = entry.file_name().into_string().map_err(|_| "Invalid history name")?;
        let valid = id.rsplit_once('-').is_some_and(|(kind, nonce)| {
            !kind.is_empty() && nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_hexdigit())
        });
        if !valid || !entry.file_type()?.is_dir() || rows.len() == LIMIT {
            return Err(format!("Unexpected contents in {}. Move other files out.", tools.runs.display()).into());
        }
        let dir = entry.path();
        check_unlinked(&dir)?;
        let _dir = Dir::open(&dir)?;
        let started = match dir.join("source.ino").symlink_metadata() {
            Ok(m) if m.is_file() => m.modified()?,
            Ok(_) => return Err("Invalid history source".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => entry.metadata()?.modified()?,
            Err(e) => return Err(e.into()),
        };
        rows.push(HistoryEntry {
            id,
            project: read(&dir.join("project-name"), 64)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .filter(|n| crate::desktop::valid_name(n)),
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
    if rows.len() == LIMIT {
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
fn rotates_only_unkept_attempts() -> Result<()> {
    // macOS keeps its temporary folder behind a link, which tool folders refuse.
    let root = Dir::open(&env::temp_dir())?.location()?.join(new_id("history µ")?);
    create_dir(&root)?;
    let other = root.join("runs");
    create_dir(&other)?;
    let id = |i: usize| format!("desktop-{i:032x}");
    let tools = desktop_tools(&root)?;
    for i in 0..LIMIT {
        create_dir(&other.join(id(i)))?;
        let dir = tools.begin(&id(i), "desktop", b"test")?;
        fs::OpenOptions::new()
            .write(true)
            .open(dir.join("source.ino"))?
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
    assert_eq!(fs::read_dir(&other)?.count(), LIMIT);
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
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&other, tools.runs.join(id(65)))?;
        assert!(tools.begin(&id(66), "desktop", b"linked").is_err());
    }
    assert_eq!(fs::read_dir(&other)?.count(), LIMIT);
    drop(tools);
    fs::remove_dir_all(root)?;
    Ok(())
}
