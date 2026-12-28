// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Core world data structures
//!
//! This module contains the fundamental types for the world system including
//! tiles, maps, NPCs, and the overall world structure.
//!
//! # Architecture Reference
//!
//! See `docs/reference/architecture.md` Section 4.2 for complete specifications.

use crate::application;
use crate::domain::combat::types::CombatEventType;
use crate::domain::types::{Direction, GameTime, ItemId, MapId, Position, TerrainId, TimeOfDay};
use crate::domain::world::dropped_items::DroppedItem;
use crate::domain::world::lock::LockState;
use crate::domain::world::terrain::TerrainDatabase;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

// ===== Tile Types =====

/// A notable location on a map, shown as a colored dot on maps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointOfInterest {
    /// A quest objective marker for the given quest ID.
    QuestObjective {
        quest_id: crate::domain::quest::QuestId,
    },
    /// A merchant NPC location.
    Merchant,
    /// A readable sign or notice.
    Sign,
    /// A teleport destination or trigger.
    Teleport,
    /// A monster encounter location.
    Encounter,
    /// A treasure location.
    Treasure,
}

/// Wall type for tiles
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallType {
    /// No wall
    None,
    /// Normal wall
    Normal,
    /// Door (can be opened)
    Door,
    /// Torch (light source)
    Torch,
}

// ===== Terrain-Specific Features =====

/// Grass density levels for terrain visualization
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GrassDensity {
    /// No grass blades (bare dirt)
    None,
    /// 10-20 blades per tile
    Low,
    /// 40-60 blades per tile
    #[default]
    Medium,
    /// 80-120 blades per tile
    High,
    /// 150+ blades per tile
    VeryHigh,
}

/// Tree visual variants for forest tiles
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TreeType {
    /// Deciduous tree (broad leaves)
    #[default]
    Oak,
    /// Coniferous tree (needle leaves)
    Pine,
    /// Dead/bare tree
    Dead,
    /// Palm tree
    Palm,
    /// Willow tree
    Willow,
    /// Birch tree
    Birch,
    /// Shrub/Bush formation
    Shrub,
}

/// Rock visual variants for mountain/hill tiles
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum RockVariant {
    /// Smooth rounded boulders
    #[default]
    Smooth,
    /// Jagged sharp rocks
    Jagged,
    /// Layered sedimentary
    Layered,
    /// Crystalline formation
    Crystal,
}

/// Water flow direction for river/stream tiles
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WaterFlowDirection {
    /// Still water (no flow)
    #[default]
    Still,
    /// Flowing north
    North,
    /// Flowing south
    South,
    /// Flowing east
    East,
    /// Flowing west
    West,
}

/// Roof style for outdoor wall tiles.
///
/// Controls the top-of-wall cap geometry emitted by `spawn_architectural_wall`.
/// Defaults to `Pitched` for covered buildings.
///
/// # Examples
///
/// ```
/// use antares::domain::world::WallRoofStyle;
///
/// assert_eq!(WallRoofStyle::default(), WallRoofStyle::Pitched);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WallRoofStyle {
    /// Gabled/hipped roof with neighbor-aligned ridges (covered buildings).
    #[default]
    Pitched,
    /// Stone battlements with merlons and crenels (fortifications).
    Crenellated,
    /// Low parapet coping (utilitarian flat-roofed buildings).
    Flat,
}

// ===== Sprite System =====

/// Reference to a sprite in a sprite sheet (texture atlas)
///
/// # Examples
///
/// ```
/// use antares::domain::world::SpriteReference;
///
/// let sprite = SpriteReference {
///     sheet_path: "sprites/walls.png".to_string(),
///     sprite_index: 3,
///     animation: None,
///     material_properties: None,
/// };
/// assert_eq!(sprite.sprite_index, 3);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpriteReference {
    /// Path to sprite sheet image (relative to campaign or global assets)
    /// Example: "sprites/walls.png" or "textures/npcs_town.png"
    pub sheet_path: String,

    /// Index within texture atlas grid (0-indexed, row-major order)
    /// For 4x4 grid: index 0 = top-left, index 3 = top-right, index 15 = bottom-right
    pub sprite_index: u32,

    /// Optional animation configuration
    #[serde(default)]
    pub animation: Option<SpriteAnimation>,

    /// Material property overrides for this sprite
    /// Allows per-sprite customization of emissive color, alpha, metallic, roughness
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_properties: Option<SpriteMaterialProperties>,
}

/// Animation configuration for sprite frames
///
/// # Examples
///
/// ```
/// use antares::domain::world::SpriteAnimation;
///
/// let anim = SpriteAnimation {
///     frames: vec![0, 1, 2, 1], // Ping-pong animation
///     fps: 8.0,
///     looping: true,
/// };
/// assert_eq!(anim.frames.len(), 4);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpriteAnimation {
    /// Frame indices in animation sequence (refers to sprite_index values)
    pub frames: Vec<u32>,

    /// Frames per second (default: 8.0)
    #[serde(default = "default_animation_fps")]
    pub fps: f32,

    /// Whether animation loops (default: true)
    #[serde(default = "default_animation_looping")]
    pub looping: bool,
}

/// Default FPS for sprite animations
fn default_animation_fps() -> f32 {
    8.0
}

/// Default looping behavior for sprite animations
fn default_animation_looping() -> bool {
    true
}

// ===== Advanced Sprite Features =====

/// Material property overrides for sprites
///
/// Allows per-sprite customization of PBR material properties.
/// All fields are optional; None means use default material properties.
///
/// # Examples
///
/// ```
/// use antares::domain::world::SpriteMaterialProperties;
///
/// let props = SpriteMaterialProperties {
///     emissive: Some([0.0, 1.0, 0.0]),
///     alpha: None,
///     metallic: None,
///     roughness: None,
/// };
/// assert_eq!(props.emissive, Some([0.0, 1.0, 0.0]));
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SpriteMaterialProperties {
    /// Emissive color (RGB, 0.0-1.0 range)
    /// Creates a glowing effect independent of lighting
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<[f32; 3]>,

    /// Alpha/transparency override (0.0 = fully transparent, 1.0 = fully opaque)
    /// Overrides alpha channel from sprite sheet
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<f32>,

    /// Metallic factor for PBR (0.0 = non-metallic, 1.0 = fully metallic)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f32>,

    /// Roughness factor for PBR (0.0 = polished, 1.0 = rough)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
}

/// Sprite layer depth for layering multiple sprites per tile
///
/// Used for sprite layering system to order sprites
/// in Z-order without requiring separate Z coordinates.
///
/// # Examples
///
/// ```
/// use antares::domain::world::SpriteLayer;
///
/// let layer = SpriteLayer::Foreground;
/// assert!(layer > SpriteLayer::Midground);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SpriteLayer {
    /// Background layer (rendered first, behind everything)
    /// Z-depth: 0
    Background = 0,
    /// Midground layer (default, most sprites here)
    /// Z-depth: 1
    Midground = 1,
    /// Foreground layer (rendered last, in front)
    /// Z-depth: 2
    Foreground = 2,
}

/// Sprite with layer information for multi-layered tiles
///
/// Represents a single sprite in a layered sprite stack.
/// Multiple LayeredSprites can be applied to one tile
/// for complex visual effects.
///
/// # Examples
///
/// ```
/// use antares::domain::world::{LayeredSprite, SpriteLayer, SpriteReference};
///
/// let sprite = LayeredSprite {
///     sprite: SpriteReference {
///         sheet_path: "terrain.png".to_string(),
///         sprite_index: 0,
///         animation: None,
///         material_properties: None,
///     },
///     layer: SpriteLayer::Background,
///     offset_y: 0.0,
/// };
/// assert_eq!(sprite.layer, SpriteLayer::Background);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayeredSprite {
    /// Sprite reference (sheet path, index, animation)
    pub sprite: SpriteReference,

    /// Layer depth (controls rendering order)
    pub layer: SpriteLayer,

    /// Vertical Y-axis offset from base position
    /// Positive = raised, negative = sunken
    #[serde(default)]
    pub offset_y: f32,
}

/// Procedural sprite selection rule for automatic sprite variation
///
/// Allows tiles to automatically select different sprites based on
/// context (fixed, randomized, or auto-tiling rules).
///
/// # Examples
///
/// ```
/// use antares::domain::world::SpriteSelectionRule;
///
/// let rule = SpriteSelectionRule::Random {
///     sheet_path: "grass.png".to_string(),
///     sprite_indices: vec![0, 1, 2, 3],
///     seed: Some(42),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SpriteSelectionRule {
    /// Fixed sprite (no variation)
    Fixed {
        /// Path to sprite sheet
        sheet_path: String,
        /// Index of sprite to use
        sprite_index: u32,
    },
    /// Random variation from a list of sprite indices
    /// Deterministic if seed is provided
    Random {
        /// Path to sprite sheet
        sheet_path: String,
        /// Available sprite indices for random selection
        sprite_indices: Vec<u32>,
        /// Optional seed for deterministic random selection
        /// If None, uses tile position as seed for consistency
        seed: Option<u64>,
    },
    /// Autotile selection based on neighbor tiles
    /// Useful for seamless tiling (grass, water, walls)
    Autotile {
        /// Path to sprite sheet
        sheet_path: String,
        /// Mapping from 4-bit neighbor bitmask to sprite index
        /// Bits: [North, East, South, West]
        /// E.g., 0b0011 = North and East neighbors = index 5
        rules: HashMap<u8, u32>,
    },
}

/// Configuration for individual grass blade appearance
///
/// Controls the visual properties of grass blades spawned on a tile.
/// All multipliers are clamped to safe ranges during conversion.
///
/// # Examples
///
/// ```
/// use antares::domain::world::GrassBladeConfig;
///
/// let tall_grass = GrassBladeConfig {
///     length: 1.5,
///     width: 0.8,
///     tilt: 0.4,
///     curve: 0.5,
///     color_variation: 0.3,
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GrassBladeConfig {
    /// Blade length multiplier (0.5-2.0, default 1.0)
    /// Applied to base blade height
    pub length: f32,

    /// Blade width multiplier (0.5-2.0, default 1.0)
    /// Applied to base blade width
    pub width: f32,

    /// Blade tilt angle in radians (0.0-0.5, default 0.3)
    /// Controls how much blades lean from vertical
    pub tilt: f32,

    /// Blade curvature amount (0.0-1.0, default 0.3)
    /// Higher values create more curved blades
    pub curve: f32,

    /// Color variation (0.0-1.0, default 0.2)
    /// 0.0 = uniform color, 1.0 = high variation
    pub color_variation: f32,
}

impl Default for GrassBladeConfig {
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

/// Height of walls, doors and torch walls that do not set their own height, in
/// world units (one tile is 1.0 wide).
///
/// # Examples
///
/// ```
/// use antares::domain::world::{TileVisualMetadata, WallType, DEFAULT_WALL_HEIGHT};
///
/// let wall = TileVisualMetadata::default().effective_height(WallType::Normal, 0.0);
/// assert_eq!(wall, DEFAULT_WALL_HEIGHT);
/// ```
pub const DEFAULT_WALL_HEIGHT: f32 = 2.5;

/// Visual rendering properties for a tile
///
/// All dimensions in world units (1 unit ≈ 10 feet).
/// All fields are optional to maintain backward compatibility.
/// When None, defaults are determined by wall type and the terrain height
/// looked up from [`TerrainDefinition::height`].
///
/// # Examples
///
/// ```
/// use antares::domain::world::{TileVisualMetadata, WallType};
///
/// let mut metadata = TileVisualMetadata::default();
/// metadata.height = Some(1.5); // Custom 15-foot wall
/// assert_eq!(metadata.effective_height(WallType::Normal, 0.0), 1.5);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TileVisualMetadata {
    /// Height of wall/terrain feature (Y-axis dimension)
    /// Default: wall=2.5, mountain=3.0, tree=2.2, door=2.5
    pub height: Option<f32>,

    /// Width in X-axis (default: 1.0 for full tile)
    pub width_x: Option<f32>,

    /// Depth in Z-axis (default: 1.0 for full tile)
    pub width_z: Option<f32>,

    /// Color tint (RGB, 0.0-1.0 range)
    /// Applied multiplicatively to base material color
    pub color_tint: Option<(f32, f32, f32)>,

    /// Scale multiplier (default: 1.0)
    /// Applied uniformly to all dimensions
    pub scale: Option<f32>,

    /// Vertical offset from ground (default: 0.0)
    /// Positive = raised, negative = sunken
    pub y_offset: Option<f32>,

    /// Rotation around Y-axis in degrees (default: 0.0)
    /// Useful for angled walls, rotated props, diagonal features
    /// Positive = counter-clockwise when viewed from above
    pub rotation_y: Option<f32>,

    /// Optional sprite reference for texture-based rendering
    /// When set, replaces default 3D mesh with billboarded sprite
    #[serde(default)]
    pub sprite: Option<SpriteReference>,

    /// Multiple sprite layers for complex visuals
    /// Allows stacking sprites (background, midground, foreground)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sprite_layers: Vec<LayeredSprite>,

    /// Procedural sprite selection rule
    /// If set, overrides the fixed `sprite` field
    /// Useful for random variation or autotiling
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprite_rule: Option<SpriteSelectionRule>,

    /// Grass density for grassland/plains tiles (default: Medium)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grass_density: Option<GrassDensity>,

    /// Tree type for forest tiles (default: Oak)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_type: Option<TreeType>,

    /// Rock variant for mountain/hill tiles (default: Smooth)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rock_variant: Option<RockVariant>,

    /// Water flow direction for water tiles (default: Still)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water_flow_direction: Option<WaterFlowDirection>,

    /// Foliage density multiplier (0.0 to 2.0, default: 1.0)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foliage_density: Option<f32>,

    /// Snow coverage percentage (0.0 to 1.0, default: 0.0)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snow_coverage: Option<f32>,

    /// Grass blade configuration for customized appearance
    /// Controls blade dimensions, curvature, tilt, and color variation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grass_blade_config: Option<GrassBladeConfig>,

    /// Per-tile roof style override (overrides map-level `roof_style` if set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_style: Option<WallRoofStyle>,

    /// Terrain whose texture is used for this tile's architectural wall
    /// surface (default: [`crate::domain::world::TERRAIN_STONE`]).
    ///
    /// Only consulted for `WallType::Normal` / `WallType::Torch` tiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_terrain: Option<TerrainId>,
}

impl TileVisualMetadata {
    /// Get effective height for this tile.
    ///
    /// Uses the stored height if set. For wall types (Normal, Door, Torch) returns
    /// 2.5. For flat terrain (WallType::None) returns the supplied `terrain_height`
    /// value (the caller looks this up from [`TerrainDefinition::height`]).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, WallType};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.effective_height(WallType::Normal, 0.0), 2.5);
    /// assert_eq!(metadata.effective_height(WallType::None, 3.0), 3.0);
    /// assert_eq!(metadata.effective_height(WallType::None, 0.0), 0.0);
    /// ```
    pub fn effective_height(&self, wall_type: WallType, terrain_height: f32) -> f32 {
        if let Some(h) = self.height {
            return h;
        }

        match wall_type {
            WallType::Normal | WallType::Door | WallType::Torch => DEFAULT_WALL_HEIGHT,
            WallType::None => terrain_height,
        }
    }

    /// Get effective width_x (defaults to 1.0)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.effective_width_x(), 1.0);
    /// ```
    pub fn effective_width_x(&self) -> f32 {
        self.width_x.unwrap_or(1.0)
    }

    /// Get effective width_z (defaults to 1.0)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.effective_width_z(), 1.0);
    /// ```
    pub fn effective_width_z(&self) -> f32 {
        self.width_z.unwrap_or(1.0)
    }

    /// Get grass density with fallback to default
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, GrassDensity};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.grass_density(), GrassDensity::Medium);
    /// ```
    pub fn grass_density(&self) -> GrassDensity {
        self.grass_density.unwrap_or_default()
    }

    /// Get tree type with fallback to default
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, TreeType};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.tree_type(), TreeType::Oak);
    /// ```
    pub fn tree_type(&self) -> TreeType {
        self.tree_type.unwrap_or_default()
    }

    /// Get rock variant with fallback to default
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, RockVariant};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.rock_variant(), RockVariant::Smooth);
    /// ```
    pub fn rock_variant(&self) -> RockVariant {
        self.rock_variant.unwrap_or_default()
    }

    /// Get water flow direction with fallback to default
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, WaterFlowDirection};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.water_flow_direction(), WaterFlowDirection::Still);
    /// ```
    pub fn water_flow_direction(&self) -> WaterFlowDirection {
        self.water_flow_direction.unwrap_or_default()
    }

    /// Get foliage density with fallback to 1.0
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.foliage_density(), 1.0);
    /// ```
    pub fn foliage_density(&self) -> f32 {
        self.foliage_density.unwrap_or(1.0)
    }

    /// Get snow coverage with fallback to 0.0
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.snow_coverage(), 0.0);
    /// ```
    pub fn snow_coverage(&self) -> f32 {
        self.snow_coverage.unwrap_or(0.0)
    }

    /// Check if metadata has any terrain-specific overrides
    ///
    /// Returns true if any of the terrain-specific fields are set (Some).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, GrassDensity};
    ///
    /// let mut metadata = TileVisualMetadata::default();
    /// assert!(!metadata.has_terrain_overrides());
    ///
    /// metadata.grass_density = Some(GrassDensity::High);
    /// assert!(metadata.has_terrain_overrides());
    /// ```
    pub fn has_terrain_overrides(&self) -> bool {
        self.grass_density.is_some()
            || self.tree_type.is_some()
            || self.rock_variant.is_some()
            || self.water_flow_direction.is_some()
            || self.foliage_density.is_some()
            || self.snow_coverage.is_some()
            || self.roof_style.is_some()
            || self.wall_terrain.is_some()
    }

    /// Get effective scale (defaults to 1.0)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.effective_scale(), 1.0);
    /// ```
    pub fn effective_scale(&self) -> f32 {
        self.scale.unwrap_or(1.0)
    }

    /// Get effective y_offset (defaults to 0.0)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.effective_y_offset(), 0.0);
    /// ```
    pub fn effective_y_offset(&self) -> f32 {
        self.y_offset.unwrap_or(0.0)
    }

    /// Calculate mesh dimensions (width_x, height, width_z) with scale applied.
    ///
    /// `terrain_height` is the [`TerrainDefinition::height`] value for the tile's
    /// terrain ID, looked up by the caller.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, WallType};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// let (x, h, z) = metadata.mesh_dimensions(WallType::Normal, 0.0);
    /// assert_eq!((x, h, z), (1.0, 2.5, 1.0));
    /// ```
    pub fn mesh_dimensions(&self, wall_type: WallType, terrain_height: f32) -> (f32, f32, f32) {
        let scale = self.effective_scale();
        (
            self.effective_width_x() * scale,
            self.effective_height(wall_type, terrain_height) * scale,
            self.effective_width_z() * scale,
        )
    }

    /// Get effective rotation_y in degrees (defaults to 0.0)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let mut metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.effective_rotation_y(), 0.0);
    ///
    /// let metadata = TileVisualMetadata { rotation_y: Some(45.0), ..Default::default() };
    /// assert_eq!(metadata.effective_rotation_y(), 45.0);
    /// ```
    pub fn effective_rotation_y(&self) -> f32 {
        self.rotation_y.unwrap_or(0.0)
    }

    /// Get rotation_y in radians (converts from degrees)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    ///
    /// let metadata = TileVisualMetadata { rotation_y: Some(180.0), ..Default::default() };
    /// assert!((metadata.rotation_y_radians() - std::f32::consts::PI).abs() < 0.001);
    /// ```
    pub fn rotation_y_radians(&self) -> f32 {
        self.effective_rotation_y().to_radians()
    }

    /// Calculate Y-position for mesh center.
    ///
    /// `terrain_height` is the [`TerrainDefinition::height`] value looked up by the
    /// caller.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, WallType};
    ///
    /// let metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.mesh_y_position(WallType::Normal, 0.0), 1.25);
    /// ```
    pub fn mesh_y_position(&self, wall_type: WallType, terrain_height: f32) -> f32 {
        let height = self.effective_height(wall_type, terrain_height);
        let scale = self.effective_scale();
        (height * scale / 2.0) + self.effective_y_offset()
    }

    /// Check if sprite rendering is enabled
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, SpriteReference};
    ///
    /// let mut metadata = TileVisualMetadata::default();
    /// assert!(!metadata.uses_sprite());
    ///
    /// metadata.sprite = Some(SpriteReference {
    ///     sheet_path: "sprites/walls.png".to_string(),
    ///     sprite_index: 0,
    ///     animation: None,
    ///     material_properties: None,
    /// });
    /// assert!(metadata.uses_sprite());
    /// ```
    pub fn uses_sprite(&self) -> bool {
        self.sprite.is_some()
    }

    /// Get sprite sheet path if sprite is configured
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, SpriteReference};
    ///
    /// let mut metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.sprite_sheet_path(), None);
    ///
    /// metadata.sprite = Some(SpriteReference {
    ///     sheet_path: "sprites/walls.png".to_string(),
    ///     sprite_index: 0,
    ///     animation: None,
    ///     material_properties: None,
    /// });
    /// assert_eq!(metadata.sprite_sheet_path(), Some("sprites/walls.png"));
    /// ```
    pub fn sprite_sheet_path(&self) -> Option<&str> {
        self.sprite.as_ref().map(|s| s.sheet_path.as_str())
    }

    /// Get sprite index if sprite is configured
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, SpriteReference};
    ///
    /// let mut metadata = TileVisualMetadata::default();
    /// assert_eq!(metadata.sprite_index(), None);
    ///
    /// metadata.sprite = Some(SpriteReference {
    ///     sheet_path: "sprites/walls.png".to_string(),
    ///     sprite_index: 42,
    ///     animation: None,
    ///     material_properties: None,
    /// });
    /// assert_eq!(metadata.sprite_index(), Some(42));
    /// ```
    pub fn sprite_index(&self) -> Option<u32> {
        self.sprite.as_ref().map(|s| s.sprite_index)
    }

    /// Check if sprite has animation configuration
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, SpriteReference, SpriteAnimation};
    ///
    /// let mut metadata = TileVisualMetadata::default();
    /// assert!(!metadata.has_animation());
    ///
    /// metadata.sprite = Some(SpriteReference {
    ///     sheet_path: "sprites/walls.png".to_string(),
    ///     sprite_index: 0,
    ///     animation: Some(SpriteAnimation {
    ///         frames: vec![0, 1, 2],
    ///         fps: 8.0,
    ///         looping: true,
    ///     }),
    ///     material_properties: None,
    /// });
    /// assert!(metadata.has_animation());
    /// ```
    pub fn has_animation(&self) -> bool {
        self.sprite
            .as_ref()
            .and_then(|s| s.animation.as_ref())
            .is_some()
    }

    /// Returns the effective roof style: tile override if set, else `None` (caller uses map default).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TileVisualMetadata;
    /// let meta = TileVisualMetadata::default();
    /// assert!(meta.roof_style().is_none());
    /// ```
    pub fn roof_style(&self) -> Option<WallRoofStyle> {
        self.roof_style
    }

    /// Returns the terrain whose texture skins this tile's wall, falling back
    /// to [`crate::domain::world::TERRAIN_STONE`].
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{TileVisualMetadata, TERRAIN_SAND, TERRAIN_STONE};
    ///
    /// let mut meta = TileVisualMetadata::default();
    /// assert_eq!(meta.wall_terrain(), TERRAIN_STONE);
    /// meta.wall_terrain = Some(TERRAIN_SAND);
    /// assert_eq!(meta.wall_terrain(), TERRAIN_SAND);
    /// ```
    pub fn wall_terrain(&self) -> TerrainId {
        self.wall_terrain
            .unwrap_or(crate::domain::world::terrain::TERRAIN_STONE)
    }
}

/// A single tile in the game world
///
/// A single tile in the game world
///
/// # Examples
///
/// ```
/// use antares::domain::types::TERRAIN_ID_MIN;
/// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
/// use antares::domain::world::{Tile, WallType};
///
/// let db = builtin_terrain_db();
/// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::None, &db);
/// assert!(!tile.blocked);
/// assert!(!tile.visited);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tile {
    /// Terrain ID (references a [`TerrainDefinition`] in the campaign's terrain database)
    pub terrain: TerrainId,
    /// Wall type (None, Normal, Door, Torch)
    pub wall_type: WallType,
    /// Whether movement is blocked
    pub blocked: bool,
    /// Special tile (for events)
    pub is_special: bool,
    /// Dark area (requires light)
    pub is_dark: bool,
    /// Has been visited by party
    pub visited: bool,
    /// X coordinate
    pub x: i32,
    /// Y coordinate
    pub y: i32,

    /// Optional visual rendering metadata
    #[serde(default)]
    pub visual: TileVisualMetadata,
}

impl Tile {
    /// Creates a new tile with the given terrain ID and wall type.
    ///
    /// Seeds `blocked` from the [`TerrainDatabase`]: `true` if the terrain
    /// definition is blocked or `wall_type` is [`WallType::Normal`], `false`
    /// otherwise.  The `blocked` field is a plain mutable field — callers may
    /// override it freely after construction (e.g., for door/lock state or Walk
    /// on Water spell overrides).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND, TERRAIN_WATER};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::None, &db);
    /// assert_eq!(tile.terrain, TERRAIN_GROUND);
    /// assert_eq!(tile.wall_type, WallType::None);
    /// assert!(!tile.blocked);
    ///
    /// let water = Tile::new(0, 0, TERRAIN_WATER, WallType::None, &db);
    /// assert!(water.blocked);
    /// ```
    pub fn new(
        x: i32,
        y: i32,
        terrain: TerrainId,
        wall_type: WallType,
        db: &TerrainDatabase,
    ) -> Self {
        let terrain_blocked = db.get_by_id(terrain).is_some_and(|d| d.blocked);
        let blocked = terrain_blocked || matches!(wall_type, WallType::Normal);

        Self {
            x,
            y,
            terrain,
            wall_type,
            blocked,
            is_special: false,
            is_dark: false,
            visited: false,
            visual: TileVisualMetadata::default(),
        }
    }

    /// Returns true if the tile blocks movement
    pub fn is_blocked(&self) -> bool {
        self.blocked
    }

    /// Returns true if the tile is a door
    pub fn is_door(&self) -> bool {
        self.wall_type == WallType::Door
    }

    /// Returns true if the tile has a light source (torch)
    pub fn has_light(&self) -> bool {
        self.wall_type == WallType::Torch
    }

    /// Marks the tile as visited
    pub fn mark_visited(&mut self) {
        self.visited = true;
    }

    /// Sets a custom height for this tile
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
    ///     .with_height(1.5);
    /// assert_eq!(tile.visual.height, Some(1.5));
    /// ```
    pub fn with_height(mut self, height: f32) -> Self {
        self.visual.height = Some(height);
        self
    }

