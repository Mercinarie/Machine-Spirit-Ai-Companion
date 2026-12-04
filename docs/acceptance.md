# Machine Spirit companion: acceptance

What was checked against the design's goals and anti-goals (Lane G), what was measured, and a short checklist you can run on your own PC after building. The numbers come from one Windows 11 gaming PC with a release build; yours will differ a little.

## Checklist for your own build (about 15 minutes)

Start `target\release\machine-spirit.exe` (a skull appears in the tray). Commands are run from the repo root in PowerShell. `$log` is `$env:LOCALAPPDATA\MachineSpirit\logs\core.log`.

Before you start: no game, and no full-screen window on the main monitor. Full screen on the main monitor counts as gaming (the companion goes quiet and stops listening); a full-screen video on another monitor does not.

| # | Do | Look for |
|---|---|---|
| 1 | `.\target\release\machine-spirit-say.exe --mood done "The test is complete."` | One pop-up, one spoken line, the caption slate matching it, gone after about 10 s. The command prints `{"ok":true,"state":"shown"}`. |
| 2 | Hold **Ctrl+Alt+M**, say "Machine Spirit, this is a voice test, please ignore it", release. Then do it again and press [Dismiss] within 2 s. | Listening pose and a brighter eye while held. Your words appear on the slate. The first one arrives in the bot's Home Chat as `[voice] …` about 2 s later; the second does not. |
| 3 | Run `(Select-String 'wake word heard' $log).Count`. Say "Machine Spirit" 10 times, waiting for the listening pose each time. Count again. | At least 9 more than before. Silent listens are not sent ("listening ended with nothing heard"). |
| 4 | `Start-Sleep 30; .\target\release\machine-spirit-say.exe --mood done "The game-time test is complete."; pwsh tools\measure.ps1 -State gaming -Seconds 150`, and within 30 s start a game. Quit it after a minute or two. | No pop-up and no sound in the game. After you quit, every gaming row says PASS, and about 20 s later one roundup ("While you were in battle: …") shows the test line. |
| 5 | Compare the game's frame counter with the companion running (step 4) and after `.\target\release\machine-spirit.exe --quit`. | The same within run-to-run noise. |
| 6 | Elevated PowerShell: `pwsh -File tools\firewall-test.ps1 -Block`; after an hour of normal use, `-Remove`. | Pop-ups, speech, the hotkey and the wake word all keep working with the companion blocked from the network. |
| 7 | Tray menu → **Start with Windows**, then reboot. | The tray skull appears by itself after logging in. |

If a step fails, the evidence is in `$log` and `guard.log` next to it.

## Results on the test PC

Some rows were run against `ms-orca-fake` (the Orca stand-in from `crates/ms-orca`) answering with hand-written rows, in an isolated settings folder; they are marked "fixture".

| Design point | Result | Evidence |
|---|---|---|
| Pops up with job updates | Pass (fixture) | A worker going working → completed gave one pop-up about 30 s later (up to 15 s for the poll plus the watcher's 20 s wait), one spoken line, a matching slate, gone 10 s after speech. |
| "Say" | Pass | `machine-spirit-say --mood needs-you --item 202 --detail "…" "…"` showed and spoke that exact line; the watcher's own line for the same item was then dropped. |
| Hidden when gaming | Pass | While gaming or paused only the core is alive: 0.05% of one core, about 30 MB, 0% GPU, no GPU memory, microphone closed, no Orca calls. The voice service is killed the moment gaming starts, and the companion comes back 20 s after the game leaves full screen. |
| Roundup | Pass | Lines said while paused or gaming come back as one roundup that lists them all. |
| No frame cost | By construction; measure with checklist 5 | While gaming the core holds no GPU context and the body window does not exist. |
| Hotkey and wake word | Send path proven; spoken checks are checklist 2-3 | Live `agent send` confirmed (`crates/ms-orca/tests/fixtures/send-accepted.json`, ids replaced); the send path is unit tested. Every wake is logged so false wakes can be counted. |
| No chatter | Pass | Unit tests cover the policy table, the 20 s rate limit, merging and say-beats-watcher. Polls with nothing changed give no pop-ups. |
| Nothing online | Pass | No companion process held a non-loopback network endpoint in any sample. The core has no HTTP client, the body's content security policy is `default-src 'self'`, and the voice service runs offline (a socket-blocking test proves it). |
| No babysitting | Pass | Killing the voice service: the core restarts it within a second. Killing the core: the guard restarts it within 2 s, with no orphaned voice process (job object). |

### Budget (`tools/measure.ps1`)

| State | Target | Measured | Result |
|---|---|---|---|
| Gaming (core only) | 0% GPU, no GPU memory, < 0.1% CPU, < 40 MB, mic closed, no orca calls | 0% / 0 MB / 0.05% / about 30 MB plus 9 MB for the guard / closed / 0 | Pass |
| Desktop, nothing showing | 0% GPU, < 2% of one core, < 350 MB total | Wake word on: 0% / 1.65% / 379 MB. Wake word off: 0% / 0.18% / 317 MB | Memory 29 MB over with the wake word on |
| Pop-up on screen | < 5% GPU, body < 300 MB; 30/60 fps caps, loop stopped when still | GPU about 0.2% average. Body 378 MB working set, of which about 195 MB is WebView2's fixed processes | Body memory over: WebView2's floor |

Notes on memory:

- The body window exists only around a pop-up: it is destroyed 2 minutes after the last one fades, at once when gaming or paused.
- The voice service is about 300 MB with Kokoro and the wake-word spotter loaded, and about 600 MB for the 60 s after speech-to-text is used.
- Levers if this is too much: turn the wake word off (saves about 60 MB), or load Kokoro on first use and drop it after some idle minutes (not done).

## Known limits

1. Desktop memory is a little over the 350 MB target with the wake word on (above).
2. The roundup says "While you were in battle" after a pause too.
3. `machine-spirit-say` must be on PATH for the skill to call it by name: add `target\release` to your user PATH, or give the bot the full path.
