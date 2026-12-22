"""Compare the AVR simulator in avr/ with simavr 1.7, which is only used here.

    SIMAVR_ARCHIVE=/path/simavr-1.7.tar.gz python3 tests/avr.py [NAME_FILTER]

Needs a C compiler and the installed Arduino tools (SIFLUX_TOOLS), which are only read."""
import concurrent.futures
import os
import subprocess
import sys
import tempfile
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(BASE / "tools"), str(BASE / "tests")]
import provision  # noqa: E402
import simulator  # noqa: E402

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


def main():
    archive = Path(os.environ.get("SIMAVR_ARCHIVE", "/tmp/simavr-1.7.tar.gz")).resolve()
    if not archive.is_file():
        raise SystemExit(f"No simavr source at {archive}. See docs/setup.md.")
    source = simulator.installation()
    with tempfile.TemporaryDirectory(dir=source.parent, prefix=".test-") as scratch:
        scratch = Path(scratch).resolve()
        simulator.clone(source, scratch / "tools", "avr")
        jobs = [(board, sketch) for board in BOARDS for sketch in SKETCHES]
        try:
            with concurrent.futures.ThreadPoolExecutor(simulator.JOBS) as pool:
                built = pool.map(lambda job: compile_sketch(scratch / "tools", scratch, *job), jobs)
                (scratch / "simavr").mkdir()
                oracle = provision.Simavr(scratch / "simavr", archive).compile(BASE / "tests/avr_oracle.c", "oracle")
                list(built)
        except subprocess.CalledProcessError as error:
            raise SystemExit((error.stdout or b"").decode(errors="replace")) from error
        env = os.environ | {"AVR_ORACLE": str(oracle), "AVR_PROGRAMS": str(scratch)}
        return subprocess.run(["cargo", "test", "-p", "siflux-avr", "--lib", "--locked", "--offline", "--",
                               "--ignored", *sys.argv[1:]], cwd=BASE, env=env).returncode


if __name__ == "__main__":
    sys.exit(main())
