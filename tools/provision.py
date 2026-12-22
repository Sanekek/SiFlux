"""Offline Uno setup from pinned Arduino and simavr archives.

Each simulator worker is built from tools/<name>.c into <name>-<source SHA-256>/, so an update
adds new folders next to the old ones. The desktop passes --desktop-install or --desktop-update.
"""
import hashlib
import io
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
WINDOWS = sys.platform == "win32"
LINUX = sys.platform == "linux"
EXE = ".exe" if WINDOWS else ""
CC = "gcc" if WINDOWS else "cc"
SIMAVR_SHA = "e7b3d5f0946e84fbe76a37519d0f146d162bbf88641ee91883b3970b02c77093"
SIMAVR_BYTES = 3_322_387
CLI_SHA = "5897b56f5eac106e60c902d6444f2923e918885aaeb119fc4b44ff9db5003ba8"
WORKERS = ("observe", "button", "interactive") if LINUX else ("observe",)

SOURCES = ["disabled.c", "cores/sim_megax8.c", "sim/avr_usb.c"]
SOURCES += [f"cores/sim_mega{n}.c" for n in ("328", "168", "1280", "2560", "32u4")]
SOURCES += [f"sim/sim_{n}.c" for n in "avr cmds core cycle_timers interrupts io irq".split()]
SOURCES += [f"sim/avr_{n}.c" for n in "acomp adc eeprom extint flash ioport spi timer twi uart watchdog".split()]


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify(path, expected):
    if digest(path) != expected:
        raise SystemExit(f"Unexpected SHA-256 for {path.name}")


def folder_name(name):
    return f"{name}-{digest(TOOLS / f'{name}.c')}"


class Simavr:
    """An unpacked simavr tree with SiFlux's registry. Compilers run without network access."""

    def __init__(self, scratch, archive):
        data = archive.read_bytes() if archive.stat().st_size == SIMAVR_BYTES else b""
        if hashlib.sha256(data).hexdigest() != SIMAVR_SHA:
            raise SystemExit("Expected the pinned simavr v1.7 source archive")
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as source:
            source.extractall(scratch, filter="data")
        self.path = Path(scratch) / "simavr-1.7/simavr"
        shutil.copyfile(TOOLS / "disabled.c", self.path / "disabled.c")
        # simavr's own build generates this registry. Every model source stays unmodified.
        (self.path / "sim_core_config.h").write_text(
            '#define CONFIG_MEGA328 1\n#define CONFIG_SIMAVR_VERSION "v1.7"\n')
        (self.path / "sim_core_decl.h").write_text(
            '#include "sim_core_config.h"\nextern avr_kind_t mega328, mega168, mega1280, mega2560, mega32u4;\n'
            'avr_kind_t *avr_kind[] = { &mega328, &mega168, &mega1280, &mega2560, &mega32u4, NULL };\n')
        self.env = {"PATH": "/usr/bin:/bin", "HOME": str(scratch), "TMPDIR": str(scratch)}
        if WINDOWS:
            self.env.update(PATH=os.environ["PATH"], SystemRoot=os.environ["SystemRoot"],
                            TEMP=str(scratch), TMP=str(scratch))

    def run(self, *args):
        prefix = ["/usr/bin/unshare", "-Urnpf", "--kill-child=KILL"] if LINUX else []
        return subprocess.run([*prefix, *args], cwd=self.path, env=self.env, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120, check=True).stdout

    def compile(self, source, output):
        """Compile one worker source from tools/ or tests/ against the models."""
        shutil.copyfile(source, self.path / source.name)
        flags = ["-std=gnu11", "-O2"]
        if WINDOWS:
            flags += ["-static", "-D__USE_MINGW_ANSI_STDIO=1"]
        self.run(CC, *flags, "-Isim", "-I.", "-Icores", source.name, *SOURCES, "-lm", "-o", output)
        return self.path / output


def build_workers(root, archive, names=WORKERS):
    """Build workers into a new private folder `root` and return the compiler version."""
    root.mkdir(mode=0o700, parents=True)
    with tempfile.TemporaryDirectory(dir=root) as scratch:
        simavr = Simavr(scratch, archive)
        try:
            compiler = simavr.run(CC, "--version").splitlines()[0]
            for name in names:
                folder = root / folder_name(name)
                folder.mkdir(mode=0o700)
                worker = folder / (name + EXE)
                simavr.compile(TOOLS / f"{name}.c", name + EXE).rename(worker)
                (folder / "sha256").write_text(digest(worker))
                (folder / "compiler").write_bytes(compiler)
            if not LINUX:
                shutil.copyfile(TOOLS / "guard.c", simavr.path / "guard.c")
                simavr.run(CC, "-std=gnu11", "-O2", *(["-static", "-municode"] if WINDOWS else []),
                           "guard.c", "-o", "guard" + EXE)
                (simavr.path / ("guard" + EXE)).rename(root / ("guard" + EXE))
        except subprocess.CalledProcessError as error:
            raise SystemExit(error.stdout[-8192:].decode(errors="replace")) from error
    return compiler.decode()


