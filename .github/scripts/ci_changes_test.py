"""Unit tests for .github/scripts/ci_changes.py."""
from pathlib import Path
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import ci_changes


class ClassifyTests(unittest.TestCase):
    def test_fail_open_when_empty_or_full(self):
        expected = {"rust": True, "avr": True, "esp8266": True}
        self.assertEqual(ci_changes.classify([]), expected)
        self.assertEqual(ci_changes.classify(["docs/design.md"], full=True), expected)

    def test_docs_only_skips_rust_and_sketches(self):
        self.assertEqual(
            ci_changes.classify(["docs/assistant.md", "AGENTS.md", "README.md", ".ignore"]),
            {"rust": False, "avr": False, "esp8266": False},
        )

    def test_ui_and_wires_prs_skip_engine_sketches(self):
        for paths in [
            ["rust-ui/src/assistant.rs", "rust-ui/src/assistant/hide.rs", "docs/assistant.md"],
            ["rust-ui/src/canvas/paint.rs", "rust-ui/src/shell/toolbar.rs"],
            ["wires/src/lib.rs"],
        ]:
            self.assertEqual(ci_changes.classify(paths), {"rust": True, "avr": False, "esp8266": False}, paths)

    def test_avr_crate_runs_avr_and_skips_esp8266(self):
        self.assertEqual(
            ci_changes.classify(["avr/src/lib.rs"]),
            {"rust": True, "avr": True, "esp8266": False},
        )

    def test_engine_and_setup_and_lockfile_run_everything(self):
        expected = {"rust": True, "avr": True, "esp8266": True}
        for path in [
            "src/live.rs",
            "src/desktop/tests/esp8266.rs",
            "rust-ui/src/setup/installer.rs",
            "tools/archives.json",
            "Cargo.toml",
            "Cargo.lock",
            "tests/simulator.py",
            ".github/workflows/tests.yml",
        ]:
            self.assertEqual(ci_changes.classify([path]), expected, path)

    def test_esp8266_only_files_skip_avr(self):
        self.assertEqual(
            ci_changes.classify(["tools/esp8266-archives.json"]),
            {"rust": True, "avr": False, "esp8266": True},
        )


if __name__ == "__main__":
    unittest.main()
