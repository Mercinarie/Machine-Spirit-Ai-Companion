"""Text to speech: Kokoro (ONNX, CPU), then the vox filter, one sentence at a time."""

from __future__ import annotations

import re
import threading
import zlib
from dataclasses import dataclass, field
from typing import Iterator

import numpy as np

from .paths import ModelPaths
from .vox import VoxParams, pitch_shift_by_resampling, vox

SAMPLE_RATE = 24000


@dataclass(frozen=True)
class VoicePreset:
    name: str
    description: str
    kokoro_voices: tuple[str, ...]  # one voice, or several averaged into a blend
    pitch: float = 1.0  # below 1 lowers the pitch
    speed: float = 1.0
    vox: VoxParams = field(default_factory=VoxParams)
    lang: str = "en-us"  # Kokoro/espeak pronunciation ("en-gb" for British)
    inhale: float = 0.0  # loudness of a soft breath in before each line; 0 = none


# The sample voices for the owner to choose from by ear (settings: voice name). The owner
# picked "magos-deep-3" as the default on 2026-12-04; the others stay selectable. The magos-deep ones (second round, asked for
# after the owner heard the first three): deeper, gravelly, slow, British, a little breathy,
# muffled as if through a rebreather mask, with the crackle kept light.
_REBREATHER = dict(ring_hz=38.0, ring_mix=0.05, crackle_per_s=2.0, crackle_level=0.03, hiss_level=0.003)
PRESETS: dict[str, VoicePreset] = {
    p.name: p
    for p in (
        VoicePreset(
            name="cogitator",
            description="Deep American male (Kokoro am_onyx), lowered a little, steady vox hum.",
            kokoro_voices=("am_onyx",),
            pitch=0.92,
            speed=0.98,
            vox=VoxParams(drive=2.0, ring_hz=55.0, ring_mix=0.2, comb_ms=3.5, comb_feedback=0.4,
                          echo_ms=80.0, echo_gain=0.22, crackle_per_s=6.0, crackle_level=0.07),
        ),
        VoicePreset(
            name="magos",
            description="Measured British male (Kokoro bm_george), light metal, longer hall echo.",
            kokoro_voices=("bm_george",),
            pitch=0.95,
            speed=0.95,
            vox=VoxParams(drive=1.6, ring_hz=40.0, ring_mix=0.12, comb_ms=5.0, comb_feedback=0.35,
                          echo_ms=110.0, echo_gain=0.26, crackle_per_s=4.0, crackle_level=0.05),
        ),
        VoicePreset(
            name="servitor",
            description="Low blended male (am_onyx + bm_lewis), strong buzz and crackle, the most machine.",
            kokoro_voices=("am_onyx", "bm_lewis"),
            pitch=0.86,
            speed=1.0,
            vox=VoxParams(drive=3.0, ring_hz=32.0, ring_mix=0.35, comb_ms=2.5, comb_feedback=0.55,
                          echo_ms=65.0, echo_gain=0.2, crackle_per_s=10.0, crackle_level=0.1),
        ),
        VoicePreset(
            name="magos-deep-1",
            description="Deep British (Kokoro bm_lewis), lowered, slow; light gravel and breath, a mild mask.",
            kokoro_voices=("bm_lewis",),
            pitch=0.84,
            speed=0.87,
            lang="en-gb",
            inhale=0.10,
            vox=VoxParams(drive=1.7, comb_ms=1.6, comb_feedback=0.25, echo_ms=55.0, echo_gain=0.1,
                          rasp=0.28, breathiness=0.05, mask_res_hz=650.0, mask_res_db=5.0,
                          mask_lowpass_hz=2700.0, **_REBREATHER),
        ),
        VoicePreset(
            name="magos-deep-2",
            description="British blend (bm_lewis x2 + bm_george), lower still, measured; a closer, boxier mask.",
            kokoro_voices=("bm_lewis", "bm_lewis", "bm_george"),
            pitch=0.80,
            speed=0.85,
            lang="en-gb",
            inhale=0.12,
            vox=VoxParams(drive=1.8, comb_ms=1.2, comb_feedback=0.3, echo_ms=45.0, echo_gain=0.08,
                          rasp=0.32, breathiness=0.06, mask_res_hz=560.0, mask_res_db=7.0,
                          mask_lowpass_hz=2300.0, **_REBREATHER),
        ),
        VoicePreset(
            name="magos-deep-3",
            description="Darkest blend (bm_lewis + am_onyx), British speech, the most gravel and rasp, mild mask.",
            kokoro_voices=("bm_lewis", "am_onyx"),
            pitch=0.86,
            speed=0.84,
            lang="en-gb",
            inhale=0.10,
            vox=VoxParams(drive=2.2, comb_ms=1.6, comb_feedback=0.25, echo_ms=55.0, echo_gain=0.1,
                          rasp=0.48, breathiness=0.05, mask_res_hz=620.0, mask_res_db=5.0,
                          mask_lowpass_hz=2600.0, **_REBREATHER),
        ),
        VoicePreset(
            name="magos-deep-4",
            description="British blend (bm_lewis x2 + bm_fable), slowest and breathiest, the most muffled mask.",
            kokoro_voices=("bm_lewis", "bm_lewis", "bm_fable"),
            pitch=0.82,
            speed=0.82,
            lang="en-gb",
            inhale=0.16,
            vox=VoxParams(drive=1.6, comb_ms=1.0, comb_feedback=0.35, echo_ms=40.0, echo_gain=0.08,
                          rasp=0.25, breathiness=0.10, mask_res_hz=500.0, mask_res_db=8.0,
                          mask_lowpass_hz=1950.0, **_REBREATHER),
        ),
    )
}
DEFAULT_VOICE = "magos-deep-3"  # picked by ear

