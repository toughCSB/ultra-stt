"""Owned, read-only receiver QA. Python 3.10+, standard library only.

This tool observes a controlled editor; it never sends keys or changes a document.
It does not claim a product recording or insertion unless external events prove it.
"""
import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import time
import uuid

CASES = {
    "middle": ("시작 | 끝", "시작 | 가운데 끝"),
    "unicode": ("시작 | 끝", "시작 | 한글 🧪 café 42 끝"),
    "negative": ("시작 | 끝", "시작 | 삭제하지 마세요. 9가 아닙니다. 끝"),
    "5m": ("시작 | 끝", "시작 | 5분 첫 문장. 5분 중간 문장. 5분 마지막 문장. 끝"),
    "9m": ("시작 | 끝", "시작 | 9분 첫 문장. 9분 중간 문장. 9분 마지막 문장. 끝"),
    "10m": ("시작 | 끝", "시작 | 10분 첫 문장. 10분 중간 문장. 10분 마지막 문장. 끝"),
}
ALLOWED_ORIGINS = {"synthetic_playback", "manual_release", "product_hook"}
MARK_ORIGINS = {"synthetic_playback", "manual_release"}
STAGES = ("release", "stt_complete", "polish_complete", "output_complete")
OWNED_TITLE = re.compile(r"UltraSTT-QA-([0-9a-f]{12})\.txt\Z")


def valid_fixture(f):
    match = OWNED_TITLE.fullmatch(f.get("title", ""))
    return (match is not None and match.group(1) == f.get("run_id") and
            f.get("case") in CASES and (f.get("baseline"), f.get("expected")) == CASES[f["case"]] and
            f.get("caret_utf16") == len(f["baseline"][:f["baseline"].index("|") + 1].encode("utf-16-le")) // 2)


def clock_kind():
    return "mach_absolute_ns" if sys.platform == "darwin" else "windows_qpc_ns"


def clock_ns():
    # /usr/bin/python3 on some Macs reports a process-relative monotonic epoch.
    # mach_absolute_time is one host-wide uptime clock for separate QA processes.
    if sys.platform == "darwin":
        lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
        class Timebase(ctypes.Structure):
            _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]
        base = Timebase()
        lib.mach_timebase_info(ctypes.byref(base))
        lib.mach_absolute_time.restype = ctypes.c_uint64
        return lib.mach_absolute_time() * base.numer // base.denom
    return time.monotonic_ns()


def digest(value):
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


