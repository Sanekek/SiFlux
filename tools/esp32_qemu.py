"""Build the private ESP32 GPIO simulators from cached, pinned sources."""
try:
    import fcntl
except ImportError:
    fcntl = None
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import platform
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile

# GitHub codeload tar.gz of espressif/qemu esp-develop-9.2.2-20261109
# and github.com/qemu mirrors at the revisions in subprojects/*.wrap.
ARCHIVES = {
    "qemu": "939874d6509a0a2a5ce0c93d98533777ff54b1b4297e90e242c4318ac21f884f",
    "dtc": "e115f987eec23a1ba25150a46ced1675de3716072d3b4905afb3a9cda0f007c7",
    "keycodemapdb": "d014b53382dbb17b8196ad12f50de7f20d0ef1b9f7d54b0be51a6cbb14209195",
    "berkeley-softfloat-3": "faae889814ea6a292f7ca03d9b36e6c7e95bab2a64777804883cc822b8d48757",
    "berkeley-testfloat-3": "e7a09d51dc7e96cb8422c919c85fc3833d4f788567638c9162ef5cd7db59b1df",
}
SOURCE_URLS = {
    "qemu.tar.gz": "https://codeload.github.com/espressif/qemu/tar.gz/refs/tags/esp-develop-9.2.2-20261109",
    "dtc.tar.gz": "https://codeload.github.com/qemu/dtc/tar.gz/b6910bec11614980a21e46fbccc35934b671bd81",
    "keycodemapdb.tar.gz": "https://codeload.github.com/qemu/keycodemapdb/tar.gz/f5772a62ec52591ff6870b7e8ef32482371f22c6",
    "berkeley-softfloat-3.tar.gz": "https://codeload.github.com/qemu/berkeley-softfloat-3/tar.gz/b64af41c3276f97f0e181920400ee056b9c88037",
    "berkeley-testfloat-3.tar.gz": "https://codeload.github.com/qemu/berkeley-testfloat-3/tar.gz/e7af9751d9f9fd3b47911f51a5cfd08af256a9ab",
    "esp-rom-elfs-20241011.tar.gz": "https://github.com/espressif/esp-rom-elfs/releases/download/20241011/esp-rom-elfs-20241011.tar.gz",
}
PATCH = Path(__file__).resolve().with_name("esp32-gpio.patch")
PROGRAMS = ["qemu-system-xtensa", "qemu-system-riscv32"]
C6_ROM = "esp32c6-rom.bin"
ROMS = [C6_ROM, "esp32-v3-rom.bin", "esp32-v3-rom-app.bin", "esp32s3_rev0_rom.bin", "esp32c3-rom.bin"]


def unpack(cache, packages, target, name, digest):
    source = cache / name
    if source.resolve() != source or not source.is_file():
        raise ValueError(f"Missing or linked cached archive: {name}")
    # Verify a private copy before opening the archive. Only fixed, pinned inputs.
    with tempfile.TemporaryDirectory(dir=packages) as temp:
        archive = Path(temp) / name
        if source.stat().st_size > 600_000_000:
            raise ValueError(f"Oversized archive: {name}")
        shutil.copyfile(source, archive)
        with archive.open("rb") as stream:
            if file_digest(stream, "sha256").hexdigest() != digest:
                raise ValueError(f"Unexpected SHA-256 for {name}")
        scratch = Path(temp) / "extract"
        with tarfile.open(archive) as bundle:
            bundle.extractall(scratch, filter="data")
        entries = list(scratch.iterdir())
        folder = entries[0] if len(entries) == 1 and entries[0].is_dir() else scratch
        dest = packages / target
        dest.parent.mkdir(parents=True, exist_ok=True)
        folder.rename(dest)


S2_MACHINE = PATCH.with_name("esp32s2.inc.c")
S2_ARCHIVE = "921f000164a421c7628fbfee55b173384aafaa51883adc65cd27bf9b0af9e9a9"
S2_ROM = "esp32s2-rom.bin"


