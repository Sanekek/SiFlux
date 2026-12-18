"""Offline Uno setup from pinned Arduino and simavr archives."""
import hashlib
import io
import json
import os
import platform
import sys
import zipfile
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

os.umask(0o077)
windows = sys.platform == "win32"
linux = sys.platform == "linux"
exe = ".exe" if windows else ""
host = (sys.platform, platform.machine().lower())
if host not in {("linux", "x86_64"), ("darwin", "arm64"), ("win32", "amd64")}:
    raise SystemExit(f"Unsupported qualification host {host}")
if not linux and os.environ.get("M1B_DISCONNECTED") != "1":
    raise SystemExit("Disconnect the qualification host first, then set M1B_DISCONNECTED=1")

if not linux and "M1A_HOME" not in os.environ:
    raise SystemExit("Choose a private M1A_HOME for host qualification")
default = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share") / "SiFlux/Uno"
root = Path(os.environ.get("M1A_HOME", default))
if not root.is_absolute() or root.resolve() != root:
    raise SystemExit("Use a fresh absolute M1A_HOME without symlinks")
contacts = sys.argv[1:2] == ["--test-contacts"]
if contacts and (not linux or len(sys.argv) != 3):
    raise SystemExit("Linux usage: python3 tools/provision.py --test-contacts FLASH_BIN")
observer_update = linux and sys.argv[1:] == ["--desktop-observer"]
update = observer_update or (linux and sys.argv[1:] == ["--desktop-update"])
if not contacts and not update and root.exists():
    raise SystemExit(f"Tools directory already exists at {root}. Choose a fresh M1A_HOME.")
simavr = Path(os.environ.get("SIMAVR_ARCHIVE", "/tmp/simavr-1.7.tar.gz"))
simavr_sha = "e7b3d5f0946e84fbe76a37519d0f146d162bbf88641ee91883b3970b02c77093"
staging = Path(os.environ.get("ARDUINO_ARCHIVES", Path.home() / ".arduino15/staging/packages"))
cli = Path(os.environ.get("ARDUINO_CLI", "/opt/arduino-ide/resources/app/lib/backend/resources/arduino-cli"))
pins = json.loads(Path(__file__).with_name("archives.json").read_bytes())
archives = pins["common"] + pins[sys.platform]
cli_sha = ("5897b56f5eac106e60c902d6444f2923e918885aaeb119fc4b44ff9db5003ba8"
           if linux else os.environ["ARDUINO_CLI_SHA256"])
cc = "gcc" if windows else "cc"


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify(path, expected):
    if digest(path) != expected:
        raise SystemExit(f"Unexpected SHA-256 for {path.name}")


