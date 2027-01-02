"""Package SiFlux desktop binaries for GitHub releases and verify checksums."""

import argparse
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
import plistlib
import re
import stat
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import app_icon

TARGETS = ("linux-x86_64", "windows-x86_64", "macos-arm64")
VERSION_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
STABLE_TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
VERSIONED_DEV_TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)-dev\.(\d{8})\.(\d+)$")
COMMIT_NOTE_RE = re.compile(r"\(commit `([0-9a-fA-F]{7,40})`\)")
HEX_SHA_RE = re.compile(r"^[0-9a-fA-F]{7,40}$")
DEFAULT_DEV_COOLDOWN_HOURS = 6
DEFAULT_KEEP_DEV_RELEASES = 10
LICENSE_FILES = ("LICENSE", "THIRD-PARTY-LICENSES.txt")
LINUX_METADATA_FILES = (
    "packaging/linux/org.siflux.SiFlux.desktop",
    "packaging/linux/org.siflux.SiFlux.metainfo.xml",
)


def read_workspace_version(cargo_toml: Path) -> str:
    data = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    version = data.get("workspace", {}).get("package", {}).get("version") or data.get(
        "package", {}
    ).get("version")
    if not isinstance(version, str) or not re.match(r"^\d+\.\d+\.\d+$", version.strip()):
        raise ValueError(f"Could not read X.Y.Z version from {cargo_toml}")
    return version.strip()


def parse_iso_utc(raw: str | None) -> datetime | None:
    if not raw:
        return None
    text = raw.strip()
    if not text:
        return None
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(text)
    except ValueError:
        return None
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def extract_release_commit(release: dict) -> str | None:
    body = release.get("body") or ""
    match = COMMIT_NOTE_RE.search(body)
    if match:
        return match.group(1).lower()
    target = (release.get("target_commitish") or "").strip()
    if HEX_SHA_RE.match(target):
        return target.lower()
    return None


def _is_dev_release(release: dict) -> bool:
    if release.get("draft") or not release.get("prerelease"):
        return False
    tag = (release.get("tag_name") or "").strip()
    return tag.lower() == "dev" or bool(VERSIONED_DEV_TAG_RE.match(tag))


def _release_timestamp(release: dict) -> datetime:
    asset_times = [
        dt
        for asset in (release.get("assets") or [])
        if (dt := parse_iso_utc(asset.get("updated_at"))) is not None
    ]
    if asset_times:
        return max(asset_times)
    for key in ("published_at", "created_at"):
        dt = parse_iso_utc(release.get(key))
        if dt is not None:
            return dt
    return datetime.fromtimestamp(0, tz=timezone.utc)


def next_dev_base_version(cargo_version: str, releases: list[dict]) -> str:
    match = re.match(r"^(\d+)\.(\d+)\.(\d+)$", cargo_version.strip())
    if not match:
        raise ValueError(f"Invalid Cargo version {cargo_version!r}")
    base = tuple(int(g) for g in match.groups())
    highest_stable: tuple[int, int, int] | None = None
    for rel in releases:
        if rel.get("draft") or rel.get("prerelease"):
            continue
        tag_match = STABLE_TAG_RE.match((rel.get("tag_name") or "").strip())
        if not tag_match:
            continue
        ver = tuple(int(g) for g in tag_match.groups())
        if highest_stable is None or ver > highest_stable:
            highest_stable = ver
    if highest_stable is not None and highest_stable >= base:
        return f"{highest_stable[0]}.{highest_stable[1]}.{highest_stable[2] + 1}"
    return f"{base[0]}.{base[1]}.{base[2]}"


