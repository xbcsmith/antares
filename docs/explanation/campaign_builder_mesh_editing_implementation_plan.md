# Campaign Builder Mesh Editing Implementation Plan

## Overview

Make every mesh definition RON file (creatures, items, furniture, landscape,
objects) editable and correctly sizeable inside the Campaign Builder, without
launching the game. All five mesh kinds deserialize into `CreatureDefinition`
([src/domain/visual/mod.rs](../../src/domain/visual/mod.rs), line 443), so one
editor panel, one preview and one save path serve all of them.

| Request item | Content                                              | Phase |
| ------------ | ---------------------------------------------------- | ----- |
| 1            | Safe saving for all mesh files and registries        | 1     |
| 2            | Shared mesh editor panel, proven on the Objects tab  | 2     |
| 3            | Preview with in-game size references                 | 3     |
| 4            | Rollout to Creatures, Landscape, Furniture and Items | 4     |
| 5            | Rotation and per-axis scale (approved 2026-12-04)    | 5     |

Safe saving is first because every later phase adds ways to write mesh files.

### Rules For Every Phase

| Rule              | Requirement                                                                                                                                                         |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Progress tracking | When a deliverable is finished and verified, change its `- [ ]` to `- [x]` and append `(completed)`                                                                 |
| Agent rules       | Follow [AGENTS.md](../../AGENTS.md) and [sdk/AGENTS.md](../../sdk/AGENTS.md), including egui rules 1-17                                                             |
| Quality gates     | `cargo fmt --all`; then `cargo check`, `cargo clippy ... -- -D warnings`, `cargo nextest run`, each with `--workspace --all-targets --all-features` where supported |
| Workspace flag    | `--workspace` is mandatory: without it the root package alone is checked and `campaign_builder` is skipped                                                          |
| Test data         | Use `data/test_campaign` or temporary directories; never `campaigns/tutorial`                                                                                       |
| Test scope        | Smallest set of tests that would fail if the logic were wrong                                                                                                       |
| Documentation     | Append a section to [implementations.md](implementations.md)                                                                                                        |
| Core structures   | Only phase 5 changes `CreatureDefinition` (approved 2026-12-04); no other core structure changes                                                                    |
| Git               | All git operations are left to the user                                                                                                                             |

## Current State Analysis

### Existing Infrastructure

| Component            | Location                                                                                                                                | Reuse                                       |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------- |
| Mesh definition type | `CreatureDefinition`, [src/domain/visual/mod.rs](../../src/domain/visual/mod.rs) line 443                                               | Edit target for all kinds                   |
| Registry entry shape | `CreatureReference` (`id`, `name`, `filepath`)                                                                                          | All five registries list these three fields |
| Object disk merge    | `reconcile_with_disk`, [objects_sync.rs](../../sdk/campaign_builder/src/objects_sync.rs)                                                | Generalize in phase 1                       |
| Object editor        | `show_edit` (line 491) and `show_object_preview` (line 733), [objects_editor.rs](../../sdk/campaign_builder/src/objects_editor.rs)      | First host of the shared panel              |
| Creature preview     | `sync_preview_renderer_from_edit_buffer`, [preview_panel.rs](../../sdk/campaign_builder/src/creatures_editor/preview_panel.rs) line 236 | Already loads GLB geometry                  |
| Software renderer    | [preview_renderer.rs](../../sdk/campaign_builder/src/preview_renderer.rs)                                                               | Camera orbit, pan and zoom state            |
| GLB parser           | [mesh_glb_io.rs](../../sdk/campaign_builder/src/mesh_glb_io.rs); `glb_y_offset_from_file` at line 344                                   | Geometry, UVs, embedded textures            |
| Landscape mesh scale | `save_mesh_scale` (line 964), [landscape_editor.rs](../../sdk/campaign_builder/src/landscape_editor.rs)                                 | Replaced in phase 4                         |
| Dependencies         | `gltf` 1, `image` 0.25 (png, jpeg), `tempfile`, [Cargo.toml](../../sdk/campaign_builder/Cargo.toml)                                     | No new dependency needed                    |

How the game sizes and places each kind (the editor must reproduce this):

