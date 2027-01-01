//! Compilers for board families other than AVR. Each has a folder of its own in the tool folder,
//! which works on top of the Arduino compiler there and notes what it was made from.
use super::*;
use std::sync::LazyLock;

/// The folder of a family in the tool folder. The compiler for AVR boards has none of its own.
pub fn folder(family: Family) -> Option<&'static str> {
    match family {
        // Each of the added ones has its own.
        Family::Avr | Family::Added => None,
        Family::Esp32 => Some("esp32"),
        Family::Esp8266 => Some("esp8266"),
    }
}

/// The place and checksum of every archive that makes up the tools, as an installation notes them
/// in [`NOTE`].
pub fn note(family: Family) -> &'static str {
    static ESP32: LazyLock<String> =
        LazyLock::new(|| describe(include_str!("../../tools/esp32-archives.json"), "data/packages/esp32/"));
    static ESP8266: LazyLock<String> =
        LazyLock::new(|| describe(include_str!("../../tools/esp8266-archives.json"), "data/packages/esp8266/"));
    match family {
        Family::Avr | Family::Added => "",
        Family::Esp32 => &ESP32,
        Family::Esp8266 => &ESP8266,
    }
}

pub const NOTE: &str = "archives.json";

/// Longest relative path inside the tool folder across all supported compilers.
pub const LONGEST_PATH: usize =
    if esp32::LONGEST_PATH > esp8266::LONGEST_PATH { esp32::LONGEST_PATH } else { esp8266::LONGEST_PATH };

fn describe(pins: &str, packages: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Pin {
        to: String,
        path: String,
        sha256: String,
    }
    // Compiled in. A test reads every one.
    let mut pins: std::collections::BTreeMap<String, Vec<Pin>> =
        serde_json::from_str(pins).expect("the list of archives is valid");
    let mut list: Vec<[String; 3]> = ["common", env::consts::OS]
        .iter()
        .filter_map(|system| pins.remove(*system))
        .flatten()
        .map(|pin| {
            let name = pin.path.rsplit('/').next().unwrap_or_default().to_owned();
            [pin.to.trim_start_matches(packages).to_owned(), name, pin.sha256]
        })
        .collect();
    list.sort();
    serde_json::to_string_pretty(&list).expect("text becomes JSON") + "\n"
}

/// What the tool folder has for a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    No,
    Yes,
    /// Something else is in its place, such as the tools of another version of SiFlux.
    Other,
}

/// Looks for what a family needs besides the Arduino compiler. A build checks the tools themselves.
pub fn installed(root: &Path, family: Family) -> Installed {
    let Some(folder) = folder(family).map(|folder| root.join(folder)) else { return Installed::Yes };
    if folder.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Installed::No;
    }
    let path = folder.join(NOTE);
    let known = check_unlinked(&path).is_ok() && read(&path, 8192).is_ok_and(|b| b == note(family).as_bytes());
    if known { Installed::Yes } else { Installed::Other }
}

fn esp32_path_ok(root: &Path, windows: bool) -> bool {
    let bytes = root.as_os_str().as_encoded_bytes();
    if bytes.is_empty() {
        return false;
    }
    if windows {
        if bytes.starts_with(b"\\\\") || bytes.starts_with(b"//") {
            return false;
        }
        let rest = if bytes.first().is_some_and(u8::is_ascii_alphabetic)
            && bytes.get(1) == Some(&b':')
            && bytes.get(2).is_some_and(|b| matches!(b, b'\\' | b'/'))
        {
            &bytes[2..]
        } else {
            bytes
        };
        rest.iter().all(|b| b.is_ascii_alphanumeric() || b"\\/ ._+-".contains(b))
    } else {
        bytes.iter().all(|b| b.is_ascii_alphanumeric() || b"/ ._+-".contains(b))
    }
}

/// Says why the tools of a family cannot work in this tool folder.
pub fn check_folder(root: &Path, family: Family) -> Result<()> {
    platform::check_tool_path(root)?;
    match family {
        Family::Avr | Family::Added => {}
        Family::Esp8266 => platform::check_path_length(root, esp8266::LONGEST_PATH)?,
        // The build steps of the core put this path into shell commands (bash on Unix, cmd on Windows).
        Family::Esp32 => {
            platform::check_path_length(root, esp32::LONGEST_PATH)?;
            if !esp32_path_ok(root, cfg!(windows)) {
                return Err(if cfg!(windows) {
                    "The ESP32 compiler cannot work in this tool folder. Set SIFLUX_TOOLS to a new folder whose path has only plain letters, digits, spaces and \\ . _ + - (for example C:\\SiFlux\\Tools), then start SiFlux again."
                } else {
                    "The ESP32 compiler cannot work in this tool folder. Set SIFLUX_TOOLS to a new folder whose path has only plain letters, digits, spaces and / . _ + -, then start SiFlux again."
                }
                .into());
            }
        }
    }
    Ok(())
}

/// Fails unless the tools of a family are there, with what to do about it.
pub(super) fn check(root: &Path, family: Family) -> Result<()> {
    check_folder(root, family)?;
    let name = family.name();
    match installed(root, family) {
        Installed::Yes => Ok(()),
        Installed::No => {
            Err(format!("The compiler for {name} boards is missing. Install it in Tools → Compiler setup.").into())
        }
        Installed::Other => Err(format!(
            "The compiler for {name} boards belongs to another version of SiFlux. Remove it in Tools → Compiler setup, then install it again."
        )
        .into()),
    }
}

