"""Round trip with no microphone: synthesise a sentence, transcribe it, the words match."""

import time

import pytest

import speechgen as g
from test_protocol import overlap

SENTENCES = [
    "Please open the build report and check the failed tests.",
    "Tell the voice lane to start again after lunch.",
    "What is the status of the gaming detector?",
]


@pytest.mark.parametrize("voice", ["am_michael", "bf_emma", "af_heart"])
@pytest.mark.parametrize("text", SENTENCES)
def test_synthesised_sentence_is_transcribed(transcriber, voice, text):
    heard = transcriber.transcribe(g.pad(g.say16k(text, voice), 0.5, 0.5))
    assert overlap(text, heard) >= 0.9, heard


def test_silence_transcribes_to_nothing(transcriber):
    import numpy as np

    assert transcriber.transcribe(np.zeros(16000 * 3, np.float32)) == ""


def test_model_unloads_after_idle(paths):
    from machine_spirit_voice.stt import Transcriber

    t = Transcriber(paths, idle_unload_s=1.0)
    t.transcribe(g.pad(g.say16k("Short test.", "am_michael")))
    assert t.loaded
    deadline = time.monotonic() + 15
    while t.loaded and time.monotonic() < deadline:
        time.sleep(0.2)
    assert not t.loaded
