# Session 1, step 6 (owner's look check): a more peaked hood with a pointier tip, like the
# picture's silhouette. Above PEAK_Z the hood is drawn in towards a tip axis (more the higher
# it is) and the top is lifted a little. The rim, face and cloak below PEAK_Z do not move.
import bpy
import numpy as np

# Owner, second look: keep the pointed tip seen from the front, but round the back and
# sides so it does not read as a tall cone. So the pinch is strong across (x), mild front
# to back (y), concentrated near the very top, with the tip axis a little forward.
PEAK_Z = 0.62
TIP = (0.0, -0.02)  # x, y of the tip axis
PINCH_X = 0.50      # how much the very top is drawn in, side to side
PINCH_Y = 0.18      # and front to back
POWER = 2.4         # higher keeps the pinch near the top
LIFT = 0.045        # how much the very top is raised


def peak(name, base="HY_prepeak"):
    me = bpy.data.objects[name].data
    src = bpy.data.objects.get(base)
    if src:  # start from the un-peaked mesh, so the script can be re-run
        me.vertices.foreach_set("co", np.array([v.co[:] for v in src.data.vertices]).ravel())
    co = np.empty(len(me.vertices) * 3)
    me.vertices.foreach_get("co", co)
    co = co.reshape(-1, 3)
    top = co[:, 2].max()
    t = np.clip((co[:, 2] - PEAK_Z) / (top - PEAK_Z), 0, 1)
    co[:, 0] = TIP[0] + (co[:, 0] - TIP[0]) * (1 - PINCH_X * t ** POWER)
    co[:, 1] = TIP[1] + (co[:, 1] - TIP[1]) * (1 - PINCH_Y * t ** POWER)
    co[:, 2] = co[:, 2] + LIFT * t ** 2.2
    me.vertices.foreach_set("co", co.ravel())
    me.update()
    print(name, "top now", round(float(co[:, 2].max()), 4))


if __name__ == "__main__" or True:
    peak("HY_work")