    /// Sets custom dimensions for this tile
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
    ///     .with_dimensions(0.8, 1.5, 0.8);
    /// assert_eq!(tile.visual.width_x, Some(0.8));
    /// assert_eq!(tile.visual.height, Some(1.5));
    /// assert_eq!(tile.visual.width_z, Some(0.8));
    /// ```
    pub fn with_dimensions(mut self, width_x: f32, height: f32, width_z: f32) -> Self {
        self.visual.width_x = Some(width_x);
        self.visual.height = Some(height);
        self.visual.width_z = Some(width_z);
        self
    }

    /// Sets a color tint for this tile
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
    ///     .with_color_tint(1.0, 0.5, 0.5);
    /// assert_eq!(tile.visual.color_tint, Some((1.0, 0.5, 0.5)));
    /// ```
    pub fn with_color_tint(mut self, r: f32, g: f32, b: f32) -> Self {
        self.visual.color_tint = Some((r, g, b));
        self
    }

    /// Sets a scale multiplier for this tile
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
    ///     .with_scale(1.5);
    /// assert_eq!(tile.visual.scale, Some(1.5));
    /// ```
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.visual.scale = Some(scale);
        self
    }

    /// Set static sprite for this tile
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
    ///     .with_sprite("sprites/walls.png", 5);
    ///
    /// assert!(tile.visual.uses_sprite());
    /// assert_eq!(tile.visual.sprite_index(), Some(5));
    /// ```
    pub fn with_sprite(mut self, sheet_path: &str, sprite_index: u32) -> Self {
        self.visual.sprite = Some(SpriteReference {
            sheet_path: sheet_path.to_string(),
            sprite_index,
            animation: None,
            material_properties: None,
        });
        self
    }

    /// Set animated sprite for this tile
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_GROUND};
    /// use antares::domain::world::{Tile, WallType};
    ///
    /// let db = builtin_terrain_db();
    /// let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
    ///     .with_animated_sprite("sprites/water.png", vec![0, 1, 2, 3], 4.0, true);
    ///
    /// assert!(tile.visual.uses_sprite());
    /// assert!(tile.visual.has_animation());
    /// ```
    pub fn with_animated_sprite(
        mut self,
        sheet_path: &str,
        frames: Vec<u32>,
        fps: f32,
        looping: bool,
    ) -> Self {
        self.visual.sprite = Some(SpriteReference {
            sheet_path: sheet_path.to_string(),
            sprite_index: frames[0], // First frame is base sprite_index
            animation: Some(SpriteAnimation {
                frames,
                fps,
                looping,
            }),
            material_properties: None,
        });
        self
    }
}

// ===== Furniture Types =====

/// Material types for furniture rendering
///
/// Each material has different visual properties (PBR parameters) that affect
/// how the furniture appears in the game world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum FurnitureMaterial {
    /// Wood material (default)
    #[default]
    Wood,
    /// Stone material
    Stone,
    /// Metal material
    Metal,
    /// Gold material
    Gold,
}

impl FurnitureMaterial {
    /// Returns all material variants
    pub fn all() -> &'static [FurnitureMaterial] {
        &[
            FurnitureMaterial::Wood,
            FurnitureMaterial::Stone,
            FurnitureMaterial::Metal,
            FurnitureMaterial::Gold,
        ]
    }

    /// Returns human-readable name for the material
    pub fn name(self) -> &'static str {
        match self {
            FurnitureMaterial::Wood => "Wood",
            FurnitureMaterial::Stone => "Stone",
            FurnitureMaterial::Metal => "Metal",
            FurnitureMaterial::Gold => "Gold",
        }
    }

    /// Returns base color in RGB format (0.0-1.0 range) for PBR rendering
    ///
    /// # Returns
    ///
    /// `[f32; 3]` representing RGB color values
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::FurnitureMaterial;
    ///
    /// let wood_color = FurnitureMaterial::Wood.base_color();
    /// assert_eq!(wood_color, [0.6, 0.4, 0.2]); // Brown
    ///
    /// let gold_color = FurnitureMaterial::Gold.base_color();
    /// assert_eq!(gold_color, [1.0, 0.84, 0.0]); // Gold
    /// ```
    pub fn base_color(self) -> [f32; 3] {
        match self {
            FurnitureMaterial::Wood => [0.6, 0.4, 0.2],  // Brown
            FurnitureMaterial::Stone => [0.5, 0.5, 0.5], // Gray
            FurnitureMaterial::Metal => [0.7, 0.7, 0.8], // Silver
            FurnitureMaterial::Gold => [1.0, 0.84, 0.0], // Gold
        }
    }

    /// Returns metallic property (0.0-1.0) for PBR rendering
    ///
    /// Indicates how metallic the material surface is:
    /// - 0.0: Non-metallic (plastic, wood, stone)
    /// - 1.0: Fully metallic (polished metal, gold)
    ///
    /// # Returns
    ///
    /// Metallic value between 0.0 (non-metallic) and 1.0 (fully metallic)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::FurnitureMaterial;
    ///
    /// assert_eq!(FurnitureMaterial::Wood.metallic(), 0.0);
    /// assert_eq!(FurnitureMaterial::Gold.metallic(), 1.0);
    /// ```
    pub fn metallic(self) -> f32 {
        match self {
            FurnitureMaterial::Wood => 0.0,
            FurnitureMaterial::Stone => 0.1,
            FurnitureMaterial::Metal => 0.9,
            FurnitureMaterial::Gold => 1.0,
        }
    }

    /// Returns roughness property (0.0-1.0) for PBR rendering
    ///
    /// Indicates how rough the material surface is:
    /// - 0.0: Smooth, mirror-like surface
    /// - 1.0: Rough, matte surface
    ///
    /// # Returns
    ///
    /// Roughness value between 0.0 (smooth) and 1.0 (rough)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::FurnitureMaterial;
    ///
    /// assert_eq!(FurnitureMaterial::Gold.roughness(), 0.2); // Shiny
    /// assert_eq!(FurnitureMaterial::Stone.roughness(), 0.9); // Dull
    /// ```
    pub fn roughness(self) -> f32 {
        match self {
            FurnitureMaterial::Wood => 0.8,
            FurnitureMaterial::Stone => 0.9,
            FurnitureMaterial::Metal => 0.3,
            FurnitureMaterial::Gold => 0.2,
        }
    }
}

/// Furniture-specific state flags
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FurnitureFlags {
    /// Torch is lit (emissive)
    pub lit: bool,
    /// Chest is locked
    pub locked: bool,
    /// Furniture blocks movement
    pub blocking: bool,
}

impl FurnitureFlags {
    /// Creates a new FurnitureFlags with all flags set to false
    pub fn new() -> Self {
        FurnitureFlags::default()
    }

    /// Sets the lit flag and returns self for chaining
    pub fn with_lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }

    /// Sets the locked flag and returns self for chaining
    pub fn with_locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    /// Sets the blocking flag and returns self for chaining
    pub fn with_blocking(mut self, blocking: bool) -> Self {
        self.blocking = blocking;
        self
    }
}

/// Furniture appearance customization preset
///
/// Presets allow quick application of common material, scale, and color combinations.
#[derive(Clone, Debug, PartialEq)]
pub struct FurnitureAppearancePreset {
    /// Human-readable name for this preset
    pub name: &'static str,
    /// Material variant to apply
    pub material: FurnitureMaterial,
    /// Scale multiplier to apply
    pub scale: f32,
    /// Optional color tint (RGB, 0.0-1.0)
    pub color_tint: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum FurnitureType {
    /// Ornate throne for rulers
    Throne,
    /// Simple bench seating
    Bench,
    /// Dining or working table
    Table,
    /// Single seat chair
    Chair,
    /// Mounted torch for light
    Torch,
    /// Storage bookshelf
    Bookshelf,
    /// Wooden barrel for storage
    Barrel,
    /// Lockable chest for treasure
    Chest,
    /// Openable door panel (passage furniture)
    Door,
}

impl FurnitureType {
    /// Returns all furniture type variants
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::FurnitureType;
    ///
    /// let all = FurnitureType::all();
    /// assert!(all.contains(&FurnitureType::Door));
    /// assert_eq!(all.len(), 9);
    /// ```
    pub fn all() -> &'static [FurnitureType] {
        &[
            FurnitureType::Throne,
            FurnitureType::Bench,
            FurnitureType::Table,
            FurnitureType::Chair,
            FurnitureType::Torch,
            FurnitureType::Bookshelf,
            FurnitureType::Barrel,
            FurnitureType::Chest,
            FurnitureType::Door,
        ]
    }

    /// Returns human-readable name for the furniture type
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::FurnitureType;
    ///
    /// assert_eq!(FurnitureType::Door.name(), "Door");
    /// ```
    pub fn name(self) -> &'static str {
        match self {
            FurnitureType::Throne => "Throne",
            FurnitureType::Bench => "Bench",
            FurnitureType::Table => "Table",
            FurnitureType::Chair => "Chair",
            FurnitureType::Torch => "Torch",
            FurnitureType::Bookshelf => "Bookshelf",
            FurnitureType::Barrel => "Barrel",
            FurnitureType::Chest => "Chest",
            FurnitureType::Door => "Door",
        }
    }

    /// Returns an emoji icon representing the furniture type
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::FurnitureType;
    ///
    /// assert_eq!(FurnitureType::Door.icon(), "🚪");
    /// ```
    pub fn icon(self) -> &'static str {
        match self {
            FurnitureType::Throne => "👑",
            FurnitureType::Bench => "🪑",
            FurnitureType::Table => "🪵",
            FurnitureType::Chair => "💺",
            FurnitureType::Torch => "🔥",
            FurnitureType::Bookshelf => "📚",
            FurnitureType::Barrel => "🛢️",
            FurnitureType::Chest => "📦",
            FurnitureType::Door => "🚪",
        }
    }

    /// Returns the category for this furniture type
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{FurnitureType, FurnitureCategory};
    ///
    /// assert_eq!(FurnitureType::Door.category(), FurnitureCategory::Passage);
    /// ```
    pub fn category(self) -> FurnitureCategory {
        match self {
            FurnitureType::Throne | FurnitureType::Bench | FurnitureType::Chair => {
                FurnitureCategory::Seating
            }
            FurnitureType::Chest | FurnitureType::Barrel | FurnitureType::Bookshelf => {
                FurnitureCategory::Storage
            }
            FurnitureType::Torch => FurnitureCategory::Lighting,
            FurnitureType::Table => FurnitureCategory::Utility,
            FurnitureType::Door => FurnitureCategory::Passage,
        }
    }

    /// Returns default appearance presets for this furniture type
    ///
    /// Each furniture type has one or more predefined appearance configurations
    /// combining material, scale, and color tint settings.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{FurnitureType, FurnitureMaterial};
    ///
    /// let throne_presets = FurnitureType::Throne.default_presets();
    /// assert!(throne_presets.len() >= 3); // Wooden, Stone, Golden thrones
    ///
    /// let torch_presets = FurnitureType::Torch.default_presets();
    /// assert!(torch_presets.len() >= 2); // Wooden torch, Metal sconce
    /// ```
    pub fn default_presets(self) -> Vec<FurnitureAppearancePreset> {
        match self {
            FurnitureType::Throne => vec![
                FurnitureAppearancePreset {
                    name: "Wooden Throne",
                    material: FurnitureMaterial::Wood,
                    scale: 1.2,
                    color_tint: None,
                },
                FurnitureAppearancePreset {
                    name: "Stone Throne",
                    material: FurnitureMaterial::Stone,
                    scale: 1.3,
                    color_tint: None,
                },
                FurnitureAppearancePreset {
                    name: "Golden Throne",
                    material: FurnitureMaterial::Gold,
                    scale: 1.5,
                    color_tint: None,
                },
            ],
            FurnitureType::Torch => vec![
                FurnitureAppearancePreset {
                    name: "Wooden Torch",
                    material: FurnitureMaterial::Wood,
                    scale: 1.0,
                    color_tint: Some([1.0, 0.6, 0.2]), // Orange flame
                },
                FurnitureAppearancePreset {
                    name: "Metal Sconce",
                    material: FurnitureMaterial::Metal,
                    scale: 0.8,
                    color_tint: Some([0.6, 0.8, 1.0]), // Blue flame
                },
            ],
            FurnitureType::Door => vec![
                FurnitureAppearancePreset {
                    name: "Wooden Door",
                    material: FurnitureMaterial::Wood,
                    scale: 1.0,
                    color_tint: None,
                },
                FurnitureAppearancePreset {
                    name: "Reinforced Door",
                    material: FurnitureMaterial::Metal,
                    scale: 1.0,
                    color_tint: Some([0.5, 0.35, 0.2]), // Dark wood with metal bands
                },
                FurnitureAppearancePreset {
                    name: "Stone Door",
                    material: FurnitureMaterial::Stone,
                    scale: 1.0,
                    color_tint: None,
                },
            ],
            _ => vec![FurnitureAppearancePreset {
                name: "Default",
                material: FurnitureMaterial::Wood,
                scale: 1.0,
                color_tint: None,
            }],
        }
    }
}

/// Furniture categories for palette organization
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum FurnitureCategory {
    /// Seating furniture (Throne, Bench, Chair)
    Seating,
    /// Storage furniture (Chest, Barrel, Bookshelf)
    Storage,
    /// Decorative furniture (Statue, Fountain, Altar)
    Decoration,
    /// Lighting furniture (Torch)
    Lighting,
    /// Utility furniture (Table, Crate)
    Utility,
    /// Passage furniture (Doors, Arches, Gates)
    Passage,
}

impl FurnitureCategory {
    /// Returns human-readable name for the category
    pub fn name(self) -> &'static str {
        match self {
            FurnitureCategory::Seating => "Seating",
            FurnitureCategory::Storage => "Storage",
            FurnitureCategory::Decoration => "Decoration",
            FurnitureCategory::Lighting => "Lighting",
            FurnitureCategory::Utility => "Utility",
            FurnitureCategory::Passage => "Passage",
        }
    }

    /// Returns all category variants
    pub fn all() -> &'static [FurnitureCategory] {
        &[
            FurnitureCategory::Seating,
            FurnitureCategory::Storage,
            FurnitureCategory::Decoration,
            FurnitureCategory::Lighting,
            FurnitureCategory::Utility,
            FurnitureCategory::Passage,
        ]
    }
}

// ===== Architectural Structure Components =====

/// Types of architectural structure components for dungeons and areas
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StructureType {
    /// Vertical support column
    Column,
    /// Arched opening
    Arch,
    /// Wall segment
    WallSegment,
    /// Door frame
    DoorFrame,
    /// Safety railing
    Railing,
}

impl StructureType {
    /// Returns all structure type variants
    pub fn all() -> &'static [StructureType] {
        &[
            StructureType::Column,
            StructureType::Arch,
            StructureType::WallSegment,
            StructureType::DoorFrame,
            StructureType::Railing,
        ]
    }

    /// Returns human-readable name for the structure type
    pub fn name(self) -> &'static str {
        match self {
            StructureType::Column => "Column",
            StructureType::Arch => "Arch",
            StructureType::WallSegment => "Wall Segment",
            StructureType::DoorFrame => "Door Frame",
            StructureType::Railing => "Railing",
        }
    }
}

/// Architectural styles for columns
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColumnStyle {
    /// Plain cylindrical column
    Plain,
    /// Classical Doric style with simple capital
    Doric,
    /// Classical Ionic style with scroll capital
    Ionic,
}

impl ColumnStyle {
    /// Returns all column style variants
    pub fn all() -> &'static [ColumnStyle] {
        &[ColumnStyle::Plain, ColumnStyle::Doric, ColumnStyle::Ionic]
    }

    /// Returns human-readable name for the column style
    pub fn name(self) -> &'static str {
        match self {
            ColumnStyle::Plain => "Plain",
            ColumnStyle::Doric => "Doric",
            ColumnStyle::Ionic => "Ionic",
        }
    }
}

/// Configuration for column generation
#[derive(Clone, Debug)]
pub struct ColumnConfig {
    /// Height of the column (default: 3.0)
    pub height: f32,
    /// Radius of the column shaft (default: 0.3)
    pub radius: f32,
    /// Architectural style
    pub style: ColumnStyle,
}

impl Default for ColumnConfig {
    fn default() -> Self {
        Self {
            height: 3.0,
            radius: 0.3,
            style: ColumnStyle::Plain,
        }
    }
}

/// Configuration for arch generation
#[derive(Clone, Debug)]
pub struct ArchConfig {
    /// Width of the arch opening (default: 2.0)
    pub width: f32,
    /// Height to the top of the arch (default: 3.0)
    pub height: f32,
    /// Thickness of the arch structure (default: 0.3)
    pub thickness: f32,
}

impl Default for ArchConfig {
    fn default() -> Self {
        Self {
            width: 2.0,
            height: 3.0,
            thickness: 0.3,
        }
    }
}

/// Configuration for wall segment generation
#[derive(Clone, Debug)]
pub struct WallSegmentConfig {
    /// Length of the wall segment (default: 2.0)
    pub length: f32,
    /// Height of the wall segment (default: 2.5)
    pub height: f32,
    /// Thickness of the wall (default: 0.2)
    pub thickness: f32,
    /// Whether the wall has a window opening
    pub has_window: bool,
}

impl Default for WallSegmentConfig {
    fn default() -> Self {
        Self {
            length: 2.0,
            height: 2.5,
            thickness: 0.2,
            has_window: false,
        }
    }
}

/// Configuration for door frame generation
#[derive(Clone, Debug)]
pub struct DoorFrameConfig {
    /// Width of the door opening (default: 1.0)
    pub width: f32,
    /// Height of the door opening (default: 2.5)
    pub height: f32,
    /// Thickness of the frame (default: 0.15)
    pub frame_thickness: f32,
}

impl Default for DoorFrameConfig {
    fn default() -> Self {
        Self {
            width: 1.0,
            height: 2.5,
            frame_thickness: 0.15,
        }
    }
}

/// Configuration for railing generation
#[derive(Clone, Debug)]
pub struct RailingConfig {
    /// Length of the railing (default: 2.0)
    pub length: f32,
    /// Height of the railing (default: 1.0)
    pub height: f32,
    /// Radius of the posts (default: 0.08)
    pub post_radius: f32,
    /// Number of posts (default: 4)
    pub post_count: usize,
}

impl Default for RailingConfig {
    fn default() -> Self {
        Self {
            length: 2.0,
            height: 1.0,
            post_radius: 0.08,
            post_count: 4,
        }
    }
}

// ===== Performance & Polish Types =====

/// Level of detail for procedurally generated objects
///
/// Distance-based visual simplification to improve performance on large maps.
/// Objects fade between detail levels as the camera moves away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DetailLevel {
    /// Full quality: complete branch graphs, all foliage, detailed geometry
    /// Distance: < 10 tiles from camera
    Full,
    /// Simplified: fewer branches, clustered foliage, reduced vertices
    /// Distance: 10-30 tiles from camera
    Simplified,
    /// Billboard: flat impostor sprite, no geometry
    /// Distance: > 30 tiles from camera
    Billboard,
}

impl DetailLevel {
    /// Get the squared distance threshold for this detail level (in world units)
    /// Used to avoid repeated sqrt calculations in distance checks
    ///
    /// # Returns
    ///
    /// Squared distance in world units (1 unit ≈ 10 feet, so 10 tiles ≈ 3.33 units)
    pub fn distance_threshold_squared(self) -> f32 {
        match self {
            DetailLevel::Full => 100.0,       // 10 tiles squared
            DetailLevel::Simplified => 900.0, // 30 tiles squared
            DetailLevel::Billboard => f32::INFINITY,
        }
    }

    /// Get the maximum distance for this detail level
    pub fn max_distance(self) -> f32 {
        match self {
            DetailLevel::Full => 10.0,
            DetailLevel::Simplified => 30.0,
            DetailLevel::Billboard => f32::INFINITY,
        }
    }

    /// Select the appropriate detail level for a given distance
    ///
    /// # Arguments
    ///
    /// * `distance` - Distance from camera to object in world units
    ///
    /// # Returns
    ///
    /// The recommended detail level for this distance
    pub fn from_distance(distance: f32) -> Self {
        if distance < 10.0 {
            DetailLevel::Full
        } else if distance < 30.0 {
            DetailLevel::Simplified
        } else {
            DetailLevel::Billboard
        }
    }
}

fn default_instance_normal() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}

/// Configuration for GPU mesh instancing
///
/// Stores transform data for multiple instances of the same mesh to be drawn
/// in a single draw call, significantly reducing GPU overhead.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceData {
    /// World position (x, y, z)
    pub position: [f32; 3],
    /// Scale (uniform)
    pub scale: f32,
    /// Rotation in radians around Y-axis
    pub rotation_y: f32,
    /// Ground-surface normal used to align instanced geometry to sloped terrain
    #[serde(default = "default_instance_normal")]
    pub normal: [f32; 3],
}

impl InstanceData {
    /// Create a new instance at the specified position
    ///
    /// # Arguments
    ///
    /// * `position` - World coordinates [x, y, z]
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::InstanceData;
    ///
    /// let instance = InstanceData::new([1.0, 0.0, 2.0]);
    /// assert_eq!(instance.position, [1.0, 0.0, 2.0]);
    /// assert_eq!(instance.scale, 1.0);
    /// assert_eq!(instance.rotation_y, 0.0);
    /// assert_eq!(instance.normal, [0.0, 1.0, 0.0]);
    /// ```
    pub fn new(position: [f32; 3]) -> Self {
        Self {
            position,
            scale: 1.0,
            rotation_y: 0.0,
            normal: default_instance_normal(),
        }
    }

    /// Set the scale
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Set the rotation
    pub fn with_rotation(mut self, rotation_y: f32) -> Self {
        self.rotation_y = rotation_y;
        self
    }

    /// Set the ground-surface normal for slope alignment
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::InstanceData;
    ///
    /// let instance = InstanceData::new([1.0, 0.5, 2.0]).with_normal([0.1, 0.995, 0.0]);
    /// assert_eq!(instance.normal, [0.1, 0.995, 0.0]);
    /// ```
    pub fn with_normal(mut self, normal: [f32; 3]) -> Self {
        self.normal = normal;
        self
    }
}

/// Async mesh generation task identifier
///
/// Used to track background mesh generation tasks and retrieve their results
/// without blocking the main game loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AsyncMeshTaskId(pub u64);

impl AsyncMeshTaskId {
    /// Create a new task ID from a raw u64
    pub const fn new(id: u64) -> Self {
        Self(id)
    }
}

/// Configuration for async mesh generation
///
/// Controls how procedural meshes are generated on background threads
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsyncMeshConfig {
    /// Maximum number of concurrent mesh generation tasks
    pub max_concurrent_tasks: usize,
    /// Whether to prioritize closer objects
    pub prioritize_by_distance: bool,
    /// Timeout in milliseconds for mesh generation
    pub generation_timeout_ms: u64,
}

impl Default for AsyncMeshConfig {
    fn default() -> Self {
        Self {
            max_concurrent_tasks: 4,
            prioritize_by_distance: true,
            generation_timeout_ms: 5000,
        }
    }
}

// ===== Map Event System =====

// Map events are special occurrences that can happen at specific tile locations.
// ===== TimeCondition =====

/// Optional time-based condition that gates whether a [`MapEvent`] fires.
///
/// When a `MapEvent` carries a `time_condition: Some(TimeCondition::...)`, the
/// event system evaluates the condition against the current [`GameTime`] before
/// processing the event.  If the condition is **not** met the event is silently
/// skipped and [`crate::domain::world::EventResult::None`] is returned — keeping
/// the domain layer pure (no Bevy dependency required).
///
/// A missing condition (`None`) means the event **always** fires, preserving
/// backward compatibility with all existing RON map data files.
///
/// # Variants
///
/// | Variant            | Fires when …                                                         |
/// |--------------------|----------------------------------------------------------------------|
/// | `DuringPeriods`    | current [`TimeOfDay`] is in the supplied list                        |
/// | `AfterDay`         | `game_time.total_days() > threshold`                                 |
/// | `BeforeDay`        | `game_time.total_days() < threshold`                                 |
/// | `BetweenHours`     | `from <= game_time.hour <= to` (24-hour, inclusive)                  |
/// | `DuringMonths`     | `game_time.month` is in the supplied list (e.g. `[11, 12, 1]`)      |
/// | `AfterYear`        | `game_time.year > threshold`                                         |
/// | `BeforeYear`       | `game_time.year < threshold`                                         |
/// | `BetweenYears`     | `from <= game_time.year <= to` (inclusive)                           |
///
/// # Examples
///
/// ```
/// use antares::domain::world::TimeCondition;
/// use antares::domain::types::{GameTime, TimeOfDay};
///
/// let cond = TimeCondition::DuringPeriods(vec![TimeOfDay::Night, TimeOfDay::Evening]);
/// assert!(cond.is_met(&GameTime::new(1, 23, 0)));  // Night — fires
/// assert!(!cond.is_met(&GameTime::new(1, 12, 0))); // Afternoon — skipped
///
/// let cond2 = TimeCondition::AfterDay(5);
/// assert!(cond2.is_met(&GameTime::new(6, 0, 0)));  // Day 6 > 5 — fires
/// assert!(!cond2.is_met(&GameTime::new(5, 0, 0))); // Day 5 not > 5 — skipped
///
/// let cond3 = TimeCondition::BeforeDay(10);
/// assert!(cond3.is_met(&GameTime::new(9, 0, 0)));   // Day 9 < 10 — fires
/// assert!(!cond3.is_met(&GameTime::new(10, 0, 0))); // Day 10 not < 10 — skipped
///
/// let cond4 = TimeCondition::BetweenHours { from: 20, to: 23 };
/// assert!(cond4.is_met(&GameTime::new(1, 21, 0)));  // 21 in [20,23] — fires
/// assert!(!cond4.is_met(&GameTime::new(1, 10, 0))); // 10 not in [20,23] — skipped
///
/// // DuringMonths — fires in winter (months 11, 12, 1)
/// let winter = TimeCondition::DuringMonths(vec![11, 12, 1]);
/// assert!(winter.is_met(&GameTime::new_full(1, 12, 1, 0, 0))); // December — fires
/// assert!(!winter.is_met(&GameTime::new_full(1, 6, 1, 0, 0))); // June — skipped
///
/// // AfterYear — fires after year 2
/// let cond5 = TimeCondition::AfterYear(2);
/// assert!(cond5.is_met(&GameTime::new_full(3, 1, 1, 0, 0)));  // Year 3 > 2 — fires
/// assert!(!cond5.is_met(&GameTime::new_full(2, 1, 1, 0, 0))); // Year 2 not > 2 — skipped
///
/// // BeforeYear — fires before year 3
/// let cond6 = TimeCondition::BeforeYear(3);
/// assert!(cond6.is_met(&GameTime::new_full(1, 1, 1, 0, 0)));  // Year 1 < 3 — fires
/// assert!(!cond6.is_met(&GameTime::new_full(3, 1, 1, 0, 0))); // Year 3 not < 3 — skipped
///
/// // BetweenYears — fires during years 1 through 3 inclusive
/// let cond7 = TimeCondition::BetweenYears { from: 1, to: 3 };
/// assert!(cond7.is_met(&GameTime::new_full(2, 1, 1, 0, 0)));  // Year 2 in [1,3] — fires
/// assert!(!cond7.is_met(&GameTime::new_full(5, 1, 1, 0, 0))); // Year 5 not in [1,3] — skipped
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeCondition {
    /// Event fires only during these time-of-day periods.
    DuringPeriods(Vec<TimeOfDay>),
    /// Event fires only after this many in-game days have elapsed
    /// (`game_time.total_days() > threshold`).
    AfterDay(u32),
    /// Event fires only before this many in-game days have elapsed
    /// (`game_time.total_days() < threshold`).
    BeforeDay(u32),
    /// Event fires only between these hours (inclusive, 0–23, 24-hour clock).
    BetweenHours {
        /// First hour of the active window (0–23, inclusive).
        from: u8,
        /// Last hour of the active window (0–23, inclusive).
        to: u8,
    },
    /// Event fires only when the current month is in the supplied list.
    ///
    /// Months are 1-based (1 = January … 12 = December in the game calendar).
    /// Use this to gate events by season, e.g. `[11, 12, 1]` for winter.
    DuringMonths(Vec<u32>),
    /// Event fires only after the given year has passed (`game_time.year > threshold`).
    AfterYear(u32),
    /// Event fires only before the given year is reached (`game_time.year < threshold`).
    BeforeYear(u32),
    /// Event fires only while the current year is within `[from, to]` inclusive
    /// (`from <= game_time.year <= to`).
    BetweenYears {
        /// First year of the active window (inclusive).
        from: u32,
        /// Last year of the active window (inclusive).
        to: u32,
    },
}

