import importlib.util
from pathlib import Path
import unittest

path = Path(__file__).with_name("collect_pipeline_timing.py")
spec = importlib.util.spec_from_file_location("collect_pipeline_timing", path)
qa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qa)


class CollectorTests(unittest.TestCase):
    def test_existing_product_log_is_duration_only(self):
        lines = [
            "INFO [Pipeline Timing] STT finalize: 210ms\n",
            "INFO Output completed with status=Inserted, strategy=Keyboard, chars_inserted=6\n",
            "INFO [Pipeline Timing] LLM polish: 40ms\n",
            "INFO [Pipeline Timing] Total stop(): 270ms (STT: 210ms, LLM: 40ms, Output+Save: 20ms)\n",
        ]
        result = qa.collect(lines)
        self.assertEqual(result["legacy_timings"]["stop_total_ms"], 270)
        self.assertEqual(result["legacy_stage_scope"], "durations_only_not_absolute_or_receiver_joinable")
        self.assertFalse(result["product_hooks"])
        with self.assertRaisesRegex(ValueError, "ambiguous_multiple"):
            qa.collect(lines + lines)

    def test_product_hooks_require_order_and_common_clock(self):
        import json
        stages = ("release", "stt_complete", "polish_complete", "output_complete")
        lines = ["INFO [Cursor QA Timing] " + json.dumps({
            "run_id": "owned", "stage": stage, "host": "owned-host",
            "clock_kind": "mach_absolute_ns", "monotonic_ns": 100_000_000 + i * 10_000_000}) + "\n"
            for i, stage in enumerate(stages)]
        self.assertEqual(len(qa.collect(lines, "owned")["product_hooks"]), 4)
        with self.assertRaisesRegex(ValueError, "incomplete_or_unordered"):
            qa.collect(lines[:-1], "owned")
        with self.assertRaisesRegex(ValueError, "invalid_product_hook_clock"):
            qa.collect(lines[:-1] + [lines[-1].replace("owned-host", "other-host")], "owned")
        result = qa.collect(lines + ["INFO Output completed with status=Inserted, strategy=Keyboard, chars_inserted=4\n"], "owned")
        receipt = {"status": "exact_visible", "release_origin": "product_hook", "run_id": "owned",
                   "host": "owned-host", "clock_kind": "mach_absolute_ns",
                   "release_monotonic_ns": 100_000_000, "visible_monotonic_ns": 200_000_000}
        self.assertTrue(qa.join_product_receipt(result, receipt, "owned")["product_insertion_correlated"])
        with self.assertRaisesRegex(ValueError, "receipt_product_hook_join_refused"):
            qa.join_product_receipt(result, dict(receipt, release_origin="synthetic_playback"), "owned")
        for impossible in (99_000_000, 105_000_000, 115_000_000):
            with self.assertRaisesRegex(ValueError, "receipt_product_hook_join_refused"):
                qa.join_product_receipt(result, dict(receipt, visible_monotonic_ns=impossible), "owned")
        # A receiver may show the text before the output-complete callback returns.
        early = qa.join_product_receipt(result, dict(receipt, visible_monotonic_ns=125_000_000), "owned")
        self.assertLess(early["product_to_visible_ms"]["output_complete"], 0)

    def test_ansi_skip_is_not_reported_as_polish_complete(self):
        import json
        events = [
            ("release", None, 100),
            ("stt_complete", None, 200),
            ("polish_skipped", "disabled_or_unavailable", 300),
            ("output_complete", None, 400),
        ]
        lines = ["\x1b[32mINFO [Cursor QA Timing] " + json.dumps({
            "run_id": "owned", "stage": stage, "host": "owned-host",
            "clock_kind": "mach_absolute_ns", "monotonic_ns": stamp,
            **({"reason": reason} if reason else {})}) + "\x1b[0m\n"
            for stage, reason, stamp in events]
        result = qa.collect(lines, "owned")
        self.assertEqual(result["product_hooks"][2]["stage"], "polish_skipped")
        skipped = lines[:2] + ["INFO [Cursor QA Timing] " + json.dumps({
            "run_id": "owned", "stage": "path_skipped", "host": "owned-host",
            "clock_kind": "mach_absolute_ns", "monotonic_ns": 250,
            "reason": "streaming_llm"}) + "\n"]
        self.assertEqual(qa.collect(skipped, "owned")["product_hook_scope"], "path_skipped_no_join")


if __name__ == "__main__":
    unittest.main()
