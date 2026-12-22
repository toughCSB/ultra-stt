"""Korean batch ASR on the pinned Cohere Transcribe 2 (2B) CPU ONNX export.

The local wire format remains compatible with clients of the original SB server.
Live recognition with rolling prefix hints is deliberately handled separately.
"""

from __future__ import annotations

import json
from pathlib import Path

import numpy as np

MODEL_DIR = "cohere-transcribe-2-fp16"
RATE = 16000
FRAME = RATE // 50
LIMIT = 34 * RATE


def chunks(samples: np.ndarray):
    """Choose the quietest 200 ms gap near each boundary. Never skip or overlap samples."""
    while len(samples) > LIMIT:
        start = 23 * RATE
        frames = samples[start:LIMIT].reshape(-1, FRAME)
        energy = np.mean(frames**2, axis=1)
        # Prefer a longer gap over the tiny dip between two voiced syllables.
        wide = np.convolve(energy, np.ones(10), mode="valid")
        best = np.flatnonzero(wide <= wide.min() * 1.25 + 1e-7)[-1]
        cut = start + (int(best) + 5) * FRAME
        yield samples[:cut]
        samples = samples[cut:]
    if len(samples):
        yield samples


class CohereRecognizer:
    def __init__(self, root: Path):
        import onnxruntime as ort

        options = ort.SessionOptions()
        options.intra_op_num_threads = 4
        options.inter_op_num_threads = 1
        options.add_session_config_entry("session.intra_op.allow_spinning", "0")
        options.log_severity_level = 3
        folder = root / "models" / MODEL_DIR
        common = folder / "common"

        def load(path):
            return ort.InferenceSession(
                str(path), options, providers=["CPUExecutionProvider"]
            )

        self.features = load(common / "features.onnx")
        self.encoder, self.first, self.step = [
            load(folder / "2b-fp16" / f"2b_{part}_fp16.onnx")
            for part in ("encoder", "first", "step")
        ]
        self.vocab = json.loads((common / "vocab.json").read_text(encoding="utf8"))
        config = json.loads((common / "prompts.json").read_text(encoding="utf8"))["2b"]
        self.prompt = np.array([config["prompts"]["ko"]], dtype=np.int64)
        self.eos = config["eos"]
        self.special = set(config["special"])
        self.cache_names = [i.name for i in self.step.get_inputs()[2:]]

    def _decode(self, chunk: np.ndarray) -> str:
        features, mask = self.features.run(None, {"waveform": chunk[None, :]})
        (hidden,) = self.encoder.run(
            None, {"input_features": features, "attention_mask": mask}
        )
        feeds = {"decoder_input_ids": self.prompt, "encoder_hidden": hidden}
        logits, _, *cache = self.first.run(None, feeds)
        data = bytearray()
        for _ in range(512):
            token = int(np.argmax(logits))
            if token == self.eos:
                return data.decode("utf8", "replace").replace("▁", " ").strip()
            if token not in self.special:
                piece = self.vocab[token]
                if piece.startswith("<0x") and piece.endswith(">") and len(piece) == 6:
                    data.append(int(piece[3:5], 16))
                else:
                    data.extend(piece.encode("utf8"))
            feeds["decoder_input_ids"] = np.array([[token]], dtype=np.int64)
            # First step returns the immutable cross-attention cache as well.
            # Subsequent steps only replace the self-attention entries.
            feeds.update(zip(self.cache_names, cache))
            logits, _, *cache = self.step.run(None, feeds)
        raise RuntimeError("Cohere decoder did not finish")

    def transcribe(
        self,
        samples: np.ndarray,
        language: str,
        live: bool = False,
        prompt: str = "",
        hotwords: str = "",
    ) -> str:
        if live or language != "ko":
            raise ValueError("Korean batch speech required")
        parts = []
        for chunk in chunks(samples):
            if len(chunk) < FRAME or np.max(np.abs(chunk)) < 0.0005:
                continue
            decoded = self._decode(chunk)
            if decoded:
                parts.append(decoded)
            elif len(samples) > LIMIT and np.mean(chunk**2) > 0.012**2:
                raise RuntimeError("Empty recognition for a voiced segment")
        return " ".join(parts)
