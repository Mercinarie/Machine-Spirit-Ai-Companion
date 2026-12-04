#!/usr/bin/env node
// Checks a .glb against the cleaned-model contract (plan section 2.6, left column).
//
//   node tools/check-model.mjs app/public/model/machine-spirit.glb [--json]
//
// Exit codes: 0 every check passed, 1 at least one check failed, 2 bad usage or a file
// that is not a readable .glb. No dependencies; reads the file only.

import { readFileSync, statSync } from "node:fs";
import { pathToFileURL } from "node:url";

export const CONTRACT = {
  meshes: ["Body", "Eye", "Vents"],
  skinnedMesh: "Body",
  materials: ["M_Body", "M_EyeGlow", "M_VentGlow"],
  meshMaterial: { Eye: "M_EyeGlow", Vents: "M_VentGlow" },
  bones: ["root", "body", "head", "hood", "hose_L_01", "hose_L_02", "hose_L_03", "hose_R_01", "hose_R_02", "hose_R_03"],
  clips: ["idle", "eye_refocus", "blink", "bow", "listening", "done", "failed", "needs_you"],
  triangles: { min: 15000, max: 30000 },
  maxTextureSize: 2048,
  maxFileBytes: 10 * 1024 * 1024,
  height: { target: 1.0, tolerance: 0.05 },
  baseTolerance: 0.02, // |min Y| in units
  centreTolerance: 0.05, // |centre X|, |centre Z| as a fraction of height
};

/** Splits a .glb into its JSON and binary chunks. Throws on anything else. */
export function parseGlb(buf) {
  if (buf.length < 20 || buf.readUInt32LE(0) !== 0x46546c67) throw new Error("not a .glb (bad magic)");
  if (buf.readUInt32LE(4) !== 2) throw new Error(`glTF version ${buf.readUInt32LE(4)}; 2 expected`);
  let off = 12;
  let json = null;
  let bin = null;
  while (off + 8 <= buf.length) {
    const len = buf.readUInt32LE(off);
    const type = buf.readUInt32LE(off + 4);
    const data = buf.subarray(off + 8, off + 8 + len);
    if (type === 0x4e4f534a) json = JSON.parse(data.toString("utf8"));
    else if (type === 0x004e4942) bin = data;
    off += 8 + len;
  }
  if (!json) throw new Error("no JSON chunk");
  return { json, bin };
}

// --- 4x4 column-major matrices, as glTF stores them --------------------------------------

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

function mul(a, b) {
  const o = new Array(16).fill(0);
  for (let c = 0; c < 4; c++)
    for (let r = 0; r < 4; r++)
      for (let k = 0; k < 4; k++) o[c * 4 + r] += a[k * 4 + r] * b[c * 4 + k];
  return o;
}

function trs(node) {
  if (node.matrix) return node.matrix;
  const [tx, ty, tz] = node.translation ?? [0, 0, 0];
  const [x, y, z, w] = node.rotation ?? [0, 0, 0, 1];
  const [sx, sy, sz] = node.scale ?? [1, 1, 1];
  return [
    (1 - 2 * (y * y + z * z)) * sx, 2 * (x * y + z * w) * sx, 2 * (x * z - y * w) * sx, 0,
    2 * (x * y - z * w) * sy, (1 - 2 * (x * x + z * z)) * sy, 2 * (y * z + x * w) * sy, 0,
    2 * (x * z + y * w) * sz, 2 * (y * z - x * w) * sz, (1 - 2 * (x * x + y * y)) * sz, 0,
    tx, ty, tz, 1,
  ];
}

function apply(m, [x, y, z]) {
  return [m[0] * x + m[4] * y + m[8] * z + m[12], m[1] * x + m[5] * y + m[9] * z + m[13], m[2] * x + m[6] * y + m[10] * z + m[14]];
}

/** World matrix of every node reachable from the default scene (or all roots). */
function worldMatrices(json) {
  const nodes = json.nodes ?? [];
  const world = new Map();
  const visit = (i, parent) => {
    const m = mul(parent, trs(nodes[i]));
    world.set(i, m);
    for (const c of nodes[i].children ?? []) visit(c, m);
  };
  const scene = json.scenes?.[json.scene ?? 0];
  let roots = scene?.nodes;
  if (!roots) {
    const isChild = new Set(nodes.flatMap((n) => n.children ?? []));
    roots = nodes.map((_, i) => i).filter((i) => !isChild.has(i));
  }
  for (const r of roots) visit(r, IDENTITY);
  return world;
}

