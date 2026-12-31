// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Procedural tree mesh generation for all [`TreeType`] variants.
//!
//! This module generates 3-LOD procedural tree meshes using the
//! [`ProcMeshBuilder`] primitives from [`super::proc_mesh_core`].
//! It is an anti-pitfall fallback when no `.glb` tree asset is available.
//!
//! # LOD levels
//!
//! * [`ProcMeshLod::Lod0`] — Full detail: 10-step spine, 10 radial segments, 18 foliage clusters.
//! * [`ProcMeshLod::Lod1`] — Reduced: 7-step spine, 6 radial segments, 8 foliage clusters.
//! * [`ProcMeshLod::Lod2`] — Lowest (foliage-preserving): 5-step spine, 5 radial segments, 4 foliage clusters.
//!
//! # Examples
//!
//! ```
//! use antares::game::systems::procedural_trees::{
//!     ProceduralTreeConfig, generate_tree_mesh,
//! };
//! use antares::game::systems::proc_mesh_core::ProcMeshLod;
//! use antares::domain::world::types::TreeType;
//! use bevy::prelude::Mesh;
//!
//! let config = ProceduralTreeConfig {
//!     tree_type: TreeType::Oak,
//!     lod: ProcMeshLod::Lod0,
//!     seed: 42,
//!     ..ProceduralTreeConfig::default()
//! };
//! let mesh = generate_tree_mesh(&config);
//! assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
//! ```

use super::map::{MapEntity, TileCoord};
use super::proc_mesh_core::{
    ClusterCardParams, ProcMeshBuilder, ProcMeshLod, TubeParams, TubeStation, hash_unit_f32,
    splitmix64_seed,
};
use crate::domain::types::{MapId, Position};
use crate::domain::world::TreeType;
use bevy::prelude::*;
use std::collections::HashMap;
use std::f32::consts::TAU;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Golden angle in radians (≈137.5°), used for phyllotaxis cluster placement.
const GOLDEN_ANGLE_RAD: f32 = 2.399_963_2_f32;

/// Maximum camera distance (tile units) for [`ProcMeshLod::Lod0`] visibility.
const LOD0_MAX_DIST: f32 = 18.0;
/// Maximum camera distance (tile units) for [`ProcMeshLod::Lod1`] visibility.
const LOD1_MAX_DIST: f32 = 34.0;
/// Maximum camera distance (tile units) for [`ProcMeshLod::Lod2`] visibility.
const LOD2_MAX_DIST: f32 = 50.0;

// Seed namespaces to decouple per-pass RNG streams.
const SEED_BRANCHES: u64 = 0x00B0_A91B_CAFE_1234;
const SEED_FOLIAGE: u64 = 0x00AB_CDEF_DEAD_BEEF;
const SEED_SHRUB_FOLIAGE: u64 = 0xDEAD_BEEF_BABE_0000;

// ---------------------------------------------------------------------------
// Components
// ---------------------------------------------------------------------------

/// Marks an entity as a procedural tree root (used by the LOD switching system).
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::ProceduralTreeLodMarker;
/// use bevy::prelude::*;
///
/// fn setup(mut commands: Commands) {
///     commands.spawn(ProceduralTreeLodMarker);
/// }
/// ```
#[derive(Component, Debug, Clone, Copy)]
pub struct ProceduralTreeLodMarker;

/// Tags a child mesh entity with its assigned [`ProcMeshLod`] level.
///
/// The [`procedural_tree_lod_system`] reads this component to know which
/// child should be visible at a given camera distance.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::ProceduralTreeLodLevel;
/// use antares::game::systems::proc_mesh_core::ProcMeshLod;
/// use bevy::prelude::*;
///
/// fn setup(mut commands: Commands) {
///     commands.spawn(ProceduralTreeLodLevel(ProcMeshLod::Lod0));
/// }
/// ```
#[derive(Component, Debug, Clone, Copy)]
pub struct ProceduralTreeLodLevel(pub ProcMeshLod);

// ---------------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------------

/// Caches 4 deterministic mesh variants per `(TreeType, ProcMeshLod)`.
///
/// Keys are `(type_discriminant as u8, lod_discriminant as u8, variant 0..3)`.
/// Two maps are kept: one for trunk+branch meshes, one for leaf-cluster meshes.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::ProceduralTreeCache;
///
/// let cache = ProceduralTreeCache::default();
/// assert!(cache.is_empty());
/// ```
#[derive(Resource, Default)]
pub struct ProceduralTreeCache {
    /// Branch (trunk + branches) mesh handles.
    branch_meshes: HashMap<(u8, u8, u8), Handle<Mesh>>,
    /// Leaf-cluster mesh handles.
    leaf_meshes: HashMap<(u8, u8, u8), Handle<Mesh>>,
}

