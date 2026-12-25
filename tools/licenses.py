"""Write THIRD-PARTY-LICENSES.txt: the software inside SiFlux on every system, with its license texts.

    python3 tools/licenses.py           # after a change of Cargo.lock
    python3 tools/licenses.py --check   # fails if the file is out of date

Reads the packages that Cargo has downloaded. If some are missing, run `cargo fetch --locked`.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
OUT = BASE / "THIRD-PARTY-LICENSES.txt"
OWN = BASE / "tools/licenses"
SYSTEMS = ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin")
# These only run during a build, but SiFlux contains the code that they write.
GENERATORS = {"gl_generator", "khronos_api"}

# Licenses that go together with the GPL, the preferred ones first, and words that their texts have.
# Before adding one, check that it goes together with GPL-3.0-or-later.
LICENSES = {
    "MIT": "Permission is hereby granted, free of charge, to any person obtaining",
    "ISC": "Permission to use, copy, modify, and",
    "Zlib": "This software is provided 'as-is'",
    "BSD-3-Clause": "Redistributions of source code must retain",
    "BSD-2-Clause": "Redistributions of source code must retain",
    "bzip2-1.0.6": "Redistribution and use in source and binary forms",
    "BSL-1.0": "Boost Software License",
    "Unicode-3.0": "UNICODE LICENSE V3",
    "OFL-1.1": "SIL OPEN FONT LICENSE",
    "Ubuntu-font-1.0": "UBUNTU FONT LICENCE",
    "Apache-2.0": "Apache License Version 2.0, January 2004",
    "Apache-2.0 WITH LLVM-exception": "LLVM Exceptions to the Apache 2.0 License",
    "LGPL-2.1-or-later": "GNU LESSER GENERAL PUBLIC LICENSE Version 2.1, February 1999",
    "MIT-CMU": "By obtaining, using, and/or copying this software",
    "W3C-20150513": "By obtaining and/or copying this work, you (the licensee) agree",
    "0BSD": "Permission to use, copy, modify, and/or distribute",
    "Unlicense": "This is free and unencumbered software",
}
# How the file of a license that was not chosen is called.
HINTS = {"MIT": "mit", "ISC": "isc", "Zlib": "zlib", "Apache-2.0": "apache", "0BSD": "0bsd", "Unlicense": "unlicense"}
HINTS |= {"BSD-3-Clause": "bsd", "BSD-2-Clause": "bsd", "Apache-2.0 WITH LLVM-exception": "llvm"}

# Packages that contain files of others under more licenses than they name.
MORE = {
    "cursor-icon": " AND W3C-20150513",
    "khronos_api": " AND MIT",
    "wayland-protocols-plasma": " AND LGPL-2.1-or-later AND BSD-3-Clause AND MIT-CMU",
    "winit": " AND W3C-20150513",
}

# Packages without a text of their own. The texts come from their projects. The one of objc2 is newer than the
# packages, whose project then had the older one. dispatch never had a text, but has the author of the older one.
MISSING = {
    "ecolor": "egui.txt",
    "eframe": "egui.txt",
    "egui": "egui.txt",
    "egui-winit": "egui.txt",
    "egui_glow": "egui.txt",
    "emath": "egui.txt",
    "epaint": "egui.txt",
    "epaint_default_fonts": "egui.txt",
    "profiling": "profiling.txt",
    "clipboard-win": "clipboard-win.txt",
    "gl_generator": "gl-rs.txt",
    "khronos_api": "gl-rs.txt",
    "block2": "objc2.txt objc2-older.txt",
    "dispatch": "objc2-older.txt",
    "dispatch2": "objc2.txt objc2-older.txt",
    "objc-sys": "objc2.txt objc2-older.txt",
    "objc2": "objc2.txt objc2-older.txt",
    "objc2-app-kit": "objc2.txt objc2-older.txt",
    "objc2-core-foundation": "objc2.txt objc2-older.txt",
    "objc2-core-graphics": "objc2.txt objc2-older.txt",
    "objc2-encode": "objc2.txt objc2-older.txt",
    "objc2-foundation": "objc2.txt objc2-older.txt",
}
# What is not a package.
OTHERS = [
    ("Rust standard library", "MIT and others", "https://www.rust-lang.org", OWN / "rust.txt"),
    (
        "Assistant icons",
        "MIT",
        "https://github.com/lobehub/lobe-icons",
        BASE / "rust-ui/assets/providers/LICENSE",
    ),
]

FILE = re.compile(r"(?i)(.*licen[sc]e.*|copying.*|copyright.*|notice.*|.*[-_.]ofl|ofl|ufl)")
KINDS = {"", ".txt", ".md", ".mit", ".apache"}
SKIP = {"tests", "autotests", "examples", "benches", "target"}
# Notices inside of files: elements and comments in descriptions of protocols, and comments in code.
IN_XML = re.compile(
    r"<copyright>(.*?)</copyright>|<comment>(\s*Copyright.*?)(?:-{9}|</comment>)|<!--(\s*Copyright.*?)-->", re.S
)
IN_CODE = re.compile(r"(?:^[ \t]*//[^\n]*\n?)+|/\*.*?\*/", re.M | re.S)
CODE = {".rs", ".c", ".h", ".S", ".inl", ".in"}
MARKER = re.compile(r"^\s*(?://[/!]?|/?\*+/?)? ?(?://)?")
OWNER = re.compile(r"(?i)copyright\s*(?:\(c\)|©|\d{4}|the |holders)|©\s*\d{4}")
BLOCK = "=" * 80
LINE = "-" * 80
INTRO = """Software inside SiFlux

