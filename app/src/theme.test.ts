// One theme in one place (standalone plan, section 5): no stylesheet but theme.css may hold
// a colour. Every other one names the theme's (var(--brass), color-mix(... var(--red) ...)).
import { describe, expect, it } from "vitest";
import icon from "./../src-tauri/icons/machine-spirit.svg?raw";

/** Every stylesheet under src/, by path from src/. */
const SHEETS = Object.fromEntries(
  Object.entries(import.meta.glob("./**/*.css", { query: "?raw", import: "default", eager: true }) as Record<string, string>).map(
    ([p, css]) => [p.replace(/^\.\//, ""), css],
  ),
);
/** The page entry points, which must load the theme first. */
const ENTRIES = Object.fromEntries(
  Object.entries(
    import.meta.glob(["./main.ts", "./chat/main.ts", "./dev/dev.ts", "./chat/dev.ts"], { query: "?raw", import: "default", eager: true }) as Record<
      string,
      string
    >,
  ).map(([p, src]) => [p.replace(/^\.\//, ""), src]),
);
const NAMED = [
  "black", "white", "red", "green", "blue", "yellow", "orange", "purple", "pink", "gray", "grey",
  "cyan", "magenta", "gold", "silver", "brown", "maroon", "navy", "teal", "olive", "lime", "aqua",
  "fuchsia", "crimson", "ivory", "beige", "tan", "khaki", "coral", "salmon", "violet", "indigo",
];

/** The raw colours in a stylesheet: hex, colour functions, and colour names as values. */
export function rawColours(css: string): string[] {
  const text = css
    .replace(/\/\*[\s\S]*?\*\//g, "") // comments
    .replace(/var\(--[\w-]+\)/g, "var()") // references to the theme
    .replace(/--[\w-]+/g, "--x"); // custom property and keyframe names
  const found: string[] = [];
  for (const m of text.matchAll(/#[0-9a-fA-F]{3,8}\b/g)) found.push(m[0]);
  for (const m of text.matchAll(/\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/gi)) found.push(m[0]);
  // Colour names, only where a value is (after a colon, up to the semicolon).
  for (const decl of text.matchAll(/:([^;{}]*)[;}]/g)) {
    for (const w of decl[1].toLowerCase().match(/[a-z-]+/g) ?? []) if (NAMED.includes(w)) found.push(w);
  }
  return found;
}

describe("the theme", () => {
  it("is the only stylesheet with colours in it", () => {
    expect(Object.keys(SHEETS)).toEqual(expect.arrayContaining(["theme.css", "style.css", "chat/chat.css", "dev/dev.css"]));
    for (const [p, css] of Object.entries(SHEETS)) {
      if (p === "theme.css") continue;
      expect(rawColours(css), p).toEqual([]);
    }
    expect(rawColours(SHEETS["theme.css"]).length).toBeGreaterThan(10);
  });

  it("has the tokens the plan names, from the repo's colours", () => {
    const theme = SHEETS["theme.css"];
    const token = (name: string) => theme.match(new RegExp(`--${name}:\\s*([^;]+);`))?.[1].trim();
    expect(token("slate-bg")).toBe("rgb(8, 16, 18)");
    expect(token("slate-bg-2")).toBe("rgb(14, 26, 29)");
    expect(token("brass")).toBe("#b4925a");
    expect(token("brass-dim")).toBe("#6f5a37");
    expect(token("brass-bright")).toBe("#e3c58e");
    expect(token("amber")).toBe("#ffb04a");
    expect(token("red")).toBe("#ff7a6b");
    expect(token("green")).toBe("#9cf2a0");
    expect(token("cyan")).toBe("#8ef0ff");
    expect(token("cyan-dim")).toBe("#5fb6c4");
    // The hood's reds and bone, from the tray icon.
    for (const name of ["hood-red", "hood-red-deep", "hood-shadow", "bone"]) {
      const v = token(name)!;
      expect(icon, `${name} ${v} is in the icon`).toContain(`fill="${v}"`);
    }
  });

  it("catches raw colours", () => {
    expect(rawColours("a { color: #fff; }")).toEqual(["#fff"]);
    expect(rawColours("a { background: rgba(0, 0, 0, 0.5); }")).toEqual(["rgba("]);
    expect(rawColours("a { border: 1px solid red; }")).toEqual(["red"]);
    expect(rawColours("a { color: var(--red); border-color: var(--hood-red); }")).toEqual([]);
    expect(rawColours("a { color: color-mix(in srgb, var(--brass) 30%, transparent); }")).toEqual([]);
    expect(rawColours("/* #fff red */ @keyframes slate-blink { 50% { opacity: 0.3; } }")).toEqual([]);
  });

  it("is loaded by every page before its own stylesheet", () => {
    expect(Object.keys(ENTRIES).sort()).toEqual(["chat/dev.ts", "chat/main.ts", "dev/dev.ts", "main.ts"]);
    for (const [entry, src] of Object.entries(ENTRIES)) {
      const theme = src.indexOf("theme.css");
      expect(theme, entry).toBeGreaterThan(-1);
      const own = src.search(/import "[^"]*(style|chat)\.css"/);
      expect(theme, entry).toBeLessThan(own);
    }
  });
});
