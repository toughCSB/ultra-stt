"""Bounded synthetic-only receiver for a newly created, owned hc terminal."""
import argparse
import json
import os
from pathlib import Path
import re
import sys
import time


def publish(path, run_id, value):
    temp = path.with_name(path.name + ".writing")
    temp.write_text(json.dumps({"run_id": run_id, "value": value}, ensure_ascii=False), encoding="utf-8")
    os.replace(temp, path)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("fixture", type=Path)
    parser.add_argument("snapshot", type=Path)
    args = parser.parse_args()
    fixture = json.loads(args.fixture.read_text(encoding="utf-8"))
    if not re.fullmatch(r"UltraSTT-QA-[0-9a-f]{12}\.txt", fixture["title"]) or fixture["run_id"] != fixture["title"][12:24]:
        raise ValueError("not_owned_fixture")
    args.snapshot.parent.mkdir(parents=True, exist_ok=True)
    text = ""
    publish(args.snapshot, fixture["run_id"], text)
    print("ULTRA_STT_OWNED_RECEIVER_READY " + fixture["run_id"], flush=True)
    started = time.monotonic()
    if os.name == "nt":
        import msvcrt
        def next_char():
            if msvcrt.kbhit():
                char = msvcrt.getwch()
                if char in ("\x00", "\xe0"):
                    msvcrt.getwch()
                    return None
                if 0xD800 <= ord(char) <= 0xDBFF:
                    until = time.monotonic() + .2
                    while not msvcrt.kbhit() and time.monotonic() < until:
                        time.sleep(.001)
                    if not msvcrt.kbhit():
                        return None
                    low = msvcrt.getwch()
                    if not 0xDC00 <= ord(low) <= 0xDFFF:
                        return None
                    return chr(0x10000 + (ord(char) - 0xD800) * 1024 + ord(low) - 0xDC00)
                if 0xDC00 <= ord(char) <= 0xDFFF:
                    return None
                return char
            return None
    else:
        import codecs
        import select
        import termios
        import tty
        fd = sys.stdin.fileno()
        prior = termios.tcgetattr(fd)
        tty.setraw(fd)
        decoder = codecs.getincrementaldecoder("utf-8")()
        def next_char():
            if select.select([sys.stdin], [], [], 0)[0]:
                return decoder.decode(os.read(fd, 4))
            return None
    try:
        while time.monotonic() - started < 90 and len(text) <= len(fixture["expected"]) + 8:
            char = next_char()
            if char:
                text += char
                publish(args.snapshot, fixture["run_id"], text)
                if text == fixture["expected"]:
                    time.sleep(3)
                    break
            else:
                time.sleep(.01)
    finally:
        if os.name != "nt":
            termios.tcsetattr(fd, termios.TCSADRAIN, prior)
    print("\nULTRA_STT_OWNED_RECEIVER_END " + fixture["run_id"], flush=True)


if __name__ == "__main__":
    main()
