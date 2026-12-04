# Machine Spirit desktop companion: design

Date: 2026-12-04 · Status: approved and built (the plan and later notes record what changed)

## Intent

Machine Spirit is the owner's chief-of-staff bot in Orca. It runs workers and tracks jobs as Items. The owner wants it to have a body on the desktop: a small animated 3D tech-priest that **pops up on screen to give progress updates on current jobs**, speaks them, and can be answered by voice. It should feel like a presence beside the owner's work, not another app to check.

It is the face and voice of the existing bot. It has **no AI of its own**: Machine Spirit in Orca stays the brain. The companion shows, speaks and listens.

## Goals (owner's words where marked)

1. **Pops up on screen and gives progress updates on current jobs** (owner).
2. **Stays hidden when gaming** (owner): no window, no sound, no GPU use, no listening.
3. **Looks like the chibi picture** (owner, `reference/machine-spirit-chibi.png`): red hood, one glowing cyan bionic eye, bone-white rebreather mask with vent grille, hoses to a cog-and-skull chest emblem. **No mouth.**
4. **Voice input by hotkey and by wake word** (owner: "both").
5. **A live 3D model**, made from the picture (owner picked this approach, then a test that came out usable with clean-up).
6. Speaks with a synthetic tech-priest voice, and shows the same words as a caption.
7. What the owner says goes to Machine Spirit's Orca chat as a message.

## Non-goals

- Phone support (the Orca app already covers the phone).
- A second assistant or agent framework (it would duplicate Orca).
- Lip sync. There is no mouth.
- Selling it. The look draws on Games Workshop's Warhammer 40,000, so it stays an unofficial, non-commercial fan project.

## Anti-goals (it fails if any of these happen, even if it works)

- It costs frame rate or 1% lows in games, or pops up or speaks mid-game.
- It chatters about routine events until the owner mutes it.
- The microphone audio, the picture or the model go to a cloud service without the owner choosing that.
- It needs the owner to babysit it (crashes, logins, manual restarts).

## Constraints

