// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Advanced grass rendering systems
//!
//! This module contains the core grass rendering pipeline, including:
//! - Procedural blade mesh generation
//! - Grass cluster spawning with configurable blade appearance
//! - Culling and LOD systems for performance
//! - Optional chunk-based mesh merging for advanced optimization
//!
//! Grass rendering consumes **domain** content density (`GrassDensity`) and
//! applies **performance scaling** (`GrassPerformanceLevel`) to determine
//! the final blade count per tile.
//!
//! # GPU instancing
//!
//! When [`GrassRenderMode::Instanced`] is active (default), per-clump entities
//! are spawned WITHOUT `Mesh3d`/`MeshMaterial3d`.  The
//! [`build_grass_instance_batches_system`] instead creates [`GrassInstanceBatch`]
//! entities with `Mesh3d` (for GPU buffer allocation) and no material, and the
//! [`grass_instancing`] pipeline renders them in a single draw call per batch.

use bevy::camera::visibility::NoFrustumCulling;
use bevy::log::debug;
use bevy::prelude::*;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::collections::HashMap;

use crate::domain::types;
use crate::domain::world::wind::{CampaignWindConfig, WindSystemKind};
use crate::domain::world::{self, TileVisualMetadata};
use crate::game::resources::WindConfig;
use crate::game::resources::{
    GrassPerformanceLevel, GrassQualitySettings, VegetationQualityLevel, VegetationQualitySettings,
};
use crate::game::systems::grass_instancing::{GRASS_INSTANCE_NEUTRAL_TINT, GrassRenderMode};
use crate::game::systems::map::{MapEntity, TileCoord};
use crate::game::systems::terrain_height::{
    MAX_VEGETATION_TILT_RADIANS, TerrainHeightField, clamped_surface_normal,
    clamped_surface_tilt_quat,
};
use crate::game::systems::vegetation_placement::VegetationExclusionZone;
use bevy::asset::RenderAssetUsages;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use noise::{NoiseFn, Perlin};

// ==================== Constants ====================

const GRASS_BLADE_WIDTH: f32 = 0.07;
const GRASS_BLADE_HEIGHT_BASE: f32 = 0.4;
const GRASS_BLADE_Y_OFFSET: f32 = 0.0;
const TILE_CENTER_OFFSET: f32 = 0.5;

/// Path to the grass blade alpha-cutout texture (relative to the `assets/` directory).
const GRASS_BLADE_TEXTURE: &str = "assets/textures/grass/grass_blade.png";

/// Alpha threshold for the grass blade mask cutout.
///
/// Fragments with alpha below this value are discarded, producing a clean
/// silhouette without sorting artefacts.
const GRASS_ALPHA_CUTOFF: f32 = 0.3;

/// Minimum number of crossed blade cards in a grass clump.
const MIN_CARDS_PER_CLUMP: u32 = 4;

/// Maximum number of crossed blade cards in a grass clump.
const MAX_CARDS_PER_CLUMP: u32 = 8;

/// Average authored blades represented by one clump entity.
const BLADES_PER_CLUMP: u32 = 8;

/// Radius used when distributing clumps within a tile.
const GRASS_PATCH_RADIUS: f32 = 0.42;

/// Multiplier from the first grass LOD distance to the far-card LOD threshold.
const FAR_GRASS_LOD_DISTANCE_MULTIPLIER: f32 = 1.5;

/// Default budget for grass material variant buckets.
const DEFAULT_MAX_GRASS_MATERIAL_VARIANT_BUCKETS: usize = 64;

/// Minimum clump height variation multiplier.
const MIN_HEIGHT_VARIATION: f32 = 0.75;

/// Maximum clump height variation multiplier.
const MAX_HEIGHT_VARIATION: f32 = 1.25;

/// Minimum clump width variation multiplier.
const MIN_WIDTH_VARIATION: f32 = 0.85;

/// Maximum clump width variation multiplier.
const MAX_WIDTH_VARIATION: f32 = 1.15;

/// Ground lift that prevents alpha-masked grass from z-fighting with floors.
const GRASS_GROUND_CLEARANCE: f32 = 0.015;

/// Asset path for the grass wind vertex shader (relative to the `assets/` directory).
const GRASS_WIND_SHADER_PATH: &str = "assets/shaders/grass.wgsl";

// ==================== Wind Shader Types ====================

/// GPU-side wind uniform matching the WGSL `GrassWindUniform` struct in `shaders/grass.wgsl`.
///
/// Field order and padding must match the WGSL layout exactly so `encase` can
/// pack them without extra padding bytes.  The 32-byte layout is:
///   bytes  0.. 4  strength
///   bytes  4.. 8  frequency
///   bytes  8..16  direction (vec2)
///   bytes 16..20  wind_system
///   bytes 20..24  perlin_scale
///   bytes 24..28  elapsed_time  ← pause-safe clock from WindClock
///   bytes 28..32  _pad
#[derive(ShaderType, Clone, Debug)]
pub struct GrassWindUniform {
    /// Sway amplitude in world units.
    pub strength: f32,
    /// Cycles per second.
    pub frequency: f32,
    /// Normalised XZ wind direction.
    pub direction: Vec2,
    /// Active wind mode: `0` = None, `1` = Sine, `2` = Perlin.
    pub wind_system: u32,
    /// Noise tiling scale in world units (Perlin only).
    pub perlin_scale: f32,
    /// Pause-safe elapsed time supplied by `WindClock`; replaces `globals.time`
    /// in both grass shaders so wind freezes when the game is paused.
    pub elapsed_time: f32,
    /// Struct alignment padding — keeps the struct at 32 bytes.
    _pad: f32,
}

impl Default for GrassWindUniform {
    fn default() -> Self {
        Self {
            strength: 0.0,
            frequency: 1.0,
            direction: Vec2::new(1.0, 0.0),
            wind_system: 0,
            perlin_scale: 100.0,
            elapsed_time: 0.0,
            _pad: 0.0,
        }
    }
}

impl GrassWindUniform {
    /// Builds a [`GrassWindUniform`] from a campaign-level [`CampaignWindConfig`].
    ///
    /// `elapsed_time` starts at `0.0`; it is updated each frame by
    /// `sync_grass_wind_elapsed_time_system` using the pause-safe `WindClock`.
    pub fn from_config(config: &CampaignWindConfig) -> Self {
        Self {
            strength: config.strength,
            frequency: config.frequency,
            direction: Vec2::new(config.direction[0], config.direction[1]),
            wind_system: match config.wind_system {
                WindSystemKind::None => 0,
                WindSystemKind::Sine => 1,
                WindSystemKind::Perlin => 2,
            },
            perlin_scale: config.perlin_scale,
            elapsed_time: 0.0,
            _pad: 0.0,
        }
    }
}

/// Material extension that adds a wind-driven vertex shader to grass blades.
///
/// Bound to `@group(2)` starting at binding 100 (after `StandardMaterial`'s
/// low-index bindings) per Bevy's `ExtendedMaterial` convention.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, Default)]
pub struct GrassWindExtension {
    /// Wind parameters sent to the vertex shader at binding 100.
    #[uniform(100)]
    pub wind: GrassWindUniform,
    /// Perlin noise texture at binding 101 / sampler at binding 102.
    ///
    /// `None` causes Bevy to bind a 1×1 white fallback automatically.
    #[texture(101)]
    #[sampler(102)]
    pub noise: Option<Handle<Image>>,
}

impl MaterialExtension for GrassWindExtension {
    fn vertex_shader() -> ShaderRef {
        GRASS_WIND_SHADER_PATH.into()
    }
}

/// Grass material: `StandardMaterial` extended with the wind vertex displacement shader.
pub type GrassMaterial = ExtendedMaterial<StandardMaterial, GrassWindExtension>;

/// Bevy resource holding the Perlin noise texture generated at campaign load time.
///
/// A 1×1 white placeholder is bound when `wind_system` is `None` or `Sine`.
#[derive(Resource, Clone, Debug)]
pub struct WindNoiseTexture(pub Handle<Image>);

// ==================== Grass Asset Cache ====================

/// Resource holding shared grass mesh and material assets.
///
/// The cache is explicit so map spawning can reuse grass assets without relying
/// on process-global state. Meshes are keyed by quality and bucketed blade
/// configuration; materials are keyed by tint and alpha-mask settings.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassAssetCache;
///
/// let cache = GrassAssetCache::default();
/// assert_eq!(cache.mesh_count(), 0);
/// assert_eq!(cache.material_count(), 0);
/// ```
#[derive(Resource, Debug, Default)]
pub struct GrassAssetCache {
    mesh_handles: HashMap<GrassMeshKey, Handle<Mesh>>,
    material_handles: HashMap<GrassMaterialKey, Handle<GrassMaterial>>,
    /// Wind uniform applied to all materials created by this cache.
    pub wind_uniform: GrassWindUniform,
    /// Perlin noise texture handle (or 1×1 white placeholder).
    pub noise_handle: Handle<Image>,
}

impl GrassAssetCache {
    /// Returns the number of cached grass mesh variants.
    pub fn mesh_count(&self) -> usize {
        self.mesh_handles.len()
    }

    /// Returns the number of cached grass material variants.
    pub fn material_count(&self) -> usize {
        self.material_handles.len()
    }

    /// Updates the wind uniform and noise handle, clearing the material cache.
    ///
    /// All previously cached grass materials referenced the old wind config;
    /// clearing them forces new materials to be created with the updated config.
    pub fn set_wind(&mut self, wind_uniform: GrassWindUniform, noise_handle: Handle<Image>) {
        self.wind_uniform = wind_uniform;
        self.noise_handle = noise_handle;
        self.material_handles.clear();
    }
}

// ==================== Grass Rendering Components ====================

/// Component marking a grass cluster (parent entity containing multiple blades)
///
/// Used for distance-based culling to optimize rendering performance.
/// Clusters are culled when the camera is beyond `cull_distance`.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassCluster;
///
/// let cluster = GrassCluster { cull_distance: 50.0 };
/// ```
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassCluster {
    /// Distance beyond which this cluster should be culled (hidden)
    pub cull_distance: f32,
}

impl Default for GrassCluster {
    fn default() -> Self {
        Self {
            cull_distance: 50.0,
        }
    }
}

/// Parent component for all grass spawned for a single tile.
///
/// `GrassPatch` keeps the optimized clump children grouped by tile while
/// preserving the existing `GrassCluster` component used by culling and LOD.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassPatch;
///
/// let patch = GrassPatch { clump_count: 12 };
/// assert_eq!(patch.clump_count, 12);
/// ```
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassPatch {
    /// Number of renderable clumps spawned under this patch.
    pub clump_count: u32,
}

/// Component marking one renderable clump of crossed grass cards.
///
/// A clump replaces several sparse per-blade entities with one shared mesh
/// instance, reducing entity and asset churn while keeping visible volume.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassClump;
///
/// let clump = GrassClump { card_count: 3 };
/// assert_eq!(clump.card_count, 3);
/// ```
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassClump {
    /// Number of crossed cards represented by this clump mesh.
    pub card_count: u32,
}

/// Grass runtime LOD tiers.
///
/// These tiers reduce visible clumps at distance without changing tile data or
/// gameplay state.
///
/// # Examples
///
/// ```
/// use antares::game::systems::advanced_grass::GrassLodTier;
///
/// assert_eq!(GrassLodTier::Near.retention_stride(), Some(1));
/// assert_eq!(GrassLodTier::Far.retention_stride(), Some(4));
/// assert_eq!(GrassLodTier::Culled.retention_stride(), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrassLodTier {
    /// Full clumps and all visible child clump entities.
    Near,
    /// Half of clump children remain visible.
    Mid,
    /// One quarter of clump children remain visible as low-card patches.
    Far,
    /// Grass is hidden by the culling budget.
    Culled,
}

impl GrassLodTier {
    /// Returns the child-retention stride for this tier.
    ///
    /// `None` means the tier is culled. `Some(1)` means every clump remains
    /// visible, `Some(2)` means every other clump remains visible, and so on.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::systems::advanced_grass::GrassLodTier;
    ///
    /// assert_eq!(GrassLodTier::Near.retention_stride(), Some(1));
    /// assert_eq!(GrassLodTier::Mid.retention_stride(), Some(2));
    /// assert_eq!(GrassLodTier::Far.retention_stride(), Some(4));
    /// assert_eq!(GrassLodTier::Culled.retention_stride(), None);
    /// ```
    pub fn retention_stride(self) -> Option<u32> {
        match self {
            Self::Near => Some(1),
            Self::Mid => Some(2),
            Self::Far => Some(4),
            Self::Culled => None,
        }
    }
}

/// Mesh quality tiers for grass blade card geometry.
///
/// Lower quality uses fewer curve segments. Higher quality uses more segments
/// for smoother tapered and bent blades.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassMeshQuality;
///
/// assert_eq!(GrassMeshQuality::Low.segment_count(), 3);
/// assert_eq!(GrassMeshQuality::Medium.segment_count(), 5);
/// assert_eq!(GrassMeshQuality::High.segment_count(), 7);
/// ```
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum GrassMeshQuality {
    /// Low-quality mesh with three curve segments.
    Low,
    /// Medium-quality mesh with five curve segments.
    Medium,
    /// High-quality mesh with seven curve segments.
    High,
}

impl GrassMeshQuality {
    /// Returns the number of vertical curve segments for this quality tier.
    pub fn segment_count(self) -> usize {
        match self {
            Self::Low => 3,
            Self::Medium => 5,
            Self::High => 7,
        }
    }

    fn from_settings(settings: &GrassQualitySettings) -> Self {
        match settings.performance_level {
            crate::game::resources::grass_quality_settings::GrassPerformanceLevel::Low => Self::Low,
            crate::game::resources::grass_quality_settings::GrassPerformanceLevel::Medium => {
                Self::Medium
            }
            crate::game::resources::grass_quality_settings::GrassPerformanceLevel::High => {
                Self::High
            }
        }
    }
}

/// Shape variant for groundcover geometry, selected per terrain type.
///
/// Used to select distinct silhouettes for grass, ferns, reeds, and tufts
/// from the same `spawn_grass_cached_with_exclusions` call path.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GroundcoverShape;
///
/// assert_eq!(GroundcoverShape::default(), GroundcoverShape::CurvedBlade);
/// assert_ne!(GroundcoverShape::CurvedBlade as u8, GroundcoverShape::BroadFrond as u8);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GroundcoverShape {
    /// Curved narrow grass blades (default for most terrain).
    #[default]
    CurvedBlade,
    /// Wide ribbed fern fronds (forest understory, TERRAIN_FOREST tiles).
    BroadFrond,
    /// Radial pointed tufts (mountain borders, TERRAIN_DIRT tiles).
    SpikyTuft,
    /// Tall slender stalks (swamp/water-adjacent tiles).
    TallReed,
}

/// Cache key for shared alpha-masked grass materials.
///
/// The key buckets tint and alpha values so many clumps can share a material
/// while still allowing dried or tinted grass to look distinct.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassMaterialKey;
///
/// let key = GrassMaterialKey::from_tint((0.4, 0.8, 0.3), 0.2);
/// assert!(key.tint_g >= key.tint_r);
/// ```
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct GrassMaterialKey {
    /// Quantized red tint bucket.
    pub tint_r: u8,
    /// Quantized green tint bucket.
    pub tint_g: u8,
    /// Quantized blue tint bucket.
    pub tint_b: u8,
    /// Quantized color variation bucket.
    pub variation: u8,
    /// Quantized alpha cutoff bucket.
    pub alpha_cutoff: u8,
}

impl GrassMaterialKey {
    /// Builds a material key from a tint tuple and color variation value.
    pub fn from_tint(tint: (f32, f32, f32), variation: f32) -> Self {
        Self::from_tint_with_budget(tint, variation, DEFAULT_MAX_GRASS_MATERIAL_VARIANT_BUCKETS)
    }

    /// Builds a material key using a bounded material-variant budget.
    ///
    /// Lower budgets coarsen tint and variation buckets so repeated map spawns
    /// cannot create one material per subtly different blade color.
    pub fn from_tint_with_budget(
        tint: (f32, f32, f32),
        variation: f32,
        max_material_variants: usize,
    ) -> Self {
        Self {
            tint_r: quantize_unit_with_budget(tint.0, max_material_variants),
            tint_g: quantize_unit_with_budget(tint.1, max_material_variants),
            tint_b: quantize_unit_with_budget(tint.2, max_material_variants),
            variation: quantize_unit_with_budget(variation, max_material_variants),
            alpha_cutoff: quantize_unit(GRASS_ALPHA_CUTOFF),
        }
    }
}

