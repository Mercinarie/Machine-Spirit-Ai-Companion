# Session 1, step 4: smooth the back and sides of the hood (the lump on the back and the
# deep fold on the left side) while the front rim with the gear trim stays as it is.
#
# Each hood vertex is seen from a centre inside the head. Its distance r from that centre is
# smoothed over the mesh (a scalar, so the hood does not shrink), and the vertex is moved
# along its direction to the smoothed distance. A weight map limits this to the hood shell
# behind the rim, fading in so there is no step.
import bpy
import numpy as np

CENTRE = np.array([0.0, 0.03, 0.56])
FRONT_Y = -0.14  # no change in front of this depth (the rim and face)
FULL_Y = 0.04    # full change behind this depth
BASE_Z = 0.36    # fade in over BASE_Z .. BASE_Z + 0.10 (the cloak join stays)
ITER = 300
STEP = 0.5
RELAX = 40

o = bpy.data.objects["HY_work"]
# Start again from the boolean result each run, so the script can be re-run.
src = bpy.data.objects.get("HY_union")
if src:
    o.data.vertices.foreach_set("co", np.array([v.co[:] for v in src.data.vertices]).ravel())
for m in [m for m in o.modifiers if m.name == "hood_smooth"]:
    o.modifiers.remove(m)
me = o.data
n = len(me.vertices)
co = np.empty(n * 3)
me.vertices.foreach_get("co", co)
co = co.reshape(-1, 3)
ed = np.empty(len(me.edges) * 2, dtype=np.int64)
me.edges.foreach_get("vertices", ed)
ed = ed.reshape(-1, 2)


def ramp(x, a, b):
    return np.clip((x - a) / (b - a), 0.0, 1.0)


w = ramp(co[:, 1], FRONT_Y, FULL_Y) * ramp(co[:, 2], BASE_Z, BASE_Z + 0.10)
# The hood sides too: far out in |x|, above the shoulders, behind the rim.
side = ramp(np.abs(co[:, 0]), 0.24, 0.33) * ramp(co[:, 2], BASE_Z + 0.06, BASE_Z + 0.16) * ramp(co[:, 1], -0.30, -0.20)
w = np.maximum(w, side)
w = w * w * (3 - 2 * w)

d = co - CENTRE
r = np.linalg.norm(d, axis=1)
u = d / r[:, None]
deg = np.bincount(ed.ravel(), minlength=n).astype(float)
rs = r.copy()
for _ in range(ITER):
    s = np.zeros(n)
    np.add.at(s, ed[:, 0], rs[ed[:, 1]])
    np.add.at(s, ed[:, 1], rs[ed[:, 0]])
    avg = s / np.maximum(deg, 1)
    rs = rs + STEP * w * (avg - rs)

new = CENTRE + u * rs[:, None]

# Relax: even out the crumpled spacing left by the radial move, then put every vertex back
# on the smoothed radius, so the surface is smooth and does not shrink.
for _ in range(RELAX):
    s = np.zeros((n, 3))
    np.add.at(s, ed[:, 0], new[ed[:, 1]])
    np.add.at(s, ed[:, 1], new[ed[:, 0]])
    avg = s / np.maximum(deg, 1)[:, None]
    new = new + 0.5 * w[:, None] * (avg - new)
    dd = new - CENTRE
    new = CENTRE + dd / np.linalg.norm(dd, axis=1)[:, None] * rs[:, None]
me.vertices.foreach_set("co", new.ravel())
me.update()
moved = np.linalg.norm(new - co, axis=1)
print("weighted verts", int((w > 0.001).sum()), "max move", round(float(moved.max()), 4), "mean move (weighted)", round(float(moved[w > 0.5].mean()), 4))
