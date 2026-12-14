"""Subprocess fixture for the opt-in supervisor test, run in a private directory."""
from pathlib import Path
import subprocess
import sys
import time

if sys.argv[1] == "flood":
    for pipe in (sys.stdout.buffer, sys.stderr.buffer):
        pipe.write(b"x" * (1024 * 1024 + 137))
        pipe.flush()
else:
    # Retain both log pipes. The Rust drain threads cannot see EOF until
    # this child and the parent are gone, even if the launcher exits.
    child = subprocess.Popen([sys.executable, "-I", "-S", "-c",
                              "from pathlib import Path; import time; "
                              "Path('child-ready').touch(); time.sleep(15)"])
    sys.exit(child.wait())