def build_observer(root, simavr):
    with simavr.open("rb") as source:
        archive = source.read(3_322_387 + 1)
    if hashlib.sha256(archive).hexdigest() != simavr_sha:
        raise SystemExit("Expected the pinned simavr v1.7 source archive")
    if not contacts:
        root.mkdir(mode=0o700, parents=True)
    with tempfile.TemporaryDirectory(dir=None if contacts else root) as scratch:
        with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as source:
            source.extractall(scratch, filter="data")
        build = Path(scratch) / "simavr-1.7/simavr"
        for name in ["observe.c", "button.c", "interactive.c", "disabled.c", "guard.c"]:
            shutil.copyfile(Path(__file__).with_name(name), build / name)

        # Generate the same registry for just the selected core. All model
        # sources come unmodified from the verified archive.
        (build / "sim_core_config.h").write_text(
            '#define CONFIG_MEGA328 1\n#define CONFIG_SIMAVR_VERSION "v1.7"\n')
        (build / "sim_core_decl.h").write_text(
            '#include "sim_core_config.h"\nextern avr_kind_t mega328;\n'
            'avr_kind_t *avr_kind[] = { &mega328, NULL };\n')
        sim = "avr cmds core cycle_timers interrupts io irq".split()
        avr = "acomp adc eeprom extint flash ioport spi timer twi uart watchdog".split()
        sources = ["observe.c", "disabled.c", "cores/sim_mega328.c", "cores/sim_megax8.c"]
        sources.extend(f"sim/sim_{name}.c" for name in sim)
        sources.extend(f"sim/avr_{name}.c" for name in avr)
        prefix = ["/usr/bin/unshare", "-Urnpf", "--kill-child=KILL"] if linux else []
        env = {"PATH": "/usr/bin:/bin", "HOME": scratch, "TMPDIR": scratch}
        if windows:
            env.update(PATH=os.environ["PATH"], SystemRoot=os.environ["SystemRoot"],
                       TEMP=scratch, TMP=scratch)

        def run(*args):
            return subprocess.run([*prefix, *args], cwd=build, env=env,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, timeout=120, check=True).stdout

        flags = ["-std=gnu11", "-O2"]
        if windows:
            flags.extend(["-static", "-D__USE_MINGW_ANSI_STDIO=1"])
        try:
            if contacts:
                shutil.copyfile(Path(__file__).parent.parent / "tests/contacts.c", build / "contacts.c")
                with Path(sys.argv[2]).open("rb") as image:
                    flash = image.read(2503)
                if hashlib.sha256(flash).hexdigest() != "7b7a0c5b3d0f5d11df1ebb6d40e439c6cabb7d67d0577873bd70a8bba9553e8c":
                    raise SystemExit("Expected the pinned multi.ino image")
                (build / "flash.bin").write_bytes(flash)
                run(cc, *flags, "-Isim", "-I.", "contacts.c", *sources[1:], "-lm", "-o", "contacts")
                traces = []
                panel = bytes(5600) + (0x10c).to_bytes(16, "little") + (4).to_bytes(16, "little") + bytes(64)
                for args in [(), ("reverse",)]:
                    (build / "panel").write_bytes(panel)
                    traces.append(run("./contacts", *args))
                # Pin every cycle and GPIO mask, including intermediate LED writes.
                expected = "7706935610564987e9c94bbd2e7a65b95ee2eed4b03731a2398e705b1274e03a"
                if traces[0] != traces[1] or hashlib.sha256(traces[0]).hexdigest() != expected:
                    raise SystemExit("Unexpected simultaneous GPIO trace")
                try:
                    (build / "panel").write_bytes(panel)
                    run("./contacts", "reverse", "split")
                except subprocess.CalledProcessError as error:
                    if b"Partial input" not in error.stdout:
                        raise
                else:
                    raise SystemExit("Partial input escaped detection")
                sys.stdout.buffer.write(traces[0])
                raise SystemExit(0)
            # Keep the original 16 MHz source and worker pinned for M1/M2 replay.
            if linux:
                source = Path(__file__).with_name("observe_clock.c")
                destination = root if observer_update else root / ("observe-" + digest(source))
                if not update:
                    destination.mkdir(mode=0o700)
                # Keep the translation unit name stable for reproducible binaries.
                shutil.copyfile(source, build / "observe.c")
                registry = build / "sim_core_decl.h"
                original = registry.read_text()
                registry.write_text(
                    '#include "sim_core_config.h"\nextern avr_kind_t mega328, mega168, mega1280, mega2560, mega32u4;\n'
                    'avr_kind_t *avr_kind[] = { &mega328, &mega168, &mega1280, &mega2560, &mega32u4, NULL };\n')
                extra = ["cores/sim_mega168.c", "cores/sim_mega1280.c", "cores/sim_mega2560.c",
                         "cores/sim_mega32u4.c", "sim/avr_usb.c"]
                if not observer_update:
                    run(cc, *flags, "-Isim", "-I.", "-Icores", "interactive.c", *sources[1:], *extra, "-lm", "-o", "interactive")
                    worker = root / "interactive"
                    (build / "interactive").rename(worker)
                    if update:
                        (root / "sha256").write_text(digest(worker))
                        return
                run(cc, *flags, "-Isim", "-I.", "-Icores", *sources, *extra, "-lm", "-o", "observe")
                registry.write_text(original)
                worker = destination / "observe"
                (build / "observe").rename(worker)
                (destination / "compiler").write_bytes(run(cc, "--version").splitlines()[0])
                (destination / "sha256").write_text(digest(worker))
                if observer_update:
                    return
                shutil.copyfile(Path(__file__).with_name("observe.c"), build / "observe.c")
            run(cc, *flags, "-Isim", "-I.", *sources, "-lm", "-o", "observe" + exe)
            if linux:
                run(cc, *flags, "-Isim", "-I.", "button.c", *sources[1:], "-lm", "-o", "button")
                (build / "button").rename(root / "button")
            if not linux:
                run(cc, *flags, *(["-municode"] if windows else []),
                    "guard.c", "-o", "guard" + exe)
                (build / ("guard" + exe)).rename(root / ("guard" + exe))
            version = run(cc, "--version").decode().splitlines()[0]
        except subprocess.CalledProcessError as e:
            raise SystemExit(e.stdout[-8192:].decode(errors="replace")) from e
        worker = root / ("observe" + exe)
        (build / worker.name).rename(worker)
        return {
            "simavr_archive": simavr_sha,
            "observer_source": digest(build / "observe.c"),
            "disabled_source": digest(build / "disabled.c"),
            "observer_binary": digest(worker),
            "interactive_source": digest(build / "interactive.c") if linux else None,
            "interactive_binary": digest(root / "interactive") if linux else None,
            "button_source": digest(build / "button.c") if linux else None,
            "button_binary": digest(root / "button") if linux else None,
            "guard_binary": None if linux else digest(root / ("guard" + exe)),
            "guard_source": None if linux else digest(build / "guard.c"),
            "compiler": version,
            "arduino_cli": cli_sha,
        }


def install(root, cli, simavr, staging):
    packages = root / "data/packages"
    observer = build_observer(root, simavr)
    private_cli = root / ("arduino-cli" + exe)
    shutil.copyfile(cli, private_cli)
    verify(private_cli, cli_sha)
    private_cli.chmod(0o700)
    if not linux:
        info = subprocess.run([private_cli, "version", "--format", "json"],
                              capture_output=True, check=True, timeout=10)
        version = json.loads(info.stdout)
        if version["VersionString"] != "1.6.0" or not version["Commit"].startswith("50a0e80da"):
            raise SystemExit("Expected Arduino CLI 1.6.0 50a0e80da")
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
    (root / "ready").write_text(json.dumps(observer))


if update or (linux and sys.argv[1:] == ["--desktop-install"]):
    import runpy
    setup = runpy.run_path(str(Path(__file__).with_name("uno_setup.py")))
    if update:
        name = "observe" if observer_update else "interactive"
        revision = digest(Path(__file__).with_name("observe_clock.c" if observer_update else "interactive.c"))
        setup["main"](root / (name + "-" + revision), build_observer, simavr, simavr_sha, update=True)
    else:
        setup["main"](root, install, cli, cli_sha, simavr, simavr_sha, staging, archives)
else:
    install(root, cli, simavr, staging)
