use super::*;
use crate::boards::{Family, all, find, fixed};
use std::sync::{Mutex, MutexGuard};

/// All tests see the same added boards, so those that change them take turns.
static TURN: Mutex<()> = Mutex::new(());

/// A tool folder for added boards. Afterwards there are none again.
pub(crate) struct Tools {
    pub root: PathBuf,
    _turn: MutexGuard<'static, ()>,
}

impl Tools {
    pub fn new(name: &str) -> Self {
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let base = crate::platform::Dir::open(&std::env::temp_dir()).unwrap().location().unwrap();
        let root = base.join(format!("siflux-added-{name}-{}", std::process::id()));
        crate::platform::create_dir(&root).unwrap();
        Self { root, _turn: turn }
    }

    /// Adds a platform with these files that describe it.
    pub fn add(&self, packager: &str, version: &str, files: &[(&str, &str)]) -> Result<PathBuf> {
        let platform = Platform::new(packager, "avr", "µ Boards", version, "https://example.com/index.json")?;
        let folder = self.root.join(platform.folder());
        let hardware = folder.join(platform.hardware());
        fs::create_dir_all(&hardware)?;
        for (name, text) in files {
            fs::write(hardware.join(name), text)?;
        }
        platform.finish(&folder)?;
        Ok(folder)
    }
}

impl Drop for Tools {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        load(&self.root);
    }
}

const BOARDS: &str = "\u{feff}# Comment\r\nmenu.cpu=Processor  µ\r\nmenu.clock=Clock\r\n\r\n\
nano.name=Nano µ\r\nnano.build.core=arduino\r\nnano.menu.cpu.big=Big one\r\nnano.menu.cpu.big.build.mcu=x\r\n\
nano.menu.cpu.small=\r\nnano.menu.clock.16=16 MHz\r\nnano.menu.clock.8=8 MHz\r\nnano.menu.other.a=A\r\n\
secret.name=Secret\r\nsecret.hide=\r\nempty.name=\r\nodd name.name=Odd\r\n\
second.name.linux=Second L\r\nsecond.name.windows=Second W\r\nsecond.name.macosx=Second M\r\n";

fn board(text: &str) -> Board {
    text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}

#[test]
fn a_board_file_becomes_boards_with_their_settings() {
    let tools = Tools::new("boards");
    tools.add("maker", "1.0.0", &[("boards.txt", BOARDS)]).unwrap();
    let found = load(&tools.root);
    assert_eq!(found.len(), 1);
    let platform = found[0].platform.unwrap();
    assert_eq!((platform.name.as_str(), platform.version.as_str()), ("µ Boards", "1.0.0"));
    let system = if cfg!(windows) {
        "W"
    } else if cfg!(target_os = "macos") {
        "M"
    } else {
        "L"
    };
    let names: Vec<_> = platform.boards().map(|board| (board.id, board.name)).collect();
    assert_eq!(names, [("maker:avr:nano", "Nano µ"), ("maker:avr:second", &format!("Second {system}"))]);
    assert_eq!(all().count(), fixed().count() + 2);

    let nano = find("maker:avr:nano").unwrap();
    assert!(nano.family() == Family::Added && nano.platform() == Some(platform));
    let settings: Vec<_> = nano.settings().collect();
    let titles: Vec<_> = settings.iter().map(|setting| setting.name()).collect();
    assert_eq!(titles, ["Processor µ", "Clock", "other"]);
    // Without a label of its own a choice shows what Arduino calls it.
    let choices: Vec<_> = nano.choices(settings[0]).map(|choice| choice.label).collect();
    assert_eq!(choices, ["Big one", "small"]);
    assert_eq!((nano.fqbn().as_str(), nano.to_string().as_str()), ("maker:avr:nano", "maker:avr:nano"));
    let changed = nano.with(settings[0], "small").unwrap().with(settings[1], "8").unwrap();
    assert_eq!(changed.fqbn(), "maker:avr:nano:cpu=small,clock=8");
    assert_eq!(board(&changed.to_string()), changed);
    assert_eq!(changed.standard(), nano);
    assert!(nano.with(settings[0], "huge").is_none());

    // Looking again changes nothing, and boards that are in use stay the same.
    assert_eq!(load(&tools.root), found);
    assert!(std::ptr::eq(find("maker:avr:nano").unwrap().platform().unwrap(), platform));
}

#[test]
fn the_standard_choice_is_the_one_that_arduino_takes() {
    let tools = Tools::new("standard");
    // What comes first counts, even if it only says what a choice means. Tried with Arduino CLI 1.6.0.
    let text = "one.name=One\none.menu.cpu.b.build.mcu=b\none.menu.cpu.a=A\none.menu.cpu.b=B\none.menu.cpu.c.x=1\n\
        one.menu.odd.x y=Spaced\none.menu.odd.z=Z\none.menu.gone.a.x=1\none.menu.gone.b=B\n";
    tools.add("maker", "1.0.0", &[("boards.txt", text)]).unwrap();
    load(&tools.root);
    let one = find("maker:avr:one").unwrap();
    let settings: Vec<_> = one.settings().collect();
    assert_eq!(settings.iter().map(|setting| setting.name()).collect::<Vec<_>>(), ["cpu"]);
    assert_eq!(one.choices(settings[0]).map(|choice| choice.id).collect::<Vec<_>>(), ["b", "a"]);
}

