// The named-clip path: plays the model file's contract clips with an AnimationMixer, and
// adds the talking motion to the head bone. No renderer, so it runs in the tests too.
import * as THREE from "three";
import type { ClipName } from "../body/machine";
import type { ModelParts } from "./model";
import type { Pose } from "./motions";

const FADE_IN_S = 0.15;
const FADE_OUT_S = 0.25;

export class ClipPlayer {
  readonly mixer: THREE.AnimationMixer | null;
  private actions = new Map<ClipName, THREE.AnimationAction>();
  private playing = new Set<ClipName>();
  private head: THREE.Bone | null;
  private headRest = new THREE.Quaternion();
  private q = new THREE.Quaternion();
  private e = new THREE.Euler();

  constructor(parts: ModelParts) {
    this.head = parts.head;
    if (this.head) this.headRest.copy(this.head.quaternion);
    this.mixer = parts.clips.size ? new THREE.AnimationMixer(parts.root) : null;
    for (const [name, clip] of parts.clips) {
      const a = this.mixer!.clipAction(clip);
      if (name === "idle") {
        a.setLoop(THREE.LoopRepeat, Infinity).play();
        this.playing.add("idle");
      } else {
        a.setLoop(THREE.LoopOnce, 1);
        a.clampWhenFinished = true;
      }
      this.actions.set(name, a);
    }
  }

  has(name: ClipName): boolean {
    return this.actions.has(name);
  }

  /** Lengths in ms of the clips the file has. */
  lengths(): Partial<Record<ClipName, number>> {
    const out: Partial<Record<ClipName, number>> = {};
    for (const [n, a] of this.actions) out[n] = a.getClip().duration * 1000;
    return out;
  }

  /** The clips currently playing or fading out (idle included). */
  active(): ClipName[] {
    return [...this.actions].filter(([, a]) => a.isRunning() && a.getEffectiveWeight() > 0).map(([n]) => n);
  }

  /**
   * One step: start the clips in `want` that are not playing, fade out the ones that are no
   * longer wanted, advance the mixer, then turn the head bone by `talk` on top.
   */
  update(dtMs: number, want: Set<ClipName>, talk: Pose | null): void {
    // The head goes back to rest first, so a head the clips do not animate does not
    // accumulate the talking turn frame after frame.
    if (this.head) this.head.quaternion.copy(this.headRest);
    if (this.mixer) {
      for (const name of want) {
        if (name === "idle" || this.playing.has(name)) continue;
        this.actions.get(name)?.reset().setEffectiveWeight(1).fadeIn(FADE_IN_S).play();
        this.playing.add(name);
      }
      for (const name of [...this.playing]) {
        if (name === "idle" || want.has(name)) continue;
        this.actions.get(name)?.fadeOut(FADE_OUT_S);
        this.playing.delete(name);
      }
      this.mixer.update(dtMs / 1000);
    }
    if (this.head && talk) this.head.quaternion.multiply(this.q.setFromEuler(this.e.set(talk.rx, talk.ry, talk.rz)));
  }
}
