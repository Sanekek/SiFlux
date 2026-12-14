"""Offline graph sessions and independent M4 replay. --live uses approved pinned builds."""
import argparse
import json
import os
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode = True
from m2 import BASE, Client, check, read, sha

SAVED = BASE / "evidence/m4/linux-x86_64"


def verify(folder, success):
    check(not (folder / "incomplete").exists(), "unfinished")
    manifest = json.loads(read(folder / "manifest.json"))
    digests = manifest["sha256"]
    for key, path in [("samples", "button.json"), ("circuit", "circuit.json"), ("trace", "trace.json")]:
        check(sha(read(folder / path)) == digests[key], key)
    check(sha(read(BASE / "src/circuit.rs")) == digests["check"], "scorer changed")
    check(sha(read(BASE / "tools/button.c")) == digests["observer_source"], "observer changed")
    source = read(BASE / "fixtures/button.ino")
    if not success:
        source = source.replace(b"pressed ? HIGH : LOW", b"LOW")
    check(sha(source) == digests["source"]["blink.ino"] and read(folder / "source.ino") == source, "source")
    data = json.loads(read(folder / "button.json"))
    samples = data["samples"]
    check(data["end_exclusive"] == 64000000 and samples[0] == [0, 1, 0, 0, 0], "coverage")
    check(all(row[2] == 0 for row in samples) and all(row[4] == 1 for row in samples[1:]), "direction")
    check(samples[1][0] < 1600000 and samples[1][3] == 0, "startup")
    pairs = list(zip(samples, samples[1:]))
    check(all(a[0] < b[0] < 64000000 for a, b in pairs), "event order")
    inputs = [(b[0], b[1]) for a, b in pairs if a[1] != b[1]]
    outputs = [(b[0], b[3]) for a, b in pairs if a[3] != b[3]]
    check(len(inputs) == 4 and [v for _, v in inputs] == [0, 1, 0, 1], "D2")
    for (t, _), target in zip(inputs, [8000000, 16000000, 32000000, 48000000]):
        check(target <= t <= target + 4, "injection time")
    summary = manifest["summary"]
    expected = [dict(cycle=t, high=bool(high), output=bool(out))
                for t, _, _, high, out in samples[:1] + [b for a, b in pairs if a[3:] != b[3:]]]
    trace = json.loads(read(folder / "trace.json"))
    check(trace == dict(end_exclusive=64000000, events=expected, truncated=False), "derived trace")
    check(summary["input_changes"] == [[0, True]] + [[t, bool(v)] for t, v in inputs], "D2 summary")
    if success:
        check(len(outputs) == 4 and [v for _, v in outputs] == [1, 0, 1, 0], "D13")
        delays = [b[0] - a[0] for a, b in zip(inputs, outputs)]
        check(all(0 <= n <= 16000 for n in delays) and summary["response_cycles"] == delays, "latency")
        check(summary["verdict"] == "pass", summary)
    else:
        check(not outputs and summary["verdict"] == "fail" and
              summary["first_violation_cycle"] == inputs[0][0] + 16000, "stuck output")
    return summary


class Kit(Client):
    authorization = "authorize-circuit"
    operations = ["capabilities", "toggle_wire", "undo_wire", "check_circuit",
                  "run_status", "cancel", "evidence"]


def exercise(home, mode, live):
    with Kit(home, mode) as kit:
        check(kit.grant["operation"] == "uno-button-v1", kit.grant)
        if mode != "session":
            names = [tool["name"] for tool in kit.rpc("tools/list")["tools"]]
            check(names == kit.operations, names)
        state = kit.call("capabilities")
        exercise = state["exercise_id"]
        check(not state["circuit"]["ready"] and not state["hardware"], state)
        initial = dict(exercise_id=exercise, revision=0)
        check(kit.call("check_circuit", **initial)["error"] == "invalid_wiring", state)
        check(kit.call("toggle_wire", **initial, a="uno.D2", b="../x")["error"] == "invalid_wire", state)
        check(kit.call("toggle_wire", **initial, a="uno.D2", b="sw.A", path="x")["error"]
              == "invalid_arguments", state)
        check("error" in kit.call("build_check", exercise_id=exercise, high_ms=250, low_ms=250), state)
        for a, b in reversed(json.loads(read(BASE / "fixtures/button.json"))["wires"]):
            state = kit.call("toggle_wire", exercise_id=exercise, revision=state["revision"], a=b, b=a)
        baseline = state["circuit"]
        check(baseline["ready"], state)
        bad = kit.call("toggle_wire", exercise_id=exercise, revision=7, a="uno.D13", b="uno.GND")
        check("Conflicting" in bad["circuit"]["issue"], bad)
        check(kit.call("undo_wire", exercise_id=exercise, revision=7)["error"] == "stale_revision", bad)
        state = kit.call("undo_wire", exercise_id=exercise, revision=8)
        check(state["revision"] == 9 and state["circuit"] == baseline, state)
        if live:
            run = kit.call("check_circuit", exercise_id=exercise, revision=9)
            status = kit.wait(run["run_id"])
            check(status["state"] == "complete", status)
            folder = home / "runs" / run["run_id"]
            result = verify(folder, True)
            for filename in ("button.json", "trace.json"):
                check(read(folder / filename) == read(SAVED / "pass" / filename),
                      f"reordered wiring changed {filename}")
            check(status["summary"] == result and
                  result["connectivity_sha256"] == baseline["connectivity_sha256"], result)
            print(mode, result["response_cycles"])
        return baseline


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true")
    args = parser.parse_args()
    for name in ("pass", "fail"):
        print(name, verify(SAVED / name, name == "pass")["reason"])
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(os.environ["M1A_HOME"] if args.live else tmp)
        check(exercise(home, "session", args.live) == exercise(home, "modern", args.live),
              "CLI/MCP disagreement")
    print("M4 wiring and independent replay passed")
