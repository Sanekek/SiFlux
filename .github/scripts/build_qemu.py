"""Fetch, patch, package and checksum SiFlux's patched Espressif QEMU builds."""
import argparse
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "tools"))
import esp32_qemu  # noqa: E402

TARGETS = ("linux-x86_64", "windows-x86_64", "macos-arm64")
EXPECTED_DIGESTS = {
    **{f"{name}.tar.gz": digest for name, digest in esp32_qemu.ARCHIVES.items()},
    "esp-rom-elfs-20241011.tar.gz": esp32_qemu.S2_ARCHIVE,
}


def digest_file(path: Path) -> str:
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def fetch_sources(cache: Path) -> None:
    cache.mkdir(parents=True, exist_ok=True)
    for name, url in esp32_qemu.SOURCE_URLS.items():
        expected = EXPECTED_DIGESTS[name]
        dest = cache / name
        if dest.is_file() and not dest.is_symlink() and digest_file(dest) == expected:
            print(f"cached {name}")
            continue
        last_error: Exception | None = None
        for attempt in range(1, 4):
            tmp = cache / f".{name}.part"
            try:
                req = urllib.request.Request(url, headers={"User-Agent": "SiFlux-QEMU-Builder"})
                with urllib.request.urlopen(req, timeout=180) as response, tmp.open("wb") as out:
                    shutil.copyfileobj(response, out, 1024 * 1024)
                got = digest_file(tmp)
                if got != expected:
                    raise ValueError(f"SHA-256 mismatch for {name}: got {got}, expected {expected}")
                tmp.replace(dest)
                print(f"fetched {name}")
                last_error = None
                break
            except Exception as err:  # noqa: BLE001
                last_error = err
                tmp.unlink(missing_ok=True)
                if attempt < 3:
                    time.sleep(attempt * 3)
        if last_error is not None:
            raise RuntimeError(f"Failed to fetch {name}: {last_error}") from last_error


def apply_macos_meson_fixes(src: Path) -> None:
    meson = src / "meson.build"
    text = meson.read_text(encoding="utf-8")
    old_proj = "project('qemu', ['c'],"
    new_proj = "project('qemu', ['c', 'objc'],"
    if old_proj not in text:
        raise ValueError("Expected project('qemu', ['c'], in meson.build")
    text = text.replace(old_proj, new_proj, 1)

    old_inc = "common_user_inc = []"
    new_inc = "common_user_inc = ['include', 'build']"
    if old_inc not in text:
        raise ValueError("Expected common_user_inc = [] in meson.build")
    text = text.replace(old_inc, new_inc, 1)
    meson.write_text(text, encoding="utf-8")


def prepare_sources(cache: Path, src: Path, macos: bool = False) -> None:
    cache = cache.resolve()
    src = src.resolve()
    if src.exists():
        shutil.rmtree(src)
    roms = src.parent / "roms"
    if roms.exists():
        shutil.rmtree(roms)
    src.parent.mkdir(parents=True, exist_ok=True)
    for name, digest in esp32_qemu.ARCHIVES.items():
        target = src if name == "qemu" else src / "subprojects" / name
        esp32_qemu.unpack(cache, src.parent, target.relative_to(src.parent), f"{name}.tar.gz", digest)
    sub = src / "subprojects"
    for name in esp32_qemu.ARCHIVES:
        if name.startswith("berkeley-"):
            shutil.copytree(sub / "packagefiles" / name, sub / name, dirs_exist_ok=True)
    esp32_qemu.prepare_s2(cache, src)
    subprocess.run(["patch", "--batch", "-p1", "-i", str(esp32_qemu.PATCH)], cwd=src, check=True)
    esp32_qemu.prepare_panel(src)
    if macos:
        apply_macos_meson_fixes(src)


def _normalize_tarinfo(info: tarfile.TarInfo) -> tarfile.TarInfo:
    info.uid = 0
    info.gid = 0
    info.uname = ""
    info.gname = ""
    return info


def build_source_archive(src: Path, version: str, out_dir: Path) -> Path:
    src = src.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    root_name = f"siflux-esp32-qemu-{version}-source"
    archive = out_dir / f"{root_name}.tar.xz"
    with tarfile.open(archive, "w:xz") as bundle:
        bundle.add(src, arcname=root_name, filter=_normalize_tarinfo)
    return archive


