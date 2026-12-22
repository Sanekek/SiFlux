"""Explicit offline ESP32 add-on for a private Linux SiFlux installation."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import sys
import tarfile
import tempfile
import zipfile


def unpack(cache, packages, target, name, digest):
    source = cache / name
    if source.resolve() != source or not source.is_file():
        raise ValueError(f"Missing or linked cached archive: {name}")
    # Verify a private copy before opening the archive. Only fixed, pinned inputs.
    with tempfile.TemporaryDirectory(dir=packages) as temp:
        archive = Path(temp) / name
        if source.stat().st_size > 600_000_000:
            raise ValueError(f"Oversized archive: {name}")
        shutil.copyfile(source, archive)
        with archive.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
                raise ValueError(f"Unexpected SHA-256 for {name}")
        scratch = Path(temp) / "extract"
        if name.endswith(".zip"):
            with zipfile.ZipFile(archive) as bundle:
                bundle.extractall(scratch)
        else:
            with tarfile.open(archive) as bundle:
                bundle.extractall(scratch, filter="data")
        entries = list(scratch.iterdir())
        folder = entries[0] if len(entries) == 1 and entries[0].is_dir() else scratch
        dest = packages / target
        dest.parent.mkdir(parents=True, exist_ok=True)
        folder.rename(dest)


def install(root, cache):
    if not re.fullmatch(r"/[a-zA-Z0-9_./+-]+", str(root)) or root.resolve() != root:
        raise ValueError("ESP32 shell recipes need a simple absolute tool path without links or spaces")
    meta = root.stat()
    if meta.st_uid != os.geteuid() or stat.S_IMODE(meta.st_mode) & 0o077 or not (root / "ready").is_file():
        raise ValueError("Set up the private SiFlux Uno tools first")
    fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        dest = root / "esp32"
        if os.path.lexists(dest):
            raise ValueError("ESP32 destination already exists")
        tools = Path(__file__).parent
        builtin = json.loads((tools / "archives.json").read_bytes())["linux"]
        pins = (tools / "esp32-archives.json").read_bytes()
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            stage = Path(tmp) / "esp32"
            data = stage / "data"
            packages = data / "packages"
            packages.mkdir(parents=True)
            for pin in builtin:
                target = pin["to"].removeprefix("data/packages/")
                if target.startswith("builtin/"):
                    unpack(cache, packages, target, pin["path"].rsplit("/", 1)[1], pin["sha256"])
            for target, name, digest in json.loads(pins):
                print(f"Checking and extracting {name}", file=sys.stderr, flush=True)
                unpack(cache, packages, "esp32/" + target, name, digest)
            (data / "package_index.json").write_text('{"packages":[]}')
            (data / "library_index.json").write_text('{"libraries":[]}')
            (stage / "archives.json").write_bytes(pins)
            stage.rename(dest)
    finally:
        os.close(fd)


if __name__ == "__main__":
    if sys.platform != "linux" or platform.machine() != "x86_64":
        sys.exit("ESP32 setup requires Linux x86-64")
    os.umask(0o077)
    default = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share") / "SiFlux/Uno"
    try:
        install(Path(os.getenv("SIFLUX_TOOLS", default)),
                Path(os.getenv("ARDUINO_ARCHIVES", Path.home() / ".arduino15/staging/packages")))
    except (OSError, ValueError, tarfile.TarError, zipfile.BadZipFile) as error:
        sys.exit(str(error))
