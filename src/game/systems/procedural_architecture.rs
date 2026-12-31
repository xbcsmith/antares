// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Architectural wall mesh generation for the Antares RPG.
//!
//! Replaces raw `Cuboid` wall spawning in `map.rs` with layered architectural
//! wall modules: a subterranean foundation skirt, a chamfered plinth, a wall
//! body, and—for outdoor tiles—a configurable roof (pitched, crenellated, or
//! flat parapet coping).
//!
//! The public API exposes two entry-points:
//!
//! * [`build_wall_mesh`] – pure geometry builder; writes into a
//!   [`ProcMeshBuilder`] without touching Bevy ECS. Useful for unit tests.
//! * [`spawn_architectural_wall`] – builds the mesh, inserts it as a Bevy
//!   asset, spawns the wall entity with standard components, and optionally
//!   attaches child window-frame entities on exposed outdoor faces.

use bevy::prelude::*;

use crate::domain::types::{MapId, Position};
use crate::domain::world::WallRoofStyle;
use crate::game::systems::building_weathering::BuildingWindowMarker;
use crate::game::systems::map::{MapEntity, TileCoord};
use crate::game::systems::proc_mesh_core::{
    BeveledBoxParams, PrismRoofKind, PrismRoofParams, ProcMeshBuilder, hash_unit_f32,
    splitmix64_combine,
};

/// Tile-center offset: same value used by all procedural spawners.
const TILE_CENTER_OFFSET: f32 = 0.5;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

// `WallRoofStyle` is defined in `crate::domain::world::types` and re-exported
// from `crate::domain::world`. It is imported above and used throughout this
// module via the `use` statement.

/// Configuration for [`spawn_architectural_wall`].
///
/// All geometry parameters are measured in world-space meters. Each tile is
/// assumed to have a 1 × 1 m footprint.
///
/// # Examples
///
/// ```
/// use antares::domain::world::WallRoofStyle;
/// use antares::game::systems::procedural_architecture::ArchitecturalWallConfig;
///
/// let config = ArchitecturalWallConfig {
///     is_outdoor: true,
///     height: 3.0,
///     roof_style: WallRoofStyle::Pitched,
///     ..ArchitecturalWallConfig::default()
/// };
/// assert_eq!(config.height, 3.0);
/// assert!(config.is_outdoor);
/// ```
#[derive(Debug, Clone)]
pub struct ArchitecturalWallConfig {
    /// 4-connected neighbor mask: bit0=N, bit1=S, bit2=E, bit3=W.
    ///
    /// A set bit means there is an adjacent wall tile in that direction.
    pub neighbor_mask: u8,
    /// Opening mask (door/window faces): same bit layout as `neighbor_mask`.
    ///
    /// A set bit means the face in that direction contains a door or arch.
    pub opening_mask: u8,
    /// `true` if this wall is on an outdoor map (adds roof and windows).
    pub is_outdoor: bool,
    /// Wall height in world units (measured from ground, includes plinth).
    pub height: f32,
    /// Roof finish style (only used when `is_outdoor` is `true`).
    pub roof_style: WallRoofStyle,
    /// Map-level snow-coverage fraction in `0.0..=1.0`.
    pub snow_coverage: f32,
    /// Deterministic per-tile seed for window and variation placement.
    pub seed: u64,
    /// Optional textured surface (typically cloned from the terrain material
    /// cache for the tile's wall terrain). When `None`, the flat
    /// warm-sandstone fallback is used.
    pub surface: Option<StandardMaterial>,
}

