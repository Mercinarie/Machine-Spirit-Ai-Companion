# Machine Spirit Ai Companion

**Made by [Mercinarie](https://github.com/Mercinarie). Free to use, change and share; please credit Mercinarie.**

A small 3D tech-priest that lives in a corner of your Windows desktop. It pops up to show and speak updates on your Orca jobs, you answer it by voice (hold a hotkey or say "Machine Spirit"), and it disappears completely while you are gaming.

<p align="center">
  <img src="docs/images/machine-spirit-three-quarter.png" alt="The Machine Spirit model: a hooded red tech-priest bust with a glowing cyan eye and a bone-white rebreather mask" width="320">
</p>

![The reference picture beside front, three-quarter, side and back renders of the finished model](docs/images/machine-spirit-turnaround.png)

## What it does

- **Shows and speaks job updates.** It watches an Orca bot's items and work (every 15 s) and announces the changes that matter: a worker completed or failed, an item needs you, an item is done. Each update is one short spoken line in a filtered tech-priest voice, with the same line on a caption slate under the character. Routine noise stays quiet.
- **Lets the bot speak for itself.** `machine-spirit-say` is a tiny command the bot (or you) can run to make the companion say an exact line. See [The say command](#the-say-command).
- **Voice in, by hotkey and wake word.** Hold **Ctrl+Alt+M** and speak, or say **"Machine Spirit"**. What it hears is transcribed on your PC and sent to the bot's Home Chat as a `[voice] …` message, after a 2-second chance to cancel.
- **Hides while gaming.** A full-screen window on the main monitor, a running Steam game, or a program started from a game folder (Steam, Xbox, Epic, Battle.net, EA, or folders you add) counts as gaming. Then the window is destroyed, the voice service is stopped and the microphone is closed: no rendering, no sound, no listening. Updates wait and come back as one roundup when you finish.
- **Nothing goes online.** Speech-to-text, the wake word and the voice all run locally on the CPU. The core has no HTTP client, the body has a strict content security policy and no CDN, WebView2's own background services (Microsoft-account profile fetch, configuration service, component updater, proxy auto-detection) are switched off for the body window, and there is no updater. The only downloads are the speech models, fetched once by `tools/assets.ps1 fetch`.

It has no AI of its own: the Orca bot is the brain, the companion is its face and voice.

## Requirements

### Needed to run

- Windows 10 or 11 with the WebView2 runtime (built in on Windows 11).
- [uv](https://docs.astral.sh/uv/), which runs the Python voice service (it fetches Python 3.12 by itself).
- Orca, the multi-agent IDE, with its `orca` CLI, with a bot to watch (default name `Machine Spirit`; change `bot_name` in the settings).
- A microphone for voice input (optional: everything else works without one).
- About 1 GB free for the speech models.

### Needed to build from source

Everything in [Needed to run](#needed-to-run), plus:

- [Rust](https://rustup.rs/) (stable, MSVC toolchain) and the Visual Studio C++ build tools.
- [Node.js](https://nodejs.org/) 22 or newer.

## Setup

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

Run `target\release\machine-spirit.exe`. A skull appears in the tray, and the character pops up for the first update. Leave the repo where it is: the companion finds the `voice/` folder beside or above the program.

To let the bot call `machine-spirit-say` by name, add `target\release` to your user PATH.

### Tests

```powershell
cargo test --workspace                         # core, watcher, say, gaming detector, voice client
cd app; npx vitest run; npm run build; cd ..   # the body
node --test tools/                             # the model checker
uv run --project voice pytest                  # the voice service (a few minutes)
```

`ms-say`'s pipe test talks to a real named pipe, so it fails while a companion is running; quit it first (`machine-spirit.exe --quit`).

## The tray menu

Left-click the tray icon to pause or resume. Right-click it (or the character) for:

| Item | What it does |
|---|---|
| Say something | Pops up with a random line from `app/src-tauri/resources/say-something.txt` |
| Pause for 1 hour / Pause until I resume | Goes quiet like gaming mode; a roundup follows on resume |
| Text only (no sound) | Pop-ups without speech |
| Mute (no pop-ups or sound) | Updates go to the history only |
| Wake word "Machine Spirit" | Turns the wake word on or off |
| Start with Windows | Runs at login |
| Position | Main monitor or second monitor; bottom left or bottom right |
| Quit | Ends the companion |

Click the character or its caption to see the last few updates. The same controls work from a shell: `machine-spirit.exe --pause`, `--pause-hour`, `--resume`, `--toggle-pause`, `--say-something`, `--quit`.

## The say command

```
machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] [--detail "<longer text>"] "<one line>"
```

```powershell
machine-spirit-say --mood done "The nightly build is complete. Praise the Omnissiah."
machine-spirit-say --mood needs-you --detail "Needed: pick 0.5 or 0.6" "Your decision is required: how sensitive should the wake word be?"
```

It prints the companion's answer (`{"ok":true,"state":"shown"}`, `queued-busy`, `queued-gaming`, `paused`, `muted`, or an error) and exits 0 when accepted, 2 on bad usage, 3 when the companion is not running, 4 when rejected. Passing `--item` or `--dispatch` makes your line replace the watcher's line about the same work. Full reference: [docs/say-command.md](docs/say-command.md). A ready-made skill telling an Orca bot when and how to use it is in [docs/machine-spirit-skill/SKILL.md](docs/machine-spirit-skill/SKILL.md).

## Settings

Settings live in `%LOCALAPPDATA%\MachineSpirit\config.toml` (made on first run), with `state.json` and rotating logs in `logs\` beside it. The tray changes most of them; edit the file for the rest and restart:

| Key | Default | Meaning |
|---|---|---|
| `monitor` | `"second"` | `"second"`, `"main"`, or a monitor name from the log (`'\\.\DISPLAY2'`) |
| `corner` | `"bottom-right"` | `bottom-right`, `bottom-left`, `top-right`, `top-left` |
| `size` | `1.0` | window size as a multiple of 360x420 (0.5 to 2.0) |
| `hold_seconds` | `10` | how long a pop-up stays |
| `hotkey` | `"Ctrl+Alt+M"` | push-to-talk |
| `wake_word`, `wake_phrase` | `true`, `"Machine Spirit"` | the wake word and its phrase |
| `mute`, `text_only`, `paused` | `false` | as in the tray |
| `voice` | `""` (`magos-deep-3`) | `cogitator`, `magos`, `servitor`, `magos-deep-1` to `magos-deep-4` |
| `poll_seconds` | `15` | how often Orca is read |
| `bot_name` | `"Machine Spirit"` | the Orca bot to watch and to send speech to |
| `orca_exe` | `""` (found on PATH) | path to `orca.exe` |
| `extra_game_folders` | `[]` | more folders whose programs count as games |
| `ignore_programs` | `[]` | programs that never count as games, e.g. `"wallpaper64.exe"` |
| `uv`, `voice_project` | found automatically | where `uv` and the `voice/` folder are |

A `say-something.txt` in the same folder replaces the built-in "Say something" lines.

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
app/src-tauri/           the Tauri 2 core: tray, queue, windows, settings
app/src/                 the body: three.js scene, caption slate
voice/                   Python voice service: Kokoro, vox filter, faster-whisper, sherpa-onnx
blender/                 the bpy scripts that cleaned, rigged and animated the model
tools/                   assets.ps1, check-model.mjs, measure.ps1, firewall-test.ps1
docs/                    design, build plan, contracts, acceptance
```

Design and plan: [docs/superpowers/specs/](docs/superpowers/specs/2026-12-04-machine-spirit-companion-design.md), [docs/superpowers/plans/](docs/superpowers/plans/2026-12-04-machine-spirit-companion-plan.md). Measurements: [docs/acceptance.md](docs/acceptance.md). Voice details: [voice/README.md](voice/README.md). Gaming detection: [crates/ms-gaming/README.md](crates/ms-gaming/README.md).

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
- **Rendering and app:** [three.js](https://threejs.org/) and [Tauri](https://tauri.app/).
