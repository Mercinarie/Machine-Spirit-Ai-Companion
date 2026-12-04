# Session 1, step 5: cut the old Hunyuan hoses away and lay new hose curves.
#
# The old hoses loop forward from the rebreather canisters and back into the body under
# the hood. A tube a little fatter than them, along their centreline (measured from the
# hose faces, offset inward by the hose radius), is subtracted from the mesh with an exact
# boolean. The new hoses run from the canisters down and in to the cog-and-skull emblem,
# as bevelled curves (meshed and ribbed in session 2).
import bpy

OLD_PATH = [  # +X side; the -X side is mirrored. Re-centred on the hose surface.
    (0.150, -0.306, 0.329),
    (0.178, -0.331, 0.279),
    (0.206, -0.327, 0.247),
    (0.238, -0.315, 0.215),
    (0.269, -0.285, 0.207),
    (0.298, -0.250, 0.211),
    (0.301, -0.208, 0.218),
    (0.309, -0.172, 0.236),
    (0.311, -0.157, 0.277),
    (0.327, -0.102, 0.302),
]
CUT_R = 0.056  # measured hose radius 0.041-0.045, plus margin

NEW_PATH = [
    # Owner, 2026-12-04, second look: out past the cheeks, then down against the sides of the
    # robe (centre about one radius in front of the cloth, measured by ray casts), passing in
    # front of the hood's lower rim, and in to the emblem low. Kept thick.
    (0.150, -0.300, 0.335),
    (0.235, -0.325, 0.305),
    (0.305, -0.200, 0.240),
    (0.325, -0.122, 0.175),
    (0.310, -0.124, 0.118),
    (0.250, -0.150, 0.095),
    (0.170, -0.175, 0.095),
    (0.115, -0.160, 0.118),
    (0.082, -0.115, 0.135),
]
HOSE_R = 0.038


def curve(name, pts, radius, mirror=False):
    old = bpy.data.objects.get(name)
    if old:
        bpy.data.objects.remove(old, do_unlink=True)
    cu = bpy.data.curves.new(name, "CURVE")
    cu.dimensions = "3D"
    cu.bevel_depth = radius
    cu.bevel_resolution = 4
    cu.resolution_u = 16
    cu.use_fill_caps = True
    sp = cu.splines.new("BEZIER")
    sp.bezier_points.add(len(pts) - 1)
    for bp, p in zip(sp.bezier_points, pts):
        bp.co = (-p[0] if mirror else p[0], p[1], p[2])
        bp.handle_left_type = bp.handle_right_type = "AUTO"
    o = bpy.data.objects.new(name, cu)
    bpy.context.scene.collection.objects.link(o)
    return o


def to_mesh(o):
    dg = bpy.context.evaluated_depsgraph_get()
    me = bpy.data.meshes.new_from_object(o.evaluated_get(dg))
    name = o.name
    bpy.data.objects.remove(o, do_unlink=True)
    # Weld the caps to the tube, so the cutter is closed (the exact boolean needs that).
    import bmesh
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    bad = sum(1 for e in bm.edges if not e.is_manifold)
    bm.to_mesh(me)
    bm.free()
    if bad:
        print(name, "still has", bad, "non-manifold edges")
    m = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(m)
    return m


if __name__ == "__main__" or True:
    hy = bpy.data.objects["HY_work"]
    cutters = [to_mesh(curve("_cut_R", OLD_PATH, CUT_R)), to_mesh(curve("_cut_L", OLD_PATH, CUT_R, mirror=True))]
    for c in cutters:
        mod = hy.modifiers.new("cut_old_hose", "BOOLEAN")
        mod.operation = "DIFFERENCE"
        mod.solver = "EXACT"
        mod.use_self = True
        mod.object = c
        bpy.context.view_layer.objects.active = hy
        bpy.ops.object.modifier_apply(modifier=mod.name)
        c.hide_set(True)
    curve("Hose_R", NEW_PATH, HOSE_R)
    curve("Hose_L", NEW_PATH, HOSE_R, mirror=True)
    print("HY_work faces", len(hy.data.polygons))
    if len(hy.data.polygons) < 30000:
        raise RuntimeError("boolean lost the mesh; reload HY_work from the last save")
