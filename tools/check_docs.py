"""Check repository Markdown links, anchors, code fences and context guardrails."""
import re
import sys
import urllib.parse
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
SKIP = {".git", "target"}
LINK = re.compile(r"\[[^\]]*\]\(([^)\n]+)\)")
HEADING = re.compile(r"^(#{1,6})[ \t]+(.+?)[ \t]*$")
FENCE = re.compile(r"^[ \t]*(```+|~~~+)")
CFG_TEST = re.compile(r"^#\[cfg\((?:test|all\(test\b[^)]*\))\)\][ \t]*(?://.*)?$")
MOD_OPEN = re.compile(r"^(?:pub(?:\([^)]*\))?[ \t]+)?mod[ \t]+\w+[ \t]*\{")
SINGLE_LINE_CFG_MOD = re.compile(
    r"^#\[cfg\((?:test|all\(test\b[^)]*\))\)\][ \t]+(?:pub(?:\([^)]*\))?[ \t]+)?mod[ \t]+\w+[ \t]*\{"
)
BARE_TEST = re.compile(r"^#\[test\][ \t]*$")

AGENTS_MAX_LINES = 135
AGENTS_MAX_BYTES = 7500
DOC_CONTENTS_MIN_LINES = 180
DOC_CONTENTS_MIN_SECTIONS = 3
DOC_CONTENTS_WINDOW = 30
RS_MAX_LINES = 1200
INLINE_TEST_MAX_LINES = 150
RUST_ROOTS = ("src", "rust-ui/src", "avr/src", "wires/src")
TEST_ONLY_FILES = {"rust-ui/src/assistant/placement.rs"}


def slug(title):
    """Approximate GitHub's heading anchor generation for this repository."""
    title = re.sub(r"`([^`]*)`", r"\1", title)
    title = re.sub(r"<[^>]+>", "", title)
    title = title.strip().lower()
    title = re.sub(r"[^\w\- ]", "", title)
    return title.replace(" ", "-")


def documents(root):
    files = []
    pending = [root]
    while pending:
        folder = pending.pop()
        for entry in folder.iterdir():
            if entry.name in SKIP or entry.name.startswith("."):
                continue
            if entry.is_dir():
                pending.append(entry)
            elif entry.suffix == ".md":
                files.append(entry)
    return sorted(files)


def anchors(text):
    result = {}
    counts = {}
    fenced = None
    for line in text.splitlines():
        match = FENCE.match(line)
        if match:
            marker = match.group(1)[:3]
            if fenced is None:
                fenced = marker
            elif fenced == marker:
                fenced = None
            continue
        if fenced is not None:
            continue
        match = HEADING.match(line)
        if not match:
            continue
        name = match.group(2).strip()
        name = re.sub(r"[ \t]+#+[ \t]*$", "", name)
        base = slug(name)
        count = counts.get(base, 0)
        counts[base] = count + 1
        result[base if count == 0 else f"{base}-{count}"] = line
    return result


def suggested_test_path(path):
    if path.name in ("lib.rs", "main.rs"):
        return "tests.rs"
    if path.name == "mod.rs":
        return f"{path.parent.name}/tests.rs"
    return f"{path.stem}/tests.rs"


def find_block_end(lines, open_line):
    """Return 0-based exclusive end line matching the first '{' on open_line."""
    depth = 0
    started = False
    in_str = None  # None, ("raw", hashes), ("normal",)
    comment_depth = 0
    for idx in range(open_line, len(lines)):
        line = lines[idx]
        i = 0
        n = len(line)
        while i < n:
            if comment_depth > 0:
                if line[i] == "/" and i + 1 < n and line[i + 1] == "*":
                    comment_depth += 1
                    i += 2
                elif line[i] == "*" and i + 1 < n and line[i + 1] == "/":
                    comment_depth -= 1
                    i += 2
                else:
                    i += 1
                continue
            if in_str is None:
                c = line[i]
                if c == "/" and i + 1 < n and line[i + 1] == "/":
                    break
                if c == "/" and i + 1 < n and line[i + 1] == "*":
                    comment_depth = 1
                    i += 2
                    continue
                if c == "r" or (c == "b" and i + 1 < n and line[i + 1] == "r"):
                    j = i + (2 if c == "b" else 1)
                    if j < n and (line[j] == "#" or line[j] == '"'):
                        hashes = 0
                        while j < n and line[j] == "#":
                            hashes += 1
                            j += 1
                        if j < n and line[j] == '"':
                            in_str = ("raw", hashes)
                            i = j + 1
                            continue
                if c == '"':
                    in_str = ("normal",)
                    i += 1
                    continue
                if c == "'":
                    j = i + 1
                    j += 2 if (j < n and line[j] == "\\") else 1
                    if j < n and line[j] == "'":
                        i = j + 1
                        continue
                if c == "{":
                    depth += 1
                    started = True
                elif c == "}" and started:
                    depth -= 1
                    if depth == 0:
                        return idx + 1
                i += 1
            elif in_str[0] == "raw":
                close = '"' + ("#" * in_str[1])
                pos = line.find(close, i)
                if pos == -1:
                    break
                in_str = None
                i = pos + len(close)
            else:
                if line[i] == "\\":
                    i += 2
                    continue
                if line[i] == '"':
                    in_str = None
                i += 1
    return len(lines)


