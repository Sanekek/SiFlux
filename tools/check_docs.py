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
CFG_TEST = re.compile(r"^#[ \t]*\[cfg\(test\)\][ \t]*$")
MOD_OPEN = re.compile(r"^(?:pub(?:\([^)]*\))?[ \t]+)?mod[ \t]+\w+[ \t]*\{")

AGENTS_MAX_LINES = 135
AGENTS_MAX_BYTES = 7500
DOC_CONTENTS_MIN_LINES = 180
DOC_CONTENTS_MIN_SECTIONS = 3
DOC_CONTENTS_WINDOW = 30
RS_OVERSIZED_LINES = 800
INLINE_TEST_MAX_LINES = 150
RUST_ROOTS = ("src", "rust-ui/src", "avr/src", "wires/src")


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
            lines = path.read_text(encoding="utf-8").splitlines()
            total = len(lines)
            if total < RS_OVERSIZED_LINES:
                continue
            i = 0
            while i < total:
                if CFG_TEST.match(lines[i]):
                    j = i + 1
                    while j < total and lines[j].strip().startswith("#["):
                        j += 1
                    if j < total and MOD_OPEN.match(lines[j]):
                        end = total
                        for k in range(j + 1, total):
                            if lines[k] == "}":
                                end = k + 1
                                break
                        test_lines = end - i
                        if test_lines >= INLINE_TEST_MAX_LINES:
                            problems.append(
                                f"{path.relative_to(root)}:{i + 1}: inline test module ({test_lines} lines) "
                                f"in {total}-line file; move it to {path.stem}/tests.rs"
                            )
                        i = end
                        continue
                i += 1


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
