# Machine Spirit as its own app: plan

Date: 2026-12-05 · Status: plan, for approval · No code has been changed.

## Summary

Today the companion is a face and a voice for Orca: it has no mind of its own, and without Orca it can only say what scripts tell it to. This plan gives it a brain, so it works by itself, and turns Orca into an optional plug-in. The brain is Claude, reached by running the Claude Code program that is already on the test PC in its headless mode, signed in with the Max plan, so there is no extra bill. I ran this on the PC today: a short answer starts arriving in about a second and costs about 1,100 tokens of overhead. When Claude can't be reached or the plan's limits are spent, a small local model takes over for plain chat; it is only ever loaded on the desktop and is killed the moment a game starts. You can talk to it or type to it in a small chat panel that opens beside the character. It remembers the recent conversation and a short "carry note" between restarts, sets timers and reminders, and can answer questions about the PC. Later steps let it look at files and the web, then make changes with your approval for each one, and package it all in a Windows installer. When Orca is running, it still announces Orca work and still accepts `machine-spirit-say`; when Orca is absent, nothing is missing.

## Milestones

Effort is rough days of focused work for one worker. Each milestone leaves a working companion.

| # | Name | What you get | How you'll know it works | Effort |
|---|---|---|---|---|
| 1 | **It answers** (smallest standalone version) | Hold the talk key or say the wake word, ask something, and he answers: the words appear on the slate as they arrive and he speaks them. Works with Orca closed. Remembers the last few exchanges, including after a restart. | With Orca not running: ask "what is seventeen times three" and hear the answer start within about 3.5 s of letting go of the key. Ask a follow-up that needs the first answer. Start a game mid-answer: he stops and vanishes. | 3-4 |
| 2 | **Orca is a plug-in** | Orca support moves behind one switch (Auto / On / Off). Auto finds Orca by itself. With Orca absent there are no Orca calls and no Orca errors. Saying "tell Orca ..." forwards to the Home Chat as before. | Rename `orca.exe` away: no Orca lines in the log beyond one, nothing polls. Put it back: Orca announcements return within a minute. A build made without the Orca code passes every test. | 1.5 |
| 3 | **Type to it** | A chat panel beside the character, in the shared yellow, red and dark theme: type a question, read the streamed answer, scroll back through the conversation and past announcements. | Open it from the tray or the character. It appears next to wherever he sits, on the side with room. Drag him: the panel follows. Works with sound muted. | 3 |
| 4 | **Useful by itself** | Timers and reminders, answers about the PC (memory, disk, graphics card, what is running), spoken controls ("mute", "pause for an hour", "what did I miss"), the carry note, and "Forget everything". | "Set a timer for two minutes" fires on time with no model call. Quit and restart: a reminder set before still fires, and he still knows what you were talking about yesterday. | 3-4 |
| 5 | **Never struck dumb** | The local model as fallback, and proper handling of plan limits: back off, switch to local, tell you once, switch back by itself. The tray shows which brain is in use. | Pull the network cable: the next answer comes from the local model with a "local" mark. Start a game while it is loaded: graphics memory is released within 3 s. | 3 |
| 6 | **Installer** | One setup file for Windows. First run downloads the voice models (and the local model if wanted), checks Claude Code is signed in, and puts `machine-spirit-say` on the PATH. | Install on a clean Windows user account with no repo, no Rust, no Node: he starts, speaks and answers. Uninstall leaves nothing behind unless you keep your data. | 3-4 |
| 7 | **Tools: look** | He can read files in folders you list, or search the web, to answer a question. He cannot change anything. | "What's in my newest log in this folder?" gives a right answer. Ask him to delete a file: he says he can't in this mode, and nothing is deleted. | 2-3 |
| 8 | **Tools: act, with approval** | He can run commands and edit files, one approved action at a time. Each shows the exact command or change with Approve and Deny. | Ask him to rename a test file: an approval card appears, nothing happens until you click, Deny leaves the file alone, and every action is in the audit log. | 3-4 |
| 9 | **Second Claude lane** (optional) | Uses the $100 of monthly API credit that the Max plan includes, through an API key, with a ledger and caps. Keeps him on Claude when the plan's limits are spent by other work. | The ledger shows each turn's cost. Set the cap to $0.01: the next turn falls back and he tells you once. | 1.5-2 |

After milestones 1 and 2, milestones 3, 4 and 5 touch different parts of the code and can be built in parallel by three workers. In total: about 24-29 days of work, less on the calendar with parallel workers.