| Kind      | Applied scale                                                    | Height of model origin                                  | Game code                                                    |
| --------- | ---------------------------------------------------------------- | ------------------------------------------------------- | ------------------------------------------------------------ |
| Creature  | `scale_override`, else mesh `scale`                              | `foot_ground_offset()`                                  | `spawn_creature`, `creature_spawning.rs` line 139            |
| Object    | mesh `scale`                                                     | `foot_ground_offset()`                                  | `spawn_event_meshes`, `map.rs` line 1469                     |
| Furniture | `FurnitureDefinition.scale`; **mesh `scale` is ignored**         | `ground_lift(def, applied scale)`                       | `resolve_furniture_fields`, `furniture_rendering.rs` line 77 |
| Landscape | placement scale (else definition `default_scale`) × mesh `scale` | placement `y_offset` + `ground_lift`                    | `landscape_root_transform`, `map.rs` line 1954               |
| Item      | mesh `scale`                                                     | floor clearance + `foot_ground_offset()` for GLB meshes | `dropped_item_spawn_y`, `item_world_events.rs` line 274      |

`glb_y_offset` applies only to GLB-only definitions and only when it is greater
than zero. Phase 2 changes the furniture row: the applied scale becomes
`FurnitureDefinition.scale` × mesh `scale`.

### Identified Issues

| ID  | Issue                                                                                                                                  | Evidence                                                      | Phase |
| --- | -------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | ----- |
| I1  | `campaign_builder` tests do not compile: 6 uses of removed field `texture_payload` (now `texture_payloads`)                            | `obj_importer_ui.rs` lines 3908, 3956, 3980, 4936, 4968, 5005 | 1     |
| I2  | `save_creatures` rewrites every creature file from memory, reverting external edits                                                    | `campaign_io.rs` line 2502                                    | 1     |
| I3  | `save_creatures` derives each `filepath` from the creature name, replacing the registry path                                           | `campaign_io.rs` line 2502                                    | 1     |
| I4  | Several creature entries may share one file; each is written in turn, so the last write wins and overwrites the file's `id` and `name` | `load_creatures` line 2200; `save_creatures`                  | 1     |
| I5  | Landscape save writes a mesh `scale` buffered when editing began, even if the user did not change it                                   | `mesh_scale_buffer`, `landscape_editor.rs` line 95            | 1     |
| I6  | `glb_y_offset` has no editor control; GLB path and scene index are not editable                                                        | `objects_editor.rs` `show_edit`                               | 2     |
| I7  | `glb_y_offset_from_file` reads accessor minima only and ignores node transforms and scene index                                        | `mesh_glb_io.rs` line 344                                     | 2     |
| I8  | The preview ignores `glb_y_offset`, node transforms and textures, has no depth sorting, and samples at most 20,000 triangles           | `preview_renderer.rs` lines 174, 701, 743                     | 3     |
| I9  | `GlbImportOptions.scene_index` is declared but unused                                                                                  | `mesh_glb_io.rs` line 109                                     | 3     |
| I10 | Furniture and item mesh files cannot be edited after import                                                                            | `furniture_editor.rs`, `items_editor.rs`                      | 4     |
| I11 | A mesh file cannot store a yaw correction or separate axis scales                                                                      | `CreatureDefinition` fields                                   | 5     |
| I12 | The game ignores a furniture mesh's own `scale`                                                                                        | `spawn_imported_furniture_mesh`, `map.rs` line 1300           | 2     |
| I13 | At the default window size (1280 × 720) the bottom of the 26-entry editors menu is cut off; there is no scroll bar                     | `lib.rs` line 163 (window size) and line 1149 (`tab_panel`)   | 1     |

## Implementation Phases

### Phase 1: Core Implementation - Safe Saving And Sidebar Fix

#### 1.1 Foundation Work