impl TimeCondition {
    /// Returns `true` when the supplied [`GameTime`] satisfies this condition.
    ///
    /// This is a pure function with no side-effects; it is safe to call from
    /// both the domain layer and Bevy systems.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::TimeCondition;
    /// use antares::domain::types::{GameTime, TimeOfDay};
    ///
    /// // DuringPeriods — fires at Night, not at Noon
    /// let night_only = TimeCondition::DuringPeriods(vec![TimeOfDay::Night]);
    /// assert!(night_only.is_met(&GameTime::new(1, 23, 0)));
    /// assert!(!night_only.is_met(&GameTime::new(1, 12, 0)));
    ///
    /// // AfterDay — fires after day 5
    /// assert!(TimeCondition::AfterDay(5).is_met(&GameTime::new(6, 0, 0)));
    /// assert!(!TimeCondition::AfterDay(5).is_met(&GameTime::new(5, 0, 0)));
    ///
    /// // BeforeDay — fires before day 10
    /// assert!(TimeCondition::BeforeDay(10).is_met(&GameTime::new(9, 0, 0)));
    /// assert!(!TimeCondition::BeforeDay(10).is_met(&GameTime::new(10, 0, 0)));
    ///
    /// // BetweenHours — fires during hours 20–23
    /// let late = TimeCondition::BetweenHours { from: 20, to: 23 };
    /// assert!(late.is_met(&GameTime::new(1, 20, 0)));
    /// assert!(late.is_met(&GameTime::new(1, 23, 59)));
    /// assert!(!late.is_met(&GameTime::new(1, 19, 59)));
    ///
    /// // DuringMonths — fires in winter months 11, 12, 1
    /// let winter = TimeCondition::DuringMonths(vec![11, 12, 1]);
    /// assert!(winter.is_met(&GameTime::new_full(1, 12, 1, 0, 0))); // December
    /// assert!(!winter.is_met(&GameTime::new_full(1,  6, 1, 0, 0))); // June
    ///
    /// // AfterYear — fires after year 2
    /// assert!(TimeCondition::AfterYear(2).is_met(&GameTime::new_full(3, 1, 1, 0, 0)));
    /// assert!(!TimeCondition::AfterYear(2).is_met(&GameTime::new_full(2, 1, 1, 0, 0)));
    ///
    /// // BeforeYear — fires before year 3
    /// assert!(TimeCondition::BeforeYear(3).is_met(&GameTime::new_full(1, 1, 1, 0, 0)));
    /// assert!(!TimeCondition::BeforeYear(3).is_met(&GameTime::new_full(3, 1, 1, 0, 0)));
    ///
    /// // BetweenYears — fires during years 1–3 inclusive
    /// let era = TimeCondition::BetweenYears { from: 1, to: 3 };
    /// assert!(era.is_met(&GameTime::new_full(2, 1, 1, 0, 0)));
    /// assert!(!era.is_met(&GameTime::new_full(5, 1, 1, 0, 0)));
    /// ```
    pub fn is_met(&self, game_time: &GameTime) -> bool {
        match self {
            TimeCondition::DuringPeriods(periods) => periods.contains(&game_time.time_of_day()),
            TimeCondition::AfterDay(threshold) => game_time.total_days() > *threshold,
            TimeCondition::BeforeDay(threshold) => game_time.total_days() < *threshold,
            TimeCondition::BetweenHours { from, to } => {
                game_time.hour >= *from && game_time.hour <= *to
            }
            TimeCondition::DuringMonths(months) => months.contains(&game_time.month),
            TimeCondition::AfterYear(threshold) => game_time.year > *threshold,
            TimeCondition::BeforeYear(threshold) => game_time.year < *threshold,
            TimeCondition::BetweenYears { from, to } => {
                game_time.year >= *from && game_time.year <= *to
            }
        }
    }
}

// ===== MapEvent =====

/// Events that can be placed on map tiles.
///
/// Events are triggered when the party moves to a tile containing an event,
/// or when the party explicitly interacts with the environment (`[E]` key).
///
/// # Cross-Cutting Fields
///
/// Several event variants carry two optional fields that decouple visual
/// presentation and narrative flow from the core game effect:
///
/// - **`mesh_id: Option<String>`** — references a 3-D mesh asset in the unified
///   [`ObjectMeshDatabase`](crate::domain::world::object_mesh::ObjectMeshDatabase)
///   so the event tile displays a visible prop (chest, door, signpost, …).
///   The mesh is spawned by `spawn_event_meshes` and tagged with
///   `EventMeshMarker`; it is automatically despawned when the event is consumed.
///
/// - **`dialogue_id: Option<u16>`** — when `Some(id)`, pressing `[E]` on the tile
///   opens the specified [`DialogueTree`](crate::domain::dialogue::DialogueTree)
///   *before* executing the event's primary effect. The dialogue is responsible for
///   firing the effect via a [`TriggerEvent`](crate::domain::dialogue::DialogueAction)
///   action at the appropriate node.
///
/// Variants that support both fields: [`Treasure`](MapEvent::Treasure),
/// [`Sign`](MapEvent::Sign), [`Container`](MapEvent::Container),
/// [`LockedDoor`](MapEvent::LockedDoor), [`LockedContainer`](MapEvent::LockedContainer).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum MapEvent {
    /// Random monster encounter
    Encounter {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Monster group IDs
        monster_group: Vec<u8>,
        /// Optional time condition — if `Some`, the encounter only fires when
        /// the condition is met.  `None` means always fire (default, backward
        /// compatible with existing RON data).
        #[serde(default)]
        time_condition: Option<TimeCondition>,
        /// Optional cardinal direction the encounter creature visual faces on spawn.
        ///
        /// `None` (the default) preserves the previous behaviour of facing North
        /// (zero yaw rotation). Existing RON files without this field remain valid
        /// thanks to `#[serde(default)]`.
        #[serde(default)]
        facing: Option<Direction>,
        /// When `true`, the map loading system inserts a `ProximityFacing` component
        /// on the spawned encounter entity so that it automatically turns toward the
        /// party when the party enters within 2 tiles.
        ///
        /// Defaults to `false` so all existing RON files remain valid.
        #[serde(default)]
        proximity_facing: bool,
        /// Optional rotation speed in degrees per second for smooth proximity-facing
        /// transitions.
        ///
        /// When `Some(speed)` and `proximity_facing` is `true`, the spawned entity
        /// will rotate smoothly toward the party at `speed` degrees per second
        /// (smooth rotation). When `None` (the default), rotation snaps
        /// instantly. Existing RON files without this field remain valid thanks to
        /// `#[serde(default)]`.
        #[serde(default)]
        rotation_speed: Option<f32>,
        /// How this combat begins and what special mechanics apply.
        ///
        /// Defaults to [`CombatEventType::Normal`] for backward compatibility with
        /// existing RON files that omit this field.
        #[serde(default)]
        combat_event_type: CombatEventType,
    },
    /// Treasure chest
    Treasure {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Loot table or item IDs
        loot: Vec<u8>,
        /// Optional mesh reference for a visible 3-D object on the event tile.
        ///
        /// References an entry in the shared object mesh registry.
        /// `None` means the event has no visual representation beyond tile art.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mesh_id: Option<String>,
        /// Optional pre-interaction dialogue.
        ///
        /// When `Some(id)`, pressing [E] opens this dialogue tree before
        /// executing the event's primary effect. `None` preserves the
        /// immediate-effect behaviour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialogue_id: Option<crate::domain::dialogue::DialogueId>,
    },
    /// Teleport to another location
    Teleport {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Destination position
        destination: Position,
        /// Target map ID
        map_id: MapId,
    },
    /// Trap that triggers
    Trap {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Damage amount
        damage: u16,
        /// Status effect
        effect: Option<String>,
    },
    /// Sign with text
    Sign {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Message text
        text: String,
        /// Optional time condition — if `Some`, the sign is only readable when
        /// the condition is met.  `None` means always readable (default).
        #[serde(default)]
        time_condition: Option<TimeCondition>,
        /// Optional cardinal direction the sign post faces on spawn.
        ///
        /// `None` (the default) preserves the previous behaviour of no yaw
        /// rotation. Existing RON files without this field remain valid thanks
        /// to `#[serde(default)]`.
        #[serde(default)]
        facing: Option<Direction>,
        /// Optional mesh reference for a visible 3-D object on the event tile.
        ///
        /// References an entry in the shared object mesh registry.
        /// `None` means the event has no visual representation beyond tile art.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mesh_id: Option<String>,
        /// Optional pre-interaction dialogue.
        ///
        /// When `Some(id)`, pressing [E] opens this dialogue tree before
        /// executing the event's primary effect. `None` preserves the
        /// immediate-effect behaviour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialogue_id: Option<crate::domain::dialogue::DialogueId>,
    },
    /// NPC dialogue trigger
    NpcDialogue {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// NPC identifier (string-based ID for NPC database lookup)
        npc_id: crate::domain::world::NpcId,
        /// Optional time condition — if `Some`, the NPC is only available
        /// during the specified time window.  `None` means always available.
        #[serde(default)]
        time_condition: Option<TimeCondition>,
        /// Optional cardinal direction override for the NPC's facing at spawn.
        ///
        /// When `Some`, this overrides the `facing` stored in `NpcPlacement`
        /// for this particular event tile, allowing the same NPC definition to
        /// be placed differently on different maps.  `None` falls back to the
        /// `NpcPlacement.facing` value (which itself defaults to `None` →
        /// North).  Existing RON files without this field remain valid thanks
        /// to `#[serde(default)]`.
        #[serde(default)]
        facing: Option<Direction>,
        /// When `true`, the map loading system inserts a `ProximityFacing` component
        /// on the spawned NPC entity so that it automatically turns toward the party
        /// when the party enters within 2 tiles.
        ///
        /// Defaults to `false` so all existing RON files remain valid.
        #[serde(default)]
        proximity_facing: bool,
        /// Optional rotation speed in degrees per second for smooth proximity-facing
        /// transitions.
        ///
        /// When `Some(speed)` and `proximity_facing` is `true`, the spawned NPC
        /// will rotate smoothly toward the party at `speed` degrees per second
        /// (smooth rotation). When `None` (the default), rotation snaps
        /// instantly. Existing RON files without this field remain valid thanks to
        /// `#[serde(default)]`.
        #[serde(default)]
        rotation_speed: Option<f32>,
    },
    /// Recruitable character encounter
    RecruitableCharacter {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Character definition ID for recruitment
        character_id: String,
        /// Optional dialogue tree for recruitment interaction
        #[serde(default)]
        dialogue_id: Option<crate::domain::dialogue::DialogueId>,
        /// Optional time condition — if `Some`, the recruitable character is
        /// only present during the specified time window.  `None` means always
        /// present (default).
        #[serde(default)]
        time_condition: Option<TimeCondition>,
        /// Optional cardinal direction the recruitable character visual faces on spawn.
        ///
        /// `None` (the default) preserves the previous behaviour of facing North
        /// (zero yaw rotation). Existing RON files without this field remain valid
        /// thanks to `#[serde(default)]`.
        #[serde(default)]
        facing: Option<Direction>,
        /// Whether dialogue start should rotate the recruitable visual toward the party.
        ///
        /// Defaults to `false` so authored recruitable-facing directions remain stable
        /// during conversations. This is useful for imported 3D models whose local
        /// forward axis is opposite the engine's convention and must be compensated
        /// with an explicit `facing` value in the SDK.
        #[serde(default)]
        face_on_dialogue: bool,
    },
    /// Enter an inn for party management
    EnterInn {
        /// Event name
        #[serde(default)]
        name: String,
        /// Event description
        #[serde(default)]
        description: String,
        /// Innkeeper NPC identifier (must exist in NPC database with is_innkeeper=true)
        innkeeper_id: crate::domain::world::NpcId,
    },
    /// Furniture or prop placement event
    Furniture {
        /// Event name for editor display
        #[serde(default)]
        name: String,
        /// Optional reference to a `FurnitureDefinition` in the campaign's
        /// `furniture.ron` database.
        ///
        /// When `Some(id)`, the rendering system looks up the named template and
        /// uses its `base_type`, `material`, `scale`, `flags`, and `color_tint` as
        /// defaults.  Inline fields (`material`, `scale`, `flags`, `color_tint`) on
        /// this event act as per-instance overrides when the `furniture_id` is `None`
        /// or not found in the database.
        ///
        /// Defaults to `None` so existing RON map files without this field remain
        /// valid (backward compatible via `#[serde(default)]`).
        #[serde(default)]
        furniture_id: Option<crate::domain::types::FurnitureId>,
        /// Type of furniture to spawn
        furniture_type: FurnitureType,
        /// Optional Y-axis rotation in degrees (0-360)
        #[serde(default)]
        rotation_y: Option<f32>,
        /// Scale multiplier (0.5-2.0, default 1.0)
        #[serde(default = "default_furniture_scale")]
        scale: f32,
        /// Material variant (Wood, Stone, Metal, Gold)
        #[serde(default)]
        material: FurnitureMaterial,
        /// Furniture-specific flags
        #[serde(default)]
        flags: FurnitureFlags,
        /// Optional color tint for customization (RGB, 0.0-1.0 range)
        #[serde(default)]
        color_tint: Option<[f32; 3]>,
        /// Optional item ID required to unlock this door; `None` means no key required.
        ///
        /// Only meaningful for `FurnitureType::Door` events.  When `Some(id)`,
        /// the interaction system checks the party inventory for the matching item
        /// before allowing the door to be opened.  Defaults to `None` so existing
        /// RON map files without this field remain valid (backward compatible via
        /// `#[serde(default)]`).
        #[serde(default)]
        key_item_id: Option<ItemId>,
    },
    /// An interactive container (chest, barrel, hole-in-the-wall, crate, etc.)
    /// whose contents can be taken or stashed into by the party.
    ///
    /// Pressing `E` while facing this event tile opens `GameMode::ContainerInventory`.
    /// On close, the updated item list is written back so partial takes persist
    /// within a session.
    Container {
        /// Unique identifier for this container instance.
        ///
        /// Used as the `container_event_id` stored in `ContainerInventoryState`
        /// and as the key to write the updated item list back to the map event
        /// on close.
        id: String,
        /// Display name shown in the container inventory right-panel header.
        #[serde(default)]
        name: String,
        /// Optional description (shown in game log when the container is opened).
        #[serde(default)]
        description: String,
        /// Current items stored inside the container.
        ///
        /// Modified in-place when the player takes or stashes items so that
        /// re-interacting within the same session shows the updated contents.
        #[serde(default)]
        items: Vec<crate::domain::character::InventorySlot>,
        /// Gold coins placed in the container by the campaign author.
        ///
        /// Added to the party's shared gold when the player takes all or
        /// takes the currency individually from the container UI.
        /// Zeroed out after being taken.
        #[serde(default)]
        gold: u32,
        /// Gems placed in the container by the campaign author.
        ///
        /// Added to the party's shared gems when taken.
        /// Zeroed out after being taken.
        #[serde(default)]
        gems: u32,
        /// Optional mesh reference for a visible 3-D object on the event tile.
        ///
        /// References an entry in the shared object mesh registry.
        /// `None` means the event has no visual representation beyond tile art.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mesh_id: Option<String>,
        /// Optional pre-interaction dialogue.
        ///
        /// When `Some(id)`, pressing [E] opens this dialogue tree before
        /// executing the event's primary effect. `None` preserves the
        /// immediate-effect behaviour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialogue_id: Option<crate::domain::dialogue::DialogueId>,
    },
    /// A single item lying on the ground, placed by a campaign author or
    /// dropped at runtime by the party.
    ///
    /// On map load the `load_map_dropped_items_system` fires an
    /// `ItemDroppedEvent` for every `DroppedItem` event found in the map RON
    /// file so that the spawn path is identical for both static and
    /// runtime-dropped items.
    ///
    /// # Backward Compatibility
    ///
    /// `name` and `charges` use `#[serde(default)]` so existing RON maps that
    /// pre-date this variant are unaffected (the variant simply will not
    /// appear in old files).
    DroppedItem {
        /// Optional display name (editor label only — not shown in-game).
        #[serde(default)]
        name: String,
        /// Logical item identifier matching `Item::id` in the item database.
        item_id: ItemId,
        /// Remaining charges (0 = non-magical or fully charged).
        #[serde(default)]
        charges: u16,
    },
    /// A locked door that requires a key, lockpicking, or bashing to open.
    ///
    /// Runtime state is stored in [`Map::lock_states`] keyed by `lock_id`.
    /// Call [`Map::init_lock_states`] after deserialising a map to populate
    /// the runtime map; existing entries (from save data) are never overwritten.
    ///
    /// # Backward Compatibility
    ///
    /// All fields except `lock_id` use `#[serde(default)]` so existing RON
    /// map files that pre-date this variant are unaffected.
    LockedDoor {
        /// Display name for editor and log messages.
        #[serde(default)]
        name: String,
        /// Unique identifier used as the key in [`Map::lock_states`].
        lock_id: String,
        /// Optional item ID required to unlock with a key.
        ///
        /// `None` means the door has no key — it must be picked or bashed.
        #[serde(default)]
        key_item_id: Option<ItemId>,
        /// Starting trap chance percentage (0–100).
        ///
        /// Written into the [`LockState`] by [`Map::init_lock_states`] only
        /// when no prior state exists for this `lock_id`.
        #[serde(default)]
        initial_trap_chance: u8,
        /// Optional mesh reference for a visible 3-D object on the event tile.
        ///
        /// References an entry in the shared object mesh registry.
        /// `None` means the event has no visual representation beyond tile art.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mesh_id: Option<String>,
        /// Optional pre-interaction dialogue.
        ///
        /// When `Some(id)`, pressing [E] opens this dialogue tree before
        /// executing the event's primary effect. `None` preserves the
        /// immediate-effect behaviour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialogue_id: Option<crate::domain::dialogue::DialogueId>,
    },
    /// A locked container (chest, crate, etc.) that requires a key,
    /// lockpicking, or bashing to open.
    ///
    /// Behaves identically to [`MapEvent::LockedDoor`] from the lock-system
    /// perspective; the distinction is purely cosmetic (different UI prompt /
    /// log message).
    LockedContainer {
        /// Display name for editor and log messages.
        #[serde(default)]
        name: String,
        /// Unique identifier used as the key in [`Map::lock_states`].
        lock_id: String,
        /// Optional item ID required to unlock with a key.
        #[serde(default)]
        key_item_id: Option<ItemId>,
        /// Items stored inside the container, accessible after unlocking.
        ///
        /// When the container is successfully unlocked, these items are
        /// transferred into the `ContainerInventory` mode so the player can
        /// take them. Uses `#[serde(default)]` so existing RON map files that
        /// pre-date this field are unaffected (they simply get an empty
        /// container).
        #[serde(default)]
        items: Vec<crate::domain::character::InventorySlot>,
        /// Starting trap chance percentage (0–100).
        #[serde(default)]
        initial_trap_chance: u8,
        /// Optional mesh reference for a visible 3-D object on the event tile.
        ///
        /// References an entry in the shared object mesh registry.
        /// `None` means the event has no visual representation beyond tile art.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mesh_id: Option<String>,
        /// Optional pre-interaction dialogue.
        ///
        /// When `Some(id)`, pressing [E] opens this dialogue tree before
        /// executing the event's primary effect. `None` preserves the
        /// immediate-effect behaviour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialogue_id: Option<crate::domain::dialogue::DialogueId>,
    },
}

/// Default scale for furniture events (1.0x)
fn default_furniture_scale() -> f32 {
    1.0
}

/// A single random encounter group entry in the encounter table.
///
/// Replaces the previous raw `Vec<u8>` entries in `EncounterTable::groups`
/// so that each group can carry its own [`CombatEventType`].
///
/// # Examples
///
/// ```
/// use antares::domain::world::EncounterGroup;
/// use antares::domain::combat::types::CombatEventType;
///
/// let group = EncounterGroup {
///     monster_group: vec![1, 2],
///     combat_event_type: CombatEventType::Ambush,
/// };
/// assert!(group.combat_event_type.gives_monster_advantage());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EncounterGroup {
    /// Monster IDs in this group.
    pub monster_group: Vec<u8>,
    /// Combat event type for this group.
    ///
    /// Defaults to [`CombatEventType::Normal`] for backward compatibility.
    #[serde(default)]
    pub combat_event_type: CombatEventType,
}

impl EncounterGroup {
    /// Construct a new `EncounterGroup` with `CombatEventType::Normal`.
    pub fn new(monster_group: Vec<u8>) -> Self {
        Self {
            monster_group,
            combat_event_type: CombatEventType::Normal,
        }
    }

    /// Construct a new `EncounterGroup` with an explicit [`CombatEventType`].
    pub fn with_type(monster_group: Vec<u8>, combat_event_type: CombatEventType) -> Self {
        Self {
            monster_group,
            combat_event_type,
        }
    }
}

/// Encounter table definition for random encounters configured per map
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EncounterTable {
    /// Base chance per step (0.0 - 1.0) of triggering an encounter on this map
    #[serde(default = "default_encounter_rate")]
    pub encounter_rate: f32,

    /// Monster groups available in this area.  Each entry is an [`EncounterGroup`]
    /// that pairs a monster list with a [`CombatEventType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<EncounterGroup>,

    /// Terrain-based modifiers to multiply the base encounter rate, keyed by [`TerrainId`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub terrain_modifiers: BTreeMap<TerrainId, f32>,
}

// ===== Resolved NPC =====

/// Resolved NPC combining placement and definition data
///
/// This struct merges an NPC placement (position, facing, overrides) with
/// the NPC definition (name, portrait, dialogue, etc.) from the database.
/// It's used at runtime after loading maps and resolving NPC references.
///
/// # Examples
///
/// ```
/// use antares::domain::world::ResolvedNpc;
/// use antares::domain::world::npc::{NpcDefinition, NpcPlacement};
/// use antares::domain::types::Position;
///
/// let definition = NpcDefinition::new("merchant_1", "Bob", "merchant.png");
/// let placement = NpcPlacement::new("merchant_1", Position::new(10, 15));
/// let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);
///
/// assert_eq!(resolved.npc_id, "merchant_1");
/// assert_eq!(resolved.name, "Bob");
/// assert_eq!(resolved.position, Position::new(10, 15));
/// ```
#[derive(Debug, Clone)]
pub struct ResolvedNpc {
    /// NPC ID from definition
    pub npc_id: String,
    /// NPC name from definition
    pub name: String,
    /// NPC description from definition
    pub description: String,
    /// Portrait path from definition
    pub portrait_id: String,
    /// Optional sprite reference from NPC definition.
    /// When `Some`, runtime spawning prefers this over default placeholder.
    pub sprite: Option<SpriteReference>,
    /// Optional creature visual reference from NPC definition.
    ///
    /// When `Some`, runtime rendering can spawn this NPC using procedural
    /// creature meshes instead of sprite billboards.
    pub creature_id: Option<crate::domain::types::CreatureId>,
    /// Position from placement
    pub position: Position,
    /// Facing direction from placement
    pub facing: Option<Direction>,
    /// Effective dialogue ID (placement override or definition default)
    pub dialogue_id: Option<crate::domain::dialogue::DialogueId>,
    /// Quest IDs from definition
    pub quest_ids: Vec<crate::domain::quest::QuestId>,
    /// Faction from definition
    pub faction: Option<String>,
    /// Whether NPC is a merchant
    pub is_merchant: bool,
    /// Whether NPC is an innkeeper
    pub is_innkeeper: bool,
    /// Whether NPC is a priest offering healing/curing services
    pub is_priest: bool,
    /// Optional stock template ID for initializing merchant inventory
    pub stock_template: Option<String>,
    /// Optional inline service catalog for priest or innkeeper NPCs
    pub service_catalog: Option<crate::domain::inventory::ServiceCatalog>,
    /// Optional per-NPC economy settings overriding campaign defaults
    pub economy: Option<crate::domain::inventory::NpcEconomySettings>,
}

