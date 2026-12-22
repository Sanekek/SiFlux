"""Native watchdog exercise without a compiler toolchain for Arduino."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

with tempfile.TemporaryDirectory(prefix="guard µ ") as directory:
    root = Path(directory).resolve()
    windows = os.name == "nt"
    guard = root / ("guard.exe" if windows else "guard")
    cc = ["gcc", "-municode", "-static"] if windows else ["cc"]
    subprocess.run([*cc, "-std=gnu11", "-Wall", "-Wextra", "-Werror", "-O2",
                    "tools/guard.c", "-o", guard], check=True, timeout=60)
    if sys.platform != "linux":
        subprocess.run(["cargo", "test", "--bin", "embedded-lab", "--offline", "--locked",
                        "process::tree_tests::flood_timeout_and_cancel", "--", "--ignored", "--exact"],
                       env=dict(os.environ, SIFLUX_TOOLS=str(root), SIFLUX_TEST_PYTHON=sys.executable),
                       check=True, timeout=90)
    # Simulate the CLI disappearing while the helper and its child hold the pipes.
    with subprocess.Popen([guard, sys.executable, "-I", "-S",
                           Path("tests/process_tree.py").resolve(), "tree"],
                          cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as process:
        start = time.monotonic()
        while not (root / "child-ready").exists():
            if process.poll() is not None or time.monotonic() - start > 5:
                raise RuntimeError("guard failed to launch helper and child")
            time.sleep(.01)
        start = time.monotonic()
        process.stdin.close()
        process.stdin = None
        process.communicate(timeout=5)
        if not process.returncode:
            raise RuntimeError("guard reported success after cancellation")
        print("Supervisor pipe closure to EOF in %.3f s" % (time.monotonic() - start))
