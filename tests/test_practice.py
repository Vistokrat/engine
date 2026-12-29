"""Verify the shipped Rust practice path, including real SQLite event replay."""
import subprocess
import unittest
from pathlib import Path


class PracticeTests(unittest.TestCase):
    def require_all_cases(self, output):
        for case in ("covers_contract_shortfall_for_every_legal_count",
                     "rejects_stale_steps_and_preserves_every_original_event",
                     "rejects_wrong_levels_foreign_scores_and_multiplayer_study"):
            self.assertIn(f"test {case} ... ok", output)
        self.assertIn("0 failed; 0 ignored", output)

    def test_refuse_partial_run(self):
        with self.assertRaises(AssertionError):
            self.require_all_cases("test covers_contract_shortfall_for_every_legal_count ... ok")

    def test_native_training(self):
        run = subprocess.run(["cargo", "test", "--offline", "--locked", "--test", "practice"],
                             cwd=Path(__file__).resolve().parents[1], capture_output=True,
                             text=True, encoding="utf-8", errors="replace", timeout=110)
        self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
        self.require_all_cases(run.stdout)