def parse_otool_deps(output: str) -> list[str]:
    deps: list[str] = []
    for line in output.splitlines()[1:]:
        line = line.strip()
        if not line:
            continue
        path = line.split(" (", 1)[0]
        if path.startswith(("/usr/lib/", "/System/")):
            continue
        deps.append(path)
    return deps


def parse_otool_rpaths(output: str) -> list[str]:
    rpaths: list[str] = []
    lines = output.splitlines()
    for i, line in enumerate(lines):
        if line.strip() == "cmd LC_RPATH":
            for follow in lines[i + 1 : i + 5]:
                m = re.match(r"^\s*path\s+(.+?)\s+\(offset\s+\d+\)$", follow)
                if m:
                    rpaths.append(m.group(1))
                    break
    return rpaths


def resolve_macos_dep(dep: str, origin_dir: Path, rpaths: list[str]) -> Path:
    if dep.startswith("@loader_path/"):
        candidate = (origin_dir / dep.removeprefix("@loader_path/")).resolve()
        if candidate.is_file():
            return candidate
    elif dep.startswith("@rpath/"):
        tail = dep.removeprefix("@rpath/")
        search = [Path(r.replace("@loader_path", str(origin_dir))) for r in rpaths]
        search.extend([origin_dir, Path("/opt/homebrew/lib"), Path("/usr/local/lib")])
        for base in search:
            candidate = (base / tail).resolve()
            if candidate.is_file():
                return candidate
    else:
        candidate = Path(dep).resolve()
        if candidate.is_file():
            return candidate
    raise RuntimeError(f"Cannot resolve macOS dylib dependency: {dep} (from {origin_dir})")


def bundle_macos_dylibs(stage: Path, binaries: list[Path]) -> list[Path]:
    lib_dir = stage / "lib"
    lib_dir.mkdir(exist_ok=True)
    copied: dict[str, Path] = {}
    # Track (path_in_stage, original_parent_dir, is_exe) so @loader_path/@rpath resolve against source locations.
    queue: list[tuple[Path, Path, bool]] = [(b, b.parent, True) for b in binaries]

    while queue:
        item, origin_dir, is_exe = queue.pop(0)
        out = subprocess.check_output(["otool", "-L", str(item)], text=True)
        rpaths = parse_otool_rpaths(subprocess.check_output(["otool", "-l", str(item)], text=True))
        for dep in parse_otool_deps(out):
            if not is_exe and dep == f"@loader_path/{item.name}":
                continue
            real = resolve_macos_dep(dep, origin_dir, rpaths)
            name = Path(dep).name
            if name not in copied:
                dest = lib_dir / name
                shutil.copyfile(real, dest)
                dest.chmod(0o644)
                subprocess.run(["install_name_tool", "-id", f"@loader_path/{name}", str(dest)], check=True)
                copied[name] = dest
                queue.append((dest, real.parent, False))
            target_ref = f"@loader_path/lib/{name}" if is_exe else f"@loader_path/{name}"
            if dep != target_ref:
                subprocess.run(["install_name_tool", "-change", dep, target_ref, str(item)], check=True)

    for dylib in copied.values():
        subprocess.run(["codesign", "--force", "--sign", "-", str(dylib)], check=True)
    for binary in binaries:
        subprocess.run(["codesign", "--force", "--sign", "-", str(binary)], check=True)

    for item, allowed_prefix in [
        *((b, "@loader_path/lib/") for b in binaries),
        *((d, "@loader_path/") for d in copied.values()),
    ]:
        out = subprocess.check_output(["otool", "-L", str(item)], text=True)
        bad = [d for d in parse_otool_deps(out) if not d.startswith(allowed_prefix)]
        if bad:
            raise RuntimeError(f"Unbundled macOS dylibs in {item.name}: {bad}")
    return sorted(copied.values())


