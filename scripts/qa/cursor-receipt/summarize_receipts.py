"""Aggregate genuine same-run product/owned-visible receipts, never synthetic trials."""
import argparse
import json
import math
from pathlib import Path
import re
import statistics
import sys

TAG = re.compile(r"[0-9a-f]{12}\Z")
SHA = re.compile(r"[0-9a-f]{64}\Z")
STRATEGY = re.compile(r"[A-Za-z_]+\Z")
CLOCKS = {"mach_absolute_ns", "windows_qpc_ns"}


def valid_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def receipt_row(data):
    if (data.get("product_insertion_correlated") is not True or
            data.get("product_hook_scope") != "same_run_product_stages_to_owned_visible_receipt"):
        raise ValueError("not_correlated_product_receipt")
    receipt = data.get("receiver_receipt")
    hooks = data.get("product_hooks")
    output = data.get("output_metadata")
    deltas = data.get("product_to_visible_ms")
    if not isinstance(receipt, dict) or not isinstance(hooks, list) or len(hooks) != 4 or not isinstance(output, dict) or not isinstance(deltas, dict):
        raise ValueError("incomplete_product_receipt")
    tag, host, clock = receipt.get("run_id"), receipt.get("host"), receipt.get("clock_kind")
    if (not isinstance(tag, str) or not TAG.fullmatch(tag) or
            not isinstance(host, str) or not host or clock not in CLOCKS or
            receipt.get("receiver") not in ("notepad", "textedit") or
            receipt.get("status") != "exact_visible" or receipt.get("release_origin") != "product_hook" or
            not isinstance(receipt.get("expected_sha256"), str) or not SHA.fullmatch(receipt["expected_sha256"])):
        raise ValueError("synthetic_or_unowned_receipt")
    stages = [hook.get("stage") if isinstance(hook, dict) else None for hook in hooks]
    if (stages[:2] != ["release", "stt_complete"] or
            stages[2] not in ("polish_complete", "polish_skipped") or stages[3] != "output_complete"):
        raise ValueError("invalid_product_stage_order")
    stamps = []
    for hook in hooks:
        if (hook.get("origin") != "product_hook" or hook.get("run_id") != tag or
                hook.get("host") != host or hook.get("clock_kind") != clock or
                not isinstance(hook.get("monotonic_ns"), int) or isinstance(hook["monotonic_ns"], bool) or
                hook["monotonic_ns"] <= 0):
            raise ValueError("wrong_product_run_or_clock")
        stamps.append(hook["monotonic_ns"])
    if stamps != sorted(stamps):
        raise ValueError("invalid_product_clock_order")
    release = receipt.get("release_monotonic_ns")
    visible = receipt.get("visible_monotonic_ns")
    if (not isinstance(release, int) or isinstance(release, bool) or release != stamps[0] or
            not isinstance(visible, int) or isinstance(visible, bool) or
            any(visible < stage_ns for stage_ns in stamps[:3])):
        raise ValueError("impossible_negative_visibility")
    for name, stamp in zip(stages, stamps):
        delta = deltas.get(name)
        expected = round((visible - stamp) / 1e6, 3)
        if not valid_number(delta) or abs(delta - expected) > .001:
            raise ValueError("tampered_or_inconsistent_interval")
        if name != "output_complete" and delta < 0:
            raise ValueError("impossible_negative_visibility")
    elapsed = round((visible - release) / 1e6, 3)
    if not valid_number(receipt.get("visible_elapsed_ms")) or abs(receipt["visible_elapsed_ms"] - elapsed) > .001:
        raise ValueError("inconsistent_receiver_elapsed")
    strategy = output.get("strategy")
    if (str(output.get("status", "")).lower() != "inserted" or
            not isinstance(output.get("chars_inserted"), int) or output["chars_inserted"] <= 0 or
            not isinstance(strategy, str) or not STRATEGY.fullmatch(strategy)):
        raise ValueError("product_not_inserted")
    return {"run_id": tag, "host": host, "polished": stages[2] == "polish_complete",
            "strategy": strategy, "release_to_visible_ms": elapsed}


def summarize(documents):
    seen = set()
    groups = {}
    for document in documents:
        row = receipt_row(document)
        if row["run_id"] in seen:
            raise ValueError("duplicate_run_id")
        seen.add(row["run_id"])
        key = (row["host"], row["polished"], row["strategy"])
        groups.setdefault(key, []).append(row["release_to_visible_ms"])
    if not groups:
        raise ValueError("no_product_receipts")
    result = []
    for (host, polished, strategy), values in sorted(groups.items()):
        ordered = sorted(values)
        n = len(ordered)
        result.append({"host": host, "polished": polished, "strategy": strategy,
                       "n": n, "median_ms": statistics.median(ordered),
                       "p95_nearest_rank_ms": ordered[math.ceil(.95 * n) - 1] if n >= 20 else None,
                       "limitation": None if n >= 20 else "n_below_20_p95_withheld"})
    return {"metric": "product_release_to_first_observed_exact_visible_ms",
            "scope": "same_host_polish_state_and_insertion_strategy",
            "groups": result, "accepted_runs": len(seen)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("joined_receipts", type=Path, nargs="+", help="Explicit collector outputs with product/visible join")
    parser.add_argument("--out", type=Path, help="New JSON summary path; omitted prints only")
    args = parser.parse_args()
    documents = [json.loads(path.read_text(encoding="utf-8")) for path in args.joined_receipts]
    result = summarize(documents)
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        with args.out.open("x", encoding="utf-8") as stream:
            json.dump(result, stream, ensure_ascii=False, indent=2)
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, json.JSONDecodeError) as error:
        print(json.dumps({"status": "fail_closed", "reason": str(error).splitlines()[0][:100]}), file=sys.stderr)
        sys.exit(2)
