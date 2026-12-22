"""Helpers shared by the Python protocol tests."""
import hashlib
import json
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
CLI = BASE / "target/release/embedded-lab"
RECORDED = BASE / "tests/recorded"


def check(condition, message):
    if not condition:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def recorded(name):
    return json.loads((RECORDED / f"{name}.json").read_bytes())