SiFlux itself is free software under the GNU GPL, version 3 or later. See LICENSE.
It contains the software below, by other people. Each part starts with the
packages that it is for. Where a package offers several licenses, SiFlux uses the
one that is shown here. Not every system needs every package.

Compilers, cores, libraries and simulators that SiFlux downloads are not part of
it. They come with their own licenses.

Written by tools/licenses.py. Do not edit.
"""


class Problem(Exception):
    pass


def cargo(*arguments):
    done = subprocess.run(
        ["cargo", *arguments, "--locked", "--offline"], cwd=BASE, capture_output=True, encoding="utf-8"
    )
    if done.returncode:
        raise Problem(f"{done.stderr.strip()}\nRun `cargo fetch --locked` and try again.")
    return done.stdout


def packages():
    """What the program contains on any system. `cargo metadata` also lists packages whose feature is off."""
    inside = set()
    for system in SYSTEMS:
        for kinds, wanted in (("normal", None), ("normal,build", GENERATORS)):
            tree = cargo(
                "tree", "--workspace", "--target", system, "--edges", kinds, "--prefix", "none", "--format", "{p}"
            )
            for line in filter(None, tree.splitlines()):
                name, version = line.split()[:2]
                if wanted is None or name in wanted:
                    inside.add((name, version.removeprefix("v")))
    found = []
    for package in json.loads(cargo("metadata", "--format-version", "1"))["packages"]:
        if package["source"] and (package["name"], package["version"]) in inside:
            found.append(package)
    return sorted(found, key=lambda package: (package["name"].lower(), package["version"]))


def choose(expression):
    """The licenses to follow. Of those joined by OR, the first in `LICENSES` is enough."""
    tokens = re.findall(r"[()/]|[^\s()/]+", expression)

    def one():
        token = tokens.pop(0)
        if token == "(":
            inner = either()
            if not tokens or tokens.pop(0) != ")":
                raise Problem(f"cannot read the license {expression}")
            return inner
        if tokens[:1] == ["WITH"]:
            token = " ".join([token, tokens.pop(0), tokens.pop(0)])
        return {token}

    def every():
        needed = one()
        while tokens[:1] == ["AND"]:
            tokens.pop(0)
            needed |= one()
        return needed

    def either():
        options = [every()]
        while tokens[:1] in (["OR"], ["/"]):
            tokens.pop(0)
            options.append(every())
        order = list(LICENSES)
        known = [option for option in options if option <= LICENSES.keys()]
        if not known:
            raise Problem(f"{expression}: not known to go together with the GPL. See LICENSES in this script")
        return min(known, key=lambda option: max(map(order.index, option)))

    if not tokens:
        raise Problem("names no license")
    chosen = either()
    if tokens:
        raise Problem(f"cannot read the license {expression}")
    return chosen


def read(path):
    text = path.read_text(encoding="utf-8-sig").replace("\f", "\n").expandtabs(4)
    return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")


def plain(text):
    return " ".join(text.split()).lower()


def listed(folder):
    """The files of a package, in the same order on every system."""
    for path in sorted(folder.rglob("*"), key=lambda path: path.relative_to(folder).as_posix()):
        if SKIP.isdisjoint(path.relative_to(folder).parts) and path.is_file():
            yield path


def notices(folder, known):
    """What the files of a package say about their authors and terms, if the texts `known` do not."""
    owners = {}
    for path in listed(folder):
        if path.suffix == ".xml":
            text = path.read_text(encoding="utf-8")
            found = [next(filter(None, match.groups())) for match in IN_XML.finditer(text)]
            found = [part.replace("<![CDATA[", "").replace("]]>", "") for part in found]
            if not found and "copyright" in text.lower():
                raise Problem(f"cannot find the notice in {path.relative_to(folder).as_posix()}")
        elif path.suffix in CODE:
            text = path.read_text(encoding="utf-8", errors="replace")
            found = [match[0] for match in IN_CODE.finditer(text) if OWNER.search(match[0])]
            found = ["\n".join(MARKER.sub("", line) for line in part.splitlines()) for part in found]
        else:
            continue
        for part in found:
            if plain(part) in known:
                continue
            lines = [line.strip().removesuffix("*/").rstrip() for line in part.expandtabs(4).strip().splitlines()]
            # Many files only differ in who wrote them and when.
            terms = next((at for at, line in enumerate(lines) if not re.match("(?i)copyright|©|spdx-filec", line)), None)
            by, terms = (lines, []) if terms is None else (lines[:terms], lines[terms:])
            if by and by[-1].endswith(" See the COPYRIGHT"):
                by[-1] = by[-1].removesuffix(" See the COPYRIGHT")
                terms.insert(0, "See the COPYRIGHT")
            terms = "\n".join(terms).strip("\n")
            people, _ = owners.setdefault(plain(terms), ({}, terms))
            people.update(dict.fromkeys(by))
    parts = ["\n".join([*sorted(people), "", terms] if people else [terms]) for people, terms in owners.values()]
    return f"\n\n{LINE[:20]}\n\n".join(part.strip("\n") for part in parts)


def texts(package):
    folder = Path(package["manifest_path"]).parent
    chosen = choose((package["license"] or "") + MORE.get(package["name"], ""))
    needless = {hint for name, hint in HINTS.items() if name not in chosen}
    needed = {hint for name, hint in HINTS.items() if name in chosen}
    found = []
    for path in listed(folder):
        # These folders have nothing else.
        sure = path.parent.name in ("LICENSES", "fonts")
        if path.suffix.lower() not in KINDS or not sure and not FILE.fullmatch(path.name):
            continue
        name = path.name.lower()
        if not sure and any(hint in name for hint in needless) and not any(hint in name for hint in needed):
            continue
        found.append(read(path))
    if package["name"] in MISSING:
        found[:0] = [read(OWN / name) for name in MISSING[package["name"]].split()]
    if inner := notices(folder, plain(" ".join(found))):
        found.append(inner)
    together = plain(" ".join(found))
    for name in chosen:
        if LICENSES[name].lower() not in together:
            raise Problem(f"has no text for {name}. Get it from its project and add it to MISSING in this script")
    return " AND ".join(sorted(chosen)), found


def document():
    blocks = {}

    def add(title, text):
        titles, _ = blocks.setdefault(" ".join(text.split()), ([], text))
        if title not in titles:
            titles.append(title)

    for name, license, link, path in OTHERS:
        add(f"{name} | {license} | {link}", read(path))
    unused = set(MISSING)
    problems = []
    for package in packages():
        name, version = package["name"], package["version"]
        unused.discard(name)
        try:
            license, found = texts(package)
        except Problem as problem:
            problems.append(f"{name} {version}: {problem}")
            continue
        for text in found:
            add(f"{name} {version} | {license} | https://crates.io/crates/{name}/{version}", text)
    problems += [f"{name}: SiFlux does not contain it anymore. Remove it from MISSING" for name in sorted(unused)]
    if problems:
        raise Problem("\n".join(problems))
    parts = [INTRO]
    for titles, text in blocks.values():
        if BLOCK in text.splitlines() or LINE in text.splitlines():
            raise Problem(f"{titles[0]}: its text has a line that separates parts here")
        parts.append("\n".join([*titles, LINE, text, ""]))
    return f"{BLOCK}\n".join(parts)


def main():
    if sys.argv[1:] not in ([], ["--check"]):
        print(__doc__, file=sys.stderr)
        return 2
    try:
        wanted = document()
    except Problem as problem:
        print(problem, file=sys.stderr)
        return 1
    if not sys.argv[1:]:
        OUT.write_text(wanted, encoding="utf-8", newline="\n")
    elif not OUT.is_file() or OUT.read_text(encoding="utf-8") != wanted:
        print(f"{OUT.name} is out of date. Run python3 tools/licenses.py", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