**Decisions needed from you** are in [section 9](#9-risks-and-open-questions). The one that shapes milestone 1 is where speech goes when Orca is running.

---

## 1. Architecture

### Where things stand today

The repo is a Tauri 2 app with a small Rust core that is always on, a see-through WebView2 window (the body) that exists only around a pop-up, a Python voice service (Kokoro, faster-whisper, the wake word) that the core starts and kills, a gaming detector, and the `machine-spirit-say` named pipe. The core is a plain state machine (`app/src-tauri/src/core.rs`): inputs in, effects out, no window code, well tested. Orca is tied in at exactly three points:

| Tie | Where | What it does |
|---|---|---|
| Watcher | `shell.rs::start_watcher`, `crates/ms-orca` | Runs `orca.exe bot item list` and `bot work list` every 15 s and announces changes |
| Sender | `Effect::Send` in `core.rs`, `ms_orca::Sender` | Sends heard speech to the Home Chat as `[voice] ...` |
| State and settings | `settings.rs` | `state.json` holds an Orca snapshot; `bot_name`, `orca_exe` and `poll_seconds` are top-level settings |

The say pipe (`crates/ms-say`) is not Orca code. Any local program can use it. It stays in the core and stays on.

The good news is that the core's shape already fits a brain. "Heard text, wait, hand it to something, show what comes back" is the existing talk path. The brain replaces the Orca sender as the default destination.

### The brain module

A new crate, `crates/ms-brain`, with no window code and no Tauri, tested the same way as `ms-orca` (a fake stands in for the real program).

```
core (state machine)
  └─ Effect::Ask { turn_id, text, origin }          origin: voice | typed
        └─ brain router ── picks a lane, falls back ──┐
              ├─ Claude lane A: claude.exe, plan login          (milestone 1)
              ├─ Claude lane B: claude.exe, API key             (milestone 9, optional)
              └─ Local lane:    llama-server child, loopback    (milestone 5)
        ◀─ BrainEvent: Started · Delta(text) · Usage · Limit(resets_at) · NeedApproval · Done · Failed
```

- **One interface.** Each provider takes a turn request (persona, carry note, status block, recent turns, the new message, the tool tier) and sends back the same stream of events. The core never knows which one answered, apart from a label to show.
- **One Claude provider, two sign-ins.** Both Claude lanes run the same `claude.exe` and read the same output. They differ only in how the child process is signed in. That keeps one code path and means the core still contains no internet client of its own: the only program that talks to the internet is Anthropic's.
- **The router** tries lanes in the order set in settings and moves down on failure. It falls back only before the first word of an answer. If a lane fails mid-answer, he keeps what was said and adds a short note; he does not start again in a different voice.
- **Cancel** kills the child process. The child runs in a kill-on-close job object, the same way the voice service does today, so nothing is left behind if the core dies.

### How a turn flows

Voice turn:

1. Talk key or wake word, as today. The voice service records and transcribes.
2. The other worker's changes apply here: the wake name is stripped and secrets are redacted.
3. **Fast path.** A small rule matcher in the core checks for things that need no model: timers, reminders, the time, "mute", "pause", "stop", "what did I miss". These are answered at once, offline, for zero tokens (milestone 4).
4. Otherwise the core emits `Effect::Ask`. The 2-second cancel window that exists today is kept only for text being forwarded to Orca, because a sent message can't be recalled. A brain turn can be stopped at any moment, so it starts at once.
5. The router starts the turn. The body shows a "thinking" pose.
6. Text arrives in small pieces. Two things happen to each piece (see below).
7. When the answer ends, the exchange is written to memory, usage goes to the ledger, and the slate holds for the usual time and fades.

Typed turn: the same from step 3, starting from the chat panel's input box. Typed turns are silent by default (text only) with a "speak replies" toggle; voice turns are spoken.

Pressing the talk key or saying the wake word while he is answering stops the speech, cancels the turn and starts listening (barge-in). Dismiss does the same without listening. While a conversation is going on, Orca announcements and say lines wait in the queue as they do today during a talk, then show.

Going away (a game starts, or you pause him) cancels any turn in progress, kills the child, and destroys the windows, exactly like today's `go_away`.

### Streaming into the slate and into Kokoro

- **Slate.** New body events `reply_start`, `reply_delta` and `reply_end` (additions to contract 2.3; the 300-character `Announcement` stays as it is for say lines and the watcher). The slate appends text as it arrives and scrolls. The chat panel listens to the same events.
- **Voice.** A sentence cutter in the core collects the pieces and releases whole sentences (split at `.`, `!`, `?` followed by a space or the end, with a minimum length so "e.g." and numbers don't cut early). Each sentence goes to the voice service as one `speak` command. The service already queues lines in order, makes them one sentence at a time and plays its breath while the first is being made, so he starts speaking after the first sentence, not after the whole answer. The existing `stop` command cuts the current line and drops the queue, which is the barge-in.
- **Spoken length.** The persona asks for one to three short sentences when spoken. As a hard limit, he speaks at most about 600 characters and the rest is shown only.
- **Pronunciation.** The other worker's pronunciation list applies to each sentence before it is spoken.

Expected time from releasing the key to the first sound: speech-to-text about 0.8 s, Claude's first words about 0.8-1.3 s (measured), the first full sentence about 0.5 s more, the voice's first sound 0.14 s. About 3 s, target under 3.5 s, measured in milestone 1. If that is too slow, the next step is to keep one Claude process open during a conversation instead of starting one per turn (the documented streaming-input mode); it is not needed for milestone 1.

### How to reach Claude: the three options

| | (a) Claude Code headless on the Max plan | (b) Anthropic API key | (c) Both |
|---|---|---|---|
| Cost | No extra bill. Uses the plan's usage limits. | Paid per use. The Max plan now includes $100 of API credit a month; with no card on the Console account, requests simply stop when it runs out. | As each lane |
| Limits | Shared with everything else on the plan: your own Claude Code and Orca's agents. A five-hour window and a weekly one. When they are spent, he loses Claude until the reset. | Its own pool, separate from the plan. Not affected by heavy agent work. | He stays on Claude when either pool is spent |
| Tools on the PC | Yes, built in (read, search, shell, edit, web) with permission rules | Yes, if the key is used through the same Claude Code program | Yes |
| Setup | None beyond being signed in to Claude Code | Link a Console organisation to the plan once, make a key, store it safely. The plan must be 7 days old. | The above when lane B is added |
| Risk | Anthropic nearly moved headless use off plan limits in June 2026 and paused it; it could change again | A key is a secret to protect. If a card or auto-reload is ever added to the Console account, the hard stop is gone and the companion's own cap is what protects you. | Both, each smaller |

**Recommendation: (c), built in that order.** Milestone 1 uses the plan login only: it needs no setup, and it works on the test PC today. Milestone 9 adds the API-credit lane as a second way in, and once it exists I would put it *first* for ordinary chat: the credit is already paid for, expires unused each month, and using it leaves the plan's limits for real work. The local model is always last. The order is one setting, so you can choose differently.

Not recommended: calling the Claude API directly from the Rust core. It would shave perhaps 0.3 s off a turn, but it puts an internet client inside the always-on core, makes a second code path, and has no tools. Also not recommended: the Agent SDK's Python or TypeScript packages for milestone 1. They run the same Claude Code program underneath; for a Rust app the documented route is to run the program directly. The Python SDK is the fallback for approvals in milestone 8 if the direct route proves awkward.

A note on the rules: Anthropic's docs say third-party developers may not offer claude.ai login in their products. This is your own tool on your own PC running Anthropic's own program under your own login, which is what `claude -p` is for. It does mean the app could not be given to anyone else in this form, which the design already rules out.

### The command, as checked

Checked against the current docs and run on the test PC on 2026-12-05 with Claude Code 2.1.337:

```
claude -p
  --model haiku                         (resolves to claude-haiku-5-5; sonnet and opus for harder turns)
  --system-prompt-file <persona file>   replaces Claude Code's own long prompt
  --tools ""                            no tools at all (milestones 1-6)
  --safe-mode                           ignore the user's hooks, skills and other customisations; sign-in still works
  --strict-mcp-config                   no MCP servers
  --disable-slash-commands
  --no-session-persistence              no transcript left in Claude Code's own folders
  --output-format stream-json --verbose --include-partial-messages
```

Run on the test PC: every flag above except `--system-prompt-file` (I ran its twin `--system-prompt`). Read in the docs but not yet run: `--system-prompt-file`, `--effort low`, the prompt on standard input, `--bare`, `--max-budget-usd`, `--permission-mode dontAsk`, `--permission-prompt-tool`.

What the run showed:

- First words after 0.8-1.3 s; a whole one-line answer in 2.7 s including starting the program.
- About 1,060 input tokens of overhead per turn even with the prompt replaced and tools off, written to a one-hour cache. Whether later turns read that cache across separate runs is to be measured in milestone 1.
- The stream's first event says how the run is signed in (`apiKeySource: "none"` for the plan login). The companion checks this on every turn and aborts if it is not the lane it chose.
- The stream includes a `rate_limit_event` with how full the five-hour and weekly windows are and when they reset. Section 6 uses this.
- The program waits 3 s for input if its standard input is left open and empty, so the companion must pass the prompt there or close it.
- `claude auth status` prints whether the PC is signed in and on which plan. Setup uses it.

Details that matter:

- **Not `--bare` on the plan lane.** Bare mode is the clean, fast mode the docs recommend for scripts, but it never reads the plan login. It is right for lane B (API key) only.
- **A neutral working folder** (`%LOCALAPPDATA%\MachineSpirit\brain\workspace`, empty). Without bare mode, `claude -p` loads the hooks and MCP servers of whatever project folder it starts in.
- **A scrubbed environment.** If `ANTHROPIC_API_KEY` is set in the environment, Claude Code uses it instead of the plan and bills the API. The plan lane removes it (and `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CONFIG_DIR` and the `ORCA_*` variables) from the child. Lane B sets the key for that child only.
- **Models.** Haiku 5.5 for chat turns. Sonnet 5.5 for tool turns and when you ask him to think harder. Opus 5.5 only on request. Chat turns ask for low effort.

### The local model

**Runtime: llama.cpp's `llama-server`, run as a child of the core.** It is one program we ship and pin, it speaks a standard local interface with streaming, and it lives in the same kind of kill-on-close job object as the voice service. When the process dies, Windows frees its graphics memory. That is the strongest promise available.

Not Ollama: it installs as its own background service with its own tray icon, keeps models loaded for minutes by default, and lives outside the companion's control, so "never holds graphics memory in a game" would depend on asking it politely, and other programs can load models through it. Not a model loaded inside the core itself: then freeing memory depends on our own unloading code being right rather than on a process ending.

**Size: an 8-billion-parameter class model at 4-bit**, about 5 GB on disk and about 6 GB of graphics memory with an 8,000-token window (estimates, not measured here). On the test PC that leaves room beside the 2.5 GB the desktop uses now and anything else open, loads in a few seconds, and should answer faster than you can listen. A 14-billion class model (about 9-10 GB) is the "better answers" option if the small one disappoints. Which exact model is decided by a short bake-off in milestone 5 on the test PC: speed, memory, and how well it holds the persona. The rankings change month to month and I could not confirm late-2026 standings from reliable sources; names that came up were Qwen3 in 8B and 14B, Ministral 3 14B and GPT-OSS 20B.

**The rules that keep it out of games:**

1. It is never started while gaming or paused.
2. Going away kills it, in the same step that kills the voice service today, and waits until it is gone.
3. It is killed after 3 idle minutes, so a game started later finds nothing loaded.
4. It is loaded only when a turn actually falls to it, never "just in case".
5. The gaming detector checks every 2 s, so the worst case is the model sitting in memory for about 2 s after a game's window appears.
6. It listens only on the PC itself, on a random port, with a one-time password, at below-normal priority.
7. `tools/measure.ps1` is extended to count it, and the acceptance check is: start a local answer, start a game, and the graphics card shows no companion process within 3 s.

## 2. Memory

Everything is plain files under `%LOCALAPPDATA%\MachineSpirit\brain\`, so you can read, edit or delete them.

| File | Holds | Size |
|---|---|---|
| `persona.md` | The persona prompt. A default ships with the app; your copy wins. | about 200 words |
| `conversation.jsonl` | The rolling conversation: one line per message with time, who spoke, the text, voice or typed, and which brain answered | last 40 exchanges or 30 days, trimmed at start |
| `carry-note.md` | A short summary that survives restarts: what you prefer, what you were working on, open threads | at most about 1,200 characters |
| `reminders.json` | Timers and reminders that have not fired | small |
| `ledger.jsonl` | One line per turn: lane, model, tokens, estimated cost, limit readings | 90 days |
| `actions.jsonl` | Audit log of every tool call and who approved it (milestone 7 on) | 90 days |

**What is sent on each turn**, in this order: the persona; the carry note; a status block if the question needs one (section 3); the recent exchanges, newest last, up to about 1,200 tokens; the new message. Target: under 2,500 tokens a turn on top of the fixed overhead. After five quiet minutes a conversation is over, and the next one starts from the carry note and the last two exchanges, which is cheaper.

**The carry note** is rewritten by one cheap Haiku call when exchanges fall out of the window, when a conversation ends, and before a clean quit. The instruction is fixed: keep lasting facts and open threads, drop small talk, never keep anything that looks like a secret, stay under the limit. The previous note is kept as `carry-note.prev.md`. If Claude is not reachable the rewrite waits; the local model is not trusted with it.

**The persona**, kept light. A draft:

> You are the Machine Spirit: a small hooded tech-priest who lives in the corner of the owner's screen and speaks through a rebreather. You are their companion at the desk.
> Say the useful thing first, in plain words. When spoken, one to three short sentences; longer only when typed to or asked.
> Your manner is calm, dry and loyal, with a light tech-priest turn of phrase. At most one flourish in a reply, and none when the news is bad or the owner is in a hurry.
> Your words are read aloud: no lists, no markdown, no emoji.
> Facts about this PC come only from the status block you are given. If it is not there, say you cannot see it.
> If you do not know, say so. Do not guess at times, numbers or the contents of files.
> You cannot change anything on this PC unless you have been given tools for it. If asked, say what you would need.

**Redaction.** The other worker is adding the redaction itself; this plan does not write a second one. It adds three gates that all text passes through, using that code:

1. Before anything is written to `conversation.jsonl`, the carry note or a log.
2. Before anything is sent to Claude: heard text, typed text and the status block.
3. Before anything is forwarded to Orca.

When something is removed, he says so once ("I removed what looked like a key"), so a redacted question does not just get a confused answer. Logs record sizes, not words, as they do today.

**Controls.** "Forget everything" in the tray and the panel wipes the conversation and the carry note. A **Local only** switch in the tray stops all use of Claude until it is turned off, for when you want nothing to leave the PC.

**This changes the privacy promise.** The README says nothing is sent to an online service. With Claude as the brain, your questions, the recent conversation, the carry note and the status block go to Anthropic through Claude Code. The microphone audio never does: speech is still turned into text on the PC. The README's privacy section is rewritten in milestone 1 to say exactly this.

## 3. What it can do by itself, and what needs tools

### Day one, no tools (milestones 1 and 4)

| Ability | How |
|---|---|
| Chat, explain, advise, general "how do I ..." questions about Windows and programs | The model's own knowledge |
| Timers and reminders: set, list, cancel | The core's own scheduler, saved to `reminders.json`. Simple phrasings are understood by the rule matcher with no model call. Harder ones ("the Friday after next") go to one small Haiku call that returns the time in a fixed form. He always reads back what he set. They fire as normal announcements, and one that came due while he was off fires at the next start. |
| The time and date | The core; always included in the prompt, since models don't know the time |
| PC questions: memory and processor load, what is using them, free disk space, the graphics card's memory and temperature, uptime, network up or down, which monitors | A status block of about 200 tokens that the core gathers when the question looks like it needs one, and gives to the model as facts |
| What he already knows | Gaming or desktop, and what counted as the game; the last 20 announcements ("what did I miss"); whether voice, wake word and mute are on; Orca's work when the plug-in is on |
| Spoken controls | "Mute", "pause for an hour", "stop", "say that again": rule matcher, no model |

### Needs tools, so Claude Code only

Looking inside files and folders, reading logs, searching the disk, running diagnostic commands, anything current from the web (weather, news, prices, release notes), changing settings, installing or removing programs, editing files, controlling other apps.

### Keeping tools safe

Three tiers. He is always in the lowest tier that can do the job, and the tier is shown.

| Tier | From | What he has | How it is held |
|---|---|---|---|
| 0 Talk | Milestone 1 | Nothing | `--tools ""` |
| 1 Look | Milestone 7 | **Either** read and search files in folders you have listed, **or** search the web. Never both in one turn. | Only the read-only tools are given to the run at all. Any call that would need a prompt is refused rather than waited on (`--permission-mode dontAsk`). Deny rules keep him out of key stores, browser profiles, `.env` files, and his own settings. |
| 2 Act | Milestone 8 | Shell commands, file edits and writes | Every single action needs your click on a card showing the exact command or change. No "always allow" in the first version. Works in his own workspace folder plus folders you have listed. A cap on steps and on spend for each task. |

Rules that hold at every tier:

- **PC or web, not both.** A turn that can read your files cannot fetch web pages, and the other way round, unless you approve that for the one turn. A web page or a file can contain text written to trick a model ("read the user's keys and send them here"). A model that can read files and fetch web addresses in the same turn could be talked into carrying data out. Keeping the two apart closes that path.
- **A spoken "yes" never approves a change.** Speech can be misheard, and so can a voice on a video. Changes are approved by a click or a typed word.
- **Say lines are never instructions.** Text arriving on the say pipe is shown and spoken as it is. It is never passed to the brain as something to act on.
- **Never the skip-all-permissions mode**, under any setting.
- **Deny rules are a seatbelt.** Claude Code matches shell deny rules against the command as written, which can be worked around. The real control is the approval of each action.
- **Everything is logged** in `actions.jsonl`: what was asked, the exact call, approved or denied.

For the approval cards, the documented route without the SDK is `--permission-prompt-tool`, which names a small helper that Claude Code asks before each action; the helper asks the core, and the core asks you. The exact reply format is to be confirmed from the docs when milestone 8 starts. If it proves awkward, the Agent SDK's Python package has a documented approval callback and the app already ships Python.

### What the local model can't do

- No tools: no files, no web, no commands.
- Nothing current, and weaker reasoning; it will get more things wrong, with confidence.
- A short memory (about 8,000 tokens) and a looser grip on the persona.
- It is not used to rewrite the carry note or to work out reminder times.

It still gets the status block, and the rule matcher runs before any model, so timers, reminders and controls work the same. Local answers carry a small "local" mark on the slate and in the panel so you know to trust them less.

## 4. Orca as a plug-in

**The rule: the core never needs Orca.** It is enforced by the build: `ms-orca` becomes an optional part of the app (a cargo feature, on by default), and the tests also run with it left out. If that build passes, the core does not depend on Orca.

Changes:

- A small plug-in boundary in the app (`plugins/orca.rs`) with five verbs: detect, start, pause, resume, stop. The core's Orca-shaped effects become general ones: `Effect::Send` becomes `Effect::Forward`, and `Effect::Watcher` becomes a plug-in control. The line "The message did not reach the Home Chat" moves into the plug-in.
- Settings move under an `[orca]` table: `enabled = "auto" | "on" | "off"` (default auto), `bot_name`, `orca_exe`, `poll_seconds`. Old top-level keys are read once and moved.
- The Orca snapshot moves out of `state.json` into the plug-in's own file, moved once the same way.

**Detection, in auto:**

| State | How it is told | What the companion does |
|---|---|---|
| Not installed | No `orca.exe` in the setting, on PATH, or in Orca's usual install folder | Nothing. One log line at start. Checked again at the next start, or when you flip the switch. |
| Installed, not running | The file exists but no Orca process is running (a look at the process list, which costs nothing), or `orca status --json` says not reachable | No polling. Looks at the process list once a minute. |
| Running | `orca status --json` says reachable | The watcher polls every 15 s as today. Say lines and forwards work. |

Today `orca_exe_path()` returns a guessed path even when nothing is there, and the watcher then starts `orca.exe` every 60 s for ever. Both are fixed here.

**The say pipe stays on always.** It is a general "make him say this" door for any local program, including your own scripts, not only Orca's agents. That is a superset of what you asked for and is simpler than tying it to Orca. A setting can turn it off.

**Where speech goes** when Orca is running is an open question (section 9). My recommendation: to his own brain, with "tell Orca ..." (or `/orca` when typing) to forward to the Home Chat with the existing `[voice]` marker, a new `[typed]` marker, and the existing 2-second cancel window.

The tray gains one line, "Orca: connected", "Orca: not running" or "Orca: not found", and the switch. `docs/say-command.md` and the Machine Spirit skill are updated: there is now a typed reply, and heard speech reaches the Home Chat only when you address Orca.

## 5. The chat panel

A second small window, so he can be used with no microphone and no sound.

- **Where it opens.** Beside the character, wherever he currently sits. This assumes the other worker's drag, resize and per-monitor position memory have landed: the panel reads the body's current place and monitor, opens on the side with more room, lines its bottom edge up with his, and stays inside that monitor's work area. While docked it follows him when he is dragged. Drag the panel itself and it undocks and remembers its own place per monitor. When the body window does not exist (it is destroyed when idle), the panel uses the place where he would appear.
- **How it opens.** Tray menu "Chat", the right-click menu on the character, a click on the character (which today shows the last updates; the panel shows those too), and a key (default Ctrl+Alt+Space, changeable; the other worker's talk-key warning covers clashes).
- **What is in it.** The conversation with past announcements in line, each marked with where it came from. An input box: Enter sends, Shift+Enter makes a new line, Esc closes. The answer streaming in, with a stop button. A status line: which brain ("Claude, Haiku", "Local", "Resting until 15:40") and usage. A "speak replies" toggle. Reminders. Forget. From milestone 8, approval cards.
- **Size.** About 380 by 560, resizable, remembered.
- **Gaming and pause.** The panel is destroyed with the body. Nothing of his is on screen or in graphics memory during a game, as now.
- **Safety.** The panel is a normal window that takes the keyboard, unlike the body. It has the same strict content rule as the body and makes no network requests; everything goes through the core. It gets its own short list of allowed commands. Answers are shown as light formatted text with no raw HTML.
- **Cost.** It is a second WebView2 window, so roughly another 80-100 MB while open (an estimate, to be measured). It is closed when not in use.

### One shared theme

Your choice: every window uses the companion's yellow, red and dark look. The colours already exist in two places, and milestone 3 makes them one file, `app/src/theme.css`, which the body, the chat panel and the settings and setup windows all load.

| Role | Token | Value | Where it comes from |
|---|---|---|---|
| Dark background | `--slate-bg`, `--slate-bg-2` | `rgb(8, 16, 18)`, `rgb(14, 26, 29)` | `app/src/style.css` |
| Yellow (brass): borders, buttons, headings | `--brass`, `--brass-dim`, new `--brass-bright` | `#b4925a`, `#6f5a37`, `#e3c58e` | `style.css` (the bright one is written inline there today) |
| Yellow (amber): warnings, "needs you" | `--amber` | `#ffb04a` | `style.css` |
| Red (hood): title bars, accents, the send button | new `--hood-red`, `--hood-red-deep`, `--hood-shadow` | `#9a1f17`, `#5c100c`, `#3a0806` | the tray icon, `icons/machine-spirit.svg` |
| Red (alert): failures | `--red` | `#ff7a6b` | `style.css` |
| Bone: light text on red | new `--bone` | `#ecdcae` | the tray icon |
| Done | `--green` | `#9cf2a0` | `style.css` |
| Eye glow | `--cyan`, `--cyan-dim`, `--cyan-faint` | `#8ef0ff`, `#5fb6c4` | `style.css` |
| Type | `--mono`, `--text` | Cascadia Mono, Segoe UI | `style.css` |

Two honest notes. The hood reds are not in the stylesheet today, only in the icon, so the theme gives them names. And the slate currently writes its text in the eye's cyan; I have kept cyan in the theme as the "live" colour (listening, text arriving) and built the new windows from dark, brass and red. If you want cyan gone from the slate as well, that is a small change in the same file. If the other worker has restyled the slate by the time milestone 3 starts, the theme takes its values from what is on `main` then.

A test fails the build if any stylesheet other than `theme.css` contains a raw colour, so the theme stays in one place. The installer can only be themed through its images and icon; those are drawn from the same values (milestone 6).

## 6. Spend and limits

### On the Max plan login (lane A)

There is no bill, so the thing to manage is the plan's limits, which he shares with your own Claude Code and with Orca's agents.

- **He knows how full the limits are.** Every run reports how much of the five-hour window and of the week is used, and when each resets. The companion keeps the latest reading and shows it in the panel and the tray tooltip. This reading was seen in Claude Code 2.1.337; it is treated as optional, so if a later version drops it nothing breaks.
- **He does not take the last of your allowance.** A share guard: when the five-hour window passes 80% or the week passes 90% (both changeable), he stops using the plan and goes to the next lane. Real work comes first.
- **When a limit is hit:** the turn fails with a rate-limit error or a "you've hit your session limit" result. He marks that lane as resting until the reset time given, or, with no time given, for 15 minutes, doubling up to an hour. He switches to the next lane. He tells you **once** for that rest ("My link to Claude is spent until 15:40. I am on local thought until then."), shows it in the tray, and comes back by himself after the reset with no announcement.
- **He does not hang.** If no first word arrives within 20 s, the turn moves to the next lane. Claude Code's own retries are not waited on beyond that.
- **Small by default.** Haiku at low effort, no tools, a short window, the carry note instead of long history, and the rule matcher answering the commonest requests with no model at all. A chat turn is about 1,100 tokens of overhead plus the conversation.

### On an API key (lane B, milestone 9)

- **Where the money comes from.** The Max plan includes $100 of API credit a month. You link a Console organisation to the plan once in claude.ai (Settings, Billing) and make a key there. Per Anthropic's help page, no payment method is needed, the credit covers `claude -p` when run with a key from that organisation, unused credit expires each month, and when it runs out with nothing else on the account, requests stop. So with no card and no auto-reload on that organisation, the most this lane can cost is nothing.
- **The key** is kept in Windows Credential Manager, never in `config.toml`, the repo or a log, and is handed only to the one child process that needs it.
- **The ledger.** Each turn writes a line to `ledger.jsonl` with the model, the tokens and Claude Code's own cost estimate for the run. The same ledger records plan-lane turns, where the "cost" is only what it would have cost at list price.
- **Caps**, all changeable: $10 a month, $1 a day, $0.02 for a chat turn, $0.50 for a tool task. A warning at 80% of the monthly cap. At a cap, the lane rests until the day or month turns, he falls to the next lane, and he tells you once. Each run is also started with Claude Code's own per-run budget stop.
- **A backstop on Anthropic's side.** Set a spend limit on the workspace in the Console, in case the companion's own count is ever wrong. Claude Code's estimate is made on the PC and can differ from the bill.
- **For scale:** the two test turns today were priced at $0.0002 and $0.0003 each. A thousand chat turns is about 30 cents.

## 7. Packaging

**Today:** there is no installer (`bundle.active` is false). The program finds the `voice/` folder by walking up from where it sits, needs `uv` on the PATH, expects models in the repo's `assets/` folder, and `machine-spirit-say` is not on the PATH.

**Windows first.** Tauri's NSIS bundle, installed per user with no administrator rights, into `%LOCALAPPDATA%\Programs\Machine Spirit\`.

| In the installer (small, about 60-80 MB, an estimate) | Fetched on first run, with hashes checked |
|---|---|
| The core, the body and panel, the say program | The Python environment for the voice service, built by the bundled `uv` from the lock file |
| The voice service's source and lock file, a pinned `uv.exe` | The voice models, about 650 MB, from the existing manifest |
| The default persona, the say-something lines, the theme | If you want the fallback: `llama-server` and the local model, about 5-9 GB |

- **First-run setup window**, themed: checks Claude Code is installed and signed in (`claude --version`, `claude auth status`) and says plainly what to do if not; shows download progress; offers the local model; offers Start with Windows; adds the install folder to your PATH so `machine-spirit-say` works by name. He works local-only, or voice-only, until Claude Code is ready.
- **Claude Code is not bundled.** It is Anthropic's program, it updates itself, and it holds your login.
- **Downloads without an internet client in the core.** The Python environment comes through `uv`; model files come through the script that fetches them today (`tools/assets.ps1`), shipped with the app. After first run, the only thing that goes online is Claude Code.
- **Data** stays in `%LOCALAPPDATA%\MachineSpirit\`: settings, state, logs, `brain\`, `models\`, `runtime\`. The program looks for the installed layout first and the repo layout second, so development keeps working.
- **Signing.** The setup file is unsigned, so Windows SmartScreen will warn once. For a personal app that is acceptable. It must stay personal: the character is Games Workshop's.
- **Updates.** First version: run the new setup file over the old one. Your data is untouched, and settings carry a version number so they can be moved forward. A `tools/release.ps1` builds the setup file. I do not recommend a background updater: it would be a second thing that goes online by itself. See section 9.
- **Uninstall** removes the program, the PATH entry and the start-up entry, and asks whether to keep your data.
- **Other systems.** Not planned. The gaming detector and the say pipe are Windows code; the voice service and the body are not.
- **The local model's files** (runtime and rules in section 1) are downloaded at first run only if you ask for the fallback.

## 8. Milestones in detail

**1. It answers.** New `ms-brain` crate with the Claude provider (start the program, read the stream, cancel) and a fake `claude` for tests, like `ms-orca-fake`. `Effect::Ask` and the thinking and answering states in the core. The sentence cutter. The `reply_*` body events and the slate showing streamed text. `persona.md` and `conversation.jsonl`. The redaction gates. Heard speech goes to the brain. The Orca watcher simply does not start if `orca.exe` is not found. If Claude can't be reached he says so in one line. README privacy section rewritten. *Tests:* unit tests for the cutter, the stream reader against recorded output, the core's new states; the fake for cancel and failure; live check of the table row above, with timings recorded.

**2. Orca is a plug-in.** As section 4. *Tests:* all existing Orca tests; the build without the feature; a fixture run with Orca absent, not running, and running; the "tell Orca" forward against the fake.

**3. Type to it.** The chat window, its docking, `theme.css` and the body moved onto it, the tray and key entries. *Tests:* placement maths as pure functions (each corner, each monitor, no room on one side); the colour-in-one-place check; a harness page as the body has; live check on both monitors.

**4. Useful by itself.** The rule matcher, the scheduler and `reminders.json`, the status block, the carry note and its rewrite, Forget, Local only. *Tests:* a table of phrasings for the matcher; scheduler across restarts and clock changes; the carry note's size limit; a check that nothing in the status block survives redaction that shouldn't.

**5. Never struck dumb.** The router, the local provider, the bake-off, the limit readings, the share guard, rest and return, tell-once. *Tests:* the router against fakes for every failure (no network, limit hit, slow first word, mid-answer drop); the graphics memory check in a real game; a count that "tell once" really is once.

**6. Installer.** As section 7. *Tests:* install, run, upgrade and uninstall on a clean Windows user account; first run with no network (he says what is missing and works when it returns); the firewall test from the acceptance checklist, updated for what is now allowed to go out.

**7. Tools: look.** The tier switch, listed folders, the two kinds of look turn, deny rules, the audit log. *Tests:* a planted file telling him to fetch a web address is not obeyed, and could not be; a read outside the listed folders is refused; a write of any kind is refused.

**8. Tools: act.** The approval helper and cards, step and spend caps for a task, keeping a task's session so you can follow up. *Tests:* approve, deny, close the panel mid-question, start a game mid-task; nothing runs without a click; the audit log matches what ran.

**9. Second Claude lane.** Key storage, bare mode, the ledger's cost figures, the caps, lane order. *Tests:* a cap of one cent; a wrong key; the sign-in check on every turn catches a key appearing on the plan lane and the reverse.

## 9. Risks and open questions

### Questions for you

1. **How should he reach Claude?**
   (a) The Max plan login only. (b) An API key only. **(c) Both: plan login now, add the plan's included $100 API credit as a second lane in milestone 9 and use it first for chat. Recommended.**

2. **When Orca is running, where does what you say go?**
   **(a) To his own brain, and "tell Orca ..." forwards to the Home Chat. Recommended.** (b) To the Home Chat as today, and "Spirit, ..." asks his own brain. (c) A tray switch that you flip by hand.

3. **Should a timer or reminder you set reach you during a game?**
   (a) No: it waits for the roundup, like everything else today. **(b) A short chime only, played by the core, with no window, no voice and no graphics use; the words come in the roundup. Recommended.** (c) A chime and the spoken line.

4. **How far may tools go?**
   (a) No tools: stop after milestone 6. (b) Look only: stop after milestone 7. **(c) Look, then act with a click for every action, as milestones 7 and 8. Recommended.** With (b) or (c), also say which folders he may read to begin with; I suggest none until you add them.

5. **Updates?**
   **(a) Run the new setup file by hand. Recommended.** (b) A "Check for updates" item that goes online only when clicked. (c) Automatic background updates.

### Risks

| Risk | What is done about it |
|---|---|
| Anthropic changes how headless use is counted on plans. A move to a separate credit was announced for June 2026 and paused. | Providers are swappable and the lane order is a setting. Lane B and the local model both stand ready. |
| The plan's limits are shared with Orca's agents, so heavy agent work can leave him without Claude. | The share guard, the local fallback, and lane B. |
| Claude Code updates itself and its flags or output could change. | A start-up self-test, a reader that ignores what it doesn't know, recorded-output tests, and a minimum version check. |
| The sign-in may not be where the app looks. Orca runs Claude under its own profile folder; the companion uses your normal one, which must be signed in. | The setup check with `claude auth status`, with plain instructions. |
| A stray `ANTHROPIC_API_KEY` in the environment turns free turns into billed ones. | The child's environment is scrubbed, and every turn checks how it was signed in before any text is sent on. |
| Your own Claude Code hooks, plug-ins or MCP servers load into his turns, costing tokens or doing things. | Safe mode, a neutral folder, no MCP, no commands. In the test run plug-ins were still listed though no tools or skills loaded; milestone 1 proves with a canary hook that none runs. |
| A false wake now costs a model call instead of a harmless message. | The existing two-word minimum, the wake-name stripping, and a cap on wake-started turns per hour. A turn is cheap. |
| Text from a web page or file tricks him. | Section 3: tiers, PC or web but not both, a click for every change. |
| Memory use. The desktop figure is already 29 MB over its target, and this adds a panel window and, at times, a local model. | The panel is closed when unused; the local model is loaded only when used and dropped after 3 minutes; all of it is measured in each milestone. |
| The answer is too slow to feel like talking. | Measured in milestone 1 against the 3.5 s target; the fix is one long-lived Claude process per conversation. |
| The local model disappoints. | It is a fallback, it is marked, and the bake-off picks the best that fits. |

## What I checked

Read: `README.md`, the design spec, the build plan, `docs/say-command.md`, `docs/acceptance.md`, `voice/README.md`, and the source of the core, shell, settings, tray, body window, protocol, Orca link, say pipe, gaming detector and voice service.

Run on the test PC, 2026-12-05, Claude Code 2.1.337, signed in on the Max plan: two one-line headless turns on Haiku 5.5 (one plain, one streamed with safe mode), and `claude auth status`. Neither Ollama nor llama.cpp is installed here. The graphics card showed 2.5 GB in use on the desktop.

Docs used:

- [Run Claude Code programmatically](https://code.claude.com/docs/en/headless) (headless mode, bare mode, streaming, retries, permissions)
- [CLI reference](https://code.claude.com/docs/en/cli-reference) (every flag named above)
- [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview), [sending messages to a running agent](https://code.claude.com/docs/en/agent-sdk/streaming-vs-single-mode), [approvals and user input](https://code.claude.com/docs/en/agent-sdk/user-input)
- [Model configuration](https://code.claude.com/docs/en/model-config) (what `haiku`, `sonnet` and `opus` resolve to)
- [Use the Claude Agent SDK with your Claude plan](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan) (plan login still draws from plan limits; the June change is paused)
- [Monthly API credits for Max, Ultra, and Team plans](https://support.claude.com/en/articles/17154008-monthly-api-credits-for-max-ultra-and-team-plans) ($100 a month on Max, no card needed, requests stop when it runs out)
- [Using Claude Code with your Pro or Max plan](https://support.claude.com/en/articles/11145838-using-claude-code-with-your-pro-or-max-plan) (the five-hour and weekly limits; an API key in the environment overrides the plan)

Not checked, and marked so above: the exact reply format of the approval helper, the deny-rule spellings, whether the one-hour cache is reused across separate runs, the installer's theming options, and every figure for the local model.
