# Session 1, step 2: both meshes 1.0 tall, base centre at the origin, facing -Y (glTF +Z).
import bpy
from mathutils import Matrix, Vector


def bounds(o):
    pts = [o.matrix_world @ v.co for v in o.data.vertices]
    lo = Vector([min(p[i] for p in pts) for i in range(3)])
    hi = Vector([max(p[i] for p in pts) for i in range(3)])
    return lo, hi


def normalise(o):
    lo, hi = bounds(o)
    k = 1.0 / (hi.z - lo.z)
    centre = Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, lo.z))
    o.data.transform(Matrix.Diagonal((k, k, k, 1)) @ Matrix.Translation(-centre))
    o.matrix_world = Matrix.Identity(4)
    o.data.update()
    lo, hi = bounds(o)
    print(o.name, "lo", tuple(round(v, 4) for v in lo), "hi", tuple(round(v, 4) for v in hi))


for name in ("HY_src", "TR_ref"):
    normalise(bpy.data.objects[name])
