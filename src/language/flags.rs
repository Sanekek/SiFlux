//! How the compiler is started for a board, for a tool that only reads code. Arduino CLI knows it.
use crate::{
    Result,
    boards::Board,
    live,
    platform::Reach,
    process::{self, Control},
};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flags {
    /// The compiler and its arguments.
    pub cpp: Vec<String>,
    pub c: Vec<String>,
    /// Folders with the headers of the libraries that come with the board.
    pub bundled: Vec<String>,
}

/// Bound on a file with arguments, and on the answer of Arduino CLI.
const MAX: u64 = 4 << 20;

/// Ask Arduino CLI about a board. `work` is an empty folder.
pub fn read(control: &Control, root: &Path, board: Board, work: &Path) -> Result<Flags> {
    live::check_host(board.family())?;
    live::preflight(root, board)?;
    let data = live::data_root(root, board);
    fs::create_dir(work.join("blink"))?;
    fs::write(work.join("blink/blink.ino"), "void setup() {}\nvoid loop() {}\n")?;
    fs::write(work.join("local.yaml"), r#"{"updater":{"enable_notification":false}}"#)?;
    let fqbn = board.fqbn();
    let args = ["compile", "--config-file", "local.yaml", "--fqbn", &fqbn, "--show-properties=expanded", "blink"];
    let deadline = Instant::now() + Duration::from_secs(60);
    let cli = live::tool(root, "arduino-cli");
    let packages = data.join("data");
    let reach = Reach::Only { read: &[&cli], write: &[&packages] };
    let logs = process::run(control, &data, work, &cli, reach, &args, deadline)?;
    let output = String::from_utf8_lossy(&logs[0].bytes);
    let flags = parse(&output, &data, work)?;
    fs::remove_dir_all(work.join("blink"))?;
    Ok(flags)
}

fn parse(output: &str, data: &Path, work: &Path) -> Result<Flags> {
    let properties: BTreeMap<_, _> = output.lines().filter_map(|line| line.split_once('=')).collect();
    let get = |name: &str| {
        properties
            .get(name)
            .copied()
            .ok_or_else(|| format!("Arduino CLI does not say what {name} is for this board"))
    };
    let folders = [get("build.core.path")?, get("build.variant.path")?].map(|folder| format!("-I{folder}"));
    let command = |recipe: &str| -> Result<Vec<String>> {
        let mut args = Vec::new();
        for arg in split(get(recipe)?, false) {
            match arg.strip_prefix('@') {
                // Files in the folder for the build only have what the sketch adds.
                Some(file) if Path::new(file).starts_with(data) => {
                    args.extend(split(std::str::from_utf8(&live::read(Path::new(file), MAX)?)?, true));
                }
                Some(_) => {}
                None if arg == "{includes}" => args.extend(folders.iter().cloned()),
                None => args.push(arg),
            }
        }
        Ok(for_reading(args, work))
    };
    let mut bundled = Vec::new();
    // A board can use the core of someone else, with its libraries.
    let mut platforms = vec![get("runtime.platform.path")?, get("build.core.platform.path")?];
    platforms.dedup();
    for libraries in platforms.into_iter().map(|platform| Path::new(platform).join("libraries")) {
        if !libraries.is_dir() {
            continue;
        }
        let mut folders = Vec::new();
        for item in fs::read_dir(libraries)? {
            let folder = item?.path();
            let source = folder.join("src");
            let folder = if source.is_dir() { source } else { folder };
            folders.extend(folder.to_str().map(|folder| format!("-I{folder}")));
        }
        folders.sort();
        bundled.extend(folders);
    }
    Ok(Flags { cpp: command("recipe.cpp.o.pattern")?, c: command("recipe.c.o.pattern")?, bundled })
}

/// Without what only matters for the machine code, and with what Clang needs to read code for GCC.
fn for_reading(args: Vec<String>, work: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" => drop(args.next()),
            "-c" | "-w" | "-MMD" | "-g" | "{source_file}" => {}
            arg if ["-flto", "-fno-fat-lto", "-Werror"].iter().any(|start| arg.starts_with(start)) => {}
            // The folder of the empty sketch.
            path if path.strip_prefix("-I").is_some_and(|path| Path::new(path).starts_with(work)) => {}
            _ => out.push(arg),
        }
    }
    out.extend(FOR_CLANG.map(Into::into));
    out
}

/// GCC takes narrow values, attributes that Clang does not know, and a section that differs between the
/// declaration and the function, as `IRAM_ATTR` makes it. Without `-nostdlibinc`, Clang falls back to headers
/// of this computer. The headers of some boards have so many errors for Clang alone that it would stop there.
const FOR_CLANG: [&str; 5] =
    ["-Wno-c++11-narrowing", "-Wno-unknown-attributes", "-Wno-section", "-nostdlibinc", "-ferror-limit=0"];

