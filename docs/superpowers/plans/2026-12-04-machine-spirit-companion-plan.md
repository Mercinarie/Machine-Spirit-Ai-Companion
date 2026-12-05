# Machine Spirit desktop companion: build plan

Date: 2026-12-04 · Implements: `docs/superpowers/specs/2026-12-04-machine-spirit-companion-design.md` (approved)

> This is the plan the companion was built from, kept as a record. Where it differs from the code, the code wins. Since it was written, the finished model has been committed at `app/public/model/machine-spirit.glb` and the stand-in step is gone (see the README).

This plan is written for coding workers. Each lane below can be handed to one worker as it stands. A worker reads this whole file, then does only its lane, touching only the files its lane owns.

## 1. Decisions

### App technology: Tauri 2 (Rust core, WebView2 window) with three.js

| Need | Why Tauri 2 + three.js meets it |
|---|---|
| Per-pixel transparency on Windows | A WebView2 window is composed by the Windows desktop compositor the ordinary way, so a see-through background does not depend on GPU driver presentation settings. |
| Hidden means zero GPU | The Rust core is a small process with no GPU context. It can destroy the WebView window outright, so while gaming there is no renderer process at all, not just an invisible one. |
| Tray, global hotkey, start with Windows, single instance | Official Tauri 2 plugins (`tray-icon` feature, `global-shortcut`, `autostart`, `single-instance`). |
| Animated glTF with glow | three.js `GLTFLoader` and `AnimationMixer` are the standard path for Blender glTF exports. |
| Buildable today on the test PC | Node 26, cargo 1.100, MSVC and WebView2 are already installed. Checked 2026-12-04. |
| Testable by workers | `cargo test`, `vitest`, and a browser harness page for the scene. |

Rejected:

