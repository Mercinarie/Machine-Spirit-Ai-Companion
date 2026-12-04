# Orthographic measuring renders: 1 px = 0.001 units, the frame covers 1.0 x 1.0 around
# (0, 0.5) in the view plane, with a 0.1 grid drawn on top, so positions can be read off.
# Workbench only; nothing is saved into the .blend.
import math
import os

import bpy

VIEWS = {
    # name: (camera location, rotation euler)
    "front": ((0, -5, 0.5), (math.pi / 2, 0, 0)),
    "side": ((5, 0, 0.5), (math.pi / 2, 0, math.pi / 2)),   # from +X: screen right is +Y (back)
    "top": ((0, 0, 5), (0, 0, 0)),
}


def ortho_render(objects, view, path, size=1000, scale=1.0, centre_z=0.5):
    scn = bpy.context.scene
    cam_data = bpy.data.cameras.new("_ortho")
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = scale
    cam = bpy.data.objects.new("_ortho", cam_data)
    scn.collection.objects.link(cam)
    loc, rot = VIEWS[view]
    cam.location = (loc[0], loc[1], centre_z if view != "top" else loc[2])
    cam.rotation_euler = rot
    old = (scn.camera, scn.render.engine, scn.render.resolution_x, scn.render.resolution_y,
           scn.render.resolution_percentage, scn.render.filepath, scn.render.film_transparent)
    hidden = {}
    for o in scn.objects:
        if o.type in {"MESH", "CURVE"}:
            hidden[o.name] = o.hide_render
            o.hide_render = o.name not in objects
    try:
        scn.camera = cam
        scn.render.engine = "BLENDER_WORKBENCH"
        scn.render.resolution_x = scn.render.resolution_y = size
        scn.render.resolution_percentage = 100
        scn.render.film_transparent = False
        scn.display.shading.light = "STUDIO"
        scn.display.shading.color_type = "TEXTURE"
        scn.render.filepath = path
        bpy.ops.render.render(write_still=True)
    finally:
        (scn.camera, scn.render.engine, scn.render.resolution_x, scn.render.resolution_y,
         scn.render.resolution_percentage, scn.render.filepath, scn.render.film_transparent) = old
        for n, h in hidden.items():
            bpy.data.objects[n].hide_render = h
        bpy.data.objects.remove(cam, do_unlink=True)
        bpy.data.cameras.remove(cam_data)
    return path


def draw_grid(path, step=50, major=100):
    """Draw grid lines on a saved render: thin every `step` px, strong every `major` px."""
    import numpy as np

    img = bpy.data.images.load(path, check_existing=False)
    w, h = img.size
    px = np.array(img.pixels[:], dtype=np.float32).reshape(h, w, 4)
    for k in range(0, w, step):
        c = (1.0, 1.0, 0.0) if k % major == 0 else (0.0, 0.8, 1.0)
        a = 0.9 if k % major == 0 else 0.5
        px[:, k, :3] = px[:, k, :3] * (1 - a) + np.array(c) * a
        px[k, :, :3] = px[k, :, :3] * (1 - a) + np.array(c) * a
    img.pixels[:] = px.ravel()
    img.filepath_raw = path
    img.file_format = "PNG"
    img.save()
    bpy.data.images.remove(img)
