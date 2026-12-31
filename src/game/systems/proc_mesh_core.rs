// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Core procedural geometry builder shared by procedural mountains, trees,
//! walls and props.
//!
//! [`ProcMeshBuilder`] accumulates vertex attributes (position, normal, `UV_0`,
//! `UV_1`, linear RGBA vertex color) and `u32` triangle indices on the CPU and
//! converts them into a Bevy [`Mesh`] with [`ProcMeshBuilder::finish`].
//!
//! All primitives emit counter-clockwise (outward facing) triangles with finite,
//! unit-length normals. Everything is deterministic: noise and variation are
//! driven only by `u64` seeds mixed with [`splitmix64_seed`], so meshes are
//! identical across reloads.
//!
//! # Conventions
//!
//! * `uv1.x` is always a "height above ground" value (`y - ground_y`, clamped
//!   to `>= 0.0`) used by world-space weathering shaders.
//! * Ambient occlusion ("AO") is baked into the RGB channels of the vertex
//!   color; alpha is preserved from the requested base color.
//!
//! # Examples
//!
//! ```
//! use antares::game::systems::proc_mesh_core::{BeveledBoxParams, ProcMeshBuilder};
//! use bevy::prelude::Vec3;
//!
//! let mut builder = ProcMeshBuilder::new();
//! builder.push_box_beveled(&BeveledBoxParams {
//!     center: Vec3::new(0.0, 0.5, 0.0),
//!     size: Vec3::ONE,
//!     ..BeveledBoxParams::default()
//! });
//! assert!(builder.vertex_count() > 24);
//! let mesh = builder.finish();
//! assert!(mesh.indices().is_some());
//! ```

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::{Mesh, Quat, Vec2, Vec3};
use std::collections::HashMap;
use std::f32::consts::TAU;
use thiserror::Error;

/// Smallest accepted primitive dimension in meters (guards degenerate input).
const MIN_DIMENSION: f32 = 1.0e-4;

/// Maximum bevel size as a fraction of the smallest box dimension.
pub const BEVEL_MAX_FRACTION: f32 = 0.18;

/// Number of sprig atlas cell columns (`3x2` atlas).
pub const SPRIG_ATLAS_COLUMNS: u32 = 3;

/// Number of sprig atlas cell rows (`3x2` atlas).
pub const SPRIG_ATLAS_ROWS: u32 = 2;

/// Inset, in atlas texels, applied to every sprig atlas cell edge.
pub const SPRIG_ATLAS_INSET_TEXELS: f32 = 2.0;

/// Shallow twig card pitch away from the cluster axis (`25` degrees).
const SPRIG_SHALLOW_PITCH_DEG: f32 = 25.0;

/// Steep twig card pitch away from the cluster axis (`65` degrees).
const SPRIG_STEEP_PITCH_DEG: f32 = 65.0;

/// Rows of quads along the length of a leaf card at [`ProcMeshLod::Lod0`].
const SPRIG_CARD_ROWS_LOD0: usize = 4;

/// Rows of quads along the length of a leaf card at lower detail levels.
const SPRIG_CARD_ROWS_LOD1: usize = 2;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Errors returned by fallible [`ProcMeshBuilder`] primitives.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::{
///     ProcMeshBuilder, ProcMeshError, TubeParams, TubeStation,
/// };
/// use bevy::prelude::Vec3;
///
/// let mut builder = ProcMeshBuilder::new();
/// let err = builder
///     .push_parallel_transport_tube(&[Vec3::ZERO], &[TubeStation::default()], &TubeParams::default())
///     .unwrap_err();
/// assert_eq!(err, ProcMeshError::TooFewSpinePoints(1));
/// ```
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ProcMeshError {
    /// A tube spine needs at least two points.
    #[error("tube spine needs at least 2 points, got {0}")]
    TooFewSpinePoints(usize),

    /// The number of per-station records must equal the number of spine points.
    #[error("tube has {spine} spine points but {stations} stations")]
    StationCountMismatch {
        /// Number of spine points supplied.
        spine: usize,
        /// Number of stations supplied.
        stations: usize,
    },

    /// A tube needs at least three radial segments.
    #[error("tube needs at least 3 radial segments, got {0}")]
    InvalidRadialSegments(u32),

    /// Two consecutive spine points coincide (or are non-finite).
    #[error("tube spine has a zero-length or non-finite segment at index {0}")]
    DegenerateSpine(usize),
}

// ---------------------------------------------------------------------------
// Hashing and noise
// ---------------------------------------------------------------------------

/// Deterministic `splitmix64` mixer of a single `u64`.
///
/// Used to derive reproducible terrain, mountain, tree and wall variants.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::splitmix64_seed;
///
/// assert_eq!(splitmix64_seed(42), splitmix64_seed(42));
/// assert_ne!(splitmix64_seed(42), splitmix64_seed(43));
/// ```
pub fn splitmix64_seed(a: u64) -> u64 {
    let mut z = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Mixes `seed` with an ordered list of `values` into a single `u64`.
///
/// The result depends on the order of `values`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::splitmix64_combine;
///
/// let a = splitmix64_combine(7, &[1, 2, 3]);
/// assert_eq!(a, splitmix64_combine(7, &[1, 2, 3]));
/// assert_ne!(a, splitmix64_combine(7, &[3, 2, 1]));
/// ```
pub fn splitmix64_combine(seed: u64, values: &[u64]) -> u64 {
    values.iter().fold(splitmix64_seed(seed), |acc, &v| {
        splitmix64_seed(acc ^ splitmix64_seed(v))
    })
}

/// Hashes `seed` into a unit float in `[0.0, 1.0)`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::hash_unit_f32;
///
/// for seed in 0..64 {
///     let v = hash_unit_f32(seed);
///     assert!((0.0..1.0).contains(&v));
/// }
/// ```
pub fn hash_unit_f32(seed: u64) -> f32 {
    (splitmix64_seed(seed) >> 40) as f32 / (1u64 << 24) as f32
}

fn lattice_value(seed: u64, x: i32, y: i32, z: i32) -> f32 {
    hash_unit_f32(splitmix64_combine(
        seed,
        &[x as i64 as u64, y as i64 as u64, z as i64 as u64],
    ))
}

/// Smooth trilinear value noise in `[0.0, 1.0]`, deterministic by `seed`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::value_noise_3d;
/// use bevy::prelude::Vec3;
///
/// let p = Vec3::new(1.3, -2.7, 4.1);
/// let v = value_noise_3d(9, p);
/// assert!((0.0..=1.0).contains(&v));
/// assert_eq!(v, value_noise_3d(9, p));
/// ```
pub fn value_noise_3d(seed: u64, p: Vec3) -> f32 {
    let base = p.floor();
    let f = p - base;
    let fade = f * f * f * (f * (f * 6.0 - Vec3::splat(15.0)) + Vec3::splat(10.0));
    let (x0, y0, z0) = (base.x as i32, base.y as i32, base.z as i32);
    let corner = |dx: i32, dy: i32, dz: i32| lattice_value(seed, x0 + dx, y0 + dy, z0 + dz);
    let x00 = corner(0, 0, 0) + (corner(1, 0, 0) - corner(0, 0, 0)) * fade.x;
    let x10 = corner(0, 1, 0) + (corner(1, 1, 0) - corner(0, 1, 0)) * fade.x;
    let x01 = corner(0, 0, 1) + (corner(1, 0, 1) - corner(0, 0, 1)) * fade.x;
    let x11 = corner(0, 1, 1) + (corner(1, 1, 1) - corner(0, 1, 1)) * fade.x;
    let y0v = x00 + (x10 - x00) * fade.y;
    let y1v = x01 + (x11 - x01) * fade.y;
    (y0v + (y1v - y0v) * fade.z).clamp(0.0, 1.0)
}

/// Ridged multi-octave value noise in `[0.0, 1.0]`, deterministic by `seed`.
///
/// Each octave contributes `1 - |2v - 1|`, producing sharp crease lines
/// suitable for rock ridges. `octaves` is clamped to `1..=8`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::ridged_noise_3d;
/// use bevy::prelude::Vec3;
///
/// let v = ridged_noise_3d(3, Vec3::new(0.4, 1.9, -0.2), 3);
/// assert!((0.0..=1.0).contains(&v));
/// ```
pub fn ridged_noise_3d(seed: u64, p: Vec3, octaves: u32) -> f32 {
    let octaves = octaves.clamp(1, 8);
    let (mut sum, mut norm, mut amp, mut freq) = (0.0_f32, 0.0_f32, 1.0_f32, 1.0_f32);
    for octave in 0..octaves {
        let s = splitmix64_combine(seed, &[u64::from(octave)]);
        let v = value_noise_3d(s, p * freq + Vec3::splat(17.0 * octave as f32));
        sum += amp * (1.0 - (2.0 * v - 1.0).abs());
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    (sum / norm).clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn perpendicular(t: Vec3) -> Vec3 {
    let helper = if t.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    t.cross(helper).normalize()
}

fn dominant_axis(n: Vec3) -> usize {
    let a = n.abs();
    if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    }
}

/// Planar UV that drops `axis` and scales world meters by `scale`.
fn planar_uv(world: Vec3, axis: usize, scale: f32) -> [f32; 2] {
    match axis {
        0 => [world.z * scale, world.y * scale],
        1 => [world.x * scale, world.z * scale],
        _ => [world.x * scale, world.y * scale],
    }
}

fn apply_ao(color: [f32; 4], ao: f32) -> [f32; 4] {
    [color[0] * ao, color[1] * ao, color[2] * ao, color[3]]
}

fn lerp_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn smoothstep01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Per-primitive surface attributes shared by flat-shaded helpers.
struct SurfaceStyle {
    color: [f32; 4],
    uv_scale: f32,
    ground_y: f32,
    uv1_y: f32,
}

// ---------------------------------------------------------------------------
// LOD
// ---------------------------------------------------------------------------

/// Level of detail for procedural primitives.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::ProcMeshLod;
///
/// assert_ne!(ProcMeshLod::Lod0, ProcMeshLod::Lod2);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcMeshLod {
    /// Full detail.
    Lod0,
    /// Reduced detail.
    Lod1,
    /// Lowest detail (foliage-preserving).
    Lod2,
}

// ---------------------------------------------------------------------------
// Parameter structs
// ---------------------------------------------------------------------------

/// Per-station tube description.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::TubeStation;
///
/// let s = TubeStation { radius: 0.2, uv1: [0.5, 0.0], ao: 0.9 };
/// assert_eq!(s.radius, 0.2);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TubeStation {
    /// Tube radius at this station in meters.
    pub radius: f32,
    /// `UV_1` value written to every ring vertex of this station.
    pub uv1: [f32; 2],
    /// Baked ambient occlusion multiplier (`0.0..=1.0`) for the ring color.
    pub ao: f32,
}

impl Default for TubeStation {
    fn default() -> Self {
        Self {
            radius: 0.1,
            uv1: [0.0, 0.0],
            ao: 1.0,
        }
    }
}

/// Shared tube parameters for [`ProcMeshBuilder::push_parallel_transport_tube`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::TubeParams;
///
/// let params = TubeParams { radial_segments: 6, ..TubeParams::default() };
/// assert_eq!(params.radial_segments, 6);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TubeParams {
    /// Number of segments around the circumference (`>= 3`).
    pub radial_segments: u32,
    /// Base linear RGBA color (AO is multiplied into RGB).
    pub color: [f32; 4],
    /// `V` texture coordinate units per meter of arc length.
    pub v_per_meter: f32,
    /// When `true`, closes the final station with a flat tip cap.
    pub close_tip: bool,
}

