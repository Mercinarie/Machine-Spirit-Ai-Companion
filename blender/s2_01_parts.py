# Session 2, step 1: the glowing parts as clean separate meshes.
#
# Eye: a new lens dome over the Hunyuan lens (measured by ray casts: dome top y -0.311 at
# x 0.125, z 0.54, rim radius about 0.056, rising about 0.022), a touch proud of it, with a
# short skirt back into the ring so no gap shows when the head turns.
# Vents: two thin cards on the floor of the rebreather grille slots (slot x -0.032..-0.017
# and 0.018..0.037, z 0.315..0.395, floor y about -0.262), glowing through the slots.
import math

import bmesh
import bpy
from mathutils import Matrix, Vector

EYE_C = Vector((0.125, 0.0, 0.540))
EYE_A = 0.057      # rim radius
EYE_H = 0.024      # dome rise
EYE_FRONT = -0.316  # y of the dome top
SEG, RINGS = 32, 8

SLOTS = [(-0.0245, 0.0165), (0.0275, 0.0175)]  # (centre x, width)
SLOT_Z = (0.316, 0.394)
SLOT_FLOOR = lambda z: -0.258 - (z - 0.32) * 0.13  # floor y, tilts back towards the top
CARD_GAP = 0.003


def material(name, base, emit, strength):
    m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
    m.use_nodes = True
    b = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    b.inputs["Base Color"].default_value = (*base, 1)
    b.inputs["Emission Color"].default_value = (*emit, 1)
    b.inputs["Emission Strength"].default_value = strength
    b.inputs["Roughness"].default_value = 0.15
    return m


def replace_object(name, me):
    old = bpy.data.objects.get(name)
    if old:
        bpy.data.objects.remove(old, do_unlink=True)
    me.name = name
    o = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(o)
    return o


def make_eye():
    R = (EYE_A ** 2 + EYE_H ** 2) / (2 * EYE_H)
    tmax = math.asin(EYE_A / R)
    centre = Vector((EYE_C.x, EYE_FRONT + R, EYE_C.z))
    bm = bmesh.new()
    pole = bm.verts.new(centre + Vector((0, -R, 0)))
    rings = []
    for i in range(1, RINGS + 1):
        t = tmax * i / RINGS
        ring = []
        for j in range(SEG):
            p = 2 * math.pi * j / SEG
            d = Vector((math.sin(t) * math.cos(p), -math.cos(t), math.sin(t) * math.sin(p)))
            ring.append(bm.verts.new(centre + d * R))
        rings.append(ring)
    # skirt: straight back 0.012 from the rim
    rim = rings[-1]
    skirt = [bm.verts.new(v.co + Vector((0, 0.012, 0))) for v in rim]
    rings.append(skirt)
    for j in range(SEG):
        bm.faces.new((pole, rings[0][(j + 1) % SEG], rings[0][j]))
    for a, b in zip(rings[:-1], rings[1:]):
        for j in range(SEG):
            k = (j + 1) % SEG
            bm.faces.new((a[j], a[k], b[k], b[j]))
    bm.faces.new(list(reversed(skirt)))  # back cap, so the mesh is closed
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    me = bpy.data.meshes.new("Eye")
    bm.to_mesh(me)
    bm.free()
    for p in me.polygons:
        p.use_smooth = True
    o = replace_object("Eye", me)
    o.data.materials.append(material("M_EyeGlow", (0.25, 0.85, 1.0), (0.2, 0.9, 1.0), 3.0))
    return o


def make_vents():
    bm = bmesh.new()
    z0, z1 = SLOT_Z
    for cx, w in SLOTS:
        x0, x1 = cx - w / 2, cx + w / 2
        quads = []
        for z in (z0, z1):
            yf = SLOT_FLOOR(z) - CARD_GAP
            quads.append([(x0, yf, z), (x1, yf, z), (x1, yf + 0.004, z), (x0, yf + 0.004, z)])
        r = bmesh.ops.create_cube(bm, size=1.0)
        vs = r["verts"]
        # place the 8 cube corners on the card corners
        for v in vs:
            zi = 0 if v.co.z < 0 else 1
            xi = 0 if v.co.x < 0 else 1
            yi = 0 if v.co.y < 0 else 1
            q = quads[zi]
            corner = {(0, 0): q[0], (1, 0): q[1], (1, 1): q[2], (0, 1): q[3]}[(xi, yi)]
            v.co = Vector(corner)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    me = bpy.data.meshes.new("Vents")
    bm.to_mesh(me)
    bm.free()
    o = replace_object("Vents", me)
    o.data.materials.append(material("M_VentGlow", (0.2, 0.7, 0.85), (0.15, 0.75, 0.9), 1.2))
    return o


eye = make_eye()
vents = make_vents()
print("Eye", len(eye.data.polygons), "faces; Vents", len(vents.data.polygons), "faces")
