import numpy as np
import pytest
from scipy import signal

from machine_spirit_voice.tts import PRESETS, SAMPLE_RATE
from machine_spirit_voice.vox import PEAK, VoxParams, pitch_shift_by_resampling, vox

SR = SAMPLE_RATE


def out_of_band_db(x: np.ndarray, sr: int = SR, low: float = 200.0, high: float = 4500.0) -> float:
    """Energy below `low` and above `high`, relative to the energy in 300-3400 Hz."""
    f, p = signal.welch(x, sr, nperseg=4096)
    inside = p[(f >= 300) & (f <= 3400)].sum()
    outside = p[(f < low) | (f > high)].sum()
    return 10 * np.log10(outside / inside)


def white_noise(seconds=3.0, seed=1):
    return np.random.default_rng(seed).standard_normal(int(SR * seconds)).astype(np.float32) * 0.3


@pytest.fixture(scope="module")
def spoken(speech):
    return speech.raw("The rite is complete. The Machine Spirit is pleased.", "am_onyx")


@pytest.mark.parametrize("name", sorted(PRESETS))
def test_out_of_band_energy_is_30_db_down_on_white_noise(name):
    # White noise is the hardest case: the input has as much energy outside the band as in it.
    y = vox(white_noise(), SR, seed=3, params=PRESETS[name].vox)
    assert out_of_band_db(y) <= -30.0


@pytest.mark.parametrize("name", sorted(PRESETS))
def test_out_of_band_energy_is_30_db_down_on_speech(speech, name):
    y = speech.render("The rite is complete. The Machine Spirit is pleased.", name)
    assert out_of_band_db(y) <= -30.0
    assert out_of_band_db(y, low=250.0, high=4000.0) <= -30.0


@pytest.mark.parametrize("gain", [0.01, 1.0, 50.0])
def test_no_clipping_even_for_overdriven_input(spoken, gain):
    y = vox(spoken * gain, SR, seed=5)
    assert np.max(np.abs(y)) <= PEAK + 1e-6
    assert np.max(np.abs(y)) > 0.5  # and it is not silent either
    assert np.all(np.isfinite(y))


def test_same_seed_same_output(spoken):
    a = vox(spoken, SR, seed=42)
    b = vox(spoken, SR, seed=42)
    assert np.array_equal(a, b)


def test_different_seed_different_crackle(spoken):
    a = vox(spoken, SR, seed=1)
    b = vox(spoken, SR, seed=2)
    assert not np.array_equal(a, b)


def test_service_rendering_repeats_exactly(speech):
    a = speech.render("Your decision is required.", "servitor")
    b = speech.render("Your decision is required.", "servitor")
    assert np.array_equal(a, b)


def test_echo_tail_lengthens_output(spoken):
    p = VoxParams(echo_ms=100.0, echo_taps=3)
    y = vox(spoken, SR, seed=0, params=p)
    assert len(y) == len(spoken) + 3 * int(SR * 0.1)


def test_empty_input():
    assert vox(np.zeros(0, np.float32), SR).size == 0


def test_pitch_shift_lengthens_by_inverse_factor():
    x = np.zeros(24000, np.float32)
    assert abs(len(pitch_shift_by_resampling(x, 0.9)) - 24000 / 0.9) < 300