| Task  | Action                                                                                                                                                                                                                                                                                                  |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1.1.1 | Fix I1: update the six tests to populate `texture_payloads` with a `TextureKind::BaseColor` entry, or an empty vector where they assigned `None`                                                                                                                                                        |
| 1.1.2 | Run the workspace test suite; record any further `campaign_builder` failures this unmasks and fix them before continuing                                                                                                                                                                                |
| 1.1.3 | Audit every writer of mesh files and mesh registries: `campaign_io.rs`, `creature_assets.rs`, `creatures_manager.rs`, `creatures_editor/mod.rs`, `landscape_editor.rs`, `objects_editor.rs`, `obj_importer_ui.rs`, `characters_editor.rs`. List the results in the phase's `implementations.md` section |
| 1.1.4 | Fix I13: move the editors sidebar from `lib.rs` into a new `editor_sidebar.rs` module                                                                                                                                                                                                                   |
| 1.1.5 | Keep the "Editors" heading fixed and put the tab list in `egui::ScrollArea::vertical()` with `id_salt("editor_sidebar_scroll")` and `auto_shrink([true, false])`, keeping each entry's `push_id`                                                                                                        |
| 1.1.6 | Pin the version labels and logo in a bottom panel inside the sidebar, registered every frame (sdk Rule 6); omit only the logo when the sidebar is shorter than the named constant `SIDEBAR_LOGO_MIN_HEIGHT`, so the tab list keeps the space                                                            |

#### 1.2 Add Foundation Functionality

Create `sdk/campaign_builder/src/mesh_store.rs`, replacing `objects_sync.rs`.

| Symbol        | Definition                                                                                                |
| ------------- | --------------------------------------------------------------------------------------------------------- |
| `MeshKind`    | Enum: `Creature`, `Item`, `Furniture`, `Landscape`, `Object`                                              |
| Registry path | `Creature`: campaign `creatures_file`; others: `data/{item,furniture,landscape,object}_mesh_registry.ron` |
| `MeshEntry`   | `id`, `name`, `file_path`, `definition`                                                                   |
| `MeshStore`   | Per kind: current entries plus the baseline last read or written                                          |
| `load`        | Reads registry and files; unreadable files are reported and their registry lines preserved                |
| `merge`       | Three-way merge with the existing `objects_sync` rules                                                    |
| `save`        | Merges, then writes only files and registries whose parsed value differs from disk                        |
| `SaveReport`  | Written paths, adopted external changes, conflicts, errors                                                |
| Error type    | `thiserror` enum; no discarded write results                                                              |

| Conflict case                               | Result                                                              |
| ------------------------------------------- | ------------------------------------------------------------------- |
| Entry unchanged in Builder, changed on disk | Disk wins                                                           |
| Entry changed in Builder and on disk        | Builder wins; conflict listed in `SaveReport` and logged            |
| Shared file, one entry's mesh data changed  | Write once; propagate the data to all entries sharing the path      |
| Shared file, entries changed differently    | Do not write that file; report an error naming the entry IDs        |
| Shared file `id` and `name`                 | Keep the values on disk; registry values stay authoritative on load |
| Existing registry entry                     | Keep its `filepath` exactly                                         |
| New entry without a path                    | Allocate a unique path (`CreatureAssetManager` naming rules)        |
| Registry cannot be parsed                   | Write nothing for that kind; report an error                        |

Writing only changed files also preserves comments and formatting in untouched
files.

#### 1.3 Integrate Foundation Work

| Task  | Action                                                                                                                    |
| ----- | ------------------------------------------------------------------------------------------------------------------------- |
| 1.3.1 | Route `load_objects` / `save_objects` and the Objects editor through `MeshStore`; delete `objects_sync.rs`                |
| 1.3.2 | Route `load_creatures` / `save_creatures` through `MeshStore`, keeping the `loaded_from_file` guard (sdk Rule 17)         |
| 1.3.3 | Route the remaining creature writers found in 1.1.3 through `MeshStore`, or refresh the baseline after they write         |
| 1.3.4 | Landscape: write mesh `scale` only when it differs from the value read at edit start, and re-read the file before writing |
| 1.3.5 | Show conflicts and errors from `SaveReport` in the status message and log                                                 |

#### 1.4 Testing Requirements

| Test                                                                                  | Fails if                       |
| ------------------------------------------------------------------------------------- | ------------------------------ |
| External creature `scale` change survives a stale save                                | I2 regresses                   |
| Registry `filepath` not matching the name is preserved                                | I3 regresses                   |
| Shared file edited through one entry keeps the edit                                   | Last-write-wins returns        |
| Shared file with differing edits is not written                                       | Conflict silently resolved     |
| Unchanged file keeps its bytes, including a comment                                   | Untouched files are rewritten  |
| Unparsable registry is left byte-identical                                            | Data loss on parse failure     |
| Untouched landscape scale does not overwrite disk                                     | I5 regresses                   |
| Existing `objects_sync` merge tests, ported                                           | Object protection regresses    |
| Sidebar at 800 × 600: tab list viewport stays on screen and its content is scrollable | I13 regresses                  |
| Logo visibility below and above `SIDEBAR_LOGO_MIN_HEIGHT`                             | Footer crowds out the tab list |

