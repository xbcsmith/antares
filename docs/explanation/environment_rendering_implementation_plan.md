# Environment Rendering Implementation Plan

## Overview

This plan upgrades Antares exploration environment rendering from isolated, flat
`1x1` per-tile meshes and procedural sphere/cone fallback trees to a cohesive,
data-driven 3D terrain and landscape pipeline in Bevy `0.19`.

The architecture preserves Antares's deterministic `1x1` logical tile grid
(`Position { x: i32, y: i32 }`, `1.0` world unit per tile, tile centers at
`(x as f32 + 0.5, z as f32 + 0.5)`) across domain logic, collision, save files,
and Campaign Builder map authoring while upgrading visual rendering across five
ordered phases:

1. **Phase 1**: Continuous subdivided `16x16` terrain chunk meshes
   (`TerrainChunk`) and a deterministic `TerrainHeightField` Bevy resource
   replacing per-tile floor, mountain, and water `Plane3d`/`Cuboid` entities.
2. **Phase 2**: GPU terrain splatting
   (`ExtendedMaterial<StandardMaterial, TerrainSplatExtension>`) with 4-neighbor
   bilinear weight blending, triplanar steep-slope projection, and dual-cell
   stochastic UV de-tiling.
3. **Phase 3**: Sobel height-to-normal SDK library and CLI pipeline, normal-map
   and roughness array channels in the terrain splat shader, and an animated
   translucent `WaterExtension` shader (`WaterChunk`).
4. **Phase 4**: Ground-height and surface-normal snapping across instanced and
   per-entity grass, trees, shrubs, authored landscape props, procedural and
   imported furniture/signs/portals/doors, dropped items,
   NPC/monster/recruitable actors, and first-person camera eye height.
5. **Phase 5**: Multi-variant `.glb` landscape asset selection across all 7
   `TreeType` species (using `>= 2` generated `.glb` fixtures per species in
   `data/test_campaign` and explicit species tags on the 14 existing `.glb`
   landscape assets in `campaigns/tutorial`), complete deletion of
   `src/game/systems/advanced_trees.rs`, `src/bin/generate_foliage_textures.rs`,
   and legacy foliage PNG/spec dependencies, and architecture reference
   alignment.

### Rules For Every Phase

- **SPDX Header Rule**: Add
  `// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>` and
  `// SPDX-License-Identifier: Apache-2.0` as lines 1-2 of every new
  `src/**/*.rs` and `sdk/**/*.rs` file.
- **Crate Error-Handling Gate**: `src/lib.rs` (lines 21-25),
  `src/bin/antares.rs` (lines 13-17), and `sdk/campaign_builder/src/lib.rs`
  (lines 18-22) enforce `#![warn(clippy::unwrap_used)]`,
  `#![warn(clippy::expect_used)]`, and
  `#![warn(clippy::let_underscore_must_use)]`. Never use `unwrap()`, `expect()`,
  or `let _ =` in non-test code; propagate errors with `Result<T, E>` and
  `thiserror`.
- **Deliverable Tracking Rule**: As each deliverable in a phase is finished,
  update its checkbox in the `Deliverables` section of this plan from `- [ ]` to
  `- [x]` and append `(completed)` to the deliverable line before moving to the
  next phase.
- **Test Fixture Rule**: Per `AGENTS.md` Implementation Rule 5, all automated
  tests must load campaign fixtures from `data/test_campaign` (never
  `campaigns/tutorial`). Live campaign data updates to `campaigns/tutorial/` are
  content deliverables, never test fixtures.
- **Headless Test Compatibility Rule**: Over 20 existing `MinimalPlugins`
  unit/integration tests in `src/game/systems/map.rs` (lines 4256-7758) add
  `MapRenderingPlugin` or `MapManagerPlugin` without `DefaultPlugins` or
  `PbrPlugin`. Both `MapRenderingPlugin::build` (`src/game/systems/map.rs:682`)
  and `MapManagerPlugin::build` (`src/game/systems/map.rs:97`) must idempotently
  call `app.init_asset::<Shader>()`, `app.init_asset::<TerrainSplatMaterial>()`,
  `app.init_asset::<WaterMaterial>()`, and
  `app.init_resource::<TerrainHeightField>()`, while
  `MaterialPlugin::<TerrainSplatMaterial>::default()` and
  `MaterialPlugin::<WaterMaterial>::default()` are registered only in
  `src/bin/antares.rs` where `DefaultPlugins` provides `RenderPlugin` and
  `PbrPlugin`.
- **No Emojis Rule**: Never place emojis in Rust source files, comments,
  shaders, RON files, or Markdown documentation.
- **Quality Gates Rule**: Run `cargo fmt --all`,
  `cargo check --all-targets --all-features`,
  `cargo clippy --all-targets --all-features -- -D warnings`, and
  `cargo nextest run --all-features` in that exact order at the end of every
  phase with zero errors and zero warnings.
- **Documentation Rule**: Add `///` doc comments with runnable examples to every
  public module, struct, enum, constant, and function, update
  `docs/reference/architecture.md` when modules or domain/config structs change,
  and append a phase summary to `docs/explanation/implementations.md`.

---

## Current State Analysis

### Existing Infrastructure

| Layer                   | File Path                                                                                                                                        | Existing Symbols and Responsibilities                                                                                                                                                                                                                                                                                                                                                                                                     |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Domain Terrain          | `src/domain/world/terrain.rs` (lines 1-340, 620-760)                                                                                             | Defines `TerrainDefinition` (`id`, `name`, `texture_path`, `roughness`, `mesh_style`, `vegetation`, `blocked`, `height`, `color`), `TerrainMeshStyle` (`Flat`, `Mountain`, `Water`), `TerrainVegetation`, `TerrainDatabase`, and `builtin_terrain_definitions()` for 12 built-in terrains (`13000..=13011`). Note: `TERRAIN_FOREST` (`13007`) has `mesh_style: Flat` and legacy `height: 2.2`.                                            |
| Domain Map & Tile       | `src/domain/world/types.rs` (lines 125-390, 2840-2910)                                                                                           | Defines `TreeType` (7 variants: `Oak`, `Pine`, `Birch`, `Willow`, `Dead`, `Shrub`, `Palm`), `WallType` (`None`, `Normal`, `Torch`, `Door`), `TileVisualMetadata` (`height` used for wall/mountain cuboid height, `y_offset`, `color_tint`, `scale`, `rotation_y`), and `Map` (including `is_outdoor: bool` at line 2890 and `dropped_items: Vec<DroppedItem>` at line 2870).                                                              |
| Material Cache          | `src/game/resources/terrain_material_cache.rs` (lines 1-200) & `src/game/systems/terrain_materials.rs` (lines 1-140)                             | `load_terrain_materials_startup_system` populates `TerrainMaterialCache` with one `Handle<StandardMaterial>` per `TerrainDefinition` (`base_color_texture` + `perceptual_roughness`, `normal_map_texture: None`). Also used by `WallType::Normal` (`src/game/systems/map.rs:2490-2505`) so walls inherit terrain diffuse textures.                                                                                                        |
| Map Spawning            | `src/game/systems/map.rs` (lines 97-112, 682-760, 939-995, 2220-3220)                                                                            | `spawn_map` is invoked from two systems: `Startup` `spawn_map_system` (line 712) and `Update` `spawn_map_markers` (line 939, handling `MapChangeEvent` and `needs_map_refresh`). Spawns one `Plane3d`/`Cuboid` entity per tile at lines 2299-2450, plus walls, trees, grass, authored `LandscapePlacement` props, `EventMeshMarker` objects, procedural furniture/signs/portals, NPCs, encounters, recruitables, and locked door markers. |
| Grass & Shaders         | `src/game/systems/advanced_grass.rs`, `src/game/systems/grass_instancing.rs`, `assets/shaders/grass.wgsl`, `assets/shaders/grass_instanced.wgsl` | Supports `GrassRenderMode::Instanced` (default GPU instancing via `GrassInstanceGpu` with `@location(10) i_normal: vec3<f32>` currently hardcoded to `[0.0, 1.0, 0.0]` at `grass_instancing.rs:175` and unused in `grass_instanced.wgsl:83-85`) and per-entity `ExtendedMaterial<StandardMaterial, GrassWindExtension>`.                                                                                                                  |
| GLB & Landscape         | `src/game/systems/glb_model.rs`, `src/game/systems/glb_scene_loader.rs`, `src/domain/world/landscape.rs`                                         | `try_spawn_terrain_tree_as_landscape_mesh` (`map.rs:1954-2016`) matches `TreeType` against `LandscapeDefinition.tags` and spawns `.glb` scenes via `attach_glb_model` (`GlbHandleCache`), falling back to procedural `advanced_trees.rs` when no tag matches. `landscape_mesh_registry.ron` maps `LandscapeMeshId` (`11000..`) to `CreatureDefinition` wrapper `.ron` files that reference `.glb` paths via `glb_path`.                   |
| Camera & Config         | `src/game/systems/camera.rs` (lines 285-355), `src/sdk/game_config.rs` (lines 390-540), `src/bin/antares.rs` (lines 185-275)                     | `update_camera_system` hardcodes `camera_config.eye_height` (`1.5` in `campaigns/tutorial/config.ron`, `0.6` default). `antares.rs:194` sets `BEVY_ASSET_ROOT` to `campaign.root_path`, and `antares.rs:254-270` demonstrates UUID-backed internal asset injection (`ANTARES_TONEMAPPING_LUT_UUID`).                                                                                                                                      |
| Normal Map CLI & Crates | `src/bin/generate_normal_map.rs` (lines 1-199), `Cargo.toml` (lines 17-61)                                                                       | `Cargo.toml` already includes `bevy = "0.19"`, `bevy_egui = "0.41"`, `noise = "0.9"`, `image = "0.25"`, `clap = "4.6"`, and `bytemuck = "1"`. `generate_normal_map.rs` currently runs a hardcoded clamp-to-edge RGB Sobel pass only on `assets/textures/trees/bark.png` -> `bark_normal.png` without CLI flags, tiling wrap-around borders, or an RGBA8 roughness alpha channel.                                                          |

### Identified Issues

1. **Hard Tile Grid Seams & Entity Bloat**: Spawning individual `1.0x1.0`
   `Plane3d` tiles at `y = 0.0` (`src/game/systems/map.rs:2436-2448`) produces
   razor-sharp UV/color boundaries, thousands of separate floor entities
   (`4,096` entities on a `64x64` map), and disjoint `Cuboid` blocks for
   `TerrainMeshStyle::Mountain` (`map.rs:2335-2361`).
2. **Legacy Elevation Semantics Collision**: `TERRAIN_FOREST` (`13007`) has
   `mesh_style: Flat` with `height: 2.2` in `terrain.rs` and `terrain.ron`
   (legacy canopy/wall height), while `WallType::Normal` tiles store wall cuboid
   height (e.g., `Some(3.5)` in `data/test_campaign/data/maps/map_1.ron:33`) in
   `tile.visual.height`. Terrain elevation sampling must distinguish
   `TerrainMeshStyle` and `WallType` so forests and wall floors stay at ground
   level `0.0` and walkable `Flat` tiles read `tile.visual.y_offset` as their
   sole elevation override.