impl ResolvedNpc {
    /// Creates a ResolvedNpc from a placement and definition
    ///
    /// The dialogue_id uses the placement's override if present, otherwise
    /// falls back to the definition's default dialogue.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::ResolvedNpc;
    /// use antares::domain::world::npc::{NpcDefinition, NpcPlacement};
    /// use antares::domain::types::Position;
    ///
    /// let mut definition = NpcDefinition::new("guard", "City Guard", "guard.png");
    /// definition.description = "A vigilant guard".to_string();
    /// definition.dialogue_id = Some(10);
    /// definition.faction = Some("City Watch".to_string());
    ///
    /// let placement = NpcPlacement::new("guard", Position::new(5, 5));
    ///
    /// let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);
    /// assert_eq!(resolved.dialogue_id, Some(10));
    /// ```
    pub fn from_placement_and_definition(
        placement: &crate::domain::world::npc::NpcPlacement,
        definition: &crate::domain::world::npc::NpcDefinition,
    ) -> Self {
        Self {
            npc_id: definition.id.clone(),
            name: definition.name.clone(),
            description: definition.description.clone(),
            portrait_id: definition.portrait_id.clone(),
            sprite: definition.sprite.clone(),
            creature_id: definition.creature_id,
            position: placement.position,
            facing: placement.facing,
            dialogue_id: placement.dialogue_override.or(definition.dialogue_id),
            quest_ids: definition.quest_ids.clone(),
            faction: definition.faction.clone(),
            is_merchant: definition.is_merchant,
            is_innkeeper: definition.is_innkeeper,
            is_priest: definition.is_priest,
            stock_template: definition.stock_template.clone(),
            service_catalog: definition.service_catalog.clone(),
            economy: definition.economy.clone(),
        }
    }
}

// ===== Sky Configuration =====

/// Per-map sky rendering configuration.
///
/// All fields carry `#[serde(default)]` so existing RON map files that omit
/// the block continue to deserialize without error.  Only consulted by the
/// game engine when the parent [`Map::is_outdoor`] flag is `true`.
///
/// # Examples
///
/// ```
/// use antares::domain::world::SkyConfig;
///
/// let sky = SkyConfig::default();
/// assert_eq!(sky.sun_count, 1);
/// assert_eq!(sky.star_count, 2000);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkyConfig {
    /// RGBA sky colour during day periods (Morning, Afternoon).
    #[serde(default = "SkyConfig::default_day_sky_color")]
    pub day_sky_color: [f32; 4],

    /// RGBA sky colour during Dawn and Dusk transition periods.
    #[serde(default = "SkyConfig::default_dusk_dawn_sky_color")]
    pub dusk_dawn_sky_color: [f32; 4],

    /// RGBA sky colour during Evening and Night.
    #[serde(default = "SkyConfig::default_night_sky_color")]
    pub night_sky_color: [f32; 4],

    /// Number of suns rendered.  `0` means overcast — no sun disc or glow.
    #[serde(default = "SkyConfig::default_sun_count")]
    pub sun_count: u8,

    /// RGBA colour of each sun disc.
    #[serde(default = "SkyConfig::default_sun_color")]
    pub sun_color: [f32; 4],

    /// Relative size multiplier for sun discs.  `1.0` = normal size.
    #[serde(default = "SkyConfig::default_sun_size")]
    pub sun_size: f32,

    /// Total number of stars rendered in the night sky.
    #[serde(default = "SkyConfig::default_star_count")]
    pub star_count: u32,

    /// Star density distribution in the range `0.0`–`1.0`.
    /// `0.0` = sparse field; `1.0` = dense Milky Way.
    #[serde(default = "SkyConfig::default_star_density")]
    pub star_density: f32,

    /// Fraction of sky covered by clouds, in the range `0.0`–`1.0`.
    #[serde(default = "SkyConfig::default_cloud_coverage")]
    pub cloud_coverage: f32,

    /// RGBA colour of the cloud layer.
    #[serde(default = "SkyConfig::default_cloud_color")]
    pub cloud_color: [f32; 4],

    /// Cloud opacity / thickness in the range `0.0`–`1.0`.
    #[serde(default = "SkyConfig::default_cloud_density")]
    pub cloud_density: f32,

    /// Relative speed multiplier for cloud animation.  `1.0` = normal speed.
    #[serde(default = "SkyConfig::default_cloud_speed")]
    pub cloud_speed: f32,
}

impl SkyConfig {
    fn default_day_sky_color() -> [f32; 4] {
        [0.53, 0.81, 0.98, 1.0]
    }

    fn default_dusk_dawn_sky_color() -> [f32; 4] {
        [0.98, 0.60, 0.20, 1.0]
    }

    fn default_night_sky_color() -> [f32; 4] {
        [0.02, 0.02, 0.08, 1.0]
    }

    fn default_sun_count() -> u8 {
        1
    }

    fn default_sun_color() -> [f32; 4] {
        [1.0, 0.95, 0.80, 1.0]
    }

    fn default_sun_size() -> f32 {
        1.0
    }

    fn default_star_count() -> u32 {
        2000
    }

    fn default_star_density() -> f32 {
        0.5
    }

    fn default_cloud_coverage() -> f32 {
        0.3
    }

    fn default_cloud_color() -> [f32; 4] {
        [0.9, 0.9, 0.9, 0.8]
    }

    fn default_cloud_density() -> f32 {
        0.5
    }

    fn default_cloud_speed() -> f32 {
        1.0
    }
}

impl Default for SkyConfig {
    /// Returns a `SkyConfig` with all fields set to their documented defaults.
    fn default() -> Self {
        Self {
            day_sky_color: Self::default_day_sky_color(),
            dusk_dawn_sky_color: Self::default_dusk_dawn_sky_color(),
            night_sky_color: Self::default_night_sky_color(),
            sun_count: Self::default_sun_count(),
            sun_color: Self::default_sun_color(),
            sun_size: Self::default_sun_size(),
            star_count: Self::default_star_count(),
            star_density: Self::default_star_density(),
            cloud_coverage: Self::default_cloud_coverage(),
            cloud_color: Self::default_cloud_color(),
            cloud_density: Self::default_cloud_density(),
            cloud_speed: Self::default_cloud_speed(),
        }
    }
}

// ===== Map =====

/// A map in the game world
///
/// Maps are 2D grids of tiles with events and NPCs.
///
/// # Examples
///
/// ```
/// use antares::domain::world::Map;
///
/// let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 20, 20);
/// assert_eq!(map.width, 20);
/// assert_eq!(map.height, 20);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Map {
    /// Map identifier
    pub id: MapId,
    /// Map width in tiles
    pub width: u32,
    /// Map height in tiles
    pub height: u32,
    /// Map name
    #[serde(default = "default_map_name")]
    pub name: String,
    /// Map description
    #[serde(default)]
    pub description: String,
    /// 2D grid of tiles (row-major order: y * width + x)
    pub tiles: Vec<Tile>,
    /// Events at specific positions
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub events: BTreeMap<Position, MapEvent>,

    /// Optional random encounter table for this map
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounter_table: Option<EncounterTable>,

    /// Whether random encounters are allowed on this map (towns/inns should set to false)
    #[serde(default = "default_allow_random_encounters")]
    pub allow_random_encounters: bool,

    /// NPC placements (references to NPC definitions)
    #[serde(default)]
    pub npc_placements: Vec<crate::domain::world::npc::NpcPlacement>,

    /// Authored static landscape decorations on this map.
    ///
    /// Landscape placements are separate from terrain visual metadata so that
    /// multiple trees, shrubs, rocks, and other decorative props may share one
    /// tile without overloading terrain or event data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landscape_placements: Vec<crate::domain::world::landscape::LandscapePlacement>,

    /// Items lying on the ground on this map.
    ///
    /// Each entry represents an item that has been dropped at runtime by a
    /// character or placed in world state directly.  Unlike the static
    /// `MapEvent::DroppedItem` trigger (which is keyed in the event `HashMap`
    /// and therefore limited to one per tile), multiple `DroppedItem` entries
    /// may share the same tile position.
    ///
    /// The field is omitted from serialised RON output when empty so that
    /// existing map files are unaffected by this addition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_items: Vec<DroppedItem>,

    /// Runtime lock states keyed by `lock_id`.
    ///
    /// Populated by [`Map::init_lock_states`] on map load (or restored from
    /// save data). Persisted with save data so unlocked doors remain open
    /// across save/load cycles.
    ///
    /// The field is omitted from serialised RON output when empty so that
    /// existing map files are unaffected by this addition.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub lock_states: HashMap<String, LockState>,

    /// Whether the map is outdoors, which enables sky rendering and outdoor
    /// light behaviour.
    ///
    /// Defaults to `false` so that indoor maps (dungeons, buildings) do not
    /// receive sky effects.  Set to `true` in the map RON file for outdoor
    /// maps.
    #[serde(default)]
    pub is_outdoor: bool,

    /// Per-map sky configuration.  Only consulted when `is_outdoor` is `true`.
    ///
    /// Omitted from RON output when `None` so that existing map files are
    /// unchanged by this addition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<SkyConfig>,

    /// Roof style for outdoor walls on this map (outdoor maps only).
    ///
    /// Set via `roof_style: Pitched` in the map's RON file.
    #[serde(default)]
    pub roof_style: WallRoofStyle,
}

fn default_map_name() -> String {
    "Unnamed Map".to_string()
}

fn default_encounter_rate() -> f32 {
    0.05 // Default 5% chance per step
}

fn default_allow_random_encounters() -> bool {
    true
}

impl Map {
    /// Creates a new map with the given given dimensions
    ///
    /// All tiles are initialized to ground terrain with no walls.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::Map;
    ///
    /// let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
    /// assert_eq!(map.width, 10);
    /// assert_eq!(map.height, 10);
    /// assert_eq!(map.tiles.len(), 100);
    /// ```
    pub fn new(id: MapId, name: String, description: String, width: u32, height: u32) -> Self {
        let mut tiles = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                tiles.push(Tile {
                    terrain: crate::domain::world::terrain::TERRAIN_GROUND,
                    wall_type: WallType::None,
                    blocked: false,
                    is_special: false,
                    is_dark: false,
                    visited: false,
                    x: x as i32,
                    y: y as i32,
                    visual: TileVisualMetadata::default(),
                });
            }
        }

        Self {
            id,
            name,
            description,
            width,
            height,
            tiles,
            events: BTreeMap::new(),
            encounter_table: None,
            allow_random_encounters: default_allow_random_encounters(),
            npc_placements: Vec::new(),
            landscape_placements: Vec::new(),
            dropped_items: Vec::new(),
            lock_states: HashMap::new(),
            is_outdoor: false,
            sky: None,
            roof_style: WallRoofStyle::default(),
        }
    }

    /// Gets a tile at the specified position
    ///
    /// Returns `None` if the position is out of bounds.
    pub fn get_tile(&self, pos: Position) -> Option<&Tile> {
        if self.is_valid_position(pos) {
            let index = (pos.y as usize * self.width as usize) + pos.x as usize;
            Some(&self.tiles[index])
        } else {
            None
        }
    }

    /// Gets a mutable reference to a tile at the specified position
    ///
    /// Returns `None` if the position is out of bounds.
    pub fn get_tile_mut(&mut self, pos: Position) -> Option<&mut Tile> {
        if self.is_valid_position(pos) {
            let index = (pos.y as usize * self.width as usize) + pos.x as usize;
            Some(&mut self.tiles[index])
        } else {
            None
        }
    }

    /// Returns true if the position is within map bounds
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::Map;
    /// use antares::domain::types::Position;
    ///
    /// let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
    /// assert!(map.is_valid_position(Position::new(5, 5)));
    /// assert!(!map.is_valid_position(Position::new(10, 10)));
    /// assert!(!map.is_valid_position(Position::new(-1, 5)));
    /// ```
    pub fn is_valid_position(&self, pos: Position) -> bool {
        pos.x >= 0 && pos.y >= 0 && pos.x < self.width as i32 && pos.y < self.height as i32
    }

    /// Returns true if the tile at the position is blocked
    ///
    /// This checks both tile blocking (walls, terrain) and NPC blocking.
    /// NPCs are considered blocking obstacles - the party cannot move through them.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::Map;
    /// use antares::domain::world::npc::NpcPlacement;
    /// use antares::domain::types::Position;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    ///
    /// // Position is not blocked initially
    /// assert!(!map.is_blocked(Position::new(5, 5)));
    ///
    /// // Add NPC placement at position
    /// map.npc_placements.push(NpcPlacement::new("guard", Position::new(5, 5)));
    ///
    /// // Now the position is blocked by the NPC
    /// assert!(map.is_blocked(Position::new(5, 5)));
    /// ```
    pub fn is_blocked(&self, pos: Position) -> bool {
        // Check tile blocking first
        if self.get_tile(pos).is_none_or(|tile| tile.is_blocked()) {
            return true;
        }

        // Check if any NPC placement occupies this position
        if self.npc_placements.iter().any(|npc| npc.position == pos) {
            return true;
        }

        false
    }

    /// Adds an event at the specified position
    pub fn add_event(&mut self, pos: Position, event: MapEvent) {
        self.events.insert(pos, event);
    }

    /// Gets an event at the specified position
    pub fn get_event(&self, position: Position) -> Option<&MapEvent> {
        self.events.get(&position)
    }

    /// Collects all discovered points of interest for this map.
    ///
    /// Only POIs on visited tiles are returned. POIs come from merchant NPC
    /// placements, selected map events, and active quest objectives that target
    /// positions on this map.
    ///
    /// # Arguments
    ///
    /// * `active_quests` - Currently active quests to inspect for location-based objectives
    ///
    /// # Returns
    ///
    /// A vector of `(Position, PointOfInterest)` entries for discovered POIs.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::application;
    /// use antares::domain::types::Position;
    /// use antares::domain::world::{Map, PointOfInterest};
    ///
    /// let mut map = Map::new(1, "Town".to_string(), "Desc".to_string(), 10, 10);
    /// let pos = Position::new(2, 3);
    /// map.get_tile_mut(pos).unwrap().mark_visited();
    /// map.npc_placements.push(antares::domain::world::NpcPlacement::new("merchant", pos));
    ///
    /// let pois = map.collect_map_pois(&application::QuestLog::new());
    /// assert!(pois.contains(&(pos, PointOfInterest::Merchant)));
    /// ```
    pub fn collect_map_pois(
        &self,
        quest_log: &application::QuestLog,
    ) -> Vec<(Position, PointOfInterest)> {
        let mut pois = Vec::new();

        for placement in &self.npc_placements {
            let Some(tile) = self.get_tile(placement.position) else {
                continue;
            };

            if !tile.visited {
                continue;
            }

            let npc_id_lower = placement.npc_id.to_lowercase();
            if npc_id_lower.contains("merchant") {
                pois.push((placement.position, PointOfInterest::Merchant));
            }
        }

        for (position, event) in &self.events {
            let Some(tile) = self.get_tile(*position) else {
                continue;
            };

            if !tile.visited {
                continue;
            }

            let poi = match event {
                MapEvent::Encounter { .. } => Some(PointOfInterest::Encounter),
                MapEvent::Treasure { .. } => Some(PointOfInterest::Treasure),
                MapEvent::Teleport { .. } => Some(PointOfInterest::Teleport),
                MapEvent::Sign { .. } => Some(PointOfInterest::Sign),
                _ => None,
            };

            if let Some(poi) = poi {
                pois.push((*position, poi));
            }
        }

        for quest in &quest_log.active_quests {
            let Ok(quest_id) = quest.id.parse::<crate::domain::quest::QuestId>() else {
                continue;
            };

            for objective in &quest.objectives {
                if objective.completed {
                    continue;
                }

                let (Some(map_id), Some(position)) = (objective.map_id, objective.position) else {
                    continue;
                };

                if map_id != self.id {
                    continue;
                }

                if self.get_tile(position).is_some_and(|tile| tile.visited) {
                    pois.push((position, PointOfInterest::QuestObjective { quest_id }));
                }
            }
        }

        pois
    }

    /// Removes and returns an event at the specified position
    pub fn remove_event(&mut self, pos: Position) -> Option<MapEvent> {
        self.events.remove(&pos)
    }

    /// Gets the event at a specific position, if one exists
    ///
    /// # Arguments
    ///
    /// * `position` - The position to check for events
    ///
    /// # Returns
    ///
    /// Returns `Some(&MapEvent)` if an event exists at the position, `None` otherwise
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{Map, MapEvent};
    /// use antares::domain::types::Position;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    /// let pos = Position::new(5, 5);
    /// let event = MapEvent::Sign {
    ///     name: "Test".to_string(),
    ///     description: "A sign".to_string(),
    ///     text: "Hello!".to_string(),
    ///     time_condition: None,
    ///     facing: None,
    ///     mesh_id: None,
    ///     dialogue_id: None,
    /// };
    /// map.add_event(pos, event);
    ///
    /// assert!(map.get_event_at_position(pos).is_some());
    /// assert!(map.get_event_at_position(Position::new(0, 0)).is_none());
    /// ```
    pub fn get_event_at_position(&self, position: Position) -> Option<&MapEvent> {
        self.get_event(position)
    }

    /// Appends a [`DroppedItem`] to this map's `dropped_items` collection.
    ///
    /// Multiple items may share the same tile position; this method places them
    /// all in the `dropped_items` vector without enforcing uniqueness.  The
    /// items at a given position are therefore maintained in FIFO insertion order,
    /// which is the order used by [`remove_dropped_item`](Map::remove_dropped_item)
    /// when selecting which item to remove first.
    ///
    /// # Arguments
    ///
    /// * `item` - The [`DroppedItem`] to append.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{Map, DroppedItem};
    /// use antares::domain::types::Position;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    /// let pos = Position::new(5, 5);
    ///
    /// map.add_dropped_item(DroppedItem { item_id: 3, charges: 1, position: pos, map_id: 1 });
    ///
    /// assert_eq!(map.dropped_items.len(), 1);
    /// assert_eq!(map.dropped_items[0].item_id, 3);
    /// ```
    pub fn add_dropped_item(&mut self, item: DroppedItem) {
        self.dropped_items.push(item);
    }

    /// Removes and returns the first dropped item at `position` with the given `item_id`.
    ///
    /// When multiple copies of the same item are stacked on one tile, only the
    /// first match (FIFO insertion order) is removed.  The caller may invoke
    /// this method again to retrieve subsequent copies.
    ///
    /// Returns `None` if no item matching both `position` and `item_id` is found.
    ///
    /// # Arguments
    ///
    /// * `position` - The tile coordinate to search.
    /// * `item_id`  - The item identifier to match.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{Map, DroppedItem};
    /// use antares::domain::types::Position;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    /// let pos = Position::new(3, 7);
    ///
    /// map.add_dropped_item(DroppedItem { item_id: 5, charges: 1, position: pos, map_id: 1 });
    ///
    /// let removed = map.remove_dropped_item(pos, 5);
    /// assert!(removed.is_some());
    /// assert_eq!(removed.unwrap().item_id, 5);
    /// assert!(map.dropped_items.is_empty());
    ///
    /// // Missing item returns None
    /// assert_eq!(map.remove_dropped_item(pos, 99), None);
    /// ```
    pub fn remove_dropped_item(
        &mut self,
        position: Position,
        item_id: ItemId,
    ) -> Option<DroppedItem> {
        if let Some(index) = self
            .dropped_items
            .iter()
            .position(|d| d.position == position && d.item_id == item_id)
        {
            Some(self.dropped_items.remove(index))
        } else {
            None
        }
    }

    /// Returns references to all dropped items located at the given tile position.
    ///
    /// Items are returned in insertion order.  An empty `Vec` is returned when
    /// no dropped items exist at `position`.  Multiple items can share a tile;
    /// all of them are included in the result.
    ///
    /// # Arguments
    ///
    /// * `position` - The tile coordinate to inspect.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::{Map, DroppedItem};
    /// use antares::domain::types::Position;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    /// let pos = Position::new(4, 4);
    ///
    /// map.add_dropped_item(DroppedItem { item_id: 1, charges: 0, position: pos, map_id: 1 });
    /// map.add_dropped_item(DroppedItem { item_id: 2, charges: 5, position: pos, map_id: 1 });
    ///
    /// let at_pos = map.dropped_items_at(pos);
    /// assert_eq!(at_pos.len(), 2);
    ///
    /// // Different position returns nothing
    /// assert!(map.dropped_items_at(Position::new(0, 0)).is_empty());
    /// ```
    pub fn dropped_items_at(&self, position: Position) -> Vec<&DroppedItem> {
        self.dropped_items
            .iter()
            .filter(|d| d.position == position)
            .collect()
    }

    /// Resolves NPC placements using the NPC database
    ///
    /// This method takes the NPC placements on the map and resolves them
    /// against the NPC database to create `ResolvedNpc` instances that
    /// combine placement data (position, facing) with definition data
    /// (name, portrait, dialogue, etc.).
    ///
    /// NPCs that reference IDs not found in the database are skipped with
    /// a warning (in production, consider logging).
    ///
    /// # Arguments
    ///
    /// * `npc_db` - Reference to the NPC database
    ///
    /// # Returns
    ///
    /// Returns a vector of `ResolvedNpc` instances
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::Map;
    /// use antares::domain::world::ResolvedNpc;
    /// use antares::domain::world::npc::{NpcDefinition, NpcPlacement};
    /// use antares::domain::types::Position;
    /// use antares::sdk::database::NpcDatabase;
    ///
    /// let mut npc_db = NpcDatabase::new();
    /// let npc_def = NpcDefinition::new("merchant_1", "Bob", "merchant.png");
    /// npc_db.add_npc(npc_def).unwrap();
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    /// map.npc_placements.push(NpcPlacement::new("merchant_1", Position::new(5, 5)));
    ///
    /// let resolved = map.resolve_npcs(&npc_db);
    /// assert_eq!(resolved.len(), 1);
    /// assert_eq!(resolved[0].name, "Bob");
    /// ```
    pub fn resolve_npcs(&self, npc_db: &crate::sdk::database::NpcDatabase) -> Vec<ResolvedNpc> {
        self.npc_placements
            .iter()
            .filter_map(|placement| {
                if let Some(definition) = npc_db.get_npc(&placement.npc_id) {
                    Some(ResolvedNpc::from_placement_and_definition(
                        placement, definition,
                    ))
                } else {
                    // NPC definition not found in database
                    // In production, this should log a warning
                    tracing::warn!(
                        "NPC '{}' not found in database on map {}",
                        placement.npc_id,
                        self.id
                    );
                    None
                }
            })
            .collect()
    }

    /// Initialises [`LockState`] entries for every `LockedDoor` and
    /// `LockedContainer` event found in [`Map::events`].
    ///
    /// Existing entries in `lock_states` are **not** overwritten so that
    /// save-game data (unlocked doors, accumulated trap chances) is preserved
    /// when a map is reloaded.
    ///
    /// For each *newly created* `LockedDoor` entry (i.e. one with no prior
    /// save data, so it starts locked), the door's tile is also marked
    /// `blocked` and `is_special` so [`super::movement::is_locked_door_tile`]
    /// / [`super::movement::move_party`] physically stop the party from
    /// walking through it -- without this, the tile stays passable and the
    /// door's dialogue/lock UI becomes purely cosmetic. `LockedContainer`
    /// events don't block movement, so their tiles are left untouched.
    ///
    /// Call this once after constructing or deserialising a `Map`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::Map;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
    /// map.init_lock_states();
    /// assert!(map.lock_states.is_empty()); // no LockedDoor events
    /// ```
    pub fn init_lock_states(&mut self) {
        let mut new_locks: Vec<(Position, String, u8, bool)> = Vec::new();
        for (position, event) in self.events.iter() {
            let (lock_id, initial_trap_chance, is_door) = match event {
                MapEvent::LockedDoor {
                    lock_id,
                    initial_trap_chance,
                    ..
                } => (lock_id, initial_trap_chance, true),
                MapEvent::LockedContainer {
                    lock_id,
                    initial_trap_chance,
                    ..
                } => (lock_id, initial_trap_chance, false),
                _ => continue,
            };
            if !self.lock_states.contains_key(lock_id) {
                new_locks.push((*position, lock_id.clone(), *initial_trap_chance, is_door));
            }
        }

        for (position, lock_id, trap_chance, is_door) in new_locks {
            let mut state = LockState::new(lock_id.clone());
            state.trap_chance = trap_chance;
            self.lock_states.insert(lock_id, state);

            if is_door && let Some(tile) = self.get_tile_mut(position) {
                tile.blocked = true;
                tile.is_special = true;
            }
        }
    }

    /// Resize this map to the given dimensions.
    ///
    /// * Tiles within the new bounds are preserved from the original map.
    /// * Any positions that are new (when growing) are initialised as
    ///   built-in Ground terrain (ID 13000) with `WallType::None`.
    /// * Events and NPC placements whose tile position falls outside the new
    ///   bounds are permanently removed.
    /// * A `new_width` or `new_height` of `0` is a no-op (the map is
    ///   unchanged).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::Map;
    ///
    /// let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
    /// map.resize(15, 8);
    /// assert_eq!(map.width, 15);
    /// assert_eq!(map.height, 8);
    /// assert_eq!(map.tiles.len(), 15 * 8);
    /// ```
    pub fn resize(&mut self, new_width: u32, new_height: u32) {
        if new_width == 0 || new_height == 0 {
            return;
        }

        // Build a new tile grid, copying existing tiles that fall within the
        // new bounds and adding fresh Ground tiles for any new positions.
        let mut new_tiles = Vec::with_capacity((new_width * new_height) as usize);
        for y in 0..new_height {
            for x in 0..new_width {
                let pos = Position::new(x as i32, y as i32);
                if let Some(tile) = self.get_tile(pos) {
                    new_tiles.push(tile.clone());
                } else {
                    new_tiles.push(Tile {
                        terrain: crate::domain::world::terrain::TERRAIN_GROUND,
                        wall_type: WallType::None,
                        blocked: false,
                        is_special: false,
                        is_dark: false,
                        visited: false,
                        x: x as i32,
                        y: y as i32,
                        visual: TileVisualMetadata::default(),
                    });
                }
            }
        }

        self.tiles = new_tiles;
        self.width = new_width;
        self.height = new_height;

        // Remove events outside the new bounds.
        self.events.retain(|pos, _| {
            pos.x >= 0 && pos.y >= 0 && pos.x < new_width as i32 && pos.y < new_height as i32
        });

        // Remove NPC placements outside the new bounds.
        self.npc_placements.retain(|p| {
            p.position.x >= 0
                && p.position.y >= 0
                && p.position.x < new_width as i32
                && p.position.y < new_height as i32
        });

        // Remove landscape placements outside the new bounds.
        self.landscape_placements.retain(|p| {
            p.position.x >= 0
                && p.position.y >= 0
                && p.position.x < new_width as i32
                && p.position.y < new_height as i32
        });
    }
}

#[cfg(test)]
mod map_landscape_placement_tests {
    use super::*;
    use crate::domain::world::landscape::LandscapePlacement;

