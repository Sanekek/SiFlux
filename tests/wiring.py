"""Offline wiring sessions. --live also builds and runs the button kit from SIFLUX_TOOLS."""
import argparse
import json
import os
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode = True
from common import BASE, check, recorded
from repair import Client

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
        for a, b in reversed(json.loads((BASE / "fixtures/button.json").read_text())["wires"]):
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
            result = json.loads((folder / "manifest.json").read_text())["summary"]
            check(json.loads((folder / "button.json").read_text()) == recorded("button-pass"),
                  "live samples differ from the recording")
            check(result["verdict"] == "pass", result)
            check(status["summary"] == result and
                  result["connectivity_sha256"] == baseline["connectivity_sha256"], result)
            print(mode, result["response_cycles"])
        return baseline


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(os.environ["SIFLUX_TOOLS"] if args.live else tmp)
        check(exercise(home, "session", args.live) == exercise(home, "modern", args.live),
              "CLI/MCP disagreement")
    print("Wiring sessions passed")
