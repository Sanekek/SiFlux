//! Project library snapshots: validation and build staging.
//!
//! A library travels inside the frozen build snapshot as UTF-8 text, so the
//! approved bytes are the compiled bytes. Size is never refused: unusually
//! large libraries ask the user once on import. The include scan reports
//! obvious reads outside the library and toolchain as warnings for the user to
//! review before trusting a build. It is not file system confinement.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

/// Import asks before keeping a single file larger than this.
pub const LARGE_FILE: usize = 4 * 1024 * 1024;
/// Import asks before keeping a library with more text than this.
pub const LARGE_LIBRARY: usize = 64 * 1024 * 1024;
/// Import asks before keeping more files than this.
pub const MANY_FILES: usize = 10_000;

/// One library as staged for a build: a directory ID and its files by relative path.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub dir: String,
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Compiled or included by the build.
    Source,
    /// library.properties, keywords.txt, license and readme files at the root.
    Metadata,
    /// Example sketches under examples/, kept but never compiled.
    Example,
}

const SOURCE: &[&str] = &["h", "hh", "hpp", "hxx", "inc", "ipp", "tpp", "c", "cc", "cpp", "cxx", "s"];
const EXAMPLE: &[&str] = &["ino", "pde", "h", "hpp", "c", "cpp"];
const NOTICES: &[&str] = &["license", "licence", "copying", "readme", "notice", "changelog", "authors"];
const NOTICE_EXT: &[&str] = &["", "md", "txt", "rst", "adoc"];
/// Extensions that mark a precompiled library. Import refuses them anywhere.
pub const BINARY: &[&str] = &["a", "so", "o", "obj", "lib", "dll", "dylib"];

fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default()
}

/// Which files a project library keeps. Anything else is left out on import.
pub fn kind(path: &str) -> Option<Kind> {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let ext = extension(name);
    if parent == "examples" || parent.starts_with("examples/") {
        return EXAMPLE.contains(&ext.as_str()).then_some(Kind::Example);
    }
    if parent.is_empty() {
        let lower = name.to_ascii_lowercase();
        if lower == "library.properties" || lower == "keywords.txt" {
            return Some(Kind::Metadata);
        }
        let stem = lower.split_once('.').map_or(lower.as_str(), |(stem, _)| stem);
        if NOTICES.contains(&stem) && NOTICE_EXT.contains(&ext.as_str()) {
            return Some(Kind::Metadata);
        }
    }
    SOURCE.contains(&ext.as_str()).then_some(Kind::Source)
}

