# Session 2, step 4: the skinned mesh "Body" = clean body + both hose tubes, with one UV
# layout. The face, mask and emblem get more texture space than the back.
import math

import bmesh
import bpy
from bpy_extras import bmesh_utils
from mathutils import Vector

old = bpy.data.objects.get("Body")
if old:
    bpy.data.objects.remove(old, do_unlink=True)

parts = []
for name in ("Body_low", "HoseMesh_L", "HoseMesh_R"):
    src = bpy.data.objects[name]
    o = bpy.data.objects.new("Body" if name == "Body_low" else name + "_j", src.data.copy())
    bpy.context.scene.collection.objects.link(o)
    o.data.materials.clear()
    if name != "Body_low":
        g = o.vertex_groups.new(name="hose_" + name[-1])
        g.add(list(range(len(o.data.vertices))), 1.0, "REPLACE")
    parts.append(o)
    src.hide_set(True)
    src.hide_render = True

bpy.ops.object.select_all(action="DESELECT")
for o in parts:
    o.select_set(True)
body = parts[0]
bpy.context.view_layer.objects.active = body
bpy.ops.object.join()
body.data.name = "Body"
for uv in list(body.data.uv_layers):
    body.data.uv_layers.remove(uv)
body.data.uv_layers.new(name="UVMap")

bpy.ops.object.mode_set(mode="EDIT")
bpy.ops.mesh.select_all(action="SELECT")
bpy.ops.uv.smart_project(angle_limit=math.radians(60), island_margin=0.002, area_weight=0.0, correct_aspect=True, scale_to_bounds=False)
bpy.ops.object.mode_set(mode="OBJECT")

# Weight the islands: more pixels where the eye looks.
bm = bmesh.new()
bm.from_mesh(body.data)
uvl = bm.loops.layers.uv.active
dl = bm.verts.layers.deform.active
islands = bmesh_utils.bmesh_linked_uv_islands(bm, uvl)
counts = {}
for faces in islands:
    c = sum((f.calc_center_median() for f in faces), Vector()) / len(faces)
    hose = dl is not None and any(len(f.verts[0][dl]) for f in faces[:1])
    if hose:
        k, tag = 0.9, "hose"
    elif c.y < -0.18 and c.z > 0.24:
        k, tag = 1.8, "face"
    elif c.y < -0.08:
        k, tag = 1.3, "front"
    else:
        k, tag = 0.75, "back"
    counts[tag] = counts.get(tag, 0) + 1
    uvs = [l[uvl] for f in faces for l in f.loops]
    cu = sum((u.uv for u in uvs), Vector((0, 0))) / len(uvs)
    for u in uvs:
        u.uv = cu + (u.uv - cu) * k
bm.to_mesh(body.data)
bm.free()
print("islands", len(islands), counts)

bpy.ops.object.mode_set(mode="EDIT")
bpy.ops.mesh.select_all(action="SELECT")
bpy.ops.uv.select_all(action="SELECT")
bpy.ops.uv.pack_islands(rotate=True, margin=0.004)
bpy.ops.object.mode_set(mode="OBJECT")
print("Body tris", sum(len(p.vertices) - 2 for p in body.data.polygons))
