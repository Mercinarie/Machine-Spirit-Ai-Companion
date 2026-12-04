# Look-check renders: front, three-quarter, side and back, then a sheet with the reference
# picture on the left. EEVEE, a temporary camera and lights; the scene's own settings are
# put back afterwards. Writes PNGs under assets/blender/renders/.
import math
import os

import bpy
import numpy as np
from mathutils import Vector

import ms_common as C

REF_BIG = os.path.join(C.SOURCE, "input", "upscaled_x16.png")
VIEWS = {  # azimuth in degrees from the front (-Y), counter-clockwise seen from above
    "front": 0,
    "three_quarter": 35,
    "side": 90,
    "back": 180,
}


def _clay():
    m = bpy.data.materials.get("_clay") or bpy.data.materials.new("_clay")
    m.use_nodes = True
    b = next(n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    b.inputs["Base Color"].default_value = (0.62, 0.62, 0.62, 1)
    b.inputs["Roughness"].default_value = 0.6
    return m


def render_views(objects, tag, size=800, clay=False, centre=(0, 0, 0.5), dist=2.5, lens=50):
    scn = bpy.context.scene
    made = []
    cam_data = bpy.data.cameras.new("_lookcam")
    cam_data.lens = lens
    cam = bpy.data.objects.new("_lookcam", cam_data)
    scn.collection.objects.link(cam)
    made.append(cam)
    for name, energy, loc in (("_key", 250, (-2.0, -3.0, 3.0)), ("_fill", 80, (3.0, -1.5, 1.5)), ("_rim", 200, (1.0, 3.0, 2.5))):
        ld = bpy.data.lights.new(name, "AREA")
        ld.energy = energy
        ld.size = 2.0
        lo = bpy.data.objects.new(name, ld)
        lo.location = loc
        lo.rotation_euler = (Vector(centre) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()
        scn.collection.objects.link(lo)
        made.append(lo)
    r = scn.render
    old = dict(camera=scn.camera, engine=r.engine, rx=r.resolution_x, ry=r.resolution_y, pct=r.resolution_percentage,
               fp=r.filepath, ft=r.film_transparent, world=scn.world)
    hidden = {o.name: o.hide_render for o in scn.objects if o.type in {"MESH", "CURVE"}}
    clay_mat = _clay() if clay else None
    swapped = []
    try:
        for o in scn.objects:
            if o.type in {"MESH", "CURVE"}:
                o.hide_render = o.name not in objects
        if clay:
            for n in objects:
                o = bpy.data.objects[n]
                for slot in o.material_slots:
                    swapped.append((slot, slot.material))
                    slot.material = clay_mat
        w = bpy.data.worlds.get("_lookworld") or bpy.data.worlds.new("_lookworld")
        w.use_nodes = True
        bg = next(n for n in w.node_tree.nodes if n.type == "BACKGROUND")
        bg.inputs[0].default_value = (0.32, 0.32, 0.34, 1)
        bg.inputs[1].default_value = 0.35
        scn.world = w
        scn.camera = cam
        try:
            r.engine = "BLENDER_EEVEE"
        except TypeError as e:
            print("engine:", e)
        r.resolution_x = r.resolution_y = size
        r.resolution_percentage = 100
        r.film_transparent = False
        os.makedirs(C.RENDER_DIR, exist_ok=True)
        paths = []
        for view, az in VIEWS.items():
            a = math.radians(az)
            d = Vector((math.sin(a), -math.cos(a), 0.12)).normalized() * dist
            cam.location = Vector(centre) + d
            cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
            r.filepath = os.path.join(C.RENDER_DIR, f"{tag}_{view}.png")
            bpy.ops.render.render(write_still=True)
            paths.append(r.filepath)
    finally:
        for slot, m in swapped:
            slot.material = m
        for n, h in hidden.items():
            if n in bpy.data.objects:
                bpy.data.objects[n].hide_render = h
        scn.camera, r.engine = old["camera"], old["engine"]
        r.resolution_x, r.resolution_y, r.resolution_percentage = old["rx"], old["ry"], old["pct"]
        r.filepath, r.film_transparent, scn.world = old["fp"], old["ft"], old["world"]
        for o in made:
            data = o.data
            bpy.data.objects.remove(o, do_unlink=True)
            if isinstance(data, bpy.types.Camera):
                bpy.data.cameras.remove(data)
            else:
                bpy.data.lights.remove(data)
    return paths


def _load(path):
    img = bpy.data.images.load(path, check_existing=False)
    w, h = img.size
    px = np.array(img.pixels[:], dtype=np.float32).reshape(h, w, 4)
    bpy.data.images.remove(img)
    return px


def _fit(px, size):
    """Nearest-neighbour resize to size x size, letterboxed on grey."""
    h, w = px.shape[:2]
    k = size / max(h, w)
    nh, nw = int(h * k), int(w * k)
    ys = (np.arange(nh) / k).astype(int).clip(0, h - 1)
    xs = (np.arange(nw) / k).astype(int).clip(0, w - 1)
    out = np.zeros((size, size, 4), dtype=np.float32)
    out[..., :3] = 0.32
    out[..., 3] = 1
    small = px[ys][:, xs]
    if small.shape[2] == 4:  # alpha over grey
        a = small[..., 3:4]
        small = np.concatenate([small[..., :3] * a + 0.32 * (1 - a), np.ones_like(a)], axis=2)
    oy, ox = (size - nh) // 2, (size - nw) // 2
    out[oy:oy + nh, ox:ox + nw] = small
    return out


def sheet(paths, tag, size=600):
    tiles = [_fit(_load(REF_BIG), size)] + [_fit(_load(p), size) for p in paths]
    row = np.concatenate(tiles, axis=1)
    h, w = row.shape[:2]
    img = bpy.data.images.new("_sheet", w, h, alpha=True)
    img.pixels[:] = row.ravel()
    out = os.path.join(C.RENDER_DIR, f"{tag}_sheet.png")
    img.filepath_raw = out
    img.file_format = "PNG"
    img.save()
    bpy.data.images.remove(img)
    print("sheet", out)
    return out
