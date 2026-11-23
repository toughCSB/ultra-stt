"""Offline, transcript-stage Korean cleanup comparison. No model or STT calls."""

import argparse
import hashlib
import json
import re
import statistics
import time
from pathlib import Path


HERE = Path(__file__).resolve()
MODEL_CASES = HERE.with_name("model_cases.json")
STYLES = ("ai_off_raw", "conservative_local")

# Exact text from the prior synthetic dictation manifest, embedded for clean checkouts.
KNOWN_AUDIO = (
    ("meeting", "내일 오후 세 시에 회의가 있습니다.", "synthetic-meeting.wav"),
    ("correction", "음, 내일, 아니, 모레 오후 세 시에 회의가 있습니다.", "synthetic-correction.wav"),
    ("amount", "최서준 팀장님께 보내는 견적 금액은 십삼만 칠천오백 원입니다. 부가세는 별도입니다.", "synthetic-amount.wav"),
    ("negation", "예약을 취소하지 마세요. 날짜만 십월 삼일에서 십월 사일로 바꿔 주세요. 인원은 두 명 그대로입니다.", "synthetic-negation.wav"),
    ("short-confirmation", "네, 확인했습니다.", "synthetic-short-confirmation.wav"),
)


def cases(wav_dir):
    for name, transcript, filename in KNOWN_AUDIO:
        # WAV annotation is opt-in; no audio is read in a clean checkout run.
        audio = wav_dir / filename if wav_dir else None
        digest = hashlib.sha256(audio.read_bytes()).hexdigest() if audio and audio.is_file() else None
        yield name, transcript, digest
    yield "short_mixed", "어, GitHub PR #124  확인해 주세요 , main은 변경하지 마세요!", None
    yield "numeric_indent_code", (
        "견적은 137,500원이고  세금은 별도입니다.\n"
        "    total  = 137,500  # keep  two spaces\n"
        "```python\nvalue  = 137,500\n```\n"
        "`x  = 1`은 그대로 둡니다."
    ), None
    model_cases = json.loads(MODEL_CASES.read_text(encoding="utf-8"))
    if len(model_cases) != 3 or {item["id"] for item in model_cases} != {
        "amount_negation", "quote_mixed_emphasis", "long_tail"
    }:
        raise ValueError("model_cases.json must contain the three reviewed cases")
    for item in model_cases:
        yield item["id"], item["text"], None


def outside_quotes(text):
    return re.split(r'("[^"\n]*")', text)


def lines_with_policy(text):
    fence = None
    for line in text.splitlines(keepends=True):
        marker = next((kind for kind in ("```", "~~~") if line.lstrip().startswith(kind)), None)
        if marker:
            fence = None if fence == marker else marker
            yield line, False
        else:
            editable = not (fence or line.startswith((" ", "\t")) or "`" in line
                            or re.match(r"[A-Za-z_]\w*\s*=", line))
            yield line, editable


def local_format(text):
    result = []
    for line, editable in lines_with_policy(text):
        if not editable:
            result.append(line)
            continue
        parts = outside_quotes(line)
        for index in range(0, len(parts), 2):
            part = re.sub(r" {2,}", " ", parts[index])
            part = re.sub(r" +([,!?])", r"\1", part)
            parts[index] = re.sub(r",(?=[^\s\d])", ", ", part)
        result.append("".join(parts))
    return "".join(result)


def defects(text):
    return sum(
        len(re.findall(r" {2,}| +[,!?]|,(?=[^\s\d])", part))
        for line, editable in lines_with_policy(text) if editable
        for part in outside_quotes(line)[::2]
    )


def quality(raw, output):
    # This is a lexical preservation check, not a semantic-quality verdict.
    quote_contents = outside_quotes(raw)[1::2]
    raw_lines = list(lines_with_policy(raw))
    output_lines = output.splitlines(keepends=True)
    return {
        "content_preserved_exact": re.sub(r"\s+", "", raw) == re.sub(r"\s+", "", output),
        "structure_preserved": re.findall(r"\d+(?:\.\d+)?", raw) == re.findall(r"\d+(?:\.\d+)?", output)
        and all(quote in output for quote in quote_contents)
        and raw.count("\n") == output.count("\n"),
        "protected_ok": len(raw_lines) == len(output_lines)
        and all(editable or line == output_lines[index]
                for index, (line, editable) in enumerate(raw_lines))
        and re.findall(r"\d{1,3}(?:,\d{3})+(?:[가-힣A-Za-z]+)?", raw)
        == re.findall(r"\d{1,3}(?:,\d{3})+(?:[가-힣A-Za-z]+)?", output),
        "format_defects": defects(output),
    }


def timed(fn, text, iterations, rounds):
    for _ in range(50):
        fn(text)
    samples = []
    for _ in range(rounds):
        started = time.perf_counter_ns()
        for _ in range(iterations):
            fn(text)
        samples.append((time.perf_counter_ns() - started) / iterations / 1000)
    return round(statistics.median(samples), 3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--iterations", type=int, default=2000)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--wav-dir", type=Path, help="optional directory with prior synthetic WAVs")
    args = parser.parse_args()
    if not 1 <= args.iterations <= 100000 or not 1 <= args.rounds <= 20:
        parser.error("iterations must be 1..100000 and rounds 1..20")
    rows = []
    for name, transcript, audio_sha256 in cases(args.wav_dir):
        outputs = {"ai_off_raw": transcript, "conservative_local": local_format(transcript)}
        row = {"case": name, "audio_sha256": audio_sha256, "input_sha256": hashlib.sha256(transcript.encode()).hexdigest(), "input_chars": len(transcript)}
        for style, output in outputs.items():
            row[style] = {**quality(transcript, output), "median_cleanup_us": timed((lambda value: value) if style == "ai_off_raw" else local_format, transcript, args.iterations, args.rounds)}
        rows.append(row)
    result = {
        "scope": "offline transcript cleanup only; WAV annotated if available, STT not run",
        "iterations": args.iterations,
        "rounds": args.rounds,
        "cases": rows,
        "original_model": "not_measured",
        "minimal_model": "not_measured",
    }
    print(json.dumps(result, ensure_ascii=False, indent=2))
    if any(not all(row[style][check] for check in
                   ("content_preserved_exact", "structure_preserved", "protected_ok"))
           for row in rows for style in STYLES):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