/** Bounding box of a mesh node in world space, from the POSITION accessors' min/max. */
function nodeBox(json, nodeIndex, world) {
  const mesh = json.meshes?.[json.nodes[nodeIndex].mesh];
  const m = world.get(nodeIndex);
  if (!mesh || !m) return null;
  const lo = [Infinity, Infinity, Infinity];
  const hi = [-Infinity, -Infinity, -Infinity];
  for (const p of mesh.primitives) {
    const acc = json.accessors?.[p.attributes?.POSITION];
    if (!acc?.min || !acc?.max) continue;
    for (let k = 0; k < 8; k++) {
      const corner = [0, 1, 2].map((a) => ((k >> a) & 1 ? acc.max[a] : acc.min[a]));
      const w = apply(m, corner);
      for (let a = 0; a < 3; a++) {
        lo[a] = Math.min(lo[a], w[a]);
        hi[a] = Math.max(hi[a], w[a]);
      }
    }
  }
  return lo[0] === Infinity ? null : { lo, hi };
}

function union(boxes) {
  const b = boxes.filter(Boolean);
  if (!b.length) return null;
  return {
    lo: [0, 1, 2].map((a) => Math.min(...b.map((x) => x.lo[a]))),
    hi: [0, 1, 2].map((a) => Math.max(...b.map((x) => x.hi[a]))),
  };
}

function triangleCount(json, world) {
  let total = 0;
  for (const [i] of world) {
    const mesh = json.meshes?.[json.nodes[i].mesh];
    if (!mesh) continue;
    for (const p of mesh.primitives) {
      const mode = p.mode ?? 4;
      const n = p.indices !== undefined ? json.accessors[p.indices].count : json.accessors[p.attributes.POSITION].count;
      if (mode === 4) total += Math.floor(n / 3);
      else if (mode === 5 || mode === 6) total += Math.max(0, n - 2);
    }
  }
  return total;
}

/** Width and height of an embedded PNG or JPEG, or null if unknown. */
export function imageSize(bytes) {
  if (bytes.length >= 24 && bytes.readUInt32BE(0) === 0x89504e47) {
    return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
  }
  if (bytes.length >= 4 && bytes[0] === 0xff && bytes[1] === 0xd8) {
    let off = 2;
    while (off + 9 < bytes.length) {
      if (bytes[off] !== 0xff) return null;
      const marker = bytes[off + 1];
      const len = bytes.readUInt16BE(off + 2);
      if (marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker)) {
        return { height: bytes.readUInt16BE(off + 5), width: bytes.readUInt16BE(off + 7) };
      }
      off += 2 + len;
    }
  }
  return null;
}

function imageBytes(json, bin, image) {
  if (image.bufferView === undefined || !bin) return null;
  const bv = json.bufferViews[image.bufferView];
  return bin.subarray(bv.byteOffset ?? 0, (bv.byteOffset ?? 0) + bv.byteLength);
}

