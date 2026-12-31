// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Procedural craggy mountain peak meshes (Option M1 hybrid mountains).
//!
//! The continuous [`TerrainHeightField`](super::terrain_height::TerrainHeightField)
//! only lifts mountain tiles into low, grounded foothills. The tall massifs are
//! generated here as deterministic procedural rock clusters, one per
//! [`TerrainMeshStyle::Mountain`] tile:
//!
//! * [`MountainTileShape`] inspects a tile's four mountain neighbours, its
//!   height override and its [`RockVariant`].
//! * [`build_mountain_peak_builder`] / [`build_mountain_peak_mesh`] build the
//!   cluster geometry in a canonical orientation. Every cluster sinks
//!   [`MOUNTAIN_SINK_DEPTH`] units below the local ground so no base gap ever
//!   shows on sloped foothills.
//! * [`MountainMeshCache`] shares meshes between tiles with the same
//!   `(RockVariant, canonical_neighbor_mask, height_bucket, variant_bucket)` key
//!   (at most [`MOUNTAIN_MAX_VARIANTS_PER_SHAPE`] variants per shape).
//! * [`MountainPeakPlacement`] derives deterministic XZ jitter, non-uniform XZ
//!   scale and a 90-degree yaw permutation per tile so large ranges never
//!   repeat in a visible grid.
//! * [`spawn_mountain_peak`] spawns the cached mesh with `MapEntity`,
//!   `TileCoord` and [`MountainPeakMarker`].
//!
//! # Examples
//!
//! ```
//! use antares::domain::world::RockVariant;
//! use antares::game::systems::procedural_mountains::build_mountain_peak_builder;
//!
//! let peak = build_mountain_peak_builder(RockVariant::Jagged, 0b0101, 3.0, 0);
//! assert!(peak.min_y().unwrap() <= -0.55);
//! ```

use super::map::{MapEntity, TileCoord};
use super::proc_mesh_core::{
    IcosphereBlobParams, ProcMeshBuilder, hash_unit_f32, splitmix64_combine, value_noise_3d,
};
use crate::domain::types::{MapId, Position};
use crate::domain::world::terrain::{TerrainDatabase, TerrainMeshStyle};
use crate::domain::world::{Map, RockVariant};
use bevy::prelude::*;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Depth in world units that every peak cluster sinks below the local ground.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_mountains::MOUNTAIN_SINK_DEPTH;
///
/// assert_eq!(MOUNTAIN_SINK_DEPTH, 0.65);
/// ```
pub const MOUNTAIN_SINK_DEPTH: f32 = 0.65;

/// Default mountain height when `tile.visual.height` is unset.
pub const MOUNTAIN_DEFAULT_HEIGHT: f32 = 3.0;

/// Lower clamp for `tile.visual.height` on mountain tiles.
pub const MOUNTAIN_MIN_HEIGHT: f32 = 1.2;

/// Upper clamp for `tile.visual.height` on mountain tiles.
pub const MOUNTAIN_MAX_HEIGHT: f32 = 8.0;

/// Height multiplier applied to interior tiles (all four neighbours mountain).
pub const MOUNTAIN_INTERIOR_HEIGHT_FACTOR: f32 = 1.25;

/// Maximum spawn-time XZ jitter in tiles (applied as `+-`).
pub const MOUNTAIN_JITTER_TILES: f32 = 0.15;

/// Minimum non-uniform XZ spawn scale.
pub const MOUNTAIN_SCALE_MIN: f32 = 0.90;

/// Maximum non-uniform XZ spawn scale.
pub const MOUNTAIN_SCALE_MAX: f32 = 1.15;

/// Maximum cached mesh variants per canonical shape bucket.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_mountains::MOUNTAIN_MAX_VARIANTS_PER_SHAPE;
///
/// assert_eq!(MOUNTAIN_MAX_VARIANTS_PER_SHAPE, 4);
/// ```
pub const MOUNTAIN_MAX_VARIANTS_PER_SHAPE: u8 = 4;

/// Neighbour mask bit: mountain neighbour to the north (`y - 1`, world `-Z`).
pub const MASK_NORTH: u8 = 1 << 0;
/// Neighbour mask bit: mountain neighbour to the east (`x + 1`, world `+X`).
pub const MASK_EAST: u8 = 1 << 1;
/// Neighbour mask bit: mountain neighbour to the south (`y + 1`, world `+Z`).
pub const MASK_SOUTH: u8 = 1 << 2;
/// Neighbour mask bit: mountain neighbour to the west (`x - 1`, world `-X`).
pub const MASK_WEST: u8 = 1 << 3;
/// Neighbour mask with all four sides set (interior tile).
pub const MASK_ALL: u8 = MASK_NORTH | MASK_EAST | MASK_SOUTH | MASK_WEST;

