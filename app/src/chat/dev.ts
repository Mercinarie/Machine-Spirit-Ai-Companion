// chat-dev.html: the chat panel in an ordinary browser, driven by buttons, one for every
// event the core sends it. A fake bridge logs what the panel sends, and answers a typed
// question the way the core would (the echo, then a streamed answer).
import "../theme.css";
import "./chat.css";
import { announcement, LINES } from "../dev/samples";
import type { Mood } from "../protocol";
import type { ChatBridge } from "./bridge";
import { Panel } from "./panel";
import type { Entry, PanelEvent } from "./protocol";

const controls = document.getElementById("controls")!;
const log = document.createElement("ol");
log.className = "log";
function record(cmd: string, args?: unknown): void {
  const li = document.createElement("li");
  li.textContent = args === undefined ? cmd : `${cmd} ${JSON.stringify(args)}`;
  log.prepend(li);
  while (log.children.length > 40) log.lastChild!.remove();
}

let turn = 0;
let timers: number[] = [];
const emit = (e: PanelEvent) => panel.handle(e);

/** Streams `text` as reply `id`, a few words at a time, the way the core sends it. */
function stream(text: string, gap = 90): void {
  turn += 1;
  const id = `reply-${turn}`;
  emit({ type: "reply_start", id });
  const words = text.split(/(?<=\s)/);
  let so = "";
  words.forEach((w, i) => {
    timers.push(
      window.setTimeout(() => {
        so += w;
        emit({ type: "reply_delta", id, text: so.trimEnd() });
        if (i === words.length - 1) emit({ type: "reply_end", id });
      }, 700 + i * gap),
    );
  });
}

const bridge: ChatBridge = {
  async onEvent() {},
  invoke(cmd, ...args) {
    record(cmd, args[0]);
    if (cmd === "chat_send") {
      const text = (args[0] as { text: string }).text;
      emit({ type: "heard", text, final: true });
      if (!/^\s*(\/orca|tell orca)/i.test(text)) stream(`You typed: "${text}". The Omnissiah notes it. Here is a second sentence, so the answer runs on.`);
    } else if (cmd === "chat_stop") {
      for (const t of timers) clearTimeout(t);
      timers = [];
      emit({ type: "reply_end", id: (args[0] as { id: string }).id });
    } else if (cmd === "chat_dock") {
      emit({ type: "docked", docked: true });
    } else if (cmd === "chat_move_start") {
      emit({ type: "docked", docked: false });
    }
  },
};

const panel = new Panel(document.getElementById("chat")!, bridge);

function group(title: string): HTMLElement {
  const g = document.createElement("fieldset");
  const l = document.createElement("legend");
  l.textContent = title;
  g.append(l);
  controls.append(g);
  return g;
}
function button(parent: HTMLElement, label: string, fn: () => void): void {
  const b = document.createElement("button");
  b.textContent = label;
  b.addEventListener("click", fn);
  parent.append(b);
}

const t = Date.now();
const sample: Entry[] = [
  { t: t - 86_400_000, kind: "owner", text: "what is seventeen times three", origin: "voice" },
  { t: t - 86_399_000, kind: "spirit", text: "Fifty-one.", brain: "claude-haiku-5-5" },
  { t: t - 3_600_000, kind: "update", text: LINES.done, mood: "done", source: "watcher" },
  { t: t - 600_000, kind: "owner", text: "/orca rerun the lane C tests", origin: "typed" },
  { t: t - 500_000, kind: "update", text: LINES.failed, mood: "failed", source: "say", detail: "Lane C: 3 failed\nsee the log" },
  { t: t - 60_000, kind: "owner", text: "how do I free disk space?", origin: "typed" },
  {
    t: t - 58_000,
    kind: "spirit",
    text: "Three rites, in order:\n- Empty the **Recycle Bin**.\n- Run `cleanmgr` and tick Temporary files.\n- Move old downloads to the other drive.\n\nThat should free a few gigabytes.",
    brain: "claude-haiku-5-5",
  },
];

const g1 = group("Core to panel");
button(g1, "init (sample)", () => emit({ type: "init", entries: sample, speak_replies: false, brain: "Claude · haiku", docked: true, hotkey: "Ctrl+Alt+Space" }));
button(g1, "init (empty)", () => emit({ type: "init", entries: [], speak_replies: true, brain: "Brain off: questions go to the Home Chat", docked: false, hotkey: "" }));
button(g1, "docked", () => emit({ type: "docked", docked: true }));
button(g1, "undocked", () => emit({ type: "docked", docked: false }));
const g2 = group("Talk");
button(g2, "heard (spoken)", () => emit({ type: "heard", text: "what time is it in Tokyo", final: true }));
button(g2, "short answer", () => stream("It is a quarter past four in the morning in Tokyo."));
button(g2, "long answer", () =>
  stream(
    "Here is how the rite goes.\n\n1. Open a terminal.\n2. Run `cargo test --workspace`.\n3. Read what failed.\n\n```\ncargo test -p machine-spirit\n```\nThen **tell me** what it said. " +
      "This line is long enough to wrap a few times in a narrow panel, so the scrolling and the wrapping can be seen. ".repeat(3),
    40,
  ),
);
button(g2, "failed turn", () => {
  turn += 1;
  const id = `reply-${turn}`;
  emit({ type: "reply_start", id });
  setTimeout(() => {
    emit({ type: "reply_end", id });
    emit({ type: "show", announcement: announcement("failed", "My link to Claude is spent until 17:00.", { source: "system" }), hold_ms: 10000 });
  }, 900);
});
const g3 = group("Updates");
for (const mood of ["info", "done", "failed", "needs-you"] as Mood[]) {
  button(g3, mood, () => emit({ type: "show", announcement: announcement(mood, LINES[mood], { source: "watcher" }), hold_ms: 10000 }));
}
controls.append(log);

panel.start().then(() => emit({ type: "init", entries: sample, speak_replies: false, brain: "Claude · haiku", docked: true, hotkey: "Ctrl+Alt+Space" }));
