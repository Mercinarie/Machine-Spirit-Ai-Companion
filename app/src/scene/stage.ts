// The three.js side of the body (plan Lane A task 1): a transparent canvas, a fixed
// camera framed so the caption box hides the cut-off base, a key and a rim light, no
// post-processing. The glow halo is an additive sprite layer, never bloom (bloom would
// break the see-through background).
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import type { GlowOutput } from "../body/glow";
import type { ClipName } from "../body/machine";
import type { HitRect } from "../protocol";
import { ClipPlayer } from "./clips";
import { prepareModel, type ModelParts } from "./model";
import type { Pose } from "./motions";
import { FRAMING } from "./standin";

/** Model URLs in order of preference (plan 2.6): the cleaned model, else the stand-in. */
export const MODEL_URLS = ["/model/machine-spirit.glb", "/model/standin.glb"];

const CAMERA_DISTANCE = 4;
/** Emissive strength of the Eye and Vents materials at a glow of 1 and strength 1. */
const EMISSIVE_GAIN = 0.9;
/** Default eye glow strength; the setting is the CSS variable `--eye-glow`. */
export const DEFAULT_GLOW_STRENGTH = 1.6;

export function loadGltf(url: string): Promise<{ scene: THREE.Group; animations: THREE.AnimationClip[] }> {
  return new Promise((resolve, reject) => new GLTFLoader().load(url, resolve, undefined, reject));
}

/**
 * Largest texture side kept. The bust is drawn about 230 CSS pixels tall (under 300 device
 * pixels), so a 2048 texture only costs memory: 16 MB decoded plus 21 MB on the GPU.
 */
export const MAX_TEXTURE = 1024;

/**
 * Shrinks the model's textures to MAX_TEXTURE and lets the decoded copy go once it is on
 * the GPU, to keep the WebView's memory down (plan budget: body under 300 MB).
 */
export async function slimTextures(root: THREE.Object3D, max = MAX_TEXTURE): Promise<number> {
  const seen = new Set<THREE.Texture>();
  root.traverse((o) => {
    const m = (o as THREE.Mesh).material;
    for (const mat of Array.isArray(m) ? m : m ? [m] : []) {
      for (const v of Object.values(mat)) if (v instanceof THREE.Texture) seen.add(v);
    }
  });
  let shrunk = 0;
  for (const tex of seen) {
    const img = tex.image as ImageBitmap | HTMLImageElement | undefined;
    if (!img || typeof createImageBitmap !== "function") continue;
    const w = img.width, h = img.height;
    if (Math.max(w, h) > max) {
      const k = max / Math.max(w, h);
      const small = await createImageBitmap(img, {
        resizeWidth: Math.round(w * k),
        resizeHeight: Math.round(h * k),
        resizeQuality: "high",
        imageOrientation: tex.flipY ? "flipY" : "none",
      });
      if ("close" in img) img.close();
      tex.image = small;
      tex.flipY = false; // already flipped above when it had to be
      tex.needsUpdate = true;
      shrunk++;
    }
    const uploaded = tex.image as ImageBitmap;
    if ("close" in uploaded) tex.onUpdate = () => uploaded.close();
  }
  return shrunk;
}

/** Loads the first model that exists and parses, per MODEL_URLS. */
export async function loadModel(urls: string[] = MODEL_URLS): Promise<{ parts: ModelParts; url: string }> {
  let last: unknown = null;
  for (const url of urls) {
    try {
      const g = await loadGltf(url);
      await slimTextures(g.scene).catch((e) => console.warn("body: textures kept full size", e));
      return { parts: prepareModel(g.scene, g.animations), url };
    } catch (e) {
      last = e;
    }
  }
  throw new Error(`no model could be loaded from ${urls.join(", ")}: ${String(last)}`);
}

/**
 * The camera, solved so that model height `ytop` lands on screen row `topRow` and model
 * height `ybox` on row `boxRow` (CSS pixels from the top), looking straight ahead.
 */
