"""Read only an explicitly supplied isolated product log; emit timings, never text."""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import sys
import time

STT = re.compile(r"\[Pipeline Timing\] STT finalize: (\d+)ms")
LLM = re.compile(r"\[Pipeline Timing\] LLM polish: (\d+)ms")
TOTAL = re.compile(r"\[Pipeline Timing\] Total stop\(\): (\d+)ms \(STT: (\d+)ms, LLM: (\d+)ms, Output\+Save: (\d+)ms\)")
OUTPUT = re.compile(r"Output completed with status=([A-Za-z_]+), strategy=([A-Za-z_]+), chars_inserted=(\d+)")
HOOK_PREFIX = "[Cursor QA Timing] "
HOOK_STAGES = ("release", "stt_complete", "polish_complete", "output_complete")
ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
SKIP_REASONS = {"no_speech", "non_batch_dictation", "remote_final", "disabled_or_unavailable",
                "no_provider_input", "llm_required_unavailable", "streaming_llm", "polish_error",
                "output_error", "output_not_inserted"}


def collect(lines, run_id=None):
    matches = {"stt": [], "llm": [], "total": [], "output": []}
    hooks = []
    for line in lines:
        line = ANSI.sub("", line)
        for key, pattern in (("stt", STT), ("llm", LLM), ("total", TOTAL), ("output", OUTPUT)):
            hit = pattern.search(line)
            if hit:
                matches[key].append(hit.groups())
        if HOOK_PREFIX in line:
            try:
                item = json.loads(line.split(HOOK_PREFIX, 1)[1])
            except json.JSONDecodeError as exc:
                raise ValueError("malformed_product_hook") from exc
            if item.get("run_id") == run_id:
                hooks.append(item)
    if any(len(items) > 1 for items in matches.values()):
        raise ValueError("ambiguous_multiple_pipeline_runs")
    result = {"source": "caller_supplied_log_unverified", "legacy_timings": {},
              "legacy_stage_scope": "durations_only_not_absolute_or_receiver_joinable",
              "product_hooks": [], "product_hook_scope": "unverified"}
    if matches["total"]:
        total, stt, llm, output = map(int, matches["total"][0])
        if total < stt + llm or output != total - stt - llm:
            raise ValueError("inconsistent_total_timing")
        result["legacy_timings"] = {"stop_total_ms": total, "stt_ms": stt,
                                    "llm_ms": llm, "output_and_save_ms": output}
    if matches["stt"]:
        result["legacy_timings"]["stt_finalize_log_ms"] = int(matches["stt"][0][0])
    if matches["llm"]:
        result["legacy_timings"]["llm_polish_log_ms"] = int(matches["llm"][0][0])
    if matches["output"]:
        status, strategy, chars = matches["output"][0]
        result["output_metadata"] = {"status": status, "strategy": strategy, "chars_inserted": int(chars)}
    if hooks:
        if not run_id or hooks[0].get("stage") != "release":
            raise ValueError("incomplete_or_unordered_product_hooks")
        stamps = [x.get("monotonic_ns") for x in hooks]
        if (any(not isinstance(x, int) or x <= 0 for x in stamps) or stamps != sorted(stamps) or
                len({x.get("clock_kind") for x in hooks}) != 1 or
                len({x.get("host") for x in hooks}) != 1 or
                hooks[0].get("clock_kind") not in ("mach_absolute_ns", "windows_qpc_ns") or
                not hooks[0].get("host")):
            raise ValueError("invalid_product_hook_clock")
        stages = [x.get("stage") for x in hooks]
        complete = (len(stages) == 4 and stages[:2] == ["release", "stt_complete"] and
                    stages[2] in ("polish_complete", "polish_skipped") and stages[3] == "output_complete")
        skipped = (len(stages) in (2, 3, 4) and stages[-1] == "path_skipped" and
                   stages[:-1] in (["release"], ["release", "stt_complete"],
                                   ["release", "stt_complete", "polish_complete"],
                                   ["release", "stt_complete", "polish_skipped"]) and
                   hooks[-1].get("reason") in SKIP_REASONS)
        if not (complete or skipped):
            raise ValueError("incomplete_or_unordered_product_hooks")
        result["product_hooks"] = [{"run_id": run_id, "stage": x["stage"], "monotonic_ns": x["monotonic_ns"],
                                    "host": x["host"], "clock_kind": x["clock_kind"], "origin": "product_hook",
                                    **({"reason": x["reason"]} if x.get("reason") in SKIP_REASONS else {})} for x in hooks]
        result["product_hook_scope"] = ("path_skipped_no_join" if skipped else
                                         "same_run_absolute_stage_clock_check_host_clock_before_join")
    return result