#### 1.5 Deliverables

- [x] D1.1 `campaign_builder` tests compile and pass (completed)
- [x] D1.2 Writer audit recorded (completed)
- [x] D1.3 `mesh_store.rs` with doc comments and tests; `objects_sync.rs`
      removed (completed)
- [x] D1.4 Objects and Creatures load and save through `MeshStore` (completed)
- [x] D1.5 Landscape scale write is change-only (completed)
- [x] D1.6 Editors sidebar scrolls; every editor is reachable (completed)
- [x] D1.7 `implementations.md` updated (completed)
- [x] D1.8 This checklist marked `(completed)` per finished item (completed)

#### 1.6 Success Criteria

| Criterion                                                                                   | Verification               |
| ------------------------------------------------------------------------------------------- | -------------------------- |
| All workspace quality gates pass with zero warnings                                         | Gate commands              |
| Load then save of `data/test_campaign` copied to a temporary directory changes no mesh file | Automated byte comparison  |
| No creature or object writer bypasses `MeshStore` or leaves its baseline stale              | Audit list from D1.2       |
| All 26 editors are reachable at the minimum window size (800 × 600)                         | Automated egui layout test |

### Phase 2: Feature Implementation - Shared Mesh Editor Panel

#### 2.1 Feature Work

| Task  | Action                                                                                                                                                                         |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 2.1.1 | Create `mesh_bounds.rs`: bounding box of a definition. GLB: walk the selected scene, compose node transforms, use primitive `POSITION` bounds. Inline: apply `mesh_transforms` |
| 2.1.2 | Add `size_in_game(bounds, applied_scale)` returning width (X), height (Y), depth (Z) in world units                                                                            |
| 2.1.3 | Add `snap_y_offset(bounds)`: `max(-min_y, 0)`, rounded to 4 decimals                                                                                                           |
| 2.1.4 | Add `fit_scale(bounds, context_multiplier, target)`: `target / (max(width, depth) × context_multiplier)`; return an error for a zero extent or multiplier                      |
| 2.1.5 | Make `glb_y_offset_from_file` and the importer use `mesh_bounds` (fixes I7)                                                                                                    |
| 2.1.6 | Add `placement_profile(kind, context)`: applied scale and origin height per the placement table above                                                                          |
| 2.1.7 | Create `mesh_definition_editor.rs`: reusable panel editing a `CreatureDefinition` buffer                                                                                       |
| 2.1.8 | Game change (fixes I12): imported furniture meshes use resolved furniture scale × mesh `scale` for both the transform and `ground_lift`; procedural furniture is unchanged     |

| Panel control | Field             | Behaviour                                                                                                    |
| ------------- | ----------------- | ------------------------------------------------------------------------------------------------------------ |
| Mesh name     | `name`            | Required                                                                                                     |
| Scale         | `scale`           | Range 0.001 to 100.0                                                                                         |
| Fit to tile   | `scale`           | Target `FIT_TILE_TARGET` = 0.9, editable per use                                                             |
| Y offset      | `glb_y_offset`    | Disabled for inline meshes                                                                                   |
| Snap to floor | `glb_y_offset`    | Uses `snap_y_offset`; warn when `min_y > 0`, which the offset cannot lower                                   |
| GLB file      | `glb_path`        | File picker; stored campaign-relative, must start with `assets/`; reject `..` and paths outside the campaign |
| Scene index   | `glb_scene_index` | Limited to scenes present in the file                                                                        |
| Color tint    | `color_tint`      | Existing enable-plus-picker behaviour                                                                        |
| Size readout  | read-only         | Width, height, depth; flag width or depth above 1.0                                                          |
| Used by       | read-only         | Registry entries sharing the file                                                                            |

Per-mesh material controls stay in `objects_editor.rs` for inline meshes.

#### 2.2 Integrate Feature

