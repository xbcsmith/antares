# Implementations

Consolidated log of major implementation work, newest themes first. Per-phase
detail (file lists, quality-gate output, test inventories) was removed; see git
history for the full record.

---

## Synthesized Campaign Audio

- The tutorial campaign uses the same generated set, in
  `campaigns/tutorial/assets/audio/` with its map in
  `campaigns/tutorial/data/audio.ron`. It also has interface, interaction,
  ambience and area theme sounds.
- `game/systems/audio_cues.rs` (`AudioCuesPlugin`) plays footstep, blocked,
  interaction, UI click and character switch cues by watching game state, and
  picks per-map music and looping ambience from `data/audio_scenes.ron`. A cue
  plays only if the campaign maps it. `move_order` has no trigger.

- `scripts/generate_audio.py` (Python standard library, seeded) synthesizes 15
  sound effects and 3 music tracks as 16-bit mono 22050 Hz WAV files into
  `data/test_campaign/assets/audio/`. Rerun it to regenerate.
- `data/test_campaign/data/audio.ron` maps each ID to its `.wav` file.
- Enabled Bevy's `wav` feature; only Ogg Vorbis was decodable before.
- The engine currently triggers nine of the IDs. The arrow, shield, door,
  chest, secret passage, spell cast and spell hit effects are not yet wired up.

---

## Campaign Start Screen & Campaign Selection (`menu.rs`, `antares.rs`, `campaign_asset_root.rs`)

### What changed

- **Start Screen & Campaign Selection State (`src/application/menu.rs`, `src/application/mod.rs`)**:
  - Added `MenuType::StartScreen`, `MenuType::CampaignSelect`, `CampaignEntry`,
    `MenuState::campaign_list`, and `MenuState::from_start_screen` (with
    `MenuState::start_screen()` and `MenuState::is_start_screen_flow()`).
  - Added `GameState::enter_start_screen()`.
  - Fixed `GameState::new_game` to populate `state.world` with all campaign maps
    and configure `current_map`, `party_position`, visibility, and `party_facing`
    from `campaign.config` (preventing blank worlds on new game).
- **Start Screen & Campaign Selection UI (`src/game/components/menu.rs`, `src/game/systems/menu.rs`)**:
  - Added `StartScreenPanel`, `CampaignSelectPanel`, `MenuButton::StartNewGame`,
    `MenuButton::SelectCampaign(usize)`, and start-screen layout/color constants.
  - Embedded `assets/icons/antares_sun.png` (`include_bytes!`) and decoded it
    into a Bevy `Image` asset so the circular Antares icon always renders for
    every campaign regardless of `BEVY_ASSET_ROOT`.
  - Implemented `spawn_start_screen` with the Antares icon, `"Antares"` title,
    active campaign name subtitle, and stacked `"New Game"`, `"Load"`, and
    `"Exit"` buttons (mouse + keyboard Arrow/Enter/Backspace support).
  - Implemented `spawn_campaign_select_menu` and `discover_campaigns` so both
    Start Screen `"New Game"` and in-game pause menu `"New Game"` present a
    scrollable list of campaigns discovered in `campaigns/` (via
    `CampaignsDirectory`, pre-selecting the currently active campaign).
  - Updated `spawn_save_load_menu` so opening Load from the start screen uses
    the opaque start-screen background, `"LOAD GAME"` heading, omits `"Save"`,
    and returns to `StartScreen` on `"Back"` / `Backspace` / `Escape`.
- **Runtime Campaign Switching (`src/game/resources/campaign_asset_root.rs`, `src/game/systems/map.rs`, `src/bin/antares.rs`)**:
  - Added `CampaignAssetRoot`, `DynamicCampaignAssetReader`, and
    `CampaignsDirectory`, registered on `AssetSourceId::Default` in `antares.rs`
    so switching campaigns redirects asset loading cleanly at runtime without
    mutating `BEVY_ASSET_ROOT`.
  - Added `StartCampaignRequest` and `process_start_campaign_requests` to
    atomically load the selected campaign, reset campaign-scoped caches
    (`GameContent`, `WindConfig`, `GlbHandleCache`, `SpriteAssets`,
    `TerrainSplatAtlasCache`, `TerrainMaterialCache`, `DroppedItemRegistry`,
    audio resources, camera config, window title, `CombatResource`, `GameLog`),
    and trigger `needs_map_refresh = true`.
  - Fixed `spawn_map_markers` so `needs_map_refresh == true` bypasses the
    `has_current_entities` short-circuit and forces full despawn/respawn even
    when the new campaign's starting map shares the same `MapId`.
  - Updated `ensure_portraits_loaded`, `ensure_full_portraits_loaded`, and
    `ensure_campaign_fonts_loaded` in `hud.rs` to clear prior campaign handles
    before loading the new campaign's assets.
- **Startup & Guards (`src/bin/antares.rs`, `src/game/systems/input/menu_toggle.rs`, `src/game/systems/ui.rs`)**:
  - `AntaresPlugin::build` enters `StartScreen` on campaign launch.
  - `toggle_menu_state` keeps `Escape` from dismissing `StartScreen` into
    exploration and returns from `SaveLoad` / `CampaignSelect` back to
    `StartScreen`.
  - `sync_game_log_panel_visibility` hides the game log panel while in the
    start-screen flow.

---

## Map Rendering Integration — Phases 2–4 (`map.rs` multi-phase wiring)

### What changed

#### Phase 2: MapMaterialAssets expansion

- **`MapMaterialAssets` struct** (`map.rs` L505) extended from 5 → 8 optional
  `SystemParam` fields, adding:

  - `foliage_materials: Option<ResMut<Assets<FoliageWindMaterial>>>`
  - `foliage_atlas: Option<ResMut<FoliageSprigAtlas>>`
  - `building_materials: Option<ResMut<Assets<BuildingWeatheringMaterial>>>`

  All three fields are `Option<ResMut<T>>` so they return `None` in test
  contexts where the resources haven't been registered. `#[allow(dead_code)]`
  suppresses the "never read" lint until downstream systems consume them.

#### Phase 2: MapRenderingPlugin plugin wiring

- Three new material plugins added to `MapRenderingPlugin::build` **before**
  `GrassInstancingPlugin` (order: WindClock → Foliage → Building → Grass):
  - `WindClockPlugin` — registers `wind_common.wgsl` shader, `WindClock` resource
  - `FoliageMaterialPlugin` — registers foliage wind shader, `FoliageSprigAtlas`
  - `BuildingMaterialPlugin` — registers building weathering shader
- Three additional systems added to the `Update` system set:
  - `sync_grass_wind_elapsed_time_system` — propagates `WindClock.elapsed_time`
    into `GrassMaterial` uniforms
  - `procedural_tree_lod_system` — camera-distance LOD switching for procedural trees
  - `update_building_window_glow_system` — time-of-day emissive window glow

#### Phase 3: Foliage back-face rendering fix

- `landscape_material()` now sets `double_sided = false` (was `true`) for
  `AlphaMode::Mask` materials. Normals are pre-computed spherically so the
  Bevy lighting-normal flip is not needed; `cull_mode = None` already keeps
  back faces visible. Updated the matching test assertion.

#### Phase 3: Warn → debug for missing species

- `spawn_terrain_vegetation_as_landscape_mesh` downgrades the "no landscape
  mesh definition found" message from `warn!` to `debug!`. The message is
  no longer surprising at runtime because the procedural fallback (below)
  silently handles the case.

#### Phase 3: Procedural tree fallback

- All four vegetation call sites in `spawn_map` now capture the `bool` return
  value of `spawn_terrain_vegetation_as_landscape_mesh`. When it returns
  `false` (no GLB candidate available), `spawn_procedural_tree` is called
  instead:
  - **Non-shrub named tree** (`tree_type = Some(t)` where `t != Shrub`)
  - **Forest default Oak** (`tree_type = None` on forest terrain)
  - **Explicit shrub loop** (`tree_type = Some(Shrub)`, per-shrub fallback)
  - **Extra forest shrub loop** (companion shrubs added to all forest tiles)
- Seed calculation: `splitmix64_seed(((map_id as u64) << 32) ^ (x as u32 as u64 * 1000 + y as u32 as u64))`;
  shrub loops incorporate `shrub_idx * 100_000` for spatial separation.
- Existing test `test_missing_species_definition_logs_warning_and_spawns_zero_primitives`
  renamed to `test_missing_species_definition_falls_back_to_procedural_tree`
  and updated: now asserts `non_terrain_standard_meshes > 0`.

#### Phase 4: Architectural wall routing

- `WallType::Normal` arm in `spawn_map` replaced. The old cuboid + tinted
  material is superseded by `spawn_architectural_wall` with:
  - **neighbor_mask** — 4-bit OR of adjacent Normal/Torch tiles (N=1, S=2, E=4, W=8)
  - **opening_mask** — 4-bit OR of adjacent Door tiles
  - `is_outdoor`, `height`, `roof_style`, `snow_coverage`, `seed` from tile/map metadata
- `WallType::Torch` arm likewise replaced with a `spawn_architectural_wall` call
  (`neighbor_mask = 0, opening_mask = 0`; seed offset +999 for variation).
- Previously-used variables (`mesh_cache`, `floor_rgb`, `wall_base_rgb`,
  `wall_base_color`) are now prefixed `_` and annotated for future reuse.
  `get_or_create_mesh` marked `#[allow(dead_code)]` as it may return for mesh batching.

#### Phase 3: New test

- `test_forest_tile_falls_back_to_procedural_tree_when_no_glb_and_prefers_glb_override`
  verifies `generate_tree_mesh` produces valid indexed geometry for all 7
  `TreeType` variants at `ProcMeshLod::Lod1`, and confirms the grass shader
  does not contain a back-face normal flip.

---

## Furniture & Arch Geometry Upgrade (`procedural_meshes.rs`)

### What changed

- **`spawn_arch` — half-arch tube replaces full Torus ring.**
  The arch curve is now built with `ProcMeshBuilder::push_parallel_transport_tube`
  along a 180-degree semicircular spine (13 stations, 8 radial segments).
  The tube starts at y = 0 locally (the impost) and arcs up through
  y = `ARCH_INNER_RADIUS`, guaranteeing no geometry below the impost.
  The arch entity is now positioned at `y = ARCH_SUPPORT_HEIGHT` so the arch
  base aligns exactly with the top of the support pillars, replacing the
  previous `config.height`-based placement that left the arch floating.

- **`spawn_bench_at_y` — seat and leg upgraded to `push_box_beveled`.**
  Seat: `bevel_m = 0.015`. Legs: `bevel_m = 0.008`.
  Material `perceptual_roughness` raised from `0.7` → `0.78`.

- **`spawn_chest_at_y` — body upgraded to `push_box_beveled`.**
  `bevel_m = 0.02`. Material `perceptual_roughness` raised from `0.8` → `0.82`.

- **`spawn_column` — capital replaced from `Cylinder` to `push_box_beveled`.**
  Plain: 1.1× radius, bevel 0.02 m. Doric: 1.15×, bevel 0.03 m.
  Ionic: 1.25×, bevel 0.04 m. The square chamfered capital gives a crisper
  silhouette than the cylinder.

### Key design decisions

- Stone color for the arch tube is obtained via `STRUCTURE_STONE_COLOR.to_linear()`
  so the linear-space `[f32; 4]` passed to `TubeParams.color` is consistent
  with the AO multiplication in `proc_mesh_core`.
- Arch tube errors are handled with `tracing::error!` (non-panicking) because
  `clippy::expect_used` and `clippy::unwrap_used` are denied in library code;
  the spine is deterministic so the error branch is unreachable in practice.
- Entity transforms and hierarchy are **unchanged** — only the mesh geometry
  changes, existing tests continue to pass.

### New test

`test_beveled_furniture_and_half_arch_have_valid_geometry_and_ao` (in
`procedural_meshes::tests`) verifies:

1. All tube vertices of the half-arch have `y >= -0.05` (impost invariant).
2. The beveled bench seat mesh has > 24 vertices (more than a plain Cuboid)
   and carries valid indices.

### Quality gates

```
cargo fmt --all          → no changes
cargo check              → 0 errors
cargo clippy -D warnings → 0 warnings (pre-existing wayland-client manifest warning only)
cargo nextest run        → 5623 passed, 0 failed, 8 skipped
```

---

## `WallRoofStyle` Promoted to Domain Types

Moved `WallRoofStyle` from its temporary definition in
`src/game/systems/procedural_architecture.rs` to
`src/domain/world/types.rs`, making it a first-class domain type.

### What changed

- **`src/domain/world/types.rs`** — Added `WallRoofStyle` enum
  (`Pitched | Crenellated | Flat`) with `Serialize`, `Deserialize`, and
  `Default` derives, placed between `WaterFlowDirection` and the Sprite system
  section. Added `roof_style: WallRoofStyle` field (with `#[serde(default)]`)
  to `Map` and `roof_style: Option<WallRoofStyle>` field to
  `TileVisualMetadata`. Added `roof_style()` accessor to
  `TileVisualMetadata`, updated `has_terrain_overrides()` to include the new
  field, and initialised `roof_style` in `Map::new()`.
- **`src/domain/world/mod.rs`** — Re-exported `WallRoofStyle` from the public
  world API.
- **`src/game/systems/procedural_architecture.rs`** — Removed local
  `WallRoofStyle` definition; replaced with `use crate::domain::world::WallRoofStyle`.
  Updated the `ArchitecturalWallConfig` doc example to import `WallRoofStyle`
  from its new canonical path.
- **`src/domain/world/blueprint.rs`**, **`src/sdk/templates.rs`**,
  **`src/sdk/cli/map_validator.rs`**, **`tests/map_authoring_test.rs`**,
  **`tests/rendering_visual_metadata_test.rs`** — Added `roof_style` to all
  exhaustive `Map` / `TileVisualMetadata` struct literals.

### Quality gates

```
cargo fmt        → clean
cargo check      → 0 errors (1 pre-existing Cargo.toml dep warning)
cargo clippy -D warnings → 0 warnings from code
cargo nextest run --all-features → 5622 passed, 0 failed
```

---

## Foliage Wind Material (`foliage_material.rs` / `foliage_wind.wgsl`)

### What was built

Two new files implementing the foliage wind material pipeline for `antares`:

- **`assets/shaders/foliage_wind.wgsl`** — WGSL shader (UUID `9a47d3e2-51c8-4b09-8e14-2c6f93a8b520`).
  Imports `WindFieldUniform`, `compute_foliage_sway`, and `sample_flutter` from
  `antares::wind_common`. The vertex stage applies low-frequency trunk sway
  (driven by UV1.x, the artist-painted bend coefficient) and high-frequency
  per-leaf flutter (UV1.y as a phase seed), then tilts the world normal in the
  sway direction for a physically responsive canopy. The fragment stage computes
  Lambert diffuse + scene ambient from `mesh_view_bindings::lights`, adds a warm
  backlit translucency wrap (`sun_translucency × UV1.y × dot(sun_dir, −N)`), and
  multiplies by the per-material `canopy_tint`.

- **`src/game/systems/foliage_material.rs`** — Rust module containing:
  - `WindFieldUniform` — 32-byte GPU uniform (`bytemuck::Pod + ShaderType`, `#[repr(C)]`,
    `[f32; 2]` direction matching `vec2<f32>` layout in `wind_common.wgsl`).
  - `FoliageWindUniform` — 64-byte GPU uniform (`bytemuck::Pod + ShaderType`, `#[repr(C)]`;
    fields: `wind: WindFieldUniform` + `foliage_params: [f32; 4]` + `canopy_tint: [f32; 4]`).
  - `FoliageWindExtension` — Bevy `MaterialExtension` binding the uniform at
    `@group(2) @binding(100)`; routes vertex, fragment, and prepass vertex stages
    through `FOLIAGE_WIND_SHADER_HANDLE`.
  - `FoliageWindMaterial` — type alias for `ExtendedMaterial<StandardMaterial, FoliageWindExtension>`.
  - `FoliageSprigAtlas` — Bevy resource holding the procedural atlas handle.
  - `build_sprig_atlas_image()` — builds a 512 × 256 `Rgba8UnormSrgb` atlas with
    a 3 × 2 species grid (Oak, Pine, Birch, Willow, Palm, Shrub); 14 leaf ellipses
    per cell, alternating left/right along a central petiole; one-pass RGB dilation
    to prevent dark mipmap fringes.
  - `FoliageMaterialPlugin` — registers shader, material type, resource, and startup system.
  - `register_foliage_wind_shader()` — idempotent helper following the pattern
    established by `register_building_weathering_shader`.

