---
name: machine-spirit-say
description: Speak to the owner through the Machine Spirit desktop companion with `machine-spirit-say`. Use when a job you dispatched has finished and you have checked the result, when you need the user's decision, or when something failed and you know why. Not for progress chatter, not for what the companion already announces by itself, and never to repeat a line.
---

# Speaking through the desktop companion

The owner has a small hooded tech-priest on the desktop (the Machine Spirit companion). It pops up in a corner of the second screen (or the main one when there is only one), shows a line on its caption slate and speaks it aloud. You make it speak with one command from your own shell:

```
machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] [--detail "<longer text>"] "<one line>"
```

The full reference (answers, exit codes, the slate) is `docs/say-command.md` in the companion's repo. This page is when and how.

## What the companion already says on its own

It watches your Orca items and work every 15 seconds and announces four changes with fixed lines:

- a worker completes: "{title} is complete. The Machine Spirit is pleased."
- a worker fails: "{title} has failed. The rite must be repeated."
- an item goes to needs-you: "Your decision is required: {title}."
- an item goes to done: "{title} is done. Praise the Omnissiah."

Don't say any of these again in your own words just to say them. Speak when you add something the watcher cannot know: what came of the job, what the decision is about, why it failed and what happens next.

If you do speak about a job or item, pass `--item` and `--dispatch`. Your line then wins: the watcher's line for the same item or dispatch is dropped, so the owner hears it once, in your words.

## When to call it

Call it when the owner would want to look up from what they are doing:

- A job you dispatched has finished and you have checked the result.
- You need a decision from the owner.
- Something failed, you know why, and you know what happens next.

Don't call it for:

- progress ("started", "still working", "halfway"), plans, or thinking out loud;
- anything the owner is already reading in the chat right now;
- a change the watcher announces anyway, unless you have something to add;
- a second line about the same thing.

**While the owner is gaming or has paused the companion, still send it if it matters; don't hold back and don't worry.** The companion queues the line, says nothing during the game, and gives one short roundup when the owner comes back. The answer tells you: `queued-gaming` or `paused` means it waits, and that is fine. Never send it again because of that, and never ask the owner to stop gaming.

## How to write the line

- **One short sentence, about 15 words.** It is spoken aloud. Two short sentences at most if the second one is the in-character close.
- **A light tech-priest voice.** A touch of ritual is welcome: "The rite is complete.", "Praise the Omnissiah.", "The machine spirit is troubled." Keep it light: the owner must understand what happened on the first hearing.
- **Name work by its plain title**, the way the owner would say it: "The voice build", "The wake word tuning". Never an item number alone ("Item 34 is done" says nothing aloud). The number goes in `--item`, for matching only.
- No code, paths, ids, URLs or long numbers in the spoken line. Those go in the detail.
- One line, no line breaks, at most 300 characters (the command refuses more).

## Moods

| `--mood` | When | The companion |
|---|---|---|
| `info` (default) | news that needs nothing from the owner | neutral pose |
| `done` | finished well, result checked | pleased nod |
| `failed` | went wrong | the eye flickers amber |
| `needs-you` | the owner must decide or act | leans in |

## The detail (optional, shown not spoken)

`--detail "<text>"` adds longer text on the caption slate under the line. Use it for what the owner may want to read but not hear: the job, the result in a few words, what is needed. At most 600 characters; write `\n` for a new line. Keep it to two or three short lines.

## Examples

```
machine-spirit-say --mood done --item 34 --dispatch ctx_000000000004 --detail "Job: voice service build\nResult: all 133 tests pass\nNeeded: nothing" "The voice build is complete. Praise the Omnissiah."

machine-spirit-say --mood needs-you --item 81 --detail "Item 81: Wake word sensitivity\nNeeded: choose 0.5 (fewer misses) or 0.6 (fewer false wakes)" "Your decision is required: how sensitive should the wake word be?"

machine-spirit-say --mood failed --dispatch ctx_000000000003 --detail "Job failed: nightly build\nCause: the test data is missing\nNext: not retried until you add it" "The nightly build has failed. The test data is missing."

machine-spirit-say "The nightly backup is verified. The machine spirit rests easy."
```

Too long or not in the voice, don't:

```
machine-spirit-say "Item 34 done."                                   # a number alone, says nothing aloud
machine-spirit-say "Started the build, will report back."            # progress chatter
machine-spirit-say "Voice service: Kokoro and the vox filter is complete. The Machine Spirit is pleased."   # repeats the watcher
```

## What comes back

It prints one line and exits:

| Exit | Answer | Do |
|---|---|---|
| 0 | `{"ok":true,"state":"shown"}` / `"queued-busy"` / `"queued-gaming"` / `"paused"` / `"muted"` | nothing; it was accepted. Never send it again. |
| 2 | usage error (bad mood, line too long or with a line break, detail too long) | fix the command and send once |
| 3 | the companion is not running | tell the owner in the chat instead, if it matters |
| 4 | `{"ok":false,"error":"…"}` or no answer in 5 s | read the error; tell the owner in the chat if it matters |

## When the owner answers

The companion answers most of what the owner says with its own mind. Only what the owner addresses to Orca ("tell Orca ...", or `/orca ...` typed in the companion) arrives in your Home Chat, as a message starting with `[voice]` (transcribed speech: expect mishearings, and ask if it is unclear) or `[typed]` (exactly what the owner wrote). Reply in the chat as usual; use the companion again only if the answer is worth saying aloud.