| Task  | Action                                                                                                                               |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------ |
| 2.2.1 | Replace the field grid in the Objects `show_edit` with the shared panel                                                              |
| 2.2.2 | Keep the bottom row `Back to List` / `Save` / `Cancel` (sdk Rule 16)                                                                 |
| 2.2.3 | `Save` validates with `CreatureDefinition::validate` and writes through `MeshStore`; on failure stay in edit mode and show the error |
| 2.2.4 | Cache bounds keyed by path, modification time and scene index; never parse a GLB every frame                                         |
| 2.2.5 | Add `docs/how-to/edit_meshes_in_campaign_builder.md`                                                                                 |

#### 2.3 Configuration Updates

No campaign data format changes. `FIT_TILE_TARGET` is a named constant in
`mesh_bounds.rs`.

#### 2.4 Testing Requirements

| Test                                                                             | Fails if                                   |
| -------------------------------------------------------------------------------- | ------------------------------------------ |
| Bounds of a GLB with a translated and scaled child node                          | Node transforms are ignored                |
| Bounds differ between two scenes of one fixture                                  | Scene index is ignored                     |
| Bounds of inline meshes with `mesh_transforms`                                   | Transforms are ignored                     |
| `snap_y_offset` for `min_y` below, at and above zero                             | Offset sign or clamp is wrong              |
| `fit_scale` for a wide, a deep, a multiplied and a degenerate box                | Wrong axis, multiplier or division by zero |
| Imported furniture spawns at furniture scale × mesh scale and rests on the floor | I12 regresses or furniture floats          |
| `placement_profile` for all five kinds                                           | Preview and game sizing diverge            |
| GLB path validation rejects absolute, `..` and non-`assets/` paths               | Unsafe path is stored                      |
| Panel renders in an egui test context for GLB and inline buffers                 | UI panics                                  |

New fixtures (node transform, two scenes) go under
`data/test_campaign/assets/meshes/`.

#### 2.5 Deliverables

- [x] D2.1 `mesh_bounds.rs` with doc comments and tests (completed)
- [x] D2.2 Importer uses transform-aware offsets (completed)
- [x] D2.3 `mesh_definition_editor.rs` (completed)
- [x] D2.4 Objects tab uses the shared panel (completed)
- [x] D2.5 GLB fixtures added to `data/test_campaign` (completed)
- [x] D2.6 How-to guide and `implementations.md` updated (completed)
- [x] D2.7 Imported furniture applies mesh `scale` in game (completed)
- [x] D2.8 This checklist marked `(completed)` per finished item (completed)

#### 2.6 Success Criteria

| Criterion                                                                                                | Verification   |
| -------------------------------------------------------------------------------------------------------- | -------------- |
| Every `CreatureDefinition` field except `id`, `meshes`, `mesh_transforms` is editable on the Objects tab | Code and tests |
| Snap and fit results match values computed from fixture geometry within 0.0001                           | Tests          |
| All workspace quality gates pass                                                                         | Gate commands  |

### Phase 3: Feature Implementation - Preview With Size References

#### 3.1 Feature Work

| Task  | Action                                                                                                                                                                       |
| ----- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 3.1.1 | Create module `mesh_preview/` (`scene.rs`, `raster.rs`, `overlay.rs`, `panel.rs`)                                                                                            |
| 3.1.2 | `scene.rs`: build triangles from a definition, applying scene index, node transforms (fixes I9), `mesh_transforms`, applied scale and origin height from `placement_profile` |
| 3.1.3 | `raster.rs`: CPU rasterizer with a depth buffer, flat directional light, nearest-neighbour base-color texture sampling and `color_tint`, producing an `egui::ColorImage`     |
| 3.1.4 | Render all triangles; re-render only when the definition, camera or viewport signature changes                                                                               |
| 3.1.5 | While the camera is dragged, render at half resolution; render full resolution on release                                                                                    |
| 3.1.6 | Decode each embedded texture once per file and cache it; downsample to at most 512 px                                                                                        |

