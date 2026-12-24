use super::*;

fn temporary(name: &str) -> Result<PathBuf> {
    // macOS keeps its temporary folder behind a link, which tool folders refuse.
    let root = Dir::open(&env::temp_dir())?.location()?.join(new_id(name)?);
    create_dir(&root)?;
    Ok(root)
}

/// A build folder after Arduino CLI compiled a core.
fn built(root: &Path, content: &[u8]) -> Result<PathBuf> {
    let work = root.join(new_id("build")?);
    let folder = work.join("cores/arduino_avr_uno_0123abcd");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("core.a"), content)?;
    let hour = SystemTime::now() - Duration::from_secs(3600);
    fs::OpenOptions::new().write(true).open(folder.join("core.a"))?.set_modified(hour)?;
    Ok(work)
}

fn board(id: &str) -> Board {
    crate::boards::find(id).unwrap()
}

fn uno(root: &Path, properties: &[&'static str]) -> Core {
    Core::new(root, UNO, &UNO.args(properties), &Default::default())
}

#[test]
fn a_core_comes_back_with_its_name_and_time() -> Result<()> {
    let root = temporary("cores µ ü")?;
    let first = built(&root, b"core")?;
    assert!(!uno(&root, &[]).keep(&first)?);
    let next = root.join("next");
    let mut core = uno(&root, &[]);
    core.give(&next)?;
    let path = built_core(&next)?;
    assert_eq!(path.parent().unwrap().file_name(), built_core(&first)?.parent().unwrap().file_name());
    assert_eq!(fs::read(&path)?, b"core");
    assert_eq!(fs::metadata(&path)?.modified()?, fs::metadata(built_core(&first)?)?.modified()?);
    assert!(core.keep(&next)?);
    // Arduino CLI builds it again when its sources are newer.
    fs::write(&path, b"other")?;
    assert!(!core.keep(&next)?);
    let last = root.join("last");
    uno(&root, &[]).give(&last)?;
    assert_eq!(fs::read(built_core(&last)?)?, b"other");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn every_kind_of_build_has_its_own_core() {
    let root = Path::new("/tools");
    let esp = board("esp32");
    let key = |board: Board, properties: &[&'static str], tabs: &[(&str, &str)]| {
        let tabs = tabs.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect();
        Core::new(root, board, &board.args(properties), &tabs).key
    };
    let normal = key(UNO, &[], &[]);
    assert_eq!(normal, key(UNO, &[], &[("pins.h", "")]));
    assert_ne!(normal, key(UNO, &debug::BUILD_PROPERTIES[..1], &[]));
    assert_ne!(normal, key(board("nano"), &[], &[]));
    assert_ne!(normal, Core::new(Path::new("/other"), UNO, &UNO.args(&[]), &Default::default()).key);
    // On an ESP32 the core includes a header of the sketch if it has the same name.
    let plain = key(esp, &[], &[]);
    assert_eq!(plain, key(esp, &[], &[("motor.cpp", "int a;"), ("b.ino", ""), ("src/c.c", ""), ("d.S", "")]));
    let header = key(esp, &[], &[("esp_system.h", "")]);
    assert_ne!(plain, header);
    assert_ne!(header, key(esp, &[], &[("esp_system.h", "#pragma once")]));
    assert_ne!(header, key(esp, &[], &[("src/esp_system.h", "")]));
    // On an ESP8266 it does not see the folder of the sketch.
    let nodemcu = board("nodemcu");
    assert_eq!(key(nodemcu, &[], &[]), key(nodemcu, &[], &[("Esp.h", "")]));
    assert_ne!(key(nodemcu, &[], &[]), key(board("d1-mini"), &[], &[]));
}

#[test]
fn a_damaged_core_is_built_again() -> Result<()> {
    let root = temporary("cores")?;
    let work = built(&root, b"core")?;
    let entry = root.join("cores").join(uno(&root, &[]).key);
    let about = |folder: &str| json!({"folder":folder,"built":1,"sha256":sha(b"core")}).to_string();
    for (file, content) in [
        ("core.a", "cor".to_owned()),
        ("about.json", "{".to_owned()),
        ("about.json", about("")),
        ("about.json", about("..")),
        ("about.json", about("a/b")),
    ] {
        assert!(!uno(&root, &[]).keep(&work)?);
        fs::write(entry.join(file), &content)?;
        let next = root.join("next");
        let mut core = uno(&root, &[]);
        assert!(core.give(&next).is_err(), "{file} {content}");
        assert!(!next.exists());
        assert!(!core.keep(&work)?);
        core.give(&next)?;
        fs::remove_dir_all(next)?;
    }
    // A crash can leave a core that is not complete.
    create_dir(&root.join("cores/new"))?;
    assert!(!uno(&root, &["changed"]).keep(&work)?);
    assert_eq!(fs::read_dir(root.join("cores"))?.count(), 2);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn drops_the_core_that_was_not_used_for_longest() -> Result<()> {
    let root = temporary("cores")?;
    let work = built(&root, b"core")?;
    let entry = |i: usize| root.join("cores").join(format!("{i:064x}"));
    let core = |i: usize| Core { key: format!("{i:064x}"), ..uno(&root, &[]) };
    for i in 0..LIMIT {
        core(i).keep(&work)?;
        let used = UNIX_EPOCH + Duration::from_secs(i as u64);
        fs::OpenOptions::new().write(true).open(entry(i).join("core.a"))?.set_modified(used)?;
    }
    core(0).give(&root.join("next"))?;
    // Storing the same one again needs no room.
    core(2).keep(&work)?;
    assert_eq!(fs::read_dir(root.join("cores"))?.count(), LIMIT);
    core(LIMIT).keep(&work)?;
    assert_eq!(fs::read_dir(root.join("cores"))?.count(), LIMIT);
    assert!(entry(0).exists() && !entry(1).exists() && entry(2).exists() && entry(LIMIT).exists());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn never_follows_links() -> Result<()> {
    use std::os::unix::fs::symlink;
    let root = temporary("cores")?;
    let work = built(&root, b"core")?;
    let other = root.join("other");
    create_dir(&other)?;
    symlink(&other, root.join("cores"))?;
    assert!(uno(&root, &[]).keep(&work).is_err());
    assert_eq!(fs::read_dir(&other)?.count(), 0);
    fs::remove_file(root.join("cores"))?;
    let mut core = uno(&root, &[]);
    core.keep(&work)?;
    let entry = root.join("cores").join(&core.key);
    fs::rename(&entry, other.join("core"))?;
    symlink(other.join("core"), &entry)?;
    assert!(core.give(&root.join("next")).is_err());
    core.keep(&work)?;
    assert!(!entry.is_symlink() && other.join("core/core.a").exists());
    fs::remove_dir_all(root)?;
    Ok(())
}

fn without_cores(tools: &Tools) -> Result<()> {
    let cores = tools.root.join("cores");
    if cores.exists() { Ok(fs::remove_dir_all(cores)?) } else { Ok(()) }
}

#[test]
#[ignore = "simulator avr: builds with a reused core"]
fn a_reused_avr_core_gives_the_same_program() -> Result<()> {
    let tools = lock_root()?;
    without_cores(&tools)?;
    let source =
        b"void setup() { Serial.begin(9600); tone(8, 440); }\nvoid loop() { Serial.println(millis()); }\n";
    let build = |id: &str, debug: bool| {
        let dir = tools.begin(&new_id("cores")?, "cores", source)?;
        compile(&Default::default(), &tools.root, &dir, source, &Default::default(), &[], board(id), debug)
    };
    for (id, debug) in [("uno", false), ("uno", true), ("mega2560", false), ("leonardo", false)] {
        let first = build(id, debug)?;
        let next = build(id, debug)?;
        assert_eq!((first.core_reused, next.core_reused), (false, true), "{id} {debug}");
        assert_eq!(first.hex, next.hex, "{id} {debug}");
    }
    for entry in fs::read_dir(tools.root.join("cores"))? {
        fs::write(entry?.path().join("core.a"), b"damaged")?;
    }
    assert!(!build("uno", false)?.core_reused);
    assert!(build("uno", false)?.core_reused);
    Ok(())
}

#[test]
#[ignore = "simulator esp32: builds with a reused core"]
fn a_reused_esp32_core_gives_the_same_program() -> Result<()> {
    let tools = lock_root()?;
    without_cores(&tools)?;
    let build = |tabs: Value| {
        let source = "void setup() { Serial.begin(115200); }\nvoid loop() { Serial.println(millis()); }\n";
        let data = json!({"board":"esp32c3","source":source,"tabs":tabs,"simulate":false});
        tools.desktop(&process::Control::default(), &crate::desktop::Sketch::parse(&serde_json::to_vec(&data)?)?)
    };
    let first = build(json!({}))?;
    let next = build(json!({"other.cpp":""}))?;
    assert_eq!((&first["core_reused"], &next["core_reused"]), (&json!(false), &json!(true)));
    assert_eq!(first["flash_bytes"], next["flash_bytes"]);
    // The core includes this header of the sketch in place of its own.
    let header = "#pragma once\n#include_next <esp_system.h>\n__attribute__((used)) static int from_the_sketch;\n";
    assert_eq!(build(json!({"esp_system.h":header}))?["core_reused"], json!(false));
    let mut changed = vec![];
    for entry in fs::read_dir(tools.root.join("cores"))? {
        let core = read(&entry?.path().join("core.a"), MAX)?;
        changed.push(core.windows(15).any(|text| text == b"from_the_sketch"));
    }
    changed.sort();
    assert_eq!(changed, [false, true]);
    assert_eq!(build(json!({}))?["core_reused"], json!(true));
    Ok(())
}
