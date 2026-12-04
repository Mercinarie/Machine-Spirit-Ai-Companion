# Machine Spirit voice service

A small Python process that speaks and listens for the companion, all on the local PC. The Rust core starts it, sends it commands on stdin, reads events on stdout, and kills it (plan section 2.4). It is the only part of the companion that opens the microphone or the speakers. It has no AI of its own.

## Libraries (all proven under uv on the test PC, 2026-12-04)

| Part | Used | Notes |
|---|---|---|
| Python | 3.12.16 via uv (`.python-version`, `requires-python = ==3.12.*`) | system Python is 3.15 |
| Text-to-speech | **Kokoro v1.0 int8** through `kokoro-onnx` 0.6.1 (onnxruntime 1.32, CPU) | default kept; Piper fallback not needed. espeak-ng comes bundled (`espeakng-loader`). |
| Vox filter | numpy + scipy, `machine_spirit_voice/vox.py` | |
| Speech-to-text | **faster-whisper 1.2.1, `small.en`, int8, CPU** | default kept; `base.en` fallback not needed (about 0.8 s for a short sentence) |
| Wake word | **sherpa-onnx 2.0.3 keyword spotter**, zipformer gigaspeech 3.3M | default kept; the phrase is given as text and cut into BPE pieces with `sentencepiece` |
| End of speech | **Silero VAD, run through sherpa-onnx** (`silero_vad.onnx`) | **changed:** the `silero-vad` pip package pulls in PyTorch (about 2 GB); the same model runs through sherpa-onnx, which is already here |
| Audio in and out | `sounddevice` 0.5.6 | |

Everything runs on the CPU. No ElevenLabs, no keys, no network.

## Set up and run

```powershell
pwsh tools/assets.ps1 fetch                     # downloads the models (once)
uv sync --project voice                       # makes voice/.venv with Python 3.12
uv run --project voice python voice/scripts/check_models.py   # models present and hashes match
uv run --project voice pytest                 # all tests (from the repo root), about 2-3 minutes (first run: +3 min to synthesise test speech)
uv run --project voice python voice/scripts/make_samples.py   # writes assets/voice-samples/*.wav
uv run --project voice python -m machine_spirit_voice [--voice NAME] [--wake-phrase "Machine Spirit"]
```

The last line is how the Rust client starts the service, with the working directory set to `voice/` (or with `--project voice` from the repo root).

Models load only from `assets/voice-models/` (override: `MS_VOICE_MODELS`). They are listed with URL, size and SHA-256 in `models.manifest.json` (the shared asset manifest format, `docs/contracts/README.md`); `pwsh tools/assets.ps1 fetch` downloads them (the keyword spotter comes as one release archive, extracted into `assets/voice-models/kws/`). On import the package sets `HF_HUB_OFFLINE=1` and `HF_HUB_DISABLE_TELEMETRY=1`.

## Sample voices