3. **Repetitive Texture Tiling & Missing Normal Maps**: Each `1x1` tile repeats
   `[0, 1]` UVs identically (`terrain_materials.rs:106-113`) with
   `normal_map_texture: None`, yielding flat plastic lighting and visible
   checkerboard repetition across grass, dirt, sand, stone, and snow.
4. **Campaign-Root Shader Resolution Hazard**: Because `src/bin/antares.rs:194`
   sets `BEVY_ASSET_ROOT` to `campaign.root_path`, loading new engine shaders
   via relative filesystem paths (`ShaderRef::Path("assets/shaders/...")`) would
   fail in `data/test_campaign` and user campaigns unless duplicated into every
   campaign folder. Engine terrain and water shaders must instead use fixed
   `Uuid`-backed `Handle<Shader>` assets populated via `include_str!` at plugin
   startup.
5. **Static Flat Water**: `TerrainMeshStyle::Water` (`map.rs:2299-2333`) renders
   an opaque, unmoving `StandardMaterial` quad at `y = 0.0` with no depression
   bed, normal-perturbed ripples, shore foam, or Fresnel translucency.
6. **Hardcoded `y = 0.0` Object & Grass Placement**: Instanced grass
   (`grass_instancing.rs:175` + `grass_instanced.wgsl:83-85`), per-entity grass
   (`advanced_grass.rs`), trees, shrubs, authored landscape props, event meshes,
   procedural furniture/signs/portals, locked doors, dropped items, actors, and
   the first-person camera (`camera.rs:304,316`) assume `y = 0.0`, causing
   floating or buried geometry once terrain has continuous relief.
7. **Live Campaign Missing Species Tags & Legacy Primitive Trees**:
   `campaigns/tutorial` already contains 14 `.glb`-backed landscape assets
   covering every `TreeType` species (`short_grizzled_oak_tree.glb`,
   `tall_grizzled_oak_tree.glb`, `pine_tree.glb`, `cypress_tree.glb`,
   `ancient_sequoia_tree.glb`, `birch_tree.glb`, `white_birch_tree.glb`,
   `willow_tree.glb`, `palm_tree.glb`, `dead_tree.glb`, `shrub.glb`, plus
   `acacia_tree.glb`, `maple_tree.glb`, and `pile_of_rocks.glb`), yet all 14
   entries in `campaigns/tutorial/data/landscape.ron` (lines 1-226) carry only
   `tags: ["imported"]` with zero species tags (`"oak"`, `"pine"`, `"birch"`,
   `"willow"`, `"palm"`, `"dead"`, `"shrub"`), causing runtime fallback to the
   3,926-line procedural `src/game/systems/advanced_trees.rs` sphere/cone
   generator. Meanwhile `data/test_campaign/data/landscape.ron` still points to
   multi-megabyte inline-RON meshes referencing `foliage_*.png` and lacks
   `Birch`, `Willow`, and multi-variant `.glb` fixtures.

---

## Implementation Phases

### Phase 1: Core Implementation - Continuous Subdivided Terrain Chunks and Height Sampler

#### 1.1 Foundation Work

1. **Create `src/game/systems/terrain_height.rs`** and export
   `pub mod terrain_height;` in `src/game/systems/mod.rs`:
   - Define constants:
     - `pub const DEFAULT_TERRAIN_SUBDIVISIONS: u32 = 4;`
     - `pub const MIN_TERRAIN_SUBDIVISIONS: u32 = 1;`
     - `pub const MAX_TERRAIN_SUBDIVISIONS: u32 = 8;`
     - `pub const WATER_BED_ELEVATION: f32 = -0.15;`
     - `pub const OUTDOOR_RELIEF_AMPLITUDE: f32 = 0.15;`
     - `pub const OUTDOOR_RELIEF_FREQUENCY: f64 = 0.18;`
     - `pub const MAX_VEGETATION_TILT_RADIANS: f32` equal to
       `20.0_f32 * std::f32::consts::PI / 180.0`
   - Define Bevy
     `#[derive(Resource, Clone, Debug)] pub struct TerrainHeightField` with
     fields:
     - `map_id: MapId`
     - `map_width: u32`
     - `map_height: u32`
     - `subdivisions: u32`
     - `grid_cols: usize` equal to `(map_width * subdivisions + 1) as usize`
     - `grid_rows: usize` equal to `(map_height * subdivisions + 1) as usize`
     - `heights: Vec<f32>` of length `grid_cols * grid_rows` in row-major
       `(gz * grid_cols + gx)` order.
   - Implement `Default` for `TerrainHeightField` returning a `1x1` zero-height
     grid (`map_id: 0`, `map_width: 1`, `map_height: 1`, `subdivisions: 1`,
     `grid_cols: 2`, `grid_rows: 2`, `heights: vec![0.0; 4]`) so systems
     querying `Option<Res<TerrainHeightField>>` or `Res<TerrainHeightField>`
     never panic before map load.
2. **Implement deterministic height synthesis in
   `TerrainHeightField::from_map`** with arguments
   `(map: &Map, terrain_db: &TerrainDatabase, subdivisions: u32) -> Self`:

   - Clamp `subdivisions` to
     `MIN_TERRAIN_SUBDIVISIONS..=MAX_TERRAIN_SUBDIVISIONS`.
   - Compute per-tile base ground elevation strictly by
     `(tile.wall_type, terrain_def.mesh_style)` so legacy `TERRAIN_FOREST`
     (`height: 2.2`) and wall cuboid `tile.visual.height` values never corrupt
     ground height, using `tile.visual.y_offset` as the sole elevation override
     on walkable `TerrainMeshStyle::Flat` tiles:

     | Tile Condition                                                               | Base Ground Elevation Rule                                                                                  | Vertex Relief & Profile Rule                                                                                                                                                                                                                          |
     | ---------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
     | `tile.wall_type != WallType::None` (`Normal`, `Torch`, `Door`)               | `0.0_f32` (ignore `tile.visual.height`, which defines wall cuboid height)                                   | Pin every grid vertex touched by any tile with `tile.wall_type != WallType::None` to `0.0_f32` (`is_wall_pinned = true`).                                                                                                                             |
     | `TerrainMeshStyle::Water` (with `WallType::None`)                            | `WATER_BED_ELEVATION` (`-0.15_f32`)                                                                         | Smooth depressed bed under `y = 0.0` water surface; pin shoreline boundary vertices shared with `Water` to `<= 0.0_f32`.                                                                                                                              |
     | `TerrainMeshStyle::Flat` (with `WallType::None`, including `TERRAIN_FOREST`) | `tile.visual.y_offset.unwrap_or(0.0_f32)` (`tile.visual.height` is never read on `Flat` tiles)              | Add deterministic `noise::Fbm::<noise::Perlin>` micro-relief (`seed = map.id as u32`, 3 octaves, frequency `OUTDOOR_RELIEF_FREQUENCY`, amplitude `OUTDOOR_RELIEF_AMPLITUDE` when `map.is_outdoor == true`, `0.0_f32` when `map.is_outdoor == false`). |
     | `TerrainMeshStyle::Mountain` (with `WallType::None`)                         | `0.0_f32` perimeter rising to `peak = tile.visual.height.unwrap_or(terrain_def.height)` (`3.0_f32` default) | Smooth radial cosine/smoothstep falloff `peak * smooth_peak(dist_from_tile_center)` plus deterministic `Fbm<Perlin>` ridge noise (`amplitude = 0.25 * peak` indoors/outdoors, `0.0` at pinned wall vertices).                                         |

   - For every shared grid vertex `(gx, gz)` at world position `wx` equal to
     `gx as f32 / subdivisions as f32` and `wz` equal to
     `gz as f32 / subdivisions as f32`, compute the continuous height by
     bilinearly/smoothly blending the 4 surrounding tile centers and applying
     the wall-pin mask (`height = 0.0` if any of the up to 4 incident tiles
     `[floor/ceil]` has `wall_type != WallType::None`).
   - Implement `pub fn vertex_height(&self, gx: usize, gz: usize) -> f32`,
     `pub fn sample(&self, world_x: f32, world_z: f32) -> f32` (clamped to
     `[0.0, map_width as f32]` x `[0.0, map_height as f32]` with bilinear
     interpolation across the `subdivisions` sub-grid), and
     `pub fn sample_normal(&self, world_x: f32, world_z: f32) -> Vec3` (central
     finite differences with step `delta = 1.0 / self.subdivisions as f32`,
     normalized `Vec3::new(-dh_dx, 1.0, -dh_dz).normalize()`).

#### 1.2 Add Foundation Functionality

1. **Create `src/game/systems/terrain_chunks.rs`** and export
   `pub mod terrain_chunks;` in `src/game/systems/mod.rs`:
   - Define `pub const TERRAIN_CHUNK_SIZE: u32 = 16;` (`16x16` logical tiles per
     chunk).
   - Define `pub struct TerrainChunk` deriving
     `Component, Clone, Copy, Debug, PartialEq, Eq, Hash` with fields
     `pub map_id: MapId`, `pub chunk_x: u32`, and `pub chunk_z: u32` in
     `src/game/components/terrain.rs` and re-export from
     `src/game/components/mod.rs`.
   - Implement `pub fn build_terrain_chunk_mesh` taking
     `height_field: &TerrainHeightField`, `map: &Map`,
     `terrain_db: &TerrainDatabase`, `chunk_x: u32`, and `chunk_z: u32`,
     returning `Mesh`:
     - Cover tile range
       `tx in (chunk_x * 16)..((chunk_x + 1) * 16).min(map.width)` and
       `tz in (chunk_z * 16)..((chunk_z + 1) * 16).min(map.height)`.
     - Emit a single `PrimitiveTopology::TriangleList` `Mesh`
       (`RenderAssetUsages::default()`) with
       `(tiles_w * subdivisions + 1) * (tiles_h * subdivisions + 1)` vertices so
       adjacent sub-quads and adjacent chunks share exact boundary vertex
       positions and normals with zero T-junctions or cracks
       (`|h_left - h_right| < 1e-6`).
     - Populate `Mesh::ATTRIBUTE_POSITION`
       (`[wx, height_field.vertex_height(gx, gz), wz]`),
       `Mesh::ATTRIBUTE_NORMAL`
       (`height_field.sample_normal(wx, wz).to_array()`), `Mesh::ATTRIBUTE_UV_0`
       (`[wx, wz]` world-space tile coordinates), `Mesh::ATTRIBUTE_COLOR`
       (bilinearly averaged `[r, g, b, 1.0]` from incident
       `TerrainDefinition.color` \* `tile.visual.color_tint` for Phase 1 visual
       parity before Phase 2 splatting), and `Indices::U32` with
       counter-clockwise upward-facing winding (`+Y`).
     - Call `mesh.generate_tangents()` (falling back cleanly with a
       `tracing::warn!` only if tangent generation returns `Err`, though
       monotonic `[wx, wz]` UVs guarantee valid tangents for Phase 3 normal
       mapping).
