// The swap test (plan Lane A): a model carrying the contract's node and clip names takes
// the named-clip and material paths; a nameless mesh (like the stand-in) takes every
// fallback. Same code, no switch.
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { describe, expect, it } from "vitest";
import { ClipPlayer } from "./clips";
import { CLIP_NAMES, describe as describeParts, prepareModel } from "./model";
import { pose } from "./motions";
import { STANDIN } from "./standin";
import { BONES, CLIP_HEAD_ANGLE, CLIP_SECONDS, makeContractGlb } from "./__fixtures__/make-fixture";

function parse(bytes: Uint8Array): Promise<{ scene: THREE.Group; animations: THREE.AnimationClip[] }> {
  const buf = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
  return new Promise((resolve, reject) => new GLTFLoader().parse(buf, "", resolve, reject));
}

/** Rotation of the head bone about X, in radians. */
function headAngle(head: THREE.Bone): number {
  return new THREE.Euler().setFromQuaternion(head.quaternion, "XYZ").x;
}

describe("swap test: a model made to contract 2.6", async () => {
  const gltf = await parse(makeContractGlb());
  const parts = prepareModel(gltf.scene, gltf.animations);

  it("finds every named feature", () => {
    expect([...parts.clips.keys()].sort()).toEqual([...CLIP_NAMES].sort());
    expect(parts.eye?.name).toBe("Eye");
    expect(parts.vents?.name).toBe("Vents");
    expect(parts.eyeMaterial?.name).toBe("M_EyeGlow");
    expect(parts.ventMaterial?.name).toBe("M_VentGlow");
    expect(parts.head?.name).toBe("head");
    expect(describeParts(parts)).toBe(
      "clips: idle,eye_refocus,blink,bow,listening,done,failed,needs_you · eye: material · vents: material · head bone: yes",
    );
    for (const b of BONES) expect(gltf.scene.getObjectByName(b), b).toBeTruthy();
  });

  it("is already 1.0 tall with its base at the origin, so normalising changes nothing", () => {
    expect(parts.scale).toBeCloseTo(1, 5);
    const box = new THREE.Box3().setFromObject(parts.root);
    expect(box.min.y).toBeCloseTo(0, 5);
    expect(box.max.y).toBeCloseTo(1, 5);
  });

  it("drives the glow through its own copies of the emissive materials", () => {
    const eyeMat = parts.eye!.material as THREE.MeshStandardMaterial;
    expect(eyeMat).toBe(parts.eyeMaterial);
    expect(eyeMat.emissive.g).toBeGreaterThan(0.5); // emissive cyan from the file
  });

  it("anchors the halo to the head bone so it follows the head", () => {
    expect(parts.eyeAnchor.object).toBe(parts.head);
    const w = parts.eyeAnchor.object.localToWorld(parts.eyeAnchor.offset.clone());
    expect(w.x).toBeCloseTo(0.12, 2);
    expect(w.y).toBeCloseTo(0.56, 2);
  });

  it("plays the file's clips by name: idle loops, a mood clip turns the head, then fades", () => {
    const player = new ClipPlayer(parts);
    const head = parts.head!;
    expect(player.lengths().bow).toBeCloseTo(CLIP_SECONDS.bow * 1000);
    // Idle alone: the head follows the idle clip (peak 0.05 rad at its middle).
    for (let t = 0; t < CLIP_SECONDS.idle * 500; t += 10) player.update(10, new Set(["idle"]), null);
    expect(headAngle(head)).toBeCloseTo(CLIP_HEAD_ANGLE.idle, 1);
    // Bow on top: at the bow's middle the head is far past idle's range.
    const want = new Set<"idle" | "bow">(["idle", "bow"]);
    for (let t = 0; t < CLIP_SECONDS.bow * 500; t += 10) player.update(10, want, null);
    expect(player.active()).toContain("bow");
    expect(headAngle(head)).toBeGreaterThan(CLIP_HEAD_ANGLE.idle + 0.1);
    // Bow no longer wanted: it fades out and only idle remains.
    for (let t = 0; t < 600; t += 10) player.update(10, new Set(["idle"]), null);
    expect(player.active()).toEqual(["idle"]);
  });

  it("adds the talking turn to the head bone without accumulating", () => {
    const player = new ClipPlayer(parts);
    const talk = pose({ rz: 0.03 });
    player.update(10, new Set(["idle"]), talk);
    const once = new THREE.Euler().setFromQuaternion(parts.head!.quaternion).z;
    for (let i = 0; i < 50; i++) player.update(10, new Set(["idle"]), talk);
    const many = new THREE.Euler().setFromQuaternion(parts.head!.quaternion).z;
    expect(many).toBeCloseTo(once, 2);
    expect(Math.abs(many)).toBeGreaterThan(0.02);
  });
});

describe("fallbacks: a nameless mesh like the stand-in", () => {
  // Two units tall, off-centre, no normals: what the raw Hunyuan export looks like.
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute([-1, -1, 0, 1, -1, 0, 1, 1, 0.5, -1, 1, 0.5].map((v, i) => v + (i % 3 === 0 ? 0.3 : 0)), 3));
  g.setIndex([0, 1, 2, 0, 2, 3]);
  const mesh = new THREE.Mesh(g, new THREE.MeshStandardMaterial());
  const scene = new THREE.Group();
  scene.add(mesh);
  const parts = prepareModel(scene, []);

  it("takes every fallback", () => {
    expect(parts.clips.size).toBe(0);
    expect(parts.eyeMaterial).toBeNull();
    expect(parts.ventMaterial).toBeNull();
    expect(parts.head).toBeNull();
    expect(describeParts(parts)).toBe("clips: none (code motions) · eye: sprite · vents: sprite · head bone: no");
    expect(new ClipPlayer(parts).mixer).toBeNull();
  });

  it("is normalised to 1.0 tall, base centred on the origin, with normals", () => {
    expect(parts.scale).toBeCloseTo(0.5);
    const box = new THREE.Box3().setFromObject(parts.root);
    expect(box.min.y).toBeCloseTo(0, 5);
    expect(box.max.y).toBeCloseTo(1, 5);
    expect((box.min.x + box.max.x) / 2).toBeCloseTo(0, 5);
    expect((box.min.z + box.max.z) / 2).toBeCloseTo(0, 5);
    expect(g.getAttribute("normal")).toBeTruthy();
  });

  it("puts glow sprites at the stand-in's measured places", () => {
    expect(parts.eyeAnchor.offset.toArray()).toEqual(STANDIN.eye);
    expect(parts.ventAnchors.map((a) => a.offset.toArray())).toEqual(STANDIN.vents);
  });
});
