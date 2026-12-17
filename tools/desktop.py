"""M3 offline evidence replay. No live tools, desktop build or hardware access."""
import argparse
import json
import sys

sys.dont_write_bytecode = True
from qualify import BASE, check, read, sha, verify_edges

SAVED = BASE / "evidence/m3/linux-x86_64"
MAIN = "a3da5c13421d13f1005b8a84f10dec799500a9a93c8062ca6d61f807b128adf7"
TIMING = {"2hz": "09b36249f34cdbac4f41e62a1393a3185e9c7be126d0e7bd57131ee89cc52e6d",
          "1hz": "dbbc769fba579d3ceb57befbc7fc1d083b6cef96587f1c6546e73f024b3de9a5"}
EXPECTED = {"2hz": ("pass", "within_bounds", 6, None), "1hz": ("fail", "period", 2, 32003910)}
ARGS = ["compile", "--config-file", "local.yaml", "--clean", "--jobs", "2", "--fqbn",
        "arduino:avr:uno", "--build-path", "build", "blink"]


def verify(folder, case):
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
    verify_edges(raw, manifest, case, EXPECTED[case])
    return info


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", required=True)
    parser.parse_args()
    for case in EXPECTED:
        print(case, verify(SAVED / case, case)["run"], EXPECTED[case])
