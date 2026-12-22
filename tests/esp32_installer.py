"""Offline tests of the ESP32 installer with synthetic archives, no compiler, devices or network."""
import fcntl
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import esp32_setup


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Esp32Installer(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="siflux-esp32-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "ready").touch()
        self.cache = self.root / "cache"
        self.cache.mkdir()

    def test_missing_cache_is_atomic(self):
        with self.assertRaisesRegex(ValueError, "Missing or linked"):
            esp32_setup.install(self.root, self.cache)
        self.assertEqual(sorted(p.name for p in self.root.iterdir()), ["cache", "ready"])

    def test_no_overwrite_or_concurrent_setup(self):
        dest = self.root / "esp32"
        dest.symlink_to(self.root / "missing")
        with self.assertRaisesRegex(ValueError, "already exists"):
            esp32_setup.install(self.root, self.cache)
        fd = os.open(self.root, os.O_DIRECTORY)
        self.addCleanup(os.close, fd)
        fcntl.flock(fd, fcntl.LOCK_EX)
        with self.assertRaises(BlockingIOError):
            esp32_setup.install(self.root, self.cache)

    def test_bad_archive_and_link(self):
        archive = self.cache / "input.zip"
        archive.write_bytes(b"not an archive")
        with self.assertRaisesRegex(ValueError, "Unexpected SHA-256"):
            esp32_setup.unpack(self.cache, self.root, "test", archive.name, sha(b"trusted"))
        (self.cache / "link.zip").symlink_to(archive)
        with self.assertRaisesRegex(ValueError, "linked cached archive"):
            esp32_setup.unpack(self.cache, self.root, "test", "link.zip", sha(archive.read_bytes()))
        self.assertFalse((self.root / "test").exists())


if __name__ == "__main__":
    unittest.main()
