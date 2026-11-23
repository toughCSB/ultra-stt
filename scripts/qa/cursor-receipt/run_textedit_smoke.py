"""One owned, synthetic TextEdit receiver run. Never claims product STT timing."""
import argparse
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import time
import uuid


def call(command, timeout=20):
    result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8",
                            errors="strict", timeout=timeout, check=False)
    if result.returncode:
        raise RuntimeError(f"owned_step_failed:{Path(command[0]).name}:{result.returncode}")
    return result.stdout.strip()


def main():
    if sys.platform != "darwin":
        raise RuntimeError("mac_only")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=("middle", "unicode", "negative", "5m", "9m", "10m"), default="middle")
    parser.add_argument("--scratch", type=Path, default=Path("/private/tmp") / ("ultra-cursor-qa-" + uuid.uuid4().hex[:12]))
    args = parser.parse_args()
    scratch = args.scratch.resolve()
    if not str(scratch).startswith("/private/tmp/ultra-cursor-qa-"):
        raise RuntimeError("scratch_must_be_private_tmp_owned_prefix")
    scratch.mkdir(parents=True, exist_ok=False)
    print(json.dumps({"scratch": str(scratch)}), flush=True)
    source = Path(__file__).resolve().parent
    core = source / "cursor_receipt.py"
    probe = scratch / "probe-textedit"
    sender = scratch / "textedit-smoke"
    call(["swiftc", str(source / "probe-textedit.swift"), "-o", str(probe)], 60)
    call(["swiftc", str(source / "textedit-smoke.swift"), "-o", str(sender)], 60)
    fixture = scratch / "fixture.json"
    call([sys.executable, str(core), "fixture", "--case", args.case, "--out", str(fixture)])
    meta = json.loads(fixture.read_text(encoding="utf-8"))
    prepared = json.loads(call([sys.executable, str(core), "prepare", "--fixture", str(fixture),
                                "--scratch", str(scratch), "--launch"]))
    pid = prepared["pid"]
    (scratch / "prepared.json").write_text(json.dumps({"pid": pid, "title": meta["title"]}), encoding="utf-8")
    release = scratch / "release.json"
    receipt = scratch / "receipt.json"
    observer = None
    sender_result = "not_started"
    cleanup = "not_started"
    try:
        time.sleep(1)
        call([str(probe), "textedit", str(pid), meta["title"], "activate"])
        observer = subprocess.Popen([sys.executable, str(core), "observe", "--fixture", str(fixture),
            "--release", str(release), "--wait-release", "--receiver", "textedit", "--pid", str(pid),
            "--mac-probe", str(probe), "--out", str(receipt), "--timeout", "12", "--arm-timeout", "8"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="strict")
        readable, _, _ = select.select([observer.stdout], [], [], 8)
        if not readable or observer.stdout.readline().strip() != "OWNED_RECEIVER_ARMED":
            raise RuntimeError("observer_not_armed")
        call([sys.executable, str(core), "mark", "--fixture", str(fixture), "--stage", "release",
              "--origin", "synthetic_playback", "--out", str(release)])
        sender_result = json.loads(call([str(sender), "send", str(pid), str(fixture)]))["status"]
        observer.communicate(timeout=16)
        result = json.loads(receipt.read_text(encoding="utf-8")) if receipt.exists() else {"status": "missing_receipt"}
        if observer.returncode != 0 or result.get("status") != "exact_visible" or sender_result != "synthetic_exact_receiver":
            raise RuntimeError("synthetic_exact_visible_not_verified")
        print(json.dumps({"status": "synthetic_exact_visible", "run_id": meta["run_id"],
                          "receipt": str(receipt), "observations": result["observations"],
                          "visible_elapsed_ms": result["visible_elapsed_ms"],
                          "scope": "synthetic_sender_only"}))
    finally:
        if observer and observer.poll() is None:
            observer.terminate()
            observer.communicate(timeout=3)
        try:
            restored = json.loads(call([str(sender), "restore", str(pid), str(fixture)]))
            if restored.get("status") == "owned_baseline_restored":
                os.kill(pid, signal.SIGTERM)
                cleanup = "owned_baseline_restored_and_process_terminated"
        except (RuntimeError, OSError, json.JSONDecodeError):
            if sender_result == "not_started":
                try:
                    os.kill(pid, signal.SIGTERM)
                    cleanup = "untouched_owned_process_terminated"
                except OSError:
                    cleanup = "untouched_owned_process_already_gone"
            else:
                cleanup = "owned_document_left_for_review"
        (scratch / "cleanup.json").write_text(json.dumps({"run_id": meta["run_id"], "cleanup": cleanup}), encoding="utf-8")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, subprocess.TimeoutExpired, ValueError) as error:
        print(json.dumps({"status": "fail_closed", "reason": str(error).splitlines()[0][:100]}), file=sys.stderr)
        sys.exit(2)