def prepare_s2(cache, src):
    # ESP-IDF v5.5.5 tools.json, esp-rom-elfs 20241011. The rev0 ELF
    # has non-allocated .data sections referenced by the ROM copy table.
    unpack(cache, src.parent, "roms", "esp-rom-elfs-20241011.tar.gz", S2_ARCHIVE)
    elf = (src.parent / "roms/esp32s2_rev0_rom.elf").read_bytes()
    rom = bytearray(0x20000)

    def place(addr, offset, size):
        start = addr - 0x40000000
        if start < 0 or start + size > len(rom) or offset + size > len(elf):
            raise ValueError("Invalid S2 ROM segment")
        rom[start:start + size] = elf[offset:offset + size]

    for i in range(32):
        kind, offset, _, addr, size = struct.unpack_from("<5I", elf, 52 + 32*i)
        if kind == 1 and size and addr >= 0x40000000:
            place(addr, offset, size)
    sections, = struct.unpack_from("<I", elf, 32)
    for i in range(4, 17):
        start, end, addr = struct.unpack_from("<3I", rom, 0x1bd64 + 16*(i-4))
        dest, offset, size = struct.unpack_from("<3I", elf, sections + 40*i + 12)
        if dest != start or size != end - start:
            raise ValueError("Invalid S2 ROM copy table")
        place(addr, offset, size)
    if sha256(rom).hexdigest() != "7f9c7d4761d909a7f06fa99189229e05d09f72f5d9be1877c42295186661c98c":
        raise ValueError("Unexpected S2 ROM digest")
    (src / "pc-bios" / S2_ROM).write_bytes(rom)
    shutil.copyfile(S2_MACHINE, src / "hw/xtensa" / S2_MACHINE.name)
    with (src / "hw/xtensa/esp32s3.c").open("a") as unit:
        unit.write('\n#include "esp32s2.inc.c"\n')


PANEL = PATCH.with_name("esp-panel.inc.c")


def prepare_panel(src):
    # Apply after the pinned GPIO13 patch. Keep its register fallbacks
    # but replace the observation timer and GPIO operations.
    unit = src / "hw/gpio/esp32_gpio.c"
    text = unit.read_text()
    start = text.index("static const MemoryRegionOps gpio_ops = {")
    end = text.index("\n};", start) + 3
    text = (text[:start] + text[start:end].replace("gpio_ops", "upstream_gpio_ops")
            + '\n#include "esp-panel.inc.c"\n' + text[end:])
    start = text.index('    trace13 = open_trace13();')
    end = text.index("\n}", start)
    unit.write_text(text[:start] + '    panel_init(errp);' + text[end:])
    shutil.copyfile(PANEL, unit.with_name(PANEL.name))


def build(cache, src, out, s2=False, panel=False):
    for name, digest in ARCHIVES.items():
        target = src if name == "qemu" else src / "subprojects" / name
        unpack(cache, src.parent, target.relative_to(src.parent), name + ".tar.gz", digest)
    sub = src / "subprojects"
    for name in ARCHIVES:
        if name.startswith("berkeley-"):
            shutil.copytree(sub / "packagefiles" / name, sub / name, dirs_exist_ok=True)
    if s2 or panel:
        prepare_s2(cache, src)
    out.mkdir()
    env = dict(PATH="/usr/bin:/bin", HOME=str(out), LC_ALL="C.UTF-8", PIP_NO_INDEX="1")
    subprocess.run(["patch", "--batch", "-p1", "-i", PATCH], cwd=src, env=env, check=True)
    if panel:
        prepare_panel(src)
    subprocess.run([src / "configure", "--target-list=xtensa-softmmu,riscv32-softmmu",
                    "--disable-download", "--disable-docs", "--disable-werror", "--disable-debug-info",
                    "--without-default-features", "--enable-gcrypt", "--enable-tcg", "--enable-fdt=internal",
                    "--enable-pixman", "--disable-tools", "--disable-guest-agent", "--disable-user",
                    "--disable-strip", "--extra-cflags=-O1 -Wno-error=discarded-qualifiers"],
                   cwd=out, env=env, check=True)
    programs = PROGRAMS[:1] if s2 else PROGRAMS
    subprocess.run(["ninja", "-j6", *programs], cwd=out, env=env, check=True)


