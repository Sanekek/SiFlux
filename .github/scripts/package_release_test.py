"""Unit tests for .github/scripts/package_release.py."""

import hashlib
from datetime import datetime, timezone
import json
import plistlib
import stat
import sys
import tarfile
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package_release


class PackageReleaseTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        (self.repo / "LICENSE").write_text("GPL-3.0\n", encoding="utf-8")
        (self.repo / "THIRD-PARTY-LICENSES.txt").write_text("MIT\n", encoding="utf-8")
        linux_dir = self.repo / "packaging" / "linux"
        linux_dir.mkdir(parents=True)
        (linux_dir / "org.siflux.SiFlux.desktop").write_text(
            "[Desktop Entry]\nName=SiFlux\nExec=siflux\n", encoding="utf-8"
        )
        (linux_dir / "org.siflux.SiFlux.metainfo.xml").write_text(
            "<component><id>org.siflux.SiFlux</id></component>\n", encoding="utf-8"
        )
        self.binary = self.root / "siflux-bin"
        self.binary.write_bytes(b"\x7fELFfake-binary")
        self.out = self.root / "dist"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_linux_tarball_layout_and_permissions(self) -> None:
        archive = package_release.package_release(
            target="linux-x86_64",
            version="v0.1.0-alpha.1",
            binary=self.binary,
            repo_root=self.repo,
            commit="abcdef123456",
            out_dir=self.out,
        )
        self.assertEqual(archive.name, "siflux-v0.1.0-alpha.1-linux-x86_64.tar.gz")
        with tarfile.open(archive, "r:gz") as tar:
            members = {m.name: m for m in tar.getmembers()}
            prefix = "siflux-v0.1.0-alpha.1-linux-x86_64"
            self.assertEqual(
                set(members),
                {
                    f"{prefix}/siflux",
                    f"{prefix}/siflux.png",
                    f"{prefix}/org.siflux.SiFlux.desktop",
                    f"{prefix}/org.siflux.SiFlux.metainfo.xml",
                    f"{prefix}/LICENSE",
                    f"{prefix}/THIRD-PARTY-LICENSES.txt",
                    f"{prefix}/VERSION.txt",
                },
            )
            self.assertEqual(members[f"{prefix}/siflux"].mode, 0o755)
            self.assertEqual(members[f"{prefix}/org.siflux.SiFlux.desktop"].mode, 0o644)
            self.assertEqual(members[f"{prefix}/org.siflux.SiFlux.metainfo.xml"].mode, 0o644)
            icon_png = tar.extractfile(f"{prefix}/siflux.png").read()
            self.assertTrue(icon_png.startswith(b"\x89PNG\r\n\x1a\n"))
            version_txt = tar.extractfile(f"{prefix}/VERSION.txt").read().decode("utf-8")
            self.assertIn("v0.1.0-alpha.1", version_txt)
            self.assertIn("abcdef123456", version_txt)
            self.assertNotIn("\r\n", version_txt)

    def test_windows_zip_layout_and_crlf(self) -> None:
        archive = package_release.package_release(
            target="windows-x86_64",
            version="v0.1.0-alpha.1",
            binary=self.binary,
            repo_root=self.repo,
            commit="abcdef123456",
            out_dir=self.out,
        )
        self.assertEqual(archive.name, "siflux-v0.1.0-alpha.1-windows-x86_64.zip")
        with zipfile.ZipFile(archive, "r") as zf:
            prefix = "siflux-v0.1.0-alpha.1-windows-x86_64"
            self.assertEqual(
                set(zf.namelist()),
                {
                    f"{prefix}/siflux.exe",
                    f"{prefix}/SiFlux.ico",
                    f"{prefix}/LICENSE",
                    f"{prefix}/THIRD-PARTY-LICENSES.txt",
                    f"{prefix}/VERSION.txt",
                },
            )
            ico_bytes = zf.read(f"{prefix}/SiFlux.ico")
            self.assertTrue(ico_bytes.startswith(b"\x00\x00\x01\x00"))
            version_txt = zf.read(f"{prefix}/VERSION.txt").decode("utf-8")
            self.assertIn("\r\n", version_txt)

    def test_macos_app_bundle_plist_and_executable_mode(self) -> None:
        archive = package_release.package_release(
            target="macos-arm64",
            version="v0.1.0-alpha.1",
            binary=self.binary,
            repo_root=self.repo,
            commit="abcdef123456",
            out_dir=self.out,
        )
        self.assertEqual(archive.name, "siflux-v0.1.0-alpha.1-macos-arm64.zip")
        with zipfile.ZipFile(archive, "r") as zf:
            prefix = "siflux-v0.1.0-alpha.1-macos-arm64"
            self.assertEqual(
                set(zf.namelist()),
                {
                    f"{prefix}/SiFlux.app/Contents/Info.plist",
                    f"{prefix}/SiFlux.app/Contents/MacOS/siflux",
                    f"{prefix}/SiFlux.app/Contents/Resources/SiFlux.icns",
                    f"{prefix}/LICENSE",
                    f"{prefix}/THIRD-PARTY-LICENSES.txt",
                    f"{prefix}/VERSION.txt",
                },
            )
            plist = plistlib.loads(zf.read(f"{prefix}/SiFlux.app/Contents/Info.plist"))
            self.assertEqual(plist["CFBundleName"], "SiFlux")
            self.assertEqual(plist["CFBundleExecutable"], "siflux")
            self.assertEqual(plist["CFBundleIconFile"], "SiFlux")
            self.assertEqual(plist["CFBundleShortVersionString"], "0.1.0")
            self.assertEqual(plist["CFBundleVersion"], "0.1.0-alpha.1")
            self.assertEqual(
                plist["LSApplicationCategoryType"], "public.app-category.developer-tools"
            )
            self.assertIn("GPL-3.0-or-later", plist["NSHumanReadableCopyright"])
            self.assertTrue(plist["NSHighResolutionCapable"])

            icns_bytes = zf.read(f"{prefix}/SiFlux.app/Contents/Resources/SiFlux.icns")
            self.assertTrue(icns_bytes.startswith(b"icns"))

            bin_info = zf.getinfo(f"{prefix}/SiFlux.app/Contents/MacOS/siflux")
            mode = stat.S_IMODE(bin_info.external_attr >> 16)
            self.assertEqual(mode, 0o755)

    def test_checksums_and_notes(self) -> None:
        archive = package_release.package_release(
            target="linux-x86_64",
            version="v0.1.0",
            binary=self.binary,
            repo_root=self.repo,
            commit="1234567890ab",
            out_dir=self.out,
        )
        sums_path = package_release.write_checksums(self.out, self.out / "SHA256SUMS.txt")
        expected = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.assertEqual(
            sums_path.read_text(encoding="utf-8"),
            f"{expected}  {archive.name}\n",
        )

        notes = package_release.render_notes("v0.1.0-alpha.1", "1234567890ab", "owner/SiFlux")
        self.assertIn("https://github.com/owner/SiFlux/tree/v0.1.0-alpha.1", notes)
        self.assertIn("ESP32 simulation still requires Linux", notes)
        self.assertIn("siflux-v0.1.0-alpha.1-linux-x86_64.deb", notes)
        self.assertIn("siflux-v0.1.0-alpha.1-linux-x86_64.rpm", notes)
        self.assertIn("siflux-v0.1.0-alpha.1-linux-x86_64.pkg.tar.zst", notes)
        self.assertIn("SiFlux-v0.1.0-alpha.1-x86_64.AppImage", notes)
        self.assertIn("dialout", notes)
        self.assertIn("uucp", notes)
        self.assertIn("SmartScreen", notes)
        self.assertIn("Gatekeeper", notes)
        self.assertIn("GPL-3.0-or-later", notes)

    def test_rejects_bad_inputs(self) -> None:
        with self.assertRaises(ValueError):
            package_release.validate_version("../bad")
        with self.assertRaises(ValueError):
            package_release.validate_version("v0.1.0 beta")
        with self.assertRaises(FileNotFoundError):
            package_release.package_release(
                target="linux-x86_64",
                version="v0.1.0",
                binary=self.root / "missing",
                repo_root=self.repo,
                commit="abc",
                out_dir=self.out,
            )
        (self.repo / "LICENSE").unlink()
        with self.assertRaises(FileNotFoundError):
            package_release.package_release(
                target="linux-x86_64",
                version="v0.1.0",
                binary=self.binary,
                repo_root=self.repo,
                commit="abc",
                out_dir=self.out,
            )

    def test_repo_linux_metadata_files_are_valid(self) -> None:
        repo_root = Path(__file__).resolve().parents[2]
        desktop = (repo_root / "packaging/linux/org.siflux.SiFlux.desktop").read_text(
            encoding="utf-8"
        )
        self.assertIn("[Desktop Entry]", desktop)
        self.assertIn("Exec=siflux\n", desktop)
        self.assertIn("Icon=org.siflux.SiFlux\n", desktop)
        self.assertIn("StartupWMClass=org.siflux.SiFlux\n", desktop)

        metainfo_path = repo_root / "packaging/linux/org.siflux.SiFlux.metainfo.xml"
        root = ET.fromstring(metainfo_path.read_text(encoding="utf-8"))
        self.assertEqual(root.tag, "component")
        self.assertEqual(root.findtext("id"), "org.siflux.SiFlux")
        self.assertEqual(root.findtext("project_license"), "GPL-3.0-or-later")
        self.assertEqual(root.findtext("launchable"), "org.siflux.SiFlux.desktop")

        nfpm = (repo_root / "packaging/linux/nfpm.yaml").read_text(encoding="utf-8")
        self.assertIn("name: siflux\n", nfpm)
        self.assertIn("dst: /usr/bin/siflux\n", nfpm)
        self.assertIn("dst: /usr/share/applications/org.siflux.SiFlux.desktop\n", nfpm)
        self.assertIn("dst: /usr/share/metainfo/org.siflux.SiFlux.metainfo.xml\n", nfpm)
        self.assertIn("postinstall: packaging/linux/postinstall.sh\n", nfpm)

        postinstall = (repo_root / "packaging/linux/postinstall.sh").read_text(encoding="utf-8")
        self.assertTrue(postinstall.startswith("#!/bin/sh\n"))
        self.assertIn("dialout", postinstall)
        self.assertIn("uucp", postinstall)

        install_sh = (repo_root / "packaging/linux/install.sh").read_text(encoding="utf-8")
        self.assertTrue(install_sh.startswith("#!/bin/sh\n"))
        self.assertIn("SHA256SUMS.txt", install_sh)
        self.assertIn("org.siflux.SiFlux.desktop", install_sh)

        pkgbuild = (repo_root / "packaging/arch/PKGBUILD").read_text(encoding="utf-8")
        self.assertIn("pkgname=siflux-bin\n", pkgbuild)
        self.assertIn("license=('GPL-3.0-or-later')\n", pkgbuild)
        self.assertIn("org.siflux.SiFlux.desktop", pkgbuild)

    def test_linux_package_version_and_icon_cli(self) -> None:
        self.assertEqual(package_release.linux_package_version("v0.1.0"), "0.1.0")
        self.assertEqual(
            package_release.linux_package_version("v0.1.0-alpha.1"), "0.1.0-alpha.1"
        )
        self.assertEqual(
            package_release.linux_package_version("dev-abcdef1"), "0.0.0-dev.abcdef1"
        )

        icon_out = self.root / "icon" / "siflux.png"
        self.assertEqual(
            package_release.main(["linux-icon", "--output", str(icon_out)]), 0
        )
        self.assertTrue(icon_out.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"))

    def test_plan_release_schedule_cooldown_pause_and_commit_dedup(self) -> None:
        now = datetime(2027, 1, 2, 12, 0, tzinfo=timezone.utc)
        old_dev = {
            "tag_name": "v0.1.0-dev.20270102.10",
            "draft": False,
            "prerelease": True,
            "published_at": "2027-01-02T05:00:00Z",
            "body": "Source code (commit `1111111abcdef`).",
        }
        recent_dev = {
            "tag_name": "v0.1.0-dev.20270102.11",
            "draft": False,
            "prerelease": True,
            "published_at": "2027-01-02T09:00:00Z",
            "body": "Source code (commit `2222222abcdef`).",
        }

        # Paused via repo variable.
        paused = package_release.plan_release(
            event_name="schedule",
            ref_type="branch",
            ref_name="master",
            commit="3333333abcdef",
            cargo_version="0.1.0",
            pause_dev=True,
            run_number=12,
            releases=[old_dev],
            now_utc=now,
        )
        self.assertEqual(paused["should_build"], "false")
        self.assertIn("PAUSE_DEV_RELEASE", paused["reason"])

        # Same commit already published.
        same = package_release.plan_release(
            event_name="schedule",
            ref_type="branch",
            ref_name="master",
            commit="1111111abcdef",
            cargo_version="0.1.0",
            run_number=12,
            releases=[old_dev],
            now_utc=now,
        )
        self.assertEqual(same["should_build"], "false")
        self.assertIn("already published", same["reason"])

        # Within 6-hour cooldown.
        cooldown = package_release.plan_release(
            event_name="schedule",
            ref_type="branch",
            ref_name="master",
            commit="3333333abcdef",
            cargo_version="0.1.0",
            run_number=12,
            releases=[recent_dev],
            now_utc=now,
        )
        self.assertEqual(cooldown["should_build"], "false")
        self.assertIn("Cooldown", cooldown["reason"])

        # Past 6-hour cooldown with new commit -> builds versioned dev tag.
        ready = package_release.plan_release(
            event_name="schedule",
            ref_type="branch",
            ref_name="master",
            commit="3333333abcdef",
            cargo_version="0.1.0",
            run_number=42,
            releases=[old_dev],
            now_utc=now,
        )
        self.assertEqual(ready["should_build"], "true")
        self.assertEqual(ready["should_publish"], "true")
        self.assertEqual(ready["release_mode"], "dev")
        self.assertEqual(ready["release_version"], "v0.1.0-dev.20270102.42")
        self.assertEqual(ready["build_channel"], "dev")

        # Already released as Stable on the same commit -> skip redundant dev build.
        stable_same = {
            "tag_name": "v0.1.0",
            "draft": False,
            "prerelease": False,
            "published_at": "2027-01-02T10:00:00Z",
            "body": "Source code (commit `5555555abcdef`).",
        }
        dup_stable = package_release.plan_release(
            event_name="schedule",
            ref_type="branch",
            ref_name="master",
            commit="5555555abcdef",
            cargo_version="0.1.0",
            run_number=44,
            releases=[stable_same, old_dev],
            now_utc=now,
        )
        self.assertEqual(dup_stable["should_build"], "false")
        self.assertIn("v0.1.0", dup_stable["reason"])

        # Once v0.1.0 stable is published, dev base bumps to 0.1.1 so SemVer stays monotonic.
        stable_010 = {
            "tag_name": "v0.1.0",
            "draft": False,
            "prerelease": False,
            "published_at": "2027-01-01T00:00:00Z",
        }
        bumped = package_release.plan_release(
            event_name="schedule",
            ref_type="branch",
            ref_name="master",
            commit="4444444abcdef",
            cargo_version="0.1.0",
            run_number=43,
            releases=[stable_010, old_dev],
            now_utc=now,
        )
        self.assertEqual(bumped["release_version"], "v0.1.1-dev.20270102.43")

    def test_plan_release_dispatch_and_tags(self) -> None:
        now = datetime(2027, 1, 2, 12, 0, tzinfo=timezone.utc)

        # Preview builds artifacts only and never publishes.
        preview = package_release.plan_release(
            event_name="workflow_dispatch",
            ref_type="branch",
            ref_name="master",
            commit="abcdef1234567",
            cargo_version="0.1.0",
            dispatch_channel="preview",
            now_utc=now,
        )
        self.assertEqual(preview["should_build"], "true")
        self.assertEqual(preview["should_publish"], "false")
        self.assertEqual(preview["release_mode"], "preview")
        self.assertEqual(preview["release_version"], "preview-abcdef1")

        # Manual dev rejects non-prerelease custom versions and duplicates.
        with self.assertRaises(ValueError):
            package_release.plan_release(
                event_name="workflow_dispatch",
                ref_type="branch",
                ref_name="master",
                commit="abcdef1234567",
                cargo_version="0.1.0",
                dispatch_channel="dev",
                dispatch_version="v0.2.0",
                now_utc=now,
            )
        with self.assertRaises(ValueError):
            package_release.plan_release(
                event_name="workflow_dispatch",
                ref_type="branch",
                ref_name="master",
                commit="abcdef1234567",
                cargo_version="0.1.0",
                dispatch_channel="dev",
                run_number=98,
                releases=[{"tag_name": "v0.1.0-dev.20270102.98", "draft": False, "prerelease": True}],
                now_utc=now,
            )

        # Manual dev bypasses pause and cooldown.
        dev = package_release.plan_release(
            event_name="workflow_dispatch",
            ref_type="branch",
            ref_name="master",
            commit="abcdef1234567",
            cargo_version="0.1.0",
            dispatch_channel="dev",
            pause_dev=True,
            run_number=99,
            releases=[
                {
                    "tag_name": "v0.1.0-dev.20270102.98",
                    "draft": False,
                    "prerelease": True,
                    "published_at": "2027-01-02T11:55:00Z",
                    "body": "Source code (commit `abcdef1234567`).",
                }
            ],
            now_utc=now,
        )
        self.assertEqual(dev["should_build"], "true")
        self.assertEqual(dev["should_publish"], "true")
        self.assertEqual(dev["release_mode"], "dev")
        self.assertEqual(dev["release_version"], "v0.1.0-dev.20270102.99")

        # Manual stable validates vX.Y.Z and rejects duplicates.
        stable = package_release.plan_release(
            event_name="workflow_dispatch",
            ref_type="branch",
            ref_name="master",
            commit="abcdef1234567",
            cargo_version="0.1.0",
            dispatch_channel="stable",
            dispatch_version="v0.2.0",
            now_utc=now,
        )
        self.assertEqual(stable["release_mode"], "stable")
        self.assertEqual(stable["build_channel"], "stable")
        self.assertEqual(stable["release_version"], "v0.2.0")
        with self.assertRaises(ValueError):
            package_release.plan_release(
                event_name="workflow_dispatch",
                ref_type="branch",
                ref_name="master",
                commit="abcdef1234567",
                cargo_version="0.1.0",
                dispatch_channel="stable",
                dispatch_version="v0.2.0-rc.1",
                now_utc=now,
            )

        # Tag pushes work for both stable and prerelease tags.
        tag_stable = package_release.plan_release(
            event_name="push",
            ref_type="tag",
            ref_name="v0.1.0",
            commit="abcdef1234567",
            cargo_version="0.1.0",
        )
        self.assertEqual(tag_stable["release_mode"], "stable")
        self.assertEqual(tag_stable["build_channel"], "stable")

        tag_pre = package_release.plan_release(
            event_name="push",
            ref_type="tag",
            ref_name="v0.1.0-alpha.3",
            commit="abcdef1234567",
            cargo_version="0.1.0",
        )
        self.assertEqual(tag_pre["release_mode"], "tag_prerelease")
        self.assertEqual(tag_pre["build_channel"], "dev")

    def test_select_dev_releases_to_prune_and_workspace_version(self) -> None:
        releases = [
            {"tag_name": "v0.1.0", "draft": False, "prerelease": False, "published_at": "2027-01-02T12:00:00Z"},
            {"tag_name": "v0.1.0-alpha.2", "draft": True, "prerelease": True, "published_at": "2027-01-02T11:00:00Z"},
            {"tag_name": "qemu-9.2.2-1", "draft": False, "prerelease": True, "published_at": "2027-01-01T00:00:00Z"},
            {"tag_name": "dev", "draft": False, "prerelease": True, "published_at": "2027-01-01T00:00:00Z"},
            {"tag_name": "v0.1.0-dev.20270102.3", "draft": False, "prerelease": True, "published_at": "2027-01-02T10:00:00Z"},
            {"tag_name": "v0.1.0-dev.20270102.1", "draft": False, "prerelease": True, "published_at": "2027-01-01T10:00:00Z"},
            {"tag_name": "v0.1.0-dev.20270102.2", "draft": False, "prerelease": True, "published_at": "2027-01-02T04:00:00Z"},
        ]
        self.assertEqual(
            package_release.select_dev_releases_to_prune(releases, keep=2),
            ["v0.1.0-dev.20270102.1", "dev"],
        )
        repo_root = Path(__file__).resolve().parents[2]
        self.assertRegex(
            package_release.read_workspace_version(repo_root / "Cargo.toml"),
            r"^\d+\.\d+\.\d+$",
        )
        out_json = self.root / "releases.json"
        out_json.write_text(json.dumps(releases), encoding="utf-8")
        self.assertEqual(
            package_release.main(["prune-dev-list", "--releases-json", str(out_json), "--keep", "2"]),
            0,
        )


if __name__ == "__main__":
    unittest.main()
