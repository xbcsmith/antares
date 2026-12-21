// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Deterministic terrain heightfield synthesis and sampling.
//!
//! [`TerrainHeightField`] precomputes a continuous subdivided elevation grid
//! for the active map so terrain chunks, vegetation, props, actors, and the
//! first-person camera share a single authoritative ground surface.
//!
//! # Option M1 hybrid mountains
//!
//! Mountain tiles only contribute low, grounded *foothills* to the heightfield
//! (at most [`MOUNTAIN_FOOTHILL_MAX_HEIGHT`] world units, plus bounded ridge and
//! detail noise). Tall massifs are rendered by procedural rock meshes anchored
//! on the foothill surface. Foothill falloff radii stay within
//! `0.55..=0.72` tiles so no mountain lift ever bleeds onto walkable tiles
//! beyond `0.72` tiles from a mountain tile center, and vertices near wall
//! tiles smoothly blend to `0.0` within [`WALL_BLEND_RADIUS`] tiles.

use crate::domain::types::{MapId, Position};
use crate::domain::world::terrain::{TerrainDatabase, TerrainMeshStyle};
use crate::domain::world::{Map, WallType};
use bevy::prelude::{Quat, Resource, Vec3};
use noise::{Fbm, MultiFractal, NoiseFn, Perlin};

/// Default number of subdivisions per logical `1x1` tile edge.
pub const DEFAULT_TERRAIN_SUBDIVISIONS: u32 = 4;

/// Minimum allowed number of subdivisions per logical tile edge.
pub const MIN_TERRAIN_SUBDIVISIONS: u32 = 1;

/// Maximum allowed number of subdivisions per logical tile edge.
pub const MAX_TERRAIN_SUBDIVISIONS: u32 = 8;

/// Base bed elevation for `TerrainMeshStyle::Water` tiles beneath the `y = 0.0` surface.
pub const WATER_BED_ELEVATION: f32 = -0.15;

/// Maximum vertical amplitude of outdoor `Fbm<Perlin>` micro-relief on walkable flat tiles.
pub const OUTDOOR_RELIEF_AMPLITUDE: f32 = 0.15;

/// Spatial frequency of outdoor `Fbm<Perlin>` micro-relief in cycles per tile.
pub const OUTDOOR_RELIEF_FREQUENCY: f64 = 0.18;

/// Maximum vegetation tilt angle (20 degrees in radians) when aligning to terrain slopes.
pub const MAX_VEGETATION_TILT_RADIANS: f32 = 20.0_f32 * std::f32::consts::PI / 180.0;

/// Maximum tree tilt angle (8 degrees in radians) so trunks remain upright on slopes.
///
/// # Examples
///
/// ```
/// use antares::game::systems::terrain_height::MAX_TREE_TILT_RADIANS;
///
/// assert!((MAX_TREE_TILT_RADIANS.to_degrees() - 8.0).abs() < 1e-4);
/// ```
pub const MAX_TREE_TILT_RADIANS: f32 = 8.0_f32 * std::f32::consts::PI / 180.0;

/// Default peak height for mountain tiles when no definition or visual height is provided.
///
/// Under Option M1 this is only used to derive the low terrain foothill height
/// via [`mountain_foothill_height`]; the tall massif itself is a procedural mesh.
const DEFAULT_MOUNTAIN_PEAK_HEIGHT: f32 = 3.0;

/// Maximum foothill elevation in world units contributed by a mountain tile.
///
/// Keeps terrain mountain bumps low and grounded so grid triangles never stretch.
pub const MOUNTAIN_FOOTHILL_MAX_HEIGHT: f32 = 0.55;

/// Fraction of a mountain tile's peak height used as its terrain foothill height
/// (before capping at [`MOUNTAIN_FOOTHILL_MAX_HEIGHT`]).
const MOUNTAIN_FOOTHILL_PEAK_RATIO: f32 = 0.18;

/// Base radial falloff radius in tile units for mountain foothill shaping.
///
/// A radius larger than half a tile lets adjacent mountain tiles overlap
/// slightly so they merge into continuous foothill ridges.
const MOUNTAIN_FALLOFF_RADIUS_BASE: f32 = 0.55;

/// Additional falloff radius per unit of peak height.
const MOUNTAIN_FALLOFF_RADIUS_PER_HEIGHT: f32 = 0.03;

/// Upper bound on the mountain falloff radius in tile units, guaranteeing that
/// foothills never bleed onto walkable tiles beyond `0.72` tiles from a mountain center.
const MOUNTAIN_FALLOFF_RADIUS_MAX: f32 = 0.72;

/// Number of tiles searched around each grid vertex for contributing mountain
/// tiles. Must be `>= ceil(MOUNTAIN_FALLOFF_RADIUS_MAX)`.
const MOUNTAIN_SEARCH_RADIUS_TILES: usize = 1;

/// Radius in tile units of the rounded summit plateau at each mountain center.
const MOUNTAIN_SUMMIT_PLATEAU_RADIUS: f32 = 0.05;

/// Radius in tile units around wall tiles within which non-wall vertex heights
/// smoothstep-lerp down to `0.0`. Vertices on wall tiles stay exactly `0.0`.
pub const WALL_BLEND_RADIUS: f32 = 0.35;

/// Width in tile units of the band below the falloff radius over which the
/// domain warp fades out, so warped lift never extends past the falloff radius.
const MOUNTAIN_DOMAIN_WARP_FADE_BAND: f32 = 0.2;

/// Smooth-max blend width as a fraction of the tallest contributing peak.
///
/// Overlapping mountain falloffs are combined with a polynomial smooth maximum
/// so saddles between adjacent mountain tiles are filled into ridges.
const MOUNTAIN_RIDGE_BLEND_RATIO: f32 = 0.4;

/// Relative ridge noise amplitude applied across mountain elevations.
///
/// Together with [`MOUNTAIN_DETAIL_AMPLITUDE_RATIO`] the total mountain height
/// is bounded by `MOUNTAIN_FOOTHILL_MAX_HEIGHT * 1.17 < 0.65`.
const MOUNTAIN_RIDGE_AMPLITUDE_RATIO: f32 = 0.12;

