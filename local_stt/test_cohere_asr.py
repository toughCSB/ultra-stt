"""Regression checks for the offline recording path. No model download or GPU required."""

import numpy as np
import pytest

from local_stt.cohere_asr import LIMIT, RATE, CohereRecognizer, chunks


@pytest.mark.parametrize("length", [1, LIMIT, LIMIT + 1, RATE * 600])
def test_frame_coverage(length: int) -> None:
    source = np.arange(length, dtype=np.float32) / length
    parts = list(chunks(source))
    assert all(0 < len(part) <= LIMIT for part in parts)
    assert np.array_equal(np.concatenate(parts), source)


def test_split_inside_pause() -> None:
    audio = np.full(RATE * 60, 0.1, dtype=np.float32)
    audio[RATE * 27 : RATE * 28] = 0
    assert RATE * 27 < len(next(chunks(audio))) < RATE * 28


class StubRecognizer(CohereRecognizer):
    def __init__(self, results: list[str]) -> None:
        self.results = iter(results)

    def _decode(self, chunk: np.ndarray) -> str:
        return next(self.results)


def test_silence_and_interrupted_long_result() -> None:
    audio = np.full(RATE * 50, 0.1, dtype=np.float32)
    assert StubRecognizer([]).transcribe(np.zeros_like(audio), "ko") == ""
    with pytest.raises(RuntimeError, match="voiced segment"):
        StubRecognizer(["앞부분", ""]).transcribe(audio, "ko")
    assert (
        StubRecognizer(["첫 문장", "끝 문장"]).transcribe(audio, "ko")
        == "첫 문장 끝 문장"
    )


def test_live_does_not_use_batch_recognizer() -> None:
    with pytest.raises(ValueError, match="batch"):
        StubRecognizer([]).transcribe(np.zeros(RATE, dtype=np.float32), "ko", live=True)
