"""Where the models live. Models load only from assets/voice-models/ (or MS_VOICE_MODELS)."""

from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]


def models_dir() -> Path:
    override = os.environ.get("MS_VOICE_MODELS")
    return Path(override) if override else REPO_ROOT / "assets" / "voice-models"


def samples_dir() -> Path:
    return REPO_ROOT / "assets" / "voice-samples"


def cache_dir() -> Path:
    return REPO_ROOT / "assets" / "cache"


@dataclass(frozen=True)
class ModelPaths:
    root: Path

    @property
    def kokoro_model(self) -> Path:
        return self.root / "kokoro" / "kokoro-v1.0.int8.onnx"

    @property
    def kokoro_voices(self) -> Path:
        return self.root / "kokoro" / "voices-v1.0.bin"

    @property
    def whisper_dir(self) -> Path:
        return self.root / "faster-whisper-small.en"

    @property
    def vad_model(self) -> Path:
        return self.root / "silero_vad.onnx"

    @property
    def kws_dir(self) -> Path:
        # tools/assets.ps1 fetch extracts the release archive into kws/, its top folder included.
        return self.root / "kws" / "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01"

    @property
    def kws_encoder(self) -> Path:
        return self.kws_dir / "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"

    @property
    def kws_decoder(self) -> Path:
        return self.kws_dir / "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"

    @property
    def kws_joiner(self) -> Path:
        return self.kws_dir / "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"

    @property
    def kws_tokens(self) -> Path:
        return self.kws_dir / "tokens.txt"

    @property
    def kws_bpe(self) -> Path:
        return self.kws_dir / "bpe.model"

    def groups(self) -> dict[str, list[Path]]:
        """Files each feature needs, so the service can say exactly what is missing."""
        return {
            "tts": [self.kokoro_model, self.kokoro_voices],
            "stt": [self.whisper_dir / n for n in ("model.bin", "config.json", "tokenizer.json", "vocabulary.txt")],
            "vad": [self.vad_model],
            "wake": [self.kws_encoder, self.kws_decoder, self.kws_joiner, self.kws_tokens, self.kws_bpe],
        }

    def missing(self) -> dict[str, list[str]]:
        out: dict[str, list[str]] = {}
        for group, files in self.groups().items():
            gone = [str(f) for f in files if not f.is_file()]
            if gone:
                out[group] = gone
        return out


def model_paths() -> ModelPaths:
    return ModelPaths(models_dir())
