"""Package SiFlux desktop binaries for GitHub releases and verify checksums."""

import argparse
import hashlib
import os
import plistlib
import re
import stat
import sys
import tarfile
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import app_icon

TARGETS = ("linux-x86_64", "windows-x86_64", "macos-arm64")
VERSION_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
LICENSE_FILES = ("LICENSE", "THIRD-PARTY-LICENSES.txt")
LINUX_METADATA_FILES = (
    "packaging/linux/org.siflux.SiFlux.desktop",
    "packaging/linux/org.siflux.SiFlux.metainfo.xml",
)


def validate_version(version: str) -> str:
    if not VERSION_RE.match(version):
        raise ValueError(
            f"Invalid release version {version!r}: use letters, digits, '.', '_' or '-'."
        )
    return version


def bundle_short_version(version: str) -> str:
    """Return a macOS CFBundleShortVersionString (e.g. '0.1.0' from 'v0.1.0-alpha.1')."""
    stripped = version.lstrip("vV")
    match = re.match(r"^(\d+\.\d+\.\d+)", stripped)
    return match.group(1) if match else "0.1.0"


def linux_package_version(version: str) -> str:
    """Normalize a release/dev version for deb, rpm, and Arch Linux packages."""
    validate_version(version)
    stripped = version.lstrip("vV")
    if stripped and stripped[0].isdigit():
        return stripped
    sanitized = re.sub(r"[^A-Za-z0-9.]+", ".", stripped).strip(".")
    return f"0.0.0-{sanitized}" if sanitized else "0.0.0"


def version_text(version: str, commit: str, target: str, crlf: bool) -> bytes:
    newline = "\r\n" if crlf else "\n"
    lines = [
        f"SiFlux {version}",
        f"Target: {target}",
        f"Source commit: {commit}",
        "License: GPL-3.0-or-later (see LICENSE and THIRD-PARTY-LICENSES.txt)",
    ]
    return (newline.join(lines) + newline).encode("utf-8")


def macos_info_plist(version: str) -> bytes:
    short = bundle_short_version(version)
    payload = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleDisplayName": "SiFlux",
        "CFBundleExecutable": "siflux",
        "CFBundleIconFile": "SiFlux",
        "CFBundleIdentifier": "org.siflux.SiFlux",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "SiFlux",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": short,
        "CFBundleVersion": version.lstrip("vV") or short,
        "LSApplicationCategoryType": "public.app-category.developer-tools",
        "LSMinimumSystemVersion": "13.0",
        "NSHighResolutionCapable": True,
        "NSHumanReadableCopyright": "Copyright (c) SiFlux contributors. Licensed under GPL-3.0-or-later.",
    }
    return plistlib.dumps(payload, fmt=plistlib.FMT_XML, sort_keys=True)


def add_zip_bytes(
    archive: zipfile.ZipFile,
    arcname: str,
    data: bytes,
    mode: int = 0o644,
) -> None:
    info = zipfile.ZipInfo(arcname)
    info.compress_type = zipfile.ZIP_DEFLATED
    info.create_system = 3  # Unix permissions preserved on extraction.
    info.external_attr = (stat.S_IFREG | mode) << 16
    archive.writestr(info, data)


def add_zip_file(
    archive: zipfile.ZipFile,
    source: Path,
    arcname: str,
    mode: int = 0o644,
) -> None:
    add_zip_bytes(archive, arcname, source.read_bytes(), mode=mode)


def add_tar_bytes(
    archive: tarfile.TarFile,
    arcname: str,
    data: bytes,
    mode: int = 0o644,
) -> None:
    import io

    info = tarfile.TarInfo(name=arcname)
    info.size = len(data)
    info.mode = mode
    archive.addfile(info, io.BytesIO(data))


def add_tar_file(
    archive: tarfile.TarFile,
    source: Path,
    arcname: str,
    mode: int = 0o644,
) -> None:
    add_tar_bytes(archive, arcname, source.read_bytes(), mode=mode)


