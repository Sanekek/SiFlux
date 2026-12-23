"""Run the ignored simulator tests against disposable copies of the installed tools.

    python3 tests/simulator.py [avr|esp32|code] [NAME_FILTER] [--part 1/3]

Several computers can share the tests: each one runs another part of them. Real compilers and simulators run offline. The installation itself is only read."""
import argparse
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
SKIP = {"cores", "desktop-history", "runs", "avr-wiring", "esp-wiring"}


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


def part(text):
    match = re.fullmatch(r"([1-9]\d?)/([1-9]\d?)", text)
    if not match or int(match[1]) > int(match[2]):
        raise argparse.ArgumentTypeError("use 1/3, 2/3 or 3/3 for three parts")
    return int(match[1]), int(match[2])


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
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("kind", nargs="?", choices=("avr", "esp32", "code"), default="avr")
    parser.add_argument("name_filter", nargs="?", default="")
    parser.add_argument("--part", type=part, default=(1, 1))
    options = parser.parse_args()
    kind, (number, parts) = options.kind, options.part
    source = installation()
    # Cargo lists the binaries in any order, but all computers have to split the tests alike.
    # The names of the slowest AVR tests come last. They start first, so that none runs alone at the end.
    queue = sorted(tests(wanted(kind, options.name_filter)), key=lambda test: (test[1], test[2]), reverse=True)
    # Neighbours are often alike and slow, so they go to different parts.
    queue = queue[number - 1 :: parts]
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