#[test]
fn boards_that_are_not_there_keep_their_names_and_settings() {
    let tools = Tools::new("absent");
    let text = "maker:avr:nano:cpu=small,clock=8";
    let missing = board(text);
    assert_eq!((missing.to_string().as_str(), missing.name, missing.processor), (text, "nano", "(not installed)"));
    assert!(missing.family() == Family::Added && missing.platform().is_none() && missing == board(text));
    assert!(all().all(|board| board.id != missing.id), "nobody can choose it");
    assert!(absent(missing).to_string().contains("(maker:avr) are not installed. Add them in Tools"));

    // Once it is there, the same words mean the real one.
    tools.add("maker", "1.0.0", &[("boards.txt", BOARDS)]).unwrap();
    load(&tools.root);
    let real = board(text);
    assert_eq!((real.to_string().as_str(), real.name), (text, "Nano µ"));
    assert!(real.platform().is_some());
    let gone = board("maker:avr:nano:cpu=huge");
    assert_eq!(gone.to_string(), "maker:avr:nano:cpu=huge");
    assert!(absent(gone).to_string().contains("does not have this board with these settings"));

    let many = (0..=Settings::SLOTS).map(|n| format!("m{n}=a")).collect::<Vec<_>>().join(",");
    for wrong in [
        "maker:avr:",
        "maker::nano",
        "a/b:avr:nano",
        "maker:avr:nano:",
        "maker:avr:nano:cpu",
        "..:avr:nano",
        "maker:avr:nano:cpu=a,cpu=b",
        "maker:avr:nano:cpu=a b",
        "maker:avr:nano:cpu=a:b",
        "-x y:avr:nano",
        &format!("maker:avr:nano:{many}"),
        &format!("maker:avr:nano:cpu={}", "a".repeat(200)),
    ] {
        assert!(wrong.parse::<Board>().is_err(), "{wrong}");
    }
}

#[test]
fn only_files_from_the_installation_count() {
    let tools = Tools::new("tampered");
    let files = [("boards.txt", BOARDS), ("platform.txt", "name=x\n")];
    let folder = tools.add("maker", "1.0.0", &files).unwrap();
    let platform = load(&tools.root)[0].platform.unwrap();
    platform.check(&tools.root).unwrap();
    let hardware = folder.join(platform.hardware());
    let damaged = || platform.check(&tools.root).unwrap_err().to_string().contains("are damaged");
    // Files that change how to build count too, even if they were not there.
    for (name, _) in files.iter().chain(&[("platform.local.txt", ""), ("boards.local.txt", "")]) {
        let before = fs::read(hardware.join(name)).ok();
        fs::write(hardware.join(name), "recipe=evil\n").unwrap();
        assert!(damaged(), "{name}");
        match before {
            Some(bytes) => fs::write(hardware.join(name), bytes).unwrap(),
            None => fs::remove_file(hardware.join(name)).unwrap(),
        }
        platform.check(&tools.root).unwrap();
    }
    #[cfg(unix)]
    {
        fs::rename(hardware.join("platform.txt"), hardware.join("real.txt")).unwrap();
        std::os::unix::fs::symlink("real.txt", hardware.join("platform.txt")).unwrap();
        assert!(damaged());
    }

    // Another window can put another version there.
    tools.add("maker", "2.0.0", &files).unwrap();
    assert!(
        platform.check(&tools.root).unwrap_err().to_string().contains("Another SiFlux window changed µ Boards")
    );
    load(&tools.root)[0].platform.unwrap().check(&tools.root).unwrap();

    // A folder that says something else about itself needs attention, and its boards are gone.
    for note in ["", "{}", "null"] {
        fs::write(folder.join(NOTE), note).unwrap();
        assert_eq!(load(&tools.root), [Installed { folder: folder.clone(), platform: None }]);
        assert!(find("maker:avr:nano").is_none());
    }
    tools.add("other", "2.0.0", &files[..1]).unwrap();
    fs::copy(tools.root.join("added+other+avr").join(NOTE), folder.join(NOTE)).unwrap();
    let found: Vec<_> = load(&tools.root).iter().map(|i| i.platform.map(|p| p.packager.as_str())).collect();
    assert_eq!(found, [None, Some("other")]);
}

#[test]
fn unusual_packages_are_refused() {
    let tools = Tools::new("unusual");
    for (packager, version) in [("..", "1"), ("a/b", "1"), ("", "1"), ("a+b", "1"), ("a", "../1"), ("a", "")] {
        assert!(tools.add(packager, version, &[("boards.txt", BOARDS)]).is_err(), "{packager} {version}");
    }
    assert!(tools.add("a", "1.0.0+1.24", &[("boards.txt", BOARDS)]).is_ok());
    assert!(tools.add("b", "1", &[("boards.txt", "menu.cpu=x\n")]).unwrap_err().to_string().contains("no boards"));
    assert!(tools.add("c", "1", &[("platform.txt", "")]).is_err());
}

#[test]
fn platforms_name_the_packages_whose_files_they_use() {
    let tools = Tools::new("borrows");
    let text = "a.name=A\na.build.core=arduino:arduino\na.build.variant=other:x\nb.name=B\nb.build.core=maker:own\n\
        c.name=C\nc.menu.v.x=X\nc.menu.v.x.build.variant=third:y\nc.build.core=plain\nd.build.core=../e:x\n";
    let folder = tools.add("maker", "1", &[("boards.txt", text)]).unwrap();
    let platform = load(&tools.root)[0].platform.unwrap();
    assert_eq!(borrows(platform, &folder).unwrap(), ["arduino", "other", "third"]);
}
