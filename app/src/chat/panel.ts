// The chat panel's view: a title bar in his hood's red (drag it to move the panel), the
// status line, the conversation with past updates in line, and the input box. It draws
// ChatLog's lines and tells the core what the owner did; it decides nothing else.
import type { ChatBridge } from "./bridge";
import { format, type Block, type Span } from "./format";
import { ChatLog, type Line } from "./log";
import { isPanelEvent, type PanelEvent } from "./protocol";

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** "14:02" today, "5 Dec 14:02" before. */
export function when(t: number, now = Date.now()): string {
  const d = new Date(t);
  const hm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  const n = new Date(now);
  if (d.toDateString() === n.toDateString()) return hm;
  return `${d.getDate()} ${d.toLocaleString("en-GB", { month: "short" })} ${hm}`;
}

function spanNodes(spans: Span[]): Node[] {
  return spans.map((s) => (s.kind === "text" ? document.createTextNode(s.text) : el(s.kind, undefined, s.text)));
}

function blockNodes(blocks: Block[]): HTMLElement[] {
  return blocks.map((b) => {
    if (b.kind === "pre") return el("pre", undefined, b.text);
    if (b.kind === "list") {
      const ul = el("ul");
      for (const item of b.items) {
        const li = el("li");
        li.append(...spanNodes(item));
        ul.append(li);
      }
      return ul;
    }
    const p = el("p");
    p.append(...spanNodes(b.spans));
    return p;
  });
}

const SOURCE: Record<string, string> = { watcher: "Orca", say: "say", roundup: "roundup", system: "spirit" };

export class Panel {
  readonly log = new ChatLog();
  private readonly list = el("ol", "chat-log");
  private readonly input = el("textarea", "chat-text");
  private readonly send = el("button", "chat-send", "Send");
  private readonly stop = el("button", "chat-stop", "Stop");
  private readonly speak = el("input", "chat-speak");
  private readonly brain = el("span", "chat-brain", "…");
  private readonly state = el("span", "chat-state");
  private readonly dock = el("button", "chat-icon chat-dock", "⇲");
  private readonly empty = el("li", "chat-empty", "Nothing said yet. Ask him something.");
  private readonly drawn = new Map<string, { li: HTMLElement; text: string; live: boolean; brain?: string }>();
  private echoTimer: number | undefined;