def package_release(
    target: str,
    version: str,
    binary: Path,
    repo_root: Path,
    commit: str,
    out_dir: Path,
) -> Path:
    if target not in TARGETS:
        raise ValueError(f"Unsupported target {target!r}; expected one of {', '.join(TARGETS)}.")
    validate_version(version)
    if not binary.is_file():
        raise FileNotFoundError(f"Binary not found: {binary}")
    for name in LICENSE_FILES:
        path = repo_root / name
        if not path.is_file():
            raise FileNotFoundError(f"Required license file not found: {path}")

    out_dir.mkdir(parents=True, exist_ok=True)
    stem = f"siflux-{version}-{target}"

    if target == "linux-x86_64":
        metadata_paths = []
        for rel in LINUX_METADATA_FILES:
            path = repo_root / rel
            if not path.is_file():
                raise FileNotFoundError(f"Required Linux metadata file not found: {path}")
            metadata_paths.append(path)
        out_path = out_dir / f"{stem}.tar.gz"
        with tarfile.open(out_path, "w:gz") as tar:
            add_tar_file(tar, binary, f"{stem}/siflux", mode=0o755)
            add_tar_bytes(tar, f"{stem}/siflux.png", app_icon.linux_icon_png(), mode=0o644)
            for path in metadata_paths:
                add_tar_file(tar, path, f"{stem}/{path.name}", mode=0o644)
            for name in LICENSE_FILES:
                add_tar_file(tar, repo_root / name, f"{stem}/{name}", mode=0o644)
            add_tar_bytes(
                tar,
                f"{stem}/VERSION.txt",
                version_text(version, commit, target, crlf=False),
                mode=0o644,
            )
        return out_path

    if target == "windows-x86_64":
        out_path = out_dir / f"{stem}.zip"
        with zipfile.ZipFile(out_path, "w") as zf:
            add_zip_file(zf, binary, f"{stem}/siflux.exe", mode=0o755)
            add_zip_bytes(zf, f"{stem}/SiFlux.ico", app_icon.windows_icon_ico(), mode=0o644)
            for name in LICENSE_FILES:
                add_zip_file(zf, repo_root / name, f"{stem}/{name}", mode=0o644)
            add_zip_bytes(
                zf,
                f"{stem}/VERSION.txt",
                version_text(version, commit, target, crlf=True),
                mode=0o644,
            )
        return out_path

    # macOS: package a .app bundle alongside the required license texts.
    out_path = out_dir / f"{stem}.zip"
    with zipfile.ZipFile(out_path, "w") as zf:
        add_zip_bytes(
            zf,
            f"{stem}/SiFlux.app/Contents/Info.plist",
            macos_info_plist(version),
            mode=0o644,
        )
        add_zip_file(
            zf,
            binary,
            f"{stem}/SiFlux.app/Contents/MacOS/siflux",
            mode=0o755,
        )
        add_zip_bytes(
            zf,
            f"{stem}/SiFlux.app/Contents/Resources/SiFlux.icns",
            app_icon.macos_icon_icns(),
            mode=0o644,
        )
        for name in LICENSE_FILES:
            add_zip_file(zf, repo_root / name, f"{stem}/{name}", mode=0o644)
        add_zip_bytes(
            zf,
            f"{stem}/VERSION.txt",
            version_text(version, commit, target, crlf=False),
            mode=0o644,
        )
    return out_path


def write_checksums(dist_dir: Path, output: Path) -> Path:
    files = sorted(
        p for p in dist_dir.iterdir() if p.is_file() and p.name != output.name
    )
    if not files:
        raise FileNotFoundError(f"No release archives found in {dist_dir}")
    lines = []
    for path in files:
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        lines.append(f"{digest}  {path.name}")
    output.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return output