/// Relative amplitude of high-frequency rocky detail noise on mountain flanks.
const MOUNTAIN_DETAIL_AMPLITUDE_RATIO: f32 = 0.05;

/// Spatial frequency of rocky mountain detail noise.
const MOUNTAIN_DETAIL_FREQUENCY: f64 = 1.6;

/// Seed offset separating mountain detail noise from ridge noise.
const MOUNTAIN_DETAIL_SEED_OFFSET: u32 = 0x85EB_CA6B;

/// Maximum domain-warp displacement in tile units applied before measuring
/// distances to mountain centers, breaking up perfectly radial silhouettes.
const MOUNTAIN_DOMAIN_WARP_AMPLITUDE: f32 = 0.10;

/// Spatial frequency of the mountain domain-warp noise.
const MOUNTAIN_DOMAIN_WARP_FREQUENCY: f64 = 0.9;

/// Seed offset for the mountain domain-warp noise.
const MOUNTAIN_DOMAIN_WARP_SEED_OFFSET: u32 = 0xC2B2_AE35;

/// Sample-space offset decorrelating the X and Z domain-warp channels.
const MOUNTAIN_DOMAIN_WARP_AXIS_OFFSET: f64 = 37.17;

/// Spatial frequency for mountain ridge noise.
const MOUNTAIN_RIDGE_FREQUENCY: f64 = 0.65;

/// Seed offset separating mountain ridge noise from outdoor ground micro-relief.
const MOUNTAIN_RIDGE_SEED_OFFSET: u32 = 0x9E37_79B9;

/// Precomputed per-tile elevation inputs extracted from a [`Map`].
#[derive(Clone, Copy, Debug)]
struct TileHeightSpec {
    base_elevation: f32,
    is_wall: bool,
    is_water: bool,
    mountain_peak: f32,
}

/// Deterministic continuous heightfield sampled across the active map.
///
/// Heights are stored on a regular sub-tile grid of dimensions
/// `(map_width * subdivisions + 1) x (map_height * subdivisions + 1)` in
/// row-major `(gz * grid_cols + gx)` order. World coordinates `(wx, wz)` map
/// directly to sub-grid coordinates `(wx * subdivisions, wz * subdivisions)`.
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::builtin_terrain_db;
/// use antares::domain::world::Map;
/// use antares::game::systems::terrain_height::{
///     TerrainHeightField, DEFAULT_TERRAIN_SUBDIVISIONS,
/// };
///
/// let map = Map::new(1, "Meadow".to_string(), "Flat field".to_string(), 4, 4);
/// let db = builtin_terrain_db();
/// let field = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);
///
/// assert_eq!(field.map_id, 1);
/// assert_eq!(field.sample(2.0, 2.0), 0.0);
/// ```
#[derive(Resource, Clone, Debug)]
pub struct TerrainHeightField {
    /// Identifier of the map from which this heightfield was synthesized.
    pub map_id: MapId,
    /// Map width in logical tiles.
    pub map_width: u32,
    /// Map height in logical tiles.
    pub map_height: u32,
    /// Subdivisions per logical tile edge (`1..=8`).
    pub subdivisions: u32,
    /// Number of height vertices along the `+X` axis (`map_width * subdivisions + 1`).
    pub grid_cols: usize,
    /// Number of height vertices along the `+Z` axis (`map_height * subdivisions + 1`).
    pub grid_rows: usize,
    /// Vertex elevations in row-major `(gz * grid_cols + gx)` order.
    pub heights: Vec<f32>,
}

impl Default for TerrainHeightField {
    fn default() -> Self {
        Self {
            map_id: 0,
            map_width: 1,
            map_height: 1,
            subdivisions: 1,
            grid_cols: 2,
            grid_rows: 2,
            heights: vec![0.0; 4],
        }
    }
}

