"""voice/models.manifest.json follows the shared asset manifest format (docs/contracts/README.md)
that tools/assets.ps1 fetch reads, and lists every model file the service loads."""

import json
from pathlib import Path, PurePosixPath

from machine_spirit_voice.paths import REPO_ROOT, ModelPaths

MANIFEST = json.loads((Path(__file__).resolve().parents[1] / "models.manifest.json").read_text(encoding="utf-8"))
DEFAULT_MODELS = REPO_ROOT / "assets" / "voice-models"


def _files():
    return [e for e in MANIFEST["files"] if not e.get("archive")]


def test_manifest_lists_every_file_the_service_loads():
    listed = {str((REPO_ROOT / e["path"]).resolve()) for e in _files()}
    needed = {str(p.resolve()) for files in ModelPaths(DEFAULT_MODELS).groups().values() for p in files}
    assert needed <= listed, needed - listed


def test_manifest_follows_the_shared_format():
    assert MANIFEST["version"] == 1
    for e in MANIFEST["files"]:
        path = PurePosixPath(e["path"])
        assert not path.is_absolute() and ".." not in path.parts, e["path"]
        assert path.parts[:2] == ("assets", "voice-models"), e["path"]
        assert len(e["sha256"]) == 64 and e["size"] > 0, e["path"]
        if "url" in e:
            assert e["url"].startswith("https://"), e["url"]
            assert "elevenlabs" not in e["url"].lower()
        else:
            assert e.get("source"), f"{e['path']}: an entry without a url needs a source"
        if "archive" in e:
            assert e["archive"] in ("zip", "tar.gz", "tar.bz2") and "url" in e


def test_files_without_url_come_from_an_archive_entry():
    archives = [PurePosixPath(e["path"]) for e in MANIFEST["files"] if e.get("archive")]
    for e in MANIFEST["files"]:
        if "url" not in e:
            p = PurePosixPath(e["path"])
            assert any(a in p.parents for a in archives), e["path"]


def test_downloaded_models_match_manifest_sizes():
    for e in _files():
        p = REPO_ROOT / e["path"]
        if p.is_file():
            assert p.stat().st_size == e["size"], e["path"]
