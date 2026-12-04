import { describe, expect, it } from "vitest";
import { pose, TalkMotion } from "../scene/motions";
import { compose } from "./compose";
import type { ClipName } from "./machine";

const none = () => false;
const all = () => true;
const talk = pose({ rx: 0.05, rz: 0.02 });

describe("per-feature motion fallback", () => {
  it("the stand-in (no clips, no head bone) gets code motions only", () => {
    const c = compose({ t: 1000, shot: { name: "done", t: 300 }, listeningOn: false, listenBlend: 0, talk, has: none, headBone: false });
    expect(c.clips.size).toBe(0);
    expect(c.headTalk).toBeNull();
    expect(c.pose.rx).toBeGreaterThan(0.05); // nod + talk
  });

  it("the cleaned model plays its clips and puts the talk on the head", () => {
    const c = compose({ t: 1000, shot: { name: "done", t: 300 }, listeningOn: true, listenBlend: 1, talk, has: all, headBone: true });
    expect([...c.clips].sort()).toEqual(["done", "idle", "listening"]);
    expect(c.headTalk).toBe(talk);
    expect(c.pose).toEqual(pose());
  });

  it("a file with some clips: those play, the rest fall back one by one", () => {
    const has = (n: ClipName) => n === "idle" || n === "bow";
    const bow = compose({ t: 0, shot: { name: "bow", t: 700 }, listeningOn: false, listenBlend: 0, talk: pose(), has, headBone: false });
    expect([...bow.clips].sort()).toEqual(["bow", "idle"]);
    expect(bow.pose).toEqual(pose());
    const failed = compose({ t: 0, shot: { name: "failed", t: 400 }, listeningOn: false, listenBlend: 0, talk: pose(), has, headBone: false });
    expect([...failed.clips]).toEqual(["idle"]);
    expect(Math.abs(failed.pose.ry)).toBeGreaterThan(0.01); // the code head shake
  });
});

describe("talking head motion", () => {
  it("nods on syllables and tilts while speaking, then settles", () => {
    const m = new TalkMotion();
    let maxNod = 0;
    let maxTilt = 0;
    for (let t = 0; t < 3000; t += 16) {
      const syl = (t % 180) / 180;
      const p = m.step(0.6 * Math.sin(Math.PI * syl), 16);
      maxNod = Math.max(maxNod, p.rx);
      maxTilt = Math.max(maxTilt, Math.abs(p.rz));
    }
    expect(maxNod).toBeGreaterThan(0.01);
    expect(maxTilt).toBeGreaterThan(0.01);
    expect(maxTilt).toBeLessThanOrEqual(0.035);
    for (let t = 0; t < 4000; t += 16) m.step(0, 16);
    expect(m.still).toBe(true);
  });
});