def plan_release(
    *,
    event_name: str,
    ref_type: str,
    ref_name: str,
    commit: str,
    cargo_version: str,
    dispatch_channel: str = "preview",
    dispatch_version: str = "",
    pause_dev: bool = False,
    run_number: int = 1,
    releases: list[dict] | None = None,
    now_utc: datetime | None = None,
    cooldown_hours: float = DEFAULT_DEV_COOLDOWN_HOURS,
) -> dict[str, str]:
    releases = releases or []
    now = (now_utc or datetime.now(timezone.utc)).astimezone(timezone.utc)
    short_sha = commit.strip()[:7].lower()
    if not short_sha:
        raise ValueError("Commit SHA must not be empty.")

    def skip(reason: str) -> dict[str, str]:
        return {
            "should_build": "false",
            "should_publish": "false",
            "release_mode": "skip",
            "release_version": "",
            "build_version": "",
            "build_commit": short_sha,
            "build_channel": "dev",
            "reason": reason,
        }

    def build_plan(
        *,
        mode: str,
        version: str,
        channel: str,
        publish: bool,
        reason: str,
    ) -> dict[str, str]:
        validate_version(version)
        return {
            "should_build": "true",
            "should_publish": "true" if publish else "false",
            "release_mode": mode,
            "release_version": version,
            "build_version": version,
            "build_commit": short_sha,
            "build_channel": channel,
            "reason": reason,
        }

    if event_name == "push" and ref_type == "tag":
        tag = ref_name.strip()
        is_pre = "-" in tag
        return build_plan(
            mode="tag_prerelease" if is_pre else "stable",
            version=tag,
            channel="dev" if is_pre else "stable",
            publish=True,
            reason=f"Tag push {tag}.",
        )

    if event_name == "schedule":
        if pause_dev:
            return skip("Scheduled dev releases are paused (PAUSE_DEV_RELEASE=true).")
        commit_lower = commit.strip().lower()
        published = [rel for rel in releases if not rel.get("draft")]
        for rel in published:
            rel_commit = extract_release_commit(rel)
            if rel_commit and (
                commit_lower.startswith(rel_commit) or rel_commit.startswith(commit_lower)
            ):
                rel_tag = (rel.get("tag_name") or "").strip()
                return skip(f"Commit {short_sha} already published in {rel_tag}.")
        dev_releases = [rel for rel in published if _is_dev_release(rel)]
        if dev_releases:
            latest = max(dev_releases, key=_release_timestamp)
            latest_tag = (latest.get("tag_name") or "").strip()
            elapsed = now - _release_timestamp(latest)
            if elapsed < timedelta(hours=cooldown_hours):
                hours = elapsed.total_seconds() / 3600.0
                return skip(
                    f"Cooldown active: {latest_tag} was published {hours:.1f}h ago (< {cooldown_hours:g}h)."
                )
        base = next_dev_base_version(cargo_version, releases)
        tag = f"v{base}-dev.{now:%Y%m%d}.{run_number}"
        return build_plan(
            mode="dev",
            version=tag,
            channel="dev",
            publish=True,
            reason=f"Scheduled dev release {tag} for commit {short_sha}.",
        )

    if event_name == "workflow_dispatch":
        channel = (dispatch_channel or "preview").strip().lower()
        custom = dispatch_version.strip()
        existing_tags = {(r.get("tag_name") or "").strip() for r in releases}
        if channel == "preview":
            version = custom or f"preview-{short_sha}"
            return build_plan(
                mode="preview",
                version=version,
                channel="dev",
                publish=False,
                reason=f"Manual preview build {version} (artifacts only).",
            )
        if channel == "dev":
            if custom:
                if "-" not in custom and custom.lower() != "dev":
                    raise ValueError(
                        f"Dev channel requires a pre-release version with '-' (e.g. v0.1.0-dev.1), got {custom!r}."
                    )
                version = custom
            else:
                base = next_dev_base_version(cargo_version, releases)
                version = f"v{base}-dev.{now:%Y%m%d}.{run_number}"
            if version in existing_tags:
                raise ValueError(f"Release {version!r} already exists.")
            return build_plan(
                mode="dev",
                version=version,
                channel="dev",
                publish=True,
                reason=f"Manual dev pre-release {version} for commit {short_sha}.",
            )
        if channel == "stable":
            version = custom or f"v{cargo_version}"
            if not STABLE_TAG_RE.match(version):
                raise ValueError(
                    f"Stable channel requires a vX.Y.Z version, got {version!r}."
                )
            if version in existing_tags:
                raise ValueError(f"Release {version!r} already exists.")
            return build_plan(
                mode="stable",
                version=version,
                channel="stable",
                publish=True,
                reason=f"Manual draft stable release {version} for commit {short_sha}.",
            )
        raise ValueError(
            f"Unsupported dispatch channel {channel!r}; expected preview, dev, or stable."
        )

    return skip(f"Ignoring event {event_name!r} ({ref_type}:{ref_name}).")