impl Default for TubeParams {
    fn default() -> Self {
        Self {
            radial_segments: 8,
            color: [1.0, 1.0, 1.0, 1.0],
            v_per_meter: 1.0,
            close_tip: true,
        }
    }
}

/// Parameters for [`ProcMeshBuilder::push_icosphere_blob`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::IcosphereBlobParams;
///
/// let params = IcosphereBlobParams { seed: 5, subdiv: 2, ..IcosphereBlobParams::default() };
/// assert_eq!(params.subdiv, 2);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IcosphereBlobParams {
    /// Noise seed (see [`splitmix64_seed`]).
    pub seed: u64,
    /// Icosphere subdivision level, clamped to `1..=3`.
    pub subdiv: u32,
    /// Radial ridged-noise displacement amplitude (`0.0` = perfect ellipsoid).
    pub jaggedness: f32,
    /// Number of vertical terrace steps (`0.0` disables terracing).
    pub terrace_steps: f32,
    /// Multiplier applied to the vertical radius.
    pub vertical_squash: f32,
    /// `0.0` smooth normals up to `1.0` flat face normals.
    pub facet_sharpness: f32,
    /// Noise frequency over the unit sphere.
    pub noise_frequency: f32,
    /// Base linear RGBA color.
    pub base_color: [f32; 4],
    /// Color blended onto upward-facing vertices.
    pub top_accent_color: [f32; 4],
    /// Minimum normal `y` for the accent to start blending (e.g. `0.58`).
    pub top_accent_min_normal_y: f32,
    /// Minimum normalized blob height (`0..=1`) for the accent (e.g. `0.65` snow line).
    pub top_accent_min_height: f32,
    /// Ground height in builder space; `uv1.x = (y - ground_y).max(0.0)`.
    pub ground_y: f32,
    /// Height above ground over which basal AO (`0.55..=1.0`) ramps (`0.0` disables).
    pub ground_ao_height: f32,
    /// `UV_0` scale in repeats per meter (planar projection).
    pub uv_scale: f32,
}

impl Default for IcosphereBlobParams {
    fn default() -> Self {
        let color = [0.55, 0.55, 0.55, 1.0];
        Self {
            seed: 0,
            subdiv: 2,
            jaggedness: 0.25,
            terrace_steps: 0.0,
            vertical_squash: 1.0,
            facet_sharpness: 0.5,
            noise_frequency: 1.6,
            base_color: color,
            top_accent_color: color,
            top_accent_min_normal_y: 0.58,
            top_accent_min_height: 0.0,
            ground_y: 0.0,
            ground_ao_height: 0.0,
            uv_scale: 0.5,
        }
    }
}

/// Parameters for [`ProcMeshBuilder::push_pitched_cluster_cards`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::{ClusterCardParams, ProcMeshLod};
///
/// let params = ClusterCardParams { lod: ProcMeshLod::Lod1, ..ClusterCardParams::default() };
/// assert_eq!(params.lod, ProcMeshLod::Lod1);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClusterCardParams {
    /// Level of detail (`Lod0`: 4 cards, otherwise 2).
    pub lod: ProcMeshLod,
    /// Card width in meters.
    pub card_width: f32,
    /// Card length in meters.
    pub card_length: f32,
    /// Outward droop of the card tip as a fraction of its length.
    pub curve: f32,
    /// Rotation (radians) of the whole card set around the cluster axis.
    pub yaw: f32,
    /// Atlas cell `(column, row)` inside the `3x2` sprig atlas.
    pub atlas_cell: (u32, u32),
    /// Atlas size in texels (default `512x256`).
    pub atlas_size_px: [f32; 2],
    /// Base linear RGBA color.
    pub color: [f32; 4],
    /// AO multiplier at the card root.
    pub ao_root: f32,
    /// AO multiplier at the card tip.
    pub ao_tip: f32,
}

