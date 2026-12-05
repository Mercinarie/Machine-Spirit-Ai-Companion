// The body: takes core events (contract 2.3), runs the state machine, drives the scene
// and the caption box, and tells the core what the owner did. It decides nothing about
// what to announce; the core does.
import type { CoreBridge } from "../bridge";
import { BODY_EVENT_TYPES, isBodyEvent, type BodyEvent, type HitRect, type Side } from "../protocol";
import { describe } from "../scene/model";
import { TalkMotion } from "../scene/motions";
import { FRAMING, MIN_BOX_TOP_AT } from "../scene/standin";
import { DEFAULT_GLOW_STRENGTH, loadModel, MODEL_URLS, Stage } from "../scene/stage";
import { Caption } from "./caption";
import { CaptionBox } from "./caption-view";
import { RenderLoop, type FrameMode } from "./frame-limiter";
import { Glow, LEVEL_STALE_MS, lidOpen, type GlowInput } from "./glow";
import { compose } from "./compose";
import { GRIP_LINGER_MS, GRIPS, movedEnough } from "./grab";
import { BodyMachine, REVEAL_HOLD_MS, type Effect } from "./machine";
import { slideX } from "./side";

export interface BodyOptions {
  /** Model URLs to try in order (dev.html's ?model= overrides). */
  modelUrls?: string[];
  /** Show the frame counter overlay. */
  overlay?: boolean;
  /** Seed for the idle accents. */
  seed?: number;
}

/** Live numbers for the dev overlay and the tests in the real window. */
export interface BodyStats {
  state: string;
  mode: FrameMode;
  fps: number;
  drawn: number;
  model: string;
  hit: HitRect[];
}

const now = () => performance.now();

/** The named setting for the eye glow: CSS variable `--eye-glow` (0.3 to 4). */
export function glowStrength(el: Element): number {
  const raw = parseFloat(getComputedStyle(el).getPropertyValue("--eye-glow"));
  return Number.isFinite(raw) ? Math.min(4, Math.max(0.3, raw)) : DEFAULT_GLOW_STRENGTH;
}

/**
 * The named setting for where the caption box starts on the model: CSS variable
 * `--slate-top-at` (model heights from the bust's base), clamped so the cut stays hidden.
 */
export function boxTopAt(el: Element): number {
  const raw = parseFloat(getComputedStyle(el).getPropertyValue("--slate-top-at"));
  if (!Number.isFinite(raw)) return FRAMING.boxTopAt;
  if (raw < MIN_BOX_TOP_AT) console.warn(`body: --slate-top-at ${raw} is below ${MIN_BOX_TOP_AT}; the cut could show`);
  return Math.min(0.6, Math.max(MIN_BOX_TOP_AT, raw));
}

function easeOutCubic(p: number): number {
  return 1 - (1 - p) ** 3;
}

export class Body {
  readonly machine: BodyMachine;
  readonly caption = new Caption();
  readonly loop: RenderLoop;
  stage!: Stage;
  modelInfo = "loading";
  hit: HitRect[] = [];

  private stageEl = document.createElement("div");
  private canvasHost = document.createElement("div");
  private box: CaptionBox;
  private overlayEl: HTMLElement | null = null;
  private glow = new Glow();
  private talk = new TalkMotion();
  private listenBlend = 0;
  private level = 0;
  private levelAt = -Infinity;
  private lastFrame: number | null = null;
  private lastHitJson = "";
  private housekeeping: number | null = null;
  private ready = false;
  private queued: unknown[] = [];
  /** The corner grips for resizing, shown while the pointer is on the body. */
  private grips: HTMLElement[] = [];
  private gripsShown = false;
  private gripHide: number | null = null;
  /** Where a press on the character started (screen pixels), until it becomes a drag. */
  private press: { x: number; y: number } | null = null;
  /** The last press became a drag, so its click (if one comes) does not open the history. */
  private dragged = false;
  /** The side of its monitor the window is on (the core's `side` event). */
  side: Side = "right";

