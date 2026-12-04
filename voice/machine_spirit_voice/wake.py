"""Wake word and end-of-speech detection, both with sherpa-onnx.

The wake phrase is given as text: it is cut into the keyword model's BPE pieces with
sentencepiece and handed to the open-vocabulary keyword spotter. No training.
"""

from __future__ import annotations

import os
import tempfile

import numpy as np

from .paths import ModelPaths

SAMPLE_RATE = 16000
DEFAULT_PHRASE = "Machine Spirit"
# Tuned with scripts/tune_wake.py on synthesised speech (8 voices, 3 speeds): every
# "Machine Spirit" fires, and 30 minutes of ordinary speech gives no false wake. Safe
# range found: threshold 0.4-0.6 at boost 0.5; higher boosts let "a machine with spirit"
# through, thresholds of 0.7 and up start missing the real phrase.
DEFAULT_THRESHOLD = 0.5
DEFAULT_BOOST = 0.5


def phrase_tokens(paths: ModelPaths, phrase: str) -> list[str]:
    import sentencepiece as spm

    sp = spm.SentencePieceProcessor(model_file=str(paths.kws_bpe))
    pieces = sp.encode(phrase.upper(), out_type=str)
    known = {line.split()[0] for line in paths.kws_tokens.read_text(encoding="utf-8").splitlines() if line.strip()}
    unknown = [p for p in pieces if p not in known]
    if unknown:
        raise ValueError(f"wake phrase has pieces the model does not know: {unknown}")
    return pieces


class WakeSpotter:
    def __init__(self, paths: ModelPaths, phrase: str = DEFAULT_PHRASE,
                 threshold: float = DEFAULT_THRESHOLD, boost: float = DEFAULT_BOOST):
        import sherpa_onnx

        pieces = phrase_tokens(paths, phrase)
        label = phrase.upper().replace(" ", "_")
        line = f"{' '.join(pieces)} :{boost} #{threshold} @{label}\n"
        fd, self._kw_file = tempfile.mkstemp(prefix="ms-wake-", suffix=".txt")
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(line)
        self._spotter = sherpa_onnx.KeywordSpotter(
            tokens=str(paths.kws_tokens),
            encoder=str(paths.kws_encoder),
            decoder=str(paths.kws_decoder),
            joiner=str(paths.kws_joiner),
            keywords_file=self._kw_file,
            num_threads=1,
            sample_rate=SAMPLE_RATE,
            max_active_paths=4,
            keywords_score=boost,
            keywords_threshold=threshold,
            num_trailing_blanks=1,
            provider="cpu",
        )
        self._stream = self._spotter.create_stream()

    def reset(self):
        self._stream = self._spotter.create_stream()

    def feed(self, samples: np.ndarray) -> bool:
        """Feed 16 kHz mono float32 audio. True when the phrase was heard."""
        self._stream.accept_waveform(SAMPLE_RATE, np.asarray(samples, dtype=np.float32))
        hit = False
        while self._spotter.is_ready(self._stream):
            self._spotter.decode_stream(self._stream)
            if self._spotter.get_result(self._stream):
                hit = True
                self._spotter.reset_stream(self._stream)
        return hit

    def close(self):
        try:
            os.unlink(self._kw_file)
        except OSError:
            pass


def count_hits(spotter: WakeSpotter, audio16k: np.ndarray, block: int = 1600) -> int:
    """Run a whole recording through the spotter (used by tests and the tuning script)."""
    spotter.reset()
    hits = 0
    for i in range(0, len(audio16k), block):
        hits += spotter.feed(audio16k[i : i + block])
    hits += spotter.feed(np.zeros(SAMPLE_RATE, dtype=np.float32))
    return hits


class EndOfSpeech:
    """Silero VAD: tells when the speaker has started and then stopped talking."""

    def __init__(self, paths: ModelPaths, min_silence_s: float = 0.8):
        import sherpa_onnx

        cfg = sherpa_onnx.VadModelConfig()
        cfg.silero_vad.model = str(paths.vad_model)
        cfg.silero_vad.threshold = 0.5
        cfg.silero_vad.min_silence_duration = min_silence_s
        cfg.silero_vad.min_speech_duration = 0.25
        cfg.silero_vad.window_size = 512
        cfg.silero_vad.max_speech_duration = 30.0
        cfg.sample_rate = SAMPLE_RATE
        cfg.num_threads = 1
        self._vad = sherpa_onnx.VoiceActivityDetector(cfg, buffer_size_in_seconds=40)
        self._window = 512
        self._pending = np.zeros(0, dtype=np.float32)
        self.heard_speech = False
        self.finished = False

    def feed(self, samples: np.ndarray) -> None:
        self._pending = np.concatenate([self._pending, np.asarray(samples, dtype=np.float32)])
        while len(self._pending) >= self._window:
            self._vad.accept_waveform(self._pending[: self._window])
            self._pending = self._pending[self._window :]
            if self._vad.is_speech_detected():
                self.heard_speech = True
            while not self._vad.empty():
                self._vad.pop()
                self.heard_speech = True
                if not self._vad.is_speech_detected():
                    self.finished = True