impl Default for ClusterCardParams {
    fn default() -> Self {
        Self {
            lod: ProcMeshLod::Lod0,
            card_width: 0.4,
            card_length: 0.6,
            curve: 0.15,
            yaw: 0.0,
            atlas_cell: (0, 0),
            atlas_size_px: [512.0, 256.0],
            color: [1.0, 1.0, 1.0, 1.0],
            ao_root: 0.6,
            ao_tip: 1.0,
        }
    }
}

/// Parameters for [`ProcMeshBuilder::push_box_beveled`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::BeveledBoxParams;
/// use bevy::prelude::Vec3;
///
/// let params = BeveledBoxParams { size: Vec3::new(2.0, 1.0, 1.0), ..BeveledBoxParams::default() };
/// assert_eq!(params.size.x, 2.0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeveledBoxParams {
    /// Box center in builder space.
    pub center: Vec3,
    /// Full box dimensions in meters.
    pub size: Vec3,
    /// Bevel size in meters, clamped to `<= BEVEL_MAX_FRACTION * min_dim`.
    pub bevel_m: f32,
    /// Base linear RGBA color.
    pub color: [f32; 4],
    /// AO multiplier at the bottom of the box.
    pub ao_bottom: f32,
    /// AO multiplier at the top of the box.
    pub ao_top: f32,
    /// `UV_0` repeats per world meter.
    pub uv_scale: f32,
    /// Ground contact height; `uv1.x = (y - ground_y).max(0.0)` (normally `0.0`).
    pub ground_y: f32,
    /// Per-instance variation hash written to `uv1.y`.
    pub variation_hash: f32,
}

impl Default for BeveledBoxParams {
    fn default() -> Self {
        Self {
            center: Vec3::ZERO,
            size: Vec3::ONE,
            bevel_m: 0.02,
            color: [1.0, 1.0, 1.0, 1.0],
            ao_bottom: 0.7,
            ao_top: 1.0,
            uv_scale: 1.0,
            ground_y: 0.0,
            variation_hash: 0.0,
        }
    }
}

/// Roof shape for [`PrismRoofParams`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::PrismRoofKind;
///
/// assert_ne!(PrismRoofKind::Gabled, PrismRoofKind::Hipped);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrismRoofKind {
    /// Two slopes with vertical triangular gable ends.
    Gabled,
    /// Four slopes; the ridge is shortened by the hip run.
    Hipped,
}

/// Parameters for [`ProcMeshBuilder::push_prism_roof`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::{PrismRoofKind, PrismRoofParams};
///
/// let params = PrismRoofParams { kind: PrismRoofKind::Hipped, ..PrismRoofParams::default() };
/// assert_eq!(params.kind, PrismRoofKind::Hipped);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrismRoofParams {
    /// Gabled or hipped.
    pub kind: PrismRoofKind,
    /// Center of the eave rectangle; `center.y` is the eave height.
    pub center: Vec3,
    /// Wall footprint size `(x, z)` in meters (without overhang).
    pub size: Vec2,
    /// Eave overhang past the wall footprint in meters.
    pub overhang: f32,
    /// Ridge height above the eave in meters.
    pub rise: f32,
    /// `true` runs the ridge along world X, otherwise along world Z.
    pub ridge_along_x: bool,
    /// Ridge beam side length in meters (`0.0` disables the beam).
    pub ridge_beam_size: f32,
    /// Roof slope base color.
    pub color: [f32; 4],
    /// Ridge beam color.
    pub ridge_color: [f32; 4],
    /// AO multiplier at the eave.
    pub ao_eave: f32,
    /// AO multiplier at the ridge.
    pub ao_ridge: f32,
    /// AO multiplier on the eave soffit underside.
    pub ao_soffit: f32,
    /// `UV_0` repeats per world meter.
    pub uv_scale: f32,
    /// Ground height; `uv1.x = (y - ground_y).max(0.0)`.
    pub ground_y: f32,
}