  constructor(
    private readonly root: HTMLElement,
    private readonly bridge: ChatBridge,
  ) {
    const shell = el("div", "chat");

    const bar = el("header", "chat-bar");
    bar.title = "Drag to move";
    const sigil = el("span", "chat-sigil");
    const title = el("span", "chat-title", "Machine Spirit");
    this.dock.title = "Dock beside him";
    this.dock.hidden = true;
    const close = el("button", "chat-icon chat-close", "✕");
    close.title = "Close (Esc)";
    bar.append(sigil, title, this.dock, close);
    bar.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
      e.preventDefault();
      this.bridge.invoke("chat_move_start");
    });
    this.dock.addEventListener("click", () => this.bridge.invoke("chat_dock"));
    close.addEventListener("click", () => this.bridge.invoke("chat_close"));

    const status = el("div", "chat-status");
    status.append(this.brain, this.state);

    this.list.setAttribute("aria-live", "polite");
    this.list.append(this.empty);

    const form = el("form", "chat-form");
    this.input.rows = 2;
    this.input.placeholder = "Ask him. /orca … goes to Orca.";
    this.input.maxLength = 4000;
    this.input.setAttribute("aria-label", "Your question");
    this.send.type = "submit";
    this.stop.type = "button";
    this.stop.hidden = true;
    this.stop.title = "Stop the answer";
    form.append(this.input, this.send, this.stop);
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      this.submit();
    });
    this.input.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        this.submit();
      }
    });
    this.stop.addEventListener("click", () => {
      if (this.log.streaming) this.bridge.invoke("chat_stop", { id: this.log.streaming });
    });

    const foot = el("footer", "chat-foot");
    const label = el("label", "chat-speak-label");
    this.speak.type = "checkbox";
    label.append(this.speak, document.createTextNode(" Speak replies"));
    this.speak.addEventListener("change", () => this.bridge.invoke("chat_speak", { on: this.speak.checked }));
    const hint = el("span", "chat-hint", "Enter sends · Esc closes");
    hint.title = "Enter sends · Shift+Enter makes a new line · Esc closes";
    foot.append(label, hint);

    shell.append(bar, status, this.list, form, foot);
    this.root.append(shell);

    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        this.bridge.invoke("chat_close");
      }
    });
    window.addEventListener("focus", () => this.input.focus());
    // No browser menu, and no reload or print keys: it is a panel, not a page.
    document.addEventListener("contextmenu", (e) => {
      if (!(e.target as HTMLElement).closest("textarea")) e.preventDefault();
    });
  }

  /** Starts listening, then asks the core for the conversation. */
  async start(): Promise<void> {
    await this.bridge.onEvent((e) => this.handle(e));
    this.bridge.invoke("chat_ready");
    this.input.focus();
  }

  handle(raw: unknown): void {
    if (!isPanelEvent(raw)) {
      console.warn("chat: ignored an event it does not know", raw);
      return;
    }
    const e: PanelEvent = raw;
    if (e.type === "init") {
      this.brain.textContent = e.brain;
      this.speak.checked = e.speak_replies;
      this.dock.hidden = e.docked;
      this.input.placeholder = `Ask him. /orca … goes to Orca.${e.hotkey ? ` ${e.hotkey} opens and closes this.` : ""}`;
    } else if (e.type === "docked") {
      this.dock.hidden = e.docked;
    } else if (e.type === "lane") {
      // Each answer says where it came from: Claude, the local model or the rules.
      this.brain.textContent = e.brain;
    }
    if (this.log.apply(e, Date.now())) this.render();
  }

  private submit(): void {
    const text = this.input.value.trim();
    if (text === "") return;
    this.log.sent(text, Date.now());
    this.bridge.invoke("chat_send", { text });
    this.input.value = "";
    window.clearTimeout(this.echoTimer);
    // The core ignores a question while it is listening to the microphone or sending to
    // Orca; the words come back to the box instead of vanishing.
    this.echoTimer = window.setTimeout(() => {
      const back = this.log.unanswered(Date.now());
      if (back !== null && this.input.value.trim() === "") {
        this.input.value = back;
        this.state.textContent = "Busy listening; send again in a moment";
      }
    }, 3100);
  }

  /** Draws the lines, keeping the scroll at the bottom when it was there. */
  private render(): void {
    const atBottom = this.list.scrollHeight - this.list.scrollTop - this.list.clientHeight < 24;
    const keep = new Set(this.log.lines.map((l) => l.key));
    for (const [k, d] of this.drawn) {
      if (!keep.has(k)) {
        d.li.remove();
        this.drawn.delete(k);
      }
    }
    let prev: HTMLElement | null = null;
    for (const l of this.log.lines) {
      let d = this.drawn.get(l.key);
      if (!d) {
        d = { li: el("li"), text: "\u0000", live: !l.live };
        this.drawn.set(l.key, d);
      }
      if (d.text !== l.text || d.live !== !!l.live || d.brain !== l.brain) {
        this.fill(d.li, l);
        d.text = l.text;
        d.live = !!l.live;
        d.brain = l.brain;
      }
      const want: ChildNode | null = prev ? prev.nextSibling : this.list.firstChild;
      if (want !== d.li) this.list.insertBefore(d.li, want);
      prev = d.li;
    }
    this.empty.hidden = this.log.lines.length > 0;
    if (this.empty.parentNode !== this.list) this.list.append(this.empty);
    const streaming = this.log.streaming !== null;
    this.send.hidden = streaming;
    this.stop.hidden = !streaming;
    this.state.textContent = streaming ? "answering…" : "";
    if (atBottom) this.list.scrollTop = this.list.scrollHeight;
  }

  private fill(li: HTMLElement, l: Line): void {
    li.className = `chat-line chat-${l.kind}${l.live ? " live" : ""}${l.toOrca ? " to-orca" : ""}`;
    if (l.mood) li.dataset.mood = l.mood;
    const who =
      l.kind === "owner"
        ? `You${l.toOrca ? " → Orca" : ""}${l.origin === "voice" ? " · spoken" : ""}`
        : l.kind === "spirit"
          ? `Spirit${l.brain ? ` · ${l.brain.replace(/^claude-/, "")}` : ""}`
          : `Update · ${SOURCE[l.source ?? "system"] ?? l.source}`;
    const meta = el("div", "chat-meta");
    meta.append(el("span", "chat-who", who), el("time", "chat-when", when(l.t)));
    const body = el("div", "chat-body");
    if (l.kind === "spirit") {
      body.append(...blockNodes(format(l.text)));
      if (l.live) body.append(el("span", "chat-cursor", l.text === "" ? "thinking" : ""));
    } else {
      body.append(el("p", undefined, l.text));
      if (l.detail) body.append(el("p", "chat-detail", l.detail));
    }
    li.replaceChildren(meta, body);
  }
}
