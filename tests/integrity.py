"""Offline checks for documentation and the independent evidence verifiers."""
import io
import json
import shutil
import sys
import tempfile
from contextlib import contextmanager, redirect_stdout
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(BASE / "tools"))
import check_docs
import desktop
from qualify import compare


def expect_failure(action, text):
    try:
        with redirect_stdout(io.StringIO()):
            action()
    except ValueError as error:
        if text not in str(error):
            raise AssertionError(f"unexpected verifier error: {error}") from error
    else:
        raise AssertionError(f"verifier accepted a broken export: {text}")


@contextmanager
def copy(source):
    root = Path(tempfile.mkdtemp(prefix="siflux-integrity-")).resolve()
    try:
        target = root / "export"
        shutil.copytree(source, target)
        yield target
    finally:
        shutil.rmtree(root)


def check_documentation():
    files, links, problems = check_docs.check(BASE)
    if problems:
        raise AssertionError("\n".join(problems))
    if len(files) < 9 or links < 100:
        raise AssertionError("documentation scan found too little")
    count = len(files)
    with tempfile.TemporaryDirectory(prefix="siflux-docs-") as temporary:
        root = Path(temporary)
        (root / "good.md").write_text("# Good\n\n[heading](#good)\n", encoding="utf-8")
        files, links, problems = check_docs.check(root)
        if problems or (len(files), links) != (1, 1):
            raise AssertionError(problems)
        (root / "bad.md").write_text(
            "# Bad\n\n[missing](absent.md)\n[anchor](#absent)\n```sh\nunclosed\n",
            encoding="utf-8",
        )
        _, _, problems = check_docs.check(root)
        joined = "\n".join(problems)
        for expected in ("missing link target", "missing heading", "unclosed code fence"):
            if expected not in joined:
                raise AssertionError(f"documentation check missed {expected}: {joined}")
    print(f"documentation: {count} files and mutation cases passed")


def check_m1b():
    source = BASE / "evidence/m1b/linux-x86_64"
    with copy(source) as folder:
        with redirect_stdout(io.StringIO()):
            compare([folder])
        trace = folder / "2hz/trace.json"
        trace.write_bytes(trace.read_bytes() + b" ")
        expect_failure(lambda: compare([folder]), "evidence digest mismatch")
    with copy(source) as folder:
        manifest = json.loads((folder / "1hz/manifest.json").read_text(encoding="utf-8"))
        manifest["evaluation"]["verdict"] = "pass"
        (folder / "1hz/manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        expect_failure(lambda: compare([folder]), "stored evaluation")
    with copy(source) as folder:
        (folder / "2hz/incomplete").write_text("", encoding="utf-8")
        expect_failure(lambda: compare([folder]), "incomplete run")
    with copy(source) as folder:
        runs = json.loads((folder / "runs.json").read_text(encoding="utf-8"))
        runs["cases"]["2hz"] = runs["cases"]["2hz"][:9]
        (folder / "runs.json").write_text(json.dumps(runs), encoding="utf-8")
        expect_failure(lambda: compare([folder]), "missing repetitions")
    with copy(source) as folder:
        trace = folder / "2hz/trace.json"
        target = folder.parent / "outside.json"
        target.write_bytes(trace.read_bytes())
        trace.unlink()
        try:
            trace.symlink_to(target)
        except OSError:
            pass
        else:
            expect_failure(lambda: compare([folder]), "expected regular file")
    with copy(source) as folder:
        linked = folder.parent / "linked"
        try:
            linked.symlink_to(folder, target_is_directory=True)
        except OSError:
            pass
        else:
            expect_failure(lambda: compare([linked]), "expected regular file")
    with copy(source) as first, copy(source) as second:
        expect_failure(lambda: compare([first, second]), "duplicate host")
    print("M1b verifier: baseline and six rejection cases passed")


def check_m3():
    source = BASE / "evidence/m3/linux-x86_64/2hz"
    with copy(source) as folder:
        desktop.verify(folder, "2hz")
        (folder / "trace.json").write_bytes((folder / "trace.json").read_bytes() + b"\n")
        expect_failure(lambda: desktop.verify(folder, "2hz"), "unexpected measurement")
    with copy(source) as folder:
        (folder / "source.ino").write_bytes((folder / "source.ino").read_bytes() + b"\n")
        expect_failure(lambda: desktop.verify(folder, "2hz"), "unexpected source")
    with copy(source) as folder:
        manifest = json.loads((folder / "manifest.json").read_text(encoding="utf-8"))
        manifest["summary"]["verdict"] = "fail"
        (folder / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        expect_failure(lambda: desktop.verify(folder, "2hz"), "stored evaluation")
    with copy(source) as folder:
        (folder / "build.json").write_bytes((folder / "build.json").read_bytes() + b"\n")
        expect_failure(lambda: desktop.verify(folder, "2hz"), "unexpected source")
    with copy(source) as folder:
        (folder / "incomplete").write_text("", encoding="utf-8")
        expect_failure(lambda: desktop.verify(folder, "2hz"), "incomplete simulation")
    with copy(source) as folder:
        trace = folder / "trace.json"
        target = folder.parent / "outside.json"
        target.write_bytes(trace.read_bytes())
        trace.unlink()
        try:
            trace.symlink_to(target)
        except OSError:
            pass
        else:
            expect_failure(lambda: desktop.verify(folder, "2hz"), "expected regular file")
    print("M3 verifier: baseline and six rejection cases passed")


if __name__ == "__main__":
    check_documentation()
    check_m1b()
    check_m3()
    print("Integrity checks passed")
