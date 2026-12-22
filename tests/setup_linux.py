"""Offline installer tests with synthetic inputs, no compiler, devices or network."""
import hashlib
import io
import json
import re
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

    def test_download_list_matches_installer(self):
        tools = Path(setup.__file__).parent
        pins = json.loads((tools / "archives.json").read_text())
        source_hash = re.search(r'SIMAVR_SHA = "(.*?)"', (tools / "provision.py").read_text())[1]
        entries = []

        def fetch(host, route, path, expected, limit):
            entries.append(f"{path.name}\nhttps://{host}{route}\nSHA-256: {expected}")

            if path.name == setup.CLI_ARCHIVE:
                with tarfile.open(path, "w:gz") as bundle:
                    member = tarfile.TarInfo("arduino-cli")
                    member.size = 3
                    bundle.addfile(member, io.BytesIO(b"cli"))

        with patch.object(setup, "download", side_effect=fetch), patch.object(setup, "reuse", return_value=False):
            setup.inputs(self.home, self.cli, sha(b"cli"), self.sim, source_hash, self.home,
                         pins["common"] + pins["linux"], local=None)
        # The simulator archive comes first so updates can copy just that entry.
        entries[0], entries[1] = entries[1], entries[0]
        self.assertEqual((tools / "uno-offline.txt").read_text(), "\n\n".join(entries) + "\n")

    def test_manual_update_only_needs_simulator_archive(self):
        folder = self.home / "USB µ"
        folder.mkdir()
        self.root.mkdir(mode=0o700)
        (self.root / "ready").write_bytes(b"original")
        target = self.root / "interactive-revision"

        def build(output, source):
            self.assertEqual(source.read_bytes(), b"sim")
            (output / target.name).mkdir(mode=0o700, parents=True)

        def update(path):
            setup.setup(self.root, build, self.sim, sha(b"sim"), update=True, offline=path)

        with self.assertRaises(FileNotFoundError):
            update(folder)
        (folder / "simavr-1.7.tar.gz").write_bytes(b"sim")
        link = self.home / "link"
        link.symlink_to(folder)
        with self.assertRaises(OSError):
            update(link)
        with self.assertRaises(ValueError):
            update(folder / "..")
        update(folder)
        self.assertTrue(target.is_dir())
        self.assertEqual((self.root / "ready").read_bytes(), b"original")

    def test_manual_archives_never_download_or_use_cache(self):
        folder = self.home / "USB µ"
        folder.mkdir()
        archive = folder / setup.CLI_ARCHIVE
        with tarfile.open(archive, "w:gz") as bundle:
            member = tarfile.TarInfo("arduino-cli")
            member.size = 3
            bundle.addfile(member, io.BytesIO(b"cli"))
        with patch.object(setup, "CLI_HASH", sha(archive.read_bytes())):
            def install():
                setup.setup(self.root, self.install, *self.sources, offline=folder)
            with self.assertRaises(FileNotFoundError):
                install()
            (folder / "simavr-1.7.tar.gz").write_bytes(b"sim")
            core = folder / "core"
            core.write_bytes(b"wrong")
            with self.assertRaisesRegex(ValueError, "Checksum"):
                install()
            core.unlink()
            core.symlink_to(self.home / "core")
            with self.assertRaises(OSError):
                install()
            self.assertFalse(self.root.exists())
            core.unlink()
            core.write_bytes(b"core")
            install()
            self.assertTrue((self.root / "ready").exists())

    def test_side_by_side_update(self):
        self.root.mkdir(mode=0o700)
        old = {"ready": b"original", "interactive": b"gpio", "arduino-cli": b"cli"}
        for name, data in old.items():
            (self.root / name).write_bytes(data)
        names = ("interactive-revision", "observe-revision")

        def build(folder, sim):
            self.assertEqual(sim.read_bytes(), b"sim")
            for name in names:
                (folder / name).mkdir(mode=0o700, parents=True)
                (folder / name / "worker").write_bytes(b"updated")

        def cancel(folder, sim):
            build(folder, sim)
            setup.stop(signal.SIGTERM, None)

        def update(builder):
            setup.setup(self.root, builder, self.sim, sha(b"sim"), update=True)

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
        for name in names:
            self.assertEqual((self.root / name / "worker").read_bytes(), b"updated")
        with self.assertRaisesRegex(ValueError, "preserved"):
            update(build)
        for name, data in old.items():
            self.assertEqual((self.root / name).read_bytes(), data)

    def test_bad_update_root(self):
        self.root.mkdir(mode=0o700)
        for _ in range(2):
            with self.assertRaisesRegex(ValueError, "private"):
                setup.setup(self.root, self.install, self.sim, sha(b"sim"), update=True)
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