2. **Preserve `TileCoord` Invariant**:
   - Runtime ECS queries across all 12 `TileCoord` consumer modules
     (`events.rs`, `exploration_interact.rs`, `exploration_movement.rs`,
     `npc_combat_switch.rs`, `input.rs`, `dialogue.rs`, `facing.rs`,
     `advanced_grass.rs`, `dropped_item_visuals.rs`, `item_world_events.rs`,
     `procedural_meshes.rs`, `map.rs`) filter `TileCoord` exclusively alongside
     gameplay/prop markers (`NpcMarker`, `RecruitableVisualMarker`,
     `LockedDoorMarker`, `EventMeshMarker`, `LandscapeEntity`,
     `FacingComponent`, `GrassBlade`). Do not attach `TileCoord` to
     `TerrainChunk`, while preserving `TileCoord` on all walls, doors, events,
     props, grass, and actors.

#### 1.3 Integrate Foundation Work

1. **Extend `GraphicsConfig` in `src/sdk/game_config.rs` (around line 390)**:
   - Add `pub terrain_subdivisions: u32` annotated with
     `#[serde(default = "default_terrain_subdivisions")]` and helper
     `fn default_terrain_subdivisions() -> u32 { 4 }`.
   - Update `GraphicsConfig::default()` (`src/sdk/game_config.rs:423`) to set
     `terrain_subdivisions: 4`.
   - Update `GraphicsConfig::validate()` (`src/sdk/game_config.rs:437`) to
     return `Err(GameConfigError::InvalidGraphics(...))` when
     `!(1..=8).contains(&self.terrain_subdivisions)`.
   - Update all 13 explicit `GraphicsConfig { ... }` struct literals in
     `src/bin/antares.rs` (lines 629, 651, 675, 684, 696, 705, 718, 737) and
     `src/sdk/game_config.rs` (lines 1812, 1821, 1833, 2264, 2283), plus
     `GraphicsConfigResource` in `src/bin/antares.rs` (lines 228-231, 768) and
     `show_graphics_section` in `sdk/campaign_builder/src/config_editor.rs`
     (lines 394-505, adding an integer slider `1..=8` for
     `terrain_subdivisions`).
2. **Update Configuration Files**:
   - Add `terrain_subdivisions: 4` with explanatory comments to
     `campaigns/config.template.ron` (line 80), `campaigns/tutorial/config.ron`
     (line 8), and `data/test_campaign/config.ron` (line 8).
3. **Wire Chunk Spawning into `src/game/systems/map.rs`**:
   - Register `app.init_resource::<TerrainHeightField>()` in both
     `MapRenderingPlugin::build` (`map.rs:682`) and `MapManagerPlugin::build`
     (`map.rs:97`).
   - In `spawn_map` (called by both `spawn_map_system` at `map.rs:712` and
     `spawn_map_markers` at `map.rs:939`), read `terrain_subdivisions` via
     `global_state.0.config.graphics.terrain_subdivisions.clamp(1, 8)`,
     construct `height_field` via
     `TerrainHeightField::from_map(map, &content.0.terrain, subdivisions)`,
     spawn `ceil(map.width / 16) * ceil(map.height / 16)` entities tagged with
     `Mesh3d`, `MeshMaterial3d`, `Transform::IDENTITY`,
     `GlobalTransform::default()`, `Visibility::default()`, `MapEntity(map.id)`,
     and `TerrainChunk { map_id: map.id, chunk_x, chunk_z }`, and insert
     `commands.insert_resource(height_field)`.
   - Remove the legacy per-tile `Plane3d`/`Cuboid` spawns for
     `TerrainMeshStyle::Flat`, `TerrainMeshStyle::Mountain`, and
     `TerrainMeshStyle::Water` floor geometry in `src/game/systems/map.rs`
     (lines 2299-2362 and 2427-2450), while retaining all vegetation
     planning/spawning (`lines 2248-2298`, `2363-2425`) and `WallType` spawning
     (`lines 2452-2580`).
   - For `TerrainMeshStyle::Water` tiles in Phase 1 (prior to Phase 3's animated
     `WaterMaterial`), emit a per-chunk water surface quad mesh at `y = 0.0`
     covering only `Water` tiles using the cached `TERRAIN_WATER`
     `StandardMaterial` so water remains visible above the `-0.15` water bed.

#### 1.4 Testing Requirements

| Test Target                          | Test Function Name                                                     | Verification Assertion                                                                                                                                                                                |
| ------------------------------------ | ---------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/game/systems/terrain_height.rs` | `test_terrain_height_field_from_map_deterministic_across_runs`         | Two calls to `TerrainHeightField::from_map` with identical `Map` and `subdivisions = 4` produce byte-identical `heights` vectors.                                                                     |
| `src/game/systems/terrain_height.rs` | `test_terrain_height_field_indoor_and_forest_flat_stay_at_ground_zero` | Indoor map (`is_outdoor = false`) with `TERRAIN_GROUND` and `TERRAIN_FOREST` (`height: 2.2`) produces `0.0` across all vertices; outdoor `TERRAIN_FOREST` stays within `[-0.15, 0.15]` (never `2.2`). |
| `src/game/systems/terrain_height.rs` | `test_terrain_height_field_wall_tiles_pin_vertices_to_zero`            | Tiles with `WallType::Normal` (`visual.height = Some(3.5)`), `WallType::Torch`, and `WallType::Door` pin all 4 corner and edge sub-vertices of those tiles to `0.0`.                                  |
| `src/game/systems/terrain_height.rs` | `test_terrain_height_field_mountain_peak_and_water_bed`                | `TERRAIN_MOUNTAIN` tile center samples `> 2.0` while `TERRAIN_WATER` tile center samples `< -0.05`; `sample_normal` on flat region equals `Vec3::Y` within `1e-5`.                                    |
| `src/game/systems/terrain_chunks.rs` | `test_build_terrain_chunk_mesh_vertex_and_index_counts`                | A `16x16` chunk at `subdivisions = 4` emits `65 * 65 = 4,225` vertices, `64 * 64 * 6 = 24,576` indices, valid `ATTRIBUTE_NORMAL`, `ATTRIBUTE_UV_0`, and `ATTRIBUTE_TANGENT`.                          |
| `src/game/systems/terrain_chunks.rs` | `test_adjacent_terrain_chunks_share_seam_positions_and_normals`        | Boundary vertices at `x = 16.0` between chunk `(0, 0)` and chunk `(1, 0)` on a `32x16` outdoor map match in position and normal within `1e-6`.                                                        |
| `src/game/systems/map.rs`            | `test_spawn_map_emits_terrain_chunks_and_inserts_height_field`         | Spawning a `20x20` map from `data/test_campaign` produces `2 * 2 = 4` `TerrainChunk` entities tagged with `MapEntity(map.id)` and updates `Res<TerrainHeightField>` with `map_id == 1`.               |
| `src/sdk/game_config.rs`             | `test_graphics_config_terrain_subdivisions_validation`                 | `terrain_subdivisions` values `1`, `4`, `8` pass `validate()`, while `0` and `9` return `Err(GameConfigError::InvalidGraphics(_))`.                                                                   |

#### 1.5 Deliverables

- [x] `src/game/components/terrain.rs` created with `TerrainChunk` component and
      re-exported in `src/game/components/mod.rs` (completed)
- [x] `src/game/systems/terrain_height.rs` created with `TerrainHeightField`,
      deterministic `Fbm<Perlin>` outdoor synthesis, `WallType`/`Forest`
      elevation guards, `sample`, and `sample_normal` (completed)
- [x] `src/game/systems/terrain_chunks.rs` created with
      `TERRAIN_CHUNK_SIZE = 16` and `build_terrain_chunk_mesh` (including
      tangents) (completed)
- [x] `src/sdk/game_config.rs`, `src/bin/antares.rs`,
      `sdk/campaign_builder/src/config_editor.rs`,
      `campaigns/config.template.ron`, `campaigns/tutorial/config.ron`, and
      `data/test_campaign/config.ron` updated with `terrain_subdivisions: u32` (completed)
- [x] `src/game/systems/map.rs` (`MapRenderingPlugin`, `MapManagerPlugin`,
      `spawn_map_system`, `spawn_map_markers`, `spawn_map`) updated to spawn
      `TerrainChunk` meshes and insert `TerrainHeightField` (completed)
- [x] Unit and integration tests added for `TerrainHeightField`,
      `build_terrain_chunk_mesh`, chunk seam continuity, and `GraphicsConfig`
      validation (completed)
- [x] `docs/reference/architecture.md` and `docs/explanation/implementations.md`
      updated with Phase 1 module and config specifications (completed)
- [x] Deliverable checkboxes above marked `[x]` with `(completed)` and all 4
      quality gates passing (completed)

#### 1.6 Success Criteria

- `spawn_map` spawns `ceil(W / 16) * ceil(H / 16)` `TerrainChunk` entities (`4`
  chunk entities on a `20x20` map; `16` on a `64x64` map) instead of `W * H`
  per-tile floor entities.
- Adjacent `TerrainChunk` boundaries have zero positional or normal
  discontinuities (`< 1e-6`).
- `WallType::Normal`, `WallType::Torch`, and `WallType::Door` bases sit flush at
  `y = 0.0` with zero gaps, and `TERRAIN_FOREST` walkable floors remain at base
  elevation `0.0` instead of `2.2`.
- All existing tests in `src/game/systems/map.rs` and `tests/` pass under
  `cargo nextest run --all-features`.

---

### Phase 2: Feature Implementation - Terrain Splatting, Triplanar Cliffs, and Stochastic Anti-Tiling Shader

#### 2.1 Feature Work

1. **Extend `TerrainDefinition` in `src/domain/world/terrain.rs` (line 221)**:
   - Add `#[serde(default)] pub normal_texture_path: Option<String>` (default
     `None`).
   - Add `#[serde(default = "default_terrain_uv_scale")] pub uv_scale: f32`
     (`pub const DEFAULT_TERRAIN_UV_SCALE: f32 = 1.0;`,
     `fn default_terrain_uv_scale() -> f32 { DEFAULT_TERRAIN_UV_SCALE }`).
   - Update all 26 explicit `TerrainDefinition { ... }` struct literals across:
     - `src/domain/world/terrain.rs` (6 doctests at lines 30, 206, 268, 352,
       404, 497; 12 built-ins in `builtin_terrain_definitions` at lines 628-749;
       4 unit test literals at lines 770, 831, 1064, 1077)
     - `src/game/resources/terrain_material_cache.rs` (line 325)
     - `src/game/systems/input/exploration_movement.rs` (line 622)
     - `src/game/systems/vegetation_placement.rs` (line 838)
     - `src/sdk/cli/map_builder.rs` (line 796)
     - `sdk/campaign_builder/src/terrain_editor.rs` (lines 517, 946, 1128)
     - `sdk/campaign_builder/src/campaign_io.rs` (line 2064: normalize
       `normal_texture_path` via `terrain_editor::make_relative` alongside
       `texture_path`).