impl TerrainHeightField {
    /// Synthesizes a deterministic continuous heightfield from `map` and `terrain_db`.
    ///
    /// Elevation rules strictly separate `(tile.wall_type, terrain_def.mesh_style)`:
    /// - Wall tiles (`WallType::Normal`, `WallType::Torch`, `WallType::Door`) pin
    ///   every incident grid vertex to `0.0`, ignoring `tile.visual.height`.
    ///   Non-wall vertices within [`WALL_BLEND_RADIUS`] tiles of a wall tile
    ///   smoothstep-lerp their elevation to `0.0`, avoiding tears at wall borders.
    /// - `TerrainMeshStyle::Water` tiles depress the terrain bed to
    ///   [`WATER_BED_ELEVATION`] (`-0.15`) and clamp shoreline vertices to `<= 0.0`.
    /// - `TerrainMeshStyle::Flat` tiles (including `TERRAIN_FOREST`) use
    ///   `tile.visual.y_offset.unwrap_or(0.0)` and add deterministic `Fbm<Perlin>`
    ///   micro-relief only when `map.is_outdoor` is `true`.
    /// - `TerrainMeshStyle::Mountain` tiles rise to a low foothill of
    ///   `(peak * 0.18).min(`[`MOUNTAIN_FOOTHILL_MAX_HEIGHT`]`)` where `peak` is
    ///   `tile.visual.height.unwrap_or(terrain_def.height)`, with bounded ridge
    ///   noise (total `<= 0.65`). Each mountain tile contributes a domain-warped
    ///   radial falloff of radius `0.55..=0.72` tiles; overlapping falloffs are
    ///   merged with a polynomial smooth maximum. No lift extends beyond
    ///   `0.72` tiles from a mountain tile center.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::builtin_terrain_db;
    /// use antares::domain::world::Map;
    /// use antares::game::systems::terrain_height::TerrainHeightField;
    ///
    /// let map = Map::new(2, "Hall".to_string(), "Indoor hall".to_string(), 6, 6);
    /// let db = builtin_terrain_db();
    /// let field = TerrainHeightField::from_map(&map, &db, 4);
    ///
    /// assert_eq!(field.grid_cols, 25);
    /// assert_eq!(field.grid_rows, 25);
    /// assert_eq!(field.heights.len(), 625);
    /// ```
    pub fn from_map(map: &Map, terrain_db: &TerrainDatabase, subdivisions: u32) -> Self {
        let subdivisions = subdivisions.clamp(MIN_TERRAIN_SUBDIVISIONS, MAX_TERRAIN_SUBDIVISIONS);

        if map.width == 0 || map.height == 0 {
            return Self {
                map_id: map.id,
                map_width: map.width,
                map_height: map.height,
                subdivisions,
                grid_cols: 1,
                grid_rows: 1,
                heights: vec![0.0],
            };
        }

        let map_w = map.width as usize;
        let map_h = map.height as usize;
        let subdiv_usize = subdivisions as usize;
        let grid_cols = map_w * subdiv_usize + 1;
        let grid_rows = map_h * subdiv_usize + 1;

        let mut tile_specs = Vec::with_capacity(map_w * map_h);
        for tz in 0..map.height {
            for tx in 0..map.width {
                let pos = Position::new(tx as i32, tz as i32);
                let spec = if let Some(tile) = map.get_tile(pos) {
                    if tile.wall_type != WallType::None {
                        TileHeightSpec {
                            base_elevation: 0.0,
                            is_wall: true,
                            is_water: false,
                            mountain_peak: 0.0,
                        }
                    } else {
                        let def = terrain_db.get_by_id(tile.terrain);
                        let style = def.map(|d| d.mesh_style).unwrap_or(TerrainMeshStyle::Flat);
                        match style {
                            TerrainMeshStyle::Water => TileHeightSpec {
                                base_elevation: WATER_BED_ELEVATION,
                                is_wall: false,
                                is_water: true,
                                mountain_peak: 0.0,
                            },
                            TerrainMeshStyle::Flat => TileHeightSpec {
                                base_elevation: tile.visual.y_offset.unwrap_or(0.0),
                                is_wall: false,
                                is_water: false,
                                mountain_peak: 0.0,
                            },
                            TerrainMeshStyle::Mountain => {
                                let default_peak = def
                                    .map(|d| d.height)
                                    .filter(|h| *h > 0.0)
                                    .unwrap_or(DEFAULT_MOUNTAIN_PEAK_HEIGHT);
                                let peak = tile.visual.height.unwrap_or(default_peak).max(0.0);
                                TileHeightSpec {
                                    base_elevation: 0.0,
                                    is_wall: false,
                                    is_water: false,
                                    mountain_peak: peak,
                                }
                            }
                        }
                    }
                } else {
                    TileHeightSpec {
                        base_elevation: 0.0,
                        is_wall: false,
                        is_water: false,
                        mountain_peak: 0.0,
                    }
                };
                tile_specs.push(spec);
            }
        }

        let seed = map.id as u32;
        let outdoor_fbm = Fbm::<Perlin>::new(seed)
            .set_octaves(3)
            .set_frequency(OUTDOOR_RELIEF_FREQUENCY);
        let ridge_fbm = Fbm::<Perlin>::new(seed.wrapping_add(MOUNTAIN_RIDGE_SEED_OFFSET))
            .set_octaves(3)
            .set_frequency(MOUNTAIN_RIDGE_FREQUENCY);
        let detail_fbm = Fbm::<Perlin>::new(seed.wrapping_add(MOUNTAIN_DETAIL_SEED_OFFSET))
            .set_octaves(2)
            .set_frequency(MOUNTAIN_DETAIL_FREQUENCY);
        let warp_fbm = Fbm::<Perlin>::new(seed.wrapping_add(MOUNTAIN_DOMAIN_WARP_SEED_OFFSET))
            .set_octaves(2)
            .set_frequency(MOUNTAIN_DOMAIN_WARP_FREQUENCY);

        let inv_subdiv = 1.0_f32 / subdivisions as f32;
        let max_tx = (map_w - 1) as f32;
        let max_tz = (map_h - 1) as f32;

        let mut heights = Vec::with_capacity(grid_cols * grid_rows);

        for gz in 0..grid_rows {
            let tz_min = gz.saturating_sub(1) / subdiv_usize;
            let tz_max = (gz / subdiv_usize).min(map_h - 1);
            let wz = gz as f32 * inv_subdiv;

            for gx in 0..grid_cols {
                let tx_min = gx.saturating_sub(1) / subdiv_usize;
                let tx_max = (gx / subdiv_usize).min(map_w - 1);

                let mut is_wall_pinned = false;
                let mut is_water_incident = false;
                for tz in tz_min..=tz_max {
                    for tx in tx_min..=tx_max {
                        let spec = tile_specs[tz * map_w + tx];
                        if spec.is_wall {
                            is_wall_pinned = true;
                        }
                        if spec.is_water {
                            is_water_incident = true;
                        }
                    }
                }

                if is_wall_pinned {
                    heights.push(0.0);
                    continue;
                }

                let wx = gx as f32 * inv_subdiv;
                let wall_blend = wall_blend_factor(&tile_specs, map_w, map_h, wx, wz);

                // Bilinearly blend the 4 surrounding tile centers for base elevation.
                let fx = (wx - 0.5).clamp(0.0, max_tx);
                let fz = (wz - 0.5).clamp(0.0, max_tz);
                let x0 = fx.floor() as usize;
                let z0 = fz.floor() as usize;
                let x1 = (x0 + 1).min(map_w - 1);
                let z1 = (z0 + 1).min(map_h - 1);
                let ux = fx - x0 as f32;
                let uz = fz - z0 as f32;

                let b00 = tile_specs[z0 * map_w + x0].base_elevation;
                let b10 = tile_specs[z0 * map_w + x1].base_elevation;
                let b01 = tile_specs[z1 * map_w + x0].base_elevation;
                let b11 = tile_specs[z1 * map_w + x1].base_elevation;
                let base_h = bilerp(b00, b10, b01, b11, ux, uz);

                // Smooth, ridge-merging mountain massifs from nearby Mountain tiles.
                let m_tx_min = tx_min.saturating_sub(MOUNTAIN_SEARCH_RADIUS_TILES);
                let m_tx_max = (tx_max + MOUNTAIN_SEARCH_RADIUS_TILES).min(map_w - 1);
                let m_tz_min = tz_min.saturating_sub(MOUNTAIN_SEARCH_RADIUS_TILES);
                let m_tz_max = (tz_max + MOUNTAIN_SEARCH_RADIUS_TILES).min(map_h - 1);

                let mut mountain_h = 0.0_f32;
                let mut blend_peak = 0.0_f32;
                let mut warped: Option<(f32, f32)> = None;
                for mz in m_tz_min..=m_tz_max {
                    for mx in m_tx_min..=m_tx_max {
                        let peak = tile_specs[mz * map_w + mx].mountain_peak;
                        let foothill = mountain_foothill_height(peak);
                        if foothill <= 0.0 {
                            continue;
                        }
                        let radius = mountain_falloff_radius(peak);
                        let raw_dx = wx - (mx as f32 + 0.5);
                        let raw_dz = wz - (mz as f32 + 0.5);
                        let raw_dist = (raw_dx * raw_dx + raw_dz * raw_dz).sqrt();
                        if raw_dist >= radius {
                            continue;
                        }
                        let (sx, sz) = *warped.get_or_insert_with(|| {
                            let sample = [wx as f64, wz as f64];
                            let offset_sample = [
                                wx as f64 + MOUNTAIN_DOMAIN_WARP_AXIS_OFFSET,
                                wz as f64 - MOUNTAIN_DOMAIN_WARP_AXIS_OFFSET,
                            ];
                            let warp_x = (warp_fbm.get(sample) as f32).clamp(-1.0, 1.0)
                                * MOUNTAIN_DOMAIN_WARP_AMPLITUDE;
                            let warp_z = (warp_fbm.get(offset_sample) as f32).clamp(-1.0, 1.0)
                                * MOUNTAIN_DOMAIN_WARP_AMPLITUDE;
                            (wx + warp_x, wz + warp_z)
                        });
                        let dx = sx - (mx as f32 + 0.5);
                        let dz = sz - (mz as f32 + 0.5);
                        let warped_dist = (dx * dx + dz * dz).sqrt();
                        // Fade the warp out toward the falloff radius so lift
                        // never extends beyond `radius` from the tile center.
                        let fade =
                            ((radius - raw_dist) / MOUNTAIN_DOMAIN_WARP_FADE_BAND).clamp(0.0, 1.0);
                        let dist = raw_dist + (warped_dist - raw_dist) * fade;
                        let w = mountain_falloff(dist, peak);
                        if w > 0.0 {
                            blend_peak = blend_peak.max(foothill);
                            mountain_h = smooth_max(
                                mountain_h,
                                foothill * w,
                                MOUNTAIN_RIDGE_BLEND_RATIO * blend_peak,
                            );
                        }
                    }
                }

                // Smooth-max overshoot must not exceed the tallest foothill.
                let mountain_h = mountain_h.min(blend_peak);
                let mountain_total = if mountain_h > 0.0 {
                    let sample = [wx as f64, wz as f64];
                    let ridge = (ridge_fbm.get(sample) as f32).clamp(-1.0, 1.0);
                    let detail = (detail_fbm.get(sample) as f32).clamp(-1.0, 1.0);
                    mountain_h
                        + mountain_h * MOUNTAIN_RIDGE_AMPLITUDE_RATIO * ridge
                        + mountain_h * MOUNTAIN_DETAIL_AMPLITUDE_RATIO * detail
                } else {
                    0.0
                };

                // Deterministic outdoor micro-relief on walkable non-water terrain.
                let relief = if map.is_outdoor && !is_water_incident {
                    let n = (outdoor_fbm.get([wx as f64, wz as f64]) as f32).clamp(-1.0, 1.0);
                    n * OUTDOOR_RELIEF_AMPLITUDE
                } else {
                    0.0
                };

                let mut final_h = (base_h + mountain_total + relief) * wall_blend;
                if is_water_incident {
                    final_h = final_h.min(0.0);
                }

                heights.push(final_h);
            }
        }

        Self {
            map_id: map.id,
            map_width: map.width,
            map_height: map.height,
            subdivisions,
            grid_cols,
            grid_rows,
            heights,
        }
    }

