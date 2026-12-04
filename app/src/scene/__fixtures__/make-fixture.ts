// Builds a tiny .glb with every name in contract 2.6 (meshes Body/Eye/Vents, materials
// M_Body/M_EyeGlow/M_VentGlow, the ten bones, the eight clips), for the swap test: the
// body must take the named-clip and material paths for it. Generated at test time and
// never committed (*.glb is git-ignored and refused by the pre-commit hook).
//
//   node app/src/scene/__fixtures__/make-fixture.ts app/public/model/contract-fixture.glb
//
// then open dev.html?model=/model/contract-fixture.glb to see it play in a browser.
// No dependencies, and only type syntax Node can strip, so Node runs it as it is.

export const BONES = ["root", "body", "head", "hood", "hose_L_01", "hose_L_02", "hose_L_03", "hose_R_01", "hose_R_02", "hose_R_03"];
export const CLIPS = ["idle", "eye_refocus", "blink", "bow", "listening", "done", "failed", "needs_you"];
/** Each clip turns the head about X to this angle (radians) at its middle key. */
export const CLIP_HEAD_ANGLE: Record<string, number> = {
  idle: 0.05,
  eye_refocus: 0.08,
  blink: 0.02,
  bow: 0.4,
  listening: -0.3,
  done: 0.25,
  failed: 0.15,
  needs_you: 0.35,
};
/** Clip lengths in seconds. */
export const CLIP_SECONDS: Record<string, number> = {
  idle: 2,
  eye_refocus: 0.8,
  blink: 0.2,
  bow: 1.2,
  listening: 0.6,
  done: 1.0,
  failed: 1.5,
  needs_you: 1.6,
};

class Bin {
  private parts: Uint8Array[] = [];
  length = 0;
  views: { buffer: number; byteOffset: number; byteLength: number }[] = [];

  /** Adds a typed array as a 4-byte-aligned buffer view; returns its index. */
  add(data: Float32Array | Uint16Array): number {
    const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    const pad = (4 - (this.length % 4)) % 4;
    if (pad) {
      this.parts.push(new Uint8Array(pad));
      this.length += pad;
    }
    this.views.push({ buffer: 0, byteOffset: this.length, byteLength: bytes.byteLength });
    this.parts.push(bytes);
    this.length += bytes.byteLength;
    return this.views.length - 1;
  }

  bytes(): Uint8Array {
    const out = new Uint8Array(Math.ceil(this.length / 4) * 4);
    let o = 0;
    for (const p of this.parts) {
      out.set(p, o);
      o += p.byteLength;
    }
    return out;
  }
}

function minMax(a: Float32Array, n: number): { min: number[]; max: number[] } {
  const min = new Array(n).fill(Infinity);
  const max = new Array(n).fill(-Infinity);
  for (let i = 0; i < a.length; i++) {
    min[i % n] = Math.min(min[i % n], a[i]);
    max[i % n] = Math.max(max[i % n], a[i]);
  }
  return { min, max };
}

/** Two triangles (a thin quad) facing +Z, centred on (x, y, z). */
function quad(x: number, y: number, z: number, w: number, h: number): Float32Array {
  const l = x - w / 2, r = x + w / 2, b = y - h / 2, t = y + h / 2;
  return new Float32Array([l, b, z, r, b, z, r, t, z, l, b, z, r, t, z, l, t, z]);
}

