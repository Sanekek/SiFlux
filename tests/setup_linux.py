"""Offline installer tests with synthetic inputs, no compiler, devices or network."""
import hashlib
import io
import os
import signal
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import uno_setup as setup
import esp32_setup


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Installer(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="Uno µ ")
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.root = self.home / "Uno"
        self.cli = self.home / "cli"
        self.sim = self.home / "source"
        self.cli.write_bytes(b"cli")
        self.sim.write_bytes(b"sim")
        (self.home / "core").write_bytes(b"core")
        self.sources = (self.cli, sha(b"cli"), self.sim, sha(b"sim"), self.home,
                        [("arduino/hardware/avr/1", "core", sha(b"core"))])
        network = patch.object(setup.http.client, "HTTPSConnection", side_effect=AssertionError("network"))
        network.start()
        self.addCleanup(network.stop)

    def install(self, root, cli, sim, folder):
        self.assertFalse(self.root.exists())
        self.assertEqual(cli.read_bytes(), b"cli")
        self.assertEqual(sim.read_bytes(), b"sim")
        self.assertEqual((folder / "core").read_bytes(), b"core")
        root.mkdir(mode=0o700)
        (root / "ready").touch()

    def test_offline_and_no_overwrite(self):
        setup.setup(self.root, self.install, *self.sources)
        self.assertTrue((self.root / "ready").exists())
        with self.assertRaisesRegex(ValueError, "already exists"):
            setup.setup(self.root, self.install, *self.sources)

    def test_side_by_side_update(self):
        self.root.mkdir(mode=0o700)
        old = {"ready": b"original", "interactive": b"gpio", "arduino-cli": b"cli"}
        for name, data in old.items():
            (self.root / name).write_bytes(data)
        target = self.root / "interactive-revision"

        def build(folder, sim):
            self.assertEqual(sim.read_bytes(), b"sim")
            folder.mkdir(mode=0o700)
            (folder / "interactive").write_bytes(b"updated")

        def cancel(folder, sim):
            build(folder, sim)
            setup.stop(signal.SIGTERM, None)

        def update(builder):
            setup.setup(target, builder, self.sim, sha(b"sim"), update=True)

        with self.assertRaisesRegex(SystemExit, "cancelled"):
            update(cancel)
        self.assertEqual(set(self.root.iterdir()), {self.root / key for key in old})
        fd = os.open(self.root, os.O_DIRECTORY)
        try:
            setup.fcntl.flock(fd, setup.fcntl.LOCK_EX)
            with self.assertRaisesRegex(ValueError, "Another setup"):
                update(build)
        finally:
            os.close(fd)
        update(build)
        self.assertEqual((target / "interactive").read_bytes(), b"updated")
        with self.assertRaisesRegex(ValueError, "already exists"):
            update(build)
        for name, data in old.items():
            self.assertEqual((self.root / name).read_bytes(), data)

    def test_bad_update_root(self):
        self.root.mkdir(mode=0o700)
        for _ in range(2):
            with self.assertRaisesRegex(ValueError, "private"):
                setup.setup(self.root / "revision", self.install, self.sim, sha(b"sim"), update=True)
            (self.root / "ready").touch()
            self.root.chmod(0o755)

    def test_missing_or_bad_cache(self):
        self.sim.unlink()
        self.cli.write_bytes(b"wrong")
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w:gz") as bundle:
            member = tarfile.TarInfo("arduino-cli")
            member.size = 3
            bundle.addfile(member, io.BytesIO(b"cli"))
        responses = [buffer.getvalue(), b"sim"]
        def fetch(host, route, path, expected, limit):
            setup.copy_checked(io.BytesIO(responses.pop(0)), path, expected, limit)
        with patch.object(setup, "download", side_effect=fetch), patch.object(setup, "CLI_HASH", sha(responses[0])):
            setup.setup(self.root, self.install, *self.sources)
        self.assertFalse(responses)

    def test_cleanup_and_retry(self):
        def fail(*args):
            self.install(*args)
            raise PermissionError("denied")
        with self.assertRaises(PermissionError):
            setup.setup(self.root, fail, *self.sources)
        self.assertFalse(self.root.exists())
        self.assertFalse(list(self.home.glob(".uno-*")))
        setup.setup(self.root, self.install, *self.sources)

    def test_cancel_before_publish(self):
        def cancel(*args):
            self.install(*args)
            setup.stop(signal.SIGTERM, None)
        with self.assertRaisesRegex(SystemExit, "cancelled"):
            setup.setup(self.root, cancel, *self.sources)
        self.assertFalse(self.root.exists())
        self.assertFalse(list(self.home.glob(".uno-*")))

    def test_no_redirects(self):
        with patch.object(setup.http.client, "HTTPSConnection") as connection:
            response = connection.return_value.getresponse.return_value.__enter__.return_value
            response.status = 302
            with self.assertRaisesRegex(ValueError, "HTTP 302"):
                setup.download("example.invalid", "/test", self.root, sha(b"bad"), 10)
            connection.return_value.request.assert_called_once_with("GET", "/test")
            self.assertFalse(self.root.exists())

    def test_bad_download(self):
        for limit, error in [(2, "size limit"), (10, "Checksum")]:
            with self.assertRaisesRegex(ValueError, error):
                setup.copy_checked(io.BytesIO(b"bad"), self.home / str(limit), sha(b"good"), limit)

    def test_links_and_concurrent_install(self):
        self.root.symlink_to(self.home / "missing")
        with self.assertRaises(ValueError):
            setup.setup(self.root, self.install, *self.sources)
        self.root.unlink()
        fd = os.open(self.home, os.O_DIRECTORY)
        self.addCleanup(os.close, fd)
        setup.fcntl.flock(fd, setup.fcntl.LOCK_EX)
        with self.assertRaisesRegex(ValueError, "Another setup"):
            setup.setup(self.root, self.install, *self.sources)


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
        setup.fcntl.flock(fd, setup.fcntl.LOCK_EX)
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