    /// Returns the stored elevation at sub-grid vertex `(gx, gz)`.
    ///
    /// Indices exceeding grid bounds are clamped to the nearest boundary vertex.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::terrain_height::TerrainHeightField;
    ///
    /// let field = TerrainHeightField::default();
    /// assert_eq!(field.vertex_height(0, 0), 0.0);
    /// assert_eq!(field.vertex_height(99, 99), 0.0);
    /// ```
    pub fn vertex_height(&self, gx: usize, gz: usize) -> f32 {
        if self.heights.is_empty() || self.grid_cols == 0 || self.grid_rows == 0 {
            return 0.0;
        }
        let cx = gx.min(self.grid_cols - 1);
        let cz = gz.min(self.grid_rows - 1);
        self.heights[cz * self.grid_cols + cx]
    }

    /// Bilinearly samples terrain elevation at world-space `(world_x, world_z)`.
    ///
    /// Coordinates outside `[0.0, map_width] x [0.0, map_height]` are clamped
    /// to the map boundary.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::terrain_height::TerrainHeightField;
    ///
    /// let field = TerrainHeightField::default();
    /// assert_eq!(field.sample(0.5, 0.5), 0.0);
    /// ```
    pub fn sample(&self, world_x: f32, world_z: f32) -> f32 {
        if self.heights.is_empty() || self.grid_cols == 0 || self.grid_rows == 0 {
            return 0.0;
        }

        let clamped_x = world_x.clamp(0.0, self.map_width as f32);
        let clamped_z = world_z.clamp(0.0, self.map_height as f32);

        let fx = clamped_x * self.subdivisions as f32;
        let fz = clamped_z * self.subdivisions as f32;

        let gx0 = (fx.floor() as usize).min(self.grid_cols - 1);
        let gz0 = (fz.floor() as usize).min(self.grid_rows - 1);
        let gx1 = (gx0 + 1).min(self.grid_cols - 1);
        let gz1 = (gz0 + 1).min(self.grid_rows - 1);

        let tx = (fx - gx0 as f32).clamp(0.0, 1.0);
        let tz = (fz - gz0 as f32).clamp(0.0, 1.0);

        let h00 = self.vertex_height(gx0, gz0);
        let h10 = self.vertex_height(gx1, gz0);
        let h01 = self.vertex_height(gx0, gz1);
        let h11 = self.vertex_height(gx1, gz1);

        bilerp(h00, h10, h01, h11, tx, tz)
    }