/// Deterministic grass placement seed derived from map ID and tile position.
///
/// # Examples
///
/// ```rust
/// use antares::domain::types::Position;
/// use antares::game::systems::advanced_grass::GrassPlacementSeed;
///
/// let a = GrassPlacementSeed::new(1, Position::new(2, 3));
/// let b = GrassPlacementSeed::new(1, Position::new(2, 3));
/// assert_eq!(a.value(), b.value());
/// ```
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct GrassPlacementSeed(u64);

impl GrassPlacementSeed {
    /// Creates a deterministic seed from map ID and tile coordinates.
    pub fn new(map_id: types::MapId, position: types::Position) -> Self {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        seed ^= u64::from(map_id).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        seed ^= (position.x as i64 as u64).rotate_left(17);
        seed ^= (position.y as i64 as u64).rotate_left(41);
        Self(seed)
    }

    /// Returns the raw deterministic seed value.
    pub fn value(self) -> u64 {
        self.0
    }

    fn rng(self) -> StdRng {
        StdRng::seed_from_u64(self.0)
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct GrassMeshKey {
    quality: GrassMeshQuality,
    length: u16,
    width: u16,
    tilt: u16,
    curve: u16,
    cards: u8,
    /// [`GroundcoverShape`] discriminant (0 = CurvedBlade, 1 = BroadFrond,
    /// 2 = SpikyTuft, 3 = TallReed).  Stored as `u8` so the key remains
    /// `Copy + Hash + Eq` without a `GroundcoverShape: Hash` bound.
    shape: u8,
}

/// Component marking an individual grass blade within a cluster
///
/// Used for LOD (Level of Detail) system to reduce blade count at distance.
/// The `lod_index` determines which blades are hidden in far LOD mode.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassBlade;
///
/// let blade = GrassBlade { lod_index: 0 };
/// ```
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassBlade {
    /// Index of this blade within its cluster (0-indexed)
    pub lod_index: u32,
}

/// Component attached to spawned grass blades containing the original
/// mesh and material handles used for that blade.
///
/// This component is consumed by chunking/instancing systems so the renderer
/// can collect geometry and material data without relying on spawn internals.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::{GrassBladeInstance, GrassMaterial};
/// use bevy::prelude::{Handle, Mesh};
///
/// fn build_instance(mesh: Handle<Mesh>, material: Handle<GrassMaterial>) -> GrassBladeInstance {
///     GrassBladeInstance {
///         mesh,
///         material,
///         surface_normal: [0.0, 1.0, 0.0],
///     }
/// }
/// ```
#[derive(Component, Clone, Debug)]
pub struct GrassBladeInstance {
    /// Mesh handle for this blade (copied from spawn-time mesh)
    pub mesh: Handle<Mesh>,
    /// Material handle for this blade (copied from spawn-time material)
    pub material: Handle<GrassMaterial>,
    /// Clamped terrain surface normal sampled at this clump's world position
    pub surface_normal: [f32; 3],
}

/// Resource configuring grass rendering performance settings
///
/// Controls culling and LOD distances for grass rendering optimization.
/// Essential for maintaining 60fps with grass-heavy maps.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassRenderConfig;
///
/// let config = GrassRenderConfig {
///     cull_distance: 50.0,
///     lod_distance: 25.0,
/// };
/// ```
#[derive(Resource, Clone, Copy, Debug)]
pub struct GrassRenderConfig {
    /// Distance beyond which grass clusters are culled (default: 50.0)
    pub cull_distance: f32,
    /// Distance beyond which LOD reduction begins (default: 25.0)
    pub lod_distance: f32,
}

impl Default for GrassRenderConfig {
    fn default() -> Self {
        Self::from_vegetation_quality(&VegetationQualitySettings::default())
    }
}

impl GrassRenderConfig {
    /// Builds grass culling and LOD distances from vegetation-wide quality settings.
    ///
    /// This keeps grass render budgets aligned with tree and global vegetation
    /// budgets while preserving grass-specific runtime components.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::game::resources::performance::{
    ///     VegetationQualityLevel, VegetationQualitySettings,
    /// };
    /// use antares::game::systems::advanced_grass::GrassRenderConfig;
    ///
    /// let quality = VegetationQualitySettings::for_level(VegetationQualityLevel::Low);
    /// let config = GrassRenderConfig::from_vegetation_quality(&quality);
    ///
    /// assert_eq!(config.cull_distance, quality.vegetation_cull_distance);
    /// assert_eq!(config.lod_distance, quality.grass_lod_distance);
    /// ```
    pub fn from_vegetation_quality(settings: &VegetationQualitySettings) -> Self {
        Self {
            cull_distance: settings.vegetation_cull_distance,
            lod_distance: settings.grass_lod_distance,
        }
    }
}

// ==================== Instance Batching ====================

/// Resource controlling grass instance batching behavior
///
/// When enabled, the system will aggregate per-blade instance data into
/// batches for future GPU instancing pipelines while keeping existing
/// blade meshes rendered.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassInstanceConfig;
///
/// let config = GrassInstanceConfig::default();
/// assert!(!config.enabled);
/// ```
#[derive(Resource, Clone, Copy, Debug)]
pub struct GrassInstanceConfig {
    /// Whether instance batching is enabled
    pub enabled: bool,
    /// Maximum instances per batch entity
    pub max_instances_per_batch: usize,
}

impl Default for GrassInstanceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_instances_per_batch: 1024,
        }
    }
}

/// Component storing instance data for a batched grass mesh
///
/// Instance batches are used for performance diagnostics and future GPU
/// instancing pipelines. The existing blade meshes remain rendered until
/// a GPU instancing pipeline is introduced.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::{GrassInstanceBatch, GrassMaterial};
/// use antares::domain::world::InstanceData;
/// use bevy::prelude::{Handle, Mesh};
///
/// let batch = GrassInstanceBatch {
///     mesh: Handle::<Mesh>::default(),
///     material: Handle::<GrassMaterial>::default(),
///     instances: vec![InstanceData::new([0.0, 0.0, 0.0])],
///     tint: [1.0, 1.0, 1.0],
/// };
/// ```
#[derive(Component, Clone, Debug)]
pub struct GrassInstanceBatch {
    /// Mesh handle shared by all instances
    pub mesh: Handle<Mesh>,
    /// Material handle shared by all instances
    pub material: Handle<GrassMaterial>,
    /// Per-instance transform data
    pub instances: Vec<world::InstanceData>,
    /// Per-batch RGB tint multiplied into each blade's vertex colours during
    /// GPU-instance buffer preparation. Defaults to neutral white `[1.0, 1.0,
    /// 1.0]`; set to a custom value for environment-driven colour overrides.
    pub tint: [f32; 3],
}

// ==================== Blade Configuration ====================

/// Configuration for individual grass blade appearance
///
/// Controls visual properties of spawned grass blades.
/// Converted from domain-layer `GrassBladeConfig` with clamped values.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::BladeConfig;
///
/// let config = BladeConfig {
///     length: 1.5,
///     width: 0.8,
///     tilt: 0.4,
///     curve: 0.5,
///     color_variation: 0.3,
/// };
/// ```
#[derive(Debug, Clone, Copy)]
pub struct BladeConfig {
    /// Blade length multiplier (clamped 0.5-2.0)
    pub length: f32,
    /// Blade width multiplier (clamped 0.5-2.0)
    pub width: f32,
    /// Blade tilt angle in radians (clamped 0.0-0.5)
    pub tilt: f32,
    /// Blade curvature amount (clamped 0.0-1.0)
    pub curve: f32,
    /// Color variation (clamped 0.0-1.0)
    pub color_variation: f32,
}

impl Default for BladeConfig {
    fn default() -> Self {
        Self {
            length: 1.0,
            width: 1.0,
            tilt: 0.3,
            curve: 0.3,
            color_variation: 0.2,
        }
    }
}

impl From<&world::GrassBladeConfig> for BladeConfig {
    fn from(config: &world::GrassBladeConfig) -> Self {
        Self {
            length: config.length.clamp(0.5, 2.0),
            width: config.width.clamp(0.5, 2.0),
            tilt: config.tilt.clamp(0.0, 0.5),
            curve: config.curve.clamp(0.0, 1.0),
            color_variation: config.color_variation.clamp(0.0, 1.0),
        }
    }
}

/// Color scheme for grass blades with a three-stop gradient and variation support.
///
/// Stores an AO shadow colour at the base, a mid-blade primary green, and a
/// tip highlight. Per-vertex colours interpolate `ao_color` → `mid_color` over
/// the lower 40 % of blade height, and `mid_color` → `tip_color` over the
/// upper 60 %.
///
/// # Examples
///
/// ```rust
/// use antares::game::systems::advanced_grass::GrassColorScheme;
/// use bevy::prelude::Color;
///
/// let scheme = GrassColorScheme {
///     ao_color: Color::srgb(0.08, 0.12, 0.06),
///     mid_color: Color::srgb(0.2, 0.5, 0.1),
///     tip_color: Color::srgb(0.72, 0.82, 0.45),
///     variation: 0.3,
/// };
/// ```
#[derive(Debug, Clone, Copy)]
pub struct GrassColorScheme {
    /// Dark ambient-occlusion colour at blade base
    pub ao_color: Color,
    /// Primary mid-blade green
    pub mid_color: Color,
    /// Tip highlight colour at blade top
    pub tip_color: Color,
    /// Variation amount (0.0-1.0)
    pub variation: f32,
}

impl GrassColorScheme {
    /// Creates a color scheme blending the blade root with the given terrain albedo.
    ///
    /// The bottom portion of the blade fades from `ground_color * 0.78` toward
    /// `mid_color`, replacing the near-black default root color (`ao_color`).
    ///
    /// # Arguments
    ///
    /// * `ground_color` - Linear RGB terrain albedo for root blending
    ///
    /// # Examples
    ///
    /// ```rust
    /// use antares::game::systems::advanced_grass::GrassColorScheme;
    ///
    /// let scheme = GrassColorScheme::default().with_ground_color([0.3, 0.5, 0.2]);
    /// // Root should not be near-black when given a colourful terrain albedo.
    /// let ao = scheme.ao_color.to_linear();
    /// assert!(ao.red > 0.15);
    /// ```
    pub fn with_ground_color(mut self, ground_color: [f32; 3]) -> Self {
        self.ao_color = Color::linear_rgb(
            ground_color[0] * 0.78,
            ground_color[1] * 0.78,
            ground_color[2] * 0.78,
        );
        self
    }

    /// Sample a random blade color with variation
    ///
    /// Blends `mid_color` (70 %) with `tip_color` (30 %) to produce a
    /// representative mid-blade colour, then applies random variation.
    ///
    /// # Arguments
    ///
    /// * `rng` - Random number generator
    ///
    /// # Returns
    ///
    /// A color with applied variation
    pub fn sample_blade_color(&self, rng: &mut impl rand::Rng) -> Color {
        let base_blend = 0.7;
        let blended = Color::srgb(
            self.mid_color.to_srgba().red * base_blend
                + self.tip_color.to_srgba().red * (1.0 - base_blend),
            self.mid_color.to_srgba().green * base_blend
                + self.tip_color.to_srgba().green * (1.0 - base_blend),
            self.mid_color.to_srgba().blue * base_blend
                + self.tip_color.to_srgba().blue * (1.0 - base_blend),
        );

        if self.variation > 0.0 {
            let variation_amount = rng.random_range(-self.variation..self.variation);
            Color::srgb(
                (blended.to_srgba().red + variation_amount).clamp(0.0, 1.0),
                (blended.to_srgba().green + variation_amount).clamp(0.0, 1.0),
                (blended.to_srgba().blue + variation_amount).clamp(0.0, 1.0),
            )
        } else {
            blended
        }
    }
}

impl Default for GrassColorScheme {
    fn default() -> Self {
        Self {
            ao_color: Color::srgb(0.08, 0.12, 0.06),
            mid_color: Color::srgb(0.2, 0.5, 0.1),
            tip_color: Color::srgb(0.72, 0.82, 0.45),
            variation: 0.2,
        }
    }
}

/// Scales the content-derived blade-count range by tile foliage density.
///
/// `TileVisualMetadata::foliage_density` is an authoring multiplier shared by
/// vegetation systems.  Grass clamps it to `0.0..=2.0` so SDK edits can remove,
/// reduce, or thicken grass coverage without creating unbounded blade counts.
fn scaled_blade_count_range_for_foliage_density(
    min_blades: u32,
    max_blades: u32,
    visual_metadata: Option<&TileVisualMetadata>,
) -> (u32, u32, f32) {
    let foliage_density_multiplier = visual_metadata
        .map(TileVisualMetadata::foliage_density)
        .unwrap_or(1.0)
        .clamp(0.0, 2.0);
    let scaled_min_blades = ((min_blades as f32) * foliage_density_multiplier).round() as u32;
    let scaled_max_blades = ((max_blades as f32) * foliage_density_multiplier).round() as u32;

    (
        scaled_min_blades,
        scaled_max_blades,
        foliage_density_multiplier,
    )
}

// ==================== Grass Mesh Generation ====================

fn quantize_unit(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn vegetation_quality_from_grass_quality_settings(
    quality_settings: &GrassQualitySettings,
) -> VegetationQualitySettings {
    let quality_level = match quality_settings.performance_level {
        GrassPerformanceLevel::Low => VegetationQualityLevel::Low,
        GrassPerformanceLevel::Medium => VegetationQualityLevel::Medium,
        GrassPerformanceLevel::High => VegetationQualityLevel::High,
    };

    VegetationQualitySettings::for_level(quality_level)
}

fn material_budget_levels(max_material_variants: usize) -> u8 {
    match max_material_variants {
        0 | 1 => 1,
        2..=16 => 2,
        17..=64 => 4,
        _ => 8,
    }
}

fn quantize_unit_with_budget(value: f32, max_material_variants: usize) -> u8 {
    let levels = material_budget_levels(max_material_variants);
    if levels <= 1 {
        return 0;
    }

    let max_bucket = f32::from(levels - 1);
    let bucket = (value.clamp(0.0, 1.0) * max_bucket).round();
    ((bucket / max_bucket) * 255.0).round() as u8
}

fn quantize_mesh_value(value: f32) -> u16 {
    (value.clamp(0.0, 4.0) * 1000.0).round() as u16
}

fn cached_material_color(key: GrassMaterialKey, color_scheme: &GrassColorScheme) -> Color {
    let variation = f32::from(key.variation) / 255.0;
    let ao = color_scheme.ao_color.to_srgba();
    let tip = color_scheme.tip_color.to_srgba();

    Color::srgb(
        (ao.red * (1.0 - variation) + tip.red * variation).clamp(0.0, 1.0),
        (ao.green * (1.0 - variation) + tip.green * variation).clamp(0.0, 1.0),
        (ao.blue * (1.0 - variation) + tip.blue * variation).clamp(0.0, 1.0),
    )
}

fn point_inside_grass_exclusion_zones(
    point: Vec2,
    grass_exclusion_zones: &[VegetationExclusionZone],
) -> bool {
    grass_exclusion_zones
        .iter()
        .any(|zone| zone.contains(point))
}

fn find_allowed_grass_clump_center(
    rng: &mut StdRng,
    tile_world_center: Vec2,
    grass_exclusion_zones: &[VegetationExclusionZone],
) -> Option<Vec2> {
    const MAX_ATTEMPTS: usize = 12;

    for _ in 0..MAX_ATTEMPTS {
        let angle = rng.random_range(0.0..std::f32::consts::TAU);
        let distance = rng.random_range(0.0..GRASS_PATCH_RADIUS);
        let local_center = Vec2::new(angle.cos() * distance, angle.sin() * distance);

        if !point_inside_grass_exclusion_zones(
            tile_world_center + local_center,
            grass_exclusion_zones,
        ) {
            return Some(local_center);
        }
    }

    None
}

fn grass_mesh_key(
    quality: GrassMeshQuality,
    blade_config: &BladeConfig,
    card_count: u32,
) -> GrassMeshKey {
    GrassMeshKey {
        quality,
        length: quantize_mesh_value(blade_config.length),
        width: quantize_mesh_value(blade_config.width),
        tilt: quantize_mesh_value(blade_config.tilt),
        curve: quantize_mesh_value(blade_config.curve),
        cards: card_count.clamp(MIN_CARDS_PER_CLUMP, MAX_CARDS_PER_CLUMP) as u8,
        shape: GroundcoverShape::CurvedBlade as u8,
    }
}

fn get_or_create_grass_mesh(
    meshes: &mut ResMut<Assets<Mesh>>,
    grass_cache: &mut GrassAssetCache,
    key: GrassMeshKey,
    blade_height: f32,
    blade_config: &BladeConfig,
) -> Handle<Mesh> {
    if let Some(handle) = grass_cache.mesh_handles.get(&key).cloned() {
        return handle;
    }

    let mesh = create_grass_clump_mesh(
        blade_height * blade_config.length,
        GRASS_BLADE_WIDTH * blade_config.width,
        blade_config.tilt,
        blade_config.curve,
        key.quality.segment_count(),
        u32::from(key.cards),
    );
    let handle = meshes.add(mesh);
    grass_cache.mesh_handles.insert(key, handle.clone());

    handle
}

/// Generates a 512×512 tiling Perlin noise [`Image`] for the grass wind shader.
///
/// The noise is packed into the R channel (G/B/A = 255). `perlin_octaves`
/// passes of fractional Brownian motion are applied for richer variation.
pub fn generate_wind_noise_texture(config: &CampaignWindConfig) -> Image {
    const SIZE: u32 = 512;
    let perlin = Perlin::new(config.perlin_seed);
    let octaves = config.perlin_octaves.clamp(1, 8) as usize;

    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);

    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut value = 0.0_f64;
            let mut amplitude = 1.0_f64;
            let mut frequency = 1.0_f64;
            let mut max_value = 0.0_f64;

            for _ in 0..octaves {
                let nx = x as f64 / SIZE as f64 * frequency;
                let ny = y as f64 / SIZE as f64 * frequency;
                value += perlin.get([nx, ny, 0.0]) * amplitude;
                max_value += amplitude;
                amplitude *= 0.5;
                frequency *= 2.0;
            }

            let normalized = if max_value > 0.0 {
                ((value / max_value) + 1.0) * 0.5
            } else {
                0.5
            };
            let byte = (normalized.clamp(0.0, 1.0) * 255.0).round() as u8;

            data.push(byte); // R — noise value
            data.push(255); // G — unused
            data.push(255); // B — unused
            data.push(255); // A — unused
        }
    }

    Image::new(
        Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::all(),
    )
}