/// Whether a file is still the one from its archive.
pub(super) fn intact(path: &Path, expected: &str) -> bool {
    original(path, expected).is_some()
}

fn original(path: &Path, expected: &str) -> Option<Vec<u8>> {
    check_unlinked(path).ok()?;
    read(path, 32 * 1024 * 1024).ok().filter(|bytes| sha(bytes) == expected)
}

/// Fails unless these files of an Arduino core are still the ones from its archive, and nothing changes
/// its recipes.
pub(super) fn check_core(family: Family, core: &Path, files: &[(&str, &str)]) -> Result<()> {
    let name = family.name();
    for file in ["platform.local.txt", "boards.local.txt"] {
        match core.join(file).symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
            Ok(_) => return Err(format!("The {name} compiler is changed: {file} overrides its recipes. Remove the compiler in Tools → Compiler setup, then install it again.").into()),
        }
    }
    files.iter().try_for_each(|(file, expected)| check_file(family, &core.join(file), expected))
}

pub(super) fn check_file(family: Family, path: &Path, expected: &str) -> Result<()> {
    read_file(family, path, expected).map(drop)
}

/// The content of a file, if it is still the one from its archive.
pub(crate) fn read_file(family: Family, path: &Path, expected: &str) -> Result<Vec<u8>> {
    if let Some(bytes) = original(path, expected) {
        return Ok(bytes);
    }
    let (family, name) = (family.name(), path.file_name().unwrap_or_default().to_string_lossy());
    Err(format!("The {family} compiler is damaged: {name} is missing or not the original. Remove it in Tools → Compiler setup, then install it again.").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_archives_count_as_installed() {
        // macOS keeps its temporary folder behind a link, which tool folders refuse.
        let base = Dir::open(&env::temp_dir()).unwrap().location().unwrap();
        let root = base.join(new_id("packages").unwrap());
        create_dir(&root).unwrap();
        let state = || installed(&root, Family::Esp32);
        assert_eq!((state(), installed(&root, Family::Avr)), (Installed::No, Installed::Yes));
        create_dir(&root.join("esp32")).unwrap();
        assert_eq!(state(), Installed::Other, "without a note");
        let path = root.join("esp32").join(NOTE);
        for (text, expected) in [
            ("[]\n".to_owned(), Installed::Other),
            (note(Family::Esp32).replace("3.3.12", "3.3.11"), Installed::Other),
            (note(Family::Esp32).repeat(9), Installed::Other),
            (note(Family::Esp32).to_owned(), Installed::Yes),
        ] {
            fs::write(&path, text).unwrap();
            assert_eq!(state(), expected);
        }
        #[cfg(unix)]
        {
            let fails = || check(&root, Family::Esp32).unwrap_err().to_string();
            assert!(check(&root, Family::Esp32).is_ok());
            fs::rename(&path, root.join("real")).unwrap();
            std::os::unix::fs::symlink(root.join("real"), &path).unwrap();
            assert_eq!(state(), Installed::Other, "a link");
            assert!(fails().contains("Remove it in Tools"));
            fs::remove_dir_all(root.join("esp32")).unwrap();
            assert!(fails().contains("Install it in Tools"));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_changed_core_is_refused() {
        let root = Dir::open(&env::temp_dir()).unwrap().location().unwrap().join(new_id("core µ ü").unwrap());
        create_dir(&root).unwrap();
        fs::write(root.join("boards.txt"), "a").unwrap();
        let check = |expected: &str| {
            let checked = check_core(Family::Esp8266, &root, &[("boards.txt", expected)]);
            checked.map_err(|e| e.to_string()).err().unwrap_or_default()
        };
        let good = sha(b"a");
        assert_eq!(check(&good), "");
        assert!(check(&sha(b"b")).contains("ESP8266 compiler is damaged: boards.txt"));
        fs::write(root.join("platform.local.txt"), "").unwrap();
        assert!(check(&good).contains("ESP8266 compiler is changed: platform.local.txt"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn esp32_paths_allow_spaces_and_reject_shell_characters() {
        for ok in ["/Users/me/Library/Application Support/SiFlux/Uno", "/opt/esp-32+1.0_a"] {
            assert!(esp32_path_ok(Path::new(ok), false), "{ok}");
        }
        for bad in ["", "/tool'root", "/tool\"root", "/tool$(echo)", "/tool&x", "/tool;x", "/tmp/µ", r"C:\Uno"] {
            assert!(!esp32_path_ok(Path::new(bad), false), "{bad}");
        }
        for ok in [r"C:\Users\Alice Smith\AppData\Local\SiFlux\Uno", "D:/SiFlux/Tools-1.0_a+b"] {
            assert!(esp32_path_ok(Path::new(ok), true), "{ok}");
        }
        for bad in [
            "",
            r"C:",
            r"C:foo",
            r"\\server\share\Tools",
            "//server/share/Tools",
            r"\\?\C:\Tools",
            r"C:\tool&root",
            r"C:\tool%VAR%",
            r"C:\tool(1)",
            r"C:\tool'root",
            r#"C:\tool"root"#,
            r"C:\tool$x",
            r"C:\tool;x",
            r"C:\tool^x",
            r"C:\tool!x",
            r"C:\tool:bad",
            r"C:\tmp\µ",
        ] {
            assert!(!esp32_path_ok(Path::new(bad), true), "{bad}");
        }
    }
}
