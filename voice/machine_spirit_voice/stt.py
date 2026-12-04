"""Speech to text: faster-whisper small.en, int8, CPU.

Loaded when listening starts and dropped after IDLE_UNLOAD_S without use, so the
model's memory is only held around a conversation.
"""

from __future__ import annotations

import gc
import logging
import threading
import time

import numpy as np

from .paths import ModelPaths

SAMPLE_RATE = 16000
IDLE_UNLOAD_S = 60.0

log = logging.getLogger(__name__)


class Transcriber:
    def __init__(self, paths: ModelPaths, idle_unload_s: float = IDLE_UNLOAD_S):
        self._dir = paths.whisper_dir
        self._idle = idle_unload_s
        self._model = None
        self._lock = threading.Lock()
        self._last_used = 0.0
        self._busy = 0
        self._janitor: threading.Thread | None = None
        self._closed = threading.Event()

    @property
    def loaded(self) -> bool:
        return self._model is not None

    def preload(self) -> None:
        """Start loading in the background (called when listening starts)."""
        threading.Thread(target=self._ensure, name="stt-load", daemon=True).start()

    def _ensure(self):
        with self._lock:
            if self._model is None:
                from faster_whisper import WhisperModel

                t0 = time.monotonic()
                self._model = WhisperModel(str(self._dir), device="cpu", compute_type="int8",
                                           cpu_threads=4, local_files_only=True)
                log.info("speech-to-text model loaded in %.2f s", time.monotonic() - t0)
                self._start_janitor()
            self._last_used = time.monotonic()
            return self._model

    def _start_janitor(self):
        if self._janitor and self._janitor.is_alive():
            return
        self._janitor = threading.Thread(target=self._janitor_loop, name="stt-janitor", daemon=True)
        self._janitor.start()

    def _janitor_loop(self):
        while not self._closed.wait(min(5.0, self._idle / 2)):
            with self._lock:
                if self._model is None:
                    return
                if self._busy == 0 and time.monotonic() - self._last_used > self._idle:
                    self._model = None
                    gc.collect()
                    log.info("speech-to-text model unloaded after %.0f s unused", self._idle)
                    return

    def transcribe(self, audio16k: np.ndarray) -> str:
        audio = np.asarray(audio16k, dtype=np.float32).reshape(-1)
        if audio.size < SAMPLE_RATE // 4:
            return ""
        model = self._ensure()
        with self._lock:
            self._busy += 1
        try:
            segments, _info = model.transcribe(
                audio,
                language="en",
                beam_size=5,
                condition_on_previous_text=False,
                vad_filter=True,
                vad_parameters={"min_silence_duration_ms": 500},
            )
            text = " ".join(s.text.strip() for s in segments).strip()
        finally:
            with self._lock:
                self._busy -= 1
                self._last_used = time.monotonic()
        return " ".join(text.split())

    def close(self):
        self._closed.set()
        with self._lock:
            self._model = None