- A Windows 11 gaming PC with a modern GPU and a 1440p or 4K monitor. Blender 5.3 with a Blender MCP add-on for the clean-up.
- Local first and free by default: wake word, speech-to-text and text-to-speech run on the PC. ElevenLabs is an optional upgrade later.
- Orca is the only integration surface: read job state and send messages with the `orca` CLI (`orca bot item list`, `orca bot work list`, `orca agent send`). No Orca internals.
- No secrets in the repo; models, weights, renders and `.blend` exports stay out of git (Git LFS or a local assets folder, builder's call).
- System Python is 3.15; any Python part uses its own environment in the repo (managed with uv).

## Approaches considered

| | Approach | Trade-off |
|---|---|---|
| A | Animated 2D puppet of the picture (layers: hood, head, eye, mask, hoses) | Exact look, lightest, quickest; not really 3D, and the 118 px picture needs redrawing larger |
| **B (picked)** | **Real 3D model from the picture, cleaned and rigged in Blender, animated live in a see-through window** | Properly 3D and reactive (turns, bows, moods); most work; quality of the generated model was the risk |
| C | The same 3D model, but pre-rendered clips played back | Richest look, near-zero GPU; can only play clips made in advance |

The owner picked B. A throwaway test then answered its main risk (an earlier image-to-3D trial): Hunyuan3D-2, run locally, gives a strong front with real geometry for the lens dome, vent slots and hoses, but a thin side and junk texture on the back; estimated 8-12 hours of Blender clean-up to a rigged, glow-ready bust. TRELLIS gave a better back but soft detail; useful as a volume reference only.

## The design

### 1. The character

- **Start from the Hunyuan3D-2 mesh** from the test; use the TRELLIS mesh as a reference for body volume and the back.
- **Clean-up in Blender** (my call: an agent drives the owner's open Blender through the Blender MCP while the owner watches and steps in; the MCP's online generators, Hyper3D Rodin and online Hunyuan, stay off):
  - fix the side profile and rebuild the back of the hood with a plain red cloth texture;
  - make the **cyan eye** and the **mask vents** separate parts with emissive materials, so they can glow;
  - keep it a bust (head, hood, shoulders, chest emblem); no legs;
  - aim for about 15-30k triangles and one 2048 texture set (builder's call within that).
- **Rig:** bones for head (tilt, turn, nod), hood (soft follow), each hose (sway), and a body bob. The eye and vents are driven by the voice in code, not by bones.
- **Animations** (my call): idle breathing through the rebreather, an occasional eye refocus and blink of the shadowed eye, slide in from the corner, a small bow, "listening" (head up, eye brightens), and three moods for updates: done (nod), failed (head shake, eye flickers amber), needs you (leans in).

### 2. On screen

- A small borderless, **see-through, always-on-top window in the bottom-right** of the main monitor, about 360x420 px at 2560x1440, out of the way of taskbar and notifications (size and corner adjustable).
- When something arrives it slides in, plays the mood, **speaks one line**, shows the same line as a caption bubble under it with **[Reply 🎤]** and **[Dismiss]**, then fades out after about 10 seconds.
- Clicking the character or the caption shows the last few updates; right-click gives mute, wake word on/off, and quit.
- Starts with Windows, runs quietly in the background with a tray icon.

```
                                  ┌──────────────────────────┐
                                  │  [tech-priest bust,      │
                                  │   eye glowing as it      │
                                  │   speaks]                │
                                  │ "The 3D test is complete.│
                                  │  Praise the Omnissiah."  │
                                  │  [Reply 🎤]   [Dismiss]  │
                                  └──────────────────────────┘
```

### 3. What it announces

Two sources (my call):

1. **Watching Orca job state**: the companion reads `orca bot item list` and `orca bot work list` (JSON where offered) every ~15 s and announces changes: a worker finished or failed, an item moves to **Needs you**, an item is done. Routine noise (heartbeats, unchanged state, items moving back to In progress) stays quiet.
2. **A "say" command for Machine Spirit**: a small local command (e.g. `machine-spirit-say --mood done "..."`) so the bot itself can choose the exact line for things worth saying. Machine Spirit's own wording beats a generated summary.

Each spoken line is short (one sentence, about 15 words), in a light tech-priest voice ("The 3D test is complete. The Machine Spirit is pleased."), and names the work in plain words, never an item number alone.

### 4. Voice out

- Local text-to-speech (my call: Kokoro or Piper, builder picks the better-sounding one that runs on CPU), then a **vox filter**: band-limited, slightly metallic, light echo and crackle.
- The eye's brightness and the vents' glow follow the voice's loudness.
- Optional later: ElevenLabs voice, reading its key from an environment variable.

### 5. Voice in

- **Push-to-talk hotkey** (default Ctrl+Alt+M, changeable; my call, since the mouse side buttons are Back/Forward in browsers): hold, speak, release.
- **Wake word "Machine Spirit"**, local (e.g. openWakeWord with a custom phrase), switchable on and off; nothing leaves the PC before it fires.
- Speech-to-text on the PC (e.g. faster-whisper). The heard text shows in the caption, and is sent to Machine Spirit's Home Chat in Orca with `orca agent send` (find its id with `orca bot chats`). The reply comes back through the normal channels (and through "say" when the bot chooses).

### 6. Gaming mode

- It counts as gaming when a full-screen or borderless window covers the monitor, or a game from Steam, Battle.net, Epic, EA or Xbox is running (process list, builder's call how).
- While gaming: the window is hidden, rendering stops completely (not just transparent), audio and **both listening methods are off**.
- Updates queue. After the game closes, it pops up once with a roundup ("While you were in battle: 2 jobs finished, 1 needs your decision"); click for each.
- Nothing urgent breaks through: urgent alerts are for the phone, not the companion.

### 7. Performance budget

- Hidden: 0% GPU, negligible CPU.
- Idle on the desktop: low enough not to show in a game started right after; render at a capped rate (e.g. 30 fps idle, 60 while animating) and stop the render loop when nothing moves.
- Memory: a few hundred MB at most, including the voice models.

## Build order (my suggestion)

1. Character clean-up, rig and animations in Blender (exported as glTF).
2. Desktop window with the model, idle and pop-up animations, caption, tray.
3. Orca watcher, the "say" command, and voice out with the vox filter.
4. Voice in: hotkey first, then wake word.
5. Gaming mode and the roundup.

## Left to the builder

- App technology: anything that gives a per-pixel transparent, always-on-top window with real-time 3D on Windows and meets the performance budget (e.g. Godot 4, or Electron/Tauri with three.js), plus where the voice parts run (in-app or a small local Python service).
- Exact TTS, wake-word and speech-to-text libraries, within "local, free, good on a gaming PC".
- How assets are stored outside git.
- Exact detection of games and full-screen apps.