def watch_release(log, target, run_id, timeout):
    if not run_id or target.exists():
        raise ValueError("watch_requires_new_owned_run")
    # Start at EOF: an already completed run cannot masquerade as an armed trial.
    with log.open(encoding="utf-8", errors="replace") as stream:
        stream.seek(0, 2)
        print("PRODUCT_RELEASE_WATCH_ARMED", flush=True)
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            position = stream.tell()
            line = stream.readline()
            if not line:
                time.sleep(.02)
                continue
            if not line.endswith("\n"):
                stream.seek(position)
                time.sleep(.02)
                continue
            line = ANSI.sub("", line)
            if HOOK_PREFIX not in line:
                continue
            try:
                event = json.loads(line.split(HOOK_PREFIX, 1)[1])
            except json.JSONDecodeError as exc:
                raise ValueError("malformed_product_hook") from exc
            if event.get("run_id") != run_id:
                continue
            if (event.get("stage") != "release" or not isinstance(event.get("monotonic_ns"), int) or
                    event.get("clock_kind") not in ("mach_absolute_ns", "windows_qpc_ns") or
                    not event.get("host")):
                raise ValueError("invalid_release_product_hook")
            target.parent.mkdir(parents=True, exist_ok=True)
            temporary = target.with_name(target.name + ".writing")
            with temporary.open("x", encoding="utf-8") as out:
                json.dump({"schema": 1, "run_id": run_id, "stage": "release",
                           "origin": "product_hook", "host": event["host"],
                           "clock_kind": event["clock_kind"], "monotonic_ns": event["monotonic_ns"]}, out)
            os.replace(temporary, target)
            print(json.dumps({"product_release_exported": True, "run_id": run_id}))
            return
    raise ValueError("release_product_hook_timeout")


def join_product_receipt(data, receipt, run_id):
    hooks = data["product_hooks"]
    if (len(hooks) != 4 or hooks[2]["stage"] not in ("polish_complete", "polish_skipped") or
            hooks[3]["stage"] != "output_complete" or receipt.get("status") != "exact_visible" or
            receipt.get("release_origin") != "product_hook" or receipt.get("run_id") != run_id or
            receipt.get("host") != hooks[0]["host"] or receipt.get("clock_kind") != hooks[0]["clock_kind"] or
            receipt.get("release_monotonic_ns") != hooks[0]["monotonic_ns"] or
            data.get("output_metadata", {}).get("status", "").lower() != "inserted" or
            data.get("output_metadata", {}).get("chars_inserted", 0) <= 0 or
            not isinstance(receipt.get("visible_monotonic_ns"), int) or
            any(receipt["visible_monotonic_ns"] < hook["monotonic_ns"] for hook in hooks[:3])):
        raise ValueError("receipt_product_hook_join_refused")
    visible = receipt["visible_monotonic_ns"]
    data["product_to_visible_ms"] = {
        stage["stage"]: round((visible - stage["monotonic_ns"]) / 1e6, 3) for stage in hooks
    }
    data["product_hook_scope"] = "same_run_product_stages_to_owned_visible_receipt"
    data["product_insertion_correlated"] = True
    data["receiver_receipt"] = {key: receipt.get(key) for key in (
        "run_id", "case", "receiver", "status", "release_origin", "host", "clock_kind",
        "release_monotonic_ns", "visible_monotonic_ns", "visible_elapsed_ms", "expected_sha256")}
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--isolated-log", type=Path, required=True)
    parser.add_argument("--out", type=Path, help="New receipt path for full-log collection")
    parser.add_argument("--run-id", help="Required to collect [Cursor QA Timing] hooks")
    parser.add_argument("--release-out", type=Path, help="Export only a validated real product release event")
    parser.add_argument("--receipt", type=Path, help="Join a same-run owned visible receipt to product hooks")
    parser.add_argument("--watch-release", action="store_true", help="Arm at EOF and export next matching product release hook")
    parser.add_argument("--watch-timeout", type=float, default=60)
    args = parser.parse_args()
    if args.watch_release:
        if not args.release_out:
            raise ValueError("watch_requires_release_out")
        watch_release(args.isolated_log, args.release_out, args.run_id, args.watch_timeout)
        return
    if not args.out:
        raise ValueError("collection_requires_out")
    if args.out.exists():
        raise ValueError("output_exists")
    # Only the designated isolated log is opened. The original lines never leave memory.
    with args.isolated_log.open(encoding="utf-8", errors="replace") as stream:
        data = collect(stream, args.run_id)
    if args.receipt:
        receipt = json.loads(args.receipt.read_text(encoding="utf-8"))
        data = join_product_receipt(data, receipt, args.run_id)
    if args.release_out:
        if not data["product_hooks"] or args.release_out.exists():
            raise ValueError("release_export_requires_unique_product_hooks")
        args.release_out.parent.mkdir(parents=True, exist_ok=True)
        with args.release_out.open("x", encoding="utf-8") as stream:
            json.dump({"schema": 1, **data["product_hooks"][0]}, stream)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("x", encoding="utf-8") as stream:
        json.dump(data, stream, ensure_ascii=False, indent=2)
    print(json.dumps(data, ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as exc:
        print(json.dumps({"status": "fail_closed", "reason": str(exc).splitlines()[0][:100]}), file=sys.stderr)
        sys.exit(2)
