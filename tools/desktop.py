"""M3 offline evidence replay, desktop timings and explicitly enabled Linux comparison."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from qualify import BASE, check, read, rss_linux, sha, verify_edges

SAVED = BASE / "evidence/m3/linux-x86_64"
BIN = BASE / "target/m3"
MAIN = "a3da5c13421d13f1005b8a84f10dec799500a9a93c8062ca6d61f807b128adf7"
TIMING = {"2hz": "09b36249f34cdbac4f41e62a1393a3185e9c7be126d0e7bd57131ee89cc52e6d",
          "1hz": "dbbc769fba579d3ceb57befbc7fc1d083b6cef96587f1c6546e73f024b3de9a5"}
EXPECTED = {"2hz": ("pass", "within_bounds", 6, None), "1hz": ("fail", "period", 2, 32003910)}
ARGS = ["compile", "--config-file", "local.yaml", "--clean", "--jobs", "2", "--fqbn",
        "arduino:avr:uno", "--build-path", "build", "blink"]


def verify(folder, case, live=False):
    check(not (folder / "incomplete").exists(), "incomplete simulation")
    manifest = json.loads(read(folder / "manifest.json"))
    s, hashes = manifest["summary"], manifest["sha256"]
    raw = read(folder / "trace.json")
    uart = read(folder / "uart.bin")
    build = read(folder / "build.json")
    info = json.loads(build)
    check(manifest["backend"] == "simavr 1.7 (atmega328p)" and s["fixture"] == "desktop"
          and s["pin"] == "D13/PB5" and s["clock_hz"] == 16000000
          and s["evidence"]["run"] == info["run"] and manifest["build_args"] == info["build_args"] == ARGS
          and manifest["observation_gap"] is None, "invalid desktop run")
    check(hashes["build_manifest"] == sha(build) and hashes["source"] == sha(read(folder / "source.ino")) == MAIN
          and info["source_sha256"] == {"blink.ino": MAIN, "timing.h": TIMING[case]}
          and sha(read(folder / "tabs/timing.h")) == TIMING[case], "unexpected source")
    check(hashes["check"] == sha(read(BASE / "src/lib.rs"))
          and hashes["observer_source"] == sha(read(BASE / "tools/observe.c"))
          and hashes["trace"] == sha(raw) and hashes["uart"] == sha(uart)
          and uart == b"Blink ready\r\n", "unexpected measurement")
    if live:
        check(sha(read(folder / "blink.ino.hex")) == hashes["hex"] == info["hex_sha256"] and
              sha(read(folder / "flash.bin")) == hashes["flash"] == info["flash_sha256"], "image mismatch")
    verify_edges(raw, manifest, case, EXPECTED[case])
    return info


def sample(args, env, cwd, timeout):
    start = time.perf_counter()
    peak = 0
    with subprocess.Popen(args, cwd=cwd, env=env, stdout=subprocess.DEVNULL) as p:
        try:
            while p.poll() is None:
                peak = max(peak, rss_linux(p.pid))
                if time.perf_counter() - start > timeout:
                    raise TimeoutError("comparison")
                time.sleep(.005)
        finally:
            if p.poll() is None:
                p.kill()
        check(p.returncode == 0, "comparison failed")
    return dict(wall_ms=round((time.perf_counter()-start)*1000, 2), peak_tree_bytes=peak)


def compare():
    import fcntl
    root = Path(os.environ["M1A_HOME"])
    runs = root / "runs"
    existing = set(runs.glob("desktop-*"))
    # The real GUI workflow preflights the approved toolchain in this trusted root.
    result = sample([BIN / "desktop-tests", "--live"], dict(os.environ, QT_QPA_PLATFORM="offscreen"), BASE, 180)
    fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        builds = {}
        for folder in set(runs.glob("desktop-*")) - existing:
            if (folder / "incomplete").exists() or not (folder / "manifest.json").is_file():
                continue
            case = "2hz" if sha(read(folder / "tabs/timing.h")) == TIMING["2hz"] else "1hz"
            builds[case] = verify(folder, case, True)
        check(builds.keys() == EXPECTED.keys(), "missing desktop cases")
        info = builds["2hz"]
        tool = root / "arduino-cli"
        check(sha(read(tool, 128*1024*1024)) ==
              "5897b56f5eac106e60c902d6444f2923e918885aaeb119fc4b44ff9db5003ba8", "CLI mismatch")
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            work = Path(tmp)
            (work / "blink").mkdir()
            (work / "local.yaml").write_bytes(b'{"updater":{"enable_notification":false}}')
            for name, path, digest in [("blink.ino", "source.ino", MAIN), ("timing.h", "tabs/timing.h", TIMING["2hz"])]:
                content = read(SAVED / "2hz" / path)
                check(sha(content) == digest, "unapproved comparison input")
                (work / "blink" / name).write_bytes(content)
            env = dict(PATH="/usr/bin:/bin", HOME=tmp, TMPDIR=tmp,
                       ARDUINO_DIRECTORIES_USER=work / "user", ARDUINO_DIRECTORIES_DATA=root / "data")
            standalone = sample(["/usr/bin/unshare", "-Urnpf", "--kill-child=KILL", tool, *ARGS], env, work, 120)
            check(sha(read(work / "build/blink.ino.hex")) == info["hex_sha256"], "different image")
        print(json.dumps(dict(desktop_exercise=result, desktop_compile_ms=info["compile_ms"],
                              standalone=standalone, hex_sha256=info["hex_sha256"])))
    finally:
        os.close(fd)


def warm():
    import select
    measurements = []
    for _ in range(31):
        start = time.perf_counter_ns()
        with subprocess.Popen([BIN / "desktop-bench"], stdout=subprocess.PIPE) as child:
            try:
                check(select.select([child.stdout], [], [], 10)[0], "no first frame")
                line = child.stdout.readline(4096)
                elapsed = (time.perf_counter_ns()-start)/1e6
                check(child.wait(timeout=5) == 0 and json.loads(line)["event"] == "paint", "missing paint")
            finally:
                if child.poll() is None:
                    child.kill()
        measurements.append(round(elapsed, 3))
    measurements = measurements[1:]
    edit = subprocess.check_output([BIN / "desktop-bench", "edit"], timeout=15)
    times = json.loads(edit.splitlines()[-1])["frame_us"]
    print(json.dumps(dict(warm_ms=measurements, median_ms=statistics.median(measurements),
                          p95_ms=sorted(measurements)[28], edit_p95_us=sorted(times)[569])))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--verify", action="store_true")
    mode.add_argument("--live", action="store_true", help="approve five trusted GUI attempts and one direct compile")
    mode.add_argument("--warm", action="store_true")
    args = parser.parse_args()
    if args.live:
        compare()
    elif args.warm:
        warm()
    else:
        for case in EXPECTED:
            print(case, verify(SAVED / case, case)["run"], EXPECTED[case])