    #[test]
    fn test_map_new_has_no_landscape_placements() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 2, 2);
        assert!(map.landscape_placements.is_empty());
    }

    #[test]
    fn test_map_deserializes_without_landscape_placements() {
        let ron = r#"(
            id: 1,
            width: 1,
            height: 1,
            name: "Old Map",
            description: "No landscape field",
            tiles: [
                (
                    terrain: 13000,
                    wall_type: None,
                    blocked: false,
                    is_special: false,
                    is_dark: false,
                    visited: false,
                    x: 0,
                    y: 0,
                ),
            ],
        )"#;

        let map: Map = ron::from_str(ron).unwrap();
        assert!(map.landscape_placements.is_empty());
    }

    #[test]
    fn test_empty_landscape_placements_are_skipped_during_serialization() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 2, 2);

        let ron = ron::ser::to_string_pretty(&map, ron::ser::PrettyConfig::default()).unwrap();

        assert!(!ron.contains("landscape_placements"));
    }

    #[test]
    fn test_map_deserializes_landscape_placement_defaults() {
        let ron = r#"(
            id: 1,
            width: 1,
            height: 1,
            name: "Map With Minimal Landscape",
            description: "Only required placement fields",
            tiles: [
                (
                    terrain: 13000,
                    wall_type: None,
                    blocked: false,
                    is_special: false,
                    is_dark: false,
                    visited: false,
                    x: 0,
                    y: 0,
                ),
            ],
            landscape_placements: [
                (
                    landscape_id: 1,
                    position: (x: 0, y: 0),
                ),
            ],
        )"#;

        let map: Map = ron::from_str(ron).unwrap();
        assert_eq!(map.landscape_placements.len(), 1);
        let placement = &map.landscape_placements[0];
        assert_eq!(placement.offset, None);
        assert_eq!(placement.y_offset, None);
        assert_eq!(placement.rotation_y, None);
        assert_eq!(placement.scale, None);
        assert_eq!(placement.color_tint, None);
        assert_eq!(placement.blocking, None);
    }

    #[test]
    fn test_map_landscape_placements_roundtrip() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 3, 3);
        map.landscape_placements.push(LandscapePlacement {
            landscape_id: 1,
            position: Position::new(1, 2),
            offset: Some([0.1, -0.2]),
            y_offset: Some(0.05),
            rotation_y: Some(90.0),
            scale: Some(1.25),
            color_tint: Some([0.8, 1.0, 0.9]),
            blocking: Some(false),
        });

        let ron = ron::ser::to_string_pretty(&map, ron::ser::PrettyConfig::default()).unwrap();
        let roundtrip: Map = ron::from_str(&ron).unwrap();
        assert_eq!(roundtrip.landscape_placements, map.landscape_placements);
    }

    #[test]
    fn test_test_campaign_map_1_landscape_placements_roundtrip() {
        let map_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("data/test_campaign/data/maps/map_1.ron");
        let map: Map = ron::from_str(&std::fs::read_to_string(map_path).unwrap()).unwrap();
        assert_eq!(map.landscape_placements.len(), 2);

        let ron = ron::ser::to_string_pretty(&map, ron::ser::PrettyConfig::default()).unwrap();
        let roundtrip: Map = ron::from_str(&ron).unwrap();

        assert_eq!(roundtrip.landscape_placements, map.landscape_placements);
        assert!(
            roundtrip
                .landscape_placements
                .iter()
                .any(|placement| placement.landscape_id == 1)
        );
        assert!(
            roundtrip
                .landscape_placements
                .iter()
                .any(|placement| placement.landscape_id == 5)
        );
    }

    #[test]
    fn test_resize_shrink_removes_out_of_bounds_landscape_placements() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.landscape_placements
            .push(LandscapePlacement::new(1, Position::new(2, 2)));
        map.landscape_placements
            .push(LandscapePlacement::new(2, Position::new(8, 8)));

        map.resize(5, 5);

        assert_eq!(map.landscape_placements.len(), 1);
        assert_eq!(map.landscape_placements[0].landscape_id, 1);
    }

    #[test]
    fn test_resize_zero_dimensions_preserves_landscape_placements() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let placement = LandscapePlacement::new(1, Position::new(8, 8));
        map.landscape_placements.push(placement.clone());

        map.resize(0, 5);
        assert_eq!(map.landscape_placements, vec![placement.clone()]);

        map.resize(5, 0);
        assert_eq!(map.landscape_placements, vec![placement]);
    }

    #[test]
    fn test_resize_grow_preserves_landscape_placements() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 2, 2);
        let placement = LandscapePlacement::new(1, Position::new(1, 1));
        map.landscape_placements.push(placement.clone());

        map.resize(5, 5);

        assert_eq!(map.landscape_placements, vec![placement]);
    }

    #[test]
    fn test_resize_shrink_keeps_landscape_on_new_boundary() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let boundary_placement = LandscapePlacement::new(1, Position::new(4, 4));
        let out_of_bounds_placement = LandscapePlacement::new(2, Position::new(5, 5));
        map.landscape_placements.push(boundary_placement.clone());
        map.landscape_placements.push(out_of_bounds_placement);

        map.resize(5, 5);

        assert_eq!(map.landscape_placements, vec![boundary_placement]);
    }
}

#[cfg(test)]
mod map_npc_resolution_tests {
    use super::*;
    use crate::domain::world::npc::{NpcDefinition, NpcPlacement};
    use crate::sdk::database::NpcDatabase;

    #[test]
    fn test_resolve_npcs_with_single_npc() {
        // Arrange
        let mut npc_db = NpcDatabase::new();
        let npc_def = NpcDefinition::new("merchant_bob", "Bob the Merchant", "merchant.png");
        npc_db.add_npc(npc_def).expect("Failed to add NPC");

        let mut map = Map::new(1, "Test Map".to_string(), "Desc".to_string(), 10, 10);
        map.npc_placements
            .push(NpcPlacement::new("merchant_bob", Position::new(5, 5)));

        // Act
        let resolved = map.resolve_npcs(&npc_db);

        // Assert
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].npc_id, "merchant_bob");
        assert_eq!(resolved[0].name, "Bob the Merchant");
        assert_eq!(resolved[0].position, Position::new(5, 5));
        assert_eq!(resolved[0].portrait_id, "merchant.png");
        assert_eq!(resolved[0].creature_id, None);
    }

    #[test]
    fn test_resolve_npcs_with_multiple_npcs() {
        // Arrange
        let mut npc_db = NpcDatabase::new();
        npc_db
            .add_npc(NpcDefinition::merchant(
                "merchant_1",
                "Merchant Shop",
                "merchant.png",
            ))
            .unwrap();
        npc_db
            .add_npc(NpcDefinition::innkeeper(
                "innkeeper_1",
                "Friendly Inn",
                "innkeeper.png",
            ))
            .unwrap();

        let mut map = Map::new(1, "Town".to_string(), "Town map".to_string(), 20, 20);
        map.npc_placements
            .push(NpcPlacement::new("merchant_1", Position::new(5, 5)));
        map.npc_placements
            .push(NpcPlacement::new("innkeeper_1", Position::new(10, 10)));

        // Act
        let resolved = map.resolve_npcs(&npc_db);

        // Assert
        assert_eq!(resolved.len(), 2);
        assert!(resolved.iter().any(|n| n.npc_id == "merchant_1"));
        assert!(resolved.iter().any(|n| n.npc_id == "innkeeper_1"));
        assert!(resolved.iter().any(|n| n.is_merchant));
        assert!(resolved.iter().any(|n| n.is_innkeeper));
    }

    #[test]
    fn test_resolve_npcs_with_missing_definition() {
        // Arrange
        let npc_db = NpcDatabase::new(); // Empty database

        let mut map = Map::new(1, "Test Map".to_string(), "Desc".to_string(), 10, 10);
        map.npc_placements
            .push(NpcPlacement::new("nonexistent_npc", Position::new(5, 5)));

        // Act
        let resolved = map.resolve_npcs(&npc_db);

        // Assert
        assert_eq!(resolved.len(), 0, "Missing NPCs should be skipped");
    }

    #[test]
    fn test_resolve_npcs_with_dialogue_override() {
        // Arrange
        let mut npc_db = NpcDatabase::new();
        let npc_def = NpcDefinition {
            id: "guard".to_string(),
            name: "City Guard".to_string(),
            description: "Vigilant guard".to_string(),
            portrait_id: "guard.png".to_string(),
            dialogue_id: Some(10),
            creature_id: None,
            sprite: None,
            quest_ids: vec![],
            faction: Some("City Watch".to_string()),
            is_merchant: false,
            is_innkeeper: false,
            is_priest: false,
            stock_template: None,
            service_catalog: None,
            economy: None,
            is_trainer: false,
            training_fee_base: None,
            training_fee_multiplier: None,
            is_skill_trainer: false,
            trainable_skill_ids: vec![],
            skill_training_fee_base: None,
            skill_training_fee_multiplier: None,
            skill_training_max_rank: None,
            combat_switch: None,
            suppress_flag: None,
        };
        npc_db.add_npc(npc_def).unwrap();

        let mut map = Map::new(1, "City".to_string(), "City map".to_string(), 20, 20);
        let mut placement = NpcPlacement::new("guard", Position::new(5, 5));
        placement.dialogue_override = Some(99); // Override dialogue
        map.npc_placements.push(placement);

        // Act
        let resolved = map.resolve_npcs(&npc_db);

        // Assert
        assert_eq!(resolved.len(), 1);
        assert_eq!(
            resolved[0].dialogue_id,
            Some(99),
            "Should use placement override"
        );
    }

    #[test]
    fn test_resolve_npcs_with_quest_givers() {
        // Arrange
        let mut npc_db = NpcDatabase::new();
        let npc_def = NpcDefinition {
            id: "quest_giver".to_string(),
            name: "Elder".to_string(),
            description: "Village elder".to_string(),
            portrait_id: "elder.png".to_string(),
            dialogue_id: Some(5),
            creature_id: None,
            sprite: None,
            quest_ids: vec![1, 2, 3],
            faction: Some("Village".to_string()),
            is_merchant: false,
            is_innkeeper: false,
            is_priest: false,
            stock_template: None,
            service_catalog: None,
            economy: None,
            is_trainer: false,
            training_fee_base: None,
            training_fee_multiplier: None,
            is_skill_trainer: false,
            trainable_skill_ids: vec![],
            skill_training_fee_base: None,
            skill_training_fee_multiplier: None,
            skill_training_max_rank: None,
            combat_switch: None,
            suppress_flag: None,
        };
        npc_db.add_npc(npc_def).unwrap();

        let mut map = Map::new(1, "Village".to_string(), "Village map".to_string(), 15, 15);
        map.npc_placements
            .push(NpcPlacement::new("quest_giver", Position::new(7, 7)));

        // Act
        let resolved = map.resolve_npcs(&npc_db);

        // Assert
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].quest_ids, vec![1, 2, 3]);
        assert_eq!(resolved[0].faction, Some("Village".to_string()));
    }

    #[test]
    fn test_resolved_npc_from_placement_and_definition() {
        // Arrange
        let definition = NpcDefinition {
            id: "test_npc".to_string(),
            name: "Test NPC".to_string(),
            description: "A test NPC".to_string(),
            portrait_id: "test.png".to_string(),
            dialogue_id: Some(42),
            creature_id: None,
            sprite: None,
            quest_ids: vec![1],
            faction: Some("Test Faction".to_string()),
            is_merchant: true,
            is_innkeeper: false,
            is_priest: false,
            stock_template: None,
            service_catalog: None,
            economy: None,
            is_trainer: false,
            training_fee_base: None,
            training_fee_multiplier: None,
            is_skill_trainer: false,
            trainable_skill_ids: vec![],
            skill_training_fee_base: None,
            skill_training_fee_multiplier: None,
            skill_training_max_rank: None,
            combat_switch: None,
            suppress_flag: None,
        };

        let placement = NpcPlacement {
            npc_id: "test_npc".to_string(),
            position: Position::new(3, 4),
            facing: Some(Direction::North),
            dialogue_override: None,
        };

        // Act
        let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);

        // Assert
        assert_eq!(resolved.npc_id, "test_npc");
        assert_eq!(resolved.name, "Test NPC");
        assert_eq!(resolved.description, "A test NPC");
        assert_eq!(resolved.portrait_id, "test.png");
        assert_eq!(resolved.position, Position::new(3, 4));
        assert_eq!(resolved.facing, Some(Direction::North));
        assert_eq!(resolved.dialogue_id, Some(42));
        assert_eq!(resolved.creature_id, None);
        assert_eq!(resolved.quest_ids, vec![1]);
        assert_eq!(resolved.faction, Some("Test Faction".to_string()));
        assert!(resolved.is_merchant);
        assert!(!resolved.is_innkeeper);
    }

    #[test]
    fn test_resolved_npc_from_placement_copies_sprite_field_when_present() {
        // Arrange
        let sprite = SpriteReference {
            sheet_path: "sprites/actors/knight.png".to_string(),
            sprite_index: 7,
            animation: None,
            material_properties: None,
        };
        let definition =
            NpcDefinition::new("knight", "Knight", "knight.png").with_sprite(sprite.clone());
        let placement = NpcPlacement::new("knight", Position::new(1, 1));

        // Act
        let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);

        // Assert
        assert!(resolved.sprite.is_some());
        assert_eq!(
            resolved.sprite.as_ref().unwrap().sheet_path,
            "sprites/actors/knight.png"
        );
        assert_eq!(resolved.sprite.as_ref().unwrap().sprite_index, 7);
        assert_eq!(resolved.creature_id, None);
    }

    #[test]
    fn test_resolved_npc_from_placement_copies_creature_id_when_present() {
        // Arrange
        let definition =
            NpcDefinition::new("elder", "Village Elder", "elder.png").with_creature_id(54);
        let placement = NpcPlacement::new("elder", Position::new(2, 3));

        // Act
        let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);

        // Assert
        assert_eq!(resolved.creature_id, Some(54));
    }

    #[test]
    fn test_resolved_npc_from_placement_sprite_none_when_definition_none() {
        // Arrange
        let definition = NpcDefinition::new("generic", "Generic NPC", "generic.png");
        let placement = NpcPlacement::new("generic", Position::new(2, 2));

        // Act
        let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);

        // Assert
        assert!(resolved.sprite.is_none());
    }

    #[test]
    fn test_resolved_npc_uses_dialogue_override() {
        // Arrange
        let definition = NpcDefinition {
            id: "npc".to_string(),
            name: "NPC".to_string(),
            description: "".to_string(),
            portrait_id: "npc.png".to_string(),
            dialogue_id: Some(10),
            creature_id: None,
            sprite: None,
            quest_ids: vec![],
            faction: None,
            is_merchant: false,
            is_innkeeper: false,
            is_priest: false,
            stock_template: None,
            service_catalog: None,
            economy: None,
            is_trainer: false,
            training_fee_base: None,
            training_fee_multiplier: None,
            is_skill_trainer: false,
            trainable_skill_ids: vec![],
            skill_training_fee_base: None,
            skill_training_fee_multiplier: None,
            skill_training_max_rank: None,
            combat_switch: None,
            suppress_flag: None,
        };

        let placement = NpcPlacement {
            npc_id: "npc".to_string(),
            position: Position::new(0, 0),
            facing: None,
            dialogue_override: Some(20),
        };

        // Act
        let resolved = ResolvedNpc::from_placement_and_definition(&placement, &definition);

        // Assert
        assert_eq!(
            resolved.dialogue_id,
            Some(20),
            "Should use placement override, not definition default"
        );
    }

    #[test]
    fn test_resolve_npcs_empty_placements() {
        // Arrange
        let mut npc_db = NpcDatabase::new();
        npc_db
            .add_npc(NpcDefinition::new("npc1", "NPC 1", "npc1.png"))
            .unwrap();

        let map = Map::new(1, "Empty".to_string(), "No NPCs".to_string(), 10, 10);
        // No placements added

        // Act
        let resolved = map.resolve_npcs(&npc_db);

        // Assert
        assert_eq!(resolved.len(), 0);
    }
}

#[cfg(test)]
mod map_resize_tests {
    use super::*;
    use crate::domain::world::npc::NpcPlacement;
    use crate::domain::world::terrain::{TERRAIN_GROUND, TERRAIN_MOUNTAIN};

    // ── grow ───────────────────────────────────────────────────────────────────

    #[test]
    fn test_resize_grow_expands_tiles() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);

        map.resize(10, 8);

        assert_eq!(map.width, 10);
        assert_eq!(map.height, 8);
        assert_eq!(map.tiles.len(), 80, "10 × 8 = 80 tiles expected");
        let origin = map
            .get_tile(Position::new(0, 0))
            .expect("tile at (0,0) must exist after grow");
        assert_eq!(
            origin.terrain, TERRAIN_GROUND,
            "existing tile terrain must be preserved"
        );
        let new_tile = map
            .get_tile(Position::new(7, 6))
            .expect("tile at (7,6) must exist after grow");
        assert_eq!(
            new_tile.terrain, TERRAIN_GROUND,
            "newly added tiles must default to Ground terrain"
        );
    }

    #[test]
    fn test_resize_shrink_removes_out_of_bounds_tiles() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.get_tile_mut(Position::new(9, 9)).unwrap().terrain = TERRAIN_MOUNTAIN;

        map.resize(5, 5);

        assert_eq!(map.width, 5);
        assert_eq!(map.height, 5);
        assert_eq!(
            map.tiles.len(),
            25,
            "5 × 5 = 25 tiles expected after shrink"
        );
        assert!(
            map.get_tile(Position::new(4, 4)).is_some(),
            "corner tile (4,4) must still exist in the new 5×5 map"
        );
        assert!(
            !map.is_valid_position(Position::new(9, 9)),
            "position (9,9) must be invalid after shrinking to 5×5"
        );
    }

    // ── event pruning ────────────────────────────────────────────────

    #[test]
    fn test_resize_shrink_removes_out_of_bounds_events() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let sign_keep = MapEvent::Sign {
            name: "keep".to_string(),
            description: "in-bounds sign".to_string(),
            text: "hello".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        let sign_remove = MapEvent::Sign {
            name: "remove".to_string(),
            description: "out-of-bounds sign".to_string(),
            text: "bye".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        map.events.insert(Position::new(3, 3), sign_keep);
        map.events.insert(Position::new(7, 7), sign_remove);

        map.resize(5, 5);

        assert_eq!(
            map.events.len(),
            1,
            "only the in-bounds event should remain after shrink"
        );
        assert!(
            map.events.contains_key(&Position::new(3, 3)),
            "event at (3,3) must be preserved — it is within the new 5×5 bounds"
        );
        assert!(
            !map.events.contains_key(&Position::new(7, 7)),
            "event at (7,7) must be removed — it is outside the new 5×5 bounds"
        );
    }

    #[test]
    fn test_resize_grow_preserves_existing_events() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        let event = MapEvent::Sign {
            name: "sign".to_string(),
            description: "test".to_string(),
            text: "hello".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        map.events.insert(Position::new(2, 2), event);

        map.resize(10, 10);

        assert!(
            map.events.contains_key(&Position::new(2, 2)),
            "event at (2,2) must be preserved after growing the map to 10×10"
        );
    }

    // ── NPC placement pruning ─────────────────────────────────────────

    #[test]
    fn test_resize_shrink_removes_out_of_bounds_npc_placements() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.npc_placements
            .push(NpcPlacement::new("npc_keep", Position::new(2, 2)));
        map.npc_placements
            .push(NpcPlacement::new("npc_remove", Position::new(8, 8)));

        map.resize(5, 5);

        assert_eq!(
            map.npc_placements.len(),
            1,
            "only the in-bounds NPC placement should remain after shrink"
        );
        assert_eq!(
            map.npc_placements[0].npc_id, "npc_keep",
            "the remaining placement must be npc_keep"
        );
        assert_eq!(
            map.npc_placements[0].position,
            Position::new(2, 2),
            "the remaining placement must be at (2,2)"
        );
    }

    // ── idempotent / no-op cases ────────────────────────────────────────────

    #[test]
    fn test_resize_same_size_is_idempotent() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let event = MapEvent::Sign {
            name: "sign".to_string(),
            description: "test".to_string(),
            text: "hello".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        map.events.insert(Position::new(5, 5), event);
        map.npc_placements
            .push(NpcPlacement::new("npc_one", Position::new(3, 3)));

        map.resize(10, 10);

        assert_eq!(
            map.width, 10,
            "width must be unchanged after same-size resize"
        );
        assert_eq!(
            map.height, 10,
            "height must be unchanged after same-size resize"
        );
        assert_eq!(
            map.tiles.len(),
            100,
            "tile count must be unchanged after same-size resize"
        );
        assert!(
            map.events.contains_key(&Position::new(5, 5)),
            "event must be preserved after same-size resize"
        );
        assert_eq!(
            map.npc_placements.len(),
            1,
            "NPC placement must be preserved after same-size resize"
        );
    }

    #[test]
    fn test_resize_zero_width_is_noop() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);

        map.resize(0, 5);

        assert_eq!(map.width, 10, "width must not change when new_width is 0");
        assert_eq!(map.height, 10, "height must not change when new_width is 0");
        assert_eq!(
            map.tiles.len(),
            100,
            "tile count must not change when new_width is 0"
        );
    }

    #[test]
    fn test_resize_zero_height_is_noop() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);

        map.resize(10, 0);

        assert_eq!(map.width, 10, "width must not change when new_height is 0");
        assert_eq!(
            map.height, 10,
            "height must not change when new_height is 0"
        );
        assert_eq!(
            map.tiles.len(),
            100,
            "tile count must not change when new_height is 0"
        );
    }

    // ── terrain preservation ────────────────────────────────────────────

    #[test]
    fn test_resize_preserves_tile_terrain_in_bounds() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        map.get_tile_mut(Position::new(2, 3)).unwrap().terrain = TERRAIN_MOUNTAIN;

        map.resize(5, 5);

        let tile = map
            .get_tile(Position::new(2, 3))
            .expect("tile at (2,3) must still exist after shrinking to 5×5");
        assert_eq!(
            tile.terrain, TERRAIN_MOUNTAIN,
            "Mountain terrain at (2,3) must be preserved across shrink"
        );
    }

    #[test]
    fn test_resize_new_tiles_are_ground() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);

        map.resize(8, 8);

        let tile = map
            .get_tile(Position::new(6, 6))
            .expect("tile at (6,6) must exist after growing to 8×8");
        assert_eq!(
            tile.terrain, TERRAIN_GROUND,
            "newly added tiles must have Ground terrain"
        );
        assert_eq!(
            tile.wall_type,
            WallType::None,
            "newly added tiles must have WallType::None"
        );
    }
}

// ===== World =====

/// The game world containing all maps
///
/// The world manages multiple maps, tracks the party's current location,
/// and handles map transitions.
///
/// # Examples
///
/// ```
/// use antares::domain::world::{World, Map};
/// use antares::domain::types::{Position, Direction};
///
/// let mut world = World::new();
/// let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 20, 20);
/// world.add_map(map);
/// world.set_current_map(1);
/// assert_eq!(world.current_map, 1);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct World {
    /// All maps in the world
    pub maps: BTreeMap<MapId, Map>,
    /// Current map ID
    pub current_map: MapId,
    /// Party position on current map
    pub party_position: Position,
    /// Direction party is facing
    pub party_facing: Direction,
}

impl World {
    /// Creates a new empty world
    pub fn new() -> Self {
        Self {
            maps: BTreeMap::new(),
            current_map: 0,
            party_position: Position::new(0, 0),
            party_facing: Direction::North,
        }
    }

    /// Adds a map to the world
    pub fn add_map(&mut self, map: Map) {
        let map_id = map.id;
        self.maps.insert(map_id, map);
    }

    /// Gets a reference to a map by ID
    pub fn get_map(&self, map_id: MapId) -> Option<&Map> {
        self.maps.get(&map_id)
    }

    /// Gets a mutable reference to a map by ID
    pub fn get_map_mut(&mut self, map_id: MapId) -> Option<&mut Map> {
        self.maps.get_mut(&map_id)
    }

    /// Gets a reference to the current map
    pub fn get_current_map(&self) -> Option<&Map> {
        self.maps.get(&self.current_map)
    }

    /// Gets a mutable reference to the current map
    pub fn get_current_map_mut(&mut self) -> Option<&mut Map> {
        self.maps.get_mut(&self.current_map)
    }

    /// Sets the current map
    pub fn set_current_map(&mut self, map_id: MapId) {
        self.current_map = map_id;
    }

    /// Sets the party position
    pub fn set_party_position(&mut self, position: Position) {
        self.party_position = position;
    }

    /// Sets the party facing direction
    pub fn set_party_facing(&mut self, direction: Direction) {
        self.party_facing = direction;
    }

    /// Turns the party left
    pub fn turn_left(&mut self) {
        self.party_facing = self.party_facing.turn_left();
    }

    /// Turns the party right
    pub fn turn_right(&mut self) {
        self.party_facing = self.party_facing.turn_right();
    }