/// Width of a mesh-height bucket in world units.
const HEIGHT_BUCKET_STEP: f32 = 0.4;
/// Seed namespace for peak mesh generation.
const PEAK_MESH_SEED: u64 = 0x4D4F_554E_5441_494E;
/// Seed namespace for spawn-time placement variation.
const PEAK_PLACEMENT_SEED: u64 = 0x504C_4143_454D_454E;
/// Normal-Y threshold above which accent colours (snow/moss) blend in.
const ACCENT_MIN_NORMAL_Y: f32 = 0.58;
/// Fraction of the peak height above which upward faces are snow-capped.
const SNOW_LINE_FRACTION: f32 = 0.65;
/// Height above ground over which basal ambient occlusion fades out.
const GROUND_AO_HEIGHT: f32 = 1.1;
/// Darkest basal ambient occlusion factor.
const GROUND_AO_MIN: f32 = 0.55;
/// Planar UV scale (UV units per world unit).
const PEAK_UV_SCALE: f32 = 0.5;
/// Exponent shaping how quickly spires taper toward their tips.
const TAPER_EXPONENT: f32 = 1.3;
/// Snow accent colour (linear, intentionally slightly over-bright so the
/// multiplied rock albedo still reads as snow).
const SNOW_COLOR: [f32; 3] = [1.35, 1.38, 1.45];
/// Mossy scree accent colour (linear).
const MOSS_COLOR: [f32; 3] = [0.62, 0.80, 0.48];
/// Perceptual roughness of the matte mountain material.
const MOUNTAIN_ROUGHNESS: f32 = 0.90;
/// Perceptual roughness of crystal trim.
const CRYSTAL_ROUGHNESS: f32 = 0.35;
/// Reflectance of the mountain material.
const MOUNTAIN_REFLECTANCE: f32 = 0.20;

// ==================== Components ====================

/// Tags a procedural mountain massif entity for map unload cleanup.
///
/// Peak entities also carry [`MapEntity`], which the map cleanup systems use
/// for despawning; the marker lets tests and tools find massifs directly.
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use antares::game::systems::procedural_mountains::MountainPeakMarker;
///
/// let marker = MountainPeakMarker { map_id: 1, origin: Position::new(3, 4) };
/// assert_eq!(marker.origin, Position::new(3, 4));
/// ```
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MountainPeakMarker {
    /// Map the peak belongs to.
    pub map_id: MapId,
    /// Tile the peak was spawned for.
    pub origin: Position,
}

// ==================== Neighbour masks ====================

fn rotate_mask_quarter(mask: u8) -> u8 {
    // A +90 degree yaw about +Y maps east -> north -> west -> south -> east.
    let mut out = 0;
    if mask & MASK_EAST != 0 {
        out |= MASK_NORTH;
    }
    if mask & MASK_NORTH != 0 {
        out |= MASK_WEST;
    }
    if mask & MASK_WEST != 0 {
        out |= MASK_SOUTH;
    }
    if mask & MASK_SOUTH != 0 {
        out |= MASK_EAST;
    }
    out
}

/// Rotates a neighbour mask by `quarter_turns` x +90 degrees of yaw.
///
/// The rotation matches `Quat::from_rotation_y(quarter_turns * 90deg)`:
/// east becomes north, north becomes west, west becomes south and south
/// becomes east.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_mountains::{
///     rotate_neighbor_mask, MASK_EAST, MASK_NORTH,
/// };
///
/// assert_eq!(rotate_neighbor_mask(MASK_EAST, 1), MASK_NORTH);
/// assert_eq!(rotate_neighbor_mask(MASK_EAST, 4), MASK_EAST);
/// ```
pub fn rotate_neighbor_mask(mask: u8, quarter_turns: u8) -> u8 {
    (0..quarter_turns % 4).fold(mask & MASK_ALL, |m, _| rotate_mask_quarter(m))
}

/// Returns `(canonical_mask, quarter_turns)` for a real neighbour mask.
///
/// The canonical mask is the numerically smallest rotation of `mask`;
/// rotating a mesh built for it by `quarter_turns` x +90 degrees of yaw
/// reproduces the real neighbour layout.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_mountains::{
///     canonical_neighbor_mask, rotate_neighbor_mask, MASK_SOUTH,
/// };
///
/// let (canonical, turns) = canonical_neighbor_mask(MASK_SOUTH);
/// assert_eq!(rotate_neighbor_mask(canonical, turns), MASK_SOUTH);
/// ```
pub fn canonical_neighbor_mask(mask: u8) -> (u8, u8) {
    let mask = mask & MASK_ALL;
    let mut best = mask;
    let mut best_steps = 0u8;
    let mut current = mask;
    for steps in 1..4u8 {
        current = rotate_mask_quarter(current);
        if current < best {
            best = current;
            best_steps = steps;
        }
    }
    (best, (4 - best_steps) % 4)
}

// ==================== Tile shape ====================

/// Mountain-tile shape inputs derived from the map.
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_MOUNTAIN};
/// use antares::domain::world::{Map, RockVariant};
/// use antares::game::systems::procedural_mountains::MountainTileShape;
///
/// let db = builtin_terrain_db();
/// let mut map = Map::new(1, "m".to_string(), "m".to_string(), 3, 3);
/// for (x, y) in [(1, 1), (2, 1)] {
///     map.get_tile_mut(Position::new(x, y)).unwrap().terrain = TERRAIN_MOUNTAIN;
/// }
/// let shape = MountainTileShape::from_map(&map, Position::new(1, 1), &db).unwrap();
/// assert_eq!(shape.rock_variant, RockVariant::Jagged);
/// assert!(!shape.is_interior());
/// assert!(MountainTileShape::from_map(&map, Position::new(0, 0), &db).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MountainTileShape {
    /// Bitmask of mountain neighbours (`MASK_NORTH | MASK_EAST | ...`).
    pub neighbor_mask: u8,
    /// Tile height before the interior multiplier (clamped `1.2..=8.0`).
    pub base_height: f32,
    /// Rock variant (default [`RockVariant::Jagged`]).
    pub rock_variant: RockVariant,
}