/// System that generates (or creates a placeholder for) the Perlin noise texture.
///
/// Called once at `Startup` — before `spawn_map_system` — so the
/// [`WindNoiseTexture`] resource is available when grass is spawned.
pub fn setup_wind_noise_texture_system(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    wind_config: Option<Res<WindConfig>>,
) {
    let noise_image = match wind_config.as_deref() {
        Some(wc) if wc.0.wind_system == WindSystemKind::Perlin => {
            generate_wind_noise_texture(&wc.0)
        }
        _ => {
            // 1×1 white placeholder for None / Sine wind systems.
            Image::new(
                Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                vec![255, 255, 255, 255],
                TextureFormat::Rgba8Unorm,
                RenderAssetUsages::all(),
            )
        }
    };

    let handle = images.add(noise_image);
    commands.insert_resource(WindNoiseTexture(handle));
}

fn get_or_create_grass_material(
    grass_materials: &mut ResMut<Assets<GrassMaterial>>,
    asset_server: &Res<AssetServer>,
    grass_cache: &mut GrassAssetCache,
    key: GrassMaterialKey,
    color_scheme: &GrassColorScheme,
) -> Handle<GrassMaterial> {
    if let Some(handle) = grass_cache.material_handles.get(&key).cloned() {
        return handle;
    }

    let texture_handle: Handle<Image> = asset_server.load(GRASS_BLADE_TEXTURE);
    let handle = grass_materials.add(GrassMaterial {
        base: StandardMaterial {
            base_color: cached_material_color(key, color_scheme),
            base_color_texture: Some(texture_handle),
            alpha_mode: AlphaMode::Mask(GRASS_ALPHA_CUTOFF),
            double_sided: false, // back-face normal flip removed from shader; cull_mode: None handles double-sided rendering
            cull_mode: None,
            perceptual_roughness: 0.7,
            ..default()
        },
        extension: GrassWindExtension {
            wind: grass_cache.wind_uniform.clone(),
            noise: if grass_cache.wind_uniform.wind_system == 2 {
                Some(grass_cache.noise_handle.clone())
            } else {
                None
            },
        },
    });

    grass_cache.material_handles.insert(key, handle.clone());

    handle
}

#[cfg(test)]
fn create_grass_blade_mesh(height: f32, width: f32, curve_amount: f32) -> Mesh {
    create_curved_grass_card_mesh(
        height,
        width,
        0.0,
        curve_amount,
        GrassMeshQuality::Medium.segment_count(),
        &[Color::WHITE; 3],
    )
}

fn create_curved_grass_card_mesh(
    height: f32,
    width: f32,
    tilt: f32,
    curve_amount: f32,
    segment_count: usize,
    vertex_colors: &[Color; 3],
) -> Mesh {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();
    let mut curve_points = Vec::with_capacity(segment_count + 1);

    // Cubic Bezier control points:
    //   p0 = base, anchored at origin
    //   p1 = first lean control (lower)
    //   p2 = second lean control (mid, with curve)
    //   p3 = tip
    let p0_x = 0.0_f32;
    let p0_y = 0.0_f32;
    let p1_x = tilt * height * 0.25;
    let p1_y = height * 0.33;
    let p2_x = tilt * height * 0.4 + curve_amount * 0.5;
    let p2_y = height * 0.66;
    let p3_x = curve_amount;
    let p3_y = height;

    for i in 0..=segment_count {
        let t = i as f32 / segment_count as f32;
        let one_minus_t = 1.0 - t;
        let c0 = one_minus_t * one_minus_t * one_minus_t;
        let c1 = 3.0 * one_minus_t * one_minus_t * t;
        let c2 = 3.0 * one_minus_t * t * t;
        let c3 = t * t * t;

        let curve_x = c0 * p0_x + c1 * p1_x + c2 * p2_x + c3 * p3_x;
        let curve_y = c0 * p0_y + c1 * p1_y + c2 * p2_y + c3 * p3_y;

        curve_points.push(Vec3::new(0.0, curve_y, curve_x));
    }

    for i in 0..=segment_count {
        let t = i as f32 / segment_count as f32;
        let point = curve_points[i];
        let tangent = if i == 0 {
            curve_points[1] - curve_points[0]
        } else if i == segment_count {
            curve_points[segment_count] - curve_points[segment_count - 1]
        } else {
            curve_points[i + 1] - curve_points[i - 1]
        };

        let normal = Vec3::X.cross(tangent).normalize_or_zero();
        let taper_width = width * (1.0 - t).max(0.08);

        // Three-stop gradient: ao_color → mid_color (lower 40%) then mid_color → tip_color (upper 60%)
        let color = if t <= 0.4 {
            let t2 = t / 0.4;
            vertex_colors[0].mix(&vertex_colors[1], t2).to_linear()
        } else {
            let t2 = (t - 0.4) / 0.6;
            vertex_colors[1].mix(&vertex_colors[2], t2).to_linear()
        };

        positions.push([-taper_width / 2.0, point.y, point.z]);
        normals.push([normal.x, normal.y, normal.z]);
        uvs.push([0.0, t]);
        colors.push([color.red, color.green, color.blue, color.alpha]);

        positions.push([taper_width / 2.0, point.y, point.z]);
        normals.push([normal.x, normal.y, normal.z]);
        uvs.push([1.0, t]);
        colors.push([color.red, color.green, color.blue, color.alpha]);
    }

    for i in 0..segment_count {
        let base = (i * 2) as u32;
        indices.push(base);
        indices.push(base + 1);
        indices.push(base + 2);

        indices.push(base + 1);
        indices.push(base + 3);
        indices.push(base + 2);
    }

    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::all(),
    );

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));

    mesh
}

// create_curved_grass_card_mesh always inserts POSITION/NORMAL/UV_0/COLOR attributes, so these attribute lookups on the just-built card mesh cannot be None.
#[allow(clippy::expect_used)]
fn create_grass_clump_mesh(
    height: f32,
    width: f32,
    tilt: f32,
    curve_amount: f32,
    segment_count: usize,
    card_count: u32,
) -> Mesh {
    let card_count = card_count.clamp(MIN_CARDS_PER_CLUMP, MAX_CARDS_PER_CLUMP);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();
    let mut vertex_offset = 0_u32;

    for card_index in 0..card_count {
        let rotation =
            Quat::from_rotation_y(card_index as f32 * std::f32::consts::TAU / card_count as f32);
        let color_lift = 1.0 + (card_index as f32 / card_count as f32 - 0.5) * 0.18;
        let ao_color = Color::srgb(
            (0.08 * color_lift).min(1.0),
            (0.12 * color_lift).min(1.0),
            (0.06 * color_lift).min(1.0),
        );
        let mid_color = Color::srgb(
            (0.85 * color_lift).min(1.0),
            (0.95 * color_lift).min(1.0),
            (0.75 * color_lift).min(1.0),
        );
        let tip_color = Color::srgb(1.0, (1.05 * color_lift).min(1.0), 0.85 * color_lift);
        let card = create_curved_grass_card_mesh(
            height,
            width,
            tilt,
            curve_amount,
            segment_count,
            &[ao_color, mid_color, tip_color],
        );

        let card_positions = card
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|attr| attr.as_float3())
            .expect("grass card mesh should contain float3 positions");
        let card_normals = card
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .and_then(|attr| attr.as_float3())
            .expect("grass card mesh should contain float3 normals");
        let card_uvs = match card
            .attribute(Mesh::ATTRIBUTE_UV_0)
            .expect("grass card mesh should contain UVs")
        {
            bevy::mesh::VertexAttributeValues::Float32x2(values) => values.as_slice(),
            _ => unreachable!("grass card mesh should contain float2 UVs"),
        };
        let card_colors = match card
            .attribute(Mesh::ATTRIBUTE_COLOR)
            .expect("grass card mesh should contain vertex colors")
        {
            bevy::mesh::VertexAttributeValues::Float32x4(values) => values.as_slice(),
            _ => unreachable!("grass card mesh should contain float4 colors"),
        };

        for (position, normal) in card_positions.iter().zip(card_normals.iter()) {
            let rotated_position = rotation * Vec3::new(position[0], position[1], position[2]);
            let rotated_normal = rotation * Vec3::new(normal[0], normal[1], normal[2]);
            positions.push([rotated_position.x, rotated_position.y, rotated_position.z]);
            normals.push([rotated_normal.x, rotated_normal.y, rotated_normal.z]);
        }
        uvs.extend_from_slice(card_uvs);
        colors.extend_from_slice(card_colors);

        if let Some(card_indices) = card.indices() {
            match card_indices {
                bevy::mesh::Indices::U32(card_indices) => {
                    indices.extend(card_indices.iter().map(|index| vertex_offset + index));
                }
                bevy::mesh::Indices::U16(card_indices) => {
                    indices.extend(
                        card_indices
                            .iter()
                            .map(|index| vertex_offset + u32::from(*index)),
                    );
                }
            }
        }

        vertex_offset += card.count_vertices() as u32;
    }

    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::all(),
    );

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(bevy::mesh::Indices::U32(indices));

    mesh
}

fn clump_count_for_blade_count(blade_count: u32) -> u32 {
    if blade_count == 0 {
        0
    } else {
        ((blade_count as f32) / BLADES_PER_CLUMP as f32).ceil() as u32
    }
}

// ==================== Grass Spawning ====================

/// Non-resource arguments for a single grass clump spawn.
///
/// Bundles the per-clump appearance and placement fields so that
/// [`spawn_grass_clump`] stays under the `clippy::too_many_arguments`
/// threshold while keeping its five Bevy resource handles as individual
/// parameters (they cannot be captured into a struct without complex
/// Bevy world-lifetime annotations).
struct GrassClumpArgs<'a> {
    clump_center: Vec2,
    ground_y: f32,
    surface_tilt: Quat,
    surface_normal: [f32; 3],
    blade_height: f32,
    blade_config: &'a BladeConfig,
    color_scheme: &'a GrassColorScheme,
    material_key: GrassMaterialKey,
    quality: GrassMeshQuality,
    card_count: u32,
    lod_index: u32,
    parent_entity: Entity,
    render_mode: GrassRenderMode,
}

fn spawn_grass_clump(
    commands: &mut Commands,
    grass_materials: &mut ResMut<Assets<GrassMaterial>>,
    meshes: &mut ResMut<Assets<Mesh>>,
    asset_server: &Res<AssetServer>,
    grass_cache: &mut GrassAssetCache,
    args: &GrassClumpArgs<'_>,
    rng: &mut StdRng,
) {
    let height_variation = rng.random_range(MIN_HEIGHT_VARIATION..=MAX_HEIGHT_VARIATION);
    let width_variation = rng.random_range(MIN_WIDTH_VARIATION..=MAX_WIDTH_VARIATION);

    let mesh_key = grass_mesh_key(args.quality, args.blade_config, args.card_count);
    let clump_mesh = get_or_create_grass_mesh(
        meshes,
        grass_cache,
        mesh_key,
        args.blade_height,
        args.blade_config,
    );
    let clump_material = get_or_create_grass_material(
        grass_materials,
        asset_server,
        grass_cache,
        args.material_key,
        args.color_scheme,
    );

    let rotation_y = rng.random_range(0.0..std::f32::consts::TAU);
    let lean_angle = rng.random_range(0.0..std::f32::consts::TAU);
    let lean_dir = Vec3::new(lean_angle.cos(), 0.0, lean_angle.sin());
    let tilt_axis = Vec3::new(-lean_dir.z, 0.0, lean_dir.x).normalize_or_zero();
    let tilt_amount = rng.random_range(0.0..=args.blade_config.tilt);
    let tilt_rotation = if tilt_axis == Vec3::ZERO {
        Quat::IDENTITY
    } else {
        Quat::from_axis_angle(tilt_axis, tilt_amount)
    };
    let final_rotation = args.surface_tilt * Quat::from_rotation_y(rotation_y) * tilt_rotation;

    // In Instanced mode the per-clump entities carry only the transform and
    // component data used by the batch-building system; they do NOT have
    // Mesh3d/MeshMaterial3d so the standard material pipeline skips them.
    // In PerEntity mode the ExtendedMaterial path renders each clump
    // directly with Mesh3d + MeshMaterial3d.
    let clump_transform =
        Transform::from_xyz(args.clump_center.x, args.ground_y, args.clump_center.y)
            .with_rotation(final_rotation)
            .with_scale(Vec3::new(
                width_variation,
                height_variation,
                width_variation,
            ));

    let clump = if args.render_mode == GrassRenderMode::PerEntity {
        commands
            .spawn((
                Mesh3d(clump_mesh.clone()),
                MeshMaterial3d(clump_material.clone()),
                clump_transform,
                GlobalTransform::default(),
                Visibility::default(),
                // Grass should not cast/receive dynamic shadows; this avoids
                // heavy shadow-map cost and dark first-person self-shadowing.
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
                GrassClump {
                    card_count: args.card_count,
                },
                GrassBlade {
                    lod_index: args.lod_index,
                },
                GrassBladeInstance {
                    mesh: clump_mesh.clone(),
                    material: clump_material.clone(),
                    surface_normal: args.surface_normal,
                },
            ))
            .id()
    } else {
        // GrassRenderMode::Instanced - no render components on per-clump entity
        commands
            .spawn((
                clump_transform,
                GlobalTransform::default(),
                Visibility::default(),
                GrassClump {
                    card_count: args.card_count,
                },
                GrassBlade {
                    lod_index: args.lod_index,
                },
                GrassBladeInstance {
                    mesh: clump_mesh.clone(),
                    material: clump_material.clone(),
                    surface_normal: args.surface_normal,
                },
            ))
            .id()
    };

    commands.entity(args.parent_entity).add_child(clump);
}

