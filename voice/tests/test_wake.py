"""Wake word on files: synthesised "Machine Spirit" in several voices fires; near-misses
and 30 minutes of synthesised ordinary speech do not."""

import numpy as np
import pytest

import speechgen as g
from machine_spirit_voice.wake import count_hits, phrase_tokens

SPEEDS = (0.9, 1.0, 1.15)


def test_phrase_is_given_as_text(paths):
    assert phrase_tokens(paths, "Machine Spirit") == ["▁MA", "CH", "IN", "E", "▁SP", "IR", "IT"]


@pytest.mark.parametrize("voice", g.SPEAKERS)
@pytest.mark.parametrize("speed", SPEEDS)
def test_phrase_fires_in_every_voice(spotter, voice, speed):
    audio = g.pad(g.say16k("Machine Spirit.", voice, speed))
    assert count_hits(spotter, audio) >= 1


@pytest.mark.parametrize("voice", g.SPEAKERS)
def test_phrase_fires_at_the_start_of_a_sentence(spotter, voice):
    audio = g.pad(g.say16k("Machine Spirit, what is the status of the build?", voice))
    assert count_hits(spotter, audio) == 1


@pytest.mark.parametrize("voice", g.SPEAKERS)
@pytest.mark.parametrize("text", ["Machine learning.", "The spirit of the machine.",
                                  "I read about machine learning today.", "Washing machine.",
                                  "Team spirit matters."])
def test_near_misses_do_not_fire(spotter, voice, text):
    assert count_hits(spotter, g.pad(g.say16k(text, voice))) == 0


def test_harder_near_misses_rarely_fire(spotter):
    # Phrases that contain both words in order. Not in the plan's list; measured so a
    # tuning change that makes them worse is noticed. At the defaults: 1 of 24.
    texts = ["A machine with spirit.", "The machine is spirited.", "Machinery spirits."]
    hits = sum(count_hits(spotter, g.pad(g.say16k(t, v))) > 0 for t in texts for v in g.SPEAKERS)
    assert hits <= 2


@pytest.mark.slow
def test_thirty_minutes_of_ordinary_speech_never_fires(spotter):
    pieces = g.ordinary_speech(30)
    audio = np.concatenate(pieces)
    assert len(audio) >= 30 * 60 * 16000
    assert count_hits(spotter, audio) == 0
