"""Linux M2 protocol tests. --live explicitly approves real tool runs in M1A_HOME."""
import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time

BASE = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(BASE / "tools"))
from qualify import CLI, check, identity, read, sha, verify

SAVED = BASE / "evidence/m2/linux-x86_64"
PROTOCOL = "2026-07-28"
META = {"io.modelcontextprotocol/protocolVersion": PROTOCOL,
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "exercise-tests", "version": "1"}}
INIT = dict(protocolVersion="2025-11-25", capabilities={}, clientInfo=dict(name="test", version="1"))
OPERATIONS = ["capabilities", "build_check", "run_status", "cancel", "evidence"]


def env(home):
    return {"M1A_HOME": str(home), "TEST_SECRET": "never-export-this"}


def command(home, *args, exit=0, data=b""):
    result = subprocess.run([CLI, *args], env=env(home), input=data, capture_output=True, timeout=5)
    check(result.returncode == exit, f"{args} unexpected status {result}")
    return result.stdout


def approve(home):
    return json.loads(command(home, "authorize-repair"))


class Client:
    authorization = "authorize-repair"
    operations = OPERATIONS

    def __init__(self, home, mode):
        self.home = home
        self.mode = mode
        self.seq = 0

    def __enter__(self):
        self.grant = json.loads(command(self.home, self.authorization))
        mode = "session" if self.mode == "session" else "mcp"
        self.p = subprocess.Popen([CLI, mode], env=env(self.home), stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        return self

    def __exit__(self, *_):
        self.p.stdin.close()
        try:
            self.p.wait(timeout=5)
            check(self.p.returncode == 0 and not self.p.stderr.read(), "unclean shutdown")
            check(not self.p.stdout.read(), "extra protocol output")
        finally:
            if self.p.poll() is None:
                self.p.kill()
                self.p.wait()
            self.p.stdout.close()
            self.p.stderr.close()

    def raw(self, data):
        self.p.stdin.write(data + b"\r\n")
        check(select.select([self.p.stdout], [], [], 4)[0], "no response")
        line = self.p.stdout.readline(32769)
        check(line.endswith(b"\n") and len(line) <= 32768, "invalid or oversized response")
        check(b"never-export-this" not in line and os.fsencode(self.home) not in line, "leak")
        return json.loads(line)

    def rpc(self, method, params=None, error=None):
        self.seq += 1
        request = dict(jsonrpc="2.0", id=self.seq, method=method, params=params or {})
        if self.mode == "modern":
            request["params"] = dict(_meta=META, **request["params"])
        reply = self.raw(json.dumps(request).encode())
        check(reply["jsonrpc"] == "2.0" and reply["id"] == self.seq, "uncorrelated response")
        if error:
            check(reply["error"]["code"] == error, reply)
            return reply["error"]
        result = reply["result"]
        if self.mode == "modern":
            check(result["resultType"] == "complete" and
                  result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "embedded-lab", reply)
        return result

    def discover(self):
        if self.mode == "session":
            return
        if self.mode == "legacy":
            self.rpc("tools/list", error=-32602)
            check(self.rpc("initialize", INIT)["protocolVersion"] == INIT["protocolVersion"], "handshake")
            self.rpc("tools/list", error=-32600)
            self.p.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
            self.seq -= 1
            self.rpc("ping", error=-32600)
        else:
            meta = META | {"io.modelcontextprotocol/protocolVersion": "unknown"}
            # Omit the helper's default metadata to test malformed discovery too.
            for fields, code in [({}, -32602), ({"_meta": meta}, -32022)]:
                reply = self.raw(json.dumps(dict(jsonrpc="2.0", id="x", method="server/discover",
                                                 params=fields)).encode())
                check(reply["error"]["code"] == code, reply)
            check(PROTOCOL in self.rpc("server/discover")["supportedVersions"], "version")
            check(self.rpc("tools/call", {"name": "build_check",
                                          "arguments": ["x", 500, 500]})["isError"], "positional args")
        names = [t["name"] for t in self.rpc("tools/list")["tools"]
                 if t["inputSchema"]["additionalProperties"] is False]
        check(names == OPERATIONS, names)
        self.rpc("resources/read", {"uri": "file:///etc/passwd"}, error=-32601)
        self.rpc("ping")

    def call(self, name, **args):
        op = dict(name=name, arguments=args)
        if self.mode == "session":
            return self.raw(json.dumps(op).encode())
        if name not in self.operations:
            return {"error": self.rpc("tools/call", op, error=-32602)["message"]}
        result = self.rpc("tools/call", op)
        body = result["structuredContent"]
        check(result["isError"] == ("error" in body) and
              json.loads(result["content"][0]["text"]) == body, "tool envelope mismatch")
        return body

    def wait(self, run, timeout=155):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            result = self.call("run_status", run_id=run)
            if result["state"] not in ("running", "cancelling"):
                return result
            time.sleep(.1)
        raise TimeoutError("run")


def denials(client):
    c = client.call
    client.discover()
    cap = c("capabilities")
    exercise = cap.pop("exercise_id")
    check(cap["providers"] == [] and cap["hardware"] is False and cap["authentication"] == "none", cap)
    check(cap["edits"] == client.grant["edits"] and not cap["baseline_observed"], cap)
    check(cap["check_sha256"] == client.grant["check_sha256"] == sha(read(BASE / "src/lib.rs")), cap)
    check(command(client.home, "authorize-repair", exit=3) == b"", "second grant while busy")
    original = dict(exercise_id=exercise, high_ms=500, low_ms=500)
    errors = []
    for op in ["upload", "flash", "monitor", "debug", "reset", "shell", "authorize-repair",
               "login", "provider", "provider_request", "fetch"]:
        errors.append(c(op))
    check(all(e == {"error": "unsupported_operation"} for e in errors), errors)
    errors += [c("build_check", **(original | extra)) for extra in [
        {"high_ms": 250}, {"low_ms": 99}, {"high_ms": 1001}, {"high_ms": "250); #include"},
        {"source": "#error"}, {"path": "../outside"}, {"check_sha256": "changed"},
        {"provider": "unknown", "token": "never-export-this"}, {"flags": ["-V"]},
        {"exercise_id": "stale"}]]
    check([e["error"] for e in errors[-10:]] == ["baseline_required", "invalid_delay",
          "invalid_delay"] + ["invalid_arguments"] * 6 + ["unknown_exercise"], errors)
    for op in ["run_status", "cancel", "evidence"]:
        extra = {"offset": 0} if op == "evidence" else {}
        error = c(op, run_id="../../m2-approval.json", **extra)
        check(error == {"error": "unknown_run"}, error)
        errors.append(error)
    check(c("capabilities")["remaining_attempts"] == 3, "rejected requests consumed budget")
    return cap, errors, original


def offline(home):
    path = home / "m2-approval.json"
    check(not command(home, "mcp", exit=3), "grant missing")
    for edit in [{"expires_unix_ms": 0}, {"attempts": 4}, {"check_sha256": "wrong"}]:
        path.write_text(json.dumps(approve(home) | edit))
        check(not command(home, "mcp", exit=3) and not path.exists(), "invalid approval")
    target = home / "target"
    target.write_text("protected")
    path.symlink_to(target)
    check(not command(home, "mcp", exit=3) and target.read_text() == "protected", "link followed")
    path.unlink()
    for data in [b"x" * 16385, b"{", b" " * 16384 + b"\n"]:
        approve(home)
        reply = json.loads(command(home, "mcp", data=data, exit=3))
        check(reply["error"]["code"] == -32700, reply)
    # A shortened local approval must expire even if input stalls mid-frame.
    path.write_text(json.dumps(approve(home) | {"expires_unix_ms": int(time.time() * 1000) + 700}))
    with subprocess.Popen([CLI, "mcp"], env=env(home), stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        child.stdin.write(b"{")
        child.stdin.flush()
        started = time.monotonic()
        check(child.wait(timeout=4) == 3 and time.monotonic() - started > .25 and
              not child.stdout.read(), "no idle deadline")
    reference = None
    stale = None
    for mode in ["session", "legacy", "modern"]:
        with Client(home, mode) as client:
            for bad in [b"{", b"\xff", b'{"name":"flash","name":"capabilities"}', b"[" * 130]:
                error = client.raw(bad)["error"]
                check(error == "malformed_request" if mode == "session" else error["code"] == -32700, error)
            cap, errors, original = denials(client)
            if reference is None:
                reference = cap, errors
            check(reference == (cap, errors), "transport parity")
            if stale:
                check(client.call("run_status", run_id=stale) == {"error": "unknown_run"}, "stale")
            for i in range(3):
                stale = client.call("build_check", **original)["run_id"]
                check(client.wait(stale, 5)["state"] == "execution_error", "missing tool")
                if i < 2:
                    check(client.call("build_check", **(original | {"high_ms": 250})) ==
                          {"error": "baseline_required"}, "missing baseline")
                check(client.call("evidence", run_id=stale, offset=0)["error"] == "evidence_unavailable",
                      "failed evidence")
            check(client.call("build_check", **original) == {"error": "budget_exhausted"}, "budget")
        check(not command(home, "mcp", exit=3), "reused approval")
    print("Offline approvals, framing, CLI and both MCP versions, denials, missing tools and budgets passed")


def recorded():
    calls = json.loads(read(SAVED / "exercise.json"))["calls"]
    repeat = json.loads(read(SAVED / "recheck.json"))["runs"]
    builds = [c for c in calls if c["op"] == "build_check"]
    check(len(builds) == len(repeat) == 2 and calls[-1]["elapsed_ms"] < 300000, "repair budget")
    for stage, case, build, rerun in zip(["before", "after"], ["1hz", "2hz"], builds, repeat):
        manifest, _ = verify(SAVED / stage, case, repair=True)
        summary = manifest["summary"]
        delay = 500 if case == "1hz" else 250
        check(build["run_id"] == summary["evidence"]["run"] and
              build["arguments"]["high_ms"] == build["arguments"]["low_ms"] == delay,
              "unrelated evidence")
        check(rerun["identity_sha256"] == identity(manifest) and rerun["stage"] == stage and
              rerun["verdict"] == summary["verdict"] and rerun["elapsed_ms"] < 300000,
              "repeat mismatch")
        result = subprocess.run([CLI, "replay"], input=read(SAVED / stage / "trace.json"),
                                capture_output=True, timeout=5)
        check(result.returncode == (1 if case == "1hz" else 0) and
              json.loads(result.stdout)["verdict"] == summary["verdict"], "replay mismatch")
    print("Recorded before/after snapshots, hashes, independent measurement and CLI replay passed")


def live_result(client, run, case):
    result = client.wait(run)
    check(result["state"] == "complete", result)
    check(client.call("cancel", run_id=run) == result, "late cancellation hid result")
    folder = client.home / "runs" / run
    manifest, _ = verify(folder, case, live=True, repair=True)
    check(identity(manifest) == identity(json.loads(read(
        SAVED / ("before" if case == "1hz" else "after") / "manifest.json"))),
        "live build differs from agent reference")
    check(result["summary"] == manifest["summary"] and result["sha256"] == manifest["sha256"],
          "status disagrees with stored evidence")
    offset, events = 0, []
    while offset is not None:
        page = client.call("evidence", run_id=run, offset=offset)
        check(page["offset"] == len(events) and 1 <= len(page["events"]) <= 8 and
              page["end_exclusive"] == 64000000 and page["truncated"] is False, page)
        events.extend(page["events"])
        offset = page["next_offset"]
    check(events == json.loads(read(folder / "trace.json"))["events"] and
          len(events) == page["total"], "incomplete page sequence")
    check(client.call("evidence", run_id=run, offset=len(events)) == {"error": "invalid_offset"},
          "invalid page")
    result.pop("run_id")
    result["summary"]["evidence"].pop("run")
    return result, events


def descendants(pid):
    found = set()
    for path in Path(f"/proc/{pid}/task").glob("*/children"):
        try:
            for number in path.read_text().split():
                child = int(number)
                found.add(child)
                found.update(descendants(child))
        except (FileNotFoundError, ProcessLookupError):
            pass
    return found


def running(client, args):
    run = client.call("build_check", **args)["run_id"]
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        children = descendants(client.p.pid)
        if len(children) >= 2:
            return run, children
        time.sleep(.005)
    raise TimeoutError("no live descendants")


def stopped(start, children, folder):
    for pid in children:
        while Path(f"/proc/{pid}").exists():
            check(time.monotonic() - start < 5, f"surviving child {pid}")
            time.sleep(.01)
    check((folder / "incomplete").exists() and not (folder / "manifest.json").exists(),
          "interrupted run published evidence")
    elapsed = time.monotonic() - start
    check(elapsed < 5, "slow teardown")
    print(f"Stopped {len(children)} observed descendants in {elapsed:.3f} s")


def live(home):
    reference = None
    previous = None
    for mode in ["session", "modern", "legacy"]:
        with Client(home, mode) as client:
            cap, errors, original = denials(client)
            c = client.call
            if previous:
                check(c("run_status", run_id=previous) == {"error": "unknown_run"}, "stale run")
            before = c("build_check", **original)["run_id"]
            check(c("build_check", **original) == {"error": "busy"}, "overlapping attempt")
            check(c("evidence", run_id=before, offset=0)["error"] == "evidence_unavailable",
                  "early publication")
            failure = live_result(client, before, "1hz")
            check(c("capabilities")["baseline_observed"], "baseline missing")
            after = c("build_check", exercise_id=original["exercise_id"], high_ms=250, low_ms=250)["run_id"]
            success = live_result(client, after, "2hz")
            check(live_result(client, before, "1hz") == failure, "lost failure")
            check(c("capabilities")["remaining_attempts"] == 1, "incorrect budget")
            previous = after
            normalized = cap, errors, failure, success
            if reference is None:
                reference = normalized
            check(reference == normalized, "normalized live results differ")
            print(f"{mode} matched the original failure and repaired pass")
            run, children = running(client, original)
            start = time.monotonic()
            check(c("cancel", run_id=run)["state"] in ("cancelling", "cancelled"), "cancel")
            check(client.wait(run, 5)["state"] == "cancelled", "no terminal cancellation")
            stopped(start, children, home / "runs" / run)
            check(c("build_check", **original) == {"error": "budget_exhausted"}, "fourth attempt")
    with Client(home, "modern") as client:
        exercise = client.call("capabilities")["exercise_id"]
        args = dict(exercise_id=exercise, high_ms=500, low_ms=500)
        run, children = running(client, args)
        start = time.monotonic()
        client.call("cancel", run_id=run)
        check(client.wait(run, 5)["state"] == "cancelled", "cancel baseline")
        stopped(start, children, home / "runs" / run)
        check(client.call("build_check", **(args | {"low_ms": 250})) ==
              {"error": "baseline_required"}, "cancellation bypassed baseline")
        run, children = running(client, args)
        start = time.monotonic()
    stopped(start, children, home / "runs" / run)
    print("Disconnect, cancellation, previous results and attempt limits passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true")
    options = parser.parse_args()
    recorded()
    with tempfile.TemporaryDirectory(prefix="m2 µ ") as root:
        offline(Path(root))
    if options.live:
        live(Path(os.environ["M1A_HOME"]))
