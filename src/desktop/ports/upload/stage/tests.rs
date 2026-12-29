use super::*;

#[test]
fn stage_create_write_drop_and_recovery_work() -> Result<()> {
    let base = platform::Dir::open(&std::env::temp_dir())?.location()?;
    let root = base.join(live::new_id("stage-xplat")?);
    platform::create_dir(&root)?;
    let root_dir = platform::Dir::open(&root)?;
    let root_lock = root_dir.try_lock()?;
    let stage = Stage::create(&root)?;
    stage.write("application.hex", b"hex", false)?;
    #[cfg(unix)]
    {
        stage.write("avrdude", b"bin", true)?;
        assert_eq!(stage.path().join("application.hex").metadata()?.mode() & 0o777, 0o400);
        assert_eq!(stage.path().join("avrdude").metadata()?.mode() & 0o777, 0o500);
    }
    #[cfg(windows)]
    {
        stage.write("avrdude.exe", b"bin", true)?;
        stage.write("esptool.exe", b"bin", true)?;
        let mei = stage.path().join("_MEI123452");
        platform::create_dir(&mei)?;
        fs::write(mei.join("python.dll"), b"dll")?;
        assert!(fs::rename(root.join(NAME), root.join("aside")).is_err());
    }
    stage.writing()?;
    assert!(recover_upload(&root).is_err());
    drop(stage);
    assert!(!root.join(NAME).exists());

    // ESP8266 stages a Python launcher and `serial/` package tree.
    let esp8266_stage = Stage::create(&root)?;
    esp8266_stage.write("launcher.py", b"import esptool\n", false)?;
    esp8266_stage.folder("serial")?;
    esp8266_stage.folder("serial/urlhandler")?;
    esp8266_stage.write("serial/urlhandler/protocol_socket.py", b"# socket\n", false)?;
    esp8266_stage.writing()?;
    drop(esp8266_stage);
    assert!(!root.join(NAME).exists());

    // Simulate a crashed write left behind in the staging directory.
    let mut crashed = Stage::create(&root)?;
    crashed.write("application.hex", b"hex", false)?;
    crashed.writing()?;
    // Release the handle without running cleanup so `recover_upload` sees the leftover marker.
    crashed.dir = None;
    drop(crashed);
    // Drop the caller's lock so `recover_upload` and `acknowledge` acquire the tool folder lock themselves.
    drop((root_lock, root_dir));
    let first = recover_upload(&root)?.expect("interrupted upload must be reported");
    let stale = recover_upload(&root)?.expect("warning repeats until acknowledged");
    first.acknowledge()?;
    assert!(recover_upload(&root)?.is_none());

    // A stale acknowledge must never delete a newer active upload stage.
    let fresh = Stage::create(&root)?;
    fresh.writing()?;
    assert!(stale.acknowledge().is_err());
    assert!(fresh.path().join(WRITE).exists());
    drop(fresh);
    assert!(!root.join(NAME).exists());

    // On Unix, swapping the staging directory must be caught by comparing the held descriptors.
    #[cfg(unix)]
    {
        let mut swapped = Stage::create(&root)?;
        let orig = root.join("orig");
        fs::rename(root.join(NAME), &orig)?;
        platform::create_dir(&root.join(NAME))?;
        assert!(swapped.writing().is_err());
        swapped.dir = None;
        drop(swapped);
        fs::remove_dir_all(root.join(NAME))?;
        fs::rename(&orig, root.join(NAME))?;
        assert!(recover_upload(&root)?.is_none());
    }

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn restart_cleanup_preserves_active_upload_and_repeats_warning_until_ack() -> Result<()> {
    use crate::desktop::ports::upload::{serial::isolated_test_parent, tests::Fake};
    if isolated_test_parent()? {
        return Ok(());
    }
    use std::{os::unix::process::ExitStatusExt, process::Command};
    let sys = Fake::new()?;
    fs::set_permissions(&sys.0, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    if std::env::var_os("SIFLUX_TEST_STAGE_CHILD").is_some() {
        let root = std::env::current_dir()?;
        let _lock = live::desktop_tools(&root)?;
        let stage = Stage::create(&root)?;
        stage.write_mode("application.bin", b"firmware", 0o400)?;
        let unpack = stage.path().join("_MEI123abc/lib");
        fs::create_dir_all(&unpack)?;
        fs::write(unpack.join("library"), b"tool")?;
        stage.writing()?;
        assert!(recover_upload(&root).is_err());
        assert!(unpack.exists() && stage.path().join("application.bin").exists());
        // SAFETY: terminate only this isolated fixture process without running Drop.
        unsafe { libc::raise(libc::SIGKILL) };
        unreachable!("SIGKILL returned");
    }
    let root = &sys.0;
    let status = Command::new(std::env::current_exe()?)
        .current_dir(root)
        .env("SIFLUX_TEST_STAGE_CHILD", "1")
        .args(["--exact", std::thread::current().name().unwrap()])
        .status()?;
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    let first = recover_upload(root)?.unwrap();
    assert_eq!(fs::read_dir(root.join(NAME))?.count(), 1);
    assert!(Stage::create(root).is_err());
    let second = recover_upload(root)?.unwrap();
    first.acknowledge()?;
    assert!(recover_upload(root)?.is_none());
    let fresh = Stage::create(root)?;
    fresh.writing()?;
    assert!(second.acknowledge().is_err());
    assert!(fresh.path().join(WRITE).exists());
    drop(fresh);
    assert!(!root.join(NAME).exists());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn restart_cleanup_rejects_swaps_links_and_unknown_contents() -> Result<()> {
    use crate::desktop::ports::upload::{serial::isolated_test_parent, tests::Fake};
    use std::os::unix::fs::symlink;
    if isolated_test_parent()? {
        return Ok(());
    }
    let sys = Fake::new()?;
    fs::set_permissions(&sys.0, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let root = &sys.0;
    let path = root.join(NAME);
    let other = root.join("keep");
    fs::create_dir(&other)?;
    fs::write(other.join("application.hex"), b"keep")?;
    symlink(&other, &path)?;
    assert!(recover_upload(root).is_err());
    fs::remove_file(&path)?;
    let stage = Stage::create(root)?;
    stage.write_mode("application.hex", b"hex", 0o400)?;
    for name in ["_MEIaabbcc", "serial"] {
        stage.folder(name)?;
        symlink(&other, path.join(name).join("link"))?;
        assert!(recover_upload(root).is_err());
        fs::remove_file(path.join(name).join("link"))?;
        fs::remove_dir(path.join(name))?;
    }
    stage.folder("serial")?;
    stage.folder("serial/tools")?;
    stage.write_mode("serial/tools/list_ports.py", b"tool", 0o400)?;
    stage.write_mode("esptool.py", b"tool", 0o400)?;
    fs::write(path.join("unexpected"), b"user")?;
    assert!(recover_upload(root).is_err());
    assert!(path.join("application.hex").exists());
    fs::remove_file(path.join("unexpected"))?;
    fs::rename(&path, root.join("original"))?;
    platform::create_dir(&path)?;
    fs::copy(root.join("original").join(PREP), path.join(PREP))?;
    drop(stage);
    assert!(recover_upload(root).is_err());
    fs::remove_file(path.join(PREP))?;
    fs::remove_dir(&path)?;
    fs::rename(root.join("original"), &path)?;
    assert!(recover_upload(root)?.is_none());
    assert!(!path.exists());
    assert_eq!(fs::read(other.join("application.hex"))?, b"keep");
    Ok(())
}
