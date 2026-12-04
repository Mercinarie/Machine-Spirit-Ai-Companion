# Session 4, step 1: the eight clips of plan 2.6, as named armature actions on NLA tracks
# (the glTF exporter's ACTIONS mode exports each as its own animation).
#
# Lengths and motions follow the body's code motions (app/src/scene/motions.ts and
# CLIP_MS in app/src/body/machine.ts), so the file's clips and the fallback feel alike.
#
# The body plays idle all the time and mixes a one-shot clip in at full weight; three.js
# averages two actions on the same bone, so idle never keys `head` or `eye`: the head and
# eye clips then play at full size. Idle breathes through `body`, `hood` and the hoses.
#
# Bone axes (roll 0): head, body, root point up, so local X = nod (+ tips the top toward
# the viewer), local Y = turn, local Z = tilt; root/body location: local Y = up, local Z =
# toward the viewer. The eye bone points out of the lens: local Z scale squashes it
# vertically (blink).
import math

import bpy

FPS = 30
TAU = 2 * math.pi
arm = bpy.data.objects["Armature"]
scn = bpy.context.scene
scn.render.fps = FPS


def plateau(p, a=0.25):
    if p <= 0 or p >= 1:
        return 0.0
    e = lambda x: x * x * (3 - 2 * x)
    if p < a:
        return e(p / a)
    if p > 1 - a:
        return e((1 - p) / a)
    return 1.0


def ease(x):
    x = min(1.0, max(0.0, x))
    return x * x * (3 - 2 * x)


# Each clip: (length in seconds, function(t seconds, p 0..1) -> {bone: {channel: value}})
def idle(t, p):
    breath = math.sin(TAU * t / 3.8)
    slow = math.sin(TAU * t / 7.6)
    out = {
        "body": {"loc": (0, 0.004 * breath, 0), "rot": (0.008 * math.sin(TAU * t / 3.8 + 0.6), 0.03 * slow, 0.012 * math.sin(TAU * t / 7.6 + 1.3)),
                 "scale": (1 + 0.004 * breath,) * 3},
        "hood": {"rot": (0.015 * math.sin(TAU * t / 3.8 - 0.8), -0.02 * slow, 0)},
    }
    for side, sgn in (("L", 1), ("R", -1)):
        for i in (1, 2, 3):
            ph = TAU * t / 3.8 - 0.5 * i
            out[f"hose_{side}_{i:02d}"] = {"rot": (0.03 * math.sin(ph), 0, sgn * 0.025 * math.sin(TAU * t / 7.6 - 0.4 * i))}
    return out


def eye_refocus(t, p):
    # the lens pulls in, overshoots and settles; the head tilts a touch as it looks
    s = 1 - 0.16 * math.sin(math.pi * min(1, p / 0.45)) if p < 0.45 else 1 + 0.08 * math.sin(math.pi * (p - 0.45) / 0.55) * (1 - p) * 2
    return {"eye": {"scale": (s, s, s)}, "head": {"rot": (0, 0, 0.025 * math.sin(math.pi * p))}}


def blink(t, p):
    sq = math.sin(math.pi * p)
    return {"eye": {"scale": (1 + 0.05 * sq, 1, 1 - 0.9 * sq)}}


def bow(t, p):
    b = math.sin(math.pi * p) ** 2
    return {"head": {"rot": (0.2 * b, 0, 0)}, "body": {"rot": (0.07 * b, 0, 0), "loc": (0, -0.01 * b, 0)},
            "hood": {"rot": (0.06 * math.sin(math.pi * max(0, p - 0.08) / 0.92) ** 2, 0, 0)}}


def done(t, p):
    n = math.sin(TAU * p) ** 2
    return {"head": {"rot": (0.13 * n, 0, 0)}, "body": {"loc": (0, -0.006 * n, 0)},
            "hood": {"rot": (0.04 * math.sin(TAU * max(0, p - 0.05)) ** 2, 0, 0)}}


def failed(t, p):
    env = (1 - p) * min(1, p * 8)
    out = {"head": {"rot": (0.05 * math.sin(math.pi * p), 0.16 * math.sin(TAU * 3 * p) * env, 0)},
           "hood": {"rot": (0, -0.05 * math.sin(TAU * 3 * p - 0.6) * env, 0)}}
    for side, sgn in (("L", 1), ("R", -1)):
        for i in (1, 2, 3):
            out[f"hose_{side}_{i:02d}"] = {"rot": (0, 0, sgn * 0.05 * math.sin(TAU * 3 * p - 0.4 * i) * env)}
    return out


def needs_you(t, p):
    l = plateau(p)
    return {"head": {"rot": (0.06 * l, 0, 0)}, "body": {"rot": (0.05 * l, 0, 0)},
            "root": {"loc": (0, -0.01 * l, 0.06 * l), "scale": (1 + 0.035 * l,) * 3},
            "eye": {"scale": (1 + 0.08 * l,) * 3}}


def listening(t, p):
    # eases into the listening pose; the body clamps the last frame while listening is on
    b = ease(p / 0.8)
    return {"head": {"rot": (-0.08 * b, 0, 0.03 * b)}, "body": {"loc": (0, 0.008 * b, 0)},
            "hood": {"rot": (-0.03 * b, 0, 0.01 * b)}, "eye": {"scale": (1 + 0.06 * b,) * 3}}


CLIPS = {
    "idle": (7.6, idle),
    "eye_refocus": (0.9, eye_refocus),
    "blink": (0.18, blink),
    "bow": (1.4, bow),
    "listening": (0.6, listening),
    "done": (1.3, done),
    "failed": (1.7, failed),
    "needs_you": (1.9, needs_you),
}


def reset_pose():
    for pb in arm.pose.bones:
        pb.rotation_mode = "XYZ"
        pb.location = (0, 0, 0)
        pb.rotation_euler = (0, 0, 0)
        pb.scale = (1, 1, 1)


ad = arm.animation_data or arm.animation_data_create()
for tr in list(ad.nla_tracks):
    ad.nla_tracks.remove(tr)
ad.action = None
for name in CLIPS:
    a = bpy.data.actions.get(name)
    if a:
        bpy.data.actions.remove(a)

for name, (length, fn) in CLIPS.items():
    reset_pose()
    act = bpy.data.actions.new(name)
    act.use_fake_user = True
    ad.action = act
    frames = max(2, round(length * FPS))
    keyed = set()
    for f in range(frames + 1):
        t = f / FPS
        p = f / frames
        vals = fn(t, p)
        for bone, ch in vals.items():
            pb = arm.pose.bones[bone]
            if "loc" in ch:
                pb.location = ch["loc"]
                pb.keyframe_insert("location", frame=f)
            if "rot" in ch:
                pb.rotation_euler = ch["rot"]
                pb.keyframe_insert("rotation_euler", frame=f)
            if "scale" in ch:
                pb.scale = ch["scale"]
                pb.keyframe_insert("scale", frame=f)
            keyed.add(bone)
    act.frame_range = (0, frames)
    ad.action = None
    tr = ad.nla_tracks.new()
    tr.name = name
    tr.strips.new(name, 0, act)
    tr.mute = True
    print(f"{name}: {length}s, {frames} frames, bones {sorted(keyed)}")

reset_pose()
ad.action = None
