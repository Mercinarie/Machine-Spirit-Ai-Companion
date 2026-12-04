import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import machine_spirit_voice  # noqa: E402,F401  (sets the offline environment first)
from machine_spirit_voice.paths import model_paths  # noqa: E402


def _need(group: str):
    missing = model_paths().missing()
    if group in missing:
        pytest.skip(f"{group} model files missing: {missing[group]} (see voice/models.manifest.json)")


@pytest.fixture(scope="session")
def paths():
    return model_paths()


@pytest.fixture(scope="session")
def speech():
    _need("tts")
    from speechgen import speech as make

    return make()


@pytest.fixture(scope="session")
def transcriber():
    _need("stt")
    from machine_spirit_voice.stt import Transcriber

    return Transcriber(model_paths())


@pytest.fixture(scope="session")
def spotter():
    _need("wake")
    from machine_spirit_voice.wake import WakeSpotter

    s = WakeSpotter(model_paths())
    yield s
    s.close()


def pytest_configure(config):
    config.addinivalue_line("markers", "slow: long-running (30 minutes of synthesised speech)")
