"""The vox filter: turns a clean synthetic voice into a tech-priest vox-caster.

Chain: lower pitch (done by the caller through resampling) -> optional rasp and breath
(the "rebreather" voices) -> light saturation ->
ring modulation and a short comb (the metallic part) -> optional mask resonance and
muffle -> short echo -> crackle ->
band-pass to roughly 300-3400 Hz -> peak normalise. Every random part comes from a
seeded generator, so the same input and seed always give the same output.
"""

from __future__ import annotations

from dataclasses import dataclass

import numpy as np
from scipy import signal

BAND_LOW_HZ = 300.0
BAND_HIGH_HZ = 3400.0
PEAK = 0.89  # about -1 dBFS, so playback never clips


@dataclass(frozen=True)
class VoxParams:
    drive: float = 2.0  # saturation amount (1 = almost clean)
    ring_hz: float = 50.0  # ring modulator carrier
    ring_mix: float = 0.2  # 0 = off
    comb_ms: float = 4.0  # metallic resonance delay
    comb_feedback: float = 0.4
    echo_ms: float = 85.0
    echo_gain: float = 0.22  # first echo level; each further echo is this much again
    echo_taps: int = 3
    crackle_per_s: float = 6.0  # average clicks a second
    crackle_level: float = 0.08
    hiss_level: float = 0.004
    # The "rebreather" options below are all off by default (the first three voices use none).
    rasp: float = 0.0  # gravel: depth of an irregular 40-120 Hz amplitude flutter, 0-1
    breathiness: float = 0.0  # breath noise riding on the voice's loudness, 0-1
    mask_res_hz: float = 0.0  # boxy mask resonance (peaking EQ centre); 0 = off
    mask_res_db: float = 0.0  # resonance boost in dB
    mask_lowpass_hz: float = 0.0  # muffle: low-pass corner inside the band; 0 = off


def _band_sos(sr: int) -> np.ndarray:
    return signal.butter(8, [BAND_LOW_HZ, BAND_HIGH_HZ], btype="bandpass", fs=sr, output="sos")


def _comb(x: np.ndarray, delay: int, feedback: float) -> np.ndarray:
    """Feedback comb y[n] = x[n] + g*y[n-d], as an IIR filter."""
    if delay <= 0 or feedback <= 0:
        return x
    a = np.zeros(delay + 1)
    a[0] = 1.0
    a[delay] = -feedback
    y = signal.lfilter([1.0], a, x)
    return y * (1.0 - feedback)


def _echo(x: np.ndarray, delay: int, gain: float, taps: int) -> np.ndarray:
    if delay <= 0 or gain <= 0 or taps <= 0:
        return x
    y = np.concatenate([x, np.zeros(delay * taps, dtype=x.dtype)])
    for k in range(1, taps + 1):
        y[delay * k : delay * k + len(x)] += x * (gain**k)
    return y


def _crackle(n: int, sr: int, rng: np.random.Generator, p: VoxParams) -> np.ndarray:
    out = rng.standard_normal(n) * p.hiss_level
    if p.crackle_per_s <= 0 or p.crackle_level <= 0:
        return out
    count = rng.poisson(p.crackle_per_s * n / sr)
    if count == 0:
        return out
    click_len = max(8, int(sr * 0.004))
    env = np.exp(-np.linspace(0.0, 6.0, click_len))
    starts = rng.integers(0, max(1, n - click_len), size=count)
    amps = rng.uniform(0.3, 1.0, size=count) * p.crackle_level
    for s, a in zip(starts, amps):
        out[s : s + click_len] += a * env * rng.standard_normal(click_len)
    return out


def _envelope(x: np.ndarray, sr: int, hz: float = 25.0) -> np.ndarray:
    sos = signal.butter(2, hz, btype="lowpass", fs=sr, output="sos")
    return np.maximum(signal.sosfiltfilt(sos, np.abs(x)), 0.0)


def _rasp(x: np.ndarray, sr: int, rng: np.random.Generator, depth: float) -> np.ndarray:
    """Irregular fast flutter of the loudness, heard as gravel in the voice."""
    sos = signal.butter(2, [40.0, 120.0], btype="bandpass", fs=sr, output="sos")
    n = signal.sosfilt(sos, rng.standard_normal(x.size))
    n /= np.std(n) + 1e-12
    return x * np.maximum(0.0, 1.0 + depth * n)


