"""Synthetic six-leg captures for the offline flyby analyzer."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from flyby_legs import analyze, flight

LOG = """fly 0 0 0 1 0 0 2 0 0 2 1 0 1 1 0 0 1 0 speed=1 up=6 laps=1 loop
lap 1 start unix=100
viewport check pass
detached=true camera mismatches=0
lap 1 end unix=106 (finished)
fly deaths/respawns seen 0
drive benchmark done
"""


class FlybyLegs(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        logs = self.root / "logs"
        logs.mkdir()
        (self.root / "tp-log.txt").write_text(LOG, encoding="utf-8")
        (self.root / "foreground.csv").write_text(
            "unix,active\n100.5,0\n101,1\n", encoding="utf-8"
        )
        (logs / "engine.log").write_text(
            "1970-01-01T00:01:41.500Z  INFO noted lists (JAXE_NOTED_LISTS), a frame: "
            "20 calls written down and made, 1.0 streams made by the submitting thread, "
            "0.5 ms in submissions until all were made\n",
            encoding="utf-8",
        )
        self.csv = logs / "perf-run.csv"
        self.data = (
            "unix_ms,present_us,draws,dropped,preparing_ms,gpu_wait_ms,vram_used_mb,"
            "shared_used_mb,vram_budget_mb,shader_cache_misses\n"
            + "".join(
                f"{t}000,50000 950000,10,1,1,2,300,20,500,{t}\n" for t in range(99, 108)
            )
        )
        self.csv.write_text(self.data, encoding="utf-8")

    def test_interior_totals_exclude_outside_rows_and_keep_focus_and_submitter_samples(
        self,
    ):
        result = analyze(self.root)
        self.assertEqual([r["leg"] for r in result], [1, 2, 3, 4, 5, 6, "interior"])
        self.assertEqual(result[0]["focused"], 0)
        self.assertEqual(result[1]["focused"], 1)
        self.assertIsNone(result[0]["median_submit_helper_ms"])
        self.assertEqual(result[1]["median_submit_helper_ms"], 0.5)
        total = result[-1]
        self.assertEqual(total["frames"], 12)
        self.assertEqual(total["fps"], 2)
        self.assertEqual(total["p99_ms"], 950)
        self.assertEqual(total["ge50"], 12)
        self.assertEqual(total["ge500"], 6)
        self.assertEqual(total["misses"], 6)
        self.assertEqual(total["minimum_headroom_mib"], 200)

    def test_rejects_mismatches_multiple_laps_and_bad_duration(self):
        for log in (
            LOG.replace("mismatches=0", "mismatches=1"),
            LOG + "lap 2 start unix=106\n",
            LOG.replace("106", "110"),
            LOG.replace("(finished)", "(cancelled)"),
        ):
            with self.subTest(log=log), self.assertRaises(ValueError):
                flight(log)

    def test_rejects_empty_or_inconsistent_telemetry(self):
        for text in (
            "",
            self.data.replace("102000", "101000"),
            self.data.replace("950000", "400000"),
        ):
            self.csv.write_text(text, encoding="utf-8")
            with self.assertRaises(ValueError):
                analyze(self.root)

    def test_cli_writes_new_report_and_refuses_to_replace_it(self):
        report = self.root / "legs.csv"
        command = [
            sys.executable,
            "-B",
            Path(__file__).with_name("flyby_legs.py"),
            self.root,
            report,
        ]
        subprocess.run(command, check=True)
        self.assertIn("interior,", report.read_text(encoding="utf-8"))
        report.write_bytes(b"keep")
        again = subprocess.run(command, check=False, capture_output=True)
        self.assertNotEqual(again.returncode, 0)
        self.assertEqual(report.read_bytes(), b"keep")