2. **Add SDK Terrain Validation in `src/sdk/validation.rs`**:
   - Add `CampaignValidationError::TerrainInvalid` with fields
     `terrain_id: crate::domain::types::TerrainId` and `message: String`,
     returning `Severity::Error` in `CampaignValidationError::severity()`
     (`src/sdk/validation.rs:325`).
   - Add `pub fn validate_terrains(&self) -> Vec<CampaignValidationError>` on
     `Validator` and call `errors.extend(self.validate_terrains());` inside
     `Validator::validate_all()` (`src/sdk/validation.rs:492`).
   - Enforce:
     - `def.uv_scale.is_finite() && def.uv_scale > 0.0 && def.uv_scale <= 32.0`
     - `def.roughness.is_finite() && (0.0..=1.0).contains(&def.roughness)`
     - When `!def.texture_path.is_empty()`,
       `validate_campaign_relative_path(Path::new("."), &def.texture_path)`
       succeeds
     - When `let Some(ref normal_path) = def.normal_texture_path`,
       `validate_campaign_relative_path(Path::new("."), normal_path)` succeeds.
3. **Create `src/game/systems/terrain_splat_material.rs`** and export
   `pub mod terrain_splat_material;` in `src/game/systems/mod.rs`:
   - Define `pub const TERRAIN_ATLAS_RESOLUTION: u32 = 512;` and
     `pub const MAX_TERRAIN_LAYERS: usize = 32;`.
   - Define fixed shader handle `pub const TERRAIN_SPLAT_SHADER_HANDLE` of type
     `Handle<Shader>` via
     `bevy::asset::uuid_handle!("9f31d2a4-6b18-4e72-9c41-8a50e3c1b201")` and
     helper `pub fn register_terrain_splat_shader(shaders: &mut Assets<Shader>)`
     inserting `Shader::from_wgsl` from
     `include_str!("../../../assets/shaders/terrain_splat.wgsl")` so shader
     loading never depends on `BEVY_ASSET_ROOT` campaign directories.
   - Define `pub type TerrainSplatMaterial` equal to
     `ExtendedMaterial<StandardMaterial, TerrainSplatExtension>`.
   - Define
     `#[derive(ShaderType, Clone, Copy, Debug)] pub struct TerrainSplatUniform`:
     - `map_size: Vec2` (`[map.width as f32, map.height as f32]`)
     - `layer_count: u32`
     - `splatting_enabled: u32` (`1` when
       `GraphicsConfig.terrain_splatting == true`, `0` when `false`)
     - `triplanar_sharpness: f32` (default `4.0`)
     - `triplanar_slope_cos: f32` (default `0.75`, threshold where
       `world_normal.y < 0.75` blends into triplanar cliff UVs)
     - `uv_scales: [Vec4; 8]` (32 packed `f32` `uv_scale` values, one per layer
       `0..32`)
     - `roughness_values: [Vec4; 8]` (32 packed `f32` `roughness` values, one
       per layer `0..32`).
   - Define `pub struct TerrainSplatExtension` deriving
     `Asset, AsBindGroup, Reflect, Debug, Clone` with Bevy `0.19` bindings
     (starting at `@binding(100)` so bindings do not collide with
     `StandardMaterial`):
     - `#[uniform(100)] pub params: TerrainSplatUniform`
     - `pub albedo_array: Handle<Image>` annotated with
       `#[texture(101, dimension = "2d_array")]` and `#[sampler(102)]`
       (`512x512xN` `Rgba8UnormSrgb` 2D array texture constructed via
       `Image::reinterpret_stacked_2d_as_array(layer_count)` with
       `ImageAddressMode::Repeat` and `ImageFilterMode::Linear`)
     - `pub normal_array: Handle<Image>` annotated with
       `#[texture(103, dimension = "2d_array")]` and `#[sampler(104)]`
       (`512x512xN` `Rgba8Unorm` linear 2D array texture; populated with neutral
       `[128, 128, 255, 230]` layers in Phase 2 and Sobel normal+roughness maps
       in Phase 3 so the bind-group layout stays stable across Phases 2 and 3)
     - `pub control_map: Handle<Image>` annotated with
       `#[texture(105, dimension = "2d", sample_type = "u_int")]`
       (`map.width x map.height` `TextureFormat::Rgba8Uint` unfilterable integer
       texture — NO sampler attached, read via `textureLoad` in WGSL)
     - `pub weight_map: Handle<Image>` annotated with
       `#[texture(106, dimension = "2d")]` and `#[sampler(107)]`
       (`(map.width * 2) x (map.height * 2)` `TextureFormat::Rgba8Unorm` linear
       texture storing normalized 4-layer blend weights `(w0, w1, w2, w3)`
       summing to `1.0`).
   - Implement `pub fn build_terrain_layer_atlas` taking
     `campaign_root: Option<&Path>` and `terrain_db: &TerrainDatabase`,
     returning `(TerrainLayerMapping, Image, Image)`:
     - Sort terrain definitions deterministically by `TerrainId` (up to
       `MAX_TERRAIN_LAYERS = 32`).
     - Decode each terrain's `texture_path` from
       `campaign_root.join(&def.texture_path)` (or repo fallback
       `Path::new(&def.texture_path)`), resizing to `512x512` if needed via
       `image::imageops::resize(..., FilterType::Lanczos3)`; if a file is absent
       (e.g., unit tests or `data/test_campaign` minimal fixtures), synthesize a
       `512x512` solid RGBA8 layer from `def.color` so headless tests never fail
       on disk I/O.
   - Implement `pub fn build_splat_control_and_weight_maps` taking `map: &Map`
     and `mapping: &TerrainLayerMapping`, returning `(Image, Image)`:
     - At each sub-texel `(sx, sy)` of the `2W x 2H` weight map, gather the 4
       nearest logical tile `TerrainId` layers `(NW, NE, SW, SE)`, assign their
       distinct layer indices into the tile's `Rgba8Uint` control texel
       `(id0, id1, id2, id3)`, and write bilinear weights `(w0, w1, w2, w3)`
       quantized to `u8` with `w0 + w1 + w2 + w3 == 255`.
4. **Create `assets/shaders/terrain_splat.wgsl`**:
   - Import `bevy_pbr::pbr_fragment::pbr_input_from_standard_material`,
     `bevy_pbr::pbr_functions::alpha_discard`,
     `bevy_pbr::pbr_functions::apply_pbr_lighting`,
     `bevy_pbr::pbr_functions::main_pass_post_lighting_processing`, and
     `bevy_pbr::forward_io::{VertexOutput, FragmentOutput}`.
   - Bind `params`, `albedo_array`, `albedo_sampler`, `normal_array`,
     `normal_sampler`, `control_map` (`texture_2d<u32>`), `weight_map`, and
     `weight_sampler` at `@group(#{MATERIAL_BIND_GROUP}) @binding(100..=107)`.
   - When `params.splatting_enabled == 0u`: fetch primary layer
     `let layer = textureLoad(control_map, tile_xy, 0).r;`, sample
     `albedo_array` at planar `in.world_position.xz * uv_scale(layer)`, set
     `pbr_input.material.base_color`, and pass through `apply_pbr_lighting`.
   - When `params.splatting_enabled == 1u`:
     - Fetch `ids = textureLoad(control_map, tile_xy, 0)` and bilinear
       `weights = textureSample(weight_map, weight_sampler, map_uv)`.
     - Apply dual-cell stochastic hash UV de-tiling (`sample_stochastic_layer`)
       using explicit gradients `dpdx(uv)` / `dpdy(uv)` (`textureSampleGrad`) so
       mipmap selection never exhibits cell-boundary seams.
     - Compute triplanar blend factor `cliff_factor` using `smoothstep` from
       `params.triplanar_slope_cos` to `params.triplanar_slope_cos - 0.25` on
       `abs(in.world_normal.y)`; when `cliff_factor > 0.001`, blend planar XZ
       sample with triplanar XY/ZY projections weighted by
       `pow(abs(in.world_normal), vec3<f32>(params.triplanar_sharpness))`.

#### 2.2 Integrate Feature

1. **Register Material & Plugin Resources**:
   - In `src/bin/antares.rs`, register
     `MaterialPlugin::<TerrainSplatMaterial>::default()` after `DefaultPlugins`.
   - In `MapRenderingPlugin::build` (`src/game/systems/map.rs:682`) and
     `MapManagerPlugin::build` (`src/game/systems/map.rs:97`), call
     `app.init_asset::<Shader>().init_asset::<TerrainSplatMaterial>()` and
     populate `TERRAIN_SPLAT_SHADER_HANDLE` via `register_terrain_splat_shader`.
2. **Assign `TerrainSplatMaterial` to `TerrainChunk` Entities in
   `src/game/systems/map.rs`**:
   - Build or reuse cached array textures (`TerrainSplatAtlasCache` resource
     keyed by `TerrainDatabase` terrain IDs) plus per-map
     `(control_map, weight_map)` images, create one
     `Handle<TerrainSplatMaterial>` for the active map with base
     `StandardMaterial` fields `base_color: Color::WHITE`,
     `perceptual_roughness: 0.85`, and `reflectance: 0.2`, and attach
     `MeshMaterial3d(splat_material_handle.clone())` to every `TerrainChunk`
     entity.
   - Keep `TerrainMaterialCache` (`src/game/systems/terrain_materials.rs`)
     intact so `WallType::Normal` cuboids (`src/game/systems/map.rs:2490-2505`)
     continue inheriting darkened per-terrain diffuse textures.
3. **Extend Campaign Builder Terrain Editor in
   `sdk/campaign_builder/src/terrain_editor.rs`**:
   - Add an optional `normal_texture_path` row with text input, `Browse...` file
     dialog button (normalized via `make_relative`), and `Clear` button, plus a
     `DragValue` / `Slider` (`0.0625..=32.0`) for `uv_scale`.

#### 2.3 Configuration Updates

1. **Extend `GraphicsConfig` in `src/sdk/game_config.rs`**:
   - Add
     `#[serde(default = "default_terrain_splatting")] pub terrain_splatting: bool`
     (`fn default_terrain_splatting() -> bool { true }`, `Default` = `true`).
   - Update all 13 `GraphicsConfig` struct literals in `src/bin/antares.rs` and
     `src/sdk/game_config.rs`, `GraphicsConfigResource` in `src/bin/antares.rs`,
     and `show_graphics_section` in `sdk/campaign_builder/src/config_editor.rs`
     (checkbox `"Enable Terrain Splatting & Anti-Tiling"`).
   - Add `terrain_splatting: true` to `campaigns/config.template.ron`,
     `campaigns/tutorial/config.ron`, and `data/test_campaign/config.ron`.
2. **Set Default `uv_scale` Values**:
   - In `builtin_terrain_definitions()` (`src/domain/world/terrain.rs`),
     `campaigns/tutorial/data/terrain.ron`, and
     `data/test_campaign/data/terrain.ron`, set `uv_scale: 0.5` on `Mountain`
     (`13008`), `0.75` on `Grass` (`13001`), `Forest` (`13007`), `Sand` (`13101`
     in tutorial / `13009` built-in), and `Snow` (`13103` in tutorial / `13010`
     built-in), and `1.0` on all remaining terrains.

