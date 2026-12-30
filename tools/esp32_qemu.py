"""Pinned source metadata and patching helpers for the ESP32 QEMU simulator."""
from hashlib import file_digest, sha256
from pathlib import Path
import shutil
import struct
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
