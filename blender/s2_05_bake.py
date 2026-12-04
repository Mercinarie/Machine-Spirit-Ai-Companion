# Session 2, step 5: one 2048 base-colour texture for Body.
#
# Four Cycles bakes onto Body's UVs, then a repaint in numpy:
#   _bk_hy    the Hunyuan colours, selected-to-active from HY_work (same shape, old UVs)
#   _bk_pos   object-space position of every texel (+0.5, so it stays positive)
#   _bk_mask  R: hose (vertex groups hose_L + hose_R), G: rib
#   _bk_ao    ambient occlusion of Body alone
# Repaint: the back and the hood sides behind the face become plain hood red, with a bone
# trim band with gear teeth round the back of the cloak; where the old hoses were cut out
# becomes red too; the hoses are dark charcoal with lighter ribs. AO shades the repainted
# parts so they are not flat. The Hunyuan front (face, mask, eye ring, emblem, robe trim,
# hood rim) is kept as painted.
import math
import os

import bpy
import numpy as np

import ms_common as C

SIZE = 2048
TEX_DIR = os.path.join(C.BLEND_DIR, "textures")
OUT = os.path.join(TEX_DIR, "T_Body_base.png")
OLD_PATH = [(0.150, -0.306, 0.329), (0.178, -0.331, 0.279), (0.206, -0.327, 0.247), (0.238, -0.315, 0.215),
            (0.269, -0.285, 0.207), (0.298, -0.250, 0.211), (0.301, -0.208, 0.218), (0.309, -0.172, 0.236),
            (0.311, -0.157, 0.277), (0.327, -0.102, 0.302)]

scn = bpy.context.scene
body = bpy.data.objects["Body"]
src = bpy.data.objects["HY_work"]


def image(name, float_buffer, colorspace):
    old = bpy.data.images.get(name)
    if old:
        bpy.data.images.remove(old)
    img = bpy.data.images.new(name, SIZE, SIZE, alpha=True, float_buffer=float_buffer)
    img.colorspace_settings.name = colorspace
    return img


def bake_material(name, build):
    """A material whose surface is an emission built by build(nt), with an image node to bake into."""
    m = bpy.data.materials.get(name) or bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    em = nt.nodes.new("ShaderNodeEmission")
    nt.links.new(em.outputs[0], out.inputs["Surface"])
    build(nt, em)
    tex = nt.nodes.new("ShaderNodeTexImage")
    tex.name = "bake_target"
    nt.nodes.active = tex
    return m, tex


def set_material(obj, mat):
    obj.data.materials.clear()
    obj.data.materials.append(mat)


def bake(kind, target, selected_to_active=False, samples=1):
    scn.cycles.samples = samples
    bk = scn.render.bake
    bk.use_selected_to_active = selected_to_active
    bk.cage_extrusion = 0.012
    bk.max_ray_distance = 0.05
    bk.margin = 8
    bk.use_clear = True
    bpy.ops.object.select_all(action="DESELECT")
    if selected_to_active:
        src.select_set(True)
    body.select_set(True)
    bpy.context.view_layer.objects.active = body
    bpy.ops.object.bake(type=kind)
    print("baked", kind, target.name)


def pixels(img):
    return np.array(img.pixels[:], dtype=np.float32).reshape(SIZE, SIZE, 4)


# --- set up -------------------------------------------------------------------------
old_engine = scn.render.engine
try:
    scn.render.engine = "CYCLES"
except TypeError as e:
    print(e)
for o in scn.objects:
    o.hide_render = o.name not in {"Body", "HY_work"}
for o in (body, src):
    o.hide_set(False)
    o.hide_render = False

hy_img = next(n for m in src.data.materials if m for n in m.node_tree.nodes if n.type == "TEX_IMAGE").image
src_mats = list(src.data.materials)

# source: Hunyuan colours as emission
m_src = bpy.data.materials.get("_bk_src") or bpy.data.materials.new("_bk_src")
m_src.use_nodes = True
nt = m_src.node_tree
nt.nodes.clear()
o_ = nt.nodes.new("ShaderNodeOutputMaterial")
e_ = nt.nodes.new("ShaderNodeEmission")
t_ = nt.nodes.new("ShaderNodeTexImage")
t_.image = hy_img
nt.links.new(t_.outputs["Color"], e_.inputs["Color"])
nt.links.new(e_.outputs[0], o_.inputs["Surface"])
set_material(src, m_src)