| Reference overlay | Value                                   | Source                                                                           |
| ----------------- | --------------------------------------- | -------------------------------------------------------------------------------- |
| Floor plane       | Y = 0                                   | Fixed                                                                            |
| Tile outline      | 1.0 × 1.0                               | Fixed                                                                            |
| Wall height       | `DEFAULT_WALL_HEIGHT` = 2.5             | Add the constant in `src/domain/world/types.rs` and use it in `effective_height` |
| Eye height        | campaign `camera.eye_height`            | Loaded game config                                                               |
| Front direction   | +Z arrow, labelled "South (rotation 0)" | Fixed                                                                            |
| View presets      | Front, Side, Top, Orbit                 | New buttons using `horizontal_wrapped`                                           |

#### 3.2 Integrate Feature

| Task  | Action                                                                                        |
| ----- | --------------------------------------------------------------------------------------------- |
| 3.2.1 | Replace the text-only `show_object_preview` and add the preview beside the shared panel       |
| 3.2.2 | Lay out columns with `TwoColumnLayout` for list/detail, or `allocate_ui` per AGENTS.md Rule 6 |
| 3.2.3 | Show a placeholder with the error text when a GLB is missing or unparsable                    |
| 3.2.4 | Leave the Creatures tab on the old renderer until phase 4                                     |

#### 3.3 Configuration Updates

| Setting          | Default | Location                |
| ---------------- | ------- | ----------------------- |
| Preview size     | 512 px  | Constant in `panel.rs`  |
| Texture max size | 512 px  | Constant in `raster.rs` |

#### 3.4 Testing Requirements

| Test                                                                            | Fails if                           |
| ------------------------------------------------------------------------------- | ---------------------------------- |
| Of two overlapping triangles the nearer colour wins, in either submission order | Depth test is wrong                |
| A textured quad samples the expected texel colours                              | UV mapping or V direction is wrong |
| `color_tint` multiplies the sampled colour                                      | Tint ignored                       |
| Projected lowest point is on the floor line after snapping                      | Offset not applied                 |
| Unchanged signature does not re-render                                          | Preview renders every frame        |
| Missing GLB yields the placeholder state                                        | UI panics                          |

Rasterizer tests assert on pixel values of the produced image.

#### 3.5 Deliverables

- [x] D3.1 `mesh_preview/` module with tests (completed)
- [x] D3.2 `DEFAULT_WALL_HEIGHT` constant (completed)
- [x] D3.3 Objects tab shows the textured preview with all overlays (completed)
- [x] D3.4 How-to guide and `implementations.md` updated (completed)
- [x] D3.5 This checklist marked `(completed)` per finished item (completed)

#### 3.6 Success Criteria

| Criterion                                                                  | Verification                   |
| -------------------------------------------------------------------------- | ------------------------------ |
| A 150,000-triangle scene renders at 512 px in under 100 ms in release mode | Ignored-by-default timing test |
| No triangle is skipped by a budget                                         | Triangle count test            |
| All workspace quality gates pass                                           | Gate commands                  |

The renderer adds no new dependency. Report the measured time at the end of this
phase. If the timing criterion fails, stop before phase 4 so the rendering
approach can be revisited.

### Phase 4: Feature Implementation - Rollout To All Mesh Tabs

#### 4.1 Feature Work

| Tab       | Entry point                              | Scale control and "Fit to tile" target            | Context inputs for preview                            |
| --------- | ---------------------------------------- | ------------------------------------------------- | ----------------------------------------------------- |
| Creatures | Existing edit screen                     | mesh `scale`                                      | None                                                  |
| Landscape | "Edit mesh" button on a definition       | mesh `scale`                                      | `default_scale`; adjustable preview placement scale   |
| Furniture | "Edit mesh" button when `mesh_id` is set | mesh `scale` (multiplied by the definition scale) | `FurnitureDefinition.scale` as the context multiplier |
| Items     | "Edit mesh" button when `mesh_id` is set | mesh `scale`                                      | Floor clearance; toggle for vegetated tile            |

| Task  | Action                                                                                                             |
| ----- | ------------------------------------------------------------------------------------------------------------------ |
| 4.1.1 | Add a shared sub-screen: panel plus preview, opened with a `MeshKind` and mesh ID, returning to the calling editor |
| 4.1.2 | Preserve the caller's unsaved edit buffer while the sub-screen is open                                             |
| 4.1.3 | When `mesh_id` is missing from the registry, show an error and a selector of registered meshes (sdk Rule 14)       |
| 4.1.4 | Warn before saving a mesh used by more than one definition, listing them                                           |