def check_rust_file(path, rel, problems):
    lines = path.read_text(encoding="utf-8").splitlines()
    total = len(lines)
    if total > RS_MAX_LINES:
        problems.append(
            f"{rel}: {total} lines exceeds {RS_MAX_LINES}-line limit; split into focused submodules"
        )
    if path.name == "tests.rs" or "tests" in path.parts or rel in TEST_ONLY_FILES:
        return

    dest = suggested_test_path(path)
    i = 0
    while i < total:
        line = lines[i]
        if SINGLE_LINE_CFG_MOD.match(line):
            end = find_block_end(lines, i)
            test_lines = end - i
            if test_lines >= INLINE_TEST_MAX_LINES:
                problems.append(
                    f"{rel}:{i + 1}: inline test module ({test_lines} lines); move it to {dest}"
                )
            i = end
            continue
        if CFG_TEST.match(line):
            j = i + 1
            while j < total:
                stripped = lines[j].strip()
                if not stripped or stripped.startswith(("///", "//!", "//")):
                    j += 1
                    continue
                if stripped.startswith("#["):
                    # Handle multi-line attributes like #[expect(...)]
                    while j < total and "]" not in lines[j]:
                        j += 1
                    j += 1
                    continue
                break
            if j < total and MOD_OPEN.match(lines[j]):
                end = find_block_end(lines, j)
                test_lines = end - i
                if test_lines >= INLINE_TEST_MAX_LINES:
                    problems.append(
                        f"{rel}:{i + 1}: inline test module ({test_lines} lines); move it to {dest}"
                    )
                i = end
                continue
        if BARE_TEST.match(line):
            test_lines = total - i
            if test_lines >= INLINE_TEST_MAX_LINES:
                problems.append(
                    f"{rel}:{i + 1}: bare test section ({test_lines} lines); move it to {dest}"
                )
            break
        i += 1


def check_context_guardrails(root, problems):
    agents = root / "AGENTS.md"
    if agents.is_file():
        raw = agents.read_bytes()
        lines = raw.decode("utf-8").splitlines()
        if len(lines) > AGENTS_MAX_LINES or len(raw) > AGENTS_MAX_BYTES:
            problems.append(
                f"AGENTS.md: {len(lines)} lines, {len(raw)} bytes exceeds budget "
                f"({AGENTS_MAX_LINES} lines, {AGENTS_MAX_BYTES} bytes); move domain details into docs/ and link to them"
            )

    docs_dir = root / "docs"
    if docs_dir.is_dir():
        for doc in sorted(docs_dir.glob("*.md")):
            text = doc.read_text(encoding="utf-8")
            lines = text.splitlines()
            if len(lines) < DOC_CONTENTS_MIN_LINES:
                continue
            sections = 0
            fenced = None
            for line in lines:
                match = FENCE.match(line)
                if match:
                    marker = match.group(1)[:3]
                    if fenced is None:
                        fenced = marker
                    elif fenced == marker:
                        fenced = None
                    continue
                if fenced is None and line.startswith("## "):
                    sections += 1
            if sections >= DOC_CONTENTS_MIN_SECTIONS:
                head = "\n".join(lines[:DOC_CONTENTS_WINDOW])
                if "Contents:" not in head:
                    problems.append(
                        f"{doc.relative_to(root)}: {len(lines)} lines and {sections} sections "
                        f"without 'Contents:' navigation in the first {DOC_CONTENTS_WINDOW} lines"
                    )

    for rel_root in RUST_ROOTS:
        folder = root / rel_root
        if not folder.is_dir():
            continue
        for path in sorted(folder.rglob("*.rs")):
            check_rust_file(path, path.relative_to(root).as_posix(), problems)


def check(root=BASE):
    root = Path(root).resolve()
    problems = []
    files = documents(root)
    cache = {}
    total_links = 0
    for path in files:
        text = path.read_text(encoding="utf-8")
        cache[path.resolve()] = anchors(text)
    for path in files:
        text = path.read_text(encoding="utf-8")
        fenced = None
        for number, line in enumerate(text.splitlines(), 1):
            match = FENCE.match(line)
            if match:
                marker = match.group(1)[:3]
                if fenced is None:
                    fenced = marker
                elif fenced == marker:
                    fenced = None
                continue
            if fenced is not None:
                continue
            for match in LINK.finditer(line):
                target = match.group(1).strip()
                if target.startswith("<") and ">" in target:
                    target = target[1 : target.index(">")]
                else:
                    target = target.split()[0]
                parsed = urllib.parse.urlsplit(target)
                if parsed.scheme or target.startswith("//"):
                    continue
                total_links += 1
                raw_path = urllib.parse.unquote(parsed.path)
                fragment = urllib.parse.unquote(parsed.fragment)
                destination = path if not raw_path else (path.parent / raw_path).resolve()
                location = f"{path.relative_to(root)}:{number}"
                if not destination.exists():
                    problems.append(f"{location}: missing link target {target}")
                    continue
                if fragment and destination.suffix == ".md":
                    try:
                        heading = destination.resolve().relative_to(root)
                    except ValueError:
                        heading = destination
                    available = cache.get(destination.resolve())
                    if available is None and destination.resolve().is_file():
                        available = anchors(destination.read_text(encoding="utf-8"))
                        cache[destination.resolve()] = available
                    if available is not None and fragment not in available:
                        problems.append(f"{location}: missing heading #{fragment} in {heading}")
        if fenced is not None:
            problems.append(f"{path.relative_to(root)}: unclosed code fence")
    check_context_guardrails(root, problems)
    return files, total_links, problems


def main():
    files, links, problems = check()
    for problem in problems:
        print(problem, file=sys.stderr)
    print(f"documentation: {len(files)} files, {links} local links, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
