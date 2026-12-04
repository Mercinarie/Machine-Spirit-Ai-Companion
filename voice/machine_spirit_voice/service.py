"""The voice service: JSON lines on stdin (commands) and stdout (events); logs on stderr.

See voice/README.md for the protocol as implemented. stdout carries protocol lines only:
at start-up the real stdout is set aside for them and file descriptor 1 is pointed at
stderr, so stray prints from native libraries cannot corrupt the stream.
"""

from __future__ import annotations

import json
import logging
import os
import queue
import sys
import threading
import time
from dataclasses import dataclass, field
from typing import IO, Any

import numpy as np

from . import PROTOCOL_VERSION
from .audio import AudioBackend, DeviceError, backend_from_env
from .paths import ModelPaths, model_paths

log = logging.getLogger("machine_spirit_voice")

MIC_SR = 16000
MIC_BLOCK = 1600  # 100 ms
MAX_TEXT = 1000
MANUAL_MAX_S = 60.0  # hotkey recording cap
SILENCE_MAX_S = 15.0  # wake-word / "silence" recording cap
NO_SPEECH_TIMEOUT_S = 6.0  # "silence" mode gives up if nobody starts talking
WAKE_RESUME_S = 0.4  # spotter stays deaf this long after the service stops speaking
LEVEL_RATE = 30  # level events a second while speaking
LEVEL_SCALE = 0.3  # rms that maps to level 1.0


class Emitter:
    """Writes one JSON object per line. Thread-safe."""

    def __init__(self, stream: IO[str]):
        self._stream = stream
        self._lock = threading.Lock()
        self.closed = False

    def __call__(self, evt: str, **fields: Any) -> None:
        line = json.dumps({"evt": evt, **fields}, ensure_ascii=True, separators=(",", ":"))
        with self._lock:
            if self.closed:
                return
            try:
                self._stream.write(line + "\n")
                self._stream.flush()
            except (OSError, ValueError):
                self.closed = True


@dataclass
class SpeakJob:
    id: str
    text: str
    voice: str
    generation: int


@dataclass
class Recording:
    mode: str  # "manual" | "silence"
    started: float
    frames: list[np.ndarray] = field(default_factory=list)
    eos: Any = None  # EndOfSpeech in silence mode


