use super::*;
use std::fs;

/// A private folder in the temporary folder, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        // macOS keeps its temporary folder behind a link, and Windows may shorten its name.
        let base = Dir::open(&std::env::temp_dir()).unwrap().location().unwrap();
        let path = base.join(crate::live::new_id("platform µ").unwrap());
        create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn created_entries_are_private_and_never_replaced() {
    let temp = Temp::new();
    let dir = Dir::open_unlinked(&temp.0).unwrap();
    assert!(dir.is_own().unwrap() && dir.is_private().unwrap() && dir.keeps_entries().unwrap());
    assert_eq!(dir.location().unwrap(), temp.0);
    assert_eq!(create_dir(&temp.0).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    let file = dir.join("a b µ.txt");
    io::Write::write_all(&mut create_file(&file).unwrap(), b"line\r\n").unwrap();
    assert_eq!(create_file(&file).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    let mut tail = [0; 3];
    let open = open_own_file(&temp.0.join("a b µ.txt")).unwrap();
    read_exact_at(&open, &mut tail, 3).unwrap();
    assert_eq!(&tail, b"e\r\n");
    assert_eq!(read_exact_at(&open, &mut tail, 4).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    assert!(open_file(dir.path()).is_err() && Dir::open(&file).is_err());
}

#[test]
fn renames_never_replace() {
    let temp = Temp::new();
    let dir = Dir::open(&temp.0).unwrap();
    let make = |name: &str| {
        create_dir(&dir.join(name)).unwrap();
        fs::write(dir.join(name).join("name"), name).unwrap();
    };
    let holds = |name: &str| fs::read_to_string(dir.join(name).join("name")).ok();
    make("new");
    make("current");
    assert_eq!(dir.rename_new("new", "current").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    dir.rename_new("new", "other").unwrap();
    assert_eq!((holds("new"), holds("other").as_deref()), (None, Some("new")));
    dir.sync().unwrap();
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
}

#[test]
fn one_lock_at_a_time() {
    let temp = Temp::new();
    let first = Dir::open(&temp.0).unwrap();
    let lock = first.try_lock().unwrap();
    let second = Dir::open(&temp.0).unwrap();
    assert!(second.try_lock().is_err());
    #[cfg(windows)]
    drop((lock, first));
    // On Unix a program that is just starting can hold on to a released lock for a moment.
    #[cfg(unix)]
    let late = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(30));
        drop((lock, first));
    });
    second.try_lock().unwrap();
    #[cfg(unix)]
    late.join().unwrap();
}

/// On Windows this needs developer mode or an administrator.
fn link(target: &Path, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, path).unwrap();
    } else {
        std::os::windows::fs::symlink_file(target, path).unwrap();
    }
}

#[test]
fn links_are_refused() {
    let temp = Temp::new();
    let real = temp.0.join("real");
    create_dir(&real).unwrap();
    create_dir(&real.join("inner")).unwrap();
    fs::write(real.join("file"), "text").unwrap();
    // A second name for the same file.
    fs::hard_link(real.join("file"), real.join("again")).unwrap();
    assert!(open_own_file(&real.join("file")).is_err());
    fs::remove_file(real.join("again")).unwrap();
    open_own_file(&real.join("file")).unwrap();
    link(&real, &temp.0.join("dir"));
    link(&real.join("file"), &temp.0.join("file"));
    assert!(Dir::open(&temp.0.join("dir")).is_err());
    assert!(open_file(&temp.0.join("file")).is_err() && open_own_file(&temp.0.join("file")).is_err());
    let through = temp.0.join("dir").join("inner");
    assert!(Dir::open(&through).is_ok());
    assert!(Dir::open_unlinked(&through).is_err() && check_unlinked(&through).is_err());
    Dir::open_unlinked(&real.join("inner")).unwrap();
}

#[test]
fn folders_others_can_change_are_noticed() {
    let temp = Temp::new();
    let dir = Dir::open(&temp.0).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let set = |mode| fs::set_permissions(&temp.0, fs::Permissions::from_mode(mode)).unwrap();
        let state = || (dir.is_private().unwrap(), dir.is_own().unwrap(), dir.keeps_entries().unwrap());
        set(0o750);
        assert_eq!(state(), (false, true, true));
        set(0o770);
        assert_eq!(state(), (false, false, false));
        set(0o1777);
        assert_eq!(state(), (false, false, true));
        set(0o700);
    }
    #[cfg(windows)]
    {
        let share = |rights| system::share(&temp.0, rights).unwrap();
        let state = || (dir.is_private().unwrap(), dir.is_own().unwrap(), dir.keeps_entries().unwrap());
        share("0x1200a9");
        assert_eq!(state(), (false, true, true));
        share("FA");
        assert_eq!(state(), (false, false, false));
    }
}

#[test]
fn missing_python_is_explained() {
    let temp = Temp::new();
    let folder = temp.0.to_str().unwrap();
    // A folder with the name of the program does not help.
    create_dir(&temp.0.join("python3")).unwrap();
    assert!(python_in(&[folder]).unwrap_err().contains("Install python3"));
    fs::remove_dir(temp.0.join("python3")).unwrap();
    fs::write(temp.0.join("python3"), []).unwrap();
    python_in(&["/missing", folder]).unwrap();
}

#[test]
fn read_and_write_at_offsets() {
    let temp = Temp::new();
    let path = temp.0.join("panel");
    let file = fs::File::options().create_new(true).read(true).write(true).open(&path).unwrap();
    file.set_len(32).unwrap();
    write_all_at(&file, b"hello", 8).unwrap();
    write_all_at(&file, b"world", 16).unwrap();
    let mut buf = [0u8; 5];
    read_exact_at(&file, &mut buf, 8).unwrap();
    assert_eq!(&buf, b"hello");
    read_exact_at(&file, &mut buf, 16).unwrap();
    assert_eq!(&buf, b"world");
}

#[test]
fn long_tool_folders_are_explained_on_windows() {
    let folder = |length: usize| PathBuf::from(format!("C:\\{}", "µ".repeat(length - 3)));
    assert!(has_room(&folder(52), 206) && !has_room(&folder(53), 206));
    check_path_length(&folder(52), 206).unwrap();
    let long = check_path_length(&folder(53), 206);
    if cfg!(windows) {
        assert!(long.unwrap_err().contains("Set SIFLUX_TOOLS to a short new folder"));
    } else {
        long.unwrap();
    }
}

#[cfg(unix)]
#[test]
fn finds_standard_programs_in_path() {
    assert!(find_program("sh").is_some());
    assert!(find_program("siflux-nonexistent-binary-xyz").is_none());
}

#[test]
fn dir_writable_distinguishes_writable_dirs_files_and_missing_paths() {
    let temp = Temp::new();
    assert!(dir_writable(&temp.0));
    let file = temp.0.join("plain");
    fs::write(&file, b"x").unwrap();
    assert!(!dir_writable(&file));
    assert!(!dir_writable(&temp.0.join("missing")));
}
