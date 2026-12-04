# Session 3, step 1: normalise, bones (plan 2.6), weights, and the glow parts on the head.
#
# Normalise: Body, Eye and Vents together 1.0 tall, base centre at the origin.
# Bones (Blender space, Z up, the face towards -Y):
#   root        base, parent of everything (the body code moves the whole model)
#   body        the robe and chest; the bob
#   head        pivot at the neck (z 0.36, as the body's code motions use); hood, face, mask
#   hood        the top and back of the hood, so it can trail the head a little
#   eye         at the lens, parent of the Eye mesh (blink and refocus scale it)
#   hose_X_01..03  each hose, canister to emblem
# Weights are written by script, not heat-mapped, so they are the same on every run:
#   hoses by their hose_s attribute (head at the canister end, body at the emblem end;
#   the chains are children of body);
#   the rest by height across the neck, with the hood share on the top and back of the hood.
import bpy
import numpy as np
from mathutils import Matrix, Vector

NECK_Z = 0.36
HEAD_BLEND = (0.21, 0.30)   # body below, head above; the whole mask and canisters are head
HOOD_Z = (0.60, 0.86)       # hood share rises over this height ...
HOOD_Y = (-0.16, 0.06)      # ... and towards the back
HOOD_MAX = 0.65
HOSE_KNOTS = [0.10, 0.36, 0.62, 0.88]  # hose_s where 01, 02, 03 start, and where 03 ends

scn = bpy.context.scene
body = bpy.data.objects["Body"]
eye = bpy.data.objects["Eye"]
vents = bpy.data.objects["Vents"]
parts = [body, eye, vents]

# --- normalise ---------------------------------------------------------------------------
for o in parts:  # unparent, keeping where they are (the rig may be rebuilt)
    mw = o.matrix_world.copy()
    o.parent = None
    o.matrix_world = mw
co = np.concatenate([np.array([o.matrix_world @ v.co for v in o.data.vertices]) for o in parts])
lo, hi = co.min(0), co.max(0)
k = 1.0 / (hi[2] - lo[2])
shift = Vector((-(lo[0] + hi[0]) / 2, -(lo[1] + hi[1]) / 2, -lo[2]))
M = Matrix.Diagonal((k, k, k, 1)) @ Matrix.Translation(shift)
if abs(k - 1) > 1e-4 or shift.length > 1e-4:
    for o in parts:
        o.data.transform(M @ o.matrix_world)
        o.matrix_world = Matrix.Identity(4)
        o.data.update()
print("normalised: scale", round(k, 4), "shift", tuple(round(v, 4) for v in shift))

# --- armature ----------------------------------------------------------------------------
old = bpy.data.objects.get("Armature")
if old:
    bpy.data.objects.remove(old, do_unlink=True)
arm_data = bpy.data.armatures.new("Armature")
arm = bpy.data.objects.new("Armature", arm_data)
scn.collection.objects.link(arm)
arm.show_in_front = True
bpy.ops.object.select_all(action="DESELECT")
bpy.context.view_layer.objects.active = arm
arm.select_set(True)
bpy.ops.object.mode_set(mode="EDIT")
eb = arm_data.edit_bones


def bone(name, head, tail, parent=None, connect=False):
    b = eb.new(name)
    b.head, b.tail = Vector(head), Vector(tail)
    b.roll = 0.0
    if parent:
        b.parent = eb[parent]
        b.use_connect = connect
    return b


bone("root", (0, 0, 0), (0, 0, 0.08))
bone("body", (0, 0, 0.08), (0, 0, NECK_Z), "root")
bone("head", (0, 0, NECK_Z), (0, 0, 0.78), "body", connect=True)
bone("hood", (0, 0.04, 0.66), (0, 0.06, 0.95), "head")
eye_c = Vector(np.array([v.co for v in eye.data.vertices]).mean(0))
bone("eye", eye_c + Vector((0, 0.03, 0)), eye_c + Vector((0, -0.03, 0)), "head")

# hoses: sample each hose's centreline by hose_s
me = body.data
pos = np.array([v.co[:] for v in me.vertices])
hs = np.zeros(len(pos))
me.attributes["hose_s"].data.foreach_get("value", hs)
grp = {g.name: g.index for g in body.vertex_groups}