def _breath(x: np.ndarray, sr: int, rng: np.random.Generator, level: float) -> np.ndarray:
    """Airy noise that follows the voice, as if breathing through the words."""
    sos = signal.butter(2, [900.0, 3200.0], btype="bandpass", fs=sr, output="sos")
    n = signal.sosfilt(sos, rng.standard_normal(x.size))
    n /= np.max(np.abs(n)) + 1e-12
    return x + level * _envelope(x, sr) * n * 2.0


def _peaking(x: np.ndarray, sr: int, f0: float, gain_db: float, q: float = 1.1) -> np.ndarray:
    """RBJ peaking EQ."""
    a = 10 ** (gain_db / 40.0)
    w = 2 * np.pi * f0 / sr
    alpha = np.sin(w) / (2 * q)
    b = [1 + alpha * a, -2 * np.cos(w), 1 - alpha * a]
    den = [1 + alpha / a, -2 * np.cos(w), 1 - alpha / a]
    return signal.lfilter(b, den, x)


def _mask(x: np.ndarray, sr: int, p: VoxParams) -> np.ndarray:
    """Speaking through a rebreather: a boxy resonance and the highs taken off."""
    if p.mask_res_hz > 0 and p.mask_res_db != 0:
        x = _peaking(x, sr, p.mask_res_hz, p.mask_res_db)
    if p.mask_lowpass_hz > 0:
        x = signal.sosfilt(signal.butter(4, p.mask_lowpass_hz, btype="lowpass", fs=sr, output="sos"), x)
    return x


def vox(audio: np.ndarray, sr: int, seed: int = 0, params: VoxParams | None = None) -> np.ndarray:
    """Apply the vox filter. Returns float32 mono, peak at most PEAK, longer by the echo tail."""
    p = params or VoxParams()
    x = np.asarray(audio, dtype=np.float64).reshape(-1)
    if x.size == 0:
        return np.zeros(0, dtype=np.float32)
    rng = np.random.default_rng(seed)
    # A separate stream for the rebreather options, so they leave the crackle of a seed alone.
    rng_breath = np.random.default_rng([seed & 0xFFFFFFFF, 1])

    peak = np.max(np.abs(x))
    if peak > 0:
        x = x / peak

    if p.rasp > 0:
        x = _rasp(x, sr, rng_breath, p.rasp)
    if p.breathiness > 0:
        x = _breath(x, sr, rng_breath, p.breathiness)

    if p.drive > 1.0:
        x = np.tanh(p.drive * x) / np.tanh(p.drive)

    if p.ring_mix > 0:
        t = np.arange(x.size) / sr
        x = (1.0 - p.ring_mix) * x + p.ring_mix * x * np.sin(2 * np.pi * p.ring_hz * t)

    x = _comb(x, int(sr * p.comb_ms / 1000.0), p.comb_feedback)
    x = _mask(x, sr, p)
    x = _echo(x, int(sr * p.echo_ms / 1000.0), p.echo_gain, p.echo_taps)

    peak = np.max(np.abs(x))
    if peak > 0:
        x = x / peak
    x = x + _crackle(x.size, sr, rng, p)

    # Zero-phase band-pass: the whole line is filtered at once, so a non-causal filter is fine
    # and doubles the stop-band attenuation.
    x = signal.sosfiltfilt(_band_sos(sr), x)

    peak = np.max(np.abs(x))
    if peak > 0:
        x = x * (PEAK / peak)
    return x.astype(np.float32)


def pitch_shift_by_resampling(audio: np.ndarray, factor: float) -> np.ndarray:
    """Lower (factor < 1) or raise the pitch by stretching the samples.

    The result is 1/factor times as long when played at the same rate, so the caller asks
    the synthesiser for speech `1/factor` times faster to keep the pace.
    """
    if abs(factor - 1.0) < 1e-3:
        return np.asarray(audio, dtype=np.float32)
    down = 100
    up = int(round(100 / factor))
    return signal.resample_poly(audio, up, down).astype(np.float32)