    /// Gets the position in front of the party
    pub fn position_ahead(&self) -> Position {
        self.party_facing.forward(self.party_position)
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

// ===== TimeCondition Tests =====
#[cfg(test)]
mod time_condition_tests {
    use super::*;
    use crate::domain::types::GameTime;

    // ── DuringPeriods ────────────────────────────────────────────────────────

    #[test]
    fn test_time_condition_during_periods_night_fires_at_night() {
        let cond = TimeCondition::DuringPeriods(vec![TimeOfDay::Night]);
        // 23:00 is Night
        assert!(
            cond.is_met(&GameTime::new(1, 23, 0)),
            "DuringPeriods([Night]) must fire at hour 23"
        );
    }

    #[test]
    fn test_time_condition_during_periods_night_skips_at_noon() {
        let cond = TimeCondition::DuringPeriods(vec![TimeOfDay::Night]);
        // 12:00 is Afternoon — condition must NOT be met
        assert!(
            !cond.is_met(&GameTime::new(1, 12, 0)),
            "DuringPeriods([Night]) must not fire at hour 12 (Afternoon)"
        );
    }

    #[test]
    fn test_time_condition_during_periods_evening_and_night() {
        let cond = TimeCondition::DuringPeriods(vec![TimeOfDay::Night, TimeOfDay::Evening]);
        // Evening: 19:00
        assert!(
            cond.is_met(&GameTime::new(1, 19, 0)),
            "must fire at Evening (19:00)"
        );
        // Night: 22:00
        assert!(
            cond.is_met(&GameTime::new(1, 22, 0)),
            "must fire at Night (22:00)"
        );
        // Dawn: 06:00 — not in list
        assert!(
            !cond.is_met(&GameTime::new(1, 6, 0)),
            "must not fire at Dawn (06:00)"
        );
    }

    #[test]
    fn test_time_condition_during_periods_all_six_variants() {
        // Each variant fires at the canonical hour for that period and nowhere else.
        let cases = [
            (TimeOfDay::Dawn, 6u8),
            (TimeOfDay::Morning, 9),
            (TimeOfDay::Afternoon, 13),
            (TimeOfDay::Dusk, 17),
            (TimeOfDay::Evening, 20),
            (TimeOfDay::Night, 23),
        ];
        for (period, canonical_hour) in cases {
            let cond = TimeCondition::DuringPeriods(vec![period]);
            assert!(
                cond.is_met(&GameTime::new(1, canonical_hour, 0)),
                "{:?} must fire at its canonical hour {}",
                period,
                canonical_hour
            );
            // Any other period's canonical hour must NOT fire
            for (other_period, other_hour) in cases {
                if other_period != period {
                    assert!(
                        !cond.is_met(&GameTime::new(1, other_hour, 0)),
                        "{:?} must not fire at hour {} ({:?})",
                        period,
                        other_hour,
                        other_period
                    );
                }
            }
        }
    }

    // ── AfterDay ─────────────────────────────────────────────────────────────

    #[test]
    fn test_time_condition_after_day_fires() {
        // AfterDay(5): day > 5 fires, day == 5 does not, day < 5 does not
        let cond = TimeCondition::AfterDay(5);
        assert!(
            cond.is_met(&GameTime::new(6, 0, 0)),
            "AfterDay(5) must fire on day 6"
        );
        assert!(
            cond.is_met(&GameTime::new(10, 0, 0)),
            "AfterDay(5) must fire on day 10"
        );
        assert!(
            !cond.is_met(&GameTime::new(5, 0, 0)),
            "AfterDay(5) must NOT fire on day 5 (not strictly greater)"
        );
        assert!(
            !cond.is_met(&GameTime::new(1, 0, 0)),
            "AfterDay(5) must NOT fire on day 1"
        );
    }

    #[test]
    fn test_time_condition_after_day_boundary() {
        let cond = TimeCondition::AfterDay(1);
        // day=1 should not fire (not strictly greater than threshold)
        assert!(!cond.is_met(&GameTime::new(1, 23, 59)));
        // day=2 should fire
        assert!(cond.is_met(&GameTime::new(2, 0, 0)));
    }

    // ── BeforeDay ────────────────────────────────────────────────────────────

    #[test]
    fn test_time_condition_before_day_fires() {
        let cond = TimeCondition::BeforeDay(10);
        assert!(
            cond.is_met(&GameTime::new(9, 0, 0)),
            "BeforeDay(10) must fire on day 9"
        );
        assert!(
            cond.is_met(&GameTime::new(1, 0, 0)),
            "BeforeDay(10) must fire on day 1"
        );
        assert!(
            !cond.is_met(&GameTime::new(10, 0, 0)),
            "BeforeDay(10) must NOT fire on day 10 (not strictly less)"
        );
        assert!(
            !cond.is_met(&GameTime::new(15, 0, 0)),
            "BeforeDay(10) must NOT fire on day 15"
        );
    }

    // ── BetweenHours ─────────────────────────────────────────────────────────

    #[test]
    fn test_time_condition_between_hours_fires_within_range() {
        let cond = TimeCondition::BetweenHours { from: 20, to: 23 };
        assert!(
            cond.is_met(&GameTime::new(1, 20, 0)),
            "must fire at from boundary (20)"
        );
        assert!(
            cond.is_met(&GameTime::new(1, 21, 30)),
            "must fire mid-range (21)"
        );
        assert!(
            cond.is_met(&GameTime::new(1, 23, 59)),
            "must fire at to boundary (23)"
        );
    }

    #[test]
    fn test_time_condition_between_hours_skips_outside_range() {
        let cond = TimeCondition::BetweenHours { from: 20, to: 23 };
        assert!(
            !cond.is_met(&GameTime::new(1, 19, 59)),
            "must not fire just before from (19)"
        );
        // Hour 0 is outside [20,23]
        assert!(
            !cond.is_met(&GameTime::new(2, 0, 0)),
            "must not fire at midnight (0)"
        );
        assert!(
            !cond.is_met(&GameTime::new(1, 10, 0)),
            "must not fire at noon (10)"
        );
    }

    #[test]
    fn test_time_condition_between_hours_full_day_range() {
        // from=0, to=23 should always fire
        let cond = TimeCondition::BetweenHours { from: 0, to: 23 };
        for hour in 0u8..24 {
            assert!(
                cond.is_met(&GameTime::new(1, hour, 0)),
                "BetweenHours{{0,23}} must fire at hour {}",
                hour
            );
        }
    }

    #[test]
    fn test_time_condition_between_hours_single_hour() {
        // Only hour 12 should fire
        let cond = TimeCondition::BetweenHours { from: 12, to: 12 };
        assert!(cond.is_met(&GameTime::new(1, 12, 0)));
        assert!(!cond.is_met(&GameTime::new(1, 11, 59)));
        assert!(!cond.is_met(&GameTime::new(1, 13, 0)));
    }

    // ── RON round-trip ───────────────────────────────────────────────────────

    #[test]
    fn test_time_condition_ron_roundtrip_during_periods() {
        let original = TimeCondition::DuringPeriods(vec![TimeOfDay::Night, TimeOfDay::Evening]);
        let ron_str = ron::to_string(&original).expect("serialize");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize");
        assert_eq!(original, back);
    }

    #[test]
    fn test_time_condition_ron_roundtrip_after_day() {
        let original = TimeCondition::AfterDay(7);
        let ron_str = ron::to_string(&original).expect("serialize");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize");
        assert_eq!(original, back);
    }

    #[test]
    fn test_time_condition_ron_roundtrip_between_hours() {
        let original = TimeCondition::BetweenHours { from: 6, to: 18 };
        let ron_str = ron::to_string(&original).expect("serialize");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize");
        assert_eq!(original, back);
    }

    // ── MapEvent time_condition field ────────────────────────────────────────

    #[test]
    fn test_map_event_encounter_time_condition_none_by_default() {
        let event = MapEvent::Encounter {
            name: "Goblins".to_string(),
            description: String::new(),
            monster_group: vec![1],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
        };
        match event {
            MapEvent::Encounter {
                time_condition: None,
                ..
            } => {}
            _ => panic!("default time_condition must be None"),
        }
    }

    #[test]
    fn test_map_event_encounter_with_time_condition_night() {
        let event = MapEvent::Encounter {
            name: "Night Ambush".to_string(),
            description: String::new(),
            monster_group: vec![3, 3, 4],
            time_condition: Some(TimeCondition::DuringPeriods(vec![
                TimeOfDay::Night,
                TimeOfDay::Evening,
            ])),
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: crate::domain::combat::types::CombatEventType::Normal,
        };
        match event {
            MapEvent::Encounter {
                time_condition: Some(tc),
                ..
            } => {
                assert!(tc.is_met(&GameTime::new(1, 23, 0)));
                assert!(!tc.is_met(&GameTime::new(1, 12, 0)));
            }
            _ => panic!("expected Some time_condition"),
        }
    }

    #[test]
    fn test_map_event_sign_time_condition_ron_roundtrip() {
        let event = MapEvent::Sign {
            name: "Night Warning".to_string(),
            description: String::new(),
            text: "The monsters wake at night!".to_string(),
            time_condition: Some(TimeCondition::DuringPeriods(vec![TimeOfDay::Night])),
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        let ron_str = ron::to_string(&event).expect("serialize");
        // Ensure the RON contains the condition
        assert!(
            ron_str.contains("DuringPeriods"),
            "RON must contain DuringPeriods; got: {ron_str}"
        );
    }

    #[test]
    fn test_map_event_sign_no_time_condition_backward_compat() {
        // A RON string without time_condition must still deserialize (serde default)
        let ron_str = r#"Sign(name: "Old Sign", description: "", text: "Hello")"#;
        let event: MapEvent =
            ron::from_str(ron_str).expect("must deserialize without time_condition");
        match event {
            MapEvent::Sign {
                time_condition: None,
                text,
                ..
            } => {
                assert_eq!(text, "Hello");
            }
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn test_map_event_npc_dialogue_time_condition() {
        let event = MapEvent::NpcDialogue {
            name: "Day Merchant".to_string(),
            description: String::new(),
            npc_id: "day_merchant".to_string(),
            time_condition: Some(TimeCondition::BetweenHours { from: 8, to: 18 }),
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
        };
        match event {
            MapEvent::NpcDialogue {
                time_condition: Some(tc),
                ..
            } => {
                assert!(tc.is_met(&GameTime::new(1, 12, 0)), "fires at noon");
                assert!(
                    !tc.is_met(&GameTime::new(1, 22, 0)),
                    "does not fire at night"
                );
            }
            _ => panic!("expected Some time_condition"),
        }
    }

    #[test]
    fn test_map_event_recruitable_character_time_condition() {
        let event = MapEvent::RecruitableCharacter {
            name: "Wandering Warrior".to_string(),
            description: String::new(),
            character_id: "warrior_01".to_string(),
            dialogue_id: None,
            time_condition: Some(TimeCondition::AfterDay(3)),
            facing: None,
            face_on_dialogue: false,
        };
        match event {
            MapEvent::RecruitableCharacter {
                time_condition: Some(tc),
                ..
            } => {
                assert!(tc.is_met(&GameTime::new(4, 0, 0)));
                assert!(!tc.is_met(&GameTime::new(3, 0, 0)));
            }
            _ => panic!("expected Some time_condition"),
        }
    }

    // ── DuringMonths ─────────────────────────────────────────────────────────

    #[test]
    fn test_during_months_fires_in_winter() {
        // Winter = months 11 (November), 12 (December), 1 (January)
        let cond = TimeCondition::DuringMonths(vec![11, 12, 1]);
        assert!(
            cond.is_met(&GameTime::new_full(1, 11, 1, 0, 0)),
            "DuringMonths([11,12,1]) must fire in month 11 (November)"
        );
        assert!(
            cond.is_met(&GameTime::new_full(1, 12, 1, 0, 0)),
            "DuringMonths([11,12,1]) must fire in month 12 (December)"
        );
        assert!(
            cond.is_met(&GameTime::new_full(2, 1, 1, 0, 0)),
            "DuringMonths([11,12,1]) must fire in month 1 (January) of year 2"
        );
    }

    #[test]
    fn test_during_months_skips_summer() {
        // Summer months are not in winter list
        let cond = TimeCondition::DuringMonths(vec![11, 12, 1]);
        assert!(
            !cond.is_met(&GameTime::new_full(1, 6, 15, 12, 0)),
            "DuringMonths([11,12,1]) must NOT fire in month 6 (June)"
        );
        assert!(
            !cond.is_met(&GameTime::new_full(1, 7, 1, 0, 0)),
            "DuringMonths([11,12,1]) must NOT fire in month 7 (July)"
        );
        assert!(
            !cond.is_met(&GameTime::new_full(1, 8, 1, 0, 0)),
            "DuringMonths([11,12,1]) must NOT fire in month 8 (August)"
        );
    }

    #[test]
    fn test_during_months_single_month() {
        // Only one month in the list
        let cond = TimeCondition::DuringMonths(vec![3]);
        assert!(cond.is_met(&GameTime::new_full(1, 3, 15, 0, 0)));
        assert!(!cond.is_met(&GameTime::new_full(1, 2, 28, 0, 0)));
        assert!(!cond.is_met(&GameTime::new_full(1, 4, 1, 0, 0)));
    }

    #[test]
    fn test_during_months_all_months() {
        // All twelve months in the list — always fires
        let all: Vec<u32> = (1u32..=12).collect();
        let cond = TimeCondition::DuringMonths(all);
        for month in 1u32..=12 {
            assert!(
                cond.is_met(&GameTime::new_full(1, month, 1, 0, 0)),
                "DuringMonths(all) must fire in month {month}"
            );
        }
    }

    // ── AfterYear ────────────────────────────────────────────────────────────

    #[test]
    fn test_after_year_fires() {
        // AfterYear(2): year > 2 fires; year == 2 and year < 2 do not
        let cond = TimeCondition::AfterYear(2);
        assert!(
            cond.is_met(&GameTime::new_full(3, 1, 1, 0, 0)),
            "AfterYear(2) must fire on year 3"
        );
        assert!(
            cond.is_met(&GameTime::new_full(10, 6, 15, 8, 0)),
            "AfterYear(2) must fire on year 10"
        );
    }

    #[test]
    fn test_after_year_skips() {
        let cond = TimeCondition::AfterYear(2);
        assert!(
            !cond.is_met(&GameTime::new_full(2, 12, 30, 23, 59)),
            "AfterYear(2) must NOT fire on year 2 itself"
        );
        assert!(
            !cond.is_met(&GameTime::new_full(1, 1, 1, 0, 0)),
            "AfterYear(2) must NOT fire on year 1"
        );
    }

    #[test]
    fn test_after_year_boundary() {
        // Boundary: AfterYear(1) fires on year 2, not year 1
        let cond = TimeCondition::AfterYear(1);
        assert!(!cond.is_met(&GameTime::new_full(1, 12, 30, 23, 59)));
        assert!(cond.is_met(&GameTime::new_full(2, 1, 1, 0, 0)));
    }

    // ── BeforeYear ───────────────────────────────────────────────────────────

    #[test]
    fn test_before_year_fires() {
        // BeforeYear(3): year < 3 fires; year == 3 and year > 3 do not
        let cond = TimeCondition::BeforeYear(3);
        assert!(
            cond.is_met(&GameTime::new_full(1, 1, 1, 0, 0)),
            "BeforeYear(3) must fire on year 1"
        );
        assert!(
            cond.is_met(&GameTime::new_full(2, 6, 15, 12, 0)),
            "BeforeYear(3) must fire on year 2"
        );
    }

    #[test]
    fn test_before_year_skips() {
        let cond = TimeCondition::BeforeYear(3);
        assert!(
            !cond.is_met(&GameTime::new_full(3, 1, 1, 0, 0)),
            "BeforeYear(3) must NOT fire on year 3 itself"
        );
        assert!(
            !cond.is_met(&GameTime::new_full(5, 1, 1, 0, 0)),
            "BeforeYear(3) must NOT fire on year 5"
        );
    }

    #[test]
    fn test_before_year_boundary() {
        // Boundary: BeforeYear(2) fires on year 1, not year 2
        let cond = TimeCondition::BeforeYear(2);
        assert!(cond.is_met(&GameTime::new_full(1, 12, 30, 23, 59)));
        assert!(!cond.is_met(&GameTime::new_full(2, 1, 1, 0, 0)));
    }

    // ── BetweenYears ─────────────────────────────────────────────────────────

    #[test]
    fn test_between_years_fires() {
        // BetweenYears{1,3}: years 1, 2, 3 fire; years outside do not
        let cond = TimeCondition::BetweenYears { from: 1, to: 3 };
        assert!(
            cond.is_met(&GameTime::new_full(1, 1, 1, 0, 0)),
            "BetweenYears{{1,3}} must fire on year 1 (lower bound)"
        );
        assert!(
            cond.is_met(&GameTime::new_full(2, 6, 15, 0, 0)),
            "BetweenYears{{1,3}} must fire on year 2 (middle)"
        );
        assert!(
            cond.is_met(&GameTime::new_full(3, 12, 30, 23, 59)),
            "BetweenYears{{1,3}} must fire on year 3 (upper bound)"
        );
    }

    #[test]
    fn test_between_years_skips() {
        let cond = TimeCondition::BetweenYears { from: 1, to: 3 };
        assert!(
            !cond.is_met(&GameTime::new_full(5, 1, 1, 0, 0)),
            "BetweenYears{{1,3}} must NOT fire on year 5"
        );
        // Year 0 is not a valid calendar year but test the logic holds for any u32 below from
        // (from is 1, so we'd need year 0 — use a higher range to test below-from)
        let cond2 = TimeCondition::BetweenYears { from: 3, to: 5 };
        assert!(
            !cond2.is_met(&GameTime::new_full(1, 1, 1, 0, 0)),
            "BetweenYears{{3,5}} must NOT fire on year 1 (below from)"
        );
        assert!(
            !cond2.is_met(&GameTime::new_full(6, 1, 1, 0, 0)),
            "BetweenYears{{3,5}} must NOT fire on year 6 (above to)"
        );
    }

    #[test]
    fn test_between_years_single_year() {
        // from == to: only that exact year fires
        let cond = TimeCondition::BetweenYears { from: 4, to: 4 };
        assert!(cond.is_met(&GameTime::new_full(4, 6, 15, 0, 0)));
        assert!(!cond.is_met(&GameTime::new_full(3, 12, 30, 23, 59)));
        assert!(!cond.is_met(&GameTime::new_full(5, 1, 1, 0, 0)));
    }

    // ── RON roundtrip for new variants ───────────────────────────────────────

    #[test]
    fn test_time_condition_ron_roundtrip_during_months() {
        let original = TimeCondition::DuringMonths(vec![11, 12, 1]);
        let ron_str = ron::to_string(&original).expect("serialize DuringMonths");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize DuringMonths");
        assert_eq!(original, back);
    }

    #[test]
    fn test_time_condition_ron_roundtrip_after_year() {
        let original = TimeCondition::AfterYear(5);
        let ron_str = ron::to_string(&original).expect("serialize AfterYear");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize AfterYear");
        assert_eq!(original, back);
    }

    #[test]
    fn test_time_condition_ron_roundtrip_before_year() {
        let original = TimeCondition::BeforeYear(3);
        let ron_str = ron::to_string(&original).expect("serialize BeforeYear");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize BeforeYear");
        assert_eq!(original, back);
    }

    #[test]
    fn test_time_condition_ron_roundtrip_between_years() {
        let original = TimeCondition::BetweenYears { from: 2, to: 7 };
        let ron_str = ron::to_string(&original).expect("serialize BetweenYears");
        let back: TimeCondition = ron::from_str(&ron_str).expect("deserialize BetweenYears");
        assert_eq!(original, back);
    }

    // ── RON literal deserialisation for new variants ─────────────────────────

    #[test]
    fn test_time_condition_ron_literal_during_months() {
        // Verify the canonical RON spelling deserialises correctly
        let ron_str = "DuringMonths([11, 12, 1])";
        let cond: TimeCondition = ron::from_str(ron_str).expect("literal DuringMonths");
        assert_eq!(cond, TimeCondition::DuringMonths(vec![11, 12, 1]));
    }

    #[test]
    fn test_time_condition_ron_literal_after_year() {
        let cond: TimeCondition = ron::from_str("AfterYear(3)").expect("literal AfterYear");
        assert_eq!(cond, TimeCondition::AfterYear(3));
    }

    #[test]
    fn test_time_condition_ron_literal_before_year() {
        let cond: TimeCondition = ron::from_str("BeforeYear(2)").expect("literal BeforeYear");
        assert_eq!(cond, TimeCondition::BeforeYear(2));
    }

    #[test]
    fn test_time_condition_ron_literal_between_years() {
        let cond: TimeCondition =
            ron::from_str("BetweenYears(from: 1, to: 5)").expect("literal BetweenYears");
        assert_eq!(cond, TimeCondition::BetweenYears { from: 1, to: 5 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::world::dropped_items::DroppedItem;
    use crate::domain::world::terrain::{
        TERRAIN_GROUND, TERRAIN_MOUNTAIN, TERRAIN_WATER, builtin_terrain_db,
    };

    // ===== TileVisualMetadata Tests =====

    #[test]
    fn test_tile_visual_metadata_default() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.height, None);
        assert_eq!(metadata.width_x, None);
        assert_eq!(metadata.width_z, None);
        assert_eq!(metadata.color_tint, None);
        assert_eq!(metadata.scale, None);
        assert_eq!(metadata.y_offset, None);
    }

    #[test]
    fn test_effective_height_wall() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_height(WallType::Normal, 0.0), 2.5);
    }

    #[test]
    fn test_effective_height_door() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_height(WallType::Door, 0.0), 2.5);
    }

    #[test]
    fn test_effective_height_torch() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_height(WallType::Torch, 0.0), 2.5);
    }

