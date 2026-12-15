"""Small Linux comparison for the two trusted release builds. No provider or tools."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import socket
import statistics
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BUILDS = {"Qt": ROOT / "target/m3/siflux", "Rust": ROOT / "rust-ui/target/release/siflux"}


@contextmanager
def running(argv, env):
    process = subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL,
                               stdout=subprocess.DEVNULL)
    try:
        yield process
    finally:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def receive(channel):
    def read(count):
        data = channel.recv(count, socket.MSG_WAITALL)
        if len(data) != count:
            raise RuntimeError("Incomplete compositor response")
        return data
    magic, length, _ = struct.unpack("=6sII", read(14))
    if magic != b"i3-ipc" or length > 1048576:
        raise RuntimeError("Invalid compositor response")
    return json.loads(read(length))


def cpu(proc):
    fields = (proc / "stat").read_text().split()
    return (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")


def measure(client, env, events, idle=False):
    start = time.perf_counter()
    with running([client], env) as app:
        for _ in range(128):
            event = receive(events)
            if event.get("change") == "new" and event["container"]["pid"] == app.pid:
                break
        else:
            raise RuntimeError("No matching mapped window")
        mapped = (time.perf_counter() - start) * 1000
        time.sleep(1 if idle else 0.25)
        if idle:
            proc = Path("/proc") / str(app.pid)
            begin = cpu(proc)
            time.sleep(60)
            seconds = cpu(proc) - begin
            report = {"cpu_seconds": round(seconds, 3)}
            for line in (proc / "smaps_rollup").read_text().splitlines():
                key, _, value = line.partition(":")
                if key in ("Rss", "Pss"):
                    report[key + "_KiB"] = int(value.split()[0])
            return report
        if app.poll() is not None:
            raise RuntimeError("Desktop exited during startup")
        return round(mapped, 2)


def main(home):
    env = dict(PATH="/usr/bin", HOME=str(home), XDG_RUNTIME_DIR=str(home),
               XDG_DATA_HOME=str(home / "data"), LANG="C.UTF-8",
               WLR_BACKENDS="headless", WLR_RENDERER="pixman",
               LIBGL_ALWAYS_SOFTWARE="1", QT_QPA_PLATFORM="wayland")
    config = home / "sway.conf"
    config.write_text("output * mode 1366x850\nxwayland disable\n")
    with running(["/usr/bin/sway", "-c", config], env) as sway:
        ipc = home / f"sway-ipc.{os.getuid()}.{sway.pid}.sock"
        for _ in range(100):
            if ipc.exists() and (home / "wayland-1").exists():
                break
            time.sleep(0.05)
        env["WAYLAND_DISPLAY"] = "wayland-1"
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as events:
            events.settimeout(8)
            events.connect(str(ipc))
            payload = b'["window"]'
            events.sendall(struct.pack("=6sII", b"i3-ipc", len(payload), 2) + payload)
            if not receive(events)["success"]:
                raise RuntimeError("Cannot subscribe to window events")
            samples = {label: [] for label in BUILDS}
            for i in range(31):
                for name in list(BUILDS)[::1 if i % 2 == 0 else -1]:
                    client_env = dict(env, SIFLUX_HOME=str(home / name))
                    ms = measure(BUILDS[name], client_env, events)
                    if i:
                        samples[name].append(ms)
            for name, values in samples.items():
                print(json.dumps(dict(name=name, warm_ms=values,
                                      median_ms=statistics.median(values),
                                      p95_ms=sorted(values)[28])), flush=True)
            for name, client in BUILDS.items():
                report = measure(client, dict(env, SIFLUX_HOME=str(home / name)), events, idle=True)
                print(json.dumps(dict(name=name, **report)), flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="siflux-comparison-", dir="/tmp") as folder:
        main(Path(folder))
