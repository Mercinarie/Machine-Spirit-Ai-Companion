"""Synthesised test speech, cached under assets/cache/voice-tests/ (git-ignored)."""

from __future__ import annotations

import hashlib
import random
from functools import lru_cache
from pathlib import Path

import numpy as np
from scipy import signal

from machine_spirit_voice.paths import cache_dir, model_paths

CACHE = cache_dir() / "voice-tests"

# Kokoro voices used as stand-ins for different speakers.
SPEAKERS = ("am_michael", "af_heart", "bm_george", "am_adam", "bf_emma", "af_bella", "am_puck", "bm_lewis")


@lru_cache(maxsize=1)
def speech():
    from machine_spirit_voice.tts import Speech

    return Speech(model_paths())


def to16k(audio24k: np.ndarray) -> np.ndarray:
    return signal.resample_poly(audio24k, 2, 3).astype(np.float32)


def say16k(text: str, voice: str, speed: float = 1.0) -> np.ndarray:
    """Plain Kokoro speech (no vox filter) at 16 kHz, cached on disk."""
    key = hashlib.sha256(f"v1|{voice}|{speed}|{text}".encode()).hexdigest()[:24]
    path = CACHE / f"{key}.npy"
    if path.is_file():
        return np.load(path)
    audio = to16k(speech().raw(text, voice, speed))
    CACHE.mkdir(parents=True, exist_ok=True)
    np.save(path, audio)
    return audio


def pad(audio: np.ndarray, before_s: float = 1.0, after_s: float = 1.0, sr: int = 16000) -> np.ndarray:
    return np.concatenate([np.zeros(int(sr * before_s), np.float32), audio, np.zeros(int(sr * after_s), np.float32)])


def write_wav(path: Path, audio16k: np.ndarray) -> Path:
    import soundfile as sf

    sf.write(path, audio16k, 16000, subtype="PCM_16")
    return path


# ------------------------------------------------------------- ordinary speech

_SUBJECTS = ["the build", "my sister", "the new laptop", "our team", "the weather report", "this recipe",
             "the train to town", "the meeting", "a friend of mine", "the coffee machine", "the garden",
             "the football match", "that old film", "the city council", "the printer", "the spirit of the game",
             "the washing machine", "the dog next door", "the school play", "the report"]
_VERBS = ["finished early", "needs more time", "was cancelled again", "looks much better now", "is running late",
          "should be ready by Friday", "broke down this morning", "went really well", "needs another review",
          "made everyone laugh", "was louder than expected", "started without us", "costs too much",
          "deserves a second look", "kept us waiting", "moved to Thursday"]
_TAILS = ["", "so we will try again tomorrow", "because of the rain", "and nobody minded", "which surprised me",
          "according to the email", "after lunch", "if the numbers are right", "before the holidays",
          "but the machine learning team disagreed", "in a spirited way", "with the usual paperwork",
          "and the music was great", "despite the traffic"]
_QUESTIONS = ["Can you send me the file before five?", "Did anyone check the logs last night?",
              "What time does the shop close on Sunday?", "Shall we order pizza or curry tonight?",
              "Have you seen my blue jacket anywhere?", "Is the heating on upstairs?",
              "Could you turn the music down a little?", "Who is picking the kids up today?",
              "Where did you park the car?", "How long will the update take?"]


def ordinary_sentences(n: int, seed: int = 7) -> list[str]:
    rng = random.Random(seed)
    out = []
    for i in range(n):
        if i % 5 == 4:
            out.append(rng.choice(_QUESTIONS))
        else:
            tail = rng.choice(_TAILS)
            s = f"{rng.choice(_SUBJECTS).capitalize()} {rng.choice(_VERBS)}{' ' + tail if tail else ''}."
            out.append(s)
    return out


def ordinary_speech(minutes: float, seed: int = 7) -> list[np.ndarray]:
    """About `minutes` of everyday speech by several voices, as a list of ~15 s pieces."""
    target = minutes * 60 * 16000
    rng = random.Random(seed)
    sentences = ordinary_sentences(4000, seed)
    pieces, total, i = [], 0, 0
    while total < target:
        text = " ".join(sentences[i : i + 4])
        i += 4
        voice = SPEAKERS[(i // 4) % len(SPEAKERS)]
        speed = rng.choice([0.9, 1.0, 1.1])
        a = say16k(text, voice, speed)
        pieces.append(a)
        total += len(a)
    return pieces
