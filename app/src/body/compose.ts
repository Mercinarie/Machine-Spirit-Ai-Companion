// Per-feature fallback for motion (plan 2.6): for each clip the body wants this frame,
// the file's clip if it has one, else the code motion with the same name. Pure.
import { addPose, clipPose, idlePose, listeningPose, pose, type Pose } from "../scene/motions";
import type { AccentClip, ClipName, MoodClip } from "./machine";

export interface ComposeInput {
  /** Time in ms (drives the idle loop). */
  t: number;
  /** The one-shot clip playing, if any. */
  shot: { name: MoodClip | AccentClip; t: number } | null;
  listeningOn: boolean;
  /** 0-1 ease of the listening pose. */
  listenBlend: number;
  /** The talking head motion this frame. */
  talk: Pose;
  /** Does the model file have this clip? */
  has: (name: ClipName) => boolean;
  /** Does the model have a head bone (then the talk motion turns only the head)? */
  headBone: boolean;
}

export interface Composed {
  /** Code motion for the whole model. */
  pose: Pose;
  /** File clips to play. */
  clips: Set<ClipName>;
  /** Talk motion for the head bone, or null when it is already in `pose`. */
  headTalk: Pose | null;
}

export function compose(i: ComposeInput): Composed {
  const clips = new Set<ClipName>();
  let p = pose();
  if (i.has("idle")) clips.add("idle");
  else p = addPose(p, idlePose(i.t));
  if (i.shot) {
    if (i.has(i.shot.name)) clips.add(i.shot.name);
    else p = addPose(p, clipPose(i.shot.name, i.shot.t));
  }
  if (i.has("listening")) {
    if (i.listeningOn) clips.add("listening");
  } else p = addPose(p, listeningPose(i.listenBlend));
  if (!i.headBone) p = addPose(p, i.talk);
  return { pose: p, clips, headTalk: i.headBone ? i.talk : null };
}
