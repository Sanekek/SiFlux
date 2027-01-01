use super::*;
use crate::{
    libraries::{archive, item},
    tests::Fixture,
};
use embedded_lab::desktop::tool;
use ring::digest;
use std::{thread, time::Duration};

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
    let data = PROGRAMS[1..]
        .iter()
        .chain([&AVRDUDE])
        .map(|p| (format!("top/{}", exe(p.strip_prefix("data/").unwrap())), (*p).into()));
    vec![pack("", "cli.zip", vec![(exe(PROGRAMS[0]), "cli".into())]), pack("data", "data.zip", data.collect())]
}

fn setup(root: &Path, supply: &[(Archive, Vec<u8>)], shared: &Shared) -> Result<()> {
    setup_part(Part::BASE, root, supply, shared)
}

fn setup_part(part: Part, root: &Path, supply: &[(Archive, Vec<u8>)], shared: &Shared) -> Result<()> {
    let pins: Vec<_> = supply.iter().map(|(archive, _)| archive.clone()).collect();
    install(part, root, &pins, shared, |archive, out| {
        Ok(out.write_all(&supply.iter().find(|(a, _)| a.path == archive.path).unwrap().1)?)
    })
}

fn take_away(part: Part, root: &Path) -> Result<()> {
    stage::remove(&part.target(root), &Shared::default())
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
    assert!(tool(&root, AVRDUDE).is_file(), "{AVRDUDE}");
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
    stopped.cancel();
    assert_eq!(fails(&supply(), &stopped), "Stopped");
    let error =
        install(Part::BASE, &root, &[supply().remove(1).0], &good, |_, _| Err("offline".into())).unwrap_err();
    assert!(error.to_string() == "Cannot get data.zip. offline" && names(base.path()).is_empty());

    // A crash can leave the unfinished folder. The next setup clears it.
    fs::create_dir(base.path().join(stage::STAGE)).unwrap();
    fs::write(base.path().join(stage::STAGE).join("half"), "x").unwrap();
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
    assert!(add(&good).unwrap_err().to_string().contains("Install the Arduino compiler first"));
    setup(&root, &supply(), &good).unwrap();
    assert!(matches!(State::of(Part::Helper, &root), State::Missing));
    let before = names(&root);
    {
        // A build that runs has the folder.
        let dir = Dir::open(&root).unwrap();
        let _lock = dir.try_lock().unwrap();
        assert!(add(&good).unwrap_err().to_string().contains("in use"));
    }
    let stopped = Shared::default();
    stopped.cancel();
    assert_eq!(add(&stopped).unwrap_err().to_string(), "Stopped");
    let empty = [pack("", "clangd.zip", vec![("clangd_1/a".into(), "x".into())])];
    let error = setup_part(Part::Helper, &root, &empty, &good).unwrap_err().to_string();
    assert!(error.contains("no working clangd"), "{error}");
    assert_eq!(names(&root), before);
    add(&good).unwrap();
    assert!(language::is_installed(&root));
    assert_eq!(names(&root.join("clangd")), ["bin", "lib"]);
    assert_eq!(Status::inspect(Ok(root.clone())).helper(), Some(root.as_path()));
    assert!(add(&good).unwrap_err().to_string().contains("already exists"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_board_family_joins_the_compiler_and_leaves_again() {
    const ESP32: Part = Part::Esp32;
    let base = Fixture::new();
    // The name of the fixture has letters that the shell commands of this core cannot take.
    let plain = env::temp_dir().canonicalize().unwrap().join(format!("siflux-esp32-{}", std::process::id()));
    let files = vec![("core/boards.txt".into(), "boards".into()), ("core/tools/a b.py".into(), "".into())];
    let core = [pack("data/packages/esp32/hardware/esp32/1", "core.zip", files)];
    let good = Shared::default();
    let spaces = base.path().join("Uno");
    let error = setup_part(ESP32, &spaces, &core, &good).unwrap_err().to_string();
    assert!(error.contains("only plain letters") && names(base.path()).is_empty(), "{error}");
    assert!(matches!(State::of(ESP32, &spaces), State::Unusable(why) if why.contains("only plain letters")));

    platform::create_dir(&plain).unwrap();
    let root = plain.join("Uno");
    let add = |shared: &Shared| setup_part(ESP32, &root, &core, shared);
    let error = |result: Result<()>| result.unwrap_err().to_string();
    assert!(error(add(&good)).contains("Install the Arduino compiler first"));
    setup(&root, &supply(), &good).unwrap();
    let before = names(&root);
    let stopped = Shared::default();
    stopped.cancel();
    assert_eq!(error(add(&stopped)), "Stopped");
    assert_eq!(names(&root), before);
    assert!(matches!(State::of(ESP32, &root), State::Missing));

    add(&good).unwrap();
    assert!(matches!(State::of(ESP32, &root), State::Ready));
    assert!(Status::inspect(Ok(root.clone())).ready(Family::Esp32));
    let esp32 = root.join("esp32");
    assert_eq!(names(&esp32), ["archives.json", "data"]);
    assert_eq!(names(&esp32.join("data/packages/esp32/hardware/esp32/1")), ["boards.txt", "tools"]);
    // Arduino CLI finds its own tools there too, and can start them.
    let ctags = "data/packages/builtin/tools/ctags/5.8-arduino11/ctags";
    use std::os::unix::fs::MetadataExt;
    assert_eq!(esp32.join(ctags).metadata().unwrap().mode() & 0o777, 0o700);
    assert!(error(add(&good)).contains("already exists"));

    // Something else in its place needs attention, and can only be removed if it is a folder.
    fs::write(esp32.join("archives.json"), "[]").unwrap();
    assert!(matches!(State::of(ESP32, &root), State::Broken(_)));
    {
        let dir = Dir::open(&root).unwrap();
        let _lock = dir.try_lock().unwrap();
        assert!(error(take_away(ESP32, &root)).contains("in use"));
    }
    let mut job = remove(ESP32, &root).unwrap();
    assert_eq!(job.removed, Some(ESP32));
    while !job.poll().unwrap() {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(names(&root), before);
    assert_eq!(error(take_away(ESP32, &root)), "It is already gone.");
    fs::create_dir(plain.join("mine")).unwrap();
    std::os::unix::fs::symlink(plain.join("mine"), &esp32).unwrap();
    assert!(error(take_away(ESP32, &root)).contains("not a folder from SiFlux"));
    assert!(esp32.is_symlink() && plain.join("mine").is_dir());
    assert!(remove(Part::BASE, &root).err().unwrap().to_string().contains("needs the Arduino compiler"));
    assert!(root.join("ready").is_file());

    // Without a compiler from SiFlux it could be the folder of someone else.
    fs::remove_file(&esp32).unwrap();
    fs::create_dir(&esp32).unwrap();
    fs::rename(root.join("ready"), root.join("other")).unwrap();
    assert!(error(take_away(ESP32, &root)).contains("ready is missing") && esp32.exists());
    assert!(matches!(
        State::all(Ok(&root)),
        [State::Broken(_), State::Unusable(_), State::Unusable(_), State::Unusable(_), State::Unusable(_)]
    ));
    fs::rename(root.join("other"), root.join("ready")).unwrap();
    assert!(matches!(
        State::all(Ok(&root)),
        [State::Ready, State::Broken(_), State::Unusable(_), State::Missing, State::Missing]
    ));

    // What the compiler brings has to be there before anything downloads.
    fs::remove_dir(&esp32).unwrap();
    fs::remove_dir_all(root.join("data/packages/builtin")).unwrap();
    let result = install(ESP32, &root, &[core[0].0.clone()], &good, |_, _| panic!("a download"));
    assert!(error(result).contains("Cannot copy the tools"));
    assert!(!root.join(stage::STAGE).exists());
    fs::remove_dir_all(plain).unwrap();
}

#[test]
fn tools_that_stopped_working_can_still_be_removed() {
    let base = Fixture::new();
    // Use a short folder with a shell character so `check_folder` rejects its characters on every OS.
    let holder = base.plain().with_file_name(format!("r{:x}&", std::process::id()));
    fs::create_dir(&holder).unwrap();
    let root = holder.join("U");
    setup(&root, &supply(), &Shared::default()).unwrap();
    fs::create_dir(root.join("esp32")).unwrap();
    fs::write(root.join("esp32").join(packages::NOTE), packages::note(Family::Esp32)).unwrap();
    let mut status = Status::inspect(Ok(root.clone()));
    status.chosen = Part::Esp32;
    assert!(matches!(status.state(status.chosen), State::Broken(why) if why.contains("only plain letters")));
    assert!(status.can_remove() && status.missing().is_empty() && !status.ready(Family::Esp32));
    take_away(status.chosen, &root).unwrap();
    assert!(!root.join("esp32").exists() && root.join("ready").exists());
    fs::remove_dir_all(&holder).unwrap();
}

#[test]
fn esp32_install_and_remove_handles_long_archive_paths() {
    let base = Fixture::new();
    // Keep the parent private and short enough for ESP32's 50-char Windows path limit on CI runners.
    let holder = base.plain().with_file_name(format!("e{:x}", std::process::id()));
    platform::create_dir(&holder).unwrap();
    let root = holder.join("U");
    let good = Shared::default();
    setup(&root, &supply(), &good).unwrap();
    let to = "data/packages/esp32/tools/esp32-arduino-libs/idf-release_v5.5-test";
    let nested = "libs/esp32c6/include/esp_matter/connectedhomeip/connectedhomeip/src/app/clusters/software-diagnostics-server/012345678901234567890123456789012345678901234567890123456789/software-diagnostics-logic.h";
    let core = [pack(to, "libs.zip", vec![(format!("top/{nested}"), "// ok\n".into())])];
    setup_part(Part::Esp32, &root, &core, &good).unwrap();
    assert!(matches!(State::of(Part::Esp32, &root), State::Ready));
    let esp32 = Dir::open(&root.join("esp32")).unwrap();
    let long_file =
        format!("{to}/{nested}").split('/').fold(esp32.path().to_path_buf(), |path, part| path.join(part));
    assert_eq!(fs::read_to_string(long_file).unwrap(), "// ok\n");
    drop(esp32);
    take_away(Part::Esp32, &root).unwrap();
    assert!(!root.join("esp32").exists());
    fs::remove_dir_all(&holder).unwrap();
}

#[test]
fn a_broken_compiler_blocks_the_other_parts() {
    let base = Fixture::new();
    let root = base.plain();
    let states = || State::all(Ok(&root));
    assert!(matches!(states(), [State::Missing, _, State::Missing, State::Missing, State::Missing]));
    fs::create_dir(&root).unwrap();
    let [compiler, _, _, _, helper] = states();
    assert!(matches!(compiler, State::Broken(why) if why.contains("ready is missing")));
    assert!(matches!(helper, State::Unusable(why) if why.contains("needs attention first")));
    let status = Status::inspect(Ok(root.clone()));
    assert!(status.chosen == Part::BASE && status.missing().is_empty() && !status.can_remove());
    let status = Status::inspect(Err("No folder".into()));
    assert!(matches!(status.state(Part::Helper), State::Unusable(why) if why == "No folder"));
    assert!(status.missing().is_empty() && status.helper().is_none());
    fs::remove_dir(&root).unwrap();
    let mut status = Status::inspect(Ok(root));
    status.chosen = Part::Helper;
    assert_eq!(status.missing(), [Part::BASE, Part::Helper], "one click installs both");
    status.chosen = Part::Esp32Sim;
    assert_eq!(
        status.missing(),
        [Part::BASE, Part::Esp32, Part::Esp32Sim],
        "one click installs AVR, ESP32 compiler and simulator"
    );
}

#[test]
fn setup_waits_for_no_one_and_allows_linked_parents() {
    let base = Fixture::new();
    let root = base.path().join("Uno");
    let parent = Dir::open(base.path()).unwrap();
    let lock = parent.try_lock().unwrap();
    let error = setup(&root, &supply(), &Shared::default()).unwrap_err();
    assert!(error.to_string().contains("Another setup"), "{error}");
    drop((lock, parent));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::os::unix::fs::symlink(base.path().join("missing"), &root).unwrap();
        assert!(setup(&root, &supply(), &Shared::default()).unwrap_err().to_string().contains("already exists"));
        fs::remove_file(&root).unwrap();
        let target_parent = base.path().join("real");
        fs::create_dir(&target_parent).unwrap();
        fs::set_permissions(&target_parent, PermissionsExt::from_mode(0o755)).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&target_parent, &link).unwrap();
        setup(&link.join("Uno"), &supply(), &Shared::default()).unwrap();
        inspect(&target_parent.join("Uno")).unwrap();
    }
}

#[test]
fn local_archives_are_read_from_the_chosen_folder_only() {
    let base = Fixture::new();
    let (pin, bytes) = supply().remove(0);
    let folder = Dir::open_unlinked(base.path()).unwrap();
    let read = || {
        let mut bytes = vec![];
        local(&folder, &pin).map(|mut file| file.read_to_end(&mut bytes).unwrap()).map_err(|e| e.to_string())?;
        Ok::<_, String>(bytes)
    };
    assert!(read().unwrap_err().contains("It is not in the folder"));
    fs::write(base.path().join("cli.zip"), &bytes).unwrap();
    assert_eq!(read().unwrap(), bytes);
    fs::write(base.path().join("cli.zip"), [&bytes[..], &[0; 9]].concat()).unwrap();
    assert!(read().unwrap_err().contains("size is wrong"));
    // The setup looks at all of them before it starts.
    let root = base.path().join("Uno");
    let error = install_all(&[Part::BASE], &root, Some(base.path()), &Shared::default()).unwrap_err();
    assert!(error.to_string().contains("It is not in the folder") && !root.exists(), "{error}");
    assert_eq!(names(base.path()), ["cli.zip"]);
    #[cfg(unix)]
    {
        fs::rename(base.path().join("cli.zip"), base.path().join("real")).unwrap();
        std::os::unix::fs::symlink("real", base.path().join("cli.zip")).unwrap();
        assert!(read().is_err());
    }
}

#[test]
fn every_system_has_pins_for_all_programs() {
    let pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../../tools/archives.json")).unwrap();
    for system in ["linux", "macos", "windows"] {
        let all: Vec<_> = pins["common"].iter().chain(&pins[system]).collect();
        for program in PROGRAMS.iter().chain([&AVRDUDE]) {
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
    let pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../../tools/esp32-archives.json")).unwrap();
    assert_eq!(pins["common"].len(), 6);
    for system in ["linux", "macos", "windows"] {
        let tools = &pins[system];
        assert_eq!(tools.len(), 3, "{system}");
        for dest in ["tools/esp-rv32/2601", "tools/esp-x32/2601", "tools/esptool_py/5.3.1"] {
            assert!(
                tools.iter().any(|a| a.to == format!("data/packages/esp32/{dest}")),
                "{system}: missing {dest}"
            );
        }
    }
    for a in pins.values().flatten() {
        assert!(a.to.starts_with("data/packages/esp32/") && a.path.starts_with("/espressif/"), "{}", a.path);
        assert!(a.size > 0 && [".zip", ".tar.gz"].iter().any(|end| a.path.ends_with(end)) && a.sha256.len() == 64);
    }
    let pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../../tools/esp8266-archives.json")).unwrap();
    for system in ["linux", "macos", "windows"] {
        let [core, compiler, python] = [&pins["common"][0], &pins[system][0], &pins[system][1]];
        let places =
            [(core, "hardware/esp8266"), (compiler, "tools/xtensa-lx106-elf-gcc"), (python, "tools/python3")];
        for (a, place) in places {
            assert!(a.to.starts_with(&format!("data/packages/esp8266/{place}/")), "{system}: {}", a.to);
            assert!([".zip", ".tar.gz"].iter().any(|end| a.path.ends_with(end)) && a.sha256.len() == 64);
        }
        assert_eq!((pins["common"].len(), pins[system].len()), (1, 2));
    }
    let pins: std::collections::BTreeMap<String, Vec<Archive>> =
        serde_json::from_str(include_str!("../../../../tools/esp32-qemu-archives.json")).unwrap();
    for system in ["linux", "macos", "windows"] {
        let [a] = pins[system].as_slice() else { panic!("{system}") };
        assert!(
            a.to.is_empty()
                && a.path.starts_with("/Sanekek/SiFlux/releases/download/qemu-9.2.2-1/")
                && a.size > 0
                && [".zip", ".tar.gz"].iter().any(|end| a.path.ends_with(end))
                && a.sha256.len() == 64,
            "{system}: {}",
            a.path
        );
    }
    assert_eq!(Part::Esp32Sim.download_list().matches("https://github.com/Sanekek/SiFlux/").count(), 1);
    assert_eq!(Part::Helper.download_list().matches("https://github.com/clangd/").count(), 1);
    let list = Part::BASE.download_list();
    assert_eq!(list.matches("https://downloads.arduino.cc/").count(), 9, "{list}");
    assert!(Part::BASE.download_size() > 50_000_000);
}

#[test]
#[ignore = "network: downloads the compiler into a new SIFLUX_TOOLS"]
fn installs_from_arduino() {
    let root = PathBuf::from(env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a new folder"));
    assert!(matches!(State::of(Part::BASE, &root), State::Missing));
    really_install(Part::BASE, &root);
    inspect(&root).unwrap();
}

#[test]
#[ignore = "network: downloads clangd into a SIFLUX_TOOLS that has the compiler"]
fn installs_the_code_helper() {
    let root = PathBuf::from(env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a folder with the compiler"));
    really_install(Part::Helper, &root);
    assert!(language::is_installed(&root));
}

#[test]
#[ignore = "network: downloads the ESP32 compiler into a SIFLUX_TOOLS that has the Arduino compiler"]
fn installs_for_esp32() {
    let root = PathBuf::from(env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a folder with the compiler"));
    let part = Part::Esp32;
    really_install(part, &root);
    assert!(matches!(State::of(part, &root), State::Ready));
}

#[test]
#[ignore = "network: downloads the ESP8266 compiler into a SIFLUX_TOOLS that has the Arduino compiler"]
fn installs_for_esp8266() {
    let root = PathBuf::from(env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a folder with the compiler"));
    let part = Part::Esp8266;
    really_install(part, &root);
    assert!(matches!(State::of(part, &root), State::Ready));
}

fn really_install(part: Part, root: &Path) {
    let folder = env::var_os("SIFLUX_ARCHIVES").map(PathBuf::from);
    let mut job = add(vec![part], root, folder.as_deref()).unwrap();
    let mut last = String::new();
    while !job.poll().unwrap() {
        let message = job.message();
        if message != last {
            eprintln!("{message}");
            last = message;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let [received, size] = job.progress();
    assert!(folder.is_some() || received == size);
}