impl Default for PrismRoofParams {
    fn default() -> Self {
        Self {
            kind: PrismRoofKind::Gabled,
            center: Vec3::ZERO,
            size: Vec2::ONE,
            overhang: 0.15,
            rise: 0.6,
            ridge_along_x: true,
            ridge_beam_size: 0.08,
            color: [0.55, 0.25, 0.2, 1.0],
            ridge_color: [0.35, 0.2, 0.15, 1.0],
            ao_eave: 0.75,
            ao_ridge: 1.0,
            ao_soffit: 0.5,
            uv_scale: 1.0,
            ground_y: 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

/// CPU-side mesh accumulator for procedural geometry.
///
/// All attribute vectors always have identical length.
///
/// # Examples
///
/// ```
/// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
///
/// let mut builder = ProcMeshBuilder::new();
/// let a = builder.push_vertex([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0], [0.0, 0.0], [1.0; 4]);
/// let b = builder.push_vertex([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0], [0.0, 0.0], [1.0; 4]);
/// let c = builder.push_vertex([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0; 4]);
/// builder.push_triangle(a, b, c);
/// assert_eq!(builder.triangle_count(), 1);
/// ```
#[derive(Debug, Clone, Default)]
pub struct ProcMeshBuilder {
    /// Vertex positions.
    pub positions: Vec<[f32; 3]>,
    /// Vertex normals.
    pub normals: Vec<[f32; 3]>,
    /// Primary UVs (`ATTRIBUTE_UV_0`).
    pub uvs: Vec<[f32; 2]>,
    /// Secondary UVs (`ATTRIBUTE_UV_1`).
    pub uv1s: Vec<[f32; 2]>,
    /// Linear RGBA vertex colors (`ATTRIBUTE_COLOR`).
    pub colors: Vec<[f32; 4]>,
    /// Triangle list indices.
    pub indices: Vec<u32>,
}

impl ProcMeshBuilder {
    /// Creates an empty builder.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// assert_eq!(ProcMeshBuilder::new().vertex_count(), 0);
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of accumulated vertices.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// assert_eq!(ProcMeshBuilder::default().vertex_count(), 0);
    /// ```
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Number of accumulated triangles.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// assert_eq!(ProcMeshBuilder::new().triangle_count(), 0);
    /// ```
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Read-only access to the accumulated positions.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// assert!(ProcMeshBuilder::new().positions().is_empty());
    /// ```
    pub fn positions(&self) -> &[[f32; 3]] {
        &self.positions
    }

    /// Lowest vertex `y`, or `None` when empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// assert_eq!(ProcMeshBuilder::new().min_y(), None);
    /// ```
    pub fn min_y(&self) -> Option<f32> {
        self.positions.iter().map(|p| p[1]).reduce(f32::min)
    }

    /// Highest vertex `y`, or `None` when empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// assert_eq!(ProcMeshBuilder::new().max_y(), None);
    /// ```
    pub fn max_y(&self) -> Option<f32> {
        self.positions.iter().map(|p| p[1]).reduce(f32::max)
    }

    /// Appends one vertex and returns its index.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// let mut b = ProcMeshBuilder::new();
    /// let i = b.push_vertex([0.0; 3], [0.0, 1.0, 0.0], [0.0; 2], [0.0; 2], [1.0; 4]);
    /// assert_eq!(i, 0);
    /// ```
    pub fn push_vertex(
        &mut self,
        position: [f32; 3],
        normal: [f32; 3],
        uv: [f32; 2],
        uv1: [f32; 2],
        color: [f32; 4],
    ) -> u32 {
        let index = self.positions.len() as u32;
        self.positions.push(position);
        self.normals.push(normal);
        self.uvs.push(uv);
        self.uv1s.push(uv1);
        self.colors.push(color);
        index
    }

    /// Appends one triangle (counter-clockwise when viewed from outside).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::ProcMeshBuilder;
    ///
    /// let mut b = ProcMeshBuilder::new();
    /// b.push_triangle(0, 1, 2);
    /// assert_eq!(b.triangle_count(), 1);
    /// ```
    pub fn push_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    /// Appends all geometry of `other`, re-basing its indices.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{BeveledBoxParams, ProcMeshBuilder};
    ///
    /// let mut a = ProcMeshBuilder::new();
    /// a.push_box_beveled(&BeveledBoxParams::default());
    /// let mut b = ProcMeshBuilder::new();
    /// b.push_box_beveled(&BeveledBoxParams::default());
    /// let count = a.vertex_count();
    /// a.append(&b);
    /// assert_eq!(a.vertex_count(), count * 2);
    /// ```
    pub fn append(&mut self, other: &ProcMeshBuilder) {
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&other.positions);
        self.normals.extend_from_slice(&other.normals);
        self.uvs.extend_from_slice(&other.uvs);
        self.uv1s.extend_from_slice(&other.uv1s);
        self.colors.extend_from_slice(&other.colors);
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    /// Translates every vertex by `offset`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{BeveledBoxParams, ProcMeshBuilder};
    /// use bevy::prelude::Vec3;
    ///
    /// let mut b = ProcMeshBuilder::new();
    /// b.push_box_beveled(&BeveledBoxParams::default());
    /// b.translate(Vec3::new(0.0, 2.0, 0.0));
    /// assert!((b.min_y().unwrap() - 1.5).abs() < 1e-5);
    /// ```
    pub fn translate(&mut self, offset: Vec3) {
        for p in &mut self.positions {
            *p = (Vec3::from(*p) + offset).to_array();
        }
    }

    /// Scales every vertex by `scale` (normals use the inverse transpose).
    ///
    /// A negative scale determinant flips triangle winding so faces stay outward.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{BeveledBoxParams, ProcMeshBuilder};
    /// use bevy::prelude::Vec3;
    ///
    /// let mut b = ProcMeshBuilder::new();
    /// b.push_box_beveled(&BeveledBoxParams::default());
    /// b.scale(Vec3::new(1.0, 2.0, 1.0));
    /// assert!((b.max_y().unwrap() - 1.0).abs() < 1e-5);
    /// ```
    pub fn scale(&mut self, scale: Vec3) {
        for p in &mut self.positions {
            *p = (Vec3::from(*p) * scale).to_array();
        }
        let inv = Vec3::new(
            1.0 / scale.x.abs().max(f32::EPSILON) * scale.x.signum(),
            1.0 / scale.y.abs().max(f32::EPSILON) * scale.y.signum(),
            1.0 / scale.z.abs().max(f32::EPSILON) * scale.z.signum(),
        );
        for n in &mut self.normals {
            let v = (Vec3::from(*n) * inv).normalize_or(Vec3::Y);
            *n = v.to_array();
        }
        if scale.x * scale.y * scale.z < 0.0 {
            for tri in self.indices.as_chunks_mut::<3>().0 {
                tri.swap(1, 2);
            }
        }
    }

    /// Converts the accumulated geometry into a `TriangleList` [`Mesh`] with
    /// `POSITION`, `NORMAL`, `UV_0`, `UV_1`, `COLOR` attributes and `u32` indices.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{BeveledBoxParams, ProcMeshBuilder};
    /// use bevy::prelude::Mesh;
    ///
    /// let mut b = ProcMeshBuilder::new();
    /// b.push_box_beveled(&BeveledBoxParams::default());
    /// let mesh = b.finish();
    /// assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some());
    /// assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_some());
    /// ```
    pub fn finish(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, self.uv1s);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }

    /// Pushes a vertex with planar UVs and baked AO from a [`SurfaceStyle`].
    fn push_styled(
        &mut self,
        style: &SurfaceStyle,
        world: Vec3,
        normal: Vec3,
        proj_axis: usize,
        ao: f32,
    ) -> u32 {
        self.push_vertex(
            world.to_array(),
            normal.to_array(),
            planar_uv(world, proj_axis, style.uv_scale),
            [(world.y - style.ground_y).max(0.0), style.uv1_y],
            apply_ao(style.color, ao),
        )
    }

    /// Pushes triangle `(a, b, c)`, swapping `b`/`c` so it faces along `hint`.
    /// Zero-area triangles are skipped.
    fn push_oriented_triangle(&mut self, a: u32, b: u32, c: u32, hint: Vec3) {
        let pa = Vec3::from(self.positions[a as usize]);
        let pb = Vec3::from(self.positions[b as usize]);
        let pc = Vec3::from(self.positions[c as usize]);
        let cross = (pb - pa).cross(pc - pa);
        if cross.length_squared() < 1.0e-12 {
            return;
        }
        if cross.dot(hint) >= 0.0 {
            self.push_triangle(a, b, c);
        } else {
            self.push_triangle(a, c, b);
        }
    }

    /// Emits a flat-shaded convex polygon facing along `hint`.
    fn push_flat_polygon(
        &mut self,
        style: &SurfaceStyle,
        pts: &[Vec3],
        hint: Vec3,
        ao: impl Fn(Vec3) -> f32,
    ) {
        let mut newell = Vec3::ZERO;
        for (i, &a) in pts.iter().enumerate() {
            let b = pts[(i + 1) % pts.len()];
            newell += a.cross(b);
        }
        let Some(mut normal) = newell.try_normalize() else {
            return;
        };
        if normal.dot(hint) < 0.0 {
            normal = -normal;
        }
        let axis = dominant_axis(normal);
        let ids: Vec<u32> = pts
            .iter()
            .map(|&p| self.push_styled(style, p, normal, axis, ao(p)))
            .collect();
        for i in 1..ids.len().saturating_sub(1) {
            self.push_oriented_triangle(ids[0], ids[i], ids[i + 1], normal);
        }
    }

    /// Extrudes a tube along a 3D spine using parallel-transport (Bishop) frames.
    ///
    /// Frames are propagated with `Quat::from_rotation_arc(t_prev, t_curr) * n_prev`
    /// followed by Gram-Schmidt re-orthogonalization, so the tube never twists on
    /// 3D curves. `V` is arc-length based. `stations` supplies `(radius, uv1, ao)`
    /// per spine point. Each ring duplicates its seam vertex (`U` runs `0..=1`).
    /// Normals tilt with the radius taper. With [`TubeParams::close_tip`] the last
    /// ring is closed by a flat cap.
    ///
    /// # Errors
    ///
    /// Returns [`ProcMeshError`] when the spine has fewer than two points, the
    /// station count differs from the spine length, `radial_segments < 3`, or
    /// two consecutive spine points coincide.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{ProcMeshBuilder, TubeParams, TubeStation};
    /// use bevy::prelude::Vec3;
    ///
    /// let spine = [Vec3::ZERO, Vec3::Y, Vec3::new(0.5, 2.0, 0.0)];
    /// let stations = [
    ///     TubeStation { radius: 0.2, ..TubeStation::default() },
    ///     TubeStation { radius: 0.15, ..TubeStation::default() },
    ///     TubeStation { radius: 0.05, ..TubeStation::default() },
    /// ];
    /// let mut builder = ProcMeshBuilder::new();
    /// builder
    ///     .push_parallel_transport_tube(&spine, &stations, &TubeParams::default())
    ///     .unwrap();
    /// // 3 rings of 9 seam-duplicated vertices + cap center + 9 cap ring vertices.
    /// assert_eq!(builder.vertex_count(), 3 * 9 + 1 + 9);
    /// ```
    pub fn push_parallel_transport_tube(
        &mut self,
        spine: &[Vec3],
        stations: &[TubeStation],
        params: &TubeParams,
    ) -> Result<(), ProcMeshError> {
        let n = spine.len();
        if n < 2 {
            return Err(ProcMeshError::TooFewSpinePoints(n));
        }
        if stations.len() != n {
            return Err(ProcMeshError::StationCountMismatch {
                spine: n,
                stations: stations.len(),
            });
        }
        if params.radial_segments < 3 {
            return Err(ProcMeshError::InvalidRadialSegments(params.radial_segments));
        }
        let mut arc = vec![0.0_f32; n];
        for i in 1..n {
            let len = (spine[i] - spine[i - 1]).length();
            if len.is_nan() || len < 1.0e-6 || !len.is_finite() {
                return Err(ProcMeshError::DegenerateSpine(i));
            }
            arc[i] = arc[i - 1] + len;
        }
        let tangent = |i: usize| -> Vec3 {
            let (lo, hi) = (i.saturating_sub(1), (i + 1).min(n - 1));
            (spine[hi] - spine[lo]).normalize()
        };
        let segments = params.radial_segments as usize;
        let ring_len = segments + 1;
        let base = self.positions.len() as u32;

        let mut t_prev = tangent(0);
        let mut normal_frame = perpendicular(t_prev);
        let mut last_tangent = t_prev;
        for i in 0..n {
            let t = tangent(i);
            if i > 0 {
                normal_frame = Quat::from_rotation_arc(t_prev, t) * normal_frame;
            }
            // Gram-Schmidt re-orthogonalization against the current tangent.
            normal_frame = (normal_frame - t * normal_frame.dot(t)).normalize();
            let binormal = t.cross(normal_frame);
            let (lo, hi) = (i.saturating_sub(1), (i + 1).min(n - 1));
            let slope = (stations[hi].radius - stations[lo].radius) / (arc[hi] - arc[lo]);
            let station = stations[i];
            let color = apply_ao(params.color, station.ao);
            for j in 0..=segments {
                let angle = j as f32 / segments as f32 * TAU;
                let dir = normal_frame * angle.cos() + binormal * angle.sin();
                let normal = (dir - t * slope).normalize_or(dir);
                self.push_vertex(
                    (spine[i] + dir * station.radius).to_array(),
                    normal.to_array(),
                    [j as f32 / segments as f32, arc[i] * params.v_per_meter],
                    station.uv1,
                    color,
                );
            }
            t_prev = t;
            last_tangent = t;
        }
        for i in 0..n - 1 {
            for j in 0..segments {
                let a = base + (i * ring_len + j) as u32;
                let b = a + 1;
                let c = a + ring_len as u32;
                let d = c + 1;
                self.push_triangle(a, b, c);
                self.push_triangle(b, d, c);
            }
        }
        if params.close_tip {
            let last = stations[n - 1];
            let color = apply_ao(params.color, last.ao);
            let v_end = arc[n - 1] * params.v_per_meter;
            let center = self.push_vertex(
                spine[n - 1].to_array(),
                last_tangent.to_array(),
                [0.5, v_end],
                last.uv1,
                color,
            );
            let ring_start = self.positions.len() as u32;
            let ring_base = base + ((n - 1) * ring_len) as u32;
            for j in 0..=segments {
                let source = (ring_base + j as u32) as usize;
                let angle = j as f32 / segments as f32 * TAU;
                self.push_vertex(
                    self.positions[source],
                    last_tangent.to_array(),
                    [0.5 + 0.5 * angle.cos(), v_end + 0.5 * angle.sin()],
                    last.uv1,
                    color,
                );
            }
            for j in 0..segments as u32 {
                self.push_triangle(center, ring_start + j, ring_start + j + 1);
            }
        }
        Ok(())
    }

    /// Emits a displaced, subdivided icosphere "blob" (rock mass, boulder, canopy lump).
    ///
    /// Each unit-sphere vertex is displaced by deterministic ridged noise
    /// (`jaggedness`), optionally terraced along Y (`terrace_steps`), then scaled
    /// by `radii` (with `vertical_squash` on Y) around `center`. Triangles are
    /// emitted unshared; normals lerp from smooth to flat face normals by
    /// `facet_sharpness`. Upward-facing vertices blend `top_accent_color`,
    /// `uv1 = [height_above_ground, 0.0]`, and optional basal AO is baked into
    /// the vertex color.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{IcosphereBlobParams, ProcMeshBuilder};
    /// use bevy::prelude::Vec3;
    ///
    /// let mut builder = ProcMeshBuilder::new();
    /// let params = IcosphereBlobParams { subdiv: 1, ..IcosphereBlobParams::default() };
    /// builder.push_icosphere_blob(Vec3::new(0.0, 1.0, 0.0), Vec3::splat(1.0), &params);
    /// // subdiv 1 = 80 faces, three unshared vertices each.
    /// assert_eq!(builder.vertex_count(), 80 * 3);
    /// ```
    pub fn push_icosphere_blob(&mut self, center: Vec3, radii: Vec3, params: &IcosphereBlobParams) {
        let subdiv = params.subdiv.clamp(1, 3);
        let (dirs, faces) = build_icosphere(subdiv);
        let radii = Vec3::new(
            radii.x.abs().max(MIN_DIMENSION),
            radii.y.abs().max(MIN_DIMENSION) * params.vertical_squash.abs().max(0.05),
            radii.z.abs().max(MIN_DIMENSION),
        );
        let positions: Vec<Vec3> = dirs
            .iter()
            .map(|&d| {
                let noise = ridged_noise_3d(params.seed, d * params.noise_frequency, 3);
                let scale = (1.0 + params.jaggedness * (noise - 0.5) * 2.0).max(0.2);
                let y = terrace(d.y, params.terrace_steps);
                center + Vec3::new(d.x, y, d.z) * scale * radii
            })
            .collect();
        let (min_y, max_y) = positions.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p.y), hi.max(p.y))
        });
        let height_span = (max_y - min_y).max(MIN_DIMENSION);

        let mut smooth = vec![Vec3::ZERO; positions.len()];
        for f in &faces {
            let [a, b, c] = f.map(|i| positions[i as usize]);
            let area_normal = (b - a).cross(c - a);
            for &i in f {
                smooth[i as usize] += area_normal;
            }
        }

        let sharp = params.facet_sharpness.clamp(0.0, 1.0);
        for f in &faces {
            let [a, b, c] = f.map(|i| positions[i as usize]);
            let face_normal = (b - a).cross(c - a).try_normalize();
            let axis = dominant_axis(face_normal.unwrap_or(Vec3::Y));
            for &i in f {
                let p = positions[i as usize];
                let smooth_n = smooth[i as usize].try_normalize();
                let normal = match (smooth_n, face_normal) {
                    (Some(s), Some(fl)) => s.lerp(fl, sharp).normalize_or(fl),
                    (Some(s), None) => s,
                    (None, Some(fl)) => fl,
                    (None, None) => Vec3::Y,
                };
                let height = p.y - params.ground_y;
                let ao = if params.ground_ao_height > 0.0 {
                    0.55 + 0.45 * (height / params.ground_ao_height).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let mut color = params.base_color;
                let height_frac = (p.y - min_y) / height_span;
                if normal.y > params.top_accent_min_normal_y
                    && height_frac >= params.top_accent_min_height
                {
                    let span = (1.0 - params.top_accent_min_normal_y).max(MIN_DIMENSION);
                    let w = smoothstep01((normal.y - params.top_accent_min_normal_y) / span);
                    color = lerp_color(color, params.top_accent_color, w);
                }
                self.push_vertex(
                    p.to_array(),
                    normal.to_array(),
                    planar_uv(p, axis, params.uv_scale),
                    [height.max(0.0), 0.0],
                    apply_ao(color, ao),
                );
            }
            let n = self.positions.len() as u32;
            self.push_triangle(n - 3, n - 2, n - 1);
        }
    }

    /// Emits crossed, curved leaf-sprig cards for one twig cluster.
    ///
    /// At [`ProcMeshLod::Lod0`] four cards are produced (two shallow cards at
    /// `+-25` degrees and two steep cards at `65` degrees from `direction`);
    /// lower levels emit two pitched cards. Cards map to a `3x2` atlas cell with a
    /// `2.0` texel inset. Normals are overwritten with 100% outward spherical
    /// vectors from `canopy_center`. `uv1 = [t_along_card, ao]` and the AO also
    /// scales the vertex color (root AO `ao_root` to tip AO `ao_tip`).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{
    ///     ClusterCardParams, ProcMeshBuilder, ProcMeshLod,
    /// };
    /// use bevy::prelude::Vec3;
    ///
    /// let mut builder = ProcMeshBuilder::new();
    /// builder.push_pitched_cluster_cards(
    ///     Vec3::new(0.0, 2.0, 0.0),
    ///     Vec3::Y,
    ///     Vec3::new(0.0, 2.5, 0.0),
    ///     &ClusterCardParams::default(),
    /// );
    /// let lod0 = builder.triangle_count();
    /// let mut low = ProcMeshBuilder::new();
    /// let params = ClusterCardParams { lod: ProcMeshLod::Lod2, ..ClusterCardParams::default() };
    /// low.push_pitched_cluster_cards(Vec3::ZERO, Vec3::Y, Vec3::Y, &params);
    /// assert!(low.triangle_count() < lod0);
    /// ```
    pub fn push_pitched_cluster_cards(
        &mut self,
        anchor: Vec3,
        direction: Vec3,
        canopy_center: Vec3,
        params: &ClusterCardParams,
    ) {
        let up = direction.try_normalize().unwrap_or(Vec3::Y);
        let e1 = perpendicular(up);
        let e2 = up.cross(e1);
        let shallow = SPRIG_SHALLOW_PITCH_DEG.to_radians();
        let steep = SPRIG_STEEP_PITCH_DEG.to_radians();
        let half_pi = std::f32::consts::FRAC_PI_2;
        let cards: &[(f32, f32)] = match params.lod {
            ProcMeshLod::Lod0 => &[
                (shallow, 0.0),
                (shallow, 2.0 * half_pi),
                (steep, half_pi),
                (steep, 3.0 * half_pi),
            ],
            ProcMeshLod::Lod1 | ProcMeshLod::Lod2 => &[(shallow, 0.0), (steep, half_pi)],
        };
        let rows = if params.lod == ProcMeshLod::Lod0 {
            SPRIG_CARD_ROWS_LOD0
        } else {
            SPRIG_CARD_ROWS_LOD1
        };

        let [atlas_w, atlas_h] = params.atlas_size_px;
        let cell_w = atlas_w / SPRIG_ATLAS_COLUMNS as f32;
        let cell_h = atlas_h / SPRIG_ATLAS_ROWS as f32;
        let col = (params.atlas_cell.0 % SPRIG_ATLAS_COLUMNS) as f32;
        let row = (params.atlas_cell.1 % SPRIG_ATLAS_ROWS) as f32;
        let u0 = (col * cell_w + SPRIG_ATLAS_INSET_TEXELS) / atlas_w;
        let u1 = ((col + 1.0) * cell_w - SPRIG_ATLAS_INSET_TEXELS) / atlas_w;
        let v_top = (row * cell_h + SPRIG_ATLAS_INSET_TEXELS) / atlas_h;
        let v_bottom = ((row + 1.0) * cell_h - SPRIG_ATLAS_INSET_TEXELS) / atlas_h;

        let length = params.card_length.abs().max(MIN_DIMENSION);
        let half_width = params.card_width.abs().max(MIN_DIMENSION) * 0.5;
        for &(pitch, yaw) in cards {
            let angle = yaw + params.yaw;
            let radial = e1 * angle.cos() + e2 * angle.sin();
            let axis = up * pitch.cos() + radial * pitch.sin();
            let side = axis.cross(radial).normalize();
            let base = self.positions.len() as u32;
            for k in 0..=rows {
                let t = k as f32 / rows as f32;
                let mid = anchor + axis * (length * t) + radial * (params.curve * length * t * t);
                let ao = params.ao_root + (params.ao_tip - params.ao_root) * t;
                let color = apply_ao(params.color, ao);
                let normal = (mid - canopy_center).normalize_or(radial);
                let v = v_bottom + (v_top - v_bottom) * t;
                for (sign, u) in [(-1.0_f32, u0), (1.0, u1)] {
                    self.push_vertex(
                        (mid + side * (half_width * sign)).to_array(),
                        normal.to_array(),
                        [u, v],
                        [t, ao],
                        color,
                    );
                }
            }
            for k in 0..rows as u32 {
                let l0 = base + 2 * k;
                self.push_triangle(l0, l0 + 1, l0 + 2);
                self.push_triangle(l0 + 1, l0 + 3, l0 + 2);
            }
        }
    }

    /// Emits a micro-beveled cuboid.
    ///
    /// `bevel_m` is clamped to `0.18 * min_dim`. The six faces are flat; the 12
    /// chamfer strips and 8 corner triangles share smoothly blended normals.
    /// `UV_0` is world-scaled planar box mapping, vertex color carries a vertical
    /// AO gradient, and `uv1 = [(y - ground_y).max(0.0), variation_hash]`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{BeveledBoxParams, ProcMeshBuilder};
    ///
    /// let mut sharp = ProcMeshBuilder::new();
    /// sharp.push_box_beveled(&BeveledBoxParams { bevel_m: 0.0, ..BeveledBoxParams::default() });
    /// assert_eq!(sharp.triangle_count(), 12);
    /// let mut beveled = ProcMeshBuilder::new();
    /// beveled.push_box_beveled(&BeveledBoxParams::default());
    /// assert_eq!(beveled.triangle_count(), 12 + 24 + 8);
    /// ```
    pub fn push_box_beveled(&mut self, params: &BeveledBoxParams) {
        let size = params.size.abs().max(Vec3::splat(MIN_DIMENSION));
        let half = size * 0.5;
        let bevel = params
            .bevel_m
            .clamp(0.0, BEVEL_MAX_FRACTION * size.min_element());
        let style = SurfaceStyle {
            color: params.color,
            uv_scale: params.uv_scale,
            ground_y: params.ground_y,
            uv1_y: params.variation_hash,
        };
        let ao_at = |local_y: f32| {
            let t = ((local_y + half.y) / size.y).clamp(0.0, 1.0);
            params.ao_bottom + (params.ao_top - params.ao_bottom) * t
        };
        let sign = |c: usize, axis: usize| if (c >> axis) & 1 == 1 { 1.0_f32 } else { -1.0 };
        let axis_vec = |axis: usize| [Vec3::X, Vec3::Y, Vec3::Z][axis];

        // Six flat faces (inset by the bevel on their tangent axes).
        for k in 0..3 {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            for face_sign in [-1.0_f32, 1.0] {
                let pts: Vec<Vec3> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                    .iter()
                    .map(|&(sa, sb)| {
                        let mut local = Vec3::ZERO;
                        local[k] = face_sign * half[k];
                        local[a] = sa * (half[a] - bevel);
                        local[b] = sb * (half[b] - bevel);
                        local
                    })
                    .collect();
                let hint = axis_vec(k) * face_sign;
                let world: Vec<Vec3> = pts.iter().map(|&p| params.center + p).collect();
                self.push_flat_polygon(&style, &world, hint, |w| ao_at(w.y - params.center.y));
            }
        }
        if bevel <= 1.0e-6 {
            return;
        }

        // 24 shared chamfer vertices: vertex_ids[axis][corner].
        let mut vertex_ids = [[0u32; 8]; 3];
        for (k, ids) in vertex_ids.iter_mut().enumerate() {
            for (c, id) in ids.iter_mut().enumerate() {
                let mut local = Vec3::ZERO;
                let mut normal = Vec3::ZERO;
                for axis in 0..3 {
                    let s = sign(c, axis);
                    if axis == k {
                        local[axis] = s * half[axis];
                        normal += axis_vec(axis) * (2.0 * s);
                    } else {
                        local[axis] = s * (half[axis] - bevel);
                        normal += axis_vec(axis) * s;
                    }
                }
                *id = self.push_styled(
                    &style,
                    params.center + local,
                    normal.normalize(),
                    k,
                    ao_at(local.y),
                );
            }
        }
        // 12 edge chamfer strips.
        for (k, l) in [(0, 1), (0, 2), (1, 2)] {
            let m = 3 - k - l;
            for sk in [-1.0_f32, 1.0] {
                for sl in [-1.0_f32, 1.0] {
                    let corner = |sm: f32| {
                        let mut c = 0usize;
                        for (axis, s) in [(k, sk), (l, sl), (m, sm)] {
                            if s > 0.0 {
                                c |= 1 << axis;
                            }
                        }
                        c
                    };
                    let (c0, c1) = (corner(-1.0), corner(1.0));
                    let hint = axis_vec(k) * sk + axis_vec(l) * sl;
                    let (a0, a1) = (vertex_ids[k][c0], vertex_ids[k][c1]);
                    let (b0, b1) = (vertex_ids[l][c0], vertex_ids[l][c1]);
                    self.push_oriented_triangle(a0, a1, b1, hint);
                    self.push_oriented_triangle(a0, b1, b0, hint);
                }
            }
        }
        // 8 corner triangles.
        for c in 0..8 {
            let hint = Vec3::new(sign(c, 0), sign(c, 1), sign(c, 2));
            self.push_oriented_triangle(vertex_ids[0][c], vertex_ids[1][c], vertex_ids[2][c], hint);
        }
    }

    /// Emits a gabled or hipped roof with eave soffit underside and ridge beam.
    ///
    /// The roof sits on the eave rectangle centered at `center` (extended by
    /// `overhang`), rising `rise` meters to the ridge. Gabled roofs close with
    /// vertical gable triangles; hipped roofs shorten the ridge by the hip run
    /// (`max(half_length - half_depth, 0)`). All normals face outward, the soffit
    /// faces down, and `uv1 = [(y - ground_y).max(0.0), 0.0]`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::proc_mesh_core::{
    ///     PrismRoofKind, PrismRoofParams, ProcMeshBuilder,
    /// };
    /// use bevy::prelude::{Vec2, Vec3};
    ///
    /// let mut builder = ProcMeshBuilder::new();
    /// builder.push_prism_roof(&PrismRoofParams {
    ///     kind: PrismRoofKind::Hipped,
    ///     center: Vec3::new(0.0, 3.0, 0.0),
    ///     size: Vec2::new(4.0, 2.0),
    ///     ..PrismRoofParams::default()
    /// });
    /// assert!(builder.max_y().unwrap() > 3.5);
    /// ```
    pub fn push_prism_roof(&mut self, params: &PrismRoofParams) {
        let size = params.size.abs().max(Vec2::splat(MIN_DIMENSION));
        let overhang = params.overhang.max(0.0);
        let rise = params.rise.max(MIN_DIMENSION);
        let (hx, hz) = if params.ridge_along_x {
            (size.x * 0.5 + overhang, size.y * 0.5 + overhang)
        } else {
            (size.y * 0.5 + overhang, size.x * 0.5 + overhang)
        };
        let hr = match params.kind {
            PrismRoofKind::Gabled => hx,
            PrismRoofKind::Hipped => (hx - hz).max(0.0),
        };
        let to_dir = |v: Vec3| {
            if params.ridge_along_x {
                v
            } else {
                Vec3::new(v.z, v.y, v.x)
            }
        };
        let to_world = |v: Vec3| params.center + to_dir(v);
        let style = SurfaceStyle {
            color: params.color,
            uv_scale: params.uv_scale,
            ground_y: params.ground_y,
            uv1_y: 0.0,
        };
        let slope_ao = |w: Vec3| {
            let t = ((w.y - params.center.y) / rise).clamp(0.0, 1.0);
            params.ao_eave + (params.ao_ridge - params.ao_eave) * t
        };
        let r0 = Vec3::new(-hr, rise, 0.0);
        let r1 = Vec3::new(hr, rise, 0.0);
        let faces: [(Vec<Vec3>, Vec3); 4] = [
            (
                vec![Vec3::new(-hx, 0.0, hz), Vec3::new(hx, 0.0, hz), r1, r0],
                Vec3::new(0.0, hz, rise),
            ),
            (
                vec![Vec3::new(hx, 0.0, -hz), Vec3::new(-hx, 0.0, -hz), r0, r1],
                Vec3::new(0.0, hz, -rise),
            ),
            (
                vec![Vec3::new(hx, 0.0, -hz), Vec3::new(hx, 0.0, hz), r1],
                Vec3::new(rise, hx - hr, 0.0),
            ),
            (
                vec![Vec3::new(-hx, 0.0, hz), Vec3::new(-hx, 0.0, -hz), r0],
                Vec3::new(-rise, hx - hr, 0.0),
            ),
        ];
        for (pts, hint) in &faces {
            let world: Vec<Vec3> = pts.iter().map(|&p| to_world(p)).collect();
            self.push_flat_polygon(&style, &world, to_dir(*hint), slope_ao);
        }

        let soffit = [
            Vec3::new(-hx, 0.0, -hz),
            Vec3::new(hx, 0.0, -hz),
            Vec3::new(hx, 0.0, hz),
            Vec3::new(-hx, 0.0, hz),
        ];
        let soffit_world: Vec<Vec3> = soffit.iter().map(|&p| to_world(p)).collect();
        self.push_flat_polygon(&style, &soffit_world, -Vec3::Y, |_| params.ao_soffit);

        let beam = params.ridge_beam_size.max(0.0);
        let ridge_len = 2.0 * hr;
        if beam > 0.0 && ridge_len >= beam {
            self.push_box_beveled(&BeveledBoxParams {
                center: to_world(Vec3::new(0.0, rise, 0.0)),
                size: to_dir(Vec3::new(ridge_len, beam, beam)).abs(),
                bevel_m: beam * 0.15,
                color: params.ridge_color,
                ao_bottom: params.ao_ridge,
                ao_top: params.ao_ridge,
                uv_scale: params.uv_scale,
                ground_y: params.ground_y,
                variation_hash: 0.0,
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Icosphere helpers
// ---------------------------------------------------------------------------

/// Terraces `y` (`-1..=1`) into `steps` ledges with smooth risers.
fn terrace(y: f32, steps: f32) -> f32 {
    if steps < 1.0 {
        return y;
    }
    let t = (y * 0.5 + 0.5) * steps;
    let step = t.floor();
    let stepped = step + smoothstep01((t - step - 0.6) / 0.4);
    (stepped / steps * 2.0 - 1.0).clamp(-1.0, 1.0)
}

/// Builds a unit icosphere; faces are counter-clockwise when viewed from outside.
fn build_icosphere(subdiv: u32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let t = (1.0 + 5.0_f32.sqrt()) * 0.5;
    let mut verts: Vec<Vec3> = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z).normalize())
    .collect();
    let mut faces: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..subdiv {
        let mut cache: HashMap<(u32, u32), u32> = HashMap::new();
        let mut midpoint = |a: u32, b: u32, verts: &mut Vec<Vec3>| -> u32 {
            let key = (a.min(b), a.max(b));
            *cache.entry(key).or_insert_with(|| {
                let m = ((verts[a as usize] + verts[b as usize]) * 0.5).normalize();
                verts.push(m);
                (verts.len() - 1) as u32
            })
        };
        let mut next = Vec::with_capacity(faces.len() * 4);
        for &[a, b, c] in &faces {
            let ab = midpoint(a, b, &mut verts);
            let bc = midpoint(b, c, &mut verts);
            let ca = midpoint(c, a, &mut verts);
            next.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    (verts, faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Emit = fn(&mut ProcMeshBuilder);

    fn emit_tube(b: &mut ProcMeshBuilder) {
        // 90-degree turn in tangent while also rising along Y (a true 3D curve).
        let n = 24;
        let spine: Vec<Vec3> = (0..n)
            .map(|i| {
                let a = i as f32 / (n - 1) as f32 * std::f32::consts::FRAC_PI_2;
                Vec3::new(2.0 * a.sin(), 0.6 * a, 2.0 * (1.0 - a.cos()))
            })
            .collect();
        let stations: Vec<TubeStation> = (0..n)
            .map(|i| TubeStation {
                radius: 0.3 - 0.2 * i as f32 / (n - 1) as f32,
                uv1: [i as f32 * 0.1, 0.0],
                ao: 0.8,
            })
            .collect();
        let params = TubeParams {
            radial_segments: 8,
            ..TubeParams::default()
        };
        b.push_parallel_transport_tube(&spine, &stations, &params)
            .unwrap();
    }

    fn emit_blob(b: &mut ProcMeshBuilder) {
        b.push_icosphere_blob(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.2, 1.0, 1.0),
            &IcosphereBlobParams {
                seed: 11,
                subdiv: 2,
                jaggedness: 0.2,
                terrace_steps: 4.0,
                facet_sharpness: 0.7,
                top_accent_color: [1.0; 4],
                ..IcosphereBlobParams::default()
            },
        );
    }

    fn emit_box(b: &mut ProcMeshBuilder) {
        b.push_box_beveled(&BeveledBoxParams {
            center: Vec3::new(0.0, 0.5, 0.0),
            size: Vec3::new(1.0, 1.0, 2.0),
            bevel_m: 0.5, // clamped to 0.18 * min_dim
            ..BeveledBoxParams::default()
        });
    }

    fn emit_roof(b: &mut ProcMeshBuilder) {
        for (kind, along_x) in [
            (PrismRoofKind::Gabled, true),
            (PrismRoofKind::Hipped, false),
        ] {
            b.push_prism_roof(&PrismRoofParams {
                kind,
                ridge_along_x: along_x,
                center: Vec3::new(0.0, 3.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..PrismRoofParams::default()
            });
        }
    }

    #[test]
    fn test_proc_mesh_builder_primitives_produce_valid_normals_uvs_and_indices() {
        // (name, emitter, ring stride for adjacent-ring normal check)
        let cases: [(&str, Emit, Option<usize>); 4] = [
            ("tube", emit_tube, Some(9)),
            ("blob", emit_blob, None),
            ("box", emit_box, None),
            ("roof", emit_roof, None),
        ];
        for (name, emit, ring_stride) in cases {
            let mut b = ProcMeshBuilder::new();
            emit(&mut b);
            let count = b.vertex_count();
            assert!(count > 0, "{name}: no vertices");
            assert_eq!(b.normals.len(), count, "{name}");
            assert_eq!(b.uvs.len(), count, "{name}");
            assert_eq!(b.uv1s.len(), count, "{name}");
            assert_eq!(b.colors.len(), count, "{name}");
            assert_eq!(b.indices.len() % 3, 0, "{name}");
            assert!(b.indices.iter().all(|&i| (i as usize) < count), "{name}");
            for i in 0..count {
                let n = Vec3::from(b.normals[i]);
                assert!(
                    n.is_finite() && (n.length() - 1.0).abs() < 1e-3,
                    "{name}: n{i}"
                );
                assert!(
                    b.uvs[i].iter().chain(&b.uv1s[i]).all(|v| v.is_finite()),
                    "{name}"
                );
                assert!(b.colors[i].iter().all(|v| v.is_finite()), "{name}");
                assert!(b.uv1s[i][0] >= 0.0, "{name}: uv1.x is height above ground");
            }
            // Triangles wind CCW outward: geometric normal agrees with stored normals.
            for tri in b.indices.as_chunks::<3>().0 {
                let [a, bb, c] = [0, 1, 2].map(|k| Vec3::from(b.positions[tri[k] as usize]));
                let geo = (bb - a).cross(c - a);
                if geo.length_squared() < 1e-10 {
                    continue;
                }
                let stored: Vec3 = tri.iter().map(|&i| Vec3::from(b.normals[i as usize])).sum();
                assert!(
                    geo.normalize().dot(stored.normalize()) > 0.0,
                    "{name}: winding"
                );
            }
            if let Some(stride) = ring_stride {
                let rings = (count - stride - 1) / stride; // excludes the tip cap
                for i in 0..rings - 1 {
                    for j in 0..stride {
                        let n0 = Vec3::from(b.normals[i * stride + j]);
                        let n1 = Vec3::from(b.normals[(i + 1) * stride + j]);
                        assert!(n0.dot(n1) > 0.85, "{name}: ring {i} seam {j} twisted");
                    }
                }
            }
        }
    }

    #[test]
    fn test_splitmix64_seed_is_deterministic_and_order_sensitive() {
        assert_eq!(splitmix64_seed(1234), splitmix64_seed(1234));
        assert_ne!(splitmix64_seed(1), splitmix64_seed(2));
        assert_ne!(
            splitmix64_combine(9, &[1, 2]),
            splitmix64_combine(9, &[2, 1])
        );
        assert!((0..256).all(|s| (0.0..1.0).contains(&hash_unit_f32(s))));
    }
}
