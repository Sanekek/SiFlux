"""Save, read and delete an API key in a real GNOME Keyring.

    python3 tests/key_store.py

Everything runs on a private desktop bus with a private home folder. The keyring of this account is never
opened. Needs dbus-run-session and gnome-keyring-daemon."""
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
TEST = "the_password_store_of_the_system_keeps_a_key"
# The daemon gets a password that opens its new keyring, so it never asks for one.
SESSION = """
printf test | gnome-keyring-daemon --unlock --components=secrets --foreground >/dev/null 2>&1 &
for _ in $(seq 100); do
    dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner \
        string:org.freedesktop.secrets | grep -q true && break
    sleep 0.1
done
"$@"
result=$?
kill $!
exit $result
"""


def binary():
    build = subprocess.run(["cargo", "test", "-p", "siflux", "--locked", "--offline", "--no-run"], cwd=BASE,
                           stderr=subprocess.PIPE, text=True, check=True)
    return BASE / build.stderr.rpartition("(")[2].rpartition(")")[0]


def main():
    missing = [name for name in ("dbus-run-session", "dbus-send", "gnome-keyring-daemon") if not shutil.which(name)]
    if missing:
        sys.exit(f"Install these programs first: {', '.join(missing)}")
    test = [str(binary()), TEST, "--ignored", "--nocapture"]
    with tempfile.TemporaryDirectory() as home:
        # Nothing of the real session gets through, also not the folder where the real daemon listens.
        clean = {"HOME": home, "XDG_RUNTIME_DIR": home, "PATH": os.environ["PATH"], "LANG": "C.UTF-8"}
        run = subprocess.run(["dbus-run-session", "--", "bash", "-c", SESSION, "bash", *test], env=clean, cwd=home,
                             capture_output=True, text=True, timeout=60)
        print(run.stdout, run.stderr, sep="")
        if run.returncode or "1 passed" not in run.stdout:
            sys.exit("The key did not survive.")
        if not list(Path(home).rglob("*.keyring")):
            sys.exit("The test did not use the private keyring.")


if __name__ == "__main__":
    main()