impl MountainTileShape {
    /// Inspects `pos` in `map`; returns `None` unless the tile is a mountain.
    pub fn from_map(map: &Map, pos: Position, terrain_db: &TerrainDatabase) -> Option<Self> {
        let is_mountain = |p: Position| {
            map.get_tile(p)
                .and_then(|t| terrain_db.get_by_id(t.terrain))
                .is_some_and(|d| d.mesh_style == TerrainMeshStyle::Mountain)
        };
        if !is_mountain(pos) {
            return None;
        }
        let tile = map.get_tile(pos)?;
        let mut neighbor_mask = 0;
        for (bit, dx, dy) in [
            (MASK_NORTH, 0, -1),
            (MASK_EAST, 1, 0),
            (MASK_SOUTH, 0, 1),
            (MASK_WEST, -1, 0),
        ] {
            if is_mountain(Position::new(pos.x + dx, pos.y + dy)) {
                neighbor_mask |= bit;
            }
        }
        Some(Self {
            neighbor_mask,
            base_height: tile
                .visual
                .height
                .unwrap_or(MOUNTAIN_DEFAULT_HEIGHT)
                .clamp(MOUNTAIN_MIN_HEIGHT, MOUNTAIN_MAX_HEIGHT),
            rock_variant: tile.visual.rock_variant.unwrap_or(RockVariant::Jagged),
        })
    }

    /// Returns `true` when all four neighbours are mountains.
    pub fn is_interior(&self) -> bool {
        self.neighbor_mask == MASK_ALL
    }

    /// Final peak height: interior tiles rise 1.25x higher than border tiles.
    pub fn peak_height(&self) -> f32 {
        if self.is_interior() {
            self.base_height * MOUNTAIN_INTERIOR_HEIGHT_FACTOR
        } else {
            self.base_height
        }
    }

    /// Height bucket of [`Self::peak_height`] used as a mesh-cache key.
    pub fn height_bucket(&self) -> u8 {
        mountain_height_bucket(self.peak_height())
    }
}