impl Default for ArchitecturalWallConfig {
    fn default() -> Self {
        Self {
            neighbor_mask: 0,
            opening_mask: 0,
            is_outdoor: false,
            height: 3.0,
            roof_style: WallRoofStyle::default(),
            snow_coverage: 0.0,
            seed: 0,
            surface: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Pure geometry builder
// ---------------------------------------------------------------------------

/// Builds the wall geometry into `builder` without touching Bevy ECS.
///
/// The geometry is in tile-local space with `(0.0, 0.0, 0.0)` at the tile
/// origin on the ground plane. [`spawn_architectural_wall`] translates the
/// entity to world space via its `Transform`.
///
/// ## Layers
///
/// 1. **Foundation skirt** – extends 0.40 m below ground (`y ∈ [-0.40, 0.0]`)
///    to hide seams on uneven terrain. `uv1.x = (y - 0.0).max(0.0)` returns
///    `0.0` for all subterranean vertices (handled automatically by
///    `push_box_beveled`'s `ground_y = 0.0`).
/// 2. **Plinth** – 0.28 m chamfered base course (`y ∈ [0.0, 0.28]`).
/// 3. **Wall body** – main wall mass up to `config.height`.
/// 4. **Roof** – outdoor only; style driven by `config.roof_style`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
/// use antares::game::systems::procedural_architecture::{
///     ArchitecturalWallConfig, build_wall_mesh,
/// };
///
/// let mut builder = ProcMeshBuilder::new();
/// build_wall_mesh(&mut builder, &ArchitecturalWallConfig::default());
/// let mesh = builder.finish();
/// assert!(mesh.indices().is_some());
/// ```
pub fn build_wall_mesh(builder: &mut ProcMeshBuilder, config: &ArchitecturalWallConfig) {
    let seed_f32 = hash_unit_f32(config.seed);
    // Guard: wall body must have a positive height after the plinth is removed.
    let body_height = (config.height - 0.28).max(0.1);

    // ── 1. Foundation skirt (y: -0.40 → 0.0) ─────────────────────────────
    // All vertices below ground get uv1.x = 0.0 (ground_y clamps them).
    // AO is darkest at the bottom to simulate buried soil contact.
    builder.push_box_beveled(&BeveledBoxParams {
        center: Vec3::new(0.0, -0.20, 0.0),
        size: Vec3::new(1.0, 0.40, 1.0),
        bevel_m: 0.01,
        ground_y: 0.0,
        variation_hash: seed_f32,
        ao_bottom: 0.52,
        ao_top: 0.72,
        ..BeveledBoxParams::default()
    });

    // ── 2. Plinth / base course (y: 0.0 → 0.28) ──────────────────────────
    // Slightly wider bevel gives a subtle chamfered bottom edge.
    builder.push_box_beveled(&BeveledBoxParams {
        center: Vec3::new(0.0, 0.14, 0.0),
        size: Vec3::new(1.0, 0.28, 1.0),
        bevel_m: 0.015,
        ground_y: 0.0,
        variation_hash: seed_f32,
        ao_bottom: 0.65,
        ao_top: 0.90,
        ..BeveledBoxParams::default()
    });

    // ── 3. Wall body (y: 0.28 → config.height) ───────────────────────────
    // Center is at plinth top + half body height: 0.28 + body_height / 2.
    let body_center_y = 0.28 + body_height * 0.5;
    builder.push_box_beveled(&BeveledBoxParams {
        center: Vec3::new(0.0, body_center_y, 0.0),
        size: Vec3::new(1.0, body_height, 1.0),
        bevel_m: 0.02,
        ground_y: 0.0,
        variation_hash: seed_f32 * 2.0,
        ao_bottom: 0.75,
        ao_top: 1.0,
        ..BeveledBoxParams::default()
    });

    // ── 4. Outdoor roof ───────────────────────────────────────────────────
    if config.is_outdoor {
        push_roof(builder, config, seed_f32);
    }
}

/// Emits the roof layer on top of the wall body.
///
/// Called only when [`ArchitecturalWallConfig::is_outdoor`] is `true`.
fn push_roof(builder: &mut ProcMeshBuilder, config: &ArchitecturalWallConfig, seed_f32: f32) {
    let eave_y = config.height;

    match config.roof_style {
        WallRoofStyle::Pitched => {
            // Ridge orientation: N/S neighbors → run is NS → ridge along X.
            // E/W neighbors → run is EW → ridge along Z (ridge_along_x = false).
            // bit0=N, bit1=S → mask 0b0011; bit2=E, bit3=W → mask 0b1100.
            let ns_count = (config.neighbor_mask & 0b0011).count_ones();
            let ew_count = (config.neighbor_mask & 0b1100).count_ones();
            let ridge_along_x = ns_count >= ew_count;
            builder.push_prism_roof(&PrismRoofParams {
                kind: PrismRoofKind::Gabled,
                center: Vec3::new(0.0, eave_y, 0.0),
                ridge_along_x,
                ..PrismRoofParams::default()
            });
        }
        WallRoofStyle::Crenellated => {
            // Two merlons spaced evenly across the wall top.
            for i in 0..2i32 {
                let merlon_x = -0.25 + (i as f32) * 0.5;
                builder.push_box_beveled(&BeveledBoxParams {
                    center: Vec3::new(merlon_x, eave_y + 0.20, 0.0),
                    size: Vec3::new(0.30, 0.40, 0.80),
                    bevel_m: 0.02,
                    variation_hash: seed_f32,
                    ao_bottom: 0.70,
                    ao_top: 1.0,
                    ..BeveledBoxParams::default()
                });
            }
        }
        WallRoofStyle::Flat => {
            // Thin coping stone that overhangs the wall face by 40 mm per side.
            builder.push_box_beveled(&BeveledBoxParams {
                center: Vec3::new(0.0, eave_y + 0.055, 0.0),
                size: Vec3::new(1.08, 0.11, 1.08),
                bevel_m: 0.015,
                variation_hash: seed_f32,
                ao_bottom: 0.80,
                ao_top: 1.0,
                ..BeveledBoxParams::default()
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Bevy entity spawner
// ---------------------------------------------------------------------------

/// Returns the warm-sandstone base material for all wall surfaces.
fn wall_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.72, 0.68, 0.60),
        perceptual_roughness: 0.88,
        reflectance: 0.08,
        ..default()
    }
}

/// Builds the wall material from an optional textured `surface`.
///
/// A supplied surface keeps its `base_color_texture`; its colour is replaced by
/// a neutral light tint and roughness is set
/// to the matte architectural value. `None` yields [`wall_material`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_architecture::wall_surface_material;
/// use bevy::prelude::*;
///
/// let fallback = wall_surface_material(None);
/// assert!(fallback.base_color_texture.is_none());
///
/// let src = StandardMaterial { base_color_texture: Some(Handle::default()), ..default() };
/// let m = wall_surface_material(Some(&src));
/// assert!(m.base_color_texture.is_some());
/// ```
pub fn wall_surface_material(surface: Option<&StandardMaterial>) -> StandardMaterial {
    let Some(src) = surface else {
        return wall_material();
    };
    let mut mat = src.clone();
    mat.base_color = Color::srgb(0.85, 0.85, 0.85);
    mat.perceptual_roughness = 0.88;
    mat.reflectance = 0.08;
    mat
}

/// Spawns a fully-formed architectural wall entity at the given tile position.
///
/// The entity receives:
/// * A single `Mesh3d` built by [`build_wall_mesh`] (foundation skirt + plinth
///   + wall body + optional roof in one draw call).
/// * A `MeshMaterial3d` with the warm-sandstone [`wall_material`].
/// * [`MapEntity`], [`TileCoord`], and `Name` components.
///
/// For outdoor walls, exposed faces (no adjacent wall, no door/arch opening)
/// may also receive a child window-frame entity tagged with
/// [`BuildingWindowMarker`], depending on a deterministic per-face hash.
///
/// # Arguments
///
/// * `commands` – Bevy command queue for entity spawning.
/// * `meshes` – mesh asset storage.
/// * `materials` – material asset storage.
/// * `position` – tile grid position.
/// * `map_id` – owning map identifier.
/// * `config` – architectural parameters (consumed).
///
/// # Returns
///
/// The [`Entity`] of the spawned wall parent.
///
/// # Examples
///
/// ```text
/// // (Requires a live Bevy App — illustrative only)
/// let entity = spawn_architectural_wall(
///     &mut commands,
///     &mut meshes,
///     &mut materials,
///     Position { x: 3, y: 5 },
///     1,
///     ArchitecturalWallConfig { is_outdoor: true, height: 3.0, ..Default::default() },
/// );
/// ```
pub fn spawn_architectural_wall(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    position: Position,
    map_id: MapId,
    config: ArchitecturalWallConfig,
) -> Entity {
    // Build geometry in tile-local space (entity transform handles world pos).
    let mut builder = ProcMeshBuilder::new();
    build_wall_mesh(&mut builder, &config);

    let mesh_handle = meshes.add(builder.finish());
    let mat_handle = materials.add(wall_surface_material(config.surface.as_ref()));

    let transform = Transform::from_xyz(
        position.x as f32 + TILE_CENTER_OFFSET,
        0.0,
        position.y as f32 + TILE_CENTER_OFFSET,
    );

    let parent = commands
        .spawn((
            Mesh3d(mesh_handle),
            MeshMaterial3d(mat_handle),
            transform,
            GlobalTransform::default(),
            Visibility::default(),
            MapEntity(map_id),
            TileCoord(position),
            Name::new("ArchitecturalWall"),
        ))
        .id();

    // Outdoor exposed faces may carry a recessed window-frame child.
    if config.is_outdoor {
        spawn_window_children(
            commands, materials, meshes, parent, map_id, position, &config,
        );
    }

    parent
}

// ---------------------------------------------------------------------------
// Window helpers
// ---------------------------------------------------------------------------

/// Face directions: (neighbor-bit, local offset X, local offset Z).
///
/// Layout: N = bit0, S = bit1, E = bit2, W = bit3.
/// The offset places the window slightly inside the face of the 1 m tile box.
const FACE_DIRS: [(u8, f32, f32); 4] = [
    (0b0001, 0.0, -0.46), // North  (−Z face)
    (0b0010, 0.0, 0.46),  // South  (+Z face)
    (0b0100, 0.46, 0.0),  // East   (+X face)
    (0b1000, -0.46, 0.0), // West   (−X face)
];

/// Spawns recessed window-frame child entities on exposed outdoor faces.
///
/// A face qualifies if:
/// * No adjacent wall tile in that direction (`neighbor_mask` bit = 0).
/// * No intentional opening in that direction (`opening_mask` bit = 0).
/// * The per-face deterministic hash exceeds 0.4.
#[allow(clippy::too_many_arguments)]
fn spawn_window_children(
    commands: &mut Commands,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    parent: Entity,
    map_id: MapId,
    position: Position,
    config: &ArchitecturalWallConfig,
) {
    let window_height = (config.height * 0.35).clamp(0.4, 1.2);
    let window_y = config.height * 0.55;

    // Single shared dark-glass material for all windows on this wall.
    let window_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.08, 0.10, 0.14),
        perceptual_roughness: 0.05,
        reflectance: 0.5,
        ..default()
    });

    for (face_idx, &(bit, offset_x, offset_z)) in FACE_DIRS.iter().enumerate() {
        // Skip faces with an adjacent wall tile (face is hidden).
        if (config.neighbor_mask & bit) != 0 {
            continue;
        }
        // Skip intentional door/arch openings.
        if (config.opening_mask & bit) != 0 {
            continue;
        }
        // Deterministic per-face placement hash.
        let face_hash = hash_unit_f32(splitmix64_combine(
            config.seed,
            &[position.x as u64, position.y as u64, face_idx as u64],
        ));
        if face_hash <= 0.4 {
            continue;
        }

        // Window is a thin Cuboid flush with the wall face.
        // North/South faces are wide in X, thin in Z; East/West are flipped.
        let (frame_w, frame_d) = if offset_z.abs() > offset_x.abs() {
            (0.50, 0.06) // N/S face: wide in X, thin in Z
        } else {
            (0.06, 0.50) // E/W face: thin in X, wide in Z
        };

        let window_mesh = meshes.add(Cuboid::new(frame_w, window_height, frame_d));
        let window_pos = Vec3::new(offset_x, window_y, offset_z);

        let child = commands
            .spawn((
                Mesh3d(window_mesh),
                MeshMaterial3d(window_mat.clone()),
                Transform::from_translation(window_pos),
                GlobalTransform::default(),
                Visibility::default(),
                BuildingWindowMarker { map_id },
            ))
            .id();
        commands.entity(parent).add_child(child);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_architectural_wall_neighbor_masks_outdoor_and_indoor_invariants() {
        let cases = [
            // (neighbor_mask, opening_mask, is_outdoor, roof_style, description)
            (
                0b0000u8,
                0b0000u8,
                true,
                WallRoofStyle::Pitched,
                "isolated outdoor wall",
            ),
            (
                0b0001u8,
                0b0000u8,
                true,
                WallRoofStyle::Crenellated,
                "north neighbor outdoor",
            ),
            (
                0b1111u8,
                0b0000u8,
                false,
                WallRoofStyle::Flat,
                "all neighbors indoor",
            ),
            (
                0b0011u8,
                0b0001u8,
                true,
                WallRoofStyle::Pitched,
                "door jamb outdoor",
            ),
        ];

        for (neighbor_mask, opening_mask, is_outdoor, roof_style, desc) in cases {
            let config = ArchitecturalWallConfig {
                neighbor_mask,
                opening_mask,
                is_outdoor,
                height: 3.0,
                roof_style,
                snow_coverage: 0.0,
                seed: 42,
                surface: None,
            };
            let mut builder = crate::game::systems::proc_mesh_core::ProcMeshBuilder::new();
            // Build the mesh geometry directly (test the builder logic, not Bevy entity spawning)
            build_wall_mesh(&mut builder, &config);
            let mesh = builder.finish();

            // Subterranean skirt: some vertices must be at y <= -0.35
            let positions = mesh
                .attribute(bevy::render::mesh::Mesh::ATTRIBUTE_POSITION)
                .expect("mesh has positions");
            use bevy::render::mesh::VertexAttributeValues;
            let min_y = if let VertexAttributeValues::Float32x3(pos) = positions {
                pos.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min)
            } else {
                panic!("expected Float32x3 positions")
            };
            assert!(
                min_y <= -0.35,
                "{desc}: min_y={min_y:.3} not deep enough for skirt"
            );

            // Wall roughness is set at material level (not per-vertex), skip that assertion here.
            // Indices must be valid.
            assert!(mesh.indices().is_some(), "{desc}: mesh has no indices");
        }
    }

    #[test]
    fn test_wall_roof_style_default_is_pitched() {
        assert_eq!(WallRoofStyle::default(), WallRoofStyle::Pitched);
    }

    #[test]
    fn test_architectural_wall_config_default_values() {
        let config = ArchitecturalWallConfig::default();
        assert_eq!(config.neighbor_mask, 0);
        assert_eq!(config.opening_mask, 0);
        assert!(!config.is_outdoor);
        assert_eq!(config.height, 3.0);
        assert_eq!(config.roof_style, WallRoofStyle::Pitched);
        assert_eq!(config.snow_coverage, 0.0);
        assert_eq!(config.seed, 0);
    }

    #[test]
    fn test_build_wall_mesh_indoor_produces_no_roof_geometry() {
        // Indoor wall should be shorter (no roof), outdoor taller (adds roof).
        let indoor_cfg = ArchitecturalWallConfig {
            is_outdoor: false,
            height: 3.0,
            seed: 1,
            ..ArchitecturalWallConfig::default()
        };
        let outdoor_cfg = ArchitecturalWallConfig {
            is_outdoor: true,
            height: 3.0,
            roof_style: WallRoofStyle::Pitched,
            seed: 1,
            ..ArchitecturalWallConfig::default()
        };

        let mut b_in = ProcMeshBuilder::new();
        build_wall_mesh(&mut b_in, &indoor_cfg);

        let mut b_out = ProcMeshBuilder::new();
        build_wall_mesh(&mut b_out, &outdoor_cfg);

        // Outdoor wall must have more vertices (roof adds geometry).
        assert!(
            b_out.vertex_count() > b_in.vertex_count(),
            "outdoor wall should have more vertices than indoor"
        );
    }

    #[test]
    fn test_build_wall_mesh_all_roof_styles_valid() {
        for style in [
            WallRoofStyle::Pitched,
            WallRoofStyle::Crenellated,
            WallRoofStyle::Flat,
        ] {
            let config = ArchitecturalWallConfig {
                is_outdoor: true,
                height: 3.0,
                roof_style: style,
                seed: 99,
                ..ArchitecturalWallConfig::default()
            };
            let mut builder = ProcMeshBuilder::new();
            build_wall_mesh(&mut builder, &config);
            let vcount = builder.vertex_count();
            let mesh = builder.finish();
            assert!(mesh.indices().is_some(), "{style:?}: mesh has no indices");
            assert!(vcount > 0, "{style:?}: mesh produced no vertices");
        }
    }
}