- **Godot 4.** Its per-pixel transparency on Windows is documented as a hint to the OS, and there are open reports of a black background on NVIDIA cards with the Forward+ renderer or with V-Sync on, where the usual fix is dropping to the Compatibility renderer ([forum report](https://forum.godotengine.org/t/window-transparency-sometimes-not-working/86812), [RTX 4080 report](https://github.com/godotengine/godot/issues/105273)). A Godot process also cannot stay alive without its render device, so "zero GPU while gaming" would need a second supervising process anyway. Godot is not installed here. It would use less memory while the character is on screen (roughly 120 MB against 200-250 MB), which this plan offsets by destroying the window when idle.
- **Electron.** Same Chromium renderer as WebView2 but ships its own copy; more disk and memory, nothing gained.

**Fallback if the transparency gate in Lane 0 fails on the test PC:** Electron with the same three.js front end (Lane A's code does not change). Lane 0 stops and reports before anyone else builds on it.

### Where the voice parts run: a small local Python service

A separate Python process (`voice/`, its own uv environment pinned to Python 3.12, because system Python is 3.15 and the speech wheels are not built for it). The Rust core starts it, talks to it over its stdin and stdout (no network port), and kills it.

Reasons:

- The good local speech libraries are Python first.
- The service is the only thing that opens the microphone and the speakers. Killing the process is how gaming mode turns listening off, and that can be checked from outside (the process is gone, the Windows microphone indicator is off).
- Speech models stay out of the always-on core, so the core stays tiny.

Libraries (defaults; the Voice lane's first task proves each one installs and runs under uv on the test PC, and uses the listed fallback if not):

| Part | Default | Fallback |
|---|---|---|
| Text-to-speech | Kokoro (82M, ONNX, CPU), one deep male voice | Piper |
| Vox filter | numpy + scipy, written in the repo | none needed |
| Speech-to-text | faster-whisper `small.en`, int8, CPU; loaded when listening starts, dropped after 60 s unused | `base.en` if too slow |
| Wake word "Machine Spirit" | sherpa-onnx keyword spotter (open vocabulary: the phrase is given as text, no training) | openWakeWord with a custom model trained locally |
| End of speech | Silero VAD | fixed 6 s window |
| Audio in and out | `sounddevice` | none needed |

Everything runs on the CPU, so the voice parts hold no video memory.

### The four processes

```
machine-spirit.exe  (Rust core, always on)        no GPU, no microphone
  ├─ body window    (WebView2 + three.js)          exists only around a pop-up; never while gaming
  ├─ voice service  (Python, uv)                   exists only on the desktop; never while gaming
  └─ runs orca.exe  (watcher and sender)           paused while gaming
machine-spirit-say.exe  (tiny CLI)  ──named pipe──▶ core
```

The core owns the queue, the history, the settings, gaming mode and all decisions. The body only draws. The voice service only speaks and listens. Neither has any AI.

### Performance budget, as numbers to measure (Lane G)

| State | What is alive | Target |
|---|---|---|
| Gaming | core only | 0% GPU engine use, no dedicated GPU memory, under 0.1% CPU averaged, under 40 MB RAM, microphone closed, no `orca` calls |
| Desktop, nothing showing | core + voice service | 0% GPU, under 2% of one core averaged, under 350 MB RAM in total |
| Pop-up on screen | core + voice + body | 30 fps capped when idle, 60 while animating, loop stopped when nothing moves; under 5% GPU; body under 300 MB |

The body window is destroyed 2 minutes after the last pop-up fades, and the speech-to-text model unloads 60 s after its last use. That keeps the steady state within the design's "a few hundred MB". During a pop-up with speech-to-text loaded the total can pass 600 MB for a short time; if Lane G measures the steady state above target, the first cut is a smaller speech-to-text model.

### Privacy rules that bind every lane

- No lane adds code that makes a network request. No HTTP client crate in the core, no CDN links in the body (three.js comes from npm and is bundled), a strict content security policy (`default-src 'self'`), no updater.
- The voice service loads models only from `assets/voice-models/`, and runs with `HF_HUB_OFFLINE=1` and `HF_HUB_DISABLE_TELEMETRY=1`. A test blocks sockets and proves it still works.
- Model files are downloaded once, by `tools/assets.ps1 fetch`, from the projects' official release pages. That is download only; nothing is uploaded.
- No secrets in the repo. There are none to store: nothing in this build needs a key.
- Transcribed speech is passed to `orca.exe` as a single argument with no shell in between (see section 3), so spoken words cannot become a command.

## 2. Contracts (frozen by Lane 0; every lane builds to these)

A change to a contract is a small commit by the coordinator's say-so that all lanes rebase on. Workers do not change contracts on their own.

### 2.1 Repo layout and ownership

```
Cargo.toml                    workspace root                      Lane 0
crates/ms-protocol/           shared message types                Lane 0
crates/ms-orca/               watcher, announce policy, sender    Lane C
crates/ms-say/                say CLI + pipe server library       Lane C
crates/ms-gaming/             gaming detector + probe             Lane E
crates/ms-voice-client/       spawns and talks to the voice service  Lane D
app/src-tauri/                Rust core: windows, tray, queue     Lane 0 (skeleton), then Lane B
app/src/                      body: three.js scene, caption       Lane A
app/public/model/             the model the body loads (machine-spirit.glb is committed)
voice/                        Python voice service, models.manifest.json   Lane D
blender/                      bpy scripts and session notes       Lane F
tools/                        assets.ps1, check-model.mjs, measure.ps1, hooks   Lane 0 (measure.ps1: Lane G)
assets/                       git-ignored: models, weights, .blend, caches
assets.manifest.json          tracked list of expected asset files, with hashes
docs/contracts/               this section as fixtures (JSON samples)   Lane 0
docs/say-command.md           how Machine Spirit uses "say"       Lane C
docs/acceptance.md            results of the final checks         Lane G
```

Lane 0 creates every crate as a stub with the public function signatures in place, so Lane B can wire against them while Lanes C, D and E fill them in.

### 2.2 Announcement

```json
{ "id": "uuid", "source": "watcher|say|roundup|system",
  "mood": "info|done|failed|needs-you",
  "text": "The 3D test is complete. The Machine Spirit is pleased.",
  "item": 12, "dispatch": "ctx_000000000001", "created_ms": 1796351832527 }
```

`item` and `dispatch` are optional. `text` is at most 300 characters, one line, no control characters.

### 2.3 Core to body (Tauri event `ms://body`, tagged by `type`)

| `type` | Fields | Body does |
|---|---|---|
| `show` | `announcement`, `hold_ms` | slide in, play the mood, show the caption with [Reply] and [Dismiss], fade out after `hold_ms` |
| `speak_start`, `speak_end` | | start and stop the voice glow |
| `level` | `rms` 0.0-1.0, up to 30 a second | set eye and vent brightness |
| `listening` | `on` | play the listening pose; brighten the eye |
| `heard` | `text`, `final` | show the heard words in the caption |
| `history` | `items`: announcements | show the last few updates |
| `hide` | | fade out now |

Body to core (Tauri commands): `body_ready()`, `dismiss(id)`, `reply_pressed()`, `cancel_send()`, `open_history()`, `context_menu()`, `hit_regions(rects)`, `hidden()`.

### 2.4 Core to voice service (one JSON object per line; stdin commands, stdout events, stderr logs)

Commands: `{"cmd":"speak","id":"…","text":"…"}`, `{"cmd":"stop"}`, `{"cmd":"listen_start","end":"manual|silence"}`, `{"cmd":"listen_stop"}`, `{"cmd":"wake","on":true}`, `{"cmd":"shutdown"}`.

Events: `{"evt":"ready",…}`, `{"evt":"speak_start","id":"…"}`, `{"evt":"level","rms":0.37}`, `{"evt":"speak_end","id":"…"}`, `{"evt":"wake"}`, `{"evt":"listening","on":true}`, `{"evt":"heard","text":"…","final":true}`, `{"evt":"error","code":"no_mic|no_output|model_missing|…","detail":"…"}`.

Audio never crosses this pipe. The service plays sound itself and reports loudness.

### 2.5 The "say" command

```
machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] "<one line>"
```

It writes one line to the named pipe `\\.\pipe\machine-spirit-say` (local only, remote clients rejected) and prints the core's one-line answer.

Request: `{"v":1,"mood":"done","text":"…","item":12,"dispatch":"ctx_…"}`
Answer: `{"ok":true,"state":"shown|queued-busy|queued-gaming|muted"}` or `{"ok":false,"error":"…"}`

Exit codes: 0 accepted, 2 bad usage, 3 companion not running, 4 rejected.

### 2.6 The model file

`machine-spirit.glb` when it exists, otherwise `standin.glb` (the raw Hunyuan mesh), both served from `app/public/model/`. The body detects what a file contains and falls back per feature, so the stand-in works and the swap needs no code change.

| | Cleaned model (Lane F exports this) | Stand-in fallback (Lane A provides this) |
|---|---|---|
| Orientation | faces -Y in Blender, so +Z in glTF; origin at the centre of the base; 1.0 unit tall | fixed in `app/src/scene/standin.ts` |
| Meshes | `Body` (skinned), `Eye`, `Vents` | one fused mesh |
| Materials | `M_Body`, `M_EyeGlow` (emissive cyan), `M_VentGlow` (emissive) | glow drawn as sprites at set positions |
| Bones | `root`, `body`, `head`, `hood`, `hose_L_01..03`, `hose_R_01..03` | none; the whole model is moved |
| Clips | `idle` (loop), `eye_refocus`, `blink`, `bow`, `listening`, `done`, `failed`, `needs_you` | simple code motions with the same names |
| Budget | 15-30k triangles, one 2048 texture set, file under 10 MB | 40k triangles as generated |

The slide in from the corner and the fade are done by the body in code, not as clips. `tools/check-model.mjs <file>` checks a file against the left column and is the test for Lane F's export.

### 2.7 Files on the PC outside the repo

`%LOCALAPPDATA%\MachineSpirit\config.toml` (settings), `state.json` (last Orca snapshot, last 20 announcements), `logs\` (5 files of 1 MB, rotating).

Settings include: corner and size, hold time, hotkey (default Ctrl+Alt+M), wake word on or off, mute, voice name, poll seconds, bot name (default `Machine Spirit`), path to `orca.exe`, extra game folders, programs to ignore.

## 3. Orca CLI calls (checked on the test PC, Orca 1.4.287, 2026-12-04)

Only the `orca` CLI is used. Every call was checked with `--help`; the three read calls were also run, and they work from a process with no `ORCA_*` environment variables, which is how the companion will run.

**How the calls are made.** Run `orca.exe` itself (found on PATH, or at `%LOCALAPPDATA%\Programs\orca\resources\bin\orca.exe`; path kept in settings), never `orca.cmd`, with the arguments as a list and no shell, a hidden window, and a 10 s timeout. Remove `ORCA_ENVIRONMENT` and `ORCA_PAIRING_CODE` from the child's environment so it always talks to the local Orca. Each call takes about 0.45 s here.

### Watcher (Lane C)

Every 15 s on the desktop:

```
orca.exe bot item list --bot "Machine Spirit" --all --limit 50 --json
orca.exe bot work list --bot "Machine Spirit" --json
```

- Item rows are at `result.items[]`: `number`, `title`, `status`, `question`, `closeNote`, `links[]` (each with `kind`, `ref`, `title`, `state`, `report`), `version`, `lastEventId`, `updatedAt`. Seen `status` values: `in_progress`, `done`, `canceled`. The `--status` flag lists the full set as `planned, in-progress, waiting, needs-you, done, canceled`; the JSON form of `needs-you` and `waiting` was not seen (no such item exists today), so the watcher accepts both hyphen and underscore spellings.
- Work rows are at `result.items[]`: `id`, `title`, `state`, `dispatchId`, `workspace`, `pr`, `startedAt`. Seen `state` values: `working`, `completed`, `failed`. Any other value is treated as "still going" and logged once.
- `--all` is needed because the default list shows only open items, so an item that becomes done would vanish rather than change. Rows come newest change first, so 50 rows cover every recent change.
- On a failed call, run `orca.exe status --json` and read `result.runtime.reachable`. If Orca is not reachable, poll every 60 s instead and say nothing. The watcher never runs `orca open`.
- While gaming the watcher does not run at all. On leaving gaming it polls once and compares with the snapshot from before the game; that difference is the roundup.

What is announced (everything else stays quiet):

| Change between two polls | Mood | Line |
|---|---|---|
| work `working` to `completed` | done | "{title} is complete. The Machine Spirit is pleased." |
| work to `failed` | failed | "{title} has failed. The rite must be repeated." |
| item to needs-you | needs-you | "Your decision is required: {title}." |
| item to `done` | done | "{title} is done. Praise the Omnissiah." |

Rules: titles are cut to their first 8 words; never an item number alone. The first poll after install only records a snapshot. An item that is done within 60 s of its worker completing is announced once, as the item. A watcher line waits 20 s before showing and is dropped if a "say" line names the same item or dispatch in that window or the 60 s before it, so Machine Spirit's own wording wins. At most one pop-up every 20 s; four or more waiting lines are merged into one count ("Four updates: three complete, one needs your decision").

### Sending what the owner said (Lane C)

```
orca.exe bot chats --bot "Machine Spirit" --json
orca.exe agent send orca_session_id:<id> "[voice] <heard text>" --json
```

- The first call gives `result.chats[]`; take the `id` of the row with `home: true` and `closed: false`. Look it up before every send, because a new Home Chat replaces the old one. Today it is the single row titled "Home".
- `agent send` delivers the text as a person's message. A busy chat queues it. "Accepted" means the chat took it, not that it was answered; the answer comes back through the normal channels and through "say".
- If the answer to the send is lost, repeat the same command with `--retry-request <request-id>`; that replays the send and never sends twice.
- The `[voice]` prefix tells Machine Spirit the text was transcribed and may contain mishearings.

**Not yet proven:** no live `agent send` was made while planning, because it would have posted into a real Home Chat. Its use is confirmed from `--help` and from the Home Chat's id having the form `agent send` takes. Lane C makes the first live send, once, with a line that says it is a test, and saves the JSON it returns as a fixture.

### The "say" command

"Say" does not call Orca. Machine Spirit runs `machine-spirit-say` from its own shell (section 2.5). Lane C writes `docs/say-command.md`; the coordinator adds that to Machine Spirit's own notes. Workers do not edit anything under `~/.orca`.

## 4. Keeping models, weights and exports out of git

Plain local folders, ignored by git. No Git LFS: there is no remote that needs the files, and the weights can be downloaded again.

- `assets/` is ignored whole:
  - `assets/model/` holds `standin.glb` and later `machine-spirit.glb`
  - `assets/blender/` holds `.blend` files, textures and renders
  - `assets/voice-models/` holds the speech models
  - `assets/cache/` holds library caches (the tools point every cache here)
- Two small manifests are tracked: `assets.manifest.json` (the model files; Lane 0) and `voice/models.manifest.json` (the speech models; Lane D). For each expected file they list the path, where it comes from (an official release URL, or "made in Lane F"), its size and its SHA-256.
- `tools/assets.ps1` has four actions:
  - `standin` copied the raw image-to-3D mesh to `assets/model/standin.glb` (removed once the finished model was committed)
  - `fetch` downloads every file the two manifests give a URL for, and checks the hashes
  - `sync` copies `assets/model/*.glb` into the ignored `app/public/model/` so the body can load it
  - `backup` zips `assets/blender` and `assets/model` (default `%USERPROFILE%\Documents\MachineSpirit-backup\`)
- `.gitignore` also blocks, anywhere: `*.glb *.gltf *.blend *.blend1 *.fbx *.obj *.ply *.onnx *.bin *.safetensors *.pt *.pth *.ckpt *.npz *.wav *.mp3 *.zip`, plus `.venv/ target/ node_modules/ dist/ .env*`.
- A tracked pre-commit hook (`.githooks/pre-commit`, switched on with `git config core.hooksPath .githooks`) refuses any staged file over 1 MB or with a blocked extension.

The cleaned `.blend` is many hours of work and lives in no repository, so Lane F runs `tools/assets.ps1 backup` at the end of every session.

## 5. Lanes

| Lane | What | Starts | Size |
|---|---|---|---|
| 0 | Foundations and the transparency gate | first, alone | small |
| A | Body (three.js scene, caption) | after Lane 0; parallel with B, C, D, E, F | medium |
| B | Shell and core (windows, tray, queue, hotkey) | after Lane 0; parallel | medium |
| C | Orca link (watcher, sender, "say") | after Lane 0; parallel | medium |
| D | Voice service | at once (Python part); its Rust client after Lane 0 | large |
| E | Gaming detector | after Lane 0; parallel | small |
| F | Blender (owner present) | at once, whenever the owner is free; nothing waits on it | 8-12 h with the owner |
| G | Integration and acceptance | after A, B, C, D, E; does not wait on F | medium |

Each code lane works on its own branch from the Lane 0 commit and touches only its own files.

---

### Lane 0: Foundations and the transparency gate

**Goal.** A repo every other lane can build in, and proof that the chosen window works on the test PC.

**Owns.** `Cargo.toml`, `crates/ms-protocol/`, stubs of the other crates, `app/` skeleton, `tools/assets.ps1`, `tools/check-model.mjs`, `.gitignore`, `.githooks/`, `assets.manifest.json`, `docs/contracts/`, `README.md`.

**Needs.** This plan; the raw image-to-3D mesh as a stand-in.

**Tasks.**
1. Write `.gitignore`, the pre-commit hook and `tools/assets.ps1` (section 4). Run `tools/assets.ps1 standin` then `sync`.
2. Create the cargo workspace and `ms-protocol` with the types in sections 2.2 to 2.5, each with a serialise and parse test against a JSON sample in `docs/contracts/`.
3. Scaffold a Tauri 2 app (Vite, TypeScript, three.js from npm) in `app/`.
4. **Transparency gate.** Open a borderless, see-through, always-on-top window of 360x420 px at the bottom-right of the main monitor's work area, off the taskbar list, that does not take keyboard focus, showing the stand-in mesh turning. Then destroy the window while the core keeps running.
5. Create the stub crates with their public signatures, and write `tools/check-model.mjs`.

**Tested on the test PC.**
- `cargo test --workspace` and `npm run build` pass.
- Screenshot of the gate window over a bright and a dark background: the desktop shows through around the model, with no black box, border or shadow.
- With the gate window open, typing in Notepad loses no keystrokes when the window appears.
- With the window destroyed, Task Manager shows no WebView2 process belonging to the app and 0% GPU for the core.
- The pre-commit hook refuses a staged `.glb`.

**Done means.** All of the above, committed, with the screenshots described in the commit message (not committed). If the gate fails, stop and report; do not start the fallback without the coordinator.

---

### Lane A: Body

**Goal.** The character on screen: loads the model, moves, glows with the voice, shows the caption and buttons. Works with the stand-in mesh today and with the cleaned model later without a code change.

**Owns.** `app/src/**`, `app/index.html`, `app/dev.html`.

**Needs.** Lane 0. The stand-in mesh. Contracts 2.2, 2.3, 2.6.

**Tasks.**
1. Scene: transparent canvas, fixed camera, simple key and rim light, no post-processing (bloom breaks the see-through background; the glow halo is an additive sprite).
2. Model loader with per-feature fallback (section 2.6): named clips when present, code motions when not; `Eye` and `Vents` materials when present, sprites when not.
3. Animation states: hidden, entering, idle, mood (`done`, `failed`, `needs-you`), listening, leaving. Idle includes the occasional `eye_refocus` and `blink`. The failed mood flickers the eye amber.
4. Voice glow: eye and vent brightness follow `level`, smoothed.
5. Caption bubble in HTML under the character, with [Reply 🎤] and [Dismiss]; heard text; the history list; right-click asks the core for the menu.
6. Frame control: 30 fps idle, 60 while animating, loop stopped when hidden or still.
7. Report the clickable rectangles to the core with `hit_regions` whenever the layout changes.
8. `dev.html`: a harness page with a button for every event in 2.3, so the body can be driven in an ordinary browser with no core.

**Tested on the test PC.**
- `npx vitest run`: the animation state machine, the caption logic and the frame limiter.
- `npm run dev`, open `dev.html` in a browser, press every button; screenshot each state.
- In the Tauri window: frames per second match the caps; no frames are drawn when hidden (counter in the dev overlay).
- Swap test: point the loader at a small test `.glb` that has the contract's node and clip names (made by a script in `app/src/scene/__fixtures__/`, generated at test time, not committed) and check the named-clip path runs.

**Done means.** Every event in 2.3 produces the right behaviour with the stand-in; the swap test passes; tests pass; committed.

---

### Lane B: Shell and core

**Goal.** The always-on program: makes and destroys the body window, runs the queue, tray, hotkey, settings and start-up, and wires the other lanes' crates together.

**Owns.** `app/src-tauri/**`.

**Needs.** Lane 0. Stub crates from Lane 0 (real ones arrive from C, D, E). Contracts 2.2 to 2.5 and 2.7.

**Tasks.**
1. Queue and state machine as plain Rust with no window code: desktop or gaming; idle, showing, listening, sending. Rules: one pop-up at a time; hold about 10 s; rate limit and merging (section 3); while gaming everything queues; on leaving gaming one roundup ("While you were in battle: 2 jobs finished, 1 needs your decision"), then each on click; mute; history of 20.
2. Window life: create the body on demand, bottom-right of the main monitor's work area, never taking focus; destroy it 2 minutes after the last pop-up, and at once on entering gaming.
3. Click-through: the window ignores the mouse except inside the rectangles from `hit_regions` (poll the cursor position only while the window is visible).
4. Tray icon: left click shows the last updates; menu has mute, wake word on or off, quit. The same menu on right-click of the character.
5. Global hotkey, hold to talk (pressed and released events); default Ctrl+Alt+M, from settings. [Reply] starts listening that ends on silence.
6. After `heard`: show the text, wait 2 s for [Dismiss] to cancel, then hand it to the sender. Empty or one-word results are not sent.
7. Settings, state and logs (section 2.7). Start with Windows. Single instance.
8. Keeps itself running: restart the voice service if it dies (up to 3 times in 5 minutes, then a tray warning); recreate the body if it crashes; come back by itself if the core is killed.
9. A debug flag `--inject <file.jsonl>` that feeds announcements and gaming changes from a file, for testing without the other lanes.

**Tested on the test PC.**
- `cargo test -p machine-spirit`: the queue and state machine, including the rate limit, merging, the roundup and the say-beats-watcher rule.
- `npm run tauri dev -- -- --inject docs/contracts/demo.jsonl`: pop-ups appear in order, the window is destroyed after the idle time, gaming on and off behaves.
- Clicks beside the character reach the window underneath.
- Kill the voice stub and the core in Task Manager; both come back.

**Done means.** The injected demo runs end to end with the stubs; tests pass; committed.

---

### Lane C: Orca link

**Goal.** The companion knows what changed in Orca, Machine Spirit can make it speak, and the user's words reach the Home Chat.

**Owns.** `crates/ms-orca/**`, `crates/ms-say/**`, `docs/say-command.md`.

**Needs.** Lane 0. Section 3. Contracts 2.2 and 2.5.

**Tasks.**
1. A runner that calls `orca.exe` as section 3 says (no shell, hidden, timeout, cleaned environment), with the path injectable for tests.
2. Watcher: poll, compare with the last snapshot, produce announcements by the table in section 3. Pure functions over parsed JSON.
3. Sender: find the Home Chat, send, retry safely.
4. `machine-spirit-say` CLI and the pipe server library the core hosts. Validate mood, length and characters.
5. `ms-orca-probe` binary: `watch` prints announcements as they would fire; `send --dry-run "<text>"` prints the exact command.
6. `docs/say-command.md`: when to use "say", the moods, examples, exit codes.

**Tested on the test PC.**
- `cargo test -p ms-orca -p ms-say`. Fixtures are hand-written JSON in the real shape (section 3), not captures of real items. They cover: first run, each announced change, each quiet change, both spellings of the statuses, an unknown state, Orca unreachable, the 60 s item-and-worker merge.
- Orca-closed behaviour is tested with a stand-in executable, never by closing Orca: workers run inside it.
- `ms-orca-probe watch` against the live Orca for 10 minutes: it prints nothing for unchanged state, and one line when this lane's own worker item changes.
- `machine-spirit-say --mood done "Test line"` against the pipe server returns `ok` and exit 0; with no server it exits 3.
- One live `agent send` of a line marked as a test; the returned JSON saved as a fixture.

**Done means.** Tests pass; the probe behaves against live Orca; one live send confirmed in the Home Chat; committed.

---

### Lane D: Voice service

**Goal.** The companion speaks in a tech-priest voice and hears the owner, all on the test PC.

**Owns.** `voice/**`, `crates/ms-voice-client/**`.

**Needs.** This plan (contract 2.4). Lane 0 only for the Rust client and for `tools/assets.ps1 fetch`; until Lane 0 lands, download the models by hand into `assets/voice-models/` and record them in `voice/models.manifest.json`.

**Tasks, in the design's order.**
1. Environment: `voice/pyproject.toml`, Python pinned to 3.12 with uv, `uv.lock` committed. Prove each default library in section 1 installs and runs; switch to the fallback where one does not, and note it in `voice/README.md`.
2. **Voice out.** `speak`: Kokoro, then the vox filter (band-limited to roughly 300-3400 Hz, slightly metallic, short echo, light crackle, seeded so tests repeat), then playback with `level` events about 30 times a second. Write three sample voices to `assets/voice-samples/` for the owner to choose from by ear; use the default until they do.
3. **Voice in, hotkey.** `listen_start` and `listen_stop`: record, transcribe, send `heard`. The model starts loading when listening starts.
4. **Wake word.** The keyword spotter runs while `wake` is on; on a hit send `wake`, record until silence (at most 15 s), transcribe. The spotter is paused while the service is speaking so it cannot wake itself.
5. Rust client: start the service with `uv run`, exchange lines, kill it, report death to the core. `ms-voice-probe speak "<text>"` and `ms-voice-probe listen` binaries.

**Tested on the test PC.**
- `uv run --project voice pytest`:
  - the filter: energy outside the band is at least 30 dB down, no clipping, same output for the same seed;
  - the line protocol against a fake audio device;
  - round trip with no microphone: synthesise a sentence, transcribe the file, the words match;
  - wake word on files: synthesised "Machine Spirit" in several voices fires; near-misses ("machine learning", "the spirit of the machine") and 30 minutes of synthesised ordinary speech do not;
  - a test that blocks all sockets and runs speak and transcribe, proving nothing goes online.
- `ms-voice-probe speak "The rite is complete."` is heard through the speakers; time from command to first sound is under 1.5 s.
- `ms-voice-probe listen` prints what was said into the microphone.
- After the service is killed, the Windows microphone indicator goes off.

**Done means.** Tests pass; the probe speaks and hears; the owner has sample voices to pick from; committed. The spoken check of the wake word by voice happens in Lane G.

---

### Lane E: Gaming detector

**Goal.** One reliable signal, "gaming" or "desktop", that costs almost nothing to produce.

**Owns.** `crates/ms-gaming/**`.

**Needs.** Lane 0. Design section 6.

**Tasks.**
1. Signals, checked every 2 s:
   - Windows' own "do not disturb the user" state (`SHQueryUserNotificationState`: busy, full-screen Direct3D, presentation);
   - the foreground window covers its whole monitor (ignoring the desktop and shell windows);
   - Steam reports a running app (`HKCU\Software\Valve\Steam\RunningAppID` is not 0);
   - a running program's path is inside a game folder.
2. Game folders: Steam libraries read from `C:\Program Files (x86)\Steam\steamapps\libraryfolders.vdf` (present on the test PC); `C:\XboxGames` (present); Epic's install list if Epic's manifest folder exists (it does not today); Battle.net and EA default folders; plus extra folders and an ignore list from settings (launchers, Wallpaper Engine and similar).
3. Enter gaming within 2 s of any signal; leave after 20 s with none.
4. `ms-gaming-probe`: prints each change with the reason.

**Tested on the test PC.**
- `cargo test -p ms-gaming`: the decision logic and the timing, with the signals faked.
- `ms-gaming-probe` while: on the plain desktop (stays "desktop"); a browser is put full screen with F11 (goes "gaming", by design); a copy of a small program is run from a folder listed as a game folder (goes "gaming"); each is closed (back to "desktop" after 20 s).
- The probe's own CPU use over 10 minutes is under 0.1% averaged.
- A real Steam game is checked by the owner in Lane G.

**Done means.** Tests pass; the probe is right in the cases above; committed.

---

### Lane F: Blender clean-up, rig, animations, export (owner present)

**Goal.** The cleaned, rigged, animated bust, exported to the contract in 2.6.

**How it runs.** An agent drives an open Blender 5.3 through the Blender MCP while the owner watches and steps in. It runs only when the owner is at the PC, in sessions of two to three hours. No other lane waits on it.

**Owns.** `blender/**` (the bpy scripts the agent runs, saved as text, and session notes). Its outputs go to `assets/blender/` and `assets/model/`, which are not in git.

**Needs.** The owner, with Blender 5.3 open and the add-on connected. The Hunyuan3D-2 mesh of the picture (the base), the TRELLIS mesh (reference for the back and body volume only), `reference/machine-spirit-chibi.png`, and renders of both. `tools/check-model.mjs` from Lane 0.

**Rules for the agent.**
- First call `get_addon_status`. Go on only if it shows Blender 5.3, every 3D generator off (Hyper3D Rodin, Hunyuan), every asset library off (Poly Haven, Sketchfab, Poly Pizza), and telemetry off. If telemetry is on, ask the owner, then call `disable_telemetry`. If anything cannot be turned off, stop and report.
- Use only `get_addon_status`, `get_scene_info`, `execute_blender_code` and `look`. Never call `generate_3d`, `generate_gaussian_world`, `generate_image`, `generate_video`, `search_assets`, `import_asset` or `record_trajectory_feedback`.
- No bpy script may fetch anything from the internet.
- Save the `.blend` under a new number before every large step; run `tools/assets.ps1 backup` at the end of every session.

Blender was closed when this plan was written, so the add-on's settings have not been checked yet. Note that `look` sends viewport pictures to the agent itself, as the earlier renders and the reference picture already were; nothing goes to any other service.

**Sessions.**
1. **Shape.** Import the Hunyuan mesh; set scale, origin and facing (2.6). Rebuild the side and back body volume and carry the cloak round the back, using the TRELLIS mesh as a guide; remove the hood lump. Keep it a bust.
2. **Parts and surface.** Separate the lens as `Eye` and the vent slots as `Vents` with emissive materials. Rebuild the hoses as curves, then mesh. Reduce to 15-30k triangles. Repaint the back plain red with the bone trim; fix seams; bake to one 2048 set.
3. **Rig.** Bones as in 2.6; weights; pose tests for head tilt, turn and nod, hood follow, hose sway, body bob.
4. **Animations and export.** The eight clips in 2.6 as named actions. Export `assets/model/machine-spirit.glb`. Run the checker and `tools/assets.ps1 sync`.

**Tested on the test PC.**
- `node tools/check-model.mjs assets/model/machine-spirit.glb` passes (names, clips, triangle count, texture size, file size).
- A turntable render beside the reference picture: front, three-quarter, side, back.
- The owner says it looks like the picture.
- With Lane A merged: the body loads it and plays every clip.

**Done means.** The checker passes, the owner approves the look, the file is in `assets/model/`, the backup is made, and the scripts and notes are committed (no binary files).

---

### Lane G: Integration and acceptance

**Goal.** One program that meets the design, checked against its goals and anti-goals.

**Owns.** `tools/measure.ps1`, `docs/acceptance.md`, and small fixes in any lane's files agreed with the coordinator.

**Needs.** Lanes A to E merged. Lane F's model if it has landed; otherwise the stand-in, with the look checks repeated when the model arrives.

**Tasks.**
1. Merge the lanes; replace the stubs with the real crates; build the release.
2. `tools/measure.ps1`: for each state in the budget table, record GPU engine use and GPU memory per process (Windows performance counters), CPU, memory, and whether the microphone is open.
3. Run the checks below and write the results in `docs/acceptance.md`.

**Checks on the test PC.**

| Design point | Check |
|---|---|
| Pops up with job updates | A real worker finishes: one pop-up, one spoken line, caption matches, fades after about 10 s |
| "Say" | `machine-spirit-say --mood needs-you "…"` shows and speaks that exact line; the watcher does not repeat it |
| Hidden when gaming | With a real game running (owner): only the core is alive; `measure.ps1` shows 0% GPU, no GPU memory, microphone closed; no pop-up or sound |
| Roundup | Changes made during the game produce one roundup after it closes |
| No frame cost | The game's own benchmark or frame counter, with and without the companion running, shows no difference beyond run-to-run noise (owner) |
| Hotkey | Hold Ctrl+Alt+M, speak, release: heard text shows and arrives in the Home Chat with `[voice]` |
| Wake word | Owner says "Machine Spirit" 10 times: at least 9 fire. Two hours of normal desktop use with music or video playing: at most one false wake |
| No chatter | A busy hour of Orca work produces no more than the announced changes in section 3 |
| Nothing online | Run for an hour with the companion's programs blocked in Windows Firewall: everything still works |
| No babysitting | Eight hours running, including sleep and wake of the PC: no crash, no manual restart; start with Windows works after a reboot |
| Budget | The three states in the budget table are within target |

**Done means.** Every row is passed or has a written reason and a follow-up, and the owner has seen it work.

## 6. Order of work

1. Now: Lane 0. At the same time: Lane D's Python part, and Lane F whenever the owner is free.
2. When Lane 0 lands: Lanes A, B, C and E together, and the rest of Lane D.
3. When A to E land: Lane G, with the stand-in if Lane F is still going.
4. When Lane F lands: `tools/assets.ps1 sync`, then Lane G's look checks again.

## 7. Question for the owner

None that blocks the build. Choices made here that the owner can overrule later without rework: full-screen video counts as gaming (the design says any full-screen window does); heard speech is sent after a 2 s chance to cancel; the voice is picked from three samples once Lane D has made them.
