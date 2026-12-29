"""Offline unit tests for .github/scripts/build_qemu.py."""
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
import zipfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_qemu  # noqa: E402


class BuildQemuTests(unittest.TestCase):
    def test_expected_digests_cover_all_source_urls(self):
        self.assertEqual(set(build_qemu.EXPECTED_DIGESTS), set(build_qemu.esp32_qemu.SOURCE_URLS))
        for digest in build_qemu.EXPECTED_DIGESTS.values():
            self.assertEqual(len(digest), 64)

    def test_parse_otool_deps_and_rpaths(self):
        sample = (
            "/tmp/qemu-system-xtensa:\n"
            "\t/opt/homebrew/opt/glib/lib/libglib-2.0.0.dylib (compatibility version 8401.0.0)\n"
            "\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n"
            "\t/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation (compatibility version 150.0.0)\n"
            "\t@rpath/libintl.8.dylib (compatibility version 13.0.0)\n"
            "\t@loader_path/lib/libpixman-1.0.dylib (compatibility version 43.0.0)\n"
        )
        self.assertEqual(
            build_qemu.parse_otool_deps(sample),
            [
                "/opt/homebrew/opt/glib/lib/libglib-2.0.0.dylib",
                "@rpath/libintl.8.dylib",
                "@loader_path/lib/libpixman-1.0.dylib",
            ],
        )
        rpath_sample = (
            "Load command 20\n"
            "          cmd LC_RPATH\n"
            "      cmdsize 40\n"
            "         path /opt/homebrew/lib (offset 12)\n"
        )
        self.assertEqual(build_qemu.parse_otool_rpaths(rpath_sample), ["/opt/homebrew/lib"])

    def test_parse_ldd_mingw_dlls(self):
        sample = (
            "        ntdll.dll => /c/WINDOWS/SYSTEM32/ntdll.dll (0x7ff80000)\n"
            "        libglib-2.0-0.dll => /mingw64/bin/libglib-2.0-0.dll (0x685c0000)\n"
            "        libwinpthread-1.dll => not found\n"
        )
        self.assertEqual(
            build_qemu.parse_ldd_mingw_dlls(sample),
            (["libglib-2.0-0.dll"], ["libwinpthread-1.dll"]),
        )

    def test_apply_macos_meson_fixes(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            (src / "meson.build").write_text(
                "project('qemu', ['c'],\n  version: '9.2.2')\ncommon_user_inc = []\n",
                encoding="utf-8",
            )
            build_qemu.apply_macos_meson_fixes(src)
            updated = (src / "meson.build").read_text(encoding="utf-8")
            self.assertIn("project('qemu', ['c', 'objc'],", updated)
            self.assertIn("common_user_inc = ['include', 'build']", updated)

    def test_package_linux_and_windows_and_notes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "src"
            build = root / "build"
            dist = root / "dist"
            (src / "pc-bios").mkdir(parents=True)
            (root / "roms").mkdir()
            build.mkdir()
            (src / "COPYING").write_text("GPL-2.0\n", encoding="utf-8")
            (root / "roms" / "LICENSE").write_text("Apache-2.0\n", encoding="utf-8")
            for rom in [*build_qemu.esp32_qemu.ROMS, build_qemu.esp32_qemu.S2_ROM]:
                (src / "pc-bios" / rom).write_bytes(b"rom:" + rom.encode())
            for prog in build_qemu.esp32_qemu.PROGRAMS:
                p = build / prog
                p.write_bytes(b"elf:" + prog.encode())
                p.chmod(0o755)
                (build / f"{prog}.exe").write_bytes(b"pe:" + prog.encode())

            linux_pkg = build_qemu.package_bundle(
                "linux-x86_64", "qemu-9.2.2-1", src, build, dist, bundle_libs=False
            )
            win_pkg = build_qemu.package_bundle(
                "windows-x86_64", "qemu-9.2.2-1", src, build, dist, bundle_libs=False
            )
            with tarfile.open(linux_pkg, "r:gz") as tf:
                names = set(tf.getnames())
                self.assertIn("esp-panel/qemu-system-xtensa", names)
                self.assertIn("esp-panel/esp32s2-rom.bin", names)
                self.assertIn("esp-panel/COPYING", names)
                self.assertIn("esp-panel/ROM-LICENSE", names)
                ready = json.loads(tf.extractfile("esp-panel/ready.json").read().decode("utf-8"))
                self.assertIn("qemu-system-xtensa", ready)
                self.assertIn("qemu-system-riscv32", ready)
                self.assertEqual(ready["patch"], build_qemu.digest_file(build_qemu.esp32_qemu.PATCH))
                self.assertEqual(ready["panel"], build_qemu.digest_file(build_qemu.esp32_qemu.PANEL))

            with zipfile.ZipFile(win_pkg) as zf:
                names = set(zf.namelist())
                self.assertIn("esp-panel/qemu-system-xtensa.exe", names)
                self.assertIn("esp-panel/ready.json", names)
                ready = json.loads(zf.read("esp-panel/ready.json").decode("utf-8"))
                self.assertIn("qemu-system-xtensa.exe", ready)

            build_qemu.write_checksums(dist, dist / "SHA256SUMS.txt")
            sums = (dist / "SHA256SUMS.txt").read_text(encoding="utf-8")
            self.assertIn(linux_pkg.name, sums)
            self.assertIn(win_pkg.name, sums)

            notes = root / "notes.md"
            build_qemu.write_notes("qemu-9.2.2-1", "abc1234", "owner/SiFlux", dist, notes)
            text = notes.read_text(encoding="utf-8")
            self.assertIn("linux-x86_64", text)
            self.assertIn("windows-x86_64", text)


if __name__ == "__main__":
    unittest.main()