def parse_ldd_mingw_dlls(output: str) -> tuple[list[str], list[str]]:
    mingw: list[str] = []
    missing: list[str] = []
    for line in output.splitlines():
        m = re.match(r"^\s*([^\s]+\.dll)\s*=>\s*(.+?)(?:\s+\(0x[0-9a-fA-F]+\))?$", line, re.IGNORECASE)
        if not m:
            continue
        dll, resolved = m.group(1), m.group(2).strip()
        if resolved.lower() == "not found":
            missing.append(dll)
        elif resolved.lower().startswith(("/ucrt64/bin/", "/mingw64/bin/")):
            mingw.append(dll)
    return sorted(set(mingw)), sorted(set(missing))


def resolve_mingw_bin() -> Path:
    prefix = os.environ.get("MINGW_PREFIX", "/ucrt64")
    if shutil.which("cygpath"):
        out = subprocess.check_output(["cygpath", "-w", f"{prefix}/bin"], text=True).strip()
        if out:
            return Path(out)
    return Path(sys.executable).resolve().parent


def bundle_windows_dlls(stage: Path, binaries: list[Path], mingw_bin: Path | None = None) -> list[Path]:
    if mingw_bin is None:
        mingw_bin = resolve_mingw_bin()
    bundled: dict[str, Path] = {}
    queue = list(binaries)
    while queue:
        item = queue.pop(0)
        out = subprocess.check_output(["ldd", str(item)], text=True)
        mingw, missing = parse_ldd_mingw_dlls(out)
        for dll in sorted(set(mingw + missing)):
            if dll in bundled:
                continue
            src = mingw_bin / dll
            if not src.is_file():
                raise RuntimeError(f"Missing Windows DLL for {item.name}: {dll} (searched {mingw_bin})")
            dest = stage / dll
            shutil.copyfile(src, dest)
            bundled[dll] = dest
            queue.append(dest)
    return sorted(bundled.values())


def package_bundle(
    target: str,
    version: str,
    src: Path,
    build: Path,
    out_dir: Path,
    bundle_libs: bool = True,
) -> Path:
    if target not in TARGETS:
        raise ValueError(f"Unsupported target: {target}")
    src = src.resolve()
    build = build.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    is_win = target == "windows-x86_64"
    exe = ".exe" if is_win else ""

    with tempfile.TemporaryDirectory(prefix="siflux-qemu-pkg-") as tmp:
        stage = Path(tmp) / "esp-panel"
        stage.mkdir()

        hashes: dict[str, object] = {
            "patch": digest_file(esp32_qemu.PATCH),
            "panel": digest_file(esp32_qemu.PANEL),
            "s2_machine": digest_file(esp32_qemu.S2_MACHINE),
            "sources": esp32_qemu.ARCHIVES,
            "rom_archive": esp32_qemu.S2_ARCHIVE,
        }

        binaries: list[Path] = []
        for prog in esp32_qemu.PROGRAMS:
            name = prog + exe
            dest = stage / name
            shutil.copyfile(build / name, dest)
            if not is_win:
                dest.chmod(0o755)
            binaries.append(dest)

        for rom in [*esp32_qemu.ROMS, esp32_qemu.S2_ROM]:
            dest = stage / rom
            shutil.copyfile(src / "pc-bios" / rom, dest)
            dest.chmod(0o644)
            hashes[rom] = digest_file(dest)

        bundled_libs: list[Path] = []
        if bundle_libs and target == "macos-arm64":
            bundled_libs = bundle_macos_dylibs(stage, binaries)
        elif bundle_libs and is_win and shutil.which("ldd"):
            bundled_libs = bundle_windows_dlls(stage, binaries)

        for dest in binaries:
            hashes[dest.name] = digest_file(dest)
        if bundled_libs:
            hashes["libs"] = {
                lib.relative_to(stage).as_posix(): digest_file(lib) for lib in bundled_libs
            }

        copying = src / "COPYING"
        if copying.is_file():
            shutil.copyfile(copying, stage / "COPYING")
        rom_license = src.parent / "roms" / "LICENSE"
        if rom_license.is_file():
            shutil.copyfile(rom_license, stage / "ROM-LICENSE")

        (stage / "ready.json").write_text(
            json.dumps(hashes, separators=(",", ":"), sort_keys=True),
            encoding="utf-8",
        )

        stem = f"siflux-esp32-qemu-{version}-{target}"
        if is_win:
            archive = out_dir / f"{stem}.zip"
            with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
                for path in sorted(stage.rglob("*")):
                    if path.is_file():
                        zf.write(path, path.relative_to(stage.parent).as_posix())
            return archive

        archive = out_dir / f"{stem}.tar.gz"
        with tarfile.open(archive, "w:gz") as tf:
            for path in sorted(stage.rglob("*")):
                info = tf.gettarinfo(path, arcname=path.relative_to(stage.parent).as_posix())
                info = _normalize_tarinfo(info)
                if path.is_file():
                    info.mode = 0o755 if (path.stat().st_mode & stat.S_IXUSR) else 0o644
                    with path.open("rb") as stream:
                        tf.addfile(info, stream)
                elif path.is_dir():
                    info.mode = 0o755
                    tf.addfile(info)
        return archive


