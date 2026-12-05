# Edit Meshes In The Campaign Builder

Change the size, ground height, GLB file and color tint of an object mesh
without editing RON by hand or starting the game.

The shared mesh editor is available on the **Objects** tab. Other mesh tabs
will use it in a later release.

## Open A Mesh

1. Open your campaign.
2. Select **Objects** in the editors sidebar.
3. Right-click an object and choose **Edit**.

## Preview

The list view previews the selected object, and the edit screen shows a preview
beside the form (below it in a narrow window). The edit preview includes unsaved
changes.

| Reference       | Meaning                                                        |
| --------------- | -------------------------------------------------------------- |
| White square    | The tile the mesh stands on, 1.0 × 1.0                         |
| Tinted floor    | Ground level; anything seen through the tint is below it       |
| Orange frame    | Wall height, 2.5                                               |
| Blue square     | Eye height, from `camera.eye_height` in the saved `config.ron` |
| Green arrow     | South: the direction the front faces at rotation 0             |
| Thin grey lines | Neighbouring tiles                                             |

- **Front**, **Side** and **Top** show the mesh without perspective, which is
  best for comparing sizes. **Orbit** is a perspective view.
- Drag to orbit, hold Shift and drag to pan, and scroll to zoom. **Reset view**
  restores the starting camera.
- The preview is drawn at half resolution while you drag.

The preview shows base color textures with simple lighting. It does not show
normal, roughness or emissive maps, and blended transparency appears solid. As in
the game, the color tint has no effect on GLB meshes.

If a GLB file is missing or cannot be read, the preview says why.

Large meshes redraw noticeably faster in a release build:
`cargo run --release -p campaign_builder`.

## Fields

| Field        | Effect                                                              |
| ------------ | ------------------------------------------------------------------- |
| Name         | Registry name of the object                                         |
| Mesh name    | Name stored in the mesh file; required                              |
| Scale        | Mesh scale, 0.001 to 100                                            |
| Fit to tile  | Sets the scale so the longer of width and depth equals the target   |
| Y offset     | Lift, in model units, applied to GLB meshes                         |
| GLB file     | GLB model to display; must be inside the campaign's `assets` folder |
| Scene index  | Which scene of the GLB file to load                                 |
| Color tint   | Optional color multiplied with the mesh colors                      |
| Size in game | Width, height and depth in tiles (read-only)                        |
| Used by      | Registry entries that share this mesh file (read-only)              |

Inline meshes (geometry stored in the RON file) cannot have a Y offset or a GLB
file. Their per-mesh material controls appear below the panel.

## Make A Mesh Fit A Tile

1. Check **Size in game**. A warning appears when width or depth exceeds one
   tile.
2. Adjust the **Fit to tile** target if 0.9 tiles is not what you want.
3. Select **Fit**.

## Put A Model On The Floor

Select **Snap to floor**. The Y offset is set to the distance between the
model's origin and its lowest point.

An offset can only raise a model. If the panel warns that the model starts above
its origin, move the geometry down in your modelling tool and import it again.

Sizes of GLB models come from the bounds stored in the file. If a part of the
model is rotated by an angle other than a multiple of 90 degrees, the reported
size can be slightly larger than the model.

## Save

Select **Save**. The mesh file and registry are written immediately.

- If the mesh is invalid or cannot be written, the form stays open and shows
  why. Nothing you typed is lost.
- If the same mesh also changed on disk since the Campaign Builder read it, your
  version is kept and the status bar says so.
- If several entries share a file, saving one updates the mesh for all of them.

**Back to List** and **Cancel** leave the form without saving.

## How Furniture Uses Mesh Scale

Furniture that uses an imported mesh is drawn at the furniture definition's
scale multiplied by the mesh scale. A mesh scale of `1.0` leaves the furniture
definition in full control. Procedural furniture is not affected.
