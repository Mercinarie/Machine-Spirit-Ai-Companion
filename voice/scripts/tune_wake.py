"""Try wake-word settings on synthesised speech: hits on the phrase, false hits elsewhere.

    uv run --project voice python voice/scripts/tune_wake.py [--minutes 30]
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "tests"))

import numpy as np  # noqa: E402

import speechgen as g  # noqa: E402
from machine_spirit_voice.paths import model_paths  # noqa: E402
from machine_spirit_voice.wake import WakeSpotter, count_hits  # noqa: E402

POSITIVE = ["Machine Spirit.", "Machine Spirit, what is the status?", "Hey, Machine Spirit."]
NEAR = ["Machine learning.", "The spirit of the machine.", "The machine is spirited.",
        "A machine with spirit.", "Machinery spirits.", "Washing machine", "Team spirit matters."]


def positives():
    for v in g.SPEAKERS:
        for speed in (0.9, 1.0, 1.15):
            for text in POSITIVE:
                yield f"{v}@{speed}: {text}", g.pad(g.say16k(text, v, speed))


def near_misses():
    for v in g.SPEAKERS:
        for text in NEAR:
            yield f"{v}: {text}", g.pad(g.say16k(text, v))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--minutes", type=float, default=5)
    ap.add_argument("--thresholds", default="0.1,0.15,0.2,0.25,0.3")
    ap.add_argument("--boosts", default="1.0,1.5,2.0")
    args = ap.parse_args()

    pos = list(positives())
    near = list(near_misses())
    t0 = time.time()
    corpus = np.concatenate(g.ordinary_speech(args.minutes))
    print(f"corpus {len(corpus) / 16000 / 60:.1f} min ready in {time.time() - t0:.0f} s", flush=True)

    for boost in map(float, args.boosts.split(",")):
        for th in map(float, args.thresholds.split(",")):
            s = WakeSpotter(model_paths(), threshold=th, boost=boost)
            missed = [n for n, a in pos if count_hits(s, a) == 0]
            false_near = [n for n, a in near if count_hits(s, a) > 0]
            t1 = time.time()
            false_corpus = count_hits(s, corpus)
            print(f"boost {boost} threshold {th}: missed {len(missed)}/{len(pos)}, near-miss hits "
                  f"{len(false_near)}/{len(near)}, corpus hits {false_corpus} ({time.time() - t1:.0f} s)")
            for n in missed[:6]:
                print("    missed:", n)
            for n in false_near[:6]:
                print("    near hit:", n)
            s.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
