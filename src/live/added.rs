//! Builds for boards that the user added, with the tools that came with them. The user gets the files that come
//! out. SiFlux can also upload the program of an AVR board whose bootloader it knows.
use super::*;
use crate::boards::added;

/// One file that a build made for a board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramFile {
    /// What follows the name of the sketch, such as `uf2` or `with_bootloader.hex`.
    pub kind: String,
    pub bytes: Vec<u8>,
}

/// The kinds of files that people put on boards, those that suit most people first.
const KINDS: [&str; 6] = ["uf2", "merged.bin", "hex", "bin", "dfu", "zip"];
const MAX_FILE: u64 = 64 << 20;
const MAX_FILES: usize = 16;

pub(super) fn preflight(root: &Path, board: Board) -> Result<()> {
    platform::check_tool_path(root)?;
    board.platform().ok_or_else(|| added::absent(board))?.check(root)
}

/// What a build left for a board, the best file first.
fn collect(build: &Path) -> Result<Vec<ProgramFile>> {
    let mut found = vec![];
    for item in fs::read_dir(build)? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else { continue };
        let Some(kind) = name.strip_prefix("blink.ino.") else { continue };
        let known = KINDS.iter().position(|known| kind == *known);
        let place = known.or_else(|| {
            let known = |known: &&str| kind.strip_suffix(*known).is_some_and(|start| start.ends_with('.'));
            KINDS.iter().position(known).map(|place| KINDS.len() + place)
        });
        if let Some(place) = place.filter(|_| added::is_name(kind)) {
            found.push((place, kind.to_owned(), item.path()));
        }
    }
    found.sort();
    let mut files = vec![];
    for (_, kind, path) in found.into_iter().take(MAX_FILES) {
        check_unlinked(&path)?;
        let bytes =
            read(&path, MAX_FILE).map_err(|e| format!("Cannot read the .{kind} file of the build. {e}"))?;
        if !bytes.is_empty() {
            files.push(ProgramFile { kind, bytes });
        }
    }
    Ok(files)
}

/// The program for the bootloader of an AVR board.
#[cfg(target_os = "linux")]
fn application(
    spec: &firmware::UploadSpec,
    board: Board,
    files: &[ProgramFile],
) -> Result<(Value, crate::desktop::ports::upload::Firmware)> {
    let hex = files.iter().find(|file| file.kind == "hex").ok_or("The build made no .hex file")?.bytes.clone();
    let flash = firmware::image(spec, &hex)?;
    let manifest = firmware::prepare(board, &hex, &flash)?;
    Ok((manifest, crate::desktop::ports::upload::Firmware::avr(board, hex, flash)))
}

pub(super) fn build(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    sketch: &crate::desktop::Sketch,
    run: &str,
    hashes: Value,
) -> Result<Value> {
    // Some cores are big, and only the first build makes them.
    let deadline = Instant::now() + Duration::from_secs(900);
    control.check(deadline)?;
    let board = sketch.board;
    let platform = board.platform().ok_or_else(|| added::absent(board))?;
    preflight(root, board)?;
    let source = sketch.source.as_bytes();
    let compiled =
        run_compiler(control, root, dir, source, &sketch.tabs, &sketch.libraries, board, &[], deadline)?;
    let Compiled { logs, ms, build, core_reused } = compiled;
    let files = collect(&build)?;
    let Some(best) = files.first() else {
        return Err("The build made no file that a board could take. Tell the makers of its board files.".into());
    };
    let artifact = format!("blink.ino.{}", best.kind);
    fs::write(dir.join(&artifact), &best.bytes)?;
    let described: Vec<_> = files
        .iter()
        .map(|file| json!({"name":format!("blink.ino.{}", file.kind),"bytes":file.bytes.len(),"sha256":sha(&file.bytes)}))
        .collect();
    let core = format!("{}:{}@{}", platform.packager, platform.architecture, platform.version);
    let mut result = json!({"schema":1,"run":run,"board":board.fqbn(),"source_sha256":hashes,
        "cli_sha256":CLI_SHA256,"core":core,"build_args":board.args(&[]),
        "compile_ms":ms,"core_reused":core_reused,"compile_logs":logs,"files":described,"artifact":artifact,
        "simulation_requested":false});
    if control.diagnostics.is_some() {
        let (data, work) = (data_root(root, board), dir.join("work"));
        result["compiler_output"] = json!(process::redact_compiler_output(&logs, &data, &work));
    }
    #[cfg(target_os = "linux")]
    let firmware = firmware::upload_spec(board).and_then(|spec| match application(&spec, board, &files) {
        Ok((manifest, firmware)) => {
            result["firmware"] = manifest;
            Some(firmware)
        }
        Err(error) => {
            result["firmware_error"] = json!(error.to_string());
            None
        }
    });
    write_json(dir, "build.json", &result)?;
    fs::remove_dir_all(dir.join("work"))?;
    control.check(deadline)?;
    #[cfg(target_os = "linux")]
    if let Some(firmware) = firmware {
        hand_over(control, firmware)?;
    }
    *control.program.lock().map_err(|_| "The program of this build is unavailable")? = files;
    fs::remove_file(dir.join("incomplete"))?;
    Ok(result)
}

#[cfg(test)]
mod tests;