img_hy = image("_bk_hy", False, "sRGB")
img_pos = image("_bk_pos", True, "Non-Color")
img_mask = image("_bk_mask", True, "Non-Color")
img_ao = image("_bk_ao", False, "Non-Color")

# 1. Hunyuan colours (selected to active). Body's material only needs the target image.
m, tex = bake_material("_bk_hy_t", lambda nt, em: None)
tex.image = img_hy
set_material(body, m)
bake("EMIT", img_hy, selected_to_active=True)


# 2. position
def build_pos(nt, em):
    g = nt.nodes.new("ShaderNodeNewGeometry")
    add = nt.nodes.new("ShaderNodeVectorMath")
    add.operation = "ADD"
    add.inputs[1].default_value = (0.5, 0.5, 0.5)
    nt.links.new(g.outputs["Position"], add.inputs[0])
    nt.links.new(add.outputs[0], em.inputs["Color"])


m, tex = bake_material("_bk_pos_t", build_pos)
tex.image = img_pos
set_material(body, m)
bake("EMIT", img_pos)


# 3. hose mask and ribs
def build_mask(nt, em):
    al = nt.nodes.new("ShaderNodeAttribute")
    al.attribute_name = "hose_L"
    ar = nt.nodes.new("ShaderNodeAttribute")
    ar.attribute_name = "hose_R"
    rib = nt.nodes.new("ShaderNodeAttribute")
    rib.attribute_name = "rib"
    add = nt.nodes.new("ShaderNodeMath")
    nt.links.new(al.outputs["Fac"], add.inputs[0])
    nt.links.new(ar.outputs["Fac"], add.inputs[1])
    cc = nt.nodes.new("ShaderNodeCombineColor")
    nt.links.new(add.outputs[0], cc.inputs[0])
    nt.links.new(rib.outputs["Fac"], cc.inputs[1])
    nt.links.new(cc.outputs[0], em.inputs["Color"])


m, tex = bake_material("_bk_mask_t", build_mask)
tex.image = img_mask
set_material(body, m)
bake("EMIT", img_mask)

# 4. ambient occlusion of the body alone
src.hide_render = True
m, tex = bake_material("_bk_ao_t", lambda nt, em: None)
tex.image = img_ao
set_material(body, m)
bake("AO", img_ao, samples=64)
src.hide_render = False

# put the source back
src.data.materials.clear()
for mm in src_mats:
    src.data.materials.append(mm)
scn.render.engine = old_engine

# --- repaint ------------------------------------------------------------------------
hy = pixels(img_hy)
pos = pixels(img_pos)[..., :3] - 0.5
msk = pixels(img_mask)
ao = pixels(img_ao)[..., 0]
x, y, z = pos[..., 0], pos[..., 1], pos[..., 2]


def ramp(v, a, b):
    return np.clip((v - a) / (b - a), 0, 1)


def smooth(t):
    return t * t * (3 - 2 * t)


hose = msk[..., 0] > 0.5
rib = np.clip(msk[..., 1], 0, 1)

# colours sampled from the Hunyuan front, so the repaint matches it
rgb = hy[..., :3]
front_hood = (y < -0.2) & (z > 0.72) & ~hose
reddish = front_hood & (rgb[..., 0] > 0.35) & (rgb[..., 1] < 0.12) & (rgb[..., 2] < 0.12)
RED = np.median(rgb[reddish], axis=0)
cream = (y < -0.15) & ~hose & (rgb[..., 0] > 0.75) & (rgb[..., 1] > 0.62) & (rgb[..., 2] > 0.45)
BONE = np.median(rgb[cream], axis=0)
DARK_RED = RED * 0.55
HOSE_DARK = np.array([0.13, 0.13, 0.15])
HOSE_LIGHT = np.array([0.30, 0.30, 0.33])
print("red", RED.round(3), "bone", BONE.round(3), "samples", int(reddish.sum()), int(cream.sum()))

m_back = smooth(ramp(y, -0.07, 0.0))
m_side = smooth(ramp(np.abs(x), 0.25, 0.29)) * smooth(ramp(z, 0.20, 0.24)) * (1 - smooth(ramp(z, 0.50, 0.56))) * smooth(ramp(y, -0.24, -0.19))
# where the old hoses were cut out of the robe (both sides), below the canisters
P = np.array(OLD_PATH)
seg_d = np.full(x.shape, 9.0)
for sgn in (1, -1):
    Q = P * np.array([sgn, 1, 1])
    for a, b in zip(Q[:-1], Q[1:]):
        ab = b - a
        t = np.clip(((pos - a) @ ab) / (ab @ ab), 0, 1)
        d = np.linalg.norm(pos - (a + t[..., None] * ab), axis=-1)
        seg_d = np.minimum(seg_d, d)
