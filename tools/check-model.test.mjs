// Self-test for tools/check-model.mjs:  node --test tools/
// Builds small .glb files in memory (nothing written to disk, nothing committed).

import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { CONTRACT, checkModel, imageSize, parseGlb } from "./check-model.mjs";

function fakePng(w, h) {
  const b = Buffer.alloc(33);
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(b, 0);
  b.writeUInt32BE(13, 8);
  b.write("IHDR", 12, "ascii");
  b.writeUInt32BE(w, 16);
  b.writeUInt32BE(h, 20);
  return b;
}

function glb(json, bin) {
  const pad = (buf, fill) => Buffer.concat([buf, Buffer.alloc((4 - (buf.length % 4)) % 4, fill)]);
  const j = pad(Buffer.from(JSON.stringify(json)), 0x20);
  const b = pad(bin, 0);
  const header = Buffer.alloc(12);
  header.writeUInt32LE(0x46546c67, 0);
  header.writeUInt32LE(2, 4);
  header.writeUInt32LE(12 + 8 + j.length + 8 + b.length, 8);
  const ch = (len, type) => {
    const h = Buffer.alloc(8);
    h.writeUInt32LE(len, 0);
    h.writeUInt32LE(type, 4);
    return h;
  };
  return Buffer.concat([header, ch(j.length, 0x4e4f534a), j, ch(b.length, 0x004e4942), b]);
}

/** A model that meets the contract. `edit` may change the JSON before it is packed. */
function contractModel(edit = (j) => j, texture = [2048, 2048]) {
  const png = fakePng(...texture);
  const bones = CONTRACT.bones.map((name, k) => ({ name, translation: [0, k * 0.05, 0] }));
  const json = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [0, 1, 2, 3] }],
    nodes: [
      { name: "Body", mesh: 0, skin: 0 },
      { name: "Eye", mesh: 1, translation: [0.1, 0.7, 0.2] },
      { name: "Vents", mesh: 2, translation: [0, 0.55, 0.22] },
      ...bones.map((b, k) => (k === 0 ? { ...b, children: bones.slice(1).map((_, i) => 4 + i) } : b)),
    ],
    skins: [{ joints: bones.map((_, k) => 3 + k) }],
    meshes: [
      { name: "Body", primitives: [{ attributes: { POSITION: 0 }, material: 0 }] },
      { name: "Eye", primitives: [{ attributes: { POSITION: 1 }, material: 1 }] },
      { name: "Vents", primitives: [{ attributes: { POSITION: 2 }, material: 2 }] },
    ],
    accessors: [
      { componentType: 5126, type: "VEC3", count: 60000, min: [-0.3, 0, -0.25], max: [0.3, 1, 0.25] },
      { componentType: 5126, type: "VEC3", count: 300, min: [-0.03, -0.03, -0.03], max: [0.03, 0.03, 0.03] },
      { componentType: 5126, type: "VEC3", count: 600, min: [-0.08, -0.02, -0.01], max: [0.08, 0.02, 0.01] },
    ],
    materials: [
      { name: "M_Body", pbrMetallicRoughness: { baseColorTexture: { index: 0 } } },
      { name: "M_EyeGlow", emissiveFactor: [0, 0.9, 1] },
      { name: "M_VentGlow", emissiveFactor: [1, 0.4, 0.1] },
    ],
    textures: [{ source: 0 }],
    images: [{ bufferView: 0, mimeType: "image/png" }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: png.length }],
    buffers: [{ byteLength: png.length }],
    animations: CONTRACT.clips.map((name) => ({ name, channels: [], samplers: [] })),
  };
  return glb(edit(json), png);
}

const failing = (results) => results.filter((r) => !r.ok).map((r) => r.name);

test("a model that meets the contract passes every check", () => {
  const results = checkModel(contractModel());
  assert.deepEqual(failing(results), [], JSON.stringify(results, null, 1));
  assert.ok(results.length >= 18);
});

test("missing clips, bones, materials and meshes are named", () => {
  const r = checkModel(
    contractModel((j) => {
      j.animations = j.animations.filter((a) => a.name !== "bow");
      j.nodes.find((n) => n.name === "hood").name = "cape";
      j.materials[1].name = "Eye_mat";
      j.nodes[2].name = "Grille";
      return j;
    }),
  );
  const f = failing(r);
  for (const name of ["clips", "bones", "material M_EyeGlow", "mesh Vents", "Eye uses M_EyeGlow"]) assert.ok(f.includes(name), `${name} should fail: ${f}`);
  assert.match(r.find((x) => x.name === "clips").detail, /missing: bow/);
  assert.match(r.find((x) => x.name === "bones").detail, /missing: hood/);
});

test("size, placement, facing, glow and budget are checked", () => {
  const f = failing(
    checkModel(
      contractModel((j) => {
        j.scenes[0].nodes.push(4); // harmless
        j.nodes.push({ name: "Offset", children: [0, 1, 2] });
        j.scenes[0].nodes = [3, j.nodes.length - 1];
        j.nodes[j.nodes.length - 1].scale = [2, 2, 2];
        j.nodes[j.nodes.length - 1].rotation = [0, 1, 0, 0]; // turned 180° about Y: faces -Z
        j.nodes[j.nodes.length - 1].translation = [0, -0.5, 0];
        j.materials[1].emissiveFactor = [1, 0.5, 0]; // amber, not cyan
        delete j.nodes[0].skin;
        j.accessors[0].count = 120000; // 40k triangles
        return j;
      }),
      11 * 1024 * 1024,
    ),
  );
  for (const name of ["height 1.0 unit", "origin at the base", "faces +Z (eye in front)", "M_EyeGlow is emissive cyan", "mesh Body is skinned", "triangles", "file size"]) {
    assert.ok(f.includes(name), `${name} should fail: ${f}`);
  }
});

test("textures over 2048 fail", () => {
  assert.ok(failing(checkModel(contractModel((j) => j, [4096, 4096]))).includes("texture size"));
});

test("image sizes are read from PNG and JPEG headers", () => {
  assert.deepEqual(imageSize(fakePng(512, 256)), { width: 512, height: 256 });
  const jpeg = Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x01, 0x00, 0x02, 0x00, 3, 0, 0, 0]);
  assert.deepEqual(imageSize(jpeg), { width: 512, height: 256 });
});

test("files that are not .glb are refused", () => {
  assert.throws(() => parseGlb(Buffer.from("not a model at all")), /not a .glb/);
});

test("the stand-in mesh is reported as not meeting the contract", { skip: !existsSync(fileURLToPath(new URL("../assets/model/standin.glb", import.meta.url))) }, () => {
  const buf = readFileSync(fileURLToPath(new URL("../assets/model/standin.glb", import.meta.url)));
  const f = failing(checkModel(buf));
  assert.ok(f.includes("clips") && f.includes("bones") && f.includes("mesh Eye"), String(f));
});

test("the committed model meets the contract", () => {
  const buf = readFileSync(fileURLToPath(new URL("../app/public/model/machine-spirit.glb", import.meta.url)));
  assert.deepEqual(failing(checkModel(buf)), []);
});