    /// Computes the unit surface normal at world-space `(world_x, world_z)` via
    /// central finite differences with step `1.0 / subdivisions`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::terrain_height::TerrainHeightField;
    /// use bevy::prelude::Vec3;
    ///
    /// let field = TerrainHeightField::default();
    /// assert!((field.sample_normal(0.5, 0.5) - Vec3::Y).length() < 1e-5);
    /// ```
    pub fn sample_normal(&self, world_x: f32, world_z: f32) -> Vec3 {
        let delta = 1.0 / self.subdivisions.max(1) as f32;
        let max_x = self.map_width as f32;
        let max_z = self.map_height as f32;

        let x_lo = (world_x - delta).clamp(0.0, max_x);
        let x_hi = (world_x + delta).clamp(0.0, max_x);
        let z_lo = (world_z - delta).clamp(0.0, max_z);
        let z_hi = (world_z + delta).clamp(0.0, max_z);

        let dh_dx = if x_hi > x_lo {
            (self.sample(x_hi, world_z) - self.sample(x_lo, world_z)) / (x_hi - x_lo)
        } else {
            0.0
        };

        let dh_dz = if z_hi > z_lo {
            (self.sample(world_x, z_hi) - self.sample(world_x, z_lo)) / (z_hi - z_lo)
        } else {
            0.0
        };

        Vec3::new(-dh_dx, 1.0, -dh_dz).normalize_or(Vec3::Y)
    }
}

/// Computes a quaternion that rotates [`Vec3::Y`] toward `surface_normal` while
/// capping the tilt angle at `max_tilt_radians`.
///
/// Returns [`Quat::IDENTITY`] when `surface_normal` is already vertical,
/// degenerate, or when `max_tilt_radians <= 0.0`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::terrain_height::{
///     clamped_surface_tilt_quat, MAX_VEGETATION_TILT_RADIANS,
/// };
/// use bevy::prelude::Vec3;
///
/// let steep = Vec3::new(60.0_f32.to_radians().sin(), 60.0_f32.to_radians().cos(), 0.0);
/// let q = clamped_surface_tilt_quat(steep, MAX_VEGETATION_TILT_RADIANS);
/// let tilted_up = q * Vec3::Y;
/// let angle_deg = tilted_up.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees();
/// assert!((angle_deg - 20.0).abs() < 0.05);
/// ```
pub fn clamped_surface_tilt_quat(surface_normal: Vec3, max_tilt_radians: f32) -> Quat {
    let raw_tilt = Quat::from_rotation_arc(Vec3::Y, surface_normal.normalize_or(Vec3::Y));
    let (axis, angle) = raw_tilt.to_axis_angle();
    let clamped_angle = angle.min(max_tilt_radians.max(0.0));
    if clamped_angle <= 1e-6 || axis.length_squared() <= 1e-6 {
        Quat::IDENTITY
    } else {
        Quat::from_axis_angle(axis.normalize(), clamped_angle)
    }
}

/// Computes the unit surface normal tilted from [`Vec3::Y`] toward
/// `surface_normal` by at most `max_tilt_radians`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::terrain_height::{
///     clamped_surface_normal, MAX_TREE_TILT_RADIANS,
/// };
/// use bevy::prelude::Vec3;
///
/// let steep = Vec3::new(45.0_f32.to_radians().sin(), 45.0_f32.to_radians().cos(), 0.0);
/// let normal = clamped_surface_normal(steep, MAX_TREE_TILT_RADIANS);
/// let angle_deg = normal.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees();
/// assert!((angle_deg - 8.0).abs() < 0.05);
/// ```
pub fn clamped_surface_normal(surface_normal: Vec3, max_tilt_radians: f32) -> Vec3 {
    (clamped_surface_tilt_quat(surface_normal, max_tilt_radians) * Vec3::Y).normalize_or(Vec3::Y)
}

/// Bilinear interpolation across four corner samples.
#[inline]
fn bilerp(v00: f32, v10: f32, v01: f32, v11: f32, tx: f32, tz: f32) -> f32 {
    let top = v00 + (v10 - v00) * tx;
    let bottom = v01 + (v11 - v01) * tx;
    top + (bottom - top) * tz
}

/// Returns the terrain foothill height for a mountain tile with `peak` height.
///
/// Equals `(peak * 0.18).min(`[`MOUNTAIN_FOOTHILL_MAX_HEIGHT`]`)`, or `0.0` for
/// non-positive peaks.
#[inline]
fn mountain_foothill_height(peak: f32) -> f32 {
    (peak.max(0.0) * MOUNTAIN_FOOTHILL_PEAK_RATIO).min(MOUNTAIN_FOOTHILL_MAX_HEIGHT)
}