  constructor(
    private root: HTMLElement,
    private bridge: CoreBridge,
    private opts: BodyOptions = {},
  ) {
    this.machine = new BodyMachine(opts.seed ?? 1);
    this.stageEl.className = "stage";
    this.canvasHost.className = "canvas-host";
    this.box = new CaptionBox({
      dismiss: () => this.onDismiss(),
      open: () => this.bridge.invoke("open_history"),
    });
    this.stageEl.append(this.canvasHost, this.box.root);
    this.root.append(this.stageEl);
    this.stageEl.style.visibility = "hidden";

    this.loop = new RenderLoop({ mode: (t) => this.mode(t), frame: (t) => this.frame(t) });

    this.stageEl.addEventListener("pointerenter", () => {
      this.machine.setPaused("pointer", true);
      this.showGrips();
    });
    this.stageEl.addEventListener("pointerleave", () => {
      this.machine.setPaused("pointer", false);
      this.hideGripsSoon();
    });
    this.canvasHost.addEventListener("click", (e) => {
      if (this.dragged) {
        this.dragged = false;
        return;
      }
      if (this.overCharacter(e)) this.bridge.invoke("open_history");
    });
    // Press and drag the character to move the window anywhere; the core moves it.
    this.canvasHost.addEventListener("pointerdown", (e) => {
      this.dragged = false;
      this.press = e.button === 0 && this.overCharacter(e) ? { x: e.screenX, y: e.screenY } : null;
    });
    this.canvasHost.addEventListener("pointermove", (e) => {
      if (!this.press) return;
      if ((e.buttons & 1) === 0) {
        this.press = null;
      } else if (movedEnough(this.press, { x: e.screenX, y: e.screenY })) {
        this.press = null;
        this.dragged = true;
        this.bridge.invoke("move_start");
      }
    });
    this.canvasHost.addEventListener("pointerup", () => (this.press = null));
    for (const grip of GRIPS) {
      const g = document.createElement("div");
      g.className = `grip grip-${grip}`;
      g.title = "Drag to resize";
      g.addEventListener("pointerenter", () => this.showGrips());
      g.addEventListener("pointerleave", () => this.hideGripsSoon());
      g.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        g.setPointerCapture(e.pointerId);
        this.root.classList.add("resizing");
        this.bridge.invoke("resize_start", { grip });
      });
      g.addEventListener("pointerup", () => this.root.classList.remove("resizing"));
      g.addEventListener("lostpointercapture", () => this.root.classList.remove("resizing"));
      this.grips.push(g);
      this.root.append(g);
    }
    this.stageEl.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      this.bridge.invoke("context_menu");
    });
    document.addEventListener("visibilitychange", () => (document.hidden ? this.loop.stop() : this.loop.wake()));
    new ResizeObserver(() => this.layoutSize()).observe(this.root);
  }

  /** Loads the model, starts listening, and tells the core `body_ready()`. */
  async start(): Promise<void> {
    this.overlay(this.opts.overlay ?? false);
    this.stage = new Stage(this.canvasHost);
    this.layoutSize();
    await this.bridge.onEvent((e) => this.handle(e));
    try {
      const { parts, url } = await loadModel(this.opts.modelUrls ?? MODEL_URLS);
      this.stage.setModel(parts);
      this.machine.lengths = { ...this.machine.lengths, ...this.stage.clipLengths() };
      this.modelInfo = `${url.split("/").pop()} · ${describe(parts)}`;
    } catch (e) {
      console.error("body: no model", e);
      this.modelInfo = "no model";
    }
    this.layoutSize();
    this.ready = true;
    for (const e of this.queued.splice(0)) this.handle(e);
    this.bridge.invoke("body_ready");
  }

  /** One core-to-body event. Anything that is not a contract 2.3 event is ignored. */
  handle(raw: unknown): void {
    if (!isBodyEvent(raw)) {
      console.warn("body: ignored an event that is not in contract 2.3", raw);
      return;
    }
    if (!this.ready) {
      this.queued.push(raw);
      return;
    }
    const e: BodyEvent = raw;
    if (e.type === "side") {
      this.setSide(e.side);
      return;
    }
    const t = now();
    // Bring the clock up to now first (frames may have been stopped while hidden).
    this.effects(this.machine.tick(t));
    let fx: Effect[] = [];
    switch (e.type) {
      case "show":
        this.caption.onShow(e.announcement);
        this.machine.setPaused("heard", false);
        fx = this.machine.show(e.announcement.mood, e.hold_ms, t);
        break;
      case "speak_start":
        this.machine.setSpeaking(true);
        break;
      case "speak_end":
        this.machine.setSpeaking(false);
        this.level = 0;
        break;
      case "level":
        this.level = Math.max(0, Math.min(1, e.rms));
        this.levelAt = t;
        break;
      case "listening":
        this.caption.onListening(e.on);
        fx = this.machine.setListening(e.on, t);
        break;
      case "heard":
        this.caption.onHeard(e.text, e.final);
        this.machine.setPaused("heard", e.final);
        fx = this.machine.reveal(REVEAL_HOLD_MS, t);
        break;
      case "history":
        this.caption.onHistory(e.items);
        fx = this.machine.reveal(REVEAL_HOLD_MS, t);
        break;
      case "hide":
        fx = this.machine.hide(t);
        break;
      case "reply_start":
        this.caption.onReplyStart(e.id);
        this.machine.setPaused("heard", false);
        this.machine.setPaused("reply", true);
        fx = this.machine.reveal(REVEAL_HOLD_MS, t);
        break;
      case "reply_delta":
        this.caption.onReplyDelta(e.id, e.text);
        this.machine.setPaused("heard", false);
        this.machine.setPaused("reply", true);
        fx = this.machine.reveal(REVEAL_HOLD_MS, t);
        break;
      case "reply_end":
        this.caption.onReplyEnd(e.id);
        this.machine.setPaused("reply", false);
        fx = this.machine.reveal(REVEAL_HOLD_MS, t);
        break;
    }
    if (e.type !== "level" && e.type !== "speak_start" && e.type !== "speak_end") this.renderCaption();
    this.effects(fx);
    if (this.machine.visible) this.stageEl.style.visibility = "visible";
    this.ensureRunning();
  }

  /** Mirrors the side-dependent parts: the slide-in (see `frame`) and the slate's buttons,
   *  which sit on the side nearer the screen edge (CSS `:root[data-side]`). */
  private setSide(side: Side): void {
    this.side = side;
    document.documentElement.dataset.side = side;
  }

  /** Every event type in contract 2.3, for the harness. */
  static readonly eventTypes = BODY_EVENT_TYPES;

  stats(): BodyStats {
    const t = now();
    return {
      state: this.machine.state,
      mode: this.mode(t),
      fps: this.loop.stats.fps(t),
      drawn: this.loop.stats.drawn,
      model: this.modelInfo,
      hit: this.hit,
    };
  }

  private renderCaption(): void {
    this.box.render(this.caption.view());
    this.reportHit();
  }

  private onDismiss(): void {
    const t = now();
    switch (this.caption.dismissAction()) {
      case "cancel_send":
        this.bridge.invoke("cancel_send");
        this.caption.clearHeard();
        this.machine.setPaused("heard", false);
        this.renderCaption();
        break;
      case "dismiss": {
        const id = this.caption.dismissId();
        if (id !== null) this.bridge.invoke("dismiss", { id });
        this.machine.setPaused("reply", false);
        this.effects(this.machine.hide(t));
        break;
      }
      case "close":
        this.effects(this.machine.hide(t));
        break;
    }
    this.ensureRunning();
  }

  private effects(fx: Effect[]): void {
    for (const f of fx) {
      if (f === "hidden") {
        this.stageEl.style.visibility = "hidden";
        this.hideGrips();
        this.caption.clear();
        this.renderCaption();
        this.bridge.invoke("hidden");
      } else if (f === "layout") {
        this.reportHit();
      }
    }
  }

  private mode(t: number): FrameMode {
    if (!this.machine.visible || document.hidden) return "stopped";
    const g = this.glowInput(t);
    if (this.machine.animating(t) || !this.glow.settled(g) || !this.talk.still || this.blendMoving()) return "animating";
    return "idle";
  }

  private blendMoving(): boolean {
    const target = this.machine.listeningOn ? 1 : 0;
    return Math.abs(target - this.listenBlend) > 0.005;
  }

  private glowInput(t: number): GlowInput {
    const shot = this.machine.oneShot(t);
    const fresh = t - this.levelAt < LEVEL_STALE_MS;
    return {
      level: fresh ? this.level : 0,
      listening: this.machine.listeningOn,
      failedT: shot && shot.name === "failed" ? shot.t : null,
      lidOpen: lidOpen(shot && (shot.name === "blink" || shot.name === "eye_refocus") ? { name: shot.name, t: shot.t } : null),
    };
  }

  private frame(t: number): void {
    const dt = this.lastFrame === null ? 16 : Math.min(100, t - this.lastFrame);
    this.lastFrame = t;
    this.effects(this.machine.tick(t));
    if (!this.machine.visible) {
      this.lastFrame = null;
      return;
    }

    // Slide in from the corner and fade; the caption box moves with the character. From
    // the right edge in a right corner, from the left edge in a left one.
    const p = this.machine.presence(t);
    const e = easeOutCubic(p);
    const entering = this.machine.state === "entering";
    const dx = slideX(entering ? (1 - e) * 90 : (1 - p) * 30, this.side);
    const dy = entering ? (1 - e) * 30 : (1 - p) * 12;
    this.stageEl.style.transform = `translate(${dx.toFixed(1)}px, ${dy.toFixed(1)}px)`;
    this.stageEl.style.opacity = (entering ? Math.min(1, p * 1.6) : p).toFixed(3);

    const g = this.glow.step(this.glowInput(t), dt);
    const talk = this.talk.step(g.level, dt);
    const lt = this.machine.listeningOn ? 1 : 0;
    this.listenBlend += (lt - this.listenBlend) * (1 - Math.exp(-dt / 220));

    const c = compose({
      t,
      shot: this.machine.oneShot(t),
      listeningOn: this.machine.listeningOn,
      listenBlend: this.listenBlend,
      talk,
      has: (n) => this.stage.hasClip(n),
      headBone: this.stage.parts?.head != null,
    });
    this.stage.update(dt, c.pose, c.headTalk, c.clips, g);
    this.stage.render();
    this.updateOverlay(t);
  }

  private ensureRunning(): void {
    if (this.machine.visible) {
      this.loop.wake();
      // The hold timer keeps running even if frames stop (window minimised by the OS).
      if (this.housekeeping === null)
        this.housekeeping = window.setInterval(() => {
          if (!this.loop.running) this.effects(this.machine.tick(now()));
          if (!this.machine.visible && this.housekeeping !== null) {
            clearInterval(this.housekeeping);
            this.housekeeping = null;
          }
        }, 250);
    }
  }

  private layoutSize(): void {
    if (!this.stage) return;
    const w = this.root.clientWidth;
    const h = this.root.clientHeight;
    if (w === 0 || h === 0) return;
    this.stage.setSize(w, h, this.box.root.offsetTop, boxTopAt(this.root));
    this.stage.glowStrength = glowStrength(this.root);
    if (this.machine.visible) {
      this.stage.render();
      this.reportHit();
    }
  }

  /** Shows the corner grips (and makes them clickable). */
  private showGrips(): void {
    if (this.gripHide !== null) {
      clearTimeout(this.gripHide);
      this.gripHide = null;
    }
    if (this.gripsShown || !this.machine.visible) return;
    this.gripsShown = true;
    this.root.classList.add("grips-on");
    this.reportHit();
  }

  /** Hides the grips a moment after the pointer leaves, so it can still reach one. */
  private hideGripsSoon(): void {
    if (this.gripHide !== null) clearTimeout(this.gripHide);
    this.gripHide = window.setTimeout(() => {
      this.gripHide = null;
      if (!this.root.classList.contains("resizing")) this.hideGrips();
    }, GRIP_LINGER_MS);
  }

  private hideGrips(): void {
    if (!this.gripsShown) return;
    this.gripsShown = false;
    this.root.classList.remove("grips-on");
    this.reportHit();
  }

  private overCharacter(e: MouseEvent): boolean {
    const r = this.stage.characterRect();
    if (!r) return false;
    const o = this.root.getBoundingClientRect();
    const x = e.clientX - o.left;
    const y = e.clientY - o.top;
    return x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height;
  }

  /** Tells the core the clickable rectangles, when they changed (contract `hit_regions`). */
  private reportHit(): void {
    let rects: HitRect[] = [];
    const s = this.machine.state;
    if (s !== "hidden" && s !== "leaving") {
      // Offsets inside the stage: the resting place, even while the slide-in moves it.
      const b = this.box.root;
      const box: HitRect = { x: b.offsetLeft, y: b.offsetTop, width: b.offsetWidth, height: b.offsetHeight };
      const ch = this.stage?.characterRect();
      rects = ch ? [ch, box] : [box];
      if (this.gripsShown)
        for (const g of this.grips) rects.push({ x: g.offsetLeft, y: g.offsetTop, width: g.offsetWidth, height: g.offsetHeight });
    }
    const json = JSON.stringify(rects);
    if (json === this.lastHitJson) return;
    this.lastHitJson = json;
    this.hit = rects;
    this.bridge.invoke("hit_regions", { rects });
  }

  private overlay(on: boolean): void {
    if (!on || this.overlayEl) return;
    this.overlayEl = document.createElement("div");
    this.overlayEl.className = "dev-overlay";
    this.root.append(this.overlayEl);
    // Refresh at 4 Hz even when no frames are drawn, so "0 fps while hidden" is visible.
    window.setInterval(() => this.updateOverlay(now()), 250);
  }

  private updateOverlay(t: number): void {
    if (!this.overlayEl) return;
    const s = this.loop.stats;
    this.overlayEl.textContent = `${s.fps(t)} fps · ${s.drawn} drawn · ${this.mode(t)} · ${this.machine.state}`;
  }
}