#### 2.4 Testing Requirements

| Test Target                                  | Test Function Name                                                          | Verification Assertion                                                                                                                                                                           |
| -------------------------------------------- | --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `src/game/systems/terrain_splat_material.rs` | `test_build_splat_control_and_weight_maps_weights_sum_to_255`               | Across a `4x4` multi-terrain map (`Grass`, `Dirt`, `Stone`, `Mountain`), every texel in `weight_map` has `r + g + b + a == 255` and every layer index in `control_map` is `< layer_count`.       |
| `src/game/systems/terrain_splat_material.rs` | `test_build_terrain_layer_atlas_synthesizes_fallback_when_png_missing`      | Building the layer atlas against `data/test_campaign` produces valid `512x512xN` `D2Array` albedo and normal `Image` assets with `texture_descriptor.size.depth_or_array_layers == layer_count`. |
| `src/game/systems/terrain_splat_material.rs` | `test_terrain_splat_wgsl_parses_cleanly`                                    | `TERRAIN_SPLAT_SHADER_HANDLE` source loads via `Shader::from_wgsl` and passes WGSL structural checks (all `@binding(100..=107)` declarations match `TerrainSplatExtension`).                     |
| `src/domain/world/terrain.rs`                | `test_terrain_definition_ron_backward_compat_defaults_normal_and_uv_scale`  | Deserializing legacy `TerrainDefinition` RON without `normal_texture_path` or `uv_scale` yields `normal_texture_path == None` and `uv_scale == 1.0`.                                             |
| `src/sdk/validation.rs`                      | `test_validate_terrains_rejects_invalid_uv_scale_and_traversal_normal_path` | `uv_scale = 0.0`, `uv_scale = 64.0`, and `normal_texture_path = Some("../escape.png")` emit `CampaignValidationError::TerrainInvalid` with `Severity::Error`.                                    |
| `sdk/campaign_builder/src/terrain_editor.rs` | `test_terrain_editor_preserves_normal_texture_path_and_uv_scale`            | Editing a terrain entry in `TerrainEditorState` round-trips `normal_texture_path` and `uv_scale` without data loss.                                                                              |

#### 2.5 Deliverables

- [x] `TerrainDefinition` extended with `normal_texture_path: Option<String>`
      and `uv_scale: f32` across all 26 struct literal sites and RON data files (completed)
- [x] `CampaignValidationError::TerrainInvalid` and
      `Validator::validate_terrains` implemented in `src/sdk/validation.rs` (completed)
- [x] `src/game/systems/terrain_splat_material.rs` created with
      `TerrainSplatMaterial`, `TerrainSplatExtension`, `TerrainSplatUniform`,
      `TERRAIN_SPLAT_SHADER_HANDLE`, 2D array texture builder, and
      control/weight map generator (completed)
- [x] `assets/shaders/terrain_splat.wgsl` created with 4-layer splat blending,
      `splatting_enabled` toggle, dual-cell stochastic UV de-tiling
      (`textureSampleGrad`), and triplanar cliff projection (completed)
- [x] `GraphicsConfig.terrain_splatting: bool` wired through
      `src/sdk/game_config.rs`, `src/bin/antares.rs`,
      `sdk/campaign_builder/src/config_editor.rs`, and all `config.ron` files (completed)
- [x] `sdk/campaign_builder/src/terrain_editor.rs` and
      `sdk/campaign_builder/src/campaign_io.rs` updated for
      `normal_texture_path` and `uv_scale` (completed)
- [x] Automated tests added for control/weight map invariants, array texture
      fallback, RON backward compatibility, and SDK terrain validation (completed)
- [x] `docs/reference/architecture.md` and `docs/explanation/implementations.md`
      updated with Phase 2 specifications (completed)
- [x] Deliverable checkboxes above marked `[x]` with `(completed)` and all 4
      quality gates passing (completed)

#### 2.6 Success Criteria

- `TerrainChunk` entities render with smooth multi-terrain transitions across
  tile boundaries when `terrain_splatting == true` and cleanly fall back to
  per-tile planar layer lookup when `terrain_splatting == false`.
- Steep mountain faces (`|normal.y| < 0.75`) project rock textures via triplanar
  world-space UVs without vertical UV stretching.
- `WallType::Normal` walls continue inheriting darkened terrain textures from
  `TerrainMaterialCache` (`test_normal_wall_material_inherits_terrain_texture`
  passes).
- All quality gates pass with zero warnings.

---

### Phase 3: Feature Implementation - Normal Maps, Roughness Channels, and Animated Water Shader

#### 3.1 Feature Work

1. **Implement Reusable Sobel Normal-Map Generator in `src/sdk/normal_map.rs`**
   and export `pub mod normal_map;` in `src/sdk/mod.rs`:
   - Define `#[derive(Debug, Error)] pub enum NormalMapError`
     (`Io(#[from] std::io::Error)`, `Image(#[from] image::ImageError)`,
     `InvalidStrength(f32)`).
   - Define `#[derive(Clone, Copy, Debug)] pub struct NormalMapConfig` with
     fields `pub strength: f32`, `pub wrap_edges: bool`, and
     `pub roughness_from_variance: bool` (`Default`: `strength = 2.5`,
     `wrap_edges = true`, `roughness_from_variance = true`).
   - Implement `pub fn generate_normal_roughness_map` taking
     `albedo: &image::RgbaImage`, `base_roughness: f32`, and
     `config: NormalMapConfig`, returning
     `Result<image::RgbaImage, NormalMapError>`:
     - Convert each texel to perceptual luminance
       `L = 0.2126 * r + 0.7152 * g + 0.0722 * b` in `[0.0, 1.0]`.
     - Sample `3x3` neighborhood with modulo wrap-around (`(x + w - 1) % w`)
       when `config.wrap_edges == true` so tiling terrain textures have zero
       normal seams across `0..512` borders.
     - Compute `3x3` Sobel derivatives
       `dx = (tr + 2*mr + br) - (tl + 2*ml + bl)` and
       `dy = (bl + 2*bc + br) - (tl + 2*tc + tr)`.
     - Construct tangent-space normal
       `n = Vec3::new(-dx * config.strength, -dy * config.strength, 1.0).normalize()`,
       encoding `R = ((n.x * 0.5 + 0.5) * 255.0).round() as u8`,
       `G = ((n.y * 0.5 + 0.5) * 255.0).round() as u8`,
       `B = ((n.z * 0.5 + 0.5) * 255.0).round() as u8` (`+Z` > 128).
     - Encode per-texel roughness into `A` (`0..=255`) centered on
       `base_roughness` modulated by `3x3` local luminance variance
       (`(base_roughness + variance * 0.25).clamp(0.04, 1.0)`).
2. **Upgrade `src/bin/generate_normal_map.rs` CLI**:
   - Refactor the hardcoded bark-only clamp-to-edge RGB generator
     (`src/bin/generate_normal_map.rs:52-199`) to call
     `antares::sdk::normal_map` with `clap::Parser` options:
     - Single-file mode:
       `--input <PATH> --output <PATH> [--strength <F32>] [--roughness <F32>]`
     - Batch directory mode: `--terrain-dir <DIR> [--strength <F32>]` generating
       wrap-around `RGBA8` `<stem>_n.png` files for every non-`_n.png` diffuse
       PNG in `<DIR>`.
   - Execute `generate-normal-map --terrain-dir` against BOTH
     `assets/textures/terrain` AND `campaigns/tutorial/assets/textures/terrain`
     to produce all 12 `512x512` normal+roughness PNGs (`ground_n.png`,
     `grass_n.png`, `water_n.png`, `lava_n.png`, `swamp_n.png`, `stone_n.png`,
     `dirt_n.png`, `forest_floor_n.png`, `mountain_n.png`, `sand_n.png`,
     `ice_n.png`, `snow_n.png`) in both directories.
3. **Create `src/game/systems/water_material.rs` and
   `assets/shaders/water.wgsl`**:
   - Export `pub mod water_material;` in `src/game/systems/mod.rs` and define
     `pub struct WaterChunk` deriving
     `Component, Clone, Copy, Debug, PartialEq, Eq, Hash` with fields
     `pub map_id: MapId`, `pub chunk_x: u32`, and `pub chunk_z: u32` in
     `src/game/components/terrain.rs`.
   - Define fixed shader handle `pub const WATER_SHADER_HANDLE: Handle<Shader>`
     via `bevy::asset::uuid_handle!("4c82e7b1-3d09-4a65-8f12-7b61d4e2c302")` and
     `pub fn register_water_shader(shaders: &mut Assets<Shader>)` via
     `include_str!("../../../assets/shaders/water.wgsl")`.
   - Define `pub type WaterMaterial` equal to
     `ExtendedMaterial<StandardMaterial, WaterExtension>` with
     `#[derive(ShaderType, Clone, Copy, Debug)] pub struct WaterUniform`:
     - `shallow_color: LinearRgba` (default `[0.08, 0.36, 0.48, 0.72]`)
     - `deep_color: LinearRgba` (default `[0.02, 0.11, 0.26, 0.92]`)
     - `foam_color: LinearRgba` (default `[0.88, 0.94, 0.98, 0.95]`)
     - `wave_speed: Vec2` (default `[0.06, 0.04]`)
     - `wave_scale: Vec2` (default `[1.8, 3.1]`)
     - `foam_threshold: f32` (default `0.22`)
     - `fresnel_power: f32` (default `4.0`).
   - Define `pub struct WaterExtension` deriving
     `Asset, AsBindGroup, Reflect, Debug, Clone` with:
     - `#[uniform(100)] pub params: WaterUniform`
     - `pub water_normal_map: Handle<Image>` annotated with
       `#[texture(101, dimension = "2d")]` and `#[sampler(102)]` (`water_n.png`
       with `ImageAddressMode::Repeat`, falling back to a procedural `64x64`
       ripple normal `Image` when `water_n.png` is absent in headless tests).
   - Configure the base `StandardMaterial` of `WaterMaterial` with
     `alpha_mode: AlphaMode::Blend`, `perceptual_roughness: 0.08`, and
     `reflectance: 0.5`.
   - In `assets/shaders/water.wgsl`: import
     `bevy_pbr::mesh_view_bindings::globals` for `globals.time`, scroll two
     counter-directional normal-map UV layers
     (`uv * wave_scale.x + globals.time * wave_speed`,
     `uv * wave_scale.y - globals.time * wave_speed.yx * 0.8`), perturb
     `pbr_input.N`, blend `shallow_color` and `deep_color` with Schlick Fresnel
     `pow(1.0 - saturate(dot(N, V)), params.fresnel_power)`, and add shoreline
     foam from vertex-color `ATTRIBUTE_COLOR.a` (`shore_proximity` in
     `[0.0, 1.0]` computed from distance to non-water neighbor tiles in
     `build_water_chunk_mesh`).

