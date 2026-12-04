"""Audio in and out. `RealAudio` uses sounddevice; `FakeAudio` stands in for tests.

Pick with MS_VOICE_AUDIO=fake. The fake microphone plays MS_VOICE_FAKE_MIC (a wav
file) and then silence; MS_VOICE_FAKE_NO_MIC=1 / MS_VOICE_FAKE_NO_OUTPUT=1 make the
devices fail to open; MS_VOICE_FAKE_SPEED sets how many times faster than real time
the fake devices run (default 8).
"""

from __future__ import annotations

import logging
import os
import threading
import time
from typing import Callable, Protocol

import numpy as np
from scipy import signal

log = logging.getLogger(__name__)

InputCallback = Callable[[np.ndarray], None]


class DeviceError(Exception):
    pass


class OutputStream(Protocol):
    def write(self, block: np.ndarray) -> None: ...
    def close(self) -> None: ...


class InputStream(Protocol):
    def close(self) -> None: ...


class AudioBackend(Protocol):
    def open_output(self, sr: int) -> OutputStream: ...
    def open_input(self, sr: int, block: int, callback: InputCallback) -> InputStream: ...


# ---------------------------------------------------------------- real devices


class _RealOutput:
    def __init__(self, sr: int):
        import sounddevice as sd

        self._resample: tuple[int, int] | None = None
        try:
            self._stream = sd.OutputStream(samplerate=sr, channels=1, dtype="float32")
            self._stream.start()
        except Exception as first:  # some devices refuse 24 kHz; use their own rate
            try:
                dev_sr = int(sd.query_devices(kind="output")["default_samplerate"])
                g = np.gcd(dev_sr, sr)
                self._resample = (dev_sr // g, sr // g)
                self._stream = sd.OutputStream(samplerate=dev_sr, channels=1, dtype="float32")
                self._stream.start()
            except Exception as e:
                raise DeviceError(f"cannot open speakers: {first}; {e}") from e

    def write(self, block: np.ndarray) -> None:
        data = np.asarray(block, dtype=np.float32)
        if self._resample:
            data = signal.resample_poly(data, *self._resample).astype(np.float32)
        self._stream.write(data.reshape(-1, 1))

    def close(self) -> None:
        try:
            self._stream.stop()  # waits for the buffered tail to play
            self._stream.close()
        except Exception:
            pass


class _RealInput:
    def __init__(self, sr: int, block: int, callback: InputCallback):
        import sounddevice as sd

        def cb_direct(indata, frames, t, status):
            callback(indata[:, 0].copy())

        try:
            self._stream = sd.InputStream(samplerate=sr, channels=1, dtype="float32",
                                          blocksize=block, callback=cb_direct)
            self._stream.start()
            return
        except Exception as first:
            first_err = first
        try:  # fall back to the device's own rate and resample each block
            dev_sr = int(sd.query_devices(kind="input")["default_samplerate"])
            g = np.gcd(dev_sr, sr)
            up, down = sr // g, dev_sr // g

            def cb_resample(indata, frames, t, status):
                callback(signal.resample_poly(indata[:, 0], up, down).astype(np.float32))

            self._stream = sd.InputStream(samplerate=dev_sr, channels=1, dtype="float32",
                                          blocksize=block * down // up, callback=cb_resample)
            self._stream.start()
        except Exception as e:
            raise DeviceError(f"cannot open microphone: {first_err}; {e}") from e

    def close(self) -> None:
        try:
            self._stream.stop()
            self._stream.close()
        except Exception:
            pass


class RealAudio:
    def open_output(self, sr: int) -> OutputStream:
        return _RealOutput(sr)

    def open_input(self, sr: int, block: int, callback: InputCallback) -> InputStream:
        return _RealInput(sr, block, callback)


# ---------------------------------------------------------------- fake devices


class _FakeOutput:
    def __init__(self, owner: "FakeAudio", sr: int):
        self._owner = owner
        self._sr = sr

    def write(self, block: np.ndarray) -> None:
        self._owner.played.append(np.asarray(block, dtype=np.float32).copy())
        if self._owner.speed > 0:
            time.sleep(len(block) / self._sr / self._owner.speed)

    def close(self) -> None:
        pass


class _FakeInput:
    def __init__(self, owner: "FakeAudio", sr: int, block: int, callback: InputCallback):
        self._stop = threading.Event()
        source = owner.mic_audio(sr)
        speed = owner.speed

        def run():
            pos = 0
            while not self._stop.is_set():
                if pos < len(source):
                    chunk = source[pos : pos + block]
                    if len(chunk) < block:
                        chunk = np.concatenate([chunk, np.zeros(block - len(chunk), dtype=np.float32)])
                else:
                    chunk = np.zeros(block, dtype=np.float32)
                pos += block
                callback(chunk)
                time.sleep(block / sr / speed if speed > 0 else 0.0005)

        owner.mic_opens += 1
        self._thread = threading.Thread(target=run, name="fake-mic", daemon=True)
        self._thread.start()

    def close(self) -> None:
        self._stop.set()
        self._thread.join(timeout=2)


class FakeAudio:
    def __init__(self, mic_file: str | None = None, speed: float = 8.0,
                 no_mic: bool = False, no_output: bool = False):
        self.mic_file = mic_file
        self.speed = speed
        self.no_mic = no_mic
        self.no_output = no_output
        self.played: list[np.ndarray] = []
        self.mic_opens = 0

    @classmethod
    def from_env(cls) -> "FakeAudio":
        return cls(
            mic_file=os.environ.get("MS_VOICE_FAKE_MIC") or None,
            speed=float(os.environ.get("MS_VOICE_FAKE_SPEED", "8")),
            no_mic=os.environ.get("MS_VOICE_FAKE_NO_MIC") == "1",
            no_output=os.environ.get("MS_VOICE_FAKE_NO_OUTPUT") == "1",
        )

    def mic_audio(self, sr: int) -> np.ndarray:
        if not self.mic_file:
            return np.zeros(0, dtype=np.float32)
        import soundfile as sf

        data, file_sr = sf.read(self.mic_file, dtype="float32", always_2d=True)
        data = data[:, 0]
        if file_sr != sr:
            g = np.gcd(file_sr, sr)
            data = signal.resample_poly(data, sr // g, file_sr // g).astype(np.float32)
        return data

    def open_output(self, sr: int) -> OutputStream:
        if self.no_output:
            raise DeviceError("fake: no output device")
        return _FakeOutput(self, sr)

    def open_input(self, sr: int, block: int, callback: InputCallback) -> InputStream:
        if self.no_mic:
            raise DeviceError("fake: no microphone")
        return _FakeInput(self, sr, block, callback)


def backend_from_env() -> AudioBackend:
    if os.environ.get("MS_VOICE_AUDIO", "").lower() == "fake":
        log.info("using the fake audio device")
        return FakeAudio.from_env()
    return RealAudio()
