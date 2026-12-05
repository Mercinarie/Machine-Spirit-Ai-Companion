// dev.html: the body in an ordinary browser, driven by buttons, one for every event in
// contract 2.3 (plan Lane A task 8). A fake bridge logs what the body sends to the core.
//
// Query: ?model=/model/x.glb (try this model first), ?bg=light|dark|checker, ?seed=n,
//        ?guides (lines across the model at heights 0, 0.05 … 0.2; magenta = the cut),
//        ?demo (the self-fed demo loop the VITE_MS_DEMO test build runs)
import "../theme.css";
import "../style.css";
import "./dev.css";
import { Body } from "../body/body";
import type { CoreBridge } from "../bridge";
import { MODEL_URLS } from "../scene/stage";
import type { BodyEvent, Mood } from "../protocol";
import { historyEvent, LINES, LONG_LINE, runDemo, show, speak } from "./samples";

const q = new URLSearchParams(location.search);
const controls = document.getElementById("controls")!;
const desk = document.getElementById("desk")!;
desk.dataset.bg = q.get("bg") ?? "checker";

const log = document.createElement("ol");
log.className = "log";
const sent: { cmd: string; args?: unknown }[] = [];
function record(cmd: string, args?: unknown): void {
  sent.push({ cmd, args });
  const li = document.createElement("li");
  li.textContent = args === undefined ? cmd : `${cmd} ${JSON.stringify(args)}`;
  log.prepend(li);
  while (log.children.length > 40) log.lastChild!.remove();
}

const bridge: CoreBridge = {
  async onEvent() {},
  invoke(cmd, ...args) {
    record(cmd, args[0]);
  },
};

const model = q.get("model");
const body = new Body(document.getElementById("app")!, bridge, {
  overlay: true,
  modelUrls: model ? [model, ...MODEL_URLS] : MODEL_URLS,
  seed: Number(q.get("seed") ?? 1),
});
const emit = (e: BodyEvent) => body.handle(e);

function group(title: string): HTMLElement {
  const g = document.createElement("fieldset");
  const l = document.createElement("legend");
  l.textContent = title;
  g.append(l);
  controls.append(g);
  return g;
}

function button(parent: HTMLElement, label: string, fn: () => void, id?: string): HTMLButtonElement {
  const b = document.createElement("button");
  b.textContent = label;
  if (id) b.id = id;
  b.addEventListener("click", fn);
  parent.append(b);
  return b;
}

// show
const g1 = group("show (hold 10 s)");
for (const m of ["info", "done", "failed", "needs-you"] as Mood[]) button(g1, m, () => emit(show(m, LINES[m])), `show-${m}`);
button(g1, "long text + item", () => emit(show("done", LONG_LINE, 15000, { item: 12, dispatch: "ctx_000000000001" })), "show-long");
button(g1, "with detail field", () => emit(show("needs-you", LINES["needs-you"], 15000, { detail: "Three samples are in assets/voice-samples: deep, filtered and crackling. Pick one by ear." })), "show-detail");

// voice out
const g2 = group("voice out");
let stopSpeech: (() => void) | null = null;
button(g2, "speak_start", () => emit({ type: "speak_start" }), "speak_start");
button(g2, "speak_end", () => emit({ type: "speak_end" }), "speak_end");
const lvl = document.createElement("input");
lvl.type = "range";
lvl.min = "0";
lvl.max = "1";
lvl.step = "0.01";
lvl.value = "0.5";
button(g2, "level", () => emit({ type: "level", rms: Number(lvl.value) }), "level");
g2.append(lvl);
button(g2, "simulate 4 s of speech", () => {
  stopSpeech?.();
  stopSpeech = speak(emit, 4000);
}, "speech");

// voice in
const g3 = group("voice in");
button(g3, "listening on", () => emit({ type: "listening", on: true }), "listening-on");
button(g3, "listening off", () => emit({ type: "listening", on: false }), "listening-off");
button(g3, "heard (partial)", () => emit({ type: "heard", text: "Start the bake on", final: false }), "heard-partial");
button(g3, "heard (final)", () => emit({ type: "heard", text: "Start the bake on the eye", final: true }), "heard-final");

// history and hide
const g4 = group("history / hide");
button(g4, "history", () => emit(historyEvent()), "history");
button(g4, "hide", () => emit({ type: "hide" }), "hide");

// backdrop
const g5 = group("backdrop");
for (const bg of ["checker", "light", "dark"]) button(g5, bg, () => (desk.dataset.bg = bg));

const g6 = group("body → core");
g6.append(log);

// For automated screenshots: window.__harness.
Object.assign(window, { __harness: { body, emit, sent, show, historyEvent } });

body.start().then(() => {
  if (q.has("guides")) body.stage.showGuides([0, 0.05, 0.1, 0.15, 0.2]);
  if (q.has("demo")) runDemo(emit);
  document.title = "ready";
});