#### 3.2 Integrate Feature

1. **Activate Normal & Roughness Sampling in `terrain_splat_material.rs` and
   `assets/shaders/terrain_splat.wgsl`**:
   - In `build_terrain_layer_atlas`, load each terrain's `normal_texture_path`
     into `normal_array` (`Rgba8Unorm` linear sRGB-off format!), falling back to
     neutral `[128, 128, 255, (def.roughness * 255.0) as u8]` when
     `normal_texture_path` is `None` or missing on disk.
   - In `assets/shaders/terrain_splat.wgsl`, unpack tangent-space normals
     `n_ts = normalize(vec3<f32>(tex_n.xy * 2.0 - 1.0, tex_n.z * 2.0 - 1.0))`
     per blended layer, transform via the vertex tangent/bitangent/normal
     (`TBN`) matrix (using Whiteout/UDN world-normal blending on triplanar cliff
     faces), assign `pbr_input.N`, and assign
     `pbr_input.material.perceptual_roughness` from `tex_n.a`.
   - Also update `src/game/systems/terrain_materials.rs` (`lines 80-115`) to
     attach `normal_map_texture` when `def.normal_texture_path` is `Some`, so
     `WallType::Normal` walls inheriting materials from `TerrainMaterialCache`
     gain normal-mapped stone/brick relief as well.
2. **Spawn `WaterChunk` Entities in `src/game/systems/map.rs`**:
   - Register `MaterialPlugin::<WaterMaterial>::default()` in
     `src/bin/antares.rs`, and call `app.init_asset::<WaterMaterial>()` +
     `register_water_shader` in `MapRenderingPlugin::build` and
     `MapManagerPlugin::build`.
   - Replace Phase 1's temporary `StandardMaterial` water quad with
     `build_water_chunk_mesh(map, chunk_x, chunk_z, subdivisions)`
     (`src/game/systems/terrain_chunks.rs`) emitting subdivided `y = 0.0` quads
     only for `TerrainMeshStyle::Water` tiles in each `16x16` chunk, encoding
     shoreline proximity (`1.0` at edges bordering non-water tiles, `0.0` in
     interior water) in `ATTRIBUTE_COLOR.a`, and spawning `Mesh3d`,
     `MeshMaterial3d(water_material)`, `Transform::IDENTITY`,
     `GlobalTransform::default()`, `Visibility::default()`, `MapEntity(map.id)`,
     and `WaterChunk { map_id: map.id, chunk_x, chunk_z }`.

#### 3.3 Configuration Updates

1. **Populate `normal_texture_path` Across Built-in and Campaign Terrain Data**:
   - Update `builtin_terrain_definitions()` in `src/domain/world/terrain.rs`
     (lines 628-760) so all 12 built-in terrains point `normal_texture_path` to
     `Some("assets/textures/terrain/<stem>_n.png".to_string())`.
   - Update all 13 entries in `campaigns/tutorial/data/terrain.ron` (lines
     1-145, including `id: 13100` `"Ashvale Stone"` ->
     `Some("assets/textures/terrain/stone_n.png")`) with `normal_texture_path`
     so `ContentDatabase::load_campaign` merging (`src/sdk/database.rs:1087`)
     does not overwrite built-in normal paths with `None`.
   - Keep `data/test_campaign/data/terrain.ron` tested with at least 2 entries
     carrying `normal_texture_path: Some("assets/textures/terrain/grass_n.png")`
     and `Some("assets/textures/terrain/stone_n.png")` (backed by `2x2` or
     `64x64` fixture PNGs under `data/test_campaign/assets/textures/terrain/` or
     fallback synthesis).

#### 3.4 Testing Requirements

