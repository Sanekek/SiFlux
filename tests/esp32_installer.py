"""Offline tests of the installer for the ESP32 simulator, without archives, compilers or a network."""
import hashlib
import io
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import esp32_qemu


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Unpack(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="siflux-esp32-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.cache = self.root / "cache"
        self.cache.mkdir()

    def archive(self, name):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as bundle:
            entry = tarfile.TarInfo(name)
            entry.size = 1
            bundle.addfile(entry, io.BytesIO(b"x"))
        (self.cache / "input.tar.gz").write_bytes(data.getvalue())
        return sha(data.getvalue())

    def unpack(self, name, digest):
        esp32_qemu.unpack(self.cache, self.root, "test", name, digest)

    def test_the_wrapping_folder_goes_away(self):
        self.unpack("input.tar.gz", self.archive("qemu-1/a/file"))
        self.assertEqual((self.root / "test/a/file").read_bytes(), b"x")

    def test_missing_changed_and_linked_archives(self):
        with self.assertRaisesRegex(ValueError, "Missing or linked"):
            self.unpack("input.tar.gz", sha(b""))
        digest = self.archive("qemu-1/file")
        with self.assertRaisesRegex(ValueError, "Unexpected SHA-256"):
            self.unpack("input.tar.gz", sha(b"trusted"))
        (self.cache / "link.tar.gz").symlink_to(self.cache / "input.tar.gz")
        with self.assertRaisesRegex(ValueError, "linked cached archive"):
            self.unpack("link.tar.gz", digest)
        self.assertEqual([p.name for p in self.root.iterdir()], ["cache"])

    def test_paths_stay_inside(self):
        with self.assertRaises(tarfile.FilterError):
            self.unpack("input.tar.gz", self.archive("../outside"))
        self.assertEqual([p.name for p in self.root.iterdir()], ["cache"])

    def test_prepare_panel_replaces_only_realize_open(self):
        src = self.root / "src"
        unit = src / "hw/gpio/esp32_gpio.c"
        unit.parent.mkdir(parents=True)
        unit.write_text(
            "static void stop13(void *o) {\n"
            "    if (trace13) {\n"
            "        trace13 = NULL;\n"
            "    }\n"
            "}\n"
            "static const MemoryRegionOps gpio_ops = {\n"
            "    .read = r,\n"
            "};\n"
            "static void esp32_gpio_realize(DeviceState *dev, Error **errp) {\n"
            "    trace13 = open_trace13();\n"
            "    if (!trace13) return;\n"
            "}\n",
            encoding="utf-8",
        )
        esp32_qemu.prepare_panel(src)
        out = unit.read_text(encoding="utf-8")
        self.assertIn("trace13 = NULL;", out)
        self.assertIn('    panel_init(errp);\n}', out)
        self.assertNotIn("open_trace13()", out)


if __name__ == "__main__":
    unittest.main()
