// The caption box in the DOM: a dark data slate with a thin brass edge and cyan text,
// sitting over the bottom of the bust. Only textContent is set from data, never HTML.
import type { CaptionView } from "./caption";

export interface CaptionHandlers {
  dismiss(): void;
  /** Clicked the slate's text: show history. */
  open(): void;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

export class CaptionBox {
  readonly root = el("section", "slate");
  private meta = el("span", "slate-meta-text");
  private listen = el("span", "slate-listen", "● Listening");
  private body = el("div", "slate-body");
  private line = el("p", "slate-line");
  private detail = el("p", "slate-detail");
  private history = el("ol", "slate-history");
  private heard = el("p", "slate-heard");
  private reply = el("p", "slate-reply");
  private hint = el("p", "slate-hint");
  readonly dismissBtn = el("button", "slate-btn slate-dismiss", "Dismiss");

  constructor(h: CaptionHandlers) {
    this.root.setAttribute("aria-live", "polite");
    const head = el("header", "slate-meta");
    head.append(el("span", "slate-dot"), this.meta, this.listen);
    this.body.append(this.line, this.detail, this.history, this.heard, this.reply, this.hint);
    const controls = el("footer", "slate-controls");
    controls.append(this.dismissBtn);
    this.root.append(head, this.body, controls);
    for (const c of ["tl", "tr", "bl", "br"]) this.root.append(el("i", `slate-corner ${c}`));

    this.dismissBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      h.dismiss();
    });
    this.body.addEventListener("click", () => h.open());
  }

  render(v: CaptionView): void {
    this.root.dataset.mode = v.mode;
    if (v.mood) this.root.dataset.mood = v.mood;
    else delete this.root.dataset.mood;
    this.meta.textContent = v.meta;
    this.listen.hidden = !v.listening;
    this.line.textContent = v.text;
    this.line.hidden = v.text === "";
    this.detail.textContent = v.detail ?? "";
    this.detail.hidden = !v.detail;

    this.history.replaceChildren(
      ...v.history.map((h) => {
        const li = el("li", "slate-history-item");
        li.dataset.mood = h.mood;
        li.append(el("span", "slate-history-meta", h.meta), el("span", "slate-history-text", h.text));
        return li;
      }),
    );
    this.history.hidden = v.history.length === 0;

    this.heard.textContent = v.heard ? `“${v.heard.text}”` : "";
    this.heard.hidden = !v.heard;
    this.heard.classList.toggle("partial", v.heard?.final === false);
    this.reply.textContent = v.reply ?? "";
    this.reply.hidden = !v.reply;
    this.hint.textContent = v.hint ?? "";
    this.hint.hidden = !v.hint;

    this.dismissBtn.title =
      v.dismiss === "cancel_send" ? "Do not send what was heard" : v.dismiss === "dismiss" ? "Dismiss this update" : "Close";
    // Keep the newest words in view.
    if (v.heard || v.reply !== null) this.body.scrollTop = this.body.scrollHeight;
    else this.body.scrollTop = 0;
  }

}
