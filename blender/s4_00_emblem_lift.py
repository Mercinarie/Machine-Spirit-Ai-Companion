# Session 4, step 0: lift the cog-and-skull emblem so all of it is above height 0.10.
#
# Measured on the normalised model (ortho render, 0.0004 per px): the cog's lowest tooth
# was at z 0.072, the skull ring's bottom at 0.112, the cog's top at 0.246, the bottom of
# the rebreather plate at 0.276. The caption slate covers up to 0.05 (the task wants the
# whole emblem above 0.10). So the front of the chest is remapped in height, piecewise
# linear: [0, LOW] -> [0, LOW_TO] (the robe under the emblem, behind the slate, stretches)
# and [LOW, TOP] -> [LOW_TO, TOP] (the emblem and collar move up and squash a little),
# nothing above TOP. It fades out towards the back so the cloak does not shear.
# Runs on Body in its rest pose; the rig is rebuilt afterwards (s3_01) because the hose
# bones are placed from the hose geometry.
import bpy
import numpy as np

LOW, LOW_TO, TOP = 0.072, 0.106, 0.262
FRONT_Y = (-0.10, 0.0)  # full lift in front of -0.10, none behind 0.0

body = bpy.data.objects["Body"]
me = body.data
co = np.empty(len(me.vertices) * 3)
me.vertices.foreach_get("co", co)
co = co.reshape(-1, 3)
z = co[:, 2].copy()
z_new = np.where(z < LOW, z * (LOW_TO / LOW), np.where(z < TOP, TOP - (TOP - z) * (TOP - LOW_TO) / (TOP - LOW), z))
t = np.clip((co[:, 1] - FRONT_Y[0]) / (FRONT_Y[1] - FRONT_Y[0]), 0, 1)
w = 1 - t * t * (3 - 2 * t)
co[:, 2] = z + (z_new - z) * w
me.vertices.foreach_set("co", co.ravel())
me.update()
print("lifted; max move", round(float(np.abs((z_new - z) * w).max()), 4))