/// Quantises a peak height into a cache bucket.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_mountains::{
///     mountain_bucket_height, mountain_height_bucket,
/// };
///
/// let bucket = mountain_height_bucket(3.0);
/// assert!((mountain_bucket_height(bucket) - 3.0).abs() <= 0.21);
/// ```
pub fn mountain_height_bucket(height: f32) -> u8 {
    ((height - MOUNTAIN_MIN_HEIGHT) / HEIGHT_BUCKET_STEP)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Returns the mesh height represented by a height bucket.
///
/// # Examples
///
/// ```
/// use antares::game::systems::procedural_mountains::mountain_bucket_height;
///
/// assert_eq!(mountain_bucket_height(0), 1.2);
/// ```
pub fn mountain_bucket_height(bucket: u8) -> f32 {
    MOUNTAIN_MIN_HEIGHT + f32::from(bucket) * HEIGHT_BUCKET_STEP
}

// ==================== Geometry ====================

struct RockProfile {
    jaggedness: f32,
    terrace_steps: f32,
    facet_sharpness: f32,
    noise_frequency: f32,
    taper: f32,
    base_color: [f32; 3],
}

fn rock_profile(variant: RockVariant) -> RockProfile {
    match variant {
        RockVariant::Jagged => RockProfile {
            jaggedness: 0.34,
            terrace_steps: 0.0,
            facet_sharpness: 0.72,
            noise_frequency: 2.0,
            taper: 0.70,
            base_color: [0.90, 0.88, 0.86],
        },
        RockVariant::Layered => RockProfile {
            jaggedness: 0.14,
            terrace_steps: 5.0,
            facet_sharpness: 0.65,
            noise_frequency: 1.4,
            taper: 0.30,
            base_color: [0.98, 0.90, 0.80],
        },
        RockVariant::Smooth => RockProfile {
            jaggedness: 0.18,
            terrace_steps: 0.0,
            facet_sharpness: 0.25,
            noise_frequency: 1.2,
            taper: 0.0,
            base_color: [0.95, 0.94, 0.92],
        },
        RockVariant::Crystal => RockProfile {
            jaggedness: 0.0,
            terrace_steps: 0.0,
            facet_sharpness: 0.95,
            noise_frequency: 1.0,
            taper: 0.0,
            base_color: [0.80, 0.90, 1.05],
        },
    }
}

#[derive(Debug, Clone, Copy)]
struct Spire {
    x: f32,
    z: f32,
    rx: f32,
    rz: f32,
    height: f32,
}

fn rand_unit(seed: u64, tag: u64) -> f32 {
    hash_unit_f32(splitmix64_combine(seed, &[tag]))
}

fn variant_id(variant: RockVariant) -> u64 {
    match variant {
        RockVariant::Smooth => 0,
        RockVariant::Jagged => 1,
        RockVariant::Layered => 2,
        RockVariant::Crystal => 3,
    }
}

/// Lays out the spires of one cluster in tile-local XZ space.
fn spire_sites(variant: RockVariant, mask: u8, height: f32, seed: u64) -> Vec<Spire> {
    let main_r = match variant {
        RockVariant::Smooth | RockVariant::Layered => 0.48,
        RockVariant::Jagged | RockVariant::Crystal => 0.40,
    };
    let mut sites = vec![Spire {
        x: (rand_unit(seed, 1) - 0.5) * 0.12,
        z: (rand_unit(seed, 2) - 0.5) * 0.12,
        rx: main_r * (0.9 + 0.2 * rand_unit(seed, 3)),
        rz: main_r * (0.9 + 0.2 * rand_unit(seed, 4)),
        height,
    }];

    // Jagged / Crystal: 3..=5 spires in total; Layered: 2..=3 ledges; Smooth: 2 domes.
    let extra = match variant {
        RockVariant::Jagged | RockVariant::Crystal => 2 + (rand_unit(seed, 5) * 3.0) as u64,
        RockVariant::Layered => 1 + (rand_unit(seed, 5) * 2.0) as u64,
        RockVariant::Smooth => 1,
    };
    for i in 0..extra {
        let tag = 16 + i * 8;
        let angle = rand_unit(seed, tag) * TAU;
        let dist = 0.16 + 0.22 * rand_unit(seed, tag + 1);
        let r = main_r * (0.55 + 0.30 * rand_unit(seed, tag + 2));
        sites.push(Spire {
            x: angle.cos() * dist,
            z: angle.sin() * dist,
            rx: r * (0.75 + 0.5 * rand_unit(seed, tag + 3)),
            rz: r * (0.75 + 0.5 * rand_unit(seed, tag + 4)),
            height: height * (0.55 + 0.35 * rand_unit(seed, tag + 5)),
        });
    }

    // Ridge spine: a spire plus a low bridge lobe toward each mountain neighbour.
    for (n, (bit, dir)) in [
        (MASK_NORTH, Vec2::NEG_Y),
        (MASK_EAST, Vec2::X),
        (MASK_SOUTH, Vec2::Y),
        (MASK_WEST, Vec2::NEG_X),
    ]
    .into_iter()
    .enumerate()
    {
        if mask & bit == 0 {
            continue;
        }
        let tag = 64 + n as u64 * 8;
        let perp = Vec2::new(-dir.y, dir.x) * (rand_unit(seed, tag) - 0.5) * 0.16;
        let ridge = dir * 0.36 + perp;
        sites.push(Spire {
            x: ridge.x,
            z: ridge.y,
            rx: 0.34,
            rz: 0.34,
            height: height * (0.72 + 0.16 * rand_unit(seed, tag + 1)),
        });
        let bridge = dir * 0.5 + perp;
        sites.push(Spire {
            x: bridge.x,
            z: bridge.y,
            rx: 0.28,
            rz: 0.28,
            height: height * 0.5,
        });
    }

    // Keep footprints inside the tile on sides without a mountain neighbour.
    for s in &mut sites {
        let x_min = if mask & MASK_WEST != 0 {
            -0.5
        } else {
            -(0.5 - s.rx).max(0.0)
        };
        let x_max = if mask & MASK_EAST != 0 {
            0.5
        } else {
            (0.5 - s.rx).max(0.0)
        };
        let z_min = if mask & MASK_NORTH != 0 {
            -0.5
        } else {
            -(0.5 - s.rz).max(0.0)
        };
        let z_max = if mask & MASK_SOUTH != 0 {
            0.5
        } else {
            (0.5 - s.rz).max(0.0)
        };
        s.x = s.x.clamp(x_min, x_max);
        s.z = s.z.clamp(z_min, z_max);
    }
    sites
}

/// Recomputes smooth/flat blended normals after the lobe was deformed.
fn recompute_lobe_normals(lobe: &mut ProcMeshBuilder, facet_sharpness: f32) {
    let key = |p: [f32; 3]| {
        [
            (p[0] * 1000.0).round() as i32,
            (p[1] * 1000.0).round() as i32,
            (p[2] * 1000.0).round() as i32,
        ]
    };
    let mut accum: HashMap<[i32; 3], Vec3> = HashMap::new();
    let mut face_normals = Vec::with_capacity(lobe.indices.len() / 3);
    for tri in lobe.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| Vec3::from(lobe.positions[i as usize]));
        let n = (b - a).cross(c - a);
        face_normals.push(n);
        for &i in tri {
            *accum
                .entry(key(lobe.positions[i as usize]))
                .or_insert(Vec3::ZERO) += n;
        }
    }
    let sharp = facet_sharpness.clamp(0.0, 1.0);
    for (t, tri) in lobe.indices.as_chunks::<3>().0.iter().enumerate() {
        let face = face_normals[t].try_normalize();
        for &i in tri {
            let smooth = accum
                .get(&key(lobe.positions[i as usize]))
                .and_then(|n| n.try_normalize());
            let n = match (smooth, face) {
                (Some(s), Some(f)) => s.lerp(f, sharp).try_normalize().unwrap_or(f),
                (Some(s), None) => s,
                (None, Some(f)) => f,
                (None, None) => Vec3::Y,
            };
            lobe.normals[i as usize] = n.to_array();
        }
    }
}

/// Stretches a blob so it spans `-SINK..=height`, tapers it toward its tip
/// and refreshes its normals.
fn shape_lobe(lobe: &mut ProcMeshBuilder, spire: &Spire, profile: &RockProfile) {
    let (Some(lo), Some(hi)) = (lobe.min_y(), lobe.max_y()) else {
        return;
    };
    let range = (hi - lo).max(f32::EPSILON);
    let span = spire.height + MOUNTAIN_SINK_DEPTH;
    for p in &mut lobe.positions {
        let t = ((p[1] - lo) / range).clamp(0.0, 1.0);
        let f = 1.0 - profile.taper * t.powf(TAPER_EXPONENT);
        p[0] = spire.x + (p[0] - spire.x) * f;
        p[2] = spire.z + (p[2] - spire.z) * f;
        p[1] = -MOUNTAIN_SINK_DEPTH + t * span;
    }
    recompute_lobe_normals(lobe, profile.facet_sharpness);
}