def install(root, src, out, s2=False, panel=False):
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        stage = Path(tmp) / ("esp-qemu-s2" if s2 else "esp-qemu")
        if panel:
            digest = sha256((src / "hw/gpio" / PANEL.name).read_bytes()).hexdigest()
            stage = Path(tmp) / ("esp-panel-" + digest)
        stage.mkdir()
        hashes = {"patch": sha256(PATCH.read_bytes()).hexdigest(), "sources": ARCHIVES}
        if panel:
            hashes["panel"] = digest
        if s2 or panel:
            hashes["s2_machine"] = sha256((src / "hw/xtensa" / S2_MACHINE.name).read_bytes()).hexdigest()
            hashes["rom_archive"] = S2_ARCHIVE
        files = [PROGRAMS[0], S2_ROM] if s2 else PROGRAMS + ROMS
        for name in files + ([S2_ROM] if panel else []):
            path = stage / name
            shutil.copyfile((out if name in PROGRAMS else src / "pc-bios") / name, path)
            path.chmod(0o500 if name in PROGRAMS else 0o400)
            hashes[name] = sha256(path.read_bytes()).hexdigest()
        (stage / "ready.json").write_text(json.dumps(hashes))
        fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if os.path.lexists(root / stage.name):
                raise ValueError("ESP observer already installed")
            stage.rename(root / stage.name)
        finally:
            os.close(fd)


def add_c6(root, src):
    """Extend the original observer without replacing any ROM or executable."""
    directory = root / "esp-qemu"
    ready = directory / "ready.json"
    fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if ready.resolve() != ready or not ready.is_file() or ready.stat().st_size > 4096:
            raise ValueError("Expected the original ESP observer")
        pins = json.loads(ready.read_bytes())
        if pins.get("patch") != sha256(PATCH.read_bytes()).hexdigest() or pins.get("sources") != ARCHIVES:
            raise ValueError("ESP observer version mismatch")
        if C6_ROM in pins:
            raise ValueError("C6 already installed")
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            rom = Path(tmp) / C6_ROM
            shutil.copyfile(src / "pc-bios" / C6_ROM, rom)
            rom.chmod(0o400)
            pins[C6_ROM] = sha256(rom.read_bytes()).hexdigest()
            manifest = Path(tmp) / "ready.json"
            manifest.write_text(json.dumps(pins))
            os.link(rom, directory / C6_ROM)
            manifest.replace(ready)
    finally:
        os.close(fd)


if __name__ == "__main__":
    panel = sys.argv[2:] == ["--panel"]
    s2 = sys.argv[2:] == ["--s2"]
    upgrade = sys.argv[2:] == ["--add-c6"]
    if sys.platform != "linux" or platform.machine() != "x86_64" or (len(sys.argv) != 2 and not (upgrade or s2 or panel)):
        sys.exit("Linux x86-64: python3 tools/esp32_qemu.py /absolute/cache [--add-c6 | --s2 | --panel]")
    os.umask(0o077)
    default = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share") / "SiFlux/Uno"
    root = Path(os.getenv("SIFLUX_TOOLS", default))
    if (root.resolve() != root or root.stat().st_uid != os.geteuid() or root.stat().st_mode & 0o077
            or not (root / "esp32/archives.json").is_file()):
        sys.exit("Install the ESP32 compiler in Tools → Compiler setup first")
    with tempfile.TemporaryDirectory() as tmp:
        src, out = Path(tmp) / "src", Path(tmp) / "out"
        cache = Path(sys.argv[1])
        if upgrade:
            unpack(cache, src.parent, src.name, "qemu.tar.gz", ARCHIVES["qemu"])
            add_c6(root, src)
        else:
            build(cache, src, out, s2, panel)
            install(root, src, out, s2, panel)
