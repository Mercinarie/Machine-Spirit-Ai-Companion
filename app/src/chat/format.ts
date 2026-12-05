// Light formatting for answers (standalone plan, section 5: "light formatted text with no
// raw HTML"). Text becomes blocks of spans; the view makes DOM nodes from them with
// textContent only, so nothing in an answer is ever parsed as HTML.

export type Span = { kind: "text" | "code" | "strong"; text: string };
export type Block = { kind: "p"; spans: Span[] } | { kind: "list"; items: Span[][] } | { kind: "pre"; text: string };

/** `code` and **strong** inside one paragraph or list item. */
export function spans(text: string): Span[] {
  const out: Span[] = [];
  const re = /`([^`\n]+)`|\*\*([^*\n]+)\*\*/g;
  let last = 0;
  for (let m = re.exec(text); m !== null; m = re.exec(text)) {
    if (m.index > last) out.push({ kind: "text", text: text.slice(last, m.index) });
    out.push(m[1] !== undefined ? { kind: "code", text: m[1] } : { kind: "strong", text: m[2] });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) });
  return out;
}

const BULLET = /^\s*(?:[-*•]|\d+[.)])\s+/;

/** Paragraphs (split at blank lines; single line breaks kept), lists ("- ", "* ", "1. ")
 *  and fenced code blocks (```). An unclosed fence (still streaming) runs to the end. */
export function format(text: string): Block[] {
  const blocks: Block[] = [];
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  let para: string[] = [];
  let list: string[] | null = null;
  const flush = () => {
    if (para.length > 0) blocks.push({ kind: "p", spans: spans(para.join("\n")) });
    para = [];
    if (list) blocks.push({ kind: "list", items: list.map(spans) });
    list = null;
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^\s*```/.test(line)) {
      flush();
      const code: string[] = [];
      for (i++; i < lines.length && !/^\s*```/.test(lines[i]); i++) code.push(lines[i]);
      blocks.push({ kind: "pre", text: code.join("\n") });
      continue;
    }
    if (line.trim() === "") {
      flush();
    } else if (BULLET.test(line)) {
      if (para.length > 0) {
        blocks.push({ kind: "p", spans: spans(para.join("\n")) });
        para = [];
      }
      (list ??= []).push(line.replace(BULLET, ""));
    } else if (list && /^\s{2,}\S/.test(line)) {
      list[list.length - 1] += ` ${line.trim()}`; // a list item's next line
    } else {
      if (list) {
        blocks.push({ kind: "list", items: list.map(spans) });
        list = null;
      }
      para.push(line);
    }
  }
  flush();
  return blocks;
}