fn push_blob_lobe(builder: &mut ProcMeshBuilder, spire: &Spire, profile: &RockProfile, seed: u64) {
    let params = IcosphereBlobParams {
        seed,
        subdiv: 2,
        jaggedness: profile.jaggedness,
        terrace_steps: profile.terrace_steps,
        vertical_squash: 1.0,
        facet_sharpness: profile.facet_sharpness,
        noise_frequency: profile.noise_frequency,
        ..IcosphereBlobParams::default()
    };
    let mut lobe = ProcMeshBuilder::new();
    lobe.push_icosphere_blob(
        Vec3::new(spire.x, 0.0, spire.z),
        Vec3::new(spire.rx, 1.0, spire.rz),
        &params,
    );
    shape_lobe(&mut lobe, spire, profile);
    builder.append(&lobe);
}

/// Pushes one flat-shaded triangle whose winding is flipped to face outward
/// from `inside`.
fn push_flat_tri(builder: &mut ProcMeshBuilder, tri: [Vec3; 3], inside: Vec3) {
    let [a, mut b, mut c] = tri;
    let Some(mut n) = (b - a).cross(c - a).try_normalize() else {
        return;
    };
    let centroid = (a + b + c) / 3.0;
    if n.dot(centroid - inside) < 0.0 {
        std::mem::swap(&mut b, &mut c);
        n = -n;
    }
    let base = builder.vertex_count() as u32;
    for p in [a, b, c] {
        builder.push_vertex(p.to_array(), n.to_array(), [0.0; 2], [0.0; 2], [1.0; 4]);
    }
    builder.push_triangle(base, base + 1, base + 2);
}

/// Pushes a faceted hexagonal prism spire with a pyramidal tip.
fn push_hex_spire(builder: &mut ProcMeshBuilder, spire: &Spire, seed: u64) {
    const SIDES: usize = 6;
    let lean = Vec2::new(rand_unit(seed, 900) - 0.5, rand_unit(seed, 901) - 0.5)
        * 0.3
        * (spire.rx + spire.rz)
        * 0.5;
    let phase = rand_unit(seed, 902) * TAU;
    let base_y = -MOUNTAIN_SINK_DEPTH;
    let shoulder_y = base_y + (spire.height + MOUNTAIN_SINK_DEPTH) * 0.78;
    let ring = |i: usize, y: f32, radius_scale: f32, offset: Vec2| {
        let a = phase + i as f32 * TAU / SIDES as f32;
        Vec3::new(
            spire.x + offset.x + a.cos() * spire.rx * radius_scale,
            y,
            spire.z + offset.y + a.sin() * spire.rz * radius_scale,
        )
    };
    let apex = Vec3::new(spire.x + lean.x, spire.height, spire.z + lean.y);
    let inside = Vec3::new(spire.x, (base_y + spire.height) * 0.5, spire.z);
    for i in 0..SIDES {
        let j = (i + 1) % SIDES;
        let (b0, b1) = (
            ring(i, base_y, 1.0, Vec2::ZERO),
            ring(j, base_y, 1.0, Vec2::ZERO),
        );
        let (s0, s1) = (
            ring(i, shoulder_y, 0.82, lean * 0.8),
            ring(j, shoulder_y, 0.82, lean * 0.8),
        );
        push_flat_tri(builder, [b0, b1, s1], inside);
        push_flat_tri(builder, [b0, s1, s0], inside);
        push_flat_tri(builder, [s0, s1, apex], inside);
    }
}

/// Assigns planar UVs, accent colours, basal AO and `uv1` to a finished cluster.
fn finalize_peak(builder: &mut ProcMeshBuilder, variant: RockVariant, height: f32, seed: u64) {
    let profile = rock_profile(variant);

    // Planar UVs per (unshared) triangle from the dominant face axis.
    for tri in builder.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| Vec3::from(builder.positions[i as usize]));
        let n = (b - a).cross(c - a).abs();
        for &i in tri {
            let p = Vec3::from(builder.positions[i as usize]);
            let uv = if n.y >= n.x && n.y >= n.z {
                [p.x, p.z]
            } else if n.x >= n.z {
                [p.z, p.y]
            } else {
                [p.x, p.y]
            };
            builder.uvs[i as usize] = [uv[0] * PEAK_UV_SCALE, uv[1] * PEAK_UV_SCALE];
        }
    }

    let snow_line = SNOW_LINE_FRACTION * height;
    for i in 0..builder.positions.len() {
        let p = Vec3::from(builder.positions[i]);
        let n = Vec3::from(builder.normals[i])
            .try_normalize()
            .unwrap_or(Vec3::Y);
        builder.normals[i] = n.to_array();

        let tone = 1.0 + 0.16 * (value_noise_3d(seed, p * 1.7) - 0.5);
        let mut rgb = Vec3::from(profile.base_color) * tone;
        if n.y > ACCENT_MIN_NORMAL_Y {
            let span = (1.0 - ACCENT_MIN_NORMAL_Y).max(f32::EPSILON);
            let up = ((n.y - ACCENT_MIN_NORMAL_Y) / span).clamp(0.0, 1.0);
            let up = up * up * (3.0 - 2.0 * up);
            let snow = ((p.y - snow_line) / (0.12 * height) + 0.5).clamp(0.0, 1.0);
            let scree = 1.0 - (p.y.max(0.0) / snow_line).clamp(0.0, 1.0);
            rgb = rgb.lerp(
                Vec3::from(MOSS_COLOR),
                up * (1.0 - snow) * (0.35 + 0.45 * scree),
            );
            rgb = rgb.lerp(Vec3::from(SNOW_COLOR), up * snow);
        }
        let ao_t = (p.y / GROUND_AO_HEIGHT).clamp(0.0, 1.0);
        let ao = GROUND_AO_MIN + (1.0 - GROUND_AO_MIN) * ao_t * ao_t * (3.0 - 2.0 * ao_t);
        rgb *= ao;
        builder.colors[i] = [rgb.x, rgb.y, rgb.z, 1.0];
        builder.uv1s[i] = [p.y.max(0.0), 0.0];
    }
}