def in_group(gname):
    idx = grp[gname]
    m = np.zeros(len(pos), bool)
    for v in me.vertices:
        for g in v.groups:
            if g.group == idx and g.weight > 0.5:
                m[v.index] = True
    return m


hose_mask = {}
for side in ("L", "R"):
    m = in_group("hose_" + side)
    hose_mask[side] = m

    def centre(s):
        sel = m & (np.abs(hs - s) < 0.02)
        return Vector(pos[sel].mean(0))

    for i in range(3):
        a, b = HOSE_KNOTS[i], HOSE_KNOTS[i + 1]
        # The chains hang from the body (most of each hose lies on the robe); only the
        # canister end is weighted to the head.
        parent = "body" if i == 0 else f"hose_{side}_{i:02d}"
        bone(f"hose_{side}_{i + 1:02d}", centre(a), centre(b), parent, connect=i > 0)
bpy.ops.object.mode_set(mode="OBJECT")

# --- weights -----------------------------------------------------------------------------
for g in list(body.vertex_groups):
    if g.name not in ("hose_L", "hose_R"):
        body.vertex_groups.remove(g)


def smooth(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


n = len(pos)
W = {name: np.zeros(n) for name in ("body", "head", "hood", "hose_L_01", "hose_L_02", "hose_L_03", "hose_R_01", "hose_R_02", "hose_R_03")}
any_hose = hose_mask["L"] | hose_mask["R"]
# body and head by height; hood takes a share of the head on the top and back of the hood
h = smooth((pos[:, 2] - HEAD_BLEND[0]) / (HEAD_BLEND[1] - HEAD_BLEND[0]))
hood = HOOD_MAX * smooth((pos[:, 2] - HOOD_Z[0]) / (HOOD_Z[1] - HOOD_Z[0])) * smooth((pos[:, 1] - HOOD_Y[0]) / (HOOD_Y[1] - HOOD_Y[0]))
W["body"] = np.where(any_hose, 0, 1 - h)
W["head"] = np.where(any_hose, 0, h * (1 - hood))
W["hood"] = np.where(any_hose, 0, h * hood)
# hoses: piecewise-linear blend along hose_s between head, 01, 02, 03, body
for side in ("L", "R"):
    m = hose_mask[side]
    names = ["head", f"hose_{side}_01", f"hose_{side}_02", f"hose_{side}_03", "body"]
    # control points: the middle of each segment carries that bone fully
    ks = HOSE_KNOTS
    ctrl = [ks[0] - 0.05, (ks[0] + ks[1]) / 2, (ks[1] + ks[2]) / 2, (ks[2] + ks[3]) / 2, ks[3] + 0.06]
    s = hs[m]
    for j, name in enumerate(names):
        left = ctrl[j - 1] if j > 0 else -1e9
        right = ctrl[j + 1] if j < len(ctrl) - 1 else 1e9
        c = ctrl[j]
        w = np.where(s <= c, np.clip((s - left) / max(c - left, 1e-9), 0, 1), np.clip((right - s) / max(right - c, 1e-9), 0, 1))
        W[name][m] += w

total = sum(W.values())
for name, w in W.items():
    w = w / np.maximum(total, 1e-9)
    g = body.vertex_groups.new(name=name)
    for i in np.nonzero(w > 1e-4)[0]:
        g.add([int(i)], float(w[i]), "REPLACE")

mod = body.modifiers.get("Armature") or body.modifiers.new("Armature", "ARMATURE")
mod.object = arm
body.parent = arm
body.matrix_parent_inverse = arm.matrix_world.inverted()


def parent_to_bone(o, bone_name):
    mw = o.matrix_world.copy()
    o.parent = arm
    o.parent_type = "BONE"
    o.parent_bone = bone_name
    bpy.context.view_layer.update()
    o.matrix_world = mw


parent_to_bone(eye, "eye")
parent_to_bone(vents, "head")
print("bones", [b.name for b in arm_data.bones])
print("unweighted body verts", int((total < 1e-6).sum()))
