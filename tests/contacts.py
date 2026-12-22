"""Simultaneous AVR inputs in the real worker, cycle by cycle. Needs the simavr archive:
SIMAVR_ARCHIVE=... python3 tests/contacts.py FLASH_BIN, where FLASH_BIN is a build of fixtures/multi.ino."""
import hashlib
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from provision import Simavr

FLASH = "7b7a0c5b3d0f5d11df1ebb6d40e439c6cabb7d67d0577873bd70a8bba9553e8c"
# Every cycle and GPIO mask, including intermediate LED writes.
TRACE = "7706935610564987e9c94bbd2e7a65b95ee2eed4b03731a2398e705b1274e03a"
PANEL = bytes(5600) + (0x10c).to_bytes(16, "little") + (4).to_bytes(16, "little") + bytes(64)

flash = Path(sys.argv[1]).read_bytes()
assert hashlib.sha256(flash).hexdigest() == FLASH, "expected the pinned multi.ino image"
with tempfile.TemporaryDirectory() as scratch:
    simavr = Simavr(scratch, Path(os.environ["SIMAVR_ARCHIVE"]))
    (simavr.path / "flash.bin").write_bytes(flash)
    (simavr.path / "interactive.c").write_bytes((Path(__file__).parents[1] / "tools/interactive.c").read_bytes())
    simavr.compile(Path(__file__).with_name("contacts.c"), "contacts")

    def trace(*args):
        (simavr.path / "panel").write_bytes(PANEL)
        return simavr.run("./contacts", *args)

    first = trace()
    assert first == trace("reverse"), "input order changed the trace"
    assert hashlib.sha256(first).hexdigest() == TRACE, "unexpected simultaneous GPIO trace"
    try:
        trace("reverse", "split")
    except subprocess.CalledProcessError as error:
        assert b"Partial input" in error.stdout, error.stdout
    else:
        raise AssertionError("partial input escaped detection")
print("Simultaneous inputs passed")