_SENTENCE_END = re.compile(r"(?<=[.!?;])\s+")


def split_sentences(text: str) -> list[str]:
    parts = [p.strip() for p in _SENTENCE_END.split(text.strip())]
    return [p for p in parts if p]


def inhale(sr: int, seed: int, level: float, seconds: float = 0.42, gap: float = 0.12) -> np.ndarray:
    """A soft breath in (shaped noise), then a short gap; goes in front of a line."""
    from scipy import signal

    rng = np.random.default_rng([seed & 0xFFFFFFFF, 2])
    n = int(sr * seconds)
    sos = signal.butter(2, [450.0, 2600.0], btype="bandpass", fs=sr, output="sos")
    noise = signal.sosfilt(sos, rng.standard_normal(n))
    noise /= np.max(np.abs(noise)) + 1e-12
    t = np.linspace(0.0, 1.0, n)
    env = np.sin(np.pi * np.minimum(t / 0.75, 1.0) / 2) ** 2 * np.clip((1.0 - t) / 0.25, 0.0, 1.0)
    return np.concatenate([level * env * noise, np.zeros(int(sr * gap))]).astype(np.float32)


# Breath loudness (RMS) for each unit of VoicePreset.inhale, matched by measurement
# to the breath's level when it was filtered together with the first sentence.
BREATH_RMS_PER_INHALE = 0.15


class _Background:
    """Runs one function in a thread; result() waits for it and re-raises its error."""

    def __init__(self, fn):
        self._out = None
        self._err: BaseException | None = None
        self._thread = threading.Thread(target=self._run, args=(fn,), name="tts-first", daemon=True)
        self._thread.start()

    def _run(self, fn):
        try:
            self._out = fn()
        except BaseException as e:  # noqa: BLE001 - handed to the caller
            self._err = e

    def result(self):
        self._thread.join()
        if self._err is not None:
            raise self._err
        return self._out


def seed_for(text: str) -> int:
    """The same line always gets the same crackle."""
    return zlib.crc32(text.encode("utf-8"))


