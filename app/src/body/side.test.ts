import { describe, expect, it } from "vitest";
import { slideX } from "./side";

describe("side", () => {
  it("slides in from the right in a right corner and from the left in a left one", () => {
    expect(slideX(90, "right")).toBe(90);
    expect(slideX(90, "left")).toBe(-90);
    expect(slideX(0, "left")).toBe(-0);
  });
});