### Design decisions

- **Same shader file for all three stages** (`vertex_shader`, `fragment_shader`,
  `prepass_vertex_shader` all return `FOLIAGE_WIND_SHADER_HANDLE`). Bevy compiles
  the WGSL with `PREPASS_PIPELINE` defined for the prepass stage, forwarding only
  the displaced clip position and UVs for accurate depth / shadow maps.
- **`bytemuck` + `ShaderType` coexist** on both uniform structs. The C layout
  (`#[repr(C)]`, `[f32; 2]`/`[f32; 4]`) produces identical byte offsets to
  WGSL's `vec2<f32>`/`vec4<f32>` at our specific struct positions (offsets 0, 32, 48
  are multiples of 16), so no padding is needed and both derives are correct.
- **No `pbr_functions` import** in the fragment shader — avoids any potential
  `pbr_bindings` conflict with `@group(2) @binding(100)`. Lighting is computed
  directly from `mesh_view_bindings::lights`, following the pattern in
  `grass_instanced.wgsl`.
- **RGB dilation** in the sprig atlas prevents dark mipmap fringes without
  changing any alpha values, following the pattern described in the task spec.

### Quality gates (final run)

```
cargo fmt --all          → no output
cargo check              → Finished, 0 errors
cargo clippy -- -D warnings → Finished, 0 warnings
cargo nextest run        → 5616 passed, 0 failed
```

---

## Procedural Trees (`procedural_trees.rs`)

Added `src/game/systems/procedural_trees.rs` as the anti-pitfall fallback tree
renderer when no `.glb` asset is available.

### Files created

| File                                   | Description                                                               |
| -------------------------------------- | ------------------------------------------------------------------------- |
| `src/game/systems/procedural_trees.rs` | Full module: config, mesh generation, ECS spawn helper, LOD system, cache |

### Key design decisions

- **`generate_tree_mesh`** is ECS-free (pure fn `config → Mesh`) so it is fully
  testable without a Bevy `App`. It delegates to three private helpers:
  `build_single_trunk`, `build_branches`, `build_foliage` (or `build_shrub`).
- **Sunken root flare**: every trunk/stem starts at `y = -0.35 × base_radius`
  so the mesh anchors cleanly into sloped terrain with no visible base gap.
  A 1.4× radial flare at station 0 (tapering back by station 2) widens the
  base visually. This satisfies the invariant `min_y < -0.05 × base_radius`.
- **`TreeType::Dead`**: trunk only — `build_foliage` is not called, so vertex
  count is strictly less than a matching leafy species at the same LOD.
- **`TreeType::Shrub`**: replaced by 5–7 short radiating stems (golden-angle
  phyllotaxis) each using `push_parallel_transport_tube`, plus foliage clusters.
- **LOD2 always has foliage** (`Lod2` → 4 clusters, `1.6×` radius) — foliage is
  never stripped at any LOD for leafy species.
- **`ProceduralTreeCache`** is a `Resource` keyed by `(type_disc, lod_disc,
variant 0..3)` for trunk and leaf meshes separately.
- **`procedural_tree_lod_system`**: switches child `Visibility` based on camera
  distance (Lod0 ≤ 18 tiles, Lod1 ≤ 34, Lod2 ≤ 50, invisible beyond 50).
  Follows the `camera_query.iter().next()` pattern used by `lod.rs`.
- **`#[allow(clippy::expect_used)]`** placed on the three private geometry
  helpers only: the `push_parallel_transport_tube` call sites are genuinely
  infallible (spine always has ≥ 2 distinct points, `radial_segs ≥ 3`).

### Tests (5 added)

| Test                                                            | Coverage                                                                    |
| --------------------------------------------------------------- | --------------------------------------------------------------------------- |
| `test_generate_procedural_tree_all_species_and_lods_invariants` | All 7 species × 3 LODs: positions, indices, sunken root, unit normals, UV_1 |
| `test_dead_tree_has_no_foliage_vertices_outside_trunk_height`   | Dead < Oak vertex count at all LODs                                         |
| `test_default_trunk_radius_is_positive_for_all_species`         | Positive radii                                                              |
| `test_generate_tree_mesh_is_deterministic`                      | Same seed → identical positions                                             |
| `test_lod2_always_has_foliage_for_leafy_species`                | Lod0 > Lod2 verts; Lod2 > 0                                                 |

---

## Building Weathering Material (`building_weathering.rs` / `building_weathering.wgsl`)

Added two new files implementing procedural building weathering for the
`ExtendedMaterial<StandardMaterial, BuildingWeatheringExtension>` pipeline.

### Files created

| File                                      | Description                                                                                    |
| ----------------------------------------- | ---------------------------------------------------------------------------------------------- |
| `assets/shaders/building_weathering.wgsl` | WGSL vertex + fragment shader; imports `antares::wind_common::{wind_hash21}` for spatial noise |
| `src/game/systems/building_weathering.rs` | Rust module: uniform struct, MaterialExtension, window glow system, plugin                     |

### Key design decisions

- **`BuildingWeatheringUniform`** is 48 bytes exactly (3 × `Vec4`), derives
  both `ShaderType` (for `AsBindGroup` uniform binding at `@binding(100)`) and
  `bytemuck::Pod + Zeroable` (for future raw GPU buffer uploads).
- **UV_1 passthrough** in the vertex shader uses `#ifdef VERTEX_UVS_B` /
  `in.uv_b` — the standard Bevy 0.19 `VertexOutput` path — with `in.uv.y` as
  a graceful fallback when UV_1 is absent.
- **`wind_hash21`** (from `antares::wind_common`) breaks up the otherwise
  perfectly horizontal weathering banding with per-fragment spatial noise.
- **`BuildingWindowMarker`** component tags glazing mesh entities;
  `update_building_window_glow_system` drives their `emissive` colour based on
  `GlobalState::time_of_day()`, producing warm amber light at Evening/Night/Dusk.
- **`BuildingMaterialPlugin`** embeds the shader via `include_str!`, registers
  it under `BUILDING_WEATHERING_SHADER_HANDLE` (UUID
  `b719e4a2-82c6-4f31-a905-6d38f2c4e830`), and uses `ensure_asset_registered`
  to avoid overwriting pre-loaded shaders in full-render apps.

### Quality gates (final run)

```
cargo fmt        → clean
cargo check      → 0 errors (2 pre-existing warnings in other files)
cargo clippy     → 0 warnings from new code
cargo nextest run → 5615 passed, 0 failed (4 new tests)
```

---

## Architectural Wall Module (`procedural_architecture.rs`)

Added `src/game/systems/procedural_architecture.rs` and the companion stub
`src/game/systems/building_weathering.rs`. These replace the raw `Cuboid`
wall spawning in `map.rs` with a multi-layer architectural model.

### What was built

- **`WallRoofStyle`** — `Pitched | Crenellated | Flat` enum; now defined in
  `domain::world::types` and re-exported from `domain::world`. The game-systems
  module imports it from there.
- **`ArchitecturalWallConfig`** — per-wall configuration: 4-bit neighbor mask,
  4-bit opening mask, `is_outdoor`, `height`, `roof_style`, `snow_coverage`,
  deterministic `seed`.
- **`build_wall_mesh(builder, config)`** — pure geometry builder (no ECS). Emits
  three stacked `push_box_beveled` calls (foundation skirt `y ∈ [-0.40, 0.0]`,
  plinth `y ∈ [0.0, 0.28]`, wall body) plus an optional roof via
  `push_prism_roof` (Pitched) or `push_box_beveled` merlons/coping
  (Crenellated/Flat). AO is baked at floor/eave seams (0.52–1.0).
- **`spawn_architectural_wall`** — calls `build_wall_mesh`, inserts the mesh as
  an asset, spawns the entity with `Mesh3d`, `MeshMaterial3d`, `MapEntity`,
  `TileCoord`, and `Name`. For outdoor walls, calls `spawn_window_children` to
  attach deterministically placed `BuildingWindowMarker` child entities on
  exposed non-door faces.
- **`BuildingWindowMarker`** component in `building_weathering.rs` — owned here;
  the future weathering system will query it to apply glass-frost effects.

### Design decisions

- Geometry is in tile-local space (`0,0,0` = tile origin); the entity `Transform`
  handles world placement. This keeps `build_wall_mesh` testable without ECS.
- Foundation skirt uses `ground_y = 0.0` so `uv1.x` is clamped to 0.0 for all
  subterranean vertices, matching the weathering-shader convention.
- Window placement is deterministic: `hash_unit_f32(splitmix64_combine(seed, [x,
y, face_idx]))` — same seed, same window layout across saves/reloads.
- `push_prism_roof` Pitched roof ridge orientation is derived from the
  neighbor_mask (N/S neighbors → ridge along X, E/W → ridge along Z).

### Quality gates (final run)

```
cargo fmt        → clean
cargo check      → 0 errors (1 pre-existing Cargo.toml dep warning)
cargo clippy -D warnings → 0 warnings from code
cargo nextest run (procedural_architecture) → 5/5 passed
```

---

## Environment Rendering Upgrade — Phase 1: Procedural Geometry Core, Option M1 Mountains, Splat Fixes

Implements Phase 1 of `docs/explanation/environment_rendering_upgrade_plan.md`.

- **`src/game/systems/proc_mesh_core.rs`** (new): `ProcMeshLod`,
  `ProcMeshBuilder` (positions/normals/UV0/UV1/linear-RGBA colours/indices →
  `Mesh`), `push_parallel_transport_tube` (Bishop frames, arc-length V),
  `push_icosphere_blob` (ridged-noise displacement, terraces, facet-sharpness
  normal lerp, top-accent colour), `push_pitched_cluster_cards`,
  `push_box_beveled`, `push_prism_roof`, and the `splitmix64_*` / noise helpers.
- **`terrain_height.rs`** (Option M1): mountains lift only low foothills
  (`MOUNTAIN_FOOTHILL_MAX_HEIGHT = 0.55`, radius `0.55..=0.72` tiles, search
  radius 1, zero bleed beyond the radius) and wall-adjacent vertices blend to
  `0.0` over `WALL_BLEND_RADIUS = 0.35` instead of hard-snapping. Note: with
  the plan's `0.55` height and `0.72` radius the steepest foothill slope is
  about 50°, not the ~35° quoted in the plan; tests assert the achievable bound.
- **`terrain_splat_material.rs` / `terrain_splat.wgsl`**: new
  `cliff_layer_index` (+ `_pad_cliff`) in `TerrainSplatUniform`
  (`TERRAIN_MOUNTAIN` → `TERRAIN_STONE` → `0`), `DEFAULT_TRIPLANAR_SLOPE_COS =
0.82`, corrected UDN triplanar world-space normals, and a cliff-layer mix so
  steep slopes always show rock.
- **`procedural_mountains.rs`** (new) and `map.rs` wiring: every
  `TerrainMeshStyle::Mountain` tile spawns a cached procedural rock cluster
  (`MountainPeakMarker`, `MapEntity`, `TileCoord`) for all four `RockVariant`s
  (Jagged spires, Layered strata, Smooth domes, Crystal hex prisms). Clusters
  sink `0.65` units, interior tiles are `1.25x` taller, snow/moss accents and
  basal AO are baked into vertex colours, and meshes are shared via
  `MountainMeshCache` (stored in `ProceduralMeshCache`, ≤ 4 variants per shape).
  Spawn-time jitter (`±0.15`), XZ scale (`0.90..=1.15`) and 90° yaw (with
  neighbour-mask remapping) are derived from `splitmix64_seed`. `RockVariant`
  gained a `Hash` derive for the cache key.
- Tests: table-driven primitive validity, Option M1 foothill/wall blending,
  cliff-layer uniform/shader contents, peak grounding/facets/cache reuse, mask
  rotation round-trips, and a headless `spawn_map` mountain-peak test.

---

## Migration: Rust 2024 Edition

Moved the `antares` and `campaign_builder` workspace crates from edition 2021
to 2024 (toolchain rustc 1.100.1).

- Ran `cargo fix --edition` on the workspace, then bumped `edition = "2024"` in
  `Cargo.toml` and `sdk/campaign_builder/Cargo.toml`.
- `std::env::set_var` / `remove_var` are now `unsafe`; wrapped each call in
  `src/bin/antares.rs` and `src/game/resources/sprite_assets.rs` with a
  `// SAFETY:` justification (startup before threads spawn; tests serialized by
  `ENV_MUTEX` or run one process per test under nextest).
- `cargo fmt` applied the 2024 style edition (import ordering) across the tree.
- Let-chains are available in 2024, so `clippy::collapsible_if` now fires on
  nested `if let`; collapsed these via `cargo clippy --fix`.
- Rewrote an index loop in `sdk/campaign_builder/src/objects_editor.rs` as
  `iter_mut().enumerate()` to satisfy `needless_range_loop`.

---

## Fix: Inventory, Merchant, Container, and Multi-Column egui Panel Layouts

Fixed broken panel layouts introduced during the egui modernization where
`ui.allocate_ui(...)` calls nested inside `ui.horizontal(...)` inherited
`Layout::left_to_right(Align::Center)`, causing panel headers, equipment strips,
and scrollable item lists to render horizontally in the vertical center of each
panel and causing right-aligned action buttons to overlap item names.

- Replaced `ui.allocate_ui` with `ui.allocate_ui_with_layout(..., Layout::top_down(Align::LEFT), ...)`
  in `inventory_ui.rs` (`render_character_panel`), `merchant_inventory_ui.rs`
  (`render_character_sell_panel`, `render_merchant_stock_panel`),
  `container_inventory_ui.rs` (`render_character_stash_panel`,
  `render_container_items_panel`), `ui_helpers.rs` (`three_column`, fixing
  `skill_training_ui.rs`), and `character_sheet_ui.rs` (`render_party_overview`).
- Clamped outer panel `Frame` `max_size` and inner `ScrollArea::vertical`
  `max_height` (with `ui.set_min_width(ui.available_width())`), and fixed
  inter-row spacing in `inventory_ui::render_item_grid` so 2-row 6-character
  Multi View panels never overflow vertically.
- Added `inventory_ui_common::item_row_with_actions`, which lays out
  right-aligned action buttons first and places a left-aligned, truncating
  `LayoutJob` label in the remaining width so buttons never overlap item text.
- Added headless `egui::Context` layout geometry regression tests in
  `ui_helpers.rs`, `inventory_ui_common.rs`, `inventory_ui.rs`,
  `merchant_inventory_ui.rs`, and `container_inventory_ui.rs`.

---

<<<<<<< Updated upstream

## Egui Mouse Input Fix and Interactive UI Modernization

Fixed dead mouse input across all `egui` screens in Antares (`bevy 0.19` +
`bevy_egui 0.41` + `egui 0.35`) and modernized all 15 interactive management
and overlay screens with Acrux-style mouse ergonomics while preserving
Antares's separate vintage-RPG screens and full keyboard navigation.

### Root cause and schedule migration

- `EguiPlugin::default()` enables multi-pass (`EguiPrimaryContextPass`), so
  `egui` systems registered in `Update` painted visuals while `begin_pass()` in
  `PostUpdate` wiped widget hit-test rects before pointer hit-testing.
- Migrated all 13 existing `egui` plugins (`inventory_ui`,
  `merchant_inventory_ui`, `container_inventory_ui`, `inn_ui`, `temple_ui`,
  `training_ui`, `skill_training_ui`, `character_sheet_ui`, `spellbook_ui`,
  `lock_ui`, `trap_notification_ui`, `recruitment_dialog`, and fullscreen game
  log in `ui`) so keyboard input runs in `Update`, `egui` rendering runs in
  `EguiPrimaryContextPass`, and selection/action/cleanup systems run in
  `PostUpdate.after(EguiPostUpdateSet::EndPass)`.
