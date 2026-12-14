"""Explicit M1b runs, independent reference check and cross-host comparison."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import time

BASE = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
CLI = BASE / "target/release" / ("embedded-lab" + EXE)
CASES = {
    "2hz": ("pass", "within_bounds", 6, None),
    "1hz": ("fail", "period", 2, 32_183_295),
    "stuck-high": ("fail", "insufficient_intervals", 0, 64_000_000),
    "pullup": ("fail", "not_output", 0, 8_000_000),
}
START, END = 8_000_000, 64_000_000


def check(condition, message):
    if not condition:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read(path, limit=65536):
    check(path.is_file() and not path.is_symlink() and path.parent.resolve() == path.parent.absolute(), f"expected regular file {path.name}")
    with path.open("rb") as f:
        data = f.read(limit + 1)
    check(len(data) <= limit, f"oversized {path.name}")
    return data


def write(path, contents):
    with path.open("xb") as f:
        f.write(json.dumps(contents, indent=2).encode() + b"\n")


def verify(folder, case, live=False, *, repair=False):
    """Independent calculation for the reference fixtures and the two M2 snapshots."""
    check(not (folder / "incomplete").exists(), "incomplete run")
    manifest = json.loads(read(folder / "manifest.json"))
    s = manifest["summary"]
    check(manifest["schema"] == s["schema"] == 1 and s["fixture"] == ("repair" if repair else case) and
          s["pin"] == "D13/PB5" and s["clock_hz"] == 16_000_000 and
          s["backend"] == manifest["backend"] == "simavr 1.7 (atmega328p)" and
          manifest["observation_gap"] is None, "unsupported report")
    hashes = manifest["sha256"]
    raw = read(folder / "trace.json")
    uart = read(folder / "uart.bin", 4096)
    check(sha(raw) == hashes["trace"] and sha(uart) == hashes["uart"], "evidence digest mismatch")
    check(uart == (b"PASS 2 Hz\r\n" if repair or case == "1hz" else b""), "unexpected UART")
    if live:
        flash = read(folder / "flash.bin", 32256)
        check(sha(flash) == hashes["flash"] and [0, len(flash)] == manifest["flash_bytes_half_open"]
              and sha(read(folder / "blink.ino.hex", 131072)) == hashes["hex"], "image mismatch")
    source = read(BASE / "fixtures" / ("1hz.ino" if repair else f"{case}.ino"))
    if repair:
        check(case in ("1hz", "2hz"), "unknown repair stage")
        if case == "2hz":
            source = source.replace(b"_delay_ms(500)", b"_delay_ms(250)")
        check(read(folder / "source.ino") == source, "unexpected source edit")
    check(sha(source) == hashes["source"], "source mismatch")
    for key, name in [("check", "src/lib.rs"),
                          ("observer_source", "tools/observe.c"), ("disabled_source", "tools/disabled.c")]:
        check(sha(read(BASE / name)) == hashes[key], f"rebuild or reprovision for {name}")
    check(s["expected"] == dict(period_cycles=[7920000,8080000], high_percent=[49,51],
                                 min_intervals=5, output=True), "incorrect test limits")
    return manifest, verify_edges(raw, manifest, case, CASES[case])


def verify_edges(raw, manifest, case, expected_result):
    """Independent replay of a complete reference trace with a known verdict."""
    s = manifest["summary"]
    trace = json.loads(raw)
    check(trace["truncated"] is False and trace["end_exclusive"] == END, "missing coverage")
    edges = [(e["cycle"], e["output"], e["high"]) for e in trace["events"]]
    check(edges and edges[0] == (0, False, False), "bad reset")
    for t, drive, high in edges:
        check(type(t) is int and 0 <= t < END and type(drive) is type(high) is bool, "bad event")
    for a, b in zip(edges, edges[1:]):
        check(a[0] < b[0] and a[1:] != b[1:], "invalid transition")
    if case in ("pullup", "stuck-high"):
        expected = [(0, False, False)]
        if case == "stuck-high":
            expected.append((15, True, False))
        expected.append((17, case == "stuck-high", True))
        check(edges == expected, "unexpected static signal")
    # Clip the piecewise constant signal, then pair rises by index.
    state = next(e for e in reversed(edges) if e[0] <= START)
    window = [state] + [e for e in edges if e[0] > START]
    driven = all(e[1] for e in window)
    rises = [t for t, output, high in window if output and high and t >= START]
    falls = [t for t, output, high in window if output and not high and t >= START]
    intervals = []
    violation = None if driven else ("not_output", START)
    for left, right in zip(rises, rises[1:]):
        mid, = [t for t in falls if left < t < right]
        period, high = right - left, mid - left
        intervals.append(dict(rise=left, fall=mid, next_rise=right,
                              period_cycles=period, high_cycles=high))
        if not 495 * 16000 <= period <= 505 * 16000:
            violation = violation or ("period", right)
        elif not 49 * period <= high * 100 <= 51 * period:
            violation = violation or ("duty", right)
    if len(intervals) < 5:
        violation = violation or ("insufficient_intervals", END)
    reason, cycle = violation or ("within_bounds", None)
    verdict = "fail" if violation else "pass"
    check((verdict, reason, len(intervals), cycle) == expected_result, f"{case} reference mismatch")
    evaluation = dict(verdict=verdict, reason=reason, first_violation_cycle=cycle, intervals=intervals)
    check(evaluation == manifest["evaluation"] and s["interval_count"] == len(intervals)
          and s["measured"] == (intervals[0] if intervals else None)
          and all(s[k] == evaluation[k] for k in ("verdict", "reason", "first_violation_cycle")),
          "stored evaluation disagrees with independent replay")
    return edges


def rss_linux(pid):
    # Sum simultaneous resident sets, including shared pages in each process.
    pending, seen, total = [pid], set(), 0
    while pending:
        current = pending.pop()
        if current in seen:
            continue
        seen.add(current)
        proc = Path("/proc") / str(current)
        try:
            total += int((proc / "statm").read_text().split()[1]) * os.sysconf("SC_PAGE_SIZE")
            for file in (proc / "task").glob("*/children"):
                pending.extend(map(int, file.read_text().split()))
        except ProcessLookupError:
            continue
        except FileNotFoundError:
            continue
    return total


def run_case(case):
    start = time.monotonic()
    peak = None
    with subprocess.Popen([CLI, case], stdout=subprocess.PIPE) as child:
        try:
            while child.poll() is None:
                if sys.platform == "linux":
                    peak = max(peak or 0, rss_linux(child.pid))
                if time.monotonic() - start > 160:
                    raise TimeoutError(case)
                time.sleep(.005)
        finally:
            if child.poll() is None:
                child.kill()
        result = child.stdout.read(4097)
    check(child.returncode == (0 if case == "2hz" else 1) and len(result) <= 4096,
          f"{case} failed to execute, status {child.returncode}")
    summary = json.loads(result)
    name = summary["evidence"]["run"]
    check(re.fullmatch(case + "-[0-9a-f]{32}", name), "invalid run ID")
    folder = Path(os.environ["M1A_HOME"]) / "runs" / name
    m, edges = verify(folder, case, live=True)
    check(summary == m["summary"], "stdout and manifest disagree")
    start = time.perf_counter_ns()
    replay = subprocess.run([CLI, "replay"], input=read(folder / "trace.json"),
                            stdout=subprocess.PIPE, timeout=5)
    elapsed = (time.perf_counter_ns() - start) // 1000
    observed = json.loads(replay.stdout)
    check(replay.returncode == child.returncode and observed.pop("backend") == "replay" and
          observed == {k: v for k, v in summary.items() if k not in ("backend", "fixture", "evidence")},
          "CLI replay mismatch")
    return folder, m, edges, [name, elapsed, peak, m["wall_ms"]["compile"],
                              m["wall_ms"]["simulation"], identity(m)]


def identity(manifest):
    # Keep one representative plus a commitment to every run's stable fields.
    stable = {k: manifest[k] for k in ("sha256", "toolchain", "flags", "evaluation",
                                      "observation", "backend", "flash_bytes_half_open")}
    return sha(json.dumps(stable, sort_keys=True, separators=(",", ":")).encode())


def run(out):
    out.mkdir(parents=True, exist_ok=False)
    root = Path(os.environ["M1A_HOME"])
    ready = json.loads(read(root / "ready"))
    check(ready.get("disabled_source"), "provision an M1b root first")
    report = dict(schema=1, system=platform.system(), release=platform.release(),
                  machine=platform.machine(), python=platform.python_version(),
                  rustc=subprocess.check_output(["rustc", "-V"], text=True, timeout=5).strip(),
                  cli_bytes=CLI.stat().st_size, cli_sha256=sha(read(CLI, 16_000_000)),
                  observer_bytes=(root / ("observe" + EXE)).stat().st_size,
                  columns=["run", "startup_replay_us", "sampled_tree_rss_bytes",
                           "compile_ms", "simulation_ms", "identity_sha256"], cases={})
    names = set()
    for case in CASES:
        samples = []
        for i in range(10):
            folder, m, edges, row = run_case(case)
            check(row[0] not in names, "reused run ID")
            names.add(row[0])
            stable = (edges, row[-1])
            if not i:
                baseline = stable
                dest = out / case
                dest.mkdir()
                for name in ("trace.json", "uart.bin", "manifest.json"):
                    (dest / name).write_bytes(read(folder / name))
            check(stable == baseline, f"{case} variation at {row[0]}")
            samples.append(row)
        report["cases"][case] = samples
        print(f"{case}: 10 identical traces and verdicts", flush=True)
    write(out / "runs.json", report)


def compare(folders):
    reference = {}
    hosts = set()
    for folder in folders:
        r = json.loads(read(folder / "runs.json"))
        host = (r["system"], r["machine"].lower())
        check(r["schema"] == 1 and host not in hosts, "duplicate host or unsupported format")
        hosts.add(host)
        for case in CASES:
            m, edges = verify(folder / case, case)
            rows = r["cases"][case]
            check(len(rows) == 10 and len({row[0] for row in rows}) == 10 and
                  rows[0][0] == m["summary"]["evidence"]["run"], "missing repetitions")
            native = {("Linux", "x86_64"): ("linux", "x86_64"),
                      ("Windows", "amd64"): ("windows", "x86_64"),
                      ("Darwin", "arm64"): ("macos", "aarch64")}
            check(native.get(host) == (m["host"]["os"], m["host"]["arch"]), "host mismatch")
            expected = identity(m)
            check(all(row[-1] == expected for row in rows), "repetition identity mismatch")
            hashes = m["sha256"]
            fingerprint = ([hashes[k] for k in ("source", "check", "flash", "simavr_archive",
                                               "observer_source", "disabled_source")],
                           m["flash_bytes_half_open"], edges, m["evaluation"])
            check(reference.setdefault(case, fingerprint) == fingerprint, f"{case} differs on {host}")
            print(host, case, CASES[case][1])
    if len(folders) > 1:
        check(hosts == {("Windows", "amd64"), ("Darwin", "arm64"), ("Linux", "x86_64")},
              "cross-host comparison requires all three native hosts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--run", type=Path, metavar="FRESH_OUTPUT")
    group.add_argument("--verify", nargs="+", type=Path, metavar="EXPORT")
    args = parser.parse_args()
    if args.run:
        run(args.run)
    compare(args.verify or [args.run])