m_cut = (1 - smooth(ramp(seg_d, 0.058, 0.072))) * (1 - smooth(ramp(z, 0.29, 0.31)))
# the outer side shell of the hood above the shoulders (Hunyuan painted dark blotches there)
m_shell = smooth(ramp(np.abs(x), 0.24, 0.28)) * smooth(ramp(y, -0.22, -0.17)) * smooth(ramp(z, 0.40, 0.46))
m_red = np.maximum.reduce([m_back, m_side, m_cut, m_shell]) * (~hose)

shade = (0.58 + 0.42 * ao)[..., None]
red_paint = RED * shade
# bone trim band with gear teeth round the back of the cloak
theta = np.arctan2(x, np.maximum(y, 1e-4) + 0.25)
teeth = (np.sin(theta * 30) > 0).astype(np.float32)
top = 0.098 + 0.014 * teeth
band = (z > 0.062) & (z < top) & (y > -0.06)
line = (z >= top) & (z < top + 0.006) & (y > -0.06)
red_paint = np.where(band[..., None], BONE * shade, red_paint)
red_paint = np.where(line[..., None], DARK_RED * shade, red_paint)

out = rgb * (1 - m_red[..., None]) + red_paint * m_red[..., None]

# Owner, after session 2: no dark smudges or streaks on the hood. On the hood's outer shell
# behind the front rim (the rim, its gear trim and the face stay as painted), any texel
# darker than the hood red becomes hood red with AO cloth shading. Bright red and cream
# are kept, so the rim stripe survives.
lum = lambda c: c[..., 0] * 0.3 + c[..., 1] * 0.59 + c[..., 2] * 0.11
face_box = (np.abs(x) < 0.27) & (z < 0.74) & (y < -0.12)
shell = smooth(ramp(z, 0.38, 0.43)) * smooth(ramp(y, -0.27, -0.24)) * (~face_box) * (~hose)
lum_red = float(RED[0] * 0.3 + RED[1] * 0.59 + RED[2] * 0.11)
dark = smooth(ramp(lum_red * 1.05 - lum(out), 0.0, lum_red * 0.25))
m_clean = shell * dark
out = out * (1 - m_clean[..., None]) + (RED * shade) * m_clean[..., None]
print("smudge texels cleaned", int((m_clean > 0.5).sum()))
hose_col = (HOSE_DARK * (1 - rib[..., None]) + HOSE_LIGHT * rib[..., None]) * (0.45 + 0.55 * ao[..., None])
out = np.where(hose[..., None], hose_col, out)

final = np.concatenate([np.clip(out, 0, 1), np.ones(out.shape[:2] + (1,), np.float32)], axis=-1)
os.makedirs(TEX_DIR, exist_ok=True)
img = bpy.data.images.get("T_Body_base") or bpy.data.images.new("T_Body_base", SIZE, SIZE, alpha=False)
if tuple(img.size) != (SIZE, SIZE):
    img.scale(SIZE, SIZE)
img.colorspace_settings.name = "sRGB"
img.pixels[:] = final.ravel()
img.filepath_raw = OUT
img.file_format = "PNG"
img.save()
print("wrote", OUT)

# --- the real material ----------------------------------------------------------------
mb = bpy.data.materials.get("M_Body") or bpy.data.materials.new("M_Body")
mb.use_nodes = True
nt = mb.node_tree
nt.nodes.clear()
o_ = nt.nodes.new("ShaderNodeOutputMaterial")
b_ = nt.nodes.new("ShaderNodeBsdfPrincipled")
t_ = nt.nodes.new("ShaderNodeTexImage")
t_.image = img
b_.inputs["Roughness"].default_value = 0.62
nt.links.new(t_.outputs["Color"], b_.inputs["Base Color"])
nt.links.new(b_.outputs[0], o_.inputs["Surface"])
set_material(body, mb)
for o in scn.objects:
    o.hide_render = False
for n in ("HY_src", "TR_ref", "TR_cloak", "HY_union", "HY_prepeak", "HY_work", "Body_low", "HoseMesh_L", "HoseMesh_R",
          "Hose_L", "Hose_R", "_cut_L", "_cut_R"):
    ob = bpy.data.objects.get(n)
    if ob:
        ob.hide_set(True)
        ob.hide_render = True
