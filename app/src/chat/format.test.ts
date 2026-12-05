import { describe, expect, it } from "vitest";
import { format, spans } from "./format";

describe("light formatting", () => {
  it("keeps plain text plain, line breaks and all", () => {
    expect(format("Fifty-one.")).toEqual([{ kind: "p", spans: [{ kind: "text", text: "Fifty-one." }] }]);
    expect(format("one\ntwo")).toEqual([{ kind: "p", spans: [{ kind: "text", text: "one\ntwo" }] }]);
    expect(format("one\n\ntwo").length).toBe(2);
    expect(format("")).toEqual([]);
  });

  it("finds code and strong, and leaves anything else as text", () => {
    expect(spans("run `cleanmgr` **now** <b>x</b>")).toEqual([
      { kind: "text", text: "run " },
      { kind: "code", text: "cleanmgr" },
      { kind: "text", text: " " },
      { kind: "strong", text: "now" },
      { kind: "text", text: " <b>x</b>" },
    ]);
    expect(spans("a ` b")).toEqual([{ kind: "text", text: "a ` b" }]);
  });

  it("makes lists and code blocks", () => {
    const b = format("Three rites:\n- one\n- two `x`\n  more of two\n1. three\nDone.");
    expect(b.map((x) => x.kind)).toEqual(["p", "list", "p"]);
    const list = b[1];
    expect(list.kind === "list" && list.items.length).toBe(3);
    expect(list.kind === "list" && list.items[1]).toEqual([
      { kind: "text", text: "two " },
      { kind: "code", text: "x" },
      { kind: "text", text: " more of two" },
    ]);
    expect(format("Run:\n```\ncargo test\n  -p x\n```\nThen tell me.")).toEqual([
      { kind: "p", spans: [{ kind: "text", text: "Run:" }] },
      { kind: "pre", text: "cargo test\n  -p x" },
      { kind: "p", spans: [{ kind: "text", text: "Then tell me." }] },
    ]);
    // Still streaming: an open fence runs to the end.
    expect(format("```\nhalf").at(-1)).toEqual({ kind: "pre", text: "half" });
  });
});
