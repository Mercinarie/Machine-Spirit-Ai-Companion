# Lane F: Blender session notes

Scripts in this folder run inside Blender 5.3 through the Blender MCP
(`execute_blender_code`), with this folder on `sys.path`:

```python
import sys; p = r"<repo>\blender"; sys.path.insert(0, p)
exec(compile(open(p + r"\s1_01_import.py").read(), "s1_01_import.py", "exec"))
```

`.blend` saves go to `assets/blender/ms_NN_<label>.blend` (git-ignored), renders to
`assets/blender/renders/`. Nothing in these scripts uses the network.

Inputs (not in this repo): the scripts start from two image-to-3D meshes of
`reference/machine-spirit-chibi.png` under `assets/image-to-3d/out/`: Hunyuan3D-2
(`hunyuan/hunyuan_textured.glb`, the base) and TRELLIS (`trellis/trellis_textured.glb`, used
for the back of the cloak). The finished export is committed as
`app/public/model/machine-spirit.glb`, so you only need these to redo the clean-up.

Status check at the start (2026-12-04): Blender 5.3.0, add-on protocol 17 up to date;
Poly Haven, Sketchfab, Poly Pizza off; Tripo, Hunyuan3D, Hyper3D, Meshy off; World Labs,
image and video off; telemetry off. Only `get_addon_status`, `get_scene_info`,
`execute_blender_code` and `look` were used.

## Session 1: shape (2026-12-04)

- `s1_01_import.py`: clean scene; Hunyuan textured mesh as `HY_src`, TRELLIS as `TR_ref`.
- `s1_02_normalise.py`: both 1.0 tall, base centre at the origin. Both already face -Y.
- `s1_03_volume.py`: the Hunyuan body under the hood was a slab 0.30 deep. The TRELLIS
  cloak below z 0.36 and behind y -0.06 is cut out, capped, and joined on with an exact
  boolean union (`HY_work`). The Hunyuan front (robe trim, emblem) is untouched.
- `s1_04_hood.py`: the lump on the back of the hood and the fold on its left side are gone.
  The hood's distance from a centre in the head is smoothed as a scalar over the mesh
  (so it does not shrink), then relaxed; weights keep the front rim and gear trim as they were.
- `s1_05_hoses.py`: old hoses (radius 0.041-0.045, measured) cut out with a fatter tube along
  their re-centred centreline. New hoses are bevelled curves `Hose_L`, `Hose_R` (radius 0.038)
  from the canisters, flaring out, then in to the cog-and-skull emblem.
- `ms_ortho.py` (measuring renders with a grid), `ms_render.py` (look-check views and sheet).
- Saves: `ms_01_import`, `ms_02_cloak_hood`, `ms_03_shape`.
- Renders: `renders/s1_shape_clay_sheet.png` (reference, front, three-quarter, side, back).

- Owner's look check: hoses wider and lower, hood more peaked. `s1_05_hoses.py` now arcs
  the hoses out past the cheeks, down to z 0.10 (the shoulder line) and in to the emblem,
  kept thick (radius 0.038), lying closer to the robe. `s1_06_peak.py` draws the hood above
  z 0.62 in towards a tip axis and lifts the top by 0.06 (height 1.05 until the export
  normalises it). Save `ms_04_shape_peak_hoses`, render `renders/s1b_shape_clay_sheet.png`.
- `s2_01_parts.py` (made early, hidden for now): `Eye` lens dome and `Vents` slot cards.

Known for session 2: the back texture is still TRELLIS/Hunyuan scribble (repaint planned);
the hem where the hood meets the cloak at the back is a little crumpled; a few fragments
of the old hose joins remain under the hood sides (the remesh cleans these up).

## Session 1, owner's second look (2026-12-04)

- Hoses: out past the cheeks, then down against the sides of the robe (centre about one
  radius in front of the cloth, from ray casts on the body), in front of the hood's lower
  rim, and in to the emblem low (lowest centre z 0.095). `s1_05_hoses.py` NEW_PATH.
- Hood: tip kept from the front, back and sides rounded. `s1_06_peak.py` now pinches
  strongly side to side (0.50) and mildly front to back (0.18), near the top only (power
  2.4), tip axis a little forward, lift 0.045 (height 1.036). Re-runs from `HY_prepeak`.
- Save `ms_06_shape_v3`. Per the owner, no separate check: shown in the session 2 sheet.

## Session 2: parts and surface (2026-12-04)

- `s2_01_parts.py`: `Eye`, a new lens dome a touch proud of the Hunyuan lens (rim radius
  0.057), closed, `M_EyeGlow` emissive cyan. `Vents`, two thin cards on the floor of the
  rebreather grille slots, `M_VentGlow` (fainter).
- `s2_02_hose_mesh.py`: hose curves to ribbed tubes (12 sides, a ring every 0.006, a rib
  every 0.024), with vertex attributes `hose_s` (0 canister .. 1 emblem) and `rib`.
- `s2_03_lowpoly.py`: HY_work voxel-remeshed (0.0028), specks dropped, back hem relaxed,
  decimated to 20,500 triangles (`Body_low`, closed, no non-manifold edges).