def write_exclusive(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as stream:
        json.dump(data, stream, ensure_ascii=False, indent=2)


def fixture(args):
    base, expected = CASES[args.case]
    assert expected.startswith(base[:base.index("|") + 1]) and expected.endswith(base[base.index("|") + 1:])
    nonce = uuid.uuid4().hex[:12]
    title = "UltraSTT-QA-" + nonce + ".txt"
    data = {"schema": 1, "run_id": nonce, "case": args.case, "title": title,
            "baseline": base, "expected": expected, "caret_utf16": len(base[:base.index("|") + 1].encode("utf-16-le")) // 2,
            "marker_is_elapsed_time": False}
    write_exclusive(args.out, data)
    print(json.dumps({"fixture": str(args.out), "title": title, "case": args.case, "caret_utf16": data["caret_utf16"]}))


def mark(args):
    fixture_data = json.loads(args.fixture.read_text(encoding="utf-8"))
    data = {"schema": 1, "run_id": fixture_data["run_id"], "stage": args.stage,
            "origin": args.origin, "host": platform.node(), "clock_kind": clock_kind(),
            "monotonic_ns": clock_ns()}
    write_exclusive(args.out, data)
    print(json.dumps(data))


def prepare(args):
    f = json.loads(args.fixture.read_text(encoding="utf-8"))
    if not valid_fixture(f):
        raise ValueError("fixture_not_owned")
    scratch = args.scratch.resolve()
    if sys.platform == "win32":
        if scratch.drive.upper() != "C:":
            raise ValueError("windows_scratch_must_be_C")
    elif sys.platform == "darwin":
        if not str(scratch).startswith("/private/tmp/"):
            raise ValueError("mac_scratch_must_be_private_tmp")
    else:
        raise ValueError("unsupported_platform")
    scratch.mkdir(parents=True, exist_ok=True)
    document = scratch / f["title"]
    with document.open("x", encoding="utf-8") as stream:
        stream.write(f["baseline"])
    if not args.launch:
        print(json.dumps({"document": str(document), "launched": False}))
        return
    if sys.platform == "win32":
        child = subprocess.Popen(["notepad.exe", str(document)])
        here = Path(__file__).resolve().parent
        found = None
        for _ in range(12):
            discovery = subprocess.run(
                ["pwsh", "-NoProfile", "-NonInteractive", "-File", str(here / "probe-notepad.ps1"),
                 "-Title", f["title"], "-Discover"],
                capture_output=True, text=True, encoding="utf-8", errors="strict", timeout=4,
            )
            if discovery.returncode == 0:
                found = json.loads(discovery.stdout)
                break
            time.sleep(.25)
        if not found or found.get("owned") is not True:
            raise ValueError("owned_notepad_gui_discovery_failed_no_process_cleanup")
        pid = found["pid"]
    else:
        def textedit_pids():
            result = subprocess.run(["pgrep", "-x", "TextEdit"], capture_output=True, text=True)
            return {int(line) for line in result.stdout.splitlines() if line.isdigit()}
        before = textedit_pids()
        subprocess.run(["open", "-n", "-a", "TextEdit", str(document)], check=True, timeout=10)
        found = set()
        for _ in range(30):
            found = textedit_pids() - before
            if found:
                break
            time.sleep(.1)
        if len(found) != 1:
            raise ValueError("new_textedit_pid_not_unique")
        pid = found.pop()
    result = {"document": str(document), "launched": True, "pid": pid,
              "note": "verify exact owned window and focus before marking release"}
    if sys.platform == "win32":
        result.update({"hwnd": found["hwnd"], "launcher_pid": child.pid,
                       "shared_notepad_process_possible": True, "cleanup": "close_owned_tab_only"})
    print(json.dumps(result))


def verify_events(events, fixture_data, release_ns, now_ns):
    seen = {}
    for event in events:
        if (event.get("run_id") != fixture_data["run_id"] or
                event.get("host") != platform.node() or
                event.get("origin") not in ALLOWED_ORIGINS or event.get("clock_kind") != clock_kind() or
                event.get("stage") not in STAGES or
                not isinstance(event.get("monotonic_ns"), int)):
            raise ValueError("invalid_stage_event")
        stamp = event["monotonic_ns"]
        if stamp < release_ns or stamp > now_ns or event["stage"] in seen:
            raise ValueError("invalid_stage_order_or_clock")
        seen[event["stage"]] = event
    if "release" not in seen or seen["release"]["monotonic_ns"] != release_ns:
        raise ValueError("release_event_missing")
    prior = release_ns
    for stage in STAGES[1:]:
        if stage in seen:
            if seen[stage]["monotonic_ns"] < prior:
                raise ValueError("invalid_stage_order_or_clock")
            prior = seen[stage]["monotonic_ns"]
    return [{"stage": stage, "origin": seen[stage]["origin"],
             "elapsed_ms": round((seen[stage]["monotonic_ns"] - release_ns) / 1e6, 3)}
            for stage in STAGES if stage in seen]


def probe(args, fixture_data):
    here = Path(__file__).resolve().parent
    if args.receiver == "notepad":
        if args.pid <= 0:
            raise ValueError("editor_pid_required")
        if sys.platform != "win32":
            raise ValueError("notepad_requires_windows")
        command = ["pwsh", "-NoProfile", "-NonInteractive", "-File", str(here / "probe-notepad.ps1"),
                   "-ProcessId", str(args.pid), "-Title", fixture_data["title"]]
    elif args.receiver == "textedit":
        if args.pid <= 0 or not args.mac_probe:
            raise ValueError("editor_pid_and_probe_required")
        if sys.platform != "darwin":
            raise ValueError("textedit_requires_macos")
        command = [str(args.mac_probe), "textedit", str(args.pid), fixture_data["title"]]
    elif args.receiver == "herdr":
        if not args.pane or not args.terminal or not args.app_terminal or not args.snapshot:
            raise ValueError("herdr_identity_required")
        def app_command(*parts):
            prefix = ["hc", "exec", "--on", args.app_machine] if args.app_machine else []
            result = subprocess.run(prefix + ["herdr-app", *parts], capture_output=True, text=True,
                                    encoding="utf-8", errors="strict", timeout=3, check=True)
            return json.loads(result.stdout)
        state = app_command("status")
        inventory = app_command("ls")
        panes = [pane for space in inventory["spaces"] for tab in space["tabs"]
                 for pane in tab["terminals"] if pane.get("pane") == args.pane]
        if (len(panes) != 1 or panes[0].get("terminal") != args.app_terminal or
                args.app_terminal.split("/")[-1] != args.terminal.split("/")[-1]):
            raise ValueError("herdr_pane_terminal_mismatch")
        core_terminal = args.terminal.split("/", 1)[-1] if args.terminal.startswith("sv/") and sys.platform == "win32" else args.terminal
        process = subprocess.run(["hc", "get", core_terminal], capture_output=True, text=True,
                                 encoding="utf-8", errors="strict", timeout=3, check=True)
        terminal = json.loads(process.stdout)
        argv = (terminal.get("foreground") or {}).get("argv", [])
        own = (state.get("focused_pane") == args.pane and terminal.get("state") == "live" and
               len(argv) >= 4 and Path(argv[1]).name.casefold() == "receiver-herdr.py" and
               argv[2] == str(args.fixture) and argv[3] == str(args.snapshot))
        if not own:
            raise ValueError("herdr_ownership_or_focus_lost")
        snap = json.loads(args.snapshot.read_text(encoding="utf-8"))
        return {"owned": snap.get("run_id") == fixture_data["run_id"], "focused": True,
                "visible": False, "value": snap.get("value")}
    else:
        raise ValueError("unsupported_receiver")
    result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="strict", timeout=3, check=False)
    if result.returncode:
        raise ValueError("probe_failed")
    return json.loads(result.stdout)