| Test Target                             | Test Function Name                                                      | Verification Assertion                                                                                                                                          |
| --------------------------------------- | ----------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/sdk/normal_map.rs`                 | `test_sobel_normal_map_flat_input_produces_neutral_up_normal`           | Uniform grey `64x64` input produces `[128, 128, 255]` (`+-1` rounding) at every pixel.                                                                          |
| `src/sdk/normal_map.rs`                 | `test_sobel_normal_map_horizontal_step_tilts_x_and_wraps_seamlessly`    | Horizontal luminance ramp produces non-zero `n.x` tilt (`R != 128`) and wrap-around border pixels match interior gradient sign.                                 |
| `tests/terrain_normal_map_spec_test.rs` | `test_committed_terrain_normal_maps_exist_and_have_valid_dimensions`    | All 12 `assets/textures/terrain/*_n.png` files exist, are `512x512` `RGBA8`, and have mean blue channel `> 200` (valid `+Z` tangent normals).                   |
| `src/game/systems/water_material.rs`    | `test_water_wgsl_parses_and_water_chunk_spawns_only_when_water_present` | `WATER_SHADER_HANDLE` parses via `Shader::from_wgsl`; a map with `TERRAIN_WATER` spawns `WaterChunk` entities while a dry map spawns `0` `WaterChunk` entities. |

#### 3.5 Deliverables

- [x] `src/sdk/normal_map.rs` created with `generate_normal_roughness_map`,
      `NormalMapConfig`, and `NormalMapError`, exported in `src/sdk/mod.rs` (completed)
- [x] `src/bin/generate_normal_map.rs` upgraded to CLI with `--input`/`--output`
      and `--terrain-dir` batch mode (completed)
- [x] All 12 `512x512` `*_n.png` normal+roughness textures generated in both
      `assets/textures/terrain/` and
      `campaigns/tutorial/assets/textures/terrain/` (completed)
- [x] `normal_texture_path` populated in `src/domain/world/terrain.rs`
      (`builtin_terrain_definitions`), `campaigns/tutorial/data/terrain.ron`,
      and `data/test_campaign/data/terrain.ron` (completed)
- [x] `assets/shaders/terrain_splat.wgsl`,
      `src/game/systems/terrain_splat_material.rs`, and
      `src/game/systems/terrain_materials.rs` updated to sample tangent-space
      normals and per-texel roughness (completed)
- [x] `src/game/systems/water_material.rs`, `WaterChunk` component,
      `build_water_chunk_mesh`, and `assets/shaders/water.wgsl` created and
      wired into `src/bin/antares.rs` and `src/game/systems/map.rs` (completed)
- [x] Unit and integration tests (`src/sdk/normal_map.rs`,
      `tests/terrain_normal_map_spec_test.rs`,
      `src/game/systems/water_material.rs`) added (completed)
- [x] `docs/reference/architecture.md` and `docs/explanation/implementations.md`
      updated with Phase 3 specifications (completed)
- [x] Deliverable checkboxes above marked `[x]` with `(completed)` and all 4
      quality gates passing (completed)

#### 3.6 Success Criteria

- Directional sun/moon and point-light illumination produces visible
  micro-surface normal relief and varied specular roughness across terrain
  chunks and stone walls.
- `TerrainMeshStyle::Water` chunks animate dual-wave normal ripples, shoreline
  foam, and Fresnel alpha blending at `y = 0.0` over the `-0.15` depressed
  terrain bed.
- All 12 committed `*_n.png` textures pass automated specification tests and all
  4 quality gates pass.

---

### Phase 4: Feature Implementation - Ground-Height Snapping for Vegetation, Props, Items, Actors, and Camera

#### 4.1 Feature Work

1. **Add Surface-Normal Alignment Helper in
   `src/game/systems/terrain_height.rs`**:
   - Implement `pub fn clamped_surface_tilt_quat` taking `surface_normal: Vec3`
     and `max_tilt_radians: f32`, returning `Quat`, and
     `pub fn clamped_surface_normal` taking `surface_normal: Vec3` and
     `max_tilt_radians: f32`, returning `Vec3`:
     - Compute `raw_tilt` via
       `Quat::from_rotation_arc(Vec3::Y, surface_normal.normalize_or(Vec3::Y))`.
     - Clamp rotation angle to `max_tilt_radians` (`MAX_VEGETATION_TILT_RADIANS`
       = `20.0` degrees for grass/shrubs; `8.0` degrees for trees so trunks
       remain upright on slopes; `0.0` degrees for walls, doors, furniture,
       signs, portals, and billboard actors).
2. **Snap Both Instanced AND Per-Entity Grass to `TerrainHeightField`**:
   - In `src/game/systems/advanced_grass.rs`
     (`spawn_grass_on_tile_with_exclusions` and
     `build_grass_instance_batches_system`) and
     `src/game/systems/grass_instancing.rs` (`InstanceData`, lines 166-180):
     - Pass `&TerrainHeightField` when generating grass blades; at each blade
       world `(wx, wz)`, sample `ground_y = height_field.sample(wx, wz)` and
       `tilted_normal` via `clamped_surface_normal` using
       `height_field.sample_normal(wx, wz)` and `MAX_VEGETATION_TILT_RADIANS`.
     - Set per-entity `Transform.translation.y = ground_y` and compose
       `clamped_surface_tilt_quat * Quat::from_rotation_y(yaw)`.
     - Set instanced `InstanceData.position.y = ground_y` and
       `InstanceData.normal = tilted_normal.to_array()`.
   - Update `assets/shaders/grass_instanced.wgsl` (lines 80-100) AND its
     campaign copies (`campaigns/tutorial/assets/shaders/grass_instanced.wgsl`,
     `campaigns/testing_gltf/assets/shaders/grass_instanced.wgsl`) — or migrate
     `GrassInstancedMaterial` to a fixed `Uuid`-backed `Handle<Shader>` via
     `include_str!` — so the vertex shader rotates local blade vertices onto the
     `@location(10) i_normal` orthonormal basis before adding `instance_pos` and
     wind sway.
3. **Snap Every World Spawn Site and Camera System to `TerrainHeightField`**:

   | Module & File Path                                                                                         | Function / System Symbol                                                                             | Exact Ground-Height Formula                                                                                                                                                                                                                               |
   | ---------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `src/game/systems/map.rs` (lines 1850-1910)                                                                | `landscape_root_transform` & `spawn_imported_landscape_mesh`                                         | `y = height_field.sample(wx, wz) + placement.y_offset.unwrap_or(0.0) + ground_lift`                                                                                                                                                                       |
   | `src/game/systems/map.rs` (lines 1954-2016)                                                                | `try_spawn_terrain_tree_as_landscape_mesh`                                                           | `y = height_field.sample(wx, wz) + tile.visual.y_offset.unwrap_or(0.0) + ground_lift`                                                                                                                                                                     |
   | `src/game/systems/map.rs` (lines 2030-2110)                                                                | `spawn_imported_furniture_mesh`                                                                      | `y = height_field.sample(wx, wz) + ground_lift`                                                                                                                                                                                                           |
   | `src/game/systems/map.rs` (lines 2120-2215)                                                                | `spawn_event_meshes` (`EventMeshMarker`)                                                             | `y = height_field.sample(wx, wz) + ground_lift`                                                                                                                                                                                                           |
   | `src/game/systems/map.rs` (lines 2720-2815)                                                                | NPC `CreatureVisual` & fallback `spawn_actor_sprite`                                                 | `CreatureVisual`: `y = height_field.sample(wx, wz)`; `ActorSprite` (`1.0x2.0` quad): `y = height_field.sample(wx, wz) + 1.0` (or existing sprite center lift above ground)                                                                                |
   | `src/game/systems/map.rs` (lines 2848-2974) & `src/game/systems/procedural_meshes.rs`                      | `spawn_sign`, `spawn_portal`, `spawn_furniture`                                                      | Add `ground_y = height_field.sample(wx, wz)` to root entity `Transform.translation.y`                                                                                                                                                                     |
   | `src/game/systems/map.rs` (lines 2990-3210)                                                                | `Encounter` `CreatureVisual`, `RecruitableCharacter` (`CreatureVisual` & sprite), `LockedDoorMarker` | Add `ground_y = height_field.sample(wx, wz)` to entity base `y`                                                                                                                                                                                           |
   | `src/game/systems/dropped_item_visuals.rs` (line 125) & `src/game/systems/item_world_events.rs` (line 475) | `spawn_dropped_item_marker` & `spawn_dropped_items_system` (`ItemDroppedEvent`)                      | Query `Option<Res<TerrainHeightField>>`; place item mesh/quad at `ground_y + item_half_height` (`ground_y = height_field.map_or(0.0, \|hf\| hf.sample(wx, wz))`)                                                                                          |
   | `src/game/systems/camera.rs` (lines 285-355)                                                               | `update_camera_system`                                                                               | Query `Option<Res<TerrainHeightField>>`; compute `ground_y = height_field.as_deref().map_or(0.0, \|hf\| hf.sample(camera_x, camera_z))`; set camera `y = ground_y + camera_config.eye_height` and point-light `y = ground_y + camera_config.light_height` |

#### 4.2 Integrate Feature

1. **Thread `&TerrainHeightField` Through `spawn_map` Helpers and Update Direct
   Test Call Sites**:
   - Pass `&height_field` constructed at the top of `spawn_map` into
     `spawn_landscape_placements`, `spawn_event_meshes`,
     `try_spawn_terrain_tree_as_landscape_mesh`,
     `spawn_imported_furniture_mesh`, procedural prop helpers, and actor/item
     spawners.
   - Update direct unit-test call sites in `src/game/systems/map.rs`
     (`line 5007` `landscape_root_transform`, `line 5248`
     `test_spawn_map_applies_transform_to_imported_fixture_landscape_entities`
     asserting `oak_transform.translation.y` matches
     `height_field.sample(6.5, 6.5)`, `line 8001`
     `spawn_imported_furniture_mesh`, `line 8052`
     `spawn_imported_landscape_mesh`, and `line 8128` `spawn_event_meshes`).
2. **Verify `mouse_input.rs` Ray-Pick Plane Compatibility**:
   - Inspect `src/game/systems/mouse_input.rs` (`ray_plane_y0_intersection`):
     for walkable `Flat` tiles (`relief in [-0.15, 0.15]`), verify ray-pick tile
     selection accuracy or refine with a 2-step heightfield secant refinement
     against `Option<Res<TerrainHeightField>>` so clicking elevated outdoor
     tiles selects the exact logical `Position`.

#### 4.3 Configuration Updates

- No new RON schema fields are required; `CameraConfig.eye_height` and
  `CameraConfig.light_height` in `config.ron`, `LandscapePlacement.y_offset`,
  `TileVisualMetadata.y_offset`, and `CreatureDefinition.glb_y_offset`
  automatically become relative to
  `TerrainHeightField::sample(world_x, world_z)` instead of world `y = 0.0`.

#### 4.4 Testing Requirements

| Test Target                          | Test Function Name                                               | Verification Assertion                                                                                                                                                                                                                     |
| ------------------------------------ | ---------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `src/game/systems/terrain_height.rs` | `test_clamped_surface_tilt_quat_caps_steep_slope_at_max_angle`   | A `60.0`-degree cliff normal rotated by `clamped_surface_tilt_quat(..., 20.0_f32.to_radians())` tilts `Vec3::Y` by `20.0 +- 0.05` degrees in the downslope direction.                                                                      |
| `src/game/systems/advanced_grass.rs` | `test_grass_blades_and_instances_snap_to_height_field_elevation` | Both per-entity `GrassBlade` `Transform.translation.y` and instanced `InstanceData.position[1]` equal `height_field.sample(wx, wz)` within `1e-5` on an elevated outdoor tile, and `InstanceData.normal` matches `clamped_surface_normal`. |
| `src/game/systems/map.rs`            | `test_landscape_furniture_and_actors_snap_to_elevated_terrain`   | Authored `LandscapePlacement`, `Furniture`, `NpcPlacement`, and `DroppedItem` on a tile with `y_offset: Some(0.8)` spawn at `ground_y + lift` instead of `0.0`.                                                                            |
| `src/game/systems/camera.rs`         | `test_camera_and_light_track_terrain_height_field`               | Moving party position across tiles with ground heights `0.0` and `0.6` updates `Camera3d` `Transform.translation.y` to `0.0 + eye_height` and `0.6 + eye_height`.                                                                          |

#### 4.5 Deliverables

- [x] `clamped_surface_tilt_quat` and `clamped_surface_normal` implemented in
      `src/game/systems/terrain_height.rs` (completed)
- [x] Instanced grass (`src/game/systems/grass_instancing.rs`,
      `assets/shaders/grass_instanced.wgsl` + campaign shader copies) and
      per-entity grass (`src/game/systems/advanced_grass.rs`) updated for
      ground-height snapping and capped normal tilt (completed)
- [x] All landscape, event-mesh, procedural prop, actor, and dropped-item spawn
      paths (`src/game/systems/map.rs`, `src/game/systems/procedural_meshes.rs`,
      `src/game/systems/dropped_item_visuals.rs`,
      `src/game/systems/item_world_events.rs`) snapped to `TerrainHeightField` (completed)
- [x] `update_camera_system` in `src/game/systems/camera.rs` (and optional
      click-ray refinement in `src/game/systems/mouse_input.rs`) updated to
      track `TerrainHeightField` (completed)
- [x] Unit and integration tests added for tilt clamping, instanced/entity grass
      height snapping, prop/actor/item ground lift, and camera height tracking (completed)
- [x] `docs/explanation/implementations.md` updated with Phase 4 summary (completed)
- [x] Deliverable checkboxes above marked `[x]` with `(completed)` and all 4
      quality gates passing (completed)

#### 4.6 Success Criteria

- Zero floating or buried grass blades (in both `Instanced` and per-entity
  modes), trees, shrubs, rocks, furniture, signs, portals, doors, dropped items,
  or NPC/monster visuals on undulating outdoor maps.
- First-person camera eye height and torch/party point light smoothly follow
  ground elevation without clipping into hills.
- All existing and new tests pass under `cargo nextest run --all-features`.

---

### Phase 5: Feature Implementation - Multi-Variant GLB Landscape Assets and Primitive Tree Deletion

#### 5.1 Feature Work

1. **Delete Legacy Procedural Primitive Tree Generator, Foliage Stamp CLI, and
   Obsolete Tests/Specs**:
   - Delete `src/game/systems/advanced_trees.rs` (`3,926` lines).
   - Delete `src/bin/generate_foliage_textures.rs` (`574` lines) and remove the
     `[[bin]] name = "generate-foliage-textures"` target from `Cargo.toml`
     (`lines 54-56`).
   - Delete `tests/advanced_trees_integration_test.rs`,
     `tests/foliage_rendering_test.rs`, and
     `tests/foliage_texture_spec_test.rs`.
   - Delete legacy procedural foliage/bark PNGs (`assets/textures/trees/` and
     `campaigns/tutorial/assets/textures/trees/`) and obsolete root inline-RON
     tree meshes
     (`assets/meshes/{brush,dead_tree,oak_tree_short,palm_tree,pine_tree}.ron`)
     once `data/test_campaign` inline-RON landscape meshes are migrated to
     `.glb` wrappers in Section 5.3.
   - Remove `pub mod advanced_trees;` from `src/game/systems/mod.rs` (`line 6`).
   - Remove `super::advanced_trees::tree_lod_switching_system` registration from
     `MapRenderingPlugin::build` (`src/game/systems/map.rs:692`), remove
     `rendered_tree_type_from_domain` (`src/game/systems/map.rs:73-82`), and
     remove `spawn_tree`, `spawn_tree_with_metadata`, `spawn_tree_with_offset`,
     `spawn_shrub`, `spawn_shrub_with_metadata`, `spawn_shrub_with_offset`,
     `ProceduralMeshCache::get_or_create_tree_mesh_pair`, unused
     `tree_bark_material` / `tree_foliage_materials` /
     `tree_foliage_material_variants` cache fields and `TREE_BARK_*` /
     `TREE_FOLIAGE_TEXTURE_*` / `foliage_texture_path` helpers, and their unit
     tests from `src/game/systems/procedural_meshes.rs` (`lines 142-148`,
     `285-475`, `925-1478`, `4270-4420`, `4710-4755`) and
     `src/game/systems/map.rs` (`lines 3695-3735`).
   - Remove legacy `SDK-TEX-03..=09` procedural tree/foliage PNG checks
     (`TreeTextureSpec`, `TreeTextureValidationIssue`,
     `required_tree_texture_specs`, `validate_tree_texture_assets`,
     `"assets/textures/trees"` in `ENGINE_ASSET_DIRS`, and their unit tests)
     from `sdk/campaign_builder/src/asset_manager.rs` (`lines 370-520`,
     `602-648`, `681`, `1807-1935`, `2046`, `3068-3200`) and
     `sdk/campaign_builder/src/campaign_io.rs` (`lines 2733`, `3734-3756`) so
     Campaign Builder never flags `.glb`-only campaigns for missing
     `foliage_*.png` or `bark.png` files.
2. **Implement Deterministic Multi-Variant `.glb` Landscape Spawning for All
   `TreeType` Species in `src/game/systems/map.rs`**:
   - Replace `try_spawn_terrain_tree_as_landscape_mesh`
     (`src/game/systems/map.rs:1954-2016`) with
     `spawn_terrain_vegetation_as_landscape_mesh` accepting
     `domain::world::TreeType` directly (`Oak`, `Pine`, `Birch`, `Willow`,
     `Dead`, `Shrub`, `Palm`).
   - Resolve all `LandscapeDefinition` candidates whose `tags` match the species
     tag (`"oak"`, `"pine"`, `"birch"`, `"willow"`, `"dead"`, `"shrub"`,
     `"palm"`, case-insensitive) — with a secondary case-insensitive word-token
     fallback on `LandscapeDefinition.name` if no entry carries an explicit
     species tag — sorted deterministically by `LandscapeId`.
   - Select variant index deterministically via
     `splitmix64_hash(map_id, pos.x, pos.y, sub_index, species_discriminant)`
     modulo `candidates.len()` (cleanly handling `candidates.len() == 1` as well
     as `candidates.len() >= 2` so species with a single `.glb` spawn that
     `.glb` with per-instance yaw/scale/tilt variation, while species with
     multiple `.glb` entries automatically diversify across all registered
     variants).
   - Apply deterministic per-instance visual jitter:
     - Yaw rotation: `tile.visual.rotation_y` if `Some`, otherwise deterministic
       `0.0..360.0` degrees from hash bits `16..32`.
     - Uniform scale:
       `definition.default_scale * tile.visual.scale.unwrap_or(1.0) * jitter_scale`
       where `jitter_scale` is in `[0.85, 1.18]` from hash bits `32..48`.
     - Subtle trunk tilt: `clamped_surface_tilt_quat` on
       `height_field.sample_normal(wx, wz)` capped to `8.0_f32.to_radians()` for
       trees and `20.0_f32.to_radians()` for `TreeType::Shrub`.
   - If a custom user campaign defines zero matching `LandscapeDefinition`
     entries for a species, emit a rate-limited `tracing::warn!` once per
     `(map_id, species)` and skip spawning (never fall back to procedural
     primitive spheres or cones).
3. **Follow the 3-Tier `.glb` Landscape Registry Architecture**:
   - Enforced by `ContentDatabase` (`src/sdk/database.rs:998-1053`):
     1. `data/landscape.ron`: `LandscapeDefinition` entries (`id`, `name`,
        `category`, `tags: ["imported", "<species>"]`, `mesh_id: Some(110XX)`).
     2. `data/landscape_mesh_registry.ron`: `LandscapeMeshRegistryEntry` entries
        mapping `id: 110XX` ->
        `filepath: "assets/meshes/landscape/.../<variant>.ron"`.
     3. `assets/meshes/landscape/.../<variant>.ron`: `CreatureDefinition`
        wrapper RON files with `meshes: []`, `mesh_transforms: []`,
        `glb_path: Some("assets/meshes/landscape/.../<variant>.glb")`,
        `glb_y_offset`, `scale`, `glb_yaw`, and `glb_axis_scale`.

#### 5.2 Integrate Feature

1. **Wire All `spawn_map` Vegetation Paths Exclusively to
   `spawn_terrain_vegetation_as_landscape_mesh`**:
   - Update both the explicit `tile.visual.tree_type` branch
     (`src/game/systems/map.rs:2248-2298`) and the `TerrainVegetation::Forest` /
     understory shrub loop (`src/game/systems/map.rs:2363-2405`) to call
     `spawn_terrain_vegetation_as_landscape_mesh` directly for primary trees and
     understory `TreeType::Shrub` anchors from `TileVegetationPlan`.
   - Ensure all spawned entities carry `LandscapeEntity`,
     `LandscapeRenderHints`, `MapEntity(map.id)`, and `TileCoord(pos)`, reusing
     cached `Handle<WorldAsset>` scene handles through `GlbHandleCache`.

#### 5.3 Configuration Updates

1. **Update `data/test_campaign/` Self-Contained Fixture (Mandatory Per
   `AGENTS.md` Rule 5)**:
   - Replace the 5 legacy inline-RON landscape meshes in
     `data/test_campaign/assets/meshes/landscape/{brush,dead_tree,oak_tree_short,palm_tree,pine_tree}.ron`
     (`~41 MB` of inline vertex arrays referencing `foliage_*.png` and
     `bark.png`) with 14 lightweight valid binary glTF 2.0 `.glb` mesh fixtures
     under `data/test_campaign/assets/meshes/landscape/` (modeled after
     `data/test_campaign/assets/meshes/test_triangle.glb`, `~600-900` bytes each
     with embedded solid-color PBR materials), thin `.ron` wrappers
     (`meshes: []`, `glb_path: Some(...)`),
     `data/test_campaign/data/landscape_mesh_registry.ron` entries, and
     `data/test_campaign/data/landscape.ron` definitions (also removing emojis
     from `icon` fields) so every one of the 7 `TreeType` species (`oak`,
     `pine`, `birch`, `willow`, `dead`, `shrub`, `palm`) resolves to `>= 2`
     distinct `.glb`-backed `LandscapeDefinition` entries (`14` entries total)
     for automated multi-variant selection tests.
2. **Tag Existing `.glb` Landscape Entries in
   `campaigns/tutorial/data/landscape.ron` (Zero New Blender `.glb` Files
   Required)**:
   - Keep the 14 existing `.glb` assets and `.ron` wrappers in
     `campaigns/tutorial/assets/meshes/landscape/` untouched and add explicit
     species tags to `campaigns/tutorial/data/landscape.ron`:
     - `"oak"`: `id: 8` `Short Grizzled Oak Tree` (`11007`), `id: 13`
       `Tall Grizzled Oak Tree` (`11010`), plus `id: 15` `Maple Tree` (`11009`)
       or keep `Maple`/`Acacia` as authored broadleaf trees (`2`+ oak variants)
     - `"pine"`: `id: 2` `Pine Tree` (`11001`), `id: 9` `Giant Sequoia Tree`
       (`11008`), `id: 14` `Cypress Tree` (`11012`) (`3` conifer variants)
     - `"birch"`: `id: 4` `Birch Tree` (`11003`), `id: 12` `White Birch Tree`
       (`11011`) (`2` birch variants)
     - `"willow"`: `id: 16` `Willow Tree` (`11013`) (`1` existing `.glb`)
     - `"palm"`: `id: 3` `Palm Tree` (`11002`) (`1` existing `.glb`)
     - `"dead"`: `id: 5` `Dead Tree` (`11004`) (`1` existing `.glb`)
     - `"shrub"`: `id: 6` `Shrub` (`11005`) (`1` existing `.glb`).
   - Any additional `.glb` variants exported from Blender in the future can be
     dropped in via `glb-migrate` and tagged with the species name with zero
     engine changes.

#### 5.4 Testing Requirements

| Test Target                               | Test Function Name                                                            | Verification Assertion                                                                                                                                                                                     |
| ----------------------------------------- | ----------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/game/systems/map.rs`                 | `test_all_seven_tree_types_resolve_to_multiple_glb_variants_in_test_campaign` | Loading `data/test_campaign` via `ContentDatabase::load_campaign` finds `>= 2` `LandscapeDefinition` entries with valid registered `.glb`-backed `mesh_id` values for each of the 7 `TreeType` variants.   |
| `src/game/systems/map.rs`                 | `test_forest_tiles_spawn_varied_deterministic_landscape_entities`             | Spawning a `6x6` `TERRAIN_FOREST` map twice with `data/test_campaign` produces identical `(LandscapeId, LandscapeMeshId, Transform)` tuples per tile while selecting both variant IDs across the 36 tiles. |
| `src/game/systems/map.rs`                 | `test_single_candidate_species_spawns_with_deterministic_transform_jitter`    | When a species has exactly `1` matching `LandscapeDefinition`, tiles still spawn that `.glb` variant with deterministic per-tile yaw, scale (`[0.85, 1.18]`), and slope-clamped trunk tilt.                |
| `src/game/systems/map.rs`                 | `test_missing_species_definition_logs_warning_and_spawns_zero_primitives`     | With an empty `ContentDatabase::new()`, a `TERRAIN_FOREST` tile spawns `0` primitive fallback tree meshes and does not panic.                                                                              |
| `tests/visual_quality_validation_test.rs` | `test_test_campaign_landscape_glb_registry_integrity`                         | Every `LandscapeDefinition` in `data/test_campaign/data/landscape.ron` resolves through `landscape_mesh_registry.ron` to an existing `.glb` file on disk under `data/test_campaign/`.                      |

#### 5.5 Deliverables

- [x] `src/game/systems/advanced_trees.rs`,
      `src/bin/generate_foliage_textures.rs` (plus `Cargo.toml` `[[bin]]`
      entry), `tests/advanced_trees_integration_test.rs`,
      `tests/foliage_rendering_test.rs`, `tests/foliage_texture_spec_test.rs`,
      legacy `assets/textures/trees/` &
      `campaigns/tutorial/assets/textures/trees/` PNGs, and legacy root
      `assets/meshes/{brush,dead_tree,oak_tree_short,palm_tree,pine_tree}.ron`
      deleted (completed)
- [x] Dead procedural tree/foliage cache code removed from
      `src/game/systems/mod.rs`, `src/game/systems/map.rs`, and
      `src/game/systems/procedural_meshes.rs`, and legacy `SDK-TEX-03..=09` tree
      PNG checks retired from `sdk/campaign_builder/src/asset_manager.rs` and
      `sdk/campaign_builder/src/campaign_io.rs` (completed)
- [x] `spawn_terrain_vegetation_as_landscape_mesh` implemented in
      `src/game/systems/map.rs` with deterministic multi-variant selection (`1`
      or `N` candidates), yaw/scale jitter, and slope-clamped trunk tilt (completed)
- [x] `data/test_campaign/assets/meshes/landscape/`,
      `data/test_campaign/data/landscape_mesh_registry.ron`, and
      `data/test_campaign/data/landscape.ron` migrated from inline-RON meshes to
      `14` lightweight `.glb`-backed fixtures (`2` variants for each of the 7
      `TreeType` species) (completed)
- [x] `campaigns/tutorial/data/landscape.ron` updated with explicit species tags
      (`"oak"`, `"pine"`, `"birch"`, `"willow"`, `"palm"`, `"dead"`, `"shrub"`)
      mapping all 7 `TreeType` species onto the 14 existing tutorial `.glb`
      landscape assets (completed)
- [x] Automated tests added for 7-species multi-variant `.glb` resolution,
      single-candidate jitter, deterministic variant diversity, `GlbHandleCache`
      reuse, and empty-DB graceful skip (completed)
- [x] `docs/reference/architecture.md`,
      `docs/reference/campaign_content_format.md`,
      `docs/explanation/modding_guide.md`, `sdk/campaign_builder/README.md`, and
      `docs/explanation/implementations.md` updated to remove
      `advanced_trees.rs` / `textures/trees/` and document the `.glb`-only
      vegetation pipeline (completed)
- [x] Deliverable checkboxes above marked `[x]` with `(completed)` and all 4
      quality gates passing (completed)

#### 5.6 Success Criteria

- `src/game/systems/advanced_trees.rs`, `src/bin/generate_foliage_textures.rs`,
  `tests/advanced_trees_integration_test.rs`, `tests/foliage_rendering_test.rs`,
  and `tests/foliage_texture_spec_test.rs` no longer exist, and zero references
  to `advanced_trees` or `foliage_*.png` remain in `src/`, `sdk/`, or `tests/`.
- Every `TreeType` (`Oak`, `Pine`, `Birch`, `Willow`, `Dead`, `Shrub`, `Palm`)
  spawns deterministic `.glb` models in both `data/test_campaign` (`>= 2`
  variants per species) and `campaigns/tutorial` (using the existing 14 Blender
  `.glb` models) without primitive sphere/cone fallbacks.
- All four quality gates (`cargo fmt --all`,
  `cargo check --all-targets --all-features`,
  `cargo clippy --all-targets --all-features -- -D warnings`,
  `cargo nextest run --all-features`) pass with zero errors and zero warnings.