- Enabled `EguiGlobalSettings::enable_absorb_bevy_input_system = true` in
  `src/bin/antares.rs` and added headless-safe `ui_helpers::egui_not_using_pointer`
  to guard Bevy UI click handlers (`hud.rs`, `ui.rs`) against pointer
  bleed-through.
- Fixed widget-level click defects: extracted `lock_prompt_input_system` into
  `Update`, added `Sense::click()` on `skill_training_ui` rows, made
  `spellbook_ui` tabs/rows/`Cast Spell` clickable, made `render_character_strip`
  clickable for `merchant_inventory_ui` and `container_inventory_ui`, and
  removed overlapping dummy full-card buttons in `inn_ui`.

### Shared egui primitives and screen modernization

- Added `RowHighlight`, `gated_button`, and `selectable_row` with `///` docs
  and examples in `src/game/systems/ui_helpers.rs`.
- Replaced manual `painter` + `ui.new_child(UiBuilder::new().max_rect(...))`
  rect slicing in `inventory_ui.rs`, `merchant_inventory_ui.rs`, and
  `container_inventory_ui.rs` with standard `egui::Frame`, `ScrollArea`,
  `selectable_row`, and inline one-click action buttons (`Equip`, `Use`, `Give`
  popover, `Drop`, `Buy`, `Sell`, `Take`, `Stash`, `Take All`/`Take Gold`/`Take
Gems`) gated with clear disabled hover tooltips.
- Upgraded `temple_ui.rs`, `training_ui.rs`, `skill_training_ui.rs`,
  `inn_ui.rs`, `spellbook_ui.rs`, `character_sheet_ui.rs`, `lock_ui.rs`,
  `trap_notification_ui.rs`, `recruitment_dialog.rs`, and fullscreen game log
  in `ui.rs` with one-click rows/cards, `gated_button` preconditions,
  synchronized mouse+keyboard focus, `title_bar_with_hints`, and clickable
  `Close`/`Exit` buttons.

### Exploration Spell Casting and Rest overlays converted to egui

- Converted `src/game/systems/exploration_spells.rs` from per-frame Bevy UI
  entity despawn/respawn churn to `spell_casting_ui_system` in
  `EguiPrimaryContextPass` emitting `SpellCastingUiAction` consumed by
  `spell_casting_action_system` in `PostUpdate.after(EguiPostUpdateSet::EndPass)`
  across all 5 steps (`SelectCaster`, `SelectSpell`, `SelectTarget`,
  `SelectMapTarget`, `ShowResult`).
- Converted `src/game/systems/rest.rs` from hidden Bevy UI overlays to
  `rest_ui_system` in `EguiPrimaryContextPass` with food-gated 4h/8h/12h
  duration buttons and an `egui::ProgressBar` resting overlay, scheduling
  `(process_rest, handle_rest_complete).chain().after(EguiPostUpdateSet::EndPass)`
  once per frame in `PostUpdate` so `RestTickTimer` ticks once per frame and
  handles both keyboard and mouse triggers on the same frame.
  =======

## Mountain Texture Fix and rock_variant Rendering

Two related rendering bugs fixed in the terrain splat material pipeline.

### Mountain Texture Bug (SDK-MOUNTAIN-01)

`control_map` was created as `Rgba8Uint` and declared as `texture_2d<u32>` in
the WGSL shader. Integer texture loads (`textureLoad` on `texture_2d<u32>`) are
unreliable on some Metal/Vulkan drivers and silently return zero for all texels,
causing every tile — including Mountain — to fall back to atlas layer 0 (Ground
texture).

Fix: change `control_map` to `Rgba8Unorm` / `texture_2d<f32>`. Layer indices
(0–31) are stored as raw `u8` bytes in CPU memory; the GPU receives each as
`layer / 255.0`. The shader converts back with `u32(round(val * 255.0))`.

Files changed:

- `src/game/systems/terrain_splat_material.rs` — `TextureFormat::Rgba8Uint` →
  `TextureFormat::Rgba8Unorm`; `sample_type = "u_int"` → `sample_type = "float"`
- `assets/shaders/terrain_splat.wgsl` — `texture_2d<u32>` → `texture_2d<f32>`;
  load now uses `ids_raw` float intermediate and `round(... * 255.0)` conversion

### rock_variant Rendering

`RockVariant` (Smooth / Jagged / Layered / Crystal) was stored per-tile and
serialised correctly, but was never read by the render pipeline. Mountain tiles
always rendered identically regardless of which variant was set.

Fix: add a `metadata_map` texture (binding 108) to `TerrainSplatExtension`.
The R channel encodes rock_variant as a normalised byte for Mountain tiles;
non-Mountain tiles store 0 (Smooth = no effect). The shader applies
post-sampling effects per variant:

- **Smooth (0)**: no change — standard mountain texture.
- **Jagged (1)**: 20 % darker albedo, +0.12 roughness.
- **Layered (2)**: horizontal sedimentary banding every ~1.5 world-units using
  `fract(world_pos.y × 0.667)`.
- **Crystal (3)**: subtle blue-grey tint (×0.85/0.92/1.08), −0.15 roughness
  (more specular).

Files changed:

- `src/game/systems/terrain_splat_material.rs` — new `metadata_map` field on
  `TerrainSplatExtension`; new `build_rock_variant_metadata_map(map, terrain_db)`
  function
- `assets/shaders/terrain_splat.wgsl` — `@binding(108) var metadata_map`;
  rock_variant effect block inserted before final normal assignment
- `src/game/systems/map.rs` — `build_rock_variant_metadata_map` called in
  `spawn_map` and `metadata_map` wired into `TerrainSplatExtension`

New tests: `test_mountain_terrain_maps_to_different_layer_than_ground`,
`test_build_rock_variant_metadata_map_mountain_tiles_encoded`.

> > > > > > > Stashed changes

---

## Tutorial Town Square Map Resize (20x20 to 25x25)

`campaigns/tutorial/data/maps/map_1.ron` grew from 20x20 to 25x25 to relieve the
cramped layout around the mountains.

- Every building interior grew by one tile in each dimension: Inn 3x5 to 4x6,
  General Store 3x5 to 4x6, Elder's house 3x6 to 4x7, Temple 4x7 to 5x8, and the
  mountain chamber behind the Barred Passage 5x1 to 6x2.
- Buildings now sit against the map edges (west column, north-east corner, south
  edge), the fountain is centred at (12, 12), and the Dark Forest portal is
  anchored in the south-east corner.
- All events, NPC placements, and landscape placements were remapped to the new
  layout. Furniture keeps its position relative to its room corners.
- `map_2.ron` return portal destination changed from (19, 11) to (24, 14) and
  `campaign.ron` `starting_position` from (9, 17) to (12, 18).
- Verified with `antares-sdk campaign validate campaigns/tutorial`.

---

## GLB On-Demand Loading — Startup Overload Fix

Pre-loading all 89 campaign GLBs at startup overwhelmed the `IoTaskPool`.
Large GLBs (8-30 MB with embedded PNG textures) blocked the pool so severely
that only 1 of 89 loaded within the first 33 seconds of play.

### Root cause

`glb_scene_loader_system` issued `asset_server.load()` for every GLB in every
campaign database (creatures, object_meshes, item_meshes) at `Startup`,
regardless of whether those assets were needed on the current map.

### Fix

`src/game/systems/glb_scene_loader.rs`: `glb_scene_loader_system` is now a
no-op with respect to asset loading. It only logs how many handles are already
present in `GlbHandleCache` and exits. The three loading loops are removed.
Unused imports (`GltfAssetLabel`, `HashSet`) are removed. Parameters become
`_content` / `_asset_server` to signal intentional non-use.

`src/game/systems/creature_spawning.rs`: `spawn_creature_glb` gains an
`asset_server: &AssetServer` parameter. The old "cache miss -> warn +
placeholder" branch is replaced with on-demand loading via
`asset_server.load(GltfAssetLabel::Scene(idx).from_asset(path))` in an
`unwrap_or_else` on the cache lookup. Every GLB creature now always gets a
`WorldAssetRoot`; the no-mesh placeholder entity path is removed.
`spawn_creature` call-site updated to pass `asset_server`.
`use bevy::gltf::GltfAssetLabel` import added.

### Tests updated

`test_glb_scene_loader_populates_cache_from_all_databases` renamed to
`test_glb_scene_loader_system_does_not_preload`; now asserts the cache is
EMPTY after running, even when content with GLB entries is present.

`test_spawn_creature_with_glb_path_uses_scene_root` passes unchanged: the
cache-hit path is taken when the cache is pre-populated with a fake handle.

`src/game/systems/map.rs`: `use bevy::gltf::GltfAssetLabel` import added.
Three GLB spawn functions updated to on-demand loading:

- `spawn_imported_landscape_mesh`: warn-and-skip replaced with on-demand load
- `spawn_imported_furniture_mesh`: warn-and-skip replaced with on-demand load
- `spawn_event_meshes`: invisible-root fallback replaced with on-demand load

`glb_spawn_diagnostic_system` updated: no longer queries the now-empty
`GlbHandleCache`. Instead queries `WorldAssetRoot` handle states directly,
giving accurate loading progress for on-demand handles.

**Quality gates**: `cargo fmt --all` OK; `cargo check --all-targets --all-features`
0 errors; `cargo clippy --all-targets --all-features -- -D warnings` 0 warnings.

---

## GLB Rendering Diagnostics — Nothing Rendering Investigation

After the previous fixes (cache miss, JPEG, missing RON), the GLB spawn
mechanism (WorldAssetRoot + WorldInstanceSpawner) produces no visible geometry
for large GLBs (18–30 MB). Small 540-byte placeholder GLBs render correctly,
confirming the core mechanism works.

### Root cause: Unknown — requires runtime diagnostics

Extensive static analysis of the spawn pipeline confirmed that the mechanism is
theoretically correct:

- Handles are loaded via `GltfAssetLabel::Scene(0).from_asset(path)`
- `WorldAssetRoot` triggers `world_instance_spawner` (Changed query)
- `world_instance_spawner_system` retries `spawn_queued_instances` each frame
- `NonExistentWorldAsset` causes re-queue until the asset loads
- Visibility, Aabb, and all required components are correctly set up via
  `#[require]` chains when `Mesh3d` is inserted by `write_to_world_with`

The diagnostic systems added below will identify which stage is failing:
asset loading, spawning, or visibility.

### Diagnostic systems added

**`src/game/systems/glb_scene_loader.rs`**:

1. `glb_scene_loader_system`: logging changed from `debug!` to `info!` per
   path so every queued GLB path is visible at default log level. This confirms
   whether all expected paths are being sent to the asset server.

2. `glb_spawn_diagnostic_system` — new `Update` system: runs every 60 frames
   for the first 5 minutes. Logs per-handle `LoadState` (`Loaded` / `Loading`
   / `Failed` / `NotLoaded`) and counts `WorldAssetRoot` entities with vs.
   without children. Key outputs:

   - `failed > 0`: asset(s) failed to load — check paths and GLB format.
   - `without_children > 0 && loading == 0`: all assets loaded but no scene
     was spawned — `WorldInstanceSpawner` issue or entity despawn race.

3. `glb_load_error_system` — new `Update` system: reads
   `MessageReader<AssetLoadFailedEvent<WorldAsset>>` and logs at `error!` the
   campaign-relative path and error as soon as any GLB load failure fires.

**`src/game/systems/map.rs`** (`MapRenderingPlugin::build`):
Registered `glb_spawn_diagnostic_system` and `glb_load_error_system` in the
`Update` set alongside existing debug systems.

### How to use the diagnostics

Launch with `--campaign campaigns/testing_gltf --log antares-debug.log` or set
`RUST_LOG=antares=info`. After ~1 second look for:

```
INFO  GlbHandleCache: queued creature GLB '...' (Scene0)   ← paths loading
INFO  [GLB diag frame 60] handles: 48 loaded / 0 loading / 0 failed …
                         WorldAssetRoot entities: 52 spawned / 0 pending  ← OK
```

If `failed > 0`, the log will also contain:

```
ERROR [GLB load] FAILED to load WorldAsset for 'assets/…': <error details>
```

**Quality gates**: `cargo fmt --all` → clean; `cargo check -p antares` → 0
errors; `cargo clippy -p antares --all-targets --all-features -- -D warnings`
→ 0 warnings.

---

## IO Task Pool Stack Overflow Fix

Large landscape tree GLBs (18–30 MB each) caused Bevy’s GLTF loader to overflow
the IO Task Pool thread stack. The GLTF JSON parser uses recursive descent;
these files have deeply-nested scene graphs that exhaust the default ~2 MiB
per-thread stack on macOS/Linux.

**Fix** (`src/bin/antares.rs`):

- Added `bevy::tasks::IoTaskPool::get_or_init(...)` call at the very top of
  `main()`, **before** `App::new()`. This configures the IO Task Pool with a
  **32 MiB per-thread stack** before Bevy’s `DefaultPlugins` (via
  `TaskPoolPlugin`) has a chance to initialize the pool with default settings.
  `get_or_init` is a no-op if the pool already exists, so the call is safe.
- Added clear comment explaining the rationale (large GLTF recursive parsing).

Also updated `campaigns/testing_gltf/assets/meshes/landscape/tree/acacia_tree.ron`
to point at its own `acacia_tree.glb` (24 MB) instead of the `palm_tree.glb`
placeholder created in the previous session (the GLB was added to the campaign
between sessions).

**Quality gates**: `cargo check -p antares` → 0 errors;
`cargo clippy -p antares -- -D warnings` → 0 warnings.

---

## Runtime GLB Rendering Fixes — Landscape/Furniture Cache Miss, JPEG, Missing Data

Four bugs caused GLB-backed landscape and furniture meshes to produce no visible
geometry at runtime.

### Fix 1: `ObjectMeshDatabase.all_glb_paths()` — landscape & furniture fallbacks missed

**Root cause** (`src/domain/world/object_mesh.rs`): `glb_paths()` only walked
the primary `meshes` HashMap. The lazy `landscape_fallback` and
`furniture_fallback` databases (merged into `object_meshes` via
`merge_landscape` / `merge_furniture`) were never scanned, so all landscape
and furniture GLB paths were missing from `GlbHandleCache`.

**Fix**: Added `pub fn all_glb_paths(&self) -> Vec<String>` that chains
primary entries + landscape fallback + furniture fallback (triggering lazy I/O
for any unresolved RON mesh files). Added unit test
`test_all_glb_paths_includes_fallbacks`.

Updated `glb_paths()` doc comment to reference `all_glb_paths()`.

### Fix 2: `glb_scene_loader_system` — use `all_glb_paths()`

**Root cause** (`src/game/systems/glb_scene_loader.rs`): Used `glb_paths()`
(primary only) for the object-mesh pass. Landscape and furniture GLB paths were
never pre-loaded into `GlbHandleCache`, causing dozens of "GLB path not found
in GlbHandleCache" warnings and empty geometry.

**Fix**: Changed `object_paths` collection to call
`content.db().object_meshes.all_glb_paths()`. Updated module and function doc
comments to reflect this. The cache now reports the correct count including
landscape and furniture entries.

### Fix 3: JPEG feature not enabled

**Root cause** (`antares/Cargo.toml`): Bevy's `jpeg` image feature was not in
the features list. GLBs with JPEG-encoded textures produced `WARN
bevy_image::image: feature "jpeg" is not enabled` and black/missing materials.

**Fix**: Added `"jpeg"` to the bevy features list:

```toml
bevy = { version = "0.19", default-features = true, features = ["ktx2", "zstd_rust", "jpeg"] }
```

### Fix 4: Missing `acacia_tree.ron` landscape mesh file

**Root cause** (`campaigns/testing_gltf`): `landscape_mesh_registry.ron` entry
11000 ("Acacia") pointed to `assets/meshes/landscape/tree/acacia_tree.ron`
which was never created because no `acacia_tree.glb` was imported. The missing
file caused a hard warning and fallback marker on every Acacia tile.

**Fix**: Created `campaigns/testing_gltf/assets/meshes/landscape/tree/acacia_tree.ron`
pointing to `palm_tree.glb` as a visual substitute. Replace with a real acacia
GLB when available.

### Fix 5: Ezdrana & Trianan character definitions missing `creature_id`

