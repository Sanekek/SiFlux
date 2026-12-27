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
# With --unlock the daemon creates a keyring with this password, so it never asks for one. It is then the default.
SESSION = """
if [ -n "$OPEN" ]; then
    gnome-keyring-daemon --components=secrets --foreground >/dev/null 2>&1 &
else
    printf test | gnome-keyring-daemon --unlock --components=secrets --foreground >/dev/null 2>&1 &
fi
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
# A keyring without a password, as some systems set it up.
OPEN_KEYRING = "[keyring]\ndisplay-name=Default keyring\nctime=0\nmtime=0\nlock-on-idle=false\nlock-after=false\n"
# A key from the time when that keyring was the default.
OLD_KEY = """
[1]
item-type=0
display-name=SiFlux: test
secret=an-older-key-in-plain-text
mtime=0
ctime=0

[1:attribute0]
name=application
type=string
value=siflux

[1:attribute1]
name=provider
type=string
value=test-of-siflux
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
    for is_open, moved in ((False, False), (True, False), (False, True)):
        with tempfile.TemporaryDirectory() as home:
            check(Path(home), is_open, moved, test)
    print("The key was saved, found, read and deleted. SiFlux knows which keyring does not encrypt.")


def check(home, is_open, moved, test):
    # Nothing of the real session gets through, also not the folder where the real daemon listens.
    clean = {"HOME": str(home), "XDG_RUNTIME_DIR": str(home), "PATH": os.environ["PATH"], "LANG": "C.UTF-8"}
    keyrings = home / ".local/share/keyrings"
    if is_open or moved:
        keyrings.mkdir(parents=True, mode=0o700)
        (keyrings / "Default_keyring.keyring").write_text(OPEN_KEYRING + OLD_KEY * moved)
    if is_open:
        clean["OPEN"] = "1"
        (keyrings / "default").write_text("Default_keyring")
    # The test runs this while the key is saved.
    hook = home / "hook"
    hook.write_text(f"#!/bin/sh\ncp -r '{keyrings}' '{home}/saved'\n")
    hook.chmod(0o700)
    clean["SIFLUX_KEY_HOOK"] = str(hook)
    run = subprocess.run(["dbus-run-session", "--", "bash", "-c", SESSION, "bash", *test], env=clean, cwd=home,
                         capture_output=True, text=True, timeout=60)
    if run.returncode or "1 passed" not in run.stdout:
        sys.exit(f"{run.stdout}{run.stderr}The key did not survive.")
    files = [path.read_bytes() for path in (home / "saved").glob("*.keyring")]
    if not files or any(b"k" * 512 in data for data in files) != is_open:
        sys.exit("The keyring files are not what this test expects.")
    if any(b"an-older-key" in data for data in files):
        sys.exit("The older key is still in the other keyring.")
    for when, saved, plain in (("before", moved, is_open or moved), ("after", True, is_open)):
        found = f"{when}: Found {{ saved: {str(saved).lower()}, plain: {str(plain).lower()} }}"
        if found not in run.stdout:
            sys.exit(f"{run.stdout}SiFlux is wrong about the keyring. This was expected: {found}")


if __name__ == "__main__":
    main()
