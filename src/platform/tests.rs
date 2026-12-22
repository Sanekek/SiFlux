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
fn renames_never_replace_and_swaps_keep_both_folders() {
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
    dir.swap("new", "current").unwrap();
    assert_eq!((holds("new").as_deref(), holds("current").as_deref()), (Some("current"), Some("new")));
    // A failed swap changes nothing.
    assert!(dir.swap("missing", "current").is_err() && dir.swap("new", "missing").is_err());
    assert_eq!((holds("new").as_deref(), holds("current").as_deref()), (Some("current"), Some("new")));
    dir.rename_new("new", "other").unwrap();
    assert_eq!((holds("new"), holds("other").as_deref()), (None, Some("current")));
    dir.sync().unwrap();
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
}

#[cfg(windows)]
#[test]
fn an_interrupted_swap_is_finished_or_taken_back() {
    let temp = Temp::new();
    let dir = Dir::open(&temp.0).unwrap();
    // Stopped after the first rename: the project is still the old one.
    create_dir(&dir.join(".siflux-swap-Project")).unwrap();
    create_dir(&dir.join("stage")).unwrap();
    fs::write(dir.join(".siflux-swap-Project").join("old"), "").unwrap();
    dir.repair_swap("stage").unwrap();
    assert!(dir.join("Project").join("old").exists() && dir.join("stage").exists());
    // Stopped after the second rename: the project is the new one, the old one goes to the stage.
    fs::remove_dir(dir.join("stage")).unwrap();
    dir.rename_new("Project", ".siflux-swap-Project").unwrap();
    create_dir(&dir.join("Project")).unwrap();
    dir.repair_swap("stage").unwrap();
    assert!(dir.join("stage").join("old").exists() && !dir.join("Project").join("old").exists());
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
fn local_time_is_a_real_date() {
    let [month, day, hour, minute] = local_time(1_766_000_000).unwrap();
    assert!((1..=12).contains(&month) && (1..=31).contains(&day));
    assert!((0..24).contains(&hour) && (0..60).contains(&minute));
}
