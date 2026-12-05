# Machine Spirit Ai Companion

**Made by [Mercinarie](https://github.com/Mercinarie). Free to use, change and share; please credit Mercinarie.**

A small 3D tech-priest that lives in a corner of your Windows desktop. Talk to it (hold a hotkey or say "Machine Spirit") or type to it in a chat panel, and it answers by itself. It sets timers and reminders, tells you about your PC, and keeps a short note of what you were working on between days. If you use Orca, it also shows and speaks updates on your Orca jobs. It disappears completely while you are gaming.

<p align="center">
  <img src="docs/images/machine-spirit-three-quarter.png" alt="The Machine Spirit model: a hooded red tech-priest bust with a glowing cyan eye and a bone-white rebreather mask" width="320">
</p>

![The reference picture beside front, three-quarter, side and back renders of the finished model](docs/images/machine-spirit-turnaround.png)

## What it does

- **Answers by itself.** Ask by voice or by typing. The answer streams onto its caption slate and it speaks it a sentence at a time. Its mind is your own Claude Code, run headless on your Claude plan login, so a turn uses the plan's limits and is not billed per token. See [The brain](#the-brain).
- **Never struck dumb.** When Claude cannot answer (no network, the plan's limits spent, or **Local only** switched on), a small local model on your graphics card takes over, marked "(local)". It is an optional download, loaded only on the desktop, and killed the moment a game starts.
- **Useful with no model at all.** Timers, reminders, the time and date, and spoken controls ("mute", "pause for an hour", "say that again", "what did I miss") are answered at once by built-in rules, offline. Questions about the PC (memory, processor, disks, graphics card, uptime, network) get a block of plain facts read from Windows.
- **Type to it.** A chat panel opens beside the character, in the same dark, brass and red look. Use it when there is no microphone or no sound.
- **Voice in, by hotkey and wake word.** Hold **Ctrl+Alt+M** and speak, or say **"Machine Spirit"**. Speech is turned into text on your PC.
- **Orca is a plug-in.** When Orca, the multi-agent IDE, is running, it watches an Orca bot's items and work and announces the changes that matter: a worker completed or failed, an item needs you, an item is done. "Tell Orca ..." forwards what you say to the bot's Home Chat. Without Orca nothing is missing and nothing polls.
- **Lets other programs speak through it.** `machine-spirit-say` is a tiny command any local program (or an Orca bot) can run to make the companion say an exact line. See [The say command](#the-say-command).
- **Hides while gaming.** A full-screen window on the main monitor, a running Steam game, or a program started from a game folder (Steam, Xbox, Epic, Battle.net, EA, or folders you add) counts as gaming. Then its windows are destroyed, the voice service and the local model are stopped and the microphone is closed: no rendering, no sound, no listening, no graphics memory. A reminder that comes due plays only a short chime. Updates wait and come back as one roundup when you finish.
- **Little goes online, and you can see what.** Only Claude Code talks to the internet, and only with what you ask (see [Privacy](#privacy)). Speech-to-text, the wake word, the voice and the local model run on your PC. Turn on **Local only** and nothing goes to Anthropic at all.

## Requirements

### Needed to run

- Windows 10 or 11 with the WebView2 runtime (built in on Windows 11; the installer fetches it if missing).
- About 1.1 GB free for the installed app with its voice runtime and speech models.
- For answers from Claude: [Claude Code](https://code.claude.com/), installed and signed in with your Claude plan (`claude auth status` should say `"authMethod": "claude.ai"`). Without it, the rules and the local model still answer.
- Optional: a graphics card with about 6 GB of free memory and a Vulkan driver, and 5.1 GB of disk, for the local model.
- Optional: Orca with its `orca` CLI and a bot to watch (default name `Machine Spirit`).
- Optional: a microphone. Without one, type to it.

### Needed to build from source

Everything in [Needed to run](#needed-to-run), plus:

- [Rust](https://rustup.rs/) (stable, MSVC toolchain) and the Visual Studio C++ build tools.
- [Node.js](https://nodejs.org/) 22 or newer.
- [uv](https://docs.astral.sh/uv/), which runs the Python voice service from the repo (it fetches Python 3.12 by itself).
- About 1 GB free for the speech models in `assets/`.

## Install

`pwsh tools/release.ps1` builds one setup file for Windows: `target/release/bundle/nsis/Machine Spirit_0.1.0_x64-setup.exe`, about 600 MB. It installs for you alone, with no administrator rights, and carries everything the companion runs on (Python 3.12 with the voice service's packages, the voice models and the Visual C++ runtime), so a clean PC needs nothing else first. Claude Code is not bundled: it is Anthropic's program, it holds your login and updates itself.

- **Where things go.** The program goes in `%LOCALAPPDATA%\Machine Spirit\` with a Start menu entry. `bin\` is put on your PATH, so `machine-spirit-say` works by name in a new terminal. Your data lives in `%LOCALAPPDATA%\MachineSpirit\` (settings, memory, reminders, models), and no install or upgrade touches it.
- **First start.** It says hello with the talk and chat keys, then checks once per version for what a fresh PC may lack (WebView2, Claude Code signed in, a microphone the desktop apps may use) and says what to do.
- **Start with Windows** is on by default (tray > **Start with Windows**).
- **Updates.** Run the new setup file over the old one. Nothing updates by itself and nothing checks online.
- **Uninstall** from Settings > Apps > Installed apps > Machine Spirit. It removes the program, its Start menu, PATH and start-up entries, and asks whether to delete your data as well.
- **Not code-signed**, so Windows SmartScreen warns the first time: click **More info**, then **Run anyway**.
- **Trying an installer without touching your own copy:** `pwsh tools/release.ps1 -Identity test` builds "Machine Spirit Install Test", with its own name, program, install folder, start-up entry and data folder.

`tools/release.ps1` fails the build if any program file imports a DLL that is neither in the installer nor part of Windows (`tools/dll-audit.py`).

## Setup from source

```powershell
git clone https://github.com/Mercinarie/Machine-Spirit-Ai-Companion.git
cd Machine-Spirit-Ai-Companion
git config core.hooksPath .githooks            # optional: keeps big binaries out of your commits

pwsh tools/assets.ps1 fetch                    # downloads the speech models (about 625 MB, once) and checks their hashes
uv sync --project voice                        # makes voice/.venv

cd app
npm ci
npx tauri build --no-bundle                    # builds the body and target/release/machine-spirit.exe
cd ..
cargo build --release -p ms-say                # target/release/machine-spirit-say.exe
```

Run `target\release\machine-spirit.exe`. A skull appears in the tray and the character says hello. Leave the repo where it is: the companion finds the `voice/` folder beside or above the program.

To let other programs call `machine-spirit-say` by name, add `target\release` to your user PATH.

### Tests

```powershell
cargo test --workspace                                # core, brain, PC facts, watcher, say, gaming detector, voice client
cargo test -p machine-spirit --no-default-features    # the companion built with no Orca code at all
cd app; npx vitest run; npm run build; cd ..          # the body and the chat panel
node --test tools/                                    # the model checker
uv run --project voice pytest                         # the voice service (a few minutes)
```

`ms-say`'s pipe test talks to a real named pipe, so it fails while a companion is running; quit it first (`machine-spirit.exe --quit`).

## The brain

What you say or type goes to its own mind first, Orca running or not. Hold the talk key (or say the wake word), ask, let go: the answer appears on the slate as it arrives and it is spoken a sentence at a time (at most about 600 characters aloud; the rest is only shown). Pressing the talk key or saying the wake word while it answers stops it and listens; [Dismiss] stops it. A game or a pause stops the answer at once. From a terminal: `machine-spirit.exe --ask "what is seventeen times three"`.

- **How it reaches Claude.** It runs Claude Code in headless mode (`claude -p`) with your plan login. Each turn uses Haiku at low effort, no tools, Claude Code's safe mode (none of your hooks, skills, plug-ins or MCP servers), no saved session, an empty working folder, and an environment with `ANTHROPIC_*`, `CLAUDE_CONFIG_DIR`, `CLAUDECODE`/`CLAUDE_CODE_*` and `ORCA_*` removed. Every turn checks that the run is on the plan login and stops before using a word if it is not, so a stray API key never turns into a bill (`crates/ms-brain/src/claude.rs`).
- **Cost of a turn**, measured on the test PC: about 1,000 to 1,350 tokens, first word 1.5 to 3.3 s after the question, its voice starting 1.8 to 3.1 s after it.
- **When it fails** it says so in one line: not installed, not signed in, signed in with a key instead of the plan (stopped before any cost), spent until a given time, not answering.
- **The router** (`crates/ms-brain/src/router.rs`) tries the lanes in `[lanes] order` (`["claude", "local"]`) and moves down on a failure, but only before the first word. A **share guard** sends questions to the local model once the plan's five-hour window passes 80% or the week passes 90%, so your own work keeps the rest. A spent or silent lane rests until its reset time, then is tried again by itself. The first local answer of a fallback says why, once ("My link to Claude is spent until 15:40. I am on local thought until then.").
- **The local model** is downloaded only when you choose tray > Brain > **Get the local model (5.1 GB download)…**: `tools/local-model.ps1` fetches llama.cpp's server (Vulkan build) and Qwen3 8B at 4 bits, checks each file's size and SHA-256 against `tools/local-model.manifest.json`, and puts them in `%LOCALAPPDATA%\MachineSpirit\runtime\llama\` and `models\local\`. It loads only when a question falls to it, only on the desktop, runs at below-normal priority in a kill-on-close job object, listens only on 127.0.0.1 with a one-time key, and is unloaded after 3 idle minutes. Going away kills it and waits until its process is gone, which frees its graphics memory (171 ms after a game started, on the test PC with an RTX 5080).
- **Memory**, in `%LOCALAPPDATA%\MachineSpirit\brain`: `persona.md` (who it is; edit it, yours wins), `conversation.jsonl` (the last 40 exchanges or 30 days), `carry-note.md` (at most 1,200 characters of lasting facts and open threads, rewritten by one small Haiku call after a conversation goes quiet), `reminders.json`, and `ledger.jsonl` (per turn: lane, model, tokens, timings and plan usage, never the words). Tray > **Forget everything** wipes the conversation and the carry note.

## Useful by itself

- **Answered with no model.** "Set a timer for two minutes", "remind me to call mum at 5", "remind me tomorrow at 9 to email the bank", "what timers do I have", "cancel the timer", "what time is it", "what's the date", "mute", "pause for an hour", "stop", "say that again", "what did I miss". It always reads back what it set. Harder times ("the Friday after next") go to one small Haiku call.
- **When they fire**: on the desktop, a short chime and the line on the slate, spoken. During a game or a pause, only the chime; the words wait for the roundup. Reminders survive a restart; one that came due while it was off fires shortly after the next start.
- **Answers about the PC.** When a question mentions the PC, it reads a status block first: processor load and the busiest programs, memory, the graphics card (`nvidia-smi` where present), free space on each disk, uptime, whether the internet is reachable, the monitors, whether a game is running, and its own state. It needs no administrator rights and runs only when asked. `cargo run -p ms-pc --bin ms-pc-probe` prints it.

## The chat panel

Open it from tray > **Chat**, the right-click menu, a click on the character, the chat key (**Ctrl+Alt+Space**) or `machine-spirit.exe --chat`. Esc, the ✕ or the chat key close it.

- It opens beside the character on the side of the monitor with more room and follows it while docked. Drag it by its red title bar and it stays where you put it (remembered per monitor); ⇲ docks it again. Resize it from its edges.
- Enter sends, Shift+Enter makes a new line, Stop cuts an answer short. Typed questions get text answers unless **Speak replies** is ticked. Each answer is labelled with the lane that gave it: "Claude · haiku", "Local · <model>" or "Rules · no model". Past updates appear in line.
- "/orca ..." or "tell Orca ..." forwards to Orca's Home Chat, marked `[typed]`.
- It is a second WebView2 window, so it is destroyed, not hidden: when you close it, after 10 minutes unused, and whenever a game starts or you pause.
- It has the body's content security policy and offline WebView2 switches, shows answers as text (never as HTML), and may call only its own commands (`capabilities/chat.json`).

Every window takes its colours from `app/src/theme.css`; a test fails the build if another stylesheet holds a colour.

## Orca is a plug-in

The tray line "Orca: connected" (or "not running", "not found", "off") opens an **Auto / On / Off** switch (`[orca] enabled`).

- **Auto** (the default) finds `orca.exe` in the setting, on PATH or in Orca's install folder. When it is missing, or Orca is not running, it makes no Orca calls and looks again once a minute. When Orca is running and reachable, it polls every 15 s and announces changes.
- **On** polls whenever `orca.exe` is there. **Off** makes no Orca calls at all.
- A sentence that starts with "tell Orca ..." goes to the bot's Home Chat (marked `[voice]`), after a 2-second chance to cancel. When Orca is off or not running it says so and nothing is sent.
- Everything Orca is behind `app/src-tauri/src/plugins/` and the `orca` cargo feature (on by default). `cargo test -p machine-spirit --no-default-features` builds and tests the companion without it.

## The tray menu

Left-click the tray icon to pause or resume. Right-click it (or the character) for:

| Item | What it does |
|---|---|
| Chat | Opens the chat panel |
| Say something | Pops up with a random line from `app/src-tauri/resources/say-something.txt` |
| Pause for 1 hour / Pause until I resume | Goes quiet like gaming mode; a roundup follows on resume |
| Text only (no sound) | Pop-ups and answers without speech |
| Mute (no pop-ups or sound) | Updates go to the history only |
| Wake word "Machine Spirit" | Turns the wake word on or off |
| Local only (nothing to Claude) | No questions, carry note rewrites or reminder-time calls go to Claude; the rules and the local model still answer |
| Start with Windows | Runs at login |
| Position | Snap back to corner; main monitor or second monitor; bottom left or bottom right |
| Forget everything | Wipes the conversation and the carry note (timers and reminders stay) |
| Brain: … | Which brain is answering; the plan's last usage reading; get or unload the local model |
| Orca: … | Orca's state and its Auto / On / Off switch |
| Quit | Ends the companion |

If another program holds the talk key, it says so once and the menu starts with a "Talk key ... is taken" item that opens `config.toml`.

Drag the character to move it anywhere on any monitor; while the pointer is on it, brass grips in its corners resize it. The spot and size are remembered per monitor. The same controls work from a shell: `machine-spirit.exe --pause`, `--pause-hour`, `--resume`, `--toggle-pause`, `--say-something`, `--chat`, `--ask "<question>"`, `--quit`.

## The say command

```
machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] [--detail "<longer text>"] "<one line>"
```

```powershell
machine-spirit-say --mood done "The nightly build is complete. Praise the Omnissiah."
machine-spirit-say --mood needs-you --detail "Needed: pick 0.5 or 0.6" "Your decision is required: how sensitive should the wake word be?"
```

It prints the companion's answer (`{"ok":true,"state":"shown"}`, `queued-busy`, `queued-gaming`, `paused`, `muted`, or an error) and exits 0 when accepted, 2 on bad usage, 3 when the companion is not running, 4 when rejected. Passing `--item` or `--dispatch` makes your line replace the Orca watcher's line about the same work. Say lines are always shown and spoken as written, never passed to the brain. Full reference: [docs/say-command.md](docs/say-command.md). A ready-made skill telling an Orca bot when and how to use it is in [docs/machine-spirit-skill/SKILL.md](docs/machine-spirit-skill/SKILL.md).

## Settings

Settings live in `%LOCALAPPDATA%\MachineSpirit\config.toml` (made on first run), with `state.json` and rotating logs in `logs\` beside it. The tray changes most of them; quit the companion, edit the file for the rest, and start it again:

| Key | Default | Meaning |
|---|---|---|
| `monitor` | `"second"` | `"second"`, `"main"`, or a monitor name from the log (`'\\.\DISPLAY2'`) |
| `corner` | `"bottom-right"` | `bottom-right`, `bottom-left`, `top-right`, `top-left` |
| `size` | `1.0` | window size as a multiple of 360x420 (0.5 to 2.0) |
| `hold_seconds` | `10` | how long a pop-up stays |
| `hotkey` | `"Ctrl+Alt+M"` | push-to-talk (`Backquote`, `F9`, `ScrollLock` and `Pause` are keys games rarely use) |
| `wake_word`, `wake_phrase` | `true`, `"Machine Spirit"` | the wake word and its phrase |
| `mute`, `text_only`, `paused` | `false` | as in the tray |
| `voice` | `""` (`magos-deep-3`) | `cogitator`, `magos`, `servitor`, `magos-deep-1` to `magos-deep-4` |
| `extra_game_folders` | `[]` | more folders whose programs count as games |
| `ignore_programs` | `[]` | programs that never count as games, e.g. `"wallpaper64.exe"` |
| `uv`, `voice_project` | found automatically | where `uv` and the `voice/` folder are (from source) |
| `[brain]` `enabled` | `true` | off sends what you say to Orca's Home Chat instead |
| `[brain]` `claude_exe`, `claude_config_dir` | `""` | where Claude Code is, and which Claude Code profile's login to use (empty: the defaults) |
| `[brain]` `model`, `effort`, `first_word_seconds` | `"haiku"`, `"low"`, `20` | the model, its effort, and how long to wait for a first word |
| `[lanes]` `order` | `["claude", "local"]` | which brains to try, in order |
| `[lanes]` `five_hour_share`, `seven_day_share` | `0.8`, `0.9` | the share guard |
| `[lanes.local]` `model`, `context`, `max_tokens`, `idle_minutes`, `below_normal` | default model, `8192`, `400`, `3`, `true` | the local model |
| `[assistant]` `local_only`, `chime`, `status_block`, `carry_note` | `false`, `true`, `true`, `true` | as in the tray, and the parts of "useful by itself" |
| `[chat]` `hotkey`, `speak_replies` | `"Ctrl+Alt+Space"`, `false` | the chat panel |
| `[orca]` `enabled`, `bot_name`, `orca_exe`, `poll_seconds` | `"auto"`, `"Machine Spirit"`, `""`, `15` | the Orca plug-in |

Beside `config.toml`: a `say-something.txt` replaces the built-in "Say something" lines, and `pronounce.toml` says how words are spoken (`DLSS = "D L S S"`). Numbers, percentages and times are read as words; code, paths and URLs are never changed, and the caption shows the line as written.

## Privacy

With the brain on, what you ask goes to Anthropic through Claude Code, the only program of the companion's that goes online: your question as text, the recent conversation, the carry note, the time, and, when a question is about the PC, the status block (program names and hardware figures, no file contents). Your microphone's sound never does: speech is turned into text on your PC.

- Anything that looks like a key, token or password (`sk-...`, `ghp_...`, `Bearer ...`, `password=...`, long hex or base64) is replaced before a question is sent, before it is written to `conversation.jsonl`, and before an answer is shown or spoken (`app/src-tauri/src/redact.rs`), and it says once that it removed it. The wake name is cut from the start of what was heard.
- Logs record sizes and timings, never the words.
- Answers from the local model never leave your PC: it is reached on 127.0.0.1 only, and the one time anything is fetched for it is the download you agree to.
- **Local only** sends nothing to Anthropic. `[brain] enabled = false` sends nothing except what you address to Orca.
- The core has no internet client (the only HTTP it speaks is to the local model on 127.0.0.1), the body and chat panel have no CDN (three.js is bundled from npm) and a strict content security policy, and there is no updater. WebView2's own background services (Microsoft-account profile fetch, configuration service, component updater, proxy auto-detection) are switched off for both windows (`BROWSER_ARGS` in `app/src-tauri/src/body_window.rs`). The speech models are fetched once by `tools/assets.ps1 fetch`, or come in the installer.

## Use your own character

The body loads `app/public/model/machine-spirit.glb` (any glTF 2.0 binary). To swap in your own:

1. Export a `.glb` from Blender or any tool. Facing +Z (−Y in Blender), origin at the centre of the base; the body scales it to fit.
2. Put it in `assets/model/machine-spirit.glb` and run `pwsh tools/assets.ps1 sync`, or copy it straight over `app/public/model/machine-spirit.glb`.
3. Optionally check it: `node tools/check-model.mjs app/public/model/machine-spirit.glb`.
4. Rebuild (`cd app; npx tauri build --no-bundle`): the model is embedded in the program.

Anything the file lacks falls back to code, so a plain static mesh works. To get the full effect, add any of these:

| In the file | Used for |
|---|---|
| A mesh named `Eye` (or material `M_EyeGlow`) with an emissive material | the glowing eye that follows the voice |
| A mesh named `Vents` (or material `M_VentGlow`) | the softer glow of the mask vents |
| A bone named `head` | head turns and nods while talking |
| Animation clips `idle`, `eye_refocus`, `blink`, `bow`, `listening`, `done`, `failed`, `needs_you` | moods and idle motion; missing clips use code motions |

The contract is in [docs/superpowers/plans/](docs/superpowers/plans/2026-12-04-machine-spirit-companion-plan.md) (section 2.6). `dev.html` (run `npm run dev` in `app/`, then open `http://127.0.0.1:1420/dev.html?model=/model/your.glb`) previews a model with buttons for every mood.

## How it is built

```
crates/ms-protocol/      shared message types
crates/ms-orca/          Orca watcher, announce policy and sender (runs the orca CLI, no shell)
crates/ms-say/           machine-spirit-say and the named-pipe server
crates/ms-gaming/        gaming detector and its probe
crates/ms-voice-client/  starts and talks to the voice service
crates/ms-brain/         the brain: Claude Code headless, the local model, the router, memory, the carry note
crates/ms-pc/            facts about the PC for the status block, the reminder chime, local time
app/src-tauri/           the Tauri 2 core: tray, queue, windows, rules, reminders, chat panel, plug-ins, settings
app/src/                 the body (three.js scene, caption slate), the chat panel and the shared theme
voice/                   Python voice service: Kokoro, vox filter, faster-whisper, sherpa-onnx
blender/                 the bpy scripts that cleaned, rigged and animated the model
tools/                   assets.ps1, check-model.mjs, measure.ps1, firewall-test.ps1, local-model.ps1, release.ps1
docs/                    design, build plan, standalone plan, contracts, acceptance
```

Design and plans: [docs/superpowers/specs/](docs/superpowers/specs/2026-12-04-machine-spirit-companion-design.md), [docs/superpowers/plans/](docs/superpowers/plans/2026-12-04-machine-spirit-companion-plan.md), and the standalone app's plan, [docs/standalone-plan.md](docs/standalone-plan.md). Measurements: [docs/acceptance.md](docs/acceptance.md). Voice details: [voice/README.md](voice/README.md). Gaming detection: [crates/ms-gaming/README.md](crates/ms-gaming/README.md).

## Licence

- **Code:** MIT, see [LICENSE](LICENSE). The MIT licence covers the code only.
- **Picture and model** (`reference/machine-spirit-chibi.png`, `app/public/model/machine-spirit.glb`, `docs/images/`): CC BY 4.0, credit Mercinarie, see [ASSETS-LICENSE.md](ASSETS-LICENSE.md). The model is also subject to the Tencent Hunyuan 3D 2.0 Community License terms in the credits below.

## Disclaimer

This is an unofficial, non-commercial fan project. It is not affiliated with, endorsed by or sponsored by Games Workshop. Warhammer 40,000, Adeptus Mechanicus and related names are trademarks of Games Workshop Ltd, used here without permission and with no challenge to their status intended.

## Credits

- **The 3D model** was generated from the reference picture with [Tencent Hunyuan3D-2](https://github.com/Tencent-Hunyuan/Hunyuan3D-2), with part of the back of the cloak taken from a [Microsoft TRELLIS](https://github.com/microsoft/TRELLIS) mesh of the same picture, then cleaned, rigged and animated in [Blender](https://www.blender.org/) (scripts in `blender/`). Hunyuan3D-2 is under the Tencent Hunyuan 3D 2.0 Community License: among its terms, it does not apply in the European Union, the United Kingdom or South Korea, so the model may not be used there, and outputs may not be used to train or improve other AI models.
- **Voice:** [Kokoro](https://huggingface.co/hexgrad/Kokoro-82M) through [kokoro-onnx](https://github.com/thewh1teagle/kokoro-onnx).
- **Speech-to-text:** [faster-whisper](https://github.com/SYSTRAN/faster-whisper).
- **Wake word and end-of-speech:** [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), with [Silero VAD](https://github.com/snakers4/silero-vad).
- **Local model:** [llama.cpp](https://github.com/ggml-org/llama.cpp) running [Qwen3](https://huggingface.co/Qwen) (downloaded only on request).
- **Rendering and app:** [three.js](https://threejs.org/) and [Tauri](https://tauri.app/).
