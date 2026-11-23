import importlib.util
from pathlib import Path
import unittest

path = Path(__file__).with_name("summarize_receipts.py")
spec = importlib.util.spec_from_file_location("summarize_receipts", path)
qa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qa)


def joined(index, visible=None):
    tag = f"{index:012x}"
    stamps = [100_000_000, 110_000_000, 120_000_000, 130_000_000]
    visible = visible if visible is not None else 200_000_000 + index * 1_000_000
    stages = ["release", "stt_complete", "polish_complete", "output_complete"]
    return {
        "product_insertion_correlated": True,
        "product_hook_scope": "same_run_product_stages_to_owned_visible_receipt",
        "product_hooks": [{"run_id": tag, "stage": stage, "host": "owned-host",
                           "clock_kind": "mach_absolute_ns", "monotonic_ns": stamp,
                           "origin": "product_hook"} for stage, stamp in zip(stages, stamps)],
        "receiver_receipt": {"run_id": tag, "case": "middle", "receiver": "textedit",
                             "status": "exact_visible", "release_origin": "product_hook",
                             "host": "owned-host", "clock_kind": "mach_absolute_ns",
                             "release_monotonic_ns": stamps[0], "visible_monotonic_ns": visible,
                             "visible_elapsed_ms": round((visible - stamps[0]) / 1e6, 3),
                             "expected_sha256": "a" * 64},
        "output_metadata": {"status": "Inserted", "strategy": "Keyboard", "chars_inserted": 5},
        "product_to_visible_ms": {stage: round((visible - stamp) / 1e6, 3)
                                  for stage, stamp in zip(stages, stamps)},
    }


class SummaryTests(unittest.TestCase):
    def test_nearest_rank_p95_at_twenty_distinct_runs(self):
        result = qa.summarize(joined(i) for i in range(20))
        group = result["groups"][0]
        self.assertEqual(group["n"], 20)
        self.assertEqual(group["median_ms"], 109.5)
        self.assertEqual(group["p95_nearest_rank_ms"], 118.0)
        self.assertIsNone(group["limitation"])

    def test_small_sample_and_group_boundaries(self):
        a, b = joined(1), joined(2)
        b["product_hooks"][2]["stage"] = "polish_skipped"
        b["product_to_visible_ms"]["polish_skipped"] = b["product_to_visible_ms"].pop("polish_complete")
        b["output_metadata"]["strategy"] = "WindowsSendInput"
        result = qa.summarize([a, b])
        self.assertEqual(len(result["groups"]), 2)
        self.assertTrue(all(group["p95_nearest_rank_ms"] is None for group in result["groups"]))

    def test_synthetic_negative_and_duplicate_fail_closed(self):
        product = joined(1)
        with self.assertRaisesRegex(ValueError, "duplicate_run_id"):
            qa.summarize([product, product])
        synthetic = joined(2)
        synthetic["receiver_receipt"]["release_origin"] = "synthetic_playback"
        with self.assertRaisesRegex(ValueError, "synthetic_or_unowned"):
            qa.summarize([synthetic])
        impossible = joined(3, visible=115_000_000)
        with self.assertRaisesRegex(ValueError, "impossible_negative"):
            qa.summarize([impossible])
        tampered = joined(4)
        tampered["product_to_visible_ms"]["release"] = -1
        with self.assertRaisesRegex(ValueError, "tampered_or_inconsistent"):
            qa.summarize([tampered])
        # Output completion may lag first visibility; only this delta may be negative.
        early = qa.summarize([joined(5, visible=125_000_000)])
        self.assertEqual(early["groups"][0]["n"], 1)


if __name__ == "__main__":
    unittest.main()
