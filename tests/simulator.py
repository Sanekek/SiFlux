"""Run the ignored simulator tests against disposable copies of the installed tools.

    python3 tests/simulator.py [avr|esp32|code] [NAME_FILTER]

Real compilers and simulators run offline. The installation itself is only read."""
import concurrent.futures
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
JOBS = 3
SKIP = {"desktop-history", "runs", "avr-wiring", "esp-wiring"}


def wanted(kind, name_filter):
    pattern = re.compile(rf'#\[ignore = "simulator {kind}: [^"]*"\](?:\s*#\[[^\n]*\])*\s*(?:pub )?fn (\w+)')
    names = set()
    for folder in ("src", "rust-ui/src", "tests"):
        for path in (BASE / folder).rglob("*.rs"):
            names.update(pattern.findall(path.read_text(encoding="utf-8")))
    return {name for name in names if name_filter in name}


def binaries():
    build = subprocess.run(["cargo", "test", "--workspace", "--locked", "--offline", "--no-run",
                            "--message-format=json"], cwd=BASE, stdout=subprocess.PIPE, check=True)
    for line in build.stdout.splitlines():
        message = json.loads(line)
        if message.get("executable") and message["profile"]["test"]:
            yield message["executable"], Path(message["manifest_path"]).parent


def tests(names):
    for binary, folder in binaries():
        listing = subprocess.run([binary, "--list", "--ignored"], capture_output=True, text=True, check=True)
        for line in listing.stdout.splitlines():
            name = line.removesuffix(": test")
            if name != line and name.split("::")[-1] in names:
                yield binary, folder, name


def installation():
    if sys.platform == "win32":
        data = os.environ["LOCALAPPDATA"]
    elif sys.platform == "darwin":
        data = Path.home() / "Library/Application Support"
    else:
        data = os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share"
    default = Path(data) / "SiFlux/Uno"
    source = Path(os.environ.get("SIFLUX_TOOLS", default)).resolve()
    if not (source / "ready").is_file():
        raise SystemExit(f"No complete installation at {source}. See docs/setup.md.")
    return source


def clone(source, target, kind):
    target.mkdir(mode=0o700)
    items = [p for p in source.iterdir() if p.name not in SKIP and (kind != "avr" or not p.name.startswith("esp"))]
    if sys.platform == "linux":
        # Copy-on-write where the filesystem has it, so a multi-gigabyte tool folder costs nothing.
        subprocess.run(["cp", "-a", "--reflink=auto", *items, target], check=True)
        return
    for item in items:
        if item.is_dir():
            shutil.copytree(item, target / item.name, symlinks=True)
        else:
            shutil.copy2(item, target)


def main():
    kind = sys.argv[1] if len(sys.argv) > 1 else "avr"
    if kind not in ("avr", "esp32", "code"):
        raise SystemExit(__doc__)
    source = installation()
    queue = list(tests(wanted(kind, sys.argv[2] if len(sys.argv) > 2 else "")))
    if not queue:
        raise SystemExit("No matching tests")
    # Unwind on kill, so the copies are removed.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("Stopped"))
    # Beside the installation, because copy-on-write works only within one filesystem.
    with tempfile.TemporaryDirectory(dir=source.parent, prefix=".test-") as scratch:
        free = [Path(scratch).resolve() / str(i) for i in range(min(JOBS, len(queue)))]
        for root in free:
            clone(source, root, kind)

        def run(test):
            binary, folder, name = test
            root = free.pop()
            try:
                result = subprocess.run([binary, name, "--exact", "--ignored", "--nocapture"], cwd=folder,
                                        env=os.environ | {"SIFLUX_TOOLS": str(root)}, stdin=subprocess.DEVNULL,
                                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            finally:
                free.append(root)
            print("ok    " if result.returncode == 0 else "FAILED", name, flush=True)
            return result.returncode, name, result.stdout

        with concurrent.futures.ThreadPoolExecutor(len(free)) as pool:
            failed = [r for r in pool.map(run, queue) if r[0]]
    for _, name, output in failed:
        print(f"\n--- {name}\n{output[-6000:]}")
    print(f"{len(queue) - len(failed)} passed, {len(failed)} failed")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