/// Any name the supported file systems can store: no separators, controls or
/// Windows-reserved characters, no leading dot and no trailing dot or space.
fn valid_component(c: &str) -> bool {
    !c.is_empty()
        && !c.starts_with(['.', ' '])
        && !c.ends_with(['.', ' '])
        && !c.chars().any(|ch| ch.is_control() || matches!(ch, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

/// Directory IDs name the staged folder and the project copy. SiFlux derives them with [`dir_for`].
pub fn valid_dir(dir: &str) -> bool {
    dir.len() <= 64
        && dir.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && !dir.ends_with('.')
        && dir.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// A directory ID derived from a library name, such as `Adafruit_GFX_Library`.
pub fn dir_for(name: &str) -> String {
    let mut dir: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '.') { c } else { '_' })
        .take(64)
        .collect();
    dir = dir.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()).trim_end_matches('.').into();
    if dir.is_empty() { "Library".into() } else { dir }
}

pub fn check_path(path: &str) -> Result<()> {
    if !path.split('/').all(valid_component) {
        return Err(format!(
            "Unsupported library path “{}”. Names cannot start with a dot, end with a dot or space, or contain \\ : * ? \" < > |",
            path.escape_default()
        )
        .into());
    }
    Ok(())
}

/// Minimal library.properties reader: `key=value` lines, `#` comments.
pub fn properties(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// SHA-256 over the sorted paths, lengths and file digests.
pub fn tree_sha(files: &BTreeMap<String, String>) -> String {
    let mut manifest = String::from("siflux-library-tree-v1\n");
    for (path, text) in files {
        manifest.push_str(&format!("{} {} {path}\n", crate::live::sha(text.as_bytes()), text.len()));
    }
    crate::live::sha(manifest.as_bytes())
}

/// Validate one library's structure. Errors name the library and file. Size is never refused.
pub fn check(dir: &str, files: &BTreeMap<String, String>) -> Result<()> {
    if !valid_dir(dir) {
        return Err(format!("Invalid library folder name “{}”", dir.escape_default()).into());
    }
    let fail = |path: &str, why: &str| -> Box<dyn std::error::Error> { format!("{dir}/{path}: {why}").into() };
    let mut seen = BTreeSet::new();
    let mut sources = 0usize;
    for (path, text) in files {
        check_path(path).map_err(|e| fail(path, &e.to_string()))?;
        let Some(kind) = kind(path) else {
            return Err(fail(path, "this file type is not kept in project libraries"));
        };
        if !seen.insert(path.to_lowercase()) {
            return Err(fail(path, "another file differs only by letter case"));
        }
        if text.contains('\0') {
            return Err(fail(path, "text files cannot contain NUL"));
        }
        sources += usize::from(kind == Kind::Source);
    }
    // A file may not share its path with a folder.
    for path in &seen {
        if seen.range(format!("{path}/")..).next().is_some_and(|next| next.starts_with(&format!("{path}/"))) {
            return Err(fail(path, "a file and a folder share this name"));
        }
    }
    if sources == 0 {
        return Err(format!("{dir}: the library has no .h, .c or .cpp files").into());
    }
    if let Some(text) = files.get("library.properties") {
        let props = properties(text);
        if props.get("precompiled").is_some_and(|v| v == "true" || v == "full") {
            return Err(format!("{dir}: precompiled libraries are not supported yet").into());
        }
        if props.get("ldflags").is_some_and(|v| !v.is_empty()) {
            return Err(format!("{dir}: library.properties ldflags are not supported yet").into());
        }
    }
    Ok(())
}

/// Validate every library of one build snapshot.
pub fn check_all(libraries: &[Source]) -> Result<()> {
    let mut dirs = BTreeSet::new();
    for library in libraries {
        if !dirs.insert(library.dir.to_ascii_lowercase()) {
            return Err(format!("{}: library added twice", library.dir).into());
        }
        check(&library.dir, &library.files)?;
    }
    Ok(())
}

/// Include and assembler directives that may read files outside the library and toolchain.
/// The user reviews these before trusting a build. Each entry names the file.
pub fn warnings(files: &BTreeMap<String, String>) -> Vec<String> {
    files
        .iter()
        .filter(|(path, _)| kind(path) == Some(Kind::Source))
        .filter_map(|(path, text)| scan(files, path, text).err().map(|why| format!("{path}: {why}")))
        .collect()
}

/// Write libraries under `work/libraries` and return the arduino-cli arguments.
pub(crate) fn stage(work: &Path, libraries: &[Source]) -> Result<Vec<String>> {
    let mut args = Vec::new();
    if libraries.is_empty() {
        return Ok(args);
    }
    let root = work.join("libraries");
    fs::create_dir(&root)?;
    for library in libraries {
        let base = root.join(&library.dir);
        fs::create_dir(&base)?;
        for (path, text) in &library.files {
            if kind(path) == Some(Kind::Example) {
                continue;
            }
            let target = base.join(path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, text)?;
        }
        args.push("--library".into());
        args.push(format!("libraries/{}", library.dir));
    }
    Ok(args)
}

/// Remove comments and line splices. Directives stay at line starts; literals end at a newline.
fn strip(text: &str) -> String {
    let text = text.replace("\\\r\n", "").replace("\\\n", "");
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    // The identifier ending at byte `end`, for literal prefixes such as u8 and R.
    let word = |end: usize| {
        let start = (0..end).rev().take_while(|&j| ident(b[j])).last().unwrap_or(end);
        &text[start..end]
    };
    while i < b.len() {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                if b[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 2;
            out.push(' ');
        } else if c == b'"' && matches!(word(i), "R" | "u8R" | "uR" | "UR" | "LR") {
            // Raw string: R"delim( ... )delim"
            let open = text[i + 1..].find('(').map(|n| i + 1 + n);
            let close = open.and_then(|o| {
                let end = format!("){}\"", &text[i + 1..o]);
                text[o..].find(&end).map(|n| o + n + end.len())
            });
            match close {
                Some(end) => {
                    out.push_str("\"\"");
                    out.extend(text[i..end].chars().filter(|&c| c == '\n'));
                    i = end;
                }
                None => {
                    out.push('"');
                    i += 1;
                }
            }
        } else if c == b'"'
            || (c == b'\'' && (i == 0 || !ident(b[i - 1]) || matches!(word(i), "u8" | "u" | "U" | "L")))
        {
            // Keep the literal: include operands are string literals too.
            let start = i;
            i += 1;
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = i.min(b.len());
            if i < b.len() && b[i] == c {
                i += 1;
            }
            out.push_str(&text[start..i]);
        } else {
            let n = text[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[i..i + n]);
            i += n;
        }
    }
    out
}

/// Resolve `target` from the folder of `from` inside the library root.
fn resolve(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

fn check_target(
    files: &BTreeMap<String, String>,
    from: &str,
    target: &str,
    quoted: bool,
) -> std::result::Result<(), String> {
    if target.is_empty()
        || target.starts_with('/')
        || target.contains(['\\', ':', '\0'])
        || target.starts_with('~')
    {
        return Err(format!("includes the absolute path “{}”", target.escape_default()));
    }
    if target.split('/').any(|p| p == "..") {
        let inside = quoted.then(|| resolve(from, target)).flatten();
        if !inside.is_some_and(|p| files.contains_key(&p)) {
            return Err(format!("includes “{}”, which leaves the library", target.escape_default()));
        }
    }
    Ok(())
}

/// Delimited operand of #include or __has_include, or None for a computed name.
fn operand(rest: &str) -> Option<(&str, bool)> {
    let rest = rest.trim_start();
    let (close, quoted) = match rest.as_bytes().first()? {
        b'"' => ('"', true),
        b'<' => ('>', false),
        _ => return None,
    };
    let end = rest[1..].find(close)?;
    Some((&rest[1..1 + end], quoted))
}

fn scan(files: &BTreeMap<String, String>, path: &str, text: &str) -> std::result::Result<(), String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains(".incbin") {
        return Err("assembler .incbin can embed any file".into());
    }
    for (at, _) in lower.match_indices(".include") {
        let rest = text[at + 8..].trim_start_matches([' ', '\t']);
        let rest = rest.strip_prefix('\\').unwrap_or(rest);
        if let Some(rest) = rest.strip_prefix('"') {
            let end = rest.find(['"', '\\', '\n']).unwrap_or(rest.len());
            check_target(files, path, &rest[..end], true)?;
        }
    }
    let code = strip(text);
    for (at, _) in code.match_indices("__has_include").chain(code.match_indices("__has_embed")) {
        let rest = code[at..].trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_').trim_start();
        let Some(inner) = rest.strip_prefix('(') else {
            // `#ifdef __has_include` and `defined(__has_include)` ask about the compiler, not a file.
            let before = code[..at].rsplit('\n').next().unwrap_or_default().trim_end();
            let before = before.strip_suffix('(').unwrap_or(before).trim_end();
            let word = before.rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_').next();
            if matches!(word, Some("defined" | "ifdef" | "ifndef")) {
                continue;
            }
            return Err("unexpected __has_include form".into());
        };
        match operand(inner) {
            Some((target, quoted)) => check_target(files, path, target, quoted)?,
            None => return Err("computed __has_include names cannot be checked".into()),
        }
    }
    for line in code.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix('#').or_else(|| line.strip_prefix("%:")) else { continue };
        let rest = rest.trim_start();
        let name_len = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
        if !matches!(&rest[..name_len], "include" | "include_next" | "import" | "embed") {
            continue;
        }
        match operand(&rest[name_len..]) {
            Some((target, quoted)) => check_target(files, path, target, quoted)?,
            None => {
                return Err(format!("computed “#{}” names cannot be checked", &rest[..name_len]));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        files.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
    }

    #[test]
    fn kinds_and_paths() {
        assert_eq!(kind("src/Servo.h"), Some(Kind::Source));
        assert_eq!(kind("src/avr/ServoTimers.S"), Some(Kind::Source));
        assert_eq!(kind("library.properties"), Some(Kind::Metadata));
        assert_eq!(kind("LICENSE"), Some(Kind::Metadata));
        assert_eq!(kind("README.md"), Some(Kind::Metadata));
        assert_eq!(kind("docs/README.md"), None);
        assert_eq!(kind("examples/Sweep/Sweep.ino"), Some(Kind::Example));
        assert_eq!(kind("src/Servo.ino"), None);
        assert_eq!(kind("src/libfoo.a"), None);
        assert_eq!(kind("images/logo.png"), None);
        for bad in ["../x.h", "/x.h", "a//b.h", ".hidden/x.h", "a\\b.h", "src/x.h ", "a:b.h", "x\u{7}.h"] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        for good in ["src/utility/twi.c", "src/Adafruit GFX/x.h", "src/é (copy).h", "-x.h", "src/日本.h"] {
            check_path(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        check_path(&["a"; 40].join("/")).unwrap();
        assert_eq!(dir_for("Adafruit GFX Library"), "Adafruit_GFX_Library");
        assert_eq!(dir_for("__"), "Library");
        assert!(valid_dir("Servo") && !valid_dir("../x") && !valid_dir("") && !valid_dir("a/b"));
    }

    #[test]
    fn validates_layout_and_limits() {
        let ok = lib(&[("library.properties", "name=Servo\nversion=1.2.2\n"), ("src/Servo.h", "#pragma once\n")]);
        check("Servo", &ok).unwrap();
        assert!(check("../Servo", &ok).is_err());
        assert!(check("Servo", &lib(&[("library.properties", "name=x\n")])).is_err(), "no sources");
        assert!(check("Servo", &lib(&[("src/a.h", ""), ("src/A.h", "")])).is_err(), "case clash");
        assert!(check("Servo", &lib(&[("src/a.h", ""), ("src/a.h/b.h", "")])).is_err(), "file and folder");
        assert!(check("Servo", &lib(&[("src/a.h", "\0")])).is_err());
        assert!(check("Servo", &lib(&[("src/a.png", "")])).is_err());
        let big = "x".repeat(LARGE_FILE + 1);
        check("Servo", &lib(&[("src/a.h", &big)])).expect("size is never refused");
        assert!(check("Servo", &lib(&[("src/é.h", ""), ("src/É.h", "")])).is_err(), "Unicode case clash");
        let pre = lib(&[("library.properties", "precompiled=true\n"), ("src/a.h", "")]);
        assert!(check("Servo", &pre).unwrap_err().to_string().contains("precompiled"));
        let flags = lib(&[("library.properties", "ldflags=-lfoo\n"), ("src/a.h", "")]);
        assert!(check("Servo", &flags).is_err());
        let two = [Source { dir: "Servo".into(), files: ok.clone() }, Source { dir: "servo".into(), files: ok }];
        assert!(check_all(&two).is_err());
    }

    #[test]
    fn include_guard() {
        let run = |text: &str| {
            let files = lib(&[("src/a.cpp", text), ("src/util/b.h", ""), ("c.h", "")]);
            check("L", &files).expect("warnings never refuse a library");
            match warnings(&files).as_slice() {
                [] => Ok(()),
                found => Err(found.join("; ")),
            }
        };
        for good in [
            "#include <Arduino.h>\n",
            "#include \"util/b.h\"\n",
            "  #  include_next <stdint.h>\n",
            "#include \"../c.h\"\n",
            "// #include \"/etc/passwd\"\n",
            "/* #include </etc/passwd>\n */\n",
            "const char* s = \"#include </etc/passwd>\";\n",
            "auto r = R\"x(\n#include </etc/passwd>\n)x\";\n",
            "int n = 1'000'000;\n#include <Wire.h>\n",
            "#if __has_include(<Wire.h>)\n#endif\n",
            "#ifdef __has_include\n#endif\n",
            "#  ifndef __has_include\n#endif\n",
            "#if defined __has_include && __has_include(<Wire.h>)\n#endif\n",
            "#if defined( __has_include )\n#endif\n",
        ] {
            run(good).unwrap_or_else(|e| panic!("{good:?}: {e}"));
        }
        for bad in [
            "#include \"/etc/passwd\"\n",
            "#include </home/user/.ssh/id_rsa>\n",
            "#include \"../../../../etc/passwd\"\n",
            "#include \"../missing.h\"\n",
            "#include <../c.h>\n",
            "#include \\\n\"/etc/passwd\"\n",
            "#/**/include \"/etc/passwd\"\n",
            "%:include \"/etc/passwd\"\n",
            "#define P \"/etc/passwd\"\n#include P\n",
            "#embed \"/etc/passwd\"\n",
            "#include \"C:\\\\x.h\"\n",
            "#include \"~/x.h\"\n",
            "#if __has_include(\"/etc/shadow\")\n#endif\n",
            "#if defined(__has_include) && __has_include(\"/etc/shadow\")\n#endif\n",
            "#define probe __has_include\n",
            "#define undefined __has_include\n",
            "asm(\".incbin \\\"/etc/passwd\\\"\");\n",
            "asm(\".include \\\"/etc/passwd\\\"\");\n",
            "char c = 'x'; /* unterminated literal cannot hide the next line\n*/\n#include \"/x\"\n",
            "char c = '\n#include \"/etc/passwd\"\n",
        ] {
            assert!(run(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn tree_hash_is_stable_and_content_sensitive() {
        let a = lib(&[("src/a.h", "1"), ("src/b.h", "2")]);
        let mut b = a.clone();
        assert_eq!(tree_sha(&a), tree_sha(&b));
        b.insert("src/b.h".into(), "3".into());
        assert_ne!(tree_sha(&a), tree_sha(&b));
        let moved = lib(&[("src/a.h", "1"), ("src/c.h", "2")]);
        assert_ne!(tree_sha(&a), tree_sha(&moved));
    }

    #[test]
    fn stage_writes_sources_and_arguments() {
        let dir = std::env::temp_dir().join(format!("siflux-lib-stage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let files = lib(&[
            ("library.properties", "name=Servo\n"),
            ("src/avr/Servo.cpp", "int x;\n"),
            ("examples/Sweep/Sweep.ino", "void setup(){}\n"),
        ]);
        let args = stage(&dir, &[Source { dir: "Servo".into(), files }]).unwrap();
        assert_eq!(args, ["--library", "libraries/Servo"]);
        assert_eq!(fs::read_to_string(dir.join("libraries/Servo/src/avr/Servo.cpp")).unwrap(), "int x;\n");
        assert!(dir.join("libraries/Servo/library.properties").is_file());
        assert!(!dir.join("libraries/Servo/examples").exists());
        assert!(stage(&dir, &[]).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
