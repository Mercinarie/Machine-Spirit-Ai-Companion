# Session 1, step 3: give the bust a cloak round the back.
#
# The Hunyuan body under the hood is a slab 0.3 deep. TRELLIS has a believable cloak, so
# its lower back is cut out (below CUT_Z, behind CUT_Y), closed, and joined onto the
# Hunyuan mesh with an exact boolean union. The Hunyuan front stays untouched because the
# TRELLIS piece starts behind the Hunyuan robe front.
import bmesh
import bpy
from mathutils import Vector

CUT_Z = 0.36   # keep TRELLIS below this height (the hood rim at the back)
CUT_Y = -0.06  # keep TRELLIS behind this depth (Hunyuan robe front is at y = -0.15)
SHRINK = 1.0   # optional scale of the cloak piece about the bust axis


def fresh_copy(src_name, name):
    src = bpy.data.objects[src_name]
    old = bpy.data.objects.get(name)
    if old:
        bpy.data.objects.remove(old, do_unlink=True)
    me = src.data.copy()
    me.name = name
    o = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(o)
    return o


def merged(o):
    bm = bmesh.new()
    bm.from_mesh(o.data)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-6)
    return bm


hy = fresh_copy("HY_src", "HY_work")
bm = merged(hy)
bm.to_mesh(hy.data)
bm.free()

cl = fresh_copy("TR_ref", "TR_cloak")
cl.hide_set(False)
cl.display_type = "TEXTURED"
cl.show_in_front = False
bm = merged(cl)
for co, no in (((0, 0, CUT_Z), (0, 0, 1)), ((0, CUT_Y, 0), (0, -1, 0))):
    geom = bm.verts[:] + bm.edges[:] + bm.faces[:]
    res = bmesh.ops.bisect_plane(bm, geom=geom, plane_co=co, plane_no=no, clear_outer=True)
    cut_edges = [e for e in res["geom_cut"] if isinstance(e, bmesh.types.BMEdge)]
    bmesh.ops.holes_fill(bm, edges=bm.edges[:], sides=0)
bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
if SHRINK != 1.0:
    for v in bm.verts:
        v.co.x *= SHRINK
        v.co.y *= SHRINK
bm.to_mesh(cl.data)
bad = sum(1 for e in bm.edges if not e.is_manifold)
print("cloak piece faces", len(bm.faces), "non-manifold edges", bad)
bm.free()

mod = hy.modifiers.new("cloak", "BOOLEAN")
mod.operation = "UNION"
mod.solver = "EXACT"
mod.object = cl
bpy.context.view_layer.objects.active = hy
bpy.ops.object.select_all(action="DESELECT")
hy.select_set(True)
bpy.ops.object.modifier_apply(modifier=mod.name)
cl.hide_set(True)
bpy.data.objects["HY_src"].hide_set(True)
print("HY_work faces", len(hy.data.polygons))