def write_checksums(dist_dir: Path, output: Path) -> None:
    files = sorted(
        p for p in dist_dir.iterdir()
        if p.is_file() and p.name != output.name
    )
    lines = [f"{digest_file(p)}  {p.name}" for p in files]
    output.write_text("\n".join(lines) + "\n", encoding="utf-8")


def write_notes(version: str, commit: str, repository: str, dist_dir: Path, output: Path) -> None:
    entries: dict[str, dict[str, object]] = {}
    for target in TARGETS:
        ext = ".zip" if target == "windows-x86_64" else ".tar.gz"
        candidate = dist_dir / f"siflux-esp32-qemu-{version}-{target}{ext}"
        if candidate.is_file():
            entries[target] = {
                "file": candidate.name,
                "size": candidate.stat().st_size,
                "sha256": digest_file(candidate),
            }
    lines = [
        f"Patched Espressif QEMU 9.2.2-20261109 simulator builds for SiFlux (`{version}`).",
        "",
        f"- Built from commit `{commit}` in `{repository}`.",
        "- Includes the corresponding patched source archive (`*-source.tar.xz`) under GPL-2.0-or-later.",
        "- ESP32-S2 ROM derived from `esp-rom-elfs` 20241011 (Apache-2.0).",
        "",
        "### Archive metadata",
        "",
        "```json",
        json.dumps(entries, indent=2),
        "```",
        "",
    ]
    output.write_text("\n".join(lines), encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_fetch = sub.add_parser("fetch")
    p_fetch.add_argument("--cache", type=Path, required=True)

    p_prep = sub.add_parser("prepare")
    p_prep.add_argument("--cache", type=Path, required=True)
    p_prep.add_argument("--src", type=Path, required=True)
    p_prep.add_argument("--macos", action="store_true")

    p_src = sub.add_parser("source-archive")
    p_src.add_argument("--src", type=Path, required=True)
    p_src.add_argument("--version", required=True)
    p_src.add_argument("--out-dir", type=Path, required=True)

    p_pkg = sub.add_parser("package")
    p_pkg.add_argument("--target", choices=TARGETS, required=True)
    p_pkg.add_argument("--version", required=True)
    p_pkg.add_argument("--src", type=Path, required=True)
    p_pkg.add_argument("--build", type=Path, required=True)
    p_pkg.add_argument("--out-dir", type=Path, required=True)

    p_sum = sub.add_parser("checksums")
    p_sum.add_argument("--dist-dir", type=Path, required=True)
    p_sum.add_argument("--output", type=Path, required=True)

    p_notes = sub.add_parser("notes")
    p_notes.add_argument("--version", required=True)
    p_notes.add_argument("--commit", required=True)
    p_notes.add_argument("--repository", required=True)
    p_notes.add_argument("--dist-dir", type=Path, required=True)
    p_notes.add_argument("--output", type=Path, required=True)

    args = parser.parse_args(argv)
    if args.cmd == "fetch":
        fetch_sources(args.cache)
    elif args.cmd == "prepare":
        prepare_sources(args.cache, args.src, macos=args.macos)
    elif args.cmd == "source-archive":
        print(build_source_archive(args.src, args.version, args.out_dir))
    elif args.cmd == "package":
        print(package_bundle(args.target, args.version, args.src, args.build, args.out_dir))
    elif args.cmd == "checksums":
        write_checksums(args.dist_dir, args.output)
    elif args.cmd == "notes":
        write_notes(args.version, args.commit, args.repository, args.dist_dir, args.output)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