def install(root, cli, simavr, staging, archives, cli_sha):
    """Create a complete tool folder. `ready` is written last."""
    build_workers(root, simavr)
    private_cli = root / ("arduino-cli" + EXE)
    shutil.copyfile(cli, private_cli)
    verify(private_cli, cli_sha)
    private_cli.chmod(0o700)
    if not LINUX:
        info = subprocess.run([private_cli, "version", "--format", "json"],
                              capture_output=True, check=True, timeout=10)
        version = json.loads(info.stdout)
        if version["VersionString"] != "1.6.0" or not version["Commit"].startswith("50a0e80da"):
            raise SystemExit("Expected Arduino CLI 1.6.0 50a0e80da")
    packages = root / "data/packages"
    for target, name, sha in archives:
        archive = root / name
        shutil.copyfile(staging / name, archive)
        verify(archive, sha)
        scratch = root / "extract"
        if archive.suffix == ".zip":
            with zipfile.ZipFile(archive) as source:
                source.extractall(scratch)
        else:
            with tarfile.open(archive) as source:
                source.extractall(scratch, filter="data")
        entries = list(scratch.iterdir())
        folder = entries[0] if len(entries) == 1 and entries[0].is_dir() else scratch
        if sys.platform == "darwin" and target.endswith("/5.8-arduino11"):
            (folder / "ctags").chmod(0o700)
        (packages / target).parent.mkdir(parents=True, exist_ok=True)
        folder.rename(packages / target)
        if scratch.exists():
            scratch.rmdir()
        archive.unlink()

    # No installable packages, third-party indexes, user libraries or uploader.
    (root / "data/package_index.json").write_text('{"packages":[]}')
    (root / "data/library_index.json").write_text('{"libraries":[]}')
    ready = {"simavr_archive": SIMAVR_SHA, "arduino_cli": cli_sha}
    if not LINUX:
        ready |= {"guard_source": digest(TOOLS / "guard.c"), "guard_binary": digest(root / ("guard" + EXE))}
    (root / "ready").write_text(json.dumps(ready))


def main():
    os.umask(0o077)
    host = (sys.platform, platform.machine().lower())
    if host not in {("linux", "x86_64"), ("darwin", "arm64"), ("win32", "amd64")}:
        raise SystemExit(f"Unsupported host {host}")
    if not LINUX and os.environ.get("SIFLUX_DISCONNECTED") != "1":
        raise SystemExit("Disconnect this host from the network first, then set SIFLUX_DISCONNECTED=1")
    if not LINUX and "SIFLUX_TOOLS" not in os.environ:
        raise SystemExit("Set SIFLUX_TOOLS to a new private folder")
    mode = sys.argv[1:]
    if mode and not (LINUX and mode in (["--desktop-install"], ["--desktop-update"])):
        raise SystemExit("Usage: python3 tools/provision.py")
    default = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share") / "SiFlux/Uno"
    root = Path(os.environ.get("SIFLUX_TOOLS", default))
    if not root.is_absolute() or root.resolve() != root:
        raise SystemExit("Use an absolute SIFLUX_TOOLS path without symlinks")
    update = mode == ["--desktop-update"]
    if not update and root.exists():
        raise SystemExit(f"Tools directory already exists at {root}. Choose a fresh SIFLUX_TOOLS.")
    simavr = Path(os.environ.get("SIMAVR_ARCHIVE", "/tmp/simavr-1.7.tar.gz"))
    staging = Path(os.environ.get("ARDUINO_ARCHIVES", Path.home() / ".arduino15/staging/packages"))
    cli = Path(os.environ.get("ARDUINO_CLI", "/opt/arduino-ide/resources/app/lib/backend/resources/arduino-cli"))
    pins = json.loads((TOOLS / "archives.json").read_bytes())
    archives = pins["common"] + pins[sys.platform]
    cli_sha = CLI_SHA if LINUX else os.environ["ARDUINO_CLI_SHA256"]

    def complete(folder, *sources):
        install(folder, *sources, archives, cli_sha)

    if not mode:
        complete(root, cli, simavr, staging)
        return
    # The desktop runs this file from a private copy, which is not on the isolated import path.
    sys.path.insert(0, str(TOOLS))
    import uno_setup
    if update:
        missing = [name for name in WORKERS if not os.path.lexists(root / folder_name(name))]
        uno_setup.main(root, lambda folder, source: build_workers(folder, source, missing),
                       simavr, SIMAVR_SHA, update=True)
    else:
        uno_setup.main(root, complete, cli, cli_sha, simavr, SIMAVR_SHA, staging, archives)


if __name__ == "__main__":
    main()