/** Runs every check. Returns [{ name, ok, detail }]. */
export function checkModel(buf, fileBytes = buf.length, contract = CONTRACT) {
  const { json, bin } = parseGlb(buf);
  const results = [];
  const check = (name, ok, detail) => results.push({ name, ok: Boolean(ok), detail });
  const nodes = json.nodes ?? [];
  const nodeByName = (n) => nodes.findIndex((x) => x.name === n);
  const world = worldMatrices(json);

  check("file size", fileBytes < contract.maxFileBytes, `${(fileBytes / 1048576).toFixed(2)} MB (limit ${contract.maxFileBytes / 1048576} MB)`);

  for (const name of contract.meshes) {
    const i = nodeByName(name);
    check(`mesh ${name}`, i >= 0 && nodes[i].mesh !== undefined, i < 0 ? "no node with this name" : nodes[i].mesh === undefined ? "node has no mesh" : "present");
  }
  const bodyI = nodeByName(contract.skinnedMesh);
  check(`mesh ${contract.skinnedMesh} is skinned`, bodyI >= 0 && nodes[bodyI].skin !== undefined, bodyI >= 0 && nodes[bodyI].skin !== undefined ? `skin ${nodes[bodyI].skin}` : "no skin");

  const materials = json.materials ?? [];
  for (const name of contract.materials) {
    check(`material ${name}`, materials.some((m) => m.name === name), materials.some((m) => m.name === name) ? "present" : `missing (have: ${materials.map((m) => m.name).join(", ") || "none"})`);
  }
  const emissive = (m) => m && (m.emissiveTexture !== undefined || (m.emissiveFactor ?? [0, 0, 0]).some((v) => v > 0));
  const eyeMat = materials.find((m) => m.name === "M_EyeGlow");
  const ventMat = materials.find((m) => m.name === "M_VentGlow");
  const [er, eg, eb] = eyeMat?.emissiveFactor ?? [0, 0, 0];
  const cyan = eyeMat && (eyeMat.emissiveTexture !== undefined || (eg > er && eb > er));
  check("M_EyeGlow is emissive cyan", emissive(eyeMat) && cyan, eyeMat ? `emissiveFactor [${(eyeMat.emissiveFactor ?? [0, 0, 0]).join(", ")}]${eyeMat.emissiveTexture !== undefined ? " + texture" : ""}` : "missing");
  check("M_VentGlow is emissive", emissive(ventMat), ventMat ? `emissiveFactor [${(ventMat.emissiveFactor ?? [0, 0, 0]).join(", ")}]` : "missing");
  for (const [meshName, matName] of Object.entries(contract.meshMaterial)) {
    const i = nodeByName(meshName);
    const prims = i >= 0 ? json.meshes?.[nodes[i].mesh]?.primitives ?? [] : [];
    const used = prims.map((p) => materials[p.material]?.name);
    check(`${meshName} uses ${matName}`, used.includes(matName), used.length ? `uses ${used.join(", ")}` : "no primitives");
  }

  const skin = bodyI >= 0 && nodes[bodyI].skin !== undefined ? json.skins[nodes[bodyI].skin] : null;
  const jointNames = new Set((skin?.joints ?? []).map((j) => nodes[j]?.name));
  const missingBones = contract.bones.filter((b) => !jointNames.has(b));
  check("bones", skin && missingBones.length === 0, missingBones.length ? `missing: ${missingBones.join(", ")}` : `${jointNames.size} joints`);

  const clipNames = new Set((json.animations ?? []).map((a) => a.name));
  const missingClips = contract.clips.filter((c) => !clipNames.has(c));
  check("clips", missingClips.length === 0, missingClips.length ? `missing: ${missingClips.join(", ")} (have: ${[...clipNames].join(", ") || "none"})` : `${clipNames.size} clips`);

  const tris = triangleCount(json, world);
  check("triangles", tris >= contract.triangles.min && tris <= contract.triangles.max, `${tris} (want ${contract.triangles.min}-${contract.triangles.max})`);

  const images = json.images ?? [];
  const sizes = images.map((im) => (imageBytes(json, bin, im) ? imageSize(imageBytes(json, bin, im)) : null));
  const tooBig = sizes.filter((s) => s && (s.width > contract.maxTextureSize || s.height > contract.maxTextureSize));
  const unknown = sizes.filter((s) => !s).length;
  check(
    "texture size",
    images.length > 0 && tooBig.length === 0 && unknown === 0,
    images.length === 0 ? "no textures" : `${images.length} images: ${sizes.map((s) => (s ? `${s.width}x${s.height}` : "unreadable")).join(", ")} (limit ${contract.maxTextureSize})`,
  );

  const box = union([...world.keys()].filter((i) => nodes[i].mesh !== undefined).map((i) => nodeBox(json, i, world)));
  if (!box) {
    check("orientation and size", false, "no mesh bounds");
  } else {
    const h = box.hi[1] - box.lo[1];
    const cx = (box.lo[0] + box.hi[0]) / 2;
    const cz = (box.lo[2] + box.hi[2]) / 2;
    const f = (v) => v.toFixed(3);
    check("height 1.0 unit", Math.abs(h - contract.height.target) <= contract.height.tolerance, `${f(h)} units`);
    check("origin at the base", Math.abs(box.lo[1]) <= contract.baseTolerance, `lowest point y = ${f(box.lo[1])}`);
    check("origin at the centre", Math.abs(cx) <= contract.centreTolerance * h && Math.abs(cz) <= contract.centreTolerance * h, `centre x = ${f(cx)}, z = ${f(cz)}`);
    const eyeI = nodeByName("Eye");
    const eyeBox = eyeI >= 0 ? nodeBox(json, eyeI, world) : null;
    const eyeZ = eyeBox ? (eyeBox.lo[2] + eyeBox.hi[2]) / 2 : null;
    check("faces +Z (eye in front)", eyeZ !== null && eyeZ > cz, eyeZ === null ? "no Eye bounds" : `eye centre z = ${f(eyeZ)}`);
  }
  return results;
}

function main(argv) {
  const args = argv.filter((a) => a !== "--json");
  const asJson = argv.includes("--json");
  if (args.length !== 1) {
    console.error("usage: node tools/check-model.mjs <file.glb> [--json]");
    return 2;
  }
  let results;
  try {
    const buf = readFileSync(args[0]);
    results = checkModel(buf, statSync(args[0]).size);
  } catch (e) {
    console.error(`check-model: ${args[0]}: ${e.message}`);
    return 2;
  }
  const failed = results.filter((r) => !r.ok);
  if (asJson) {
    console.log(JSON.stringify({ file: args[0], ok: failed.length === 0, results }, null, 2));
  } else {
    for (const r of results) console.log(`${r.ok ? "PASS" : "FAIL"}  ${r.name}: ${r.detail}`);
    console.log(failed.length ? `\n${failed.length} of ${results.length} checks failed.` : `\nAll ${results.length} checks passed.`);
  }
  return failed.length ? 1 : 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