- `s2_04_body_uv.py`: `Body` = Body_low + both hoses (vertex groups `hose_L`, `hose_R`);
  smart UV project, islands scaled (face x1.8, front x1.3, hoses x0.9, back x0.75), packed.
- `s2_05_bake.py`: Cycles bakes (Hunyuan colours selected-to-active from HY_work, position,
  hose mask, AO), then a numpy repaint: back, hood side shell and the old hose scars become
  hood red sampled from the front (sRGB 0.557, 0, 0.063), shaded by AO; a bone trim band
  with gear teeth round the back of the cloak (z 0.062-0.098+); hoses charcoal with lighter
  ribs. Written to `assets/blender/textures/T_Body_base.png` (2048), used by `M_Body`.
- Triangles: Body 26,164 + Eye + Vents = 26,762.
- Saves `ms_05_hose_mesh` .. `ms_08_textured`. Render `renders/s2_textured_sheet.png`.
- Owner, after session 2: clean the hood smudges. `s2_05_bake.py` now has a cleaning pass:
  on the hood's outer shell behind the front rim (rim, gear trim and face kept), any texel
  darker than the hood red becomes hood red with AO cloth shading (76,623 texels). Save
  `ms_09_hood_clean`.

## Session 3: rig (2026-12-04)

- `s3_01_rig.py`: normalises Body, Eye and Vents together (scale 0.9651, y shift -0.0169:
  1.0 tall, base centre at the origin), builds `Armature` with `root`, `body`, `head` (pivot
  z 0.36, the neck the body's code motions use), `hood`, `eye`, `hose_L_01..03`,
  `hose_R_01..03`, and writes the weights by script: hoses by `hose_s` (head at the canister
  end, then 01, 02, 03, body at the emblem end; the chains are children of `body`); the rest
  by height (body below z 0.21, head above 0.30, so the whole mask and canisters turn with
  the head), with up to 0.65 of the hood's top and back on `hood`. Eye is parented to the
  `eye` bone, Vents to `head`. Re-running it is stable (checked: Eye and Vents do not move).
  Room for talking: no mouth; head tilts and nods come from code on `head`.
- First try had the neck blend at 0.27-0.42 and the hoses hanging from the head: a 28° turn
  smeared the rebreather and stretched the hoses. Fixed as above.
- `s3_02_pose_test.py`: nod, turn, tilt, talk, hood trail, hose sway, bob. All clean at the
  sizes the clips use; hose sway stays a continuous tube even at 30° over the chain.
- Save `ms_10_rig`. Renders `renders/s3_rest_sheet.png`, `renders/s3_pose_talk_sheet.png`.

## Session 4: clips and export (2026-12-04)

- `s4_00_emblem_lift.py`: the task wants the whole cog-and-skull emblem above height 0.10
  (the caption slate covers up to 0.05). Measured after normalising: lowest cog tooth 0.072
  (it was about 0.08 even on the raw Hunyuan mesh), skull ring bottom 0.112. The front of
  the chest is remapped in height (robe under the emblem, behind the slate, stretches; the
  emblem and collar move up and squash about 15%; fades out towards the back). Lowest cog
  tooth now 0.106. The rig is rebuilt after it.
- `s4_01_clips.py`: eight actions on NLA tracks, lengths as the body's CLIP_MS (bow 1.4 s,
  done 1.3, failed 1.7, needs_you 1.9, blink 0.18, eye_refocus 0.9), listening 0.6 s (eases
  into the pose; the body clamps its last frame), idle 7.6 s loop (two 3.8 s breaths). Motions
  follow app/src/scene/motions.ts. Idle never keys `head` or `eye`, because three.js
  averages actions on the same bone and the head and eye clips should play at full size.
- `s4_02_export.py`: Armature + Body + Eye + Vents, Y up, JPEG texture (q 90), ACTIONS mode,
  constant channels dropped (`keep_anim_armature` off) so each clip carries only the bones
  it moves. 2.13 MB.
- `node tools/check-model.mjs app/public/model/machine-spirit.glb`: all 20 checks pass
  (26,762 triangles, 11 joints, 8 clips, one 2048 texture, 1.000 tall, base and centre at 0).
- Saves `ms_11_clips`, `ms_12_emblem_lift`, `ms_13_final`. Render `renders/s4_final_sheet.png`.

## Finish (2026-12-04)

- `pwsh tools/assets.ps1 sync`, then rebuilt from main: `cd app; npm run build;
  npx tauri build --no-bundle`. The body bundle is embedded in `machine-spirit.exe`, so the
  model goes live only through a Tauri build. Note: a plain `cargo build --release
  --workspace` afterwards relinked `machine-spirit.exe` from an older cached build without
  the bundle (7.8 MB, old body); rebuilt with Tauri alone (12.9 MB, new model inside).
- Companion restarted; `machine-spirit-say "The new body is fitted. The Machine Spirit is
  pleased."` answered `{"ok":true,"state":"shown"}`.
- Look checks: session 1 (twice: hoses wider, lower, then against the robe; hood peaked,
  then rounded at the back) and session 2 (hood smudges cleaned).