`assets/voice-samples/` (git-ignored) holds `cogitator.wav`, `magos.wav` and `servitor.wav` (the same three lines in each voice), `magos-deep-1.wav` to `magos-deep-4.wav`, and a `README.txt`. **`magos-deep-3` is the default**, picked by ear on 2026-12-04 (`DEFAULT_VOICE` in `tts.py`, `ms_voice_client::DEFAULT_VOICE` for the core's settings). The other six stay selectable with `--voice` at start-up, or per line with an optional `"voice"` field on `speak`.

| Name | Base | Character |
|---|---|---|
| cogitator | Kokoro `am_onyx`, pitch x0.92 | deep, steady vox hum |
| magos | Kokoro `bm_george`, pitch x0.95 | measured British, light metal, longer echo |
| servitor | `am_onyx` + `bm_lewis` blend, pitch x0.86 | lowest, strong buzz and crackle |

Second round, after listening to the first three, with magos made deeper: gravelly, slower, British, a little breathy, muffled as if through a rebreather mask, crackle kept light. These say "The rite is complete. A new task awaits your judgement, Magos." (`make_samples.py --only magos-deep`). They use British pronunciation (`en-gb`), a soft breath before each line, and the filter's rebreather options (`rasp`, `breathiness`, `mask_res_hz`/`mask_res_db`, `mask_lowpass_hz` in `VoxParams`, all off for the first three).

| Name | Base | Character |
|---|---|---|
| magos-deep-1 | `bm_lewis`, pitch x0.84, speed 0.87 | deep British, light gravel and breath, mild mask |
| magos-deep-2 | `bm_lewis` x2 + `bm_george`, pitch x0.80, speed 0.85 | lower still, measured, closer and boxier mask |
| **magos-deep-3** (default) | `bm_lewis` + `am_onyx`, pitch x0.86, speed 0.84 | darkest, the most gravel and rasp, mild mask |
| magos-deep-4 | `bm_lewis` x2 + `bm_fable`, pitch x0.82, speed 0.82 | slowest and breathiest, the most muffled mask |

The breath is the first sound of a line: the service plays it at once and makes the first sentence while it plays, so the first sound comes about 0.14 s after the command and the words no later than they would without the breath. (`bm_lewis` takes about twice as long as `am_onyx` to synthesise, roughly 0.55 s for a short sentence on the test PC, so without this the first sound took 0.75-1.6 s.)

## Line protocol as implemented

One JSON object per line, UTF-8, `\n` endings. **stdout carries protocol lines only.** At start-up the service sets the real stdout aside for them and points file descriptor 1 at stderr, so a stray print from a native library cannot corrupt the stream. Events are written ASCII-only (`ensure_ascii`), so non-ASCII text arrives as `\uXXXX` escapes. stderr carries human-readable log lines (`time LEVEL name: message`); never parse it.

Commands (stdin):

| Command | What happens |
|---|---|
| `{"cmd":"speak","id":"…","text":"…"}` | Queued; lines play one after another in order. Optional `"voice"`. Text is whitespace-collapsed and cut to 1000 characters. |
| `{"cmd":"stop"}` | Cuts the current line and drops every queued one. |
| `{"cmd":"listen_start","end":"manual"}` | Hotkey: opens the mic and records until `listen_stop` (cap 60 s). Starts loading speech-to-text. |
| `{"cmd":"listen_start","end":"silence"}` | Records until the speaker stops (0.8 s of silence), at most 15 s; gives up after 6 s if nobody starts talking. |
| `{"cmd":"listen_stop"}` | Ends recording in either mode. Ignored if not listening. |
| `{"cmd":"wake","on":true}` / `false` | Starts or stops the wake word spotter (opens or closes the mic). |
| `{"cmd":"shutdown"}` | Stops everything, closes the devices, exits with code 0. **Closing stdin does the same.** |

Events (stdout):

| Event | When |
|---|---|
| `{"evt":"ready","version":1,"pid":…,"voice":"magos-deep-3","voices":[…],"missing":[]}` | Always the first line, about 1.5-2 s after start. `missing` names model groups not found (`stt`, `tts`, `vad`, `wake`). |
| `{"evt":"speak_start","id":"…"}` | Right before the first sound of that line. |
| `{"evt":"level","rms":0.37}` | About 30 a second while sound plays, 0.0-1.0; the last one of each line is `0.0`. |
| `{"evt":"speak_end","id":"…"}` | **Exactly once for every `speak` the service accepted**, whether it played, was stopped, was dropped from the queue, or failed. `speak_start` is sent only if sound actually started. |
| `{"evt":"wake"}` | The wake phrase was heard. The service then listens as if sent `listen_start` with `end: silence`. |
| `{"evt":"listening","on":true}` / `false` | Microphone recording for a command started or ended (not sent for the wake spotter's own listening). |
| `{"evt":"heard","text":"…","final":true}` | After each recording. `text` is `""` when nothing was said. Only `final: true` is sent today. |
| `{"evt":"error","code":"…","detail":"…"}` | See codes below. Errors about one line also carry its `"id"`. The service keeps running. |

Error codes: `no_mic`, `no_output`, `model_missing`, `bad_command` (not JSON, not an object, missing fields, bad `end`), `unknown_command`, `tts_failed`, `stt_failed`, `wake_failed`.

Other behaviour the core can rely on:

- `listen_start` while already listening is ignored (logged).
- The wake spotter is deaf while the service speaks and for 0.4 s after, so it cannot wake itself.
- The microphone is open only while recording or while the wake word is on. Killing the process closes it.
- Speech-to-text loads when listening starts and unloads after 60 s unused.
- Measured on the test PC: ready in 1.9-2.3 s through `uv run`; command to first sound about 0.14 s for the magos-deep voices (the breath) and 0.4-0.9 s for the others, depending on load; memory about 250 MB idle with text-to-speech loaded, about 295 MB with the wake word on, about 600 MB while speech-to-text is loaded.

## Tests

`uv run --project voice pytest` from the repo root (the root `pytest.ini` points it at `voice/tests`), `uv run --project voice pytest voice`, or `uv run pytest` inside `voice/` runs:

- `test_vox.py`: energy outside the band at least 30 dB down (white noise and speech, every voice), no clipping even when overdriven, same seed gives the same output;
- `test_protocol.py`: the line protocol end to end against the service process with a fake audio device (`MS_VOICE_AUDIO=fake`, see `audio.py`);
- `test_roundtrip.py`: synthesise a sentence, transcribe it, the words match; idle unload;
- `test_wake.py`: synthesised "Machine Spirit" in 8 voices at 3 speeds fires; "machine learning", "the spirit of the machine" and other near-misses do not; 30 minutes of synthesised ordinary speech gives no false wake;
- `test_offline.py`: with every socket blocked, the models load, speak and transcribe, and the whole service runs;
- `test_manifest.py`: the manifest covers every model file the service loads.

Synthesised test speech is cached in `assets/cache/voice-tests/`. `scripts/tune_wake.py` re-runs the wake word threshold sweep.

Not covered here (need a person): speaking into a real microphone and a real person's voice on the wake word (Lane G).

## The Rust client and the probe

`crates/ms-voice-client` is how the core runs this service. `VoiceClient::spawn(config, on_event, on_exit)` starts `uv run --frozen --offline --project voice python -m machine_spirit_voice [--voice NAME]` (no network at run time; `MS_VOICE_MODELS` set from the config) with no console window, reads events on a thread, drains stderr into the `log` crate (target `voice`, last 40 lines kept for `stderr_tail()`), and calls `on_exit` once, after the last event, with `Exit::Requested` (after `shutdown`, `kill` or drop) or `Exit::Crashed { code }` (died by itself, including before `ready`).

On Windows `uv`, the venv launcher and the real Python all run inside one kill-on-close job object: `kill()` ends them together and returns only when they are gone (a few ms), and if the core itself dies Windows ends the service too. `shutdown(grace)` sends `shutdown`, closes stdin, waits, then kills. `pid()` is Python's own pid once `ready` has arrived. `ms_voice_client::DEFAULT_VOICE` is the settings default. A `\\?\` path from `canonicalize()` is made plain first, because speech-to-text cannot open models under one.

```powershell
cargo run -p ms-voice-client --bin ms-voice-probe -- speak "The rite is complete."   # time to first sound
cargo run -p ms-voice-client --bin ms-voice-probe -- speak --kill "…"   # kill at the first sound
cargo run -p ms-voice-client --bin ms-voice-probe -- listen             # one listen, prints the words
cargo run -p ms-voice-client --bin ms-voice-probe -- listen --manual 5  # 5 s, like holding the hotkey
cargo run -p ms-voice-client --bin ms-voice-probe -- wake --secs 60     # wake word on, prints what fires
cargo run -p ms-voice-client --bin ms-voice-probe -- wake --secs 8 --kill   # kill with the mic open
pwsh voice/scripts/mic-sessions.ps1      # which processes hold a microphone open now
```

The probe takes `--voice NAME`, `--repo DIR`, `--uv PATH` and `--verbose` (service log lines). It exits 0 only if everything worked, the first sound came within 1.5 s, and no service process was left behind.

`mic-sessions.ps1` lists Windows Core Audio capture sessions per process, which is what drives the taskbar microphone indicator. On the test PC the registry's ConsentStore "last used" times have not been updated for any app since 2026-10-21, so they cannot be used to check the microphone here; the capture sessions can. Checked: with the wake word on, the service's Python holds an `Active` capture session; right after `kill()` it has none.

`cargo test -p ms-voice-client` runs the client against the real service with the fake audio device: ready first, lines in order with the last level 0.0, stop still ends every line once, silent listen gives empty `heard` and no error, kill and drop leave no process and report `Requested`, an outside kill and a death before `ready` report `Crashed`.
