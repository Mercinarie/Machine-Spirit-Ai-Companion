"""Check assets/voice-models/ against voice/models.manifest.json (size and SHA-256).

    uv run --project voice python voice/scripts/check_models.py
Exit code 0 when every model file is present and matches. Missing files come from
`pwsh tools/assets.ps1 fetch` (archive entries are checked by their extracted files).
"""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

VOICE = Path(__file__).resolve().parents[1]
REPO = VOICE.parent


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def main() -> int:
    manifest = json.loads((VOICE / "models.manifest.json").read_text(encoding="utf-8"))
    bad = 0
    for entry in manifest["files"]:
        if entry.get("archive"):
            continue  # its files are listed one by one below it
        path = REPO / entry["path"]
        if not path.is_file():
            print(f"MISSING  {entry['path']}  <- {entry.get('url') or entry.get('source')}")
            bad += 1
        elif path.stat().st_size != entry["size"] or sha256(path) != entry["sha256"]:
            print(f"MISMATCH {entry['path']}")
            bad += 1
        else:
            print(f"ok       {entry['path']}")
    if bad:
        print("Run: pwsh tools/assets.ps1 fetch")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