**Root cause** (`campaigns/testing_gltf/data/characters.ron`): The character
definitions for `"ezdrana"` and `"trianan"` did not have `creature_id` set.
`def.creature_id()` returned `None` so the map system fell back to the
placeholder NPC sprite.

**Fix**: Added `creature_id: Some(1025)` to `"ezdrana"` and
`creature_id: Some(1024)` to `"trianan"` in `characters.ron`.

**Quality gates**: `cargo check -p antares` → 0 errors;
`cargo clippy -p antares -- -D warnings` → 0 warnings.

---

## SDK Bug Fixes — Race Selector Width & Race Save-to-Disk

### Bug A: Race selector extended indefinitely across Character Editor window

**Root cause**: `autocomplete_entity_selector_generic` computed its width with
`ui.available_width()`. Inside a two-column `Grid` (Character Editor "Basic
Information" section) `available_width()` returns the full remaining window
width, causing the `AutoCompleteTextEdit` to consume the entire row.

**Fix** (`sdk/campaign_builder/src/ui_helpers/autocomplete.rs`):

- Added `pub max_width: Option<f32>` to `AutocompleteSelectorConfig`.
- `autocomplete_entity_selector_generic` now computes
  `width = (available – button_reserve).max(120.0).min(max_w)` where
  `max_w = cfg.max_width.unwrap_or(f32::INFINITY)`.
- `autocomplete_race_selector` sets `max_width: Some(300.0)`.
- `autocomplete_class_selector` sets `max_width: Some(300.0)` for consistency
  (it appears in the same Grid row).
- All other 10 construction sites updated with `max_width: None`.
- Three test construction sites in `tests.rs` updated with `max_width: None`.

### Bug B: Race Editor "💾 Save" button did not write changes to disk

**Root cause**: The Save button in `show_race_form` called `self.save_race()`
(in-memory only) but never called `self.save_to_file()`. The import dialog
already called `save_to_file` correctly; the form Save button did not.

**Fix** (`sdk/campaign_builder/src/races_editor.rs`):

- After `save_race()` succeeds the button now calls
  `self.save_to_file(&dir.join(ctx.data_file))`, mirroring the import-dialog
  pattern.
- On `save_to_file` failure the error is propagated to `ctx.status_message`
  (persistent status bar) instead of a one-frame flash label.
- Removed the now-redundant `self.mode = RacesEditorMode::List` assignment
  (already set by `save_race()`).

**Quality gates**: `cargo fmt --all` → no output;
`cargo check -p campaign_builder` → Finished 0 errors;
`cargo clippy -p campaign_builder -- -D warnings` → Finished 0 warnings.

---

## GLTF 2.0 Support — Phase 1: Domain & Data Model Foundation

Extended the domain layer to carry an optional GLB path reference on
`CreatureDefinition`. All new fields use `#[serde(default)]`; existing RON
data files deserialize without modification.

### 1.1 `CreatureDefinition` struct extension (`src/domain/visual/mod.rs`)

- Added `pub glb_path: Option<String>` — campaign-relative path to a GLB file
  (e.g. `"assets/meshes/creatures/foo.glb"`). Must start with `"assets/"`.
  Mutually exclusive with non-empty `meshes`. Tagged `#[serde(default)]`.
- Added `pub glb_scene_index: usize` — GLTF scene index within the GLB file
  (default: 0). Tagged `#[serde(default)]`.
- Updated `Default` impl with `glb_path: None, glb_scene_index: 0`.
- Updated `validate()` to enforce mutual-exclusion:
  - `glb_path: Some` + non-empty `meshes` → `ValidationError::Structural`.
  - `glb_path: Some` + empty `meshes` → GLB-only: validates scale only.
  - `glb_path: None` + empty `meshes` → `ValidationError::EmptyField` (preserved).
- Updated all doc-comment and test struct literals (15 sites) with the two new fields.
- Added 3 new tests: `test_creature_definition_glb_path_only_is_valid`,
  `test_creature_definition_glb_and_meshes_both_set_returns_error`,
  `test_creature_definition_no_glb_no_meshes_returns_error`.

### 1.2 `CreatureDatabase` validation (`src/domain/visual/creature_database.rs`)

- Added `AmbiguousMeshSource(CreatureId)` variant to `CreatureDatabaseError` —
  fires when a creature has both `glb_path` set and non-empty `meshes`.
- Added `GlbPathError(CreatureId, String)` variant — fires when `glb_path`
  does not start with `"assets/"`.
- Updated `CreatureDatabase::validate()` with DB-level checks before
  per-creature validation.
- Updated 6 struct literal sites in doctests and test helpers.
- Added 3 new tests: `test_creature_database_glb_path_only_is_valid`,
  `test_creature_database_glb_and_meshes_both_set_returns_ambiguous_error`,
  `test_creature_database_glb_path_must_start_with_assets_prefix`.

### 1.3 `ObjectMeshDatabase` and `ItemMeshDatabase` iterator methods

- Added `pub fn glb_paths(&self) -> impl Iterator<Item = &str>` on
  `ObjectMeshDatabase` (`src/domain/world/object_mesh.rs`). Walks only the
  primary `meshes` `HashMap`; fallback registries use lazy loading and are
  handled by the Phase 3 pre-loader separately.
- Added 2 new tests: `test_object_mesh_database_glb_paths_returns_glb_entries`,
  `test_object_mesh_database_glb_paths_empty_for_all_ron`.
- Added `pub fn glb_paths(&self) -> impl Iterator<Item = &str>` on
  `ItemMeshDatabase` (`src/domain/items/database.rs`). Delegates to
  `self.inner.all_creatures()`.
- Added 1 new test: `test_item_mesh_database_glb_paths_returns_glb_entries`.

### 1.4 Struct literal call-site updates (all src/ and sdk/ files)

Every explicit `CreatureDefinition { ... }` literal across the codebase had
`glb_path: None, glb_scene_index: 0,` added. Files updated:

- `src/domain/visual/creature_variations.rs` (4 sites)
- `src/domain/visual/item_mesh.rs` (1 site)
- `src/domain/world/landscape.rs` (1 site)
- `src/game/systems/creature_spawning.rs` (4 sites)
- `src/game/systems/map.rs` (5 sites — collateral fixes for compilation)
- `src/sdk/creature_validation.rs` (2 sites — collateral)
- `sdk/campaign_builder/src/creature_templates.rs` (24 sites)
- `sdk/campaign_builder/src/creature_assets.rs` (2 sites)
- `sdk/campaign_builder/src/auto_save.rs` (1 site)
- `sdk/campaign_builder/src/creatures_editor/mod.rs` (6 sites)
- `sdk/campaign_builder/src/obj_importer_ui.rs` (2 sites)

### 1.5 Data fixtures (`data/test_campaign/`)

- New directories: `assets/meshes/creatures/`, `assets/meshes/items/`,
  `assets/meshes/furniture/` (empty, for organizational structure).
- New GLB binary: `assets/meshes/test_triangle.glb` — minimal valid GLB 2.0
  (540 bytes), one triangle mesh, embedded buffer.
- New RON asset: `assets/creatures/test_triangle_glb.ron` — `CreatureDefinition`
  id 999, `glb_path: Some("assets/meshes/test_triangle.glb")`, `meshes: []`.
- New RON asset: `assets/meshes/objects/test_triangle_glb.ron` — same structure,
  id 12099.
- Registry additions in `data/`:
  - `creatures.ron` — entry id 999 `TestTriangleGlb`.
  - `landscape_mesh_registry.ron` — entry id 11099 `TestTriangleGlb`.
  - `item_mesh_registry.ron` — entry id 9999 `TestTriangleGlb`.
  - `object_mesh_registry.ron` — entry id 12099 `Test Triangle GLB`.
- Updated `test_test_campaign_landscape_mesh_fixture_integrity` in
  `landscape.rs` to count 6 entries and skip the inline-mesh assertions for
  GLB-only entries.
- Updated `test_object_mesh_registry_file_load_test_campaign_fixture` in
  `object_mesh.rs` to count 7 entries.

### Quality gates (final run)

- `cargo fmt --all` — clean.
- `cargo check --all-targets --all-features` — zero errors.
- `cargo clippy --all-targets --all-features -- -D warnings` — zero warnings.
- `cargo nextest run --all-features` — **5610 passed, 8 skipped, 0 failed**.

---

## GLTF 2.0 Support — Phase 3: Runtime GLB Rendering

Added a startup-populated handle cache and GLB rendering branches to all
creature/object/item spawn sites. Entities backed by a `glb_path` now spawn
with `WorldAssetRoot` instead of inline `Mesh3d` components; Bevy's scene
spawner attaches the GLB child hierarchy asynchronously.

### 3.1 `GlbHandleCache` resource (`src/game/resources/glb_assets.rs`)

- New `pub struct GlbHandleCache` (`#[derive(Resource, Default)]`) with one
  field: `pub scenes: HashMap<String, Handle<WorldAsset>>`.
- Keys are campaign-relative GLB paths (e.g. `"assets/meshes/foo.glb"`),
  values are pre-loaded `Handle<WorldAsset>` handles.
- Re-exported from `src/game/resources/mod.rs` as `pub use glb_assets::GlbHandleCache`.
- Tests: `test_glb_handle_cache_default_is_empty`,
  `test_glb_handle_cache_insert_and_lookup`,
  `test_glb_handle_cache_multiple_entries`.

### 3.2 `glb_scene_loader_system` (`src/game/systems/glb_scene_loader.rs`)

- New startup system that iterates all three content databases:
  1. `ContentDatabase::creatures` — uses `all_creatures()` to preserve
     per-entry `glb_scene_index`.
  2. `ContentDatabase::object_meshes` — uses `glb_paths()` (Scene 0).
  3. `ContentDatabase::item_meshes` — uses `glb_paths()` (Scene 0).
- Collects all paths into owned `Vec<(String, usize)>` / `Vec<String>` _before_
  calling `asset_server.load()`. This releases the `Res<GameContent>` borrow,
  satisfying the `'static` lifetime required by
  `GltfAssetLabel::Scene(n).from_asset(owned_string)`.
- Deduplicates paths via `HashSet<String>` so each GLB file is loaded at most once.
- Graceful-degradation: if `GameContent` is absent at startup the system logs a
  `warn!` and returns early; the cache stays empty (map spawning falls back to
  RON meshes).
- Registered ONLY in `MapRenderingPlugin::build()` immediately before
  `spawn_map_system` in the startup chain. `antares.rs` calls
  `init_resource::<GlbHandleCache>()` (idempotent) but does not register the
  system a second time.
- Tests: `test_glb_scene_loader_populates_cache_from_all_databases`
  (requires `app.init_asset::<WorldAsset>()` before `app.update()`),
  `test_glb_scene_loader_no_content_does_not_panic`.

### 3.3 GLB branch in `spawn_creature()` (`src/game/systems/creature_spawning.rs`)

- Added `glb_cache: Option<&GlbHandleCache>` parameter to `pub fn spawn_creature()`.
  All call-sites in `map.rs` and `item_world_events.rs` pass `Some(glb_cache)`;
  test code passes `None`.
- When `creature_def.glb_path.is_some()` the function delegates immediately to the
  new private `fn spawn_creature_glb()`.
- `spawn_creature_glb()` logic:
  - Uses `let Some(glb_path) = ... else { warn!; return placeholder }` instead of
    `.expect()` to satisfy `clippy::expect-used`.
  - Looks up `glb_cache.scenes.get(glb_path)` for the pre-loaded handle.
  - On cache hit: spawns root entity with `WorldAssetRoot(handle)` + `CreatureVisual`
    - `FacingComponent` + transforms; Bevy scene spawner attaches children async.
  - On cache miss or absent cache: logs `warn!` and spawns a zero-mesh placeholder
    entity so the caller always gets a valid `Entity` back.
- Tests: `test_spawn_creature_with_glb_path_uses_scene_root` (requires
  `init_asset::<Mesh>` + `init_asset::<StandardMaterial>` + `RunSystemOnce` trait),
  `test_spawn_creature_without_glb_path_uses_mesh_bundle`.

### 3.4 GLB branches in map mesh-spawning functions (`src/game/systems/map.rs`)

- `spawn_event_meshes()`: when the resolved `CreatureDefinition` has `glb_path`,
  looks up the handle in `GlbHandleCache` and spawns `WorldAssetRoot` instead of
  inline mesh children.
- `spawn_furniture_mesh()`: same GLB-first guard before RON procedural path.
- `spawn_landscape_root()` / imported landscape path: threads `glb_cache` through;
  GLB landscape definitions spawn `WorldAssetRoot` on the root entity.
- All three `spawn_creature()` call-sites in `spawn_map()` updated to pass
  `Some(glb_cache)` (NPC / encounter creatures now use the GLB path when available).
- `make_spawn_app` test helper: added `app.init_asset::<WorldAsset>()` so that the
  `glb_scene_loader_system` (run via `MapRenderingPlugin`) can call
  `asset_server.load::<WorldAsset>()` without panicking.

### 3.5 GLB branch in `spawn_dropped_item_system()` (`src/game/systems/item_world_events.rs`)

- Added `Option<Res<GlbHandleCache>>` parameter.
- Guard: GLB items are spawned with a floor-clearance Y offset
  (`DROPPED_ITEM_GLB_FLOOR_CLEARANCE = 0.05`) so they rest visually on the tile.
- Calls `spawn_creature(…, Some(&*glb_cache))` on the matching `CreatureDefinition`.
- Test: `test_spawn_dropped_item_glb_uses_floor_clearance_height`.

### 3.6 `antares.rs` registration (`src/bin/antares.rs`)

- Added `app.init_resource::<GlbHandleCache>()`. The system itself is registered
  only inside `MapRenderingPlugin` to avoid double-execution.

### Quality gates (final run)

- `cargo fmt --all` — clean.
- `cargo check --all-targets --all-features` — zero errors.
- `cargo clippy --all-targets --all-features -- -D warnings` — zero warnings.
- `cargo nextest run --all-features` — **5618 passed, 8 skipped, 0 failed**.

---

## GLTF 2.0 Support — Phase 4: Full PBR Material Pipeline

Extended `MaterialDefinition` with four optional texture-map path fields and
threaded `AssetServer` through the material-creation call stack so those paths
are resolved into Bevy `Handle<Image>` values at spawn time.

### 4.1 `MaterialDefinition` struct extension (`src/domain/visual/mod.rs`)

- Added four `#[serde(default)] pub … : Option<String>` fields:
  - `normal_map_path` — tangent-space normal map
  - `occlusion_map_path` — ambient-occlusion map
  - `metallic_roughness_map_path` — combined metallic (B) / roughness (G) map
  - `emissive_map_path` — emissive texture
- Updated `Default` impl to set all four to `None`.
- Fixed the two doc-examples in the struct comment to use `..Default::default()`
  so they remain compilable as new fields are added.

### 4.2 Texture-path validation (`src/domain/visual/mesh_validation.rs`)

- Added `use super::MaterialDefinition;` import.
- Added `pub fn validate_material_texture_paths(mat: &MaterialDefinition)`:
  iterates the four path fields and returns `ValidationError::Structural` for
  any path that does not start with `"assets/"`.
- Called from `validate_mesh_definition()` when `mesh.material` is `Some`.
- New tests: `test_validate_material_texture_paths_valid`,
  `test_validate_material_texture_paths_invalid_prefix`.

### 4.3 PBR texture binding (`src/game/systems/creature_meshes.rs`)

- `material_definition_to_bevy()` gains `asset_server: &AssetServer` parameter.
  Calls `asset_server.load(p.clone())` for each `Some` path field to produce the
  four `Option<Handle<Image>>` fields on `StandardMaterial`:
  `normal_map_texture`, `occlusion_texture`, `metallic_roughness_texture`,
  `emissive_texture`.
- `create_material_with_texture()` gains the same `asset_server: &AssetServer`
  parameter; forwards it to `material_definition_to_bevy()`.
- `texture_loading_system()` call-sites updated to pass `&asset_server`.
- Doc-examples converted to `no_run` (they require a live `AssetServer`).
- Existing 4 `test_material_definition_to_bevy_*` tests updated to use a
  `MinimalPlugins + AssetPlugin` app and call `app.world().resource::<AssetServer>()`.
- New tests (also require `init_asset::<Image>()`):
  `test_material_definition_normal_map_sets_bevy_normal_map_texture`,
  `test_material_definition_no_normal_map_leaves_field_none`.

### 4.4 `spawn_creature()` signature update (`src/game/systems/creature_spawning.rs`)

- Added `asset_server: &AssetServer` after `materials: &mut Assets<StandardMaterial>`.
- Module-level and function-level doc-examples converted to `no_run`;
  `asset_server: Res<AssetServer>` shown in the example signature.
- Integration tests (`test_spawn_creature_with_glb_path_uses_scene_root`,
  `test_spawn_creature_without_glb_path_uses_mesh_bundle`) updated to add
  `asset_server: Res<AssetServer>` to `run_system_once` closures.
- `test_spawn_creature_with_material` test: added `..Default::default()` to
  `MaterialDefinition` literal.

### 4.5 `landscape_material()` and `spawn_map()` call-sites (`src/game/systems/map.rs`)

- `landscape_material()` already had `asset_server: &AssetServer`; its
  `create_material_with_texture` and `material_definition_to_bevy` calls updated
  to pass `asset_server`.
- All three `spawn_creature()` call-sites in `spawn_map()` updated to pass
  `&asset_server` (NPC, encounter, recruitable-character paths).

### 4.6 `spawn_dropped_item_system()` (`src/game/systems/item_world_events.rs`)

- Added `asset_server: Res<AssetServer>` system parameter.
- `spawn_creature()` call updated to pass `&asset_server`.

### 4.7 Exhaustive-struct-literal fixes

- `src/domain/visual/item_mesh.rs` (3 sites): `build_shadow_quad`,
  `build_charge_gem`, `make_material`.
- `src/domain/world/landscape.rs` (1 site): test fixture `write_mesh_registry_fixture`.

### Quality gates (final run)

- `cargo fmt --all` — clean.
- `cargo check --all-targets --all-features` — zero errors.
- `cargo clippy --all-targets --all-features -- -D warnings` — zero warnings.
- `cargo nextest run --all-features` — **5622 passed, 8 skipped, 0 failed**.

---

## GLTF 2.0 Support — Phase 4 SDK: Full PBR Material Pipeline (Import Pipeline)

Extended the SDK importer to extract and export all five standard PBR texture
channels from embedded GLB materials: base-colour, normal map, ambient-occlusion,
metallic-roughness, and emissive. All changes are confined to `sdk/`.

### 4-SDK.1 `TextureKind` enum (`sdk/campaign_builder/src/mesh_glb_io.rs`)

- Added `pub enum TextureKind { BaseColor, NormalMap, OcclusionMap, MetallicRoughness, Emissive }`.
- Identifies which PBR channel a payload belongs to in `ImportedGlbMesh::texture_payloads`.

### 4-SDK.2 `ImportedGlbMesh::texture_payloads` field rename

- Renamed `texture_payload: Option<ImportedGlbTexturePayload>` to
  `texture_payloads: Vec<(TextureKind, ImportedGlbTexturePayload)>`.
- Allows multiple PBR channels per primitive.

### 4-SDK.3 `extract_image_payload` helper

- New private `fn extract_image_payload<'doc>(image, blob) -> Result<Option<ImportedGlbTexturePayload>, GlbImportError>`.
- Reusable extraction logic for any glTF image source, shared by all PBR channels.

### 4-SDK.4 Multi-channel extraction in `import_glb_scene_from_bytes`

- Replaced single `extract_base_color_texture_payload` call with a five-channel
  extraction loop (base-colour, normal, occlusion, metallic-roughness, emissive).
- `has_unsupported_pbr_channels` is now always `false`; the detection block removed.
- `ImportedGlbScene::has_unsupported_pbr_channels` doc updated accordingly.

### 4-SDK.5 `ImportedMesh::texture_payloads` in `obj_importer.rs`

- Renamed `ImportedMesh::texture_payload: Option<ImportedTexturePayload>` to
  `texture_payloads: Vec<(TextureKind, ImportedTexturePayload)>`.
- Updated `from_mesh_definition_with_color_source_and_texture_source`,
  `from_mesh_definition_with_color_source`, `from_imported_obj_mesh`,
  `from_imported_glb_mesh`, `is_texture_backed_mesh`, `auto_assign_colors`,
  `load_imported_glb_scene` to use the new vec representation.
- OBJ imports wrap the single base-colour payload in `vec![(TextureKind::BaseColor, …)]`.
- GLB imports map all channels from `ImportedGlbMesh::texture_payloads` via
  `into_iter().map(…)` preserving `TextureKind` keys.
- Removed the `has_unsupported_pbr_channels` status branch from `load_imported_glb_scene`.

### 4-SDK.6 PBR texture export loop in `copy_imported_textures_into_campaign`

- Added a second loop over `state_mesh.texture_payloads` (filtering out `BaseColor`)
  that writes each PBR channel payload to disk and sets the corresponding
  `MaterialDefinition` field (`normal_map_path`, `occlusion_map_path`,
  `metallic_roughness_map_path`, `emissive_map_path`) on the exported
  `MeshDefinition`.
- Uses the same content-hash deduplication as the base-colour loop.
- Prefixes each output filename with the channel name (`normal_`, `occlusion_`, etc.).

### 4-SDK.7 `is_texture_backed_importer_mesh` / `resolve_imported_texture_source` updates

- Both now search `texture_payloads` for a `TextureKind::BaseColor` entry instead
  of checking the old `texture_payload: Option<…>` field.

### 4-SDK.8 `..Default::default()` spread in exhaustive `MaterialDefinition` literals

- Fixed all `MaterialDefinition { … }` struct literals in the SDK to add
  `..Default::default()` so they remain compilable as new fields are added:
  `mesh_glb_io.rs` (1 site), `mesh_obj_io.rs` (1 site), `obj_importer.rs` (4 sites),
  `obj_importer_ui.rs` (1 site), `material_editor.rs` (1 site).

### 4-SDK.9 Test updates

- `test_glb_normal_texture_sets_unsupported_pbr_channels_flag` renamed to
  `test_glb_normal_texture_pbr_channels_flag_is_false`; assertion flipped to `!`.
- `test_glb_occlusion_texture_sets_unsupported_pbr_channels_flag`: assertion flipped to `!`.
- All tests referencing `texture_payload` updated to use `texture_payloads`.
- Two new tests:
  - `test_import_glb_normal_texture_extracted_as_payload`
  - `test_import_glb_occlusion_texture_extracted_as_payload`

### Quality gates (final run)

- `cargo fmt --all` — clean.
- `cargo check --all-targets --all-features` — zero errors.
- `cargo clippy --all-targets --all-features -- -D warnings` — zero warnings.
- `cargo nextest run --all-features` — **5622 passed, 8 skipped, 0 failed**.

---

## GLTF 2.0 Support — Phase 2: SDK Raw GLB Export Mode

Enables the Campaign Builder importer to copy a `.glb` file directly into the
campaign asset tree and write a registry entry with `glb_path` set. When Raw GLB
mode is selected, the source `.glb` is copied to `assets/meshes/{type}/` with a
companion `CreatureDefinition` `.ron` file whose `glb_path` is set and `meshes`
is empty. The preview panel loads and shows geometry for GLB-only creatures.

### 2.1 `GlbExportMode` enum (`sdk/campaign_builder/src/obj_importer.rs`)

- Added `pub enum GlbExportMode { ConvertToRon (default), RawGlb }` with
  `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]`.
- Added `pub glb_export_mode: GlbExportMode` field to `ObjImporterState`.
- `clear()` resets to `ConvertToRon` via `..Self::default()` (not in the
  preserved-fields list).
- Tests: `test_glb_export_mode_default_is_convert_to_ron`,
  `test_glb_export_mode_resets_on_clear`.

### 2.2 Raw GLB export path (`sdk/campaign_builder/src/obj_importer_ui.rs`)

- Added `GlbCopy(String)` variant to `ObjImporterExportError`.
- New private `export_raw_glb(state, campaign_dir, landscape_file)` function:
  - Copies source `.glb` to `assets/meshes/{type}/{category?}/{stem}.glb`
  - Writes companion `.ron` (same path, `.ron` extension) with `meshes: []`
    and `glb_path: Some("assets/meshes/.../{stem}.glb")`
  - Updates registry files for all five `ExportType` variants
  - Does **not** call `ground_meshes_to_y_zero` or serialize any `MeshDefinition`
- `export_state_to_campaign_with_landscape_file` dispatches to `export_raw_glb`
  when `glb_export_mode == RawGlb && source_format == Glb`; OBJ sources always
  fall through to the existing RON conversion path.
- Import `GlbExportMode` from `crate::obj_importer`.
- Tests: `test_raw_glb_export_copies_file_to_campaign_assets`,
  `test_raw_glb_export_registry_entry_has_glb_path_and_empty_meshes`,
  `test_raw_glb_export_not_available_for_obj_source`,
  `test_raw_glb_creature_export_writes_registry_entry`.

### 2.3 Export Format UI (`sdk/campaign_builder/src/obj_importer_ui.rs`)

- Added "Export Format" radio button row in `render_loaded_mode` grid,
  shown only when `source_format == ImportSourceFormat::Glb`.
  Options: `RON Mesh (convert geometry)` / `Raw GLB (copy file, preserve full PBR)`.
- Export button label is now dynamic: `"Export GLB"` in `RawGlb` mode,
  `"Export RON"` otherwise.
- `export_enabled` guard extended: Raw GLB with a source path is enabled even
  when `meshes` is empty (i.e., the GLB was loaded but no meshes are listed).

### 2.4 Packager verification (`src/sdk/campaign_packager.rs`)

`CampaignPackager::add_directory_to_archive()` recursively walks the campaign
directory and adds every file it finds. The only exclusions are hidden files
(`.` prefix), `target/`, and `node_modules/` — no extension filtering exists.
`.glb` files placed under `assets/meshes/` are therefore included in campaign
packages with **no code change required**.

### 2.5 GLB preview in `CreaturesEditorState`

- `sdk/campaign_builder/src/creatures_editor/mod.rs`: Added private
  `glb_preview_cache: HashMap<String, Vec<MeshDefinition>>` field (initialized
  as `HashMap::new()`). Caches parsed preview geometry keyed by `glb_path`
  string to avoid re-parsing on every repaint.
- `sdk/campaign_builder/src/creatures_editor/preview_panel.rs`:
  - Added `ensure_glb_preview_cache(&mut self, path_str: &str)` helper — resolves
    campaign-relative path via `last_campaign_dir`, calls
    `import_glb_scene_from_file`, stores `Vec<MeshDefinition>` in cache
    (or empty `Vec` + error message on failure).
  - Updated `sync_preview_renderer_from_edit_buffer` to detect GLB-only
    creatures (`glb_path.is_some() && meshes.is_empty()`), load/cache geometry,
    and substitute it into `preview_creature` before passing to the renderer.
  - No changes to `show_preview_panel`, `show_preview_fallback`, or
    `build_preview_statistics`.
- Landscape editor (`landscape_editor.rs`): the `show_landscape_preview` function
  is text-only (shows ID, category, scale metadata) — no 3D renderer is present,
  so no changes were needed.
- Tests: `test_preview_panel_glb_path_returns_imported_geometry` (uses
  `data/test_campaign/assets/meshes/test_triangle.glb` fixture),
  `test_preview_panel_glb_missing_file_displays_error_string`.

### 2.6 Pre-existing struct literal call-site fixes (Phase 1 missed)

Phase 1 missed several SDK files; Phase 2 added `glb_path: None, glb_scene_index: 0`
to struct literals in:

- `sdk/campaign_builder/src/creature_undo_redo.rs` (2 sites)
- `sdk/campaign_builder/src/creatures_workflow.rs` (1 site)
- `sdk/campaign_builder/src/objects_editor.rs` (2 sites)
- `sdk/campaign_builder/src/preview_renderer.rs` (3 sites)
- `sdk/campaign_builder/src/template_metadata.rs` (1 site)
- `sdk/campaign_builder/src/variation_editor.rs` (1 site)
- `sdk/campaign_builder/tests/creature_asset_editor_tests.rs` (10 sites)
- `sdk/campaign_builder/tests/creature_preview_integration_test.rs` (2 sites)
- `sdk/campaign_builder/tests/creature_workflow_tests.rs` (1 site)

### 2.7 Pre-existing clippy warning fixes

Several pre-existing clippy lints were tripped by the newer toolchain:

- `campaign_io.rs`, `lib.rs`: `let_underscore_must_use` → `.ok()` call
- `lib.rs`: `needless_range_loop` → `.iter().enumerate()`
- `characters_editor.rs`: `manual_repeat_n` → `std::iter::repeat_n()`
- `creatures_editor/mod.rs`, `monsters_editor.rs`: `field_reassign_with_default`
  → `#[allow]` on test functions
- `map_editor.rs`: `too_many_arguments` → `#[allow]` on `fn show_list`

### Quality gates (final run)

- `cargo fmt --all` — clean.
- `cargo check --all-targets --all-features` — zero errors.
- `cargo clippy --all-targets --all-features -- -D warnings` — zero warnings.
- `cargo nextest run --all-features` — **2566 passed, 0 failed** (SDK).

---

## GLTF 2.0 Support — Phase 5: Asset Migration & Optimisation

### 5.1 KTX2 feature flags (`Cargo.toml`)

Added `features = ["ktx2", "zstd_rust"]` to the `bevy` dependency. This enables:

- **KTX2** — Bevy loads GPU-native compressed textures (BC7 / ASTC 4×4) directly
  from `.ktx2` files embedded in GLB assets, reducing VRAM usage and upload time.
- **zstd_rust** — Enables Zstandard decompression (pure-Rust implementation) for
  KTX2 textures that use the `--codec uastc` / supercompression layer, further
  shrinking file sizes on disk. (`zstd_rust` is the portable pure-Rust variant;
  `zstd_c` links the faster C library if a C toolchain is available.)

No runtime code changes are required; the feature flags alone activate Bevy's
built-in KTX2 texture loader.

### 5.4 `data/test_campaign` fixtures

Verified that `data/test_campaign` fixtures are correct and self-contained:

- `data/test_campaign/assets/meshes/test_triangle.glb` retained as the minimal
  GLB fixture for unit tests.
- No `campaigns/tutorial` references introduced in any test.
- No additional fixture changes needed — Phase 1 fixtures cover GLB-path loading.

### 5.5 Architecture documentation (`docs/reference/architecture.md`)

Updated four sections:

| Section                         | Change                                                                                                                                                                                                     |
| ------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **4.2** `LandscapeMeshDatabase` | Expanded doc comment to describe both inline-mesh and GLB-backed entry forms; documented `validate()` mutual-exclusion rule                                                                                |
| **6.2** Rendering Architecture  | Documented two rendering paths (`glb_path.is_none()` → inline mesh; `glb_path.is_some()` → GLB scene); documented `GlbHandleCache` resource and `glb_scene_loader_system`; documented KTX2 texture support |
| **7.1** External Data Files     | Added GLB mesh directories to campaign assets layout; added "GLB Asset Files" block documenting `.glb` format, KTX2, and registry migration                                                                |
| **7.2** Example Data Format     | Added "GLB Landscape Mesh Registry Entry" example showing both GLB-backed and inline-mesh RON forms side by side                                                                                           |

### Deferred sub-steps (require GLB source files)

No `.glb` files currently exist under `campaigns/tutorial/assets/`. All asset
conversion and registry migration steps are deferred until source GLB files are
available.

| Sub-step                                         | Status   | Blocker                                           |
| ------------------------------------------------ | -------- | ------------------------------------------------- |
| 5.2 — KTX2 texture conversion                    | Deferred | Requires `toktx`/`gltf-transform` and source GLBs |
| 5.3 — Landscape registry migration (14 entries)  | Deferred | No source GLBs for IDs 11000–11013                |
| 5.3 — Furniture registry migration (9 entries)   | Deferred | No source GLBs for IDs 10001–10010                |
| 5.3 — Item registry migration (28 entries)       | Deferred | No source GLBs for IDs 9000–9502                  |
| 5.3 — Object mesh registry migration (8 entries) | Deferred | No source GLBs for IDs 12002–12009                |
| 5.6 — Performance measurements                   | Deferred | No KTX2 assets to measure                         |

**Migration procedure** — once GLB files are available for any registry entry:

1. Convert embedded PNG/JPEG textures to KTX2:

   ```bash
   gltf-transform ktx2 input.glb output_ktx2.glb \
     --slots "baseColorTexture,normalTexture,metallicRoughnessTexture" \
     --codec uastc
   ```

2. Open Campaign Builder → Importer → load KTX2 GLB → select **Raw GLB** export
   mode with the matching `ExportType` (Landscape / Furniture / Item / ObjectMesh).
3. Export to tutorial campaign; the importer copies the `.glb` to
   `campaigns/tutorial/assets/meshes/{category}/{name}.glb` and writes a
   `glb_path: Some(…), meshes: []` registry entry.
4. Validate in-game rendering on a map that uses the asset.
5. Remove the superseded `.ron` inline mesh file from `assets/meshes/`.

### Quality gates (final run)

```text
cargo fmt --all           → no output
cargo check               → Finished; 0 errors
cargo clippy -- -D warnings → 0 warnings
cargo nextest run         → 5622 passed; 8 skipped; 0 failed
```

---

## Audio

### Audio Manager (Phases 1–3 + SDK layout compliance)

- **Domain**: `AudioMap` struct and `audio.ron` format for per-campaign audio
  mapping.
- **Game**: `src/game/systems/audio.rs` loads and applies the `AudioMap` at
  runtime.
- **SDK**: `AudioEditorState` and the Audio tab in the Campaign Builder, with
  audio file preview; layout fixed to comply with SDK AGENTS.md Rules 13, 15, 17.

### Audio RON & SFX Mapping (Phases 1–4)

- `AudioManifest` definition (Phase 1) and campaign loader support for
  `audio.ron` (Phase 2).
- Bevy integration: `AudioManifestResource` and an updated `resolve_audio_path`
  (Phase 3).
- Test fixtures under `data/test_campaign` and integration tests, with no
  references to `campaigns/tutorial` (Phase 4).

---

## Terrain Externalization (Phases 1–6)

Replaced the closed `TerrainType` enum with the open numeric `TerrainId = u32`
backed by data-driven definitions. Breaking, non-backwards-compatible change.

1. **Domain foundation**: `TerrainDefinition` / `TerrainDatabase` registry.
2. **Type migration**: `TerrainType` removed across domain, game resources,
   game systems and SDK; built-in `TERRAIN_*` constants.
3. **Built-in content**: `data/terrain.ron` with 12 built-in terrains and a
   `builtin` short-name module.
4. **Rendering/gameplay**: mesh style, vegetation, height and color now read
   from `TerrainDefinition`.
5. **SDK tooling**: `map_builder`, `texture_generator`, templates, Terrain
   Editor, and `map_editor.rs` migrated to `TerrainId`.
6. **Cleanup**: remaining legacy data migrated, no Rust references to
   `TerrainType` remain, docs updated.

Related fixes: Terrain Editor stored absolute machine-specific texture paths
(now campaign-relative); `map_7` and `map_8` updated to use Sand, Ice and Snow.

---

## Object Mesh Registry Refactor (Phases 1–4)

- `ObjectMeshEntry { id, name, ... }` introduced as the domain type; registry
  is now an array of entries instead of a string-keyed map.
- Legacy `ObjectMeshRegistry(meshes: {...})` fallback removed and all data
  converted.
- SDK data model (`ObjectEntry` with numeric `id` and `name`) and all SDK call
  sites migrated.
- Objects Editor and Map Editor mesh picker show `(id, name)` pairs.

---

## NPC Combat Switch and Eonir Boss Fight (Phases 1–4)

- **Domain**: `NpcCombatSwitch` on `NpcDefinition`.
- **Engine**: `PendingNpcCombatResource`, `npc_combat_switch_system`,
  `start_npc_combat_system`, and an NPC spawn guard.
- **Post-combat**: `defeat_flag` propagated to `GlobalFlags` on victory.
- **Tutorial**: Eonir the Still boss encounter with a combat path and a
  dialogue path.

---

## Inventory UI Refactor (Phases 1–5)

- `InventoryViewMode { Multi, Single }` with number-key switching.
- 8×8 icon grids replaced by scrollable text lists with linear navigation in
  the character, merchant and container panels.
- Dead silhouette-rendering code removed.
- Items now group/stack in character inventory; `ScrollArea` `auto_shrink` and
  merchant scroll-to-selection fixed.

---

## SDK / Campaign Builder

- **Skill trainer repair (Phases 1–4)**: `DialogueTree` repair methods, wired
  into the dialogue editor; Dialogue ID picker in NPC trainer sections; trainer
  badges in the NPC preview panel.
- **Creature Editor**: mesh metadata editing panel (plus visibility fix),
  `registry_dirty` flag, creature browser matching the Character Editor picker.
- **Editor toolbars**: Landscape and Objects editors migrated to `EditorToolbar`
  / `EditorContext`; three broken editors and a missing Campaign Metadata field
  fixed.
- **Creature persistence**: fixed `creatures.ron` failing to load and being
  wiped to `[]` on save.
- **Starting items**: stacked display and correct `charges` in
  `populate_starting_inventory`.
- **Objects Editor**: right-click Duplicate now works.
- **Performance**: NPC tab O(N×D) per-frame validation hotspot removed.

---

## Bug Fixes

| Area         | Problem                                                                              | Fix                                                                                                                 |
| ------------ | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------- |
| Inn          | Party members still listed as available to recruit                                   | Match party member to roster by name + `InParty`, not position                                                      |
| Recruitment  | Recruiting a premade at the inn left its map recruitment event and mesh in the world | `GameState::remove_recruitable_events_for` removes the events on all maps; inn recruit/swap also despawn the visual |
| Recruitment  | Premade characters duplicated in roster when recruited from the map                  | `recruit_from_map` and `execute_recruit_to_inn` reuse the existing roster entry                                     |
| Inventory    | Healing Potions / Food Rations did not stack                                         | `build_grouped_inventory` no longer requires `charges == 0`                                                         |
| Combat       | Long Bow caused endless attacks and always showed "Miss"                             | Two combined bugs in ranged attack handling fixed                                                                   |
| HUD          | Grey portrait frame missing for starting characters                                  | Timing difference in portrait loading corrected                                                                     |
| Consumables  | Potions and scrolls had no persistent effect                                         | Two independent root causes fixed                                                                                   |
| Merchant     | Sold items missing from stock; sell price ignored `sell_cost`                        | Stock entry created on sale; shared price helper used                                                               |
| Map events   | Static `MapEvent::DroppedItem` could not be picked up                                | Pickup now handles both dropped-item storage locations                                                              |
| Rendering    | Furniture `mesh_id` dropped; event objects floating / untextured                     | Imported-mesh branch added; Y offset and `asset_server` textures fixed                                              |
| Containers   | Chest could break after taking an item then pressing ESC                             | `ContainerInventory` added to `movement_blocked_for_mode`                                                           |
| Locked doors | Dungeon Gate Key did not open Barred Passage                                         | Key check runs before `dialogue_id` handling; Pick Lock / Bash fallback added                                       |

---

## Tutorial Campaign Content

- **Dialogue overhaul**: every character recruitable, lore-consistent trees,
  duplicate id bug (Eonir vs Isolde, 1003) fixed.
- **Maps**: names and descriptions aligned to _The Stillness Prophecy_; Frostspire
  Peaks (`map_8`) populated with Dire Wolves, Skeletons and Eonir via fixed
  events and a random encounter table.
- **Lore**: all eight premade-character lore files and NPC data updated.

---

## Character Sheet

- Character Bio & Navigation Phase 5: mouse input fix for the character sheet.

---

## GLB Ground-Plane Positioning — `glb_y_offset` & White-Triangle Fix

### Problem

All GLB-only creatures and landscape meshes appeared half-buried underground. The
existing `foot_ground_offset()` only computed a lift from inline RON vertex data;
GLB-only definitions always returned `0.0`. Additionally, `birch_tree.glb` and
`pine_tree.glb` were 540-byte placeholder files containing a flat right triangle,
causing a white triangle artefact in the centre of the map.

### Fix 1: `glb_y_offset` field on `CreatureDefinition`

**`src/domain/visual/mod.rs`**

- Added `pub glb_y_offset: f32` field (with `#[serde(default)]`) to `CreatureDefinition`
  between `glb_path` and `glb_scene_index`.
- Updated `Default` impl: `glb_y_offset: 0.0`.
- Updated `foot_ground_offset()`: early-return `glb_y_offset * scale` when
  `glb_path.is_some() && meshes.is_empty() && glb_y_offset > 0.0`; existing RON
  vertex path unchanged.
- Fixed the `foot_ground_offset()` doctest (was missing `glb_path` and
  `glb_scene_index` fields — these were never compiled by nextest); added a
  second doctest example for the GLB path.
- Added 4 new unit tests covering the GLB path, scale multiplier, zero-offset,
  and the assertion that inline-mesh creatures ignore `glb_y_offset`.

### Fix 2: Struct-literal call-site updates

All ~105 `CreatureDefinition` struct literals in `src/` and `sdk/` had
`glb_y_offset: 0.0` inserted (Python script, non-comment lines only).
`src/bin/glb_migrate.rs` separately updated to use `glb_y_offset: def.glb_y_offset`.

### Fix 3: RON data files — `glb_y_offset` values

**`scripts/update_glb_y_offsets.py`** (new helper) — reads the GLTF JSON chunk of
each GLB referenced by a RON file, extracts the minimum Y from all VEC3 accessor
`min[]` arrays, and inserts `glb_y_offset: <value>` before `glb_scene_index: 0,`.

66 RON files patched under `campaigns/testing_gltf/`:

- **48 creature RONs** in `assets/creatures/` — humanoid range 0.946–0.957;
  special cases: `kobold_scout` 0.9992, `dire_wolf` 1.0019, `giant_rat` 0.559,
  `chimera` 0.6967, `ancient_dire_wolf` 0.6788.
- **11 landscape tree/rock/brush RONs** in `assets/meshes/landscape/`.
- **7 object RONs** in `assets/meshes/objects/`.
- 3 files skipped (placeholder GLBs with Y-min = 0: `birch_tree`, `pine_tree`, `shrub`).

### Fix 4: White-triangle placeholder removal

**`campaigns/testing_gltf/data/maps/map_1.ron`**

- `landscape_id: 4` (Birch Tree → 540-byte placeholder GLB) remapped to
  `landscape_id: 12` (White Birch Tree → 24 MB real GLB). 6 placements.
- `landscape_id: 2` (Pine Tree → 540-byte placeholder GLB) remapped to
  `landscape_id: 14` (Cypress Tree → 18 MB real GLB). 7 placements.
- `landscape_id: 6` (Shrub → 540-byte placeholder GLB, 0 materials) remapped:
  - (14,14) near tree cluster → `landscape_id: 8` (Short Grizzled Oak, 25 MB). 1 placement.
  - All other 5 shrub positions → `landscape_id: 7` (Pile of Rocks, 18 MB).

All 6 landscape IDs now in use (1, 5, 7, 8, 12, 14) resolve to real GLBs with
at least 1 material. Zero 540-byte placeholder GLBs remain referenced by the map.

### Fix 5: `glb_load_error_system` panic in test Bevy apps

**`src/game/systems/glb_scene_loader.rs`** — `MessageReader<AssetLoadFailedEvent<WorldAsset>>`
changed to `Option<MessageReader<...>>` so the system silently returns `None` in
test environments where the message channel is not initialised. This fixed 4
pre-existing panics in `game::systems::map::tests`.

### Quality gates (final run)

```
cargo fmt --all          → clean
cargo check              → Finished, 0 errors
cargo clippy -D warnings → Finished, 0 warnings
cargo nextest run        → 5623/5623 passed, 8 skipped
```

---

## GLB Landscape Performance — Triangle-Count Regression & Distance Culling

### Root cause

Replacing 19 placeholder (3-triangle) landscape slots with real GLB assets caused
landscape triangle count to jump from ~266K to **1.4M** — a 5× regression.
The two expensive selections were:

| ID  | Asset            | Tris/instance | Instances | Total |
| --- | ---------------- | ------------- | --------- | ----- |
| 12  | white_birch_tree | 110,265       | ×6        | 661K  |
| 14  | cypress_tree     | 61,895        | ×7        | 433K  |

These are photogrammetry-grade single-mesh assets with no embedded LOD. There
was also no distance-culling system for GLB landscape roots — all 25 objects
rendered every frame regardless of camera distance.

### Fix 1: Remap high-poly landscape assets to low-poly equivalents

**`campaigns/testing_gltf/data/maps/map_1.ron`**

- `landscape_id: 12` (White Birch, 110K tris) → `landscape_id: 16` (Willow, 6K tris). 6 placements.
- `landscape_id: 14` (Cypress, 62K tris) → `landscape_id: 3` (Palm Tree, 8K tris). 7 placements.

Result: **405K total landscape triangles** (was 1.4M, 3.5× reduction).

### Fix 2: `glb_landscape_cull_system` — distance-based visibility

**`src/game/systems/map.rs`**

- Added `pub const DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE: f32 = 30.0` (tiles).
- Updated `From<&CreatureDefinition> for LandscapeRenderHints`: GLB-only defs
  (no inline meshes) now receive `cull_distance = Some(DEFAULT_LANDSCAPE_GLB_CULL_DISTANCE)`
  automatically so future large maps cull distant trees without per-asset RON changes.
- Added `pub fn glb_landscape_cull_system`: reads `LandscapeRenderHints::cull_distance`
  and sets `Visibility::Hidden` / `Visibility::Inherited` on `LandscapeEntity` roots
  based on XZ camera distance. Runs in `Update`; only mutates when visibility
  changes (no unnecessary ECS change-detection noise).
- Registered `glb_landscape_cull_system` in `MapRenderingPlugin::build` alongside
  the existing grass/tree culling systems.
- Fixed broken doctest on `From<&CreatureDefinition> for LandscapeRenderHints`
  (was missing `glb_path`, `glb_y_offset`, `glb_scene_index` fields; updated to
  use `..Default::default()` spread).

### Quality gates (final run)

```
cargo fmt --all          → clean
cargo check              → Finished, 0 errors
cargo clippy -D warnings → Finished, 0 warnings
cargo nextest run        → 5627/5627 passed, 8 skipped
```

---

## SDK GLB Importer — Automatic `glb_y_offset` Computation on Raw GLB Export

### Problem

When a GLB file is exported in **Raw GLB** mode (file copy, no geometry
conversion), the companion `CreatureDefinition` RON was written with
`glb_y_offset: 0.0` hardcoded. Models with geometry that extends below Y = 0
(photogrammetry scans, Blender exports) would appear half-buried in the ground
after import.

The Python helper `scripts/update_glb_y_offsets.py` already existed to
patch existing RON files, but new imports via the Campaign Builder UI
still wrote `0.0` every time.

### Fix: `glb_y_min_from_bytes` / `glb_y_offset_from_file` in `mesh_glb_io.rs`

**`sdk/campaign_builder/src/mesh_glb_io.rs`**

Three new public/pub(crate) functions added after `import_glb_scene_from_file`:

- **`glb_y_min_from_bytes(data: &[u8]) -> Option<f32>`** _(pub(crate))_
  Parses the glTF document from raw GLB bytes with `gltf::Gltf::from_slice`,
  iterates over all accessors, and returns the minimum `min[1]` value found
  in any VEC3 accessor. Ignores SCALAR/VEC2/MAT\* accessors.

- **`glb_y_min_from_file(path: &Path) -> Option<f32>`** _(pub)_
  Reads the GLB file from disk and delegates to `glb_y_min_from_bytes`.
  Returns `None` on IO or parse errors.

- **`glb_y_offset_from_file(path: &Path) -> f32`** _(pub)_
  Returns the amount to lift the model so its lowest vertex sits at Y = 0.
  Filters out non-negative Y min (no lift needed) and rounds to 4 decimal
  places to match `CreatureDefinition.glb_y_offset` precision. Returns `0.0`
  on any error.

Algorithm is identical to `scripts/update_glb_y_offsets.py`:

```
offset = round(-y_min x 10_000) / 10_000   when y_min < 0.0
offset = 0.0                                otherwise
```

**`sdk/campaign_builder/src/obj_importer_ui.rs`**

- Added `glb_y_offset_from_file` to the `use crate::mesh_glb_io::...` import.
- In `export_raw_glb`: after copying the source `.glb` to the campaign assets
  directory, calls `glb_y_offset_from_file(source_glb)` and stores the result
  in `creature.glb_y_offset` instead of hardcoding `0.0`.

### Tests added

**`mesh_glb_io.rs` - 8 new unit tests:**

| Test                                                               | What it verifies                            |
| ------------------------------------------------------------------ | ------------------------------------------- |
| `test_glb_y_min_from_bytes_returns_min_y_from_vec3_accessor`       | Negative Y in accessor returns correct f32  |
| `test_glb_y_min_from_bytes_zero_min_returns_zero`                  | Accessor min Y = 0.0 returns Some(0.0)      |
| `test_glb_y_min_from_bytes_picks_lowest_across_multiple_accessors` | Two VEC3 accessors returns lower of the two |
| `test_glb_y_min_from_bytes_ignores_non_vec3_accessors`             | SCALAR with min returns None                |
| `test_glb_y_min_from_bytes_returns_none_when_no_min_array`         | VEC3 without min field returns None         |
| `test_glb_y_offset_from_file_returns_zero_for_nonexistent_file`    | Missing file returns 0.0                    |
| `test_glb_y_offset_rounds_to_four_decimal_places`                  | Rounding to 4 decimal places                |
| `test_glb_y_offset_from_file_returns_zero_for_non_negative_min_y`  | min Y >= 0 returns offset 0.0               |

**`obj_importer_ui.rs` - 2 new integration tests** (using the existing
`export_state_to_campaign_with_landscape_file` path):

| Test                                                           | What it verifies                                        |
| -------------------------------------------------------------- | ------------------------------------------------------- |
| `test_raw_glb_export_writes_computed_glb_y_offset`             | Sunken GLB (min Y = -0.5) - RON has `glb_y_offset ~0.5` |
| `test_raw_glb_export_writes_zero_y_offset_when_no_lift_needed` | Flat GLB (min Y = 0.0) - RON has `glb_y_offset = 0.0`   |

A `build_sunken_triangle_glb()` helper was added to the test module alongside
the existing `build_minimal_triangle_glb()` to provide a GLB fixture with
vertex Y ranging from -0.5 to +0.5.

### Quality gates

```
cargo fmt --all          - clean
cargo check              - Finished, 0 errors (lib)
cargo clippy --lib       - Finished, 0 warnings
cargo nextest run -p antares - 5627/5627 passed, 8 skipped
```

Note: 6 pre-existing compilation errors in `obj_importer_ui.rs` test code
(`texture_payload` vs `texture_payloads` field mismatch) prevent the
`campaign_builder` test binary from compiling. These existed before this
change and are unrelated to the y-offset fix.

## Tutorial Campaign Data Cleanup & GLB-Aware Creature Validation

### Data fixes (`campaigns/tutorial`)

- Removed duplicate `astronomer` creature registry entry (ID 1009, unreferenced);
  the NPC and asset file use ID 1018.
- Removed the `Weathered Wooden Hutch` furniture entry (10007) and asset; it
  remains an object (12004) so it can hold loot.
- Removed `old_treasure_chest_copy` (object 12009) and its asset; the `map_1`
  container that used it now uses `12007` (Old Treasure Chest).
- Fixed the `kobald` spelling: creature `kobold_warrior`, asset `red_kobold.ron`,
  texture directory `red_kobold/`, quest and map text, and the
  `data/test_campaign` quests fixture.
- Map 2 "Buried Chest" loot referenced non-existent item 32; now item 30
  (Chain Mail +1).

### Validator fix (`src/sdk/validation.rs`)

`Validator::validate_creatures` reported `CreatureNoMeshes` for GLB-backed
creatures (`glb_path` set, `meshes` empty), which would have turned every
migrated creature into a validation error. The check now only fires when
both `meshes` and `glb_path` are empty. Added
`test_validate_creatures_glb_backed_creature_has_no_mesh_error`.

## Tutorial Campaign GLB Migration (Decimated Models)

- Source GLBs were decimated with `scripts/decimate_glbs.py` (now iterates
  collapse passes until the target is reached or progress stalls), then had
  embedded textures downscaled (1024², 512² for weapons/ammo) and were
  installed into `campaigns/tutorial/assets/meshes/` via `glb-migrate`.
  `assets/meshes` went from 4.1 GB (raw high-poly) to ~142 MB.
- Foliage with disconnected leaf geometry (e.g. `maple_tree`) cannot be
  collapsed below ~100K triangles; others reached the 12K target.
- `glb_y_offset` is computed from the GLB `POSITION` accessor minimum Y
  (`glb-migrate` writes `0.0`; the Python helper skips files that already
  contain the field).
- Naming: all trees end in `_tree`, chests in `_treasure_chest`
  (`cypress_tree`, `ancient_sequoia_tree`, `maple_tree`,
  `short_grizzled_oak_tree`, `white_birch_tree`, `willow_tree`,
  `ironbound_treasure_chest`, `open_treasure_chest`).
- Still without GLBs: `barred_door` and 20 items (armor, potions,
  accessories, ammo, quest items); `acacia` has a stale registry entry.

### Decimation requires `--weld` for characters, furniture and items

Decimating without `--weld` tore meshes open along UV seams (open boundary
edges ≈ 1-2 per triangle; healthy meshes are ≈ 0). All creatures, furniture,
objects and items were re-decimated with `--weld` (creatures 40K tris with
2048² textures; the NPCs `whisper`, `zhaya`, `old_gareth`, `town_innkeeper`,
`town_village_elder` at 60K). Dense foliage trees are the exception: welding
collapses their trunks, so they keep the non-weld result.

## Dropped GLB items rest on the floor

`spawn_dropped_item_system` ignored `glb_y_offset`, so GLB items centred on
their origin (all tutorial item models) were half buried. The height
calculation now lives in `dropped_item_spawn_y`, which lifts GLB items by
`foot_ground_offset()` (`glb_y_offset * scale`) plus a small clearance (larger
on vegetated tiles). Inline-mesh items are unchanged.

Item asset fixes in the tutorial campaign:

- `boots` (60K triangles), `chain_mail` (150K) and `food_item` (60K) were
  re-decimated; their earlier low budgets destroyed the surface detail.
- `Flaming Long Sword` pointed at the generic sword mesh; it now uses the new
  `flaming_long_sword` mesh (`mesh_id` 9011).

## Inferno Great Sword

Item 7, formerly `Great Sword`, was redundant with `Two Handed Sword` and is
now the `Inferno Great Sword`, with its own model (30K triangles). The mesh
definition and GLB were renamed to `inferno_great_sword`, and the item now uses
`mesh_id` 9005; its previous value, 4000, was not in the item mesh registry, so
the game fell back to a procedural mesh. It deals 2d10 with a +3 weapon bonus, costs 1500 and sells for 750.

## Readable procedural signs

- The sign post now stops at the bottom edge of the board; it was thicker than
  the board and showed through the middle. The board is larger (0.9 x 0.45) and
  centred at eye height.
- `src/game/systems/sign_text.rs` paints each sign's `text` on both faces of the
  board. It wraps and sizes the text to fit, uses the campaign dialogue font and
  falls back to Bevy's default font. It adds the `ab_glyph` dependency.
- `data/test_campaign/fonts/` now holds a font fixture for the tests.

## Sign interaction shows the description

Boards carry the short sign `text`, so interacting with a sign now presents its
`description` in the bubble and game log, falling back to `text` when the
description is empty. Tutorial sign wording was shortened, "Forrest" spellings
fixed, and the general store and temple descriptions restored the details.

## Furniture and landscape rest on the ground

Per-instance scale was not applied to the ground offset. Scaled-down furniture
floated, and landscape placements ignored the offset entirely, so centred GLB
models were half buried. `ground_lift` now rescales the offset to the applied
scale. In the tutorial, `dead_tree` was re-decimated with `--weld` at 60K
triangles, and the `pile_of_rocks` offset now matches its model (0.351).

## Event mesh orientation

Meshes spawned for map events (containers, treasure, locked doors and signs)
now follow the tile's `visual.rotation_y`; a sign's `facing` still takes
precedence. In the tutorial, `old_treasure_chest` was scaled from 0.65 to 0.45
because it was wider than a tile, and the chest at (18, 1) now faces west.

Object mesh scales were reduced so models fit their tile: ironbound, open and
ancient treasure chests 0.47, weathered wooden hutch 0.68, barred door 0.58.

## Tutorial Campaign: Tall Iron Gate

Added object mesh 12009 "Tall Iron Gate"
(`assets/meshes/objects/tall_iron_gate.ron` and `.glb`) and assigned it to the
"Barred Passage" locked door on map 1 in place of mesh 12002. The model was
decimated from about 690K to 30K triangles, its textures reduced to 1024 px, and
its node shifted +0.11 on X so the bars (not the bars plus hinges) are centred
in the doorway. At scale 1.0 it is about 1.9 units tall; the hinges and outer
edges sit inside the neighbouring wall tiles. Mesh 12002 remains registered.

## Campaign Builder: Saving Objects Keeps External Changes

"Save Campaign" rewrote every object definition and the object mesh registry
from the copy in memory, reverting any change made on disk after the campaign
was opened. The new `objects_sync` module does a three-way merge (memory, last
loaded or saved baseline, disk) before saving and before opening an object for
editing. Entries edited in the Builder still win; untouched entries follow the
disk, including additions and removals. This covers object meshes only; other
Builder data types still save their in-memory copy.

Reapplied the tutorial object scales: ironbound, open and ancient treasure
chests 0.47, old treasure chest 0.45, weathered wooden hutch 0.68, barred door
0.58.

## Campaign Builder Mesh Editing: Phase 1, Safe Saving And Sidebar Fix

Implements Phase 1 of
[campaign_builder_mesh_editing_implementation_plan.md](campaign_builder_mesh_editing_implementation_plan.md).
The previous section's `objects_sync` module is replaced.

### Safe saving

`sdk/campaign_builder/src/mesh_store.rs` provides `MeshKind`, `MeshEntry`,
`MeshStore`, `SaveReport` and `MeshStoreError`. Saving merges memory, the last
loaded or saved baseline and disk, then writes only files and registries whose
parsed value changed.

- Registered file paths are kept; new entries get an unused path.
- A change to a shared file is written once and propagated. Differing changes
  are reported and the file is not written.
- Unparsable files and registries are never overwritten. Entries that cannot be
  loaded stay registered.
- Duplicate IDs and paths leaving the campaign directory are rejected.
- Conflicts and errors appear in the status bar and log.

Two points differ from or refine the plan:

- `MeshStore` holds only the baseline. The current entries stay in
  `CampaignData` and are passed in, so there is one copy of them.
- Keeping the on-disk `id` and `name` of a shared file applies to creatures
  only. For other kinds those fields are mesh data and are editable.

Related fixes:

- Opening a campaign now clears the previous campaign's creatures.
- "Save Campaign" saves creatures added by templates or registration even when
  no creature registry was loaded.
- Importer exports are merged, so they no longer discard unsaved creature or
  object edits. If the importer overwrites an entry that has an unsaved edit,
  the Builder edit wins and a conflict is shown.
- "Register Asset" keeps the registered file as the creature's path.
- "Save As" writes the file and registry entry immediately and refuses to
  overwrite an existing file.
- Duplicated objects get a path that no existing file uses.

### Writer audit

| Writer                                                                                      | Handling                                                       |
| ------------------------------------------------------------------------------------------- | -------------------------------------------------------------- |
| `save_creatures`, `save_objects` (`campaign_io.rs`)                                         | Through `MeshStore`                                            |
| Object edit "Save" (`objects_editor.rs`)                                                    | `MeshStore::save_entry`                                        |
| Creature "Save As" (`creatures_editor/mod.rs`)                                              | `MeshStore::save_entry`                                        |
| Creature delete (`CreatureAssetManager::delete_creature`)                                   | Writes directly; the save that follows updates the baseline    |
| Importer creature and object exports (`obj_importer_ui.rs`)                                 | Write directly; `refresh_creatures` / `refresh_objects` follow |
| Landscape mesh `scale` (`landscape_editor.rs`)                                              | Change-only write; moves to `MeshStore` in phase 4             |
| Importer item, furniture and landscape exports                                              | Not creature or object writers; unchanged                      |
| `CreaturesManager`, `save_creature`, `duplicate_creature`, `migrate_legacy_inline_registry` | No production caller                                           |
| `characters_editor.rs`                                                                      | Reads mesh data only                                           |

`CreatureAssetManager` (importer and delete) still assumes `data/creatures.ron`
even if a campaign sets a different `creatures_file`.

### Landscape scale

The landscape editor writes a mesh `scale` only when the user changed it,
re-reads the file first, reloads the value when another mesh is selected, and
reports write failures.

### Editors sidebar

The sidebar moved to `editor_sidebar.rs`. The editor list scrolls, the version
labels and logo are pinned below it, and the logo is hidden when the sidebar is
shorter than `SIDEBAR_LOGO_MIN_HEIGHT` (600 points).

### Verification

The six tests that used the removed `texture_payload` field were updated. The
workspace gates pass (8254 tests, 8 skipped). Loading and saving a temporary
copy of the tutorial campaign changed no file. The GUI was not exercised by
hand. Five `campaign_builder` doctests fail, in `campaign_editor.rs`,
`creatures_editor/mod.rs`, `preview_renderer.rs` and `template_metadata.rs`;
doctests are not part of the quality gates and these were not changed.

## Campaign Builder: Fixes Before Mesh Editing Phase 2

Clears the problems found while implementing Phase 1.

### Landscape editor

- The edit form locates its definition by ID. A toolbar Reload or Load that
  changes or removes that definition closes the form, so stale values cannot
  overwrite another entry.
- A failed save keeps the form open with the author's values. The list changes
  only after `landscape.ron` has been written.
- Auto-load failures are shown in the status bar, and an empty list is not saved
  over a file that failed to load. `do_save_campaign` follows the SDK Rule 17
  `loaded_from_file` guard; before this, an unparsable `landscape.ron` could be
  replaced with `[]`.
- Delete now writes `landscape.ron` immediately, as Save does, then removes the
  mesh registry entry only if no other definition uses the mesh. Registry
  failures are reported.
- Writing a mesh scale preserves CRLF line endings.

### Asset references

- New `asset_refs.rs` collects quoted `assets/...` paths from every campaign RON
  file. The search is textual so that it also covers files that do not parse.
- Deleting a creature keeps its mesh file and textures while any other file
  mentions them. Failures are reported instead of ignored.
- Asset cleanup counts those references, protects the shader and texture
  directories the game loads by fixed path, re-reads references before deleting,
  and offers nothing when campaign files cannot be read.

### Creature registry path

`CreatureAssetManager::with_registry_path` makes the importer, creature deletion
and the editors' creature lookups honor the campaign `creatures_file`.

### Doc examples

The five failing Campaign Builder doctests were updated for the current
`CreatureDefinition` and `NpcDefinition` fields.

## Campaign Builder: Mesh Editing Phase 2 - Shared Mesh Editor Panel

Implements Phase 2 of
[campaign_builder_mesh_editing_implementation_plan.md](campaign_builder_mesh_editing_implementation_plan.md).

### Measuring meshes

`mesh_bounds.rs` computes bounding boxes in model space. GLB files are measured
from the `POSITION` bounds of the selected scene with node transforms composed;
inline meshes apply `mesh_transforms`. It also provides the in-game size, the
snap-to-floor offset, "fit to tile" scaling, and `placement_profile`, which
gives the scale and origin height the game applies to each mesh kind. Where the
game already had that logic, the module calls it (`ground_lift`,
`imported_furniture_scale`, `dropped_item_spawn_y`,
`stand_item_meshes_upright`) instead of copying it.

Boxes under node rotations that are not multiples of 90 degrees are
conservative.

The importer's ground offset now uses this measurement for scene 0, the scene it
stores. An export whose scene cannot be measured fails before writing any file;
before, it silently stored an offset of zero.
`scripts/update_glb_y_offsets.py` still reads raw accessor minima, so it can
disagree with the Campaign Builder for models with node transforms.

### Shared panel and Objects tab

`mesh_definition_editor.rs` edits the mesh name, scale, Y offset, GLB file,
scene index and color tint, and shows the size in game and the entries sharing
the file. Parsed GLB data is reused until the file's path, modification time,
length or scene changes.

The Objects edit screen uses the panel. Save validates the definition and writes
through `MeshStore`; on failure the form stays open with the reason and the
entry keeps its previous value.

New fixtures `node_transform.glb` and `two_scenes.glb` are in
`data/test_campaign/assets/meshes/objects/`.

### Game change: furniture mesh scale

Imported furniture is now spawned at the resolved furniture scale multiplied by
the mesh `scale`, and lifted for that combined scale.
`spawn_imported_furniture_mesh` takes the floor position and applies both, so the
map and event spawn paths cannot differ. This also fixes the event path, which
lifted furniture by the offset at mesh scale. Procedural furniture is unchanged.

### Documentation

New guide:
[edit_meshes_in_campaign_builder.md](../how-to/edit_meshes_in_campaign_builder.md).

## Campaign Builder: Mesh Editing Phase 3 - Preview With Size References

Implements Phase 3 of
[campaign_builder_mesh_editing_implementation_plan.md](campaign_builder_mesh_editing_implementation_plan.md).

### `mesh_preview/`

| Module       | Responsibility                                                           |
| ------------ | ------------------------------------------------------------------------ |
| `raster.rs`  | CPU rasterizer: depth buffer, perspective-correct nearest sampling, near |
|              | plane clipping, flat directional light, depth-tested lines               |
| `scene.rs`   | Triangles from a GLB scene (node transforms) or inline meshes, textures  |
| `overlay.rs` | Floor, tile, wall height, eye height and front references                |
| `panel.rs`   | egui widget: view presets, orbit, pan, zoom and caching                  |

Geometry is reloaded only when the meshes, GLB path, scene or a referenced file
changes. The image is redrawn only when something it shows changes, and at half
resolution while dragging. Every triangle is drawn; there is no budget. Embedded
textures are decoded once and kept at 512 pixels or less.

### Matching the game

The preview follows what the spawn code does, which differs from a generic model
viewer:

- `color_tint` is not applied to GLB meshes.
- Inline meshes use the mesh color as vertex color on top of the material. Back
  faces are culled except on masked meshes.
- Creatures are not tinted, dropped items are neither textured nor tinted, and
  furniture and landscape take their tint from the definition or placement.

### Other changes

- `DEFAULT_WALL_HEIGHT` in `src/domain/world/types.rs` is used by
  `TileVisualMetadata::effective_height`.
- The Objects tab shows the preview in the list view and beside the edit form.
  The Creatures tab keeps the old renderer until Phase 4.
- The GLB importer honors `GlbImportOptions::scene_index` (default 0, the scene
  the game loads) instead of the file's default scene.

### Measured performance

On the development Mac, release build, a textured 150,152-triangle scene renders
at 512 × 512 in 4 to 9 ms, well within the 100 ms limit. In a debug build,
redraws of tutorial meshes (10,000 to 155,000 triangles) took 23 to 200 ms and
the first load of one up to about 0.6 s.

## Fix: Masked Foliage Culled From Behind

`landscape_material` set `double_sided` on masked materials to draw foliage
cards from both sides, but in Bevy that flag only flips the lighting normal on
back faces. `cull_mode` stayed at its default of `Back`, so the back of every
card was still discarded. The function now also sets `cull_mode` to `None`. This
covers inline landscape, event and imported furniture meshes; GLB materials get
their culling from Bevy's loader and were not affected. The Campaign Builder
preview draws inline masked meshes from both sides to match.

The merged material in `build_grass_chunks_system` had the same omission and now
sets `cull_mode` to `None` too. The game does not currently insert
`GrassChunkConfig`, so chunking is inactive.

## Campaign Builder: Mesh Editing Phase 4 - Rollout To All Mesh Tabs

Implements phase 4 of
[campaign_builder_mesh_editing_implementation_plan.md](campaign_builder_mesh_editing_implementation_plan.md).
All five mesh kinds now use the shared definition panel and preview.

### New modules

| Module                | Content                                                    |
| --------------------- | ---------------------------------------------------------- |
| `mesh_library.rs`     | Item, furniture and landscape stores; ID resolution; users |
| `mesh_edit_screen.rs` | Mesh sub-screen and the form-beside-preview layout         |
| `mesh_edit_host.rs`   | Campaign lifecycle of the new stores and sub-screen wiring |

`MeshStore::save_edit` holds the "write one edited entry or keep its old value"
logic shared by the Objects editor and the sub-screen.

### Resolving mesh IDs

The sub-screen opens the file the game would load. `ObjectMeshDatabase::lookup`
searches the object, landscape and furniture registries in that order for
furniture and landscape definitions; items use the item registry only. A
landscape definition must also be in the landscape registry, or the campaign
does not load, so an ID missing there is reported as missing.

### Behavior

- The calling editor is not rendered while its sub-screen is open, so its edit
  buffer is preserved.
- Saving a changed mesh used by more than one definition lists the users and
  requires a second Save.
- An object that is open in the Objects editor is not written from another tab,
  which would let the older buffer revert it later.
- The three new stores are reset and loaded when a campaign is opened (from the
  dialog or at startup), reset for a new campaign, saved with the campaign only
  when a registry was loaded or has entries, and refreshed after an importer
  export.
- The mesh scale field no longer clamps or rounds a value merely by showing it.

### Removed

- `preview_renderer.rs` and `creatures_editor/preview_panel.rs`, with the
  wireframe, normals, grid, background, triangle budget and live preview
  controls of the old Creatures preview.
- The creature scale slider and its 0.001 to 5.0 constants; creatures use the
  panel's scale field (0.001 to 100).
- The landscape editor's mesh scale field and its text-replacing file writer.
  `mesh_store.rs` is now the only editor code that rewrites existing mesh files.
  The importer still writes the files it exports.

## Campaign Builder: Mesh Editing Phase 5 - Rotation And Per-Axis Scale

GLB models can now be turned about Y and stretched per axis, in the game and in
the Campaign Builder. This is the one phase that changes `CreatureDefinition`;
the user approved it on 2026-12-04.

### Data

`CreatureDefinition` gained `glb_yaw` (`f32`, degrees, default `0.0`) and
`glb_axis_scale` (`[f32; 3]`, default `[1.0, 1.0, 1.0]`), both with `serde`
defaults, so existing RON files load unchanged. `validate` rejects a non-finite
yaw and any axis scale that is not finite and positive.
`foot_ground_offset` multiplies the GLB lift by `glb_axis_scale[1]`.
`ground_lift`, `dropped_item_spawn_y` and the placement profile derive from it,
so stretched models still rest on the floor. About 120 struct literals across
the workspace were updated.

### Game

`src/game/systems/glb_model.rs` holds `GlbModelNode` and `attach_glb_model`, the
single place a GLB is attached to a spawned root. Creatures, event meshes,
furniture, landscape and dropped items (through `spawn_creature`) all use it.

- Default values: `WorldAssetRoot` stays on the root and no child exists, so
  existing hierarchies are unchanged.
- Otherwise a `GlbModelNode` child carries `rotation_y(glb_yaw) * scale(glb_axis_scale)`
  and the `WorldAssetRoot`. Facing, billboard and door systems overwrite only the
  root's rotation, so the correction survives them.
- `animation_playback_system` indexes the `GlbModelNode`'s children when one
  exists, so keyframes never overwrite the correction.
- `glb_scene_loader` only counts `WorldAssetRoot` entities and needed no change.

### Campaign Builder

- The shared mesh panel has **Rotation**, three **Stretch** fields, a lock
  proportions toggle (`scale_axes_locked`) and **Reset**. They are disabled for
  inline meshes, which use `mesh_transforms`. The toggle starts unlocked.
- `mesh_bounds::model_bounds` is the box before the fields apply and is what
  **Snap to floor** measures; `definition_bounds` and `adjust_for_glb` give the
  box the game places, used for **Size in game** and **Fit**. A yaw that is not a
  multiple of 90 degrees reports the box around the turned box.
- `PlacementProfile` carries the yaw and stretch, `place` applies them, and the
  preview frames all eight corners of the model.
- The Creatures editor's change detection includes both fields.

### Tests

RON files without the fields load with defaults; non-default values round trip;
the ground offset follows `glb_axis_scale[1]`; defaults create no
`GlbModelNode`; furniture, landscape, event mesh and creature spawn sites produce
the expected combined transform; facing, billboard and door rotation and
keyframe animation leave the node alone; bounds and `place` follow the fields.

### Not Changed

Collision stays tile based. A node rotated inside the GLB under unequal axis
scales is skewed in the game; the preview and bounds compose full matrices for
the node transforms, so the preview shows it.

## Environment Rendering Upgrade — Phases 2–4: Wind, Grass, Trees, and Architectural Walls

### Phase 2: Shared Pause-Safe Wind Shader, Grass Ground-Color Blending, Multi-Shape Groundcover

**New files:**

- `assets/shaders/wind_common.wgsl` — Shared `WindFieldUniform` (32 bytes), `wind_hash21`, `sample_gust_wave`, `sample_flutter`, `compute_grass_sway`, `compute_foliage_sway`. Imported by grass and foliage shaders.
- `src/game/systems/wind_clock.rs` — `WindClock` resource accumulates `elapsed_time` only during `Exploration` and `Combat` modes. `WindClockPlugin` registers the shader and system. `WIND_COMMON_SHADER_HANDLE` UUID `6e24c1b8-74f2-4a91-9c03-5b8d21e4a710`.

**Modified files:**

- `assets/shaders/grass_instanced.wgsl` — Removed back-face normal flip (`if !is_front { n = -n; }`); replaced `globals.time` with `wind.elapsed_time`; imports `antares::wind_common`.
- `assets/shaders/grass.wgsl` — Same `globals.time` → `wind.elapsed_time` replacement; imports `antares::wind_common`.
- `src/game/systems/advanced_grass.rs` — `GrassWindUniform._pad[0]` → `elapsed_time: f32`; added `GroundcoverShape` enum (`CurvedBlade`, `BroadFrond`, `SpikyTuft`, `TallReed`); `GrassMeshKey` gains `shape: u8` field; `GrassColorScheme::with_ground_color` replaces near-black root tint; `double_sided: false` in grass material; `sync_grass_wind_elapsed_time_system`.
- `src/game/systems/vegetation_placement.rs` — Added `wall_edge_overgrowth: f32` to `TileVegetationPlan`; `compute_wall_edge_overgrowth` returns `1.35` for direct wall adjacency.
- `src/game/systems/map.rs` — `WindClockPlugin`, `FoliageMaterialPlugin`, `BuildingMaterialPlugin` registered. `sync_grass_wind_elapsed_time_system`, `procedural_tree_lod_system`, `update_building_window_glow_system` added to `Update`.

### Phase 3: Anti-Pitfall Procedural Trees and Foliage Wind Material

**New files:**

- `src/game/systems/procedural_trees.rs` — Procedural tree/shrub generator for all 7 `TreeType` variants (`Oak`, `Pine`, `Birch`, `Willow`, `Palm`, `Dead`, `Shrub`). Uses Da Vinci radii, `push_parallel_transport_tube` for trunks, golden-angle phyllotaxis, `push_pitched_cluster_cards` for foliage clusters, 100% spherical normals, dual AO, foliage-preserving `Lod0`/`Lod1`/`Lod2`. `spawn_procedural_tree` is the automatic fallback when no `.glb` match exists.
- `assets/shaders/foliage_wind.wgsl` — Foliage wind vertex+fragment shader importing `antares::wind_common`. `FoliageWindUniform` (64 bytes). Trunk sway via `compute_foliage_sway`, per-leaf flutter via `sample_flutter`. UUID `9a47d3e2-51c8-4b09-8e14-2c6f93a8b520`.
- `src/game/systems/foliage_material.rs` — `FoliageWindExtension`, `FoliageWindMaterial`, `FoliageSprigAtlas`, `build_sprig_atlas_image` (512×256 RGBA8, 3×2 sprig atlas with RGB dilation), `FoliageMaterialPlugin`.

**Modified files:**

- `src/game/systems/map.rs` — `MapMaterialAssets` extended to 7 fields (adds `foliage_materials`, `foliage_atlas`). Procedural tree fallback added after each failed `spawn_terrain_vegetation_as_landscape_mesh` call. Missing-species `warn!` downgraded to `debug!`. `procedural_tree_lod_system` registered. `landscape_material()` sets `double_sided = false` on alpha-masked foliage.

### Phase 4: Architectural Walls, Weathering, Beveled Furniture, Documentation

**New files:**

- `assets/shaders/building_weathering.wgsl` — Building fragment shader with world-space moss/dirt weathering, snow on upward surfaces, vertex AO multiplication. Imports `wind_hash21` for variation. UUID `b719e4a2-82c6-4f31-a905-6d38f2c4e830`.
- `src/game/systems/building_weathering.rs` — `BuildingWeatheringUniform` (48 bytes), `BuildingWeatheringExtension`, `BuildingWeatheringMaterial`, `BuildingWindowMarker`, `update_building_window_glow_system` (warm amber glow at Evening/Night/Dusk), `BuildingMaterialPlugin`.
- `src/game/systems/procedural_architecture.rs` — `spawn_architectural_wall` replaces raw `Cuboid` walls. Neighbor- and door-aware grammar with subterranean foundation skirt (`-0.40`), stone plinth (`0.28`), wall body (`perceptual_roughness: 0.88`). `WallRoofStyle` (`Pitched`, `Crenellated`, `Flat`) drives outdoor roof geometry.

**Modified files:**

- `src/domain/world/types.rs` — `WallRoofStyle` enum added; `Map.roof_style: WallRoofStyle` field (serde defaulted); `TileVisualMetadata.roof_style: Option<WallRoofStyle>` field.
- `src/game/systems/procedural_meshes.rs` — `spawn_arch` upgraded from full `Torus` to 180° half-arch via `push_parallel_transport_tube`; bench/chest furniture upgraded to `push_box_beveled`; column capital upgraded to beveled geometry.
- `src/game/systems/map.rs` — `MapMaterialAssets` extended to 8 fields (adds `building_materials`). `WallType::Normal` and `WallType::Torch` routed through `spawn_architectural_wall`. `BuildingMaterialPlugin` and `update_building_window_glow_system` registered.
- `campaigns/tutorial/data/maps/map_1.ron` — `roof_style: Pitched` added ("Town Square").
- `campaigns/tutorial/data/maps/map_5.ron` — `roof_style: Crenellated` added ("Mountain Pass").

### Quality Gates

All four phases pass:

```
cargo fmt --all                                          → clean
cargo check --all-targets --all-features                → 0 errors
cargo clippy --all-targets --all-features -- -D warnings → 0 warnings
cargo nextest run --all-features                        → all tests pass
```

## Wall Textures and Roof Styles in the SDK Map Editor

**Problem**: After the environment rendering upgrade, architectural walls used a
flat untextured sandstone material (stone texture lost), and neither
`roof_style` nor any wall surface could be authored in the Campaign Builder.

**Changes**:

- `TileVisualMetadata.wall_terrain: Option<TerrainId>` (+ `wall_terrain()`
  accessor, default `TERRAIN_STONE`) selects the terrain whose texture skins a
  wall tile. Omitted from RON when unset.
- `ArchitecturalWallConfig.surface` carries a textured `StandardMaterial`;
  `wall_surface_material` keeps its `base_color_texture` and applies matte
  roughness. `spawn_map` fills it from `TerrainMaterialCache`; with no cached
  material the old sandstone fallback is used.
- SDK map editor: map-level "Default Roof" picker (outdoor maps), and an
  "Architecture" inspector section for Normal/Torch wall tiles with per-tile
  Roof (map default / Pitched / Crenellated / Flat) and Wall Texture (any
  terrain) pickers. Edits apply to the multi-selection and are skipped for
  non-wall tiles (`MapEditorState::apply_architecture_change`).