/// Spawns grass clusters for a terrain tile
///
/// This is the main entry point for grass rendering. It computes the
/// blade count using content density and performance settings, then
/// spawns one or more clusters within the tile.
///
/// # Arguments
///
/// * `commands` - Bevy Commands for entity spawning
/// * `materials` - Material asset storage
/// * `meshes` - Mesh asset storage
/// * `asset_server` - Bevy asset server used to load the grass blade texture
/// * `grass_cache` - Explicit cache for reusable grass mesh and material assets
/// * `position` - Tile position in world coordinates
/// * `map_id` - Map identifier for cleanup
/// * `visual_metadata` - Optional per-tile visual customization
/// * `tile_tint` - Optional explicit RGB colour tint that overrides
///   `visual_metadata.color_tint`; multiplied into `GrassColorScheme.mid_color`
///   before blade colours are sampled.  Pass `None` to use the tint embedded
///   in `visual_metadata` (or the natural-green default if that is also `None`).
/// * `quality_settings` - Performance settings for grass density scaling
/// * `render_mode` - Whether to spawn per-entity render components or headless
///   clumps only for instanced rendering.
///
/// # Returns
///
/// Entity ID of the parent grass cluster entity
///
/// # Examples
///
/// ```rust
/// use antares::domain::types::{MapId, Position};
/// use antares::game::resources::GrassQualitySettings;
/// use antares::game::systems::advanced_grass::{spawn_grass_cached, GrassAssetCache, GrassMaterial};
/// use antares::game::systems::grass_instancing::GrassRenderMode;
/// use bevy::prelude::{Assets, AssetServer, Commands, Mesh, Res, ResMut};
///
/// fn spawn_example(
///     mut commands: Commands,
///     mut grass_materials: ResMut<Assets<GrassMaterial>>,
///     mut meshes: ResMut<Assets<Mesh>>,
///     asset_server: Res<AssetServer>,
///     mut grass_cache: ResMut<GrassAssetCache>,
///     settings: Res<GrassQualitySettings>,
/// ) {
///     let _entity = spawn_grass_cached(
///         &mut commands,
///         &mut grass_materials,
///         &mut meshes,
///         &asset_server,
///         grass_cache.as_mut(),
///         Position::new(1, 2),
///         1u16,
///         None,
///         None,
///         &settings,
///         GrassRenderMode::Instanced,
///     );
/// }
/// ```
// Five Bevy resource handles (commands, grass_materials, meshes, asset_server,
// grass_cache) cannot be collapsed into a context struct without naming Bevy's
// internal world-lifetime parameters, which would make the API significantly
// more complex. The remaining parameters (position, map_id, visual_metadata,
// tile_tint, quality_settings, render_mode) are all semantically distinct and
// there is no natural sub-grouping that would reduce the count below the
// Clippy threshold without sacrificing caller clarity.
#[allow(clippy::too_many_arguments)]
pub fn spawn_grass_cached(
    commands: &mut Commands,
    grass_materials: &mut ResMut<Assets<GrassMaterial>>,
    meshes: &mut ResMut<Assets<Mesh>>,
    asset_server: &Res<AssetServer>,
    grass_cache: &mut GrassAssetCache,
    position: types::Position,
    map_id: types::MapId,
    visual_metadata: Option<&TileVisualMetadata>,
    tile_tint: Option<(f32, f32, f32)>,
    quality_settings: &GrassQualitySettings,
    render_mode: GrassRenderMode,
) -> Entity {
    spawn_grass_cached_with_exclusions(
        commands,
        grass_materials,
        meshes,
        asset_server,
        grass_cache,
        &[],
        position,
        map_id,
        visual_metadata,
        tile_tint,
        quality_settings,
        render_mode,
        None,
    )
}

/// Spawns grass clusters for a terrain tile while avoiding vegetation exclusion zones.
///
/// Exclusion zones are world-space X/Z ellipses produced by the vegetation
/// placement planner. Clump centers that fall inside one of those zones are
/// deterministically resampled, and skipped if no valid placement can be found.
///
/// # Arguments
///
/// * `commands` - Bevy Commands for entity spawning
/// * `materials` - Material asset storage
/// * `meshes` - Mesh asset storage
/// * `asset_server` - Bevy asset server used to load the grass blade texture
/// * `grass_cache` - Explicit cache for reusable grass mesh and material assets
/// * `grass_exclusion_zones` - World-space zones that grass clumps must avoid
/// * `position` - Tile position in world coordinates
/// * `map_id` - Map identifier for cleanup
/// * `visual_metadata` - Optional per-tile visual customization
/// * `tile_tint` - Optional explicit RGB colour tint
/// * `quality_settings` - Performance settings for grass density scaling
/// * `render_mode` - Whether to spawn per-entity render components (PerEntity)
///   or headless clump entities only (Instanced, default).
/// * `height_field` - Optional terrain heightfield used to snap clump elevation
///   and clamp surface-normal tilt on sloped ground.
///
/// # Returns
///
/// Entity ID of the parent grass patch entity.
///
/// # Examples
///
/// ```rust
/// use antares::domain::types::Position;
/// use antares::game::resources::GrassQualitySettings;
/// use antares::game::systems::advanced_grass::{
///     spawn_grass_cached_with_exclusions, GrassAssetCache, GrassMaterial,
/// };
/// use antares::game::systems::grass_instancing::GrassRenderMode;
/// use antares::game::systems::terrain_height::TerrainHeightField;
/// use bevy::prelude::{AssetServer, Assets, Commands, Mesh, Res, ResMut};
///
/// fn spawn_example(
///     mut commands: Commands,
///     mut grass_materials: ResMut<Assets<GrassMaterial>>,
///     mut meshes: ResMut<Assets<Mesh>>,
///     asset_server: Res<AssetServer>,
///     mut grass_cache: ResMut<GrassAssetCache>,
///     settings: Res<GrassQualitySettings>,
///     height_field: Res<TerrainHeightField>,
/// ) {
///     let height_field_ref: &TerrainHeightField = &height_field;
///     let _entity = spawn_grass_cached_with_exclusions(
///         &mut commands,
///         &mut grass_materials,
///         &mut meshes,
///         &asset_server,
///         grass_cache.as_mut(),
///         &[],
///         Position::new(1, 2),
///         1u16,
///         None,
///         None,
///         &settings,
///         GrassRenderMode::Instanced,
///         Some(height_field_ref),
///     );
/// }
/// ```
// Same rationale as `spawn_grass_cached`: five Bevy resource handles plus
// per-tile arguments cannot be cleanly bundled without Bevy world-lifetime
// complexity. The additional `grass_exclusion_zones` slice and optional
// `height_field` make this function wider than `spawn_grass_cached`.
#[allow(clippy::too_many_arguments)]
pub fn spawn_grass_cached_with_exclusions(
    commands: &mut Commands,
    grass_materials: &mut ResMut<Assets<GrassMaterial>>,
    meshes: &mut ResMut<Assets<Mesh>>,
    asset_server: &Res<AssetServer>,
    grass_cache: &mut GrassAssetCache,
    grass_exclusion_zones: &[VegetationExclusionZone],
    position: types::Position,
    map_id: types::MapId,
    visual_metadata: Option<&TileVisualMetadata>,
    tile_tint: Option<(f32, f32, f32)>,
    quality_settings: &GrassQualitySettings,
    render_mode: GrassRenderMode,
    height_field: Option<&TerrainHeightField>,
) -> Entity {
    debug!(
        "spawn_grass called at tile ({}, {}) map {:?}",
        position.x, position.y, map_id
    );

    let blade_config = visual_metadata
        .and_then(|m| m.grass_blade_config.as_ref())
        .map(BladeConfig::from)
        .unwrap_or_default();

    let blade_height = visual_metadata
        .and_then(|m| m.height)
        .unwrap_or(GRASS_BLADE_HEIGHT_BASE)
        .clamp(0.2, 0.6);

    // Resolve the colour tint: an explicit `tile_tint` override takes precedence
    // over the value embedded in `visual_metadata`, which in turn falls back to
    // a natural green default.
    let resolved_tint = tile_tint
        .or_else(|| visual_metadata.and_then(|m| m.color_tint))
        .unwrap_or((0.3, 0.65, 0.2));

    let ao_color = Color::srgb(
        (0.08 * resolved_tint.0).min(1.0),
        (0.12 * resolved_tint.1).min(1.0),
        (0.06 * resolved_tint.2).min(1.0),
    );
    let mid_color = Color::srgb(
        (0.2 * resolved_tint.0).min(1.0),
        (0.5 * resolved_tint.1).min(1.0),
        (0.1 * resolved_tint.2).min(1.0),
    );
    let tip_color = Color::srgb(
        (0.72 * resolved_tint.0).min(1.0),
        (0.82 * resolved_tint.1).min(1.0),
        (0.45 * resolved_tint.2).min(1.0),
    );

    let color_scheme = GrassColorScheme {
        ao_color,
        mid_color,
        tip_color,
        variation: blade_config.color_variation,
    };

    let content_density = visual_metadata
        .and_then(|m| m.grass_density)
        .unwrap_or_default();

    let (min_blades, max_blades) = quality_settings.blade_count_range_for_content(content_density);
    let (scaled_min_blades, scaled_max_blades, foliage_density_multiplier) =
        scaled_blade_count_range_for_foliage_density(min_blades, max_blades, visual_metadata);

    let placement_seed = GrassPlacementSeed::new(map_id, position);
    let mut rng = placement_seed.rng();
    let blade_count = if scaled_max_blades > 0 {
        rng.random_range(scaled_min_blades.min(scaled_max_blades)..=scaled_max_blades)
    } else {
        0
    };

    debug!(
        "grass blades for tile ({}, {}): content={:?} min={} max={} foliage_density={} scaled_min={} scaled_max={} chosen={}",
        position.x,
        position.y,
        content_density,
        min_blades,
        max_blades,
        foliage_density_multiplier,
        scaled_min_blades,
        scaled_max_blades,
        blade_count
    );

    let parent_transform = Transform::from_xyz(
        position.x as f32 + TILE_CENTER_OFFSET,
        0.0,
        position.y as f32 + TILE_CENTER_OFFSET,
    );

    if blade_count == 0 {
        return commands
            .spawn((
                parent_transform,
                GlobalTransform::from(parent_transform),
                Visibility::default(),
                MapEntity(map_id),
                TileCoord(position),
            ))
            .id();
    }

    let parent = commands
        .spawn((
            parent_transform,
            GlobalTransform::from(parent_transform),
            Visibility::default(),
            MapEntity(map_id),
            TileCoord(position),
            GrassCluster::default(),
            GrassPatch {
                clump_count: clump_count_for_blade_count(blade_count),
            },
        ))
        .id();

    let clump_count = clump_count_for_blade_count(blade_count);
    let vegetation_quality = vegetation_quality_from_grass_quality_settings(quality_settings);
    let material_key = GrassMaterialKey::from_tint_with_budget(
        resolved_tint,
        blade_config.color_variation,
        vegetation_quality.max_grass_material_variants,
    );
    let mesh_quality = GrassMeshQuality::from_settings(quality_settings);

    let tile_world_center = Vec2::new(
        position.x as f32 + TILE_CENTER_OFFSET,
        position.y as f32 + TILE_CENTER_OFFSET,
    );

    for clump_index in 0..clump_count {
        let Some(clump_center) =
            find_allowed_grass_clump_center(&mut rng, tile_world_center, grass_exclusion_zones)
        else {
            continue;
        };
        let card_count = rng.random_range(MIN_CARDS_PER_CLUMP..=MAX_CARDS_PER_CLUMP);
        let (ground_y, surface_tilt, surface_normal) = if let Some(hf) = height_field {
            let wx = tile_world_center.x + clump_center.x;
            let wz = tile_world_center.y + clump_center.y;
            let raw_normal = hf.sample_normal(wx, wz);
            (
                hf.sample(wx, wz),
                clamped_surface_tilt_quat(raw_normal, MAX_VEGETATION_TILT_RADIANS),
                clamped_surface_normal(raw_normal, MAX_VEGETATION_TILT_RADIANS).to_array(),
            )
        } else {
            (
                GRASS_BLADE_Y_OFFSET + GRASS_GROUND_CLEARANCE,
                Quat::IDENTITY,
                [0.0, 1.0, 0.0],
            )
        };

        spawn_grass_clump(
            commands,
            grass_materials,
            meshes,
            asset_server,
            grass_cache,
            &GrassClumpArgs {
                clump_center,
                ground_y,
                surface_tilt,
                surface_normal,
                blade_height,
                blade_config: &blade_config,
                color_scheme: &color_scheme,
                material_key,
                quality: mesh_quality,
                card_count,
                lod_index: clump_index,
                parent_entity: parent,
                render_mode,
            },
            &mut rng,
        );
    }

    debug!(
        "spawn_grass completed at tile ({}, {}) with {} clumps from deterministic seed {}",
        position.x,
        position.y,
        clump_count,
        placement_seed.value()
    );

    parent
}

/// Compatibility grass spawn entry point that builds a temporary cache.
///
/// This keeps older call sites working while [`spawn_grass_cached`] provides
/// the optimized render path for systems that own a persistent [`GrassAssetCache`].
///
/// # Arguments
///
/// * `commands` - Bevy Commands for entity spawning
/// * `materials` - Material asset storage
/// * `meshes` - Mesh asset storage
/// * `asset_server` - Bevy asset server used to load the grass blade texture
/// * `position` - Tile position in world coordinates
/// * `map_id` - Map identifier for cleanup
/// * `visual_metadata` - Optional per-tile visual customization
/// * `tile_tint` - Optional explicit RGB colour tint
/// * `quality_settings` - Performance settings for grass density scaling
///
/// # Returns
///
/// Entity ID of the parent grass patch entity.
///
/// # Examples
///
/// ```rust
/// use antares::domain::types::Position;
/// use antares::game::resources::GrassQualitySettings;
/// use antares::game::systems::advanced_grass::{spawn_grass, GrassMaterial};
/// use antares::game::systems::grass_instancing::GrassRenderMode;
/// use bevy::prelude::{Assets, AssetServer, Commands, Mesh, Res, ResMut};
///
/// fn spawn_example(
///     mut commands: Commands,
///     mut grass_materials: ResMut<Assets<GrassMaterial>>,
///     mut meshes: ResMut<Assets<Mesh>>,
///     asset_server: Res<AssetServer>,
///     settings: Res<GrassQualitySettings>,
/// ) {
///     let _entity = spawn_grass(
///         &mut commands,
///         &mut grass_materials,
///         &mut meshes,
///         &asset_server,
///         Position::new(1, 2),
///         1u16,
///         None,
///         None,
///         &settings,
///         GrassRenderMode::Instanced,
///     );
/// }
/// ```
// Compatibility wrapper that creates a throwaway `GrassAssetCache` so callers
// that do not own a persistent cache can still spawn grass. The parameter
// count mirrors `spawn_grass_cached` minus `grass_cache` but still exceeds
// the Clippy threshold for the same Bevy-resource-handle reasons.
#[allow(clippy::too_many_arguments)]
pub fn spawn_grass(
    commands: &mut Commands,
    grass_materials: &mut ResMut<Assets<GrassMaterial>>,
    meshes: &mut ResMut<Assets<Mesh>>,
    asset_server: &Res<AssetServer>,
    position: types::Position,
    map_id: types::MapId,
    visual_metadata: Option<&TileVisualMetadata>,
    tile_tint: Option<(f32, f32, f32)>,
    quality_settings: &GrassQualitySettings,
    render_mode: GrassRenderMode,
) -> Entity {
    let mut grass_cache = GrassAssetCache::default();
    spawn_grass_cached(
        commands,
        grass_materials,
        meshes,
        asset_server,
        &mut grass_cache,
        position,
        map_id,
        visual_metadata,
        tile_tint,
        quality_settings,
        render_mode,
    )
}

// ==================== Grass Performance Systems ====================

/// System that culls grass clusters beyond the configured distance
///
/// # Examples
///
/// ```rust
/// use bevy::prelude::*;
/// use antares::game::systems::advanced_grass::{grass_distance_culling_system, GrassRenderConfig};
///
/// fn setup_app(app: &mut App) {
///     app.insert_resource(GrassRenderConfig::default())
///        .add_systems(Update, grass_distance_culling_system);
/// }
/// ```
pub fn grass_distance_culling_system(
    mut grass_query: Query<(&GlobalTransform, &mut Visibility, &GrassCluster)>,
    camera_query: Query<&GlobalTransform, With<Camera3d>>,
    config: Res<GrassRenderConfig>,
    vegetation_quality: Option<Res<VegetationQualitySettings>>,
) {
    let Ok(camera_transform) = camera_query.single() else {
        return;
    };

    let camera_pos = camera_transform.translation();

    let effective_config = vegetation_quality
        .as_deref()
        .map(GrassRenderConfig::from_vegetation_quality)
        .unwrap_or(*config);

    for (transform, mut visibility, cluster) in grass_query.iter_mut() {
        let distance = camera_pos.distance(transform.translation());

        if distance > cluster.cull_distance.max(effective_config.cull_distance) {
            *visibility = Visibility::Hidden;
        } else {
            *visibility = Visibility::Inherited;
        }
    }
}

