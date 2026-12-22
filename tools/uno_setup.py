"""Explicit Linux desktop setup. Only pinned inputs may reach the offline installer."""
from contextlib import contextmanager
import fcntl
import hashlib
import http.client
import os
from pathlib import Path
import shutil
import signal
import stat
import sys
import tarfile
import tempfile

CLI_ARCHIVE = "arduino-cli_1.6.0_Linux_64bit.tar.gz"
CLI_HASH = "321ee249f44c78053234fec0f36101092bc6021bf24939e15e0cc2449c5ed250"
ARDUINO = "downloads.arduino.cc"


def report(message):
    print(message, file=sys.stderr, flush=True)


def copy_checked(source, path, expected, limit):
    digest = hashlib.sha256()
    with path.open("xb") as output:
        while block := source.read(128 * 1024):
            limit -= len(block)
            if limit < 0:
                raise ValueError(f"{path.name} exceeds its size limit")
            digest.update(block)
            output.write(block)
    if digest.hexdigest() != expected:
        raise ValueError(f"Checksum mismatch for {path.name}")


def download(host, route, path, expected, limit):
    report(f"Downloading {path.name}…")
    connection = http.client.HTTPSConnection(host, timeout=30)
    try:
        connection.request("GET", route)
        with connection.getresponse() as response:
            if response.status != 200:
                raise ValueError(f"HTTP {response.status} from {host} for {path.name}")
            copy_checked(response, path, expected, limit)
    except (OSError, http.client.HTTPException) as error:
        raise ValueError(f"Could not get {path.name} from {host}. Check your connection. {error}") from error
    finally:
        connection.close()


def reuse(source, path, expected, limit):
    try:
        fd = os.open(source, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
        with os.fdopen(fd, "rb") as stream:
            if not stat.S_ISREG(os.fstat(fd).st_mode):
                return False
            copy_checked(stream, path, expected, limit)
        return True
    except (OSError, ValueError):
        path.unlink(missing_ok=True)
        return False


@contextmanager
def archive_folder(path):
    if path is None:
        yield None
        return
    path = Path(path)
    if not path.is_absolute() or ".." in path.parts:
        raise ValueError("Choose an absolute offline folder without ..")
    flags = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY
    fd = os.open("/", flags)
    try:
        for part in path.parts[1:]:
            child = os.open(part, flags, dir_fd=fd)
            os.close(fd)
            fd = child
        yield fd
    finally:
        os.close(fd)


def obtain(local, host, route, path, expected, limit):
    if local is None:
        return download(host, route, path, expected, limit)
    report(f"Checking {path.name}…")
    fd = os.open(path.name, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=local)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError(f"Expected a regular file for {path.name}")
        with os.fdopen(fd, "rb", closefd=False) as stream:
            copy_checked(stream, path, expected, limit)
    finally:
        os.close(fd)


def simulator_source(folder, simavr, simavr_sha, *, local):
    simulator = folder / "simavr-1.7.tar.gz"
    if local is not None or not reuse(simavr, simulator, simavr_sha, 3322387):
        obtain(local, "codeload.github.com", "/buserror/simavr/tar.gz/refs/tags/v1.7",
                 simulator, simavr_sha, 3322387)
    return simulator


def inputs(folder, cli, cli_sha, simavr, simavr_sha, staging, archives, *, local):
    report("Checking local Arduino and simulator files…")
    binary = folder / "arduino-cli"
    if local is not None or not reuse(cli, binary, cli_sha, 64 << 20):
        archive = folder / CLI_ARCHIVE
        obtain(local, ARDUINO, "/arduino-cli/" + CLI_ARCHIVE, archive, CLI_HASH, 20111675)
        with tarfile.open(archive, "r:gz") as bundle:
            member = bundle.getmember("arduino-cli")
            if not member.isfile():
                raise ValueError("Invalid Arduino CLI package")
            with bundle.extractfile(member) as stream:
                copy_checked(stream, binary, cli_sha, 64 << 20)
    simulator = simulator_source(folder, simavr, simavr_sha, local=local)
    for target, name, sha in archives:
        if local is None and reuse(staging / name, folder / name, sha, 40 << 20):
            continue
        tool = target.split("/")[-2]
        route = "/tools/"
        if tool == "avr":
            route = "/cores/staging/"
        elif tool.endswith("-discovery"):
            route = f"/discovery/{tool}/"
        elif tool == "serial-monitor":
            route = "/monitor/serial-monitor/"
        obtain(local, ARDUINO, route + name, folder / name, sha, 40 << 20)
    return binary, simulator


def setup(destination, install, *sources, update=False, offline=None):
    """Build in a private folder, then publish by rename: a new installation, or new worker
    folders inside an existing one. Existing files are never replaced."""
    parent = destination if update else destination.parent
    if not update:
        parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    elif parent.stat().st_mode & 0o077 or not (parent / "ready").is_file() or (parent / "ready").is_symlink():
        raise ValueError("Update requires a private, complete Uno folder.")
    info = parent.stat()
    if parent.resolve() != parent or info.st_uid != os.getuid() or info.st_mode & 0o022:
        raise ValueError("Choose an owned tools parent without links or group/other write access.")
    fd = os.open(parent, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("Another setup is running. Wait for it to finish.") from None
        if not update and os.path.lexists(destination):
            raise ValueError(f"{destination} already exists. Choose a fresh SIFLUX_TOOLS or restore the installation.")
        with archive_folder(offline) as local, tempfile.TemporaryDirectory(dir=parent, prefix=".uno-") as scratch:
            folder = Path(scratch)
            built = folder / "Uno"
            if update:
                simulator = simulator_source(folder, *sources, local=local)
                report("Building the updated simulator…")
                install(built, simulator)
                moves = [(path, destination / path.name) for path in sorted(built.iterdir())]
            else:
                binary, simulator = inputs(folder, *sources, local=local)
                report("Building the simulator and installing Arduino tools…")
                install(built, binary, simulator, folder)
                moves = [(built, destination)]
            if any(os.path.lexists(target) for _, target in moves):
                raise ValueError("Tools appeared during setup. Existing files were preserved.")
            for path, target in moves:
                path.rename(target)
    finally:
        os.close(fd)


def stop(signum, frame):
    raise SystemExit("Setup cancelled." if signum == signal.SIGTERM else "Setup timed out. Try again.")


def main(*args, update=False):
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGALRM, stop)
    signal.alarm(600)
    if not shutil.which("cc") or not Path("/usr/bin/unshare").is_file():
        raise SystemExit("Install the system C compiler and util-linux before setting up Uno tools.")
    try:
        setup(*args, update=update, offline=os.environ.get("SIFLUX_OFFLINE_DIR"))
    except Exception as error:
        raise SystemExit(f"Setup failed. {error}") from error
