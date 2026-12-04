# Session 2, step 3: a clean, light body mesh.
#
# HY_work (booleans, smoothing and peaking left a few slivers, fragments and a crumpled
# hem) is voxel-remeshed into one closed surface, the crumpled hem at the back is relaxed,
# and the result is decimated to BODY_TRIS. HY_work itself stays as the bake source,
# since it still carries the Hunyuan UVs and texture.
import bpy
import numpy as np

VOXEL = 0.0028
BODY_TRIS = 20500
HEM = dict(y0=-0.05, y1=0.05, z0=0.22, z1=0.48)  # region of the back hem to relax

src = bpy.data.objects["HY_work"]
old = bpy.data.objects.get("Body_low")
if old:
    bpy.data.objects.remove(old, do_unlink=True)
o = bpy.data.objects.new("Body_low", src.data.copy())
o.data.name = "Body_low"
bpy.context.scene.collection.objects.link(o)
o.data.materials.clear()
bpy.context.view_layer.objects.active = o
bpy.ops.object.select_all(action="DESELECT")
o.select_set(True)

m = o.modifiers.new("remesh", "REMESH")
m.mode = "VOXEL"
m.voxel_size = VOXEL
m.adaptivity = 0.0
bpy.ops.object.modifier_apply(modifier=m.name)
print("voxel faces", len(o.data.polygons))

# Keep only the biggest piece (the voxel pass can leave specks).
import bmesh
bm = bmesh.new()
bm.from_mesh(o.data)
seen = set()
parts = []
for f in bm.faces:
    if f in seen:
        continue
    stack, part = [f], [f]
    seen.add(f)
    while stack:
        x = stack.pop()
        for e in x.edges:
            for g in e.link_faces:
                if g not in seen:
                    seen.add(g)
                    stack.append(g)
                    part.append(g)
    parts.append(part)
parts.sort(key=len, reverse=True)
if len(parts) > 1:
    bmesh.ops.delete(bm, geom=[f for p in parts[1:] for f in p], context="FACES")
print("pieces", len(parts), [len(p) for p in parts[:4]])
bm.to_mesh(o.data)
bm.free()

# Relax the back hem (where the hood meets the cloak) with a weighted smooth.
me = o.data
co = np.array([v.co[:] for v in me.vertices])


def ramp(x, a, b):
    return np.clip((x - a) / (b - a), 0, 1)


w = ramp(co[:, 1], HEM["y0"], HEM["y1"]) * ramp(co[:, 2], HEM["z0"], HEM["z0"] + 0.04) * (1 - ramp(co[:, 2], HEM["z1"] - 0.06, HEM["z1"]))
vg = o.vertex_groups.new(name="hem")
for i in np.nonzero(w > 0.01)[0]:
    vg.add([int(i)], float(w[i]), "REPLACE")
sm = o.modifiers.new("hem", "SMOOTH")
sm.factor = 0.8
sm.iterations = 12
sm.vertex_group = "hem"
bpy.ops.object.modifier_apply(modifier=sm.name)
for g in list(o.vertex_groups):
    o.vertex_groups.remove(g)

# Decimate to the body budget.
dec = o.modifiers.new("decimate", "DECIMATE")
dec.decimate_type = "COLLAPSE"
dec.ratio = BODY_TRIS / max(1, sum(len(p.vertices) - 2 for p in o.data.polygons))
dec.use_collapse_triangulate = True
bpy.ops.object.modifier_apply(modifier=dec.name)
for p in o.data.polygons:
    p.use_smooth = True
tris = sum(len(p.vertices) - 2 for p in o.data.polygons)
bm = bmesh.new()
bm.from_mesh(o.data)
print("Body_low tris", tris, "non-manifold edges", sum(1 for e in bm.edges if not e.is_manifold))
bm.free()
src.hide_set(True)
