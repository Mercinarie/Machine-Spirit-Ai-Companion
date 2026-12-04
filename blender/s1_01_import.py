# Session 1, step 1: a clean scene with the Hunyuan base and the TRELLIS reference.
import bpy
from mathutils import Vector

import ms_common as C

# Clear the startup scene (cube, light, camera) and orphan data.
for o in list(bpy.data.objects):
    bpy.data.objects.remove(o, do_unlink=True)
for coll in (bpy.data.meshes, bpy.data.materials, bpy.data.images, bpy.data.cameras, bpy.data.lights):
    for d in list(coll):
        if d.users == 0:
            coll.remove(d)

hy = C.import_glb(C.HUNYUAN, "HY_src")
tr = C.import_glb(C.TRELLIS, "TR_ref")


def bounds(o):
    pts = [o.matrix_world @ Vector(c) for c in o.bound_box]
    lo = Vector([min(p[i] for p in pts) for i in range(3)])
    hi = Vector([max(p[i] for p in pts) for i in range(3)])
    return lo, hi


for o in (hy, tr):
    lo, hi = bounds(o)
    print(o.name, "faces", len(o.data.polygons), "lo", tuple(round(v, 4) for v in lo), "hi", tuple(round(v, 4) for v in hi),
          "mats", [m.name for m in o.data.materials])