export function makeContractGlb(): Uint8Array {
  const bin = new Bin();
  const accessors: Record<string, unknown>[] = [];
  const acc = (data: Float32Array | Uint16Array, type: string, comps: number, extra: Record<string, unknown> = {}) => {
    const view = bin.add(data);
    accessors.push({
      bufferView: view,
      componentType: data instanceof Float32Array ? 5126 : 5123,
      count: data.length / comps,
      type,
      ...extra,
    });
    return accessors.length - 1;
  };

  // Body: a 0.8 wide, 1.0 tall quad from y=0 to y=1, skinned to "body" (joint 1).
  const bodyPos = quad(0, 0.5, 0, 0.8, 1.0);
  const bodyPosAcc = acc(bodyPos, "VEC3", 3, minMax(bodyPos, 3));
  const joints = new Uint16Array(6 * 4);
  const weights = new Float32Array(6 * 4);
  for (let v = 0; v < 6; v++) {
    joints[v * 4] = 1;
    weights[v * 4] = 1;
  }
  const jointsAcc = acc(joints, "VEC4", 4);
  const weightsAcc = acc(weights, "VEC4", 4);
  const eyePos = quad(0.12, 0.56, 0.36, 0.08, 0.08);
  const eyeAcc = acc(eyePos, "VEC3", 3, minMax(eyePos, 3));
  const ventPos = quad(0, 0.43, 0.33, 0.2, 0.05);
  const ventAcc = acc(ventPos, "VEC3", 3, minMax(ventPos, 3));

  // Bones: root → body → head → hood; body → hose chains. Bone heights put head at 0.4.
  const boneNodes = BONES.map((name) => ({ name, translation: [0, 0, 0], children: [] as number[] }));
  const bi = (n: string) => BONES.indexOf(n);
  boneNodes[bi("body")].translation = [0, 0.2, 0];
  boneNodes[bi("head")].translation = [0, 0.2, 0];
  boneNodes[bi("hood")].translation = [0, 0.3, 0];
  boneNodes[bi("root")].children.push(bi("body"));
  boneNodes[bi("body")].children.push(bi("head"), bi("hose_L_01"), bi("hose_R_01"));
  boneNodes[bi("head")].children.push(bi("hood"));
  for (const side of ["L", "R"]) {
    boneNodes[bi(`hose_${side}_01`)].translation = [side === "L" ? -0.1 : 0.1, 0.1, 0.1];
    boneNodes[bi(`hose_${side}_01`)].children.push(bi(`hose_${side}_02`));
    boneNodes[bi(`hose_${side}_02`)].translation = [0, -0.05, 0];
    boneNodes[bi(`hose_${side}_02`)].children.push(bi(`hose_${side}_03`));
    boneNodes[bi(`hose_${side}_03`)].translation = [0, -0.05, 0];
  }
  // Inverse bind matrices: the inverse of each bone's world translation.
  const world = new Map<number, number[]>();
  const walk = (i: number, at: number[]) => {
    const t = boneNodes[i].translation;
    const w = [at[0] + t[0], at[1] + t[1], at[2] + t[2]];
    world.set(i, w);
    for (const c of boneNodes[i].children) walk(c, w);
  };
  walk(0, [0, 0, 0]);
  const ibm = new Float32Array(16 * BONES.length);
  BONES.forEach((_, i) => {
    const w = world.get(i)!;
    ibm.set([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -w[0], -w[1], -w[2], 1], i * 16);
  });
  const ibmAcc = acc(ibm, "MAT4", 16);

  // Clips: each rotates the head about X: 0 → angle → 0.
  const animations = CLIPS.map((name) => {
    const len = CLIP_SECONDS[name];
    const times = new Float32Array([0, len / 2, len]);
    const a = CLIP_HEAD_ANGLE[name];
    const q = (ang: number) => [Math.sin(ang / 2), 0, 0, Math.cos(ang / 2)];
    const rots = new Float32Array([...q(0), ...q(a), ...q(0)]);
    const tAcc = acc(times, "SCALAR", 1, { min: [0], max: [len] });
    const rAcc = acc(rots, "VEC4", 4);
    return {
      name,
      samplers: [{ input: tAcc, output: rAcc, interpolation: "LINEAR" }],
      channels: [{ sampler: 0, target: { node: bi("head"), path: "rotation" } }],
    };
  });

  const n = BONES.length;
  const json = {
    asset: { version: "2.0", generator: "machine-spirit contract fixture" },
    scene: 0,
    scenes: [{ nodes: [0, n, n + 1, n + 2] }],
    nodes: [
      ...boneNodes.map((b) => (b.children.length ? b : { name: b.name, translation: b.translation })),
      { name: "Body", mesh: 0, skin: 0 },
      { name: "Eye", mesh: 1 },
      { name: "Vents", mesh: 2 },
    ],
    meshes: [
      { name: "Body", primitives: [{ attributes: { POSITION: bodyPosAcc, JOINTS_0: jointsAcc, WEIGHTS_0: weightsAcc }, material: 0 }] },
      { name: "Eye", primitives: [{ attributes: { POSITION: eyeAcc }, material: 1 }] },
      { name: "Vents", primitives: [{ attributes: { POSITION: ventAcc }, material: 2 }] },
    ],
    materials: [
      { name: "M_Body", pbrMetallicRoughness: { baseColorFactor: [0.5, 0.08, 0.06, 1], roughnessFactor: 0.9 }, doubleSided: true },
      { name: "M_EyeGlow", emissiveFactor: [0.3, 0.9, 1.0], pbrMetallicRoughness: { baseColorFactor: [0, 0, 0, 1] }, doubleSided: true },
      { name: "M_VentGlow", emissiveFactor: [0.3, 0.9, 1.0], pbrMetallicRoughness: { baseColorFactor: [0, 0, 0, 1] }, doubleSided: true },
    ],
    skins: [{ joints: BONES.map((_, i) => i), inverseBindMatrices: ibmAcc, skeleton: 0 }],
    animations,
    accessors,
    bufferViews: bin.views,
    buffers: [{ byteLength: 0 }],
  };
  const binBytes = bin.bytes();
  json.buffers[0].byteLength = binBytes.byteLength;

  const enc = new TextEncoder().encode(JSON.stringify(json));
  const jsonLen = Math.ceil(enc.byteLength / 4) * 4;
  const jsonBytes = new Uint8Array(jsonLen).fill(0x20);
  jsonBytes.set(enc);
  const total = 12 + 8 + jsonLen + 8 + binBytes.byteLength;
  const out = new Uint8Array(total);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, 0x46546c67, true); // "glTF"
  dv.setUint32(4, 2, true);
  dv.setUint32(8, total, true);
  dv.setUint32(12, jsonLen, true);
  dv.setUint32(16, 0x4e4f534a, true); // "JSON"
  out.set(jsonBytes, 20);
  dv.setUint32(20 + jsonLen, binBytes.byteLength, true);
  dv.setUint32(24 + jsonLen, 0x004e4942, true); // "BIN\0"
  out.set(binBytes, 28 + jsonLen);
  return out;
}

// CLI: write the fixture to a path.
const g = globalThis as unknown as { process?: { argv: string[] } };
const argv = g.process?.argv ?? [];
if (argv[1] && /make-fixture\.ts$/.test(argv[1]) && argv[2]) {
  const fsModule = "node:fs"; // a variable, so neither tsc (no Node types here) nor Vite resolves it
  const fs = (await import(/* @vite-ignore */ fsModule)) as { writeFileSync(path: string, data: Uint8Array): void };
  fs.writeFileSync(argv[2], makeContractGlb());
  console.log(`wrote ${argv[2]}`);
}
