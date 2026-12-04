"""Runs the voice service as a child process, as the Rust core will, and reads its events."""

from __future__ import annotations

import json
import os
import queue
import subprocess
import sys
import threading
import time
from pathlib import Path

VOICE_DIR = Path(__file__).resolve().parents[1]


class ServiceProc:
    def __init__(self, env: dict[str, str] | None = None, args: list[str] | None = None,
                 python_args: list[str] | None = None):
        full_env = dict(os.environ)
        full_env.update({"MS_VOICE_AUDIO": "fake", "PYTHONUNBUFFERED": "1"})
        full_env.update(env or {})
        cmd = [sys.executable, *(python_args or ["-m", "machine_spirit_voice"]), *(args or [])]
        self.proc = subprocess.Popen(cmd, cwd=VOICE_DIR, env=full_env, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.events: queue.Queue[dict] = queue.Queue()
        self.all: list[dict] = []
        self.raw_stdout: list[bytes] = []
        self.stderr: list[str] = []
        self._readers = [threading.Thread(target=self._read_out, daemon=True),
                         threading.Thread(target=self._read_err, daemon=True)]
        for t in self._readers:
            t.start()

    def _read_out(self):
        for raw in self.proc.stdout:
            self.raw_stdout.append(raw)
            evt = json.loads(raw.decode("utf-8"))  # every stdout line must be JSON
            self.all.append(evt)
            self.events.put(evt)

    def _read_err(self):
        for raw in self.proc.stderr:
            self.stderr.append(raw.decode("utf-8", errors="replace"))

    def send(self, **cmd):
        self.proc.stdin.write((json.dumps(cmd) + "\n").encode("utf-8"))
        self.proc.stdin.flush()

    def send_raw(self, line: str):
        self.proc.stdin.write((line + "\n").encode("utf-8"))
        self.proc.stdin.flush()

    def next(self, timeout: float = 30.0, skip_levels: bool = True) -> dict:
        end = time.monotonic() + timeout
        while True:
            left = end - time.monotonic()
            if left <= 0:
                raise TimeoutError(f"no event within {timeout} s; stderr tail:\n{''.join(self.stderr[-15:])}")
            try:
                evt = self.events.get(timeout=left)
            except queue.Empty:
                continue
            if skip_levels and evt.get("evt") == "level":
                continue
            return evt

    def wait_for(self, evt: str, timeout: float = 30.0, **match) -> dict:
        end = time.monotonic() + timeout
        while True:
            e = self.next(max(0.01, end - time.monotonic()))
            if e.get("evt") == evt and all(e.get(k) == v for k, v in match.items()):
                return e

    def close(self, timeout: float = 15.0) -> int:
        if self.proc.poll() is None:
            try:
                self.send(cmd="shutdown")
            except OSError:
                pass
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        for t in self._readers:
            t.join(timeout=5)
        return self.proc.returncode

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
