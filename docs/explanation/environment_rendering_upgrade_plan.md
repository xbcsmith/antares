# Antares Environment Rendering Upgrade Implementation Plan

## Overview

This plan defines a four-phase visual upgrade on top of the existing
`pr-environment-rendering` branch in `antares` (Bevy `0.19`, WGSL shaders,
`1x1`-tile grid maps). Rather than discarding the branch, it retains the
branch's `16x16` chunked terrain, GPU 4-layer splat atlas, animated PBR water,
and slope-aligned instanced grass while fixing the four mountain rendering
defects via **Option M1** (low terrain foothills plus procedural craggy rock
peak clusters), polishing grass root blending and shared pause-safe wind,
re-introducing anti-pitfall procedural trees as the zero-`.glb` fallback behind
the `.glb` landscape registry, and upgrading raw wall/furniture cuboids into
architectural modules with world-space ground weathering.

| Architectural Decision                  | Specification                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Retain `pr-environment-rendering` base  | Keep `terrain_chunks.rs`, `terrain_splat_material.rs`, `water_material.rs`, `terrain_materials.rs`, and `grass_instancing.rs`; fix only the localized mountain, splat-normal, grass, tree, and wall defects on top of them.                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Option M1 hybrid mountains              | Restrict `TerrainHeightField` mountain lift to low grounded foothills (`height <= 0.55`, radius `0.55..=0.72` tiles so walkable neighbors stay flat) and render mountain massifs as deterministic procedural craggy rock peak meshes driven by `RockVariant` (`Smooth`, `Jagged`, `Layered`, `Crystal`), with sunken bases (`-0.65` units), ridged facets, upward-normal snow/moss accents, and spawn-time `+-0.15` XZ jitter + `0.90..=1.15` non-uniform XZ scale + 90-deg mask-rotated yaw to eliminate range repetition.                                                                                                                      |
| Slope-driven cliff splat & fixed normal | Fix UDN triplanar normal swizzle/sign math in `assets/shaders/terrain_splat.wgsl` and add a `cliff_layer_index` override in `TerrainSplatUniform` so any steep slope (`abs(world_n.y) < triplanar_slope_cos`) blends into rock instead of stretching grass or dirt vertically.                                                                                                                                                                                                                                                                                                                                                                   |
| Shared pause-safe WGSL wind             | Embed `assets/shaders/wind_common.wgsl` (`#define_import_path antares::wind_common`) with a `WindClock` resource that halts accumulation outside active exploration/combat (`GameMode::Menu`, dialogs), shared by `grass_instanced.wgsl`, `grass.wgsl`, and `foliage_wind.wgsl`, applying lightweight sway-normal tilt on grass and trunk-sway-only tilt on trees.                                                                                                                                                                                                                                                                               |
| Procedural trees with `.glb` override   | Re-introduce a pure-Rust anti-pitfall tree/shrub generator (Da Vinci radii, Parallel Transport tubes, sunken 5-lobe root flare, golden-angle phyllotaxis, 4-card dual-angle twig clusters, 100% spherical normals with `double_sided: false`, RGB-dilated `512x256` sprig atlas, foliage-preserving `Lod2`, and `FoliageWindExtension` with `AlphaMode::Mask(0.45)` shadow prepass UV pass-through) as the automatic fallback whenever a campaign has no `.glb` override for a species; keep existing `.glb` trees in `campaigns/tutorial` untouched on this branch (exercising the `.glb` override path).                                       |
| Architectural walls & beveled props     | Replace glossy `perceptual_roughness = 0.5` `WallType::Normal` cuboids with neighbor- and door-aware plinth + wall + trim + data-driven `WallRoofStyle` (`Pitched` with neighbor-aligned roof ridges, `Crenellated`, `Flat`) modules (`perceptual_roughness = 0.86..=0.92`), `TimeOfDay`-driven night window glow, `BuildingWeatheringExtension` world-space ground moss/dirt (anchored at `0.0` ground height above the `-0.40` skirt) + `snow_coverage` blending, and micro-beveled vertex-AO furniture/arches. `map_1.ron` ("Town Square") uses `WallRoofStyle::Pitched` and `map_5.ron` ("Mountain Pass") uses `WallRoofStyle::Crenellated`. |
| Bevy `0.19` & headless test parity      | Every new shader embeds via `include_str!` under a fixed `uuid_handle!`, every new asset registers via `ensure_asset_registered` (`src/game/systems/map.rs#L477-L485`), and `MapMaterialAssets` stays within Bevy's 16-parameter system limit while degrading cleanly in `MinimalPlugins` tests.                                                                                                                                                                                                                                                                                                                                                 |

## Current State Analysis

### Existing Infrastructure