class Speech:
    """Holds the Kokoro model. Thread-safe: one synthesis at a time."""

    def __init__(self, paths: ModelPaths, warm_up: bool = True):
        import onnxruntime as ort
        from kokoro_onnx import Kokoro

        # Without the memory arena the process stays near 190 MB after speaking instead of
        # about 400 MB, for a few tens of milliseconds per sentence (measured on the test PC).
        opts = ort.SessionOptions()
        opts.enable_cpu_mem_arena = False
        session = ort.InferenceSession(str(paths.kokoro_model), opts, providers=["CPUExecutionProvider"])
        self._kokoro = Kokoro.from_session(session, str(paths.kokoro_voices))
        self._lock = threading.Lock()
        self._styles: dict[str, object] = {}
        if warm_up:  # the first inference is slow; pay for it before the first real line
            # with the default voice, so its language data and blended style are ready too
            default = PRESETS[DEFAULT_VOICE]
            self._kokoro.create("Ready.", voice=self._style(default), lang=default.lang)

    def voices(self) -> list[str]:
        return list(PRESETS)

    def _style(self, preset: VoicePreset):
        if preset.name not in self._styles:
            if len(preset.kokoro_voices) == 1:
                self._styles[preset.name] = preset.kokoro_voices[0]
            else:
                styles = [self._kokoro.get_voice_style(v) for v in preset.kokoro_voices]
                self._styles[preset.name] = np.mean(styles, axis=0).astype(np.float32)
        return self._styles[preset.name]

    def raw(self, text: str, kokoro_voice: str, speed: float = 1.0) -> np.ndarray:
        """Plain Kokoro speech, no filter (used by tests to make test speech)."""
        with self._lock:
            audio, sr = self._kokoro.create(text, voice=kokoro_voice, speed=speed, lang="en-us")
        assert sr == SAMPLE_RATE
        return np.asarray(audio, dtype=np.float32)

    def sentence(self, text: str, preset: VoicePreset, seed: int) -> np.ndarray:
        speed = max(0.5, min(2.0, preset.speed / preset.pitch))
        with self._lock:
            audio, sr = self._kokoro.create(text, voice=self._style(preset), speed=speed, lang=preset.lang)
        assert sr == SAMPLE_RATE
        audio = pitch_shift_by_resampling(np.asarray(audio, dtype=np.float32), preset.pitch)
        return vox(audio, SAMPLE_RATE, seed=seed, params=preset.vox)

    def breath(self, preset: VoicePreset, seed: int) -> np.ndarray:
        """The soft breath in before a line, through the same filter, at its own level."""
        b = vox(inhale(SAMPLE_RATE, seed, 1.0, gap=0.0), SAMPLE_RATE, seed=seed, params=preset.vox)
        rms = float(np.sqrt(np.mean(b.astype(np.float64) ** 2)))
        if rms > 0:
            b = b * (preset.inhale * BREATH_RMS_PER_INHALE / rms)
        return np.concatenate([b, np.zeros(int(SAMPLE_RATE * 0.08), dtype=np.float32)]).astype(np.float32)

    def stream(self, text: str, voice: str) -> Iterator[np.ndarray]:
        """Yield filtered audio a sentence at a time, so playback starts after the first one.

        A voice with a breath yields the breath at once and makes the first sentence while
        the breath plays, so the first sound comes quickly and the words no later than
        without the breath.
        """
        preset = PRESETS.get(voice, PRESETS[DEFAULT_VOICE])
        base = seed_for(text)
        parts = split_sentences(text)
        pause = np.zeros(int(SAMPLE_RATE * 0.12), dtype=np.float32)
        first = None
        if parts and preset.inhale > 0:
            first = _Background(lambda: self.sentence(parts[0], preset, seed=base))
            yield self.breath(preset, base)
        for i, part in enumerate(parts):
            if i:
                yield pause
            yield first.result() if (i == 0 and first is not None) else self.sentence(part, preset, seed=base + i)

    def render(self, text: str, voice: str) -> np.ndarray:
        chunks = list(self.stream(text, voice))
        return np.concatenate(chunks) if chunks else np.zeros(0, dtype=np.float32)