/// Returns the `0.0..=1.0` wall-proximity blend factor for a vertex at `(wx, wz)`.
///
/// `0.0` on or adjacent to a wall tile rect, rising with a smoothstep to `1.0`
/// at [`WALL_BLEND_RADIUS`] tiles from the nearest wall tile.
fn wall_blend_factor(
    tile_specs: &[TileHeightSpec],
    map_w: usize,
    map_h: usize,
    wx: f32,
    wz: f32,
) -> f32 {
    let tx_lo = ((wx - WALL_BLEND_RADIUS).floor().max(0.0) as usize).min(map_w - 1);
    let tx_hi = ((wx + WALL_BLEND_RADIUS).floor().max(0.0) as usize).min(map_w - 1);
    let tz_lo = ((wz - WALL_BLEND_RADIUS).floor().max(0.0) as usize).min(map_h - 1);
    let tz_hi = ((wz + WALL_BLEND_RADIUS).floor().max(0.0) as usize).min(map_h - 1);

    let mut min_dist = WALL_BLEND_RADIUS;
    for tz in tz_lo..=tz_hi {
        for tx in tx_lo..=tx_hi {
            if !tile_specs[tz * map_w + tx].is_wall {
                continue;
            }
            let dx = (tx as f32 - wx).max(wx - (tx as f32 + 1.0)).max(0.0);
            let dz = (tz as f32 - wz).max(wz - (tz as f32 + 1.0)).max(0.0);
            min_dist = min_dist.min((dx * dx + dz * dz).sqrt());
        }
    }

    let t = (min_dist / WALL_BLEND_RADIUS).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Returns the radial falloff radius in tile units for a mountain of `peak` height.
///
/// Taller peaks get slightly broader bases, always within
/// `MOUNTAIN_FALLOFF_RADIUS_BASE..=`[`MOUNTAIN_FALLOFF_RADIUS_MAX`].
#[inline]
fn mountain_falloff_radius(peak: f32) -> f32 {
    (MOUNTAIN_FALLOFF_RADIUS_BASE + peak.max(0.0) * MOUNTAIN_FALLOFF_RADIUS_PER_HEIGHT)
        .min(MOUNTAIN_FALLOFF_RADIUS_MAX)
}

/// Normalized mountain massif weight at `dist` tiles from a mountain center.
///
/// Returns `1.0` inside the summit plateau and smoothly falls to `0.0` at
/// [`mountain_falloff_radius`] for the given `peak`.
#[inline]
fn mountain_falloff(dist: f32, peak: f32) -> f32 {
    let radius = mountain_falloff_radius(peak);
    smooth_peak(
        (dist - MOUNTAIN_SUMMIT_PLATEAU_RADIUS).max(0.0),
        radius - MOUNTAIN_SUMMIT_PLATEAU_RADIUS,
    )
}

/// Polynomial smooth maximum of `a` and `b` with blend width `k`.
///
/// Equals `a.max(b)` when the inputs differ by more than `k`, and rises
/// smoothly above it (by at most `k / 4`) when they are close, filling saddles
/// between overlapping mountain falloffs.
#[inline]
fn smooth_max(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.max(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.max(b) + h * h * k * 0.25
}

/// Smooth cubic peak falloff returning `1.0` at `dist == 0.0` and `0.0` for `dist >= radius`.
#[inline]
fn smooth_peak(dist: f32, radius: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    let t = (1.0 - dist / radius).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::world::terrain::{
        TERRAIN_FOREST, TERRAIN_GROUND, TERRAIN_MOUNTAIN, TERRAIN_WATER, builtin_terrain_db,
    };

    #[test]
    fn test_terrain_height_field_from_map_deterministic_across_runs() {
        let mut map = Map::new(
            7,
            "Outdoor".to_string(),
            "Determinism test".to_string(),
            8,
            8,
        );
        map.is_outdoor = true;
        if let Some(tile) = map.get_tile_mut(Position::new(3, 3)) {
            tile.terrain = TERRAIN_MOUNTAIN;
        }
        if let Some(tile) = map.get_tile_mut(Position::new(5, 5)) {
            tile.terrain = TERRAIN_WATER;
        }
        let db = builtin_terrain_db();

        let first = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);
        let second = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);

        assert_eq!(first.heights.len(), second.heights.len());
        let first_bytes: Vec<u32> = first.heights.iter().map(|h| h.to_bits()).collect();
        let second_bytes: Vec<u32> = second.heights.iter().map(|h| h.to_bits()).collect();
        assert_eq!(first_bytes, second_bytes);
    }

    #[test]
    fn test_terrain_height_field_indoor_and_forest_flat_stay_at_ground_zero() {
        let db = builtin_terrain_db();
        let mut indoor_map = Map::new(
            1,
            "Indoor Forest Test".to_string(),
            "Flat floor".to_string(),
            6,
            6,
        );
        indoor_map.is_outdoor = false;

        for z in 0..6 {
            for x in 0..6 {
                if let Some(tile) = indoor_map.get_tile_mut(Position::new(x, z)) {
                    tile.terrain = if (x + z) % 2 == 0 {
                        TERRAIN_GROUND
                    } else {
                        TERRAIN_FOREST
                    };
                }
            }
        }

        let indoor_field =
            TerrainHeightField::from_map(&indoor_map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);
        for &h in &indoor_field.heights {
            assert_eq!(
                h, 0.0,
                "Indoor TERRAIN_GROUND and TERRAIN_FOREST must stay at 0.0"
            );
        }

        let mut outdoor_map = indoor_map;
        outdoor_map.is_outdoor = true;
        let outdoor_field =
            TerrainHeightField::from_map(&outdoor_map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);
        for &h in &outdoor_field.heights {
            assert!(
                (-OUTDOOR_RELIEF_AMPLITUDE..=OUTDOOR_RELIEF_AMPLITUDE).contains(&h),
                "Outdoor TERRAIN_FOREST height {h} exceeded [-0.15, 0.15] (must not use legacy height 2.2)"
            );
        }
    }

    #[test]
    fn test_terrain_height_field_wall_tiles_pin_vertices_to_zero() {
        let db = builtin_terrain_db();
        let mut map = Map::new(
            3,
            "Walls".to_string(),
            "Wall pinning test".to_string(),
            8,
            8,
        );
        map.is_outdoor = true;

        let wall_positions = [
            (Position::new(2, 2), WallType::Normal, Some(3.5_f32)),
            (Position::new(4, 2), WallType::Torch, None),
            (Position::new(6, 2), WallType::Door, None),
        ];

        for &(pos, wall_type, height_opt) in &wall_positions {
            if let Some(tile) = map.get_tile_mut(pos) {
                tile.wall_type = wall_type;
                tile.visual.height = height_opt;
            }
        }

        let subdiv = DEFAULT_TERRAIN_SUBDIVISIONS;
        let field = TerrainHeightField::from_map(&map, &db, subdiv);
        let s = subdiv as usize;

        for &(pos, wall_type, _) in &wall_positions {
            let tx = pos.x as usize;
            let tz = pos.y as usize;
            for gz in (tz * s)..=((tz + 1) * s) {
                for gx in (tx * s)..=((tx + 1) * s) {
                    assert_eq!(
                        field.vertex_height(gx, gz),
                        0.0,
                        "Vertex ({gx}, {gz}) on {wall_type:?} tile ({tx}, {tz}) must be pinned to 0.0"
                    );
                }
            }
        }
    }

    #[test]
    fn test_terrain_height_field_mountain_peak_and_water_bed() {
        let db = builtin_terrain_db();
        let mut map = Map::new(
            4,
            "Relief".to_string(),
            "Mountain and water test".to_string(),
            10,
            10,
        );
        map.is_outdoor = false;

        if let Some(tile) = map.get_tile_mut(Position::new(2, 2)) {
            tile.terrain = TERRAIN_MOUNTAIN;
        }
        if let Some(tile) = map.get_tile_mut(Position::new(7, 2)) {
            tile.terrain = TERRAIN_WATER;
        }

        let field = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);

        let mountain_center_h = field.sample(2.5, 2.5);
        assert!(
            (0.4..=0.65).contains(&mountain_center_h),
            "Expected TERRAIN_MOUNTAIN foothill center in 0.4..=0.65, got {mountain_center_h}"
        );

        let water_center_h = field.sample(7.5, 2.5);
        assert!(
            water_center_h < -0.05,
            "Expected TERRAIN_WATER center < -0.05, got {water_center_h}"
        );

        let flat_normal = field.sample_normal(5.5, 7.5);
        assert!(
            (flat_normal - Vec3::Y).length() < 1e-5,
            "Expected flat region normal Vec3::Y, got {flat_normal:?}"
        );
    }

    #[test]
    fn test_terrain_height_field_adjacent_mountains_merge_into_ridge() {
        let db = builtin_terrain_db();
        let mut map = Map::new(
            5,
            "Ridge".to_string(),
            "Adjacent mountain ridge test".to_string(),
            10,
            10,
        );
        map.is_outdoor = false;

        let peak = 2.0_f32;
        for x in [3, 4] {
            if let Some(tile) = map.get_tile_mut(Position::new(x, 3)) {
                tile.terrain = TERRAIN_MOUNTAIN;
                tile.visual.height = Some(peak);
            }
        }

        let field = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);

        // The saddle midway between the two mountain centers must be filled
        // above a single mountain's falloff so adjacent foothills form a ridge.
        let foothill = mountain_foothill_height(peak);
        let solo_saddle = foothill * mountain_falloff(0.5, peak);
        let saddle_h = field.sample(4.0, 3.5);
        assert!(
            saddle_h > 0.7 * solo_saddle,
            "Expected ridge saddle > {} between adjacent mountains, got {saddle_h}",
            0.7 * solo_saddle
        );
        let left_h = field.sample(3.5, 3.5);
        let right_h = field.sample(4.5, 3.5);
        assert!(left_h > 0.7 * foothill && right_h > 0.7 * foothill);
    }

    #[test]
    fn test_terrain_height_field_tall_mountain_flank_slope_is_bounded() {
        let db = builtin_terrain_db();
        let mut map = Map::new(
            6,
            "Spire".to_string(),
            "Tall isolated mountain slope test".to_string(),
            12,
            12,
        );
        map.is_outdoor = false;

        let peak = 5.0_f32;
        if let Some(tile) = map.get_tile_mut(Position::new(6, 6)) {
            tile.terrain = TERRAIN_MOUNTAIN;
            tile.visual.height = Some(peak);
        }

        let subdiv = DEFAULT_TERRAIN_SUBDIVISIONS;
        let field = TerrainHeightField::from_map(&map, &db, subdiv);
        let spacing = 1.0 / subdiv as f32;

        assert!(
            field.sample(6.5, 6.5) > 0.7 * mountain_foothill_height(peak),
            "Tall mountain summit must still reach most of its foothill height"
        );

        let mut max_slope = 0.0_f32;
        for gz in 0..field.grid_rows {
            for gx in 0..field.grid_cols - 1 {
                let dh = (field.vertex_height(gx + 1, gz) - field.vertex_height(gx, gz)).abs();
                max_slope = max_slope.max(dh / spacing);
            }
        }
        for gz in 0..field.grid_rows - 1 {
            for gx in 0..field.grid_cols {
                let dh = (field.vertex_height(gx, gz + 1) - field.vertex_height(gx, gz)).abs();
                max_slope = max_slope.max(dh / spacing);
            }
        }

        assert!(
            max_slope < 1.5,
            "Expected bounded mountain foothill slope < 1.5, got {max_slope}"
        );
    }

    #[test]
    fn test_option_m1_mountain_foothill_keeps_walkable_neighbors_gentle_and_blends_walls() {
        let db = builtin_terrain_db();
        let mut map = Map::new(
            8,
            "M1".to_string(),
            "Option M1 foothill test".to_string(),
            14,
            14,
        );
        map.is_outdoor = false;

        // Tall isolated mountain, an adjacent pair, and a mountain beside a wall.
        let mountains = [(3, 3), (9, 3), (10, 3), (6, 10)];
        for &(x, z) in &mountains {
            if let Some(tile) = map.get_tile_mut(Position::new(x, z)) {
                tile.terrain = TERRAIN_MOUNTAIN;
                tile.visual.height = Some(8.0);
            }
        }
        let wall: (usize, usize) = (7, 10);
        if let Some(tile) = map.get_tile_mut(Position::new(wall.0 as i32, wall.1 as i32)) {
            tile.wall_type = WallType::Normal;
        }

        let subdiv = DEFAULT_TERRAIN_SUBDIVISIONS;
        let field = TerrainHeightField::from_map(&map, &db, subdiv);
        let s = subdiv as usize;
        let spacing = 1.0 / subdiv as f32;

        let mut max_height = 0.0_f32;
        for gz in 0..field.grid_rows {
            for gx in 0..field.grid_cols {
                let h = field.vertex_height(gx, gz);
                max_height = max_height.max(h);
                let (wx, wz) = (gx as f32 * spacing, gz as f32 * spacing);
                let nearest = mountains
                    .iter()
                    .map(|&(mx, mz)| {
                        let dx = wx - (mx as f32 + 0.5);
                        let dz = wz - (mz as f32 + 0.5);
                        (dx * dx + dz * dz).sqrt()
                    })
                    .fold(f32::MAX, f32::min);
                if nearest > MOUNTAIN_FALLOFF_RADIUS_MAX + 1e-4 {
                    assert_eq!(
                        h, 0.0,
                        "Vertex ({gx}, {gz}) beyond {MOUNTAIN_FALLOFF_RADIUS_MAX} tiles got mountain bleed {h}"
                    );
                }
            }
        }
        assert!(
            max_height > 0.4 && max_height <= 0.65,
            "Foothill max height must be in 0.4..=0.65, got {max_height}"
        );

        // Wall vertices stay exactly 0.0 and transitions have bounded slope.
        for gz in (wall.1 * s)..=((wall.1 + 1) * s) {
            for gx in (wall.0 * s)..=((wall.0 + 1) * s) {
                assert_eq!(field.vertex_height(gx, gz), 0.0);
            }
        }
        let mut max_slope = 0.0_f32;
        for gz in 0..field.grid_rows - 1 {
            for gx in 0..field.grid_cols - 1 {
                let h = field.vertex_height(gx, gz);
                for (nx, nz) in [(gx + 1, gz), (gx, gz + 1)] {
                    max_slope = max_slope.max((field.vertex_height(nx, nz) - h).abs() / spacing);
                }
            }
        }
        assert!(
            max_slope < 2.5,
            "Expected bounded wall-transition slope < 2.5, got {max_slope}"
        );
        // The vertex just outside the wall blend radius is not forced to zero.
        let near_wall = field.vertex_height(wall.0 * s - 1, wall.1 * s + s / 2);
        assert!(near_wall > 0.0 && near_wall < 0.65);
    }

    #[test]
    fn test_smooth_max_matches_max_when_far_apart_and_fills_when_close() {
        assert_eq!(smooth_max(3.0, 0.5, 0.8), 3.0);
        assert_eq!(smooth_max(1.0, 2.0, 0.0), 2.0);
        let blended = smooth_max(1.0, 1.0, 0.8);
        assert!((blended - 1.2).abs() < 1e-6, "got {blended}");
    }

    #[test]
    fn test_mountain_falloff_radius_scales_with_peak_and_is_capped() {
        assert!(mountain_falloff_radius(5.0) > mountain_falloff_radius(2.0));
        assert_eq!(mountain_falloff_radius(100.0), MOUNTAIN_FALLOFF_RADIUS_MAX);
        assert_eq!(mountain_falloff_radius(0.0), MOUNTAIN_FALLOFF_RADIUS_BASE);
        assert_eq!(MOUNTAIN_FALLOFF_RADIUS_MAX, 0.72);
        assert!(MOUNTAIN_FALLOFF_RADIUS_MAX <= MOUNTAIN_SEARCH_RADIUS_TILES as f32);
        assert_eq!(mountain_falloff(0.0, 3.0), 1.0);
        assert_eq!(mountain_falloff(mountain_falloff_radius(3.0), 3.0), 0.0);
    }

    #[test]
    fn test_clamped_surface_tilt_quat_caps_steep_slope_at_max_angle() {
        let cliff_rad = 60.0_f32.to_radians();
        let cliff_normal = Vec3::new(cliff_rad.sin(), cliff_rad.cos(), 0.0);
        let max_tilt = 20.0_f32.to_radians();

        let tilt_quat = clamped_surface_tilt_quat(cliff_normal, max_tilt);
        let tilted_up = tilt_quat * Vec3::Y;
        let angle_deg = tilted_up.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees();

        assert!(
            (angle_deg - 20.0).abs() <= 0.05,
            "Expected 60-deg cliff tilt to cap at 20.0 +/- 0.05 deg, got {angle_deg}"
        );
        assert!(
            tilted_up.x > 0.0,
            "Expected tilted up vector to lean in the downslope (+X) direction, got {tilted_up:?}"
        );
        assert!(
            tilted_up.z.abs() < 1e-5,
            "Expected tilted up vector Z component near 0, got {}",
            tilted_up.z
        );

        let clamped_normal = clamped_surface_normal(cliff_normal, max_tilt);
        assert!(
            (clamped_normal - tilted_up.normalize()).length() < 1e-5,
            "clamped_surface_normal ({clamped_normal:?}) must match rotated Vec3::Y ({tilted_up:?})"
        );

        // Verify gentle slopes below the cap are preserved without clamping.
        let gentle_rad = 5.0_f32.to_radians();
        let gentle_normal = Vec3::new(gentle_rad.sin(), gentle_rad.cos(), 0.0);
        let gentle_clamped = clamped_surface_normal(gentle_normal, max_tilt);
        assert!(
            (gentle_clamped - gentle_normal).length() < 1e-5,
            "Gentle 5-deg normal should be preserved unclamped"
        );

        // Verify zero max tilt and degenerate normals produce upright identity.
        assert_eq!(clamped_surface_tilt_quat(cliff_normal, 0.0), Quat::IDENTITY);
        assert_eq!(clamped_surface_normal(cliff_normal, 0.0), Vec3::Y);
        assert_eq!(
            clamped_surface_tilt_quat(Vec3::ZERO, max_tilt),
            Quat::IDENTITY
        );
        assert_eq!(clamped_surface_normal(Vec3::ZERO, max_tilt), Vec3::Y);

        // Verify MAX_TREE_TILT_RADIANS caps steep slopes at 8 degrees.
        let tree_normal = clamped_surface_normal(cliff_normal, MAX_TREE_TILT_RADIANS);
        let tree_angle_deg = tree_normal
            .dot(Vec3::Y)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        assert!(
            (tree_angle_deg - 8.0).abs() <= 0.05,
            "Expected tree tilt to cap at 8.0 +/- 0.05 deg, got {tree_angle_deg}"
        );
    }
}