def select_dev_releases_to_prune(
    releases: list[dict], keep: int = DEFAULT_KEEP_DEV_RELEASES
) -> list[str]:
    if keep < 0:
        raise ValueError("keep must be non-negative")
    versioned = [
        rel
        for rel in releases
        if not rel.get("draft")
        and rel.get("prerelease")
        and VERSIONED_DEV_TAG_RE.match((rel.get("tag_name") or "").strip())
    ]
    versioned.sort(
        key=lambda rel: (_release_timestamp(rel), (rel.get("tag_name") or "").strip()),
        reverse=True,
    )
    to_prune = [(rel.get("tag_name") or "").strip() for rel in versioned[keep:]]
    if versioned:
        for rel in releases:
            if (
                not rel.get("draft")
                and rel.get("prerelease")
                and (rel.get("tag_name") or "").strip().lower() == "dev"
            ):
                to_prune.append((rel.get("tag_name") or "").strip())
    return to_prune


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

    plan_cmd = sub.add_parser("plan", help="Decide release build/publish parameters")
    plan_cmd.add_argument("--event", required=True)
    plan_cmd.add_argument("--ref-type", required=True)
    plan_cmd.add_argument("--ref-name", required=True)
    plan_cmd.add_argument("--commit", required=True)
    plan_cmd.add_argument("--cargo-toml", default=Path("Cargo.toml"), type=Path)
    plan_cmd.add_argument("--dispatch-channel", default="preview")
    plan_cmd.add_argument("--dispatch-version", default="")
    plan_cmd.add_argument("--pause-dev", default="")
    plan_cmd.add_argument("--run-number", default=1, type=int)
    plan_cmd.add_argument("--releases-json", type=Path)
    plan_cmd.add_argument("--cooldown-hours", default=DEFAULT_DEV_COOLDOWN_HOURS, type=float)
    plan_cmd.add_argument("--github-output", type=Path)

    prune_cmd = sub.add_parser(
        "prune-dev-list", help="List older versioned dev pre-release tags to prune"
    )
    prune_cmd.add_argument("--releases-json", required=True, type=Path)
    prune_cmd.add_argument("--keep", default=DEFAULT_KEEP_DEV_RELEASES, type=int)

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
    if args.command == "plan":
        releases = (
            json.loads(args.releases_json.read_text(encoding="utf-8"))
            if args.releases_json and args.releases_json.is_file()
            else []
        )
        result = plan_release(
            event_name=args.event,
            ref_type=args.ref_type,
            ref_name=args.ref_name,
            commit=args.commit,
            cargo_version=read_workspace_version(args.cargo_toml),
            dispatch_channel=args.dispatch_channel,
            dispatch_version=args.dispatch_version,
            pause_dev=args.pause_dev.strip().lower() in ("1", "true", "yes"),
            run_number=args.run_number,
            releases=releases,
            cooldown_hours=args.cooldown_hours,
        )
        if args.github_output:
            with args.github_output.open("a", encoding="utf-8") as out:
                for key, value in result.items():
                    out.write(f"{key}={value}\n")
        print(json.dumps(result, indent=2))
        return 0
    if args.command == "prune-dev-list":
        releases = json.loads(args.releases_json.read_text(encoding="utf-8"))
        for tag in select_dev_releases_to_prune(releases, keep=args.keep):
            print(tag)
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