def observe(args):
    f = json.loads(args.fixture.read_text(encoding="utf-8"))
    if not valid_fixture(f):
        raise ValueError("fixture_not_owned_or_modified")
    if args.wait_release:
        armed_until = time.monotonic() + args.arm_timeout
        announced = False
        while not args.release.exists() and time.monotonic() < armed_until:
            try:
                state = probe(args, f)
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, json.JSONDecodeError) as exc:
                raise ValueError("prearmed_probe_failed") from exc
            if (state.get("owned") is not True or state.get("focused") is not True or
                    state.get("visible") is not True or state.get("value") != f["baseline"]):
                raise ValueError("prearmed_receiver_not_owned_focused_or_baseline")
            if not announced:
                print("OWNED_RECEIVER_ARMED", flush=True)
                announced = True
            time.sleep(args.interval)
        if not args.release.exists():
            raise ValueError("release_hook_timeout")
    event = json.loads(args.release.read_text(encoding="utf-8"))
    release_ns = event.get("monotonic_ns")
    if (event.get("stage") != "release" or event.get("run_id") != f["run_id"] or
            event.get("host") != platform.node() or event.get("clock_kind") != clock_kind() or
            event.get("origin") not in ALLOWED_ORIGINS or
            not isinstance(release_ns, int) or release_ns > clock_ns()):
        raise ValueError("invalid_release_marker")
    if (clock_ns() - release_ns) / 1e9 > args.max_age:
        raise ValueError("stale_release_marker")
    stages = [event]
    if args.events:
        stages.extend(json.loads(line) for line in args.events.read_text(encoding="utf-8").splitlines() if line.strip())
    report = {"schema": 1, "run_id": f["run_id"], "case": f["case"], "receiver": args.receiver,
              "pid": args.pid, "release_origin": event["origin"], "clock_kind": clock_kind(),
              "host": platform.node(), "release_monotonic_ns": release_ns,
              "scope": "owned_receiver_observation",
              "product_path_proven": False, "recording_duration_proven": False,
              "expected_sha256": digest(f["expected"]), "baseline_sha256": digest(f["baseline"]),
              "status": "unverified", "visible_elapsed_ms": None, "observations": 0}
    deadline = time.monotonic() + args.timeout
    try:
        first = True
        while time.monotonic() < deadline:
            state = probe(args, f)
            report["observations"] += 1
            visible = state.get("visible") is True
            if not (state.get("owned") is True and state.get("focused") is True and (visible or args.receiver == "herdr")):
                raise ValueError("ownership_or_focus_lost")
            value = state.get("value")
            if not isinstance(value, str):
                raise ValueError("receiver_value_unavailable")
            if first and value not in (("", f["expected"]) if args.receiver == "herdr" else (f["baseline"], f["expected"])):
                raise ValueError("unexpected_initial_content")
            first = False
            if value == f["expected"]:
                report["status"] = "exact_visible" if visible else "exact_terminal_received"
                finish_ns = clock_ns()
                report["visible_monotonic_ns" if visible else "terminal_received_monotonic_ns"] = finish_ns
                report["visible_elapsed_ms" if visible else "terminal_received_elapsed_ms"] = round((finish_ns - release_ns) / 1e6, 3)
                break
            prefix = f["baseline"][:f["baseline"].index("|") + 1]
            suffix = f["baseline"][len(prefix):]
            inserted = f["expected"][len(prefix):-len(suffix)]
            allowed = (f["expected"].startswith(value) if args.receiver == "herdr" else
                       value.startswith(prefix) and value.endswith(suffix) and inserted.startswith(value[len(prefix):-len(suffix)]))
            if not allowed:
                raise ValueError("unexpected_receiver_content")
            time.sleep(args.interval)
        if report["status"] == "unverified":
            report["status"] = "timeout"
    except (ValueError, subprocess.TimeoutExpired, subprocess.CalledProcessError, json.JSONDecodeError, OSError) as exc:
        report["status"] = "fail_closed"
        report["reason"] = str(exc).splitlines()[0][:100]
    try:
        report["stages"] = verify_events(stages, f, release_ns, clock_ns())
    except ValueError as exc:
        report["status"] = "fail_closed"
        report["reason"] = str(exc)
    # Never write receiver text or private window metadata to the receipt.
    write_exclusive(args.out, report)
    print(json.dumps(report, ensure_ascii=False))
    return 0 if report["status"] in ("exact_visible", "exact_terminal_received") else 2


