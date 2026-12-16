"""Linux only. Independent fixed decks, launched by the opt-in Rust test."""
import hashlib
import json
import math
import os
from pathlib import Path
import resource
import subprocess
import tempfile
import time


def check(ok, message):
    if not ok:
        raise ValueError(message)


def read_trace(path, stop, step):
    check(path.is_file() and not path.is_symlink() and path.stat().st_size <= 131072, "missing or large trace")
    rows = [list(map(float, line.split())) for line in path.read_text().splitlines()]
    check(all(len(row) == 2 and all(map(math.isfinite, row)) for row in rows), "bad trace")
    if stop:
        check(len(rows) >= 2 and abs(rows[-1][0] - stop) < 1e-12 * stop, "incomplete trace")
        prev = 0.
        for stamp, _ in rows:
            check(0 < stamp - prev <= 1.000001 * step, "missing or nonmonotonic sample")
            prev = stamp
    else:
        check(len(rows) == 1, "expected one operating point")
    return rows[-1][1]


def verify():
    binary = Path(os.environ.get("SIFLUX_NGSPICE", "/usr/bin/ngspice"))
    check(binary.is_absolute() and binary.resolve() == binary, "expected absolute ngspice binary without links")
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    check(digest == "3e0f126c93dc66ac2b80ac3043eba5c57b0ee545aa323cdc06f59b3d86f6a70e",
          "expected the reviewed Arch Linux ngspice 47-1 binary")
    started = time.monotonic()
    results = {}
    with tempfile.TemporaryDirectory(prefix="SiFlux SPICE ") as folder:
        work = Path(folder)
        env = dict(PATH="/usr/bin", HOME=folder, TMPDIR=folder, LC_ALL="C", OMP_NUM_THREADS="1")
        if "SIFLUX_SPICE_LIBS" in os.environ:
            # Optional private staging for the two libraries absent on headless installs.
            lib = Path(os.environ["SIFLUX_SPICE_LIBS"])
            for name, sha in [
                ("libXaw.so.7", "63e3894d069e18a59ccc788c5c98342d95764b32b974ed19bf7417b8858dee01"),
                ("libXpm.so.4", "e02df8ee6e0bff934a13563d9543e1a727620399ddf43d5c211d6846830768ac"),
            ]:
                data = (lib / name).read_bytes()
                check(hashlib.sha256(data).hexdigest() == sha, "unexpected graphics library")
                (work / name).write_bytes(data)
            env["LD_LIBRARY_PATH"] = folder
        resource.setrlimit(resource.RLIMIT_FSIZE, (1048576, 1048576))
        for name, element, stop, n, probe in [
            ("divider", "R2 out 0 1k", 0., 0, "v(out)"),
            *[(f"rc{n}", "C1 out 0 1u ic=0", .001, n, "v(out)") for n in (128, 256)],
            *[(f"rl{n}", "Rw out l 10m\nL1 l 0 10m ic=0", .01 / 1000.01, n, "i(L1)") for n in (128, 256)],
            ("invalid", "Vbroken out 0 NOT_A_VOLTAGE", 0., 0, "v(out)"),
        ]:
            step = stop / n if n else 0.
            command = f"tran {step} {stop} 0 {step} uic" if n else "op"
            deck = f"""SiFlux {name}
Vs in 0 5
R1 in out 1k
{element}
.control
set numdgt=15
{command}
wrdata {name}.dat {probe}
quit
.endc
.end
"""
            (work / "case.cir").write_text(deck)
            with (work / "run.log").open("wb") as log:
                run = subprocess.run([binary, "-n", "-b", "case.cir"], cwd=work, env=env, timeout=5,
                                     stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
            path = work / (name + ".dat")
            if name == "invalid":
                check(not path.exists(), "invalid deck produced data")
                continue
            check(run.returncode == 0 and b"error" not in (work / "run.log").read_bytes().lower(), "ngspice failed")
            results[name] = read_trace(path, stop, step)
        bad = work / "incomplete.dat"
        bad.write_text("1e-6 0.1\n2e-6 0.2\n")
        try:
            read_trace(bad, .001, 1e-6)
        except ValueError:
            pass
        else:
            raise ValueError("accepted truncated trace")
    results.update(ngspice="47-1", sha256=digest, elapsed_ms=round((time.monotonic() - started) * 1000, 2),
                   peak_child_kib=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
    print(json.dumps(results, allow_nan=False))


if __name__ == "__main__":
    verify()
