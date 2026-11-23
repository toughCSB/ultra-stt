import importlib.util
import json
from pathlib import Path
import platform
import tempfile
import unittest
from unittest.mock import patch

path = Path(__file__).with_name("cursor_receipt.py")
spec = importlib.util.spec_from_file_location("cursor_receipt", path)
qa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qa)


class ReceiptTests(unittest.TestCase):
    def test_unicode_and_duration_fixtures_are_exact_and_owned(self):
        for case, (baseline, expected) in qa.CASES.items():
            fixture = {"run_id": "abc123abc123", "case": case,
                       "title": "UltraSTT-QA-abc123abc123.txt", "baseline": baseline,
                       "expected": expected, "caret_utf16": 4}
            self.assertTrue(qa.valid_fixture(fixture))
            self.assertEqual(qa.digest(expected), qa.digest(expected.encode("utf-8").decode("utf-8")))
            self.assertFalse(qa.valid_fixture(dict(fixture, expected=expected + "x")))
        self.assertIn("🧪", qa.CASES["unicode"][1])
        self.assertIn("아닙니다", qa.CASES["negative"][1])

    def test_stage_origin_and_order_are_preserved(self):
        f = {"run_id": "owned"}
        events = [{"run_id": "owned", "host": platform.node(), "stage": stage,
                   "origin": origin, "clock_kind": qa.clock_kind(), "monotonic_ns": stamp}
                  for stage, origin, stamp in (("release", "synthetic_playback", 100),
                                               ("stt_complete", "product_hook", 150))]
        stages = qa.verify_events(events, f, 100, 200)
        self.assertEqual(stages[0]["origin"], "synthetic_playback")
        self.assertEqual(stages[1]["elapsed_ms"], 0.0)
        with self.assertRaisesRegex(ValueError, "invalid_stage"):
            qa.verify_events(events + [dict(events[1], monotonic_ns=90)], f, 100, 200)

    def test_exact_owned_receiver_and_focus_failure(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            f = {"run_id": "abc123abc123", "case": "middle", "title": "UltraSTT-QA-abc123abc123.txt",
                 "baseline": qa.CASES["middle"][0], "expected": qa.CASES["middle"][1], "caret_utf16": 4}
            fixture = root / "fixture.json"
            fixture.write_text(json.dumps(f), encoding="utf-8")
            release = root / "release.json"
            release.write_text(json.dumps({"run_id": "abc123abc123", "stage": "release",
                "origin": "synthetic_playback", "host": platform.node(), "clock_kind": qa.clock_kind(),
                "monotonic_ns": qa.clock_ns()}), encoding="utf-8")
            from argparse import Namespace
            args = Namespace(fixture=fixture, release=release, events=None, out=root / "pass.json",
                             receiver="textedit", pid=123, timeout=.2, interval=.001, max_age=120,
                             wait_release=False, arm_timeout=.2)
            with patch.object(qa, "probe", side_effect=[
                {"owned": True, "focused": True, "visible": True, "value": f["baseline"]},
                {"owned": True, "focused": True, "visible": True, "value": f["expected"]}]):
                self.assertEqual(qa.observe(args), 0)
            report = json.loads(args.out.read_text())
            self.assertEqual(report["status"], "exact_visible")
            self.assertFalse(report["product_path_proven"])
            self.assertNotIn("value", report)
            args.out = root / "fail.json"
            with patch.object(qa, "probe", return_value={"owned": True, "focused": False, "visible": True, "value": f["expected"]}):
                self.assertEqual(qa.observe(args), 2)
            self.assertEqual(json.loads(args.out.read_text())["status"], "fail_closed")


if __name__ == "__main__":
    unittest.main()