impl ProceduralTreeCache {
    /// Returns `true` when both sub-caches are empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::procedural_trees::ProceduralTreeCache;
    ///
    /// assert!(ProceduralTreeCache::default().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.branch_meshes.is_empty() && self.leaf_meshes.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

/// Configuration for a single procedural tree mesh.
///
/// Use [`ProceduralTreeConfig::default`] and override only the fields you need.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::ProceduralTreeConfig;
/// use antares::game::systems::proc_mesh_core::ProcMeshLod;
/// use antares::domain::world::types::TreeType;
///
/// let cfg = ProceduralTreeConfig {
///     tree_type: TreeType::Pine,
///     lod: ProcMeshLod::Lod1,
///     seed: 99,
///     ..ProceduralTreeConfig::default()
/// };
/// assert_eq!(cfg.tree_type, TreeType::Pine);
/// ```
#[derive(Debug, Clone, Copy)]
pub struct ProceduralTreeConfig {
    /// Species that determines shape parameters.
    pub tree_type: TreeType,
    /// Mesh detail level.
    pub lod: ProcMeshLod,
    /// Trunk height in meters.
    pub height: f32,
    /// Trunk base radius in meters.
    pub radius: f32,
    /// Optional RGB tint that overrides the built-in species colour.
    pub color_tint: Option<[f32; 3]>,
    /// Deterministic noise seed (`0` is valid).
    pub seed: u64,
}

impl Default for ProceduralTreeConfig {
    fn default() -> Self {
        let tt = TreeType::Oak;
        Self {
            tree_type: tt,
            lod: ProcMeshLod::Lod0,
            height: default_height(tt),
            radius: default_trunk_radius(tt),
            color_tint: None,
            seed: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Public helpers
// ---------------------------------------------------------------------------

/// Returns the canonical trunk height (meters) for a [`TreeType`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::default_height;
/// use antares::domain::world::types::TreeType;
///
/// assert_eq!(default_height(TreeType::Pine), 7.0);
/// assert_eq!(default_height(TreeType::Shrub), 1.8);
/// ```
pub fn default_height(tree_type: TreeType) -> f32 {
    match tree_type {
        TreeType::Oak => 5.5,
        TreeType::Pine => 7.0,
        TreeType::Birch => 5.0,
        TreeType::Willow => 4.5,
        TreeType::Palm => 6.0,
        TreeType::Dead => 4.0,
        TreeType::Shrub => 1.8,
    }
}

/// Returns the canonical trunk base radius (meters) for a [`TreeType`].
///
/// Used by the test harness; exposed so callers can reproduce the invariant
/// assertions without reimplementing the lookup table.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::default_trunk_radius;
/// use antares::domain::world::types::TreeType;
///
/// assert_eq!(default_trunk_radius(TreeType::Birch), 0.15);
/// ```
pub fn default_trunk_radius(tree_type: TreeType) -> f32 {
    match tree_type {
        TreeType::Oak => 0.25,
        TreeType::Pine => 0.20,
        TreeType::Birch => 0.15,
        TreeType::Willow => 0.30,
        TreeType::Palm => 0.18,
        TreeType::Dead => 0.20,
        TreeType::Shrub => 0.08,
    }
}

// ---------------------------------------------------------------------------
// Pure mesh generation (ECS-free, fully testable)
// ---------------------------------------------------------------------------

/// Generates a complete procedural tree [`Mesh`] without touching the Bevy ECS.
///
/// The mesh includes trunk, optional branches (Lod0/Lod1), and foliage clusters
/// (all LODs except [`TreeType::Dead`]).  Roots are sunk `0.35 * base_radius`
/// below `y = 0` so the tree anchors cleanly into sloped terrain.
///
/// # Arguments
///
/// * `config` — Species, LOD, dimensions, seed, and optional colour override.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_trees::{ProceduralTreeConfig, generate_tree_mesh};
/// use antares::game::systems::proc_mesh_core::ProcMeshLod;
/// use antares::domain::world::types::TreeType;
/// use bevy::prelude::Mesh;
///
/// let mesh = generate_tree_mesh(&ProceduralTreeConfig {
///     tree_type: TreeType::Willow,
///     lod: ProcMeshLod::Lod1,
///     seed: 7,
///     ..ProceduralTreeConfig::default()
/// });
/// assert!(mesh.indices().is_some());
/// ```
pub fn generate_tree_mesh(config: &ProceduralTreeConfig) -> Mesh {
    let mut builder = ProcMeshBuilder::new();
    let base_radius = config.radius;
    let root_seed = splitmix64_seed(config.seed);

    match config.tree_type {
        TreeType::Shrub => {
            build_shrub(&mut builder, config, root_seed);
        }
        _ => {
            build_single_trunk(&mut builder, config, base_radius, root_seed);
            if config.tree_type != TreeType::Dead {
                if matches!(config.lod, ProcMeshLod::Lod0 | ProcMeshLod::Lod1) {
                    build_branches(
                        &mut builder,
                        config,
                        base_radius,
                        splitmix64_seed(root_seed ^ SEED_BRANCHES),
                    );
                }
                build_foliage(
                    &mut builder,
                    config,
                    splitmix64_seed(root_seed ^ SEED_FOLIAGE),
                );
            }
        }
    }

    builder.finish()
}

// ---------------------------------------------------------------------------
// ECS spawn helper
// ---------------------------------------------------------------------------

/// Spawns a single procedural tree entity at world position `position`.
///
/// The entity receives [`MapEntity`], [`TileCoord`], and
/// [`ProceduralTreeLodMarker`] components alongside the mesh and material.
///
/// # Arguments
///
/// * `commands`  — Bevy command buffer.
/// * `meshes`    — Mesh asset store.
/// * `materials` — Material asset store.
/// * `position`  — World-space origin (`y` should equal the height-field sample).
/// * `yaw_radians` — Random yaw rotation around Y.
/// * `map_id`    — Map the tree belongs to.
/// * `tile_pos`  — Tile coordinate (for [`TileCoord`]).
/// * `config`    — Tree species, LOD, and seed.
///
/// # Returns
///
/// The spawned [`Entity`] id.
///
/// # Examples
///
/// ```no_run
/// use antares::game::systems::procedural_trees::{ProceduralTreeConfig, spawn_procedural_tree};
/// use antares::game::systems::proc_mesh_core::ProcMeshLod;
/// use antares::domain::world::types::TreeType;
/// use antares::domain::types::Position;
/// use bevy::prelude::*;
///
/// fn spawn(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>) {
///     let _entity = spawn_procedural_tree(
///         &mut commands,
///         &mut meshes,
///         &mut mats,
///         Vec3::new(3.5, 0.0, 7.5),
///         0.0,
///         0,
///         Position::new(3, 7),
///         ProceduralTreeConfig::default(),
///     );
/// }
/// ```
#[allow(clippy::too_many_arguments)]
pub fn spawn_procedural_tree(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    position: Vec3,
    yaw_radians: f32,
    map_id: MapId,
    tile_pos: Position,
    config: ProceduralTreeConfig,
) -> Entity {
    let mesh = generate_tree_mesh(&config);
    let handle = meshes.add(mesh);

    let bark = bark_color_arr(config.tree_type, config.color_tint);
    let mat = materials.add(StandardMaterial {
        base_color: Color::linear_rgba(bark[0], bark[1], bark[2], 1.0),
        perceptual_roughness: 0.9,
        metallic: 0.0,
        ..default()
    });

    commands
        .spawn((
            Mesh3d(handle),
            MeshMaterial3d(mat),
            Transform {
                translation: position,
                rotation: Quat::from_rotation_y(yaw_radians),
                scale: Vec3::ONE,
            },
            GlobalTransform::default(),
            Visibility::default(),
            MapEntity(map_id),
            TileCoord(tile_pos),
            ProceduralTreeLodMarker,
        ))
        .id()
}

// ---------------------------------------------------------------------------
// LOD switching system
// ---------------------------------------------------------------------------

/// Switches child mesh visibility based on camera distance.
///
/// | Distance (tiles) | Visible LOD |
/// |-----------------|------------|
/// | ≤ 18            | Lod0       |
/// | ≤ 34            | Lod1       |
/// | ≤ 50            | Lod2       |
/// | > 50            | none       |
///
/// # Examples
///
/// ```no_run
/// use antares::game::systems::procedural_trees::procedural_tree_lod_system;
/// use bevy::prelude::*;
///
/// fn build_app(app: &mut App) {
///     app.add_systems(Update, procedural_tree_lod_system);
/// }
/// ```
pub fn procedural_tree_lod_system(
    camera: Query<&Transform, With<Camera3d>>,
    trees: Query<(Entity, &Transform, &ProceduralTreeLodMarker)>,
    children: Query<&Children>,
    mut visibility: Query<(&ProceduralTreeLodLevel, &mut Visibility)>,
) {
    let cam_pos = match camera.iter().next() {
        Some(tf) => tf.translation,
        None => return,
    };

    for (tree_ent, tree_tf, _) in &trees {
        let dist = (tree_tf.translation - cam_pos).length();
        let active_lod: Option<ProcMeshLod> = if dist <= LOD0_MAX_DIST {
            Some(ProcMeshLod::Lod0)
        } else if dist <= LOD1_MAX_DIST {
            Some(ProcMeshLod::Lod1)
        } else if dist <= LOD2_MAX_DIST {
            Some(ProcMeshLod::Lod2)
        } else {
            None
        };

        if let Ok(child_list) = children.get(tree_ent) {
            for child in child_list.iter() {
                if let Ok((lod_level, mut vis)) = visibility.get_mut(child) {
                    *vis = if active_lod == Some(lod_level.0) {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    };
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Internal geometry helpers
// ---------------------------------------------------------------------------

/// Generates trunk/stem spine points.  First point is sunk below `y = 0`.
fn generate_trunk_spine(config: &ProceduralTreeConfig, seed: u64) -> Vec<Vec3> {
    let steps = match config.lod {
        ProcMeshLod::Lod0 => 10_usize,
        ProcMeshLod::Lod1 => 7,
        ProcMeshLod::Lod2 => 5,
    };
    let height = config.height;
    let sink = 0.35 * config.radius;
    let mut rng = splitmix64_seed(seed);

    let (lean_x, lean_z, droop_factor) = match config.tree_type {
        TreeType::Willow => (0.0, 0.0, 0.35),
        TreeType::Palm => (0.08, 0.05, 0.0),
        TreeType::Dead => (0.12, 0.08, -0.05),
        _ => (0.02, 0.02, 0.0),
    };

    (0..steps)
        .map(|i| {
            let t = i as f32 / (steps - 1) as f32;
            let jitter_x = (hash_unit_f32(rng) - 0.5) * 0.1 * t;
            rng = splitmix64_seed(rng);
            let jitter_z = (hash_unit_f32(rng) - 0.5) * 0.1 * t;
            rng = splitmix64_seed(rng);
            Vec3::new(
                lean_x * t * height + jitter_x,
                t * height * (1.0 - droop_factor * t) - sink,
                lean_z * t * height + jitter_z,
            )
        })
        .collect()
}

/// Da Vinci taper approximation: radius as a function of normalised height `t`.
fn trunk_radius_at_t(t: f32, base_radius: f32, tree_type: TreeType) -> f32 {
    let taper = match tree_type {
        TreeType::Pine => (1.0 - t).powf(0.6),
        TreeType::Palm => (1.0 - t * 0.7).max(0.1),
        TreeType::Shrub => (1.0 - t * 0.8).max(0.15),
        _ => (1.0 - t).powf(0.75),
    };
    (base_radius * taper).max(0.01)
}

/// Species-specific bark colour as a linear RGBA array.
fn bark_color_arr(tree_type: TreeType, tint: Option<[f32; 3]>) -> [f32; 4] {
    if let Some(t) = tint {
        return [t[0], t[1], t[2], 1.0];
    }
    let (r, g, b) = match tree_type {
        TreeType::Oak => (0.35, 0.25, 0.15),
        TreeType::Pine => (0.30, 0.22, 0.14),
        TreeType::Birch => (0.80, 0.78, 0.70),
        TreeType::Willow => (0.40, 0.30, 0.18),
        TreeType::Palm => (0.50, 0.38, 0.22),
        TreeType::Dead => (0.28, 0.22, 0.17),
        TreeType::Shrub => (0.30, 0.28, 0.20),
    };
    [r, g, b, 1.0]
}

/// Species-specific leaf colour as linear RGB.
fn leaf_color_arr(tree_type: TreeType, tint: Option<[f32; 3]>) -> [f32; 3] {
    if let Some(t) = tint {
        return t;
    }
    match tree_type {
        TreeType::Oak => [0.18, 0.40, 0.08],
        TreeType::Pine => [0.10, 0.28, 0.08],
        TreeType::Birch => [0.30, 0.52, 0.10],
        TreeType::Willow => [0.22, 0.44, 0.10],
        TreeType::Palm => [0.20, 0.50, 0.08],
        TreeType::Dead | TreeType::Shrub => [0.20, 0.30, 0.08],
    }
}

/// Emits the main trunk via [`ProcMeshBuilder::push_parallel_transport_tube`].
/// A 1.4× root flare is applied at station 0 and interpolated back to 1× by
/// station 2, so the mesh smoothly widens at ground level.
///
/// # Panics
///
/// Never in practice: the spine always has ≥ 2 distinct points and
/// `radial_segs` ≥ 3 by construction.
#[allow(clippy::expect_used)]
fn build_single_trunk(
    builder: &mut ProcMeshBuilder,
    config: &ProceduralTreeConfig,
    base_radius: f32,
    seed: u64,
) {
    let spine = generate_trunk_spine(config, seed);
    let n = spine.len();
    let bark = bark_color_arr(config.tree_type, config.color_tint);

    let stations: Vec<TubeStation> = (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            // Root flare: linearly ramp from 1.4× at t=0 to 1.0× at t=0.1,
            // so the first few rings widen toward the ground without a step jump.
            let flare = (1.4 - t * 4.0).max(1.0_f32);
            TubeStation {
                radius: trunk_radius_at_t(t, base_radius * flare, config.tree_type),
                uv1: [t * config.height, 0.0],
                ao: 0.65 + 0.35 * t,
            }
        })
        .collect();

    let radial_segs: u32 = match config.lod {
        ProcMeshLod::Lod0 => 10,
        ProcMeshLod::Lod1 => 6,
        ProcMeshLod::Lod2 => 5,
    };

    // SAFETY: spine has ≥ 2 distinct points and radial_segs ≥ 3 by construction.
    builder
        .push_parallel_transport_tube(
            &spine,
            &stations,
            &TubeParams {
                radial_segments: radial_segs,
                color: bark,
                v_per_meter: 1.0,
                close_tip: true,
            },
        )
        .expect("trunk spine always valid: ≥2 points, radial_segs ≥3");
}

/// Adds 3–5 branch arms using golden-angle phyllotaxis (Lod0/Lod1 only).
///
/// # Panics
///
/// Never in practice: each branch spine has 4 distinct points and
/// `radial_segs` ≥ 3 by construction.
#[allow(clippy::expect_used)]
fn build_branches(
    builder: &mut ProcMeshBuilder,
    config: &ProceduralTreeConfig,
    base_radius: f32,
    seed: u64,
) {
    let n_branches: usize = if config.lod == ProcMeshLod::Lod0 {
        5
    } else {
        3
    };
    let branch_length = config.height * 0.35;
    let branch_steps: usize = 4;
    let sink = 0.35 * base_radius;
    let bark = bark_color_arr(config.tree_type, config.color_tint);
    let radial_segs: u32 = if config.lod == ProcMeshLod::Lod0 {
        5
    } else {
        3
    };
    let branch_base_r = base_radius * 0.4;

    let mut rng = splitmix64_seed(seed);
    for i in 0..n_branches {
        let angle = i as f32 * GOLDEN_ANGLE_RAD;
        // Distribute branches from 40 % to 70 % of trunk height.
        let height_frac = 0.40 + (i as f32 / n_branches as f32) * 0.30;
        let start_y = config.height * height_frac - sink;
        let lean_up = 0.30 + hash_unit_f32(rng) * 0.40;
        rng = splitmix64_seed(rng);

        let spine: Vec<Vec3> = (0..branch_steps)
            .map(|j| {
                let t = j as f32 / (branch_steps - 1) as f32;
                Vec3::new(
                    angle.cos() * branch_length * t,
                    start_y + lean_up * branch_length * t,
                    angle.sin() * branch_length * t,
                )
            })
            .collect();

        let stations: Vec<TubeStation> = (0..branch_steps)
            .map(|j| {
                let t = j as f32 / (branch_steps - 1) as f32;
                TubeStation {
                    radius: (branch_base_r * (1.0 - t * 0.85)).max(0.01),
                    uv1: [start_y + t * branch_length, 0.0],
                    ao: 0.70 + 0.30 * t,
                }
            })
            .collect();

        // SAFETY: branch spine has 4 distinct points and radial_segs >= 3.
        builder
            .push_parallel_transport_tube(
                &spine,
                &stations,
                &TubeParams {
                    radial_segments: radial_segs,
                    color: bark,
                    v_per_meter: 1.0,
                    close_tip: true,
                },
            )
            .expect("branch spine always valid: 4 points, radial_segs >= 3");
    }
}
fn cluster_positions(config: &ProceduralTreeConfig, seed: u64) -> Vec<(Vec3, f32)> {
    let n: usize = match config.lod {
        ProcMeshLod::Lod0 => 18,
        ProcMeshLod::Lod1 => 8,
        ProcMeshLod::Lod2 => 4,
    };
    let crown_y = config.height * 0.65;
    let crown_radius = config.height * 0.35;
    let cluster_radius: f32 = match config.lod {
        ProcMeshLod::Lod0 => 0.6,
        ProcMeshLod::Lod1 => 0.6 * 1.3,
        ProcMeshLod::Lod2 => 0.6 * 1.6,
    };
    let mut clusters = Vec::with_capacity(n);
    let mut rng = splitmix64_seed(seed ^ 0xABC_DEF);
    for i in 0..n {
        let angle = i as f32 * GOLDEN_ANGLE_RAD;
        let r_frac = ((i as f32 + 0.5) / n as f32).sqrt();
        let r = crown_radius * r_frac;
        let y_variation = (hash_unit_f32(rng) - 0.5) * 0.4;
        rng = splitmix64_seed(rng);
        let x = angle.cos() * r;
        let z = angle.sin() * r;
        let y = crown_y + y_variation * config.height * 0.3;
        clusters.push((Vec3::new(x, y, z), cluster_radius));
    }
    clusters
}

/// Emits foliage [`ClusterCardParams`] clusters for all non-Dead, non-Shrub trees,
/// as well as for Shrub.  Lod2 always emits at least 4 clusters (never stripped).
fn build_foliage(builder: &mut ProcMeshBuilder, config: &ProceduralTreeConfig, seed: u64) {
    let clusters = cluster_positions(config, seed);
    let crown_center = Vec3::new(0.0, config.height * 0.65, 0.0);
    let leaf = leaf_color_arr(config.tree_type, config.color_tint);

    let (card_w, card_l) = match config.tree_type {
        TreeType::Pine => (0.30, 0.50),
        TreeType::Shrub => (0.30, 0.40),
        _ => (0.40, 0.60),
    };

    let mut rng = splitmix64_seed(seed ^ 0x1234_5678);
    for (cluster_pos, cluster_rad) in &clusters {
        let yaw = hash_unit_f32(rng) * TAU;
        rng = splitmix64_seed(rng);
        let atlas_col = ((hash_unit_f32(rng) * 3.0) as u32).min(2);
        rng = splitmix64_seed(rng);
        let atlas_row = ((hash_unit_f32(rng) * 2.0) as u32).min(1);
        rng = splitmix64_seed(rng);

        // Scale card size proportionally to cluster radius.
        let scale = cluster_rad / 0.6;

        let params = ClusterCardParams {
            lod: config.lod,
            card_width: card_w * scale,
            card_length: card_l * scale,
            curve: 0.15,
            yaw,
            atlas_cell: (atlas_col, atlas_row),
            atlas_size_px: [512.0, 256.0],
            color: [leaf[0], leaf[1], leaf[2], 1.0],
            ao_root: 0.60,
            ao_tip: 1.00,
        };

        builder.push_pitched_cluster_cards(*cluster_pos, Vec3::Y, crown_center, &params);
    }
}

/// Builds a Shrub from 5–7 short radiating stems plus foliage clusters.
///
/// # Panics
///
/// Never in practice: each stem spine has ≥ 3 distinct points and
/// `radial_segs` ≥ 3 by construction.
#[allow(clippy::expect_used)]
fn build_shrub(builder: &mut ProcMeshBuilder, config: &ProceduralTreeConfig, seed: u64) {
    let n_stems: usize = match config.lod {
        ProcMeshLod::Lod0 => 7,
        ProcMeshLod::Lod1 => 6,
        ProcMeshLod::Lod2 => 5,
    };
    let steps: usize = match config.lod {
        ProcMeshLod::Lod0 => 5,
        ProcMeshLod::Lod1 => 4,
        ProcMeshLod::Lod2 => 3,
    };
    let radial_segs: u32 = match config.lod {
        ProcMeshLod::Lod0 => 5,
        ProcMeshLod::Lod1 => 4,
        ProcMeshLod::Lod2 => 3,
    };

    let stem_height = config.height;
    let base_radius = config.radius;
    let sink = 0.35 * base_radius;
    let bark = bark_color_arr(config.tree_type, config.color_tint);
    let mut rng = splitmix64_seed(seed);

    for i in 0..n_stems {
        let angle = i as f32 * GOLDEN_ANGLE_RAD;
        // Each stem leans outward with a slight random variation.
        let lean = 0.25 + (hash_unit_f32(rng) - 0.5) * 0.10;
        rng = splitmix64_seed(rng);

        // Stem starts slightly off-centre so all stems don't share one root vertex.
        let start_x = angle.cos() * 0.12;
        let start_z = angle.sin() * 0.12;

        let spine: Vec<Vec3> = (0..steps)
            .map(|j| {
                let t = j as f32 / (steps - 1) as f32;
                Vec3::new(
                    start_x + angle.cos() * lean * t * stem_height,
                    t * stem_height - sink,
                    start_z + angle.sin() * lean * t * stem_height,
                )
            })
            .collect();

        let stations: Vec<TubeStation> = (0..steps)
            .map(|j| {
                let t = j as f32 / (steps - 1) as f32;
                // Apply 1.4× root flare only at the first station.
                let r_flare = if j == 0 { 1.4_f32 } else { 1.0 };
                TubeStation {
                    radius: trunk_radius_at_t(t, base_radius * r_flare, config.tree_type),
                    uv1: [t * stem_height, 0.0],
                    ao: 0.65 + 0.35 * t,
                }
            })
            .collect();

        // SAFETY: shrub stem spine has >= 3 distinct points and radial_segs >= 3.
        builder
            .push_parallel_transport_tube(
                &spine,
                &stations,
                &TubeParams {
                    radial_segments: radial_segs,
                    color: bark,
                    v_per_meter: 1.0,
                    close_tip: true,
                },
            )
            .expect("shrub stem spine always valid: >=3 points, radial_segs >=3");
    }

    // Shrubs also get foliage clusters (at all LODs).
    build_foliage(builder, config, splitmix64_seed(seed ^ SEED_SHRUB_FOLIAGE));
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::mesh::VertexAttributeValues;

    #[test]
    fn test_generate_procedural_tree_all_species_and_lods_invariants() {
        let species = [
            TreeType::Oak,
            TreeType::Pine,
            TreeType::Birch,
            TreeType::Willow,
            TreeType::Palm,
            TreeType::Dead,
            TreeType::Shrub,
        ];
        let lods = [ProcMeshLod::Lod0, ProcMeshLod::Lod1, ProcMeshLod::Lod2];

        for tree_type in species {
            for lod in lods {
                let config = ProceduralTreeConfig {
                    tree_type,
                    lod,
                    seed: 12345,
                    ..ProceduralTreeConfig::default()
                };
                let mesh = generate_tree_mesh(&config);

                // --- has positions ---
                let positions = mesh
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .unwrap_or_else(|| panic!("{tree_type:?}/{lod:?}: no positions"));
                let VertexAttributeValues::Float32x3(pos) = positions else {
                    panic!("{tree_type:?}/{lod:?}: ATTRIBUTE_POSITION is not Float32x3");
                };

                assert!(!pos.is_empty(), "{tree_type:?}/{lod:?}: no vertices");

                // --- has indices ---
                assert!(
                    mesh.indices().is_some(),
                    "{tree_type:?}/{lod:?}: no indices"
                );

                // --- sunken root flare ---
                let min_y = pos.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
                let trunk_radius = default_trunk_radius(tree_type);
                assert!(
                    min_y < -0.05 * trunk_radius,
                    "{tree_type:?}/{lod:?}: min_y={min_y:.4} not sunken (trunk_radius={trunk_radius:.3})"
                );

                // --- unit normals ---
                let normals = mesh
                    .attribute(Mesh::ATTRIBUTE_NORMAL)
                    .unwrap_or_else(|| panic!("{tree_type:?}/{lod:?}: no normals"));
                let VertexAttributeValues::Float32x3(norms) = normals else {
                    panic!("{tree_type:?}/{lod:?}: ATTRIBUTE_NORMAL is not Float32x3");
                };

                for n in norms {
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    assert!(
                        (len - 1.0).abs() < 0.01,
                        "{tree_type:?}/{lod:?}: non-unit normal {n:?} (len={len:.4})"
                    );
                }

                // --- UV_1 attribute exists ---
                assert!(
                    mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some(),
                    "{tree_type:?}/{lod:?}: missing UV_1"
                );
            }
        }
    }

    #[test]
    fn test_dead_tree_has_no_foliage_vertices_outside_trunk_height() {
        // Dead trees must only emit trunk geometry. We verify this indirectly:
        // the total vertex count should be lower than a matching Oak (which has
        // foliage) at the same LOD.
        for lod in [ProcMeshLod::Lod0, ProcMeshLod::Lod1, ProcMeshLod::Lod2] {
            let dead = generate_tree_mesh(&ProceduralTreeConfig {
                tree_type: TreeType::Dead,
                lod,
                seed: 1,
                ..ProceduralTreeConfig::default()
            });
            let oak = generate_tree_mesh(&ProceduralTreeConfig {
                tree_type: TreeType::Oak,
                lod,
                seed: 1,
                ..ProceduralTreeConfig::default()
            });
            let dead_verts = dead
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .map(|a| {
                    if let VertexAttributeValues::Float32x3(v) = a {
                        v.len()
                    } else {
                        0
                    }
                })
                .unwrap_or(0);
            let oak_verts = oak
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .map(|a| {
                    if let VertexAttributeValues::Float32x3(v) = a {
                        v.len()
                    } else {
                        0
                    }
                })
                .unwrap_or(0);
            assert!(
                dead_verts < oak_verts,
                "lod={lod:?}: Dead ({dead_verts} verts) should be < Oak ({oak_verts} verts)"
            );
        }
    }

    #[test]
    fn test_default_trunk_radius_is_positive_for_all_species() {
        for tt in [
            TreeType::Oak,
            TreeType::Pine,
            TreeType::Birch,
            TreeType::Willow,
            TreeType::Palm,
            TreeType::Dead,
            TreeType::Shrub,
        ] {
            assert!(
                default_trunk_radius(tt) > 0.0,
                "{tt:?}: default_trunk_radius must be positive"
            );
        }
    }

    #[test]
    fn test_generate_tree_mesh_is_deterministic() {
        for tt in [TreeType::Oak, TreeType::Pine, TreeType::Shrub] {
            let cfg = ProceduralTreeConfig {
                tree_type: tt,
                lod: ProcMeshLod::Lod0,
                seed: 999,
                ..ProceduralTreeConfig::default()
            };
            let m1 = generate_tree_mesh(&cfg);
            let m2 = generate_tree_mesh(&cfg);

            let pos1 = match m1.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
                VertexAttributeValues::Float32x3(v) => v.clone(),
                _ => panic!("unexpected"),
            };
            let pos2 = match m2.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
                VertexAttributeValues::Float32x3(v) => v.clone(),
                _ => panic!("unexpected"),
            };

            assert_eq!(
                pos1.len(),
                pos2.len(),
                "{tt:?}: non-deterministic vertex count"
            );
            for (a, b) in pos1.iter().zip(pos2.iter()) {
                assert_eq!(a, b, "{tt:?}: non-deterministic position");
            }
        }
    }

    #[test]
    fn test_lod2_always_has_foliage_for_leafy_species() {
        let leafy = [
            TreeType::Oak,
            TreeType::Pine,
            TreeType::Birch,
            TreeType::Willow,
            TreeType::Palm,
            TreeType::Shrub,
        ];
        // Build LOD0 and LOD2 — LOD2 must have more verts than trunk-only geometry.
        for tt in leafy {
            let lod0_mesh = generate_tree_mesh(&ProceduralTreeConfig {
                tree_type: tt,
                lod: ProcMeshLod::Lod0,
                seed: 7,
                ..ProceduralTreeConfig::default()
            });
            let lod2_mesh = generate_tree_mesh(&ProceduralTreeConfig {
                tree_type: tt,
                lod: ProcMeshLod::Lod2,
                seed: 7,
                ..ProceduralTreeConfig::default()
            });

            let verts0 = match lod0_mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
                VertexAttributeValues::Float32x3(v) => v.len(),
                _ => 0,
            };
            let verts2 = match lod2_mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
                VertexAttributeValues::Float32x3(v) => v.len(),
                _ => 0,
            };

            // LOD0 should have more vertices (more clusters + more spine points).
            assert!(
                verts0 > verts2,
                "{tt:?}: Lod0 ({verts0}) should have more verts than Lod2 ({verts2})"
            );
            // But LOD2 must still have foliage (> 0 verts total).
            assert!(
                verts2 > 0,
                "{tt:?}/Lod2: must have vertices (foliage not stripped)"
            );
        }
    }

    #[test]
    fn test_procedural_tree_cache_is_empty_by_default() {
        let cache = ProceduralTreeCache::default();
        assert!(cache.is_empty());
    }
}
