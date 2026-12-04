# Session 4, step 2: export assets/model/machine-spirit.glb (plan 2.6, left column).
# Exports the Armature with Body, Eye and Vents only; Y up (so the face is +Z); one JPEG
# texture; each action as its own animation, keeping only the bones a clip actually moves
# (so idle and the head clips do not fight in the body's mixer).
import os

import bpy

import ms_common as C

KEEP = ["Armature", "Body", "Eye", "Vents"]

for o in bpy.context.scene.objects:
    o.select_set(False)
for n in KEEP:
    o = bpy.data.objects[n]
    o.hide_set(False)
    o.hide_viewport = False
    o.select_set(True)
bpy.context.view_layer.objects.active = bpy.data.objects["Armature"]
arm = bpy.data.objects["Armature"]
for pb in arm.pose.bones:
    pb.location = (0, 0, 0)
    pb.rotation_euler = (0, 0, 0)
    pb.scale = (1, 1, 1)
arm.animation_data.action = None

os.makedirs(os.path.dirname(C.MODEL_OUT), exist_ok=True)
bpy.ops.export_scene.gltf(
    filepath=C.MODEL_OUT,
    export_format="GLB",
    use_selection=True,
    export_yup=True,
    export_apply=False,
    export_texcoords=True,
    export_normals=True,
    export_tangents=False,
    export_materials="EXPORT",
    export_image_format="JPEG",
    export_jpeg_quality=90,
    export_image_quality=90,
    export_vertex_color="NONE",
    export_attributes=False,
    export_extras=False,
    export_skins=True,
    export_def_bones=False,
    export_animations=True,
    export_animation_mode="ACTIONS",
    export_merge_animation="ACTION",
    export_force_sampling=True,
    export_optimize_animation_size=True,
    export_optimize_animation_keep_anim_armature=False,
    export_anim_slide_to_zero=True,
    export_reset_pose_bones=True,
    export_frame_range=False,
)
print("exported", C.MODEL_OUT, os.path.getsize(C.MODEL_OUT), "bytes")
