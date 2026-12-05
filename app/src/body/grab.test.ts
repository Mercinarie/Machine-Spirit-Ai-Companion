import { describe, expect, it } from "vitest";
import { GRIPS, movedEnough } from "./grab";

describe("grab", () => {
  it("a press becomes a drag only after it moves a few pixels", () => {
    const at = { x: 100, y: 100 };
    expect(movedEnough(at, { x: 102, y: 103 })).toBe(false);
    expect(movedEnough(at, { x: 104, y: 103 })).toBe(true);
    expect(movedEnough(at, { x: 100, y: 94 })).toBe(true);
  });

  it("there is one grip in each corner", () => {
    expect([...GRIPS].sort()).toEqual(["bl", "br", "tl", "tr"]);
  });
});