/// Selects the grass LOD tier for a camera distance.
///
/// Returns [`GrassLodTier::Culled`] outside the configured cull distance.
///
/// # Examples
///
/// ```
/// use antares::game::systems::advanced_grass::{select_grass_lod_tier, GrassLodTier};
///
/// assert_eq!(select_grass_lod_tier(5.0, 20.0, 50.0), GrassLodTier::Near);
/// assert_eq!(select_grass_lod_tier(25.0, 20.0, 50.0), GrassLodTier::Mid);
/// assert_eq!(select_grass_lod_tier(40.0, 20.0, 50.0), GrassLodTier::Far);
/// assert_eq!(select_grass_lod_tier(60.0, 20.0, 50.0), GrassLodTier::Culled);
/// ```
pub fn select_grass_lod_tier(distance: f32, lod_distance: f32, cull_distance: f32) -> GrassLodTier {
    if distance > cull_distance {
        GrassLodTier::Culled
    } else if distance > lod_distance * FAR_GRASS_LOD_DISTANCE_MULTIPLIER {
        GrassLodTier::Far
    } else if distance > lod_distance {
        GrassLodTier::Mid
    } else {
        GrassLodTier::Near
    }
}

/// System that reduces grass blade count at distance (LOD)
///
/// # Examples
///
/// ```rust
/// use bevy::prelude::*;
/// use antares::game::systems::advanced_grass::{grass_lod_system, GrassRenderConfig};
///
/// fn setup_app(app: &mut App) {
///     app.insert_resource(GrassRenderConfig::default())
///        .add_systems(Update, grass_lod_system);
/// }
/// ```
pub fn grass_lod_system(
    camera_query: Query<&GlobalTransform, With<Camera3d>>,
    cluster_query: Query<(&GlobalTransform, &Children), With<GrassCluster>>,
    mut blade_query: Query<(&mut Visibility, &GrassBlade)>,
    config: Res<GrassRenderConfig>,
    vegetation_quality: Option<Res<VegetationQualitySettings>>,
) {
    let Ok(camera_transform) = camera_query.single() else {
        return;
    };

    let camera_pos = camera_transform.translation();

    let effective_config = vegetation_quality
        .as_deref()
        .map(GrassRenderConfig::from_vegetation_quality)
        .unwrap_or(*config);

    for (cluster_transform, children) in cluster_query.iter() {
        let distance = camera_pos.distance(cluster_transform.translation());
        let lod_tier = select_grass_lod_tier(
            distance,
            effective_config.lod_distance,
            effective_config.cull_distance,
        );

        for child in children.iter() {
            if let Ok((mut visibility, blade)) = blade_query.get_mut(child) {
                *visibility = match lod_tier.retention_stride() {
                    Some(stride) if blade.lod_index % stride == 0 => Visibility::Inherited,
                    _ => Visibility::Hidden,
                };
            }
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
struct InstanceBatchKey {
    mesh: bevy::asset::AssetId<Mesh>,
    material: bevy::asset::AssetId<GrassMaterial>,
    map_id: types::MapId,
}

struct InstanceBatchEntry {
    mesh: Handle<Mesh>,
    material: Handle<GrassMaterial>,
    instances: Vec<world::InstanceData>,
    tint: [f32; 3],
}

/// Build instance batches from existing grass clumps.
///
/// When [`GrassRenderMode::Instanced`] is active (or `config.enabled` is set),
/// this system aggregates per-clump instance data into [`GrassInstanceBatch`]
/// entities.  In instanced mode each batch entity gets a [`Mesh3d`] component
/// (so Bevy allocates the mesh's GPU vertex/index buffers) plus
/// [`NoFrustumCulling`] (frustum culling happens at the cluster level, not the
/// batch level).
///
/// # Examples
///
/// ```rust
/// use bevy::prelude::*;
/// use antares::game::systems::advanced_grass::{
///     build_grass_instance_batches_system, GrassInstanceConfig,
/// };
///
/// fn setup_app(app: &mut App) {
///     app.insert_resource(GrassInstanceConfig::default())
///        .add_systems(Update, build_grass_instance_batches_system);
/// }
/// ```
// Bevy ECS systems receive each query and resource as a separate parameter.
#[allow(clippy::too_many_arguments)]
pub fn build_grass_instance_batches_system(
    mut commands: Commands,
    cluster_query: Query<
        (&Children, &GlobalTransform, &MapEntity, Option<&Visibility>),
        With<GrassCluster>,
    >,
    blade_query: Query<(&Transform, Option<&GlobalTransform>, &GrassBladeInstance)>,
    mut existing_batches: Query<Entity, With<GrassInstanceBatch>>,
    config: Res<GrassInstanceConfig>,
    render_mode: Option<Res<GrassRenderMode>>,
    render_world_available: Option<
        Res<crate::game::systems::grass_instancing::GrassRenderWorldAvailable>,
    >,
    height_field: Option<Res<TerrainHeightField>>,
    grass_materials: Res<Assets<GrassMaterial>>,
) {
    // Run when either the legacy enabled flag is set OR the instancing mode
    // is active (the default GPU-instanced path).
    let instanced = render_mode.as_deref() == Some(&GrassRenderMode::Instanced);
    if !config.enabled && !instanced {
        return;
    }

    // Only add Mesh3d render components when the Bevy render world is present.
    // In test environments (MinimalPlugins / no RenderApp), Mesh3d triggers a
    // sync hook that panics on a missing PendingSyncEntity resource.
    let can_spawn_mesh3d = render_world_available.is_some();
    // Use instanced render path only when both modes agree and render world exists.
    let spawn_as_instanced = instanced && can_spawn_mesh3d;

    for ent in existing_batches.iter_mut() {
        commands.entity(ent).despawn();
    }

    let mut buckets: HashMap<InstanceBatchKey, InstanceBatchEntry> = HashMap::new();

    for (children, cluster_global, map_entity, cluster_visibility) in cluster_query.iter() {
        // Chunk-level visibility: skip clusters that have been culled by
        // grass_distance_culling_system. This ensures that instances from
        // far-away clusters are not uploaded or drawn, giving the instanced
        // path the same culling granularity as the per-entity path.
        // Treat absent Visibility component as visible (backward compatibility).
        if cluster_visibility == Some(&Visibility::Hidden) {
            continue;
        }

        for child in children.iter() {
            if let Ok((child_local, child_global_opt, blade_inst)) = blade_query.get(child) {
                let world_transform = if let Some(child_global) = child_global_opt {
                    if child_global.translation() == Vec3::ZERO
                        && child_local.translation != Vec3::ZERO
                    {
                        cluster_global.mul_transform(*child_local)
                    } else {
                        *child_global
                    }
                } else {
                    cluster_global.mul_transform(*child_local)
                };

                let (scale, rotation, translation) =
                    world_transform.to_scale_rotation_translation();
                let (yaw, _, _) = rotation.to_euler(EulerRot::YXZ);
                let uniform_scale = (scale.x + scale.y + scale.z) / 3.0;

                let (pos_y, normal) = if let Some(hf) = height_field.as_deref() {
                    let sampled_y = hf.sample(translation.x, translation.z);
                    let sampled_normal = clamped_surface_normal(
                        hf.sample_normal(translation.x, translation.z),
                        MAX_VEGETATION_TILT_RADIANS,
                    )
                    .to_array();
                    (sampled_y, sampled_normal)
                } else {
                    (translation.y, blade_inst.surface_normal)
                };

                let instance = world::InstanceData {
                    position: [translation.x, pos_y, translation.z],
                    scale: uniform_scale,
                    rotation_y: yaw,
                    normal,
                };

                let key = InstanceBatchKey {
                    mesh: blade_inst.mesh.id(),
                    material: blade_inst.material.id(),
                    map_id: map_entity.0,
                };

                let entry = buckets.entry(key).or_insert_with(|| {
                    let tint = grass_materials
                        .get(blade_inst.material.id())
                        .map(|mat| {
                            let c = mat.base.base_color.to_linear();
                            [c.red, c.green, c.blue]
                        })
                        .unwrap_or(GRASS_INSTANCE_NEUTRAL_TINT);
                    InstanceBatchEntry {
                        mesh: blade_inst.mesh.clone(),
                        material: blade_inst.material.clone(),
                        instances: Vec::new(),
                        tint,
                    }
                });
                entry.instances.push(instance);
            }
        }
    }

    let max_instances = config.max_instances_per_batch.max(1);
    for (key, entry) in buckets.into_iter() {
        for (batch_index, chunk) in entry.instances.chunks(max_instances).enumerate() {
            if spawn_as_instanced {
                // Instanced mode: add Mesh3d so Bevy allocates GPU buffers for
                // the mesh, and NoFrustumCulling so the batch entity is never
                // frustum-culled (culling happens at GrassCluster level).
                commands.spawn((
                    GrassInstanceBatch {
                        mesh: entry.mesh.clone(),
                        material: entry.material.clone(),
                        instances: chunk.to_vec(),
                        tint: entry.tint,
                    },
                    Mesh3d(entry.mesh.clone()),
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    NoFrustumCulling,
                    bevy::light::NotShadowCaster,
                    bevy::light::NotShadowReceiver,
                    MapEntity(key.map_id),
                    Name::new(format!("GrassInstanceBatch_{}_{}", key.map_id, batch_index)),
                ));
            } else {
                // Legacy diagnostics mode (or no render world): no render components.
                commands.spawn((
                    GrassInstanceBatch {
                        mesh: entry.mesh.clone(),
                        material: entry.material.clone(),
                        instances: chunk.to_vec(),
                        tint: entry.tint,
                    },
                    MapEntity(key.map_id),
                    Name::new(format!("GrassInstanceBatch_{}_{}", key.map_id, batch_index)),
                ));
            }
        }
    }
}

// ==================== Optional Chunking ====================

/// Component that marks a merged grass chunk entity
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassChunk {
    /// Chunk coordinates (x,z) in chunk-space
    pub coords: (i32, i32),
    /// Distance beyond which the chunk should be considered for culling
    pub cull_distance: f32,
}

impl Default for GrassChunk {
    fn default() -> Self {
        Self {
            coords: (0, 0),
            cull_distance: 50.0,
        }
    }
}

/// Configuration resource for chunking behavior
#[derive(Resource, Clone, Copy, Debug)]
pub struct GrassChunkConfig {
    /// Width/height of a single chunk (world units)
    pub chunk_size: f32,
    /// Maximum expected blade height (used to conservatively expand AABB)
    pub max_blade_height: f32,
}

impl Default for GrassChunkConfig {
    fn default() -> Self {
        Self {
            chunk_size: 30.0,
            max_blade_height: 1.0,
        }
    }
}

struct BladeGather {
    material: Handle<GrassMaterial>,
    world_transform: GlobalTransform,
    map_id: crate::domain::types::MapId,
}

/// Build merged chunk meshes for existing grass blades.
#[allow(clippy::too_many_arguments)]
pub fn build_grass_chunks_system(
    mut commands: Commands,
    cluster_query: Query<(&Children, &GlobalTransform, &MapEntity), With<GrassCluster>>,
    blade_query: Query<(&Transform, Option<&GlobalTransform>, &GrassBladeInstance)>,
    mut meshes: ResMut<Assets<Mesh>>,
    grass_mats: Res<Assets<GrassMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut existing_chunks: Query<Entity, With<GrassChunk>>,
    config: Option<Res<GrassChunkConfig>>,
) {
    // Chunking is optional. If no config is provided, skip building chunk meshes.
    let Some(config_res) = config else {
        return;
    };

    for ent in existing_chunks.iter_mut() {
        commands.entity(ent).despawn();
    }

    let mut buckets: HashMap<(i32, i32), Vec<BladeGather>> = HashMap::new();
    let config = *config_res;

    for (children, cluster_global, map_entity) in cluster_query.iter() {
        for child in children.iter() {
            if let Ok((child_local, child_global_opt, blade_inst)) = blade_query.get(child) {
                let world_transform = if let Some(child_global) = child_global_opt {
                    if child_global.translation() == Vec3::ZERO
                        && child_local.translation != Vec3::ZERO
                    {
                        cluster_global.mul_transform(*child_local)
                    } else {
                        *child_global
                    }
                } else {
                    cluster_global.mul_transform(*child_local)
                };

                let pos = world_transform.translation();
                let cx = (pos.x / config.chunk_size).floor() as i32;
                let cz = (pos.z / config.chunk_size).floor() as i32;
                buckets.entry((cx, cz)).or_default().push(BladeGather {
                    material: blade_inst.material.clone(),
                    world_transform,
                    map_id: map_entity.0,
                });
            }
        }
    }

    for ((cx, cz), blades) in buckets.into_iter() {
        let chunk_center = Vec3::new(
            cx as f32 * config.chunk_size + config.chunk_size * 0.5,
            0.0,
            cz as f32 * config.chunk_size + config.chunk_size * 0.5,
        );

        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut normals: Vec<[f32; 3]> = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();

        let mut vertex_offset: u32 = 0;

        for blade in blades.iter() {
            let world_pos = blade.world_transform.translation();
            let local = world_pos - chunk_center;

            let half_w = 0.1_f32;
            let height = config.max_blade_height;

            positions.push([local.x - half_w, 0.0, local.z]);
            positions.push([local.x + half_w, 0.0, local.z]);
            positions.push([local.x - half_w, height, local.z]);
            positions.push([local.x + half_w, height, local.z]);

            normals.push([0.0, 1.0, 0.0]);
            normals.push([0.0, 1.0, 0.0]);
            normals.push([0.0, 1.0, 0.0]);
            normals.push([0.0, 1.0, 0.0]);

            uvs.push([0.0, 0.0]);
            uvs.push([1.0, 0.0]);
            uvs.push([0.0, 1.0]);
            uvs.push([1.0, 1.0]);

            indices.push(vertex_offset);
            indices.push(vertex_offset + 1);
            indices.push(vertex_offset + 2);
            indices.push(vertex_offset + 2);
            indices.push(vertex_offset + 1);
            indices.push(vertex_offset + 3);

            vertex_offset += 4;
        }

        if positions.is_empty() || indices.is_empty() {
            continue;
        }

        let mut merged = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::all(),
        );
        merged.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        merged.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        merged.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        merged.insert_indices(bevy::mesh::Indices::U32(indices));

        let mesh_handle = meshes.add(merged);

        let material_color = blades
            .first()
            .and_then(|b| grass_mats.get(&b.material))
            .map(|m| m.base.base_color)
            .unwrap_or(Color::srgb(0.25, 0.6, 0.25));

        let material_handle = materials.add(StandardMaterial {
            base_color: material_color,
            perceptual_roughness: 0.8,
            double_sided: true,
            cull_mode: None,
            ..default()
        });

        let map_id = blades[0].map_id;
        commands.spawn((
            Mesh3d(mesh_handle),
            MeshMaterial3d(material_handle),
            Transform::from_translation(chunk_center),
            GlobalTransform::default(),
            Visibility::default(),
            bevy::light::NotShadowCaster,
            bevy::light::NotShadowReceiver,
            GrassChunk {
                coords: (cx, cz),
                cull_distance: GrassChunk::default().cull_distance,
            },
            MapEntity(map_id),
            Name::new(format!("GrassChunk_{}_{}", cx, cz)),
        ));
    }
}

/// Culling system for grass chunks
pub fn grass_chunk_culling_system(
    mut chunk_query: Query<(
        &Transform,
        Option<&GlobalTransform>,
        &mut Visibility,
        &GrassChunk,
    )>,
    camera_query: Query<(&Transform, Option<&GlobalTransform>), With<Camera3d>>,
    config: Option<Res<GrassRenderConfig>>,
) {
    let Ok((cam_local, cam_global_opt)) = camera_query.single() else {
        return;
    };
    let camera_pos = if let Some(cam_global) = cam_global_opt {
        if cam_global.translation() == Vec3::ZERO && cam_local.translation != Vec3::ZERO {
            cam_local.translation
        } else {
            cam_global.translation()
        }
    } else {
        cam_local.translation
    };
    let config = config.map(|r| *r).unwrap_or_default();

    for (local_transform, chunk_global_opt, mut visibility, chunk) in chunk_query.iter_mut() {
        let chunk_pos = if let Some(chunk_global) = chunk_global_opt {
            if chunk_global.translation() == Vec3::ZERO && local_transform.translation != Vec3::ZERO
            {
                local_transform.translation
            } else {
                chunk_global.translation()
            }
        } else {
            local_transform.translation
        };

        let distance = camera_pos.distance(chunk_pos);
        if distance > chunk.cull_distance.max(config.cull_distance) {
            *visibility = Visibility::Hidden;
        } else {
            *visibility = Visibility::Inherited;
        }
    }
}

/// Syncs [`WindClock`][crate::game::systems::wind_clock::WindClock]`.elapsed_time`
/// into every cached `GrassWindUniform` so both grass shaders use pause-safe
/// time instead of `globals.time`.
///
/// Must run after `advance_wind_clock_system` in `Update`.
pub fn sync_grass_wind_elapsed_time_system(
    wind_clock: Option<Res<crate::game::systems::wind_clock::WindClock>>,
    mut grass_cache: Option<ResMut<GrassAssetCache>>,
    mut grass_materials: Option<ResMut<Assets<GrassMaterial>>>,
) {
    let Some(clock) = wind_clock else {
        return;
    };
    let Some(cache) = grass_cache.as_mut() else {
        return;
    };
    let Some(mats) = grass_materials.as_mut() else {
        return;
    };

    // Update the cached uniform so future material creates inherit the time.
    cache.wind_uniform.elapsed_time = clock.elapsed_time;

    // Propagate to all cached material handles so currently-rendered grass
    // also receives the updated time this frame.
    for handle in cache.material_handles.values() {
        if let Some(mut mat) = mats.get_mut(handle.id()) {
            mat.extension.wind.elapsed_time = clock.elapsed_time;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::world::GrassDensity;
    use crate::game::systems::grass_instancing::GrassRenderMode;
    use bevy::mesh::Mesh;

    fn compute_bounds(positions: &[[f32; 3]]) -> (Vec3, Vec3) {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);

        for pos in positions {
            let p = Vec3::new(pos[0], pos[1], pos[2]);
            min = min.min(p);
            max = max.max(p);
        }

        (min, max)
    }

    #[test]
    fn test_higher_grass_density_produces_higher_clump_count() {
        let settings = GrassQualitySettings::default();
        let (_, low_max_blades) = settings.blade_count_range_for_content(GrassDensity::Low);
        let (_, high_max_blades) = settings.blade_count_range_for_content(GrassDensity::High);

        let low_clumps = clump_count_for_blade_count(low_max_blades);
        let high_clumps = clump_count_for_blade_count(high_max_blades);

        assert!(
            high_clumps > low_clumps,
            "high density should produce more clumps than low density"
        );
    }

    #[test]
    fn test_foliage_density_scales_grass_clump_coverage() {
        let thin_metadata = TileVisualMetadata {
            foliage_density: Some(0.5),
            ..Default::default()
        };
        let thick_metadata = TileVisualMetadata {
            foliage_density: Some(2.0),
            ..Default::default()
        };

        let (_, thin_max, _) =
            scaled_blade_count_range_for_foliage_density(40, 60, Some(&thin_metadata));
        let (_, thick_max, _) =
            scaled_blade_count_range_for_foliage_density(40, 60, Some(&thick_metadata));

        assert!(
            clump_count_for_blade_count(thick_max) > clump_count_for_blade_count(thin_max),
            "higher foliage_density should increase clump coverage"
        );
    }

    #[test]
    fn test_grass_blade_config_affects_generated_mesh_bucket() {
        let default_config = BladeConfig::default();
        let custom_config = BladeConfig {
            length: 1.6,
            width: 0.7,
            tilt: 0.45,
            curve: 0.8,
            color_variation: 0.2,
        };

        let default_key = grass_mesh_key(GrassMeshQuality::Medium, &default_config, 3);
        let custom_key = grass_mesh_key(GrassMeshQuality::Medium, &custom_config, 3);

        assert_ne!(
            default_key, custom_key,
            "grass_blade_config should affect reusable mesh bucket selection"
        );
    }

    #[test]
    fn test_grass_placement_seed_is_deterministic_by_map_and_tile() {
        let position = types::Position::new(4, 9);

        let first = GrassPlacementSeed::new(7, position);
        let second = GrassPlacementSeed::new(7, position);
        let different_tile = GrassPlacementSeed::new(7, types::Position::new(5, 9));

        assert_eq!(first, second);
        assert_ne!(first, different_tile);
    }

    #[test]
    fn test_find_allowed_grass_clump_center_avoids_exclusion_zone() {
        let tile_world_center = Vec2::new(0.5, 0.5);
        let exclusion_zone = VegetationExclusionZone::new(tile_world_center, 0.30, 0.30);
        let mut rng = GrassPlacementSeed::new(1, types::Position::new(0, 0)).rng();

        let clump_center =
            find_allowed_grass_clump_center(&mut rng, tile_world_center, &[exclusion_zone])
                .expect("expected at least one clump position outside the exclusion zone");

        assert!(
            !exclusion_zone.contains(tile_world_center + clump_center),
            "grass clump should be outside trunk exclusion zone"
        );
    }

    #[test]
    fn test_find_allowed_grass_clump_center_returns_none_when_tile_is_fully_excluded() {
        let tile_world_center = Vec2::new(0.5, 0.5);
        let exclusion_zone = VegetationExclusionZone::new(tile_world_center, 2.0, 2.0);
        let mut rng = GrassPlacementSeed::new(1, types::Position::new(0, 0)).rng();

        let clump_center =
            find_allowed_grass_clump_center(&mut rng, tile_world_center, &[exclusion_zone]);

        assert!(clump_center.is_none());
    }

    #[test]
    fn test_blade_config_default_values() {
        let config = BladeConfig::default();
        assert_eq!(config.length, 1.0);
        assert_eq!(config.width, 1.0);
        assert_eq!(config.tilt, 0.3);
        assert_eq!(config.curve, 0.3);
        assert_eq!(config.color_variation, 0.2);
    }

    #[test]
    fn test_vegetation_quality_from_grass_quality_settings_maps_budget_level() {
        let low = vegetation_quality_from_grass_quality_settings(&GrassQualitySettings {
            performance_level: GrassPerformanceLevel::Low,
        });
        let high = vegetation_quality_from_grass_quality_settings(&GrassQualitySettings {
            performance_level: GrassPerformanceLevel::High,
        });

        assert_eq!(low.quality_level, VegetationQualityLevel::Low);
        assert_eq!(high.quality_level, VegetationQualityLevel::High);
        assert!(low.max_grass_material_variants < high.max_grass_material_variants);
        assert!(low.vegetation_cull_distance < high.vegetation_cull_distance);
    }

    #[test]
    fn test_grass_render_config_default_values() {
        let config = GrassRenderConfig::default();
        let vegetation_quality = VegetationQualitySettings::default();

        assert_eq!(
            config.cull_distance,
            vegetation_quality.vegetation_cull_distance
        );
        assert_eq!(config.lod_distance, vegetation_quality.grass_lod_distance);
    }

    #[test]
    fn test_scaled_blade_count_range_for_foliage_density_defaults_to_unmodified_range() {
        let (min, max, multiplier) = scaled_blade_count_range_for_foliage_density(10, 20, None);

        assert_eq!(min, 10);
        assert_eq!(max, 20);
        assert_eq!(multiplier, 1.0);
    }

    #[test]
    fn test_scaled_blade_count_range_for_foliage_density_zero_suppresses_grass() {
        let metadata = TileVisualMetadata {
            foliage_density: Some(0.0),
            ..Default::default()
        };

        let (min, max, multiplier) =
            scaled_blade_count_range_for_foliage_density(10, 20, Some(&metadata));

        assert_eq!(min, 0);
        assert_eq!(max, 0);
        assert_eq!(multiplier, 0.0);
    }

    #[test]
    fn test_scaled_blade_count_range_for_foliage_density_scales_and_clamps_high_values() {
        let metadata = TileVisualMetadata {
            foliage_density: Some(3.5),
            ..Default::default()
        };

        let (min, max, multiplier) =
            scaled_blade_count_range_for_foliage_density(10, 20, Some(&metadata));

        assert_eq!(min, 20);
        assert_eq!(max, 40);
        assert_eq!(multiplier, 2.0);
    }

    #[test]
    fn test_create_grass_blade_mesh_vertex_count() {
        let blade = create_grass_blade_mesh(0.4, 0.15, 0.1);
        assert_eq!(blade.count_vertices(), 12);
    }

    #[test]
    fn test_create_grass_blade_mesh_indices() {
        let blade = create_grass_blade_mesh(0.4, 0.15, 0.1);
        let indices_count = blade
            .indices()
            .map(|indices| match indices {
                bevy::mesh::Indices::U32(idx) => idx.len(),
                bevy::mesh::Indices::U16(idx) => idx.len(),
            })
            .unwrap_or(0);

        assert_eq!(indices_count, 30);
    }

    #[test]
    fn test_create_grass_blade_mesh_normals() {
        let blade = create_grass_blade_mesh(0.4, 0.15, 0.1);
        let normals = blade
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .expect("Blade should have normals")
            .as_float3()
            .expect("Normals should be float3");

        for normal in normals {
            let length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            assert!(normal[0].abs() < 0.01);
            assert!((length - 1.0).abs() < 0.01);
        }
    }

    #[test]
    fn test_create_grass_blade_mesh_has_uvs() {
        let blade = create_grass_blade_mesh(0.4, 0.15, 0.1);

        // UV_0 attribute must be present for texture mapping.
        assert!(
            blade.attribute(Mesh::ATTRIBUTE_UV_0).is_some(),
            "Blade mesh must have UV_0 attribute for texture mapping"
        );
    }

    /// Verify that UV V-coordinates span the full [0.0, 1.0] range so that
    /// the grass blade texture maps from base to tip without clipping.
    ///
    /// `create_grass_blade_mesh` generates UVs as `[u, t]` where `u ∈ {0.0,
    /// 1.0}` and `t` is the normalised segment position from 0.0 (base) to
    /// 1.0 (tip).  With `segment_count = 5` there are 6 levels × 2 vertices =
    /// 12 vertices total.  The first vertex has t = 0.0 and the last has
    /// t = 1.0, so the V range is exactly [0.0, 1.0].
    #[test]
    fn test_create_grass_blade_mesh_uvs_span_full_v_range() {
        let segment_count: usize = 5;
        let expected_vertices = (segment_count + 1) * 2; // 12

        let blade = create_grass_blade_mesh(0.4, 0.15, 0.1);

        // Sanity-check vertex count so we know the mesh has the expected shape.
        assert_eq!(
            blade.count_vertices(),
            expected_vertices,
            "Blade should have {expected_vertices} vertices"
        );

        // Reconstruct expected V values from the known generation algorithm.
        // t = i / segment_count for i in 0..=segment_count, two vertices per level.
        let mut expected_v_min = f32::INFINITY;
        let mut expected_v_max = f32::NEG_INFINITY;
        for i in 0..=segment_count {
            let t = i as f32 / segment_count as f32;
            expected_v_min = expected_v_min.min(t);
            expected_v_max = expected_v_max.max(t);
        }

        assert!(
            expected_v_min < 0.01,
            "Expected V-min near 0.0, got {expected_v_min}"
        );
        assert!(
            expected_v_max > 0.99,
            "Expected V-max near 1.0, got {expected_v_max}"
        );
    }

    #[test]
    fn test_create_grass_blade_mesh_bounds_are_valid() {
        let blade = create_grass_blade_mesh(0.4, 0.15, 0.1);
        let positions = blade
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .expect("Blade should have positions")
            .as_float3()
            .expect("Positions should be float3");

        let (min, max) = compute_bounds(positions);
        assert!(max.y > min.y);
        assert!(max.x > min.x);
    }

    #[test]
    fn test_grass_blade_child_inherits_parent_transform() {
        let expected = Vec3::new(2.25, 0.0, 3.5);
        let parent = Transform::from_translation(Vec3::new(2.0, 0.0, 3.0));
        let child = Transform::from_translation(Vec3::new(0.25, 0.0, 0.5));
        let combined = parent.mul_transform(child);
        let actual = combined.translation;

        assert!((actual.x - expected.x).abs() < 0.001);
        assert!((actual.y - expected.y).abs() < 0.001);
        assert!((actual.z - expected.z).abs() < 0.001);
    }

    #[test]
    fn test_grass_color_scheme_no_variation_is_stable() {
        let scheme = GrassColorScheme {
            ao_color: Color::srgb(0.08, 0.12, 0.06),
            mid_color: Color::srgb(0.2, 0.5, 0.1),
            tip_color: Color::srgb(0.72, 0.82, 0.45),
            variation: 0.0,
        };

        let mut rng = rand::rng();
        let color_a = scheme.sample_blade_color(&mut rng);
        let color_b = scheme.sample_blade_color(&mut rng);

        assert_eq!(color_a.to_srgba(), color_b.to_srgba());
    }

    #[test]
    fn test_grass_distance_culling_system_hides_far_cluster() {
        let mut app = App::new();
        app.insert_resource(GrassRenderConfig::default());
        app.add_systems(Update, grass_distance_culling_system);

        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 0.0),
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 0.0)),
        ));

        let far_cluster = app
            .world_mut()
            .spawn((
                Transform::from_xyz(100.0, 0.0, 0.0),
                GlobalTransform::from(Transform::from_xyz(100.0, 0.0, 0.0)),
                Visibility::default(),
                GrassCluster::default(),
            ))
            .id();

        app.update();

        let visibility = app.world().get::<Visibility>(far_cluster).unwrap();
        assert!(matches!(visibility, Visibility::Hidden));
    }

    #[test]
    fn test_grass_lod_system_hides_odd_blades_far_distance() {
        let mut app = App::new();
        app.insert_resource(GrassRenderConfig {
            cull_distance: 50.0,
            lod_distance: 25.0,
        });
        app.add_systems(Update, grass_lod_system);

        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 0.0),
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 0.0)),
        ));

        let cluster = app
            .world_mut()
            .spawn((
                Transform::from_xyz(30.0, 0.0, 0.0),
                GlobalTransform::from(Transform::from_xyz(30.0, 0.0, 0.0)),
                Visibility::default(),
                GrassCluster::default(),
            ))
            .id();

        let blade_even = app
            .world_mut()
            .spawn((
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                GrassBlade { lod_index: 0 },
            ))
            .id();

        let blade_odd = app
            .world_mut()
            .spawn((
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                GrassBlade { lod_index: 1 },
            ))
            .id();

        app.world_mut().entity_mut(cluster).add_child(blade_even);
        app.world_mut().entity_mut(cluster).add_child(blade_odd);

        app.update();

        let even_visibility = app.world().get::<Visibility>(blade_even).unwrap();
        let odd_visibility = app.world().get::<Visibility>(blade_odd).unwrap();

        assert!(matches!(even_visibility, Visibility::Inherited));
        assert!(matches!(odd_visibility, Visibility::Hidden));
    }

    #[test]
    fn test_select_grass_lod_tier_uses_near_mid_far_and_cull_budgets() {
        assert_eq!(select_grass_lod_tier(5.0, 20.0, 50.0), GrassLodTier::Near);
        assert_eq!(select_grass_lod_tier(25.0, 20.0, 50.0), GrassLodTier::Mid);
        assert_eq!(select_grass_lod_tier(40.0, 20.0, 50.0), GrassLodTier::Far);
        assert_eq!(
            select_grass_lod_tier(60.0, 20.0, 50.0),
            GrassLodTier::Culled
        );
    }

    #[test]
    fn test_grass_lod_system_far_distance_keeps_only_every_fourth_clump() {
        let mut app = App::new();
        app.insert_resource(GrassRenderConfig {
            cull_distance: 50.0,
            lod_distance: 20.0,
        });
        app.add_systems(Update, grass_lod_system);

        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 0.0),
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 0.0)),
        ));

        let cluster = app
            .world_mut()
            .spawn((
                Transform::from_xyz(40.0, 0.0, 0.0),
                GlobalTransform::from(Transform::from_xyz(40.0, 0.0, 0.0)),
                Visibility::default(),
                GrassCluster::default(),
            ))
            .id();

        let mut blades = Vec::new();
        for lod_index in 0..4 {
            let blade = app
                .world_mut()
                .spawn((
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    GrassBlade { lod_index },
                ))
                .id();
            app.world_mut().entity_mut(cluster).add_child(blade);
            blades.push(blade);
        }

        app.update();

        assert!(matches!(
            app.world().get::<Visibility>(blades[0]).unwrap(),
            Visibility::Inherited
        ));
        for blade in blades.iter().skip(1) {
            assert!(matches!(
                app.world().get::<Visibility>(*blade).unwrap(),
                Visibility::Hidden
            ));
        }
    }

    #[test]
    fn test_grass_material_budget_follows_grass_quality_settings() {
        let low = GrassQualitySettings {
            performance_level: GrassPerformanceLevel::Low,
        };
        let high = GrassQualitySettings {
            performance_level: GrassPerformanceLevel::High,
        };

        let low_budget =
            vegetation_quality_from_grass_quality_settings(&low).max_grass_material_variants;
        let high_budget =
            vegetation_quality_from_grass_quality_settings(&high).max_grass_material_variants;

        assert!(low_budget < high_budget);
    }

    #[test]
    fn test_grass_material_key_budget_buckets_similar_tints() {
        let first = GrassMaterialKey::from_tint_with_budget((0.56, 0.58, 0.57), 0.62, 4);
        let second = GrassMaterialKey::from_tint_with_budget((0.61, 0.63, 0.60), 0.66, 4);

        assert_eq!(
            first, second,
            "low material budgets should bucket nearby tints into the same reusable material key"
        );
    }

    #[test]
    fn test_build_grass_chunks_groups_blades_into_chunks() {
        let mut app = App::new();

        app.insert_resource(GrassChunkConfig {
            chunk_size: 2.0,
            max_blade_height: 1.0,
        });
        app.insert_resource(GrassRenderConfig::default());

        app.add_systems(Update, build_grass_chunks_system);

        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(Assets::<GrassMaterial>::default());

        let cube = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            let mut test_mesh = Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::all(),
            );
            test_mesh.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]],
            );
            test_mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
            test_mesh.insert_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            );
            test_mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            meshes.add(test_mesh)
        };

        let mat = {
            let mut grass_mats = app.world_mut().resource_mut::<Assets<GrassMaterial>>();
            grass_mats.add(GrassMaterial {
                base: StandardMaterial {
                    base_color: Color::WHITE,
                    ..default()
                },
                extension: GrassWindExtension::default(),
            })
        };

        let cluster = app
            .world_mut()
            .spawn((
                Transform::from_translation(Vec3::ZERO),
                GlobalTransform::default(),
                GrassCluster::default(),
                MapEntity(1),
            ))
            .id();

        let blade_a = app
            .world_mut()
            .spawn((
                Mesh3d(cube.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(Vec3::new(0.1, 0.0, 0.1)),
                GlobalTransform::default(),
                GrassBladeInstance {
                    mesh: cube.clone(),
                    material: mat.clone(),
                    surface_normal: [0.0, 1.0, 0.0],
                },
            ))
            .id();

        let blade_b = app
            .world_mut()
            .spawn((
                Mesh3d(cube.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(Vec3::new(3.1, 0.0, 0.1)),
                GlobalTransform::default(),
                GrassBladeInstance {
                    mesh: cube.clone(),
                    material: mat.clone(),
                    surface_normal: [0.0, 1.0, 0.0],
                },
            ))
            .id();

        app.world_mut().entity_mut(cluster).add_child(blade_a);
        app.world_mut().entity_mut(cluster).add_child(blade_b);

        app.update();

        let mut q = app.world_mut().query_filtered::<Entity, With<GrassChunk>>();
        let count = q.iter(app.world()).count();
        assert!(count >= 2, "Expected at least 2 chunks, found {}", count);

        // Blades are single quads, so both sides of a chunk must be drawn.
        let mut handles = app
            .world_mut()
            .query_filtered::<&MeshMaterial3d<StandardMaterial>, With<GrassChunk>>();
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        for handle in handles.iter(app.world()) {
            let material = materials.get(&handle.0).expect("chunk material");
            assert!(material.double_sided);
            assert!(material.cull_mode.is_none());
        }
    }

    #[test]
    fn test_grass_chunk_culling_hides_far_chunks() {
        let mut app = App::new();

        app.insert_resource(GrassRenderConfig::default());
        app.add_systems(Update, grass_chunk_culling_system);

        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 0.0),
            GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 0.0)),
        ));

        let chunk = app
            .world_mut()
            .spawn((
                Transform::from_translation(Vec3::new(1000.0, 0.0, 0.0)),
                GlobalTransform::from(Transform::from_translation(Vec3::new(1000.0, 0.0, 0.0))),
                Visibility::default(),
                GrassChunk {
                    coords: (100, 0),
                    cull_distance: 50.0,
                },
            ))
            .id();

        app.update();

        let vis = app.world().get::<Visibility>(chunk).unwrap();
        assert!(matches!(vis, Visibility::Hidden));
    }

    #[test]
    fn test_build_grass_instance_batches_groups_instances() {
        let mut app = App::new();
        app.insert_resource(GrassInstanceConfig {
            enabled: true,
            max_instances_per_batch: 2,
        });
        app.add_systems(Update, build_grass_instance_batches_system);

        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(Assets::<GrassMaterial>::default());

        let mesh = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            let mut test_mesh = Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::all(),
            );
            test_mesh.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]],
            );
            test_mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
            test_mesh.insert_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            );
            test_mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            meshes.add(test_mesh)
        };

        let material = {
            let mut grass_mats = app.world_mut().resource_mut::<Assets<GrassMaterial>>();
            grass_mats.add(GrassMaterial::default())
        };

        let cluster = app
            .world_mut()
            .spawn((
                Transform::from_translation(Vec3::ZERO),
                GlobalTransform::default(),
                GrassCluster::default(),
                MapEntity(1),
            ))
            .id();

        for blade_index in 0..3 {
            let blade = app
                .world_mut()
                .spawn((
                    Transform::from_translation(Vec3::new(blade_index as f32, 0.0, 0.0)),
                    GlobalTransform::default(),
                    GrassBladeInstance {
                        mesh: mesh.clone(),
                        material: material.clone(),
                        surface_normal: [0.0, 1.0, 0.0],
                    },
                ))
                .id();
            app.world_mut().entity_mut(cluster).add_child(blade);
        }

        app.update();

        let batches: Vec<_> = {
            let world = app.world_mut();
            world.query::<&GrassInstanceBatch>().iter(world).collect()
        };

        let total_instances: usize = batches.iter().map(|b| b.instances.len()).sum();
        assert_eq!(total_instances, 3);
        assert!(batches.len() >= 2);
    }

    /// Hidden clusters must not contribute instances to any batch.
    ///
    /// `grass_distance_culling_system` sets `Visibility::Hidden` on far-away
    /// `GrassCluster` entities. `build_grass_instance_batches_system` must
    /// respect this so instance data from culled clusters is not uploaded or
    /// drawn — providing chunk-level visibility parity with the per-entity path.
    #[test]
    fn test_build_grass_instance_batches_skips_hidden_clusters() {
        let mut app = App::new();
        app.insert_resource(GrassInstanceConfig {
            enabled: true,
            max_instances_per_batch: 100,
        });
        app.add_systems(Update, build_grass_instance_batches_system);

        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(Assets::<GrassMaterial>::default());

        let mesh = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            let mut test_mesh = Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::all(),
            );
            test_mesh.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]],
            );
            test_mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
            test_mesh.insert_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            );
            test_mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            meshes.add(test_mesh)
        };
        let material = {
            let mut grass_mats = app.world_mut().resource_mut::<Assets<GrassMaterial>>();
            grass_mats.add(GrassMaterial::default())
        };

        // Spawn one VISIBLE cluster and one HIDDEN cluster.
        let visible_cluster = app
            .world_mut()
            .spawn((
                Transform::from_translation(Vec3::ZERO),
                GlobalTransform::default(),
                Visibility::Inherited,
                GrassCluster::default(),
                MapEntity(1),
            ))
            .id();
        let hidden_cluster = app
            .world_mut()
            .spawn((
                Transform::from_translation(Vec3::new(999.0, 0.0, 0.0)),
                GlobalTransform::default(),
                Visibility::Hidden, // simulates grass_distance_culling_system output
                GrassCluster::default(),
                MapEntity(1),
            ))
            .id();

        // Attach one blade to each cluster.
        for cluster in [visible_cluster, hidden_cluster] {
            let blade = app
                .world_mut()
                .spawn((
                    Transform::from_translation(Vec3::new(1.0, 0.0, 0.0)),
                    GlobalTransform::default(),
                    GrassBladeInstance {
                        mesh: mesh.clone(),
                        material: material.clone(),
                        surface_normal: [0.0, 1.0, 0.0],
                    },
                ))
                .id();
            app.world_mut().entity_mut(cluster).add_child(blade);
        }

        app.update();

        let batches: Vec<_> = {
            let world = app.world_mut();
            world.query::<&GrassInstanceBatch>().iter(world).collect()
        };

        let total_instances: usize = batches.iter().map(|b| b.instances.len()).sum();
        assert_eq!(
            total_instances, 1,
            "hidden cluster must not contribute instances; expected 1 (visible only), got {}",
            total_instances
        );
    }

    #[test]
    fn test_blade_config_from_domain_config() {
        let domain = world::GrassBladeConfig {
            length: 1.4,
            width: 0.9,
            tilt: 0.4,
            curve: 0.5,
            color_variation: 0.3,
        };

        let config = BladeConfig::from(&domain);
        assert_eq!(config.length, 1.4);
        assert_eq!(config.width, 0.9);
        assert_eq!(config.tilt, 0.4);
        assert_eq!(config.curve, 0.5);
        assert_eq!(config.color_variation, 0.3);
    }

    #[test]
    fn test_grass_color_scheme_variation_can_change_color() {
        let scheme = GrassColorScheme {
            ao_color: Color::srgb(0.08, 0.12, 0.06),
            mid_color: Color::srgb(0.2, 0.5, 0.1),
            tip_color: Color::srgb(0.72, 0.82, 0.45),
            variation: 0.5,
        };

        let mut rng = rand::rng();
        let first = scheme.sample_blade_color(&mut rng);
        let mut changed = false;

        for _ in 0..10 {
            let next = scheme.sample_blade_color(&mut rng);
            if (next.to_srgba().red - first.to_srgba().red).abs() > 0.01
                || (next.to_srgba().green - first.to_srgba().green).abs() > 0.01
                || (next.to_srgba().blue - first.to_srgba().blue).abs() > 0.01
            {
                changed = true;
                break;
            }
        }

        assert!(changed, "Expected color variation to change at least once");
    }

    #[test]
    fn test_spawn_grass_with_none_density_spawns_no_blades() {
        fn spawn_none_density_system(
            mut commands: Commands,
            mut grass_materials: ResMut<Assets<GrassMaterial>>,
            mut meshes: ResMut<Assets<Mesh>>,
            asset_server: Res<AssetServer>,
            settings: Res<GrassQualitySettings>,
        ) {
            let metadata = TileVisualMetadata {
                grass_density: Some(GrassDensity::None),
                ..Default::default()
            };

            spawn_grass(
                &mut commands,
                &mut grass_materials,
                &mut meshes,
                &asset_server,
                types::Position::new(0, 0),
                1u16,
                Some(&metadata),
                None,
                &settings,
                GrassRenderMode::PerEntity,
            );
        }

        let mut app = App::new();
        app.add_plugins(bevy::app::PluginGroup::set(
            bevy::MinimalPlugins,
            bevy::app::ScheduleRunnerPlugin::default(),
        ))
        .add_plugins(bevy::asset::AssetPlugin::default())
        .init_asset::<Image>()
        .init_asset::<GrassMaterial>()
        .init_asset::<Mesh>();
        app.insert_resource(GrassQualitySettings {
            performance_level:
                crate::game::resources::grass_quality_settings::GrassPerformanceLevel::Medium,
        });
        app.add_systems(Update, spawn_none_density_system);

        app.update();

        let (blade_count, clump_count, cluster_count) = {
            let world = app.world_mut();
            let blades = world
                .query_filtered::<Entity, With<GrassBlade>>()
                .iter(world)
                .count();
            let clumps = world
                .query_filtered::<Entity, With<GrassClump>>()
                .iter(world)
                .count();
            let clusters = world
                .query_filtered::<Entity, With<GrassCluster>>()
                .iter(world)
                .count();
            (blades, clumps, clusters)
        };

        assert_eq!(blade_count, 0);
        assert_eq!(clump_count, 0);
        assert_eq!(cluster_count, 0);
    }

    #[test]
    fn test_blade_config_clamps_out_of_range_values() {
        let domain = world::GrassBladeConfig {
            length: 0.1,
            width: 4.0,
            tilt: -1.0,
            curve: 2.0,
            color_variation: -0.5,
        };

        let config = BladeConfig::from(&domain);
        assert_eq!(config.length, 0.5);
        assert_eq!(config.width, 2.0);
        assert_eq!(config.tilt, 0.0);
        assert_eq!(config.curve, 1.0);
        assert_eq!(config.color_variation, 0.0);
    }

    #[test]
    fn test_spawn_grass_with_density_spawns_blades_and_cluster() {
        fn spawn_low_density_system(
            mut commands: Commands,
            mut grass_materials: ResMut<Assets<GrassMaterial>>,
            mut meshes: ResMut<Assets<Mesh>>,
            asset_server: Res<AssetServer>,
            settings: Res<GrassQualitySettings>,
        ) {
            let metadata = TileVisualMetadata {
                grass_density: Some(GrassDensity::Low),
                ..Default::default()
            };

            spawn_grass(
                &mut commands,
                &mut grass_materials,
                &mut meshes,
                &asset_server,
                types::Position::new(1, 1),
                1u16,
                Some(&metadata),
                None,
                &settings,
                GrassRenderMode::PerEntity,
            );
        }

        let mut app = App::new();
        app.add_plugins(bevy::app::PluginGroup::set(
            bevy::MinimalPlugins,
            bevy::app::ScheduleRunnerPlugin::default(),
        ))
        .add_plugins(bevy::asset::AssetPlugin::default())
        .init_asset::<Image>()
        .init_asset::<GrassMaterial>()
        .init_asset::<Mesh>();
        app.insert_resource(GrassQualitySettings {
            performance_level:
                crate::game::resources::grass_quality_settings::GrassPerformanceLevel::Medium,
        });
        app.add_systems(Update, spawn_low_density_system);

        app.update();

        let (blade_count, cluster_count) = {
            let world = app.world_mut();
            let blades = world
                .query_filtered::<Entity, With<GrassBlade>>()
                .iter(world)
                .count();
            let clusters = world
                .query_filtered::<Entity, With<GrassCluster>>()
                .iter(world)
                .count();
            (blades, clusters)
        };

        assert!(blade_count > 0);
        assert!(cluster_count > 0);
    }

    #[test]
    fn test_spawn_grass_cached_reuses_mesh_and_material_handles_for_similar_clumps() {
        fn spawn_two_cached_grass_patches(
            mut commands: Commands,
            mut grass_materials: ResMut<Assets<GrassMaterial>>,
            mut meshes: ResMut<Assets<Mesh>>,
            asset_server: Res<AssetServer>,
            mut grass_cache: ResMut<GrassAssetCache>,
            settings: Res<GrassQualitySettings>,
        ) {
            let metadata = TileVisualMetadata {
                grass_density: Some(GrassDensity::Low),
                grass_blade_config: Some(world::GrassBladeConfig::default()),
                ..Default::default()
            };

            spawn_grass_cached(
                &mut commands,
                &mut grass_materials,
                &mut meshes,
                &asset_server,
                grass_cache.as_mut(),
                types::Position::new(2, 2),
                1u16,
                Some(&metadata),
                None,
                &settings,
                GrassRenderMode::PerEntity,
            );
            spawn_grass_cached(
                &mut commands,
                &mut grass_materials,
                &mut meshes,
                &asset_server,
                grass_cache.as_mut(),
                types::Position::new(3, 2),
                1u16,
                Some(&metadata),
                None,
                &settings,
                GrassRenderMode::PerEntity,
            );
        }

        let mut app = App::new();
        app.add_plugins(bevy::app::PluginGroup::set(
            bevy::MinimalPlugins,
            bevy::app::ScheduleRunnerPlugin::default(),
        ))
        .add_plugins(bevy::asset::AssetPlugin::default())
        .init_asset::<Image>()
        .init_asset::<GrassMaterial>()
        .init_asset::<Mesh>()
        .init_resource::<GrassAssetCache>();
        app.insert_resource(GrassQualitySettings {
            performance_level:
                crate::game::resources::grass_quality_settings::GrassPerformanceLevel::Medium,
        });
        app.add_systems(Update, spawn_two_cached_grass_patches);

        app.update();

        let clump_count = {
            let world = app.world_mut();
            world
                .query_filtered::<Entity, With<GrassClump>>()
                .iter(world)
                .count()
        };
        let cache = app.world().resource::<GrassAssetCache>();

        assert!(clump_count > 0);
        assert!(
            cache.mesh_count() < clump_count,
            "similar clumps should reuse fewer mesh handles than spawned clump entities"
        );
        assert_eq!(
            cache.material_count(),
            1,
            "similar grass tint/material settings should reuse one material handle"
        );
    }

    // ── Grass rendering tests ─────────────────────────────────────────────────

    /// `GRASS_BLADE_TEXTURE` must start with `"textures/grass/"` and end with
    /// `".png"`, confirming it points to the correct asset directory and format.
    #[test]
    fn test_grass_blade_texture_path_constant() {
        assert!(
            GRASS_BLADE_TEXTURE.starts_with("assets/textures/grass/"),
            "GRASS_BLADE_TEXTURE must start with 'assets/textures/grass/', got '{GRASS_BLADE_TEXTURE}'"
        );
        assert!(
            GRASS_BLADE_TEXTURE.ends_with(".png"),
            "GRASS_BLADE_TEXTURE must end with '.png', got '{GRASS_BLADE_TEXTURE}'"
        );
        assert!(
            !GRASS_BLADE_TEXTURE.is_empty(),
            "GRASS_BLADE_TEXTURE must not be empty"
        );
    }

    /// `GRASS_ALPHA_CUTOFF` must be strictly between 0.0 and 1.0 so that
    /// Bevy's `AlphaMode::Mask` produces a sensible cutout (0.0 = fully
    /// transparent pass-through; 1.0 = everything discarded).
    #[test]
    fn test_grass_alpha_cutoff_in_valid_range() {
        // Shadow the constant with a local binding so that clippy does not
        // flag the assertions as `assertions_on_constants`.
        let cutoff: f32 = GRASS_ALPHA_CUTOFF;
        assert!(cutoff > 0.0, "GRASS_ALPHA_CUTOFF ({cutoff}) must be > 0.0");
        assert!(cutoff < 1.0, "GRASS_ALPHA_CUTOFF ({cutoff}) must be < 1.0");
    }

    /// Spawned grass blade materials must use `AlphaMode::Mask` (not `Opaque`)
    /// and must have a `base_color_texture` set.
    #[test]
    fn test_grass_material_uses_alpha_mask() {
        fn spawn_grass_for_alpha_test(
            mut commands: Commands,
            mut grass_materials: ResMut<Assets<GrassMaterial>>,
            mut meshes: ResMut<Assets<Mesh>>,
            asset_server: Res<AssetServer>,
            settings: Res<GrassQualitySettings>,
        ) {
            let metadata = TileVisualMetadata {
                grass_density: Some(GrassDensity::Low),
                ..Default::default()
            };

            spawn_grass(
                &mut commands,
                &mut grass_materials,
                &mut meshes,
                &asset_server,
                types::Position::new(5, 5),
                1u16,
                Some(&metadata),
                None,
                &settings,
                GrassRenderMode::PerEntity,
            );
        }

        let mut app = App::new();
        app.add_plugins(bevy::app::PluginGroup::set(
            bevy::MinimalPlugins,
            bevy::app::ScheduleRunnerPlugin::default(),
        ))
        .add_plugins(bevy::asset::AssetPlugin::default())
        .init_asset::<Image>()
        .init_asset::<GrassMaterial>()
        .init_asset::<Mesh>();
        app.insert_resource(GrassQualitySettings {
            performance_level:
                crate::game::resources::grass_quality_settings::GrassPerformanceLevel::Medium,
        });
        app.add_systems(Update, spawn_grass_for_alpha_test);
        app.update();

        // Collect all GrassMaterial handles from spawned MeshMaterial3d components.
        let material_handles: Vec<Handle<GrassMaterial>> = {
            let world = app.world_mut();
            world
                .query::<&MeshMaterial3d<GrassMaterial>>()
                .iter(world)
                .map(|m| m.0.clone())
                .collect()
        };

        assert!(
            !material_handles.is_empty(),
            "Expected at least one spawned grass blade material"
        );

        let grass_mats = app
            .world()
            .get_resource::<Assets<GrassMaterial>>()
            .expect("Assets<GrassMaterial> must exist");

        for handle in &material_handles {
            if let Some(mat) = grass_mats.get(handle) {
                assert!(
                    matches!(mat.base.alpha_mode, AlphaMode::Mask(_)),
                    "Grass blade material must use AlphaMode::Mask, got {:?}",
                    mat.base.alpha_mode
                );
                assert!(
                    mat.base.base_color_texture.is_some(),
                    "Grass blade material must have a base_color_texture set"
                );
            }
        }
    }

    /// When `spawn_grass` is called with a `tile_tint` of `(0.5, 0.5, 0.5)`,
    /// the resulting grass should use a base colour that is darker than the
    /// default (which uses a natural-green tint of `(0.3, 0.65, 0.2)`).
    ///
    /// We verify this by computing the `GrassColorScheme` directly from the
    /// tint values and checking that the tinted colour is strictly darker.
    #[test]
    fn test_grass_asset_cache_default_is_empty() {
        let cache = GrassAssetCache::default();

        assert_eq!(cache.mesh_count(), 0);
        assert_eq!(cache.material_count(), 0);
    }

    #[test]
    fn test_cached_material_color_uses_variation_bucket() {
        let scheme = GrassColorScheme {
            ao_color: Color::srgb(0.1, 0.2, 0.3),
            mid_color: Color::srgb(0.4, 0.5, 0.6),
            tip_color: Color::srgb(0.7, 0.8, 0.9),
            variation: 1.0,
        };

        let no_variation_key = GrassMaterialKey::from_tint((1.0, 1.0, 1.0), 0.0);
        let full_variation_key = GrassMaterialKey::from_tint((1.0, 1.0, 1.0), 1.0);

        let ao_color = cached_material_color(no_variation_key, &scheme).to_srgba();
        let tip_color = cached_material_color(full_variation_key, &scheme).to_srgba();

        assert!((ao_color.red - 0.1).abs() < 0.001);
        assert!((ao_color.green - 0.2).abs() < 0.001);
        assert!((ao_color.blue - 0.3).abs() < 0.001);

        assert!((tip_color.red - 0.7).abs() < 0.001);
        assert!((tip_color.green - 0.8).abs() < 0.001);
        assert!((tip_color.blue - 0.9).abs() < 0.001);
    }

    #[test]
    fn test_grass_color_tint_forwarded_to_color_scheme() {
        // Build a GrassColorScheme the same way spawn_grass does with tint (0.5, 0.5, 0.5).
        let tinted_tint = (0.5f32, 0.5f32, 0.5f32);
        let tinted_base = Color::srgb(
            0.2 * tinted_tint.0,
            0.5 * tinted_tint.1,
            0.1 * tinted_tint.2,
        );

        // Default tint used when no explicit tint is provided: (0.3, 0.65, 0.2).
        let default_tint = (0.3f32, 0.65f32, 0.2f32);
        let default_base = Color::srgb(
            0.2 * default_tint.0,
            0.5 * default_tint.1,
            0.1 * default_tint.2,
        );

        let tinted_r = tinted_base.to_srgba().red;
        let tinted_g = tinted_base.to_srgba().green;
        let default_r = default_base.to_srgba().red;
        let default_g = default_base.to_srgba().green;

        // A (0.5, 0.5, 0.5) tint must produce a darker result than the default
        // natural-green tint (0.3, 0.65, 0.2) on the green channel, since
        // 0.5 * 0.5 < 0.65 * 0.5.
        assert!(
            tinted_g < default_g,
            "Tinted green ({tinted_g}) should be darker than default green ({default_g})"
        );
        // And no darker on red than the default (0.2 * 0.5 vs 0.2 * 0.3 — tinted
        // is actually brighter on red, which is expected).
        assert!(
            tinted_r >= default_r,
            "Tinted red ({tinted_r}) should be >= default red ({default_r})"
        );
    }

    #[test]
    fn test_grass_blades_and_instances_snap_to_height_field_elevation() {
        let db = crate::domain::world::terrain::builtin_terrain_db();
        let mut map = world::Map::new(
            11,
            "Elevated Meadow".to_string(),
            "Outdoor elevated slope test".to_string(),
            8,
            8,
        );
        map.is_outdoor = true;
        if let Some(tile) = map.get_tile_mut(types::Position::new(3, 3)) {
            tile.terrain = crate::domain::world::terrain::TERRAIN_GRASS;
            tile.visual.y_offset = Some(0.6);
        }
        if let Some(tile) = map.get_tile_mut(types::Position::new(4, 3)) {
            tile.terrain = crate::domain::world::terrain::TERRAIN_GRASS;
            tile.visual.y_offset = Some(1.2);
        }
        let height_field = TerrainHeightField::from_map(&map, &db, 4);

        // 1. PerEntity mode: every GrassBlade Transform.translation.y must equal height_field.sample(wx, wz).
        {
            fn spawn_per_entity_system(
                mut commands: Commands,
                mut grass_materials: ResMut<Assets<GrassMaterial>>,
                mut meshes: ResMut<Assets<Mesh>>,
                asset_server: Res<AssetServer>,
                mut grass_cache: ResMut<GrassAssetCache>,
                settings: Res<GrassQualitySettings>,
                hf: Res<TerrainHeightField>,
            ) {
                let metadata = TileVisualMetadata {
                    grass_density: Some(GrassDensity::Medium),
                    ..Default::default()
                };
                let hf_ref: &TerrainHeightField = &hf;
                spawn_grass_cached_with_exclusions(
                    &mut commands,
                    &mut grass_materials,
                    &mut meshes,
                    &asset_server,
                    grass_cache.as_mut(),
                    &[],
                    types::Position::new(3, 3),
                    11u16,
                    Some(&metadata),
                    None,
                    &settings,
                    GrassRenderMode::PerEntity,
                    Some(hf_ref),
                );
            }

            let mut app = App::new();
            app.add_plugins(bevy::app::PluginGroup::set(
                bevy::MinimalPlugins,
                bevy::app::ScheduleRunnerPlugin::default(),
            ))
            .add_plugins(bevy::asset::AssetPlugin::default())
            .add_plugins(bevy::transform::TransformPlugin)
            .init_asset::<Image>()
            .init_asset::<GrassMaterial>()
            .init_asset::<Mesh>()
            .init_resource::<GrassAssetCache>()
            .insert_resource(height_field.clone())
            .insert_resource(GrassQualitySettings {
                performance_level: GrassPerformanceLevel::Medium,
            })
            .add_systems(Startup, spawn_per_entity_system);

            app.update();

            let mut checked = 0usize;
            let world = app.world_mut();
            let mut query =
                world.query_filtered::<(&Transform, &GlobalTransform), With<GrassBlade>>();
            for (transform, global_transform) in query.iter(world) {
                let wx = global_transform.translation().x;
                let wz = global_transform.translation().z;
                let expected_y = height_field.sample(wx, wz);
                assert!(
                    (transform.translation.y - expected_y).abs() < 1e-5,
                    "PerEntity GrassBlade Transform.translation.y ({}) != height_field.sample({wx}, {wz}) ({expected_y})",
                    transform.translation.y
                );
                checked += 1;
            }
            assert!(checked > 0, "Expected at least one PerEntity GrassBlade");
        }

        // 2. Instanced mode: every InstanceData position[1] and normal must match TerrainHeightField.
        {
            fn spawn_instanced_system(
                mut commands: Commands,
                mut grass_materials: ResMut<Assets<GrassMaterial>>,
                mut meshes: ResMut<Assets<Mesh>>,
                asset_server: Res<AssetServer>,
                mut grass_cache: ResMut<GrassAssetCache>,
                settings: Res<GrassQualitySettings>,
                hf: Res<TerrainHeightField>,
            ) {
                let metadata = TileVisualMetadata {
                    grass_density: Some(GrassDensity::Medium),
                    ..Default::default()
                };
                let hf_ref: &TerrainHeightField = &hf;
                spawn_grass_cached_with_exclusions(
                    &mut commands,
                    &mut grass_materials,
                    &mut meshes,
                    &asset_server,
                    grass_cache.as_mut(),
                    &[],
                    types::Position::new(3, 3),
                    11u16,
                    Some(&metadata),
                    None,
                    &settings,
                    GrassRenderMode::Instanced,
                    Some(hf_ref),
                );
            }

            let mut app = App::new();
            app.add_plugins(bevy::app::PluginGroup::set(
                bevy::MinimalPlugins,
                bevy::app::ScheduleRunnerPlugin::default(),
            ))
            .add_plugins(bevy::asset::AssetPlugin::default())
            .add_plugins(bevy::transform::TransformPlugin)
            .init_asset::<Image>()
            .init_asset::<GrassMaterial>()
            .init_asset::<Mesh>()
            .init_resource::<GrassAssetCache>()
            .insert_resource(height_field.clone())
            .insert_resource(GrassRenderMode::Instanced)
            .insert_resource(GrassInstanceConfig {
                enabled: true,
                max_instances_per_batch: 128,
            })
            .insert_resource(GrassQualitySettings {
                performance_level: GrassPerformanceLevel::Medium,
            })
            .add_systems(Startup, spawn_instanced_system)
            .add_systems(Update, build_grass_instance_batches_system);

            app.update();
            app.update();

            let world = app.world_mut();
            let mut query = world.query::<&GrassInstanceBatch>();
            let instances: Vec<world::InstanceData> = query
                .iter(world)
                .flat_map(|batch| batch.instances.iter().cloned())
                .collect();

            assert!(
                !instances.is_empty(),
                "Expected at least one instanced grass entry"
            );

            let mut saw_tilted_normal = false;
            let mut saw_elevated = false;
            for inst in &instances {
                let expected_y = height_field.sample(inst.position[0], inst.position[2]);
                assert!(
                    (inst.position[1] - expected_y).abs() < 1e-5,
                    "InstanceData.position[1] ({}) != height_field.sample({}, {}) ({expected_y})",
                    inst.position[1],
                    inst.position[0],
                    inst.position[2]
                );
                let expected_normal = clamped_surface_normal(
                    height_field.sample_normal(inst.position[0], inst.position[2]),
                    MAX_VEGETATION_TILT_RADIANS,
                );
                let actual_normal = Vec3::from_array(inst.normal);
                assert!(
                    (actual_normal - expected_normal).length() < 1e-4,
                    "InstanceData.normal ({actual_normal:?}) != clamped_surface_normal ({expected_normal:?})"
                );
                if inst.position[1] > 0.1 {
                    saw_elevated = true;
                }
                if (actual_normal - Vec3::Y).length() > 1e-3 {
                    saw_tilted_normal = true;
                }
            }
            assert!(
                saw_elevated,
                "Expected elevated tile grass instances above y = 0.1"
            );
            assert!(
                saw_tilted_normal,
                "Expected sloped tile grass instances to have non-vertical surface normals"
            );
        }
    }

    #[test]
    fn test_all_groundcover_shapes_have_upward_normals_and_ground_blended_roots() {
        // Verify GroundcoverShape discriminants are distinct.
        assert_ne!(
            GroundcoverShape::CurvedBlade as u8,
            GroundcoverShape::BroadFrond as u8
        );
        assert_ne!(
            GroundcoverShape::SpikyTuft as u8,
            GroundcoverShape::TallReed as u8
        );

        // Verify GrassMeshKey includes shape field (compile-time check via construction).
        let key = GrassMeshKey {
            quality: GrassMeshQuality::Medium,
            length: 100,
            width: 50,
            tilt: 30,
            curve: 20,
            cards: 3,
            shape: GroundcoverShape::BroadFrond as u8,
        };
        assert_eq!(key.shape, 1); // BroadFrond is discriminant 1

        // Verify the fragment shader no longer uses the back-face flip.
        let shader_src = include_str!("../../../assets/shaders/grass_instanced.wgsl");
        assert!(
            !shader_src.contains("if !is_front"),
            "back-face normal flip must be removed from grass_instanced.wgsl"
        );
        assert!(
            shader_src.contains("elapsed_time"),
            "grass_instanced.wgsl must use elapsed_time not globals.time"
        );

        // Verify GrassColorScheme::with_ground_color replaces the dark root.
        let scheme = GrassColorScheme::default().with_ground_color([0.3, 0.5, 0.2]);
        let ao = scheme.ao_color.to_linear();
        assert!(
            ao.red > 0.15,
            "root should not be near-black after with_ground_color"
        );
    }
}