/// Builds the raw geometry of one peak cluster in tile-local space.
///
/// `canonical_mask` selects ridge spines toward mountain neighbours, `height`
/// is the tallest spire's height above ground, and `variant_index` (masked
/// into `0..4`) selects one of the shape's cached variants. The cluster spans
/// `y = -MOUNTAIN_SINK_DEPTH ..= height` so its base is always buried.
///
/// # Examples
///
/// ```
/// use antares::domain::world::RockVariant;
/// use antares::game::systems::procedural_mountains::build_mountain_peak_builder;
///
/// let peak = build_mountain_peak_builder(RockVariant::Crystal, 0, 3.0, 1);
/// assert!(peak.min_y().unwrap() <= -0.55);
/// assert!((peak.max_y().unwrap() - 3.0).abs() < 1e-3);
/// ```
pub fn build_mountain_peak_builder(
    variant: RockVariant,
    canonical_mask: u8,
    height: f32,
    variant_index: u8,
) -> ProcMeshBuilder {
    let height = height.clamp(
        MOUNTAIN_MIN_HEIGHT,
        MOUNTAIN_MAX_HEIGHT * MOUNTAIN_INTERIOR_HEIGHT_FACTOR,
    );
    let mask = canonical_mask & MASK_ALL;
    let seed = splitmix64_combine(
        PEAK_MESH_SEED,
        &[
            variant_id(variant),
            u64::from(mask),
            u64::from(mountain_height_bucket(height)),
            u64::from(variant_index % MOUNTAIN_MAX_VARIANTS_PER_SHAPE),
        ],
    );
    let profile = rock_profile(variant);
    let mut builder = ProcMeshBuilder::new();
    for (i, spire) in spire_sites(variant, mask, height, seed).iter().enumerate() {
        let lobe_seed = splitmix64_combine(seed, &[1000 + i as u64]);
        if variant == RockVariant::Crystal {
            push_hex_spire(&mut builder, spire, lobe_seed);
        } else {
            push_blob_lobe(&mut builder, spire, &profile, lobe_seed);
        }
    }
    finalize_peak(&mut builder, variant, height, seed);
    builder
}

/// Builds the Bevy mesh (with tangents for the normal-mapped material) of one
/// peak cluster. See [`build_mountain_peak_builder`].
///
/// # Examples
///
/// ```
/// use antares::domain::world::RockVariant;
/// use antares::game::systems::procedural_mountains::build_mountain_peak_mesh;
/// use bevy::prelude::Mesh;
///
/// let mesh = build_mountain_peak_mesh(RockVariant::Smooth, 0b1111, 3.75, 0);
/// assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
/// ```
pub fn build_mountain_peak_mesh(
    variant: RockVariant,
    canonical_mask: u8,
    height: f32,
    variant_index: u8,
) -> Mesh {
    let mut mesh =
        build_mountain_peak_builder(variant, canonical_mask, height, variant_index).finish();
    if let Err(error) = mesh.generate_tangents() {
        tracing::warn!("failed to generate mountain peak tangents: {error}");
    }
    mesh
}

// ==================== Cache ====================

/// Cache key: `(RockVariant, canonical_neighbor_mask_u8, height_bucket_u8, variant_bucket_u8)`.
pub type MountainMeshKey = (RockVariant, u8, u8, u8);

/// Caches peak mesh handles per [`MountainMeshKey`].
///
/// The variant bucket is reduced modulo [`MOUNTAIN_MAX_VARIANTS_PER_SHAPE`],
/// so a shape bucket never holds more than four meshes.
///
/// # Examples
///
/// ```
/// use antares::domain::world::RockVariant;
/// use antares::game::systems::procedural_mountains::MountainMeshCache;
/// use bevy::prelude::*;
///
/// let mut meshes = Assets::<Mesh>::default();
/// let mut cache = MountainMeshCache::default();
/// let key = (RockVariant::Jagged, 0b0011, 4, 1);
/// let a = cache.get_or_build(&mut meshes, key);
/// let b = cache.get_or_build(&mut meshes, key);
/// assert_eq!(a, b);
/// assert_eq!(cache.len(), 1);
/// ```
#[derive(Clone, Default)]
pub struct MountainMeshCache {
    meshes: HashMap<MountainMeshKey, Handle<Mesh>>,
}

impl MountainMeshCache {
    /// Number of cached meshes.
    pub fn len(&self) -> usize {
        self.meshes.len()
    }

    /// Returns `true` when nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty()
    }

    /// Number of cached variants for one canonical shape bucket.
    pub fn variants_for_shape(
        &self,
        variant: RockVariant,
        canonical_mask: u8,
        height_bucket: u8,
    ) -> usize {
        self.meshes
            .keys()
            .filter(|k| k.0 == variant && k.1 == canonical_mask && k.2 == height_bucket)
            .count()
    }

    /// Returns the cached mesh for `key`, building it on first use.
    pub fn get_or_build(
        &mut self,
        meshes: &mut Assets<Mesh>,
        key: MountainMeshKey,
    ) -> Handle<Mesh> {
        let key = (
            key.0,
            key.1 & MASK_ALL,
            key.2,
            key.3 % MOUNTAIN_MAX_VARIANTS_PER_SHAPE,
        );
        self.meshes
            .entry(key)
            .or_insert_with(|| {
                meshes.add(build_mountain_peak_mesh(
                    key.0,
                    key.1,
                    mountain_bucket_height(key.2),
                    key.3,
                ))
            })
            .clone()
    }
}

