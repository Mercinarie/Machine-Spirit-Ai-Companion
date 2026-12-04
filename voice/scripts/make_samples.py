"""Write the sample voices to assets/voice-samples/ for the owner to choose by ear.

    uv run --project voice python voice/scripts/make_samples.py [--only magos-deep] [--play NAME]
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import soundfile as sf  # noqa: E402

from machine_spirit_voice.paths import model_paths, samples_dir  # noqa: E402
from machine_spirit_voice.tts import PRESETS, SAMPLE_RATE, Speech  # noqa: E402

# First round (cogitator, magos, servitor).
LINES = (
    "The 3D test is complete. The Machine Spirit is pleased. "
    "Your decision is required: the voice lane is waiting. "
    "The build has failed. The rite must be repeated."
)
# Second round, the magos-deep voices.
DEEP_LINE = "The rite is complete. A new task awaits your judgement, Magos."


def line_for(name: str) -> str:
    return DEEP_LINE if name.startswith("magos-deep") else LINES


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--only", default="", help="only write voices whose name starts with this")
    ap.add_argument("--play", choices=sorted(PRESETS), help="also play this one through the speakers")
    args = ap.parse_args()

    speech = Speech(model_paths())
    out = samples_dir()
    out.mkdir(parents=True, exist_ok=True)
    for name, preset in PRESETS.items():
        if not name.startswith(args.only):
            continue
        audio = speech.render(line_for(name), name)
        path = out / f"{name}.wav"
        sf.write(path, audio, SAMPLE_RATE, subtype="PCM_16")
        print(f"{path}  ({len(audio) / SAMPLE_RATE:.1f} s)  {preset.description}")
    rounds = [
        ("First round", [n for n in PRESETS if not n.startswith("magos-deep")], LINES),
        ("Second round, deeper magos (gravel, breath, rebreather mask)",
         [n for n in PRESETS if n.startswith("magos-deep")], DEEP_LINE),
    ]
    text = "Machine Spirit sample voices. Pick one by ear and set its name as the voice in settings.\n"
    for title, names, line in rounds:
        text += f"\n{title}. Line spoken: {line}\n"
        text += "".join(f"  {n}.wav  {PRESETS[n].description}\n" for n in names)
    (out / "README.txt").write_text(text, encoding="utf-8")
    if args.play:
        import sounddevice as sd

        data, sr = sf.read(out / f"{args.play}.wav", dtype="float32")
        sd.play(data, sr)
        sd.wait()
        print(f"played {args.play}.wav")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
