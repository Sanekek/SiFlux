use super::*;
use crate::{
    libraries::{archive, item},
    tests::Fixture,
};

fn sha(bytes: &[u8]) -> String {
    digest::digest(&digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn pack(to: &str, name: &str, items: Vec<(String, String)>) -> (Archive, Vec<u8>) {
    let items: Vec<_> = items.iter().map(|(name, text)| item(name, text)).collect();
    let bytes = archive(&items, "");
    let size = bytes.len() as u64;
    (Archive { to: to.into(), path: format!("/x/{name}"), size, sha256: sha(&bytes) }, bytes)
}

fn exe(name: &str) -> String {
    format!("{name}{}", env::consts::EXE_SUFFIX)
}

/// Small archives with every program, and their pins.
fn supply() -> Vec<(Archive, Vec<u8>)> {
    let data =
        PROGRAMS[1..].iter().map(|p| (format!("top/{}", exe(p.strip_prefix("data/").unwrap())), (*p).into()));
    vec![pack("", "cli.zip", vec![(exe(PROGRAMS[0]), "cli".into())]), pack("data", "data.zip", data.collect())]
}

fn setup(root: &Path, supply: &[(Archive, Vec<u8>)], shared: &Shared) -> Result<()> {
    setup_part(Part::Compiler, root, supply, shared)
}

fn setup_part(part: Part, root: &Path, supply: &[(Archive, Vec<u8>)], shared: &Shared) -> Result<()> {
    let pins: Vec<_> = supply
        .iter()
        .map(|(a, _)| Archive { to: a.to.clone(), path: a.path.clone(), size: a.size, sha256: a.sha256.clone() })
        .collect();
    install(part, root, &pins, shared, |archive| {
        Ok(supply.iter().find(|(a, _)| a.path == archive.path).unwrap().1.clone())
    })
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_complete_folder_appears_at_once_and_is_never_replaced() {
    let base = Fixture::new();
    // The folder above does not exist yet either.
    let root = base.path().join("a b").join("SiFlux").join("Uno");
    let supply = supply();
    setup(&root, &supply, &Shared::default()).unwrap();
    inspect(&root).unwrap();
    assert!(Dir::open(&root).unwrap().is_private().unwrap());
    for program in PROGRAMS {
        assert!(tool(&root, program).is_file(), "{program}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(tool(&root, PROGRAMS[1]).metadata().unwrap().mode() & 0o777, 0o700);
    }
    fs::write(root.join("mine"), "keep").unwrap();
    assert!(setup(&root, &supply, &Shared::default()).unwrap_err().to_string().contains("already exists"));
    assert_eq!(fs::read(root.join("mine")).unwrap(), b"keep");
    assert_eq!(names(root.parent().unwrap()), ["Uno"]);
}

#[test]
fn a_failed_or_cancelled_setup_leaves_nothing() {
    let base = Fixture::new();
    let root = base.path().join("Uno");
    let fails = |supply: &[(Archive, Vec<u8>)], shared: &Shared| {
        let error = setup(&root, supply, shared).unwrap_err().to_string();
        assert!(names(base.path()).is_empty(), "{error}");
        error
    };
    let good = Shared::default();
    let mut wrong = supply();
    wrong[1].1[40] ^= 1;
    assert!(fails(&wrong, &good).contains("not the file that SiFlux expects"));
    let mut long = supply();
    long[0].1.push(0);
    assert!(fails(&long, &good).contains("not the file that SiFlux expects"));
    assert!(fails(&supply()[..1], &good).contains("no working"));
    let stopped = Shared::default();
    stopped.transfer.stop.store(true, Ordering::Relaxed);
    assert_eq!(fails(&supply(), &stopped), "Stopped");
    let error =
        install(Part::Compiler, &root, &[supply().remove(1).0], &good, |_| Err("offline".into())).unwrap_err();
    assert!(error.to_string() == "offline" && names(base.path()).is_empty());

    // A crash can leave the unfinished folder. The next setup clears it.
    fs::create_dir(base.path().join(STAGE)).unwrap();
    fs::write(base.path().join(STAGE).join("half"), "x").unwrap();
    setup(&root, &supply(), &good).unwrap();
    assert!(!root.join("half").exists() && names(base.path()) == ["Uno"]);
}

#[test]
fn the_code_helper_joins_a_complete_compiler() {
    let base = Fixture::new();
    let root = base.path().join("Uno");
    let files =
        vec![(format!("clangd_1/{}", exe("bin/clangd")), "x".into()), ("clangd_1/lib/a.h".into(), "".into())];
    let helper = [pack("", "clangd.zip", files)];
    let add = |shared: &Shared| setup_part(Part::Helper, &root, &helper, shared);
    let good = Shared::default();
    assert!(add(&good).unwrap_err().to_string().contains("Install the compiler first"));
    setup(&root, &supply(), &good).unwrap();
    assert_eq!(Status::inspect(Ok(root.clone())).offer, Some(Part::Helper));
    let before = names(&root);
    {
        // A build that runs has the folder.
        let dir = Dir::open(&root).unwrap();
        let _lock = dir.try_lock().unwrap();
        assert!(add(&good).unwrap_err().to_string().contains("in use"));
    }
    let stopped = Shared::default();
    stopped.transfer.stop.store(true, Ordering::Relaxed);
    assert_eq!(add(&stopped).unwrap_err().to_string(), "Stopped");
    let empty = [pack("", "clangd.zip", vec![("clangd_1/a".into(), "x".into())])];
    let error = setup_part(Part::Helper, &root, &empty, &good).unwrap_err().to_string();
    assert!(error.contains("no working clangd"), "{error}");
    assert_eq!(names(&root), before);
    add(&good).unwrap();
    assert!(language::is_installed(&root));
    assert_eq!(names(&root.join("clangd")), ["bin", "lib"]);
    let status = Status::inspect(Ok(root.clone()));
    assert!(status.ready && status.offer.is_none());
    assert!(add(&good).unwrap_err().to_string().contains("already exists"));
}

#[test]
fn setup_waits_for_no_one_and_follows_no_links() {
    let base = Fixture::new();
    let root = base.path().join("Uno");
    let parent = Dir::open(base.path()).unwrap();
    let lock = parent.try_lock().unwrap();
    let error = setup(&root, &supply(), &Shared::default()).unwrap_err();
    assert!(error.to_string().contains("Another setup"), "{error}");
    drop((lock, parent));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.path().join("missing"), &root).unwrap();
        assert!(setup(&root, &supply(), &Shared::default()).unwrap_err().to_string().contains("already exists"));
        fs::remove_file(&root).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(base.path(), &link).unwrap();
        assert!(setup(&link.join("Uno"), &supply(), &Shared::default()).is_err());
        assert_eq!(names(base.path()), ["link"]);
    }
}

#[test]
fn local_archives_are_read_from_the_chosen_folder_only() {
    let base = Fixture::new();
    let (pin, bytes) = supply().remove(0);
    let folder = Dir::open_unlinked(base.path()).unwrap();
    let missing = local(&folder, &pin).unwrap_err().to_string();
    assert!(missing.contains("cli.zip is not in the folder"), "{missing}");
    fs::write(base.path().join("cli.zip"), &bytes).unwrap();
    assert_eq!(local(&folder, &pin).unwrap(), bytes);
    fs::write(base.path().join("cli.zip"), [&bytes[..], &[0; 9]].concat()).unwrap();
    assert_eq!(local(&folder, &pin).unwrap().len() as u64, pin.size + 1);
    #[cfg(unix)]
    {
        fs::rename(base.path().join("cli.zip"), base.path().join("real")).unwrap();
        std::os::unix::fs::symlink("real", base.path().join("cli.zip")).unwrap();
        assert!(local(&folder, &pin).unwrap_err().to_string().contains("Cannot open"));
    }
}

#[test]
fn every_system_has_pins_for_all_programs() {
    let pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../../tools/archives.json")).unwrap();
    for system in ["linux", "macos", "windows"] {
        let all: Vec<_> = pins["common"].iter().chain(&pins[system]).collect();
        for program in PROGRAMS {
            assert!(all.iter().any(|a| program.starts_with(&a.to)), "{system}: {program}");
        }
        for a in all {
            assert!(a.path.starts_with('/') && a.size > 0 && a.sha256.len() == 64, "{}", a.path);
            assert!([".zip", ".tar.gz", ".tar.bz2"].iter().any(|end| a.path.ends_with(end)), "{}", a.path);
        }
    }
    let pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../../tools/clangd-archives.json")).unwrap();
    for system in ["linux", "macos", "windows"] {
        let [a] = pins[system].as_slice() else { panic!("{system}") };
        assert!(a.path.starts_with("/clangd/") && a.path.ends_with(".zip") && a.sha256.len() == 64);
    }
    assert_eq!(Part::Helper.download_list().matches("https://github.com/clangd/").count(), 1);
    let list = Part::Compiler.download_list();
    assert_eq!(list.matches("https://downloads.arduino.cc/").count(), 8, "{list}");
    assert!(Part::Compiler.download_size() > 50_000_000);
}

#[test]
#[ignore = "network: downloads the compiler into a new SIFLUX_TOOLS"]
fn installs_from_arduino() {
    let root = PathBuf::from(env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a new folder"));
    assert_eq!(Status::inspect(Ok(root.clone())).offer, Some(Part::Compiler));
    really_install(Part::Compiler, &root);
    inspect(&root).unwrap();
}

#[test]
#[ignore = "network: downloads clangd into a SIFLUX_TOOLS that has the compiler"]
fn installs_the_code_helper() {
    let root = PathBuf::from(env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a folder with the compiler"));
    really_install(Part::Helper, &root);
    assert!(language::is_installed(&root));
}

fn really_install(part: Part, root: &Path) {
    let folder = env::var_os("SIFLUX_ARCHIVES").map(PathBuf::from);
    let mut job = Job::start(part, root, folder.as_deref()).unwrap();
    let mut last = String::new();
    while !job.poll().unwrap() {
        let message = job.message();
        if message != last {
            eprintln!("{message}");
            last = message;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(folder.is_some() || job.received() == part.download_size());
}