| Subsystem                     | Location                                                                                                                                                                                                                                       | Current Behavior on `pr-environment-rendering`                                                                                                                                                                       |
| ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Continuous terrain height     | [terrain_height.rs](../../src/game/systems/terrain_height.rs#L48-L633)                                                                                                                                                                         | `TerrainHeightField` computes `4`-subdiv/tile grid with outdoor `Fbm<Perlin>` relief (`+-0.15`), water beds (`-0.15`), hard `0.0` wall pinning, and `smooth_peak` mountain bumps (`peak = 3.0`, radius `1.0..=1.6`). |
| Subdivided terrain & water    | [terrain_chunks.rs](../../src/game/systems/terrain_chunks.rs#L56-L291), [terrain.rs](../../src/game/components/terrain.rs#L34-L71)                                                                                                             | Emits `16x16`-tile `TerrainChunk` meshes with shared seam normals/tangents and `WaterChunk` meshes with shoreline proximity in `ATTRIBUTE_COLOR.a`.                                                                  |
| GPU 4-layer terrain splatting | [terrain_splat_material.rs](../../src/game/systems/terrain_splat_material.rs#L83-L514), [terrain_splat.wgsl](../../assets/shaders/terrain_splat.wgsl#L80-L403)                                                                                 | Packs `512x512xN` albedo and normal/roughness 2D arrays, `control_map` (`Rgba8Uint`), `weight_map` (`2W x 2H`), stochastic anti-tiling, and triplanar UV projection on steep faces.                                  |
| Animated PBR water            | [water_material.rs](../../src/game/systems/water_material.rs#L105-L304), [water.wgsl](../../assets/shaders/water.wgsl#L37-L101)                                                                                                                | Dual counter-scrolling normal ripples, Schlick Fresnel shallow/deep blending, animated shoreline foam, and `64x64` procedural normal fallback.                                                                       |
| Instanced & per-entity grass  | [advanced_grass.rs](../../src/game/systems/advanced_grass.rs#L1045-L1760), [grass_instancing.rs](../../src/game/systems/grass_instancing.rs#L155-L406), [grass_instanced.wgsl](../../assets/shaders/grass_instanced.wgsl#L41-L197)             | `48`-byte `GrassInstanceGpu` with `@location(13)` `i_tint`, heightfield slope alignment, `GRASS_NORMAL_UP_BLEND = 0.55`, and single curved-card clump geometry.                                                      |
| Vegetation & map spawning     | [map.rs](../../src/game/systems/map.rs#L477-L511), [map.rs](../../src/game/systems/map.rs#L1258-L1349), [map.rs](../../src/game/systems/map.rs#L2203-L2650), [vegetation_placement.rs](../../src/game/systems/vegetation_placement.rs#L1-L200) | `MapMaterialAssets` (`5` fields) bundles terrain/water/grass assets; `advanced_trees.rs` was deleted so trees only spawn when `.glb` landscape definitions match; walls spawn as raw `Cuboid` boxes.                 |
| Procedural props & domain     | [procedural_meshes.rs](../../src/game/systems/procedural_meshes.rs#L1905-L2991), [types.rs](../../src/domain/world/types.rs#L44-L106), [wind.rs](../../src/domain/world/wind.rs#L24-L116)                                                      | Domain already defines `RockVariant`, `TreeType`, `WallType`, `GrassDensity`, `CampaignWindConfig`, and `TimeOfDay`; furniture and arches use un-beveled `Cuboid`/`Cylinder`/`Torus` primitives with zero vertex AO. |

### Identified Issues

1. **Stretched "gumdrop" mountains & green cliffs**: `MOUNTAIN_FALLOFF_RADIUS`
   (`1.0..=1.6` tiles) in
   [terrain_height.rs](../../src/game/systems/terrain_height.rs#L55-L63) lifts
   walkable neighboring grass/dirt tiles onto steep ~72-degree ramps with soft
   cubic shoulders;
   [terrain_splat.wgsl](../../assets/shaders/terrain_splat.wgsl#L292-L296) never
   switches the material layer to rock on steep slopes, stretching grass
   vertically up mountain flanks.
2. **Broken triplanar normals & wall-seam tears**:
   [terrain_splat.wgsl](../../assets/shaders/terrain_splat.wgsl#L192-L204) mixes
   un-normalized side vectors with wrong tangent axis signs, skewing mountain
   lighting;
   [terrain_height.rs](../../src/game/systems/terrain_height.rs#L316-L328)
   hard-pins wall-incident vertices to `0.0` with no transition blend, tearing
   adjacent terrain relief.
3. **Grass back-face normal flip & dark root seam**:
   [grass_instanced.wgsl](../../assets/shaders/grass_instanced.wgsl#L180-L182)
   flips `n = -n` on back faces before blending up,
   [advanced_grass.rs](../../src/game/systems/advanced_grass.rs#L1207-L1211)
   hardcodes near-black roots (`[0.08, 0.12, 0.06]`) instead of matching the
   underlying tile terrain albedo, and wind reads raw `globals.time`.
4. **Missing procedural tree fallback & foliage normal flip**: Deleting
   `advanced_trees.rs` left campaigns without `.glb` tree meshes with bare
   forests ([map.rs](../../src/game/systems/map.rs#L1277-L1286)), and
   [map.rs](../../src/game/systems/map.rs#L2206-L2209) forces
   `double_sided = true` on alpha-masked foliage cards, flipping back-face
   normals dark.
5. **Glossy box walls & raw primitive furniture**:
   [map.rs](../../src/game/systems/map.rs#L2579-L2650) spawns `WallType::Normal`
   as raw `Cuboid` boxes with `perceptual_roughness: 0.5` and no plinth, trim,
   roof, night glow, or ground-contact weathering; `spawn_arch` at
   [procedural_meshes.rs](../../src/game/systems/procedural_meshes.rs#L2890)
   renders a full `Torus` ring.

## Implementation Phases

### Phase 1: Core Procedural Geometry Builder, Option M1 Hybrid Mountains, and Terrain Splat Fixes

#### 1.1 Foundation Work

1. Create `src/game/systems/proc_mesh_core.rs` and export
   `pub mod proc_mesh_core;` from
   [systems/mod.rs](../../src/game/systems/mod.rs) with SPDX header, `///` doc
   comments, and runnable doctests on every public item:

   | Symbol                         | Exact Specification                                                                                                                                                                                                                                                                               |
   | ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `ProcMeshLod`                  | Unit enum `Lod0`, `Lod1`, `Lod2` (`Debug, Clone, Copy, PartialEq, Eq, Hash`).                                                                                                                                                                                                                     |
   | `ProcMeshBuilder`              | Accumulates `positions: Vec<[f32; 3]>`, `normals: Vec<[f32; 3]>`, `uvs: Vec<[f32; 2]>`, `uv1s: Vec<[f32; 2]>` (`ATTRIBUTE_UV_1`), `colors: Vec<[f32; 4]>` (`ATTRIBUTE_COLOR`, linear RGBA), and `indices: Vec<u32>`. `finish(self) -> Mesh` emits `TriangleList` with all 6 attributes + indices. |
   | `push_parallel_transport_tube` | Extrudes a 3D spine `&[Vec3]` with per-station `(radius, uv1, ao)` using Bishop frames (`Quat::from_rotation_arc(t_prev, t_curr) * n_prev` + Gram-Schmidt re-orthogonalization), arc-length `V` UVs, and optional closed tip cap; zero bark twist on 3D curves.                                   |
   | `push_icosphere_blob`          | Subdivided icosphere (`subdiv` `1..=3`) displaced by deterministic 3D ridged/value noise (`jaggedness`, `terrace_steps`, `vertical_squash`), `facet_sharpness` lerp (`0.0` smooth to `1.0` flat face normal), upward-normal `top_accent_color` blend, and `uv1 = [height_above_ground, 0.0]`.     |
   | `push_pitched_cluster_cards`   | Emits 4 curved/crossed leaf sprig cards per twig cluster (`2` shallow `+-25 deg` + `2` steep `65 deg` at `Lod0`; `2` pitched cards at `Lod1`/`Lod2`), UV-mapped to a `3x2` atlas cell with `2.0`-texel inset, overwriting normals with 100% outward spherical vectors and dual vertex AO.         |
   | `push_box_beveled`             | Emits a micro-beveled cuboid (`bevel_m` clamped to `<= 0.18 * min_dim`) with smooth chamfer normals, world-scaled box UVs, per-vertex AO, and `uv1 = [y_above_ground.max(0.0), variation_hash]` (anchored at `0.0` ground contact, never bottom of sunken skirts).                                |
   | `push_prism_roof`              | Emits pitched gabled/hipped roof slopes with eave soffit underside and ridge beam, outward normals, and `uv1 = [y_above_ground.max(0.0), 0.0]`.                                                                                                                                                   |
   | `splitmix64_seed`              | Deterministic `u64` hash mixer for reproducible terrain, mountain, tree, and wall variants across reloads.                                                                                                                                                                                        |

2. Refactor mountain and wall elevation constants in
   [terrain_height.rs](../../src/game/systems/terrain_height.rs#L48-L416) for
   **Option M1** (low foothills on the heightfield; actual tall massifs come
   from procedural rock peak meshes):

   | Constant / Behavior                    | Old Value (`pr-environment-rendering`) | New Option M1 Value & Invariant                                                                                                                            |
   | -------------------------------------- | -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `MOUNTAIN_FOOTHILL_MAX_HEIGHT` (new)   | `DEFAULT_MOUNTAIN_PEAK_HEIGHT = 3.0`   | `0.55` world units (`mountain_foothill_height = (peak * 0.18).min(0.55)`), keeping terrain foothills gentle (`<= 35 deg`) so grid triangles never stretch. |
   | `MOUNTAIN_FALLOFF_RADIUS_BASE` / `MAX` | `1.0` / `1.6` tiles                    | `0.55` / `0.72` tiles (`MOUNTAIN_SEARCH_RADIUS_TILES = 1`), preventing steep ramps from bleeding across adjacent walkable tiles.                           |
   | `WALL_BLEND_RADIUS` (new)              | Hard snap `0.0` on wall-incident verts | Vertices on wall tiles stay `0.0`; non-wall vertices within `0.35` tiles smoothly `smoothstep`-lerp relief/foothill height to `0.0`, eliminating tears.    |

3. Fix `TerrainSplatUniform` and `assets/shaders/terrain_splat.wgsl`:
   - In
     [terrain_splat_material.rs](../../src/game/systems/terrain_splat_material.rs#L83-L143),
     add `pub cliff_layer_index: u32` and `pub _pad_cliff: u32` (resolved from
     `TERRAIN_MOUNTAIN`, falling back to `TERRAIN_STONE`, then `0`) and set
     `DEFAULT_TRIPLANAR_SLOPE_COS = 0.82` (~35 deg cliff onset).
   - In [terrain_splat.wgsl](../../assets/shaders/terrain_splat.wgsl#L192-L205),
     replace the broken `n_x`/`n_z` normal sum with proper UDN triplanar world
     projection (`uv_zy = world_pos.zy` maps `n_zy.x -> +Z`, `n_zy.y -> +Y`,
     `n_zy.z * sign(world_n.x) -> X`; `uv_xy = world_pos.xy` maps
     `n_xy.x -> +X`, `n_xy.y -> +Y`, `n_xy.z * sign(world_n.z) -> Z`; normalize
     each axis normal before `tri_w` weighting).
   - In [terrain_splat.wgsl](../../assets/shaders/terrain_splat.wgsl#L292-L353),
     when `cliff_factor > 0.001`, sample `params.cliff_layer_index` via
     `sample_layer_with_triplanar` and mix `blended_albedo`,
     `blended_world_normal`, and `blended_roughness` by `cliff_factor`, ensuring
     steep terrain slopes always display rock rather than stretched grass.

#### 1.2 Add Foundation Functionality

1. Create `src/game/systems/procedural_mountains.rs` and export
   `pub mod procedural_mountains;` from
   [systems/mod.rs](../../src/game/systems/mod.rs):

   | Symbol / Rule                   | Specification                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
   | ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `MountainPeakMarker`            | `Component` (`map_id: MapId`, `origin: Position`) tagging procedural mountain massif entities for map unload cleanup alongside `MapEntity`.                                                                                                                                                                                                                                                                                                                                   |
   | `MountainTileShape`             | Inspects 4-connected `TerrainMeshStyle::Mountain` neighbors (`n`, `s`, `e`, `w`) and `tile.visual.height` (default `3.0`, clamped `1.2..=8.0`) plus `tile.visual.rock_variant` (default `RockVariant::Jagged`). Interior mountain tiles rise `1.25x` higher than border tiles to form continuous ridge spines.                                                                                                                                                                |
   | `RockVariant` geometry profiles | `Jagged`: `3..=5` overlapping asymmetric ridged-noise spires (`facet_sharpness: 0.72`, `jaggedness: 0.34`, `terrace_steps: 0.0`); `Layered`: stepped mesa/strata ledges (`facet_sharpness: 0.65`, `terrace_steps: 5.0`); `Smooth`: weathered alpine domes (`facet_sharpness: 0.25`, `jaggedness: 0.18`); `Crystal`: faceted hexagonal prism spires (`facet_sharpness: 0.95`, subtle trim specular `roughness: 0.35`).                                                         |
   | Sunken grounding & shading      | Every peak cluster sinks `-0.65` units below the tile's `TerrainHeightField::sample(wx, wz)` so no base gap ever appears on sloped foothills; upward-facing vertices (`n.y > 0.58`) blend `top_accent_color` (snow above `65%` height or mossy scree on lower flanks); basal vertices bake ground AO (`0.55..=1.0`) into `ATTRIBUTE_COLOR`.                                                                                                                                   |
   | `MountainMeshCache`             | Caches generated `Handle<Mesh>` per `(RockVariant, canonical_neighbor_mask_u8, height_bucket_u8, variant_bucket_u8)` (capped at `4` variants per canonical shape bucket) inside `ProceduralMeshCache`. At spawn time, derives deterministic `splitmix64_seed` XZ jitter (`+-0.15` tiles), non-uniform XZ scale (`0.90..=1.15`), and 90-deg yaw permutations (remapping `neighbor_mask_u8` into canonical rotated orientation) so large ranges never repeat in a visible grid. |

#### 1.3 Integrate Foundation Work

1. In [map.rs](../../src/game/systems/map.rs#L2427-L2440), when a tile resolves
   to `TerrainMeshStyle::Mountain`, spawn the cached procedural mountain peak
   cluster via `procedural_mountains::spawn_mountain_peak` (using the cached
   `TERRAIN_MOUNTAIN` normal-mapped matte `StandardMaterial` with
   `perceptual_roughness: 0.90`, `reflectance: 0.20`, and optional
   `tile.visual.color_tint`) anchored on `height_field.sample(wx, wz)` with
   `MapEntity(map.id)`, `TileCoord(pos)`, and `MountainPeakMarker`.
2. Verify `TerrainHeightField` camera/prop sampling tests in
   [terrain_height.rs](../../src/game/systems/terrain_height.rs#L636-L959) are
   updated for `MOUNTAIN_FOOTHILL_MAX_HEIGHT = 0.55` and `WALL_BLEND_RADIUS`.

#### 1.4 Testing Requirements

- `src/game/systems/proc_mesh_core.rs`: table-driven
  `test_proc_mesh_builder_primitives_produce_valid_normals_uvs_and_indices`
  covering `push_parallel_transport_tube` (adjacent ring normal dot `> 0.85` on
  a 90-deg 3D curve), `push_icosphere_blob`, `push_box_beveled`, and
  `push_prism_roof`.
- [terrain_height.rs](../../src/game/systems/terrain_height.rs):
  `test_option_m1_mountain_foothill_keeps_walkable_neighbors_gentle_and_blends_walls`
  verifying mountain foothills cap at `<= 0.65`, walkable neighbors beyond
  `0.72` tiles receive zero mountain bleed, and wall transitions have bounded
  slope.
- [terrain_splat_material.rs](../../src/game/systems/terrain_splat_material.rs):
  `test_terrain_splat_uniform_cliff_layer_and_triplanar_shader_valid` verifying
  `cliff_layer_index` resolves `TERRAIN_MOUNTAIN` and `terrain_splat.wgsl`
  contains the cliff layer mix.
- `src/game/systems/procedural_mountains.rs`: table-driven
  `test_build_mountain_peak_all_rock_variants_grounded_and_faceted` across all 4
  `RockVariant`s verifying sunken skirt (`min_y <= -0.55`), interior tiles
  taller than border tiles, finite unit normals, and cache reuse.

#### 1.5 Deliverables

Rule: As each deliverable is completed, update its checkbox from `[ ]` to `[x]`
and append `(completed)`.

- [x] `src/game/systems/proc_mesh_core.rs` implemented and exported with all
      shared procedural primitives and unit tests. (completed)
- [x] `src/game/systems/terrain_height.rs` updated to Option M1 foothill heights
      and smooth wall-border elevation blending. (completed)
- [x] `src/game/systems/terrain_splat_material.rs` and
      `assets/shaders/terrain_splat.wgsl` updated with `cliff_layer_index` slope
      override and corrected UDN triplanar normal math. (completed)
- [x] `src/game/systems/procedural_mountains.rs` created and wired into
      `src/game/systems/map.rs` for all 4 `RockVariant`s. (completed)
- [x] Phase 1 unit tests and doctests passing. (completed)

#### 1.6 Success Criteria

- `cargo fmt --all -- --check`, `cargo check --all-targets --all-features`, and
  `cargo clippy --all-targets --all-features -- -D warnings` exit `0`.
- `cargo nextest run --all-features` exits `0`.

---

### Phase 2: Shared Pause-Safe Wind Shader, Grass Ground-Color Blending, and Multi-Shape Groundcover

#### 2.1 Feature Work

1. Create `assets/shaders/wind_common.wgsl` and `src/game/systems/wind_clock.rs`
   (exported from [systems/mod.rs](../../src/game/systems/mod.rs)):

   | Artifact / Symbol                         | Specification                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
   | ----------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `WIND_COMMON_SHADER_HANDLE`               | `uuid_handle!("6e24c1b8-74f2-4a91-9c03-5b8d21e4a710")`, embedded via `include_str!("../../../assets/shaders/wind_common.wgsl")`, declaring `#define_import_path antares::wind_common`. Exports `WindFieldUniform` (`32` bytes: `direction: vec2<f32>`, `strength`, `frequency`, `gust_strength`, `turbulence`, `wind_system: u32`, `elapsed_time: f32`), `wind_hash21`, `sample_gust_wave`, `sample_flutter`, `compute_grass_sway`, and `compute_foliage_sway`. |
   | `WindClock` & `advance_wind_clock_system` | `Resource` (`ExtractResource`) accumulating `elapsed_time: f32` from `Time::delta_secs()` only while `GlobalState.0.mode` is `GameMode::Exploration` or `GameMode::Combat` (freezing smoothly in menus, pause, inventory, and dialogue).                                                                                                                                                                                                                        |
   | `WindClockPlugin`                         | Registers `WIND_COMMON_SHADER_HANDLE` idempotently via `ensure_asset_registered::<Shader>`, initializes `WindClock`, extracts `WindClock` into `RenderApp` when present, and schedules `advance_wind_clock_system` in `Update`.                                                                                                                                                                                                                                 |

2. Upgrade grass rendering in
   [advanced_grass.rs](../../src/game/systems/advanced_grass.rs#L1045-L1760),
   [grass_instancing.rs](../../src/game/systems/grass_instancing.rs#L155-L406),
   [grass_instanced.wgsl](../../assets/shaders/grass_instanced.wgsl#L41-L197),
   and [grass.wgsl](../../assets/shaders/grass.wgsl#L1-L92):

   | Upgrade                                      | Exact Code-Level Change                                                                                                                                                                                                                                                                                                                                                                                                                 |
   | -------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | Remove back-face normal flip & upward normal | In `create_curved_grass_card_mesh` (`advanced_grass.rs#L1137`), blend blade normal `70%` toward `Vec3::Y` (`n.y >= 0.78`); in `grass_instanced.wgsl#L180-L183`, **remove** `if !is_front { n = -n; }` so backlit blades never invert dark; set `double_sided: false, cull_mode: None` in `get_or_create_grass_material` (`advanced_grass.rs#L1051-L1052`).                                                                              |
   | Ground-color root blending                   | Pass the tile's linear terrain albedo (`TerrainDefinition::color` modulated by `tile.visual.color_tint`) into `spawn_grass_cached_with_exclusions` and blend the bottom `35%` (`t <= 0.35`) of each blade from `ground_color * 0.78` (replacing near-black `[0.08, 0.12, 0.06]`) into `mid_color` -> `tip_color`.                                                                                                                       |
   | Multi-shape `GroundcoverShape`               | Add `GroundcoverShape` (`CurvedBlade`, `BroadFrond`, `SpikyTuft`, `TallReed`) to `GrassMeshKey` (`advanced_grass.rs#L912-L920`) and generate distinct silhouettes via `proc_mesh_core`: arched narrow blades (`CurvedBlade`), wide ribbed fern fronds (`BroadFrond`), radial pointed tufts (`SpikyTuft`), and tall slender stalks (`TallReed`).                                                                                         |
   | Shared wind clock in `GrassWindUniform`      | Replace raw `globals.time` in `grass.wgsl` and `grass_instanced.wgsl` with `wind.elapsed_time` (repurposing `_pad.x` in `GrassWindUniform` so byte size stays identical), import `antares::wind_common` for dual-frequency gust + flutter sway, and tilt the blade `world_normal` analytically toward the sway vector (`normalize(world_normal + vec3(sway_dx, 0.0, sway_dz) * 0.35)`) so meadow lighting reacts to passing wind waves. |

#### 2.2 Integrate Feature

1. In [map.rs](../../src/game/systems/map.rs#L2552-L2572) and
   [vegetation_placement.rs](../../src/game/systems/vegetation_placement.rs#L193-L320):
   - Select `GroundcoverShape` per tile from terrain context: `TERRAIN_FOREST`
     -> `BroadFrond` (understory) + `CurvedBlade`, `TERRAIN_SWAMP` or tiles
     adjacent to `TerrainMeshStyle::Water` -> `TallReed`, mountain-border /
     `TERRAIN_DIRT` -> `SpikyTuft`, default -> `CurvedBlade`.
   - Compute wall-edge overgrowth factor (`1.0..=1.35x` clump height and density
     within `0.15..=0.45` tiles of adjacent `WallType::Normal` tiles) so weeds
     cluster naturally against building foundations without clipping inside
     walls.
2. Register `WindClockPlugin` in `MapRenderingPlugin::build`
   ([map.rs](../../src/game/systems/map.rs#L780-L823)) before
   `GrassInstancingPlugin`.

#### 2.3 Configuration Updates

- Preserve full compatibility with existing `data/wind.ron`
  (`CampaignWindConfig`) and `TileVisualMetadata` (`grass_density`,
  `grass_blade_config`, `color_tint`); no mandatory campaign RON migration is
  required for Phase 2.

#### 2.4 Testing Requirements

- `src/game/systems/wind_clock.rs`:
  `test_wind_clock_advances_in_exploration_and_freezes_in_menu` and
  `test_wind_common_wgsl_defines_import_path_and_uniform_size` (`32` bytes).
- [advanced_grass.rs](../../src/game/systems/advanced_grass.rs) &
  [grass_instancing.rs](../../src/game/systems/grass_instancing.rs):
  table-driven
  `test_all_groundcover_shapes_have_upward_normals_and_ground_blended_roots`
  verifying `n.y >= 0.75` across all 4 `GroundcoverShape`s, root RGB brightness
  tracking terrain color instead of `[0.08, 0.12, 0.06]`, and
  `grass_instanced.wgsl` containing zero `!is_front` normal inversion.
- [vegetation_placement.rs](../../src/game/systems/vegetation_placement.rs):
  `test_wall_adjacent_tile_boosts_edge_grass_without_clipping_wall`.

#### 2.5 Deliverables

Rule: As each deliverable is completed, update its checkbox from `[ ]` to `[x]`
and append `(completed)`.

- [x] `assets/shaders/wind_common.wgsl` and `src/game/systems/wind_clock.rs`
      (`WindClock`, `WindClockPlugin`) implemented and registered. (completed)
- [x] `grass_instanced.wgsl`, `grass.wgsl`, `grass_instancing.rs`, and
      `advanced_grass.rs` updated with upward-bent normals, zero back-face flip,
      ground-color root blending, and pause-safe `elapsed_time` wind. (completed)
- [x] Multi-shape `GroundcoverShape` (`CurvedBlade`, `BroadFrond`, `SpikyTuft`,
      `TallReed`) and wall-edge overgrowth wired into `map.rs` and
      `vegetation_placement.rs`. (completed)
- [x] Phase 2 unit tests and doctests passing. (completed)

#### 2.6 Success Criteria

- `cargo fmt --all -- --check`, `cargo check --all-targets --all-features`, and
  `cargo clippy --all-targets --all-features -- -D warnings` exit `0`.
- `cargo nextest run --all-features` exits `0`.

---

### Phase 3: Anti-Pitfall Procedural Trees and Shrubs (With `.glb` Landscape Override)

#### 3.1 Feature Work

1. Create `src/game/systems/procedural_trees.rs` and export
   `pub mod procedural_trees;` from
   [systems/mod.rs](../../src/game/systems/mod.rs), replacing the deleted
   `advanced_trees.rs` with an anti-pitfall generator covering all 7 domain
   `TreeType` variants (`Oak`, `Pine`, `Birch`, `Willow`, `Palm`, `Dead`,
   `Shrub`):

   | Pipeline Stage                      | Exact Anti-Pitfall Specification                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
   | ----------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | Da Vinci skeleton & root flare      | Splits obey `r_parent^2 = sum(r_child^2)` (`0.7071 * r` equal forks; `0.85 * r` leader + `0.5268 * r` lateral; `1 / sqrt(k)` on `Pine` whorls); 5-lobe quadratic root flare over `t = y/height < 0.16` with basal skirt sunk to `y = -0.35 * trunk_radius`; child limbs embed `0.35 * r_parent` inside parent with a `1.18 * r_child` collar ring.                                                                                                                                     |
   | Parallel Transport & phyllotaxis    | Extrudes curved multi-step trunks/limbs via `proc_mesh_core::push_parallel_transport_tube` (`Lod0`: `10` trunk sides, `6`-step limbs; `Lod1`: `6` sides, `4` steps; `Lod2`: `5` sides, `3` steps) with golden-angle phyllotaxis (`2.399_963_2 rad` + `+-0.18 rad` jitter) and per-step `phototropism` / `gravity_droop` (`Willow` strong droop, `Pine` tiered whorls, `Palm` curved trunk + crown fronds, `Dead` twisted broken stubs with 0 foliage, `Shrub` 5-7 golden-angle stems). |
   | Twig-anchored multi-cluster canopy  | Spawns `18..=45` foliage sub-clusters (`7..=16` on `Shrub`) strictly at terminal twig tips and outer `30%` of penultimate limbs via `push_pitched_cluster_cards` (`4` cards/cluster at `Lod0`: `2` shallow `+-25 deg` + `2` steep `65 deg`; `2` cards at `Lod1` `0.45` count `1.3x` radius; `Lod2` retains `0.25` count at `1.6x` radius — **never** stripping foliage into bald sticks).                                                                                              |
   | Spherical normals, dual AO & `UV_1` | Overwrites 100% of foliage normals with `normalize(0.70 * (pos - cluster_center).normalize() + 0.30 * (pos - crown_center).normalize() + 0.15 * Y)`, bakes `local_ao * crown_ao` (`0.38..=1.05`) into `ATTRIBUTE_COLOR`, encodes `UV_1 = [trunk_bend, 0.0]` on bark (`0.0` at `y <= 0.0`) and `[tip_bend, card_flutter]` on leaves.                                                                                                                                                    |
   | Variant caching                     | Caches `4` deterministic seeded variants per `(TreeType, ProcMeshLod)` in `ProceduralMeshCache` (`tree_branch_meshes` + `tree_leaf_meshes`), so dense forests share GPU meshes cleanly.                                                                                                                                                                                                                                                                                                |

2. Create `assets/shaders/foliage_wind.wgsl` and
   `src/game/systems/foliage_material.rs` (exported from
   [systems/mod.rs](../../src/game/systems/mod.rs)):

   | Artifact / Symbol                         | Specification                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
   | ----------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `FOLIAGE_WIND_SHADER_HANDLE`              | `uuid_handle!("9a47d3e2-51c8-4b09-8e14-2c6f93a8b520")`, embedded via `include_str!("../../../assets/shaders/foliage_wind.wgsl")`, importing `antares::wind_common`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
   | `FoliageWindUniform` (`64` bytes)         | `@group(#{MATERIAL_BIND_GROUP}) @binding(100)`: bytes `0..32` `wind: WindFieldUniform`; `32..48` `foliage_params: Vec4` (`trunk_sway_scale`, `leaf_flutter_scale`, `sun_translucency = 0.35`, `crown_ao_strength = 0.65`); `48..64` `canopy_tint: Vec4`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
   | `FoliageWindExtension` & fragment shading | Overrides `vertex_shader`, `fragment_shader`, `deferred_fragment_shader`, and `prepass_vertex_shader`. Base `StandardMaterial` sets `AlphaMode::Mask(0.45)` on foliage cards and `prepass_vertex_shader` forwards displaced positions plus `out.uv` so directional shadow maps cast accurate swaying alpha-cutout sprig shadows. Vertex displaces trunk + flutter using `ATTRIBUTE_UV_1` and tilts `world_normal` by the slow **trunk sway** angle only (leaving per-card flutter normals unrotated so 100% spherical canopy shading stays shimmer-free); fragment forces unflipped spherical `pbr_input.N = normalize(in.world_normal)` (`cull_mode: None, double_sided: false`), clamps foliage `perceptual_roughness >= 0.78` / `reflectance <= 0.25`, and adds warm backlit wrap `sun_translucency * uv1.y`. |
   | Procedural RGB-dilated sprig atlas        | `build_sprig_atlas_image() -> Image` (`512x256` RGBA8, `3x2` grid of `170x128` cells: `Oak`, `Pine`, `Birch`, `Willow`, `Palm`, `Shrub`) rasterizing `12..=28` distinct radiating leaves/needles along a central twig petiole with signed-distance alpha edges and nearest-opaque RGB dilation into `alpha == 0` texels (eliminating dark mipmap fringes).                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
   | `FoliageMaterialPlugin`                   | Registers `FOLIAGE_WIND_SHADER_HANDLE` and `Assets<FoliageWindMaterial>` idempotently via `ensure_asset_registered`, caches the `512x256` sprig atlas `Handle<Image>`, and syncs `FoliageWindUniform.wind` each frame from `WindConfig` + `WindClock`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |

#### 3.2 Integrate Feature

1. Extend `MapMaterialAssets<'w>` in
   [map.rs](../../src/game/systems/map.rs#L504-L511) with
   `foliage_materials: Option<ResMut<'w, Assets<FoliageWindMaterial>>>` and
   `foliage_atlas: Option<ResMut<'w, FoliageSprigAtlas>>` (`7` fields total,
   keeping `spawn_map_system` within Bevy's 16-param limit).
2. In [map.rs](../../src/game/systems/map.rs#L2455-L2550), whenever
   `spawn_terrain_vegetation_as_landscape_mesh` returns `false` (no matching
   `.glb` landscape definition for `tree_type`), automatically call
   `procedural_trees::spawn_procedural_tree` at the exact same deterministic
   `VegetationAnchor`, `yaw_deg`, `jitter_scale`, `height_field.sample(wx, wz)`,
   and slope-clamped `tilt_quat` (`MAX_TREE_TILT_RADIANS` /
   `MAX_VEGETATION_TILT_RADIANS`), downgrading the missing-species warning to
   `debug!`.
3. Add a distance-based `procedural_tree_lod_system` switching child
   `Visibility` across `Lod0` (`<= 18` tiles), `Lod1` (`<= 34` tiles), and
   `Lod2` (`<= 50` tiles, with foliage preserved).
4. Fix [map.rs](../../src/game/systems/map.rs#L2206-L2209) so imported
   alpha-masked foliage sets `material.double_sided = false` and
   `material.cull_mode = None` rather than flipping normals on back faces.

#### 3.3 Configuration Updates

- Existing `TileVisualMetadata` fields (`tree_type`, `scale`, `height`,
  `color_tint`, `foliage_density`, `rotation_y`) and `data/wind.ron` drive
  procedural trees automatically with zero campaign RON breakage.
- Keep all existing `.glb` trees in `campaigns/tutorial` untouched so the
  tutorial campaign continues validating the `.glb` landscape override path
  (converting tutorial campaign assets to Acrux-style procedural defaults is
  deferred to a separate campaign plan).

#### 3.4 Testing Requirements

- `src/game/systems/procedural_trees.rs`: table-driven
  `test_generate_procedural_tree_all_species_and_lods_invariants` covering all 7
  `TreeType` variants and `Lod0`/`Lod1`/`Lod2`; asserts sunken root flare
  (`min_y < -0.05 * trunk_radius`), `>= 15` twig-anchored clusters for leafy
  trees (0 foliage for `Dead`), outward spherical normals
  (`normal.dot((pos - crown_center).normalize()) > 0.25`), interior AO darker
  than exterior tips, `Lod2` still containing foliage vertices for leafy
  species, and `UV_1 == [0.0, 0.0]` at `y <= 0.0`.
- `src/game/systems/foliage_material.rs`:
  `test_sprig_atlas_has_alpha_cutout_rgb_dilation_and_uniform_layout` (`64`
  bytes, `512x256` RGBA8, non-zero RGB in dilated transparent border pixels).
- [map.rs](../../src/game/systems/map.rs):
  `test_forest_tile_falls_back_to_procedural_tree_when_no_glb_and_prefers_glb_override`
  running headlessly in `MinimalPlugins`.

#### 3.5 Deliverables

Rule: As each deliverable is completed, update its checkbox from `[ ]` to `[x]`
and append `(completed)`.

- [x] `src/game/systems/procedural_trees.rs` implementing all 7 `TreeType`
      grammars, Da Vinci radii, Parallel Transport tubes, spherical normals,
      dual AO, and foliage-preserving `Lod0`/`Lod1`/`Lod2`. (completed)
- [x] `assets/shaders/foliage_wind.wgsl` and
      `src/game/systems/foliage_material.rs` (`FoliageWindMaterial`, `512x256`
      RGB-dilated sprig atlas, `FoliageMaterialPlugin`). (completed)
- [x] `src/game/systems/map.rs` wired to procedural tree fallback, `.glb`
      override precedence, `procedural_tree_lod_system`, and
      `double_sided = false` fix on alpha-masked foliage. (completed)
- [x] Phase 3 unit tests and headless map tests passing. (completed)

#### 3.6 Success Criteria

- `cargo fmt --all -- --check`, `cargo check --all-targets --all-features`, and
  `cargo clippy --all-targets --all-features -- -D warnings` exit `0`.
- `cargo nextest run --all-features` exits `0`.

---

### Phase 4: Architectural Walls, Roofs, Ground-Contact Weathering, Beveled Furniture, and Documentation

#### 4.1 Feature Work

1. Create `src/game/systems/building_weathering.rs` and
   `assets/shaders/building_weathering.wgsl` (exported from
   [systems/mod.rs](../../src/game/systems/mod.rs)):

   | Artifact / Symbol                          | Specification                                                                                                                                                                                                                                                                                                   |
   | ------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `BUILDING_WEATHERING_SHADER_HANDLE`        | `uuid_handle!("b719e4a2-82c6-4f31-a905-6d38f2c4e830")`, embedded via `include_str!("../../../assets/shaders/building_weathering.wgsl")`, importing `antares::wind_common::wind_hash21`.                                                                                                                         |
   | `BuildingWeatheringUniform` (`48` bytes)   | `@group(#{MATERIAL_BIND_GROUP}) @binding(100)`: bytes `0..16` `ground_weathering_color: Vec4` (linear moss/dirt/sand RGBA derived from surrounding outdoor terrain); `16..32` `weather_params: Vec4` (`weathering_strength`, `weathering_height_m = 0.65`, `snow_coverage`, `0.0`); `32..48` `wall_tint: Vec4`. |
   | Fragment shader & `BuildingMaterialPlugin` | Blends world-space noisy ground moss/dirt over `ATTRIBUTE_UV_1.x < weathering_height_m` (outdoor maps) and upward-normal snow/dust (`world_normal.y > 0.50`), preserving vertex AO from `ATTRIBUTE_COLOR` and normal maps from `StandardMaterial`. Registered idempotently via `ensure_asset_registered`.       |

2. Create `src/game/systems/procedural_architecture.rs` (exported from
   [systems/mod.rs](../../src/game/systems/mod.rs)) replacing raw `Cuboid` wall
   boxes at [map.rs](../../src/game/systems/map.rs#L2579-L2650):

   | Architectural Element                         | Exact Geometry & Material Specification                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
   | --------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | Neighbor- & door-aware wall grammar           | Inspects 4-connected `WallType` neighbors (`n`, `s`, `e`, `w`), a 4-neighbor `opening_mask` (detecting adjacent `WallType::Door`, `MapEvent::LockedDoor`, and `FurnitureType::Door` tiles), and `map.is_outdoor`. Emits subterranean `-0.40` foundation skirt (with `ATTRIBUTE_UV_1.x = 0.0` below ground and `y_above_ground` above `Y = 0.0` so the skirt never consumes the `0.65` weathering band), stepped `0.28`-tall stone plinth trimmed flush on `opening_mask` door-jamb faces, matte wall body (`perceptual_roughness: 0.88`, replacing glossy `0.50`), corner quoins or timber-frame posts on exposed outer corners, top cornice/stringcourse ledge, and crevice AO (`0.52..=1.0`) at floor and eave seams.                                                                                                                                                                                                                                                                   |
   | Outdoor roof & parapet caps (`WallRoofStyle`) | Add data-driven `WallRoofStyle` (`#[default] Pitched`, `Crenellated`, `Flat`) as optional `#[serde(default)] pub roof_style: WallRoofStyle` on `Map` and `#[serde(default)] pub roof_style: Option<WallRoofStyle>` on `TileVisualMetadata` (`src/domain/world/types.rs`). On `map.is_outdoor == true`, `Pitched` aligns roof ridges by 4-connected wall neighbor mask so multi-tile town buildings never sawtooth: straight N-S or E-W wall runs emit a continuous ridge parallel to the wall run with `+0.12` overhanging timber eaves on non-door exposed faces; L-corners (`N+E`, `N+W`, `S+E`, `S+W`) emit hipped corner caps seamlessly joining perpendicular ridges; T-junctions, 4-way intersections, and `2x2` solid wall interior tiles emit a flush unified ridge deck at matching eave/ridge height. `Crenellated` emits stone battlements/merlons and corner quoins; `Flat` emits a low parapet coping. Forward `tile.visual.snow_coverage` into `BuildingWeatheringUniform`. |
   | Night-glow recessed windows                   | On exposed outdoor wall faces (deterministic hash skipping door-adjacent tiles), emits recessed timber/stone window frame + inset `Glazing` quad carrying `BuildingWindowMarker` whose emissive `StandardMaterial` updates with `TimeOfDay` (`Evening`/`Night`/`Dusk` warm amber glow; `Morning`/`Afternoon` dark reflective glass).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
   | Wall mesh caching                             | Caches generated wall meshes in `ProceduralMeshCache` by `(neighbor_mask_u8, opening_mask_u8, is_outdoor, height_bucket_u8, roof_style)` so entire town/dungeon walls reuse a small fixed pool of `Handle<Mesh>`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |

3. Upgrade procedural props and furniture in
   [procedural_meshes.rs](../../src/game/systems/procedural_meshes.rs#L1905-L2991):
   - Replace sharp un-beveled `Cuboid` calls in `spawn_bench`, `spawn_table`,
     `spawn_chair`, `spawn_chest`, and `spawn_torch` with
     `proc_mesh_core::push_box_beveled` (`bevel_m = 0.015..=0.03`) and baked
     underside/crease vertex AO (`0.60..=1.0`), raising wood/stone
     `perceptual_roughness` to `0.78..=0.88`.
   - Replace the full `Torus` ring in `spawn_arch`
     ([procedural_meshes.rs](../../src/game/systems/procedural_meshes.rs#L2890))
     with a true 180-degree segmented stone voussoir half-arch plus keystone
     built via `push_parallel_transport_tube` / beveled segments, and add
     fluted/molded base + capital profiles to `spawn_column`
     ([procedural_meshes.rs](../../src/game/systems/procedural_meshes.rs#L2722-L2850)).

#### 4.2 Integrate Feature

1. Extend `MapMaterialAssets<'w>` in
   [map.rs](../../src/game/systems/map.rs#L504-L511) with
   `building_materials: Option<ResMut<'w, Assets<BuildingWeatheringMaterial>>>`
   (`8` fields total) and route `WallType::Normal` / `WallType::Torch` spawning
   at [map.rs](../../src/game/systems/map.rs#L2578-L2660) through
   `procedural_architecture::spawn_architectural_wall`.
2. Register `BuildingMaterialPlugin` and `update_building_window_glow_system`
   (ordered `.after(time::apply_time_advance)`) in `MapRenderingPlugin::build`
   ([map.rs](../../src/game/systems/map.rs#L780-L823)).
3. Update [implementations.md](implementations.md) with a concise summary of all
   four phases per Antares `AGENTS.md` Rule 4 (do not create extra unsolicited
   doc files).

#### 4.3 Configuration Updates

- Set `roof_style: Pitched` (default) on
  [map_1.ron](../../campaigns/tutorial/data/maps/map_1.ron#L1-L28) ("Town
  Square") and `roof_style: Crenellated` on
  [map_5.ron](../../campaigns/tutorial/data/maps/map_5.ron#L1-L28) ("Mountain
  Pass") so the two outdoor settlements showcase both architectural roof styles.
- All other campaign maps remain valid with zero breaking RON changes; validate
  `campaigns/tutorial` with
  `cargo run --bin antares-sdk -- campaign validate campaigns/tutorial`.

#### 4.4 Testing Requirements

- `src/game/systems/building_weathering.rs`:
  `test_building_weathering_uniform_size_and_wgsl_imports_wind_common` (`48`
  bytes).
- `src/game/systems/procedural_architecture.rs`: table-driven
  `test_build_architectural_wall_neighbor_masks_outdoor_and_indoor_invariants`
  verifying subterranean skirt (`min_y <= -0.35`) with `UV_1.x == 0.0` at/below
  ground contact, flush plinths on `opening_mask` door jambs, matte roughness
  `>= 0.85`, neighbor-aligned pitched roof ridges across straight/corner/`2x2`
  masks without sawtooth gaps, indoor ceiling-flush profile, vertex AO gradient,
  and `TimeOfDay` night window glow toggle.
- [procedural_meshes.rs](../../src/game/systems/procedural_meshes.rs):
  `test_beveled_furniture_and_half_arch_have_valid_geometry_and_ao` verifying
  half-arch bounds stay above impost height (`y >= 0.0`, no hanging lower torus
  half) and valid indices.
- [map.rs](../../src/game/systems/map.rs):
  `test_map_rendering_plugin_minimal_plugins_spawns_full_environment_without_panics`
  running `MapRenderingPlugin` end-to-end in a `MinimalPlugins` app over a test
  map combining mountains, water, grass, trees, doors, and outdoor walls.

#### 4.5 Deliverables

Rule: As each deliverable is completed, update its checkbox from `[ ]` to `[x]`
and append `(completed)`.

- [x] `assets/shaders/building_weathering.wgsl` and
      `src/game/systems/building_weathering.rs` (`BuildingWeatheringMaterial`,
      `BuildingMaterialPlugin`) implemented and registered. (completed)
- [x] `src/game/systems/procedural_architecture.rs` and `WallRoofStyle`
      (`Pitched` on `map_1.ron`, `Crenellated` on `map_5.ron`) implemented and
      wired into `src/game/systems/map.rs` for `WallType::Normal` and
      `WallType::Torch` with night-time `TimeOfDay` window glow. (completed)
- [x] `src/game/systems/procedural_meshes.rs` furniture, columns, and half-arch
      upgraded to micro-beveled geometry with vertex AO. (completed)
- [x] `docs/explanation/implementations.md` updated and `campaigns/tutorial`
      validated with zero errors. (completed)
- [x] Phase 4 unit tests, doctests, and full quality gates passing. (completed)

#### 4.6 Success Criteria

- `cargo fmt --all -- --check`, `cargo check --all-targets --all-features`, and
  `cargo clippy --all-targets --all-features -- -D warnings` exit `0`.
- `cargo nextest run --all-features` exits `0`.
- `cargo run --bin antares-sdk -- campaign validate campaigns/tutorial` exits
  `0`.
