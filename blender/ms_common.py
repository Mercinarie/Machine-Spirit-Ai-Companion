# Shared paths and helpers for the Lane F scripts. Run inside Blender 5.3
# through the Blender MCP (execute_blender_code). Reads and writes local files only;
# nothing here touches the network.
import os
import re

import bpy

# The repo root: MS_REPO if set, else the folder above this one.
try:
    _HERE = os.path.dirname(os.path.abspath(__file__))
except NameError:  # run with exec() and no __file__: blender/ is on sys.path
    _HERE = next(p for p in __import__("sys").path if os.path.isfile(os.path.join(p, "ms_common.py")))
MAIN = os.environ.get("MS_REPO") or os.path.dirname(_HERE)
# The image-to-3D outputs the clean-up starts from (git-ignored; see blender/NOTES.md).
SOURCE = os.path.join(MAIN, "assets", "image-to-3d")
HUNYUAN = os.path.join(SOURCE, "out", "hunyuan", "hunyuan_textured.glb")
HUNYUAN_RAW = os.path.join(SOURCE, "out", "hunyuan", "hunyuan_shape_raw.glb")
TRELLIS = os.path.join(SOURCE, "out", "trellis", "trellis_textured.glb")
REFERENCE = os.path.join(MAIN, "reference", "machine-spirit-chibi.png")
BLEND_DIR = os.path.join(MAIN, "assets", "blender")
RENDER_DIR = os.path.join(BLEND_DIR, "renders")
MODEL_OUT = os.path.join(MAIN, "assets", "model", "machine-spirit.glb")


def save_numbered(label):
    """Save the file as assets/blender/ms_NN_<label>.blend, NN one above the highest there."""
    os.makedirs(BLEND_DIR, exist_ok=True)
    nums = [int(m.group(1)) for f in os.listdir(BLEND_DIR) if (m := re.match(r"ms_(\d+)_", f))]
    n = max(nums, default=0) + 1
    path = os.path.join(BLEND_DIR, f"ms_{n:02d}_{label}.blend")
    bpy.ops.wm.save_as_mainfile(filepath=path, compress=True)
    print("saved", path)
    return path


def import_glb(path, name):
    """Import a .glb and return its mesh objects joined into one object called `name`."""
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=path)
    new = [o for o in bpy.data.objects if o not in before]
    meshes = [o for o in new if o.type == "MESH"]
    for o in new:
        if o.type != "MESH":
            continue
        # Bake the parent transforms in, so the mesh stands alone.
        mw = o.matrix_world.copy()
        o.parent = None
        o.matrix_world = mw
    for o in new:
        if o.type != "MESH":
            bpy.data.objects.remove(o, do_unlink=True)
    bpy.ops.object.select_all(action="DESELECT")
    for o in meshes:
        o.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    if len(meshes) > 1:
        bpy.ops.object.join()
    obj = bpy.context.view_layer.objects.active
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    obj.name = name
    obj.data.name = name
    return obj
