# Session 2, step 2: the hose curves become ribbed tube meshes.
#
# Each curve is sampled by arc length into rings (SIDES around, a ring every STEP), with
# parallel-transport frames so the tube does not twist. The radius swells into a rib every
# RIB_PERIOD, like the ribbed hoses in the picture. Two attributes go on the vertices:
#   hose_s  0 at the canister .. 1 at the emblem (used for the hose bone weights)
#   rib     0..1, how far up a rib the vertex is (used to paint the ribs a little lighter)
import math

import bmesh
import bpy
import numpy as np
from mathutils import Vector

SIDES = 12
STEP = 0.006
RIB_PERIOD = 0.024
RIB_HEIGHT = 0.12  # fraction of the radius


def centreline(curve_obj):
    cu = curve_obj.data
    bevel = cu.bevel_depth
    cu.bevel_depth = 0.0
    dg = bpy.context.evaluated_depsgraph_get()
    me = bpy.data.meshes.new_from_object(curve_obj.evaluated_get(dg))
    cu.bevel_depth = bevel
    pts = np.array([v.co[:] for v in me.vertices])
    bpy.data.meshes.remove(me)
    return pts, bevel


def resample(pts, step):
    d = np.r_[0, np.cumsum(np.linalg.norm(np.diff(pts, axis=0), axis=1))]
    n = max(2, int(d[-1] / step) + 1)
    s = np.linspace(0, d[-1], n)
    return np.array([np.interp(s, d, pts[:, k]) for k in range(3)]).T, s


def tube(name, curve_obj):
    pts, R = centreline(curve_obj)
    P, s = resample(pts, STEP)
    L = s[-1]
    T = np.gradient(P, axis=0)
    T /= np.linalg.norm(T, axis=1)[:, None]
    # parallel transport frame
    t0 = Vector(T[0])
    up = Vector((0, 0, 1)) if abs(t0.z) < 0.9 else Vector((1, 0, 0))
    n = t0.cross(up).normalized()
    frames = []
    for i in range(len(P)):
        t = Vector(T[i])
        if i:
            tp = Vector(T[i - 1])
            ax = tp.cross(t)
            if ax.length > 1e-8:
                ang = math.asin(min(1.0, ax.length))
                from mathutils import Matrix
                n = (Matrix.Rotation(ang, 3, ax.normalized()) @ n).normalized()
        b = t.cross(n).normalized()
        n = b.cross(t).normalized()
        frames.append((n, b))
    bm = bmesh.new()
    lay_s = bm.verts.layers.float.new("hose_s")
    lay_r = bm.verts.layers.float.new("rib")
    rings = []
    for i, (p, (nv, bv)) in enumerate(zip(P, frames)):
        phase = (s[i] % RIB_PERIOD) / RIB_PERIOD
        rib = max(0.0, math.cos(2 * math.pi * phase)) ** 6
        # no ribs right at the ends (they are buried in the canister and the emblem)
        edge = min(s[i], L - s[i])
        rib *= min(1.0, max(0.0, (edge - 0.02) / 0.02))
        r = R * (1 + RIB_HEIGHT * rib)
        ring = []
        for j in range(SIDES):
            a = 2 * math.pi * j / SIDES
            v = bm.verts.new(Vector(p) + (nv * math.cos(a) + bv * math.sin(a)) * r)
            v[lay_s] = s[i] / L
            v[lay_r] = rib
            ring.append(v)
        rings.append(ring)
    for a, b in zip(rings[:-1], rings[1:]):
        for j in range(SIDES):
            k = (j + 1) % SIDES
            bm.faces.new((a[j], a[k], b[k], b[j]))
    for ring, sv, flip in ((rings[0], 0.0, True), (rings[-1], 1.0, False)):
        c = bm.verts.new(sum((v.co for v in ring), Vector()) / SIDES)
        c[lay_s] = sv
        for j in range(SIDES):
            k = (j + 1) % SIDES
            f = (c, ring[k], ring[j]) if flip else (c, ring[j], ring[k])
            bm.faces.new(f)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    for poly in me.polygons:
        poly.use_smooth = True
    old = bpy.data.objects.get(name)
    if old:
        bpy.data.objects.remove(old, do_unlink=True)
    o = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(o)
    o.data.materials.append(bpy.data.materials["M_Hose"])
    print(name, "length", round(L, 3), "rings", len(P), "tris", sum(len(p.vertices) - 2 for p in me.polygons))
    return o


for side in ("L", "R"):
    c = bpy.data.objects[f"Hose_{side}"]
    tube(f"HoseMesh_{side}", c)
    c.hide_set(True)
    c.hide_render = True
