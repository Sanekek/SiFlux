"""Check repository Markdown relative links, anchors and code fences."""
import re
import sys
import urllib.parse
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
SKIP = {".git", "target"}
LINK = re.compile(r"\[[^\]]*\]\(([^)\n]+)\)")
HEADING = re.compile(r"^(#{1,6})[ \t]+(.+?)[ \t]*$")
FENCE = re.compile(r"^[ \t]*(```+|~~~+)")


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
    return files, total_links, problems


def main():
    files, links, problems = check()
    for problem in problems:
        print(problem, file=sys.stderr)
    print(f"documentation: {len(files)} files, {links} local links, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