class VoiceService:
    def __init__(self, emit: Emitter, audio: AudioBackend, paths: ModelPaths | None = None,
                 voice: str | None = None, wake_phrase: str | None = None):
        from .tts import DEFAULT_VOICE, PRESETS

        self.emit = emit
        self.audio = audio
        self.paths = paths or model_paths()
        self.voice = voice if voice in PRESETS else DEFAULT_VOICE
        self.wake_phrase = wake_phrase
        self.missing = self.paths.missing()

        self._speech = None
        self._stt = None
        self._spotter = None

        self._speak_q: queue.Queue[SpeakJob | None] = queue.Queue()
        self._generation = 0
        self._gen_lock = threading.Lock()
        self.speaking = False
        self._speak_ended = 0.0

        self._state_lock = threading.RLock()
        self._mic = None
        self._mic_q: queue.Queue[np.ndarray] = queue.Queue(maxsize=600)
        self.wake_on = False
        self._recording: Recording | None = None
        self._spotter_dirty = False

        self._stt_q: queue.Queue[np.ndarray | None] = queue.Queue()
        self._stop = threading.Event()
        self._threads: list[threading.Thread] = []

    # ------------------------------------------------------------ lifecycle

    def start(self) -> None:
        if "tts" not in self.missing:
            try:
                from .tts import Speech

                self._speech = Speech(self.paths)
            except Exception as e:  # pragma: no cover - only on a broken install
                log.exception("text-to-speech failed to load")
                self.emit("error", code="tts_failed", detail=str(e))
        if "stt" not in self.missing:
            from .stt import Transcriber

            self._stt = Transcriber(self.paths)
        for target, name in ((self._speaker_loop, "speaker"), (self._capture_loop, "capture"),
                             (self._stt_loop, "stt")):
            t = threading.Thread(target=target, name=name, daemon=True)
            t.start()
            self._threads.append(t)
        from .tts import PRESETS

        self.emit("ready", version=PROTOCOL_VERSION, pid=os.getpid(), voice=self.voice,
                  voices=list(PRESETS), missing=sorted(self.missing))
        for group, files in sorted(self.missing.items()):
            self.emit("error", code="model_missing", detail=f"{group}: {', '.join(files)}")

    def shutdown(self) -> None:
        self._stop.set()
        self._cancel_speech()
        self._speak_q.put(None)
        self._stt_q.put(None)
        with self._state_lock:
            self.wake_on = False
            self._recording = None
            self._close_mic()
        if self._stt:
            self._stt.close()

    def run(self, stdin: IO[bytes]) -> int:
        self.start()
        try:
            for raw in stdin:
                line = raw.decode("utf-8", errors="replace").strip()
                if not line:
                    continue
                if self.handle_line(line) == "shutdown":
                    break
        finally:
            self.shutdown()
            # let a reply to "transcribe" that is already running finish, briefly
            for t in self._threads:
                t.join(timeout=1.0)
        return 0

    # ------------------------------------------------------------ commands

    def handle_line(self, line: str) -> str | None:
        try:
            msg = json.loads(line)
            if not isinstance(msg, dict):
                raise ValueError("not an object")
        except ValueError as e:
            self.emit("error", code="bad_command", detail=f"not a JSON object: {e}")
            return None
        cmd = msg.get("cmd")
        if cmd == "speak":
            self.cmd_speak(msg)
        elif cmd == "stop":
            self._cancel_speech()
        elif cmd == "listen_start":
            end = msg.get("end", "manual")
            if end not in ("manual", "silence"):
                self.emit("error", code="bad_command", detail="listen_start end must be manual or silence")
                return None
            self.cmd_listen_start(end)
        elif cmd == "listen_stop":
            self._finish_recording("stopped")
        elif cmd == "wake":
            self.cmd_wake(bool(msg.get("on")))
        elif cmd == "shutdown":
            return "shutdown"
        else:
            self.emit("error", code="unknown_command", detail=str(cmd))
        return None

    def cmd_speak(self, msg: dict) -> None:
        sid, text = msg.get("id"), msg.get("text")
        if not isinstance(sid, str) or not isinstance(text, str):
            self.emit("error", code="bad_command", detail="speak needs string id and text")
            return
        text = " ".join(text.split())[:MAX_TEXT]
        voice = msg.get("voice") if isinstance(msg.get("voice"), str) else self.voice
        if self._speech is None:
            self.emit("error", code="model_missing", detail="text-to-speech model not loaded", id=sid)
            self.emit("speak_end", id=sid)
            return
        with self._gen_lock:
            gen = self._generation
        self._speak_q.put(SpeakJob(sid, text, voice, gen))

    def _cancel_speech(self) -> None:
        """Stop the current line and drop queued ones. Each still gets its speak_end."""
        with self._gen_lock:
            self._generation += 1

    # ------------------------------------------------------------ speaking

    def _speaker_loop(self) -> None:
        while True:
            job = self._speak_q.get()
            if job is None:
                return
            if job.generation != self._generation or self._stop.is_set():
                self.emit("speak_end", id=job.id)
                continue
            self._speak(job)

    def _speak(self, job: SpeakJob) -> None:
        from .tts import SAMPLE_RATE

        cancelled = lambda: job.generation != self._generation or self._stop.is_set()  # noqa: E731
        out = None
        started = False
        chunk = SAMPLE_RATE // LEVEL_RATE
        try:
            for audio in self._speech.stream(job.text, job.voice):
                if cancelled():
                    break
                if out is None:
                    try:
                        out = self.audio.open_output(SAMPLE_RATE)
                    except DeviceError as e:
                        self.emit("error", code="no_output", detail=str(e), id=job.id)
                        break
                if not started:
                    self.speaking = True
                    started = True
                    self.emit("speak_start", id=job.id)
                for i in range(0, len(audio), chunk):
                    if cancelled():
                        break
                    block = audio[i : i + chunk]
                    out.write(block)
                    rms = float(np.sqrt(np.mean(block.astype(np.float64) ** 2))) if len(block) else 0.0
                    self.emit("level", rms=round(min(1.0, rms / LEVEL_SCALE), 3))
        except Exception as e:
            log.exception("speaking failed")
            self.emit("error", code="tts_failed", detail=str(e), id=job.id)
        finally:
            if out is not None:
                out.close()
            if started:
                self.emit("level", rms=0.0)
            self.speaking = False
            self._speak_ended = time.monotonic()
            with self._state_lock:
                self._spotter_dirty = True
            self.emit("speak_end", id=job.id)

    # ------------------------------------------------------------ microphone

    def _on_mic(self, block: np.ndarray) -> None:
        try:
            self._mic_q.put_nowait(block)
        except queue.Full:
            pass  # the capture loop is behind; dropping beats blocking the audio thread

    def _open_mic(self) -> bool:
        if self._mic is not None:
            return True
        try:
            self._mic = self.audio.open_input(MIC_SR, MIC_BLOCK, self._on_mic)
            log.info("microphone open")
            return True
        except DeviceError as e:
            self.emit("error", code="no_mic", detail=str(e))
            return False

    def _close_mic(self) -> None:
        if self._mic is not None:
            self._mic.close()
            self._mic = None
            log.info("microphone closed")
            while not self._mic_q.empty():
                try:
                    self._mic_q.get_nowait()
                except queue.Empty:
                    break

    def _close_mic_if_unused(self) -> None:
        if not self.wake_on and self._recording is None:
            self._close_mic()

    # ------------------------------------------------------------ listening

    def cmd_listen_start(self, end: str) -> None:
        with self._state_lock:
            if self._recording is not None:
                log.info("listen_start while already listening: ignored")
                return
            if self._stt is None:
                self.emit("error", code="model_missing", detail="speech-to-text model not available")
                return
            eos = None
            if end == "silence":
                if "vad" in self.missing:
                    self.emit("error", code="model_missing", detail="voice activity model not available")
                    return
                from .wake import EndOfSpeech

                eos = EndOfSpeech(self.paths)
            self._stt.preload()
            if not self._open_mic():
                return
            self._recording = Recording(mode=end, started=time.monotonic(), eos=eos)
        self.emit("listening", on=True)

    def _finish_recording(self, why: str) -> None:
        with self._state_lock:
            rec = self._recording
            if rec is None:
                return
            self._recording = None
            self._spotter_dirty = True
            self._close_mic_if_unused()
        log.info("listening ended (%s) after %.1f s", why, time.monotonic() - rec.started)
        self.emit("listening", on=False)
        audio = np.concatenate(rec.frames) if rec.frames else np.zeros(0, dtype=np.float32)
        if rec.mode == "silence" and rec.eos is not None and not rec.eos.heard_speech:
            audio = np.zeros(0, dtype=np.float32)
        self._stt_q.put(audio)

    def _stt_loop(self) -> None:
        while True:
            audio = self._stt_q.get()
            if audio is None:
                return
            try:
                text = self._stt.transcribe(audio) if len(audio) else ""
            except Exception as e:
                log.exception("transcription failed")
                self.emit("error", code="stt_failed", detail=str(e))
                text = ""
            self.emit("heard", text=text, final=True)

    # ------------------------------------------------------------ wake word

    def cmd_wake(self, on: bool) -> None:
        with self._state_lock:
            if on == self.wake_on:
                return
            if on:
                if "wake" in self.missing:
                    self.emit("error", code="model_missing", detail="wake word model not available")
                    return
                if self._spotter is None:
                    try:
                        from .wake import DEFAULT_PHRASE, WakeSpotter

                        self._spotter = WakeSpotter(self.paths, self.wake_phrase or DEFAULT_PHRASE)
                    except Exception as e:
                        log.exception("wake word failed to load")
                        self.emit("error", code="wake_failed", detail=str(e))
                        return
                if not self._open_mic():
                    return
                self._spotter.reset()
                self.wake_on = True
                log.info("wake word on")
            else:
                self.wake_on = False
                self._close_mic_if_unused()
                log.info("wake word off")

    def _capture_loop(self) -> None:
        while not self._stop.is_set():
            try:
                block = self._mic_q.get(timeout=0.1)
            except queue.Empty:
                block = None
            finish = None
            woke = False
            with self._state_lock:
                rec = self._recording
                if rec is not None:
                    if block is not None:
                        rec.frames.append(block)
                        if rec.eos is not None:
                            rec.eos.feed(block)
                    age = time.monotonic() - rec.started
                    if rec.mode == "manual" and age > MANUAL_MAX_S:
                        finish = "time limit"
                    elif rec.mode == "silence":
                        if rec.eos.finished:
                            finish = "silence"
                        elif age > SILENCE_MAX_S:
                            finish = "time limit"
                        elif age > NO_SPEECH_TIMEOUT_S and not rec.eos.heard_speech:
                            finish = "nobody spoke"
                elif self.wake_on and block is not None and self._spotter is not None:
                    deaf = self.speaking or time.monotonic() - self._speak_ended < WAKE_RESUME_S
                    if deaf:
                        self._spotter_dirty = True
                    else:
                        if self._spotter_dirty:
                            self._spotter.reset()
                            self._spotter_dirty = False
                        woke = self._spotter.feed(block)
            if finish:
                self._finish_recording(finish)
            if woke:
                log.info("wake word heard")
                self.emit("wake")
                self.cmd_listen_start("silence")


def _protocol_stdout() -> IO[str]:
    """Set the real stdout aside for protocol lines; send fd 1 (stray prints) to stderr."""
    sys.stdout.flush()
    proto_fd = os.dup(1)
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    return os.fdopen(proto_fd, "w", encoding="utf-8", newline="\n", buffering=1)


def main(argv: list[str] | None = None) -> int:
    import argparse

    from .tts import DEFAULT_VOICE, PRESETS

    ap = argparse.ArgumentParser(prog="machine_spirit_voice", description=__doc__)
    ap.add_argument("--voice", default=DEFAULT_VOICE, choices=sorted(PRESETS))
    ap.add_argument("--wake-phrase", default=None, help='default "Machine Spirit"')
    ap.add_argument("--log-level", default="INFO")
    args = ap.parse_args(argv)

    logging.basicConfig(stream=sys.stderr, level=args.log_level.upper(),
                        format="%(asctime)s %(levelname)s %(name)s: %(message)s")
    emit = Emitter(_protocol_stdout())
    service = VoiceService(emit, backend_from_env(), voice=args.voice, wake_phrase=args.wake_phrase)
    code = service.run(sys.stdin.buffer)
    logging.shutdown()
    return code