// ==================== Placement & spawning ====================

/// Deterministic per-tile placement variation.
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use antares::game::systems::procedural_mountains::MountainPeakPlacement;
///
/// let a = MountainPeakPlacement::derive(1, Position::new(4, 5), 0b0101);
/// let b = MountainPeakPlacement::derive(1, Position::new(4, 5), 0b0101);
/// assert_eq!(a, b);
/// assert!(a.offset.x.abs() <= 0.15 && a.offset.y.abs() <= 0.15);
/// assert!((0.90..=1.15).contains(&a.scale_xz.x));
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MountainPeakPlacement {
    /// XZ jitter in tiles (`+-0.15`).
    pub offset: Vec2,
    /// Non-uniform XZ scale (`0.90..=1.15`).
    pub scale_xz: Vec2,
    /// Yaw permutation in quarter turns (`0..4`).
    pub quarter_turns: u8,
    /// Variant bucket (`0..4`).
    pub variant_bucket: u8,
    /// Canonical neighbour mask the mesh is built for.
    pub canonical_mask: u8,
}

impl MountainPeakPlacement {
    /// Derives the placement of the peak at `pos` on `map_id`.
    pub fn derive(map_id: MapId, pos: Position, neighbor_mask: u8) -> Self {
        let seed = splitmix64_combine(
            PEAK_PLACEMENT_SEED,
            &[u64::from(map_id), pos.x as u64, pos.y as u64],
        );
        let (canonical_mask, base_turns) = canonical_neighbor_mask(neighbor_mask);
        // Symmetric masks (e.g. none, all, opposite pairs) admit extra yaws.
        let symmetric: Vec<u8> = (0..4)
            .filter(|&k| rotate_neighbor_mask(canonical_mask, k) == canonical_mask)
            .collect();
        let extra =
            symmetric[(rand_unit(seed, 5) * symmetric.len() as f32) as usize % symmetric.len()];
        let jitter = |tag| (rand_unit(seed, tag) * 2.0 - 1.0) * MOUNTAIN_JITTER_TILES;
        let scale = |tag| {
            MOUNTAIN_SCALE_MIN + rand_unit(seed, tag) * (MOUNTAIN_SCALE_MAX - MOUNTAIN_SCALE_MIN)
        };
        Self {
            offset: Vec2::new(jitter(1), jitter(2)),
            scale_xz: Vec2::new(scale(3), scale(4)),
            quarter_turns: (base_turns + extra) % 4,
            variant_bucket: ((rand_unit(seed, 6) * f32::from(MOUNTAIN_MAX_VARIANTS_PER_SHAPE))
                as u8)
                % MOUNTAIN_MAX_VARIANTS_PER_SHAPE,
            canonical_mask,
        }
    }

    /// Yaw rotation of the placement.
    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_y(f32::from(self.quarter_turns) * FRAC_PI_2)
    }
}

/// Builds the matte mountain [`StandardMaterial`].
///
/// `base` is the cached `TERRAIN_MOUNTAIN` normal-mapped material (if any).
/// Roughness is `0.90` and reflectance `0.20` (crystal trim uses roughness
/// `0.35`); `tint` multiplies the base colour.
///
/// # Examples
///
/// ```
/// use antares::domain::world::RockVariant;
/// use antares::game::systems::procedural_mountains::build_mountain_material;
///
/// let m = build_mountain_material(None, RockVariant::Jagged, None);
/// assert_eq!(m.perceptual_roughness, 0.90);
/// let c = build_mountain_material(None, RockVariant::Crystal, None);
/// assert_eq!(c.perceptual_roughness, 0.35);
/// ```
pub fn build_mountain_material(
    base: Option<&StandardMaterial>,
    variant: RockVariant,
    tint: Option<(f32, f32, f32)>,
) -> StandardMaterial {
    let mut material = base.cloned().unwrap_or_default();
    material.perceptual_roughness = if variant == RockVariant::Crystal {
        CRYSTAL_ROUGHNESS
    } else {
        MOUNTAIN_ROUGHNESS
    };
    material.reflectance = MOUNTAIN_REFLECTANCE;
    if let Some((r, g, b)) = tint {
        let c = material.base_color.to_linear();
        material.base_color = Color::linear_rgba(c.red * r, c.green * g, c.blue * b, c.alpha);
    }
    material
}