export function solveFraming(
  h: number,
  topRow: number,
  boxRow: number,
  ytop = FRAMING.top + FRAMING.headroom,
  ybox = FRAMING.boxTopAt,
): { cy: number; fovDeg: number; halfHeight: number } {
  const ndcTop = 1 - (2 * topRow) / h;
  const ndcBox = 1 - (2 * boxRow) / h;
  const halfHeight = (ytop - ybox) / (ndcTop - ndcBox);
  const cy = ytop - ndcTop * halfHeight;
  const fovDeg = THREE.MathUtils.radToDeg(2 * Math.atan(halfHeight / (CAMERA_DISTANCE - FRAMING.planeZ)));
  return { cy, fovDeg, halfHeight };
}

function glowTexture(): THREE.Texture {
  const c = document.createElement("canvas");
  c.width = c.height = 64;
  const g = c.getContext("2d")!;
  const r = g.createRadialGradient(32, 32, 0, 32, 32, 32);
  r.addColorStop(0, "rgba(255,255,255,1)");
  r.addColorStop(0.25, "rgba(255,255,255,0.55)");
  r.addColorStop(0.6, "rgba(255,255,255,0.12)");
  r.addColorStop(1, "rgba(255,255,255,0)");
  g.fillStyle = r;
  g.fillRect(0, 0, 64, 64);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

/**
 * Additive light that also writes alpha, so on the see-through canvas a halo outside the
 * silhouette shows over the desktop instead of vanishing (premultiplied output).
 */
function glowMaterial(tex: THREE.Texture): THREE.SpriteMaterial {
  const m = new THREE.SpriteMaterial({ map: tex, transparent: true, depthTest: false, depthWrite: false });
  m.blending = THREE.CustomBlending;
  m.blendEquation = THREE.AddEquation;
  m.blendSrc = THREE.SrcAlphaFactor;
  m.blendDst = THREE.OneFactor;
  m.blendSrcAlpha = THREE.OneFactor;
  m.blendDstAlpha = THREE.OneMinusSrcAlphaFactor;
  return m;
}

export class Stage {
  readonly renderer: THREE.WebGLRenderer;
  readonly scene = new THREE.Scene();
  readonly camera = new THREE.PerspectiveCamera(20, 1, 0.05, 20);
  /** Code motions turn this about the neck. */
  readonly pivot = new THREE.Group();
  private holder = new THREE.Group();
  parts: ModelParts | null = null;

  private player: ClipPlayer | null = null;
  private eyeCore: THREE.Sprite;
  private lensTint: THREE.Sprite;
  /** Small cyan light at the eye, so the glow spills onto the mask, hood edge and hoses. */
  private eyeLight = new THREE.PointLight(0x5aebff, 0, 0.6, 2);
  /** One knob for the eye: core brightness, halo size and strength, and light spill. */
  glowStrength = DEFAULT_GLOW_STRENGTH;
  private halo: THREE.Sprite;
  private vents: THREE.Sprite[] = [];
  private tex = glowTexture();
  private corners: THREE.Vector3[] = [];
  private size = { w: 1, h: 1, boxTop: 1 };
  private tmp = new THREE.Vector3();

  constructor(parent: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      premultipliedAlpha: true,
      powerPreference: "low-power",
    });
    this.renderer.setClearColor(0x000000, 0);
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.5));
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;
    parent.appendChild(this.renderer.domElement);

    // Key light warm from the upper left front, rim cyan from behind on the right.
    // The stand-in's texture has its lighting baked in, so the ambient term carries most.
    this.scene.add(new THREE.AmbientLight(0xffffff, 1.15));
    const key = new THREE.DirectionalLight(0xfff1e0, 1.5);
    key.position.set(-1.2, 1.8, 2.5);
    this.scene.add(key);
    const rim = new THREE.DirectionalLight(0x6fdcff, 2.2);
    rim.position.set(1.8, 1.2, -2.2);
    this.scene.add(rim);

    this.pivot.position.set(...FRAMING.pivot);
    this.holder.position.set(-FRAMING.pivot[0], -FRAMING.pivot[1], -FRAMING.pivot[2]);
    this.pivot.add(this.holder);
    this.scene.add(this.pivot);

    this.halo = new THREE.Sprite(glowMaterial(this.tex));
    this.halo.renderOrder = 10;
    this.eyeCore = new THREE.Sprite(glowMaterial(this.tex));
    this.eyeCore.renderOrder = 11;
    // On the stand-in the lens's cyan is painted into the texture, so additive amber
    // alone reads as white: an ordinary-blended amber disc covers the lens first.
    this.lensTint = new THREE.Sprite(
      new THREE.SpriteMaterial({ map: this.tex, transparent: true, depthTest: false, depthWrite: false }),
    );
    this.lensTint.renderOrder = 8;
    this.lensTint.visible = false;
    this.scene.add(this.lensTint, this.halo, this.eyeCore, this.eyeLight);
  }

  setModel(parts: ModelParts): void {
    if (this.parts) this.holder.remove(this.parts.root);
    this.parts = parts;
    this.holder.add(parts.root);
    for (const v of this.vents) this.scene.remove(v);
    this.vents = [];
    // Fallback sprites only where the file has no glowing material.
    this.eyeCore.visible = !parts.eyeMaterial;
    if (!parts.ventMaterial) {
      this.vents = parts.ventAnchors.map(() => {
        const s = new THREE.Sprite(glowMaterial(this.tex));
        s.renderOrder = 9;
        this.scene.add(s);
        return s;
      });
    }
    this.player = new ClipPlayer(parts);

    // Rest bounds in pivot space, for the clickable rectangle.
    this.pivot.updateMatrixWorld(true);
    const box = new THREE.Box3().setFromObject(parts.root);
    const inv = this.pivot.matrixWorld.clone().invert();
    this.corners = [];
    for (const x of [box.min.x, box.max.x])
      for (const y of [box.min.y, box.max.y])
        for (const z of [box.min.z, box.max.z]) this.corners.push(new THREE.Vector3(x, y, z).applyMatrix4(inv));
  }

  hasClip(name: ClipName): boolean {
    return this.player?.has(name) ?? false;
  }

  /** Clip lengths in ms for the clips the file has. */
  clipLengths(): Partial<Record<ClipName, number>> {
    return this.player?.lengths() ?? {};
  }

  /** Canvas size and where the caption box starts, all in CSS pixels. */
  setSize(w: number, h: number, boxTop: number, boxTopAt: number = FRAMING.boxTopAt): void {
    this.size = { w, h, boxTop };
    this.renderer.setSize(w, h, true);
    const f = solveFraming(h, 10, boxTop, FRAMING.top + FRAMING.headroom, boxTopAt);
    this.camera.aspect = w / h;
    this.camera.fov = f.fovDeg;
    this.camera.position.set(0, f.cy, CAMERA_DISTANCE);
    this.camera.lookAt(0, f.cy, 0);
    this.camera.updateProjectionMatrix();
  }

  /**
   * One frame. `clips` are the file clips that should be playing (the body works out
   * which; code motions are already folded into `pose`). `talk` goes to the head bone
   * when there is one, else it is already in `pose`.
   */
  update(dtMs: number, pose: Pose, talk: Pose | null, clips: Set<ClipName>, glow: GlowOutput): void {
    this.pivot.rotation.set(pose.rx, pose.ry, pose.rz);
    this.pivot.position.set(FRAMING.pivot[0] + pose.x, FRAMING.pivot[1] + pose.y, FRAMING.pivot[2] + pose.z);
    this.pivot.scale.setScalar(pose.s);

    this.player?.update(dtMs, clips, talk);
    this.applyGlow(glow);
  }

  private anchorWorld(a: { object: THREE.Object3D; offset: THREE.Vector3 }, out: THREE.Vector3): THREE.Vector3 {
    return a.object.localToWorld(out.copy(a.offset));
  }

  private applyGlow(g: GlowOutput): void {
    const p = this.parts;
    if (!p) return;
    this.scene.updateMatrixWorld(true);
    const col = new THREE.Color(g.color.r, g.color.g, g.color.b);
    const toCam = this.tmp;

    const S = this.glowStrength;
    // Eye: material glow if the file has one, else a bright core sprite.
    const eyePos = this.anchorWorld(p.eyeAnchor, new THREE.Vector3());
    toCam.copy(this.camera.position).sub(eyePos).normalize().multiplyScalar(0.02);
    if (p.eyeMaterial) {
      p.eyeMaterial.emissive.copy(col);
      p.eyeMaterial.emissiveIntensity = EMISSIVE_GAIN * S * g.eye;
    } else {
      const m = this.eyeCore.material;
      m.color.copy(col);
      m.opacity = Math.min(1, 0.45 * S * g.eye);
      this.eyeCore.position.copy(eyePos).add(toCam);
      this.eyeCore.scale.setScalar(0.06 * (0.75 + 0.25 * S) * (0.85 + 0.15 * g.eye));
      const amber = g.color.r > g.color.b;
      this.lensTint.visible = amber;
      if (amber) {
        this.lensTint.material.color.copy(col);
        this.lensTint.material.opacity = Math.min(0.9, 0.35 + 0.45 * g.eye);
        this.lensTint.position.copy(eyePos).add(toCam);
        this.lensTint.scale.setScalar(0.12);
      }
    }
    // Halo: always a sprite (no bloom), its size and strength tied to the glow strength.
    this.halo.material.color.copy(col);
    this.halo.material.opacity = Math.min(0.95, g.haloOpacity * S);
    this.halo.position.copy(eyePos).add(toCam);
    this.halo.scale.setScalar(0.3 * (0.6 + 0.4 * S) * g.haloScale);

    // Light spill: a small point light just in front of the lens, a deeper shade of the
    // eye colour so it tints the mask rather than bleaching it.
    this.eyeLight.color.setRGB(g.color.r * 0.5, g.color.g * 0.85, g.color.b);
    this.eyeLight.intensity = 0.12 * S * g.eye;
    this.eyeLight.distance = 0.32 * (0.6 + 0.4 * S);
    this.eyeLight.position.copy(eyePos).addScaledVector(toCam, 2.5);

    // Vents: always fainter than the eye.
    if (p.ventMaterial) {
      p.ventMaterial.emissive.copy(col);
      p.ventMaterial.emissiveIntensity = EMISSIVE_GAIN * g.vents;
    } else {
      this.vents.forEach((s, i) => {
        const pos = this.anchorWorld(p.ventAnchors[i], new THREE.Vector3());
        s.position.copy(pos).add(toCam);
        s.material.color.copy(col);
        s.material.opacity = Math.min(1, 0.6 * g.vents);
        s.scale.setScalar(0.06);
      });
    }
  }

  /** dev.html ?guides: lines across the model at these heights (model space). */
  showGuides(heights: number[]): void {
    for (const y of heights) {
      const g = new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(-0.6, y, 0.45), new THREE.Vector3(0.6, y, 0.45)]);
      const line = new THREE.Line(g, new THREE.LineBasicMaterial({ color: y === 0 ? 0xff00ff : 0x00ff66, depthTest: false }));
      line.renderOrder = 20;
      this.holder.add(line);
    }
  }

  render(): void {
    this.renderer.render(this.scene, this.camera);
  }

  /** The character's on-screen rectangle above the caption box, in CSS pixels (stage space). */
  characterRect(pad = 6): HitRect | null {
    if (!this.corners.length) return null;
    // At the rest pose, so the rectangle does not wobble with every nod.
    const rest = new THREE.Matrix4().makeTranslation(...FRAMING.pivot);
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const c of this.corners) {
      const v = this.tmp.copy(c).applyMatrix4(rest).project(this.camera);
      const sx = ((v.x + 1) / 2) * this.size.w;
      const sy = ((1 - v.y) / 2) * this.size.h;
      x0 = Math.min(x0, sx); x1 = Math.max(x1, sx);
      y0 = Math.min(y0, sy); y1 = Math.max(y1, sy);
    }
    x0 = Math.max(0, x0 - pad); y0 = Math.max(0, y0 - pad);
    x1 += pad;
    x1 = Math.min(this.size.w, x1); y1 = Math.min(this.size.boxTop, y1);
    if (x1 <= x0 || y1 <= y0) return null;
    return { x: Math.round(x0), y: Math.round(y0), width: Math.round(x1 - x0), height: Math.round(y1 - y0) };
  }

  dispose(): void {
    this.renderer.dispose();
  }
}
