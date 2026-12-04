# Session 3, step 2: pose tests. pose_test(name) puts the rig in one test pose; rest()
# clears it. Angles are in the bones' local axes (head points up +Z, so local X tilts it
# forward/back (nod), local Y is the turn about its own length, local Z leans it sideways).
import math

import bpy

POSES = {
    "nod": {"head": (math.radians(14), 0, 0)},
    "turn": {"head": (0, math.radians(28), 0)},
    "tilt": {"head": (0, 0, math.radians(14))},
    "talk": {"head": (math.radians(6), math.radians(8), math.radians(6))},
    "hood_trail": {"head": (0, math.radians(20), 0), "hood": (0, math.radians(-8), math.radians(4))},
    "hose_sway": {f"hose_{s}_{i:02d}": (math.radians(10), 0, math.radians(8 if s == "L" else -8)) for s in "LR" for i in (1, 2, 3)},
    "bob": {"body": (math.radians(4), 0, 0)},
}


def rest():
    arm = bpy.data.objects["Armature"]
    for pb in arm.pose.bones:
        pb.rotation_mode = "XYZ"
        pb.rotation_euler = (0, 0, 0)
        pb.location = (0, 0, 0)
        pb.scale = (1, 1, 1)


def pose_test(name):
    rest()
    arm = bpy.data.objects["Armature"]
    for bone, rot in POSES[name].items():
        arm.pose.bones[bone].rotation_euler = rot
    if name == "bob":
        arm.pose.bones["root"].location = (0, 0.015, 0)
    bpy.context.view_layer.update()
