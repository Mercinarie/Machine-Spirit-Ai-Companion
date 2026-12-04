// Model loading with per-feature fallback (plan 2.6, Lane A task 2). The body looks at
// what the file contains and uses each contract feature it finds:
//
//   named clips      → played with an AnimationMixer; missing ones fall back to code motions
//   Eye / Vents      → their emissive materials glow; missing ones get sprites
//   head bone        → the talking motion turns the head; otherwise the whole model moves
//
// The stand-in (one fused mesh, no names) takes every fallback, and the cleaned model
// takes none, with no code change between them.
import * as THREE from "three";
import type { ClipName } from "../body/machine";
import { STANDIN } from "./standin";

export const CLIP_NAMES: readonly ClipName[] = [
  "idle",
  "eye_refocus",
  "blink",
  "bow",
  "listening",
  "done",
  "failed",
  "needs_you",
];

export interface ModelParts {
  /** The loaded scene, normalised: 1.0 tall, base centre at the origin, facing +Z. */
  root: THREE.Object3D;
  eye: THREE.Mesh | null;
  vents: THREE.Mesh | null;
  eyeMaterial: THREE.MeshStandardMaterial | null;
  ventMaterial: THREE.MeshStandardMaterial | null;
  head: THREE.Bone | null;
  /** The file's clips under the contract names it uses. */
  clips: Map<ClipName, THREE.AnimationClip>;
  /** Where the eye and vents are, in `root`'s space, for halo and fallback sprites. */
  eyeAnchor: { object: THREE.Object3D; offset: THREE.Vector3 };
  ventAnchors: { object: THREE.Object3D; offset: THREE.Vector3 }[];
  /** Height normalisation applied (1 = the file was already 1.0 tall). */
  scale: number;
}

/** What the loader found, for the dev overlay and the swap test. */
export function describe(p: ModelParts): string {
  const clips = CLIP_NAMES.filter((c) => p.clips.has(c));
  return [
    `clips: ${clips.length ? clips.join(",") : "none (code motions)"}`,
    `eye: ${p.eyeMaterial ? "material" : "sprite"}`,
    `vents: ${p.ventMaterial ? "material" : "sprite"}`,
    `head bone: ${p.head ? "yes" : "no"}`,
  ].join(" · ");
}

function firstMesh(o: THREE.Object3D | undefined): THREE.Mesh | null {
  if (!o) return null;
  let found: THREE.Mesh | null = null;
  o.traverse((c) => {
    if (!found && (c as THREE.Mesh).isMesh) found = c as THREE.Mesh;
  });
  return found;
}

function meshByMaterial(root: THREE.Object3D, name: string): THREE.Mesh | null {
  let found: THREE.Mesh | null = null;
  root.traverse((c) => {
    const m = c as THREE.Mesh;
    if (found || !m.isMesh) return;
    const mats = Array.isArray(m.material) ? m.material : [m.material];
    if (mats.some((x) => x.name === name)) found = m;
  });
  return found;
}

function glowMaterial(mesh: THREE.Mesh | null, name: string): THREE.MeshStandardMaterial | null {
  if (!mesh) return null;
  const mats = Array.isArray(mesh.material) ? mesh.material : [mesh.material];
  const m = (mats.find((x) => x.name === name) ?? mats[0]) as THREE.MeshStandardMaterial;
  if (!m || !("emissive" in m)) return null;
  // Our own copy, so driving it never touches another mesh sharing the material.
  const own = m.clone();
  if (Array.isArray(mesh.material)) mesh.material = mesh.material.map((x) => (x === m ? own : x));
  else mesh.material = own;
  return own;
}

/** Centre of a mesh's bounds in `space`'s local coordinates. */
function centreIn(mesh: THREE.Mesh, space: THREE.Object3D): THREE.Vector3 {
  const box = new THREE.Box3().setFromObject(mesh);
  const c = box.getCenter(new THREE.Vector3());
  return space.worldToLocal(c);
}

/**
 * Normalises the scene (1.0 tall, base centre at the origin) and finds the contract parts.
 * `root` must not yet be parented. Missing normals are computed (the stand-in has none).
 */
export function prepareModel(scene: THREE.Object3D, animations: THREE.AnimationClip[]): ModelParts {
  const root = new THREE.Group();
  root.name = "model";
  root.add(scene);

  scene.traverse((c) => {
    const m = c as THREE.Mesh;
    if (m.isMesh && !m.geometry.getAttribute("normal")) m.geometry.computeVertexNormals();
  });

  // Normalise: 1.0 tall, base centred on the origin. A file already made to the contract
  // gets (almost) the identity here.
  scene.updateMatrixWorld(true);
  const box = new THREE.Box3().setFromObject(scene);
  const size = box.getSize(new THREE.Vector3());
  const scale = size.y > 0 ? 1 / size.y : 1;
  const centre = box.getCenter(new THREE.Vector3());
  // Scaling about the scene's own origin moves its bounds too: world' = p' + k(world - p).
  const p0 = scene.position.clone();
  scene.scale.multiplyScalar(scale);
  scene.position.set(-centre.x, -box.min.y, -centre.z).add(p0).multiplyScalar(scale);
  root.updateMatrixWorld(true);

  const eye = firstMesh(scene.getObjectByName("Eye")) ?? meshByMaterial(scene, "M_EyeGlow");
  const vents = firstMesh(scene.getObjectByName("Vents")) ?? meshByMaterial(scene, "M_VentGlow");
  let head: THREE.Bone | null = null;
  scene.traverse((c) => {
    if (!head && (c as THREE.Bone).isBone && c.name === "head") head = c as THREE.Bone;
  });

  const clips = new Map<ClipName, THREE.AnimationClip>();
  for (const a of animations) {
    if ((CLIP_NAMES as readonly string[]).includes(a.name)) clips.set(a.name as ClipName, a);
  }

  const eyeMaterial = glowMaterial(eye, "M_EyeGlow");
  const ventMaterial = glowMaterial(vents, "M_VentGlow");

  // Anchors follow the head when there is a head bone, so the halo stays on the lens.
  const anchorSpace: THREE.Object3D = head ?? root;
  const eyeAnchor = eye
    ? { object: anchorSpace, offset: centreIn(eye, anchorSpace) }
    : { object: root, offset: new THREE.Vector3(...STANDIN.eye) };
  const ventAnchors = vents
    ? [{ object: anchorSpace, offset: centreIn(vents, anchorSpace) }]
    : STANDIN.vents.map((v) => ({ object: root, offset: new THREE.Vector3(...v) }));

  return { root, eye, vents, eyeMaterial, ventMaterial, head, clips, eyeAnchor, ventAnchors, scale };
}
