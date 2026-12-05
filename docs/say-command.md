# The "say" command

For Machine Spirit. `machine-spirit-say` makes the desktop companion pop up, show one line in its caption and speak it aloud in the tech-priest voice. Run it from your own shell; it does not go through Orca.

```
machine-spirit-say [--mood info|done|failed|needs-you] [--item <n>] [--dispatch <id>] [--detail "<longer text>"] "<one line>"
```

## When to use it

Use it when you have something worth the user's attention right now, said your way:

- A job you dispatched has finished and you have checked the result: say what came of it.
- You need a decision: say what the question is about.
- Something failed and you know why: say what failed and what happens next.

Don't use it for progress chatter, for things the owner is already looking at in the chat, or to repeat what the companion already announced.

The companion also watches Orca by itself and announces four changes with fixed lines: a worker completing, a worker failing, an item going to needs-you, and an item going to done. Your line wins: if you name the same item (`--item`) or dispatch (`--dispatch`), the watcher's line for it is dropped when it falls within 20 s after yours or 60 s before it. So when you speak about a job, pass its item number and dispatch id.

## The line

- One line, at most 300 characters, no line breaks or other control characters. Keep it to one or two short sentences: it is spoken aloud.
- Name work by its title, never by an item number alone ("The voice service is complete", not "Item 34 is complete"). The `--item` number is for matching, not for speaking.
- In character is welcome ("The rite is complete. Praise the Omnissiah."), as long as the owner can tell what happened.

## The detail (optional)

`--detail "<text>"` adds longer text under the line in the caption slate. It is shown, never spoken: name the job, what finished or failed, and what is needed. At most 600 characters; write `\n` for a new line (a real line break in the argument works too). Example: `--detail "Job: voice service build\nReport: all 41 tests pass\nNeeded: nothing"`.

## Moods

| `--mood` | Use for | The companion |
|---|---|---|
| `info` (default) | news that needs nothing from the owner | neutral pose |
| `done` | something finished well | pleased pose |
| `failed` | something went wrong | the eye flickers amber |
| `needs-you` | the owner has to decide or act | attentive pose |

## Examples

```
machine-spirit-say --mood done --item 12 --dispatch ctx_000000000001 "The 3D test is complete. Hunyuan's model is the best base. Praise the Omnissiah."
machine-spirit-say --mood needs-you --item 56 "Your decision is required: delete the old test downloads?"
machine-spirit-say --mood failed --dispatch ctx_000000000003 --detail "Job failed: nightly build\nCause: the test data is missing\nNeeded: nothing; it will not be retried" "The nightly build has failed. The rite will not be repeated."
machine-spirit-say "The Machine Spirit is awake."
```

## What it prints and its exit codes

It prints the companion's one-line answer:

| Answer | Meaning |
|---|---|
| `{"ok":true,"state":"shown"}` | on screen now |
| `{"ok":true,"state":"queued-busy"}` | another line is showing; yours comes next |
| `{"ok":true,"state":"queued-gaming"}` | the owner is gaming; it comes in the round-up afterwards |
| `{"ok":true,"state":"muted"}` | the owner has muted the companion, so it is not spoken |
| `{"ok":true,"state":"paused"}` | the owner paused the companion from the tray; it comes in the round-up on resume |
| `{"ok":false,"error":"…"}` | refused, with the reason |

| Exit code | Meaning | What to do |
|---|---|---|
| 0 | accepted (any of the five states above) | nothing; don't send it again |
| 2 | bad usage: unknown mood, text too long or with a line break, detail too long, more than one text argument | fix the command |
| 3 | the companion is not running | tell the owner in the chat instead |
| 4 | rejected, or the companion did not answer within 5 s | read the error; tell the owner in the chat if it matters |

Text after `--` is never read as an option: `machine-spirit-say -- "--force is on"`.

## Messages the companion sends you

The companion has its own mind now, so most of what the owner says goes to it, not to you. Only what the owner addresses to Orca reaches your Home Chat: a sentence that starts with "tell Orca ..." (spoken or typed), or `/orca ...` typed in the companion's chat panel. With the companion's brain switched off (`[brain] enabled = false`), everything heard comes to you as before. It arrives as a person's message with a marker in front:

| Marker | Meaning |
|---|---|
| `[voice] …` | transcribed speech: expect mishearings, and ask if it is unclear |
| `[typed] …` | typed by the owner in the companion: the words are exactly what was written |
| `[companion test] …` | a test of the link by a build worker; no reply needed |

A forward is sent after a 2-second chance for the owner to cancel. The companion's answers to the owner never come to your chat.

The say pipe works whether or not the companion uses Orca: any local program may use it. The companion's Orca switch (tray, "Orca: connected" > Auto / On / Off; `[orca] enabled` in `config.toml`) only decides whether it watches Orca's work and forwards to you.

## "Say something" in the tray

Right-click the tray icon (or the character) and pick **Say something**: he pops up and speaks one random line from `app/src-tauri/resources/say-something.txt`, never the same one twice in a row. It goes through the same path as a say line, so Text only shows it silently and gaming holds it for the round-up; muted or paused, nothing happens. The list is plain text, one line per entry, with an optional mood first (`[info]`, `[done]`, `[failed]`, `[needs-you]`; none means info); `#` starts a comment. It is read when the companion starts. A copy named `say-something.txt` in `%LOCALAPPDATA%\MachineSpirit` takes priority. A missing or empty list falls back to four built-in lines. `machine-spirit.exe --say-something` does the same from a shell (it is how the menu item is tested without a mouse).
