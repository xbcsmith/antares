# Edit Meshes In The Campaign Builder

Change the size, ground height, GLB file and color tint of any mesh without
editing RON by hand or starting the game.

## Open A Mesh

Open your campaign, then:

| Mesh      | How to open it                                                       |
| --------- | -------------------------------------------------------------------- |
| Object    | **Objects** tab: right-click an object and choose **Edit**           |
| Creature  | **Creatures** tab: edit a creature                                   |
| Item      | **Items** tab: edit an item with a custom mesh, then **Edit mesh**   |
| Furniture | **Furniture** tab: edit furniture with a mesh, then **Edit mesh**    |
| Landscape | **Landscape** tab: edit a definition with a mesh, then **Edit mesh** |

**Edit mesh** opens a screen for the mesh itself. Your unsaved changes to the
item, furniture or landscape definition are still there when you return.
Saving the mesh does not save the definition.

If the definition refers to a mesh that is not registered, the screen says so
and offers the registered meshes. Picking one assigns it to the definition; save
the definition to keep the assignment.

For furniture and landscape the game looks a mesh ID up in the object registry
first, then the landscape registry, then the furniture registry. The screen
opens the same file the game loads and names its registry.

## Preview

The Objects list previews the selected object, and every mesh edit screen shows
a preview beside the form (below it in a narrow window). It includes unsaved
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
| Name         | Registry name (Objects tab)                                         |
| Mesh name    | Name stored in the mesh file; required                              |
| Scale        | Mesh scale, 0.001 to 100                                            |
| Fit to tile  | Sets the scale so the longer of width and depth equals the target   |
| Y offset     | Lift, in model units, applied to GLB meshes                         |
| Rotation     | Turns a GLB model about the Y axis, in degrees (GLB meshes only)    |
| Stretch      | Scales a GLB model along X, Y and Z separately (GLB meshes only)    |
| GLB file     | GLB model to display; must be inside the campaign's `assets` folder |
| Scene index  | Which scene of the GLB file to load                                 |
| Color tint   | Optional color multiplied with the mesh colors                      |
| Size in game | Width, height and depth in tiles (read-only)                        |
| Used by      | Registry entries that share this mesh file (read-only)              |

## Sizes By Kind

| Mesh      | Size in game                              | Preview setting                       |
| --------- | ----------------------------------------- | ------------------------------------- |
| Creature  | Mesh scale                                | None                                  |
| Object    | Mesh scale                                | None                                  |
| Item      | Mesh scale                                | **On a vegetated tile** raises it     |
| Furniture | Furniture definition scale × mesh scale   | Uses the definition's scale           |
| Landscape | Placement scale (or default) × mesh scale | **Preview placement scale** overrides |

**Fit** takes the definition and placement scales into account.

Inline meshes (geometry stored in the RON file) cannot have a Y offset, rotation,
stretch or a GLB file. They turn and stretch through their mesh transforms, and
their per-mesh material controls appear below the panel.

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

## Turn Or Stretch A GLB Model

Use **Rotation** when a model was authored facing the wrong way. It is applied
on top of the way the game places the mesh, so a door, a creature that turns to
face the party or a billboard keeps the correction.

Use **Stretch** to make a model taller or wider than its **Scale** allows. By
default the three axes are independent. Select **🔒** to keep proportions: changing
one axis then scales all three by the same ratio. **Reset** restores rotation
0 and stretch 1 × 1 × 1.

- **Size in game**, **Fit** and the preview include both fields.
- **Snap to floor** and the Y offset are measured on the model before it is
  stretched; the game multiplies the offset by the Y stretch so the model still
  rests on the floor.
- A rotation that is not a multiple of 90 degrees reports a footprint slightly
  larger than the model, because the size is the box around the turned box.

## Save

Select **Save**. The mesh file and registry are written immediately.

- If the mesh is invalid or cannot be written, the form stays open and shows
  why. Nothing you typed is lost.
- If the same mesh also changed on disk since the Campaign Builder read it, your
  version is kept and the status bar says so.
- If several entries share a file, saving one updates the mesh for all of them.
- When more than one definition uses the mesh, the **Edit mesh** screen lists
  them and asks you to save a second time.
- An object that is open in the Objects tab cannot be saved from another tab
  until you save or cancel it there.

**Back** and **Cancel** leave the screen without saving.

## How Furniture Uses Mesh Scale

Furniture that uses an imported mesh is drawn at the furniture definition's
scale multiplied by the mesh scale. A mesh scale of `1.0` leaves the furniture
definition in full control. Procedural furniture is not affected.