/// Spawns the cached procedural peak cluster for one mountain tile.
///
/// The entity is anchored on `ground_y` (the heightfield sample at the tile
/// centre) and carries [`MapEntity`], [`TileCoord`] and [`MountainPeakMarker`].
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use antares::domain::world::RockVariant;
/// use antares::game::systems::procedural_mountains::{
///     spawn_mountain_peak, MountainMeshCache, MountainTileShape,
/// };
/// use bevy::ecs::system::RunSystemOnce;
/// use bevy::prelude::*;
///
/// let mut world = World::new();
/// world
///     .run_system_once(|mut commands: Commands| {
///         let mut meshes = Assets::<Mesh>::default();
///         let mut cache = MountainMeshCache::default();
///         let shape = MountainTileShape {
///             neighbor_mask: 0,
///             base_height: 3.0,
///             rock_variant: RockVariant::Jagged,
///         };
///         spawn_mountain_peak(
///             &mut commands,
///             &mut meshes,
///             &mut cache,
///             Handle::default(),
///             1,
///             Position::new(2, 2),
///             &shape,
///             0.2,
///         );
///     })
///     .unwrap();
/// ```
#[allow(clippy::too_many_arguments)]
pub fn spawn_mountain_peak(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    cache: &mut MountainMeshCache,
    material: Handle<StandardMaterial>,
    map_id: MapId,
    pos: Position,
    shape: &MountainTileShape,
    ground_y: f32,
) -> Entity {
    let placement = MountainPeakPlacement::derive(map_id, pos, shape.neighbor_mask);
    let handle = cache.get_or_build(
        meshes,
        (
            shape.rock_variant,
            placement.canonical_mask,
            shape.height_bucket(),
            placement.variant_bucket,
        ),
    );
    let wx = pos.x as f32 + 0.5 + placement.offset.x;
    let wz = pos.y as f32 + 0.5 + placement.offset.y;
    commands
        .spawn((
            Mesh3d(handle),
            MeshMaterial3d(material),
            Transform {
                translation: Vec3::new(wx, ground_y, wz),
                rotation: placement.rotation(),
                scale: Vec3::new(placement.scale_xz.x, 1.0, placement.scale_xz.y),
            },
            GlobalTransform::default(),
            Visibility::default(),
            MapEntity(map_id),
            TileCoord(pos),
            MountainPeakMarker {
                map_id,
                origin: pos,
            },
        ))
        .id()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_VARIANTS: [RockVariant; 4] = [
        RockVariant::Smooth,
        RockVariant::Jagged,
        RockVariant::Layered,
        RockVariant::Crystal,
    ];

    #[test]
    fn test_build_mountain_peak_all_rock_variants_grounded_and_faceted() {
        for variant in ALL_VARIANTS {
            // (mask, height): border tile vs interior tile (1.25x higher).
            let border = build_mountain_peak_builder(variant, 0b0101, 3.0, 0);
            let interior = build_mountain_peak_builder(variant, MASK_ALL, 3.0 * 1.25, 0);
            for (label, peak) in [("border", &border), ("interior", &interior)] {
                assert!(
                    peak.min_y().unwrap() <= -0.55,
                    "{variant:?} {label} must sink below ground"
                );
                for n in &peak.normals {
                    let len = Vec3::from(*n).length();
                    assert!(
                        len.is_finite() && (len - 1.0).abs() < 1e-3,
                        "{variant:?} {label} normal not unit: {n:?}"
                    );
                }
                // Faceted: many distinct (0.1-quantised) facet orientations.
                let distinct: std::collections::HashSet<[i32; 3]> = peak
                    .normals
                    .iter()
                    .map(|n| n.map(|c| (c * 10.0).round() as i32))
                    .collect();
                assert!(distinct.len() >= 12, "{variant:?} {label} must be faceted");
                assert!(peak.positions.iter().flatten().all(|v| v.is_finite()));
            }
            assert!(
                interior.max_y().unwrap() > border.max_y().unwrap() + 0.5,
                "{variant:?} interior must be taller than border"
            );
        }
    }

    #[test]
    fn test_mountain_mesh_cache_reuses_handles_and_caps_variants() {
        let mut meshes = Assets::<Mesh>::default();
        let mut cache = MountainMeshCache::default();
        let key = (RockVariant::Jagged, 0b0011, 5, 2);
        assert_eq!(
            cache.get_or_build(&mut meshes, key),
            cache.get_or_build(&mut meshes, key)
        );
        for variant_bucket in 0..32u8 {
            cache.get_or_build(
                &mut meshes,
                (RockVariant::Jagged, 0b0011, 5, variant_bucket),
            );
        }
        assert_eq!(
            cache.variants_for_shape(RockVariant::Jagged, 0b0011, 5),
            usize::from(MOUNTAIN_MAX_VARIANTS_PER_SHAPE)
        );
    }

    #[test]
    fn test_canonical_neighbor_mask_rotation_reproduces_real_mask() {
        for mask in 0..=MASK_ALL {
            let (canonical, turns) = canonical_neighbor_mask(mask);
            assert_eq!(rotate_neighbor_mask(canonical, turns), mask, "mask {mask}");
            for k in 0..4 {
                assert_eq!(
                    canonical_neighbor_mask(rotate_neighbor_mask(mask, k)).0,
                    canonical
                );
            }
            let placement = MountainPeakPlacement::derive(1, Position::new(7, 9), mask);
            assert_eq!(
                rotate_neighbor_mask(placement.canonical_mask, placement.quarter_turns),
                mask
            );
        }
    }

    #[test]
    fn test_mountain_tile_shape_from_map_detects_neighbors_and_interior() {
        use crate::domain::world::terrain::{TERRAIN_MOUNTAIN, builtin_terrain_db};
        let db = builtin_terrain_db();
        let mut map = Map::new(1, "m".into(), "m".into(), 5, 5);
        for (x, y) in [(2, 2), (2, 1), (3, 2), (2, 3), (1, 2)] {
            map.get_tile_mut(Position::new(x, y)).unwrap().terrain = TERRAIN_MOUNTAIN;
        }
        map.get_tile_mut(Position::new(2, 2)).unwrap().visual.height = Some(20.0);
        let center = MountainTileShape::from_map(&map, Position::new(2, 2), &db).unwrap();
        assert!(center.is_interior());
        assert_eq!(center.base_height, MOUNTAIN_MAX_HEIGHT);
        assert_eq!(center.peak_height(), MOUNTAIN_MAX_HEIGHT * 1.25);
        let arm = MountainTileShape::from_map(&map, Position::new(2, 1), &db).unwrap();
        assert_eq!(arm.neighbor_mask, MASK_SOUTH);
        assert_eq!(arm.peak_height(), MOUNTAIN_DEFAULT_HEIGHT);
    }
}