#### 4.2 Integrate Feature

| Task  | Action                                                                                                                     |
| ----- | -------------------------------------------------------------------------------------------------------------------------- |
| 4.2.1 | Load item, furniture and landscape stores in `do_open_campaign`; reset them in `do_new_campaign` and on open (sdk Rule 13) |
| 4.2.2 | Save them in `do_save_campaign`, each guarded by `loaded_from_file` (sdk Rule 17)                                          |
| 4.2.3 | Remove `mesh_scale_buffer`, `save_mesh_scale` and `replace_top_level_scale` from `landscape_editor.rs`                     |
| 4.2.4 | Replace the Creatures preview with `mesh_preview`; remove renderer code that no longer has a caller                        |
| 4.2.5 | Refresh the stores after an importer export                                                                                |
| 4.2.6 | Run the egui ID audit from `sdk/AGENTS.md` on all changed screens                                                          |

#### 4.3 Configuration Updates

No data format changes.

#### 4.4 Testing Requirements

| Test                                                                     | Fails if                                   |
| ------------------------------------------------------------------------ | ------------------------------------------ |
| Edit and save one mesh of each kind in a temporary campaign, then reload | A kind is not persisted                    |
| Furniture "Fit to tile" accounts for `FurnitureDefinition.scale`         | Fitted furniture is the wrong size in game |
| Opening a second campaign shows no entries from the first                | Stale state                                |
| Saving a campaign without a mesh registry creates no empty registry      | Rule 17 violation                          |
| Returning from the sub-screen keeps the caller's unsaved edits           | Edits lost                                 |
| Shared mesh reports all users                                            | Warning missing                            |

Add any missing registry entries or definitions to `data/test_campaign`.

#### 4.5 Deliverables

- [x] D4.1 Shared mesh sub-screen (completed)
- [x] D4.2 Creatures tab uses panel and preview (completed)
- [x] D4.3 Landscape tab uses the sub-screen; old scale writer removed (completed)
- [x] D4.4 Furniture tab uses the sub-screen (completed)
- [x] D4.5 Items tab uses the sub-screen (completed)
- [x] D4.6 All five stores in the campaign lifecycle (completed)
- [x] D4.7 How-to guide and `implementations.md` updated (completed)
- [x] D4.8 This checklist marked `(completed)` per finished item (completed)

#### 4.6 Success Criteria

| Criterion                                                            | Verification  |
| -------------------------------------------------------------------- | ------------- |
| Every entry in all five registries can be opened, edited and saved   | Tests         |
| `mesh_store.rs` is the only module that rewrites existing mesh files | Code search   |
| All workspace quality gates pass                                     | Gate commands |

### Phase 5: Feature Implementation - Rotation And Per-Axis Scale

Approved by the user on 2026-12-04. This phase changes `CreatureDefinition`, a
core structure.

#### 5.1 Feature Work

| New field        | Type       | Default           | Meaning                                              |
| ---------------- | ---------- | ----------------- | ---------------------------------------------------- |
| `glb_yaw`        | `f32`      | `0.0`             | Degrees about Y, relative to the placement rotation  |
| `glb_axis_scale` | `[f32; 3]` | `[1.0, 1.0, 1.0]` | Model-space multiplier applied together with `scale` |

Both fields apply to GLB-only definitions, like `glb_y_offset`. Inline meshes
already have rotation and per-axis scale in `mesh_transforms`.

Engine design (Bevy 0.19 `Transform` supports both natively):

| Concern                                 | Existing code                                                                                                               | Design rule                                                                |
| --------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| Root rotation is overwritten at runtime | `facing.rs` lines 218-282, `billboard.rs` line 90, `exploration_interact.rs` lines 201-223, `item_world_events.rs` line 494 | Never store `glb_yaw` on the placement root                                |
| Placement root                          | Position, placement rotation, uniform scale                                                                                 | Unchanged                                                                  |
| New child entity, marker `GlbModelNode` | None                                                                                                                        | Holds `glb_yaw`, `glb_axis_scale` and `WorldAssetRoot`                     |
| Default values                          | Existing hierarchy                                                                                                          | Create no child; `WorldAssetRoot` stays on the root                        |
| GLB creature animation                  | `animation_playback_system` indexes root children                                                                           | With a `GlbModelNode`, index its children so keyframes cannot overwrite it |
| Skew                                    | Arises only when a node rotated inside the GLB sits under unequal axis scales                                               | Preview and bounds compose full matrices so they show it                   |
| Collision                               | Tile-based blocking                                                                                                         | No change                                                                  |