/// Split a command. Its quotes only count at the start of an argument, unlike those of a file with
/// arguments, where a backslash escapes quotes, backslashes, and unquoted spaces while keeping
/// Windows path separators intact.
fn split(text: &str, file: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while chars.next_if(|c| c.is_whitespace()).is_some() || chars.peek().is_some() {
        if chars.peek().is_none_or(|c| c.is_whitespace()) {
            continue;
        }
        let mut arg = String::new();
        let mut quote = None;
        while let Some(c) = chars.next_if(|c| quote.is_some() || !c.is_whitespace()) {
            match c {
                c if quote == Some(c) => {
                    quote = None;
                    if !file {
                        break;
                    }
                }
                '"' | '\'' if quote.is_none() && (file || arg.is_empty()) => quote = Some(c),
                '\\' if file => match chars.peek().copied() {
                    Some(next @ ('"' | '\'' | '\\')) => {
                        chars.next();
                        arg.push(next);
                    }
                    Some(next @ (' ' | '\t')) if quote.is_none() => {
                        chars.next();
                        arg.push(next);
                    }
                    _ => arg.push('\\'),
                },
                c => arg.push(c),
            }
        }
        out.push(arg);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_files_with_arguments_are_split_like_their_tools_do() {
        let command = r#""/a b/avr-g++" -c -DNAME="x"  '-DY=1' "{source_file}" -o "{object_file}""#;
        let expected = ["/a b/avr-g++", "-c", "-DNAME=\"x\"", "-DY=1", "{source_file}", "-o", "{object_file}"];
        assert_eq!(split(command, false), expected);
        assert_eq!(split("-DV=\\\"5\\\" \"-I/a b\"\n-DW='x y' ", true), ["-DV=\"5\"", "-I/a b", "-DW=x y"]);
        assert_eq!(
            split(
                r#""-IC:\Program Files\SiFlux\include" -IC:\Users\Alice\sdk -I/a\ b "-IC:\\Users\\Bob\\sdk""#,
                true
            ),
            [r"-IC:\Program Files\SiFlux\include", r"-IC:\Users\Alice\sdk", "-I/a b", r"-IC:\Users\Bob\sdk"]
        );
        for odd in ["", " ", "\"", "'a", "\\"] {
            split(odd, true);
            split(odd, false);
        }
    }

    #[test]
    fn a_recipe_becomes_a_command_for_reading() {
        let base = std::env::temp_dir().join(live::new_id("flags µ").unwrap());
        let (data, work) = (base.join("data"), base.join("work"));
        for folder in ["own/libraries/Wire/src", "own/libraries/EEPROM", "other/libraries/SPI", "flags"] {
            fs::create_dir_all(data.join(folder)).unwrap();
        }
        fs::write(data.join("flags/defines"), "-DVERSION=\\\"5\\\"").unwrap();
        let (d, w) = (data.display(), work.display());
        let recipe = |compiler: &str| {
            format!(
                "\"{d}/{compiler}\" -c -g -Os -w -flto -Werror=all -mmcu=x \"@{d}/flags/defines\" \"@{w}/cache/build_opt.h\" \"-I{w}/blink\" {{includes}} \"{{source_file}}\" -o \"{{object_file}}\""
            )
        };
        let output = format!(
            "build.core.path={d}/core\nbuild.variant.path={d}/variant\nruntime.platform.path={d}/own\nbuild.core.platform.path={d}/other\nrecipe.cpp.o.pattern={}\nrecipe.c.o.pattern={}\n",
            recipe("g++"),
            recipe("gcc")
        );
        let flags = parse(&output, &data, &work).unwrap();
        let expected = |compiler: &str| {
            let mut args =
                vec![format!("{d}/{compiler}"), "-Os".into(), "-mmcu=x".into(), "-DVERSION=\"5\"".into()];
            args.extend([format!("-I{d}/core"), format!("-I{d}/variant")]);
            args.extend(FOR_CLANG.map(String::from));
            args
        };
        assert_eq!((flags.cpp, flags.c), (expected("g++"), expected("gcc")));
        // As paths, because Windows takes both slashes.
        let bundled: Vec<_> = flags.bundled.iter().map(|arg| Path::new(arg.strip_prefix("-I").unwrap())).collect();
        assert_eq!(
            bundled,
            ["own/libraries/EEPROM", "own/libraries/Wire/src", "other/libraries/SPI"].map(|name| data.join(name))
        );
        let same = parse(&output.replace(&format!("{d}/other"), &format!("{d}/own")), &data, &work).unwrap();
        assert_eq!(same.bundled, flags.bundled[..2]);
        assert!(parse("", &data, &work).unwrap_err().to_string().contains("build.core.path"));
        fs::remove_dir_all(base).unwrap();
    }
}
