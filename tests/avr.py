"""Compare the AVR simulator in avr/ with simavr 1.7, which is only used here.

    SIMAVR_ARCHIVE=/path/simavr-1.7.tar.gz python3 tests/avr.py [NAME_FILTER]

Needs a C compiler and the installed Arduino tools (SIFLUX_TOOLS), which are only read."""
import concurrent.futures
import hashlib
import os
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(BASE / "tests"))
import simulator  # noqa: E402

SIMAVR_SHA = "e7b3d5f0946e84fbe76a37519d0f146d162bbf88641ee91883b3970b02c77093"
SOURCES = ["cores/sim_megax8.c", "sim/avr_usb.c"]
SOURCES += [f"cores/sim_mega{n}.c" for n in ("328", "168", "1280", "2560", "32u4")]
SOURCES += [f"sim/sim_{n}.c" for n in "avr cmds core cycle_timers interrupts io irq".split()]
SOURCES += [f"sim/avr_{n}.c" for n in "acomp adc eeprom extint flash ioport spi timer twi uart watchdog".split()]

BOARDS = {"uno": "atmega328p", "mega": "atmega2560", "leonardo": "atmega32u4"}
SKETCHES = [*(BASE / "avr/sketches").glob("*/*.ino"), BASE / "fixtures/gpio-led.ino", BASE / "fixtures/multi.ino"]


def compile_sketch(tools, scratch, board, sketch):
    work = scratch / f"{board}-{sketch.stem}"
    folder = work / sketch.stem
    folder.mkdir(parents=True)
    (folder / sketch.name).write_bytes(sketch.read_bytes())
    config = work / "cli.yaml"
    config.write_text(f"directories:\n  data: {tools / 'data'}\n  downloads: {work}\n  user: {work}\n")
    subprocess.run([tools / "arduino-cli", "--config-file", config, "compile", "--fqbn", f"arduino:avr:{board}",
                    "--build-path", work / "build", folder], check=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    objcopy = next((tools / "data/packages/arduino/tools/avr-gcc").glob("*/bin/avr-objcopy"))
    subprocess.run([objcopy, "-O", "binary", work / "build" / f"{sketch.name}.elf",
                    scratch / f"{BOARDS[board]}-{sketch.stem}.bin"], check=True)


def build_oracle(folder, archive):
    """Compile tests/avr_oracle.c with the unchanged simavr models."""
    with archive.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != SIMAVR_SHA:
            raise SystemExit("Expected the simavr v1.7 source archive")
    folder.mkdir()
    with tarfile.open(archive) as source:
        source.extractall(folder, filter="data")
    path = folder / "simavr-1.7/simavr"
    # simavr's own build generates this registry.
    (path / "sim_core_config.h").write_text('#define CONFIG_MEGA328 1\n#define CONFIG_SIMAVR_VERSION "v1.7"\n')
    (path / "sim_core_decl.h").write_text(
        '#include "sim_core_config.h"\nextern avr_kind_t mega328, mega168, mega1280, mega2560, mega32u4;\n'
        'avr_kind_t *avr_kind[] = { &mega328, &mega168, &mega1280, &mega2560, &mega32u4, NULL };\n')
    subprocess.run(["cc", "-std=gnu11", "-O2", "-Isim", "-I.", "-Icores", BASE / "tests/avr_oracle.c", *SOURCES,
                    "-lm", "-o", "oracle"], cwd=path, check=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return path / "oracle"


def main():
    archive = Path(os.environ.get("SIMAVR_ARCHIVE", "/tmp/simavr-1.7.tar.gz")).resolve()
    if not archive.is_file():
        raise SystemExit(f"No simavr source at {archive}. See docs/avr.md.")
    source = simulator.installation()
    with tempfile.TemporaryDirectory(dir=source.parent, prefix=".test-") as scratch:
        scratch = Path(scratch).resolve()
        simulator.clone(source, scratch / "tools", "avr")
        jobs = [(board, sketch) for board in BOARDS for sketch in SKETCHES]
        try:
            with concurrent.futures.ThreadPoolExecutor(simulator.JOBS) as pool:
                built = pool.map(lambda job: compile_sketch(scratch / "tools", scratch, *job), jobs)
                oracle = build_oracle(scratch / "simavr", archive)
                list(built)
        except subprocess.CalledProcessError as error:
            raise SystemExit((error.stdout or b"").decode(errors="replace")) from error
        env = os.environ | {"AVR_ORACLE": str(oracle), "AVR_PROGRAMS": str(scratch)}
        return subprocess.run(["cargo", "test", "-p", "siflux-avr", "--lib", "--locked", "--offline", "--",
                               "--ignored", *sys.argv[1:]], cwd=BASE, env=env).returncode


if __name__ == "__main__":
    sys.exit(main())