| Task  | Action                                                                                                         |
| ----- | -------------------------------------------------------------------------------------------------------------- |
| 5.1.1 | Add both fields with `serde` defaults; `validate` requires finite values and positive `glb_axis_scale`         |
| 5.1.2 | Include `glb_axis_scale[1]` in `foot_ground_offset`; make `ground_lift` and `dropped_item_spawn_y` agree       |
| 5.1.3 | Add one shared spawn helper that attaches a GLB to a root, creating `GlbModelNode` only for non-default values |
| 5.1.4 | Update struct literals (about 126 lines containing `glb_scene_index` across 27 files include them)             |
| 5.1.5 | Update [architecture.md](../reference/architecture.md) to document the fields                                  |

#### 5.2 Integrate Feature

| Spawn site                      | File                   |
| ------------------------------- | ---------------------- |
| `spawn_creature_glb`            | `creature_spawning.rs` |
| `spawn_event_meshes`            | `map.rs`               |
| `spawn_imported_furniture_mesh` | `map.rs`               |
| `spawn_imported_landscape_mesh` | `map.rs`               |
| Dropped items                   | `item_world_events.rs` |

| Task  | Action                                                                                                                |
| ----- | --------------------------------------------------------------------------------------------------------------------- |
| 5.2.1 | Route every spawn site above through the shared helper; search for other `WorldAssetRoot` insertions and include them |
| 5.2.2 | Check every system that queries `WorldAssetRoot` or root children (including `glb_scene_loader.rs`) against the child |
| 5.2.3 | Add yaw and three axis-scale controls, with a lock-proportions toggle, to the shared panel; disable for inline meshes |
| 5.2.4 | Apply both fields in `mesh_bounds`, `placement_profile` and `mesh_preview`                                            |

#### 5.3 Configuration Updates

Existing RON files need no edits because both fields have defaults.

#### 5.4 Testing Requirements

| Test                                                         | Fails if                          |
| ------------------------------------------------------------ | --------------------------------- |
| A RON file without the fields loads with defaults            | Existing data breaks              |
| Round trip preserves non-default values                      | Serialization is wrong            |
| Ground offset scales with `glb_axis_scale[1]`                | Stretched models float or sink    |
| Default values create no `GlbModelNode`                      | Existing hierarchies change       |
| Each spawn site yields the expected combined world transform | A spawn site was missed           |
| Facing, billboard and door rotation keep the yaw correction  | Root overwrite discards `glb_yaw` |
| Keyframe animation leaves `GlbModelNode` untouched           | Animation erases the correction   |
| Bounds rotate and stretch with the fields                    | Preview diverges from game        |

#### 5.5 Deliverables

- [x] D5.1 Fields, validation and ground offset (completed)
- [x] D5.2 Shared GLB spawn helper used by all spawn sites (completed)
- [x] D5.3 Panel, bounds and preview support (completed)
- [x] D5.4 `architecture.md`, how-to guide and `implementations.md` updated (completed)
- [x] D5.5 This checklist marked `(completed)` per finished item (completed)

#### 5.6 Success Criteria

| Criterion                                                    | Verification                                            |
| ------------------------------------------------------------ | ------------------------------------------------------- |
| Default values produce the same transforms as before phase 5 | Existing spawn tests pass unchanged in their assertions |
| All workspace quality gates pass                             | Gate commands                                           |

## Decisions

| ID  | Question                                          | Decision (2026-12-04)                                                       |
| --- | ------------------------------------------------- | --------------------------------------------------------------------------- |
| Q1  | Change `CreatureDefinition` for rotation/stretch? | Approved                                                                    |
| Q2  | Apply a furniture mesh's own `scale` in game?     | Yes, multiplied with the furniture definition scale (phase 2)               |
| Q3  | Preview rendering approach?                       | Software renderer with no new dependencies; revisit based on measured speed |
