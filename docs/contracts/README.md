# Contracts as fixtures

JSON samples of every message in plan section 2 (`docs/superpowers/plans/2026-12-04-machine-spirit-companion-plan.md`). The Rust types are in `crates/ms-protocol`; `cargo test -p ms-protocol` parses each sample, serialises it again and checks the JSON is unchanged. A contract change is a coordinator-approved commit that changes the type, the sample and this file together.

| File | Plan | Rust type |
|---|---|---|
| `announcement.json`, `announcement-minimal.json` | 2.2 | `Announcement` (optional `item`, `dispatch`, `detail` left out when absent) |
| `body-events.json` | 2.3 | `BodyEvent`, one of each `type`, emitted on the Tauri event `ms://body` |
| `hit-regions.json` | 2.3 | `HitRect` list, the argument of the `hit_regions` command |
| `voice-commands.json` | 2.4 | `VoiceCommand`, one per line on the voice service's stdin |
| `voice-events.json` | 2.4 | `VoiceEvent`, one per line on its stdout |
| `say-requests.json`, `say-answers.json` | 2.5 | `SayRequest`, `SayAnswer` on `\\.\pipe\machine-spirit-say` |
| `demo.jsonl` | Lane B task 9 | `InjectLine`, the core's `--inject` file |

## Details the plan leaves open, fixed here

- **Text rules (2.2).** Not blank, at most 300 Unicode characters, no control characters (so one line). `ms_protocol::validate_text` is the one check every lane uses.
- **`detail` (2.2, added in Lane G).** Optional longer text for the caption slate, never spoken: not blank, at most 600 characters, lines separated by `\n`, no other control characters (`ms_protocol::validate_detail`). The watcher fills it (job, report, what is needed), merged lines and roundups list the lines they stand for, and `machine-spirit-say --detail` passes one. The say request (2.5) carries the same optional field.
- **No reply command (2.3, changed in Lane G).** `reply_pressed()` is gone: the owner replies only by the hotkey and the wake word, and the slate has only [Dismiss]. The body commands are `body_ready`, `dismiss`, `cancel_send`, `open_history`, `context_menu`, `hit_regions`, `hidden`, plus (for dragging and resizing) `move_start` and `resize_start { grip: "tl" | "tr" | "bl" | "br" }`.
- **`side` (2.3, added for the monitor and corner settings).** `{"type": "side", "side": "left" | "right"}`: which side of its monitor the body window is on. The core sends it when the body reports ready and when the owner changes the corner from the tray; the body mirrors its slide-in and the slate's buttons. Before the first one the body assumes `right`.
- **Say states (2.5).** `shown`, `queued-busy`, `queued-gaming`, `muted`, and `paused` (added in Lane G: the owner paused the companion from the tray; the line waits for the roundup on resume).
- **Numbers.** `created_ms` is Unix time in milliseconds. `rms` is a float 0.0-1.0. `hold_ms` is an integer. `HitRect` is in CSS pixels from the window's top left (`getBoundingClientRect()` numbers).
- **`heard` (2.3, 2.4).** The field is `final` on the wire (`is_final` in Rust).
- **`ready` (2.4).** Any extra fields are allowed and kept (the sample has `tts`, `stt`, `wake`).
- **`error` (2.4).** `detail` may be left out. Known codes: `no_mic`, `no_output`, `model_missing`; the set is open.
- **Say request (2.5).** `v` must be 1. `mood` may be left out and means `info`.
- **Body window.** Tauri window label `body`. Body-to-core command names are in `ms_protocol::body_commands`.

## Inject file (`--inject <file.jsonl>`)

One JSON object per line, `at_ms` = milliseconds after the core starts, never going backwards, plus exactly one action:

```json
{"at_ms": 3000, "announcement": { …an Announcement… }}
{"at_ms": 40000, "gaming": true}
{"at_ms": 15000, "ask": "What is seventeen times three?"}
```

`ask` puts a question through the same route as heard text (the brain, or the Home Chat for "tell Orca ..."), as if spoken.

- **Reply events (standalone plan, milestone 1).** `reply_start {id}`, `reply_delta {id, text}`, `reply_end {id}`. `reply_delta` carries the whole answer so far each time, already redacted, not only the new piece. [Dismiss] on an answer sends `dismiss(id)` with the reply's id, which stops the answer; there is no new body command.

## Asset manifests

`assets.manifest.json` (Lane 0, model files) and `voice/models.manifest.json` (Lane D, speech models) share one format. `tools/assets.ps1 fetch` reads both; the voice one is optional.

```json
{
  "version": 1,
  "files": [
    { "path": "assets/voice-models/kokoro/kokoro-v1.0.onnx",
      "url": "https://github.com/<project>/releases/download/<tag>/kokoro-v1.0.onnx",
      "size": 325532387, "sha256": "<64 hex>" },
    { "path": "assets/voice-models/kws",
      "url": "https://github.com/<project>/releases/download/<tag>/<model>.tar.bz2",
      "archive": "tar.bz2", "sha256": "<64 hex of the archive>" },
    { "path": "app/public/model/machine-spirit.glb", "source": "committed", "size": 2237160, "sha256": "<64 hex>" }
  ]
}
```

- `path` is relative to the repo root. Downloads go under `assets/` (git-ignored); the one committed file is the finished model in `app/public/model/`.
- Only entries with a `url` are downloaded. `source` is free text for the others.
- `size` and `sha256` are checked when present. A missing `sha256` is a warning that prints the value to record.
- With `archive` (`zip`, `tar.gz` or `tar.bz2`), the download is checked, then extracted into `path` (a folder) with Windows' `tar.exe`; a `.fetched-<sha256>` marker there means it is done.
- An existing plain file whose hash matches is not downloaded again.