def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fixture")
    f.add_argument("--case", choices=CASES, required=True)
    f.add_argument("--out", type=Path, required=True)
    m = sub.add_parser("mark")
    m.add_argument("--fixture", type=Path, required=True)
    m.add_argument("--out", type=Path, required=True)
    m.add_argument("--stage", choices=STAGES, required=True)
    m.add_argument("--origin", choices=sorted(MARK_ORIGINS), required=True)
    prep = sub.add_parser("prepare")
    prep.add_argument("--fixture", type=Path, required=True)
    prep.add_argument("--scratch", type=Path, required=True)
    prep.add_argument("--launch", action="store_true")
    o = sub.add_parser("observe")
    o.add_argument("--fixture", type=Path, required=True)
    o.add_argument("--release", type=Path, required=True)
    o.add_argument("--events", type=Path)
    o.add_argument("--out", type=Path, required=True)
    o.add_argument("--receiver", choices=("notepad", "textedit", "herdr"), required=True)
    o.add_argument("--pid", type=int, default=0, help="Required for Notepad/TextEdit; not used for Herdr")
    o.add_argument("--mac-probe", type=Path, help="Compiled probe-textedit.swift, in /private/tmp")
    o.add_argument("--terminal", help="Own hc terminal ID for Herdr")
    o.add_argument("--pane", help="Own Herdr pane ID")
    o.add_argument("--app-terminal", help="Exact Herdr app qualifier such as sv/tID from herdr-app ls")
    o.add_argument("--app-machine", help="Machine running the Herdr GUI, e.g. mac; omit for local GUI")
    o.add_argument("--snapshot", type=Path, help="Own receiver-herdr.py snapshot on the same machine")
    o.add_argument("--timeout", type=float, default=15)
    o.add_argument("--interval", type=float, default=.05)
    o.add_argument("--max-age", type=float, default=120)
    o.add_argument("--wait-release", action="store_true", help="Arm while owned baseline is visible; require hook file later")
    o.add_argument("--arm-timeout", type=float, default=30)
    args = p.parse_args()
    if args.cmd == "fixture": fixture(args)
    elif args.cmd == "mark": mark(args)
    elif args.cmd == "prepare": prepare(args)
    else: return observe(args)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, KeyError) as error:
        print(json.dumps({"status": "fail_closed", "reason": str(error).splitlines()[0][:100]}), file=sys.stderr)
        sys.exit(2)
