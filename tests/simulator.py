"""Run the ignored simulator tests against disposable copies of the installed tools.

    python3 tests/simulator.py [avr|esp32|esp8266|code] [NAME_FILTER] [--part 1/3]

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
import threading
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
JOBS = 3
# What the names of folders start with that a kind of tests leaves alone.
OTHER = {"avr": ("esp",), "esp32": ("esp8266",), "esp8266": ("esp32", "esp-"), "code": ()}
SKIP = {"cores", "desktop-history", "runs", "avr-wiring", "esp-wiring"}


PACKAGE_FOLDERS = {
    "embedded-lab": ("src", "tests"),
    "siflux": ("rust-ui/src",),
}


def wanted(kind, packages=None):
    pattern = re.compile(rf'#\[ignore = "simulator {kind}: [^"]*"\](?:\s*#\[[^\n]*\])*\s*(?:pub )?fn (\w+)')
    names = set()
    needed = []
    for pkg in packages or tuple(PACKAGE_FOLDERS):
        found = set()
        for folder in PACKAGE_FOLDERS[pkg]:
            for path in (BASE / folder).rglob("*.rs"):
                found.update(pattern.findall(path.read_text(encoding="utf-8")))
        if found:
            needed.append(pkg)
            names.update(found)
    return names, needed


def binaries(packages):
    args = [flag for pkg in packages for flag in ("-p", pkg)]
    build = subprocess.run(["cargo", "test", *args, "--locked", "--offline", "--no-run",
                            "--message-format=json"], cwd=BASE, stdout=subprocess.PIPE, check=True)
    for line in build.stdout.splitlines():
        message = json.loads(line)
        if message.get("executable") and message["profile"]["test"]:
            yield message["executable"], Path(message["manifest_path"]).parent


def tests(names, packages):
    for binary, folder in binaries(packages):
        listing = subprocess.run([binary, "--list", "--ignored"], capture_output=True, text=True, check=True)
        for line in listing.stdout.splitlines():
            name = line.removesuffix(": test")
            if name != line and name.split("::")[-1] in names:
                yield binary, folder, name


def grouped(found):
    """Tests of one board stay together, so that only the first of them compiles its core."""
    groups = {}
    # Cargo lists the binaries in any order, but all computers have to split the tests alike.
    for binary, folder, name in sorted(found, key=lambda test: (test[1], test[2]), reverse=True):
        board = name.rpartition("::")[0] if "::boards::" in name else None
        groups.setdefault((folder, board or name), []).append((binary, folder, name))
    # Run tests that expect build failures last within a board group so a passing build warms the core cache first.
    for group in groups.values():
        group.sort(key=lambda test: ("does_not_build" in test[2], test[2]))
    # The boards take about equally long. They come last, so that no slow test runs alone at the end.
    return sorted(groups.values(), key=lambda group: "::boards::" in group[0][2])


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
    # The tests of a kind need no tools for other boards. Those of the code helper need all of them.
    items = [p for p in source.iterdir() if p.name not in SKIP and not p.name.startswith(OTHER[kind])]
    if not items:
        return
    if sys.platform == "linux":
        # Copy-on-write where the filesystem has it, so a multi-gigabyte tool folder costs nothing.
        subprocess.run(["cp", "-a", "--reflink=auto", *items, target], check=True)
        return
    if sys.platform == "darwin":
        # APFS copy-on-write clone avoids copying thousands of compiler files byte-for-byte.
        if subprocess.run(["cp", "-a", "-c", *items, target], stderr=subprocess.DEVNULL).returncode == 0:
            return
        shutil.rmtree(target)
        target.mkdir(mode=0o700)
    if sys.platform == "win32":
        # Multi-threaded directory copies cut NTFS overhead across thousands of tiny toolchain files.
        for item in items:
            if item.is_dir():
                result = subprocess.run(
                    ["robocopy", str(item), str(target / item.name), "/E", "/MT:16", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
                if result.returncode >= 8:
                    shutil.copytree(item, target / item.name, symlinks=True, dirs_exist_ok=True)
            else:
                shutil.copy2(item, target)
        return
    for item in items:
        if item.is_dir():
            shutil.copytree(item, target / item.name, symlinks=True)
        else:
            shutil.copy2(item, target)


def run_test(test, root):
    binary, folder, name = test
    start = time.monotonic()
    result = subprocess.run([binary, name, "--exact", "--ignored", "--nocapture"], cwd=folder,
                            env=os.environ | {"SIFLUX_TOOLS": str(root)}, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    verdict = "ok    " if result.returncode == 0 else "FAILED"
    print(f"{verdict} {time.monotonic() - start:5.1f} s  {name}", flush=True)
    return result.returncode, name, result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("kind", nargs="?", choices=("avr", "esp32", "esp8266", "code"), default="avr")
    parser.add_argument("name_filter", nargs="?", default="")
    parser.add_argument("--part", type=part, default=(1, 1))
    parser.add_argument("--package", choices=tuple(PACKAGE_FOLDERS), action="append",
                        help="limit to simulator tests in the given workspace package(s)")
    options = parser.parse_args()
    kind, (number, parts) = options.kind, options.part
    source = installation()
    names, packages = wanted(kind, options.package)
    found = [test for test in tests(names, packages) if options.name_filter in test[2]] if packages else []
    # Neighbours are often alike and slow, so they go to different parts.
    queue = grouped(found)[number - 1 :: parts]
    if not queue:
        raise SystemExit("No matching tests")
    # Unwind on kill, so the copies are removed.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("Stopped"))
    # Beside the installation, because copy-on-write works only within one filesystem. Windows has none, and
    # its limit for the length of a path needs a short folder.
    place = {"prefix": "t"} if sys.platform == "win32" else {"dir": source.parent, "prefix": ".test-"}
    with tempfile.TemporaryDirectory(**place) as scratch:
        free = [Path(scratch).resolve() / str(i) for i in range(min(JOBS, len(queue)))]
        for root in free:
            clone(source, root, kind)

        stopped = threading.Event()

        def run(group):
            root = free.pop()
            try:
                return [run_test(test, root) for test in group if not stopped.is_set()]
            finally:
                free.append(root)

        with concurrent.futures.ThreadPoolExecutor(len(free)) as pool:
            try:
                results = [result for group in pool.map(run, queue) for result in group]
            finally:
                # When interrupted, no other test of a board starts.
                stopped.set()
    failed = [result for result in results if result[0]]
    for _, name, output in failed:
        print(f"\n--- {name}\n{output[-6000:]}")
    print(f"{len(results) - len(failed)} passed, {len(failed)} failed")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
