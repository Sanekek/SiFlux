"""Offline setup of the Arduino AVR compiler from pinned archives. The desktop passes --desktop-install."""
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
WINDOWS = sys.platform == "win32"
LINUX = sys.platform == "linux"
EXE = ".exe" if WINDOWS else ""
CLI_SHA = "5897b56f5eac106e60c902d6444f2923e918885aaeb119fc4b44ff9db5003ba8"


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify(path, expected):
    if digest(path) != expected:
        raise SystemExit(f"Unexpected SHA-256 for {path.name}")


def build_guard(root):
    """Compile the program that ends a build together with SiFlux where the system cannot."""
    static = ["-static", "-municode"] if WINDOWS else []
    guard = root / ("guard" + EXE)
    try:
        subprocess.run(["gcc" if WINDOWS else "cc", "-std=gnu11", "-O2", *static, TOOLS / "guard.c", "-o", guard],
                       stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
                       check=True)
    except subprocess.CalledProcessError as error:
        raise SystemExit(error.stdout[-8192:].decode(errors="replace")) from error
    return {"guard_source": digest(TOOLS / "guard.c"), "guard_binary": digest(guard)}


def install(root, cli, staging, archives, cli_sha):
    """Create a complete tool folder. `ready` is written last."""
    root.mkdir(mode=0o700, parents=True)
    ready = {"arduino_cli": cli_sha} | ({} if LINUX else build_guard(root))
    private_cli = root / ("arduino-cli" + EXE)
    shutil.copyfile(cli, private_cli)
    verify(private_cli, cli_sha)
    private_cli.chmod(0o700)
    if not LINUX:
        info = subprocess.run([private_cli, "version", "--format", "json"],
                              capture_output=True, check=True, timeout=10)
        version = json.loads(info.stdout)
        if version["VersionString"] != "1.6.0" or not version["Commit"].startswith("50a0e80da"):
            raise SystemExit("Expected Arduino CLI 1.6.0 50a0e80da")
    packages = root / "data/packages"
    for target, name, sha in archives:
        archive = root / name
        shutil.copyfile(staging / name, archive)
        verify(archive, sha)
        scratch = root / "extract"
        if archive.suffix == ".zip":
            with zipfile.ZipFile(archive) as source:
                source.extractall(scratch)
        else:
            with tarfile.open(archive) as source:
                source.extractall(scratch, filter="data")
        entries = list(scratch.iterdir())
        folder = entries[0] if len(entries) == 1 and entries[0].is_dir() else scratch
        if sys.platform == "darwin" and target.endswith("/5.8-arduino11"):
            (folder / "ctags").chmod(0o700)
        (packages / target).parent.mkdir(parents=True, exist_ok=True)
        folder.rename(packages / target)
        if scratch.exists():
            scratch.rmdir()
        archive.unlink()

    # No installable packages, third-party indexes, user libraries or uploader.
    (root / "data/package_index.json").write_text('{"packages":[]}')
    (root / "data/library_index.json").write_text('{"libraries":[]}')
    (root / "ready").write_text(json.dumps(ready))


def main():
    os.umask(0o077)
    host = (sys.platform, platform.machine().lower())
    if host not in {("linux", "x86_64"), ("darwin", "arm64"), ("win32", "amd64")}:
        raise SystemExit(f"Unsupported host {host}")
    if not LINUX and os.environ.get("SIFLUX_DISCONNECTED") != "1":
        raise SystemExit("Disconnect this host from the network first, then set SIFLUX_DISCONNECTED=1")
    if not LINUX and "SIFLUX_TOOLS" not in os.environ:
        raise SystemExit("Set SIFLUX_TOOLS to a new private folder")
    mode = sys.argv[1:]
    if mode and not (LINUX and mode == ["--desktop-install"]):
        raise SystemExit("Usage: python3 tools/provision.py")
    default = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share") / "SiFlux/Uno"
    root = Path(os.environ.get("SIFLUX_TOOLS", default))
    if not root.is_absolute() or root.resolve() != root:
        raise SystemExit("Use an absolute SIFLUX_TOOLS path without symlinks")
    if root.exists():
        raise SystemExit(f"Tools directory already exists at {root}. Choose a fresh SIFLUX_TOOLS.")
    staging = Path(os.environ.get("ARDUINO_ARCHIVES", Path.home() / ".arduino15/staging/packages"))
    cli = Path(os.environ.get("ARDUINO_CLI", "/opt/arduino-ide/resources/app/lib/backend/resources/arduino-cli"))
    pins = json.loads((TOOLS / "archives.json").read_bytes())
    archives = pins["common"] + pins[sys.platform]
    cli_sha = CLI_SHA if LINUX else os.environ["ARDUINO_CLI_SHA256"]

    def complete(folder, *sources):
        install(folder, *sources, archives, cli_sha)

    if not mode:
        complete(root, cli, staging)
        return
    # The desktop runs this file from a private copy, which is not on the isolated import path.
    sys.path.insert(0, str(TOOLS))
    import uno_setup
    uno_setup.main(root, complete, cli, cli_sha, staging, archives)


if __name__ == "__main__":
    main()