def render_notes(version: str, commit: str, repository: str) -> str:
    validate_version(version)
    source_url = f"https://github.com/{repository}/tree/{version}"
    return (
        f"## SiFlux {version}\n\n"
        f"Source code for this build: {source_url} (commit `{commit}`).\n\n"
        "### Platform status\n"
        "- **Linux (x86-64):** Full feature set (AVR, ESP32, ESP8266, uploads, serial monitor, "
        "simulation, assistants, MCP bridge).\n"
        "- **Windows (x86-64):** Full AVR support (builds, simulation, uploads, serial monitor), "
        "ESP32 and ESP8266 builds and uploads, added boards, code helper, libraries, buzzer sound, "
        "CLI/API-key/local assistants, and MCP bridge. ESP32 simulation still requires Linux.\n"
        "- **macOS (Apple Silicon):** Same feature set as Windows (AVR and ESP8266 compilers run "
        "under Rosetta). Passes CI; not yet tested on a real Mac.\n\n"
        "### Linux packages\n"
        f"- **Debian / Ubuntu:** `siflux-{version}-linux-x86_64.deb`\n"
        f"- **Fedora / openSUSE:** `siflux-{version}-linux-x86_64.rpm`\n"
        f"- **Arch Linux:** `siflux-{version}-linux-x86_64.pkg.tar.zst`\n"
        f"- **AppImage:** `SiFlux-{version}-x86_64.AppImage`\n"
        f"- **Tarball:** `siflux-{version}-linux-x86_64.tar.gz`\n"
        "- **USB serial access:** Add your user to `dialout` (Debian/Ubuntu/Fedora) or `uucp` "
        "(Arch) and re-login for board uploads and the serial monitor.\n\n"
        "### First launch (unsigned builds)\n"
        "These early downloads are not code-signed yet:\n"
        "- **Windows:** If SmartScreen warns you, choose **More info -> Run anyway**.\n"
        "- **macOS:** If Gatekeeper blocks `SiFlux.app`, open **System Settings -> Privacy & "
        "Security** and choose **Open Anyway**.\n\n"
        "### Licenses\n"
        "SiFlux is licensed under GPL-3.0-or-later. Every archive includes `LICENSE` and "
        "`THIRD-PARTY-LICENSES.txt`, and `SHA256SUMS.txt` lists the SHA-256 digest of each file.\n"
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    pkg = sub.add_parser("package", help="Package a single platform archive")
    pkg.add_argument("--target", required=True, choices=TARGETS)
    pkg.add_argument("--version", required=True)
    pkg.add_argument("--binary", required=True, type=Path)
    pkg.add_argument("--repo-root", default=Path("."), type=Path)
    pkg.add_argument("--commit", required=True)
    pkg.add_argument("--out-dir", required=True, type=Path)

    sums = sub.add_parser("checksums", help="Write SHA256SUMS.txt for a dist folder")
    sums.add_argument("--dist-dir", required=True, type=Path)
    sums.add_argument("--output", required=True, type=Path)

    notes = sub.add_parser("notes", help="Write release notes Markdown")
    notes.add_argument("--version", required=True)
    notes.add_argument("--commit", required=True)
    notes.add_argument("--repository", required=True)
    notes.add_argument("--output", required=True, type=Path)

    icon = sub.add_parser("linux-icon", help="Write the 256x256 Linux PNG icon")
    icon.add_argument("--output", required=True, type=Path)

    pkg_ver = sub.add_parser("package-version", help="Print normalized Linux package version")
    pkg_ver.add_argument("--version", required=True)

    args = parser.parse_args(argv)
    if args.command == "package":
        archive = package_release(
            target=args.target,
            version=args.version,
            binary=args.binary,
            repo_root=args.repo_root,
            commit=args.commit,
            out_dir=args.out_dir,
        )
        print(archive)
        return 0
    if args.command == "checksums":
        out = write_checksums(args.dist_dir, args.output)
        print(out)
        return 0
    if args.command == "notes":
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(
            render_notes(args.version, args.commit, args.repository),
            encoding="utf-8",
        )
        print(args.output)
        return 0
    if args.command == "linux-icon":
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_bytes(app_icon.linux_icon_png())
        print(args.output)
        return 0
    if args.command == "package-version":
        print(linux_package_version(args.version))
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
