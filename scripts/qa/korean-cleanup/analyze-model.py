"""Summarize six approved synthetic model outputs without dumping their text."""

import argparse
import difflib
import json
import re
from pathlib import Path


FIXTURES = {case["id"]: case["text"] for case in json.loads(Path(__file__).with_name("model_cases.json").read_text(encoding="utf-8"))}
CHECKS = {
    "amount_negation": ("십삼만칠천오백", "취소하지마세요", "10월3일", "10월4일", "부가세는별도"),
    "quote_mixed_emphasis": ("정말정말", '"취소하지마"', "GitHubPR#124", "B2BAPIv2.1", "변경하지마세요"),
    "long_tail": (
        "반품접수는월요일오전", "배송주소는부산지점", "최서준팀장님", "김민서팀장님",
        "십삼만칠천오백원", "부가세는별도", "결제요청은승인전", "계약서초안은법무팀검토",
        "로그인버튼은이번배포에서변경하지", "고객문의답변은화요일오후세시",
        "서버점검은수요일새벽두시", "음성기록을삭제하지", "GitHubPR#124",
        "main브랜치에는병합하지", "B2BAPIv2.1", "읽기권한만사용",
        "실패한전송은중복발송여부", "회의실은3층A실", "공개안내문에는배송주소",
        "주문번호4821", "두번째요청은보류", "품질검사결과는수요일회의",
        "고객동의가확인된계정", "외부링크는문서에만기록", "변경된금액을고객에게다시확인",
        "백업파일은관리자확인전", "실행시각과장치이름", "현장방문은담당자에게날짜",
        "재고수량은열두개", "출고수량은일곱개", "영수증사본은내부검토용폴더",
        "긴급연락은야간당직자", "10월4일예약을취소하지않고인원두명을유지",
    ),
}


def compact(value):
    return re.sub(r"\s+", "", value)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("result", type=Path)
    args = parser.parse_args()
    rows = [json.loads(line) for line in args.result.read_text(encoding="utf-8").splitlines() if line]
    summary = []
    for row in rows:
        source = FIXTURES[row["case"]]
        output = row.get("output", "")
        normalized = compact(output)
        missing = [item for item in CHECKS[row["case"]] if item not in normalized]
        deleted = sum(end - start for tag, start, end, _, _ in difflib.SequenceMatcher(None, compact(source), normalized).get_opcodes() if tag == "delete")
        summary.append({
            "case": row["case"], "style": row["style"], "status": row["status"],
            "elapsed_ms": row["elapsed_ms"], "equals_raw": row.get("equals_raw"),
            "missing_anchors": missing, "deleted_nonspace_chars": deleted,
            "anchors_checked": len(CHECKS[row["case"]]),
            "input_chars": len(source), "output_chars": len(output),
            "newline_count": output.count("\n"),
            "manual_review_required": True,
        })
    print(json.dumps({"attempts": len(rows), "successes": sum(row["status"] == "success" for row in rows), "rows": summary}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
