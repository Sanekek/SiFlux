"""Decide which CI jobs a change needs.

Reads NUL-separated changed paths (from `git diff --name-only --no-renames -z`)
and prints `key=true|false` lines for `$GITHUB_OUTPUT`.

Fails open: if no paths are given or `--full` is set (pushes to master and
manual dispatches), every job runs.
"""
import argparse
from pathlib import Path
import sys

DOCS_EXACT = {"LICENSE", ".gitignore", ".ignore", "AGENTS.md", "README.md"}


def is_doc_only(path: str) -> bool:
    return path.startswith("docs/") or path.endswith(".md") or path in DOCS_EXACT


def affects_esp8266(path: str) -> bool:
    """Whether a path can affect the 7 ESP8266 sketch tests in embedded-lab."""
    if is_doc_only(path):
        return False
    if path.startswith(("src/", ".github/", "rust-ui/src/setup/")):
        return True
    return path in {
        "Cargo.toml",
        "Cargo.lock",
        "rust-ui/Cargo.toml",
        "rust-ui/src/setup.rs",
        "fixtures/esp8266-web.ino",
        "tools/archives.json",
        "tools/esp8266-archives.json",
        "tests/simulator.py",
    }


def affects_avr(path: str) -> bool:
    """Whether a path can affect the 120 AVR engine sketch tests in embedded-lab.

    The 3 GUI AVR sketch tests in `siflux` run inside `checks` whenever `rust` is true.
    """
    if is_doc_only(path):
        return False
    if path.startswith(("src/", "avr/", "fixtures/", ".github/", "rust-ui/src/setup/")):
        return True
    return path in {
        "Cargo.toml",
        "Cargo.lock",
        "rust-ui/Cargo.toml",
        "rust-ui/src/setup.rs",
        "tools/archives.json",
        "tests/checks.rs",
        "tests/simulator.py",
    } or path.startswith("tests/recorded/")


def classify(paths: list[str], full: bool = False) -> dict[str, bool]:
    if full or not paths:
        return {"rust": True, "avr": True, "esp8266": True}
    cleaned = [p.strip("/") for p in paths if p.strip("/")]
    if not cleaned:
        return {"rust": True, "avr": True, "esp8266": True}
    rust = any(not is_doc_only(p) for p in cleaned)
    avr = rust and any(affects_avr(p) for p in cleaned)
    esp8266 = rust and any(affects_esp8266(p) for p in cleaned)
    return {"rust": rust, "avr": avr, "esp8266": esp8266}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--paths", type=Path, help="file with NUL-separated changed paths")
    parser.add_argument("--full", action="store_true", help="always enable every job")
    args = parser.parse_args(argv)
    paths: list[str] = []
    if args.paths is not None and args.paths.is_file():
        raw = args.paths.read_bytes()
        paths = [entry.decode("utf-8", "replace") for entry in raw.split(b"\0") if entry]
    result = classify(paths, full=args.full)
    for key, value in result.items():
        print(f"{key}={'true' if value else 'false'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