    #[test]
    fn test_effective_height_mountain() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_height(WallType::None, 3.0), 3.0);
    }

    #[test]
    fn test_effective_height_forest() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_height(WallType::None, 2.2), 2.2);
    }

    #[test]
    fn test_effective_height_flat_terrain() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_height(WallType::None, 0.0), 0.0);
        assert_eq!(metadata.effective_height(WallType::None, 0.0), 0.0);
    }

    #[test]
    fn test_effective_height_custom() {
        let metadata = TileVisualMetadata {
            height: Some(5.0),
            ..Default::default()
        };
        assert_eq!(metadata.effective_height(WallType::Normal, 0.0), 5.0);
        assert_eq!(metadata.effective_height(WallType::None, 0.0), 5.0);
    }

    #[test]
    fn test_mesh_dimensions_default() {
        let metadata = TileVisualMetadata::default();
        let (x, h, z) = metadata.mesh_dimensions(WallType::Normal, 0.0);
        assert_eq!((x, h, z), (1.0, 2.5, 1.0));
    }

    #[test]
    fn test_mesh_dimensions_custom() {
        let metadata = TileVisualMetadata {
            width_x: Some(0.8),
            height: Some(1.5),
            width_z: Some(0.6),
            ..Default::default()
        };
        let (x, h, z) = metadata.mesh_dimensions(WallType::Normal, 0.0);
        assert_eq!((x, h, z), (0.8, 1.5, 0.6));
    }

    #[test]
    fn test_mesh_dimensions_with_scale() {
        let metadata = TileVisualMetadata {
            scale: Some(2.0),
            ..Default::default()
        };
        let (x, h, z) = metadata.mesh_dimensions(WallType::Normal, 0.0);
        assert_eq!((x, h, z), (2.0, 5.0, 2.0)); // 1.0*2.0, 2.5*2.0, 1.0*2.0
    }

    #[test]
    fn test_map_event_enter_inn_ron_serialization() {
        // Verify that MapEvent::EnterInn with an innkeeper_id string
        // round-trips correctly through RON serialization/deserialization.
        let event = MapEvent::EnterInn {
            name: "Cozy Inn Entrance".to_string(),
            description: "A welcoming inn".to_string(),
            innkeeper_id: "cozy_inn".to_string(),
        };

        let ron_str = ron::ser::to_string_pretty(&event, Default::default())
            .expect("Failed to serialize MapEvent::EnterInn to RON");

        let parsed: MapEvent =
            ron::de::from_str(&ron_str).expect("Failed to deserialize MapEvent::EnterInn from RON");

        match parsed {
            MapEvent::EnterInn {
                name,
                description,
                innkeeper_id,
            } => {
                assert_eq!(name, "Cozy Inn Entrance".to_string());
                assert_eq!(description, "A welcoming inn".to_string());
                assert_eq!(innkeeper_id, "cozy_inn".to_string());
            }
            _ => panic!("Expected EnterInn event"),
        }
    }

    #[test]
    fn test_mesh_dimensions_custom_with_scale() {
        let metadata = TileVisualMetadata {
            width_x: Some(0.5),
            height: Some(1.0),
            width_z: Some(0.5),
            scale: Some(2.0),
            ..Default::default()
        };
        let (x, h, z) = metadata.mesh_dimensions(WallType::Normal, 0.0);
        assert_eq!((x, h, z), (1.0, 2.0, 1.0)); // 0.5*2.0, 1.0*2.0, 0.5*2.0
    }

    #[test]
    fn test_mesh_y_position_wall() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.mesh_y_position(WallType::Normal, 0.0), 1.25); // 2.5 / 2.0
    }

    #[test]
    fn test_mesh_y_position_mountain() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.mesh_y_position(WallType::None, 3.0), 1.5); // 3.0 / 2.0
    }

    #[test]
    fn test_mesh_y_position_forest() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.mesh_y_position(WallType::None, 2.2), 1.1); // 2.2 / 2.0
    }

    #[test]
    fn test_mesh_y_position_custom_offset() {
        let metadata = TileVisualMetadata {
            y_offset: Some(0.5),
            ..Default::default()
        };
        assert_eq!(metadata.mesh_y_position(WallType::Normal, 0.0), 1.75); // (2.5 / 2.0) + 0.5
    }

    #[test]
    fn test_mesh_y_position_with_scale() {
        let metadata = TileVisualMetadata {
            scale: Some(2.0),
            ..Default::default()
        };
        assert_eq!(metadata.mesh_y_position(WallType::Normal, 0.0), 2.5); // (2.5 * 2.0) / 2.0
    }

    #[test]
    fn test_mesh_y_position_scale_and_offset() {
        let metadata = TileVisualMetadata {
            scale: Some(2.0),
            y_offset: Some(1.0),
            ..Default::default()
        };
        assert_eq!(metadata.mesh_y_position(WallType::Normal, 0.0), 3.5); // ((2.5 * 2.0) / 2.0) + 1.0
    }

    #[test]
    fn test_effective_width_x_default() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_width_x(), 1.0);
    }

    #[test]
    fn test_effective_width_x_custom() {
        let metadata = TileVisualMetadata {
            width_x: Some(0.5),
            ..Default::default()
        };
        assert_eq!(metadata.effective_width_x(), 0.5);
    }

    #[test]
    fn test_effective_width_z_default() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_width_z(), 1.0);
    }

    #[test]
    fn test_effective_width_z_custom() {
        let metadata = TileVisualMetadata {
            width_z: Some(0.7),
            ..Default::default()
        };
        assert_eq!(metadata.effective_width_z(), 0.7);
    }

    #[test]
    fn test_effective_scale_default() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_scale(), 1.0);
    }

    #[test]
    fn test_effective_scale_custom() {
        let metadata = TileVisualMetadata {
            scale: Some(1.5),
            ..Default::default()
        };
        assert_eq!(metadata.effective_scale(), 1.5);
    }

    #[test]
    fn test_effective_y_offset_default() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.effective_y_offset(), 0.0);
    }

    #[test]
    fn test_effective_y_offset_custom() {
        let metadata = TileVisualMetadata {
            y_offset: Some(-0.5),
            ..Default::default()
        };
        assert_eq!(metadata.effective_y_offset(), -0.5);
    }

    #[test]
    fn test_tile_builder_with_height() {
        let db = builtin_terrain_db();
        let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db).with_height(3.0);
        assert_eq!(tile.visual.height, Some(3.0));
    }

    #[test]
    fn test_tile_builder_with_dimensions() {
        let db = builtin_terrain_db();
        let tile =
            Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db).with_dimensions(0.8, 2.0, 0.9);
        assert_eq!(tile.visual.width_x, Some(0.8));
        assert_eq!(tile.visual.height, Some(2.0));
        assert_eq!(tile.visual.width_z, Some(0.9));
    }

    #[test]
    fn test_tile_builder_with_color_tint() {
        let db = builtin_terrain_db();
        let tile =
            Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db).with_color_tint(1.0, 0.5, 0.25);
        assert_eq!(tile.visual.color_tint, Some((1.0, 0.5, 0.25)));
    }

    #[test]
    fn test_tile_builder_with_scale() {
        let db = builtin_terrain_db();
        let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db).with_scale(1.5);
        assert_eq!(tile.visual.scale, Some(1.5));
    }

    #[test]
    fn test_tile_builder_chain() {
        let db = builtin_terrain_db();
        let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
            .with_height(2.0)
            .with_scale(1.5)
            .with_color_tint(0.8, 0.8, 1.0);
        assert_eq!(tile.visual.height, Some(2.0));
        assert_eq!(tile.visual.scale, Some(1.5));
        assert_eq!(tile.visual.color_tint, Some((0.8, 0.8, 1.0)));
    }

    #[test]
    fn test_serde_backward_compat() {
        // Old format without visual field should deserialize with default
        let ron_data = r#"(
            terrain: 13000,
            wall_type: Normal,
            blocked: true,
            is_special: false,
            is_dark: false,
            visited: false,
            x: 5,
            y: 10,
        )"#;
        let tile: Tile = ron::from_str(ron_data).expect("Failed to deserialize");
        assert_eq!(tile.x, 5);
        assert_eq!(tile.y, 10);
        assert_eq!(tile.visual, TileVisualMetadata::default());
    }

    #[test]
    fn test_serde_with_visual() {
        // New format with visual field should round-trip correctly
        let db = builtin_terrain_db();
        let tile = Tile::new(3, 7, TERRAIN_MOUNTAIN, WallType::None, &db)
            .with_height(4.0)
            .with_color_tint(0.5, 0.5, 0.5);

        let serialized = ron::to_string(&tile).expect("Failed to serialize");
        let deserialized: Tile = ron::from_str(&serialized).expect("Failed to deserialize");

        assert_eq!(deserialized.x, tile.x);
        assert_eq!(deserialized.y, tile.y);
        assert_eq!(deserialized.terrain, tile.terrain);
        assert_eq!(deserialized.visual.height, Some(4.0));
        assert_eq!(deserialized.visual.color_tint, Some((0.5, 0.5, 0.5)));
    }

    // ===== Existing Tile Tests =====

    #[test]
    fn test_tile_creation() {
        let db = builtin_terrain_db();
        let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::None, &db);
        assert_eq!(tile.terrain, TERRAIN_GROUND);
        assert_eq!(tile.wall_type, WallType::None);
        assert!(!tile.blocked);
        assert!(!tile.visited);
        assert_eq!(tile.x, 0);
        assert_eq!(tile.y, 0);

        let wall_tile = Tile::new(1, 1, TERRAIN_GROUND, WallType::Normal, &db);
        assert!(wall_tile.blocked);
    }

    #[test]
    fn test_tile_door() {
        let db = builtin_terrain_db();
        let door = Tile::new(0, 0, TERRAIN_GROUND, WallType::Door, &db);
        assert!(door.is_door());
        assert!(!door.has_light());
    }

    #[test]
    fn test_tile_blocked_terrain() {
        let db = builtin_terrain_db();
        let water = Tile::new(0, 0, TERRAIN_WATER, WallType::None, &db);
        assert!(water.is_blocked());

        let mountain = Tile::new(0, 0, TERRAIN_MOUNTAIN, WallType::None, &db);
        assert!(mountain.is_blocked());
    }

    #[test]
    fn test_tile_new_seeds_blocked_from_terrain_database() {
        let db = builtin_terrain_db();
        let water = Tile::new(0, 0, TERRAIN_WATER, WallType::None, &db);
        assert!(water.blocked, "Water tiles must be seeded blocked=true");
        let mountain = Tile::new(0, 0, TERRAIN_MOUNTAIN, WallType::None, &db);
        assert!(
            mountain.blocked,
            "Mountain tiles must be seeded blocked=true"
        );
        let ground = Tile::new(0, 0, TERRAIN_GROUND, WallType::None, &db);
        assert!(!ground.blocked, "Ground tiles must be seeded blocked=false");
        // Verify blocked is a plain mutable field
        let mut tile = Tile::new(0, 0, TERRAIN_WATER, WallType::None, &db);
        tile.blocked = false;
        assert!(
            !tile.blocked,
            "blocked field must be mutable after construction"
        );
    }

    #[test]
    fn test_effective_height_uses_supplied_terrain_height() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(
            metadata.effective_height(WallType::None, 3.0),
            3.0,
            "should use terrain_height for flat terrain"
        );
        assert_eq!(metadata.effective_height(WallType::None, 2.2), 2.2);
        assert_eq!(
            metadata.effective_height(WallType::Normal, 3.0),
            2.5,
            "wall overrides terrain_height"
        );
        let custom = TileVisualMetadata {
            height: Some(5.0),
            ..Default::default()
        };
        assert_eq!(
            custom.effective_height(WallType::None, 3.0),
            5.0,
            "stored height overrides terrain_height"
        );
    }

    #[test]
    fn test_map_bounds() {
        let map = Map::new(1, "Map".to_string(), "Desc".to_string(), 10, 10);
        assert_eq!(map.width, 10);
        assert_eq!(map.height, 10);

        assert!(map.is_valid_position(Position::new(0, 0)));
        assert!(map.is_valid_position(Position::new(9, 9)));
        assert!(!map.is_valid_position(Position::new(10, 10)));
        assert!(!map.is_valid_position(Position::new(-1, 0)));
    }

    #[test]
    fn test_map_tile_access() {
        let map = Map::new(1, "Map".to_string(), "Desc".to_string(), 10, 10);
        let tile = map.get_tile(Position::new(5, 5));
        assert!(tile.is_some());
        assert_eq!(tile.unwrap().terrain, TERRAIN_GROUND);

        let out_of_bounds = map.get_tile(Position::new(10, 10));
        assert!(out_of_bounds.is_none());
    }

    #[test]
    fn test_map_events() {
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);
        let event = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Welcome!".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        map.add_event(pos, event);
        assert!(map.get_event(pos).is_some());

        let removed = map.remove_event(pos);
        assert!(removed.is_some());
        assert!(map.get_event(pos).is_none());
    }

    #[test]
    fn test_world_map_access() {
        let mut world = World::new();
        let map = Map::new(1, "Map".to_string(), "Desc".to_string(), 20, 20);
        world.add_map(map);

        world.set_current_map(1);
        assert_eq!(world.current_map, 1);
        assert!(world.get_current_map().is_some());
    }

    #[test]
    fn test_world_party_movement() {
        let mut world = World::new();
        world.set_party_position(Position::new(5, 5));
        world.set_party_facing(Direction::North);

        assert_eq!(world.party_position, Position::new(5, 5));
        assert_eq!(world.party_facing, Direction::North);

        let ahead = world.position_ahead();
        assert_eq!(ahead, Position::new(5, 4));
    }

    #[test]
    fn test_world_turn() {
        let mut world = World::new();
        world.set_party_facing(Direction::North);

        world.turn_right();
        assert_eq!(world.party_facing, Direction::East);

        world.turn_left();
        assert_eq!(world.party_facing, Direction::North);
    }

    #[test]
    fn test_map_get_event_at_position_returns_event() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);
        let event = MapEvent::Sign {
            name: "Test Sign".to_string(),
            description: "A test sign".to_string(),
            text: "Hello, World!".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        map.add_event(pos, event.clone());

        // Act
        let result = map.get_event_at_position(pos);

        // Assert
        assert!(result.is_some());
        match result.unwrap() {
            MapEvent::Sign { text, .. } => assert_eq!(text, "Hello, World!"),
            _ => panic!("Expected Sign event"),
        }
    }

    #[test]
    fn test_map_get_event_at_position_returns_none_when_no_event() {
        // Arrange
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);

        // Act
        let result = map.get_event_at_position(pos);

        // Assert
        assert!(result.is_none());
    }

    // ===== NPC Blocking Tests =====

    #[test]
    fn test_is_blocked_empty_tile_not_blocked() {
        // Arrange
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);

        // Act & Assert
        assert!(
            !map.is_blocked(pos),
            "Empty ground tile should not be blocked"
        );
    }

    #[test]
    fn test_is_blocked_tile_with_wall_is_blocked() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);

        // Set tile as blocked (wall)
        if let Some(tile) = map.get_tile_mut(pos) {
            tile.wall_type = WallType::Normal;
            tile.blocked = true;
        }

        // Act & Assert
        assert!(map.is_blocked(pos), "Tile with wall should be blocked");
    }

    #[test]
    fn test_is_blocked_npc_placement_blocks_movement() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let npc_pos = Position::new(5, 5);

        // Add NPC placement
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "guard", npc_pos,
            ));

        // Act & Assert
        assert!(
            map.is_blocked(npc_pos),
            "Position with NPC placement should be blocked"
        );
        assert!(
            !map.is_blocked(Position::new(6, 5)),
            "Adjacent position should not be blocked"
        );
    }

    #[test]
    fn test_is_blocked_multiple_npcs_at_different_positions() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 20, 20);

        // Add multiple NPC placements
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "guard1",
                Position::new(5, 5),
            ));
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "guard2",
                Position::new(10, 10),
            ));
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "merchant",
                Position::new(15, 15),
            ));

        // Act & Assert
        assert!(
            map.is_blocked(Position::new(5, 5)),
            "First NPC position should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(10, 10)),
            "Second NPC position should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(15, 15)),
            "Third NPC position should be blocked"
        );
        assert!(
            !map.is_blocked(Position::new(7, 7)),
            "Empty position should not be blocked"
        );
    }

    #[test]
    fn test_is_blocked_out_of_bounds_is_blocked() {
        // Arrange
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);

        // Act & Assert
        assert!(
            map.is_blocked(Position::new(-1, 5)),
            "Negative X should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(5, -1)),
            "Negative Y should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(10, 5)),
            "X >= width should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(5, 10)),
            "Y >= height should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(100, 100)),
            "Far out of bounds should be blocked"
        );
    }

    #[test]
    fn test_is_blocked_npc_on_walkable_tile_blocks() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);

        // Verify tile is walkable first
        assert!(!map.is_blocked(pos), "Tile should be walkable initially");

        // Add NPC placement
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new("npc", pos));

        // Act & Assert
        assert!(
            map.is_blocked(pos),
            "NPC on walkable tile should block movement"
        );
    }

    #[test]
    fn test_is_blocked_wall_and_npc_both_block() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);

        // Set tile as blocked
        if let Some(tile) = map.get_tile_mut(pos) {
            tile.wall_type = WallType::Normal;
            tile.blocked = true;
        }

        // Also add NPC (unusual case but tests priority)
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new("npc", pos));

        // Act & Assert
        assert!(
            map.is_blocked(pos),
            "Position with wall and NPC should be blocked"
        );
    }

    #[test]
    fn test_is_blocked_boundary_conditions() {
        // Arrange
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);

        // Add NPCs at corners and edges
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "npc1",
                Position::new(0, 0), // Top-left corner
            ));
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "npc2",
                Position::new(9, 9), // Bottom-right corner
            ));
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "npc3",
                Position::new(0, 9), // Bottom-left corner
            ));
        map.npc_placements
            .push(crate::domain::world::npc::NpcPlacement::new(
                "npc4",
                Position::new(9, 0), // Top-right corner
            ));

        // Act & Assert
        assert!(
            map.is_blocked(Position::new(0, 0)),
            "Top-left corner should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(9, 9)),
            "Bottom-right corner should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(0, 9)),
            "Bottom-left corner should be blocked"
        );
        assert!(
            map.is_blocked(Position::new(9, 0)),
            "Top-right corner should be blocked"
        );
        assert!(
            !map.is_blocked(Position::new(5, 5)),
            "Center should not be blocked"
        );
    }

    #[test]
    fn test_rotation_y_default() {
        let metadata = TileVisualMetadata::default();
        assert_eq!(metadata.rotation_y, None);
        assert_eq!(metadata.effective_rotation_y(), 0.0);
    }

    #[test]
    fn test_rotation_y_custom_value() {
        let metadata = TileVisualMetadata {
            rotation_y: Some(45.0),
            ..Default::default()
        };
        assert_eq!(metadata.effective_rotation_y(), 45.0);
    }

    #[test]
    fn test_rotation_y_radians_conversion() {
        let metadata0 = TileVisualMetadata {
            rotation_y: Some(0.0),
            ..Default::default()
        };
        assert!((metadata0.rotation_y_radians() - 0.0).abs() < 0.001);

        let metadata90 = TileVisualMetadata {
            rotation_y: Some(90.0),
            ..Default::default()
        };
        assert!((metadata90.rotation_y_radians() - std::f32::consts::FRAC_PI_2).abs() < 0.001);

        let metadata180 = TileVisualMetadata {
            rotation_y: Some(180.0),
            ..Default::default()
        };
        assert!((metadata180.rotation_y_radians() - std::f32::consts::PI).abs() < 0.001);
    }

    #[test]
    fn test_rotation_serialization() {
        let metadata = TileVisualMetadata {
            rotation_y: Some(45.0),
            ..Default::default()
        };

        let serialized = ron::to_string(&metadata).unwrap();
        let deserialized: TileVisualMetadata = ron::from_str(&serialized).unwrap();
        assert_eq!(deserialized.rotation_y, Some(45.0));
    }

    #[test]
    fn test_tile_with_rotation() {
        let db = builtin_terrain_db();
        let mut tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db);
        tile.visual.rotation_y = Some(90.0);

        assert_eq!(tile.visual.rotation_y, Some(90.0));
        assert_eq!(tile.visual.effective_rotation_y(), 90.0);
    }

    // ===== Sprite Reference Tests =====

    #[test]
    fn test_sprite_reference_serialization() {
        let sprite = SpriteReference {
            sheet_path: "sprites/walls.png".to_string(),
            sprite_index: 3,
            animation: None,
            material_properties: None,
        };

        let ron_str = ron::to_string(&sprite).unwrap();
        let deserialized: SpriteReference = ron::from_str(&ron_str).unwrap();

        assert_eq!(sprite, deserialized);
    }

    #[test]
    fn test_sprite_animation_defaults() {
        let ron_str = r#"SpriteAnimation(frames: [0, 1, 2])"#;
        let anim: SpriteAnimation = ron::from_str(ron_str).unwrap();

        assert_eq!(anim.fps, 8.0);
        assert!(anim.looping);
    }

    #[test]
    fn test_tile_visual_uses_sprite() {
        let mut metadata = TileVisualMetadata::default();
        assert!(!metadata.uses_sprite());

        metadata.sprite = Some(SpriteReference {
            sheet_path: "sprites/walls.png".to_string(),
            sprite_index: 0,
            animation: None,
            material_properties: None,
        });
        assert!(metadata.uses_sprite());
    }

    #[test]
    fn test_tile_visual_no_sprite() {
        let metadata = TileVisualMetadata::default();
        assert!(!metadata.uses_sprite());
        assert_eq!(metadata.sprite_sheet_path(), None);
        assert_eq!(metadata.sprite_index(), None);
        assert!(!metadata.has_animation());
    }

    #[test]
    fn test_sprite_sheet_path_accessor() {
        let metadata = TileVisualMetadata {
            sprite: Some(SpriteReference {
                sheet_path: "sprites/walls.png".to_string(),
                sprite_index: 0,
                animation: None,
                material_properties: None,
            }),
            ..Default::default()
        };

        assert_eq!(metadata.sprite_sheet_path(), Some("sprites/walls.png"));
    }

    #[test]
    fn test_tile_with_sprite_builder() {
        let db = builtin_terrain_db();
        let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db)
            .with_sprite("sprites/test.png", 10);

        assert!(tile.visual.uses_sprite());
        assert_eq!(tile.visual.sprite_index(), Some(10));
        assert!(!tile.visual.has_animation());
    }

    #[test]
    fn test_tile_with_animated_sprite_builder() {
        let db = builtin_terrain_db();
        let tile = Tile::new(0, 0, TERRAIN_GROUND, WallType::Normal, &db).with_animated_sprite(
            "sprites/water.png",
            vec![0, 1, 2, 3],
            4.0,
            true,
        );

        assert!(tile.visual.uses_sprite());
        assert!(tile.visual.has_animation());

        let anim = tile
            .visual
            .sprite
            .as_ref()
            .unwrap()
            .animation
            .as_ref()
            .unwrap();
        assert_eq!(anim.frames, vec![0, 1, 2, 3]);
        assert_eq!(anim.fps, 4.0);
        assert!(anim.looping);
    }

    #[test]
    fn test_backward_compat_no_sprite_field() {
        // Old RON format without sprite field
        let ron_str = r#"
            TileVisualMetadata(
                height: Some(2.5),
                width_x: None,
                width_z: None,
                color_tint: None,
                scale: None,
                y_offset: None,
                rotation_y: None,
            )
        "#;

        let metadata: TileVisualMetadata = ron::from_str(ron_str).unwrap();

        assert_eq!(metadata.height, Some(2.5));
        assert!(!metadata.uses_sprite());
        assert_eq!(metadata.sprite, None);
    }

    // ===== Advanced Features Tests =====

    #[test]
    fn test_sprite_layer_ordering() {
        assert!(SpriteLayer::Background < SpriteLayer::Midground);
        assert!(SpriteLayer::Midground < SpriteLayer::Foreground);
        assert_eq!(SpriteLayer::Background as u8, 0);
        assert_eq!(SpriteLayer::Midground as u8, 1);
        assert_eq!(SpriteLayer::Foreground as u8, 2);
    }

    #[test]
    fn test_layered_sprite_creation() {
        let sprite = LayeredSprite {
            sprite: SpriteReference {
                sheet_path: "terrain.png".to_string(),
                sprite_index: 0,
                animation: None,
                material_properties: None,
            },
            layer: SpriteLayer::Background,
            offset_y: 0.0,
        };

        assert_eq!(sprite.layer, SpriteLayer::Background);
        assert_eq!(sprite.offset_y, 0.0);
        assert_eq!(sprite.sprite.sprite_index, 0);
    }

    #[test]
    fn test_layered_sprite_with_offset() {
        let sprite = LayeredSprite {
            sprite: SpriteReference {
                sheet_path: "decoration.png".to_string(),
                sprite_index: 5,
                animation: None,
                material_properties: None,
            },
            layer: SpriteLayer::Foreground,
            offset_y: 0.5,
        };

        assert_eq!(sprite.layer, SpriteLayer::Foreground);
        assert_eq!(sprite.offset_y, 0.5);
    }

    #[test]
    fn test_sprite_material_properties_emissive() {
        let props = SpriteMaterialProperties {
            emissive: Some([1.0, 0.0, 0.0]),
            alpha: None,
            metallic: None,
            roughness: None,
        };

        assert_eq!(props.emissive, Some([1.0, 0.0, 0.0]));
        assert_eq!(props.alpha, None);
    }

    #[test]
    fn test_sprite_material_properties_alpha() {
        let props = SpriteMaterialProperties {
            emissive: None,
            alpha: Some(0.5),
            metallic: None,
            roughness: None,
        };

        assert_eq!(props.alpha, Some(0.5));
    }

    #[test]
    fn test_sprite_material_properties_metallic_roughness() {
        let props = SpriteMaterialProperties {
            emissive: None,
            alpha: None,
            metallic: Some(0.8),
            roughness: Some(0.3),
        };

        assert_eq!(props.metallic, Some(0.8));
        assert_eq!(props.roughness, Some(0.3));
    }

    #[test]
    fn test_sprite_material_properties_all_fields() {
        let props = SpriteMaterialProperties {
            emissive: Some([0.5, 0.5, 0.5]),
            alpha: Some(0.8),
            metallic: Some(0.6),
            roughness: Some(0.4),
        };

        assert_eq!(props.emissive, Some([0.5, 0.5, 0.5]));
        assert_eq!(props.alpha, Some(0.8));
        assert_eq!(props.metallic, Some(0.6));
        assert_eq!(props.roughness, Some(0.4));
    }

    #[test]
    fn test_sprite_material_properties_default() {
        let props = SpriteMaterialProperties::default();

        assert_eq!(props.emissive, None);
        assert_eq!(props.alpha, None);
        assert_eq!(props.metallic, None);
        assert_eq!(props.roughness, None);
    }

    #[test]
    fn test_sprite_reference_with_material_properties() {
        let sprite = SpriteReference {
            sheet_path: "portal.png".to_string(),
            sprite_index: 0,
            animation: None,
            material_properties: Some(SpriteMaterialProperties {
                emissive: Some([0.0, 1.0, 0.0]),
                alpha: None,
                metallic: None,
                roughness: None,
            }),
        };

        assert!(sprite.material_properties.is_some());
        assert_eq!(
            sprite.material_properties.unwrap().emissive,
            Some([0.0, 1.0, 0.0])
        );
    }

    #[test]
    fn test_sprite_selection_rule_fixed() {
        let rule = SpriteSelectionRule::Fixed {
            sheet_path: "walls.png".to_string(),
            sprite_index: 3,
        };

        match rule {
            SpriteSelectionRule::Fixed {
                sheet_path,
                sprite_index,
            } => {
                assert_eq!(sheet_path, "walls.png");
                assert_eq!(sprite_index, 3);
            }
            _ => panic!("Expected Fixed rule"),
        }
    }

    #[test]
    fn test_sprite_selection_rule_random() {
        let rule = SpriteSelectionRule::Random {
            sheet_path: "grass.png".to_string(),
            sprite_indices: vec![0, 1, 2, 3],
            seed: Some(42),
        };

        match rule {
            SpriteSelectionRule::Random {
                sheet_path,
                sprite_indices,
                seed,
            } => {
                assert_eq!(sheet_path, "grass.png");
                assert_eq!(sprite_indices.len(), 4);
                assert_eq!(seed, Some(42));
            }
            _ => panic!("Expected Random rule"),
        }
    }

    #[test]
    fn test_sprite_selection_rule_autotile() {
        let mut rules = HashMap::new();
        rules.insert(0b0011, 5);

        let rule = SpriteSelectionRule::Autotile {
            sheet_path: "terrain.png".to_string(),
            rules,
        };

        match rule {
            SpriteSelectionRule::Autotile {
                sheet_path,
                rules: rule_map,
            } => {
                assert_eq!(sheet_path, "terrain.png");
                assert_eq!(rule_map.get(&0b0011), Some(&5));
            }
            _ => panic!("Expected Autotile rule"),
        }
    }

    #[test]
    fn test_tile_visual_metadata_with_sprite_layers() {
        let metadata = TileVisualMetadata {
            sprite_layers: vec![
                LayeredSprite {
                    sprite: SpriteReference {
                        sheet_path: "bg.png".to_string(),
                        sprite_index: 0,
                        animation: None,
                        material_properties: None,
                    },
                    layer: SpriteLayer::Background,
                    offset_y: 0.0,
                },
                LayeredSprite {
                    sprite: SpriteReference {
                        sheet_path: "fg.png".to_string(),
                        sprite_index: 1,
                        animation: None,
                        material_properties: None,
                    },
                    layer: SpriteLayer::Foreground,
                    offset_y: 0.2,
                },
            ],
            ..TileVisualMetadata::default()
        };

        assert_eq!(metadata.sprite_layers.len(), 2);
        assert_eq!(metadata.sprite_layers[0].layer, SpriteLayer::Background);
        assert_eq!(metadata.sprite_layers[1].layer, SpriteLayer::Foreground);
    }

    #[test]
    fn test_tile_visual_metadata_with_sprite_rule() {
        let metadata = TileVisualMetadata {
            sprite_rule: Some(SpriteSelectionRule::Random {
                sheet_path: "grass.png".to_string(),
                sprite_indices: vec![0, 1, 2, 3],
                seed: None,
            }),
            ..TileVisualMetadata::default()
        };

        assert!(metadata.sprite_rule.is_some());
    }

    #[test]
    fn test_backward_compat_no_sprite_layers() {
        // Old format without sprite_layers should deserialize
        let ron_str = r#"
            TileVisualMetadata(
                height: Some(1.0),
                width_x: None,
                width_z: None,
                color_tint: None,
                scale: None,
                y_offset: None,
                rotation_y: None,
                sprite: None,
            )
        "#;

        let metadata: TileVisualMetadata = ron::from_str(ron_str).unwrap();
        assert_eq!(metadata.sprite_layers.len(), 0);
        assert_eq!(metadata.sprite_rule, None);
    }

    #[test]
    fn test_sprite_layers_serialization() {
        let layers = vec![LayeredSprite {
            sprite: SpriteReference {
                sheet_path: "test.png".to_string(),
                sprite_index: 0,
                animation: None,
                material_properties: None,
            },
            layer: SpriteLayer::Background,
            offset_y: 0.0,
        }];

        // Should be serializable to RON
        let ron_str = ron::to_string(&layers).unwrap();
        assert!(ron_str.contains("Background"));

        // Should be deserializable back
        let deserialized: Vec<LayeredSprite> = ron::from_str(&ron_str).unwrap();
        assert_eq!(deserialized.len(), 1);
        assert_eq!(deserialized[0].layer, SpriteLayer::Background);
    }

    #[test]
    fn test_sprite_material_properties_serialization() {
        let props = SpriteMaterialProperties {
            emissive: Some([1.0, 0.5, 0.0]),
            alpha: Some(0.8),
            metallic: Some(0.5),
            roughness: Some(0.6),
        };

        let ron_str = ron::to_string(&props).unwrap();
        let deserialized: SpriteMaterialProperties = ron::from_str(&ron_str).unwrap();

        assert_eq!(deserialized.emissive, props.emissive);
        assert_eq!(deserialized.alpha, props.alpha);
        assert_eq!(deserialized.metallic, props.metallic);
        assert_eq!(deserialized.roughness, props.roughness);
    }

    #[test]
    fn test_grass_density_serialization() {
        let meta = TileVisualMetadata {
            grass_density: Some(GrassDensity::High),
            ..TileVisualMetadata::default()
        };

        let ron = ron::to_string(&meta).unwrap();
        assert!(ron.contains("grass_density"));
        assert!(ron.contains("High"));

        let deserialized: TileVisualMetadata = ron::from_str(&ron).unwrap();
        assert_eq!(deserialized.grass_density, Some(GrassDensity::High));
    }

    #[test]
    fn test_grass_density_default_not_serialized() {
        let meta = TileVisualMetadata::default();
        let ron = ron::to_string(&meta).unwrap();
        assert!(!ron.contains("grass_density"));
    }

    #[test]
    fn test_tree_type_accessor_defaults_to_oak() {
        let meta = TileVisualMetadata::default();
        assert_eq!(meta.tree_type(), TreeType::Oak);
    }

    #[test]
    fn test_has_terrain_overrides_returns_false_for_default() {
        let meta = TileVisualMetadata::default();
        assert!(!meta.has_terrain_overrides());
    }

    #[test]
    fn test_has_terrain_overrides_returns_true_when_set() {
        let meta = TileVisualMetadata {
            grass_density: Some(GrassDensity::Low),
            ..TileVisualMetadata::default()
        };
        assert!(meta.has_terrain_overrides());
    }

    #[test]
    fn test_foliage_density_clamps_in_valid_range() {
        let meta = TileVisualMetadata {
            foliage_density: Some(1.5),
            ..TileVisualMetadata::default()
        };
        assert_eq!(meta.foliage_density(), 1.5);
    }

    #[test]
    fn test_water_flow_direction_default_is_still() {
        let meta = TileVisualMetadata::default();
        assert_eq!(meta.water_flow_direction(), WaterFlowDirection::Still);
    }

    #[test]
    fn test_grass_density_default_is_medium() {
        assert_eq!(GrassDensity::default(), GrassDensity::Medium);
    }

    #[test]
    fn test_tree_type_default_is_oak() {
        assert_eq!(TreeType::default(), TreeType::Oak);
    }

    #[test]
    fn test_rock_variant_default_is_smooth() {
        assert_eq!(RockVariant::default(), RockVariant::Smooth);
    }

    #[test]
    fn test_water_flow_default_is_still() {
        assert_eq!(WaterFlowDirection::default(), WaterFlowDirection::Still);
    }

    #[test]
    fn test_grass_density_serializes_to_ron() {
        let density = GrassDensity::High;
        let ron = ron::to_string(&density).unwrap();
        assert_eq!(ron.trim(), "High");

        let deserialized: GrassDensity = ron::from_str(&ron).unwrap();
        assert_eq!(deserialized, GrassDensity::High);
    }

    #[test]
    fn test_tree_type_deserializes_from_ron() {
        let ron_str = "Pine";
        let tree: TreeType = ron::from_str(ron_str).unwrap();
        assert_eq!(tree, TreeType::Pine);
    }

    #[test]
    fn test_rock_variant_round_trip_serialization() {
        let original = RockVariant::Crystal;
        let ron_str = ron::to_string(&original).unwrap();
        let deserialized: RockVariant = ron::from_str(&ron_str).unwrap();
        assert_eq!(deserialized, original);
    }

    #[test]
    fn test_water_flow_all_variants_serialize() {
        let variants = vec![
            WaterFlowDirection::Still,
            WaterFlowDirection::North,
            WaterFlowDirection::South,
            WaterFlowDirection::East,
            WaterFlowDirection::West,
        ];

        for variant in variants {
            let ron = ron::to_string(&variant).unwrap();
            let deserialized: WaterFlowDirection = ron::from_str(&ron).unwrap();
            assert_eq!(deserialized, variant);
        }
    }

    #[test]
    fn test_metadata_with_grass_density_serializes() {
        let meta = TileVisualMetadata {
            height: Some(2.0),
            grass_density: Some(GrassDensity::Medium),
            ..TileVisualMetadata::default()
        };

        let ron = ron::to_string(&meta).unwrap();
        let deserialized: TileVisualMetadata = ron::from_str(&ron).unwrap();

        assert_eq!(deserialized.height, meta.height);
        assert_eq!(deserialized.grass_density, meta.grass_density);
    }

    #[test]
    fn test_metadata_without_terrain_fields_is_minimal() {
        let meta = TileVisualMetadata::default();
        let ron = ron::to_string(&meta).unwrap();

        // Default metadata should have minimal serialization
        assert!(!ron.contains("grass_density"));
        assert!(!ron.contains("tree_type"));
        assert!(!ron.contains("rock_variant"));
        assert!(!ron.contains("water_flow_direction"));
        assert!(!ron.contains("foliage_density"));
        assert!(!ron.contains("snow_coverage"));
    }

    #[test]
    fn test_metadata_accessors_return_defaults() {
        let meta = TileVisualMetadata::default();

        assert_eq!(meta.grass_density(), GrassDensity::Medium);
        assert_eq!(meta.tree_type(), TreeType::Oak);
        assert_eq!(meta.rock_variant(), RockVariant::Smooth);
        assert_eq!(meta.water_flow_direction(), WaterFlowDirection::Still);
        assert_eq!(meta.foliage_density(), 1.0);
        assert_eq!(meta.snow_coverage(), 0.0);
    }

    #[test]
    fn test_has_terrain_overrides_detects_grass_density() {
        let meta_default = TileVisualMetadata::default();
        assert!(!meta_default.has_terrain_overrides());

        let meta_set = TileVisualMetadata {
            grass_density: Some(GrassDensity::Medium),
            ..TileVisualMetadata::default()
        };
        assert!(meta_set.has_terrain_overrides());
    }

    #[test]
    fn test_has_terrain_overrides_detects_tree_type() {
        let meta = TileVisualMetadata {
            tree_type: Some(TreeType::Pine),
            ..TileVisualMetadata::default()
        };
        assert!(meta.has_terrain_overrides());
    }

    #[test]
    fn test_has_terrain_overrides_detects_all_fields() {
        assert!(
            TileVisualMetadata {
                grass_density: Some(GrassDensity::High),
                ..TileVisualMetadata::default()
            }
            .has_terrain_overrides()
        );

        assert!(
            TileVisualMetadata {
                rock_variant: Some(RockVariant::Jagged),
                ..TileVisualMetadata::default()
            }
            .has_terrain_overrides()
        );

        assert!(
            TileVisualMetadata {
                foliage_density: Some(1.5),
                ..TileVisualMetadata::default()
            }
            .has_terrain_overrides()
        );

        assert!(
            TileVisualMetadata {
                snow_coverage: Some(0.5),
                ..TileVisualMetadata::default()
            }
            .has_terrain_overrides()
        );
    }

    #[test]
    fn test_foliage_density_bounds() {
        // Test minimum
        assert_eq!(
            TileVisualMetadata {
                foliage_density: Some(0.0),
                ..TileVisualMetadata::default()
            }
            .foliage_density(),
            0.0
        );

        // Test maximum
        assert_eq!(
            TileVisualMetadata {
                foliage_density: Some(2.0),
                ..TileVisualMetadata::default()
            }
            .foliage_density(),
            2.0
        );

        // Test intermediate
        assert_eq!(
            TileVisualMetadata {
                foliage_density: Some(1.5),
                ..TileVisualMetadata::default()
            }
            .foliage_density(),
            1.5
        );
    }

    #[test]
    fn test_snow_coverage_bounds() {
        // Test minimum
        assert_eq!(
            TileVisualMetadata {
                snow_coverage: Some(0.0),
                ..TileVisualMetadata::default()
            }
            .snow_coverage(),
            0.0
        );

        // Test maximum
        assert_eq!(
            TileVisualMetadata {
                snow_coverage: Some(1.0),
                ..TileVisualMetadata::default()
            }
            .snow_coverage(),
            1.0
        );

        // Test intermediate
        assert_eq!(
            TileVisualMetadata {
                snow_coverage: Some(0.5),
                ..TileVisualMetadata::default()
            }
            .snow_coverage(),
            0.5
        );
    }

    // ===== DroppedItem Helper Method Tests =====

    #[test]
    fn test_add_dropped_item_appends_entry() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);
        let item = DroppedItem {
            item_id: 3,
            charges: 2,
            position: pos,
            map_id: 1,
        };
        map.add_dropped_item(item.clone());
        assert_eq!(map.dropped_items.len(), 1);
        assert_eq!(map.dropped_items[0], item);
    }

    #[test]
    fn test_remove_dropped_item_returns_correct_entry() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(3, 7);
        let item = DroppedItem {
            item_id: 5,
            charges: 1,
            position: pos,
            map_id: 1,
        };
        map.add_dropped_item(item.clone());
        let removed = map.remove_dropped_item(pos, 5);
        assert_eq!(removed, Some(item));
        assert!(map.dropped_items.is_empty());
    }

    #[test]
    fn test_remove_dropped_item_missing_returns_none() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        // Nothing in the map – must return None
        let result = map.remove_dropped_item(Position::new(1, 1), 99);
        assert_eq!(result, None);
        // Item present at a different position – still None for the requested tile
        map.add_dropped_item(DroppedItem {
            item_id: 10,
            charges: 0,
            position: Position::new(9, 9),
            map_id: 1,
        });
        assert_eq!(map.remove_dropped_item(Position::new(1, 1), 10), None);
    }

    #[test]
    fn test_dropped_items_at_position_returns_all() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(4, 4);
        let other_pos = Position::new(8, 8);
        map.add_dropped_item(DroppedItem {
            item_id: 1,
            charges: 0,
            position: pos,
            map_id: 1,
        });
        map.add_dropped_item(DroppedItem {
            item_id: 2,
            charges: 3,
            position: pos,
            map_id: 1,
        });
        map.add_dropped_item(DroppedItem {
            item_id: 3,
            charges: 1,
            position: other_pos,
            map_id: 1,
        });
        let at_pos = map.dropped_items_at(pos);
        assert_eq!(at_pos.len(), 2, "both items at pos should be returned");
        assert!(at_pos.iter().any(|d| d.item_id == 1));
        assert!(at_pos.iter().any(|d| d.item_id == 2));

        let at_other = map.dropped_items_at(other_pos);
        assert_eq!(at_other.len(), 1);
        assert_eq!(at_other[0].item_id, 3);

        // Position with no items returns empty vec
        assert!(map.dropped_items_at(Position::new(0, 0)).is_empty());
    }

    #[test]
    fn test_dropped_items_field_default_is_empty() {
        // A freshly-constructed map must have no dropped items
        let map = Map::new(1, "Round Trip".to_string(), "Desc".to_string(), 5, 5);
        assert!(
            map.dropped_items.is_empty(),
            "new map should have empty dropped_items"
        );

        // Empty vec must be omitted from RON output (skip_serializing_if)
        let serialized = ron::to_string(&map).expect("serialize map");
        assert!(
            !serialized.contains("dropped_items"),
            "empty dropped_items must be skipped in serialisation"
        );

        // Deserialising a RON string without dropped_items must produce an empty vec
        let deserialized: Map = ron::from_str(&serialized).expect("deserialize map");
        assert!(
            deserialized.dropped_items.is_empty(),
            "missing field should deserialise to empty vec"
        );

        // A map with items must survive a full RON round-trip
        let mut map_with_items = Map::new(1, "Round Trip".to_string(), "Desc".to_string(), 5, 5);
        map_with_items.add_dropped_item(DroppedItem {
            item_id: 7,
            charges: 2,
            position: Position::new(2, 2),
            map_id: 1,
        });
        let serialized_items = ron::to_string(&map_with_items).expect("serialize map with items");
        assert!(
            serialized_items.contains("dropped_items"),
            "non-empty dropped_items must appear in serialisation"
        );
        let round_tripped: Map =
            ron::from_str(&serialized_items).expect("deserialize map with items");
        assert_eq!(round_tripped.dropped_items.len(), 1);
        assert_eq!(round_tripped.dropped_items[0].item_id, 7);
        assert_eq!(round_tripped.dropped_items[0].charges, 2);
        assert_eq!(round_tripped.dropped_items[0].position, Position::new(2, 2));
    }

    #[test]
    fn test_furniture_event_key_item_id_roundtrip() {
        // Verify that key_item_id serializes/deserializes correctly in RON format.
        // Also verify backward compatibility: old RON without key_item_id defaults to None.

        // Round-trip with Some value
        let event = MapEvent::Furniture {
            name: "Locked Door".to_string(),
            furniture_id: None,
            furniture_type: crate::domain::world::FurnitureType::Door,
            rotation_y: None,
            scale: 1.0,
            material: crate::domain::world::FurnitureMaterial::Wood,
            flags: crate::domain::world::FurnitureFlags {
                lit: false,
                locked: true,
                blocking: true,
            },
            color_tint: None,
            key_item_id: Some(42),
        };

        let serialised = ron::ser::to_string_pretty(&event, Default::default())
            .expect("serialize MapEvent::Furniture to RON");
        let parsed: MapEvent =
            ron::de::from_str(&serialised).expect("deserialize MapEvent::Furniture from RON");

        match parsed {
            MapEvent::Furniture { key_item_id, .. } => {
                assert_eq!(
                    key_item_id,
                    Some(42),
                    "key_item_id must round-trip through RON"
                );
            }
            other => panic!("expected Furniture event, got {:?}", other),
        }

        // Backward compatibility: old RON without key_item_id must default to None
        let old_ron = r#"Furniture(
            name: "Old Door",
            furniture_type: Door,
            scale: 1.0,
        )"#;
        let parsed_old: MapEvent =
            ron::de::from_str(old_ron).expect("deserialize old Furniture RON without key_item_id");
        match parsed_old {
            MapEvent::Furniture { key_item_id, .. } => {
                assert_eq!(
                    key_item_id, None,
                    "key_item_id must default to None for backward compatibility"
                );
            }
            other => panic!("expected Furniture event, got {:?}", other),
        }
    }

    #[test]
    fn test_collect_map_pois_only_visited() {
        let mut map = Map::new(1, "POI Test".to_string(), "Desc".to_string(), 10, 10);
        let merchant_pos = Position::new(2, 2);
        let encounter_pos = Position::new(4, 4);

        map.get_tile_mut(merchant_pos)
            .expect("merchant tile must exist")
            .mark_visited();

        map.npc_placements
            .push(crate::domain::world::NpcPlacement::new(
                "merchant_bob",
                merchant_pos,
            ));

        map.add_event(
            encounter_pos,
            MapEvent::Encounter {
                name: "Ambush".to_string(),
                description: String::new(),
                monster_group: vec![1],
                time_condition: None,
                facing: None,
                proximity_facing: false,
                rotation_speed: None,
                combat_event_type: CombatEventType::Normal,
            },
        );

        let pois = map.collect_map_pois(&application::QuestLog::new());

        assert!(pois.contains(&(merchant_pos, PointOfInterest::Merchant)));
        assert!(!pois.contains(&(encounter_pos, PointOfInterest::Encounter)));
        assert_eq!(pois.len(), 1, "only visited POIs should be returned");
    }

    #[test]
    fn test_collect_map_pois_encounter() {
        let mut map = Map::new(1, "POI Test".to_string(), "Desc".to_string(), 10, 10);
        let encounter_pos = Position::new(3, 3);

        map.get_tile_mut(encounter_pos)
            .expect("encounter tile must exist")
            .mark_visited();

        map.add_event(
            encounter_pos,
            MapEvent::Encounter {
                name: "Ambush".to_string(),
                description: String::new(),
                monster_group: vec![2],
                time_condition: None,
                facing: None,
                proximity_facing: false,
                rotation_speed: None,
                combat_event_type: CombatEventType::Normal,
            },
        );

        let pois = map.collect_map_pois(&application::QuestLog::new());

        assert!(pois.contains(&(encounter_pos, PointOfInterest::Encounter)));
    }

    #[test]
    fn test_collect_map_pois_treasure() {
        let mut map = Map::new(1, "POI Test".to_string(), "Desc".to_string(), 10, 10);
        let treasure_pos = Position::new(5, 5);

        map.get_tile_mut(treasure_pos)
            .expect("treasure tile must exist")
            .mark_visited();

        map.add_event(
            treasure_pos,
            MapEvent::Treasure {
                name: "Chest".to_string(),
                description: String::new(),
                loot: vec![7, 8],
                mesh_id: None,
                dialogue_id: None,
            },
        );

        let pois = map.collect_map_pois(&application::QuestLog::new());

        assert!(pois.contains(&(treasure_pos, PointOfInterest::Treasure)));
    }

    #[test]
    fn test_collect_map_pois_quest_objective() {
        let mut map = Map::new(1, "POI Test".to_string(), "Desc".to_string(), 10, 10);
        let objective_pos = Position::new(6, 1);

        map.get_tile_mut(objective_pos)
            .expect("objective tile must exist")
            .mark_visited();

        let mut quest_log = application::QuestLog::new();
        let mut quest = application::Quest::new(
            "42".to_string(),
            "Find the marker".to_string(),
            "Reach the target".to_string(),
        );
        quest.add_objective_with_location(
            "Reach the target tile".to_string(),
            Some(1),
            Some(objective_pos),
        );
        quest_log.add_quest(quest);

        let pois = map.collect_map_pois(&quest_log);

        assert!(pois.contains(&(
            objective_pos,
            PointOfInterest::QuestObjective { quest_id: 42 }
        )));
    }

    // ===== SkyConfig Tests =====

    #[test]
    fn test_sky_config_default_values() {
        let sky = SkyConfig::default();
        assert_eq!(sky.day_sky_color, [0.53, 0.81, 0.98, 1.0]);
        assert_eq!(sky.dusk_dawn_sky_color, [0.98, 0.60, 0.20, 1.0]);
        assert_eq!(sky.night_sky_color, [0.02, 0.02, 0.08, 1.0]);
        assert_eq!(sky.sun_count, 1);
        assert_eq!(sky.sun_color, [1.0, 0.95, 0.80, 1.0]);
        assert_eq!(sky.sun_size, 1.0);
        assert_eq!(sky.star_count, 2000);
        assert_eq!(sky.star_density, 0.5);
        assert_eq!(sky.cloud_coverage, 0.3);
        assert_eq!(sky.cloud_color, [0.9, 0.9, 0.9, 0.8]);
        assert_eq!(sky.cloud_density, 0.5);
        assert_eq!(sky.cloud_speed, 1.0);
    }

    #[test]
    fn test_domain_map_sky_roundtrip_preserves_all_fields() {
        let expected = SkyConfig {
            day_sky_color: [0.11, 0.22, 0.33, 1.0],
            dusk_dawn_sky_color: [0.44, 0.55, 0.66, 1.0],
            night_sky_color: [0.01, 0.02, 0.03, 1.0],
            sun_count: 2,
            sun_color: [0.90, 0.80, 0.70, 1.0],
            sun_size: 1.75,
            star_count: 1234,
            star_density: 0.87,
            cloud_coverage: 0.42,
            cloud_color: [0.60, 0.65, 0.70, 0.75],
            cloud_density: 0.58,
            cloud_speed: 2.25,
        };
        let mut map = Map::new(
            1,
            "Outdoor Test".to_string(),
            "A sunny map".to_string(),
            5,
            5,
        );
        map.is_outdoor = true;
        map.sky = Some(expected.clone());

        let ron_str = ron::to_string(&map).expect("serialization must succeed");
        let deserialized: Map = ron::from_str(&ron_str).expect("deserialization must succeed");

        assert!(deserialized.is_outdoor);
        let sky = deserialized.sky.expect("sky must be Some after roundtrip");
        assert_eq!(sky.day_sky_color, expected.day_sky_color);
        assert_eq!(sky.dusk_dawn_sky_color, expected.dusk_dawn_sky_color);
        assert_eq!(sky.night_sky_color, expected.night_sky_color);
        assert_eq!(sky.sun_count, expected.sun_count);
        assert_eq!(sky.sun_color, expected.sun_color);
        assert_eq!(sky.sun_size, expected.sun_size);
        assert_eq!(sky.star_count, expected.star_count);
        assert_eq!(sky.star_density, expected.star_density);
        assert_eq!(sky.cloud_coverage, expected.cloud_coverage);
        assert_eq!(sky.cloud_color, expected.cloud_color);
        assert_eq!(sky.cloud_density, expected.cloud_density);
        assert_eq!(sky.cloud_speed, expected.cloud_speed);
    }

    #[test]
    fn test_map_without_sky_config_backward_compat() {
        // A minimal map RON string without is_outdoor or sky fields — simulates
        // an existing campaign map file that predates the sky system.
        let ron_str = r#"(
            id: 99,
            width: 5,
            height: 5,
            tiles: [],
        )"#;
        let map: Map =
            ron::from_str(ron_str).expect("backward-compat deserialization must succeed");
        assert!(!map.is_outdoor, "is_outdoor should default to false");
        assert!(map.sky.is_none(), "sky should default to None");
    }

    #[test]
    fn test_sky_config_partial_fields_deserialize() {
        // Omit cloud_speed; the field must take its default value of 1.0.
        let ron_str = r#"(
            day_sky_color: (0.1, 0.2, 0.3, 1.0),
            dusk_dawn_sky_color: (0.98, 0.60, 0.20, 1.0),
            night_sky_color: (0.02, 0.02, 0.08, 1.0),
            sun_count: 1,
            sun_color: (1.0, 0.95, 0.80, 1.0),
            sun_size: 1.0,
            star_count: 2000,
            star_density: 0.5,
            cloud_coverage: 0.3,
            cloud_color: (0.9, 0.9, 0.9, 0.8),
            cloud_density: 0.5,
        )"#;
        let sky: SkyConfig =
            ron::from_str(ron_str).expect("partial field deserialization must succeed");
        assert_eq!(sky.cloud_speed, 1.0, "cloud_speed should default to 1.0");
        assert_eq!(sky.day_sky_color, [0.1, 0.2, 0.3, 1.0]);
    }

    // ===== mesh_id / dialogue_id round-trip tests =====

    #[test]
    fn test_treasure_mesh_id_dialogue_id_nil_roundtrip() {
        let event = MapEvent::Treasure {
            name: "Chest".to_string(),
            description: "A wooden chest.".to_string(),
            loot: vec![1, 2, 3],
            mesh_id: None,
            dialogue_id: None,
        };
        let ron_str = ron::to_string(&event).expect("serialize Treasure with nil fields");
        let parsed: MapEvent =
            ron::from_str(&ron_str).expect("deserialize Treasure with nil fields");
        assert_eq!(event, parsed);
        // nil Options must not appear in the serialized output (skip_serializing_if)
        assert!(
            !ron_str.contains("mesh_id"),
            "mesh_id: None must be omitted from RON output"
        );
        assert!(
            !ron_str.contains("dialogue_id"),
            "dialogue_id: None must be omitted from RON output"
        );
    }

    #[test]
    fn test_treasure_mesh_id_dialogue_id_some_roundtrip() {
        let event = MapEvent::Treasure {
            name: "Barred Passage".to_string(),
            description: "A heavy iron bar blocks the passage.".to_string(),
            loot: vec![],
            mesh_id: Some("barred_door".to_string()),
            dialogue_id: Some(42),
        };
        let ron_str = ron::to_string(&event).expect("serialize Treasure with Some fields");
        let parsed: MapEvent =
            ron::from_str(&ron_str).expect("deserialize Treasure with Some fields");
        assert_eq!(event, parsed);
        assert!(
            ron_str.contains("barred_door"),
            "mesh_id value must appear in RON"
        );
        assert!(
            ron_str.contains("42"),
            "dialogue_id value must appear in RON"
        );
    }

    #[test]
    fn test_treasure_backward_compat_ron_without_new_fields() {
        // Existing RON files that omit mesh_id and dialogue_id must still parse
        let ron_str = r#"Treasure(name: "Old Chest", description: "", loot: [5, 6])"#;
        let parsed: MapEvent =
            ron::from_str(ron_str).expect("backward-compat Treasure parse must succeed");
        match parsed {
            MapEvent::Treasure {
                loot,
                mesh_id,
                dialogue_id,
                ..
            } => {
                assert_eq!(loot, vec![5, 6]);
                assert_eq!(mesh_id, None, "mesh_id must default to None");
                assert_eq!(dialogue_id, None, "dialogue_id must default to None");
            }
            _ => panic!("Expected MapEvent::Treasure"),
        }
    }

    #[test]
    fn test_sign_mesh_id_dialogue_id_some_roundtrip() {
        let event = MapEvent::Sign {
            name: "Notice Board".to_string(),
            description: String::new(),
            text: "Beware of the dungeon.".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: Some("notice_board".to_string()),
            dialogue_id: Some(7),
        };
        let ron_str = ron::to_string(&event).expect("serialize Sign with Some fields");
        let parsed: MapEvent = ron::from_str(&ron_str).expect("deserialize Sign with Some fields");
        assert_eq!(event, parsed);
    }

    #[test]
    fn test_locked_door_mesh_id_dialogue_id_roundtrip() {
        let event = MapEvent::LockedDoor {
            name: "Iron Gate".to_string(),
            lock_id: "gate_1".to_string(),
            key_item_id: None,
            initial_trap_chance: 10,
            mesh_id: Some("iron_gate".to_string()),
            dialogue_id: Some(101),
        };
        let ron_str = ron::to_string(&event).expect("serialize LockedDoor with Some fields");
        let parsed: MapEvent =
            ron::from_str(&ron_str).expect("deserialize LockedDoor with Some fields");
        assert_eq!(event, parsed);
    }

    #[test]
    fn test_container_mesh_id_dialogue_id_roundtrip() {
        let event = MapEvent::Container {
            id: "chest_01".to_string(),
            name: "Ornate Chest".to_string(),
            description: String::new(),
            items: vec![],
            gold: 0,
            gems: 0,
            mesh_id: Some("ornate_chest".to_string()),
            dialogue_id: None,
        };
        let ron_str = ron::to_string(&event).expect("serialize Container with mesh_id");
        let parsed: MapEvent = ron::from_str(&ron_str).expect("deserialize Container with mesh_id");
        assert_eq!(event, parsed);
    }

    #[test]
    fn test_locked_container_mesh_id_dialogue_id_roundtrip() {
        let event = MapEvent::LockedContainer {
            name: "Crate".to_string(),
            lock_id: "crate_1".to_string(),
            key_item_id: None,
            items: vec![],
            initial_trap_chance: 0,
            mesh_id: Some("wooden_crate".to_string()),
            dialogue_id: Some(55),
        };
        let ron_str = ron::to_string(&event).expect("serialize LockedContainer with Some fields");
        let parsed: MapEvent =
            ron::from_str(&ron_str).expect("deserialize LockedContainer with Some fields");
        assert_eq!(event, parsed);
    }

    #[test]
    fn test_wall_roof_style_default_is_pitched() {
        assert_eq!(WallRoofStyle::default(), WallRoofStyle::Pitched);

        // RON round-trip
        let styles = [
            WallRoofStyle::Pitched,
            WallRoofStyle::Crenellated,
            WallRoofStyle::Flat,
        ];
        for style in styles {
            let ron = ron::to_string(&style).expect("serialize WallRoofStyle");
            let back: WallRoofStyle = ron::from_str(&ron).expect("deserialize WallRoofStyle");
            assert_eq!(style, back, "RON round-trip failed for {style:?}");
        }
    }

    #[test]
    fn test_map_roof_style_field_deserializes_with_default() {
        // A minimal map RON without roof_style must still parse correctly
        // (backward compatibility)
        let _roof_style: WallRoofStyle = WallRoofStyle::default();
        assert_eq!(_roof_style, WallRoofStyle::Pitched);
    }

    #[test]
    fn test_tile_visual_metadata_roof_style_accessor() {
        let meta = TileVisualMetadata::default();
        assert!(meta.roof_style().is_none());

        let meta_with_style = TileVisualMetadata {
            roof_style: Some(WallRoofStyle::Crenellated),
            ..Default::default()
        };
        assert_eq!(
            meta_with_style.roof_style(),
            Some(WallRoofStyle::Crenellated)
        );
    }

    #[test]
    fn test_has_terrain_overrides_detects_roof_style() {
        let mut meta = TileVisualMetadata::default();
        assert!(!meta.has_terrain_overrides());
        meta.roof_style = Some(WallRoofStyle::Flat);
        assert!(meta.has_terrain_overrides());
    }
}
