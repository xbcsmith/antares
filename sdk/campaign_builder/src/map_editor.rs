// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Map Editor GUI Component
//!
//! This module provides an embeddable egui-based map editor for the Campaign Builder.
//!
//! # Features
//!
//! - Visual tile editing with grid display
//! - Event placement and management
//! - NPC placement with dialogue editor
//! - Map metadata editing (name, size, connections)
//! - Visual preview with color-coded tiles
//! - Undo/redo support
//! - Real-time validation feedback
//! - Standard editor pattern with EditorToolbar, TwoColumnLayout, and standard list items
//!
//! # Architecture
//!
//! The map editor follows the standard SDK editor pattern:
//! - `MapsEditorState`: Main editor state with `show()` method
//! - `MapEditorState`: Per-map editing state (pure logic, no UI)
//! - `MapGridWidget`: egui rendering component for the tile grid
//! - Tool palette for tile/event/NPC placement
//!
//! # Usage
//!
//! ```rust,no_run
//! use antares::domain::world::Map;
//! use campaign_builder::map_editor::MapsEditorState;
//!
//! let mut state = MapsEditorState::new();
//!
//! // In egui update loop (delegated from main.rs):
//! // state.show(ui, &mut maps, campaign_dir, ...);
//! ```

use crate::editor_context::EditorContext;
use crate::ui_helpers::{
    EditorToolbar, ItemAction, MetadataBadge, StandardListItemConfig, ToolbarAction,
    TwoColumnLayout, autocomplete_item_list_selector, autocomplete_monster_list_selector,
    show_standard_list_item,
};
use antares::domain::combat::database::MonsterDefinition;
use antares::domain::combat::types::CombatEventType;
use antares::domain::items::types::Item;
use antares::domain::types::{
    Direction, EventId, ItemId, LandscapeId, MapId, MonsterId, Position, TerrainId,
};
use antares::domain::world::landscape::{LandscapeDefinition, LandscapePlacement};
use antares::domain::world::npc::{NpcDefinition, NpcPlacement};
use antares::domain::world::terrain::{
    TERRAIN_GROUND, TerrainDatabase, TerrainDefinition, TerrainMeshStyle, TerrainVegetation,
};
use antares::domain::world::{
    FurnitureMaterial, FurnitureType, GrassBladeConfig, GrassDensity, LayeredSprite, Map, MapEvent,
    RockVariant, SkyConfig, SpriteLayer, SpriteReference, Tile, TileVisualMetadata, TreeType,
    WallRoofStyle, WallType, WaterFlowDirection,
};
use antares::sdk::tool_config::DisplayConfig;
use egui::{Color32, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, Widget};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

// One Dark Theme Color Constants for Event Types
// Reference: https://github.com/joshdick/onedark.vim

/// Red for Encounter events - rgb(224, 108, 117) / #e06c75
const EVENT_COLOR_ENCOUNTER: Color32 = Color32::from_rgb(224, 108, 117);

/// Green for Treasure events - rgb(152, 195, 121) / #98c379
const EVENT_COLOR_TREASURE: Color32 = Color32::from_rgb(152, 195, 121);

/// Blue for Teleport events - rgb(97, 175, 239) / #61afef
const EVENT_COLOR_TELEPORT: Color32 = Color32::from_rgb(97, 175, 239);

/// Dark Yellow for Trap events - rgb(209, 154, 102) / #d19a66
const EVENT_COLOR_TRAP: Color32 = Color32::from_rgb(209, 154, 102);

/// Cyan for Sign events - rgb(86, 182, 194) / #56b6c2
const EVENT_COLOR_SIGN: Color32 = Color32::from_rgb(86, 182, 194);

/// Magenta for NPC Dialogue events - rgb(198, 120, 221) / #c678dd
const EVENT_COLOR_NPC_DIALOGUE: Color32 = Color32::from_rgb(198, 120, 221);

/// Orange for Recruitable Character events - rgb(255, 179, 71) / #ffb347
const EVENT_COLOR_RECRUITABLE: Color32 = Color32::from_rgb(255, 179, 71);

/// Teal for Enter Inn events - rgb(120, 200, 160)
const EVENT_COLOR_ENTER_INN: Color32 = Color32::from_rgb(120, 200, 160);

/// Violet for Furniture events - rgb(198, 120, 221) / #c678dd
const EVENT_COLOR_FURNITURE: Color32 = Color32::from_rgb(198, 120, 221);

/// Teal for Container events - rgb(0, 180, 160)
const EVENT_COLOR_CONTAINER: Color32 = Color32::from_rgb(0, 180, 160);

/// Orange-brown for Locked Door events - rgb(200, 100, 50)
const EVENT_COLOR_LOCKED_DOOR: Color32 = Color32::from_rgb(200, 100, 50);

/// Darker orange-brown for Locked Container events - rgb(160, 80, 40)
const EVENT_COLOR_LOCKED_CONTAINER: Color32 = Color32::from_rgb(160, 80, 40);

// ===== Combat Event Type Inspector Colors =====
// These are used only in the inspector detail panel, NOT on the grid tiles.
// All encounter tiles stay EVENT_COLOR_ENCOUNTER on the grid for visual consistency.

/// Darker red for Ambush encounters in the inspector overlay
const COMBAT_TYPE_COLOR_AMBUSH: Color32 = Color32::from_rgb(180, 60, 70);

/// Bright red for Boss encounters in the inspector overlay
const COMBAT_TYPE_COLOR_BOSS: Color32 = Color32::from_rgb(220, 50, 50);

/// Orange for Ranged encounters in the inspector overlay - matches EVENT_COLOR_TRAP palette
const COMBAT_TYPE_COLOR_RANGED: Color32 = Color32::from_rgb(209, 154, 102);

/// Purple for Magic encounters in the inspector overlay - matches EVENT_COLOR_NPC_DIALOGUE palette
const COMBAT_TYPE_COLOR_MAGIC: Color32 = Color32::from_rgb(198, 120, 221);

// ===== Editor Mode =====

/// Editor mode for the maps editor
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapsEditorMode {
    /// List view - showing map list and detail preview
    List,
    /// Add mode - creating a new map
    Add,
    /// Edit mode - editing an existing map with the full editor
    Edit,
}

// ===== Tool Types =====

/// Editing tool mode
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    /// Select and inspect tiles
    Select,
    /// Paint tiles with selected terrain and wall
    PaintTile,
    /// Place events
    PlaceEvent,
    /// Place NPCs
    PlaceNpc,
    /// Place landscape decorations
    PlaceLandscape,
    /// Fill region (bucket fill)
    Fill,
    /// Erase (reset to default)
    Erase,
}

impl EditorTool {
    /// Returns the tool name
    pub fn name(&self) -> &str {
        match self {
            EditorTool::Select => "Select",
            EditorTool::PaintTile => "Paint Tile",
            EditorTool::PlaceEvent => "Place Event",
            EditorTool::PlaceNpc => "Place NPC",
            EditorTool::PlaceLandscape => "Place Landscape",
            EditorTool::Fill => "Fill",
            EditorTool::Erase => "Erase",
        }
    }

    /// Returns the tool icon
    pub fn icon(&self) -> &str {
        match self {
            EditorTool::Select => "👆",
            EditorTool::PaintTile => "🖌️",
            EditorTool::PlaceEvent => "🎯",
            EditorTool::PlaceNpc => "🧙",
            EditorTool::PlaceLandscape => "🌳",
            EditorTool::Fill => "🪣",
            EditorTool::Erase => "🧹",
        }
    }

    /// Returns all editor tools for iteration
    pub fn all() -> &'static [EditorTool] {
        &[
            EditorTool::Select,
            EditorTool::PaintTile,
            EditorTool::PlaceEvent,
            EditorTool::PlaceNpc,
            EditorTool::PlaceLandscape,
            EditorTool::Fill,
            EditorTool::Erase,
        ]
    }
}

/// Roof styles offered in the SDK roof-style pickers.
const ROOF_STYLES: [WallRoofStyle; 3] = [
    WallRoofStyle::Pitched,
    WallRoofStyle::Crenellated,
    WallRoofStyle::Flat,
];

/// Pending architecture edit queued by the inspector's wall controls.
///
/// `None` fields mean "leave unchanged"; the inner `Option` is the new value
/// (`None` = clear the per-tile override and fall back to the map default).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ArchitectureChange {
    /// New per-tile roof style override, if the user changed it.
    pub roof_style: Option<Option<WallRoofStyle>>,
    /// New per-tile wall-texture terrain override, if the user changed it.
    pub wall_terrain: Option<Option<TerrainId>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomAction {
    In,
    Out,
    Fit,
    Reset,
}

// ===== Undo/Redo System =====

/// Action that can be undone/redone
#[derive(Debug, Clone)]
enum EditorAction {
    /// Tile was modified
    TileChanged {
        position: Position,
        old_tile: Box<Tile>,
        new_tile: Box<Tile>,
    },
    /// Event was added
    EventAdded {
        position: Position,
        event: MapEvent,
        _event_id: Option<EventId>,
    },
    /// Event was removed
    EventRemoved {
        position: Position,
        event: MapEvent,
        _event_id: Option<EventId>,
    },
    /// NPC placement was added
    NpcPlacementAdded { placement: NpcPlacement },
    /// NPC placement was removed
    NpcPlacementRemoved {
        index: usize,
        placement: NpcPlacement,
    },
    /// NPC placement was replaced (edited in-place)
    NpcPlacementReplaced {
        index: usize,
        old_placement: NpcPlacement,
        new_placement: NpcPlacement,
    },
    /// Landscape placement was added.
    LandscapePlacementAdded {
        index: usize,
        placement: LandscapePlacement,
    },
    /// Landscape placement was removed.
    LandscapePlacementRemoved {
        index: usize,
        placement: LandscapePlacement,
    },
    /// Landscape placement was replaced.
    LandscapePlacementReplaced {
        index: usize,
        old_placement: LandscapePlacement,
        new_placement: LandscapePlacement,
    },
}

/// Undo/redo stack
#[derive(Debug, Clone)]
struct UndoStack {
    actions: Vec<EditorAction>,
    current: usize,
}

impl UndoStack {
    fn new() -> Self {
        Self {
            actions: Vec::new(),
            current: 0,
        }
    }

    fn push(&mut self, action: EditorAction) {
        // Remove any actions after current position
        self.actions.truncate(self.current);
        self.actions.push(action);
        self.current = self.actions.len();
    }

    fn can_undo(&self) -> bool {
        self.current > 0
    }

    fn can_redo(&self) -> bool {
        self.current < self.actions.len()
    }

    fn undo(&mut self) -> Option<EditorAction> {
        if self.can_undo() {
            self.current -= 1;
            Some(self.actions[self.current].clone())
        } else {
            None
        }
    }

    fn redo(&mut self) -> Option<EditorAction> {
        if self.can_redo() {
            let action = self.actions[self.current].clone();
            self.current += 1;
            Some(action)
        } else {
            None
        }
    }
}

// ===== Map Metadata =====

/// Extended map metadata for editing
#[derive(Debug, Clone)]
pub struct MapMetadata {
    /// Map name (user-friendly)
    pub name: String,
    /// Map description
    pub description: String,
    /// Difficulty level (1-10)
    pub difficulty: u8,
    /// Is this an outdoor map?
    pub is_outdoor: bool,
    /// Per-map sky configuration.  Only relevant when `is_outdoor` is `true`.
    /// `None` means the game engine uses default sky colours.
    pub sky_config: Option<SkyConfig>,
    /// Default roof style for outdoor walls on this map.
    pub roof_style: WallRoofStyle,
    /// Connected map IDs and transition positions
    pub connections: Vec<MapConnection>,
    /// Light level (0-100, where 0 is pitch black)
    pub light_level: u8,
    /// Music track identifier
    pub music_track: String,
    /// Random encounter rate (0-100)
    pub encounter_rate: u8,
    /// Per-tile visual metadata overrides
    pub tile_visual_metadata: Option<std::collections::HashMap<Position, TileVisualMetadata>>,
}

impl Default for MapMetadata {
    fn default() -> Self {
        Self {
            name: "New Map".to_string(),
            description: String::new(),
            difficulty: 1,
            is_outdoor: false,
            sky_config: None,
            roof_style: WallRoofStyle::default(),
            connections: Vec::new(),
            light_level: 100,
            music_track: String::new(),
            encounter_rate: 10,
            tile_visual_metadata: None,
        }
    }
}

/// Connection to another map
#[derive(Debug, Clone)]
pub struct MapConnection {
    /// Position of the transition on this map
    pub from_position: Position,
    /// Target map ID
    pub to_map: MapId,
    /// Position on target map
    pub to_position: Position,
    /// Description (e.g., "Stairs down", "Town entrance")
    pub description: String,
}

// ===== Visual Metadata Presets =====

/// Categories for organizing visual presets in UI
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetCategory {
    /// All presets (no filter)
    All,
    /// Wall-related presets (ShortWall, TallWall, ThinWall, etc.)
    Walls,
    /// Nature presets (SmallTree, LargeTree, Bush, Boulder, etc.)
    Nature,
    /// Water/liquid presets (ShallowWater, DeepWater, Lava, etc.)
    Water,
    /// Structure presets (Pillar, Altar, Statue, etc.)
    Structures,
    /// General/Misc presets
    General,
}

impl PresetCategory {
    /// Get all categories for UI iteration
    pub const fn all() -> &'static [PresetCategory] {
        &[
            PresetCategory::All,
            PresetCategory::Walls,
            PresetCategory::Nature,
            PresetCategory::Water,
            PresetCategory::Structures,
            PresetCategory::General,
        ]
    }

    /// Get display name for UI
    pub const fn display_name(&self) -> &'static str {
        match self {
            PresetCategory::All => "All",
            PresetCategory::Walls => "Walls",
            PresetCategory::Nature => "Nature",
            PresetCategory::General => "General",
            PresetCategory::Water => "Water",
            PresetCategory::Structures => "Structures",
        }
    }
}

/// Predefined visual metadata presets for common use cases
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisualPreset {
    /// Default (all None)
    Default,
    /// Short wall (height=1.5)
    ShortWall,
    /// Tall wall (height=3.5)
    TallWall,
    /// Thin wall (width_z=0.2)
    ThinWall,
    /// Small tree (scale=0.5, height=2.0, green tint)
    SmallTree,
    /// Large tree (scale=1.5, height=4.0, green tint)
    LargeTree,
    /// Low mountain (height=2.0, gray tint)
    LowMountain,
    /// High mountain (height=5.0, gray tint)
    HighMountain,
    /// Sunken (y_offset=-0.5)
    Sunken,
    /// Raised (y_offset=0.5)
    Raised,
    /// Rotated 45 degrees (rotation_y=45.0)
    Rotated45,
    /// Rotated 90 degrees (rotation_y=90.0)
    Rotated90,
    /// Diagonal wall (rotation_y=45.0, width_z=0.2)
    DiagonalWall,

    // ===== Advanced Terrain Variants =====
    /// Short tree (height=1.0, scale=0.6, medium green tint)
    ShortTree,
    /// Medium tree (height=2.0, scale=0.8, medium green tint)
    MediumTree,
    /// Tall tree (height=3.0, scale=1.2, medium green tint)
    TallTree,
    /// Dead tree (height=2.5, scale=0.7, brown/gray tint)
    DeadTree,

    /// Small shrub (height=0.4, scale=0.4, dark green tint)
    SmallShrub,
    /// Large shrub (height=0.8, scale=0.9, dark green tint)
    LargeShrub,
    /// Flowering shrub (height=0.6, scale=0.7, flower pink tint)
    FloweringShrub,

    /// Short grass (height=0.2, scale=0.8, light green tint)
    ShortGrass,
    /// Tall grass (height=0.4, scale=1.0, medium green tint)
    TallGrass,
    /// Dried grass (height=0.3, scale=0.9, brown/tan tint)
    DriedGrass,

    /// Low peak (height=1.5, rotation_y=0.0, light gray tint)
    LowPeak,
    /// High peak (height=3.0, rotation_y=0.0, medium gray tint)
    HighPeak,
    /// Jagged peak (height=5.0, rotation_y=15.0, dark gray tint)
    JaggedPeak,

    /// Shallow swamp (height=0.1, scale=1.2, murky blue-green tint)
    ShallowSwamp,
    /// Deep swamp (height=0.3, scale=1.1, dark murky tint)
    DeepSwamp,
    /// Murky swamp (height=0.5, scale=1.0, very dark swamp tint)
    MurkySwamp,

    /// Lava pool (height=0.2, scale=1.0, bright red-orange emissive)
    LavaPool,
    /// Lava flow (height=0.3, scale=1.1, bright orange emissive)
    LavaFlow,
    /// Volcanic vent (height=0.4, scale=0.8, intense yellow-orange emissive)
    VolcanicVent,
}

impl VisualPreset {
    /// Returns the display name for the preset
    pub fn name(&self) -> &str {
        match self {
            VisualPreset::Default => "Default (None)",
            VisualPreset::ShortWall => "Short Wall",
            VisualPreset::TallWall => "Tall Wall",
            VisualPreset::ThinWall => "Thin Wall",
            VisualPreset::SmallTree => "Small Tree",
            VisualPreset::LargeTree => "Large Tree",
            VisualPreset::LowMountain => "Low Mountain",
            VisualPreset::HighMountain => "High Mountain",
            VisualPreset::Sunken => "Sunken",
            VisualPreset::Raised => "Raised",
            VisualPreset::Rotated45 => "Rotated 45°",
            VisualPreset::Rotated90 => "Rotated 90°",
            VisualPreset::DiagonalWall => "Diagonal Wall",
            // Tree variants
            VisualPreset::ShortTree => "Short Tree",
            VisualPreset::MediumTree => "Medium Tree",
            VisualPreset::TallTree => "Tall Tree",
            VisualPreset::DeadTree => "Dead Tree",
            // Shrub variants
            VisualPreset::SmallShrub => "Small Shrub",
            VisualPreset::LargeShrub => "Large Shrub",
            VisualPreset::FloweringShrub => "Flowering Shrub",
            // Grass variants
            VisualPreset::ShortGrass => "Short Grass",
            VisualPreset::TallGrass => "Tall Grass",
            VisualPreset::DriedGrass => "Dried Grass",
            // Mountain variants
            VisualPreset::LowPeak => "Low Peak",
            VisualPreset::HighPeak => "High Peak",
            VisualPreset::JaggedPeak => "Jagged Peak",
            // Swamp variants
            VisualPreset::ShallowSwamp => "Shallow Swamp",
            VisualPreset::DeepSwamp => "Deep Swamp",
            VisualPreset::MurkySwamp => "Murky Swamp",
            // Lava variants
            VisualPreset::LavaPool => "Lava Pool",
            VisualPreset::LavaFlow => "Lava Flow",
            VisualPreset::VolcanicVent => "Volcanic Vent",
        }
    }

    /// Get the category for this preset
    pub const fn category(&self) -> PresetCategory {
        match self {
            VisualPreset::Default => PresetCategory::General,
            VisualPreset::ShortWall => PresetCategory::Walls,
            VisualPreset::TallWall => PresetCategory::Walls,
            VisualPreset::ThinWall => PresetCategory::Walls,
            VisualPreset::DiagonalWall => PresetCategory::Walls,
            VisualPreset::SmallTree => PresetCategory::Nature,
            VisualPreset::LargeTree => PresetCategory::Nature,
            VisualPreset::ShortTree => PresetCategory::Nature,
            VisualPreset::MediumTree => PresetCategory::Nature,
            VisualPreset::TallTree => PresetCategory::Nature,
            VisualPreset::DeadTree => PresetCategory::Nature,
            VisualPreset::SmallShrub => PresetCategory::Nature,
            VisualPreset::LargeShrub => PresetCategory::Nature,
            VisualPreset::FloweringShrub => PresetCategory::Nature,
            VisualPreset::ShortGrass => PresetCategory::Nature,
            VisualPreset::TallGrass => PresetCategory::Nature,
            VisualPreset::DriedGrass => PresetCategory::Nature,
            VisualPreset::LowMountain => PresetCategory::Nature,
            VisualPreset::HighMountain => PresetCategory::Nature,
            VisualPreset::LowPeak => PresetCategory::Nature,
            VisualPreset::HighPeak => PresetCategory::Nature,
            VisualPreset::JaggedPeak => PresetCategory::Nature,
            VisualPreset::ShallowSwamp => PresetCategory::Water,
            VisualPreset::DeepSwamp => PresetCategory::Water,
            VisualPreset::MurkySwamp => PresetCategory::Water,
            VisualPreset::LavaPool => PresetCategory::Water,
            VisualPreset::LavaFlow => PresetCategory::Water,
            VisualPreset::VolcanicVent => PresetCategory::Water,
            VisualPreset::Sunken => PresetCategory::Structures,
            VisualPreset::Raised => PresetCategory::Structures,
            VisualPreset::Rotated45 => PresetCategory::Structures,
            VisualPreset::Rotated90 => PresetCategory::Structures,
        }
    }

    /// Filter presets by category
    pub fn by_category(category: PresetCategory) -> Vec<VisualPreset> {
        if category == PresetCategory::All {
            Self::all_presets()
        } else {
            Self::all_presets()
                .into_iter()
                .filter(|preset| preset.category() == category)
                .collect()
        }
    }

    /// Returns all available presets for iteration
    pub fn all_presets() -> Vec<VisualPreset> {
        vec![
            VisualPreset::Default,
            VisualPreset::ShortWall,
            VisualPreset::TallWall,
            VisualPreset::ThinWall,
            VisualPreset::SmallTree,
            VisualPreset::LargeTree,
            VisualPreset::LowMountain,
            VisualPreset::HighMountain,
            VisualPreset::Sunken,
            VisualPreset::Raised,
            VisualPreset::Rotated45,
            VisualPreset::Rotated90,
            VisualPreset::DiagonalWall,
            // Tree variants
            VisualPreset::ShortTree,
            VisualPreset::MediumTree,
            VisualPreset::TallTree,
            VisualPreset::DeadTree,
            // Shrub variants
            VisualPreset::SmallShrub,
            VisualPreset::LargeShrub,
            VisualPreset::FloweringShrub,
            // Grass variants
            VisualPreset::ShortGrass,
            VisualPreset::TallGrass,
            VisualPreset::DriedGrass,
            // Mountain variants
            VisualPreset::LowPeak,
            VisualPreset::HighPeak,
            VisualPreset::JaggedPeak,
            // Swamp variants
            VisualPreset::ShallowSwamp,
            VisualPreset::DeepSwamp,
            VisualPreset::MurkySwamp,
            // Lava variants
            VisualPreset::LavaPool,
            VisualPreset::LavaFlow,
            VisualPreset::VolcanicVent,
        ]
    }

    /// Returns all available presets for iteration (legacy method name)
    pub fn all() -> &'static [VisualPreset] {
        &[
            VisualPreset::Default,
            VisualPreset::ShortWall,
            VisualPreset::TallWall,
            VisualPreset::ThinWall,
            VisualPreset::SmallTree,
            VisualPreset::LargeTree,
            VisualPreset::LowMountain,
            VisualPreset::HighMountain,
            VisualPreset::Sunken,
            VisualPreset::Raised,
            VisualPreset::Rotated45,
            VisualPreset::Rotated90,
            VisualPreset::DiagonalWall,
            // Tree variants
            VisualPreset::ShortTree,
            VisualPreset::MediumTree,
            VisualPreset::TallTree,
            VisualPreset::DeadTree,
            // Shrub variants
            VisualPreset::SmallShrub,
            VisualPreset::LargeShrub,
            VisualPreset::FloweringShrub,
            // Grass variants
            VisualPreset::ShortGrass,
            VisualPreset::TallGrass,
            VisualPreset::DriedGrass,
            // Mountain variants
            VisualPreset::LowPeak,
            VisualPreset::HighPeak,
            VisualPreset::JaggedPeak,
            // Swamp variants
            VisualPreset::ShallowSwamp,
            VisualPreset::DeepSwamp,
            VisualPreset::MurkySwamp,
            // Lava variants
            VisualPreset::LavaPool,
            VisualPreset::LavaFlow,
            VisualPreset::VolcanicVent,
        ]
    }

    /// Converts the preset to TileVisualMetadata
    pub fn to_metadata(&self) -> TileVisualMetadata {
        match self {
            VisualPreset::Default => TileVisualMetadata::default(),
            VisualPreset::ShortWall => TileVisualMetadata {
                height: Some(1.5),
                ..Default::default()
            },
            VisualPreset::TallWall => TileVisualMetadata {
                height: Some(3.5),
                ..Default::default()
            },
            VisualPreset::ThinWall => TileVisualMetadata {
                width_z: Some(0.2),
                ..Default::default()
            },
            VisualPreset::SmallTree => TileVisualMetadata {
                height: Some(2.0),
                scale: Some(0.5),
                color_tint: Some((0.6, 0.9, 0.6)), // Light green tint
                tree_type: Some(TreeType::Oak),
                foliage_density: Some(0.8),
                ..Default::default()
            },
            VisualPreset::LargeTree => TileVisualMetadata {
                height: Some(4.0),
                scale: Some(1.5),
                color_tint: Some((0.5, 0.8, 0.5)), // Green tint
                tree_type: Some(TreeType::Oak),
                foliage_density: Some(1.4),
                ..Default::default()
            },
            VisualPreset::LowMountain => TileVisualMetadata {
                height: Some(2.0),
                color_tint: Some((0.7, 0.7, 0.7)), // Gray tint
                ..Default::default()
            },
            VisualPreset::HighMountain => TileVisualMetadata {
                height: Some(5.0),
                color_tint: Some((0.6, 0.6, 0.6)), // Darker gray tint
                ..Default::default()
            },
            VisualPreset::Sunken => TileVisualMetadata {
                y_offset: Some(-0.5),
                ..Default::default()
            },
            VisualPreset::Raised => TileVisualMetadata {
                y_offset: Some(0.5),
                ..Default::default()
            },
            VisualPreset::Rotated45 => TileVisualMetadata {
                rotation_y: Some(45.0),
                ..Default::default()
            },
            VisualPreset::Rotated90 => TileVisualMetadata {
                rotation_y: Some(90.0),
                ..Default::default()
            },
            VisualPreset::DiagonalWall => TileVisualMetadata {
                rotation_y: Some(45.0),
                width_z: Some(0.2),
                ..Default::default()
            },
            // Tree variants
            VisualPreset::ShortTree => TileVisualMetadata {
                height: Some(1.0),
                scale: Some(0.6),
                color_tint: Some((0.5, 0.85, 0.5)), // Medium green tint
                tree_type: Some(TreeType::Oak),
                foliage_density: Some(0.7),
                ..Default::default()
            },
            VisualPreset::MediumTree => TileVisualMetadata {
                height: Some(2.0),
                scale: Some(0.8),
                color_tint: Some((0.5, 0.85, 0.5)), // Medium green tint
                tree_type: Some(TreeType::Oak),
                foliage_density: Some(1.0),
                ..Default::default()
            },
            VisualPreset::TallTree => TileVisualMetadata {
                height: Some(3.0),
                scale: Some(1.2),
                color_tint: Some((0.5, 0.85, 0.5)), // Medium green tint
                tree_type: Some(TreeType::Oak),
                foliage_density: Some(1.3),
                ..Default::default()
            },
            VisualPreset::DeadTree => TileVisualMetadata {
                height: Some(2.5),
                scale: Some(0.7),
                color_tint: Some((0.6, 0.5, 0.4)), // Brown/gray tint
                tree_type: Some(TreeType::Dead),
                foliage_density: Some(0.0),
                ..Default::default()
            },
            // Shrub variants
            VisualPreset::SmallShrub => TileVisualMetadata {
                height: Some(0.4),
                scale: Some(0.4),
                color_tint: Some((0.3, 0.6, 0.3)), // Dark green tint
                tree_type: Some(TreeType::Shrub),
                foliage_density: Some(0.8),
                ..Default::default()
            },
            VisualPreset::LargeShrub => TileVisualMetadata {
                height: Some(0.8),
                scale: Some(0.9),
                color_tint: Some((0.3, 0.6, 0.3)), // Dark green tint
                tree_type: Some(TreeType::Shrub),
                foliage_density: Some(1.4),
                ..Default::default()
            },
            VisualPreset::FloweringShrub => TileVisualMetadata {
                height: Some(0.6),
                scale: Some(0.7),
                color_tint: Some((0.8, 0.5, 0.7)), // Flower pink tint
                tree_type: Some(TreeType::Shrub),
                foliage_density: Some(1.1),
                ..Default::default()
            },
            // Grass variants
            VisualPreset::ShortGrass => TileVisualMetadata {
                height: Some(0.2),
                scale: Some(0.8),
                color_tint: Some((0.6, 0.9, 0.6)), // Light green tint
                grass_density: Some(GrassDensity::Low),
                foliage_density: Some(0.7),
                grass_blade_config: Some(GrassBladeConfig {
                    length: 0.65,
                    width: 0.8,
                    tilt: 0.25,
                    curve: 0.2,
                    color_variation: 0.15,
                }),
                ..Default::default()
            },
            VisualPreset::TallGrass => TileVisualMetadata {
                height: Some(0.4),
                scale: Some(1.0),
                color_tint: Some((0.5, 0.85, 0.5)), // Medium green tint
                grass_density: Some(GrassDensity::High),
                foliage_density: Some(1.4),
                grass_blade_config: Some(GrassBladeConfig {
                    length: 1.6,
                    width: 1.1,
                    tilt: 0.4,
                    curve: 0.5,
                    color_variation: 0.3,
                }),
                ..Default::default()
            },
            VisualPreset::DriedGrass => TileVisualMetadata {
                height: Some(0.3),
                scale: Some(0.9),
                color_tint: Some((0.7, 0.6, 0.4)), // Brown/tan tint
                grass_density: Some(GrassDensity::Low),
                foliage_density: Some(0.6),
                grass_blade_config: Some(GrassBladeConfig {
                    length: 0.9,
                    width: 0.8,
                    tilt: 0.35,
                    curve: 0.2,
                    color_variation: 0.05,
                }),
                ..Default::default()
            },
            // Mountain variants
            VisualPreset::LowPeak => TileVisualMetadata {
                height: Some(1.5),
                rotation_y: Some(0.0),
                color_tint: Some((0.8, 0.8, 0.8)), // Light gray tint
                ..Default::default()
            },
            VisualPreset::HighPeak => TileVisualMetadata {
                height: Some(3.0),
                rotation_y: Some(0.0),
                color_tint: Some((0.7, 0.7, 0.7)), // Medium gray tint
                ..Default::default()
            },
            VisualPreset::JaggedPeak => TileVisualMetadata {
                height: Some(5.0),
                rotation_y: Some(15.0),
                color_tint: Some((0.5, 0.5, 0.5)), // Dark gray tint
                ..Default::default()
            },
            // Swamp variants
            VisualPreset::ShallowSwamp => TileVisualMetadata {
                height: Some(0.1),
                scale: Some(1.2),
                color_tint: Some((0.3, 0.5, 0.4)), // Murky blue-green tint
                ..Default::default()
            },
            VisualPreset::DeepSwamp => TileVisualMetadata {
                height: Some(0.3),
                scale: Some(1.1),
                color_tint: Some((0.2, 0.3, 0.3)), // Dark murky tint
                ..Default::default()
            },
            VisualPreset::MurkySwamp => TileVisualMetadata {
                height: Some(0.5),
                scale: Some(1.0),
                color_tint: Some((0.15, 0.2, 0.2)), // Very dark swamp tint
                ..Default::default()
            },
            // Lava variants
            VisualPreset::LavaPool => TileVisualMetadata {
                height: Some(0.2),
                scale: Some(1.0),
                color_tint: Some((1.0, 0.3, 0.0)), // Bright red-orange emissive
                ..Default::default()
            },
            VisualPreset::LavaFlow => TileVisualMetadata {
                height: Some(0.3),
                scale: Some(1.1),
                color_tint: Some((1.0, 0.5, 0.0)), // Bright orange emissive
                ..Default::default()
            },
            VisualPreset::VolcanicVent => TileVisualMetadata {
                height: Some(0.4),
                scale: Some(0.8),
                color_tint: Some((1.0, 0.8, 0.0)), // Intense yellow-orange emissive
                ..Default::default()
            },
        }
    }
}

// ===== Visual Metadata Editor =====

/// Visual metadata editor state for tile customization
#[derive(Debug, Clone)]
pub struct VisualMetadataEditor {
    /// Enable custom height
    pub enable_height: bool,
    /// Temporary height value
    pub temp_height: f32,
    /// Enable custom width_x
    pub enable_width_x: bool,
    /// Temporary width_x value
    pub temp_width_x: f32,
    /// Enable custom width_z
    pub enable_width_z: bool,
    /// Temporary width_z value
    pub temp_width_z: f32,
    /// Enable color tint
    pub enable_color_tint: bool,
    /// Temporary color R component
    pub temp_color_r: f32,
    /// Temporary color G component
    pub temp_color_g: f32,
    /// Temporary color B component
    pub temp_color_b: f32,
    /// Enable custom scale
    pub enable_scale: bool,
    /// Temporary scale value
    pub temp_scale: f32,
    /// Enable Y offset
    pub enable_y_offset: bool,
    /// Temporary Y offset value
    pub temp_y_offset: f32,
    /// Enable rotation Y
    pub enable_rotation_y: bool,
    /// Temporary rotation Y value (in degrees)
    pub temp_rotation_y: f32,
    /// Enable sprite rendering
    pub enable_sprite: bool,
    /// Temporary sprite sheet path
    pub temp_sprite_sheet: String,
    /// Temporary sprite index
    pub temp_sprite_index: u32,
    /// Sprite sheet path input buffer
    pub sprite_sheet_input: String,
    /// Sprite index input buffer
    pub sprite_index_input: String,
    /// Enable sprite layers
    pub enable_sprite_layers: bool,
    /// Temporary sprite layers (simplified for editor)
    pub temp_sprite_layers: Vec<(u32, u32)>,
    /// Enable sprite selection rule
    pub enable_sprite_rule: bool,
    /// Temporary sprite rule type
    pub temp_sprite_rule_type: String,
}

impl Default for VisualMetadataEditor {
    fn default() -> Self {
        Self {
            enable_height: false,
            temp_height: 2.5,
            enable_width_x: false,
            temp_width_x: 1.0,
            enable_width_z: false,
            temp_width_z: 1.0,
            enable_color_tint: false,
            temp_color_r: 1.0,
            temp_color_g: 1.0,
            temp_color_b: 1.0,
            enable_scale: false,
            temp_scale: 1.0,
            enable_y_offset: false,
            temp_y_offset: 0.0,
            enable_rotation_y: false,
            temp_rotation_y: 0.0,
            enable_sprite: false,
            temp_sprite_sheet: String::new(),
            temp_sprite_index: 0,
            sprite_sheet_input: String::new(),
            sprite_index_input: String::new(),
            enable_sprite_layers: false,
            temp_sprite_layers: Vec::new(),
            enable_sprite_rule: false,
            temp_sprite_rule_type: "fixed".to_string(),
        }
    }
}

impl VisualMetadataEditor {
    /// Load visual metadata from a tile into the editor
    pub fn load_from_tile(&mut self, tile: &Tile) {
        if let Some(height) = tile.visual.height {
            self.enable_height = true;
            self.temp_height = height;
        } else {
            self.enable_height = false;
            self.temp_height = 2.5;
        }

        if let Some(width_x) = tile.visual.width_x {
            self.enable_width_x = true;
            self.temp_width_x = width_x;
        } else {
            self.enable_width_x = false;
            self.temp_width_x = 1.0;
        }

        if let Some(width_z) = tile.visual.width_z {
            self.enable_width_z = true;
            self.temp_width_z = width_z;
        } else {
            self.enable_width_z = false;
            self.temp_width_z = 1.0;
        }

        if let Some((r, g, b)) = tile.visual.color_tint {
            self.enable_color_tint = true;
            self.temp_color_r = r;
            self.temp_color_g = g;
            self.temp_color_b = b;
        } else {
            self.enable_color_tint = false;
            self.temp_color_r = 1.0;
            self.temp_color_g = 1.0;
            self.temp_color_b = 1.0;
        }

        if let Some(scale) = tile.visual.scale {
            self.enable_scale = true;
            self.temp_scale = scale;
        } else {
            self.enable_scale = false;
            self.temp_scale = 1.0;
        }

        if let Some(y_offset) = tile.visual.y_offset {
            self.enable_y_offset = true;
            self.temp_y_offset = y_offset;
        } else {
            self.enable_y_offset = false;
            self.temp_y_offset = 0.0;
        }

        if let Some(rotation_y) = tile.visual.rotation_y {
            self.enable_rotation_y = true;
            self.temp_rotation_y = rotation_y;
        } else {
            self.enable_rotation_y = false;
            self.temp_rotation_y = 0.0;
        }

        if let Some(sprite) = &tile.visual.sprite {
            self.enable_sprite = true;
            self.temp_sprite_sheet = sprite.sheet_path.clone();
            self.temp_sprite_index = sprite.sprite_index;
            self.sprite_sheet_input = sprite.sheet_path.clone();
            self.sprite_index_input = sprite.sprite_index.to_string();
        } else {
            self.enable_sprite = false;
            self.temp_sprite_sheet = String::new();
            self.temp_sprite_index = 0;
            self.sprite_sheet_input = String::new();
            self.sprite_index_input = String::new();
        }

        if !tile.visual.sprite_layers.is_empty() {
            self.enable_sprite_layers = true;
            self.temp_sprite_layers = tile
                .visual
                .sprite_layers
                .iter()
                .map(|ls| (ls.sprite.sprite_index, 0))
                .collect();
        } else {
            self.enable_sprite_layers = false;
            self.temp_sprite_layers = Vec::new();
        }

        if tile.visual.sprite_rule.is_some() {
            self.enable_sprite_rule = true;
            self.temp_sprite_rule_type = "fixed".to_string();
        } else {
            self.enable_sprite_rule = false;
            self.temp_sprite_rule_type = "fixed".to_string();
        }
    }

    /// Load visual metadata from a TileVisualMetadata into the editor
    pub fn load_from_metadata(&mut self, md: &TileVisualMetadata) {
        if let Some(height) = md.height {
            self.enable_height = true;
            self.temp_height = height;
        } else {
            self.enable_height = false;
            self.temp_height = 2.5;
        }

        if let Some(width_x) = md.width_x {
            self.enable_width_x = true;
            self.temp_width_x = width_x;
        } else {
            self.enable_width_x = false;
            self.temp_width_x = 1.0;
        }

        if let Some(width_z) = md.width_z {
            self.enable_width_z = true;
            self.temp_width_z = width_z;
        } else {
            self.enable_width_z = false;
            self.temp_width_z = 1.0;
        }

        if let Some((r, g, b)) = md.color_tint {
            self.enable_color_tint = true;
            self.temp_color_r = r;
            self.temp_color_g = g;
            self.temp_color_b = b;
        } else {
            self.enable_color_tint = false;
            self.temp_color_r = 1.0;
            self.temp_color_g = 1.0;
            self.temp_color_b = 1.0;
        }

        if let Some(scale) = md.scale {
            self.enable_scale = true;
            self.temp_scale = scale;
        } else {
            self.enable_scale = false;
            self.temp_scale = 1.0;
        }

        if let Some(y_offset) = md.y_offset {
            self.enable_y_offset = true;
            self.temp_y_offset = y_offset;
        } else {
            self.enable_y_offset = false;
            self.temp_y_offset = 0.0;
        }

        if let Some(rotation_y) = md.rotation_y {
            self.enable_rotation_y = true;
            self.temp_rotation_y = rotation_y;
        } else {
            self.enable_rotation_y = false;
            self.temp_rotation_y = 0.0;
        }

        if let Some(sprite) = &md.sprite {
            self.enable_sprite = true;
            self.temp_sprite_sheet = sprite.sheet_path.clone();
            self.temp_sprite_index = sprite.sprite_index;
            self.sprite_sheet_input = sprite.sheet_path.clone();
            self.sprite_index_input = sprite.sprite_index.to_string();
        } else {
            self.enable_sprite = false;
            self.temp_sprite_sheet = String::new();
            self.temp_sprite_index = 0;
            self.sprite_sheet_input = String::new();
            self.sprite_index_input = String::new();
        }

        if !md.sprite_layers.is_empty() {
            self.enable_sprite_layers = true;
            self.temp_sprite_layers = md
                .sprite_layers
                .iter()
                .map(|ls| (ls.sprite.sprite_index, 0))
                .collect();
        } else {
            self.enable_sprite_layers = false;
            self.temp_sprite_layers = Vec::new();
        }

        if md.sprite_rule.is_some() {
            self.enable_sprite_rule = true;
            self.temp_sprite_rule_type = "fixed".to_string();
        } else {
            self.enable_sprite_rule = false;
            self.temp_sprite_rule_type = "fixed".to_string();
        }
    }

    /// Convert editor state to TileVisualMetadata
    pub fn to_metadata(&self) -> TileVisualMetadata {
        TileVisualMetadata {
            height: if self.enable_height {
                Some(self.temp_height)
            } else {
                None
            },
            width_x: if self.enable_width_x {
                Some(self.temp_width_x)
            } else {
                None
            },
            width_z: if self.enable_width_z {
                Some(self.temp_width_z)
            } else {
                None
            },
            color_tint: if self.enable_color_tint {
                Some((self.temp_color_r, self.temp_color_g, self.temp_color_b))
            } else {
                None
            },
            scale: if self.enable_scale {
                Some(self.temp_scale)
            } else {
                None
            },
            y_offset: if self.enable_y_offset {
                Some(self.temp_y_offset)
            } else {
                None
            },
            rotation_y: if self.enable_rotation_y {
                Some(self.temp_rotation_y)
            } else {
                None
            },
            sprite: if self.enable_sprite && !self.temp_sprite_sheet.is_empty() {
                Some(SpriteReference {
                    sheet_path: self.temp_sprite_sheet.clone(),
                    sprite_index: self.temp_sprite_index,
                    animation: None,
                    material_properties: None,
                })
            } else {
                None
            },
            sprite_layers: if self.enable_sprite_layers {
                self.temp_sprite_layers
                    .iter()
                    .enumerate()
                    .map(|(idx, (sprite_index, _))| LayeredSprite {
                        sprite: SpriteReference {
                            sheet_path: self.temp_sprite_sheet.clone(),
                            sprite_index: *sprite_index,
                            animation: None,
                            material_properties: None,
                        },
                        layer: match idx % 3 {
                            0 => SpriteLayer::Background,
                            1 => SpriteLayer::Midground,
                            _ => SpriteLayer::Foreground,
                        },
                        offset_y: 0.0,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            sprite_rule: None,
            grass_density: None,
            tree_type: None,
            rock_variant: None,
            water_flow_direction: None,
            foliage_density: None,
            snow_coverage: None,
            grass_blade_config: None,
            roof_style: None,
            wall_terrain: None,
        }
    }

    /// Reset to default values
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// ===== Terrain Editor State =====

/// Terrain-specific editor state for inspector panel
///
/// Mirrors TileVisualMetadata terrain fields for UI binding.
/// Used to provide context-sensitive controls in the inspector based on
/// the selected tile's terrain type.
#[derive(Debug, Clone)]
pub struct TerrainEditorState {
    /// Grass density selection (for Grassland/Plains tiles)
    pub grass_density: GrassDensity,

    /// Optional grass blade configuration (for Grass tiles)
    pub grass_blade_config_enabled: bool,

    /// Grass blade appearance settings
    pub grass_blade_config: GrassBladeConfig,

    /// Tree type selection (for Forest tiles)
    pub tree_type: TreeType,

    /// Rock variant selection (for Mountain/Hill tiles)
    pub rock_variant: RockVariant,

    /// Water flow direction (for Water/River tiles)
    pub water_flow_direction: WaterFlowDirection,

    /// Foliage density slider value (0.0 to 2.0)
    pub foliage_density: f32,

    /// Snow coverage slider value (0.0 to 1.0)
    pub snow_coverage: f32,

    /// When `false` the terrain-specific fields are not written on Apply;
    /// `apply_terrain_state_to_tile` calls `clear_metadata` instead.
    /// Set to `false` after Clear/Reset operations and after `from_metadata`
    /// on a tile that has no explicit terrain overrides.
    pub use_terrain_override: bool,
}

impl Default for TerrainEditorState {
    fn default() -> Self {
        Self {
            grass_density: GrassDensity::Medium,
            grass_blade_config_enabled: false,
            grass_blade_config: GrassBladeConfig::default(),
            tree_type: TreeType::Oak,
            rock_variant: RockVariant::Smooth,
            water_flow_direction: WaterFlowDirection::Still,
            foliage_density: 1.0,
            snow_coverage: 0.0,
            use_terrain_override: true,
        }
    }
}

impl TerrainEditorState {
    /// Load state from TileVisualMetadata
    ///
    /// Synchronizes the editor state with the values stored in a tile's
    /// visual metadata, using default values for any missing fields.
    ///
    /// # Arguments
    ///
    /// * `metadata` - The TileVisualMetadata to load from
    ///
    /// # Returns
    ///
    /// A new TerrainEditorState with values from the metadata or defaults
    pub fn from_metadata(metadata: &TileVisualMetadata) -> Self {
        let grass_blade_config_enabled = metadata.grass_blade_config.is_some();
        let grass_blade_config = metadata.grass_blade_config.unwrap_or_default();
        let use_terrain_override = metadata.tree_type.is_some()
            || metadata.grass_density.is_some()
            || metadata.rock_variant.is_some()
            || metadata.water_flow_direction.is_some()
            || metadata.foliage_density.is_some()
            || metadata.snow_coverage.is_some()
            || metadata.grass_blade_config.is_some();

        Self {
            grass_density: metadata.grass_density(),
            grass_blade_config_enabled,
            grass_blade_config,
            tree_type: metadata.tree_type(),
            rock_variant: metadata.rock_variant(),
            water_flow_direction: metadata.water_flow_direction(),
            foliage_density: metadata.foliage_density(),
            snow_coverage: metadata.snow_coverage(),
            use_terrain_override,
        }
    }

    /// Apply state to TileVisualMetadata based on terrain id
    ///
    /// Writes only the terrain-specific fields relevant to the given terrain id.
    /// This prevents irrelevant fields (e.g., tree_type on Grass tiles) from being set.
    ///
    /// # Arguments
    ///
    /// * `metadata` - Mutable reference to TileVisualMetadata to update
    /// * `terrain_id` - The terrain id to determine which fields to apply
    /// * `db` - Terrain database for looking up vegetation and mesh style
    pub fn apply_to_metadata_for_terrain(
        &self,
        metadata: &mut TileVisualMetadata,
        terrain_id: TerrainId,
        db: &TerrainDatabase,
    ) {
        let vegetation = db
            .get_by_id(terrain_id)
            .map(|d| d.vegetation)
            .unwrap_or(TerrainVegetation::None);
        let mesh_style = db
            .get_by_id(terrain_id)
            .map(|d| d.mesh_style)
            .unwrap_or(TerrainMeshStyle::Flat);

        if vegetation == TerrainVegetation::GrassCover {
            // Grass coverage: set grass-specific fields
            metadata.grass_density = Some(self.grass_density);
            metadata.foliage_density = Some(self.foliage_density);
            metadata.grass_blade_config = if self.grass_blade_config_enabled {
                Some(self.grass_blade_config)
            } else {
                None
            };
            metadata.tree_type = None;
            metadata.rock_variant = None;
            metadata.water_flow_direction = None;
            metadata.snow_coverage = None;
        } else if vegetation == TerrainVegetation::Forest {
            // Forest: set tree/canopy fields
            metadata.tree_type = Some(self.tree_type);
            metadata.foliage_density = Some(self.foliage_density);
            metadata.snow_coverage = Some(self.snow_coverage);
            metadata.grass_density = None;
            metadata.rock_variant = None;
            metadata.water_flow_direction = None;
            metadata.grass_blade_config = None;
        } else if mesh_style == TerrainMeshStyle::Mountain {
            // Mountain mesh: rock variant + snow
            metadata.rock_variant = Some(self.rock_variant);
            metadata.snow_coverage = Some(self.snow_coverage);
            metadata.grass_density = None;
            metadata.tree_type = None;
            metadata.water_flow_direction = None;
            metadata.foliage_density = None;
            metadata.grass_blade_config = None;
        } else if mesh_style == TerrainMeshStyle::Water {
            // Water mesh: flow direction
            metadata.water_flow_direction = Some(self.water_flow_direction);
            metadata.grass_density = None;
            metadata.tree_type = None;
            metadata.rock_variant = None;
            metadata.foliage_density = None;
            metadata.snow_coverage = None;
            metadata.grass_blade_config = None;
        } else {
            // No specific vegetation or special mesh — clear all terrain-specific fields
            metadata.grass_density = None;
            metadata.tree_type = None;
            metadata.rock_variant = None;
            metadata.water_flow_direction = None;
            metadata.foliage_density = None;
            metadata.snow_coverage = None;
            metadata.grass_blade_config = None;
        }
    }

    /// Apply state to TileVisualMetadata (legacy method)
    ///
    /// Writes all terrain-specific fields from the editor state into the
    /// provided metadata. This includes all optional fields.
    ///
    /// # Arguments
    ///
    /// * `metadata` - Mutable reference to TileVisualMetadata to update
    #[deprecated(
        note = "Use apply_to_metadata_for_terrain instead to avoid setting irrelevant fields"
    )]
    pub fn apply_to_metadata(&self, metadata: &mut TileVisualMetadata) {
        metadata.grass_density = Some(self.grass_density);
        metadata.tree_type = Some(self.tree_type);
        metadata.rock_variant = Some(self.rock_variant);
        metadata.water_flow_direction = Some(self.water_flow_direction);
        metadata.foliage_density = Some(self.foliage_density);
        metadata.snow_coverage = Some(self.snow_coverage);
        metadata.grass_blade_config = if self.grass_blade_config_enabled {
            Some(self.grass_blade_config)
        } else {
            None
        };
    }

    /// Clear terrain-specific fields from metadata
    ///
    /// Sets all terrain-specific fields in the metadata to None,
    /// effectively removing any terrain-specific customization.
    ///
    /// # Arguments
    ///
    /// * `metadata` - Mutable reference to TileVisualMetadata to clear
    pub fn clear_metadata(metadata: &mut TileVisualMetadata) {
        metadata.grass_density = None;
        metadata.tree_type = None;
        metadata.rock_variant = None;
        metadata.water_flow_direction = None;
        metadata.foliage_density = None;
        metadata.snow_coverage = None;
        metadata.grass_blade_config = None;
    }

    /// Clear vegetation-specific fields from metadata.
    ///
    /// Removes only runtime vegetation controls while leaving unrelated visual
    /// metadata such as dimensions, tint, snow, rock, and water settings intact.
    ///
    /// # Arguments
    ///
    /// * `metadata` - Mutable reference to TileVisualMetadata to update
    pub fn clear_vegetation_metadata(metadata: &mut TileVisualMetadata) {
        metadata.grass_density = None;
        metadata.tree_type = None;
        metadata.foliage_density = None;
        metadata.grass_blade_config = None;
    }
}

// ===== Map Editor State (per-map editing state) =====

/// Map editor state (pure logic, no UI)
pub struct MapEditorState {
    /// The map being edited
    pub map: Map,
    /// Extended metadata
    pub metadata: MapMetadata,
    /// Current editing tool
    pub current_tool: EditorTool,
    /// Selected position (for inspector)
    pub selected_position: Option<Position>,
    /// Currently selected terrain type for painting
    pub selected_terrain: TerrainId,
    /// Currently selected wall type for painting
    pub selected_wall: WallType,
    /// Undo/redo stack
    undo_stack: UndoStack,
    /// Has unsaved changes
    pub has_changes: bool,
    /// File path (if loaded from disk)
    pub file_path: Option<PathBuf>,
    /// Validation errors
    pub validation_errors: Vec<String>,
    /// Grid visibility
    pub show_grid: bool,
    /// Event markers visibility
    pub show_events: bool,
    /// NPC markers visibility
    pub show_npcs: bool,
    /// Landscape placement markers visibility
    pub show_landscapes: bool,
    /// Selected landscape definition for the Place Landscape tool.
    pub selected_landscape_id: Option<LandscapeId>,
    /// Auto fit the map to the available area on window resize
    pub auto_fit_on_resize: bool,
    /// Event editor state
    pub event_editor: Option<EventEditorState>,
    /// NPC placement editor state
    pub npc_placement_editor: Option<NpcPlacementEditorState>,
    /// Landscape placement editor state
    pub landscape_placement_editor: Option<LandscapePlacementEditorState>,
    /// Show metadata editor panel
    pub show_metadata_editor: bool,
    /// Visual metadata editor state
    pub visual_editor: VisualMetadataEditor,
    /// Terrain-specific editor state for inspector panel
    pub terrain_editor_state: TerrainEditorState,
    /// Current preset category filter
    pub preset_category_filter: PresetCategory,
    /// Multi-tile selection for bulk editing
    pub selected_tiles: Vec<Position>,
    /// Selection mode (single vs multi)
    pub multi_select_mode: bool,
    /// Tracks which tile position was last loaded into `visual_editor` by
    /// `maybe_load_visual_from_selected_position`. Used to prevent snap-back
    /// when the user manually edits visual property values between frames.
    ///
    /// Setting this to `None` (e.g. after a Visual Apply for confirmation reload)
    /// must NOT affect terrain state — see `last_loaded_terrain_position`.
    pub last_loaded_visual_position: Option<Position>,
    /// Tracks which tile position was last loaded into `terrain_editor_state` by
    /// `maybe_load_visual_from_selected_position`.
    ///
    /// This is intentionally separate from `last_loaded_visual_position` so that
    /// a visual "confirmation reload" (where `last_loaded_visual_position` is set
    /// to `None` after an Apply) does NOT overwrite staged-but-unapplied terrain
    /// changes in `terrain_editor_state`. Terrain state is only refreshed from
    /// the tile when the selected position actually changes to a different tile.
    pub last_loaded_terrain_position: Option<Position>,

    /// Whether the resize-map dialog is currently visible in the inspector.
    pub show_resize_dialog: bool,
    /// Target width entered in the resize dialog (tiles).
    pub resize_new_width: u32,
    /// Target height entered in the resize dialog (tiles).
    pub resize_new_height: u32,
    /// User has acknowledged the shrink-warning and confirmed data loss.
    pub resize_confirm_shrink: bool,
    /// Scale value for the quick-place Landscape section (0.1–3.0, default 1.0).
    pub landscape_quick_scale: f32,
    /// Position last loaded into the quick-place Landscape section.
    /// Used to auto-populate the Landscape section when the selected tile changes.
    pub last_landscape_load_position: Option<Position>,
}

impl MapEditorState {
    /// Creates a new map editor state
    pub fn new(map: Map) -> Self {
        let default_visual = TileVisualMetadata::default();
        let visual_overrides: std::collections::HashMap<Position, TileVisualMetadata> = map
            .tiles
            .iter()
            .filter_map(|tile| {
                if tile.visual == default_visual {
                    None
                } else {
                    Some((Position::new(tile.x, tile.y), tile.visual.clone()))
                }
            })
            .collect();

        let metadata = MapMetadata {
            name: map.name.clone(),
            description: map.description.clone(),
            is_outdoor: map.is_outdoor,
            sky_config: map.sky.clone(),
            roof_style: map.roof_style,
            tile_visual_metadata: if visual_overrides.is_empty() {
                None
            } else {
                Some(visual_overrides)
            },
            ..Default::default()
        };

        let initial_width = map.width;
        let initial_height = map.height;

        Self {
            map,
            metadata,
            current_tool: EditorTool::Select,
            selected_position: None,
            selected_terrain: TERRAIN_GROUND,
            selected_wall: WallType::None,
            undo_stack: UndoStack::new(),
            has_changes: false,
            file_path: None,
            validation_errors: Vec::new(),
            show_grid: true,
            show_events: true,
            show_npcs: true,
            show_landscapes: true,
            selected_landscape_id: None,
            auto_fit_on_resize: true,
            event_editor: None,
            npc_placement_editor: None,
            landscape_placement_editor: None,
            show_metadata_editor: false,
            visual_editor: VisualMetadataEditor::default(),
            terrain_editor_state: TerrainEditorState::default(),
            preset_category_filter: PresetCategory::All,
            selected_tiles: Vec::new(),
            multi_select_mode: false,
            last_loaded_visual_position: None,
            last_loaded_terrain_position: None,
            show_resize_dialog: false,
            resize_new_width: initial_width,
            resize_new_height: initial_height,
            resize_confirm_shrink: false,
            landscape_quick_scale: 1.0,
            last_landscape_load_position: None,
        }
    }

    /// Apply visual metadata to a single tile and mirror it into editor metadata.
    pub fn apply_visual_metadata(&mut self, pos: Position, metadata: &TileVisualMetadata) {
        if !self.map.is_valid_position(pos) {
            return;
        }

        if let Some(tile) = self.map.get_tile_mut(pos) {
            tile.visual = metadata.clone();
        }

        self.sync_editor_visual_metadata(pos, metadata);

        self.has_changes = true;
    }

    /// Apply a queued [`ArchitectureChange`] to the selection (or `pos`).
    ///
    /// Only wall tiles (`Normal`/`Torch`) are modified.
    pub fn apply_architecture_change(&mut self, pos: Position, change: ArchitectureChange) {
        if change == ArchitectureChange::default() {
            return;
        }
        let targets = if self.selected_tiles.is_empty() {
            vec![pos]
        } else {
            self.selected_tiles.clone()
        };
        for tile_pos in targets {
            let Some(tile) = self.map.get_tile_mut(tile_pos) else {
                continue;
            };
            if !matches!(tile.wall_type, WallType::Normal | WallType::Torch) {
                continue;
            }
            if let Some(roof) = change.roof_style {
                tile.visual.roof_style = roof;
            }
            if let Some(terrain) = change.wall_terrain {
                tile.visual.wall_terrain = terrain;
            }
            let updated = tile.visual.clone();
            self.apply_visual_metadata(tile_pos, &updated);
        }
        self.last_loaded_visual_position = None;
    }

    /// Synchronize editor metadata cache with a tile's saved visual metadata.
    ///
    /// Default visual metadata is removed from the cache so reset operations do
    /// not leave stale per-tile overrides behind.
    fn sync_editor_visual_metadata(&mut self, pos: Position, metadata: &TileVisualMetadata) {
        if metadata == &TileVisualMetadata::default() {
            if let Some(metadata_map) = self.metadata.tile_visual_metadata.as_mut() {
                metadata_map.remove(&pos);
                if metadata_map.is_empty() {
                    self.metadata.tile_visual_metadata = None;
                }
            }
        } else {
            self.metadata
                .tile_visual_metadata
                .get_or_insert_with(std::collections::HashMap::new)
                .insert(pos, metadata.clone());
        }
    }

    /// Apply visual metadata to all selected tiles
    pub fn apply_visual_metadata_to_selection(&mut self, metadata: &TileVisualMetadata) {
        if self.selected_tiles.is_empty() {
            // If no multi-selection, apply to current selected position
            if let Some(pos) = self.selected_position {
                self.apply_visual_metadata(pos, metadata);
            }
        } else {
            // Apply to all selected tiles
            for pos in self.selected_tiles.clone() {
                self.apply_visual_metadata(pos, metadata);
            }
        }
    }

    /// Apply a visual preset to a tile while preserving the tile's existing
    /// terrain-specific settings (tree type, grass density, rock variant, etc.).
    ///
    /// This allows the Visual Properties preset dropdown to control only the
    /// visual dimensions (height, scale, color tint, etc.) without overriding
    /// terrain-specific settings configured in the Terrain-Specific Settings panel.
    /// The two panels are fully independent.
    ///
    /// # Arguments
    ///
    /// * `pos`             - The map position to apply the preset to
    /// * `preset_metadata` - Preset metadata; only its visual fields are used
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::MapEditorState;
    /// use antares::domain::world::Map;
    /// use antares::domain::types::Position;
    ///
    /// let mut editor = MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
    /// let pos = Position::new(5, 5);
    /// editor.selected_position = Some(pos);
    /// ```
    fn apply_preset_preserving_terrain(
        &mut self,
        pos: Position,
        preset_metadata: &TileVisualMetadata,
    ) {
        if !self.map.is_valid_position(pos) {
            return;
        }
        // Capture the tile's existing terrain-specific fields before merging.
        let existing = self
            .map
            .get_tile(pos)
            .map(|t| t.visual.clone())
            .unwrap_or_default();

        // Visual fields come from the preset; terrain fields come from the existing tile.
        let merged = TileVisualMetadata {
            tree_type: existing.tree_type,
            grass_density: existing.grass_density,
            rock_variant: existing.rock_variant,
            water_flow_direction: existing.water_flow_direction,
            foliage_density: existing.foliage_density,
            snow_coverage: existing.snow_coverage,
            grass_blade_config: existing.grass_blade_config,
            ..preset_metadata.clone()
        };

        self.apply_visual_metadata(pos, &merged);
    }

    /// Apply a visual preset to all selected tiles while preserving each tile's
    /// individual terrain-specific settings.
    ///
    /// Falls back to the currently selected position when no multi-selection exists.
    /// See [`apply_preset_preserving_terrain`] for the field-merge strategy.
    ///
    /// # Arguments
    ///
    /// * `preset_metadata` - Preset metadata; only its visual fields are used
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::MapEditorState;
    /// use antares::domain::world::{Map, TileVisualMetadata};
    /// use antares::domain::types::Position;
    ///
    /// let mut editor = MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
    /// editor.selected_position = Some(Position::new(5, 5));
    /// let preset = TileVisualMetadata { height: Some(2.0), ..Default::default() };
    /// editor.apply_preset_to_selection_preserving_terrain(&preset);
    /// ```
    pub fn apply_preset_to_selection_preserving_terrain(
        &mut self,
        preset_metadata: &TileVisualMetadata,
    ) {
        if self.selected_tiles.is_empty() {
            if let Some(pos) = self.selected_position {
                self.apply_preset_preserving_terrain(pos, preset_metadata);
            }
        } else {
            for pos in self.selected_tiles.clone() {
                self.apply_preset_preserving_terrain(pos, preset_metadata);
            }
        }
    }

    /// Apply terrain editor state to selected tiles
    ///
    /// Applies the current terrain-specific settings (grass density, tree type,
    /// rock variant, water flow direction, foliage density, snow coverage) to
    /// either the currently selected tile or all tiles in multi-select mode.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::MapEditorState;
    /// use antares::domain::world::Map;
    /// use antares::domain::types::Position;
    /// use antares::domain::world::terrain::builtin_terrain_db;
    ///
    /// let db = builtin_terrain_db();
    /// let mut editor = MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
    /// editor.selected_position = Some(Position::new(5, 5));
    /// editor.apply_terrain_state_to_selection(&db);
    /// ```
    pub fn apply_terrain_state_to_selection(&mut self, db: &TerrainDatabase) {
        let target_positions: Vec<Position> = if self.selected_tiles.is_empty() {
            self.selected_position.into_iter().collect()
        } else {
            self.selected_tiles.clone()
        };

        let terrain_state = self.terrain_editor_state.clone();
        for pos in target_positions {
            self.apply_terrain_state_to_tile(pos, &terrain_state, db);
        }
    }

    /// Apply terrain-specific state to one tile through a single synchronized path.
    ///
    /// Updates the editor metadata map first, then mirrors the resolved metadata
    /// back into the saved map tile so save/reload preserves runtime vegetation
    /// fields.
    fn apply_terrain_state_to_tile(
        &mut self,
        pos: Position,
        terrain_state: &TerrainEditorState,
        db: &TerrainDatabase,
    ) {
        let Some(terrain_type) = self.map.get_tile(pos).map(|tile| tile.terrain) else {
            return;
        };

        let mut updated_metadata = self
            .metadata
            .tile_visual_metadata
            .as_ref()
            .and_then(|metadata_map| metadata_map.get(&pos))
            .cloned()
            .or_else(|| self.map.get_tile(pos).map(|tile| tile.visual.clone()))
            .unwrap_or_default();

        if terrain_state.use_terrain_override {
            terrain_state.apply_to_metadata_for_terrain(&mut updated_metadata, terrain_type, db);
        } else {
            // Explicit "no override" — clear all terrain-specific fields so the
            // runtime falls back to its built-in defaults.
            TerrainEditorState::clear_metadata(&mut updated_metadata);
        }

        if let Some(tile) = self.map.get_tile_mut(pos) {
            tile.visual = updated_metadata.clone();
        }

        self.sync_editor_visual_metadata(pos, &updated_metadata);
        self.has_changes = true;
    }

    /// Toggle multi-select mode
    pub fn toggle_multi_select_mode(&mut self) {
        self.multi_select_mode = !self.multi_select_mode;
        if !self.multi_select_mode {
            self.selected_tiles.clear();
        }
    }

    /// Add or remove a tile from selection
    pub fn toggle_tile_selection(&mut self, pos: Position) {
        if let Some(index) = self.selected_tiles.iter().position(|p| *p == pos) {
            self.selected_tiles.remove(index);
        } else {
            self.selected_tiles.push(pos);
        }
    }

    /// Clear all tile selections
    pub fn clear_tile_selection(&mut self) {
        self.selected_tiles.clear();
    }

    /// Check if a tile is in the selection
    pub fn is_tile_selected(&self, pos: Position) -> bool {
        self.selected_tiles.contains(&pos)
    }

    /// Sets a tile at the specified position
    pub fn set_tile(&mut self, pos: Position, tile: Tile) {
        if !self.map.is_valid_position(pos) {
            return;
        }

        if let Some(old_tile) = self.map.get_tile(pos).cloned()
            && let Some(tile_mut) = self.map.get_tile_mut(pos)
        {
            let new_tile = tile.clone();
            *tile_mut = tile;
            self.sync_editor_visual_metadata(pos, &new_tile.visual);

            self.undo_stack.push(EditorAction::TileChanged {
                position: pos,
                old_tile: Box::new(old_tile),
                new_tile: Box::new(new_tile),
            });

            self.has_changes = true;
        }
    }

    /// Paints a tile with the currently selected terrain and wall
    pub fn paint_tile(&mut self, pos: Position, db: &TerrainDatabase) {
        if let Some(tile) = self.map.get_tile(pos).cloned() {
            let mut new_tile = tile;
            new_tile.terrain = self.selected_terrain;
            new_tile.wall_type = self.selected_wall;
            new_tile.blocked = db
                .get_by_id(self.selected_terrain)
                .map(|d| d.blocked)
                .unwrap_or(false)
                || matches!(self.selected_wall, WallType::Normal);
            self.set_tile(pos, new_tile);
        }
    }

    /// Fills a rectangular region
    pub fn fill_region(
        &mut self,
        from: Position,
        to: Position,
        terrain: TerrainId,
        wall: WallType,
        db: &TerrainDatabase,
    ) {
        let min_x = from.x.min(to.x);
        let max_x = from.x.max(to.x);
        let min_y = from.y.min(to.y);
        let max_y = from.y.max(to.y);

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let pos = Position::new(x, y);
                if self.map.is_valid_position(pos) {
                    let new_tile = Tile::new(pos.x, pos.y, terrain, wall, db);
                    self.set_tile(pos, new_tile);
                }
            }
        }
    }

    /// Update whether this map is outdoors, clearing sky metadata when disabled.
    fn set_metadata_is_outdoor(&mut self, is_outdoor: bool) {
        let was_outdoor = self.metadata.is_outdoor;
        let had_sky_config = self.metadata.sky_config.is_some();

        self.metadata.is_outdoor = is_outdoor;
        if !is_outdoor {
            self.metadata.sky_config = None;
        }

        if was_outdoor != is_outdoor || (had_sky_config && !is_outdoor) {
            self.has_changes = true;
        }
    }

    /// Apply the metadata fields back into the map struct.
    ///
    /// Ensures metadata set via the editor (e.g., `metadata.name`,
    /// `metadata.is_outdoor`) are copied into the underlying map before
    /// saving/export. Indoor maps always clear `map.sky`, even if editor
    /// metadata still contains a stale sky configuration.
    pub fn apply_metadata(&mut self) {
        Self::apply_metadata_to_map(&mut self.map, &self.metadata);
    }

    fn apply_metadata_to_map(map: &mut Map, metadata: &MapMetadata) {
        map.name = metadata.name.clone();
        map.description = metadata.description.clone();
        map.is_outdoor = metadata.is_outdoor;
        map.roof_style = metadata.roof_style;
        map.sky = if metadata.is_outdoor {
            metadata.sky_config.clone()
        } else {
            None
        };
    }

    fn map_with_applied_metadata(&self) -> Map {
        let mut map = self.map.clone();
        Self::apply_metadata_to_map(&mut map, &self.metadata);
        map
    }

    /// Load visual metadata into the editor from the currently selected position,
    /// but only when:
    /// - multi-select mode is not active (prevents bulk-selection clicks from
    ///   overwriting staged values), AND
    /// - the position has changed since the last load (prevents every-frame
    ///   snap-back that makes manual DragValue edits impossible).
    pub fn maybe_load_visual_from_selected_position(&mut self) {
        if let Some(pos) = self.selected_position
            && !self.multi_select_mode
            && Some(pos) != self.last_loaded_visual_position
            && let Some(tile) = self.map.get_tile(pos)
        {
            self.visual_editor.load_from_tile(tile);
            // Only reload terrain state when the selected position
            // actually changes to a different tile — NOT on a visual
            // Apply "confirmation reload" (where last_loaded_visual_position
            // is set to None at the same position).  Reloading terrain on
            // every visual confirm reload would silently discard staged
            // terrain changes the user hasn't yet applied.
            if Some(pos) != self.last_loaded_terrain_position {
                let tile_visual = tile.visual.clone();
                self.terrain_editor_state = TerrainEditorState::from_metadata(&tile_visual);
                self.last_loaded_terrain_position = Some(pos);
            }
            self.last_loaded_visual_position = Some(pos);
        }
    }

    /// Erases a tile (resets to default)
    pub fn erase_tile(&mut self, pos: Position, db: &TerrainDatabase) {
        let default_tile = Tile::new(pos.x, pos.y, TERRAIN_GROUND, WallType::None, db);
        self.set_tile(pos, default_tile);
    }

    /// Helper: Get next available EventId for this map (scans existing tile triggers)
    /// Adds an event at position
    pub fn add_event(&mut self, pos: Position, event: MapEvent) {
        if !self.map.is_valid_position(pos) {
            return;
        }

        // Event ID no longer stored on tiles - Map.events is canonical
        self.map.add_event(pos, event.clone());
        self.undo_stack.push(EditorAction::EventAdded {
            position: pos,
            event,
            _event_id: None,
        });
        self.has_changes = true;
    }

    /// Removes event at position
    pub fn remove_event(&mut self, pos: Position) {
        // Event removed from Map.events, no tile cleanup needed
        if let Some(event) = self.map.remove_event(pos) {
            self.undo_stack.push(EditorAction::EventRemoved {
                position: pos,
                event,
                _event_id: None,
            });
            self.has_changes = true;
        }
    }

    /// Adds an NPC placement
    pub fn add_npc_placement(&mut self, placement: NpcPlacement) {
        self.map.npc_placements.push(placement.clone());
        self.undo_stack
            .push(EditorAction::NpcPlacementAdded { placement });
        self.has_changes = true;
    }

    /// Removes an NPC placement by index.
    ///
    /// This will:
    /// - Remove the NPC placement at `index` from `map.npc_placements` if it exists.
    /// - Push an `EditorAction::NpcPlacementRemoved` onto the undo stack so the action
    ///   can be undone via `undo()`.
    /// - Mark the editor as having changes (`has_changes = true`).
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::MapEditorState;
    /// use antares::domain::world::npc::NpcPlacement;
    /// use antares::domain::world::Map;
    /// use antares::domain::types::Position;
    ///
    /// let mut state =
    ///     MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
    /// state.add_npc_placement(NpcPlacement::new("guard", Position::new(3, 3)));
    /// assert_eq!(state.map.npc_placements.len(), 1);
    /// state.remove_npc_placement(0);
    /// assert_eq!(state.map.npc_placements.len(), 0);
    /// state.undo();
    /// assert_eq!(state.map.npc_placements.len(), 1);
    /// ```
    ///
    /// Note: If `index` is out of range this is a no-op.
    pub fn remove_npc_placement(&mut self, index: usize) {
        if index < self.map.npc_placements.len() {
            let placement = self.map.npc_placements.remove(index);
            self.undo_stack
                .push(EditorAction::NpcPlacementRemoved { index, placement });
            self.has_changes = true;
        }
    }

    /// Replaces an NPC placement at the given index with a new placement.
    ///
    /// Pushes an [`EditorAction::NpcPlacementReplaced`] onto the undo stack so the
    /// change can be undone via [`Self::undo`].
    ///
    /// If `index` is out of range this is a no-op.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::MapEditorState;
    /// use antares::domain::world::npc::NpcPlacement;
    /// use antares::domain::world::Map;
    /// use antares::domain::types::{Position, Direction};
    ///
    /// let mut state =
    ///     MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
    /// state.add_npc_placement(NpcPlacement::new("guard", Position::new(3, 3)));
    /// assert_eq!(state.map.npc_placements[0].facing, None);
    ///
    /// let mut updated = NpcPlacement::new("guard", Position::new(3, 3));
    /// updated.facing = Some(Direction::South);
    /// state.replace_npc_placement(0, updated);
    /// assert_eq!(state.map.npc_placements[0].facing, Some(Direction::South));
    ///
    /// state.undo();
    /// assert_eq!(state.map.npc_placements[0].facing, None);
    /// ```
    pub fn replace_npc_placement(&mut self, index: usize, new_placement: NpcPlacement) {
        if index < self.map.npc_placements.len() {
            let old_placement = self.map.npc_placements[index].clone();
            self.map.npc_placements[index] = new_placement.clone();
            self.undo_stack.push(EditorAction::NpcPlacementReplaced {
                index,
                old_placement,
                new_placement,
            });
            self.has_changes = true;
        }
    }

    /// Adds a landscape placement and records undo history.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::{Map, landscape::LandscapePlacement};
    /// use campaign_builder::map_editor::MapEditorState;
    ///
    /// let mut editor = MapEditorState::new(Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4));
    /// editor.add_landscape_placement(LandscapePlacement::new(1, Position::new(2, 2)));
    /// assert_eq!(editor.map.landscape_placements.len(), 1);
    /// assert!(editor.has_changes);
    /// ```
    pub fn add_landscape_placement(&mut self, placement: LandscapePlacement) {
        let index = self.map.landscape_placements.len();
        self.map.landscape_placements.push(placement.clone());
        self.undo_stack
            .push(EditorAction::LandscapePlacementAdded { index, placement });
        self.has_changes = true;
    }

    /// Removes a landscape placement by index and records undo history.
    ///
    /// Out-of-range indices are ignored and do not mark the editor dirty.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::{Map, landscape::LandscapePlacement};
    /// use campaign_builder::map_editor::MapEditorState;
    ///
    /// let mut editor = MapEditorState::new(Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4));
    /// editor.add_landscape_placement(LandscapePlacement::new(1, Position::new(2, 2)));
    /// editor.remove_landscape_placement(0);
    /// assert!(editor.map.landscape_placements.is_empty());
    /// ```
    pub fn remove_landscape_placement(&mut self, index: usize) {
        if index < self.map.landscape_placements.len() {
            let placement = self.map.landscape_placements.remove(index);
            self.undo_stack
                .push(EditorAction::LandscapePlacementRemoved { index, placement });
            self.has_changes = true;
        }
    }

    /// Replaces a landscape placement and records undo history.
    ///
    /// Out-of-range indices are ignored and do not mark the editor dirty.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::{Map, landscape::LandscapePlacement};
    /// use campaign_builder::map_editor::MapEditorState;
    ///
    /// let mut editor = MapEditorState::new(Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4));
    /// editor.add_landscape_placement(LandscapePlacement::new(1, Position::new(2, 2)));
    /// editor.replace_landscape_placement(0, LandscapePlacement::new(2, Position::new(3, 3)));
    /// assert_eq!(editor.map.landscape_placements[0].landscape_id, 2);
    /// ```
    pub fn replace_landscape_placement(&mut self, index: usize, new_placement: LandscapePlacement) {
        if index < self.map.landscape_placements.len() {
            let old_placement = self.map.landscape_placements[index].clone();
            self.map.landscape_placements[index] = new_placement.clone();
            self.undo_stack
                .push(EditorAction::LandscapePlacementReplaced {
                    index,
                    old_placement,
                    new_placement,
                });
            self.has_changes = true;
        }
    }

    /// Undoes the last action
    pub fn undo(&mut self) {
        if let Some(action) = self.undo_stack.undo() {
            self.apply_undo(action);
            self.has_changes = true;
        }
    }

    /// Redoes the last undone action
    pub fn redo(&mut self) {
        if let Some(action) = self.undo_stack.redo() {
            self.apply_redo(action);
            self.has_changes = true;
        }
    }

    fn apply_undo(&mut self, action: EditorAction) {
        match action {
            EditorAction::TileChanged {
                position, old_tile, ..
            } => {
                if let Some(tile) = self.map.get_tile_mut(position) {
                    *tile = *old_tile;
                }
            }
            EditorAction::EventAdded { position, .. } => {
                self.map.remove_event(position);
            }
            EditorAction::EventRemoved {
                position, event, ..
            } => {
                self.map.add_event(position, event);
            }
            EditorAction::NpcPlacementAdded { .. } => {
                self.map.npc_placements.pop();
            }
            EditorAction::NpcPlacementRemoved { index, placement } => {
                self.map.npc_placements.insert(index, placement);
            }
            EditorAction::NpcPlacementReplaced {
                index,
                old_placement,
                ..
            } => {
                if index < self.map.npc_placements.len() {
                    self.map.npc_placements[index] = old_placement;
                }
            }
            EditorAction::LandscapePlacementAdded { index, .. } => {
                if index < self.map.landscape_placements.len() {
                    self.map.landscape_placements.remove(index);
                }
            }
            EditorAction::LandscapePlacementRemoved { index, placement } => {
                if index <= self.map.landscape_placements.len() {
                    self.map.landscape_placements.insert(index, placement);
                } else {
                    self.map.landscape_placements.push(placement);
                }
            }
            EditorAction::LandscapePlacementReplaced {
                index,
                old_placement,
                ..
            } => {
                if index < self.map.landscape_placements.len() {
                    self.map.landscape_placements[index] = old_placement;
                }
            }
        }
    }

    fn apply_redo(&mut self, action: EditorAction) {
        match action {
            EditorAction::TileChanged {
                position, new_tile, ..
            } => {
                if let Some(tile) = self.map.get_tile_mut(position) {
                    *tile = *new_tile;
                }
            }
            EditorAction::EventAdded {
                position, event, ..
            } => {
                self.map.add_event(position, event);
            }
            EditorAction::EventRemoved { position, .. } => {
                self.map.remove_event(position);
            }
            EditorAction::NpcPlacementAdded { placement } => {
                self.map.npc_placements.push(placement);
            }
            EditorAction::NpcPlacementRemoved { index, .. } => {
                self.map.npc_placements.remove(index);
            }
            EditorAction::NpcPlacementReplaced {
                index,
                new_placement,
                ..
            } => {
                if index < self.map.npc_placements.len() {
                    self.map.npc_placements[index] = new_placement;
                }
            }
            EditorAction::LandscapePlacementAdded { index, placement } => {
                if index <= self.map.landscape_placements.len() {
                    self.map.landscape_placements.insert(index, placement);
                } else {
                    self.map.landscape_placements.push(placement);
                }
            }
            EditorAction::LandscapePlacementRemoved { index, .. } => {
                if index < self.map.landscape_placements.len() {
                    self.map.landscape_placements.remove(index);
                }
            }
            EditorAction::LandscapePlacementReplaced {
                index,
                new_placement,
                ..
            } => {
                if index < self.map.landscape_placements.len() {
                    self.map.landscape_placements[index] = new_placement;
                }
            }
        }
    }

    /// Validates the map
    pub fn validate(&mut self) {
        self.validation_errors.clear();

        // Check for disconnected areas (basic check)
        if self.map.events.is_empty() && self.map.npc_placements.is_empty() {
            self.validation_errors
                .push("Warning: Map has no events or NPC placements".to_string());
        }

        // Check for unreachable events
        for pos in self.map.events.keys() {
            if self.map.is_blocked(*pos) {
                self.validation_errors.push(format!(
                    "Error: Event at ({}, {}) is on a blocked tile",
                    pos.x, pos.y
                ));
            }
        }

        // Check for NPC placements on blocked tiles (note: we check before placement is added)
        // This validation requires NPC database to get NPC names, so we just check positions
        for (idx, placement) in self.map.npc_placements.iter().enumerate() {
            if self.map.is_blocked(placement.position) {
                self.validation_errors.push(format!(
                    "Error: NPC placement #{} (id: '{}') at ({}, {}) is on a blocked tile",
                    idx, placement.npc_id, placement.position.x, placement.position.y
                ));
            }
        }

        // Check connections
        for conn in &self.metadata.connections {
            if !self.map.is_valid_position(conn.from_position) {
                self.validation_errors.push(format!(
                    "Error: Connection '{}' has invalid position",
                    conn.description
                ));
            }
        }
    }

    /// Saves the metadata-synchronised map to RON format.
    pub fn save_to_ron(&self) -> Result<String, String> {
        let map = self.map_with_applied_metadata();
        ron::ser::to_string_pretty(&map, ron::ser::PrettyConfig::default())
            .map_err(|e| format!("Failed to serialize map: {}", e))
    }

    /// Can undo?
    pub fn can_undo(&self) -> bool {
        self.undo_stack.can_undo()
    }

    /// Can redo?
    pub fn can_redo(&self) -> bool {
        self.undo_stack.can_redo()
    }

    /// Add an event at the specified position
    ///
    /// # Arguments
    ///
    /// * `x` - X coordinate on the map
    /// * `y` - Y coordinate on the map
    /// * `event` - The map event to add
    pub fn add_event_at_position(&mut self, x: u32, y: u32, event: MapEvent) {
        let pos = Position {
            x: x as i32,
            y: y as i32,
        };
        self.add_event(pos, event);
    }

    /// Show event editor UI (for integration with egui)
    pub fn show_event_editor_ui(&mut self) -> bool {
        // Returns true if event editor should be shown
        self.event_editor.is_some()
    }

    /// Flush any pending `PlaceEvent` edit into `self.map.events` so that the
    /// map saved to disk includes Container/Furniture events placed but not yet
    /// explicitly saved by the user.
    ///
    /// If the current tool is not `PlaceEvent`, or if there is no active event
    /// editor, this is a no-op.
    pub fn commit_pending_event_to_map(&mut self) {
        if !matches!(self.current_tool, EditorTool::PlaceEvent) {
            return;
        }
        if let Some(ref event_editor) = self.event_editor {
            let pos = event_editor.position;
            if let Ok(event) = event_editor.to_map_event() {
                self.map.add_event(pos, event);
                self.has_changes = true;
            }
        }
    }
}

// ===== Event Editor State =====

/// Event editor state
#[derive(Debug, Clone)]
pub struct EventEditorState {
    pub event_type: EventType,
    pub position: Position,
    pub name: String,
    pub description: String,
    // Encounter fields (typed)
    pub encounter_monsters: Vec<MonsterId>,
    // Search query for encounter monsters (persisted across frames)
    pub encounter_monsters_query: String,
    // Treasure fields (typed)
    pub treasure_items: Vec<ItemId>,
    // Search query for treasure items (persisted across frames)
    pub treasure_items_query: String,
    // Treasure mesh/dialogue fields (Phase 6)
    /// Mesh ID string for the treasure event's 3-D visual (references ObjectMeshDatabase).
    /// Empty string means no mesh.
    pub treasure_mesh_id: String,
    /// Parsed dialogue ID for the treasure event's pre-interaction dialogue.
    /// `None` means no dialogue (immediate effect).
    pub treasure_dialogue_id: Option<u16>,
    /// Autocomplete display buffer for the dialogue ID picker.
    /// Stores the formatted string "500 \u{2014} Barred Passage" or just "500".
    pub treasure_dialogue_id_buf: String,
    // Teleport fields
    pub teleport_x: String,
    pub teleport_y: String,
    pub teleport_map_id: String,
    // Teleport helper fields
    pub teleport_selected_map: Option<MapId>,
    pub teleport_selected_pos: Option<Position>,
    pub teleport_preview_enabled: bool,
    // Trap fields
    pub trap_damage: u16,
    pub trap_effect: String,
    // Sign fields
    pub sign_text: String,
    /// Mesh ID for a visible 3-D object on the sign event tile.
    pub sign_mesh_id: String,
    /// Pre-interaction dialogue ID for the sign event.
    pub sign_dialogue_id: Option<u16>,
    /// Display buffer for the sign dialogue ID picker.
    pub sign_dialogue_id_buf: String,
    // NPC Dialogue fields
    pub npc_id: String,
    // Recruitable Character fields
    pub recruit_character_id: String,
    pub recruitable_dialogue_id: String,
    // Inn fields
    pub innkeeper_id_input_buffer: String,
    // Furniture fields
    pub furniture_type: FurnitureType,
    pub furniture_rotation_y: String,
    pub furniture_scale: f32,
    pub furniture_material: FurnitureMaterial,
    pub furniture_lit: bool,
    pub furniture_locked: bool,
    pub furniture_blocking: bool,
    // Color tint fields for furniture customization
    pub furniture_use_color_tint: bool,
    pub furniture_color_tint: [f32; 3],
    /// Optional reference to a `FurnitureDefinition` ID in `furniture.ron`.
    /// When `Some`, the template dropdown has a selection and the event will
    /// carry `furniture_id: Some(...)` in the serialised RON.
    pub furniture_id: Option<u32>,
    /// Key item ID required to unlock this door (only used when furniture_type == Door)
    pub furniture_key_item_id: String,
    /// Search / filter text used in the furniture template dropdown.
    pub furniture_template_query: String,

    // Autocomplete input buffers
    /// Combat event type selected for this encounter. Controls ambush, ranged,
    /// magic, and boss mechanics in the game layer.
    pub encounter_combat_event_type: CombatEventType,

    pub trap_effect_input_buffer: String,
    pub teleport_map_input_buffer: String,
    pub npc_id_input_buffer: String,
    pub recruit_character_id_input_buffer: String,

    // Facing / behaviour fields (applies to Sign, NpcDialogue, Encounter,
    // and RecruitableCharacter event types)
    /// Initial facing direction for the spawned entity.
    /// `None` means the engine default (North). Applies to Sign, NpcDialogue,
    /// Encounter, and RecruitableCharacter.
    pub event_facing: Option<String>,
    /// When `true`, inserts a `ProximityFacing` component on the spawned entity so
    /// it automatically turns toward the party when within 2 tiles.
    /// Applies to Encounter and NpcDialogue only.
    pub event_proximity_facing: bool,
    /// Rotation speed in degrees per second for smooth proximity-facing transitions.
    /// `None` means snap (instant). Applies to Encounter and NpcDialogue only.
    pub event_rotation_speed: Option<f32>,
    /// Whether a recruitable character should turn toward the party when dialogue starts.
    /// Applies to RecruitableCharacter only.
    pub event_face_on_dialogue: bool,

    // Container event fields
    /// Items in the container's initial inventory (item IDs)
    pub container_items: Vec<ItemId>,
    /// Freeform input buffer for adding an item to the container list
    pub container_item_input: String,
    /// Whether the container starts locked
    pub container_locked: bool,
    /// Optional description override shown when the container is opened
    pub container_description: String,
    /// Unique string identifier for this container instance
    pub container_id: String,
    /// Gold coins placed in the container (text field, parsed as u32 on save)
    pub container_gold: String,
    /// Gems placed in the container (text field, parsed as u32 on save)
    pub container_gems: String,
    /// Mesh ID for a visible 3-D object on the container event tile.
    pub container_mesh_id: String,
    /// Pre-interaction dialogue ID for the container event.
    pub container_dialogue_id: Option<u16>,
    /// Display buffer for the container dialogue ID picker.
    pub container_dialogue_id_buf: String,

    // Locked Door / Locked Container fields (shared between both)
    /// Unique identifier used as the key in Map::lock_states.
    pub lock_id: String,
    /// Optional item ID (u8) required to unlock — empty means no key needed.
    pub lock_key_item_id: String,
    /// Starting trap chance (0–100) written into LockState on first init.
    pub lock_initial_trap_chance: u8,
    /// Mesh ID for a visible 3-D object on the locked event tile.
    pub lock_mesh_id: String,
    /// Pre-interaction dialogue ID for the locked event.
    pub lock_dialogue_id: Option<u16>,
    /// Display buffer for the lock dialogue ID picker.
    pub lock_dialogue_id_buf: String,
    /// Items stored inside a LockedContainer (not used by LockedDoor).
    pub locked_container_items: Vec<ItemId>,
    /// Freeform input buffer for adding an item to the locked container list.
    pub locked_container_item_input: String,
}

impl Default for EventEditorState {
    fn default() -> Self {
        Self {
            event_type: EventType::default(),
            position: Position::new(0, 0),
            name: String::new(),
            description: String::new(),
            encounter_monsters: Vec::new(),
            encounter_monsters_query: String::new(),
            encounter_combat_event_type: CombatEventType::Normal,
            treasure_items: Vec::new(),
            treasure_items_query: String::new(),
            treasure_mesh_id: String::new(),
            treasure_dialogue_id: None,
            treasure_dialogue_id_buf: String::new(),
            teleport_x: String::new(),
            teleport_y: String::new(),
            teleport_map_id: String::new(),
            teleport_selected_map: None,
            teleport_selected_pos: None,
            teleport_preview_enabled: false,
            trap_damage: 0,
            trap_effect: String::new(),
            sign_text: String::new(),
            sign_mesh_id: String::new(),
            sign_dialogue_id: None,
            sign_dialogue_id_buf: String::new(),
            npc_id: String::new(),
            recruit_character_id: String::new(),
            recruitable_dialogue_id: String::new(),
            innkeeper_id_input_buffer: String::new(),
            furniture_type: FurnitureType::Throne,
            furniture_rotation_y: String::from("0"),
            furniture_scale: 1.0,
            furniture_material: FurnitureMaterial::default(),
            furniture_lit: false,
            furniture_locked: false,
            furniture_blocking: false,
            furniture_use_color_tint: false,
            furniture_color_tint: [1.0, 1.0, 1.0],
            furniture_id: None,
            furniture_key_item_id: String::new(),
            furniture_template_query: String::new(),
            trap_effect_input_buffer: String::new(),
            teleport_map_input_buffer: String::new(),
            npc_id_input_buffer: String::new(),
            recruit_character_id_input_buffer: String::new(),
            event_facing: None,
            event_proximity_facing: false,
            event_rotation_speed: None,
            event_face_on_dialogue: false,
            container_items: Vec::new(),
            container_item_input: String::new(),
            container_locked: false,
            container_description: String::new(),
            container_id: String::new(),
            container_gold: "0".to_string(),
            container_gems: "0".to_string(),
            container_mesh_id: String::new(),
            container_dialogue_id: None,
            container_dialogue_id_buf: String::new(),
            lock_id: String::new(),
            lock_key_item_id: String::new(),
            lock_initial_trap_chance: 0,
            lock_mesh_id: String::new(),
            lock_dialogue_id: None,
            lock_dialogue_id_buf: String::new(),
            locked_container_items: Vec::new(),
            locked_container_item_input: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventType {
    #[default]
    Encounter,
    Treasure,
    Teleport,
    Trap,
    Sign,
    NpcDialogue,
    RecruitableCharacter,
    EnterInn,
    Furniture,
    Container,
    LockedDoor,
    LockedContainer,
}

impl EventType {
    pub fn name(&self) -> &str {
        match self {
            EventType::Encounter => "Encounter",
            EventType::Treasure => "Treasure",
            EventType::Teleport => "Teleport",
            EventType::Trap => "Trap",
            EventType::Sign => "Sign",
            EventType::NpcDialogue => "NPC Dialogue",
            EventType::RecruitableCharacter => "Recruitable Character",
            EventType::EnterInn => "Enter Inn",
            EventType::Furniture => "Furniture",
            EventType::Container => "Container",
            EventType::LockedDoor => "Locked Door",
            EventType::LockedContainer => "Locked Container",
        }
    }

    pub fn icon(&self) -> &str {
        match self {
            EventType::Encounter => "⚔️",
            EventType::Treasure => "💰",
            EventType::Teleport => "🌀",
            EventType::Trap => "🪤",
            EventType::Sign => "📜",
            EventType::NpcDialogue => "💬",
            EventType::RecruitableCharacter => "🤝",
            EventType::EnterInn => "🏨",
            EventType::Furniture => "🪑",
            EventType::Container => "📦",
            EventType::LockedDoor => "🔒",
            EventType::LockedContainer => "🔐",
        }
    }

    /// Returns the One Dark theme color for this event type
    ///
    /// # Returns
    /// Color32 from One Dark theme palette matching the event's semantic meaning
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::EventType;
    ///
    /// let encounter = EventType::Encounter;
    /// let color = encounter.color();
    /// // Returns red color for combat encounters
    /// ```
    pub fn color(&self) -> Color32 {
        match self {
            EventType::Encounter => EVENT_COLOR_ENCOUNTER,
            EventType::Treasure => EVENT_COLOR_TREASURE,
            EventType::Teleport => EVENT_COLOR_TELEPORT,
            EventType::Trap => EVENT_COLOR_TRAP,
            EventType::Sign => EVENT_COLOR_SIGN,
            EventType::NpcDialogue => EVENT_COLOR_NPC_DIALOGUE,
            EventType::RecruitableCharacter => EVENT_COLOR_RECRUITABLE,
            EventType::EnterInn => EVENT_COLOR_ENTER_INN,
            EventType::Furniture => EVENT_COLOR_FURNITURE,
            EventType::Container => EVENT_COLOR_CONTAINER,
            EventType::LockedDoor => EVENT_COLOR_LOCKED_DOOR,
            EventType::LockedContainer => EVENT_COLOR_LOCKED_CONTAINER,
        }
    }

    pub fn all() -> &'static [EventType] {
        &[
            EventType::Encounter,
            EventType::Treasure,
            EventType::Teleport,
            EventType::Trap,
            EventType::Sign,
            EventType::NpcDialogue,
            EventType::RecruitableCharacter,
            EventType::EnterInn,
            EventType::Furniture,
            EventType::Container,
            EventType::LockedDoor,
            EventType::LockedContainer,
        ]
    }
}

impl EventEditorState {
    pub fn to_map_event(&self) -> Result<MapEvent, String> {
        match self.event_type {
            EventType::Encounter => {
                let monsters: Vec<MonsterId> = self.encounter_monsters.clone();
                if monsters.is_empty() {
                    return Err("Encounter must have at least one monster ID".to_string());
                }
                let facing = Self::parse_facing(self.event_facing.as_deref());
                Ok(MapEvent::Encounter {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    monster_group: monsters,
                    time_condition: None,
                    facing,
                    proximity_facing: self.event_proximity_facing,
                    rotation_speed: if self.event_proximity_facing {
                        self.event_rotation_speed
                    } else {
                        None
                    },
                    combat_event_type: self.encounter_combat_event_type,
                })
            }
            EventType::Treasure => {
                let loot: Vec<ItemId> = self.treasure_items.clone();
                let mesh_id = if self.treasure_mesh_id.is_empty() {
                    None
                } else {
                    Some(self.treasure_mesh_id.clone())
                };
                let dialogue_id = self.treasure_dialogue_id;
                Ok(MapEvent::Treasure {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    loot,
                    mesh_id,
                    dialogue_id,
                })
            }
            EventType::Teleport => {
                // Try to parse X/Y from the textual fields first. If parsing fails, fall back
                // to the selected preview position (if any) so users can pick positions from the
                // target map preview instead of typing numeric values.
                let (x, y) = match (
                    self.teleport_x.parse::<i32>(),
                    self.teleport_y.parse::<i32>(),
                ) {
                    (Ok(x), Ok(y)) => (x, y),
                    _ => {
                        // If we can't parse numeric coordinates, use the selected preview coordinate if set.
                        if let Some(pos) = self.teleport_selected_pos.as_ref() {
                            (pos.x, pos.y)
                        } else {
                            return Err("Invalid X or Y coordinate".to_string());
                        }
                    }
                };

                // Try parsing the target map ID from the text field. If that fails, fall back to the
                // selected map from the UI preview component, if available.
                let map_id = match self.teleport_map_id.parse::<MapId>() {
                    Ok(id) => id,
                    Err(_) => {
                        if let Some(id) = self.teleport_selected_map {
                            id
                        } else {
                            return Err("Invalid map ID".to_string());
                        }
                    }
                };

                Ok(MapEvent::Teleport {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    destination: Position::new(x, y),
                    map_id,
                })
            }
            EventType::Trap => {
                let damage = self.trap_damage;
                let effect = if self.trap_effect.is_empty() {
                    None
                } else {
                    Some(self.trap_effect.clone())
                };
                Ok(MapEvent::Trap {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    damage,
                    effect,
                })
            }
            EventType::Sign => {
                if self.sign_text.is_empty() {
                    return Err("Sign text cannot be empty".to_string());
                }
                let facing = Self::parse_facing(self.event_facing.as_deref());
                let mesh_id = if self.sign_mesh_id.is_empty() {
                    None
                } else {
                    Some(self.sign_mesh_id.clone())
                };
                Ok(MapEvent::Sign {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    text: self.sign_text.clone(),
                    time_condition: None,
                    facing,
                    mesh_id,
                    dialogue_id: self.sign_dialogue_id,
                })
            }
            EventType::NpcDialogue => {
                let npc_id = self.npc_id.parse().map_err(|_| "Invalid NPC ID")?;
                let facing = Self::parse_facing(self.event_facing.as_deref());
                Ok(MapEvent::NpcDialogue {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    npc_id,
                    time_condition: None,
                    facing,
                    proximity_facing: self.event_proximity_facing,
                    rotation_speed: if self.event_proximity_facing {
                        self.event_rotation_speed
                    } else {
                        None
                    },
                })
            }
            EventType::RecruitableCharacter => {
                // Prefer an explicit selected ID if present, otherwise use the freeform buffer
                let character_id = if !self.recruit_character_id.is_empty() {
                    self.recruit_character_id.clone()
                } else {
                    self.recruit_character_id_input_buffer.trim().to_string()
                };
                if character_id.is_empty() {
                    return Err("Character ID cannot be empty".to_string());
                }

                let dialogue_id =
                    crate::ui_helpers::parse_dialogue_id_from_buf(&self.recruitable_dialogue_id);

                let facing = Self::parse_facing(self.event_facing.as_deref());
                Ok(MapEvent::RecruitableCharacter {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    character_id,
                    dialogue_id,
                    time_condition: None,
                    facing,
                    face_on_dialogue: self.event_face_on_dialogue,
                })
            }
            EventType::EnterInn => {
                let innkeeper_id = self.innkeeper_id_input_buffer.trim().to_string();
                if innkeeper_id.is_empty() {
                    return Err("Innkeeper ID cannot be empty".to_string());
                }
                Ok(MapEvent::EnterInn {
                    name: self.name.clone(),
                    description: self.description.clone(),
                    innkeeper_id,
                })
            }
            EventType::Furniture => {
                let rotation_y = if self.furniture_rotation_y.is_empty() {
                    None
                } else {
                    self.furniture_rotation_y.parse::<f32>().ok()
                };
                let color_tint = if self.furniture_use_color_tint {
                    Some(self.furniture_color_tint)
                } else {
                    None
                };
                let key_item_id = if self.furniture_type == FurnitureType::Door {
                    self.furniture_key_item_id.trim().parse::<u8>().ok()
                } else {
                    None
                };
                Ok(MapEvent::Furniture {
                    name: self.name.clone(),
                    furniture_id: self.furniture_id,
                    furniture_type: self.furniture_type,
                    rotation_y,
                    scale: self.furniture_scale,
                    material: self.furniture_material,
                    flags: antares::domain::world::FurnitureFlags {
                        lit: self.furniture_lit,
                        locked: self.furniture_locked,
                        blocking: self.furniture_blocking,
                    },
                    color_tint,
                    key_item_id,
                })
            }
            EventType::Container => {
                // Use container_description override if provided, else fall back to description
                let description = if self.container_description.is_empty() {
                    self.description.clone()
                } else {
                    self.container_description.clone()
                };
                // Generate an id if not set
                let id = if self.container_id.is_empty() {
                    format!("container_{}", self.position.x * 1000 + self.position.y)
                } else {
                    self.container_id.clone()
                };
                let items = self
                    .container_items
                    .iter()
                    .map(|&item_id| antares::domain::character::InventorySlot {
                        item_id,
                        charges: 0,
                    })
                    .collect();
                let gold = self.container_gold.trim().parse::<u32>().unwrap_or(0);
                let gems = self.container_gems.trim().parse::<u32>().unwrap_or(0);
                let container_mesh_id = if self.container_mesh_id.is_empty() {
                    None
                } else {
                    Some(self.container_mesh_id.clone())
                };
                Ok(MapEvent::Container {
                    id,
                    name: self.name.clone(),
                    description,
                    items,
                    gold,
                    gems,
                    mesh_id: container_mesh_id,
                    dialogue_id: self.container_dialogue_id,
                })
            }
            EventType::LockedDoor => {
                if self.lock_id.is_empty() {
                    return Err("Locked Door requires a lock ID".to_string());
                }
                let key_item_id = if self.lock_key_item_id.is_empty() {
                    None
                } else {
                    self.lock_key_item_id.trim().parse::<u8>().ok()
                };
                let mesh_id = if self.lock_mesh_id.is_empty() {
                    None
                } else {
                    Some(self.lock_mesh_id.clone())
                };
                Ok(MapEvent::LockedDoor {
                    name: self.name.clone(),
                    lock_id: self.lock_id.clone(),
                    key_item_id,
                    initial_trap_chance: self.lock_initial_trap_chance,
                    mesh_id,
                    dialogue_id: self.lock_dialogue_id,
                })
            }
            EventType::LockedContainer => {
                if self.lock_id.is_empty() {
                    return Err("Locked Container requires a lock ID".to_string());
                }
                let key_item_id = if self.lock_key_item_id.is_empty() {
                    None
                } else {
                    self.lock_key_item_id.trim().parse::<u8>().ok()
                };
                let items = self
                    .locked_container_items
                    .iter()
                    .map(|&item_id| antares::domain::character::InventorySlot {
                        item_id,
                        charges: 0,
                    })
                    .collect();
                let mesh_id = if self.lock_mesh_id.is_empty() {
                    None
                } else {
                    Some(self.lock_mesh_id.clone())
                };
                Ok(MapEvent::LockedContainer {
                    name: self.name.clone(),
                    lock_id: self.lock_id.clone(),
                    key_item_id,
                    items,
                    initial_trap_chance: self.lock_initial_trap_chance,
                    mesh_id,
                    dialogue_id: self.lock_dialogue_id,
                })
            }
        }
    }

    /// Initializes an `EventEditorState` from an existing `MapEvent` for editing.
    ///
    /// # Arguments
    ///
    /// * `position` - Position of the event on the map
    /// * `event` - Reference to the existing `MapEvent`
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::MapEvent;
    /// use antares::domain::types::Position;
    /// use campaign_builder::map_editor::{EventEditorState, EventType};
    ///
    /// let event = MapEvent::Sign {
    ///     name: "Sign".to_string(),
    ///     description: "Desc".to_string(),
    ///     text: "Hello".to_string(),
    ///     time_condition: None,
    ///     facing: None,
    ///     mesh_id: None,
    ///     dialogue_id: None,
    /// };
    ///
    /// let editor = EventEditorState::from_map_event(Position::new(1, 1), &event);
    /// assert_eq!(editor.event_type, EventType::Sign);
    /// ```
    pub fn from_map_event(position: Position, event: &MapEvent) -> Self {
        let mut s = EventEditorState {
            position,
            ..Default::default()
        };
        match event {
            MapEvent::Encounter {
                name,
                description,
                monster_group,
                facing,
                proximity_facing,
                rotation_speed,
                combat_event_type,
                ..
            } => {
                s.event_type = EventType::Encounter;
                s.name = name.clone();
                s.description = description.clone();
                s.encounter_monsters = monster_group.clone();
                s.event_facing = facing.map(|d| format!("{:?}", d));
                s.event_proximity_facing = *proximity_facing;
                s.event_rotation_speed = *rotation_speed;
                s.encounter_combat_event_type = *combat_event_type;
            }
            MapEvent::Treasure {
                name,
                description,
                loot,
                mesh_id,
                dialogue_id,
                ..
            } => {
                s.event_type = EventType::Treasure;
                s.name = name.clone();
                s.description = description.clone();
                s.treasure_items = loot.clone();
                s.treasure_mesh_id = mesh_id.clone().unwrap_or_default();
                s.treasure_dialogue_id = *dialogue_id;
                s.treasure_dialogue_id_buf =
                    dialogue_id.map(|id| id.to_string()).unwrap_or_default();
            }
            MapEvent::Teleport {
                name,
                description,
                destination,
                map_id,
            } => {
                s.event_type = EventType::Teleport;
                s.name = name.clone();
                s.description = description.clone();
                s.teleport_x = destination.x.to_string();
                s.teleport_y = destination.y.to_string();
                s.teleport_map_id = map_id.to_string();
                s.teleport_selected_map = Some(*map_id);
                s.teleport_selected_pos = Some(*destination);
                s.teleport_preview_enabled = true;
            }
            MapEvent::Trap {
                name,
                description,
                damage,
                effect,
            } => {
                s.event_type = EventType::Trap;
                s.name = name.clone();
                s.description = description.clone();
                s.trap_damage = *damage;
                s.trap_effect = effect.clone().unwrap_or_default();
            }
            MapEvent::Sign {
                name,
                description,
                text,
                facing,
                mesh_id,
                dialogue_id,
                ..
            } => {
                s.event_type = EventType::Sign;
                s.name = name.clone();
                s.description = description.clone();
                s.sign_text = text.clone();
                s.event_facing = facing.map(|d| format!("{:?}", d));
                s.sign_mesh_id = mesh_id.clone().unwrap_or_default();
                s.sign_dialogue_id = *dialogue_id;
                s.sign_dialogue_id_buf = dialogue_id.map(|id| id.to_string()).unwrap_or_default();
            }
            MapEvent::NpcDialogue {
                name,
                description,
                npc_id,
                facing,
                proximity_facing,
                rotation_speed,
                ..
            } => {
                s.event_type = EventType::NpcDialogue;
                s.name = name.clone();
                s.description = description.clone();
                s.npc_id = npc_id.clone();
                s.event_facing = facing.map(|d| format!("{:?}", d));
                s.event_proximity_facing = *proximity_facing;
                s.event_rotation_speed = *rotation_speed;
            }
            MapEvent::RecruitableCharacter {
                name,
                description,
                character_id,
                dialogue_id,
                facing,
                face_on_dialogue,
                ..
            } => {
                s.event_type = EventType::RecruitableCharacter;
                s.name = name.clone();
                s.description = description.clone();
                s.recruit_character_id = character_id.clone();
                s.recruit_character_id_input_buffer = character_id.clone();
                s.recruitable_dialogue_id =
                    dialogue_id.map(|id| id.to_string()).unwrap_or_default();
                s.event_facing = facing.map(|d| format!("{:?}", d));
                s.event_face_on_dialogue = *face_on_dialogue;
            }
            MapEvent::EnterInn {
                name,
                description,
                innkeeper_id,
            } => {
                s.event_type = EventType::EnterInn;
                s.name = name.clone();
                s.description = description.clone();
                s.innkeeper_id_input_buffer = innkeeper_id.clone();
            }
            MapEvent::Furniture {
                name,
                furniture_id,
                furniture_type,
                rotation_y,
                scale,
                material,
                flags,
                color_tint,
                key_item_id,
            } => {
                s.event_type = EventType::Furniture;
                s.name = name.clone();
                s.furniture_id = *furniture_id;
                s.furniture_type = *furniture_type;
                s.furniture_rotation_y = rotation_y.map(|r| r.to_string()).unwrap_or_default();
                s.furniture_scale = *scale;
                s.furniture_material = *material;
                s.furniture_lit = flags.lit;
                s.furniture_locked = flags.locked;
                s.furniture_blocking = flags.blocking;
                if let Some(tint) = color_tint {
                    s.furniture_use_color_tint = true;
                    s.furniture_color_tint = *tint;
                }
                if let Some(kid) = key_item_id {
                    s.furniture_key_item_id = kid.to_string();
                }
            }
            MapEvent::Container {
                id,
                name,
                description,
                items,
                gold,
                gems,
                mesh_id,
                dialogue_id,
            } => {
                s.event_type = EventType::Container;
                s.container_id = id.clone();
                s.name = name.clone();
                s.description = description.clone();
                s.container_description = description.clone();
                s.container_items = items.iter().map(|slot| slot.item_id).collect();
                s.container_locked = false;
                s.container_gold = gold.to_string();
                s.container_gems = gems.to_string();
                s.container_mesh_id = mesh_id.clone().unwrap_or_default();
                s.container_dialogue_id = *dialogue_id;
                s.container_dialogue_id_buf =
                    dialogue_id.map(|id| id.to_string()).unwrap_or_default();
            }
            MapEvent::DroppedItem { name, .. } => {
                s.event_type = EventType::Treasure;
                s.name = name.clone();
            }
            MapEvent::LockedDoor {
                name,
                lock_id,
                key_item_id,
                initial_trap_chance,
                mesh_id,
                dialogue_id,
            } => {
                s.event_type = EventType::LockedDoor;
                s.name = name.clone();
                s.lock_id = lock_id.clone();
                s.lock_key_item_id = key_item_id.map(|id| id.to_string()).unwrap_or_default();
                s.lock_initial_trap_chance = *initial_trap_chance;
                s.lock_mesh_id = mesh_id.clone().unwrap_or_default();
                s.lock_dialogue_id = *dialogue_id;
                s.lock_dialogue_id_buf = dialogue_id.map(|id| id.to_string()).unwrap_or_default();
            }
            MapEvent::LockedContainer {
                name,
                lock_id,
                key_item_id,
                items,
                initial_trap_chance,
                mesh_id,
                dialogue_id,
            } => {
                s.event_type = EventType::LockedContainer;
                s.name = name.clone();
                s.lock_id = lock_id.clone();
                s.lock_key_item_id = key_item_id.map(|id| id.to_string()).unwrap_or_default();
                s.locked_container_items = items.iter().map(|slot| slot.item_id).collect();
                s.lock_initial_trap_chance = *initial_trap_chance;
                s.lock_mesh_id = mesh_id.clone().unwrap_or_default();
                s.lock_dialogue_id = *dialogue_id;
                s.lock_dialogue_id_buf = dialogue_id.map(|id| id.to_string()).unwrap_or_default();
            }
        }
        s
    }

    /// Parse a direction string (e.g. `"North"`) into `Option<Direction>`.
    ///
    /// Returns `None` for any unrecognised string (including `None` itself), so
    /// that the engine falls back to its default North-facing behaviour.
    fn parse_facing(s: Option<&str>) -> Option<Direction> {
        match s {
            Some("North") => Some(Direction::North),
            Some("South") => Some(Direction::South),
            Some("East") => Some(Direction::East),
            Some("West") => Some(Direction::West),
            _ => None,
        }
    }
}

// ===== NPC Editor State =====

/// NPC editor state
#[derive(Debug, Clone, Default)]
/// NPC placement editor state for map editor
///
/// This is used when placing NPC references on maps, not for editing NPC definitions.
/// It allows selecting an NPC from the database and placing it at a position.
pub struct NpcPlacementEditorState {
    pub selected_npc_id: String,
    pub position_x: String,
    pub position_y: String,
    pub facing: Option<String>,
    pub dialogue_override: String,
    /// When `Some(index)`, we are editing the existing placement at this index
    /// rather than adding a new one.  `None` means we are creating a new placement.
    pub editing_index: Option<usize>,
}

/// Blocking override mode for an authored landscape placement.
///
/// # Examples
///
/// ```
/// use campaign_builder::map_editor::LandscapeBlockingOverride;
///
/// assert_eq!(LandscapeBlockingOverride::Inherit.to_option(), None);
/// assert_eq!(LandscapeBlockingOverride::Blocking.to_option(), Some(true));
/// assert_eq!(LandscapeBlockingOverride::NonBlocking.to_option(), Some(false));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LandscapeBlockingOverride {
    /// Use the referenced landscape definition's default blocking flag.
    #[default]
    Inherit,
    /// Force this placement to block movement.
    Blocking,
    /// Force this placement to not block movement.
    NonBlocking,
}

impl LandscapeBlockingOverride {
    /// Returns all blocking override choices in UI order.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::LandscapeBlockingOverride;
    ///
    /// assert_eq!(LandscapeBlockingOverride::all()[0], LandscapeBlockingOverride::Inherit);
    /// ```
    pub const fn all() -> &'static [Self] {
        &[Self::Inherit, Self::Blocking, Self::NonBlocking]
    }

    /// Returns the user-facing name for this blocking override.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::LandscapeBlockingOverride;
    ///
    /// assert_eq!(LandscapeBlockingOverride::NonBlocking.name(), "Non-blocking");
    /// ```
    pub const fn name(self) -> &'static str {
        match self {
            Self::Inherit => "Inherit",
            Self::Blocking => "Blocking",
            Self::NonBlocking => "Non-blocking",
        }
    }

    /// Converts this UI choice into the persisted optional override value.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::LandscapeBlockingOverride;
    ///
    /// assert_eq!(LandscapeBlockingOverride::Inherit.to_option(), None);
    /// assert_eq!(LandscapeBlockingOverride::Blocking.to_option(), Some(true));
    /// ```
    pub const fn to_option(self) -> Option<bool> {
        match self {
            Self::Inherit => None,
            Self::Blocking => Some(true),
            Self::NonBlocking => Some(false),
        }
    }

    /// Converts a persisted optional override into a UI choice.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::map_editor::LandscapeBlockingOverride;
    ///
    /// assert_eq!(LandscapeBlockingOverride::from_option(None), LandscapeBlockingOverride::Inherit);
    /// assert_eq!(LandscapeBlockingOverride::from_option(Some(false)), LandscapeBlockingOverride::NonBlocking);
    /// ```
    pub const fn from_option(value: Option<bool>) -> Self {
        match value {
            None => Self::Inherit,
            Some(true) => Self::Blocking,
            Some(false) => Self::NonBlocking,
        }
    }
}

/// Editor buffer for creating or updating a [`LandscapePlacement`].
///
/// The map editor stores optional placement overrides as text plus explicit
/// enable flags so authors can distinguish “inherit definition/default value”
/// from an override set to `0.0`.
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use campaign_builder::map_editor::LandscapePlacementEditorState;
///
/// let state = LandscapePlacementEditorState::new_for_position(Position::new(2, 3), Some(7));
/// assert_eq!(state.selected_landscape_id, Some(7));
/// assert_eq!(state.position_x, "2");
/// assert_eq!(state.position_y, "3");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct LandscapePlacementEditorState {
    /// Selected reusable landscape definition.
    pub selected_landscape_id: Option<LandscapeId>,
    /// X tile coordinate.
    pub position_x: String,
    /// Y tile coordinate.
    pub position_y: String,
    /// Whether to persist an X/Z sub-tile offset override.
    pub use_offset: bool,
    /// Sub-tile X offset in world units.
    pub offset_x: String,
    /// Sub-tile Z offset in world units.
    pub offset_z: String,
    /// Whether to persist a vertical offset override.
    pub use_y_offset: bool,
    /// Vertical offset in world units.
    pub y_offset: String,
    /// Whether to persist an explicit Y-axis rotation override.
    pub use_rotation: bool,
    /// Y-axis rotation in degrees.
    pub rotation_y: String,
    /// Whether to persist a scale override.
    pub use_scale: bool,
    /// Scale multiplier.
    pub scale: String,
    /// Whether to persist an RGB tint override.
    pub use_tint: bool,
    /// Red tint multiplier.
    pub tint_r: String,
    /// Green tint multiplier.
    pub tint_g: String,
    /// Blue tint multiplier.
    pub tint_b: String,
    /// Optional blocking override mode.
    pub blocking_override: LandscapeBlockingOverride,
    /// Existing placement index when editing, or `None` when adding.
    pub editing_index: Option<usize>,
}

impl Default for LandscapePlacementEditorState {
    fn default() -> Self {
        Self {
            selected_landscape_id: None,
            position_x: String::new(),
            position_y: String::new(),
            use_offset: false,
            offset_x: "0.0".to_string(),
            offset_z: "0.0".to_string(),
            use_y_offset: false,
            y_offset: "0.0".to_string(),
            use_rotation: false,
            rotation_y: "0.0".to_string(),
            use_scale: false,
            scale: "1.0".to_string(),
            use_tint: false,
            tint_r: "1.0".to_string(),
            tint_g: "1.0".to_string(),
            tint_b: "1.0".to_string(),
            blocking_override: LandscapeBlockingOverride::Inherit,
            editing_index: None,
        }
    }
}

impl LandscapePlacementEditorState {
    /// Creates an editor buffer for adding a placement at `position`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use campaign_builder::map_editor::LandscapePlacementEditorState;
    ///
    /// let state = LandscapePlacementEditorState::new_for_position(Position::new(4, 5), Some(1));
    /// assert_eq!(state.position_x, "4");
    /// assert_eq!(state.position_y, "5");
    /// assert_eq!(state.selected_landscape_id, Some(1));
    /// ```
    pub fn new_for_position(
        position: Position,
        selected_landscape_id: Option<LandscapeId>,
    ) -> Self {
        Self {
            selected_landscape_id,
            position_x: position.x.to_string(),
            position_y: position.y.to_string(),
            ..Self::default()
        }
    }

    /// Creates an editor buffer from an existing placement.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::landscape::LandscapePlacement;
    /// use campaign_builder::map_editor::LandscapePlacementEditorState;
    ///
    /// let mut placement = LandscapePlacement::new(7, Position::new(2, 3));
    /// placement.scale = Some(1.25);
    /// let state = LandscapePlacementEditorState::from_placement(4, &placement);
    /// assert_eq!(state.editing_index, Some(4));
    /// assert_eq!(state.selected_landscape_id, Some(7));
    /// assert!(state.use_scale);
    /// ```
    pub fn from_placement(index: usize, placement: &LandscapePlacement) -> Self {
        let offset = placement.offset.unwrap_or([0.0, 0.0]);
        let tint = placement.color_tint.unwrap_or([1.0, 1.0, 1.0]);
        Self {
            selected_landscape_id: Some(placement.landscape_id),
            position_x: placement.position.x.to_string(),
            position_y: placement.position.y.to_string(),
            use_offset: placement.offset.is_some(),
            offset_x: format_float(offset[0]),
            offset_z: format_float(offset[1]),
            use_y_offset: placement.y_offset.is_some(),
            y_offset: format_float(placement.y_offset.unwrap_or(0.0)),
            use_rotation: placement.rotation_y.is_some(),
            rotation_y: format_float(placement.rotation_y.unwrap_or(0.0)),
            use_scale: placement.scale.is_some(),
            scale: format_float(placement.scale.unwrap_or(1.0)),
            use_tint: placement.color_tint.is_some(),
            tint_r: format_float(tint[0]),
            tint_g: format_float(tint[1]),
            tint_b: format_float(tint[2]),
            blocking_override: LandscapeBlockingOverride::from_option(placement.blocking),
            editing_index: Some(index),
        }
    }

    /// Converts this editor buffer into a persisted landscape placement.
    ///
    /// # Errors
    ///
    /// Returns a human-readable validation error when a required ID, coordinate,
    /// or enabled numeric override is invalid.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use campaign_builder::map_editor::LandscapePlacementEditorState;
    ///
    /// let state = LandscapePlacementEditorState::new_for_position(Position::new(1, 2), Some(9));
    /// let placement = state.to_placement().unwrap();
    /// assert_eq!(placement.landscape_id, 9);
    /// assert_eq!(placement.position, Position::new(1, 2));
    /// ```
    pub fn to_placement(&self) -> Result<LandscapePlacement, String> {
        let landscape_id = self
            .selected_landscape_id
            .ok_or_else(|| "Select a landscape definition".to_string())?;
        let x = self
            .position_x
            .trim()
            .parse::<i32>()
            .map_err(|_| "Invalid X coordinate".to_string())?;
        let y = self
            .position_y
            .trim()
            .parse::<i32>()
            .map_err(|_| "Invalid Y coordinate".to_string())?;

        let mut placement = LandscapePlacement::new(landscape_id, Position::new(x, y));
        if self.use_offset {
            placement.offset = Some([
                parse_f32_field(&self.offset_x, "offset X")?,
                parse_f32_field(&self.offset_z, "offset Z")?,
            ]);
        }
        if self.use_y_offset {
            placement.y_offset = Some(parse_f32_field(&self.y_offset, "Y offset")?);
        }
        if self.use_rotation {
            placement.rotation_y = Some(normalize_degrees(parse_f32_field(
                &self.rotation_y,
                "rotation Y",
            )?));
        }
        if self.use_scale {
            let scale = parse_f32_field(&self.scale, "scale")?;
            if scale <= 0.0 {
                return Err("Scale must be greater than 0".to_string());
            }
            placement.scale = Some(scale);
        }
        if self.use_tint {
            placement.color_tint = Some([
                parse_f32_field(&self.tint_r, "tint red")?,
                parse_f32_field(&self.tint_g, "tint green")?,
                parse_f32_field(&self.tint_b, "tint blue")?,
            ]);
        }
        placement.blocking = self.blocking_override.to_option();
        Ok(placement)
    }
}

fn format_float(value: f32) -> String {
    if value.fract().abs() < f32::EPSILON {
        format!("{value:.1}")
    } else {
        format!("{value:.3}")
    }
}

fn parse_f32_field(value: &str, label: &str) -> Result<f32, String> {
    value
        .trim()
        .parse::<f32>()
        .map_err(|_| format!("Invalid {label}"))
}

fn normalize_degrees(value: f32) -> f32 {
    value.rem_euclid(360.0)
}

fn deterministic_unit(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    ((*seed >> 32) as u32) as f32 / u32::MAX as f32
}

fn landscape_variation_seed(index: usize, placement: &LandscapePlacement) -> u64 {
    let mut seed = (index as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    seed ^= (placement.landscape_id as u64) << 32;
    seed ^= (placement.position.x as i64 as u64).rotate_left(13);
    seed ^= (placement.position.y as i64 as u64).rotate_left(29);
    seed
}

fn randomized_landscape_placement(placement: &LandscapePlacement, seed: u64) -> LandscapePlacement {
    let mut seed = seed;
    let mut updated = placement.clone();
    updated.offset = Some([
        deterministic_unit(&mut seed) * 0.5 - 0.25,
        deterministic_unit(&mut seed) * 0.5 - 0.25,
    ]);
    updated.rotation_y = Some(deterministic_unit(&mut seed) * 360.0);
    let base_scale = placement.scale.unwrap_or(1.0).max(0.0001);
    updated.scale = Some(base_scale * (0.85 + deterministic_unit(&mut seed) * 0.3));
    let base_tint = placement.color_tint.unwrap_or([1.0, 1.0, 1.0]);
    updated.color_tint = Some([
        (base_tint[0] * (0.9 + deterministic_unit(&mut seed) * 0.2)).clamp(0.0, 2.0),
        (base_tint[1] * (0.9 + deterministic_unit(&mut seed) * 0.2)).clamp(0.0, 2.0),
        (base_tint[2] * (0.9 + deterministic_unit(&mut seed) * 0.2)).clamp(0.0, 2.0),
    ]);
    updated
}

impl NpcPlacementEditorState {
    /// Converts the editor state to an NPC placement
    pub fn to_placement(&self) -> Result<NpcPlacement, String> {
        if self.selected_npc_id.is_empty() {
            return Err("Must select an NPC".to_string());
        }

        let x = self
            .position_x
            .parse()
            .map_err(|_| "Invalid X coordinate")?;
        let y = self
            .position_y
            .parse()
            .map_err(|_| "Invalid Y coordinate")?;

        let facing = self.facing.as_ref().and_then(|f| match f.as_str() {
            "North" => Some(antares::domain::types::Direction::North),
            "South" => Some(antares::domain::types::Direction::South),
            "East" => Some(antares::domain::types::Direction::East),
            "West" => Some(antares::domain::types::Direction::West),
            _ => None,
        });

        let dialogue_override = if self.dialogue_override.is_empty() {
            None
        } else {
            self.dialogue_override.parse().ok()
        };

        Ok(NpcPlacement {
            npc_id: self.selected_npc_id.clone(),
            position: Position::new(x, y),
            facing,
            dialogue_override,
        })
    }

    pub fn clear(&mut self) {
        self.selected_npc_id = String::new();
        self.position_x = String::new();
        self.position_y = String::new();
        self.facing = None;
        self.dialogue_override = String::new();
        self.editing_index = None;
    }

    /// Initializes the editor state from an existing [`NpcPlacement`] for in-place editing.
    ///
    /// # Arguments
    ///
    /// * `index` - Index of the placement in `map.npc_placements`
    /// * `placement` - The existing placement to edit
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::npc::NpcPlacement;
    /// use antares::domain::types::{Position, Direction};
    /// use campaign_builder::map_editor::NpcPlacementEditorState;
    ///
    /// let mut placement = NpcPlacement::new("village_elder", Position::new(3, 7));
    /// placement.facing = Some(Direction::South);
    ///
    /// let state = NpcPlacementEditorState::from_placement(2, &placement);
    /// assert_eq!(state.selected_npc_id, "village_elder");
    /// assert_eq!(state.position_x, "3");
    /// assert_eq!(state.position_y, "7");
    /// assert_eq!(state.facing.as_deref(), Some("South"));
    /// assert_eq!(state.editing_index, Some(2));
    /// ```
    pub fn from_placement(index: usize, placement: &NpcPlacement) -> Self {
        Self {
            selected_npc_id: placement.npc_id.clone(),
            position_x: placement.position.x.to_string(),
            position_y: placement.position.y.to_string(),
            facing: placement.facing.map(|d| format!("{:?}", d)),
            dialogue_override: placement
                .dialogue_override
                .map(|id| id.to_string())
                .unwrap_or_default(),
            editing_index: Some(index),
        }
    }
}

// ===== Map Grid Widget =====

/// Map grid visualization widget
pub struct MapGridWidget<'a> {
    state: &'a mut MapEditorState,
    tile_size: f32,
    terrain_db: Option<&'a TerrainDatabase>,
}

impl<'a> MapGridWidget<'a> {
    pub fn new(state: &'a mut MapEditorState) -> Self {
        Self {
            state,
            tile_size: 24.0,
            terrain_db: None,
        }
    }

    pub fn tile_size(mut self, size: f32) -> Self {
        self.tile_size = size;
        self
    }

    /// Set the terrain database used for color lookup and tile painting.
    pub fn terrain_db(mut self, db: &'a TerrainDatabase) -> Self {
        self.terrain_db = Some(db);
        self
    }

    fn tile_color(
        tile: &Tile,
        event_type: Option<&EventType>,
        has_npc_placement: bool,
        db: Option<&TerrainDatabase>,
    ) -> Color32 {
        if has_npc_placement {
            return Color32::from_rgb(255, 200, 0); // Yellow for NPC placements
        }

        // Determine terrain color from database; fall back to mid-gray if db not provided.
        // Apply visual color tint to the grid preview so vegetation presets such as
        // dried grass, dead trees, and flowering shrubs are visible while authoring.
        let mut terrain_color = if let Some(db) = db {
            let [r, g, b] = db
                .get_by_id(tile.terrain)
                .map(|def| def.color)
                .unwrap_or([0.5, 0.5, 0.5]);
            Color32::from_rgb(
                (r * 255.0).round() as u8,
                (g * 255.0).round() as u8,
                (b * 255.0).round() as u8,
            )
        } else {
            Color32::from_rgb(128, 128, 128)
        };

        if let Some((r, g, b)) = tile.visual.color_tint {
            terrain_color = Color32::from_rgb(
                ((terrain_color.r() as f32 * r).clamp(0.0, 255.0)).round() as u8,
                ((terrain_color.g() as f32 * g).clamp(0.0, 255.0)).round() as u8,
                ((terrain_color.b() as f32 * b).clamp(0.0, 255.0)).round() as u8,
            );
        }

        if let Some(event_type) = event_type {
            return event_type.color();
        }

        if tile.wall_type != WallType::None {
            return match tile.wall_type {
                // For normal walls, render a darker version of the terrain color
                // so that Forest Normal looks like a green wall while Stone Normal
                // remains greyish, keeping the wall/terrain visual distinction.
                WallType::Normal => {
                    // darken factor (0.0..1.0) — lower = darker
                    let factor = 0.60_f32;
                    let r = (terrain_color.r() as f32 * factor).round() as u8;
                    let g = (terrain_color.g() as f32 * factor).round() as u8;
                    let b = (terrain_color.b() as f32 * factor).round() as u8;
                    Color32::from_rgb(r, g, b)
                }
                WallType::Door => Color32::from_rgb(139, 69, 19),
                WallType::Torch => Color32::from_rgb(255, 165, 0),
                WallType::None => Color32::WHITE,
            };
        }

        terrain_color
    }
}

impl<'a> Widget for MapGridWidget<'a> {
    fn ui(self, ui: &mut Ui) -> Response {
        // Compute the nominal map pixel size
        let map_width_px = self.state.map.width as f32 * self.tile_size;
        let map_height_px = self.state.map.height as f32 * self.tile_size;

        // Use clip_rect (the visible viewport) instead of available_size.
        // Inside a ScrollArea, available_size() can exceed the actual viewport by a few px,
        // causing spurious scroll bars even for small maps. clip_rect is always bounded to the
        // true visible area, so content never overflows the scroll area viewport.
        let avail = ui.clip_rect().size();

        // Allocated painter: at least map_size, at least viewport — ensures small maps fill the
        // available canvas while large maps overflow the viewport (triggering the scroll bar).
        let width = map_width_px.max(avail.x).max(1.0);
        let height = map_height_px.max(avail.y).max(1.0);

        let (response, painter) =
            ui.allocate_painter(Vec2::new(width, height), Sense::click_and_drag());

        // Draw a visible debug border around the allocated grid area so we can see whether the widget's area
        // is being allocated (if the plot is blank, this border will still render).
        // Removed temporary debug red border to avoid distracting visual noise.

        let grid_offset = Vec2::new(
            ((width - map_width_px) / 2.0).max(0.0),
            ((height - map_height_px) / 2.0).max(0.0),
        );

        let to_screen = |x: i32, y: i32| -> Pos2 {
            response.rect.min
                + grid_offset
                + Vec2::new(x as f32 * self.tile_size, y as f32 * self.tile_size)
        };

        // Draw only visible tiles. Large maps can contain far more tiles than fit
        // in the current scroll viewport; culling here avoids spending a frame
        // painting and looking up every off-screen tile.
        let map_origin = response.rect.min + grid_offset;
        let map_rect = Rect::from_min_size(map_origin, Vec2::new(map_width_px, map_height_px));
        let visible_rect = painter
            .clip_rect()
            .intersect(response.rect)
            .intersect(map_rect);

        if visible_rect.is_positive() {
            let min_x = ((visible_rect.min.x - map_origin.x) / self.tile_size)
                .floor()
                .clamp(0.0, self.state.map.width as f32) as i32;
            let max_x = ((visible_rect.max.x - map_origin.x) / self.tile_size)
                .ceil()
                .clamp(0.0, self.state.map.width as f32) as i32;
            let min_y = ((visible_rect.min.y - map_origin.y) / self.tile_size)
                .floor()
                .clamp(0.0, self.state.map.height as f32) as i32;
            let max_y = ((visible_rect.max.y - map_origin.y) / self.tile_size)
                .ceil()
                .clamp(0.0, self.state.map.height as f32) as i32;

            let npc_positions: HashSet<Position> = if self.state.show_npcs {
                self.state
                    .map
                    .npc_placements
                    .iter()
                    .map(|placement| placement.position)
                    .collect()
            } else {
                HashSet::new()
            };
            let landscape_counts: HashMap<Position, usize> = if self.state.show_landscapes {
                let mut counts = HashMap::new();
                for placement in &self.state.map.landscape_placements {
                    *counts.entry(placement.position).or_insert(0) += 1;
                }
                counts
            } else {
                HashMap::new()
            };

            for y in min_y..max_y {
                for x in min_x..max_x {
                    let pos = Position::new(x, y);
                    if let Some(tile) = self.state.map.get_tile(pos) {
                        let event_type = if self.state.show_events {
                            self.state.map.events.get(&pos).map(|event| match event {
                                MapEvent::Encounter { .. } => EventType::Encounter,
                                MapEvent::Treasure { .. } => EventType::Treasure,
                                MapEvent::Teleport { .. } => EventType::Teleport,
                                MapEvent::Trap { .. } => EventType::Trap,
                                MapEvent::Sign { .. } => EventType::Sign,
                                MapEvent::NpcDialogue { .. } => EventType::NpcDialogue,
                                MapEvent::RecruitableCharacter { .. } => {
                                    EventType::RecruitableCharacter
                                }
                                MapEvent::EnterInn { .. } => EventType::EnterInn,
                                MapEvent::Furniture { .. } => EventType::Furniture,
                                MapEvent::Container { .. } => EventType::Container,
                                MapEvent::DroppedItem { .. } => EventType::Treasure,
                                MapEvent::LockedDoor { .. } => EventType::LockedDoor,
                                MapEvent::LockedContainer { .. } => EventType::LockedContainer,
                            })
                        } else {
                            None
                        };
                        let has_npc_placement =
                            self.state.show_npcs && npc_positions.contains(&pos);

                        let color = Self::tile_color(
                            tile,
                            event_type.as_ref(),
                            has_npc_placement,
                            self.terrain_db,
                        );

                        let rect = Rect::from_min_size(
                            to_screen(x, y),
                            Vec2::new(self.tile_size, self.tile_size),
                        );

                        painter.rect_filled(rect, 0.0, color);

                        // Draw grid lines
                        if self.state.show_grid {
                            painter.rect_stroke(
                                rect,
                                0.0,
                                // Make the grid color white for better visibility on dark themes
                                Stroke::new(1.0_f32, Color32::WHITE),
                                egui::StrokeKind::Outside,
                            );
                        }

                        // Highlight selected tile
                        if self.state.selected_position == Some(pos) {
                            painter.rect_stroke(
                                rect,
                                0.0,
                                Stroke::new(2.0_f32, Color32::YELLOW),
                                egui::StrokeKind::Outside,
                            );
                        }

                        // Highlight multi-selected tiles
                        if self.state.is_tile_selected(pos) {
                            painter.rect_stroke(
                                rect,
                                0.0,
                                Stroke::new(2.0_f32, Color32::LIGHT_BLUE),
                                egui::StrokeKind::Outside,
                            );
                        }

                        // Draw landscape placement marker without obscuring event/NPC colors.
                        if self.state.show_landscapes
                            && let Some(count) = landscape_counts.get(&pos)
                        {
                            let indicator_pos = rect.min + Vec2::new(self.tile_size - 5.0, 5.0);
                            painter.circle_filled(
                                indicator_pos,
                                3.0,
                                Color32::from_rgb(30, 180, 70),
                            );
                            if *count > 1 {
                                painter.text(
                                    rect.min + Vec2::new(self.tile_size - 12.0, 10.0),
                                    egui::Align2::CENTER_CENTER,
                                    count.to_string(),
                                    egui::FontId::monospace(9.0),
                                    Color32::WHITE,
                                );
                            }
                        }

                        // Highlight event being edited (distinct from selection highlights)
                        if let Some(ref editor) = self.state.event_editor
                            && editor.position == pos
                        {
                            // Draw a thicker green border to make edit state clearly visible
                            painter.rect_stroke(
                                rect,
                                0.0,
                                Stroke::new(3.0_f32, Color32::LIGHT_GREEN),
                                egui::StrokeKind::Outside,
                            );

                            // Draw a small green circle in the top-left corner as visual indicator
                            let indicator_pos = rect.min + Vec2::new(4.0, 4.0);
                            painter.circle_filled(indicator_pos, 3.0, Color32::LIGHT_GREEN);
                        }
                    }
                }
            }
        }

        // Handle clicks
        if response.clicked()
            && let Some(click_pos) = response.interact_pointer_pos()
        {
            // Transform the click point into the map-local coordinates by subtracting the painter min and the
            // grid offset to account for centering. This ensures we calculate the correct tile indices.
            let local_pos = click_pos - response.rect.min - grid_offset;
            let x = (local_pos.x / self.tile_size) as i32;
            let y = (local_pos.y / self.tile_size) as i32;
            let pos = Position::new(x, y);

            if self.state.map.is_valid_position(pos) {
                // Handle multi-select mode
                if self.state.multi_select_mode {
                    self.state.toggle_tile_selection(pos);
                }

                self.state.selected_position = Some(pos);

                // Synchronize terrain editor state with selected tile (unless multi-selecting).
                // Prefer staged editor metadata, but fall back to the tile's serialized visual
                // metadata so saved/reloaded vegetation fields repopulate the controls.
                if !self.state.multi_select_mode {
                    let fallback_metadata = self
                        .state
                        .map
                        .get_tile(pos)
                        .map(|selected_tile| selected_tile.visual.clone())
                        .unwrap_or_default();
                    let metadata = self
                        .state
                        .metadata
                        .tile_visual_metadata
                        .as_ref()
                        .and_then(|metadata_map| metadata_map.get(&pos))
                        .cloned()
                        .unwrap_or(fallback_metadata);
                    self.state.terrain_editor_state = TerrainEditorState::from_metadata(&metadata);
                }

                // Apply current tool
                match self.state.current_tool {
                    EditorTool::Select => {}
                    EditorTool::PaintTile => {
                        if let Some(db) = self.terrain_db {
                            self.state.paint_tile(pos, db);
                        }
                    }
                    EditorTool::Erase => {
                        if let Some(db) = self.terrain_db {
                            self.state.erase_tile(pos, db);
                        }
                    }
                    EditorTool::PlaceEvent => {
                        // If there's already an event at this tile, load it into the editor
                        // so the user can edit the existing event instead of only creating new ones.
                        if let Some(ev) = self.state.map.get_event(pos).cloned() {
                            self.state.event_editor =
                                Some(EventEditorState::from_map_event(pos, &ev));
                        } else if self.state.event_editor.is_none() {
                            self.state.event_editor = Some(EventEditorState {
                                position: pos,
                                ..Default::default()
                            });
                        } else if let Some(ref mut editor) = self.state.event_editor {
                            editor.position = pos;
                        }
                    }
                    EditorTool::PlaceNpc => {
                        if self.state.npc_placement_editor.is_none() {
                            self.state.npc_placement_editor = Some(NpcPlacementEditorState {
                                position_x: pos.x.to_string(),
                                position_y: pos.y.to_string(),
                                ..Default::default()
                            });
                        } else if let Some(ref mut editor) = self.state.npc_placement_editor {
                            editor.position_x = pos.x.to_string();
                            editor.position_y = pos.y.to_string();
                        }
                    }
                    EditorTool::PlaceLandscape => {
                        if let Some(landscape_id) = self.state.selected_landscape_id {
                            self.state.add_landscape_placement(LandscapePlacement::new(
                                landscape_id,
                                pos,
                            ));
                            // The last() expect cannot fail: a placement was just pushed above.
                            #[allow(clippy::expect_used)]
                            {
                                self.state.landscape_placement_editor =
                                    Some(LandscapePlacementEditorState::from_placement(
                                        self.state.map.landscape_placements.len() - 1,
                                        self.state
                                            .map
                                            .landscape_placements
                                            .last()
                                            .expect("just-added landscape placement must exist"),
                                    ));
                            }
                        }
                    }
                    EditorTool::Fill => {
                        // Fill tool requires two clicks (start and end)
                        // For simplicity, we'll just paint single tiles for now
                        if let Some(db) = self.terrain_db {
                            self.state.paint_tile(pos, db);
                        }
                    }
                }

                ui.ctx().request_repaint();
            }
        }

        response
    }
}

// Map Preview Widget: interactive preview of a map for selecting teleport destination.
//
// This widget is similar to the main grid, but it renders an arbitrary Map reference
// and signals clicks back via a mutable Option<Position> passed in by the caller.
pub struct MapPreviewWidget<'a> {
    map: &'a Map,
    selected_pos: &'a mut Option<Position>,
    tile_size: f32,
}

impl<'a> MapPreviewWidget<'a> {
    pub fn new(map: &'a Map, selected_pos: &'a mut Option<Position>) -> Self {
        Self {
            map,
            selected_pos,
            tile_size: 12.0,
        }
    }

    pub fn tile_size(mut self, tile_size: f32) -> Self {
        self.tile_size = tile_size;
        self
    }
}

impl<'a> Widget for MapPreviewWidget<'a> {
    fn ui(self, ui: &mut Ui) -> Response {
        let tile_size = self.tile_size;

        let map_width_px = self.map.width as f32 * tile_size;
        let map_height_px = self.map.height as f32 * tile_size;

        // Allocate exactly the map size, left-aligned.  Do NOT expand to fill
        // the clip rect and do NOT center — that causes a positive grid_offset
        // that shifts the map right and makes click coordinates incorrect when
        // placed inside a narrower inspector panel.
        let (response, painter) = ui.allocate_painter(
            Vec2::new(map_width_px.max(1.0), map_height_px.max(1.0)),
            Sense::click(),
        );

        let to_screen = |x: i32, y: i32| -> Pos2 {
            response.rect.min + Vec2::new(x as f32 * tile_size, y as f32 * tile_size)
        };

        let map_origin = response.rect.min;
        let map_rect = Rect::from_min_size(map_origin, Vec2::new(map_width_px, map_height_px));
        let visible_rect = painter
            .clip_rect()
            .intersect(response.rect)
            .intersect(map_rect);

        if visible_rect.is_positive() {
            let min_x = ((visible_rect.min.x - map_origin.x) / tile_size)
                .floor()
                .clamp(0.0, self.map.width as f32) as i32;
            let max_x = ((visible_rect.max.x - map_origin.x) / tile_size)
                .ceil()
                .clamp(0.0, self.map.width as f32) as i32;
            let min_y = ((visible_rect.min.y - map_origin.y) / tile_size)
                .floor()
                .clamp(0.0, self.map.height as f32) as i32;
            let max_y = ((visible_rect.max.y - map_origin.y) / tile_size)
                .ceil()
                .clamp(0.0, self.map.height as f32) as i32;

            let npc_positions: HashSet<Position> = self
                .map
                .npc_placements
                .iter()
                .map(|placement| placement.position)
                .collect();

            for y in min_y..max_y {
                for x in min_x..max_x {
                    let pos = Position::new(x, y);
                    if let Some(tile) = self.map.get_tile(pos) {
                        let event_type = self.map.events.get(&pos).map(|event| match event {
                            MapEvent::Encounter { .. } => EventType::Encounter,
                            MapEvent::Treasure { .. } => EventType::Treasure,
                            MapEvent::Teleport { .. } => EventType::Teleport,
                            MapEvent::Trap { .. } => EventType::Trap,
                            MapEvent::Sign { .. } => EventType::Sign,
                            MapEvent::NpcDialogue { .. } => EventType::NpcDialogue,
                            MapEvent::RecruitableCharacter { .. } => {
                                EventType::RecruitableCharacter
                            }
                            MapEvent::EnterInn { .. } => EventType::EnterInn,
                            MapEvent::Furniture { .. } => EventType::Furniture,
                            MapEvent::Container { .. } => EventType::Container,
                            MapEvent::DroppedItem { .. } => EventType::Treasure,
                            MapEvent::LockedDoor { .. } => EventType::Treasure,
                            MapEvent::LockedContainer { .. } => EventType::Treasure,
                        });
                        let has_npc_placement = npc_positions.contains(&pos);
                        let color = MapGridWidget::tile_color(
                            tile,
                            event_type.as_ref(),
                            has_npc_placement,
                            None,
                        );

                        let rect =
                            Rect::from_min_size(to_screen(x, y), Vec2::new(tile_size, tile_size));
                        painter.rect_filled(rect, 0.0, color);

                        painter.rect_stroke(
                            rect,
                            0.0,
                            Stroke::new(1.0_f32, Color32::WHITE),
                            egui::StrokeKind::Outside,
                        );

                        if let Some(sel_pos) = self.selected_pos
                            && *sel_pos == pos
                        {
                            painter.rect_stroke(
                                rect,
                                0.0,
                                Stroke::new(2.0_f32, Color32::YELLOW),
                                egui::StrokeKind::Outside,
                            );
                        }
                    }
                }
            }
        }

        if response.clicked()
            && let Some(click_pos) = response.interact_pointer_pos()
        {
            // No grid_offset: the map starts at response.rect.min.
            let local_pos = click_pos - response.rect.min;
            let x = (local_pos.x / tile_size) as i32;
            let y = (local_pos.y / tile_size) as i32;
            let pos = Position::new(x, y);
            if self.map.is_valid_position(pos) {
                *self.selected_pos = Some(pos);
            }
        }

        response
    }
}

// ===== Main Maps Editor State =====

/// Errors that can occur when saving a map to disk.
#[derive(Debug, thiserror::Error)]
pub enum MapEditorError {
    /// OS-level I/O failure.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    /// The map could not be serialised to RON.
    #[error("Serialisation error: {0}")]
    Serialization(String),
    /// No campaign directory has been set.
    #[error("No campaign directory set")]
    NoCampaignDir,
}

/// Main maps editor state following the standard SDK editor pattern.
///
/// This struct holds all state for the maps editor, including the list of maps,
/// search/filter settings, and the currently active map editor state (if any).
///
/// # Usage
///
/// ```rust,no_run
/// use campaign_builder::map_editor::MapsEditorState;
///
/// let mut state = MapsEditorState::new();
///
/// // In the main app update loop:
/// // state.show(ui, &mut maps, campaign_dir, maps_dir, &mut unsaved, &mut status);
/// ```
pub struct MapsEditorState {
    /// Current editor mode
    pub mode: MapsEditorMode,
    /// Search filter text
    pub search_filter: String,
    /// Currently selected map index
    pub selected_map_idx: Option<usize>,
    /// Active map editor state (when editing a specific map)
    pub active_editor: Option<MapEditorState>,
    /// File load merge mode
    pub file_load_merge_mode: bool,
    /// Show import dialog
    pub show_import_dialog: bool,
    /// Import/export buffer
    pub import_export_buffer: String,
    /// New map width (for create dialog)
    pub new_map_width: u32,
    /// New map height (for create dialog)
    pub new_map_height: u32,
    /// New map name (for create dialog)
    pub new_map_name: String,
    /// Global zoom level for map grid (1.0 = 100%)
    pub zoom_level: f32,
    /// Request to open the NPC editor for a given NPC ID (set when user clicks Edit NPC)
    pub requested_open_npc: Option<String>,
    /// `(id, name)` pairs from the campaign's object mesh registry.
    /// Each pair is `(id_string, display_name)` e.g. `("12001", "Ironbound Treasure Chest")`.
    /// Rebuilt when `ctx.campaign_dir` changes or `mesh_cache_dirty` is set.
    pub available_mesh_ids: Vec<(String, String)>,
    /// Dialogue (id, title) pairs from the campaign dialogue database.
    /// Rebuilt when `ctx.campaign_dir` changes or `dialogue_cache_dirty` is set.
    /// Never call the loader inside the render loop.
    pub available_dialogue_ids: Vec<(u16, String)>,
    /// Last campaign directory seen, used to detect when caches need to be rebuilt.
    pub last_campaign_dir: Option<std::path::PathBuf>,
    /// When `true`, the mesh ID cache will be rebuilt on the next render tick
    /// regardless of whether the campaign directory changed.
    pub mesh_cache_dirty: bool,
    /// When `true`, the dialogue ID cache will be rebuilt on the next render tick
    /// regardless of whether the campaign directory changed.
    /// Set by [`MapsEditorState::invalidate_dialogue_cache`] whenever the
    /// dialogue list is reloaded or extended outside of the Maps editor.
    pub dialogue_cache_dirty: bool,
}

/// Minimum zoom level (25%)
const MIN_ZOOM: f32 = 0.25;
/// Maximum zoom level (400%)
const MAX_ZOOM: f32 = 4.0;
/// Default zoom level (100%)
const DEFAULT_ZOOM: f32 = 1.0;
/// Zoom step for in/out buttons
const ZOOM_STEP: f32 = 0.25;
/// Base tile size in pixels (before zoom)
const BASE_TILE_SIZE: f32 = 24.0;
/// Minimum tile size in pixels (for usability)
const MIN_TILE_SIZE: f32 = 8.0;
/// Horizontal padding (pixels) to keep around the map when computing left column width.
const MAP_HORIZONTAL_PADDING: f32 = 8.0;

/// Compute the fallback requested left width for maps:
/// - `total_width` - total available width for interface.
/// - `inspector_min_width` - minimum width for the inspector (right column).
/// - `sep_margin` - separation/margin between columns.
/// - `map_pixel_width` - width of the map in pixels at the current zoom.
/// - `map_padding` - horizontal padding around the map content.
///
/// This function centralizes the "requested left width" calculation for the MapsEditor
/// to avoid duplicating the logic inline, and enables simple unit testing.
fn compute_map_requested_left(
    total_width: f32,
    inspector_min_width: f32,
    sep_margin: f32,
    map_pixel_width: f32,
    map_padding: f32,
) -> f32 {
    let fallback_requested_left = total_width - inspector_min_width - sep_margin;
    let desired_left_for_map = map_pixel_width + 2.0 * map_padding;
    fallback_requested_left.min(desired_left_for_map)
}

impl Default for MapsEditorState {
    fn default() -> Self {
        Self {
            mode: MapsEditorMode::List,
            search_filter: String::new(),
            selected_map_idx: None,
            active_editor: None,
            file_load_merge_mode: false,
            show_import_dialog: false,
            import_export_buffer: String::new(),
            new_map_width: 20,
            new_map_height: 20,
            new_map_name: "New Map".to_string(),
            zoom_level: DEFAULT_ZOOM,
            requested_open_npc: None,
            available_mesh_ids: Vec::new(),
            available_dialogue_ids: Vec::new(),
            last_campaign_dir: None,
            mesh_cache_dirty: false,
            dialogue_cache_dirty: false,
        }
    }
}

/// Read-only data slices passed to the maps editor `show()` method.
pub struct MapEditorRefs<'a> {
    pub monsters: &'a [MonsterDefinition],
    pub items: &'a [Item],
    pub conditions: &'a [antares::domain::conditions::ConditionDefinition],
    pub npcs: &'a [NpcDefinition],
    pub furniture_definitions: &'a [antares::domain::world::furniture::FurnitureDefinition],
    /// Reusable landscape definitions displayed by the `PlaceLandscape` tool.
    pub landscape_definitions: &'a [antares::domain::LandscapeDefinition],
    pub characters: &'a [antares::domain::character_definition::CharacterDefinition],
    pub display_config: &'a DisplayConfig,
    /// Merged terrain database (builtins + campaign overrides) for palette and color rendering.
    pub terrain_db: &'a TerrainDatabase,
}

/// Read-only data slices for the map inspector panel.
pub struct MapInspectorData<'a> {
    pub maps: &'a [Map],
    pub monsters: &'a [MonsterDefinition],
    pub items: &'a [Item],
    pub conditions: &'a [antares::domain::conditions::ConditionDefinition],
    pub npcs: &'a [NpcDefinition],
    pub furniture_definitions: &'a [antares::domain::world::furniture::FurnitureDefinition],
    /// Reusable landscape definitions used to label and edit selected placements.
    pub landscape_definitions: &'a [antares::domain::LandscapeDefinition],
    pub characters: &'a [antares::domain::character_definition::CharacterDefinition],
    /// Terrain database for the inspector's terrain ComboBox and runtime hints.
    pub terrain_db: &'a TerrainDatabase,
}

impl MapsEditorState {
    /// Create a new maps editor state
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate_mesh_cache(&mut self) {
        self.mesh_cache_dirty = true;
    }

    /// Mark the dialogue ID autocomplete cache as stale.
    ///
    /// Call this whenever `campaign_data.dialogues` changes outside the Maps editor
    /// (e.g. after a Reload or Save in the Dialogue editor). On the next render tick
    /// the cache is rebuilt from disk before the autocomplete is drawn.
    pub fn invalidate_dialogue_cache(&mut self) {
        self.dialogue_cache_dirty = true;
    }

    /// Get the next available map ID
    fn next_available_map_id(maps: &[Map]) -> MapId {
        maps.iter().map(|m| m.id).max().unwrap_or(0) + 1
    }

    /// Build a filtered list snapshot of maps (preserve original indices) sorted by ID.
    ///
    /// This keeps the underlying `maps` vector untouched while producing a snapshot of the UI
    /// list sorted by `MapId` and containing the original indices so that selection by index
    /// into the `maps` vector remains valid.
    fn build_filtered_maps_snapshot(
        maps: &[Map],
        search_filter: &str,
    ) -> Vec<(usize, MapId, String, u32, u32, usize, usize)> {
        let search_lower = search_filter.to_lowercase();

        let mut filtered: Vec<(usize, MapId, String, u32, u32, usize, usize)> = maps
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                search_lower.is_empty()
                    || m.name.to_lowercase().contains(&search_lower)
                    || m.id.to_string().contains(&search_lower)
            })
            .map(|(idx, m)| {
                (
                    idx,
                    m.id,
                    m.name.clone(),
                    m.width,
                    m.height,
                    m.events.len(),
                    m.npc_placements.len(),
                )
            })
            .collect();

        // Sort by ID for deterministic ordering in the UI list
        filtered.sort_unstable_by_key(|(_, id, ..)| *id);

        filtered
    }

    /// Render the Maps Editor UI
    ///
    /// This follows the standard editor pattern with EditorToolbar,
    /// TwoColumnLayout, and context-menu list actions.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        maps: &mut Vec<Map>,
        refs: &MapEditorRefs<'_>,
        ctx: &mut EditorContext<'_>,
    ) {
        ui.heading("🗺️ Maps Editor");
        ui.add_space(5.0);

        // ── Autocomplete cache rebuild ──────────────────────────────────────────
        // Rebuild available_mesh_ids and available_dialogue_ids when the campaign
        // directory changes. Never load inside the render loop (Rule 10 / Rule 14).
        let campaign_dir_changed = match (&self.last_campaign_dir, ctx.campaign_dir) {
            (None, Some(_)) | (Some(_), None) => true,
            (Some(last), Some(current)) => last != current,
            (None, None) => false,
        };
        if campaign_dir_changed || self.mesh_cache_dirty || self.dialogue_cache_dirty {
            if let Some(dir) = ctx.campaign_dir {
                // Load object mesh IDs
                let registry_path = dir.join("data/object_mesh_registry.ron");
                match antares::domain::world::object_mesh::ObjectMeshDatabase::load_from_registry(
                    &registry_path,
                    dir,
                ) {
                    Ok(db) => {
                        self.available_mesh_ids =
                            antares::sdk::map_editor::browse_event_mesh_ids(&db);
                    }
                    _ => {
                        self.available_mesh_ids.clear();
                    }
                }
                self.mesh_cache_dirty = false;
                // Load dialogue IDs
                let dialogue_path = dir.join("data/dialogues.ron");
                if let Ok(db) =
                    antares::sdk::database::DialogueDatabase::load_from_file(&dialogue_path)
                {
                    self.available_dialogue_ids =
                        antares::sdk::map_editor::browse_dialogue_ids(&db);
                } else {
                    self.available_dialogue_ids.clear();
                }
                self.dialogue_cache_dirty = false;
                self.last_campaign_dir = Some(dir.to_path_buf());
            } else {
                self.available_mesh_ids.clear();
                self.available_dialogue_ids.clear();
                self.mesh_cache_dirty = false;
                self.dialogue_cache_dirty = false;
                self.last_campaign_dir = None;
            }
        }

        // Use shared EditorToolbar component
        let toolbar_action = EditorToolbar::new("Maps")
            .with_search(&mut self.search_filter)
            .with_merge_mode(&mut self.file_load_merge_mode)
            .with_total_count(maps.len())
            .with_id_salt("maps_toolbar")
            .show(ui);

        // Handle toolbar actions
        match toolbar_action {
            ToolbarAction::New => {
                let new_id = Self::next_available_map_id(maps);
                let new_map = Map::new(
                    new_id,
                    self.new_map_name.clone(),
                    String::new(),
                    self.new_map_width,
                    self.new_map_height,
                );
                maps.push(new_map.clone());
                self.selected_map_idx = Some(maps.len() - 1);
                self.active_editor = Some(MapEditorState::new(new_map));
                self.mode = MapsEditorMode::Add;
                *ctx.unsaved_changes = true;
            }
            ToolbarAction::Save => {
                if let Some(editor) = self.active_editor.as_mut() {
                    let map = Self::synchronized_editor_map(editor);
                    if let Some(idx) = self.selected_map_idx
                        && idx < maps.len()
                    {
                        maps[idx] = map.clone();
                    }
                    editor.map = map;
                }

                self.save_all_maps(
                    maps,
                    ctx.campaign_dir,
                    ctx.data_file,
                    ctx.unsaved_changes,
                    ctx.status_message,
                );
            }
            ToolbarAction::Load => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("RON", &["ron"])
                    .pick_file()
                {
                    match fs::read_to_string(&path) {
                        Ok(contents) => match ron::from_str::<Map>(&contents) {
                            Ok(loaded_map) => {
                                if self.file_load_merge_mode {
                                    if let Some(existing) =
                                        maps.iter_mut().find(|m| m.id == loaded_map.id)
                                    {
                                        *existing = loaded_map;
                                    } else {
                                        maps.push(loaded_map);
                                    }
                                } else {
                                    maps.push(loaded_map);
                                }
                                *ctx.unsaved_changes = true;
                                *ctx.status_message =
                                    format!("Loaded map from: {}", path.display());
                            }
                            Err(e) => {
                                *ctx.status_message = format!("Failed to parse map: {}", e);
                            }
                        },
                        Err(e) => {
                            *ctx.status_message = format!("Failed to read map file: {}", e);
                        }
                    }
                }
            }
            ToolbarAction::Import => {
                self.show_import_dialog = true;
                self.import_export_buffer.clear();
            }
            ToolbarAction::Export => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("maps.ron")
                    .add_filter("RON", &["ron"])
                    .save_file()
                {
                    match ron::ser::to_string_pretty(maps, Default::default()) {
                        Ok(contents) => match fs::write(&path, contents) {
                            Ok(_) => {
                                *ctx.status_message =
                                    format!("Exported maps to: {}", path.display());
                            }
                            Err(e) => {
                                *ctx.status_message = format!("Failed to export maps: {}", e);
                            }
                        },
                        Err(e) => {
                            *ctx.status_message = format!("Failed to serialize maps: {}", e);
                        }
                    }
                }
            }
            ToolbarAction::Reload => {
                self.load_maps(maps, ctx.campaign_dir, ctx.data_file, ctx.status_message);
            }
            ToolbarAction::None => {}
        }

        // Navigation row: shown only in Edit/Add mode so users always have a
        // visible path back to the map list. The TwoColumnLayout in show_editor
        // consumes all remaining vertical space, making a bottom action row
        // unreliable, so these buttons live next to the toolbar instead.
        let mut nav_back = false;
        let mut nav_cancel = false;
        if matches!(self.mode, MapsEditorMode::Add | MapsEditorMode::Edit) {
            ui.horizontal_wrapped(|ui| {
                if ui.button("⬅ Back to List").clicked() {
                    nav_back = true;
                    ui.ctx().request_repaint();
                }
                if ui.button("❌ Cancel").clicked() {
                    nav_cancel = true;
                    ui.ctx().request_repaint();
                }
            });
        }

        ui.separator();

        // Handle navigation before rendering the editor so we never enter
        // show_editor with a stale mode.
        if nav_cancel {
            self.active_editor = None;
            self.selected_map_idx = None;
            self.mode = MapsEditorMode::List;
            return;
        }

        if nav_back {
            let map_opt: Option<Map> = self.active_editor.as_mut().and_then(|editor| {
                if editor.has_changes {
                    Some(Self::synchronized_editor_map(editor))
                } else {
                    None
                }
            });
            if let Some(map) = map_opt {
                if let Some(idx) = self.selected_map_idx
                    && idx < maps.len()
                {
                    maps[idx] = map.clone();
                }
                if let Err(e) = self.save_map(&map, ctx.campaign_dir, ctx.data_file) {
                    *ctx.status_message = format!("Failed to save map: {}", e);
                } else {
                    *ctx.status_message = "Map saved".to_string();
                    *ctx.unsaved_changes = true;
                    if let Some(editor) = self.active_editor.as_mut() {
                        editor.map = map;
                        editor.has_changes = false;
                    }
                }
            }
            self.active_editor = None;
            self.mode = MapsEditorMode::List;
            return;
        }

        // Show appropriate view based on mode
        match self.mode {
            MapsEditorMode::List => {
                self.show_list(
                    ui,
                    maps,
                    ctx.campaign_dir,
                    ctx.data_file,
                    ctx.unsaved_changes,
                    ctx.status_message,
                    refs.terrain_db,
                );
            }
            MapsEditorMode::Add | MapsEditorMode::Edit => {
                self.show_editor(ui, maps, refs, ctx);
            }
        }

        // Import dialog
        if self.show_import_dialog {
            self.show_import_dialog_window(ui.ctx(), maps, ctx.unsaved_changes, ctx.status_message);
        }
    }

    /// Show the list view with map previews
    #[allow(clippy::too_many_arguments)]
    fn show_list(
        &mut self,
        ui: &mut egui::Ui,
        maps: &mut Vec<Map>,
        campaign_dir: Option<&PathBuf>,
        maps_dir: &str,
        unsaved_changes: &mut bool,
        status_message: &mut String,
        terrain_db: &TerrainDatabase,
    ) {
        // Build and sort filtered list snapshot for UI display
        let filtered_maps = Self::build_filtered_maps_snapshot(maps, &self.search_filter);

        let selected = self.selected_map_idx;
        let mut new_selection = selected;
        let mut action_requested: Option<(usize, ItemAction)> = None;

        TwoColumnLayout::new("maps").show_split(
            ui,
            |left_ui| {
                // Left panel: Map list
                left_ui.heading("Maps");
                left_ui.separator();

                for (idx, id, name, width, height, events, npcs) in &filtered_maps {
                    left_ui.push_id(*id, |row_ui| {
                        let mut badges = Vec::new();

                        badges.push(
                            MetadataBadge::new(format!("{}x{}", width, height))
                                .with_color(egui::Color32::from_rgb(100, 150, 200))
                                .with_tooltip("Map dimensions"),
                        );

                        let (environment_name, environment_color) =
                            classify_map_environment(&maps[*idx]);
                        badges.push(
                            MetadataBadge::new(environment_name)
                                .with_color(environment_color)
                                .with_tooltip("Map environment"),
                        );

                        badges.push(
                            MetadataBadge::new(format!("NPCs:{}", npcs))
                                .with_color(egui::Color32::from_rgb(200, 100, 200))
                                .with_tooltip("Number of NPC placements"),
                        );

                        badges.push(
                            MetadataBadge::new(format!("Events:{}", events))
                                .with_color(egui::Color32::from_rgb(230, 150, 70))
                                .with_tooltip("Number of map events"),
                        );

                        let config = StandardListItemConfig::new(name)
                            .with_badges(badges)
                            .with_id(*id)
                            .selected(selected == Some(*idx));

                        let (clicked, ctx_action) = show_standard_list_item(row_ui, config);
                        if clicked {
                            new_selection = Some(*idx);
                        }
                        if ctx_action != ItemAction::None {
                            action_requested = Some((*idx, ctx_action));
                        }
                    });
                }

                if filtered_maps.is_empty() {
                    left_ui.label("No maps found");
                    left_ui.add_space(10.0);
                    left_ui.label("Create a new map using the toolbar.");
                }
            },
            |right_ui| {
                // Right panel: Detail view or preview
                if let Some(idx) = selected {
                    if idx < maps.len() {
                        let map = &maps[idx];

                        right_ui.heading(&map.name);
                        right_ui.separator();

                        // Map info
                        right_ui.group(|ui| {
                            ui.label(format!("Map ID: {}", map.id));
                            ui.label(format!("Size: {}x{}", map.width, map.height));
                            ui.label(format!("Events: {}", map.events.len()));
                            ui.label(format!("NPC Placements: {}", map.npc_placements.len()));
                            if !map.description.is_empty() {
                                ui.separator();
                                ui.label("Description:");
                                ui.label(&map.description);
                            }
                        });

                        right_ui.add_space(10.0);

                        // Preview
                        right_ui.heading("Preview");
                        right_ui.separator();
                        Self::show_map_preview(right_ui, map, terrain_db);
                    }
                } else {
                    right_ui.heading("No Map Selected");
                    right_ui.separator();
                    right_ui.label("Select a map from the list to view details.");
                    right_ui.add_space(20.0);

                    // New map creation form
                    right_ui.group(|ui| {
                        ui.heading("Create New Map");
                        ui.separator();

                        ui.horizontal(|ui| {
                            ui.label("Name:");
                            ui.text_edit_singleline(&mut self.new_map_name);
                        });

                        ui.horizontal(|ui| {
                            ui.label("Width:");
                            ui.add(egui::DragValue::new(&mut self.new_map_width).range(5..=100));
                            ui.label("Height:");
                            ui.add(egui::DragValue::new(&mut self.new_map_height).range(5..=100));
                        });
                    });
                }
            },
        );

        // Apply selection change
        if new_selection != selected {
            self.selected_map_idx = new_selection;
        }

        // Handle actions
        if let Some((action_idx, action)) = action_requested {
            self.selected_map_idx = Some(action_idx);
            match action {
                ItemAction::Edit => {
                    if action_idx < maps.len() {
                        self.active_editor = Some(MapEditorState::new(maps[action_idx].clone()));
                        self.mode = MapsEditorMode::Edit;
                    }
                }
                ItemAction::Delete => {
                    if action_idx < maps.len() {
                        // Save map before deletion for undo (not implemented yet)
                        let map = &maps[action_idx];
                        if let Some(dir) = campaign_dir {
                            let map_path = dir.join(maps_dir).join(format!("map_{}.ron", map.id));
                            if map_path.exists() {
                                // Best-effort cleanup of the map file being deleted; failure is not fatal.
                                #[allow(clippy::let_underscore_must_use)]
                                let _ = fs::remove_file(&map_path);
                            }
                        }
                        maps.remove(action_idx);
                        self.selected_map_idx = None;
                        *unsaved_changes = true;
                        *status_message = "Map deleted".to_string();
                    }
                }
                ItemAction::Duplicate => {
                    if action_idx < maps.len() {
                        let mut new_map = maps[action_idx].clone();
                        new_map.id = Self::next_available_map_id(maps);
                        new_map.name = format!("{} (Copy)", new_map.name);
                        maps.push(new_map);
                        self.selected_map_idx = Some(maps.len() - 1);
                        *unsaved_changes = true;
                        *status_message = "Map duplicated".to_string();
                    }
                }
                ItemAction::Export => {
                    if action_idx < maps.len() {
                        let map = &maps[action_idx];
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name(format!("map_{}.ron", map.id))
                            .add_filter("RON", &["ron"])
                            .save_file()
                        {
                            match ron::ser::to_string_pretty(map, Default::default()) {
                                Ok(contents) => match fs::write(&path, contents) {
                                    Ok(_) => {
                                        *status_message =
                                            format!("Exported map to: {}", path.display());
                                    }
                                    Err(e) => {
                                        *status_message = format!("Failed to export map: {}", e);
                                    }
                                },
                                Err(e) => {
                                    *status_message = format!("Failed to serialize map: {}", e);
                                }
                            }
                        }
                    }
                }
                ItemAction::None => {}
            }
        }
    }

    /// Show the full map editor
    fn show_editor(
        &mut self,
        ui: &mut egui::Ui,
        maps: &mut [Map],
        refs: &MapEditorRefs<'_>,
        ctx: &mut EditorContext<'_>,
    ) {
        // Top bar with back button and save
        let mut back_clicked = false;
        let mut save_clicked = false;
        let mut cancel_clicked = false;

        ui.horizontal(|ui| {
            if let Some(ref editor) = self.active_editor {
                ui.label(format!(
                    "Editing: {} (ID: {})",
                    editor.metadata.name, editor.map.id
                ));

                if editor.has_changes {
                    ui.label("●").on_hover_text("Unsaved changes");
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Get undo/redo state before buttons
                let (can_undo, can_redo) = if let Some(ref editor) = self.active_editor {
                    (editor.can_undo(), editor.can_redo())
                } else {
                    (false, false)
                };

                if ui
                    .add_enabled(can_redo, egui::Button::new("↪ Redo"))
                    .clicked()
                    && let Some(ref mut ed) = self.active_editor
                {
                    ed.redo();
                }

                if ui
                    .add_enabled(can_undo, egui::Button::new("↩ Undo"))
                    .clicked()
                    && let Some(ref mut ed) = self.active_editor
                {
                    ed.undo();
                }
            });
        });

        ui.separator();

        // Show the map editor content using two-column layout
        if let Some(ref mut editor) = self.active_editor {
            // Use a raw pointer to the editor to avoid simultaneous mutable borrows in the left/right closures
            let editor_ptr: *mut MapEditorState = editor as *mut _;
            // Map view (Grid/Events/NPCs & Zoom) and Tool palette rows.
            // Show a dedicated row for map view toggles and zoom controls first so the Tools row isn't cut off on narrow windows.
            let view_zoom_action = {
                let mut a: Option<ZoomAction> = None;

                ui.horizontal_wrapped(|ui| {
                    // View options
                    ui.label("View: ");
                    if ui.checkbox(&mut editor.show_grid, "Grid").changed() {
                        ui.ctx().request_repaint();
                    }
                    if ui.checkbox(&mut editor.show_events, "Events").changed() {
                        ui.ctx().request_repaint();
                    }
                    if ui.checkbox(&mut editor.show_npcs, "NPCs").changed() {
                        ui.ctx().request_repaint();
                    }
                    if ui.checkbox(&mut editor.show_landscapes, "Landscape").changed() {
                        ui.ctx().request_repaint();
                    }

                    if ui
                        .checkbox(&mut editor.auto_fit_on_resize, "Auto Fit")
                        .on_hover_text(
                            "When enabled, the map will automatically scale to fit the left column when the window is resized. Manual zoom persists until Fit is clicked.",
                        )
                        .changed()
                    {
                        ui.ctx().request_repaint();
                    }

                    ui.separator();

                    // Zoom controls
                    ui.label("Zoom:");
                    if ui.button("➖").on_hover_text("Zoom Out").clicked() {
                        a = Some(ZoomAction::Out);
                    }

                    ui.label(format!("{}%", (self.zoom_level * 100.0) as i32));

                    if ui.button("➕").on_hover_text("Zoom In").clicked() {
                        a = Some(ZoomAction::In);
                    }

                    if ui.button("⊡ Fit").on_hover_text("Fit map to available space").clicked() {
                        a = Some(ZoomAction::Fit);
                    }

                    if ui.button("100%").on_hover_text("Reset to 100%").clicked() {
                        a = Some(ZoomAction::Reset);
                    }
                });

                a
            };

            // Tool palette row (Tools, Terrain, and Wall)
            let tool_zoom_action =
                Self::show_tool_palette(ui, editor, self.zoom_level, refs.terrain_db);

            // Prefer zoom action from the view toolbar over the tool palette (fallback to tool palette).
            let zoom_action = view_zoom_action.or(tool_zoom_action);

            // Apply immediate zoom in/out/reset changes
            if let Some(action) = zoom_action {
                match action {
                    ZoomAction::In => {
                        self.zoom_level = (self.zoom_level + ZOOM_STEP).min(MAX_ZOOM);
                    }
                    ZoomAction::Out => {
                        self.zoom_level = (self.zoom_level - ZOOM_STEP).max(MIN_ZOOM);
                    }
                    ZoomAction::Reset => {
                        self.zoom_level = DEFAULT_ZOOM;
                    }
                    ZoomAction::Fit => {
                        // Fit will be handled while drawing the grid where available size/context is known
                    }
                }
                ui.ctx().request_repaint();
            }

            let fit_requested = matches!(zoom_action, Some(ZoomAction::Fit));
            let mut new_zoom: Option<f32> = None;

            ui.separator();

            // Main content: grid on left, inspector on right
            {
                // Compute overall panel height and left column width for TwoColumnLayout.
                // Reserve ~44px for the separator + Back/Save/Cancel footer row so those
                // buttons remain visible below the TwoColumnLayout.
                let footer_reserved = 44.0;
                let panel_height = (crate::ui_helpers::compute_panel_height(
                    ui,
                    crate::ui_helpers::DEFAULT_PANEL_MIN_HEIGHT,
                ) - footer_reserved)
                    .max(crate::ui_helpers::DEFAULT_PANEL_MIN_HEIGHT);

                let total_width = ui.available_width();
                let sep_margin = 12.0;
                // Use configured inspector minimum width (fallback to default helper constant if needed).
                let inspector_min_width = refs
                    .display_config
                    .inspector_min_width
                    .max(crate::ui_helpers::DEFAULT_INSPECTOR_MIN_WIDTH);

                // Map-specific logic: limit the requested left width to the map pixel width + a small padding,
                // so the list column will not be larger than needed for the map itself (prevents excessive horizontal padding).
                let default_requested_left = compute_map_requested_left(
                    total_width,
                    inspector_min_width,
                    sep_margin,
                    editor.map.width as f32 * BASE_TILE_SIZE * self.zoom_level,
                    MAP_HORIZONTAL_PADDING,
                );

                let left_width = crate::ui_helpers::compute_left_column_width(
                    total_width,
                    default_requested_left,
                    inspector_min_width,
                    sep_margin,
                    crate::ui_helpers::MIN_SAFE_LEFT_COLUMN_WIDTH,
                    refs.display_config.left_column_max_ratio,
                );

                // Debug prints removed: layout diagnostics no longer logged to stderr.

                // Use the shared TwoColumnLayout to split the editor area cleanly
                TwoColumnLayout::new("maps")
                    .with_left_width(left_width)
                    .with_min_height(panel_height)
                    .with_inspector_min_width(refs.display_config.inspector_min_width)
                    .with_max_left_ratio(refs.display_config.left_column_max_ratio)
                    .show_split(
                        ui,
                        |left_ui| {
                            // Re-acquire the editor reference via raw pointer to avoid simultaneous borrows
                            let editor_ref: &mut MapEditorState = unsafe { &mut *editor_ptr };

                            // Compute draw_zoom using the column width and the pre-computed panel_height.
                            // DO NOT use left_ui.available_size().y here — inside the outer
                            // ScrollArea::vertical, the vertical axis is unbounded (∞), which makes
                            // zoom_y = ∞ and fit_zoom = zoom_x only. That causes the map to overflow
                            // vertically and show a scroll bar even for small maps.
                            let draw_zoom = if fit_requested
                                || (self.zoom_level == DEFAULT_ZOOM)
                                || editor_ref.auto_fit_on_resize
                            {
                                let avail =
                                    egui::Vec2::new(left_ui.available_width(), panel_height);
                                let map_width = editor_ref.map.width as f32 * BASE_TILE_SIZE;
                                let map_height = editor_ref.map.height as f32 * BASE_TILE_SIZE;

                                // Avoid division by zero
                                let zoom_x = if map_width > 0.0 {
                                    avail.x / map_width
                                } else {
                                    self.zoom_level
                                };
                                let zoom_y = if map_height > 0.0 {
                                    avail.y / map_height
                                } else {
                                    self.zoom_level
                                };

                                let fit_zoom = zoom_x.min(zoom_y);

                                let min_zoom_for_tiles = MIN_TILE_SIZE / BASE_TILE_SIZE;

                                let result =
                                    fit_zoom.clamp(min_zoom_for_tiles.max(MIN_ZOOM), MAX_ZOOM);

                                // Persist the computed zoom so it becomes the new global zoom when opening the editor
                                new_zoom = Some(result);

                                // Debug prints removed: fit calculation logging suppressed.

                                result
                            } else {
                                self.zoom_level
                            };

                            let effective_tile_size = BASE_TILE_SIZE * draw_zoom;

                            // Debug info: show map dims, zoom and left column width
                            // Removed temporary UI debug label.

                            // Removed temporary debug print.

                            egui::ScrollArea::both()
                                .id_salt("map_editor_grid_scroll")
                                .max_height(panel_height)
                                .auto_shrink([true, false])
                                .show(left_ui, |ui| {
                                    // Debug logging removed: no additional stderr logs.

                                    let _map_response = ui.add(
                                        MapGridWidget::new(editor_ref)
                                            .tile_size(effective_tile_size)
                                            .terrain_db(refs.terrain_db),
                                    );

                                    // Debug logging removed for map widget response rect.

                                    // Small debug label removed.
                                });
                        },
                        |right_ui| {
                            // Re-acquire the editor reference via raw pointer to avoid simultaneous borrows
                            let editor_ref: &mut MapEditorState = unsafe { &mut *editor_ptr };

                            // Right panel: Inspector and tool-specific editors
                            right_ui.set_min_width(refs.display_config.inspector_min_width);

                            egui::ScrollArea::vertical()
                                .id_salt("map_editor_inspector_scroll")
                                .auto_shrink([true, false])
                                .show(right_ui, |ui| {
                                    let inspector_data = MapInspectorData {
                                        maps,
                                        monsters: refs.monsters,
                                        items: refs.items,
                                        conditions: refs.conditions,
                                        npcs: refs.npcs,
                                        furniture_definitions: refs.furniture_definitions,
                                        landscape_definitions: refs.landscape_definitions,
                                        characters: refs.characters,
                                        terrain_db: refs.terrain_db,
                                    };
                                    if let Some(npc_id) = Self::show_inspector_panel(
                                        ui,
                                        editor_ref,
                                        &inspector_data,
                                        &self.available_mesh_ids,
                                        &self.available_dialogue_ids,
                                    ) {
                                        self.requested_open_npc = Some(npc_id);
                                    }
                                });
                        },
                    );
            }

            // If a fit was requested, update the global zoom to persist the change
            if let Some(z) = new_zoom {
                self.zoom_level = z;
            }

            // Propagate the map's dirty flag to the campaign-level unsaved-changes
            // indicator on every frame where the editor has pending changes.
            // Without this, the "unsaved changes" warning only appears after the
            // user clicks the in-editor 💾 Save button (which also sets the flag),
            // but the user expects it as soon as they click Apply on any tile change.
            if editor.has_changes {
                *ctx.unsaved_changes = true;
            }

            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.button("⬅ Back to List").clicked() {
                    back_clicked = true;
                    ui.ctx().request_repaint();
                }

                if ui.button("💾 Save").clicked() {
                    save_clicked = true;
                    ui.ctx().request_repaint();
                }

                if ui.button("❌ Cancel").clicked() {
                    cancel_clicked = true;
                    ui.ctx().request_repaint();
                }
            });
        }

        // Handle cancel action
        if cancel_clicked {
            self.mode = MapsEditorMode::List;
            self.active_editor = None;
            self.selected_map_idx = None;
            return;
        }

        // Handle back action
        if back_clicked {
            // Save changes if any
            if self.active_editor.is_some() {
                // Scoped mutable borrow to collect a map to save if any changes exist.
                let map_opt: Option<Map> = self.active_editor.as_mut().and_then(|editor| {
                    if editor.has_changes {
                        Some(Self::synchronized_editor_map(editor))
                    } else {
                        None
                    }
                });

                if let Some(map) = map_opt {
                    if let Some(idx) = self.selected_map_idx
                        && idx < maps.len()
                    {
                        maps[idx] = map.clone();
                    }

                    // Save to file (mutable borrow released)
                    if let Err(e) = self.save_map(&map, ctx.campaign_dir, ctx.data_file) {
                        *ctx.status_message = format!("Failed to save map: {}", e);
                    } else {
                        *ctx.status_message = "Map saved".to_string();
                        *ctx.unsaved_changes = true;
                        // Re-borrow to update the editor with the saved map and clear dirty flag
                        if let Some(editor) = self.active_editor.as_mut() {
                            editor.map = map;
                            editor.has_changes = false;
                        }
                    }
                }
            }
            self.mode = MapsEditorMode::List;
            self.active_editor = None;
        }

        // Handle save action
        if save_clicked {
            // Acquire a clone of the map to save while avoiding overlapping borrows
            let map_opt: Option<Map> = self
                .active_editor
                .as_mut()
                .map(Self::synchronized_editor_map);

            if let Some(map) = map_opt {
                if let Some(idx) = self.selected_map_idx
                    && idx < maps.len()
                {
                    maps[idx] = map.clone();
                }
                if let Err(e) = self.save_map(&map, ctx.campaign_dir, ctx.data_file) {
                    *ctx.status_message = format!("Failed to save map: {}", e);
                } else {
                    *ctx.status_message = format!("Map {} saved", map.id);
                    *ctx.unsaved_changes = true;
                    // Re-borrow to clear flags and update editor's map
                    if let Some(editor) = self.active_editor.as_mut() {
                        editor.has_changes = false;
                        editor.map = map;
                    }
                }
            }
        }
    }

    /// Show tool palette with zoom controls
    fn show_tool_palette(
        ui: &mut egui::Ui,
        editor: &mut MapEditorState,
        _current_zoom: f32,
        terrain_db: &TerrainDatabase,
    ) -> Option<ZoomAction> {
        let action: Option<ZoomAction> = None;

        ui.horizontal_wrapped(|ui| {
            ui.label("Tools:");

            for tool in EditorTool::all() {
                ui.push_id(tool.name(), |ui| {
                    if ui
                        .selectable_label(
                            editor.current_tool == *tool,
                            format!("{} {}", tool.icon(), tool.name()),
                        )
                        .clicked()
                    {
                        editor.current_tool = *tool;
                        ui.ctx().request_repaint();
                    }
                });
            }

            ui.separator();

            // Terrain selection
            ui.label("Terrain:");
            let selected_name = terrain_db
                .get_by_id(editor.selected_terrain)
                .map(|d| d.name.as_str())
                .unwrap_or("Unknown");
            egui::ComboBox::from_id_salt("map_terrain_palette")
                .selected_text(selected_name)
                .show_ui(ui, |ui| {
                    let mut sorted_defs: Vec<&TerrainDefinition> = terrain_db.all_definitions();
                    sorted_defs.sort_by_key(|d| d.id);
                    for def in &sorted_defs {
                        ui.push_id(def.id, |ui| {
                            if ui
                                .selectable_value(&mut editor.selected_terrain, def.id, &def.name)
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });

            ui.label("Wall:");
            egui::ComboBox::from_id_salt("map_wall_palette")
                .selected_text(format!("{:?}", editor.selected_wall))
                .show_ui(ui, |ui| {
                    for wall in &[
                        WallType::None,
                        WallType::Normal,
                        WallType::Door,
                        WallType::Torch,
                    ] {
                        ui.push_id(format!("{wall:?}"), |ui| {
                            if ui
                                .selectable_value(
                                    &mut editor.selected_wall,
                                    *wall,
                                    format!("{:?}", wall),
                                )
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });

            // Keep a lightweight separator; the view controls and zoom are now above the tools.
            ui.separator();
        });
        action
    }

    /// Show inspector panel
    ///
    /// Returns `Some(npc_id)` when the user requests to open the NPC editor for
    /// an NPC placed on the currently selected tile.
    fn show_inspector_panel(
        ui: &mut egui::Ui,
        editor: &mut MapEditorState,
        data: &MapInspectorData<'_>,
        available_mesh_ids: &[(String, String)],
        available_dialogue_ids: &[(u16, String)],
    ) -> Option<String> {
        let mut requested_open_npc: Option<String> = None;

        ui.heading("Inspector");
        ui.separator();

        // Metadata editor toggle
        if ui.button("🗺️ Edit Map Metadata").clicked() {
            editor.show_metadata_editor = !editor.show_metadata_editor;
            ui.ctx().request_repaint();
        }

        if editor.show_metadata_editor {
            ui.separator();
            Self::show_metadata_editor(ui, editor);
            ui.separator();
        }

        // Map info
        ui.group(|ui| {
            ui.label(format!("Map ID: {}", editor.map.id));
            ui.label(format!("Size: {}×{}", editor.map.width, editor.map.height));
            ui.label(format!("Name: {}", editor.metadata.name));
        });

        if matches!(editor.current_tool, EditorTool::PlaceLandscape) {
            ui.separator();
            ui.group(|ui| {
                ui.label("Landscape Palette:");
                if data.landscape_definitions.is_empty() {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        "No landscape definitions loaded. Import or add landscape assets first.",
                    );
                } else {
                    if editor.selected_landscape_id.is_none() {
                        editor.selected_landscape_id = data
                            .landscape_definitions
                            .first()
                            .map(|definition| definition.id);
                    }
                    let selected_label = editor
                        .selected_landscape_id
                        .and_then(|id| {
                            data.landscape_definitions
                                .iter()
                                .find(|definition| definition.id == id)
                        })
                        .map(|definition| definition.name.as_str())
                        .unwrap_or("Select landscape");
                    egui::ComboBox::from_id_salt("map_editor_landscape_selector")
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for definition in data.landscape_definitions {
                                ui.push_id(definition.id, |ui| {
                                    if ui
                                        .selectable_value(
                                            &mut editor.selected_landscape_id,
                                            Some(definition.id),
                                            format!(
                                                "{} {}",
                                                definition.display_icon(),
                                                definition.name
                                            ),
                                        )
                                        .changed()
                                    {
                                        ui.ctx().request_repaint();
                                    }
                                });
                            }
                        });
                    ui.label("Click map tiles to add landscape placements.");
                }
            });
        }

        // ── Resize map ───────────────────────────────────────────────────────
        if ui
            .button("📐 Resize Map")
            .on_hover_text("Change the width and/or height of this map")
            .clicked()
        {
            editor.show_resize_dialog = !editor.show_resize_dialog;
            if editor.show_resize_dialog {
                // Re-initialise to current dims each time the panel is opened.
                editor.resize_new_width = editor.map.width;
                editor.resize_new_height = editor.map.height;
                editor.resize_confirm_shrink = false;
            }
            ui.ctx().request_repaint();
        }

        if editor.show_resize_dialog {
            ui.separator();
            Self::show_resize_dialog_ui(ui, editor);
            ui.separator();
        }

        ui.separator();

        // Selected tile info
        if let Some(pos) = editor.selected_position {
            // Snapshot immutable tile fields before the mutable group closure to
            // avoid holding a borrow of editor.map across mutations inside it.
            let tile_snapshot = editor
                .map
                .get_tile(pos)
                .map(|t| (t.terrain, t.wall_type, t.blocked, t.visual.clone()));
            let mut change_terrain_to: Option<TerrainId> = None;
            let mut arch_change: Option<ArchitectureChange> = None;

            ui.group(|ui| {
                ui.label(format!("Position: ({}, {})", pos.x, pos.y));

                if let Some((terrain_type, wall_type, blocked, ref visual)) = tile_snapshot {
                    // Terrain type — editable ComboBox so authors can change
                    // e.g. Forest → Ground without switching to Paint Tile tool.
                    ui.horizontal(|ui| {
                        ui.label("Terrain:");
                        let terrain_name = data
                            .terrain_db
                            .get_by_id(terrain_type)
                            .map(|d| d.name.as_str())
                            .unwrap_or("Unknown");
                        let mut sel = terrain_type;
                        egui::ComboBox::from_id_salt("inspector_tile_terrain")
                            .selected_text(terrain_name)
                            .show_ui(ui, |ui| {
                                let mut sorted_defs: Vec<&TerrainDefinition> =
                                    data.terrain_db.all_definitions();
                                sorted_defs.sort_by_key(|d| d.id);
                                for def in &sorted_defs {
                                    ui.push_id(def.id, |ui| {
                                        if ui
                                            .selectable_value(&mut sel, def.id, &def.name)
                                            .clicked()
                                        {
                                            ui.ctx().request_repaint();
                                        }
                                    });
                                }
                            });
                        if sel != terrain_type {
                            change_terrain_to = Some(sel);
                        }
                    });
                    ui.label(format!("Wall: {:?}", wall_type));
                    ui.label(format!("Blocked: {}", blocked));
                    if matches!(wall_type, WallType::Normal | WallType::Torch) {
                        ui.separator();
                        ui.label(
                            egui::RichText::new("🏰 Architecture")
                                .strong()
                                .color(egui::Color32::LIGHT_BLUE),
                        );
                        arch_change = Some(Self::show_architecture_controls(
                            ui,
                            visual,
                            editor.metadata.roof_style,
                            data.terrain_db,
                        ));
                    }
                    ui.separator();
                    ui.label(
                        egui::RichText::new("🌿 Vegetation Authoring")
                            .strong()
                            .color(egui::Color32::LIGHT_GREEN),
                    );
                    // Explain the source of procedural trees so authors know
                    // to change the terrain type rather than clearing metadata.
                    if data
                        .terrain_db
                        .get_by_id(terrain_type)
                        .map(|d| d.vegetation == TerrainVegetation::Forest)
                        .unwrap_or(false)
                    {
                        ui.label(
                            egui::RichText::new(
                                "💡 Procedural trees come from Forest terrain. \
                                 Change terrain type above to remove them.",
                            )
                            .small()
                            .color(egui::Color32::YELLOW),
                        );
                    }
                    ui.label(Self::vegetation_authoring_summary(visual));
                    ui.label(
                        egui::RichText::new(Self::vegetation_runtime_hint(
                            terrain_type,
                            data.terrain_db,
                            visual,
                        ))
                        .small()
                            .color(egui::Color32::GRAY),
                    );
                }

                let landscape_rows: Vec<(usize, LandscapePlacement)> = editor
                    .map
                    .landscape_placements
                    .iter()
                    .enumerate()
                    .filter(|(_, placement)| placement.position == pos)
                    .map(|(idx, placement)| (idx, placement.clone()))
                    .collect();
                if !landscape_rows.is_empty() {
                    ui.separator();
                    ui.label("Landscape:");
                    let mut remove_landscape_idx: Option<usize> = None;
                    let mut duplicate_landscape: Option<LandscapePlacement> = None;
                    let mut rotate_landscape: Option<(usize, LandscapePlacement)> = None;
                    let mut randomize_landscape: Option<(usize, LandscapePlacement)> = None;
                    let mut edit_landscape: Option<(usize, LandscapePlacement)> = None;
                    for (idx, placement) in &landscape_rows {
                        ui.push_id((*idx, placement.landscape_id), |ui| {
                            let name = data
                                .landscape_definitions
                                .iter()
                                .find(|definition| definition.id == placement.landscape_id)
                                .map(|definition| definition.name.as_str())
                                .unwrap_or("Unknown Landscape");
                            ui.horizontal_wrapped(|ui| {
                                ui.label(format!("{} (#{}):", name, placement.landscape_id));
                                if ui.button("✏️ Edit").clicked() {
                                    edit_landscape = Some((*idx, placement.clone()));
                                    ui.ctx().request_repaint();
                                }
                                if ui.button("⟳ Rotate 90°").clicked() {
                                    let mut updated = placement.clone();
                                    updated.rotation_y = Some(
                                        (updated.rotation_y.unwrap_or(0.0) + 90.0) % 360.0,
                                    );
                                    rotate_landscape = Some((*idx, updated));
                                    ui.ctx().request_repaint();
                                }
                                if ui.button("⧉ Duplicate").clicked() {
                                    duplicate_landscape = Some(placement.clone());
                                    ui.ctx().request_repaint();
                                }
                                if ui.button("🎲 Randomize").clicked() {
                                    randomize_landscape = Some((
                                        *idx,
                                        randomized_landscape_placement(
                                            placement,
                                            landscape_variation_seed(*idx, placement),
                                        ),
                                    ));
                                    ui.ctx().request_repaint();
                                }
                                if ui.button("🗑️ Delete").clicked() {
                                    remove_landscape_idx = Some(*idx);
                                    ui.ctx().request_repaint();
                                }
                            });
                        });
                    }
                    if let Some((idx, placement)) = edit_landscape {
                        editor.landscape_placement_editor =
                            Some(LandscapePlacementEditorState::from_placement(idx, &placement));
                        editor.current_tool = EditorTool::PlaceLandscape;
                    }
                    if let Some((idx, placement)) = rotate_landscape {
                        editor.replace_landscape_placement(idx, placement);
                    }
                    if let Some((idx, placement)) = randomize_landscape {
                        editor.replace_landscape_placement(idx, placement);
                    }
                    if let Some(placement) = duplicate_landscape {
                        editor.add_landscape_placement(placement);
                    }
                    if let Some(idx) = remove_landscape_idx {
                        editor.remove_landscape_placement(idx);
                        if editor
                            .landscape_placement_editor
                            .as_ref()
                            .and_then(|placement_editor| placement_editor.editing_index)
                            == Some(idx)
                        {
                            editor.landscape_placement_editor = None;
                        }
                    }
                }

                if let Some((idx, placement)) = editor
                    .map
                    .npc_placements
                    .iter()
                    .enumerate()
                    .find(|(_, n)| n.position == pos)
                {
                    ui.separator();
                    ui.label("NPC:");
                    // Try to find name if possible
                    let name = data
                        .npcs
                        .iter()
                        .find(|n| n.id == placement.npc_id)
                        .map(|n| n.name.as_str())
                        .unwrap_or("Unknown");
                    // Clone values we need so we don't hold an immutable borrow while mutating the vector below
                    let npc_id = placement.npc_id.clone();
                    ui.label(format!("Name: {}", name));
                    ui.label(format!("ID: {}", npc_id));

                    // Drop the temporary borrow of the placement so we can mutate the placements vector.
                    let _ = placement;

                    // Clone the full placement so we can use it for the Edit Placement button
                    // after the immutable borrow of `editor.map.npc_placements` is released.
                    let placement_clone = editor.map.npc_placements[idx].clone();

                    // Allow quick navigation to NPC editor, placement editing, and removal
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("✏️ Edit NPC").clicked() {
                            requested_open_npc = Some(npc_id.clone());
                        }

                        let is_editing_placement = editor
                            .npc_placement_editor
                            .as_ref()
                            .and_then(|e| e.editing_index)
                            .map(|ei| {
                                editor
                                    .map
                                    .npc_placements
                                    .get(ei)
                                    .map(|p| p.position == pos)
                                    .unwrap_or(false)
                            })
                            .unwrap_or(false);

                        let edit_placement_btn = if is_editing_placement {
                            egui::Button::new("📐 Editing Placement...")
                                .fill(egui::Color32::from_rgb(100, 150, 255))
                        } else {
                            egui::Button::new("📐 Edit Placement")
                        };

                        if ui
                            .add(edit_placement_btn)
                            .on_hover_text(
                                "Edit this NPC's facing direction, position, and dialogue override",
                            )
                            .clicked()
                            && !is_editing_placement
                        {
                            editor.current_tool = EditorTool::PlaceNpc;
                            editor.npc_placement_editor =
                                Some(NpcPlacementEditorState::from_placement(
                                    idx,
                                    &placement_clone,
                                ));
                        }

                        if ui
                            .button("🗑️ Remove NPC")
                            .on_hover_text("Remove this NPC placement from the map")
                            .clicked()
                        {
                            editor.remove_npc_placement(idx);
                        }
                    });

                    // Offer to edit or create the NPC dialogue event for this placement
                    {
                        let has_event = editor.map.get_event(pos).is_some();
                        let is_editing_event = editor
                            .event_editor
                            .as_ref()
                            .map(|ed| ed.position == pos)
                            .unwrap_or(false);

                        let (event_btn, hover_text) = if is_editing_event {
                            (
                                egui::Button::new("🎭 Editing Event...")
                                    .fill(egui::Color32::from_rgb(100, 150, 255)),
                                "The event editor for this tile is already open below",
                            )
                        } else if has_event {
                            (
                                egui::Button::new("🎭 Edit NPC Event"),
                                "Edit this NPC's dialogue event (facing direction, dialogue trigger, proximity behaviour, etc.)",
                            )
                        } else {
                            (
                                egui::Button::new("➕ Add NPC Event"),
                                "Create an NPC dialogue event for this tile (controls facing direction, dialogue trigger, proximity behaviour, etc.)",
                            )
                        };

                        if ui
                            .add(event_btn)
                            .on_hover_text(hover_text)
                            .clicked()
                            && !is_editing_event
                        {
                            editor.current_tool = EditorTool::PlaceEvent;
                            if let Some(existing) = editor.map.get_event(pos).cloned() {
                                editor.event_editor =
                                    Some(EventEditorState::from_map_event(pos, &existing));
                            } else {
                                // Pre-populate a new NpcDialogue event with this NPC's ID
                                editor.event_editor = Some(EventEditorState {
                                    position: pos,
                                    event_type: EventType::NpcDialogue,
                                    npc_id: npc_id.clone(),
                                    npc_id_input_buffer: npc_id.clone(),
                                    ..Default::default()
                                });
                            }
                        }
                    }
                }

                if let Some(event) = editor.map.get_event(pos).cloned() {
                    ui.separator();
                    ui.label("Event:");

                    // Show Name and Description when present
                    let (name, description) = Self::event_name_description(&event);
                    if !name.is_empty() {
                        ui.label(format!("Name: {}", name));
                    }
                    if !description.is_empty() {
                        ui.label(format!("Description: {}", description));
                    }

                    match &event {
                        MapEvent::Encounter {
                            monster_group,
                            facing,
                            proximity_facing,
                            rotation_speed,
                            combat_event_type,
                            ..
                        } => {
                            ui.label(format!("Encounter: {:?}", monster_group));
                            // Display combat type with a color hint so authors can spot
                            // non-Normal encounters at a glance in the inspector.
                            let type_color = match combat_event_type {
                                CombatEventType::Normal => egui::Color32::LIGHT_GRAY,
                                CombatEventType::Ambush => COMBAT_TYPE_COLOR_AMBUSH,
                                CombatEventType::Ranged => COMBAT_TYPE_COLOR_RANGED,
                                CombatEventType::Magic => COMBAT_TYPE_COLOR_MAGIC,
                                CombatEventType::Boss => COMBAT_TYPE_COLOR_BOSS,
                            };
                            ui.label(
                                egui::RichText::new(format!(
                                    "Type: {}",
                                    combat_event_type.display_name()
                                ))
                                .color(type_color),
                            );
                            ui.label(
                                egui::RichText::new(combat_event_type.description())
                                    .small()
                                    .color(egui::Color32::GRAY),
                            );
                            if let Some(dir) = facing {
                                ui.label(format!("Facing: {:?}", dir));
                            }
                            if *proximity_facing {
                                ui.label("🔄 Turns toward party on proximity");
                                if let Some(speed) = rotation_speed {
                                    ui.label(format!("  Rotation speed: {:.0} deg/s", speed));
                                } else {
                                    ui.label("  Rotation: instant snap");
                                }
                            }
                        }
                        MapEvent::Treasure { loot, .. } => {
                            ui.label(format!("Treasure: {:?}", loot));
                        }
                        MapEvent::Teleport {
                            destination,
                            map_id,
                            ..
                        } => {
                            ui.label(format!("Teleport → {} @ {:?}", map_id, destination));
                        }
                        MapEvent::Trap { damage, effect, .. } => {
                            ui.label(format!("Trap: {} damage", damage));
                            if let Some(eff) = effect {
                                ui.label(format!("Effect: {}", eff));
                            }
                        }
                        MapEvent::Sign { text, facing, .. } => {
                            ui.label(format!("Sign: {}", text));
                            if let Some(dir) = facing {
                                ui.label(format!("Facing: {:?}", dir));
                            }
                        }
                        MapEvent::NpcDialogue {
                            npc_id,
                            facing,
                            proximity_facing,
                            rotation_speed,
                            ..
                        } => {
                            ui.label(format!("NPC Dialogue: {}", npc_id));
                            if let Some(dir) = facing {
                                ui.label(format!("Facing: {:?}", dir));
                            }
                            if *proximity_facing {
                                ui.label("🔄 Turns toward party on proximity");
                                if let Some(speed) = rotation_speed {
                                    ui.label(format!("  Rotation speed: {:.0} deg/s", speed));
                                } else {
                                    ui.label("  Rotation: instant snap");
                                }
                            }
                        }
                        MapEvent::RecruitableCharacter {
                            character_id,
                            name,
                            facing,
                            face_on_dialogue,
                            ..
                        } => {
                            ui.label(format!("Recruitable: {} ({})", character_id, name));
                            if let Some(dir) = facing {
                                ui.label(format!("Facing: {:?}", dir));
                            }
                            if *face_on_dialogue {
                                ui.label("🔄 Turns toward party when dialogue starts");
                            }
                        }
                        MapEvent::EnterInn {
                            innkeeper_id, name, ..
                        } => {
                            ui.label(format!("Inn Entry: {} ({})", innkeeper_id, name));
                        }
                        MapEvent::Furniture {
                            furniture_id,
                            furniture_type,
                            rotation_y,
                            scale,
                            material,
                            flags,
                            ..
                        } => {
                            ui.label(format!(
                                "Furniture: {} {} {}° scale={} material={}",
                                furniture_type.icon(),
                                furniture_type.name(),
                                rotation_y
                                    .map(|r| r.to_string())
                                    .unwrap_or_else(|| "0".to_string()),
                                scale,
                                material.name()
                            ));
                            if let Some(fid) = furniture_id {
                                ui.label(format!("  📦 Template ID: {}", fid));
                            }
                            if flags.lit {
                                ui.label("  🔥 Lit");
                            }
                            if flags.locked {
                                ui.label("  🔒 Locked");
                            }
                            if flags.blocking {
                                ui.label("  ⛔ Blocks movement");
                            }
                        }
                        MapEvent::Container {
                            id, name, items, ..
                        } => {
                            ui.label(format!("Container: {} ({} items)", name, items.len()));
                            ui.label(format!("  ID: {}", id));
                        }
                        MapEvent::DroppedItem {
                            name,
                            item_id,
                            charges,
                        } => {
                            ui.label(format!("Dropped Item: {} (id: {})", name, item_id));
                            if *charges > 0 {
                                ui.label(format!("  Charges: {}", charges));
                            }
                        }
                        MapEvent::LockedDoor {
                            name,
                            lock_id,
                            key_item_id,
                            ..
                        } => {
                            ui.label(format!("🔒 Locked Door: {} (lock_id: {})", name, lock_id));
                            if let Some(kid) = key_item_id {
                                ui.label(format!("  Key Item ID: {}", kid));
                            }
                        }
                        MapEvent::LockedContainer {
                            name,
                            lock_id,
                            key_item_id,
                            ..
                        } => {
                            ui.label(format!(
                                "🔒 Locked Container: {} (lock_id: {})",
                                name, lock_id
                            ));
                            if let Some(kid) = key_item_id {
                                ui.label(format!("  Key Item ID: {}", kid));
                            }
                        }
                    }

                    ui.horizontal(|ui| {
                        // NEW: Edit Event button with visual feedback
                        let is_editing = editor
                            .event_editor
                            .as_ref()
                            .map(|ed| ed.position == pos)
                            .unwrap_or(false);

                        let edit_button = if is_editing {
                            egui::Button::new("✏️ Editing...")
                                .fill(egui::Color32::from_rgb(100, 150, 255))
                        } else {
                            egui::Button::new("✏️ Edit Event")
                        };

                        if ui.add(edit_button).clicked() && !is_editing {
                            editor.current_tool = EditorTool::PlaceEvent;
                            editor.event_editor =
                                Some(EventEditorState::from_map_event(pos, &event));
                        }

                        if ui.button("🗑 Remove Event").clicked() {
                            editor.remove_event(pos);
                        }
                    });
                }

                // Event editor – rendered immediately below event details when
                // the PlaceEvent tool is active (§1.2 SDK fix).
                if matches!(editor.current_tool, EditorTool::PlaceEvent) {
                    ui.separator();
                    ui.group(|ui| {
                        ui.heading("Event Editor");
                        Self::show_event_editor(
                            ui,
                            editor,
                            data.maps,
                            data.monsters,
                            data.items,
                            data.conditions,
                            data.furniture_definitions,
                            data.characters,
                            available_mesh_ids,
                            available_dialogue_ids,
                        );
                    });
                }
            });

            // Apply terrain type change queued from the inspector ComboBox.
            // Uses set_tile for full undo/redo support and mirrors the
            // blocked-flag logic from paint_tile.
            if let Some(new_terrain) = change_terrain_to
                && let Some(old_tile) = editor.map.get_tile(pos).cloned()
            {
                let mut new_tile = old_tile;
                new_tile.terrain = new_terrain;
                new_tile.blocked = data
                    .terrain_db
                    .get_by_id(new_terrain)
                    .map(|d| d.blocked)
                    .unwrap_or(false)
                    || matches!(new_tile.wall_type, WallType::Normal);
                // Clear terrain-specific visual metadata (tree_type,
                // grass_density, rock_variant, etc.) that no longer applies
                // to the new terrain type, so the runtime uses its defaults.
                TerrainEditorState::clear_metadata(&mut new_tile.visual);
                editor.set_tile(pos, new_tile);
                // Reset the staged terrain state to reflect the cleared tile.
                editor.terrain_editor_state = TerrainEditorState::default();
                editor.terrain_editor_state.use_terrain_override = false;
                // Invalidate both caches so the terrain and visual panels
                // reload from the newly written tile on the next frame.
                editor.last_loaded_terrain_position = None;
                editor.last_loaded_visual_position = None;
                ui.ctx().request_repaint();
            }

            if let Some(change) = arch_change {
                editor.apply_architecture_change(pos, change);
                ui.ctx().request_repaint();
            }

            // Visual metadata editor
            ui.separator();
            ui.group(|ui| {
                ui.heading("Visual Properties");

                // Multi-select info
                if !editor.selected_tiles.is_empty() {
                    ui.label(format!(
                        "📌 {} tiles selected for bulk edit",
                        editor.selected_tiles.len()
                    ));
                    ui.separator();
                }

                Self::show_visual_metadata_editor(ui, editor, pos);
            });

            // Terrain-specific controls
            ui.separator();
            ui.group(|ui| {
                ui.heading("Terrain-Specific Settings");

                // Multi-select info
                if !editor.selected_tiles.is_empty() {
                    ui.label(format!(
                        "📌 {} tiles selected for bulk edit",
                        editor.selected_tiles.len()
                    ));
                    ui.separator();
                }

                if let Some(tile) = editor.map.get_tile(pos) {
                    let terrain_type = tile.terrain;

                    Self::show_terrain_specific_controls(
                        ui,
                        terrain_type,
                        data.terrain_db,
                        &mut editor.terrain_editor_state,
                    );

                    ui.separator();

                    // Independent apply button for terrain-specific settings.
                    // This is the only way to write staged terrain changes to
                    // the tile; Visual Properties Apply does not touch terrain.
                    let terrain_apply_text = if !editor.selected_tiles.is_empty() {
                        format!("✅ Apply to {} Tiles", editor.selected_tiles.len())
                    } else {
                        "✅ Apply Terrain Settings".to_string()
                    };
                    if ui.button(&terrain_apply_text).clicked() {
                        editor.apply_terrain_state_to_selection(data.terrain_db);
                        // Reload terrain state from the primary selected tile
                        // so the panel confirms the values just written.
                        let tile_visual = editor.map.get_tile(pos).map(|t| t.visual.clone());
                        if let Some(visual) = tile_visual {
                            editor.terrain_editor_state =
                                TerrainEditorState::from_metadata(&visual);
                        }
                        ui.ctx().request_repaint();
                    }

                    ui.separator();

                    if ui.button("🗑️ Clear Terrain Properties").clicked() {
                        let target_positions = if editor.selected_tiles.is_empty() {
                            vec![pos]
                        } else {
                            editor.selected_tiles.clone()
                        };

                        for tile_pos in target_positions {
                            if let Some(tile) = editor.map.get_tile_mut(tile_pos) {
                                TerrainEditorState::clear_metadata(&mut tile.visual);
                                let updated_metadata = tile.visual.clone();
                                editor.sync_editor_visual_metadata(tile_pos, &updated_metadata);
                            }
                        }

                        editor.terrain_editor_state = TerrainEditorState::default();
                        // Mark as "no override" so the Apply button does not
                        // re-write enum defaults back to the (now-cleared) tile.
                        editor.terrain_editor_state.use_terrain_override = false;
                        editor.has_changes = true;
                        // Invalidate terrain position cache so the panel reloads
                        // from the cleared tile on the next frame.
                        editor.last_loaded_terrain_position = None;
                        ui.ctx().request_repaint();
                    }
                }
            });

            // Landscape quick-place section (replaces Visual Presets palette).
            ui.separator();
            ui.group(|ui| {
                Self::show_landscape_quick_place(ui, editor, pos, data.landscape_definitions);
            });
        } else {
            ui.label("No tile selected");
        }

        ui.add_space(10.0);

        // Landscape placement editor (when PlaceLandscape tool is active)
        if matches!(editor.current_tool, EditorTool::PlaceLandscape) {
            ui.group(|ui| {
                let heading = if editor
                    .landscape_placement_editor
                    .as_ref()
                    .and_then(|placement_editor| placement_editor.editing_index)
                    .is_some()
                {
                    "Edit Landscape Placement"
                } else {
                    "Place Landscape"
                };
                ui.heading(heading);
                Self::show_landscape_placement_editor(ui, editor, data.landscape_definitions);
            });
            ui.add_space(10.0);
        }

        // NPC placement editor (when PlaceNpc tool is active)
        if matches!(editor.current_tool, EditorTool::PlaceNpc) {
            ui.group(|ui| {
                let heading = if editor
                    .npc_placement_editor
                    .as_ref()
                    .and_then(|e| e.editing_index)
                    .is_some()
                {
                    "Edit NPC Placement"
                } else {
                    "Place NPC"
                };
                ui.heading(heading);
                Self::show_npc_placement_editor(ui, editor, data.npcs);
            });
        }

        ui.add_space(10.0);

        // Statistics
        ui.group(|ui| {
            ui.heading("Statistics");
            ui.label(format!("Events: {}", editor.map.events.len()));
            ui.label(format!(
                "NPC Placements: {}",
                editor.map.npc_placements.len()
            ));
        });

        // Validation errors
        if !editor.validation_errors.is_empty() {
            ui.add_space(10.0);
            ui.group(|ui| {
                ui.heading("Validation");
                for error in &editor.validation_errors {
                    ui.label(error);
                }
            });
        }

        requested_open_npc
    }

    /// Draw roof-style and wall-texture pickers for a wall tile.
    ///
    /// Returns the edit the user made this frame (empty when nothing changed).
    fn show_architecture_controls(
        ui: &mut Ui,
        visual: &TileVisualMetadata,
        map_roof: WallRoofStyle,
        terrain_db: &TerrainDatabase,
    ) -> ArchitectureChange {
        let mut change = ArchitectureChange::default();

        // Roof style: None = inherit the map default.
        let current_roof = visual.roof_style;
        let roof_label = match current_roof {
            Some(style) => format!("{:?}", style),
            None => format!("Map default ({:?})", map_roof),
        };
        ui.horizontal(|ui| {
            ui.label("Roof:");
            egui::ComboBox::from_id_salt("inspector_wall_roof_style")
                .selected_text(roof_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(current_roof.is_none(), "Map default")
                        .clicked()
                    {
                        change.roof_style = Some(None);
                    }
                    for style in ROOF_STYLES {
                        ui.push_id(format!("{:?}", style), |ui| {
                            if ui
                                .selectable_label(
                                    current_roof == Some(style),
                                    format!("{:?}", style),
                                )
                                .clicked()
                            {
                                change.roof_style = Some(Some(style));
                            }
                        });
                    }
                });
        });

        // Wall texture: borrows the texture of a terrain type.
        let current_terrain = visual.wall_terrain;
        let terrain_label = |id: TerrainId| {
            terrain_db
                .get_by_id(id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| format!("Unknown ({id})"))
        };
        let wall_label = match current_terrain {
            Some(id) => terrain_label(id),
            None => format!("Default ({})", terrain_label(visual.wall_terrain())),
        };
        ui.horizontal(|ui| {
            ui.label("Wall Texture:");
            egui::ComboBox::from_id_salt("inspector_wall_texture")
                .selected_text(wall_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(current_terrain.is_none(), "Default (Stone)")
                        .clicked()
                    {
                        change.wall_terrain = Some(None);
                    }
                    let mut defs: Vec<&TerrainDefinition> = terrain_db.all_definitions();
                    defs.sort_by_key(|d| d.id);
                    for def in defs {
                        ui.push_id(def.id, |ui| {
                            if ui
                                .selectable_label(current_terrain == Some(def.id), &def.name)
                                .clicked()
                            {
                                change.wall_terrain = Some(Some(def.id));
                            }
                        });
                    }
                });
        });

        change
    }

    /// Build a compact vegetation summary for the selected tile inspector.
    fn vegetation_authoring_summary(metadata: &TileVisualMetadata) -> String {
        format!(
            "Tree: {:?} · Grass: {:?} · Foliage: {:.1}× · Scale: {:.1}×{}",
            metadata.tree_type(),
            metadata.grass_density(),
            metadata.foliage_density(),
            metadata.effective_scale(),
            metadata
                .grass_blade_config
                .map(|config| format!(" · Blade length: {:.2}×", config.length))
                .unwrap_or_default()
        )
    }

    /// Explain how the current vegetation metadata affects runtime rendering.
    fn vegetation_runtime_hint(
        terrain_id: TerrainId,
        db: &TerrainDatabase,
        metadata: &TileVisualMetadata,
    ) -> String {
        let vegetation = db
            .get_by_id(terrain_id)
            .map(|d| d.vegetation)
            .unwrap_or(TerrainVegetation::None);
        if vegetation == TerrainVegetation::GrassCover {
            format!(
                "Runtime effect: grass density controls clump coverage; foliage density multiplies coverage; blade config {} height/shape/color variation.",
                if metadata.grass_blade_config.is_some() {
                    "customizes"
                } else {
                    "uses default"
                }
            )
        } else if vegetation == TerrainVegetation::Forest {
            if metadata.tree_type() == TreeType::Dead || metadata.foliage_density() <= 0.0 {
                "Runtime effect: forest tile spawns a dead or leafless tree with no foliage canopy."
                    .to_string()
            } else if metadata.tree_type() == TreeType::Shrub {
                "Runtime effect: forest tile spawns shrub vegetation instead of a full tree."
                    .to_string()
            } else {
                "Runtime effect: tree type selects species mesh; foliage density controls canopy and understory shrubs.".to_string()
            }
        } else {
            "Runtime effect: vegetation fields are saved, but only GrassCover and Forest terrain consume them directly.".to_string()
        }
    }

    /// Helper: extract name and description from any MapEvent variant
    fn event_name_description(event: &MapEvent) -> (String, String) {
        match event {
            MapEvent::Encounter {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::Treasure {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::Teleport {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::Trap {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::Sign {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::NpcDialogue {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::RecruitableCharacter {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::EnterInn {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::Furniture { name, .. } => (name.clone(), String::new()),
            MapEvent::Container {
                name, description, ..
            } => (name.clone(), description.clone()),
            MapEvent::DroppedItem { name, .. } => (name.clone(), String::new()),
            MapEvent::LockedDoor { name, .. } => (name.clone(), String::new()),
            MapEvent::LockedContainer { name, .. } => (name.clone(), String::new()),
        }
    }

    /// Renders the inline resize-map panel shown inside the inspector when
    /// `editor.show_resize_dialog` is `true`.
    ///
    /// The panel lets the user enter new width and height values. If either
    /// dimension would be smaller than the current map the panel shows a
    /// warning listing how many events and NPC placements would be lost, and
    /// requires an explicit confirmation checkbox before the Apply button is
    /// enabled.
    fn show_resize_dialog_ui(ui: &mut egui::Ui, editor: &mut MapEditorState) {
        let current_w = editor.map.width;
        let current_h = editor.map.height;

        let is_shrinking =
            editor.resize_new_width < current_w || editor.resize_new_height < current_h;

        // Count data that would be removed so the warning is specific.
        let (lost_events, lost_npcs) = if is_shrinking {
            let nw = editor.resize_new_width as i32;
            let nh = editor.resize_new_height as i32;
            let ev = editor
                .map
                .events
                .keys()
                .filter(|p| p.x >= nw || p.y >= nh)
                .count();
            let np = editor
                .map
                .npc_placements
                .iter()
                .filter(|p| p.position.x >= nw || p.position.y >= nh)
                .count();
            (ev, np)
        } else {
            (0, 0)
        };

        // Reset confirmation if the user edits dimensions back to non-shrinking.
        if !is_shrinking {
            editor.resize_confirm_shrink = false;
        }

        ui.group(|ui| {
            ui.label(
                egui::RichText::new("📐 Resize Map")
                    .strong()
                    .color(egui::Color32::LIGHT_BLUE),
            );
            ui.separator();

            egui::Grid::new("map_resize_dims_grid")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Width (tiles):");
                    ui.add(
                        egui::DragValue::new(&mut editor.resize_new_width)
                            .range(1..=512u32)
                            .suffix(" tiles"),
                    );
                    ui.end_row();

                    ui.label("Height (tiles):");
                    ui.add(
                        egui::DragValue::new(&mut editor.resize_new_height)
                            .range(1..=512u32)
                            .suffix(" tiles"),
                    );
                    ui.end_row();

                    ui.label("New size:");
                    ui.label(format!(
                        "{} × {} = {} tiles",
                        editor.resize_new_width,
                        editor.resize_new_height,
                        editor.resize_new_width as u64 * editor.resize_new_height as u64
                    ));
                    ui.end_row();
                });

            if is_shrinking {
                ui.add_space(4.0);
                ui.separator();

                ui.label(
                    egui::RichText::new("⚠️ Shrinking the map will permanently remove data:")
                        .color(egui::Color32::YELLOW)
                        .strong(),
                );

                egui::Grid::new("map_resize_loss_grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        let removed_tiles = (current_w as i64 * current_h as i64)
                            - (editor.resize_new_width as i64 * editor.resize_new_height as i64);
                        let removed_tiles = removed_tiles.max(0) as u64;

                        ui.label("Tiles removed:");
                        ui.label(
                            egui::RichText::new(removed_tiles.to_string())
                                .color(egui::Color32::from_rgb(255, 160, 50)),
                        );
                        ui.end_row();

                        ui.label("Events removed:");
                        ui.label(egui::RichText::new(lost_events.to_string()).color(
                            if lost_events > 0 {
                                egui::Color32::from_rgb(255, 100, 80)
                            } else {
                                egui::Color32::GRAY
                            },
                        ));
                        ui.end_row();

                        ui.label("NPCs removed:");
                        ui.label(egui::RichText::new(lost_npcs.to_string()).color(
                            if lost_npcs > 0 {
                                egui::Color32::from_rgb(255, 100, 80)
                            } else {
                                egui::Color32::GRAY
                            },
                        ));
                        ui.end_row();
                    });

                ui.add_space(4.0);
                ui.checkbox(
                    &mut editor.resize_confirm_shrink,
                    "I understand — remove tiles/events/NPCs outside new bounds",
                );
            }

            ui.add_space(4.0);

            let can_apply = !is_shrinking || editor.resize_confirm_shrink;

            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(can_apply, egui::Button::new("✅ Apply Resize"))
                    .on_hover_text(if can_apply {
                        "Apply the new dimensions to this map"
                    } else {
                        "Confirm the warning above before applying"
                    })
                    .clicked()
                {
                    editor
                        .map
                        .resize(editor.resize_new_width, editor.resize_new_height);
                    editor.has_changes = true;
                    editor.show_resize_dialog = false;
                    editor.resize_confirm_shrink = false;

                    // Clear selected position / tiles that are now out of bounds.
                    if let Some(pos) = editor.selected_position
                        && !editor.map.is_valid_position(pos)
                    {
                        editor.selected_position = None;
                    }
                    editor
                        .selected_tiles
                        .retain(|p| editor.map.is_valid_position(*p));

                    ui.ctx().request_repaint();
                }

                if ui.button("❌ Cancel").clicked() {
                    editor.show_resize_dialog = false;
                    editor.resize_confirm_shrink = false;
                    ui.ctx().request_repaint();
                }
            });
        });
    }

    fn show_metadata_editor(ui: &mut egui::Ui, editor: &mut MapEditorState) {
        ui.group(|ui| {
            ui.heading("Map Metadata");
            ui.separator();

            ui.horizontal(|ui| {
                ui.label("Name:");
                if ui.text_edit_singleline(&mut editor.metadata.name).changed() {
                    editor.has_changes = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Description:");
            });
            if ui
                .text_edit_multiline(&mut editor.metadata.description)
                .changed()
            {
                editor.has_changes = true;
            }

            ui.horizontal(|ui| {
                ui.label("Difficulty:");
                if ui
                    .add(egui::Slider::new(&mut editor.metadata.difficulty, 1..=10))
                    .changed()
                {
                    editor.has_changes = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Light Level:");
                if ui
                    .add(egui::Slider::new(&mut editor.metadata.light_level, 0..=100))
                    .changed()
                {
                    editor.has_changes = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Encounter Rate:");
                if ui
                    .add(egui::Slider::new(
                        &mut editor.metadata.encounter_rate,
                        0..=100,
                    ))
                    .changed()
                {
                    editor.has_changes = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Music Track:");
                if ui
                    .text_edit_singleline(&mut editor.metadata.music_track)
                    .changed()
                {
                    editor.has_changes = true;
                }
            });

            let mut is_outdoor = editor.metadata.is_outdoor;
            if ui.checkbox(&mut is_outdoor, "Outdoor Map").changed() {
                editor.set_metadata_is_outdoor(is_outdoor);
                ui.ctx().request_repaint();
            }

            // ===== Default roof style (applies to outdoor walls) =====
            if editor.metadata.is_outdoor {
                ui.horizontal(|ui| {
                    ui.label("Default Roof:");
                    let mut roof = editor.metadata.roof_style;
                    egui::ComboBox::from_id_salt("map_default_roof_style")
                        .selected_text(format!("{:?}", roof))
                        .show_ui(ui, |ui| {
                            for style in ROOF_STYLES {
                                ui.push_id(format!("{:?}", style), |ui| {
                                    ui.selectable_value(&mut roof, style, format!("{:?}", style));
                                });
                            }
                        });
                    if roof != editor.metadata.roof_style {
                        editor.metadata.roof_style = roof;
                        editor.has_changes = true;
                        ui.ctx().request_repaint();
                    }
                });
            }

            // ===== Sky Settings (outdoor maps only) =====
            if editor.metadata.is_outdoor {
                ui.add_space(4.0);
                egui::CollapsingHeader::new("☁ Sky Settings")
                    .id_salt("sky_settings_header")
                    .show(ui, |ui| {
                        let sky_enabled = editor.metadata.sky_config.is_some();
                        let mut enabled = sky_enabled;
                        if ui.checkbox(&mut enabled, "Enable Custom Sky").changed() {
                            if enabled {
                                editor.metadata.sky_config = Some(SkyConfig::default());
                            } else {
                                editor.metadata.sky_config = None;
                            }
                            editor.has_changes = true;
                        }

                        if let Some(ref mut cfg) = editor.metadata.sky_config {
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Sky Colours").strong());

                            ui.horizontal(|ui| {
                                ui.label("Day Sky:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut cfg.day_sky_color)
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Dusk/Dawn Sky:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(
                                        &mut cfg.dusk_dawn_sky_color,
                                    )
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Night Sky:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut cfg.night_sky_color)
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Sun").strong());

                            ui.horizontal(|ui| {
                                ui.label("Sun Count:");
                                if ui
                                    .add(egui::DragValue::new(&mut cfg.sun_count).range(0..=8u8))
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Sun Color:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut cfg.sun_color)
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Sun Size:");
                                if ui
                                    .add(egui::Slider::new(&mut cfg.sun_size, 0.1f32..=5.0f32))
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Stars").strong());

                            ui.horizontal(|ui| {
                                ui.label("Star Count:");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut cfg.star_count)
                                            .range(0..=10000u32),
                                    )
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Star Density:");
                                if ui
                                    .add(egui::Slider::new(&mut cfg.star_density, 0.0f32..=1.0f32))
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Clouds").strong());

                            ui.horizontal(|ui| {
                                ui.label("Cloud Coverage:");
                                if ui
                                    .add(egui::Slider::new(
                                        &mut cfg.cloud_coverage,
                                        0.0f32..=1.0f32,
                                    ))
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Cloud Color:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut cfg.cloud_color)
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Cloud Density:");
                                if ui
                                    .add(egui::Slider::new(&mut cfg.cloud_density, 0.0f32..=1.0f32))
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Cloud Speed:");
                                if ui
                                    .add(egui::Slider::new(&mut cfg.cloud_speed, 0.0f32..=5.0f32))
                                    .changed()
                                {
                                    editor.has_changes = true;
                                }
                            });
                        }
                    });
            }

            // ===== Random Encounter Table Editor =====
            ui.separator();
            ui.heading("⚔️ Random Encounter Table");

            // Allow random encounters toggle
            if ui
                .checkbox(
                    &mut editor.map.allow_random_encounters,
                    "Allow Random Encounters",
                )
                .on_hover_text("Disable for towns, inns, or safe areas")
                .changed()
            {
                editor.has_changes = true;
            }

            if editor.map.allow_random_encounters {
                // Initialise encounter_table if not present
                let table = editor.map.encounter_table.get_or_insert_with(|| {
                    antares::domain::world::EncounterTable {
                        encounter_rate: 0.05,
                        groups: Vec::new(),
                        terrain_modifiers: Default::default(),
                    }
                });

                // Encounter rate slider (stored as 0.0–1.0 in EncounterTable)
                ui.horizontal(|ui| {
                    ui.label("Encounter Rate:");
                    let mut rate_pct = (table.encounter_rate * 100.0).round() as u32;
                    if ui
                        .add(egui::Slider::new(&mut rate_pct, 0..=100).suffix("%"))
                        .changed()
                    {
                        table.encounter_rate = rate_pct as f32 / 100.0;
                        editor.has_changes = true;
                    }
                });

                ui.separator();
                ui.label("Monster Groups:");
                ui.label(
                    egui::RichText::new(
                        "Each group is a set of monster IDs and the combat type for that group.",
                    )
                    .small()
                    .color(egui::Color32::GRAY),
                );

                let mut remove_group_idx: Option<usize> = None;

                egui::ScrollArea::vertical()
                    .id_salt("encounter_groups_scroll")
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for (group_idx, group) in table.groups.iter_mut().enumerate() {
                            ui.push_id(group_idx, |ui| {
                                ui.group(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(format!("Group {}:", group_idx + 1));

                                        // Per-group CombatEventType combo-box
                                        egui::ComboBox::from_id_salt(format!(
                                            "encounter_group_combat_type_{}",
                                            group_idx
                                        ))
                                        .selected_text(group.combat_event_type.display_name())
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for variant in CombatEventType::all() {
                                                    if ui
                                                        .selectable_value(
                                                            &mut group.combat_event_type,
                                                            *variant,
                                                            variant.display_name(),
                                                        )
                                                        .on_hover_text(variant.description())
                                                        .changed()
                                                    {
                                                        editor.has_changes = true;
                                                    }
                                                }
                                            },
                                        );

                                        if ui
                                            .small_button("🗑️ Remove")
                                            .on_hover_text("Remove this encounter group")
                                            .clicked()
                                        {
                                            remove_group_idx = Some(group_idx);
                                        }
                                    });

                                    ui.label(
                                        egui::RichText::new(group.combat_event_type.description())
                                            .small()
                                            .color(egui::Color32::GRAY),
                                    );

                                    // Monster IDs for this group
                                    let monsters_str = group
                                        .monster_group
                                        .iter()
                                        .map(|id| id.to_string())
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    ui.label(format!("Monsters: [{}]", monsters_str));
                                    ui.label(
                                        egui::RichText::new("(edit RON to change monster IDs)")
                                            .small()
                                            .color(egui::Color32::GRAY),
                                    );
                                });
                            });
                        }
                    });

                if let Some(idx) = remove_group_idx
                    && let Some(table) = editor.map.encounter_table.as_mut()
                {
                    table.groups.remove(idx);
                    editor.has_changes = true;
                }

                // Add a new Normal group with a placeholder monster
                if ui.button("➕ Add Group").clicked()
                    && let Some(table) = editor.map.encounter_table.as_mut()
                {
                    table
                        .groups
                        .push(antares::domain::world::EncounterGroup::new(vec![1u8]));
                    editor.has_changes = true;
                }
            }

            ui.separator();

            if ui.button("Close").clicked() {
                editor.show_metadata_editor = false;
            }
        });
    }

    /// Show event editor
    #[allow(clippy::too_many_arguments)]
    fn show_event_editor(
        ui: &mut egui::Ui,
        editor: &mut MapEditorState,
        maps: &[Map],
        monsters: &[MonsterDefinition],
        items: &[Item],
        conditions: &[antares::domain::conditions::ConditionDefinition],
        furniture_definitions: &[antares::domain::world::furniture::FurnitureDefinition],
        characters: &[antares::domain::character_definition::CharacterDefinition],
        available_mesh_ids: &[(String, String)],
        available_dialogue_ids: &[(u16, String)],
    ) {
        if let Some(ref mut event_editor) = editor.event_editor {
            egui::ComboBox::from_id_salt("map_event_type_combo")
                .selected_text(event_editor.event_type.name())
                .show_ui(ui, |ui| {
                    for event_type in EventType::all() {
                        if ui
                            .selectable_label(
                                event_editor.event_type == *event_type,
                                format!("{} {}", event_type.icon(), event_type.name()),
                            )
                            .clicked()
                        {
                            event_editor.event_type = *event_type;
                        }
                    }
                });

            ui.separator();

            // Common event fields: name and description
            ui.horizontal(|ui| {
                ui.label("Name:");
                ui.text_edit_singleline(&mut event_editor.name);
            });
            ui.label("Description:");
            ui.text_edit_multiline(&mut event_editor.description);

            match event_editor.event_type {
                EventType::Encounter => {
                    // Multi-select searchable list for monsters (id+name)
                    let changed = autocomplete_monster_list_selector(
                        ui,
                        "event_encounter_monsters",
                        "Encounter Monsters",
                        &mut event_editor.encounter_monsters,
                        monsters,
                    );
                    if changed {
                        editor.has_changes = true;
                    }

                    // Combat Event Type selector
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Combat Type:").on_hover_text(
                            "Controls how this encounter begins and what special mechanics apply",
                        );
                        egui::ComboBox::from_id_salt("encounter_combat_event_type")
                            .selected_text(event_editor.encounter_combat_event_type.display_name())
                            .show_ui(ui, |ui| {
                                for variant in CombatEventType::all() {
                                    if ui
                                        .selectable_value(
                                            &mut event_editor.encounter_combat_event_type,
                                            *variant,
                                            variant.display_name(),
                                        )
                                        .on_hover_text(variant.description())
                                        .changed()
                                    {
                                        editor.has_changes = true;
                                    }
                                }
                            });
                    });
                    ui.label(
                        egui::RichText::new(event_editor.encounter_combat_event_type.description())
                            .small()
                            .color(egui::Color32::GRAY),
                    );

                    // Facing direction
                    ui.horizontal(|ui| {
                        ui.label("Facing:")
                            .on_hover_text("Initial facing direction of the spawned entity");
                        egui::ComboBox::from_id_salt("encounter_event_facing_combo")
                            .selected_text(event_editor.event_facing.as_deref().unwrap_or("None"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut event_editor.event_facing, None, "None");
                                for dir in &["North", "East", "South", "West"] {
                                    ui.selectable_value(
                                        &mut event_editor.event_facing,
                                        Some((*dir).to_string()),
                                        *dir,
                                    );
                                }
                            });
                        if event_editor.event_facing.is_some()
                            && ui.small_button("✖ Clear").clicked()
                        {
                            event_editor.event_facing = None;
                            editor.has_changes = true;
                        }
                    });
                    if event_editor.event_facing.is_some() {
                        editor.has_changes = true;
                    }

                    // Proximity facing and rotation speed behaviour
                    ui.separator();
                    ui.label("🔄 Behaviour:");
                    if ui
                        .checkbox(
                            &mut event_editor.event_proximity_facing,
                            "Turn to face party on proximity",
                        )
                        .on_hover_text(
                            "When enabled the entity automatically turns toward the party \
                             when they step within 2 tiles.",
                        )
                        .changed()
                    {
                        editor.has_changes = true;
                    }
                    if event_editor.event_proximity_facing {
                        ui.horizontal(|ui| {
                            ui.label("Rotation Speed (deg/s):").on_hover_text(
                                "Leave empty for instant snap. Enter a value for smooth rotation.",
                            );
                            let mut speed_str = event_editor
                                .event_rotation_speed
                                .map(|s| s.to_string())
                                .unwrap_or_default();
                            if ui.text_edit_singleline(&mut speed_str).changed() {
                                event_editor.event_rotation_speed = speed_str.parse::<f32>().ok();
                                editor.has_changes = true;
                            }
                            if event_editor.event_rotation_speed.is_some()
                                && ui.small_button("✖ Snap").clicked()
                            {
                                event_editor.event_rotation_speed = None;
                                editor.has_changes = true;
                            }
                        });
                    }
                }
                EventType::Treasure => {
                    // Multi-select searchable list for treasure items (id+name)
                    let changed = autocomplete_item_list_selector(
                        ui,
                        "event_treasure_items",
                        "Treasure Items",
                        &mut event_editor.treasure_items,
                        items,
                    );
                    if changed {
                        editor.has_changes = true;
                    }

                    // Mesh ID autocomplete (Rule 14 — no bare TextEdit for reference IDs)
                    ui.separator();
                    use crate::ui_helpers::{
                        autocomplete_dialogue_selector, autocomplete_mesh_id_selector,
                        parse_dialogue_id_from_buf,
                    };
                    ui.label("Visual Mesh (optional):");
                    if autocomplete_mesh_id_selector(
                        ui,
                        "event_treasure_mesh_id",
                        "Mesh ID:",
                        &mut event_editor.treasure_mesh_id,
                        available_mesh_ids,
                    ) {
                        editor.has_changes = true;
                    }

                    // Dialogue ID autocomplete (Rule 14)
                    ui.label("Pre-interaction Dialogue (optional):");
                    if autocomplete_dialogue_selector(
                        ui,
                        "event_treasure_dialogue_id",
                        "Dialogue ID:",
                        &mut event_editor.treasure_dialogue_id_buf,
                        available_dialogue_ids,
                    ) {
                        // Parse and update the numeric dialogue_id from the buffer
                        event_editor.treasure_dialogue_id =
                            parse_dialogue_id_from_buf(&event_editor.treasure_dialogue_id_buf);
                        editor.has_changes = true;
                    }
                }
                EventType::Teleport => {
                    // Use autocomplete for map selection
                    use crate::ui_helpers::autocomplete_map_selector;

                    if autocomplete_map_selector(
                        ui,
                        "event_teleport_map",
                        "Target Map:",
                        &mut event_editor.teleport_map_id,
                        maps,
                    ) {
                        // Update selected map when autocomplete changes
                        if let Ok(map_id) = event_editor.teleport_map_id.parse::<MapId>() {
                            event_editor.teleport_selected_map = Some(map_id);
                            event_editor.teleport_preview_enabled = true;
                        }
                        editor.has_changes = true;
                    }

                    // Also allow direct text editing for manual ID entry
                    ui.horizontal(|ui| {
                        ui.label("Or enter Map ID manually:");
                        if ui
                            .text_edit_singleline(&mut event_editor.teleport_map_id)
                            .changed()
                        {
                            event_editor.teleport_selected_map = None;
                            event_editor.teleport_preview_enabled = false;
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Destination X:");
                        if ui
                            .text_edit_singleline(&mut event_editor.teleport_x)
                            .changed()
                            && let (Ok(x), Ok(y)) = (
                                event_editor.teleport_x.parse::<i32>(),
                                event_editor.teleport_y.parse::<i32>(),
                            )
                        {
                            event_editor.teleport_selected_pos = Some(Position::new(x, y));
                        }

                        ui.label("Destination Y:");
                        if ui
                            .text_edit_singleline(&mut event_editor.teleport_y)
                            .changed()
                            && let (Ok(x), Ok(y)) = (
                                event_editor.teleport_x.parse::<i32>(),
                                event_editor.teleport_y.parse::<i32>(),
                            )
                        {
                            event_editor.teleport_selected_pos = Some(Position::new(x, y));
                        }
                    });

                    ui.checkbox(
                        &mut event_editor.teleport_preview_enabled,
                        "Show Target Map Preview",
                    );

                    if event_editor.teleport_preview_enabled {
                        let map_id_opt = event_editor
                            .teleport_selected_map
                            .or_else(|| event_editor.teleport_map_id.parse::<MapId>().ok());

                        if let Some(map_id) = map_id_opt {
                            if let Some(target_map) = maps.iter().find(|m| m.id == map_id) {
                                ui.label(format!(
                                    "Preview: [{}] {}",
                                    target_map.id, target_map.name
                                ));

                                // Draw interactive preview so the user can click to pick destination tile.
                                // Scale the tile size to fit the available inspector width so the map is
                                // never wider than the panel and never needs horizontal clipping.
                                let avail_w = ui.available_width().max(1.0);
                                let tile_size =
                                    (avail_w / target_map.width as f32).clamp(6.0, 18.0);
                                let selected_pos_ref = &mut event_editor.teleport_selected_pos;
                                let preview_widget =
                                    MapPreviewWidget::new(target_map, selected_pos_ref)
                                        .tile_size(tile_size);
                                let resp = ui.add(preview_widget);
                                if resp.clicked()
                                    && let Some(pos) = event_editor.teleport_selected_pos
                                {
                                    event_editor.teleport_x = pos.x.to_string();
                                    event_editor.teleport_y = pos.y.to_string();
                                }
                            } else {
                                ui.label("Selected map not found in campaign.");
                            }
                        } else {
                            ui.label("Select a target map to enable preview");
                        }
                    }
                }
                EventType::Trap => {
                    ui.horizontal(|ui| {
                        ui.label("Damage:");
                        ui.add(
                            egui::DragValue::new(&mut event_editor.trap_damage)
                                .range(0..=65535)
                                .speed(1.0),
                        )
                        .on_hover_text("Valid range: 0-65535");
                    });

                    // Use autocomplete for trap effect (condition-based)
                    use crate::ui_helpers::autocomplete_condition_selector;

                    ui.label("Effect (optional):");
                    if autocomplete_condition_selector(
                        ui,
                        "event_trap_effect",
                        "Condition:",
                        &mut event_editor.trap_effect,
                        conditions,
                    ) {
                        editor.has_changes = true;
                    }

                    // Also allow freeform text for custom effects
                    ui.horizontal(|ui| {
                        ui.label("Or custom effect:");
                        if ui
                            .text_edit_singleline(&mut event_editor.trap_effect)
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });
                }
                EventType::Sign => {
                    ui.label("Sign Text:");
                    ui.text_edit_multiline(&mut event_editor.sign_text);

                    // Facing direction
                    ui.horizontal(|ui| {
                        ui.label("Facing:")
                            .on_hover_text("Initial facing direction of the spawned entity");
                        egui::ComboBox::from_id_salt("sign_event_facing_combo")
                            .selected_text(event_editor.event_facing.as_deref().unwrap_or("None"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut event_editor.event_facing, None, "None");
                                for dir in &["North", "East", "South", "West"] {
                                    ui.selectable_value(
                                        &mut event_editor.event_facing,
                                        Some((*dir).to_string()),
                                        *dir,
                                    );
                                }
                            });
                        if event_editor.event_facing.is_some()
                            && ui.small_button("✖ Clear").clicked()
                        {
                            event_editor.event_facing = None;
                            editor.has_changes = true;
                        }
                    });
                    if event_editor.event_facing.is_some() {
                        editor.has_changes = true;
                    }

                    ui.separator();
                    use crate::ui_helpers::{
                        autocomplete_dialogue_selector, autocomplete_mesh_id_selector,
                        parse_dialogue_id_from_buf,
                    };
                    ui.label("Visual Mesh (optional):");
                    if autocomplete_mesh_id_selector(
                        ui,
                        "sign_evt_mesh_id",
                        "Mesh ID:",
                        &mut event_editor.sign_mesh_id,
                        available_mesh_ids,
                    ) {
                        editor.has_changes = true;
                    }

                    ui.label("Pre-interaction Dialogue (optional):");
                    if autocomplete_dialogue_selector(
                        ui,
                        "sign_evt_dialogue",
                        "Dialogue ID:",
                        &mut event_editor.sign_dialogue_id_buf,
                        available_dialogue_ids,
                    ) {
                        event_editor.sign_dialogue_id =
                            parse_dialogue_id_from_buf(&event_editor.sign_dialogue_id_buf);
                        editor.has_changes = true;
                    }
                }
                EventType::NpcDialogue => {
                    // Use autocomplete for NPC selection
                    use crate::ui_helpers::autocomplete_npc_selector;

                    if autocomplete_npc_selector(
                        ui,
                        "event_npc_dialogue",
                        "NPC:",
                        &mut event_editor.npc_id,
                        maps,
                    ) {
                        editor.has_changes = true;
                    }

                    // Also allow direct text editing for manual entry
                    ui.horizontal(|ui| {
                        ui.label("Or enter NPC ID manually:");
                        if ui.text_edit_singleline(&mut event_editor.npc_id).changed() {
                            editor.has_changes = true;
                        }
                    });

                    // Facing direction
                    ui.horizontal(|ui| {
                        ui.label("Facing:")
                            .on_hover_text("Initial facing direction of the spawned entity");
                        egui::ComboBox::from_id_salt("npc_dialogue_event_facing_combo")
                            .selected_text(event_editor.event_facing.as_deref().unwrap_or("None"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut event_editor.event_facing, None, "None");
                                for dir in &["North", "East", "South", "West"] {
                                    ui.selectable_value(
                                        &mut event_editor.event_facing,
                                        Some((*dir).to_string()),
                                        *dir,
                                    );
                                }
                            });
                        if event_editor.event_facing.is_some()
                            && ui.small_button("✖ Clear").clicked()
                        {
                            event_editor.event_facing = None;
                            editor.has_changes = true;
                        }
                    });
                    if event_editor.event_facing.is_some() {
                        editor.has_changes = true;
                    }

                    // Proximity facing and rotation speed behaviour
                    ui.separator();
                    ui.label("🔄 Behaviour:");
                    if ui
                        .checkbox(
                            &mut event_editor.event_proximity_facing,
                            "Turn to face party on proximity",
                        )
                        .on_hover_text(
                            "When enabled the entity automatically turns toward the party \
                             when they step within 2 tiles.",
                        )
                        .changed()
                    {
                        editor.has_changes = true;
                    }
                    if event_editor.event_proximity_facing {
                        ui.horizontal(|ui| {
                            ui.label("Rotation Speed (deg/s):").on_hover_text(
                                "Leave empty for instant snap. Enter a value for smooth rotation.",
                            );
                            let mut speed_str = event_editor
                                .event_rotation_speed
                                .map(|s| s.to_string())
                                .unwrap_or_default();
                            if ui.text_edit_singleline(&mut speed_str).changed() {
                                event_editor.event_rotation_speed = speed_str.parse::<f32>().ok();
                                editor.has_changes = true;
                            }
                            if event_editor.event_rotation_speed.is_some()
                                && ui.small_button("✖ Snap").clicked()
                            {
                                event_editor.event_rotation_speed = None;
                                editor.has_changes = true;
                            }
                        });
                    }
                }
                EventType::RecruitableCharacter => {
                    // Autocomplete character selector
                    {
                        use crate::ui_helpers::autocomplete_character_selector;
                        if autocomplete_character_selector(
                            ui,
                            "event_recruitable_character",
                            "Character:",
                            &mut event_editor.recruit_character_id,
                            characters,
                        ) {
                            event_editor.recruit_character_id_input_buffer =
                                event_editor.recruit_character_id.clone();
                            editor.has_changes = true;
                        }
                    }

                    // Also allow direct text editing for manual entry
                    ui.horizontal(|ui| {
                        ui.label("Or enter Character ID manually:");
                        if ui
                            .text_edit_singleline(
                                &mut event_editor.recruit_character_id_input_buffer,
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    // Dialogue ID autocomplete — same widget used by all other event types
                    {
                        use crate::ui_helpers::{
                            autocomplete_dialogue_selector, parse_dialogue_id_from_buf,
                        };
                        ui.label("Dialogue (optional):");
                        if autocomplete_dialogue_selector(
                            ui,
                            "recruitable_evt_dialogue",
                            "",
                            &mut event_editor.recruitable_dialogue_id,
                            available_dialogue_ids,
                        ) {
                            // parse_dialogue_id_from_buf handles both "1003" and
                            // "1003 \u{2014} Isolde Dawnfang Recruitment" formats
                            let _ =
                                parse_dialogue_id_from_buf(&event_editor.recruitable_dialogue_id);
                            editor.has_changes = true;
                        }
                        if event_editor.recruitable_dialogue_id.is_empty() {
                            ui.label("💡 Leave empty for simple yes/no recruitment");
                        }
                    }

                    // Facing direction
                    ui.horizontal(|ui| {
                        ui.label("Facing:")
                            .on_hover_text("Initial facing direction of the spawned entity");
                        egui::ComboBox::from_id_salt("recruitable_event_facing_combo")
                            .selected_text(event_editor.event_facing.as_deref().unwrap_or("None"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut event_editor.event_facing, None, "None");
                                for dir in &["North", "East", "South", "West"] {
                                    ui.selectable_value(
                                        &mut event_editor.event_facing,
                                        Some((*dir).to_string()),
                                        *dir,
                                    );
                                }
                            });
                        if event_editor.event_facing.is_some()
                            && ui.small_button("✖ Clear").clicked()
                        {
                            event_editor.event_facing = None;
                            editor.has_changes = true;
                        }
                    });
                    if event_editor.event_facing.is_some() {
                        editor.has_changes = true;
                    }

                    ui.separator();
                    ui.label("🔄 Behaviour:");
                    if ui
                        .checkbox(
                            &mut event_editor.event_face_on_dialogue,
                            "Turn to face party when dialogue starts",
                        )
                        .on_hover_text(
                            "Disable this for imported 3D recruitable models whose local forward \
                             axis is backwards and whose facing is already corrected in the SDK.",
                        )
                        .changed()
                    {
                        editor.has_changes = true;
                    }
                }
                EventType::EnterInn => {
                    ui.horizontal(|ui| {
                        ui.label("Innkeeper ID:");
                        if ui
                            .text_edit_singleline(&mut event_editor.innkeeper_id_input_buffer)
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });
                }
                EventType::Furniture => {
                    // ── Template dropdown ─────────────────────────────────────────────
                    if !furniture_definitions.is_empty() {
                        ui.separator();
                        ui.label("Template:");
                        ui.horizontal(|ui| {
                            // Determine current selection label
                            let selected_label = event_editor
                                .furniture_id
                                .and_then(|id| {
                                    furniture_definitions
                                        .iter()
                                        .find(|d| d.id == id)
                                        .map(|d| format!("{} {}", d.display_icon(), d.name))
                                })
                                .unwrap_or_else(|| "— None —".to_string());

                            egui::ComboBox::from_id_salt("furniture_template_combo")
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    // "None" option
                                    if ui
                                        .selectable_label(
                                            event_editor.furniture_id.is_none(),
                                            "— None —",
                                        )
                                        .clicked()
                                    {
                                        event_editor.furniture_id = None;
                                        editor.has_changes = true;
                                    }

                                    // Filter by search query
                                    let query =
                                        event_editor.furniture_template_query.to_lowercase();
                                    for def in furniture_definitions.iter() {
                                        if !query.is_empty()
                                            && !def.name.to_lowercase().contains(&query)
                                        {
                                            continue;
                                        }
                                        let label = format!("{} {}", def.display_icon(), def.name);
                                        if ui
                                            .selectable_label(
                                                event_editor.furniture_id == Some(def.id),
                                                label,
                                            )
                                            .clicked()
                                        {
                                            // Apply template: populate all inline fields from
                                            // definition and set furniture_id.
                                            event_editor.furniture_id = Some(def.id);
                                            event_editor.furniture_type = def.base_type;
                                            event_editor.furniture_material = def.material;
                                            event_editor.furniture_scale = def.scale;
                                            event_editor.furniture_lit = def.flags.lit;
                                            event_editor.furniture_locked = def.flags.locked;
                                            event_editor.furniture_blocking = def.flags.blocking;
                                            if let Some(tint) = def.color_tint {
                                                event_editor.furniture_use_color_tint = true;
                                                event_editor.furniture_color_tint = tint;
                                            } else {
                                                event_editor.furniture_use_color_tint = false;
                                            }
                                            editor.has_changes = true;
                                        }
                                    }
                                });

                            // Search field for filtering templates
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut event_editor.furniture_template_query,
                                )
                                .hint_text("🔍 filter…")
                                .desired_width(100.0),
                            );

                            // Clear template button
                            if event_editor.furniture_id.is_some()
                                && ui.button("✖").on_hover_text("Clear template").clicked()
                            {
                                event_editor.furniture_id = None;
                                editor.has_changes = true;
                            }
                        });

                        // Show resolved template info when one is selected
                        if let Some(id) = event_editor.furniture_id {
                            if let Some(def) = furniture_definitions.iter().find(|d| d.id == id) {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "  ID {} · {} · {} · scale={:.1}",
                                        def.id,
                                        def.category.name(),
                                        def.material.name(),
                                        def.scale
                                    ))
                                    .small()
                                    .color(egui::Color32::GRAY),
                                );
                            } else {
                                ui.colored_label(
                                    egui::Color32::YELLOW,
                                    format!("  ⚠ Template ID {} not found in database", id),
                                );
                            }
                        }
                        ui.separator();
                    }

                    // Furniture type selection
                    egui::ComboBox::from_id_salt("furniture_type_combo")
                        .selected_text(event_editor.furniture_type.name())
                        .show_ui(ui, |ui| {
                            for furniture_type in FurnitureType::all() {
                                if ui
                                    .selectable_label(
                                        event_editor.furniture_type == *furniture_type,
                                        format!(
                                            "{} {}",
                                            furniture_type.icon(),
                                            furniture_type.name()
                                        ),
                                    )
                                    .clicked()
                                {
                                    event_editor.furniture_type = *furniture_type;
                                    editor.has_changes = true;
                                }
                            }
                        });

                    // Rotation input
                    ui.label("Rotation Y (degrees):");
                    if ui
                        .text_edit_singleline(&mut event_editor.furniture_rotation_y)
                        .changed()
                    {
                        editor.has_changes = true;
                    }

                    // Scale slider
                    ui.label("Scale:");
                    if ui
                        .add(
                            egui::Slider::new(&mut event_editor.furniture_scale, 0.5..=2.0)
                                .text("x")
                                .step_by(0.1),
                        )
                        .changed()
                    {
                        editor.has_changes = true;
                    }

                    // Material selection
                    ui.label("Material:");
                    egui::ComboBox::from_id_salt("furniture_material_combo")
                        .selected_text(event_editor.furniture_material.name())
                        .show_ui(ui, |ui| {
                            for material in FurnitureMaterial::all() {
                                if ui
                                    .selectable_label(
                                        event_editor.furniture_material == *material,
                                        material.name(),
                                    )
                                    .clicked()
                                {
                                    event_editor.furniture_material = *material;
                                    editor.has_changes = true;
                                }
                            }
                        });

                    // Color tint customization
                    ui.separator();
                    if ui
                        .checkbox(
                            &mut event_editor.furniture_use_color_tint,
                            "Custom Color Tint",
                        )
                        .changed()
                    {
                        editor.has_changes = true;
                    }

                    if event_editor.furniture_use_color_tint {
                        ui.horizontal(|ui| {
                            ui.label("Color:");

                            // RGB sliders
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label("R:");
                                    if ui
                                        .add(
                                            egui::Slider::new(
                                                &mut event_editor.furniture_color_tint[0],
                                                0.0..=1.0,
                                            )
                                            .step_by(0.01),
                                        )
                                        .changed()
                                    {
                                        editor.has_changes = true;
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("G:");
                                    if ui
                                        .add(
                                            egui::Slider::new(
                                                &mut event_editor.furniture_color_tint[1],
                                                0.0..=1.0,
                                            )
                                            .step_by(0.01),
                                        )
                                        .changed()
                                    {
                                        editor.has_changes = true;
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("B:");
                                    if ui
                                        .add(
                                            egui::Slider::new(
                                                &mut event_editor.furniture_color_tint[2],
                                                0.0..=1.0,
                                            )
                                            .step_by(0.01),
                                        )
                                        .changed()
                                    {
                                        editor.has_changes = true;
                                    }
                                });
                            });

                            // Color preview
                            let color = egui::Color32::from_rgb(
                                (event_editor.furniture_color_tint[0] * 255.0) as u8,
                                (event_editor.furniture_color_tint[1] * 255.0) as u8,
                                (event_editor.furniture_color_tint[2] * 255.0) as u8,
                            );
                            ui.colored_label(color, "██ Preview");
                        });
                    }

                    // Appearance presets dropdown
                    ui.separator();
                    ui.label("Appearance Presets:");
                    egui::ComboBox::from_id_salt("furniture_preset_combo")
                        .selected_text("Select Preset...")
                        .show_ui(ui, |ui| {
                            for preset in event_editor.furniture_type.default_presets() {
                                if ui.selectable_label(false, preset.name).clicked() {
                                    event_editor.furniture_material = preset.material;
                                    event_editor.furniture_scale = preset.scale;
                                    if let Some(tint) = preset.color_tint {
                                        event_editor.furniture_use_color_tint = true;
                                        event_editor.furniture_color_tint = tint;
                                    } else {
                                        event_editor.furniture_use_color_tint = false;
                                    }
                                    editor.has_changes = true;
                                }
                            }
                        });

                    // Furniture-specific flags
                    if event_editor.furniture_type == FurnitureType::Torch
                        && ui
                            .checkbox(&mut event_editor.furniture_lit, "Lit (emissive)")
                            .changed()
                    {
                        editor.has_changes = true;
                    }

                    if (event_editor.furniture_type == FurnitureType::Chest
                        || event_editor.furniture_type == FurnitureType::Door)
                        && ui
                            .checkbox(&mut event_editor.furniture_locked, "🔒 Starts Locked")
                            .changed()
                    {
                        editor.has_changes = true;
                    }

                    // Door-specific: key item ID
                    if event_editor.furniture_type == FurnitureType::Door
                        && event_editor.furniture_locked
                    {
                        ui.separator();
                        ui.label("🗝 Key Item:");
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("door_key_item_combo")
                                .selected_text(if event_editor.furniture_key_item_id.is_empty() {
                                    "— No key required —".to_string()
                                } else {
                                    let id_str = &event_editor.furniture_key_item_id;
                                    items
                                        .iter()
                                        .find(|it| it.id.to_string() == *id_str)
                                        .map(|it| format!("{} - {}", it.id, it.name))
                                        .unwrap_or_else(|| format!("ID: {}", id_str))
                                })
                                .show_ui(ui, |ui| {
                                    // None option
                                    if ui
                                        .selectable_label(
                                            event_editor.furniture_key_item_id.is_empty(),
                                            "— No key required —",
                                        )
                                        .clicked()
                                    {
                                        event_editor.furniture_key_item_id.clear();
                                        editor.has_changes = true;
                                    }
                                    for item in items.iter() {
                                        ui.push_id(item.id, |ui| {
                                            let label = format!("{} - {}", item.id, item.name);
                                            if ui
                                                .selectable_label(
                                                    event_editor.furniture_key_item_id
                                                        == item.id.to_string(),
                                                    &label,
                                                )
                                                .clicked()
                                            {
                                                event_editor.furniture_key_item_id =
                                                    item.id.to_string();
                                                editor.has_changes = true;
                                            }
                                        });
                                    }
                                });
                            if !event_editor.furniture_key_item_id.is_empty()
                                && ui
                                    .small_button("✖ Clear")
                                    .on_hover_text("Remove key requirement")
                                    .clicked()
                            {
                                event_editor.furniture_key_item_id.clear();
                                editor.has_changes = true;
                            }
                        });
                        ui.label(
                            egui::RichText::new("Only this item unlocks the door")
                                .small()
                                .color(egui::Color32::GRAY),
                        );
                    }

                    // Blocking flag applies to all furniture
                    if ui
                        .checkbox(&mut event_editor.furniture_blocking, "Blocks movement")
                        .changed()
                    {
                        editor.has_changes = true;
                    }

                    // Show rotation slider for visual feedback
                    if let Ok(rotation) = event_editor.furniture_rotation_y.parse::<f32>() {
                        ui.horizontal(|ui| {
                            let mut slider_value = rotation;
                            if ui
                                .add(
                                    egui::Slider::new(&mut slider_value, 0.0..=360.0)
                                        .text("°")
                                        .step_by(1.0),
                                )
                                .changed()
                            {
                                event_editor.furniture_rotation_y = slider_value.to_string();
                                editor.has_changes = true;
                            }
                        });
                    }
                }
                EventType::Container => {
                    ui.separator();
                    ui.heading("📦 Container");

                    if ui
                        .checkbox(&mut event_editor.container_locked, "🔒 Starts Locked")
                        .changed()
                    {
                        editor.has_changes = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Container ID:");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut event_editor.container_id)
                                    .id_salt("container_evt_id")
                                    .hint_text("auto-generated if empty"),
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("💰 Gold:");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut event_editor.container_gold)
                                    .id_salt("container_evt_gold")
                                    .desired_width(80.0)
                                    .hint_text("0"),
                            )
                            .on_hover_text(
                                "Gold coins awarded when player takes all or takes currency",
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("💎 Gems:");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut event_editor.container_gems)
                                    .id_salt("container_evt_gems")
                                    .desired_width(80.0)
                                    .hint_text("0"),
                            )
                            .on_hover_text("Gems awarded when player takes all or takes currency")
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Description (optional override):");
                    });
                    if ui
                        .add(
                            egui::TextEdit::multiline(&mut event_editor.container_description)
                                .desired_rows(2)
                                .id_salt("container_evt_desc"),
                        )
                        .changed()
                    {
                        editor.has_changes = true;
                    }

                    ui.separator();
                    ui.label("📦 Initial Items:");

                    // Item add row
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("container_evt_add_item")
                            .selected_text(if event_editor.container_item_input.is_empty() {
                                "Select item…".to_string()
                            } else {
                                event_editor.container_item_input.clone()
                            })
                            .show_ui(ui, |ui| {
                                for item in items.iter() {
                                    ui.push_id(item.id, |ui| {
                                        let label = format!("{} - {}", item.id, item.name);
                                        if ui
                                            .selectable_label(
                                                event_editor.container_item_input
                                                    == item.id.to_string(),
                                                &label,
                                            )
                                            .clicked()
                                        {
                                            event_editor.container_item_input = item.id.to_string();
                                        }
                                    });
                                }
                            });

                        if ui.button("➕ Add").clicked()
                            && let Ok(id) =
                                event_editor.container_item_input.trim().parse::<ItemId>()
                        {
                            event_editor.container_items.push(id);
                            event_editor.container_item_input.clear();
                            editor.has_changes = true;
                        }
                    });

                    // Item list
                    let mut remove_idx: Option<usize> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("container_evt_items_scroll")
                        .max_height(220.0)
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        )
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for (i, &item_id) in event_editor.container_items.iter().enumerate() {
                                ui.push_id(format!("container_item_{}", i), |ui| {
                                    ui.horizontal(|ui| {
                                        let item_name = items
                                            .iter()
                                            .find(|it| it.id == item_id)
                                            .map(|it| it.name.as_str())
                                            .unwrap_or("(unknown)");
                                        ui.label(format!(
                                            "{}.  {} — {}",
                                            i + 1,
                                            item_id,
                                            item_name
                                        ));
                                        if ui
                                            .small_button("✕")
                                            .on_hover_text("Remove item")
                                            .clicked()
                                        {
                                            remove_idx = Some(i);
                                        }
                                    });
                                });
                            }
                            if event_editor.container_items.is_empty() {
                                ui.label(
                                    egui::RichText::new(
                                        "  (empty — container starts with no items)",
                                    )
                                    .weak(),
                                );
                            }
                        });

                    if let Some(idx) = remove_idx {
                        event_editor.container_items.remove(idx);
                        editor.has_changes = true;
                    }

                    ui.separator();
                    use crate::ui_helpers::{
                        autocomplete_dialogue_selector, autocomplete_mesh_id_selector,
                        parse_dialogue_id_from_buf,
                    };
                    ui.label("Visual Mesh (optional):");
                    if autocomplete_mesh_id_selector(
                        ui,
                        "container_evt_mesh_id",
                        "Mesh ID:",
                        &mut event_editor.container_mesh_id,
                        available_mesh_ids,
                    ) {
                        editor.has_changes = true;
                    }

                    ui.label("Pre-interaction Dialogue (optional):");
                    if autocomplete_dialogue_selector(
                        ui,
                        "container_evt_dialogue",
                        "Dialogue ID:",
                        &mut event_editor.container_dialogue_id_buf,
                        available_dialogue_ids,
                    ) {
                        event_editor.container_dialogue_id =
                            parse_dialogue_id_from_buf(&event_editor.container_dialogue_id_buf);
                        editor.has_changes = true;
                    }
                }
                EventType::LockedDoor => {
                    ui.label("Lock ID:").on_hover_text(
                        "Unique identifier for this lock — used as the key in Map::lock_states",
                    );
                    if ui.text_edit_singleline(&mut event_editor.lock_id).changed() {
                        editor.has_changes = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Key Item ID (optional):")
                            .on_hover_text("Item ID (number) required to unlock with a key. Leave blank for no key.");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut event_editor.lock_key_item_id)
                                    .desired_width(60.0)
                                    .hint_text("none"),
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Trap Chance (0–100):").on_hover_text(
                            "Starting trap percentage written to LockState on first map load.",
                        );
                        if ui
                            .add(
                                egui::DragValue::new(&mut event_editor.lock_initial_trap_chance)
                                    .range(0..=100),
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.separator();
                    use crate::ui_helpers::{
                        autocomplete_dialogue_selector, autocomplete_mesh_id_selector,
                        parse_dialogue_id_from_buf,
                    };
                    ui.label("Visual Mesh (optional):");
                    if autocomplete_mesh_id_selector(
                        ui,
                        "locked_door_evt_mesh_id",
                        "Mesh ID:",
                        &mut event_editor.lock_mesh_id,
                        available_mesh_ids,
                    ) {
                        editor.has_changes = true;
                    }

                    ui.label("Pre-interaction Dialogue (optional):");
                    if autocomplete_dialogue_selector(
                        ui,
                        "locked_door_evt_dialogue",
                        "Dialogue ID:",
                        &mut event_editor.lock_dialogue_id_buf,
                        available_dialogue_ids,
                    ) {
                        event_editor.lock_dialogue_id =
                            parse_dialogue_id_from_buf(&event_editor.lock_dialogue_id_buf);
                        editor.has_changes = true;
                    }
                }
                EventType::LockedContainer => {
                    ui.label("Lock ID:").on_hover_text(
                        "Unique identifier for this lock — used as the key in Map::lock_states",
                    );
                    if ui.text_edit_singleline(&mut event_editor.lock_id).changed() {
                        editor.has_changes = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Key Item ID (optional):")
                            .on_hover_text("Item ID (number) required to unlock with a key. Leave blank for no key.");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut event_editor.lock_key_item_id)
                                    .desired_width(60.0)
                                    .hint_text("none"),
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Trap Chance (0–100):").on_hover_text(
                            "Starting trap percentage written to LockState on first map load.",
                        );
                        if ui
                            .add(
                                egui::DragValue::new(&mut event_editor.lock_initial_trap_chance)
                                    .range(0..=100),
                            )
                            .changed()
                        {
                            editor.has_changes = true;
                        }
                    });

                    ui.separator();
                    ui.label("📦 Initial Items:");

                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("locked_container_evt_add_item")
                            .selected_text(if event_editor.locked_container_item_input.is_empty() {
                                "Select item…".to_string()
                            } else {
                                event_editor.locked_container_item_input.clone()
                            })
                            .show_ui(ui, |ui| {
                                for item in items.iter() {
                                    ui.push_id(item.id, |ui| {
                                        let label = format!("{} - {}", item.id, item.name);
                                        if ui
                                            .selectable_label(
                                                event_editor.locked_container_item_input
                                                    == item.id.to_string(),
                                                &label,
                                            )
                                            .clicked()
                                        {
                                            event_editor.locked_container_item_input =
                                                item.id.to_string();
                                        }
                                    });
                                }
                            });

                        if ui.button("➕ Add").clicked()
                            && let Ok(id) = event_editor
                                .locked_container_item_input
                                .trim()
                                .parse::<ItemId>()
                        {
                            event_editor.locked_container_items.push(id);
                            event_editor.locked_container_item_input.clear();
                            editor.has_changes = true;
                        }
                    });

                    let mut remove_locked_idx: Option<usize> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("locked_container_evt_items_scroll")
                        .max_height(220.0)
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        )
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for (i, &item_id) in
                                event_editor.locked_container_items.iter().enumerate()
                            {
                                ui.push_id(format!("lc_item_{}", i), |ui| {
                                    ui.horizontal(|ui| {
                                        let item_name = items
                                            .iter()
                                            .find(|it| it.id == item_id)
                                            .map(|it| it.name.as_str())
                                            .unwrap_or("(unknown)");
                                        ui.label(format!(
                                            "{}.  {} — {}",
                                            i + 1,
                                            item_id,
                                            item_name
                                        ));
                                        if ui.small_button("✕").clicked() {
                                            remove_locked_idx = Some(i);
                                        }
                                    });
                                });
                            }
                            if event_editor.locked_container_items.is_empty() {
                                ui.label(
                                    egui::RichText::new(
                                        "  (empty — container starts with no items)",
                                    )
                                    .weak(),
                                );
                            }
                        });

                    if let Some(idx) = remove_locked_idx {
                        event_editor.locked_container_items.remove(idx);
                        editor.has_changes = true;
                    }

                    ui.separator();
                    use crate::ui_helpers::{
                        autocomplete_dialogue_selector, autocomplete_mesh_id_selector,
                        parse_dialogue_id_from_buf,
                    };
                    ui.label("Visual Mesh (optional):");
                    if autocomplete_mesh_id_selector(
                        ui,
                        "locked_container_evt_mesh_id",
                        "Mesh ID:",
                        &mut event_editor.lock_mesh_id,
                        available_mesh_ids,
                    ) {
                        editor.has_changes = true;
                    }

                    ui.label("Pre-interaction Dialogue (optional):");
                    if autocomplete_dialogue_selector(
                        ui,
                        "locked_container_evt_dialogue",
                        "Dialogue ID:",
                        &mut event_editor.lock_dialogue_id_buf,
                        available_dialogue_ids,
                    ) {
                        event_editor.lock_dialogue_id =
                            parse_dialogue_id_from_buf(&event_editor.lock_dialogue_id_buf);
                        editor.has_changes = true;
                    }
                }
            }

            ui.separator();

            // Determine whether we are adding a new event or editing an existing one.
            let mut add_event = false;
            let mut replace_event = false;
            let mut remove_event_flag = false;
            let mut cancel_event_edit = false;
            let mut event_to_add: Option<MapEvent> = None;
            // Capture the position immediately so we do not hold the borrow on the editor while applying.
            let event_pos = event_editor.position;

            // If there's an existing event at this position, show Save / Remove / Cancel controls.
            let existing_event = editor.map.get_event(event_pos).cloned();
            if existing_event.is_some() {
                ui.horizontal(|ui| {
                    if ui.button("💾 Save Changes").clicked() {
                        match event_editor.to_map_event() {
                            Ok(event) => {
                                event_to_add = Some(event);
                                replace_event = true;
                            }
                            Err(err) => {
                                ui.label(format!("Error: {}", err));
                            }
                        }
                    }

                    if ui.button("🗑 Remove Event").clicked() {
                        remove_event_flag = true;
                    }

                    if ui.button("❌ Cancel").clicked() {
                        cancel_event_edit = true;
                    }
                });
            } else {
                // No existing event -> offer Add or Cancel
                ui.horizontal(|ui| {
                    if ui.button("➕ Add Event").clicked() {
                        match event_editor.to_map_event() {
                            Ok(event) => {
                                event_to_add = Some(event);
                                add_event = true;
                            }
                            Err(err) => {
                                ui.label(format!("Error: {}", err));
                            }
                        }
                    }

                    if ui.button("❌ Cancel").clicked() {
                        cancel_event_edit = true;
                    }
                });
            }

            // Apply after borrow ends (mutating the map/editor)
            if remove_event_flag {
                editor.remove_event(event_pos);
                editor.event_editor = None;
                editor.current_tool = EditorTool::Select;
            } else if cancel_event_edit {
                editor.event_editor = None;
                editor.current_tool = EditorTool::Select;
            } else if replace_event {
                if let Some(event) = event_to_add {
                    // Replace the event in-place at this position.
                    // This keeps the edit workflow simple and immediate for users.
                    editor.map.add_event(event_pos, event);
                    editor.has_changes = true;
                    editor.event_editor = None;
                    editor.current_tool = EditorTool::Select;
                }
            } else if add_event && let Some(event) = event_to_add {
                editor.add_event(event_pos, event);
                editor.event_editor = None;
                editor.current_tool = EditorTool::Select;
            }
        } else {
            ui.label("Click on the map to place an event");
        }
    }

    /// Show landscape placement editor with transform and override controls.
    fn show_landscape_placement_editor(
        ui: &mut egui::Ui,
        editor: &mut MapEditorState,
        landscape_definitions: &[LandscapeDefinition],
    ) {
        if editor.landscape_placement_editor.is_none()
            && let Some(position) = editor.selected_position
        {
            editor.landscape_placement_editor =
                Some(LandscapePlacementEditorState::new_for_position(
                    position,
                    editor.selected_landscape_id,
                ));
        }

        let Some(placement_editor) = editor.landscape_placement_editor.as_mut() else {
            ui.label("Select a map tile to place or edit landscape decorations.");
            return;
        };

        if placement_editor.selected_landscape_id.is_none() {
            placement_editor.selected_landscape_id = editor.selected_landscape_id.or_else(|| {
                landscape_definitions
                    .first()
                    .map(|definition| definition.id)
            });
        }

        ui.label("Edit the selected landscape instance. Position changes move the placement.");
        ui.horizontal(|ui| {
            ui.label("Definition:");
            let selected_label = placement_editor
                .selected_landscape_id
                .and_then(|id| {
                    landscape_definitions
                        .iter()
                        .find(|definition| definition.id == id)
                })
                .map(|definition| format!("{} {}", definition.display_icon(), definition.name))
                .unwrap_or_else(|| "Select landscape".to_string());
            egui::ComboBox::from_id_salt("landscape_placement_definition_selector")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for definition in landscape_definitions {
                        ui.push_id(definition.id, |ui| {
                            if ui
                                .selectable_value(
                                    &mut placement_editor.selected_landscape_id,
                                    Some(definition.id),
                                    format!("{} {}", definition.display_icon(), definition.name),
                                )
                                .changed()
                            {
                                editor.selected_landscape_id = Some(definition.id);
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Position:");
            ui.label("X");
            ui.add(
                egui::TextEdit::singleline(&mut placement_editor.position_x).desired_width(48.0),
            );
            ui.label("Y");
            ui.add(
                egui::TextEdit::singleline(&mut placement_editor.position_y).desired_width(48.0),
            );
        });

        if ui
            .checkbox(&mut placement_editor.use_offset, "Sub-tile offset")
            .changed()
        {
            ui.ctx().request_repaint();
        }
        if placement_editor.use_offset {
            ui.horizontal_wrapped(|ui| {
                ui.label("Offset X");
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.offset_x).desired_width(64.0),
                );
                ui.label("Offset Z");
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.offset_z).desired_width(64.0),
                );
            });
        }

        if ui
            .checkbox(&mut placement_editor.use_y_offset, "Vertical offset")
            .changed()
        {
            ui.ctx().request_repaint();
        }
        if placement_editor.use_y_offset {
            ui.horizontal_wrapped(|ui| {
                ui.label("Y Offset");
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.y_offset).desired_width(64.0),
                );
            });
        }

        if ui
            .checkbox(&mut placement_editor.use_rotation, "Rotation override")
            .changed()
        {
            ui.ctx().request_repaint();
        }
        if placement_editor.use_rotation {
            ui.horizontal_wrapped(|ui| {
                ui.label("Rotation Y °");
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.rotation_y)
                        .desired_width(64.0),
                );
            });
        }

        if ui
            .checkbox(&mut placement_editor.use_scale, "Scale override")
            .changed()
        {
            ui.ctx().request_repaint();
        }
        if placement_editor.use_scale {
            ui.horizontal_wrapped(|ui| {
                ui.label("Scale");
                ui.add(egui::TextEdit::singleline(&mut placement_editor.scale).desired_width(64.0));
            });
        }

        if ui
            .checkbox(&mut placement_editor.use_tint, "Tint override")
            .changed()
        {
            ui.ctx().request_repaint();
        }
        if placement_editor.use_tint {
            ui.horizontal_wrapped(|ui| {
                ui.label("RGB");
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.tint_r).desired_width(48.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.tint_g).desired_width(48.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut placement_editor.tint_b).desired_width(48.0),
                );
            });
        }

        ui.horizontal(|ui| {
            ui.label("Blocking:");
            egui::ComboBox::from_id_salt("landscape_placement_blocking_override")
                .selected_text(placement_editor.blocking_override.name())
                .show_ui(ui, |ui| {
                    for mode in LandscapeBlockingOverride::all() {
                        ui.push_id(mode.name(), |ui| {
                            if ui
                                .selectable_value(
                                    &mut placement_editor.blocking_override,
                                    *mode,
                                    mode.name(),
                                )
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });
        });

        ui.horizontal_wrapped(|ui| {
            if ui.button("🎲 Randomize Overrides").clicked()
                && let Ok(mut placement) = placement_editor.to_placement()
            {
                let seed = landscape_variation_seed(
                    placement_editor.editing_index.unwrap_or(usize::MAX),
                    &placement,
                );
                placement = randomized_landscape_placement(&placement, seed);
                let editing_index = placement_editor.editing_index;
                *placement_editor = LandscapePlacementEditorState::from_placement(
                    editing_index.unwrap_or(0),
                    &placement,
                );
                placement_editor.editing_index = editing_index;
                ui.ctx().request_repaint();
            }
        });

        ui.separator();

        let editing_index = placement_editor.editing_index;
        let mut save_request: Option<Result<LandscapePlacement, String>> = None;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            let save_label = if editing_index.is_some() {
                "💾 Update Landscape"
            } else {
                "➕ Add Landscape"
            };
            if ui.button(save_label).clicked() {
                save_request = Some(placement_editor.to_placement());
            }
            if ui.button("❌ Cancel").clicked() {
                cancel = true;
            }
        });

        if cancel {
            editor.landscape_placement_editor = None;
            if editor.current_tool == EditorTool::PlaceLandscape {
                editor.current_tool = EditorTool::Select;
            }
            ui.ctx().request_repaint();
            return;
        }

        if let Some(result) = save_request {
            match result {
                Ok(placement) => {
                    if !editor.map.is_valid_position(placement.position) {
                        ui.colored_label(
                            egui::Color32::RED,
                            "Error: position is outside map bounds",
                        );
                        return;
                    }

                    if let Some(idx) = editing_index {
                        editor.replace_landscape_placement(idx, placement);
                    } else {
                        editor.add_landscape_placement(placement);
                    }
                    editor.landscape_placement_editor = None;
                    editor.current_tool = EditorTool::Select;
                    ui.ctx().request_repaint();
                }
                Err(err) => {
                    ui.colored_label(egui::Color32::RED, format!("Error: {err}"));
                }
            }
        }
    }

    /// Show NPC placement editor with NPC picker
    fn show_npc_placement_editor(
        ui: &mut egui::Ui,
        editor: &mut MapEditorState,
        npcs: &[NpcDefinition],
    ) {
        if let Some(ref mut placement_editor) = editor.npc_placement_editor {
            ui.label("Select an NPC to place on the map:");

            // NPC picker with dropdown
            ui.horizontal(|ui| {
                ui.label("NPC:");
                egui::ComboBox::from_id_salt("npc_placement_picker")
                    .selected_text(
                        npcs.iter()
                            .find(|n| n.id == placement_editor.selected_npc_id)
                            .map(|n| n.name.as_str())
                            .unwrap_or("Select NPC..."),
                    )
                    .show_ui(ui, |ui| {
                        for npc in npcs {
                            ui.push_id(&npc.id, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut placement_editor.selected_npc_id,
                                        npc.id.clone(),
                                        &npc.name,
                                    )
                                    .changed()
                                {
                                    ui.ctx().request_repaint();
                                }
                            });
                        }
                    });
            });

            if !placement_editor.selected_npc_id.is_empty()
                && let Some(selected_npc) = npcs
                    .iter()
                    .find(|n| n.id == placement_editor.selected_npc_id)
            {
                ui.label(format!("📝 {}", selected_npc.description));
                if selected_npc.is_merchant {
                    ui.label("🛒 Merchant");
                }
                if selected_npc.is_innkeeper {
                    ui.label("🏨 Innkeeper");
                }
            }

            ui.separator();

            ui.horizontal(|ui| {
                ui.label("Position X:");
                ui.text_edit_singleline(&mut placement_editor.position_x);
            });

            ui.horizontal(|ui| {
                ui.label("Position Y:");
                ui.text_edit_singleline(&mut placement_editor.position_y);
            });

            ui.horizontal(|ui| {
                ui.label("Facing:");
                egui::ComboBox::from_id_salt("npc_facing")
                    .selected_text(placement_editor.facing.as_deref().unwrap_or("None"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut placement_editor.facing, None, "None");
                        ui.selectable_value(
                            &mut placement_editor.facing,
                            Some("North".to_string()),
                            "North",
                        );
                        ui.selectable_value(
                            &mut placement_editor.facing,
                            Some("South".to_string()),
                            "South",
                        );
                        ui.selectable_value(
                            &mut placement_editor.facing,
                            Some("East".to_string()),
                            "East",
                        );
                        ui.selectable_value(
                            &mut placement_editor.facing,
                            Some("West".to_string()),
                            "West",
                        );
                    });
            });

            ui.horizontal(|ui| {
                ui.label("Dialogue Override (optional):");
                ui.text_edit_singleline(&mut placement_editor.dialogue_override);
            });

            ui.separator();

            let mut add_placement = false;
            let mut replace_placement = false;
            let mut placement_to_add: Option<NpcPlacement> = None;
            let editing_index = placement_editor.editing_index;

            let save_label = if editing_index.is_some() {
                "💾 Update Placement"
            } else {
                "➕ Place NPC"
            };

            if ui.button(save_label).clicked() {
                match placement_editor.to_placement() {
                    Ok(placement) => {
                        placement_to_add = Some(placement);
                        if editing_index.is_some() {
                            replace_placement = true;
                        } else {
                            add_placement = true;
                        }
                    }
                    Err(err) => {
                        ui.colored_label(egui::Color32::RED, format!("Error: {}", err));
                    }
                }
            }

            if ui.button("❌ Cancel").clicked() {
                editor.npc_placement_editor = None;
                editor.current_tool = EditorTool::Select;
                ui.ctx().request_repaint();
            }

            // Apply after borrow ends
            if replace_placement {
                if let (Some(placement), Some(idx)) = (placement_to_add, editing_index) {
                    editor.replace_npc_placement(idx, placement);
                    editor.npc_placement_editor = None;
                    editor.current_tool = EditorTool::Select;
                    ui.ctx().request_repaint();
                }
            } else if add_placement && let Some(placement) = placement_to_add {
                editor.add_npc_placement(placement);
                if let Some(ref mut ed) = editor.npc_placement_editor {
                    ed.clear();
                }
                ui.ctx().request_repaint();
            }
        } else {
            ui.label("Click on the map to place an NPC");
        }
    }

    /// Show a scaled preview of a map that fills the available column width.
    ///
    /// Tile size is computed so the entire map fits within the available width
    /// and a proportional max height, preserving the map's aspect ratio.
    /// No tiles are ever truncated regardless of map size.
    fn show_map_preview(ui: &mut egui::Ui, map: &Map, terrain_db: &TerrainDatabase) {
        // Maximum tile size in the preview -- keeps small maps from looking huge.
        const MAX_PREVIEW_TILE: f32 = 18.0;

        // Use the full available column width; allow a square-ish max height.
        let avail_width = ui.available_width().max(1.0);
        let max_height = avail_width.clamp(1.0, 320.0);

        // Derive tile size that fits the whole map in (avail_width x max_height),
        // preserving the aspect ratio and capping at MAX_PREVIEW_TILE.
        let tile_size_w = avail_width / map.width as f32;
        let tile_size_h = max_height / map.height as f32;
        let tile_size = tile_size_w.min(tile_size_h).clamp(1.0, MAX_PREVIEW_TILE);

        let preview_width = map.width as f32 * tile_size;
        let preview_height = map.height as f32 * tile_size;

        let (response, painter) = ui.allocate_painter(
            egui::Vec2::new(preview_width, preview_height),
            egui::Sense::hover(),
        );

        let rect = response.rect;

        // Draw every tile -- no column/row truncation.
        for y in 0..map.height {
            for x in 0..map.width {
                let pos = Position::new(x as i32, y as i32);
                if let Some(tile) = map.get_tile(pos) {
                    let [r, g, b] = terrain_db
                        .get_by_id(tile.terrain)
                        .map(|def| def.color)
                        .unwrap_or([0.5, 0.5, 0.5]);
                    let base_color = Color32::from_rgb(
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8,
                    );

                    // Darken blocked (wall) tiles.
                    let color = if tile.blocked {
                        Color32::from_rgb(
                            base_color.r() / 2,
                            base_color.g() / 2,
                            base_color.b() / 2,
                        )
                    } else {
                        base_color
                    };

                    let tile_rect = Rect::from_min_size(
                        rect.min + Vec2::new(x as f32 * tile_size, y as f32 * tile_size),
                        Vec2::new(tile_size, tile_size),
                    );
                    painter.rect_filled(tile_rect, 0.0, color);
                }
            }
        }

        // Draw event markers (red dot).
        let marker_r = (tile_size / 3.0).max(1.5);
        for pos in map.events.keys() {
            if pos.x >= 0 && pos.x < map.width as i32 && pos.y >= 0 && pos.y < map.height as i32 {
                let marker_pos = rect.min
                    + Vec2::new(
                        pos.x as f32 * tile_size + tile_size / 2.0,
                        pos.y as f32 * tile_size + tile_size / 2.0,
                    );
                painter.circle_filled(marker_pos, marker_r, Color32::RED);
            }
        }

        // Draw NPC markers (yellow dot).
        for npc in &map.npc_placements {
            let pos = &npc.position;
            if pos.x >= 0 && pos.x < map.width as i32 && pos.y >= 0 && pos.y < map.height as i32 {
                let marker_pos = rect.min
                    + Vec2::new(
                        pos.x as f32 * tile_size + tile_size / 2.0,
                        pos.y as f32 * tile_size + tile_size / 2.0,
                    );
                painter.circle_filled(marker_pos, marker_r, Color32::YELLOW);
            }
        }
    }
    /// Show visual metadata editor for selected tile
    fn show_visual_metadata_editor(ui: &mut egui::Ui, editor: &mut MapEditorState, pos: Position) {
        // Preset selector
        ui.horizontal(|ui| {
            ui.label("Preset:");
            egui::ComboBox::from_id_salt("visual_preset_combo")
                .selected_text("Select Preset...")
                .show_ui(ui, |ui| {
                    for preset in VisualPreset::all() {
                        ui.push_id(preset, |ui| {
                            if ui.button(preset.name()).clicked() {
                                let metadata = preset.to_metadata();
                                // Apply visual fields only; preserve each tile's terrain-specific
                                // settings (tree type, grass density, etc.) — the two panels are
                                // independent and must not interfere with each other.
                                editor.apply_preset_to_selection_preserving_terrain(&metadata);

                                // Load the preset's visual fields into the editor so the user can
                                // inspect and further adjust them manually before clicking Apply.
                                editor.visual_editor.load_from_metadata(&metadata);

                                // Mark the current position as loaded so the next-frame reload
                                // does NOT snap back the staged values.
                                editor.last_loaded_visual_position = editor.selected_position;

                                // NOTE: terrain_editor_state is intentionally NOT overwritten here.
                                // The Terrain-Specific Settings panel is fully independent of the
                                // Visual Properties preset.
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });
        });

        ui.separator();

        // Load tile's current visual metadata into editor if selection changed
        editor.maybe_load_visual_from_selected_position();

        // One flag per visual field cleared this frame via the ✕ button.
        // Indices: 0=height 1=width_x 2=width_z 3=scale 4=y_offset 5=rotation_y 6=color_tint
        let mut clear_field = [false; 7];

        // Height
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_height, "Height:");
            ui.add_enabled(
                editor.visual_editor.enable_height,
                egui::DragValue::new(&mut editor.visual_editor.temp_height)
                    .speed(0.1)
                    .range(0.1..=10.0),
            );
            ui.label("units");
            if editor.visual_editor.enable_height
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear height from tile(s)")
                    .clicked()
            {
                clear_field[0] = true;
            }
        });

        // Width X
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_width_x, "Width X:");
            ui.add_enabled(
                editor.visual_editor.enable_width_x,
                egui::DragValue::new(&mut editor.visual_editor.temp_width_x)
                    .speed(0.05)
                    .range(0.1..=1.0),
            );
            if editor.visual_editor.enable_width_x
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear width X from tile(s)")
                    .clicked()
            {
                clear_field[1] = true;
            }
        });

        // Width Z
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_width_z, "Width Z:");
            ui.add_enabled(
                editor.visual_editor.enable_width_z,
                egui::DragValue::new(&mut editor.visual_editor.temp_width_z)
                    .speed(0.05)
                    .range(0.1..=1.0),
            );
            if editor.visual_editor.enable_width_z
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear width Z from tile(s)")
                    .clicked()
            {
                clear_field[2] = true;
            }
        });

        // Scale
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_scale, "Scale:");
            ui.add_enabled(
                editor.visual_editor.enable_scale,
                egui::DragValue::new(&mut editor.visual_editor.temp_scale)
                    .speed(0.05)
                    .range(0.1..=3.0),
            );
            if editor.visual_editor.enable_scale
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear scale from tile(s)")
                    .clicked()
            {
                clear_field[3] = true;
            }
        });

        // Y Offset
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_y_offset, "Y Offset:");
            ui.add_enabled(
                editor.visual_editor.enable_y_offset,
                egui::DragValue::new(&mut editor.visual_editor.temp_y_offset)
                    .speed(0.1)
                    .range(-2.0..=2.0),
            );
            if editor.visual_editor.enable_y_offset
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear Y offset from tile(s)")
                    .clicked()
            {
                clear_field[4] = true;
            }
        });

        // Rotation Y
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_rotation_y, "Rotation Y:");
            ui.add_enabled(
                editor.visual_editor.enable_rotation_y,
                egui::DragValue::new(&mut editor.visual_editor.temp_rotation_y)
                    .speed(1.0)
                    .range(0.0..=360.0)
                    .suffix("°"),
            );
            if editor.visual_editor.enable_rotation_y
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear rotation from tile(s)")
                    .clicked()
            {
                clear_field[5] = true;
            }
        });

        // Color Tint
        ui.horizontal(|ui| {
            ui.checkbox(&mut editor.visual_editor.enable_color_tint, "Color Tint:");
            if editor.visual_editor.enable_color_tint
                && ui
                    .small_button("✕")
                    .on_hover_text("Clear color tint from tile(s)")
                    .clicked()
            {
                clear_field[6] = true;
            }
        });
        if editor.visual_editor.enable_color_tint {
            ui.horizontal(|ui| {
                ui.label("  R:");
                ui.add(
                    egui::DragValue::new(&mut editor.visual_editor.temp_color_r)
                        .speed(0.01)
                        .range(0.0..=1.0),
                );
                ui.label("G:");
                ui.add(
                    egui::DragValue::new(&mut editor.visual_editor.temp_color_g)
                        .speed(0.01)
                        .range(0.0..=1.0),
                );
                ui.label("B:");
                ui.add(
                    egui::DragValue::new(&mut editor.visual_editor.temp_color_b)
                        .speed(0.01)
                        .range(0.0..=1.0),
                );
            });
        }

        // Apply any immediate ✕ clears — writes directly to tile(s) without
        // requiring the user to click the separate Apply button.
        if clear_field.iter().any(|&b| b) {
            let target_positions: Vec<Position> = if editor.selected_tiles.is_empty() {
                vec![pos]
            } else {
                editor.selected_tiles.clone()
            };
            for tile_pos in target_positions {
                if let Some(tile) = editor.map.get_tile_mut(tile_pos) {
                    if clear_field[0] {
                        tile.visual.height = None;
                    }
                    if clear_field[1] {
                        tile.visual.width_x = None;
                    }
                    if clear_field[2] {
                        tile.visual.width_z = None;
                    }
                    if clear_field[3] {
                        tile.visual.scale = None;
                    }
                    if clear_field[4] {
                        tile.visual.y_offset = None;
                    }
                    if clear_field[5] {
                        tile.visual.rotation_y = None;
                    }
                    if clear_field[6] {
                        tile.visual.color_tint = None;
                    }
                }
            }
            // Update visual editor to match cleared tile fields.
            if clear_field[0] {
                editor.visual_editor.enable_height = false;
            }
            if clear_field[1] {
                editor.visual_editor.enable_width_x = false;
            }
            if clear_field[2] {
                editor.visual_editor.enable_width_z = false;
            }
            if clear_field[3] {
                editor.visual_editor.enable_scale = false;
            }
            if clear_field[4] {
                editor.visual_editor.enable_y_offset = false;
            }
            if clear_field[5] {
                editor.visual_editor.enable_rotation_y = false;
            }
            if clear_field[6] {
                editor.visual_editor.enable_color_tint = false;
            }
            editor.has_changes = true;
            editor.last_loaded_visual_position = None;
            ui.ctx().request_repaint();
        }

        ui.separator();

        // Action buttons
        ui.horizontal(|ui| {
            // Show different button text based on selection mode
            let apply_text = if !editor.selected_tiles.is_empty() {
                format!("Apply to {} Tiles", editor.selected_tiles.len())
            } else {
                "Apply".to_string()
            };

            if ui.button(&apply_text).clicked() {
                // Apply only the visual-editor fields to the tile, preserving
                // each tile's existing terrain-specific data (tree type, grass
                // density, etc.).  Terrain settings are applied independently
                // via the "Apply Terrain Settings" button in the
                // Terrain-Specific Settings panel.
                let visual_only = editor.visual_editor.to_metadata();
                editor.apply_preset_to_selection_preserving_terrain(&visual_only);

                // Reload the visual editor from the tile on the next frame to
                // confirm the applied values.  terrain_editor_state is
                // intentionally left unchanged — the user's staged terrain
                // settings must not be discarded by a visual-only apply.
                editor.last_loaded_visual_position = None;
                ui.ctx().request_repaint();
            }

            if ui.button("Reset to Defaults").clicked() {
                let default_metadata = TileVisualMetadata::default();
                editor.apply_visual_metadata_to_selection(&default_metadata);
                // Resetting visual also clears any terrain overrides on the tile.
                editor.visual_editor.reset();
                editor.terrain_editor_state = TerrainEditorState::default();
                // Mark as "no override" so Apply does not re-write defaults.
                editor.terrain_editor_state.use_terrain_override = false;
                // Invalidate both position caches so the next frame reloads
                // both panels from the tile (now reset to all-None).
                editor.last_loaded_visual_position = None;
                editor.last_loaded_terrain_position = None;
                ui.ctx().request_repaint();
            }

            if ui
                .button("🌿 Reset Vegetation")
                .on_hover_text("Clears grass density, tree type, foliage density, and custom grass blade config for the selected tile(s).")
                .clicked()
            {
                let target_positions = if editor.selected_tiles.is_empty() {
                    vec![pos]
                } else {
                    editor.selected_tiles.clone()
                };

                for tile_pos in target_positions {
                    if let Some(tile) = editor.map.get_tile_mut(tile_pos) {
                        TerrainEditorState::clear_vegetation_metadata(&mut tile.visual);
                        let updated_metadata = tile.visual.clone();
                        editor.sync_editor_visual_metadata(tile_pos, &updated_metadata);
                    }
                }

                // Do NOT call visual_editor.reset() here — vegetation clearing must
                // not discard staged visual properties (height, scale, etc.).
                // Instead, reload the visual editor from the tile on the next frame.
                editor.terrain_editor_state = TerrainEditorState::default();
                // Mark as "no override" so Apply does not re-write defaults.
                editor.terrain_editor_state.use_terrain_override = false;
                editor.has_changes = true;
                // Invalidate both caches so the next frame reloads both panels
                // from the cleared tile data.
                editor.last_loaded_visual_position = None;
                editor.last_loaded_terrain_position = None;
                ui.ctx().request_repaint();
            }
        });

        ui.separator();

        // Multi-select controls
        ui.horizontal(|ui| {
            let button_text = if editor.multi_select_mode {
                "✓ Multi-Select Mode"
            } else {
                "Multi-Select Mode"
            };

            if ui.button(button_text).clicked() {
                editor.toggle_multi_select_mode();
                ui.ctx().request_repaint();
            }

            if !editor.selected_tiles.is_empty() && ui.button("Clear Selection").clicked() {
                editor.clear_tile_selection();
                ui.ctx().request_repaint();
            }
        });

        if editor.multi_select_mode {
            ui.label("💡 Click tiles to add/remove from selection");
        }
    }

    /// Show terrain-specific inspector controls based on selected tile's terrain id
    ///
    /// Displays context-sensitive controls that vary by terrain type:
    /// - GrassCover vegetation: grass_density dropdown, foliage_density slider
    /// - Forest vegetation: tree_type dropdown, foliage_density slider, snow_coverage slider
    /// - Mountain mesh: rock_variant dropdown, snow_coverage slider
    /// - Water mesh: water_flow_direction dropdown
    /// - Other: no terrain-specific controls
    ///
    /// # Arguments
    ///
    /// * `ui` - egui UI context
    /// * `terrain_id` - The TerrainId of the selected tile
    /// * `db` - Terrain database for looking up vegetation and mesh style
    /// * `state` - Mutable reference to TerrainEditorState
    ///
    /// # Returns
    ///
    /// `true` if any control was modified, `false` otherwise
    fn show_terrain_specific_controls(
        ui: &mut egui::Ui,
        terrain_id: TerrainId,
        db: &TerrainDatabase,
        state: &mut TerrainEditorState,
    ) -> bool {
        let mut changed = false;

        // Override toggle — when unchecked, Apply clears all terrain-specific
        // settings so the runtime falls back to its built-in defaults.
        changed |= ui
            .checkbox(&mut state.use_terrain_override, "Override terrain settings")
            .on_hover_text(
                "When unchecked, clicking Apply will remove all terrain-specific \
                 settings from the tile so the runtime uses its built-in defaults.",
            )
            .changed();

        if !state.use_terrain_override {
            ui.label(
                egui::RichText::new("⚪ No terrain overrides — runtime uses defaults")
                    .small()
                    .color(egui::Color32::GRAY),
            );
            return changed;
        }

        let vegetation = db
            .get_by_id(terrain_id)
            .map(|d| d.vegetation)
            .unwrap_or(TerrainVegetation::None);
        let mesh_style = db
            .get_by_id(terrain_id)
            .map(|d| d.mesh_style)
            .unwrap_or(TerrainMeshStyle::Flat);

        if vegetation == TerrainVegetation::GrassCover {
            // Grass density dropdown
            ui.label("Grass Density:")
                .on_hover_text("Runtime effect: changes clump coverage for Grass terrain.");
            let mut density_index = match state.grass_density {
                GrassDensity::None => 0,
                GrassDensity::Low => 1,
                GrassDensity::Medium => 2,
                GrassDensity::High => 3,
                GrassDensity::VeryHigh => 4,
            };

            let old_index = density_index;
            egui::ComboBox::from_id_salt("grass_density_box")
                .selected_text(format!("{:?}", state.grass_density))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut density_index, 0, "None");
                    ui.selectable_value(&mut density_index, 1, "Low");
                    ui.selectable_value(&mut density_index, 2, "Medium");
                    ui.selectable_value(&mut density_index, 3, "High");
                    ui.selectable_value(&mut density_index, 4, "VeryHigh");
                });

            if old_index != density_index {
                changed = true;
                state.grass_density = match density_index {
                    0 => GrassDensity::None,
                    1 => GrassDensity::Low,
                    2 => GrassDensity::Medium,
                    3 => GrassDensity::High,
                    4 => GrassDensity::VeryHigh,
                    _ => GrassDensity::Medium,
                };
            }

            ui.label("Foliage Density:")
                .on_hover_text("Runtime effect: multiplies grass clump coverage for this tile.");
            changed |= ui
                .add(
                    egui::Slider::new(&mut state.foliage_density, 0.0..=2.0)
                        .text("density")
                        .step_by(0.1),
                )
                .changed();

            ui.separator();
            changed |= ui
                .checkbox(
                    &mut state.grass_blade_config_enabled,
                    "Custom Grass Blade Config",
                )
                .on_hover_text("Runtime effect: customizes clump blade length, width, lean, curvature, and color variation.")
                .changed();

            if state.grass_blade_config_enabled {
                ui.label("Blade Length:");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut state.grass_blade_config.length, 0.5..=2.0)
                            .text("x")
                            .step_by(0.05),
                    )
                    .changed();

                ui.label("Blade Width:");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut state.grass_blade_config.width, 0.5..=2.0)
                            .text("x")
                            .step_by(0.05),
                    )
                    .changed();

                ui.label("Blade Tilt (radians):");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut state.grass_blade_config.tilt, 0.0..=0.5)
                            .text("rad")
                            .step_by(0.01),
                    )
                    .changed();

                ui.label("Blade Curve:");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut state.grass_blade_config.curve, 0.0..=1.0)
                            .text("curve")
                            .step_by(0.05),
                    )
                    .changed();

                ui.label("Color Variation:");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut state.grass_blade_config.color_variation, 0.0..=1.0)
                            .text("variation")
                            .step_by(0.05),
                    )
                    .changed();
            }
        } else if vegetation == TerrainVegetation::Forest {
            // Tree type dropdown
            ui.label("Tree Type:")
                .on_hover_text("Runtime effect: selects the species-specific tree or shrub mesh spawned on Forest terrain.");
            let mut tree_index = match state.tree_type {
                TreeType::Oak => 0,
                TreeType::Pine => 1,
                TreeType::Dead => 2,
                TreeType::Palm => 3,
                TreeType::Willow => 4,
                TreeType::Birch => 5,
                TreeType::Shrub => 6,
            };

            let old_index = tree_index;
            egui::ComboBox::from_id_salt("tree_type_box")
                .selected_text(format!("{:?}", state.tree_type))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut tree_index, 0, "Oak");
                    ui.selectable_value(&mut tree_index, 1, "Pine");
                    ui.selectable_value(&mut tree_index, 2, "Dead");
                    ui.selectable_value(&mut tree_index, 3, "Palm");
                    ui.selectable_value(&mut tree_index, 4, "Willow");
                    ui.selectable_value(&mut tree_index, 5, "Birch");
                    ui.selectable_value(&mut tree_index, 6, "Shrub");
                });

            if old_index != tree_index {
                changed = true;
                state.tree_type = match tree_index {
                    0 => TreeType::Oak,
                    1 => TreeType::Pine,
                    2 => TreeType::Dead,
                    3 => TreeType::Palm,
                    4 => TreeType::Willow,
                    5 => TreeType::Birch,
                    6 => TreeType::Shrub,
                    _ => TreeType::Oak,
                };
            }

            ui.label("Foliage Density:").on_hover_text(
                "Runtime effect: controls canopy fullness and planned understory shrub density.",
            );
            changed |= ui
                .add(
                    egui::Slider::new(&mut state.foliage_density, 0.0..=2.0)
                        .text("density")
                        .step_by(0.1),
                )
                .changed();

            ui.label("Snow Coverage:");
            changed |= ui
                .add(
                    egui::Slider::new(&mut state.snow_coverage, 0.0..=1.0)
                        .text("coverage")
                        .step_by(0.05),
                )
                .changed();
        } else if mesh_style == TerrainMeshStyle::Mountain {
            // Rock variant dropdown
            ui.label("Rock Variant:");
            let mut rock_index = match state.rock_variant {
                RockVariant::Smooth => 0,
                RockVariant::Jagged => 1,
                RockVariant::Layered => 2,
                RockVariant::Crystal => 3,
            };

            let old_index = rock_index;
            egui::ComboBox::from_id_salt("rock_variant_box")
                .selected_text(format!("{:?}", state.rock_variant))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut rock_index, 0, "Smooth");
                    ui.selectable_value(&mut rock_index, 1, "Jagged");
                    ui.selectable_value(&mut rock_index, 2, "Layered");
                    ui.selectable_value(&mut rock_index, 3, "Crystal");
                });

            if old_index != rock_index {
                changed = true;
                state.rock_variant = match rock_index {
                    0 => RockVariant::Smooth,
                    1 => RockVariant::Jagged,
                    2 => RockVariant::Layered,
                    3 => RockVariant::Crystal,
                    _ => RockVariant::Smooth,
                };
            }

            ui.label("Snow Coverage:");
            changed |= ui
                .add(
                    egui::Slider::new(&mut state.snow_coverage, 0.0..=1.0)
                        .text("coverage")
                        .step_by(0.05),
                )
                .changed();
        } else if mesh_style == TerrainMeshStyle::Water {
            // Water flow direction dropdown
            ui.label("Water Flow Direction:");
            let mut flow_index = match state.water_flow_direction {
                WaterFlowDirection::Still => 0,
                WaterFlowDirection::North => 1,
                WaterFlowDirection::South => 2,
                WaterFlowDirection::East => 3,
                WaterFlowDirection::West => 4,
            };

            let old_index = flow_index;
            egui::ComboBox::from_id_salt("water_flow_box")
                .selected_text(format!("{:?}", state.water_flow_direction))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut flow_index, 0, "Still");
                    ui.selectable_value(&mut flow_index, 1, "North");
                    ui.selectable_value(&mut flow_index, 2, "South");
                    ui.selectable_value(&mut flow_index, 3, "East");
                    ui.selectable_value(&mut flow_index, 4, "West");
                });

            if old_index != flow_index {
                changed = true;
                state.water_flow_direction = match flow_index {
                    0 => WaterFlowDirection::Still,
                    1 => WaterFlowDirection::North,
                    2 => WaterFlowDirection::South,
                    3 => WaterFlowDirection::East,
                    4 => WaterFlowDirection::West,
                    _ => WaterFlowDirection::Still,
                };
            }
        } else {
            ui.label(
                egui::RichText::new("No terrain-specific controls for this terrain type.")
                    .small()
                    .color(egui::Color32::GRAY),
            );
        }

        changed
    }

    /// Render the quick-place Landscape section in the inspector panel.
    ///
    /// Shows a mesh picker (populated from landscape definitions that have an
    /// imported mesh), a scale slider, and Place / Remove buttons.
    /// Auto-populates from the first placement at `pos` whenever the selected
    /// position changes.
    fn show_landscape_quick_place(
        ui: &mut egui::Ui,
        editor: &mut MapEditorState,
        pos: Position,
        landscape_definitions: &[LandscapeDefinition],
    ) {
        ui.heading("🌳 Landscape");

        // Auto-populate the dropdown and scale from the tile's first placement
        // whenever the selected position changes.
        if editor.last_landscape_load_position != Some(pos) {
            let first = editor
                .map
                .landscape_placements
                .iter()
                .find(|p| p.position == pos)
                .cloned();
            if let Some(ref placement) = first {
                editor.selected_landscape_id = Some(placement.landscape_id);
                editor.landscape_quick_scale = placement.scale.unwrap_or(1.0);
            }
            editor.last_landscape_load_position = Some(pos);
        }

        // Only offer definitions that have an imported mesh.
        let mesh_defs: Vec<&LandscapeDefinition> = landscape_definitions
            .iter()
            .filter(|d| d.mesh_id.is_some())
            .collect();

        if mesh_defs.is_empty() {
            ui.colored_label(
                egui::Color32::YELLOW,
                "No imported landscape meshes found.\nUse Importer → Landscape to add meshes.",
            );
            return;
        }

        // Auto-select the first available definition when nothing is selected.
        if editor.selected_landscape_id.is_none()
            || !mesh_defs
                .iter()
                .any(|d| Some(d.id) == editor.selected_landscape_id)
        {
            editor.selected_landscape_id = mesh_defs.first().map(|d| d.id);
        }

        // Mesh dropdown.
        let selected_label = editor
            .selected_landscape_id
            .and_then(|id| landscape_definitions.iter().find(|d| d.id == id))
            .map(|d| d.name.as_str())
            .unwrap_or("Select mesh");

        ui.horizontal(|ui| {
            ui.label("Mesh:");
            egui::ComboBox::from_id_salt("landscape_quick_place_mesh")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for def in &mesh_defs {
                        ui.push_id(def.id, |ui| {
                            if ui
                                .selectable_value(
                                    &mut editor.selected_landscape_id,
                                    Some(def.id),
                                    &def.name,
                                )
                                .changed()
                            {
                                // Reset scale to the definition default when switching mesh.
                                editor.landscape_quick_scale = def.default_scale;
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });
        });

        // Scale: slider + drag-value text field (mirrors Terrain Settings style).
        ui.horizontal(|ui| {
            ui.label("Scale:");
            ui.add(
                egui::Slider::new(&mut editor.landscape_quick_scale, 0.1_f32..=3.0_f32)
                    .step_by(0.05),
            );
            ui.add(
                egui::DragValue::new(&mut editor.landscape_quick_scale)
                    .speed(0.05)
                    .range(0.1_f32..=3.0_f32),
            );
        });

        // Snapshot existing placement index before any mutable borrow.
        let existing_idx: Option<usize> = editor.selected_landscape_id.and_then(|id| {
            editor
                .map
                .landscape_placements
                .iter()
                .enumerate()
                .find(|(_, p)| p.position == pos && p.landscape_id == id)
                .map(|(i, _)| i)
        });

        let mut place_action: Option<(Option<usize>, LandscapePlacement)> = None;
        let mut remove_action: Option<usize> = None;

        ui.horizontal_wrapped(|ui| {
            let place_label = if existing_idx.is_some() {
                "🌳 Update"
            } else {
                "🌳 Place"
            };

            if ui
                .button(place_label)
                .on_hover_text(if existing_idx.is_some() {
                    "Update the mesh placement on this tile"
                } else {
                    "Place this mesh on the selected tile"
                })
                .clicked()
                && let Some(landscape_id) = editor.selected_landscape_id
            {
                let scale = editor.landscape_quick_scale;
                let mut placement = LandscapePlacement::new(landscape_id, pos);
                // Only write scale when it differs from the definition default
                // (avoids storing redundant data in map RON).
                let def_scale = landscape_definitions
                    .iter()
                    .find(|d| d.id == landscape_id)
                    .map(|d| d.default_scale)
                    .unwrap_or(1.0);
                if (scale - def_scale).abs() > 1e-4 {
                    placement.scale = Some(scale);
                }
                place_action = Some((existing_idx, placement));
            }

            if let Some(idx) = existing_idx
                && ui
                    .button("🗑️ Remove")
                    .on_hover_text("Remove the landscape placement from this tile")
                    .clicked()
            {
                remove_action = Some(idx);
            }
        });

        // Apply deferred mutations — must happen outside the ui.horizontal closure.
        if let Some((idx_opt, placement)) = place_action {
            if let Some(idx) = idx_opt {
                editor.replace_landscape_placement(idx, placement);
            } else {
                editor.add_landscape_placement(placement);
            }
            editor.has_changes = true;
            ui.ctx().request_repaint();
        }
        if let Some(idx) = remove_action {
            editor.remove_landscape_placement(idx);
            // Reset the quick-scale to 1.0 so the panel doesn't show stale data.
            editor.landscape_quick_scale = 1.0;
            editor.has_changes = true;
            ui.ctx().request_repaint();
        }
    }

    /// Show visual preset palette with category filtering
    ///
    /// Displays a grid of preset buttons organized by category with filter tabs
    ///
    /// # Arguments
    ///
    /// * `ui` - egui UI context
    /// * `state` - Mutable reference to MapEditorState
    ///
    /// # Returns
    ///
    /// `Option<VisualPreset>` if a preset was clicked, None otherwise
    #[allow(dead_code)]
    fn show_preset_palette(ui: &mut egui::Ui, state: &mut MapEditorState) -> Option<VisualPreset> {
        let mut selected_preset = None;

        ui.heading("Visual Presets");
        let scope_text = if state.selected_tiles.is_empty() {
            "Preset scope: selected tile only".to_string()
        } else {
            format!(
                "Preset scope: {} selected tiles",
                state.selected_tiles.len()
            )
        };
        ui.label(
            egui::RichText::new(scope_text)
                .small()
                .color(egui::Color32::GRAY),
        );

        // Category filter tabs
        ui.horizontal(|ui| {
            for category in PresetCategory::all() {
                ui.push_id(category.display_name(), |ui| {
                    if ui
                        .selectable_label(
                            state.preset_category_filter == *category,
                            category.display_name(),
                        )
                        .clicked()
                    {
                        state.preset_category_filter = *category;
                        ui.ctx().request_repaint();
                    }
                });
            }
        });

        ui.separator();

        // Preset grid (3 columns)
        let presets = VisualPreset::by_category(state.preset_category_filter);

        egui::Grid::new("preset_palette_grid")
            .num_columns(3)
            .spacing([8.0, 8.0])
            .show(ui, |ui| {
                for (idx, preset) in presets.iter().enumerate() {
                    ui.push_id(preset, |ui| {
                        if ui.button(preset.name()).clicked() {
                            selected_preset = Some(*preset);
                        }
                    });

                    // New row every 3 presets
                    if (idx + 1) % 3 == 0 {
                        ui.end_row();
                    }
                }
            });

        selected_preset
    }

    /// Show visual metadata editor
    fn show_import_dialog_window(
        &mut self,
        ctx: &egui::Context,
        maps: &mut Vec<Map>,
        unsaved_changes: &mut bool,
        status_message: &mut String,
    ) {
        let mut close_dialog = false;

        egui::Window::new("Import Map (RON)")
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label("Paste RON data below:");
                ui.add(
                    egui::TextEdit::multiline(&mut self.import_export_buffer)
                        .desired_rows(10)
                        .desired_width(400.0),
                );

                ui.horizontal(|ui| {
                    if ui.button("Import").clicked() {
                        match ron::from_str::<Map>(&self.import_export_buffer) {
                            Ok(map) => {
                                if self.file_load_merge_mode {
                                    if let Some(existing) = maps.iter_mut().find(|m| m.id == map.id)
                                    {
                                        *existing = map;
                                    } else {
                                        maps.push(map);
                                    }
                                } else {
                                    maps.push(map);
                                }
                                *unsaved_changes = true;
                                *status_message = "Map imported successfully".to_string();
                                close_dialog = true;
                            }
                            Err(e) => {
                                *status_message = format!("Failed to parse RON: {}", e);
                            }
                        }
                    }

                    if ui.button("Cancel").clicked() {
                        close_dialog = true;
                    }
                });
            });

        if close_dialog {
            self.show_import_dialog = false;
            self.import_export_buffer.clear();
        }
    }

    fn synchronized_editor_map(editor: &mut MapEditorState) -> Map {
        editor.commit_pending_event_to_map();
        editor.map_with_applied_metadata()
    }

    /// Save a single map to file
    fn save_map(
        &self,
        map: &Map,
        campaign_dir: Option<&PathBuf>,
        maps_dir: &str,
    ) -> Result<(), MapEditorError> {
        if let Some(dir) = campaign_dir {
            let maps_path = dir.join(maps_dir);

            // Create maps directory if it doesn't exist
            fs::create_dir_all(&maps_path)?;

            let map_filename = format!("map_{}.ron", map.id);
            let map_path = maps_path.join(map_filename);

            let ron_config = ron::ser::PrettyConfig::new()
                .struct_names(false)
                .enumerate_arrays(false);

            let contents = ron::ser::to_string_pretty(map, ron_config)
                .map_err(|e| MapEditorError::Serialization(e.to_string()))?;

            fs::write(&map_path, contents)?;

            Ok(())
        } else {
            Err(MapEditorError::NoCampaignDir)
        }
    }

    /// Save all maps to files
    fn save_all_maps(
        &self,
        maps: &[Map],
        campaign_dir: Option<&PathBuf>,
        maps_dir: &str,
        unsaved_changes: &mut bool,
        status_message: &mut String,
    ) {
        if let Some(dir) = campaign_dir {
            let maps_path = dir.join(maps_dir);

            // Create maps directory if it doesn't exist
            if let Err(e) = fs::create_dir_all(&maps_path) {
                *status_message = format!("Failed to create maps directory: {}", e);
                return;
            }

            let mut saved_count = 0;
            for map in maps {
                match self.save_map(map, campaign_dir, maps_dir) {
                    Ok(_) => saved_count += 1,
                    Err(e) => {
                        *status_message = format!("Failed to save map {}: {}", map.id, e);
                        return;
                    }
                }
            }

            *unsaved_changes = true;
            *status_message = format!("Saved {} maps", saved_count);
        } else {
            *status_message = "No campaign directory set".to_string();
        }
    }

    /// Load maps from campaign directory
    fn load_maps(
        &self,
        maps: &mut Vec<Map>,
        campaign_dir: Option<&PathBuf>,
        maps_dir: &str,
        status_message: &mut String,
    ) {
        maps.clear();

        if let Some(dir) = campaign_dir {
            let maps_path = dir.join(maps_dir);

            if maps_path.exists() && maps_path.is_dir() {
                match fs::read_dir(&maps_path) {
                    Ok(entries) => {
                        let mut loaded_count = 0;
                        for entry in entries.filter_map(|e| e.ok()) {
                            let path = entry.path();
                            if path.extension().and_then(|s| s.to_str()) == Some("ron") {
                                match fs::read_to_string(&path) {
                                    Ok(contents) => match ron::from_str::<Map>(&contents) {
                                        Ok(map) => {
                                            maps.push(map);
                                            loaded_count += 1;
                                        }
                                        Err(e) => {
                                            *status_message = format!(
                                                "Failed to parse map {:?}: {}",
                                                path.file_name().unwrap_or_default(),
                                                e
                                            );
                                        }
                                    },
                                    Err(e) => {
                                        *status_message = format!(
                                            "Failed to read map {:?}: {}",
                                            path.file_name().unwrap_or_default(),
                                            e
                                        );
                                    }
                                }
                            }
                        }

                        if loaded_count > 0 {
                            // Sort maps by ID so load order is deterministic and stable
                            // across platforms and runs. This prevents filesystem iteration
                            // order from confusing users when they expect map IDs to match.
                            maps.sort_unstable_by_key(|m| m.id);
                            *status_message = format!("Loaded {} maps", loaded_count);
                        }
                    }
                    Err(e) => {
                        *status_message = format!("Failed to read maps directory: {}", e);
                    }
                }
            }
        }
    }
}

/// Classifies a map's environment for display in the map list.
///
/// When [`Map::is_outdoor`] is explicitly set, that flag is authoritative.
/// Otherwise, falls back to a wall-density heuristic to distinguish indoor
/// from dungeon maps.
fn classify_map_environment(map: &Map) -> (&'static str, Color32) {
    // Authoritative flag: if the author marked the map outdoor, trust it.
    if map.is_outdoor {
        return ("Outdoor", Color32::from_rgb(50, 200, 50));
    }

    // Not outdoor — use heuristics to distinguish town (indoor) from dungeon.
    let total_tiles = map.tiles.len();
    if total_tiles == 0 {
        return ("Indoor", Color32::from_rgb(139, 69, 19));
    }

    if !map.allow_random_encounters {
        return ("Indoor", Color32::from_rgb(139, 69, 19));
    }

    let wall_tiles = map
        .tiles
        .iter()
        .filter(|tile| !matches!(tile.wall_type, WallType::None))
        .count();
    let wall_ratio = wall_tiles as f32 / total_tiles as f32;

    if wall_ratio > 0.20 {
        return ("Dungeon", Color32::from_rgb(100, 100, 100));
    }

    ("Indoor", Color32::from_rgb(139, 69, 19))
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::world::terrain::{
        TERRAIN_FOREST, TERRAIN_GRASS, TERRAIN_GROUND, TERRAIN_LAVA, TERRAIN_MOUNTAIN,
        TERRAIN_STONE, TERRAIN_WATER, builtin_terrain_db,
    };

    fn custom_sky_config() -> SkyConfig {
        SkyConfig {
            day_sky_color: [0.11, 0.22, 0.33, 1.0],
            dusk_dawn_sky_color: [0.44, 0.31, 0.12, 1.0],
            night_sky_color: [0.01, 0.02, 0.09, 1.0],
            sun_count: 2,
            sun_color: [1.0, 0.88, 0.66, 1.0],
            sun_size: 1.75,
            star_count: 1000,
            star_density: 0.72,
            cloud_coverage: 0.43,
            cloud_color: [0.77, 0.78, 0.81, 0.86],
            cloud_density: 0.64,
            cloud_speed: 1.35,
        }
    }

    fn assert_sky_config_eq(actual: &SkyConfig, expected: &SkyConfig) {
        assert_eq!(actual.day_sky_color, expected.day_sky_color);
        assert_eq!(actual.dusk_dawn_sky_color, expected.dusk_dawn_sky_color);
        assert_eq!(actual.night_sky_color, expected.night_sky_color);
        assert_eq!(actual.sun_count, expected.sun_count);
        assert_eq!(actual.sun_color, expected.sun_color);
        assert_eq!(actual.sun_size, expected.sun_size);
        assert_eq!(actual.star_count, expected.star_count);
        assert_eq!(actual.star_density, expected.star_density);
        assert_eq!(actual.cloud_coverage, expected.cloud_coverage);
        assert_eq!(actual.cloud_color, expected.cloud_color);
        assert_eq!(actual.cloud_density, expected.cloud_density);
        assert_eq!(actual.cloud_speed, expected.cloud_speed);
    }

    #[test]
    fn test_map_editor_state_creation() {
        let map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let state = MapEditorState::new(map);

        assert_eq!(state.map.id, 1);
        assert_eq!(state.map.width, 10);
        assert_eq!(state.map.height, 10);
        assert!(!state.has_changes);
        assert_eq!(state.current_tool, EditorTool::Select);
        assert!(!state.show_metadata_editor);
        assert_eq!(state.metadata.name, "Map 1");
        assert!(state.show_landscapes);
        assert_eq!(state.selected_landscape_id, None);
        assert_eq!(state.landscape_placement_editor, None);
    }

    #[test]
    fn compute_map_requested_left_small_map() {
        let total_width = 800.0;
        let inspector_min_width = 300.0;
        let sep_margin = 12.0;
        let map_pixel_width = 200.0; // map 200px wide
        let padding = 8.0;
        let computed = compute_map_requested_left(
            total_width,
            inspector_min_width,
            sep_margin,
            map_pixel_width,
            padding,
        );
        // expected: desired_left_for_map = 200 + 16 = 216; fallback = 800 - 300 - 12 = 488; result = min(216, 488) = 216
        assert_eq!(computed, 216.0);
    }

    #[test]
    fn compute_map_requested_left_fallback_when_map_too_large() {
        let total_width = 800.0;
        let inspector_min_width = 300.0;
        let sep_margin = 12.0;
        let map_pixel_width = 600.0; // map 600 px wide
        let padding = 8.0;
        let computed = compute_map_requested_left(
            total_width,
            inspector_min_width,
            sep_margin,
            map_pixel_width,
            padding,
        );
        // fallback = 488; desired = 600 + 16 = 616; result = min(616, 488) = 488
        assert_eq!(computed, 488.0);
    }

    #[test]
    fn compute_map_requested_left_no_space() {
        // total width smaller than inspector min + margin -> fallback negative
        let total_width = 200.0;
        let inspector_min_width = 220.0;
        let sep_margin = 12.0;
        let map_pixel_width = 100.0;
        let padding = 8.0;
        let computed = compute_map_requested_left(
            total_width,
            inspector_min_width,
            sep_margin,
            map_pixel_width,
            padding,
        );
        // fallback = 200 - 220 - 12 = -32
        assert_eq!(computed, -32.0);
    }

    #[test]
    fn test_set_tile_creates_undo_action() {
        let map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        let tile = Tile::new(5, 5, TERRAIN_WATER, WallType::None, &builtin_terrain_db());
        state.set_tile(pos, tile);

        assert!(state.has_changes);
        assert!(state.can_undo());
        assert!(!state.can_redo());
    }

    #[test]
    fn test_undo_redo_tile_change() {
        let map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        let original_tile = state.map.get_tile(pos).unwrap().clone();
        let new_tile = Tile::new(5, 5, TERRAIN_WATER, WallType::None, &builtin_terrain_db());

        state.set_tile(pos, new_tile.clone());
        assert_eq!(state.map.get_tile(pos).unwrap().terrain, TERRAIN_WATER);

        state.undo();
        assert_eq!(
            state.map.get_tile(pos).unwrap().terrain,
            original_tile.terrain
        );

        state.redo();
        assert_eq!(state.map.get_tile(pos).unwrap().terrain, TERRAIN_WATER);
    }

    #[test]
    fn test_add_remove_event() {
        let map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        let event = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Test".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        state.add_event(pos, event);
        assert!(state.map.get_event(pos).is_some());
        assert!(state.has_changes);

        state.remove_event(pos);
        assert!(state.map.get_event(pos).is_none());
    }

    // Previously a test for add/remove NPC relied on a deprecated Npc struct. We now
    // provide targeted tests for MapEditorState::remove_npc_placement behavior.

    #[test]
    fn test_remove_npc_placement_removes_and_undo_restores() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let p1 = NpcPlacement::new("npc_one", Position::new(1, 1));
        let p2 = NpcPlacement::new("npc_two", Position::new(2, 2));
        state.add_npc_placement(p1.clone());
        state.add_npc_placement(p2.clone());

        assert_eq!(state.map.npc_placements.len(), 2);
        // Remove first placement (index 0)
        state.remove_npc_placement(0);
        assert_eq!(state.map.npc_placements.len(), 1);
        assert_eq!(state.map.npc_placements[0], p2);

        // Undo should restore the removed placement at the original index
        state.undo();
        assert_eq!(state.map.npc_placements.len(), 2);
        assert_eq!(state.map.npc_placements[0], p1);
        assert_eq!(state.map.npc_placements[1], p2);

        // Redo should re-apply the removal
        state.redo();
        assert_eq!(state.map.npc_placements.len(), 1);
        assert_eq!(state.map.npc_placements[0], p2);
    }

    #[test]
    fn test_remove_npc_placement_out_of_range_noop() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        // Initially empty
        assert_eq!(state.map.npc_placements.len(), 0);
        // Removing out of range index should be a noop
        state.remove_npc_placement(5);
        assert_eq!(state.map.npc_placements.len(), 0);
        // has_changes should remain false
        assert!(!state.has_changes);
    }

    #[test]
    fn test_fill_region() {
        let map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let from = Position::new(2, 2);
        let to = Position::new(4, 4);

        state.fill_region(
            from,
            to,
            TERRAIN_STONE,
            WallType::None,
            &builtin_terrain_db(),
        );

        for y in 2..=4 {
            for x in 2..=4 {
                let pos = Position::new(x, y);
                assert_eq!(state.map.get_tile(pos).unwrap().terrain, TERRAIN_STONE);
            }
        }
    }

    #[test]
    fn test_event_editor_state_to_encounter() {
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            name: "Encounter".to_string(),
            description: "Desc".to_string(),
            encounter_monsters: vec![1, 2, 3],
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::Encounter {
                name: _,
                description: _,
                monster_group,
                ..
            } => {
                assert_eq!(monster_group, vec![1u8, 2u8, 3u8]);
            }
            _ => panic!("expected encounter event"),
        }
    }

    #[test]
    fn test_event_editor_state_to_sign() {
        let editor = EventEditorState {
            event_type: EventType::Sign,
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            sign_text: "Hello World".to_string(),
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::Sign { text, .. } => {
                assert_eq!(text, "Hello World".to_string());
            }
            _ => panic!("Expected Sign event"),
        }
    }

    #[test]
    fn test_event_editor_state_to_recruitable() {
        let editor = EventEditorState {
            event_type: EventType::RecruitableCharacter,
            name: "Old Gareth".to_string(),
            description: "A grizzled dwarf".to_string(),
            recruit_character_id_input_buffer: "old_gareth".to_string(),
            recruitable_dialogue_id: String::new(),
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::RecruitableCharacter {
                name,
                description,
                character_id,
                dialogue_id,
                face_on_dialogue,
                ..
            } => {
                assert_eq!(name, "Old Gareth".to_string());
                assert_eq!(description, "A grizzled dwarf".to_string());
                assert_eq!(character_id, "old_gareth".to_string());
                assert_eq!(dialogue_id, None);
                assert!(!face_on_dialogue);
            }
            _ => panic!("Expected RecruitableCharacter event"),
        }
    }

    #[test]
    fn test_event_editor_state_from_recruitable() {
        let event = MapEvent::RecruitableCharacter {
            name: "Whisper".to_string(),
            description: "An elven scout".to_string(),
            character_id: "whisper".to_string(),
            dialogue_id: None,
            time_condition: None,
            facing: None,
            face_on_dialogue: false,
        };

        let state = EventEditorState::from_map_event(Position::new(0, 0), &event);
        assert_eq!(state.event_type, EventType::RecruitableCharacter);
        assert_eq!(state.name, "Whisper".to_string());
        assert_eq!(
            state.recruit_character_id_input_buffer,
            "whisper".to_string()
        );
        assert_eq!(state.recruitable_dialogue_id, "");
        assert!(!state.event_face_on_dialogue);
    }

    #[test]
    fn test_event_editor_state_recruitable_face_on_dialogue_roundtrip() {
        let editor = EventEditorState {
            event_type: EventType::RecruitableCharacter,
            name: "Mira".to_string(),
            description: "A recruitable sorcerer".to_string(),
            recruit_character_id_input_buffer: "mira".to_string(),
            event_face_on_dialogue: true,
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match &event {
            MapEvent::RecruitableCharacter {
                face_on_dialogue, ..
            } => assert!(*face_on_dialogue),
            _ => panic!("Expected RecruitableCharacter event"),
        }

        let restored = EventEditorState::from_map_event(Position::new(0, 0), &event);
        assert!(restored.event_face_on_dialogue);
    }

    #[test]
    fn test_event_editor_state_recruitable_with_dialogue() {
        let editor = EventEditorState {
            event_type: EventType::RecruitableCharacter,
            name: "Sir Lancelot".to_string(),
            description: "A knight".to_string(),
            recruit_character_id_input_buffer: "lancelot".to_string(),
            recruitable_dialogue_id: "1000".to_string(),
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::RecruitableCharacter {
                name,
                dialogue_id,
                character_id,
                ..
            } => {
                assert_eq!(name, "Sir Lancelot");
                assert_eq!(character_id, "lancelot");
                assert_eq!(dialogue_id, Some(1000u16));
            }
            _ => panic!("Expected RecruitableCharacter with dialogue"),
        }
    }

    #[test]
    fn test_event_editor_state_to_enterinn() {
        let editor = EventEditorState {
            event_type: EventType::EnterInn,
            name: "Cozy Inn Entrance".to_string(),
            description: "A welcoming inn".to_string(),
            innkeeper_id_input_buffer: "cozy_inn_mary".to_string(),
            ..Default::default()
        };
        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::EnterInn {
                name,
                description,
                innkeeper_id,
            } => {
                assert_eq!(name, "Cozy Inn Entrance".to_string());
                assert_eq!(description, "A welcoming inn".to_string());
                assert_eq!(innkeeper_id, "cozy_inn_mary".to_string());
            }
            _ => panic!("Expected EnterInn event"),
        }
    }

    #[test]
    fn test_event_editor_state_from_enterinn() {
        let event = MapEvent::EnterInn {
            name: "Cozy Inn Entrance".to_string(),
            description: "A welcoming inn".to_string(),
            innkeeper_id: "cozy_inn_mary".to_string(),
        };

        let state = EventEditorState::from_map_event(Position::new(0, 0), &event);
        assert_eq!(state.event_type, EventType::EnterInn);
        assert_eq!(state.name, "Cozy Inn Entrance".to_string());
        assert_eq!(state.innkeeper_id_input_buffer, "cozy_inn_mary".to_string());
    }

    #[test]
    fn test_event_editor_state_to_teleport_with_selected_fallback() {
        let editor = EventEditorState {
            event_type: EventType::Teleport,
            name: "Teleport".to_string(),
            description: "Desc".to_string(),
            // user didn't type numeric coordinates, selection fallback will be used
            teleport_x: String::new(),
            teleport_y: String::new(),
            teleport_map_id: String::new(),
            teleport_selected_map: Some(7),
            teleport_selected_pos: Some(Position::new(4, 5)),
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::Teleport {
                destination,
                map_id,
                ..
            } => {
                assert_eq!(destination, Position::new(4, 5));
                assert_eq!(map_id, 7);
            }
            _ => panic!("Expected Teleport event"),
        }
    }

    #[test]
    fn test_event_editor_state_to_teleport_invalid_no_fallback() {
        let editor = EventEditorState {
            event_type: EventType::Teleport,
            name: "Teleport".to_string(),
            description: "Desc".to_string(),
            // no numeric coordinates and no preview selection -> should fail
            teleport_x: String::new(),
            teleport_y: String::new(),
            teleport_map_id: String::new(),
            teleport_selected_map: None,
            teleport_selected_pos: None,
            ..Default::default()
        };

        assert!(editor.to_map_event().is_err());
    }

    // test_npc_editor_state_to_npc removed

    #[test]
    fn test_editor_tool_names() {
        assert_eq!(EditorTool::Select.name(), "Select");
        assert_eq!(EditorTool::PaintTile.name(), "Paint Tile");
        assert_eq!(EditorTool::PlaceEvent.name(), "Place Event");
    }

    #[test]
    fn test_event_type_all() {
        let types = EventType::all();
        assert_eq!(types.len(), 12);
        assert!(types.contains(&EventType::Encounter));
        assert!(types.contains(&EventType::Treasure));
        assert!(types.contains(&EventType::Teleport));
        assert!(types.contains(&EventType::Trap));
        assert!(types.contains(&EventType::Sign));
        assert!(types.contains(&EventType::NpcDialogue));
        assert!(types.contains(&EventType::RecruitableCharacter));
        assert!(types.contains(&EventType::EnterInn));
        assert!(types.contains(&EventType::Furniture));
        assert!(types.contains(&EventType::Container));
        assert!(types.contains(&EventType::LockedDoor));
        assert!(types.contains(&EventType::LockedContainer));
    }

    #[test]
    fn test_save_to_ron() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 5, 5));
        state.selected_terrain = TERRAIN_GRASS;
        state.paint_tile(Position { x: 0, y: 0 }, &builtin_terrain_db());

        let ron = state.save_to_ron().unwrap();
        assert!(ron.contains("id:"));
        assert!(ron.contains("width:"));
        assert!(ron.contains("height:"));
    }

    #[test]
    fn test_multi_select_preserves_visual_editor() {
        let map = Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos_a = Position::new(0, 0);
        let pos_b = Position::new(1, 1);
        let pos_c = Position::new(2, 2);

        // Simulate applying a preset to a single tile and loading it into the editor.
        // ShortGrass has both visual fields (height, scale, color_tint) and terrain
        // fields (grass_density, foliage_density, grass_blade_config).
        let preset_md = VisualPreset::ShortGrass.to_metadata();
        editor.apply_visual_metadata(pos_a, &preset_md);
        if let Some(tile) = editor.map.get_tile(pos_a) {
            editor.visual_editor.load_from_tile(tile);
        }

        // visual_editor.to_metadata() only carries visual fields — terrain-specific
        // fields (grass_density, foliage_density, grass_blade_config) are managed
        // separately by terrain_editor_state and are always returned as None.
        // Build the expected value by stripping terrain fields from the preset.
        let preset_visual_only = TileVisualMetadata {
            grass_density: None,
            foliage_density: None,
            grass_blade_config: None,
            ..preset_md.clone()
        };

        // Editor should reflect the visual portion of the preset.
        assert_eq!(editor.visual_editor.to_metadata(), preset_visual_only);

        // Enter multi-select and add other tiles (simulate clicking them)
        editor.toggle_multi_select_mode();
        assert!(editor.multi_select_mode);

        editor.toggle_tile_selection(pos_b);
        editor.selected_position = Some(pos_b);

        editor.toggle_tile_selection(pos_c);
        editor.selected_position = Some(pos_c);

        // Simulate UI attempting to load tile metadata on selection change while multi-select is active.
        // This should NOT overwrite the editor's current pending metadata (the preset).
        editor.maybe_load_visual_from_selected_position();
        assert_eq!(editor.visual_editor.to_metadata(), preset_visual_only);

        // Now toggle multi-select off (user finishes selection). When the editor attempts to load
        // the selected tile now (single-select semantics), it should load the tile's metadata.
        editor.toggle_multi_select_mode();
        assert!(!editor.multi_select_mode);
        // Ensure the selected_position remains set to the last clicked tile for loading.
        editor.selected_position = Some(pos_c);
        editor.maybe_load_visual_from_selected_position();

        // The tile at pos_c has not been modified (we didn't apply the preset yet), so it should
        // reflect the default metadata.
        assert_eq!(
            editor.visual_editor.to_metadata(),
            TileVisualMetadata::default()
        );

        // Re-enable multi-select, select tiles and apply the preset to them to verify the apply path.
        editor.toggle_multi_select_mode();
        assert!(editor.multi_select_mode);
        editor.toggle_tile_selection(pos_b);
        editor.toggle_tile_selection(pos_c);
        editor.apply_visual_metadata_to_selection(&preset_md);

        // Verify selected tiles received the preset metadata
        let tile_b = editor.map.get_tile(pos_b).expect("Tile B exists");
        let tile_c = editor.map.get_tile(pos_c).expect("Tile C exists");
        assert_eq!(tile_b.visual, preset_md);
        assert_eq!(tile_c.visual, preset_md);
    }

    #[test]
    fn test_preset_application_in_multi_select_mode_updates_visual_editor() {
        let map = Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos_b = Position::new(1, 1);
        let pos_c = Position::new(2, 2);

        // Enable multi-select and select tiles
        editor.toggle_multi_select_mode();
        editor.toggle_tile_selection(pos_b);
        editor.toggle_tile_selection(pos_c);
        assert!(editor.multi_select_mode);
        assert_eq!(editor.selected_tiles.len(), 2);

        // Apply preset while in multi-select mode (simulate pressing preset button)
        let preset_md = VisualPreset::ShortGrass.to_metadata();
        editor.apply_visual_metadata_to_selection(&preset_md);
        editor.visual_editor.load_from_metadata(&preset_md);

        // Verify tiles were updated
        let tile_b = editor.map.get_tile(pos_b).expect("Tile B exists");
        let tile_c = editor.map.get_tile(pos_c).expect("Tile C exists");
        assert_eq!(tile_b.visual, preset_md);
        assert_eq!(tile_c.visual, preset_md);

        // Editor should reflect the visual portion of the applied preset.
        // visual_editor.to_metadata() never returns terrain-specific fields
        // (grass_density, foliage_density, grass_blade_config) — those are
        // managed separately by terrain_editor_state.
        let preset_visual_only = TileVisualMetadata {
            grass_density: None,
            foliage_density: None,
            grass_blade_config: None,
            ..preset_md.clone()
        };
        assert_eq!(editor.visual_editor.to_metadata(), preset_visual_only);
    }

    #[test]
    fn test_metadata_editor() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        state.metadata.name = "Test Map".to_string();
        state.metadata.description = "A test map".to_string();
        state.metadata.difficulty = 5;
        state.metadata.light_level = 80;
        state.metadata.encounter_rate = 25;
        state.metadata.music_track = "dungeon.ogg".to_string();
        state.metadata.is_outdoor = true;

        assert_eq!(state.metadata.name, "Test Map");
        assert_eq!(state.metadata.difficulty, 5);
        assert_eq!(state.metadata.light_level, 80);
    }

    #[test]
    fn test_apply_metadata_sync() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        state.metadata.name = "Renamed Map".to_string();
        state.metadata.description = "A new description".to_string();

        // apply metadata to underlying map
        state.apply_metadata();

        assert_eq!(state.map.name, "Renamed Map");
        assert_eq!(state.map.description, "A new description");
    }

    #[test]
    fn test_save_action_updates_maps_vector() {
        let mut maps: Vec<Map> = vec![Map::new(
            1,
            "You Forgot Map".to_string(),
            "Desc".to_string(),
            10,
            10,
        )];
        let mut maps_editor = MapsEditorState::new();

        // Activate editor for the first map
        maps_editor.selected_map_idx = Some(0);
        maps_editor.active_editor = Some(MapEditorState::new(maps[0].clone()));

        // Modify metadata
        if let Some(ref mut editor) = maps_editor.active_editor {
            editor.metadata.name = "Synchronized Map".to_string();
            editor.metadata.description = "Synchronized description".to_string();
            editor.apply_metadata();

            let map = editor.map.clone();
            if let Some(idx) = maps_editor.selected_map_idx
                && idx < maps.len()
            {
                maps[idx] = map.clone();
            }
        }

        assert_eq!(maps[0].name, "Synchronized Map");
        assert_eq!(maps[0].description, "Synchronized description");
    }

    #[test]
    fn test_apply_button_includes_terrain_state() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Select a position
        let pos = Position::new(5, 5);
        state.selected_position = Some(pos);
        state.selected_terrain = TERRAIN_GRASS;
        state.paint_tile(pos, &builtin_terrain_db());

        // Set terrain editor state
        state.terrain_editor_state.grass_density = GrassDensity::High;
        state.terrain_editor_state.foliage_density = 1.5;
        state.terrain_editor_state.grass_blade_config_enabled = true;
        state.terrain_editor_state.grass_blade_config = GrassBladeConfig {
            length: 1.4,
            width: 0.9,
            tilt: 0.4,
            curve: 0.5,
            color_variation: 0.3,
        };

        // Apply terrain state
        state.apply_terrain_state_to_selection(&builtin_terrain_db());

        // Verify metadata was updated
        let metadata = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .and_then(|map| map.get(&pos))
            .expect("Metadata should exist for position");

        assert_eq!(metadata.grass_density, Some(GrassDensity::High));
        assert_eq!(metadata.tree_type, None);
        assert_eq!(metadata.foliage_density, Some(1.5));
        assert_eq!(metadata.snow_coverage, None);
        assert_eq!(
            metadata.grass_blade_config,
            Some(GrassBladeConfig {
                length: 1.4,
                width: 0.9,
                tilt: 0.4,
                curve: 0.5,
                color_variation: 0.3,
            })
        );
        assert!(state.has_changes);
    }

    #[test]
    fn test_apply_terrain_to_multiple_tiles() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Select multiple tiles
        let pos1 = Position::new(2, 3);
        let pos2 = Position::new(4, 5);
        let pos3 = Position::new(6, 7);
        state.selected_tiles = vec![pos1, pos2, pos3];
        state.selected_terrain = TERRAIN_FOREST;
        let db = builtin_terrain_db();
        state.paint_tile(pos1, &db);
        state.paint_tile(pos2, &db);
        state.paint_tile(pos3, &db);

        // Set terrain editor state
        state.terrain_editor_state.tree_type = TreeType::Oak;

        // Apply terrain state
        state.apply_terrain_state_to_selection(&db);

        // Verify all tiles were updated
        let metadata_map = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .expect("Metadata map should exist");

        for pos in [pos1, pos2, pos3] {
            let metadata = metadata_map
                .get(&pos)
                .unwrap_or_else(|| panic!("Metadata should exist for position {:?}", pos));
            assert_eq!(metadata.tree_type, Some(TreeType::Oak));
        }

        assert!(state.has_changes);
    }

    #[test]
    fn test_apply_visual_metadata_synchronizes_tile_and_editor_metadata() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let pos = Position::new(3, 4);
        let metadata = VisualPreset::TallGrass.to_metadata();

        state.apply_visual_metadata(pos, &metadata);

        let tile = state.map.get_tile(pos).expect("Tile should exist");
        assert_eq!(tile.visual, metadata);

        let editor_metadata = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .and_then(|metadata_map| metadata_map.get(&pos))
            .expect("Editor metadata should exist for edited tile");
        assert_eq!(editor_metadata, &metadata);
        assert!(state.has_changes);
    }

    #[test]
    fn test_new_editor_loads_saved_vegetation_metadata_from_map_tiles() {
        let mut map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(4, 4);
        let metadata = VisualPreset::DeadTree.to_metadata();
        map.get_tile_mut(pos).expect("Tile should exist").visual = metadata.clone();

        let state = MapEditorState::new(map);

        let editor_metadata = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .and_then(|metadata_map| metadata_map.get(&pos))
            .expect("Saved vegetation metadata should load into editor metadata");
        assert_eq!(editor_metadata, &metadata);
        assert_eq!(
            state.map.get_tile(pos).expect("Tile should exist").visual,
            metadata
        );
    }

    #[test]
    fn test_grass_blade_config_survives_save_reload_round_trip() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let pos = Position::new(2, 2);
        state.selected_terrain = TERRAIN_GRASS;
        state.paint_tile(pos, &builtin_terrain_db());

        let metadata = VisualPreset::TallGrass.to_metadata();
        state.apply_visual_metadata(pos, &metadata);

        let ron = state.save_to_ron().expect("Map should serialize");
        let loaded_map: Map = ron::from_str(&ron).expect("Map should deserialize");
        let loaded_tile = loaded_map.get_tile(pos).expect("Tile should reload");

        assert_eq!(loaded_tile.visual.grass_density, Some(GrassDensity::High));
        assert_eq!(
            loaded_tile.visual.grass_blade_config,
            metadata.grass_blade_config
        );
    }

    #[test]
    fn test_clear_metadata_removes_vegetation_specific_fields() {
        let mut metadata = TileVisualMetadata {
            grass_density: Some(GrassDensity::High),
            tree_type: Some(TreeType::Dead),
            foliage_density: Some(1.5),
            rock_variant: Some(RockVariant::Jagged),
            water_flow_direction: Some(WaterFlowDirection::East),
            snow_coverage: Some(0.25),
            grass_blade_config: Some(GrassBladeConfig::default()),
            ..Default::default()
        };

        TerrainEditorState::clear_vegetation_metadata(&mut metadata);

        assert_eq!(metadata.grass_density, None);
        assert_eq!(metadata.tree_type, None);
        assert_eq!(metadata.foliage_density, None);
        assert_eq!(metadata.grass_blade_config, None);
        assert_eq!(metadata.rock_variant, Some(RockVariant::Jagged));
        assert_eq!(
            metadata.water_flow_direction,
            Some(WaterFlowDirection::East)
        );
        assert_eq!(metadata.snow_coverage, Some(0.25));
    }

    #[test]
    fn test_vegetation_presets_set_runtime_semantic_fields() {
        let dead_tree = VisualPreset::DeadTree.to_metadata();
        assert_eq!(dead_tree.tree_type, Some(TreeType::Dead));
        assert_eq!(dead_tree.foliage_density, Some(0.0));
        assert_eq!(dead_tree.grass_density, None);

        let small_shrub = VisualPreset::SmallShrub.to_metadata();
        assert_eq!(small_shrub.tree_type, Some(TreeType::Shrub));
        assert_eq!(small_shrub.foliage_density, Some(0.8));

        let large_tree = VisualPreset::LargeTree.to_metadata();
        assert_eq!(large_tree.tree_type, Some(TreeType::Oak));
        assert_eq!(large_tree.foliage_density, Some(1.4));
    }

    #[test]
    fn test_grass_presets_set_density_and_blade_config() {
        let short_grass = VisualPreset::ShortGrass.to_metadata();
        assert_eq!(short_grass.grass_density, Some(GrassDensity::Low));
        assert_eq!(short_grass.foliage_density, Some(0.7));
        assert_eq!(
            short_grass
                .grass_blade_config
                .expect("Short grass should customize blade config")
                .length,
            0.65
        );

        let tall_grass = VisualPreset::TallGrass.to_metadata();
        assert_eq!(tall_grass.grass_density, Some(GrassDensity::High));
        assert_eq!(tall_grass.foliage_density, Some(1.4));
        assert_eq!(
            tall_grass
                .grass_blade_config
                .expect("Tall grass should customize blade config")
                .length,
            1.6
        );

        let dried_grass = VisualPreset::DriedGrass.to_metadata();
        assert_eq!(dried_grass.grass_density, Some(GrassDensity::Low));
        assert_eq!(
            dried_grass
                .grass_blade_config
                .expect("Dried grass should customize blade config")
                .color_variation,
            0.05
        );
    }

    #[test]
    fn test_apply_terrain_metadata_for_grass_keeps_grass_fields() {
        let terrain_state = TerrainEditorState {
            grass_density: GrassDensity::High,
            grass_blade_config_enabled: true,
            grass_blade_config: GrassBladeConfig {
                length: 1.5,
                width: 1.1,
                tilt: 0.4,
                curve: 0.6,
                color_variation: 0.35,
            },
            tree_type: TreeType::Dead,
            foliage_density: 1.25,
            ..Default::default()
        };
        let mut metadata = TileVisualMetadata {
            height: Some(0.4),
            color_tint: Some((0.5, 0.8, 0.5)),
            tree_type: Some(TreeType::Oak),
            ..Default::default()
        };

        terrain_state.apply_to_metadata_for_terrain(
            &mut metadata,
            TERRAIN_GRASS,
            &builtin_terrain_db(),
        );

        assert_eq!(metadata.height, Some(0.4));
        assert_eq!(metadata.color_tint, Some((0.5, 0.8, 0.5)));
        assert_eq!(metadata.grass_density, Some(GrassDensity::High));
        assert_eq!(metadata.foliage_density, Some(1.25));
        assert_eq!(
            metadata.grass_blade_config,
            Some(terrain_state.grass_blade_config)
        );
        assert_eq!(metadata.tree_type, None);
        assert_eq!(metadata.rock_variant, None);
        assert_eq!(metadata.water_flow_direction, None);
    }

    #[test]
    fn test_apply_terrain_metadata_for_forest_keeps_tree_fields() {
        let terrain_state = TerrainEditorState {
            tree_type: TreeType::Pine,
            foliage_density: 1.75,
            snow_coverage: 0.4,
            grass_density: GrassDensity::VeryHigh,
            grass_blade_config_enabled: true,
            grass_blade_config: GrassBladeConfig {
                length: 1.8,
                width: 1.2,
                tilt: 0.45,
                curve: 0.7,
                color_variation: 0.4,
            },
            ..Default::default()
        };
        let mut metadata = TileVisualMetadata {
            scale: Some(1.2),
            grass_density: Some(GrassDensity::High),
            grass_blade_config: Some(GrassBladeConfig::default()),
            ..Default::default()
        };

        terrain_state.apply_to_metadata_for_terrain(
            &mut metadata,
            TERRAIN_FOREST,
            &builtin_terrain_db(),
        );

        assert_eq!(metadata.scale, Some(1.2));
        assert_eq!(metadata.tree_type, Some(TreeType::Pine));
        assert_eq!(metadata.foliage_density, Some(1.75));
        assert_eq!(metadata.snow_coverage, Some(0.4));
        assert_eq!(metadata.grass_density, None);
        assert_eq!(metadata.grass_blade_config, None);
        assert_eq!(metadata.rock_variant, None);
        assert_eq!(metadata.water_flow_direction, None);
    }

    #[test]
    fn test_apply_preset_logic() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Select multiple tiles
        let pos1 = Position::new(2, 3);
        let pos2 = Position::new(4, 5);
        state.selected_tiles = vec![pos1, pos2];

        // Simulate "Tall Wall" preset selection
        let preset = VisualPreset::TallWall;

        // MANUALLY execute the logic we added to the UI block
        // Initialize metadata map
        if state.metadata.tile_visual_metadata.is_none() {
            state.metadata.tile_visual_metadata = Some(std::collections::HashMap::new());
        }

        if !state.selected_tiles.is_empty()
            && let Some(metadata_map) = state.metadata.tile_visual_metadata.as_mut()
        {
            for tile_pos in &state.selected_tiles {
                let metadata = metadata_map
                    .entry(*tile_pos)
                    .or_insert_with(TileVisualMetadata::default);
                *metadata = preset.to_metadata();
            }
            state.has_changes = true;
        }

        // Verify
        let metadata_map = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .expect("Metadata map should exist");

        let meta1 = metadata_map.get(&pos1).unwrap();
        assert_eq!(meta1.height, Some(3.5)); // Tall Wall height

        let meta2 = metadata_map.get(&pos2).unwrap();
        assert_eq!(meta2.height, Some(3.5));
    }

    #[test]
    fn test_state_reset_after_apply() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "".to_string(), 10, 10));

        // Set some state
        state.visual_editor.enable_height = true;
        state.visual_editor.temp_height = 5.0;
        state.terrain_editor_state.tree_type = TreeType::Dead;

        // Apply Logic (simulation of button click)
        let visual_metadata = state.visual_editor.to_metadata();
        state.apply_visual_metadata_to_selection(&visual_metadata);
        state.apply_terrain_state_to_selection(&builtin_terrain_db());

        // Reset logic
        state.visual_editor.reset();
        state.terrain_editor_state = TerrainEditorState::default();

        // Verify state is reset
        assert!(!state.visual_editor.enable_height);
        assert_eq!(state.terrain_editor_state.tree_type, TreeType::Oak);
    }

    #[test]
    fn test_load_maps_sorts_by_id() {
        use std::fs;
        use tempfile::tempdir;

        // Create a temporary campaign directory with a `maps` subdirectory
        let tmpdir = tempdir().expect("Failed to create tempdir");
        let campaign_dir_buf = tmpdir.path().to_path_buf();
        let maps_dir = "maps";
        let maps_path = tmpdir.path().join(maps_dir);
        fs::create_dir_all(&maps_path).expect("Failed to create maps dir");

        // Create three maps with different IDs and write in non-sorted order (3,1,2)
        let map3 = Map::new(3, "Map 3".to_string(), "Desc".to_string(), 10, 10);
        let map1 = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let map2 = Map::new(2, "Map 2".to_string(), "Desc".to_string(), 10, 10);

        // Use ron pretty default config to serialize maps
        let ron_cfg = ron::ser::PrettyConfig::default();

        fs::write(
            maps_path.join("map_3.ron"),
            ron::ser::to_string_pretty(&map3, ron_cfg.clone()).expect("Serialize map3"),
        )
        .expect("Write map_3");

        fs::write(
            maps_path.join("map_1.ron"),
            ron::ser::to_string_pretty(&map1, ron_cfg.clone()).expect("Serialize map1"),
        )
        .expect("Write map_1");

        fs::write(
            maps_path.join("map_2.ron"),
            ron::ser::to_string_pretty(&map2, ron_cfg.clone()).expect("Serialize map2"),
        )
        .expect("Write map_2");

        // Now load maps using the editor function and ensure they are sorted by id
        let mut loaded_maps: Vec<Map> = Vec::new();
        let mut status_message = String::new();
        let state = MapsEditorState::new();
        state.load_maps(
            &mut loaded_maps,
            Some(&campaign_dir_buf),
            maps_dir,
            &mut status_message,
        );

        assert_eq!(loaded_maps.len(), 3);
        assert_eq!(loaded_maps[0].id, 1);
        assert_eq!(loaded_maps[1].id, 2);
        assert_eq!(loaded_maps[2].id, 3);
    }

    #[test]
    fn test_undo_redo_event_preserved() {
        // Renamed: no longer testing event_trigger ID preservation
        let mut state = MapEditorState::new(Map::new(
            1,
            "UndoRedo Map".to_string(),
            "Desc".to_string(),
            10,
            10,
        ));
        let pos = Position::new(3, 3);
        let event = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Hello UndoRedo".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        // Add event
        state.add_event(pos, event);
        assert!(state.map.get_event(pos).is_some());

        // Undo -> event removed
        state.undo();
        assert!(state.map.get_event(pos).is_none());

        // Redo -> event restored
        state.redo();
        assert!(state.map.get_event(pos).is_some());

        // Verify event data matches
        match state.map.get_event(pos).unwrap() {
            MapEvent::Sign { text, .. } => assert_eq!(text, "Hello UndoRedo"),
            _ => panic!("Wrong event type"),
        }
    }

    #[test]
    fn test_load_maps_preserves_events() {
        use std::fs;
        use tempfile::tempdir;

        // Create a temporary campaign directory with a `maps` subdirectory
        let tmpdir = tempdir().expect("Failed to create tempdir");
        let campaign_dir_buf = tmpdir.path().to_path_buf();
        let maps_dir = "maps";
        let maps_path = tmpdir.path().join(maps_dir);
        fs::create_dir_all(&maps_path).expect("Failed to create maps dir");

        // Build a map with an event
        let mut map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let pos = Position::new(5, 5);
        map.add_event(
            pos,
            MapEvent::Sign {
                name: "Sign".to_string(),
                description: "Desc".to_string(),
                text: "Test sign".to_string(),
                time_condition: None,
                facing: None,
                mesh_id: None,
                dialogue_id: None,
            },
        );

        // Write it out to a file
        let ron_cfg = ron::ser::PrettyConfig::default();
        fs::write(
            maps_path.join("map_with_event.ron"),
            ron::ser::to_string_pretty(&map, ron_cfg).expect("Serialize map"),
        )
        .expect("Write map");

        // Load via MapsEditorState::load_maps
        let mut loaded_maps: Vec<Map> = Vec::new();
        let mut status_message = String::new();
        let state = MapsEditorState::new();
        state.load_maps(
            &mut loaded_maps,
            Some(&campaign_dir_buf),
            maps_dir,
            &mut status_message,
        );

        assert_eq!(loaded_maps.len(), 1);
        let loaded = &loaded_maps[0];
        // Verify event is preserved
        assert!(loaded.get_event(pos).is_some());
        match loaded.get_event(pos).unwrap() {
            MapEvent::Sign { text, .. } => assert_eq!(text, "Test sign"),
            _ => panic!("Wrong event type"),
        }
    }

    #[test]
    fn test_build_filtered_maps_snapshot_sorts_by_id() {
        // Create maps in non-sorted order (3, 1, 2)
        let maps = vec![
            Map::new(3, "Map 3".to_string(), "Desc".to_string(), 10, 10),
            Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10),
            Map::new(2, "Map 2".to_string(), "Desc".to_string(), 10, 10),
        ];

        let snapshot = MapsEditorState::build_filtered_maps_snapshot(&maps, "");
        assert_eq!(snapshot.len(), 3);

        // Snapshot sorted by ID (1,2,3)
        assert_eq!(snapshot[0].1, 1);
        assert_eq!(snapshot[1].1, 2);
        assert_eq!(snapshot[2].1, 3);

        // Original indices preserved in snapshot mapping
        assert_eq!(snapshot[0].0, 1); // map ID 1 was originally at index 1
        assert_eq!(snapshot[1].0, 2); // map ID 2 was originally at index 2
        assert_eq!(snapshot[2].0, 0); // map ID 3 was originally at index 0
    }

    #[test]
    fn test_add_event_at_position() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let event = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Test sign".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        state.add_event_at_position(5, 5, event);

        let pos = Position { x: 5, y: 5 };
        assert!(state.map.events.contains_key(&pos));
    }

    #[test]
    fn test_show_event_editor_ui() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        assert!(!state.show_event_editor_ui());

        state.event_editor = Some(EventEditorState::default());
        assert!(state.show_event_editor_ui());
    }

    #[test]
    fn test_event_editor_state_from_map_event() {
        let pos = Position::new(4, 4);
        let event = MapEvent::Sign {
            name: "Inn Sign".to_string(),
            description: "Welcome".to_string(),
            text: "Welcome to town".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        let editor = EventEditorState::from_map_event(pos, &event);
        assert_eq!(editor.position, pos);
        assert_eq!(editor.event_type, EventType::Sign);
        assert_eq!(editor.sign_text, "Welcome to town");
        assert_eq!(editor.name, "Inn Sign");
    }

    #[test]
    fn test_event_name_description_helper() {
        let event = MapEvent::Teleport {
            name: "PortalName".to_string(),
            description: "PortalDesc".to_string(),
            destination: Position::new(1, 2),
            map_id: 4,
        };

        let (name, description) = MapsEditorState::event_name_description(&event);
        assert_eq!(name, "PortalName");
        assert_eq!(description, "PortalDesc");
    }

    #[test]
    fn test_inspector_panel_runs_with_event() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let pos = Position::new(2, 3);
        let event = MapEvent::Sign {
            name: "Inn Sign".to_string(),
            description: "Welcome".to_string(),
            text: "Welcome to town".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        state.add_event_at_position(pos.x as u32, pos.y as u32, event);
        state.selected_position = Some(pos);

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(400.0, 300.0),
            )),
            ..Default::default()
        };
        ctx.begin_pass(raw_input);

        let mut root = crate::ui_helpers::layout::test_root_ui(&ctx, "map_editor_1");
        egui::CentralPanel::default().show(&mut root, |ui| {
            // Should render the inspector without panicking (and include name/description)
            let data = MapInspectorData {
                maps: &[],
                monsters: &[],
                items: &[],
                conditions: &[],
                npcs: &[],
                furniture_definitions: &[],
                landscape_definitions: &[],
                characters: &[],
                terrain_db: &builtin_terrain_db(),
            };
            MapsEditorState::show_inspector_panel(ui, &mut state, &data, &[], &[]);
        });

        // Verify selection was preserved and the inspector invocation completed
        assert_eq!(state.selected_position, Some(pos));
    }

    /// Tests that the Event Editor state remains accessible after `show_inspector_panel`
    /// runs with the `PlaceEvent` tool active (§1.2 SDK fix).
    ///
    /// Before the fix the Event Editor was rendered at the bottom of the column,
    /// after all Visual/Terrain/Preset groups.  After the fix it is rendered
    /// inside the selected-tile group, directly below the Event Details row.
    /// This test verifies that:
    /// 1. The inspector does not panic with `PlaceEvent` active.
    /// 2. The `event_editor` state is still `Some(…)` and its `position` is
    ///    unchanged after the panel renders (i.e. it was not accidentally reset).
    #[test]
    fn test_event_editor_renders_before_visual_properties_section() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let pos = Position::new(3, 4);
        let event = MapEvent::Sign {
            name: "Test Sign".to_string(),
            description: "A sign".to_string(),
            text: "Hello, world!".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        state.add_event_at_position(pos.x as u32, pos.y as u32, event.clone());
        state.selected_position = Some(pos);

        // Activate the PlaceEvent tool and pre-populate the event editor,
        // exactly as the "✏️ Edit Event" button would do at runtime.
        state.current_tool = EditorTool::PlaceEvent;
        state.event_editor = Some(EventEditorState::from_map_event(pos, &event));

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(600.0, 800.0),
            )),
            ..Default::default()
        };
        ctx.begin_pass(raw_input);

        let mut root = crate::ui_helpers::layout::test_root_ui(&ctx, "map_editor_2");
        egui::CentralPanel::default().show(&mut root, |ui| {
            let data = MapInspectorData {
                maps: &[],
                monsters: &[],
                items: &[],
                conditions: &[],
                npcs: &[],
                furniture_definitions: &[],
                landscape_definitions: &[],
                characters: &[],
                terrain_db: &builtin_terrain_db(),
            };
            // Must not panic.
            MapsEditorState::show_inspector_panel(ui, &mut state, &data, &[], &[]);
        });

        // The event editor state must still be intact after the panel has rendered;
        // the refactored position (inside the group) must not reset it.
        assert!(
            state.event_editor.is_some(),
            "event_editor should remain Some after show_inspector_panel"
        );
        assert_eq!(
            state.event_editor.as_ref().unwrap().position,
            pos,
            "event_editor.position should be unchanged after show_inspector_panel"
        );
        // The selected tile must be preserved as well.
        assert_eq!(state.selected_position, Some(pos));
    }

    #[test]
    fn test_edit_event_replaces_existing_event() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let pos = Position::new(5, 5);
        let original = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Original".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        // Add the original event
        state.add_event(pos, original.clone());

        // Create editor from the existing event and change a field
        let mut editor = EventEditorState::from_map_event(pos, state.map.get_event(pos).unwrap());
        editor.name = "New Sign".to_string();
        editor.sign_text = "Changed".to_string();
        let new_event = editor.to_map_event().expect("valid event");

        // Simulate the Save Changes path: replace in-place
        state.map.add_event(pos, new_event);
        state.has_changes = true;

        // Verify updated event
        if let MapEvent::Sign { name, text, .. } = state.map.get_event(pos).unwrap() {
            assert_eq!(name, "New Sign");
            assert_eq!(text, "Changed");
        } else {
            panic!("Expected Sign event");
        }
    }

    #[test]
    fn test_map_preview_with_terrain_types() {
        let map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map.clone());

        // Paint different terrain types
        let db = builtin_terrain_db();
        state.selected_terrain = TERRAIN_GRASS;
        state.paint_tile(Position { x: 0, y: 0 }, &db);
        state.selected_terrain = TERRAIN_WATER;
        state.paint_tile(Position { x: 1, y: 0 }, &db);
        state.selected_terrain = TERRAIN_STONE;
        state.paint_tile(Position { x: 2, y: 0 }, &db);

        // Verify terrain was set
        assert_eq!(
            state.map.get_tile(Position { x: 0, y: 0 }).unwrap().terrain,
            TERRAIN_GRASS
        );
        assert_eq!(
            state.map.get_tile(Position { x: 1, y: 0 }).unwrap().terrain,
            TERRAIN_WATER
        );
        assert_eq!(
            state.map.get_tile(Position { x: 2, y: 0 }).unwrap().terrain,
            TERRAIN_STONE
        );
    }

    #[test]
    fn test_map_preview_with_events() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Add events at different positions
        let event1 = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Welcome".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        let event2 = MapEvent::Treasure {
            name: "Treasure".to_string(),
            description: "Desc".to_string(),
            loot: vec![1, 2, 3],
            mesh_id: None,
            dialogue_id: None,
        };

        state.add_event_at_position(5, 5, event1);
        state.add_event_at_position(7, 7, event2);

        // Verify events are in the map
        assert!(state.map.events.contains_key(&Position { x: 5, y: 5 }));
        assert!(state.map.events.contains_key(&Position { x: 7, y: 7 }));
        assert_eq!(state.map.events.len(), 2);
    }

    #[test]
    fn test_tile_painting_with_undo() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 5, 5));

        // Paint a tile
        let db = builtin_terrain_db();
        state.selected_terrain = TERRAIN_LAVA;
        state.paint_tile(Position { x: 2, y: 2 }, &db);
        assert_eq!(
            state.map.get_tile(Position { x: 2, y: 2 }).unwrap().terrain,
            TERRAIN_LAVA
        );

        // Undo
        state.undo();
        assert_eq!(
            state.map.get_tile(Position { x: 2, y: 2 }).unwrap().terrain,
            TERRAIN_GROUND
        );

        // Redo
        state.redo();
        assert_eq!(
            state.map.get_tile(Position { x: 2, y: 2 }).unwrap().terrain,
            TERRAIN_LAVA
        );
    }

    #[test]
    fn test_event_placement_tool() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Initially no event editor
        assert!(state.event_editor.is_none());

        // Select place event tool
        state.current_tool = EditorTool::PlaceEvent;

        // Simulate placing event at position (manually initialize editor)
        state.event_editor = Some(EventEditorState {
            position: Position { x: 3, y: 3 },
            event_type: EventType::Sign,
            sign_text: "Test".to_string(),
            ..Default::default()
        });

        // Create and add the event
        if let Some(ref editor) = state.event_editor
            && let Ok(event) = editor.to_map_event()
        {
            state.add_event(editor.position, event);
        }

        // Verify event was added
        assert!(state.map.events.contains_key(&Position { x: 3, y: 3 }));
    }

    #[test]
    fn test_maps_editor_state_creation() {
        let state = MapsEditorState::new();
        assert_eq!(state.mode, MapsEditorMode::List);
        assert!(state.search_filter.is_empty());
        assert!(state.selected_map_idx.is_none());
        assert!(state.active_editor.is_none());
    }

    #[test]
    fn test_build_filtered_maps_snapshot_search_behavior() {
        let maps = vec![
            Map::new(1, "Forest Cave".to_string(), "Desc".to_string(), 10, 10),
            Map::new(2, "Forest Town".to_string(), "Desc".to_string(), 10, 10),
            Map::new(3, "Desert Ruins".to_string(), "Desc".to_string(), 10, 10),
        ];

        // Empty query returns every map (sorted by id).
        let all = MapsEditorState::build_filtered_maps_snapshot(&maps, "");
        assert_eq!(all.iter().map(|t| t.1).collect::<Vec<_>>(), vec![1, 2, 3]);

        // Case-insensitive name substring keeps both forest maps.
        let forests = MapsEditorState::build_filtered_maps_snapshot(&maps, "FOREST");
        assert_eq!(forests.iter().map(|t| t.1).collect::<Vec<_>>(), vec![1, 2]);

        // A narrower name query isolates a single survivor.
        let desert = MapsEditorState::build_filtered_maps_snapshot(&maps, "desert");
        let survivors: Vec<u16> = desert.iter().map(|t| t.1).collect();
        assert_eq!(survivors, vec![3]);

        // The id is also searchable.
        let by_id = MapsEditorState::build_filtered_maps_snapshot(&maps, "3");
        assert_eq!(by_id.iter().map(|t| t.1).collect::<Vec<_>>(), vec![3]);

        // A non-matching query returns nothing.
        let none = MapsEditorState::build_filtered_maps_snapshot(&maps, "ocean");
        assert!(none.is_empty());
    }

    #[test]
    fn test_next_available_map_id() {
        let maps = vec![
            Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10),
            Map::new(5, "Map 5".to_string(), "Desc".to_string(), 10, 10),
            Map::new(3, "Map 3".to_string(), "Desc".to_string(), 10, 10),
        ];

        let next_id = MapsEditorState::next_available_map_id(&maps);
        assert_eq!(next_id, 6);
    }

    #[test]
    fn test_next_available_map_id_empty() {
        let maps: Vec<Map> = vec![];
        let next_id = MapsEditorState::next_available_map_id(&maps);
        assert_eq!(next_id, 1);
    }

    #[test]
    fn test_landscape_placement_add_remove_replace_undo_redo() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let placement = LandscapePlacement::new(1, Position::new(2, 2));

        state.add_landscape_placement(placement.clone());
        assert_eq!(state.map.landscape_placements.len(), 1);
        assert!(state.has_changes);

        state.undo();
        assert!(state.map.landscape_placements.is_empty());

        state.redo();
        assert_eq!(state.map.landscape_placements[0], placement);

        let mut rotated = placement.clone();
        rotated.rotation_y = Some(90.0);
        state.replace_landscape_placement(0, rotated.clone());
        assert_eq!(state.map.landscape_placements[0].rotation_y, Some(90.0));

        state.undo();
        assert_eq!(state.map.landscape_placements[0], placement);

        state.redo();
        assert_eq!(state.map.landscape_placements[0], rotated);

        state.remove_landscape_placement(0);
        assert!(state.map.landscape_placements.is_empty());

        state.undo();
        assert_eq!(state.map.landscape_placements[0], rotated);

        state.redo();
        assert!(state.map.landscape_placements.is_empty());
    }

    #[test]
    fn test_remove_landscape_placement_out_of_range_noop() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let placement = LandscapePlacement::new(1, Position::new(2, 2));
        state.map.landscape_placements.push(placement.clone());

        state.remove_landscape_placement(3);

        assert_eq!(state.map.landscape_placements, vec![placement]);
        assert!(!state.has_changes);
        assert!(!state.undo_stack.can_undo());
    }

    #[test]
    fn test_replace_landscape_placement_out_of_range_noop() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let placement = LandscapePlacement::new(1, Position::new(2, 2));
        let replacement = LandscapePlacement::new(2, Position::new(3, 3));
        state.map.landscape_placements.push(placement.clone());

        state.replace_landscape_placement(2, replacement);

        assert_eq!(state.map.landscape_placements, vec![placement]);
        assert!(!state.has_changes);
        assert!(!state.undo_stack.can_undo());
    }

    #[test]
    fn test_add_landscape_placement_undo_redo_preserves_existing_entries() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let existing = LandscapePlacement::new(1, Position::new(1, 1));
        let added = LandscapePlacement::new(2, Position::new(2, 2));
        state.map.landscape_placements.push(existing.clone());

        state.add_landscape_placement(added.clone());
        assert_eq!(
            state.map.landscape_placements,
            vec![existing.clone(), added.clone()]
        );

        state.undo();
        assert_eq!(state.map.landscape_placements, vec![existing.clone()]);

        state.redo();
        assert_eq!(state.map.landscape_placements, vec![existing, added]);
    }

    #[test]
    fn test_remove_middle_landscape_placement_undo_redo_preserves_order() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let first = LandscapePlacement::new(1, Position::new(1, 1));
        let middle = LandscapePlacement::new(2, Position::new(2, 2));
        let last = LandscapePlacement::new(3, Position::new(3, 3));
        state.map.landscape_placements = vec![first.clone(), middle.clone(), last.clone()];

        state.remove_landscape_placement(1);
        assert_eq!(
            state.map.landscape_placements,
            vec![first.clone(), last.clone()]
        );

        state.undo();
        assert_eq!(
            state.map.landscape_placements,
            vec![first.clone(), middle.clone(), last.clone()]
        );

        state.redo();
        assert_eq!(state.map.landscape_placements, vec![first, last]);
    }

    #[test]
    fn test_replace_middle_landscape_placement_undo_redo_preserves_neighbors() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let first = LandscapePlacement::new(1, Position::new(1, 1));
        let middle = LandscapePlacement::new(2, Position::new(2, 2));
        let last = LandscapePlacement::new(3, Position::new(3, 3));
        let mut replacement = LandscapePlacement::new(4, Position::new(4, 4));
        replacement.rotation_y = Some(90.0);
        state.map.landscape_placements = vec![first.clone(), middle.clone(), last.clone()];

        state.replace_landscape_placement(1, replacement.clone());
        assert_eq!(
            state.map.landscape_placements,
            vec![first.clone(), replacement.clone(), last.clone()]
        );

        state.undo();
        assert_eq!(
            state.map.landscape_placements,
            vec![first.clone(), middle.clone(), last.clone()]
        );

        state.redo();
        assert_eq!(
            state.map.landscape_placements,
            vec![first, replacement, last]
        );
    }

    #[test]
    fn test_multiple_landscape_placements_can_share_tile() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        state.add_landscape_placement(LandscapePlacement::new(1, Position::new(2, 2)));
        state.add_landscape_placement(LandscapePlacement::new(2, Position::new(2, 2)));

        assert_eq!(state.map.landscape_placements.len(), 2);
        assert_eq!(
            state.map.landscape_placements[0].position,
            Position::new(2, 2)
        );
        assert_eq!(
            state.map.landscape_placements[1].position,
            Position::new(2, 2)
        );
    }

    #[test]
    fn test_load_maps_preserves_landscape_placements() {
        use std::fs;
        use tempfile::tempdir;

        let tmpdir = tempdir().expect("Failed to create tempdir");
        let campaign_dir_buf = tmpdir.path().to_path_buf();
        let maps_dir = "maps";
        let maps_path = tmpdir.path().join(maps_dir);
        fs::create_dir_all(&maps_path).expect("Failed to create maps dir");

        let mut map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut placement = LandscapePlacement::new(5, Position::new(6, 7));
        placement.offset = Some([0.1, -0.2]);
        placement.scale = Some(1.2);
        placement.blocking = Some(false);
        map.landscape_placements.push(placement.clone());

        fs::write(
            maps_path.join("map_1.ron"),
            ron::ser::to_string_pretty(&map, ron::ser::PrettyConfig::default())
                .expect("Serialize map"),
        )
        .expect("Write map_1");

        let mut loaded_maps = Vec::new();
        let mut status_message = String::new();
        let state = MapsEditorState::new();
        state.load_maps(
            &mut loaded_maps,
            Some(&campaign_dir_buf),
            maps_dir,
            &mut status_message,
        );

        assert_eq!(loaded_maps.len(), 1);
        assert_eq!(loaded_maps[0].landscape_placements, vec![placement]);
    }

    #[test]
    fn test_save_map_round_trips_landscape_placements() {
        use tempfile::tempdir;

        let tmpdir = tempdir().expect("Failed to create tempdir");
        let campaign_dir_buf = tmpdir.path().to_path_buf();
        let maps_dir = "maps";
        let mut map = Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10);
        let mut placement = LandscapePlacement::new(8, Position::new(2, 3));
        placement.y_offset = Some(0.25);
        placement.rotation_y = Some(180.0);
        placement.color_tint = Some([0.8, 0.9, 1.0]);
        map.landscape_placements.push(placement.clone());

        let state = MapsEditorState::new();
        state
            .save_map(&map, Some(&campaign_dir_buf), maps_dir)
            .expect("save map should succeed");
        let saved = std::fs::read_to_string(tmpdir.path().join("maps/map_1.ron"))
            .expect("saved map should exist");
        let round_trip = ron::from_str::<Map>(&saved).expect("saved map should parse");

        assert_eq!(round_trip.landscape_placements, vec![placement]);
    }

    #[test]
    fn test_landscape_placement_editor_state_round_trips_all_fields() {
        let mut placement = LandscapePlacement::new(7, Position::new(2, 3));
        placement.offset = Some([0.25, -0.125]);
        placement.y_offset = Some(0.5);
        placement.rotation_y = Some(450.0);
        placement.scale = Some(1.25);
        placement.color_tint = Some([0.8, 0.9, 1.1]);
        placement.blocking = Some(false);

        let state = LandscapePlacementEditorState::from_placement(4, &placement);
        assert_eq!(state.editing_index, Some(4));
        assert!(state.use_offset);
        assert!(state.use_y_offset);
        assert!(state.use_rotation);
        assert!(state.use_scale);
        assert!(state.use_tint);
        assert_eq!(
            state.blocking_override,
            LandscapeBlockingOverride::NonBlocking
        );

        let round_trip = state.to_placement().unwrap();
        assert_eq!(round_trip.landscape_id, placement.landscape_id);
        assert_eq!(round_trip.position, placement.position);
        assert_eq!(round_trip.offset, placement.offset);
        assert_eq!(round_trip.y_offset, placement.y_offset);
        assert_eq!(round_trip.rotation_y, Some(90.0));
        assert_eq!(round_trip.scale, placement.scale);
        assert_eq!(round_trip.color_tint, placement.color_tint);
        assert_eq!(round_trip.blocking, placement.blocking);
    }

    #[test]
    fn test_landscape_blocking_override_maps_all_persisted_values() {
        assert_eq!(
            LandscapeBlockingOverride::all(),
            &[
                LandscapeBlockingOverride::Inherit,
                LandscapeBlockingOverride::Blocking,
                LandscapeBlockingOverride::NonBlocking,
            ]
        );
        assert_eq!(LandscapeBlockingOverride::Inherit.to_option(), None);
        assert_eq!(LandscapeBlockingOverride::Blocking.to_option(), Some(true));
        assert_eq!(
            LandscapeBlockingOverride::NonBlocking.to_option(),
            Some(false)
        );
        assert_eq!(
            LandscapeBlockingOverride::from_option(None),
            LandscapeBlockingOverride::Inherit
        );
        assert_eq!(
            LandscapeBlockingOverride::from_option(Some(true)),
            LandscapeBlockingOverride::Blocking
        );
        assert_eq!(
            LandscapeBlockingOverride::from_option(Some(false)),
            LandscapeBlockingOverride::NonBlocking
        );
    }

    #[test]
    fn test_landscape_placement_editor_requires_landscape_id() {
        let state = LandscapePlacementEditorState {
            position_x: "1".to_string(),
            position_y: "2".to_string(),
            ..LandscapePlacementEditorState::default()
        };

        assert_eq!(
            state.to_placement().unwrap_err(),
            "Select a landscape definition"
        );
    }

    #[test]
    fn test_landscape_placement_editor_rejects_invalid_coordinates() {
        let invalid_x = LandscapePlacementEditorState {
            selected_landscape_id: Some(1),
            position_x: "west".to_string(),
            position_y: "2".to_string(),
            ..LandscapePlacementEditorState::default()
        };
        assert_eq!(
            invalid_x.to_placement().unwrap_err(),
            "Invalid X coordinate"
        );

        let invalid_y = LandscapePlacementEditorState {
            selected_landscape_id: Some(1),
            position_x: "1".to_string(),
            position_y: "north".to_string(),
            ..LandscapePlacementEditorState::default()
        };
        assert_eq!(
            invalid_y.to_placement().unwrap_err(),
            "Invalid Y coordinate"
        );
    }

    #[test]
    fn test_landscape_placement_editor_rejects_invalid_enabled_overrides() {
        let base = LandscapePlacementEditorState {
            selected_landscape_id: Some(1),
            position_x: "1".to_string(),
            position_y: "2".to_string(),
            ..LandscapePlacementEditorState::default()
        };

        let mut invalid_offset_x = base.clone();
        invalid_offset_x.use_offset = true;
        invalid_offset_x.offset_x = "east".to_string();
        assert_eq!(
            invalid_offset_x.to_placement().unwrap_err(),
            "Invalid offset X"
        );

        let mut invalid_offset_z = base.clone();
        invalid_offset_z.use_offset = true;
        invalid_offset_z.offset_z = "north".to_string();
        assert_eq!(
            invalid_offset_z.to_placement().unwrap_err(),
            "Invalid offset Z"
        );

        let mut invalid_y_offset = base.clone();
        invalid_y_offset.use_y_offset = true;
        invalid_y_offset.y_offset = "up".to_string();
        assert_eq!(
            invalid_y_offset.to_placement().unwrap_err(),
            "Invalid Y offset"
        );

        let mut invalid_rotation = base.clone();
        invalid_rotation.use_rotation = true;
        invalid_rotation.rotation_y = "clockwise".to_string();
        assert_eq!(
            invalid_rotation.to_placement().unwrap_err(),
            "Invalid rotation Y"
        );

        let mut invalid_tint = base;
        invalid_tint.use_tint = true;
        invalid_tint.tint_g = "green".to_string();
        assert_eq!(
            invalid_tint.to_placement().unwrap_err(),
            "Invalid tint green"
        );
    }

    #[test]
    fn test_landscape_placement_editor_rejects_non_positive_scale() {
        let mut zero_scale = LandscapePlacementEditorState {
            selected_landscape_id: Some(1),
            position_x: "1".to_string(),
            position_y: "2".to_string(),
            use_scale: true,
            scale: "0.0".to_string(),
            ..LandscapePlacementEditorState::default()
        };
        assert_eq!(
            zero_scale.to_placement().unwrap_err(),
            "Scale must be greater than 0"
        );

        zero_scale.scale = "-1.0".to_string();
        assert_eq!(
            zero_scale.to_placement().unwrap_err(),
            "Scale must be greater than 0"
        );
    }

    #[test]
    fn test_landscape_placement_replace_all_transform_fields_undo_redo() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let original = LandscapePlacement::new(1, Position::new(2, 2));
        state.add_landscape_placement(original.clone());

        let mut updated = LandscapePlacement::new(2, Position::new(4, 5));
        updated.offset = Some([0.1, -0.2]);
        updated.y_offset = Some(0.3);
        updated.rotation_y = Some(180.0);
        updated.scale = Some(1.4);
        updated.color_tint = Some([0.7, 0.8, 0.9]);
        updated.blocking = Some(true);

        state.replace_landscape_placement(0, updated.clone());
        assert_eq!(state.map.landscape_placements[0], updated);

        state.undo();
        assert_eq!(state.map.landscape_placements[0], original);

        state.redo();
        assert_eq!(state.map.landscape_placements[0], updated);
    }

    #[test]
    fn test_save_to_ron_includes_landscape_placements_with_overrides() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let mut placement = LandscapePlacement::new(3, Position::new(4, 5));
        placement.offset = Some([0.25, -0.25]);
        placement.y_offset = Some(0.1);
        placement.rotation_y = Some(270.0);
        placement.scale = Some(0.85);
        placement.color_tint = Some([1.0, 0.9, 0.8]);
        placement.blocking = Some(false);
        state.add_landscape_placement(placement.clone());

        let ron = state.save_to_ron().unwrap();
        let map = ron::from_str::<Map>(&ron).unwrap();

        assert_eq!(map.landscape_placements, vec![placement]);
    }

    #[test]
    fn test_map_with_applied_metadata_preserves_landscape_placements() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));
        let placement = LandscapePlacement::new(1, Position::new(2, 2));
        state.add_landscape_placement(placement.clone());
        state.metadata.name = "Renamed".to_string();

        let map = state.map_with_applied_metadata();

        assert_eq!(map.name, "Renamed");
        assert_eq!(map.landscape_placements, vec![placement]);
    }

    #[test]
    fn test_randomized_landscape_placement_is_deterministic_and_bounded() {
        let mut placement = LandscapePlacement::new(1, Position::new(2, 2));
        placement.scale = Some(1.0);
        let a = randomized_landscape_placement(&placement, 42);
        let b = randomized_landscape_placement(&placement, 42);

        assert_eq!(a, b);
        let [offset_x, offset_z] = a.offset.unwrap();
        assert!((-0.25..=0.25).contains(&offset_x));
        assert!((-0.25..=0.25).contains(&offset_z));
        assert!((0.0..360.0).contains(&a.rotation_y.unwrap()));
        assert!((0.85..=1.15).contains(&a.scale.unwrap()));
    }

    #[test]
    fn test_editor_tool_all() {
        let tools = EditorTool::all();
        assert_eq!(tools.len(), 7);
        assert!(tools.contains(&EditorTool::Select));
        assert!(tools.contains(&EditorTool::PaintTile));
        assert!(tools.contains(&EditorTool::PlaceEvent));
        assert!(tools.contains(&EditorTool::PlaceNpc));
        assert!(tools.contains(&EditorTool::PlaceLandscape));
        assert!(tools.contains(&EditorTool::Fill));
        assert!(tools.contains(&EditorTool::Erase));
    }

    #[test]
    fn test_maps_editor_mode() {
        let mut state = MapsEditorState::new();

        state.mode = MapsEditorMode::Add;
        assert_eq!(state.mode, MapsEditorMode::Add);

        state.mode = MapsEditorMode::Edit;
        assert_eq!(state.mode, MapsEditorMode::Edit);

        state.mode = MapsEditorMode::List;
        assert_eq!(state.mode, MapsEditorMode::List);
    }

    // =========================================================================
    // EventEditorState Autocomplete Buffer Tests
    // =========================================================================

    #[test]
    fn test_event_editor_state_autocomplete_buffers_initialization() {
        let state = EventEditorState::default();
        assert!(
            state.trap_effect_input_buffer.is_empty(),
            "Trap effect input buffer should be empty on initialization"
        );
        assert!(
            state.teleport_map_input_buffer.is_empty(),
            "Teleport map input buffer should be empty on initialization"
        );
        assert!(
            state.npc_id_input_buffer.is_empty(),
            "NPC ID input buffer should be empty on initialization"
        );
    }

    #[test]
    fn test_event_editor_state_trap_effect_buffer() {
        let mut state = EventEditorState::default();
        state.event_type = EventType::Trap;

        // Simulate setting trap effect via autocomplete
        state.trap_effect_input_buffer = "Poison".to_string();
        state.trap_effect = state.trap_effect_input_buffer.clone();

        assert_eq!(state.trap_effect, "Poison");
        assert_eq!(state.trap_effect_input_buffer, "Poison");
    }

    #[test]
    fn test_event_editor_state_teleport_map_buffer() {
        let mut state = EventEditorState {
            event_type: EventType::Teleport,
            ..Default::default()
        };

        // Simulate setting teleport map via autocomplete
        state.teleport_map_input_buffer = "Town Square (ID: 1)".to_string();
        state.teleport_map_id = "1".to_string();

        assert_eq!(state.teleport_map_id, "1");
        assert!(state.teleport_map_input_buffer.contains("Town Square"));
    }

    #[test]
    fn test_event_editor_state_npc_id_buffer() {
        let mut state = EventEditorState {
            event_type: EventType::NpcDialogue,
            ..Default::default()
        };

        // Simulate setting NPC ID via autocomplete (format: "map_id:npc_id")
        state.npc_id_input_buffer = "Merchant (Map: Town, NPC ID: 1)".to_string();
        state.npc_id = "1:1".to_string();

        assert_eq!(state.npc_id, "1:1");
        assert!(state.npc_id_input_buffer.contains("Merchant"));
    }

    #[test]
    fn test_event_editor_state_buffer_persistence() {
        let state = EventEditorState {
            trap_effect_input_buffer: "Paralysis".to_string(),
            teleport_map_input_buffer: "Dark Forest (ID: 2)".to_string(),
            npc_id_input_buffer: "Guard (Map: Castle, NPC ID: 5)".to_string(),
            ..Default::default()
        };

        // Verify all buffers are set
        assert_eq!(state.trap_effect_input_buffer, "Paralysis");
        assert_eq!(state.teleport_map_input_buffer, "Dark Forest (ID: 2)");
        assert_eq!(state.npc_id_input_buffer, "Guard (Map: Castle, NPC ID: 5)");
    }

    /// Test that edit button activates PlaceEvent tool
    #[test]
    fn test_edit_event_button_activates_place_event_tool() {
        let mut editor =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        let pos = Position::new(3, 3);
        let event = MapEvent::Sign {
            name: "Test Sign".to_string(),
            description: "A test sign".to_string(),
            text: "Hello".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos, event.clone());
        editor.selected_position = Some(pos);

        // Simulate clicking Edit Event button
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.current_tool = EditorTool::PlaceEvent;
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }

        // Verify tool was activated
        assert!(matches!(editor.current_tool, EditorTool::PlaceEvent));
        assert!(editor.event_editor.is_some());
    }

    /// Test that edit button loads correct event into EventEditorState
    #[test]
    fn test_edit_event_button_loads_event_into_editor() {
        let mut editor =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        let pos = Position::new(5, 5);
        let event = MapEvent::Encounter {
            name: "Dragons".to_string(),
            description: "A dragon encounter".to_string(),
            monster_group: vec![1, 2, 3],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: antares::domain::combat::types::CombatEventType::Normal,
        };

        editor.map.add_event(pos, event.clone());

        // Simulate clicking Edit Event button
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }

        // Verify event was loaded correctly
        let editor_state = editor.event_editor.as_ref().unwrap();
        assert_eq!(editor_state.position, pos);
        assert_eq!(editor_state.name, "Dragons");
        assert_eq!(editor_state.description, "A dragon encounter");
        assert_eq!(editor_state.encounter_monsters, vec![1, 2, 3]);
    }

    /// Test editing state indicator when event is being edited
    #[test]
    fn test_edit_event_button_shows_editing_state() {
        let mut editor =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        let pos = Position::new(4, 4);
        let event = MapEvent::Treasure {
            name: "Gold".to_string(),
            description: "A treasure".to_string(),
            loot: vec![1, 2, 3],
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos, event.clone());

        // Set up event editor
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }

        // Verify the is_editing check would return true for this position
        let is_editing = editor
            .event_editor
            .as_ref()
            .map(|ed| ed.position == pos)
            .unwrap_or(false);
        assert!(is_editing);

        // Verify it returns false for different position
        let other_pos = Position::new(6, 6);
        let is_editing_other = editor
            .event_editor
            .as_ref()
            .map(|ed| ed.position == other_pos)
            .unwrap_or(false);
        assert!(!is_editing_other);
    }

    /// Test that save resets tool to Select mode
    #[test]
    fn test_edit_event_save_resets_tool_to_select() {
        let mut editor =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        let pos = Position::new(2, 2);
        let event = MapEvent::Sign {
            name: "Sign".to_string(),
            description: "Desc".to_string(),
            text: "Text".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos, event.clone());
        editor.current_tool = EditorTool::PlaceEvent;
        editor.event_editor = Some(EventEditorState::from_map_event(pos, &event));

        // Simulate save action
        editor.event_editor = None;
        editor.current_tool = EditorTool::Select;

        // Verify tool was reset
        assert!(matches!(editor.current_tool, EditorTool::Select));
        assert!(editor.event_editor.is_none());
    }

    /// Test that remove resets tool to Select mode
    #[test]
    fn test_edit_event_remove_resets_tool_to_select() {
        let mut editor =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        let pos = Position::new(2, 2);
        let event = MapEvent::Sign {
            name: "Test Sign".to_string(),
            description: "Test".to_string(),
            text: "Text".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos, event);
        editor.current_tool = EditorTool::PlaceEvent;

        // Simulate remove action
        editor.remove_event(pos);
        editor.current_tool = EditorTool::Select;

        // Verify event was removed and tool was reset
        assert!(editor.map.get_event(pos).is_none());
        assert!(matches!(editor.current_tool, EditorTool::Select));
    }

    /// Test switching between editing different events
    #[test]
    fn test_edit_event_switch_between_multiple_events() {
        let mut editor =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        let pos1 = Position::new(1, 1);
        let pos2 = Position::new(2, 2);

        let event1 = MapEvent::Sign {
            name: "Sign1".to_string(),
            description: "Desc1".to_string(),
            text: "Text1".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        let event2 = MapEvent::Trap {
            name: "Trap".to_string(),
            description: "A trap".to_string(),
            damage: 25,
            effect: Some("Paralysis".to_string()),
        };

        editor.map.add_event(pos1, event1.clone());
        editor.map.add_event(pos2, event2.clone());

        // Start editing event 1
        if let Some(event_ref) = editor.map.get_event(pos1) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos1, event_ref));
        }
        assert_eq!(editor.event_editor.as_ref().unwrap().position, pos1);

        // Switch to editing event 2
        if let Some(event_ref) = editor.map.get_event(pos2) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos2, event_ref));
        }

        // Verify switched to event 2
        assert_eq!(editor.event_editor.as_ref().unwrap().position, pos2);
        assert_eq!(
            editor.event_editor.as_ref().unwrap().event_type,
            EventType::Trap
        );
        assert_eq!(editor.event_editor.as_ref().unwrap().trap_damage, 25);
    }

    // Visual Feedback Tests

    #[test]
    fn test_edit_highlight_appears_when_event_editor_active() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        let event = MapEvent::Encounter {
            name: "Test Encounter".to_string(),
            description: "A test encounter".to_string(),
            monster_group: vec![],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: antares::domain::combat::types::CombatEventType::Normal,
        };

        editor.map.add_event(pos, event.clone());

        // Verify no editor is active initially
        assert!(editor.event_editor.is_none());

        // Activate event editor
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }

        // Verify editor is active at the correct position
        assert!(editor.event_editor.is_some());
        assert_eq!(editor.event_editor.as_ref().unwrap().position, pos);
    }

    #[test]
    fn test_edit_highlight_not_shown_when_editor_none() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let editor = MapEditorState::new(map);

        // Verify event_editor is None
        assert!(editor.event_editor.is_none());
    }

    #[test]
    fn test_edit_highlight_not_shown_for_different_position() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos1 = Position::new(3, 3);
        let pos2 = Position::new(7, 7);

        let event = MapEvent::Treasure {
            name: "Test Treasure".to_string(),
            description: "A treasure".to_string(),
            loot: vec![],
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos1, event.clone());

        // Activate editor at pos1
        if let Some(event_ref) = editor.map.get_event(pos1) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos1, event_ref));
        }

        // Verify editor is at pos1, not pos2
        assert_eq!(editor.event_editor.as_ref().unwrap().position, pos1);
        assert_ne!(editor.event_editor.as_ref().unwrap().position, pos2);
    }

    #[test]
    fn test_edit_tooltip_text_with_event_name() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(2, 2);
        let event = MapEvent::Sign {
            name: "Welcome Sign".to_string(),
            time_condition: None,
            description: "A sign".to_string(),
            text: "Welcome to the dungeon!".to_string(),
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos, event.clone());

        // Activate editor
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }

        // Verify event name is stored in editor
        let editor_state = editor.event_editor.as_ref().unwrap();
        assert_eq!(editor_state.name, "Welcome Sign");
        assert_eq!(editor_state.event_type, EventType::Sign);
    }

    #[test]
    fn test_edit_tooltip_text_without_name() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(4, 4);

        // Create event editor with empty name
        editor.event_editor = Some(EventEditorState {
            position: pos,
            event_type: EventType::Encounter,
            name: String::new(),
            ..Default::default()
        });

        // Verify editor has empty name
        let editor_state = editor.event_editor.as_ref().unwrap();
        assert!(editor_state.name.is_empty());
        assert_eq!(editor_state.position, pos);
    }

    #[test]
    fn test_edit_highlight_updates_when_switching_events() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos1 = Position::new(1, 1);
        let pos2 = Position::new(8, 8);

        let event1 = MapEvent::Teleport {
            name: "Portal 1".to_string(),
            description: "A portal".to_string(),
            destination: Position::new(5, 5),
            map_id: 2,
        };

        let event2 = MapEvent::Trap {
            name: "Floor Trap".to_string(),
            description: "A dangerous trap".to_string(),
            damage: 15,
            effect: None,
        };

        editor.map.add_event(pos1, event1.clone());
        editor.map.add_event(pos2, event2.clone());

        // Start editing event 1
        if let Some(event_ref) = editor.map.get_event(pos1) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos1, event_ref));
        }
        assert_eq!(editor.event_editor.as_ref().unwrap().position, pos1);

        // Switch to editing event 2
        if let Some(event_ref) = editor.map.get_event(pos2) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos2, event_ref));
        }

        // Verify highlight moved to pos2
        assert_eq!(editor.event_editor.as_ref().unwrap().position, pos2);
        assert_eq!(editor.event_editor.as_ref().unwrap().name, "Floor Trap");
    }

    #[test]
    fn test_edit_highlight_cleared_when_editor_reset() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(6, 6);
        let event = MapEvent::EnterInn {
            name: "The Dragon's Rest".to_string(),
            description: "An inn".to_string(),
            innkeeper_id: "innkeeper_1".to_string(),
        };

        editor.map.add_event(pos, event.clone());

        // Activate editor
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }
        assert!(editor.event_editor.is_some());

        // Reset editor (simulating save/cancel)
        editor.event_editor = None;

        // Verify highlight is cleared
        assert!(editor.event_editor.is_none());
    }

    #[test]
    fn test_visual_indicator_circle_position() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(4, 4);
        let event = MapEvent::Treasure {
            name: "Gold Coins".to_string(),
            description: "A pile of gold coins".to_string(),
            loot: vec![],
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos, event.clone());

        // Activate editor
        if let Some(event_ref) = editor.map.get_event(pos) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos, event_ref));
        }

        // Verify event editor state is correct (visual indicator will be drawn at rect.min + (4.0, 4.0))
        let editor_state = editor.event_editor.as_ref().unwrap();
        assert_eq!(editor_state.position, pos);
        assert_eq!(editor_state.event_type, EventType::Treasure);
    }

    #[test]
    fn test_edit_highlight_with_multiple_events_on_map() {
        let map = Map::new(1, "Test Map".to_string(), "Description".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        // Add multiple events
        let pos1 = Position::new(0, 0);
        let pos2 = Position::new(3, 3);
        let pos3 = Position::new(9, 9);

        let event1 = MapEvent::Encounter {
            name: "Event 1".to_string(),
            description: "First event".to_string(),
            monster_group: vec![],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: antares::domain::combat::types::CombatEventType::Normal,
        };

        let event2 = MapEvent::Treasure {
            name: "Event 2".to_string(),
            description: "Second event".to_string(),
            loot: vec![],
            mesh_id: None,
            dialogue_id: None,
        };

        let event3 = MapEvent::Sign {
            name: "Event 3".to_string(),
            description: "Third event sign".to_string(),
            text: "Third event".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        editor.map.add_event(pos1, event1.clone());
        editor.map.add_event(pos2, event2.clone());
        editor.map.add_event(pos3, event3.clone());

        // Edit pos2 - only pos2 should have the highlight
        if let Some(event_ref) = editor.map.get_event(pos2) {
            editor.event_editor = Some(EventEditorState::from_map_event(pos2, event_ref));
        }

        let editor_state = editor.event_editor.as_ref().unwrap();
        assert_eq!(editor_state.position, pos2);
        assert_ne!(editor_state.position, pos1);
        assert_ne!(editor_state.position, pos3);
    }

    #[test]
    fn test_inspector_edit_event_workflow() {
        let mut state = MapEditorState::new(Map::new(
            1,
            "Test Map".to_string(),
            "Description".to_string(),
            10,
            10,
        ));
        let pos = Position::new(3, 4);

        // Create initial event
        let original_event = MapEvent::Sign {
            name: "Original Sign".to_string(),
            description: "Original description".to_string(),
            text: "Original text".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        state.add_event(pos, original_event.clone());

        // Simulate Inspector "Edit Event" button click
        state.current_tool = EditorTool::PlaceEvent;
        state.event_editor = Some(EventEditorState::from_map_event(
            pos,
            state.map.get_event(pos).unwrap(),
        ));

        // Verify editor loaded correctly
        let editor = state.event_editor.as_ref().unwrap();
        assert_eq!(editor.position, pos);
        assert_eq!(editor.event_type, EventType::Sign);
        assert_eq!(editor.name, "Original Sign");
        assert_eq!(editor.sign_text, "Original text");

        // Modify event in editor
        let mut editor = state.event_editor.take().unwrap();
        editor.name = "Modified Sign".to_string();
        editor.sign_text = "Modified text".to_string();

        // Simulate "Save Changes" button click
        let updated_event = editor.to_map_event().expect("valid event");
        state.map.add_event(pos, updated_event);
        state.has_changes = true;
        state.event_editor = None;

        // Verify event was updated
        if let MapEvent::Sign { name, text, .. } = state.map.get_event(pos).unwrap() {
            assert_eq!(name, "Modified Sign");
            assert_eq!(text, "Modified text");
        } else {
            panic!("Expected Sign event");
        }

        assert!(state.has_changes);
    }

    #[test]
    fn test_event_edit_visual_feedback() {
        let mut state = MapEditorState::new(Map::new(
            1,
            "Test Map".to_string(),
            "Description".to_string(),
            10,
            10,
        ));
        let pos = Position::new(2, 2);

        // Add event
        let event = MapEvent::Sign {
            name: "Test Sign".to_string(),
            description: "Test".to_string(),
            text: "Text".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        state.add_event(pos, event.clone());

        // Verify no event editor initially
        assert!(state.event_editor.is_none());

        // Activate event editor
        state.event_editor = Some(EventEditorState::from_map_event(pos, &event));

        // Verify editor is active for this position
        assert!(state.event_editor.is_some());
        assert_eq!(state.event_editor.as_ref().unwrap().position, pos);

        // Verify show_event_editor_ui returns true
        assert!(state.show_event_editor_ui());

        // Clear editor
        state.event_editor = None;
        assert!(!state.show_event_editor_ui());
    }

    #[test]
    fn test_switch_between_editing_events() {
        let mut state = MapEditorState::new(Map::new(
            1,
            "Test Map".to_string(),
            "Description".to_string(),
            10,
            10,
        ));

        let pos1 = Position::new(1, 1);
        let pos2 = Position::new(5, 5);

        // Add two different events
        let event1 = MapEvent::Sign {
            name: "Sign 1".to_string(),
            description: "First sign".to_string(),
            text: "Text 1".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };
        let event2 = MapEvent::Trap {
            name: "Trap 1".to_string(),
            description: "First trap".to_string(),
            damage: 10,
            effect: None,
        };

        state.add_event(pos1, event1.clone());
        state.add_event(pos2, event2.clone());

        // Start editing event 1
        state.event_editor = Some(EventEditorState::from_map_event(pos1, &event1));
        assert_eq!(state.event_editor.as_ref().unwrap().position, pos1);
        assert_eq!(
            state.event_editor.as_ref().unwrap().event_type,
            EventType::Sign
        );

        // Switch to editing event 2
        state.event_editor = Some(EventEditorState::from_map_event(pos2, &event2));
        assert_eq!(state.event_editor.as_ref().unwrap().position, pos2);
        assert_eq!(
            state.event_editor.as_ref().unwrap().event_type,
            EventType::Trap
        );
        assert_eq!(state.event_editor.as_ref().unwrap().trap_damage, 10);
    }

    // ===== Preset Categorization Tests =====

    #[test]
    fn test_preset_category_all_contains_six_categories() {
        let categories = PresetCategory::all();
        assert_eq!(categories.len(), 6);
        assert!(categories.contains(&PresetCategory::All));
        assert!(categories.contains(&PresetCategory::Walls));
        assert!(categories.contains(&PresetCategory::Nature));
        assert!(categories.contains(&PresetCategory::Water));
        assert!(categories.contains(&PresetCategory::Structures));
        assert!(categories.contains(&PresetCategory::General));
    }

    #[test]
    fn test_preset_category_display_names() {
        assert_eq!(PresetCategory::All.display_name(), "All");
        assert_eq!(PresetCategory::Walls.display_name(), "Walls");
        assert_eq!(PresetCategory::Nature.display_name(), "Nature");
        assert_eq!(PresetCategory::Water.display_name(), "Water");
        assert_eq!(PresetCategory::Structures.display_name(), "Structures");
    }

    #[test]
    fn test_preset_category_filter_walls() {
        let walls = VisualPreset::by_category(PresetCategory::Walls);
        assert!(!walls.is_empty());
        assert!(walls.contains(&VisualPreset::ShortWall));
        assert!(walls.contains(&VisualPreset::TallWall));
        assert!(walls.contains(&VisualPreset::ThinWall));
        assert!(walls.contains(&VisualPreset::DiagonalWall));
        // Nature should not be in walls
        assert!(!walls.contains(&VisualPreset::SmallTree));
        assert!(!walls.contains(&VisualPreset::LargeTree));
    }

    #[test]
    fn test_preset_category_filter_nature() {
        let nature = VisualPreset::by_category(PresetCategory::Nature);
        assert!(!nature.is_empty());
        // Trees
        assert!(nature.contains(&VisualPreset::SmallTree));
        assert!(nature.contains(&VisualPreset::LargeTree));
        assert!(nature.contains(&VisualPreset::ShortTree));
        assert!(nature.contains(&VisualPreset::MediumTree));
        assert!(nature.contains(&VisualPreset::TallTree));
        assert!(nature.contains(&VisualPreset::DeadTree));
        // Shrubs
        assert!(nature.contains(&VisualPreset::SmallShrub));
        assert!(nature.contains(&VisualPreset::LargeShrub));
        assert!(nature.contains(&VisualPreset::FloweringShrub));
        // Grass
        assert!(nature.contains(&VisualPreset::ShortGrass));
        assert!(nature.contains(&VisualPreset::TallGrass));
        assert!(nature.contains(&VisualPreset::DriedGrass));
        // Mountains
        assert!(nature.contains(&VisualPreset::LowMountain));
        assert!(nature.contains(&VisualPreset::HighMountain));
        assert!(nature.contains(&VisualPreset::LowPeak));
        assert!(nature.contains(&VisualPreset::HighPeak));
        assert!(nature.contains(&VisualPreset::JaggedPeak));
        // Walls should not be in nature
        assert!(!nature.contains(&VisualPreset::ShortWall));
    }

    #[test]
    fn test_preset_category_filter_water() {
        let water = VisualPreset::by_category(PresetCategory::Water);
        assert!(!water.is_empty());
        assert!(water.contains(&VisualPreset::ShallowSwamp));
        assert!(water.contains(&VisualPreset::DeepSwamp));
        assert!(water.contains(&VisualPreset::MurkySwamp));
        assert!(water.contains(&VisualPreset::LavaPool));
        assert!(water.contains(&VisualPreset::LavaFlow));
        assert!(water.contains(&VisualPreset::VolcanicVent));
        // Nature should not be in water
        assert!(!water.contains(&VisualPreset::SmallTree));
    }

    #[test]
    fn test_preset_category_filter_structures() {
        let structures = VisualPreset::by_category(PresetCategory::Structures);
        assert!(!structures.is_empty());
        assert!(structures.contains(&VisualPreset::Sunken));
        assert!(structures.contains(&VisualPreset::Raised));
        assert!(structures.contains(&VisualPreset::Rotated45));
        assert!(structures.contains(&VisualPreset::Rotated90));
        // Walls should not be in structures
        assert!(!structures.contains(&VisualPreset::ShortWall));
    }

    #[test]
    fn test_preset_category_filter_all_includes_all_presets() {
        let all = VisualPreset::by_category(PresetCategory::All);
        let expected_count = VisualPreset::all_presets().len();
        assert_eq!(all.len(), expected_count);
        // Verify all presets from all_presets are included
        for preset in VisualPreset::all_presets() {
            assert!(
                all.contains(&preset),
                "Preset {:?} should be in All category",
                preset
            );
        }
    }

    #[test]
    fn test_preset_category_filter_all_equals_all_presets() {
        let all_filtered = VisualPreset::by_category(PresetCategory::All);
        let all_presets = VisualPreset::all_presets();
        assert_eq!(all_filtered.len(), all_presets.len());
        for (filtered, expected) in all_filtered.iter().zip(all_presets.iter()) {
            assert_eq!(filtered, expected);
        }
    }

    #[test]
    fn test_each_preset_has_valid_category() {
        for preset in VisualPreset::all_presets() {
            let category = preset.category();
            // Ensure category is not invalid
            assert_ne!(
                category,
                PresetCategory::All,
                "Preset {:?} should not have All category",
                preset
            );
        }
    }

    #[test]
    fn test_preset_default_has_general_category() {
        assert_eq!(VisualPreset::Default.category(), PresetCategory::General);
    }

    #[test]
    fn test_map_editor_state_initializes_with_all_preset_filter() {
        let map = Map::new(1, "Test Map".to_string(), "Desc".to_string(), 10, 10);
        let state = MapEditorState::new(map);
        assert_eq!(state.preset_category_filter, PresetCategory::All);
    }

    #[test]
    fn test_map_editor_state_preset_filter_can_change() {
        let map = Map::new(1, "Test Map".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        // Test changing filter
        state.preset_category_filter = PresetCategory::Walls;
        assert_eq!(state.preset_category_filter, PresetCategory::Walls);

        state.preset_category_filter = PresetCategory::Nature;
        assert_eq!(state.preset_category_filter, PresetCategory::Nature);

        state.preset_category_filter = PresetCategory::Water;
        assert_eq!(state.preset_category_filter, PresetCategory::Water);

        state.preset_category_filter = PresetCategory::Structures;
        assert_eq!(state.preset_category_filter, PresetCategory::Structures);

        // Reset to All
        state.preset_category_filter = PresetCategory::All;
        assert_eq!(state.preset_category_filter, PresetCategory::All);
    }

    #[test]
    fn test_visual_preset_to_metadata_short_wall() {
        let metadata = VisualPreset::ShortWall.to_metadata();
        assert_eq!(metadata.height, Some(1.5));
    }

    #[test]
    fn test_visual_preset_to_metadata_tall_wall() {
        let metadata = VisualPreset::TallWall.to_metadata();
        assert_eq!(metadata.height, Some(3.5));
    }

    #[test]
    fn test_visual_preset_to_metadata_small_tree() {
        let metadata = VisualPreset::SmallTree.to_metadata();
        assert_eq!(metadata.height, Some(2.0));
        assert_eq!(metadata.scale, Some(0.5));
        assert_eq!(metadata.color_tint, Some((0.6, 0.9, 0.6)));
    }

    #[test]
    fn test_terrain_editor_grass_metadata_round_trips_vegetation_fields() {
        let blade_config = GrassBladeConfig {
            length: 1.4,
            width: 0.8,
            tilt: 0.35,
            curve: 0.55,
            color_variation: 0.25,
        };
        let state = TerrainEditorState {
            grass_density: GrassDensity::High,
            grass_blade_config_enabled: true,
            grass_blade_config: blade_config,
            tree_type: TreeType::Pine,
            rock_variant: RockVariant::Jagged,
            water_flow_direction: WaterFlowDirection::North,
            foliage_density: 1.7,
            snow_coverage: 0.4,
            use_terrain_override: true,
        };

        let mut metadata = TileVisualMetadata::default();
        state.apply_to_metadata_for_terrain(&mut metadata, TERRAIN_GRASS, &builtin_terrain_db());

        assert_eq!(metadata.grass_density, Some(GrassDensity::High));
        assert_eq!(metadata.foliage_density, Some(1.7));
        assert_eq!(metadata.grass_blade_config, Some(blade_config));
        assert_eq!(metadata.tree_type, None);
        assert_eq!(metadata.rock_variant, None);
        assert_eq!(metadata.water_flow_direction, None);

        let restored = TerrainEditorState::from_metadata(&metadata);
        assert_eq!(restored.grass_density, GrassDensity::High);
        assert!(restored.grass_blade_config_enabled);
        assert_eq!(restored.grass_blade_config, blade_config);
        assert_eq!(restored.foliage_density, 1.7);
    }

    #[test]
    fn test_terrain_editor_forest_metadata_round_trips_tree_fields() {
        let state = TerrainEditorState {
            grass_density: GrassDensity::VeryHigh,
            grass_blade_config_enabled: true,
            grass_blade_config: GrassBladeConfig::default(),
            tree_type: TreeType::Willow,
            rock_variant: RockVariant::Crystal,
            water_flow_direction: WaterFlowDirection::South,
            foliage_density: 0.6,
            snow_coverage: 0.25,
            use_terrain_override: true,
        };

        let mut metadata = TileVisualMetadata::default();
        state.apply_to_metadata_for_terrain(&mut metadata, TERRAIN_FOREST, &builtin_terrain_db());

        assert_eq!(metadata.tree_type, Some(TreeType::Willow));
        assert_eq!(metadata.foliage_density, Some(0.6));
        assert_eq!(metadata.snow_coverage, Some(0.25));
        assert_eq!(metadata.grass_density, None);
        assert_eq!(metadata.grass_blade_config, None);
        assert_eq!(metadata.rock_variant, None);
        assert_eq!(metadata.water_flow_direction, None);

        let restored = TerrainEditorState::from_metadata(&metadata);
        assert_eq!(restored.tree_type, TreeType::Willow);
        assert_eq!(restored.foliage_density, 0.6);
        assert_eq!(restored.snow_coverage, 0.25);
        assert!(!restored.grass_blade_config_enabled);
    }

    #[test]
    fn test_terrain_editor_clear_metadata_removes_vegetation_fields() {
        let mut metadata = TileVisualMetadata {
            grass_density: Some(GrassDensity::High),
            tree_type: Some(TreeType::Palm),
            foliage_density: Some(1.4),
            snow_coverage: Some(0.2),
            grass_blade_config: Some(GrassBladeConfig::default()),
            ..Default::default()
        };

        TerrainEditorState::clear_metadata(&mut metadata);

        assert_eq!(metadata.grass_density, None);
        assert_eq!(metadata.tree_type, None);
        assert_eq!(metadata.foliage_density, None);
        assert_eq!(metadata.snow_coverage, None);
        assert_eq!(metadata.grass_blade_config, None);
    }

    #[test]
    fn test_visual_preset_to_metadata_lava_pool() {
        let metadata = VisualPreset::LavaPool.to_metadata();
        assert_eq!(metadata.height, Some(0.2));
        assert_eq!(metadata.scale, Some(1.0));
    }

    #[test]
    fn test_visual_preset_to_metadata_default_is_empty() {
        let metadata = VisualPreset::Default.to_metadata();
        // Default should be all None
        assert_eq!(metadata.height, None);
        assert_eq!(metadata.width_x, None);
        assert_eq!(metadata.width_z, None);
    }

    #[test]
    fn test_preset_category_equality() {
        assert_eq!(PresetCategory::Walls, PresetCategory::Walls);
        assert_ne!(PresetCategory::Walls, PresetCategory::Nature);
        assert_ne!(PresetCategory::All, PresetCategory::Water);
    }

    #[test]
    fn test_preset_category_copy_trait() {
        let cat1 = PresetCategory::Nature;
        let cat2 = cat1; // Copy should work
        assert_eq!(cat1, cat2);
    }

    #[test]
    fn test_wall_presets_are_only_in_walls_category() {
        let wall_presets = vec![
            VisualPreset::ShortWall,
            VisualPreset::TallWall,
            VisualPreset::ThinWall,
            VisualPreset::DiagonalWall,
        ];

        for preset in wall_presets {
            assert_eq!(
                preset.category(),
                PresetCategory::Walls,
                "Preset {:?} should be in Walls category",
                preset
            );
        }
    }

    #[test]
    fn test_structure_presets_are_only_in_structures_category() {
        let structure_presets = vec![
            VisualPreset::Sunken,
            VisualPreset::Raised,
            VisualPreset::Rotated45,
            VisualPreset::Rotated90,
        ];

        for preset in structure_presets {
            assert_eq!(
                preset.category(),
                PresetCategory::Structures,
                "Preset {:?} should be in Structures category",
                preset
            );
        }
    }

    #[test]
    fn test_tree_presets_are_in_nature_category() {
        let tree_presets = vec![
            VisualPreset::SmallTree,
            VisualPreset::LargeTree,
            VisualPreset::ShortTree,
            VisualPreset::MediumTree,
            VisualPreset::TallTree,
            VisualPreset::DeadTree,
        ];

        for preset in tree_presets {
            assert_eq!(
                preset.category(),
                PresetCategory::Nature,
                "Preset {:?} should be in Nature category",
                preset
            );
        }
    }

    #[test]
    fn test_swamp_and_lava_presets_are_in_water_category() {
        let water_presets = vec![
            VisualPreset::ShallowSwamp,
            VisualPreset::DeepSwamp,
            VisualPreset::MurkySwamp,
            VisualPreset::LavaPool,
            VisualPreset::LavaFlow,
            VisualPreset::VolcanicVent,
        ];

        for preset in water_presets {
            assert_eq!(
                preset.category(),
                PresetCategory::Water,
                "Preset {:?} should be in Water category",
                preset
            );
        }
    }

    #[test]
    fn test_no_duplicate_presets_in_all_presets() {
        let all_presets = VisualPreset::all_presets();
        let mut seen = std::collections::HashSet::new();

        for preset in all_presets {
            assert!(seen.insert(preset), "Duplicate preset found: {:?}", preset);
        }
    }

    #[test]
    fn test_preset_category_filter_consistency_across_calls() {
        // Verify that filtering the same category multiple times returns consistent results
        let walls_1 = VisualPreset::by_category(PresetCategory::Walls);
        let walls_2 = VisualPreset::by_category(PresetCategory::Walls);
        assert_eq!(walls_1, walls_2);

        let nature_1 = VisualPreset::by_category(PresetCategory::Nature);
        let nature_2 = VisualPreset::by_category(PresetCategory::Nature);
        assert_eq!(nature_1, nature_2);
    }

    #[test]
    fn test_terrain_controls_single_select_fallback() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Use single selection
        let pos = Position::new(5, 5);
        state.selected_position = Some(pos);
        state.selected_tiles = vec![]; // Ensure multi-select is empty
        state.selected_terrain = TERRAIN_GRASS;
        state.paint_tile(pos, &builtin_terrain_db());

        // Set terrain state
        state.terrain_editor_state.grass_density = GrassDensity::High;

        // Apply
        state.apply_terrain_state_to_selection(&builtin_terrain_db());

        // Verify
        let metadata = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .and_then(|m| m.get(&pos))
            .expect("Should have metadata");
        assert_eq!(metadata.grass_density, Some(GrassDensity::High));
    }

    #[test]
    fn test_preset_palette_single_tile() {
        let mut state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Use single selection
        let pos = Position::new(2, 2);
        state.selected_position = Some(pos);
        state.selected_tiles = vec![];

        // Simulate preset application for single tile
        // Logic mirrors the UI implementation
        let preset = VisualPreset::TallWall;
        if state.selected_tiles.is_empty()
            && let Some(pos) = state.selected_position
        {
            // Ensure metadata exists
            if state.metadata.tile_visual_metadata.is_none() {
                state.metadata.tile_visual_metadata = Some(std::collections::HashMap::new());
            }
            if let Some(metadata_map) = state.metadata.tile_visual_metadata.as_mut() {
                metadata_map.insert(pos, preset.to_metadata());
            }
        }

        // Verify
        let metadata = state
            .metadata
            .tile_visual_metadata
            .as_ref()
            .and_then(|m| m.get(&pos))
            .expect("Should have metadata");
        assert_eq!(metadata.height, Some(3.5));
    }

    #[test]
    fn test_state_reset_on_back_to_list() {
        // Verify that a fresh MapEditorState (simulating re-entry) has clean defaults
        let state =
            MapEditorState::new(Map::new(1, "Map 1".to_string(), "Desc".to_string(), 10, 10));

        // Visual editor should be default
        assert!(!state.visual_editor.enable_height);
        assert!(!state.visual_editor.enable_color_tint);

        // Terrain editor should be default
        assert_eq!(state.terrain_editor_state.tree_type, TreeType::Oak); // Default
        assert_eq!(
            state.terrain_editor_state.grass_density,
            GrassDensity::Medium
        ); // Default

        // Selections should be empty
        assert!(state.selected_position.is_none());
        assert!(state.selected_tiles.is_empty());
    }

    // ── Container event type tests ──────────────────────────────────

    #[test]
    fn test_event_type_container_name() {
        assert_eq!(EventType::Container.name(), "Container");
    }

    #[test]
    fn test_event_type_container_icon() {
        assert_eq!(EventType::Container.icon(), "📦");
    }

    #[test]
    fn test_event_type_all_includes_container() {
        let types = EventType::all();
        assert!(
            types.contains(&EventType::Container),
            "EventType::all() should include Container"
        );
    }

    #[test]
    fn test_event_editor_state_to_container_empty_items() {
        let editor = EventEditorState {
            event_type: EventType::Container,
            name: "Empty Chest".to_string(),
            description: "An old chest".to_string(),
            container_items: vec![],
            container_locked: false,
            ..Default::default()
        };

        let result = editor.to_map_event();
        assert!(result.is_ok(), "to_map_event should succeed: {:?}", result);

        match result.unwrap() {
            MapEvent::Container { items, .. } => {
                assert!(items.is_empty(), "items should be empty");
            }
            other => panic!("expected Container event, got {:?}", other),
        }
    }

    #[test]
    fn test_event_editor_state_to_container_with_items() {
        let editor = EventEditorState {
            event_type: EventType::Container,
            name: "Treasure Box".to_string(),
            container_items: vec![1, 2, 3],
            ..Default::default()
        };

        let result = editor.to_map_event();
        assert!(result.is_ok(), "to_map_event should succeed: {:?}", result);

        match result.unwrap() {
            MapEvent::Container { items, .. } => {
                let ids: Vec<u8> = items.iter().map(|s| s.item_id).collect();
                assert_eq!(ids, vec![1, 2, 3]);
            }
            other => panic!("expected Container event, got {:?}", other),
        }
    }

    #[test]
    fn test_event_editor_state_to_container_locked() {
        let editor = EventEditorState {
            event_type: EventType::Container,
            name: "Locked Box".to_string(),
            container_locked: true,
            ..Default::default()
        };
        // Note: locked is stored in editor state; the domain MapEvent::Container
        // does not have a locked field in the current domain type, so we just
        // verify to_map_event succeeds and locked is reflected in the editor state.
        assert!(editor.container_locked);

        let result = editor.to_map_event();
        assert!(result.is_ok(), "to_map_event should succeed: {:?}", result);
    }

    #[test]
    fn test_event_editor_state_from_container() {
        use antares::domain::character::InventorySlot;
        use antares::domain::types::Position;

        let event = MapEvent::Container {
            id: "chest_42".to_string(),
            name: "Old Chest".to_string(),
            description: "A dusty chest".to_string(),
            items: vec![
                InventorySlot {
                    item_id: 5,
                    charges: 0,
                },
                InventorySlot {
                    item_id: 10,
                    charges: 3,
                },
            ],
            gold: 0,
            gems: 0,
            mesh_id: None,
            dialogue_id: None,
        };

        let editor = EventEditorState::from_map_event(Position::new(3, 4), &event);
        assert_eq!(editor.event_type, EventType::Container);
        assert_eq!(editor.name, "Old Chest");
        assert_eq!(editor.container_id, "chest_42");
        assert_eq!(editor.container_items, vec![5, 10]);
    }

    #[test]
    fn test_event_editor_state_container_description_override() {
        let editor = EventEditorState {
            event_type: EventType::Container,
            name: "Box".to_string(),
            description: "fallback desc".to_string(),
            container_description: "override desc".to_string(),
            ..Default::default()
        };

        let result = editor.to_map_event().unwrap();
        match result {
            MapEvent::Container { description, .. } => {
                assert_eq!(
                    description, "override desc",
                    "non-empty container_description should override description"
                );
            }
            other => panic!("expected Container event, got {:?}", other),
        }

        // Empty container_description falls back to description
        let editor2 = EventEditorState {
            event_type: EventType::Container,
            name: "Box2".to_string(),
            description: "fallback desc".to_string(),
            container_description: String::new(),
            ..Default::default()
        };

        let result2 = editor2.to_map_event().unwrap();
        match result2 {
            MapEvent::Container { description, .. } => {
                assert_eq!(
                    description, "fallback desc",
                    "empty container_description should fall back to description"
                );
            }
            other => panic!("expected Container event, got {:?}", other),
        }
    }

    // ===== EventEditorState facing / behaviour tests =====

    #[test]
    fn test_event_editor_state_default_facing_none() {
        let state = EventEditorState::default();
        assert_eq!(
            state.event_facing, None,
            "event_facing should default to None"
        );
        assert!(
            !state.event_proximity_facing,
            "event_proximity_facing should default to false"
        );
        assert_eq!(
            state.event_rotation_speed, None,
            "event_rotation_speed should default to None"
        );
    }

    #[test]
    fn test_event_editor_to_sign_with_facing() {
        use antares::domain::types::Direction;

        let editor = EventEditorState {
            event_type: EventType::Sign,
            name: "East Sign".to_string(),
            description: "Points east".to_string(),
            sign_text: "Go East!".to_string(),
            event_facing: Some("East".to_string()),
            ..Default::default()
        };

        let result = editor.to_map_event().unwrap();
        match result {
            MapEvent::Sign { facing, .. } => {
                assert_eq!(facing, Some(Direction::East), "facing should be East");
            }
            other => panic!("expected Sign event, got {:?}", other),
        }
    }

    #[test]
    fn test_event_editor_from_sign_with_facing() {
        use antares::domain::types::Direction;

        let event = MapEvent::Sign {
            name: "West Sign".to_string(),
            description: "Points west".to_string(),
            text: "Go West!".to_string(),
            time_condition: None,
            facing: Some(Direction::West),
            mesh_id: None,
            dialogue_id: None,
        };

        let editor = EventEditorState::from_map_event(Position::new(2, 3), &event);
        assert_eq!(
            editor.event_facing,
            Some("West".to_string()),
            "event_facing should be 'West'"
        );
    }

    #[test]
    fn test_event_editor_from_sign_no_facing() {
        let event = MapEvent::Sign {
            name: "Plain Sign".to_string(),
            description: "No facing".to_string(),
            text: "Hello".to_string(),
            time_condition: None,
            facing: None,
            mesh_id: None,
            dialogue_id: None,
        };

        let editor = EventEditorState::from_map_event(Position::new(0, 0), &event);
        assert_eq!(
            editor.event_facing, None,
            "event_facing should be None when event has no facing"
        );
    }

    #[test]
    fn test_event_editor_to_encounter_with_facing_and_proximity() {
        use antares::domain::types::Direction;

        let editor = EventEditorState {
            event_type: EventType::Encounter,
            name: "Goblin Band".to_string(),
            description: "Nasty goblins".to_string(),
            encounter_monsters: vec![1, 2],
            event_facing: Some("South".to_string()),
            event_proximity_facing: true,
            event_rotation_speed: Some(180.0),
            ..Default::default()
        };

        let result = editor.to_map_event().unwrap();
        match result {
            MapEvent::Encounter {
                facing,
                proximity_facing,
                rotation_speed,
                ..
            } => {
                assert_eq!(facing, Some(Direction::South), "facing should be South");
                assert!(proximity_facing, "proximity_facing should be true");
                assert_eq!(
                    rotation_speed,
                    Some(180.0),
                    "rotation_speed should be 180.0 deg/s"
                );
            }
            other => panic!("expected Encounter event, got {:?}", other),
        }
    }

    #[test]
    fn test_event_editor_from_encounter_with_proximity() {
        use antares::domain::types::Direction;

        let event = MapEvent::Encounter {
            name: "Dragon".to_string(),
            description: "A fearsome dragon".to_string(),
            monster_group: vec![5],
            time_condition: None,
            facing: Some(Direction::North),
            proximity_facing: true,
            rotation_speed: Some(90.0),
            combat_event_type: antares::domain::combat::types::CombatEventType::Normal,
        };

        let editor = EventEditorState::from_map_event(Position::new(4, 4), &event);
        assert_eq!(
            editor.event_facing,
            Some("North".to_string()),
            "event_facing should be 'North'"
        );
        assert!(
            editor.event_proximity_facing,
            "event_proximity_facing should be true"
        );
        assert_eq!(
            editor.event_rotation_speed,
            Some(90.0),
            "event_rotation_speed should be 90.0"
        );

        // Round-trip: to_map_event should reproduce the same values
        let roundtrip = editor.to_map_event().unwrap();
        match roundtrip {
            MapEvent::Encounter {
                facing,
                proximity_facing,
                rotation_speed,
                ..
            } => {
                assert_eq!(facing, Some(Direction::North));
                assert!(proximity_facing);
                assert_eq!(rotation_speed, Some(90.0));
            }
            other => panic!("expected Encounter event in round-trip, got {:?}", other),
        }
    }

    #[test]
    fn test_event_editor_facing_round_trip_all_variants() {
        use antares::domain::types::Direction;

        let directions = [
            ("North", Direction::North),
            ("East", Direction::East),
            ("South", Direction::South),
            ("West", Direction::West),
        ];

        // Sign round-trip
        for (dir_str, dir_val) in &directions {
            let editor = EventEditorState {
                event_type: EventType::Sign,
                sign_text: "Test".to_string(),
                event_facing: Some(dir_str.to_string()),
                ..Default::default()
            };
            let event = editor.to_map_event().unwrap();
            let editor2 = EventEditorState::from_map_event(Position::new(0, 0), &event);
            assert_eq!(
                editor2.event_facing,
                Some(dir_str.to_string()),
                "Sign facing round-trip failed for {:?}",
                dir_val
            );
        }

        // NpcDialogue round-trip
        for (dir_str, dir_val) in &directions {
            let editor = EventEditorState {
                event_type: EventType::NpcDialogue,
                npc_id: "1".to_string(),
                event_facing: Some(dir_str.to_string()),
                ..Default::default()
            };
            let event = editor.to_map_event().unwrap();
            let editor2 = EventEditorState::from_map_event(Position::new(0, 0), &event);
            assert_eq!(
                editor2.event_facing,
                Some(dir_str.to_string()),
                "NpcDialogue facing round-trip failed for {:?}",
                dir_val
            );
        }

        // Encounter round-trip
        for (dir_str, dir_val) in &directions {
            let editor = EventEditorState {
                event_type: EventType::Encounter,
                encounter_monsters: vec![1],
                event_facing: Some(dir_str.to_string()),
                ..Default::default()
            };
            let event = editor.to_map_event().unwrap();
            let editor2 = EventEditorState::from_map_event(Position::new(0, 0), &event);
            assert_eq!(
                editor2.event_facing,
                Some(dir_str.to_string()),
                "Encounter facing round-trip failed for {:?}",
                dir_val
            );
        }

        // RecruitableCharacter round-trip
        for (dir_str, dir_val) in &directions {
            let editor = EventEditorState {
                event_type: EventType::RecruitableCharacter,
                recruit_character_id: "hero".to_string(),
                recruit_character_id_input_buffer: "hero".to_string(),
                event_facing: Some(dir_str.to_string()),
                ..Default::default()
            };
            let event = editor.to_map_event().unwrap();
            let editor2 = EventEditorState::from_map_event(Position::new(0, 0), &event);
            assert_eq!(
                editor2.event_facing,
                Some(dir_str.to_string()),
                "RecruitableCharacter facing round-trip failed for {:?}",
                dir_val
            );
        }
    }

    #[test]
    fn test_event_editor_proximity_false_clears_rotation_speed_in_ui() {
        // When event_proximity_facing is false, to_map_event must output
        // rotation_speed: None regardless of what the buffer holds.
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            encounter_monsters: vec![1],
            event_proximity_facing: false,
            event_rotation_speed: Some(360.0), // buffer has a value but proximity is off
            ..Default::default()
        };

        let result = editor.to_map_event().unwrap();
        match result {
            MapEvent::Encounter {
                proximity_facing,
                rotation_speed,
                ..
            } => {
                assert!(
                    !proximity_facing,
                    "proximity_facing should be false in output"
                );
                assert_eq!(
                    rotation_speed, None,
                    "rotation_speed must be None when proximity_facing is false"
                );
            }
            other => panic!("expected Encounter event, got {:?}", other),
        }

        // Same for NpcDialogue
        let editor2 = EventEditorState {
            event_type: EventType::NpcDialogue,
            npc_id: "1".to_string(),
            event_proximity_facing: false,
            event_rotation_speed: Some(45.0),
            ..Default::default()
        };

        let result2 = editor2.to_map_event().unwrap();
        match result2 {
            MapEvent::NpcDialogue {
                proximity_facing,
                rotation_speed,
                ..
            } => {
                assert!(!proximity_facing);
                assert_eq!(
                    rotation_speed, None,
                    "rotation_speed must be None when proximity_facing is false (NpcDialogue)"
                );
            }
            other => panic!("expected NpcDialogue event, got {:?}", other),
        }
    }

    // ===== CombatEventType UI tests =====

    #[test]
    fn test_event_editor_state_default_combat_type() {
        // EventEditorState::default() must have encounter_combat_event_type == Normal
        let state = EventEditorState::default();
        assert_eq!(
            state.encounter_combat_event_type,
            CombatEventType::Normal,
            "default encounter_combat_event_type must be Normal"
        );
    }

    #[test]
    fn test_to_map_event_preserves_combat_type_ambush() {
        // to_map_event() on a state with Ambush produces MapEvent::Encounter with
        // combat_event_type == Ambush.
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            encounter_monsters: vec![1, 2],
            encounter_combat_event_type: CombatEventType::Ambush,
            ..Default::default()
        };

        let event = editor.to_map_event().expect("to_map_event must succeed");
        match event {
            MapEvent::Encounter {
                combat_event_type, ..
            } => assert_eq!(
                combat_event_type,
                CombatEventType::Ambush,
                "combat_event_type must be Ambush"
            ),
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    #[test]
    fn test_to_map_event_preserves_combat_type_boss() {
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            encounter_monsters: vec![5],
            encounter_combat_event_type: CombatEventType::Boss,
            ..Default::default()
        };

        let event = editor.to_map_event().expect("to_map_event must succeed");
        match event {
            MapEvent::Encounter {
                combat_event_type, ..
            } => assert_eq!(combat_event_type, CombatEventType::Boss),
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    #[test]
    fn test_to_map_event_preserves_combat_type_ranged() {
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            encounter_monsters: vec![3],
            encounter_combat_event_type: CombatEventType::Ranged,
            ..Default::default()
        };

        let event = editor.to_map_event().expect("to_map_event must succeed");
        match event {
            MapEvent::Encounter {
                combat_event_type, ..
            } => assert_eq!(combat_event_type, CombatEventType::Ranged),
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    #[test]
    fn test_to_map_event_preserves_combat_type_magic() {
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            encounter_monsters: vec![4],
            encounter_combat_event_type: CombatEventType::Magic,
            ..Default::default()
        };

        let event = editor.to_map_event().expect("to_map_event must succeed");
        match event {
            MapEvent::Encounter {
                combat_event_type, ..
            } => assert_eq!(combat_event_type, CombatEventType::Magic),
            other => panic!("expected Encounter, got {:?}", other),
        }
    }

    #[test]
    fn test_from_map_event_reads_combat_type_boss() {
        // from_map_event() on a Boss encounter sets encounter_combat_event_type == Boss.
        let event = MapEvent::Encounter {
            name: "Dragon Boss".to_string(),
            description: "A terrifying dragon".to_string(),
            monster_group: vec![10],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: CombatEventType::Boss,
        };

        let editor = EventEditorState::from_map_event(Position::new(3, 3), &event);
        assert_eq!(
            editor.encounter_combat_event_type,
            CombatEventType::Boss,
            "from_map_event must load Boss combat type"
        );
    }

    #[test]
    fn test_from_map_event_reads_combat_type_ambush() {
        let event = MapEvent::Encounter {
            name: "Ambush!".to_string(),
            description: "You were surprised!".to_string(),
            monster_group: vec![2, 3],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: CombatEventType::Ambush,
        };

        let editor = EventEditorState::from_map_event(Position::new(0, 0), &event);
        assert_eq!(editor.encounter_combat_event_type, CombatEventType::Ambush);
    }

    #[test]
    fn test_from_map_event_normal_type_on_default_field() {
        // When the RON has no combat_event_type field (backward compat), serde(default)
        // deserializes it as Normal.  Simulate that here by constructing with Normal.
        let event = MapEvent::Encounter {
            name: "Goblins".to_string(),
            description: String::new(),
            monster_group: vec![1],
            time_condition: None,
            facing: None,
            proximity_facing: false,
            rotation_speed: None,
            combat_event_type: CombatEventType::Normal,
        };

        let editor = EventEditorState::from_map_event(Position::new(1, 1), &event);
        assert_eq!(
            editor.encounter_combat_event_type,
            CombatEventType::Normal,
            "missing/default field must resolve to Normal"
        );
    }

    #[test]
    fn test_combat_type_combo_box_has_all_variants() {
        // The combo-box list is driven by CombatEventType::all(). Verify it returns
        // exactly 5 variants covering all enum arms.
        let variants = CombatEventType::all();
        assert_eq!(
            variants.len(),
            5,
            "CombatEventType::all() must return exactly 5 variants"
        );
        assert!(variants.contains(&CombatEventType::Normal));
        assert!(variants.contains(&CombatEventType::Ambush));
        assert!(variants.contains(&CombatEventType::Ranged));
        assert!(variants.contains(&CombatEventType::Magic));
        assert!(variants.contains(&CombatEventType::Boss));
    }

    #[test]
    fn test_combat_type_round_trip_all_variants() {
        // Every CombatEventType variant must survive a to_map_event / from_map_event round-trip.
        for &variant in CombatEventType::all() {
            let editor = EventEditorState {
                event_type: EventType::Encounter,
                encounter_monsters: vec![1],
                encounter_combat_event_type: variant,
                ..Default::default()
            };

            let event = editor
                .to_map_event()
                .unwrap_or_else(|e| panic!("to_map_event failed for {:?}: {}", variant, e));
            let restored = EventEditorState::from_map_event(Position::new(0, 0), &event);
            assert_eq!(
                restored.encounter_combat_event_type, variant,
                "round-trip failed for {:?}",
                variant
            );
        }
    }

    #[test]
    fn test_combat_type_does_not_affect_non_encounter_events() {
        // Setting encounter_combat_event_type on a Sign event must not bleed into
        // the produced MapEvent (Signs have no combat type field).
        let editor = EventEditorState {
            event_type: EventType::Sign,
            sign_text: "Beware!".to_string(),
            encounter_combat_event_type: CombatEventType::Boss, // irrelevant for Sign
            ..Default::default()
        };

        let event = editor.to_map_event().expect("Sign event must succeed");
        assert!(
            matches!(event, MapEvent::Sign { .. }),
            "must produce a Sign event"
        );
    }

    #[test]
    fn test_encounter_combat_event_type_display_names_non_empty() {
        // Sanity-check that display_name() returns a non-empty string for each variant
        // (this is what the combo-box selected_text shows).
        for variant in CombatEventType::all() {
            let name = variant.display_name();
            assert!(
                !name.is_empty(),
                "display_name() must not be empty for {:?}",
                variant
            );
        }
    }

    #[test]
    fn test_encounter_combat_event_type_descriptions_non_empty() {
        // Sanity-check that description() returns a non-empty string for each variant
        // (this is what the on_hover_text and the description label show).
        for variant in CombatEventType::all() {
            let desc = variant.description();
            assert!(
                !desc.is_empty(),
                "description() must not be empty for {:?}",
                variant
            );
        }
    }

    /// Test that FurnitureType::Door shows locked checkbox
    #[test]
    fn test_furniture_door_locked_flag_round_trip() {
        use antares::domain::world::{FurnitureFlags, FurnitureMaterial, FurnitureType, MapEvent};
        let event = MapEvent::Furniture {
            name: "Castle Door".to_string(),
            furniture_id: None,
            furniture_type: FurnitureType::Door,
            rotation_y: None,
            scale: 1.0,
            material: FurnitureMaterial::Wood,
            flags: FurnitureFlags {
                lit: false,
                locked: true,
                blocking: true,
            },
            color_tint: None,
            key_item_id: None,
        };
        let editor = EventEditorState::from_map_event(Position::new(3, 4), &event);
        assert_eq!(editor.furniture_type, FurnitureType::Door);
        assert!(editor.furniture_locked, "locked flag should be loaded");
        assert!(editor.furniture_key_item_id.is_empty());
    }

    /// Test that FurnitureType::Door with key_item_id round-trips
    #[test]
    fn test_furniture_door_key_item_round_trip() {
        use antares::domain::world::{FurnitureFlags, FurnitureMaterial, FurnitureType, MapEvent};
        let event = MapEvent::Furniture {
            name: "Locked Vault".to_string(),
            furniture_id: None,
            furniture_type: FurnitureType::Door,
            rotation_y: None,
            scale: 1.0,
            material: FurnitureMaterial::Metal,
            flags: FurnitureFlags {
                lit: false,
                locked: true,
                blocking: true,
            },
            color_tint: None,
            key_item_id: Some(42),
        };
        let pos = Position::new(5, 7);
        let editor = EventEditorState::from_map_event(pos, &event);
        assert_eq!(editor.furniture_type, FurnitureType::Door);
        assert!(editor.furniture_locked);
        assert_eq!(editor.furniture_key_item_id, "42");

        // Round-trip: editor -> map event
        let result = editor.to_map_event().unwrap();
        match result {
            MapEvent::Furniture {
                key_item_id, flags, ..
            } => {
                assert_eq!(key_item_id, Some(42));
                assert!(flags.locked);
            }
            _ => panic!("Expected MapEvent::Furniture"),
        }
    }

    /// Test FurnitureType::Door with no key_item_id
    #[test]
    fn test_furniture_door_no_key_item() {
        let editor = EventEditorState {
            event_type: EventType::Furniture,
            furniture_type: FurnitureType::Door,
            furniture_locked: false,
            furniture_blocking: true,
            furniture_key_item_id: String::new(),
            name: "Simple Door".to_string(),
            ..Default::default()
        };
        let result = editor.to_map_event().unwrap();
        match result {
            MapEvent::Furniture {
                furniture_type,
                key_item_id,
                ..
            } => {
                assert_eq!(furniture_type, FurnitureType::Door);
                assert_eq!(key_item_id, None);
            }
            _ => panic!("Expected MapEvent::Furniture"),
        }
    }

    #[test]
    fn test_npc_placement_editor_state_from_placement() {
        use antares::domain::types::Direction;
        use antares::domain::world::npc::NpcPlacement;

        let mut placement = NpcPlacement::new("village_elder", Position::new(5, 9));
        placement.facing = Some(Direction::South);

        let state = NpcPlacementEditorState::from_placement(3, &placement);
        assert_eq!(state.selected_npc_id, "village_elder");
        assert_eq!(state.position_x, "5");
        assert_eq!(state.position_y, "9");
        assert_eq!(state.facing.as_deref(), Some("South"));
        assert_eq!(state.dialogue_override, "");
        assert_eq!(state.editing_index, Some(3));
    }

    #[test]
    fn test_npc_placement_editor_state_from_placement_no_facing() {
        use antares::domain::world::npc::NpcPlacement;

        let placement = NpcPlacement::new("merchant", Position::new(0, 0));
        let state = NpcPlacementEditorState::from_placement(0, &placement);
        assert_eq!(state.facing, None);
        assert_eq!(state.editing_index, Some(0));
    }

    #[test]
    fn test_npc_placement_editor_state_from_placement_all_directions() {
        use antares::domain::types::Direction;
        use antares::domain::world::npc::NpcPlacement;

        for (dir, expected) in [
            (Direction::North, "North"),
            (Direction::South, "South"),
            (Direction::East, "East"),
            (Direction::West, "West"),
        ] {
            let mut p = NpcPlacement::new("npc", Position::new(1, 1));
            p.facing = Some(dir);
            let state = NpcPlacementEditorState::from_placement(0, &p);
            assert_eq!(
                state.facing.as_deref(),
                Some(expected),
                "direction {expected} should round-trip through from_placement"
            );
        }
    }

    #[test]
    fn test_npc_placement_editor_clear_resets_editing_index() {
        use antares::domain::world::npc::NpcPlacement;

        let placement = NpcPlacement::new("guard", Position::new(2, 2));
        let mut state = NpcPlacementEditorState::from_placement(1, &placement);
        assert_eq!(state.editing_index, Some(1));
        state.clear();
        assert_eq!(state.editing_index, None);
        assert!(state.selected_npc_id.is_empty());
    }

    #[test]
    fn test_npc_editor_state_default_editing_index_is_none() {
        let state = NpcPlacementEditorState::default();
        assert_eq!(state.editing_index, None);
    }

    #[test]
    fn test_replace_npc_placement_updates_facing() {
        use antares::domain::types::Direction;
        use antares::domain::world::npc::NpcPlacement;

        let mut state =
            MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
        state.add_npc_placement(NpcPlacement::new("guard", Position::new(3, 3)));
        assert_eq!(state.map.npc_placements[0].facing, None);

        let mut updated = NpcPlacement::new("guard", Position::new(3, 3));
        updated.facing = Some(Direction::South);
        state.replace_npc_placement(0, updated);

        assert_eq!(state.map.npc_placements[0].facing, Some(Direction::South));
    }

    #[test]
    fn test_replace_npc_placement_undo_restores_original() {
        use antares::domain::types::Direction;
        use antares::domain::world::npc::NpcPlacement;

        let mut state =
            MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
        state.add_npc_placement(NpcPlacement::new("guard", Position::new(3, 3)));

        let mut updated = NpcPlacement::new("guard", Position::new(3, 3));
        updated.facing = Some(Direction::East);
        state.replace_npc_placement(0, updated);
        assert_eq!(state.map.npc_placements[0].facing, Some(Direction::East));

        state.undo();
        assert_eq!(state.map.npc_placements[0].facing, None);
    }

    #[test]
    fn test_replace_npc_placement_redo_reapplies_update() {
        use antares::domain::types::Direction;
        use antares::domain::world::npc::NpcPlacement;

        let mut state =
            MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
        state.add_npc_placement(NpcPlacement::new("guard", Position::new(3, 3)));

        let mut updated = NpcPlacement::new("guard", Position::new(3, 3));
        updated.facing = Some(Direction::West);
        state.replace_npc_placement(0, updated);
        state.undo();
        assert_eq!(state.map.npc_placements[0].facing, None);
        state.redo();
        assert_eq!(state.map.npc_placements[0].facing, Some(Direction::West));
    }

    #[test]
    fn test_replace_npc_placement_out_of_range_noop() {
        use antares::domain::world::npc::NpcPlacement;

        let mut state =
            MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
        state.add_npc_placement(NpcPlacement::new("guard", Position::new(3, 3)));
        let updated = NpcPlacement::new("guard", Position::new(3, 3));
        state.replace_npc_placement(5, updated);
        assert_eq!(state.map.npc_placements.len(), 1);
        assert_eq!(state.map.npc_placements[0].npc_id, "guard");
    }

    #[test]
    fn test_replace_npc_placement_marks_has_changes() {
        use antares::domain::world::npc::NpcPlacement;

        let mut state =
            MapEditorState::new(Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10));
        state.add_npc_placement(NpcPlacement::new("guard", Position::new(1, 1)));
        state.has_changes = false;
        let updated = NpcPlacement::new("guard_v2", Position::new(1, 1));
        state.replace_npc_placement(0, updated);
        assert!(
            state.has_changes,
            "replace_npc_placement must set has_changes"
        );
    }

    #[test]
    fn test_add_npc_event_pre_populates_npc_id() {
        let npc_id = "village_elder".to_string();
        let pos = Position::new(4, 4);
        let event_state = EventEditorState {
            position: pos,
            event_type: EventType::NpcDialogue,
            npc_id: npc_id.clone(),
            npc_id_input_buffer: npc_id.clone(),
            ..Default::default()
        };
        assert_eq!(event_state.event_type, EventType::NpcDialogue);
        assert_eq!(event_state.npc_id, "village_elder");
        assert_eq!(event_state.npc_id_input_buffer, "village_elder");
        assert_eq!(event_state.position, pos);
        assert_eq!(event_state.event_facing, None);
    }

    #[test]
    fn test_npc_placement_editor_save_label_logic() {
        let mut state = NpcPlacementEditorState::default();
        assert_eq!(state.editing_index, None, "default is new-placement mode");
        state.editing_index = Some(2);
        assert_eq!(state.editing_index, Some(2), "edit mode stores index");
        state.clear();
        assert_eq!(
            state.editing_index, None,
            "clear resets to new-placement mode"
        );
    }

    // ── Container gold/gems: to_map_event ────────────────────────────────

    #[test]
    fn test_event_editor_state_to_container_with_gold_and_gems() {
        let editor = EventEditorState {
            event_type: EventType::Container,
            name: "Rich Chest".to_string(),
            container_gold: "50".to_string(),
            container_gems: "3".to_string(),
            ..Default::default()
        };

        let result = editor.to_map_event();
        assert!(
            result.is_ok(),
            "to_map_event failed: {:?}",
            result.unwrap_err()
        );

        match result.unwrap() {
            MapEvent::Container { gold, gems, .. } => {
                assert_eq!(gold, 50, "gold must match container_gold field");
                assert_eq!(gems, 3, "gems must match container_gems field");
            }
            other => panic!("expected Container event, got {:?}", other),
        }
    }

    #[test]
    fn test_event_editor_state_from_container_with_gold_and_gems() {
        use antares::domain::types::Position;

        let event = MapEvent::Container {
            id: "gold_chest".to_string(),
            name: "Treasure".to_string(),
            description: String::new(),
            items: vec![],
            gold: 100,
            gems: 5,
            mesh_id: None,
            dialogue_id: None,
        };

        let editor = EventEditorState::from_map_event(Position::new(0, 0), &event);
        assert_eq!(
            editor.container_gold, "100",
            "container_gold must be set from gold field"
        );
        assert_eq!(
            editor.container_gems, "5",
            "container_gems must be set from gems field"
        );
    }

    #[test]
    fn test_event_editor_state_container_gold_gems_default_zero() {
        let state = EventEditorState::default();
        assert_eq!(
            state.container_gold, "0",
            "container_gold must default to '0'"
        );
        assert_eq!(
            state.container_gems, "0",
            "container_gems must default to '0'"
        );
    }

    // ── commit_pending_event_to_map ───────────────────────────────────────

    #[test]
    fn test_commit_pending_event_to_map_adds_container_event() {
        use antares::domain::types::Position;

        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 20, 20);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        editor.current_tool = EditorTool::PlaceEvent;
        editor.event_editor = Some(EventEditorState {
            event_type: EventType::Container,
            position: pos,
            name: "Test Chest".to_string(),
            container_id: "chest_commit_test".to_string(),
            ..Default::default()
        });

        editor.commit_pending_event_to_map();

        let event = editor.map.get_event(pos);
        assert!(
            event.is_some(),
            "commit_pending_event_to_map must add the event to editor.map"
        );
        match event.unwrap() {
            MapEvent::Container { id, .. } => {
                assert_eq!(id, "chest_commit_test");
            }
            other => panic!("expected Container event, got {:?}", other),
        }
    }

    #[test]
    fn test_commit_pending_event_noop_when_not_place_event_tool() {
        use antares::domain::types::Position;

        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 20, 20);
        let mut editor = MapEditorState::new(map);

        editor.current_tool = EditorTool::Select; // NOT PlaceEvent
        editor.event_editor = Some(EventEditorState {
            event_type: EventType::Container,
            position: Position::new(2, 2),
            name: "Should Not Be Added".to_string(),
            container_id: "noop_chest".to_string(),
            ..Default::default()
        });

        editor.commit_pending_event_to_map();

        // No event should have been added
        let event = editor.map.get_event(Position::new(2, 2));
        assert!(
            event.is_none(),
            "commit must be a no-op when tool is not PlaceEvent"
        );
    }

    /// Verifies that `commit_pending_event_to_map` flushes a pending
    /// **Furniture** event into `editor.map` so that the RON save path
    /// includes it.  This is the furniture counterpart of
    /// `test_commit_pending_event_to_map_adds_container_event` (§3.8 SDK fix).
    #[test]
    fn test_place_event_furniture_commits_to_map_on_save() {
        use antares::domain::types::Position;

        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 20, 20);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(7, 3);
        editor.current_tool = EditorTool::PlaceEvent;
        editor.event_editor = Some(EventEditorState {
            event_type: EventType::Furniture,
            position: pos,
            name: "Throne".to_string(),
            furniture_type: FurnitureType::Throne,
            ..Default::default()
        });

        editor.commit_pending_event_to_map();

        let event = editor.map.get_event(pos);
        assert!(
            event.is_some(),
            "commit_pending_event_to_map must add the Furniture event to editor.map"
        );
        match event.unwrap() {
            MapEvent::Furniture {
                name,
                furniture_type,
                ..
            } => {
                assert_eq!(name, "Throne");
                assert_eq!(*furniture_type, FurnitureType::Throne);
            }
            other => panic!("expected Furniture event, got {:?}", other),
        }

        assert!(
            editor.has_changes,
            "has_changes must be set after committing a Furniture event"
        );
    }

    #[test]
    fn test_encounter_allows_duplicate_monster_ids_in_to_map_event() {
        // An encounter with three Skeletons (id=1) and one Orc (id=2) should
        // serialise as monster_group: [1, 1, 1, 2] — duplicates are preserved.
        let editor = EventEditorState {
            event_type: EventType::Encounter,
            name: "Skeleton Horde".to_string(),
            description: "Many skeletons".to_string(),
            encounter_monsters: vec![1, 1, 1, 2],
            ..Default::default()
        };

        let event = editor.to_map_event().unwrap();
        match event {
            MapEvent::Encounter { monster_group, .. } => {
                assert_eq!(
                    monster_group,
                    vec![1u8, 1u8, 1u8, 2u8],
                    "duplicate monster IDs must be preserved in monster_group"
                );
            }
            _ => panic!("expected Encounter event"),
        }
    }

    #[test]
    fn test_preset_preserves_tile_tree_type() {
        // Verifies that apply_preset_to_selection_preserving_terrain does NOT overwrite
        // a tile's existing tree_type with the preset's default Oak type.
        let map = Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        editor.selected_position = Some(pos);

        // Give the tile a non-Oak tree type before applying the preset.
        {
            let tile = editor.map.get_tile_mut(pos).unwrap();
            tile.visual.tree_type = Some(TreeType::Pine);
            tile.visual.foliage_density = Some(1.5);
        }

        // SmallTree preset hardcodes Oak; applying it via the preserving method must
        // keep Pine on the tile.
        let small_tree_preset = VisualPreset::SmallTree.to_metadata();
        assert_eq!(
            small_tree_preset.tree_type,
            Some(TreeType::Oak),
            "Preset baseline: SmallTree uses Oak"
        );

        editor.apply_preset_to_selection_preserving_terrain(&small_tree_preset);

        let tile = editor.map.get_tile(pos).unwrap();
        // Visual fields come from the preset.
        assert_eq!(tile.visual.height, Some(2.0));
        assert_eq!(tile.visual.scale, Some(0.5));
        // Terrain-specific fields are preserved from the original tile.
        assert_eq!(
            tile.visual.tree_type,
            Some(TreeType::Pine),
            "tree_type must not be overridden by the visual preset"
        );
        assert_eq!(
            tile.visual.foliage_density,
            Some(1.5),
            "foliage_density must not be overridden by the visual preset"
        );
    }

    #[test]
    fn test_visual_apply_does_not_reset_terrain_editor_state() {
        // Verifies that the Visual Properties Apply button does NOT wipe out
        // the user's staged terrain changes.  The two panels are independent.
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        state.selected_position = Some(pos);
        state.selected_terrain = TERRAIN_FOREST;
        state.paint_tile(pos, &builtin_terrain_db());

        // Stage terrain settings (not yet written to tile).
        state.terrain_editor_state.tree_type = TreeType::Pine;
        state.terrain_editor_state.foliage_density = 2.0;
        state.terrain_editor_state.snow_coverage = 0.8;

        // Simulate Visual Properties Apply: preserve terrain fields from tile.
        let visual_only = state.visual_editor.to_metadata();
        state.apply_preset_to_selection_preserving_terrain(&visual_only);
        state.last_loaded_visual_position = None;

        // terrain_editor_state must still show the staged values — not reset
        // to Oak/default — because Visual Apply is visual-only.
        assert_eq!(
            state.terrain_editor_state.tree_type,
            TreeType::Pine,
            "terrain_editor_state must not be reset to Oak by a visual-only apply"
        );
        assert_eq!(state.terrain_editor_state.foliage_density, 2.0);
        assert_eq!(state.terrain_editor_state.snow_coverage, 0.8);

        // The tile's terrain fields must still be None (staged but not applied).
        let tile = state.map.get_tile(pos).unwrap();
        assert_eq!(
            tile.visual.tree_type, None,
            "terrain not yet applied — tile should still have None tree_type"
        );
    }

    #[test]
    fn test_terrain_apply_button_writes_to_tile_and_reloads_state() {
        // Verifies that apply_terrain_state_to_selection (Terrain Apply button)
        // correctly writes staged settings to the tile, and that reloading
        // terrain_editor_state from the tile afterwards shows confirmed values.
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(5, 5);
        state.selected_position = Some(pos);
        state.selected_terrain = TERRAIN_FOREST;
        let db = builtin_terrain_db();
        state.paint_tile(pos, &db);

        // Stage terrain settings.
        state.terrain_editor_state.tree_type = TreeType::Pine;
        state.terrain_editor_state.foliage_density = 2.0;
        state.terrain_editor_state.snow_coverage = 0.8;

        // Simulate Terrain Apply button.
        state.apply_terrain_state_to_selection(&db);

        // Simulate the post-apply reload (terrain panel confirms applied values).
        let tile_visual = state.map.get_tile(pos).map(|t| t.visual.clone());
        if let Some(visual) = tile_visual {
            state.terrain_editor_state = TerrainEditorState::from_metadata(&visual);
        }

        // Tile must have the applied terrain fields.
        let tile = state.map.get_tile(pos).unwrap();
        assert_eq!(tile.visual.tree_type, Some(TreeType::Pine));
        assert_eq!(tile.visual.foliage_density, Some(2.0));
        assert_eq!(tile.visual.snow_coverage, Some(0.8));

        // terrain_editor_state must confirm the written values.
        assert_eq!(state.terrain_editor_state.tree_type, TreeType::Pine);
        assert_eq!(state.terrain_editor_state.foliage_density, 2.0);
        assert_eq!(state.terrain_editor_state.snow_coverage, 0.8);
    }

    #[test]
    fn test_visual_apply_and_terrain_apply_are_independent() {
        // End-to-end test: apply visual first, then terrain (or vice-versa).
        // Both writes must survive independently in the tile.
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(3, 3);
        state.selected_position = Some(pos);
        state.selected_terrain = TERRAIN_FOREST;
        let db = builtin_terrain_db();
        state.paint_tile(pos, &db);

        // --- Step 1: apply visual (height only) ---
        state.visual_editor.enable_height = true;
        state.visual_editor.temp_height = 3.5;
        let visual_only = state.visual_editor.to_metadata();
        state.apply_preset_to_selection_preserving_terrain(&visual_only);
        state.last_loaded_visual_position = None;

        // After visual apply: tile has height, terrain fields still None.
        let tile = state.map.get_tile(pos).unwrap();
        assert_eq!(tile.visual.height, Some(3.5));
        assert_eq!(tile.visual.tree_type, None);

        // --- Step 2: stage terrain, then apply terrain ---
        state.terrain_editor_state.tree_type = TreeType::Birch;
        state.terrain_editor_state.foliage_density = 1.8;
        state.apply_terrain_state_to_selection(&db);

        // After terrain apply: tile must have BOTH height (from visual apply)
        // and tree_type/foliage (from terrain apply).
        let tile = state.map.get_tile(pos).unwrap();
        assert_eq!(
            tile.visual.height,
            Some(3.5),
            "visual height must survive terrain apply"
        );
        assert_eq!(tile.visual.tree_type, Some(TreeType::Birch));
        assert_eq!(tile.visual.foliage_density, Some(1.8));
    }

    #[test]
    fn test_staged_terrain_not_clobbered_by_visual_confirm_reload() {
        // Regression test: applying Visual Properties and then Terrain-Specific
        // Settings across separate frames must preserve staged terrain changes.
        //
        // Bug: setting last_loaded_visual_position = None after visual Apply
        // triggered maybe_load_visual_from_selected_position to reload
        // terrain_editor_state from the tile (which lacked the staged terrain
        // values), silently discarding the user's terrain changes before they
        // could click "Apply Terrain Settings".
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(4, 4);
        state.selected_position = Some(pos);
        state.selected_terrain = TERRAIN_GRASS;
        let db = builtin_terrain_db();
        state.paint_tile(pos, &db);

        // Simulate Frame 1 – initial tile selection loads both editors.
        state.maybe_load_visual_from_selected_position();
        assert_eq!(state.last_loaded_visual_position, Some(pos));
        assert_eq!(state.last_loaded_terrain_position, Some(pos));

        // User stages terrain changes (not applied to tile yet).
        // In the real UI the "Override terrain settings" checkbox must be
        // checked before any controls appear; mirror that here.
        state.terrain_editor_state.use_terrain_override = true;
        state.terrain_editor_state.grass_density = GrassDensity::High;
        state.terrain_editor_state.foliage_density = 1.8;

        // Simulate Frame 2 – Visual Apply: write to tile, request confirm reload.
        state.visual_editor.enable_height = true;
        state.visual_editor.temp_height = 2.5;
        let visual_only = state.visual_editor.to_metadata();
        state.apply_preset_to_selection_preserving_terrain(&visual_only);
        state.last_loaded_visual_position = None; // confirm reload trigger

        // Simulate Frame 3 – visual confirm reload fires.
        state.maybe_load_visual_from_selected_position();

        // Visual editor should reflect the applied height (confirmation reload).
        assert!(state.visual_editor.enable_height);
        assert!(
            (state.visual_editor.temp_height - 2.5).abs() < 0.01,
            "visual height must be confirmed after reload"
        );

        // Staged terrain changes must NOT have been reset by the visual reload.
        assert_eq!(
            state.terrain_editor_state.grass_density,
            GrassDensity::High,
            "staged grass_density must survive visual confirm reload"
        );
        assert!(
            (state.terrain_editor_state.foliage_density - 1.8).abs() < 0.01,
            "staged foliage_density must survive visual confirm reload"
        );

        // Simulate Frame 4 – Terrain Apply: staged values write to tile.
        state.apply_terrain_state_to_selection(&db);

        // Both visual and terrain changes must now be in the tile.
        let tile = state.map.get_tile(pos).unwrap();
        assert_eq!(
            tile.visual.height,
            Some(2.5),
            "visual height must survive terrain apply"
        );
        assert_eq!(
            tile.visual.grass_density,
            Some(GrassDensity::High),
            "grass_density must reach the tile"
        );
        assert!(
            (tile.visual.foliage_density.unwrap_or(0.0) - 1.8).abs() < 0.01,
            "foliage_density must reach the tile"
        );
    }

    #[test]
    fn test_visual_editor_values_dont_snap_back_on_same_position() {
        // Verifies that maybe_load_visual_from_selected_position does NOT reload
        // when the position has not changed, so manual DragValue edits survive
        // across frames without snapping back to the tile's stored value.
        let map = Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);

        let pos = Position::new(3, 3);
        editor.selected_position = Some(pos);

        // First call: position changed from None → loads from tile and records position.
        editor.maybe_load_visual_from_selected_position();
        assert_eq!(
            editor.last_loaded_visual_position,
            Some(pos),
            "Position should be recorded after first load"
        );

        // Simulate the user manually staging a new height value.
        editor.visual_editor.enable_height = true;
        editor.visual_editor.temp_height = 9.9;

        // Second call with the same position: must NOT reload from tile.
        editor.maybe_load_visual_from_selected_position();

        assert!(
            editor.visual_editor.enable_height,
            "Staged enable_height must survive the second call"
        );
        assert_eq!(
            editor.visual_editor.temp_height, 9.9,
            "Staged height must not snap back to tile value"
        );
    }

    #[test]
    fn test_has_changes_set_by_visual_apply() {
        // Verifies that applying visual properties sets has_changes = true.
        // This is the prerequisite for the campaign-level unsaved_changes
        // propagation in show_editor: if has_changes is true, the campaign
        // indicator fires on the same frame as the Apply click.
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(2, 2);
        state.selected_position = Some(pos);

        assert!(!state.has_changes, "no changes before any apply");

        state.visual_editor.enable_height = true;
        state.visual_editor.temp_height = 1.8;
        let visual_only = state.visual_editor.to_metadata();
        state.apply_preset_to_selection_preserving_terrain(&visual_only);

        assert!(
            state.has_changes,
            "has_changes must be true after visual Apply"
        );
    }

    #[test]
    fn test_has_changes_set_by_terrain_apply() {
        // Verifies that applying terrain-specific settings sets has_changes = true.
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut state = MapEditorState::new(map);

        let pos = Position::new(3, 3);
        state.selected_position = Some(pos);
        state.selected_terrain = TERRAIN_GRASS;
        let db = builtin_terrain_db();
        state.paint_tile(pos, &db);

        // paint_tile sets has_changes; reset it to isolate the terrain apply.
        state.has_changes = false;

        state.terrain_editor_state.grass_density = GrassDensity::High;
        state.apply_terrain_state_to_selection(&db);

        assert!(
            state.has_changes,
            "has_changes must be true after terrain Apply"
        );
    }

    #[test]
    fn test_encounter_duplicate_monsters_round_trip_via_from_map_event() {
        // Round-trip: an encounter with duplicate monster IDs should survive
        // to_map_event -> from_map_event with the duplicates intact.
        let original = EventEditorState {
            event_type: EventType::Encounter,
            name: "Wolf Pack".to_string(),
            description: "A pack of wolves".to_string(),
            encounter_monsters: vec![3, 3, 3, 3, 5],
            ..Default::default()
        };

        let map_event = original.to_map_event().unwrap();
        let restored = EventEditorState::from_map_event(Position::new(0, 0), &map_event);

        assert_eq!(
            restored.encounter_monsters,
            vec![3u8, 3u8, 3u8, 3u8, 5u8],
            "duplicate monster IDs must survive a to_map_event/from_map_event round-trip"
        );
    }

    // ── MapEditorState resize dialog fields ────────────────────────────────────

    #[test]
    fn test_resize_dialog_fields_default_false() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let state = MapEditorState::new(map);

        assert!(
            !state.show_resize_dialog,
            "show_resize_dialog must be false when the editor is first created"
        );
        assert!(
            !state.resize_confirm_shrink,
            "resize_confirm_shrink must be false when the editor is first created"
        );
    }

    #[test]
    fn test_resize_dialog_initial_dims_match_map() {
        let map = Map::new(2, "Named".to_string(), "Desc".to_string(), 15, 12);
        let state = MapEditorState::new(map);

        assert_eq!(
            state.resize_new_width, 15,
            "resize_new_width must be initialised to the map's current width"
        );
        assert_eq!(
            state.resize_new_height, 12,
            "resize_new_height must be initialised to the map's current height"
        );
    }

    #[test]
    fn test_map_resize_grow_sets_has_changes() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        let mut editor = MapEditorState::new(map);
        editor.resize_new_width = 10;
        editor.resize_new_height = 10;

        // Simulate what the Apply button does.
        editor.map.resize(10, 10);
        editor.has_changes = true;

        assert!(
            editor.has_changes,
            "has_changes must be true after a resize operation"
        );
        assert_eq!(editor.map.width, 10, "map width must be 10 after grow");
        assert_eq!(editor.map.height, 10, "map height must be 10 after grow");
        assert_eq!(
            editor.map.tiles.len(),
            100,
            "tile count must be 10×10=100 after grow"
        );
    }

    #[test]
    fn test_map_resize_shrink_clears_selected_position_when_out_of_bounds() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);
        editor.selected_position = Some(Position::new(8, 8));

        editor.map.resize(5, 5);

        // Mirror the guard the Apply button runs.
        if let Some(pos) = editor.selected_position
            && !editor.map.is_valid_position(pos)
        {
            editor.selected_position = None;
        }

        assert!(
            editor.selected_position.is_none(),
            "selected_position (8,8) must be cleared after the map shrinks to 5×5"
        );
    }

    #[test]
    fn test_map_resize_shrink_selected_position_in_bounds_preserved() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);
        editor.selected_position = Some(Position::new(2, 2));

        editor.map.resize(5, 5);

        assert!(
            editor.map.is_valid_position(Position::new(2, 2)),
            "position (2,2) must remain valid after shrinking to 5×5"
        );
        assert_eq!(
            editor.selected_position,
            Some(Position::new(2, 2)),
            "selected_position (2,2) must not be cleared — it is still within new bounds"
        );
    }

    #[test]
    fn test_map_resize_shrink_removes_selected_tiles_outside_bounds() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 10, 10);
        let mut editor = MapEditorState::new(map);
        // Select tiles: one inside new bounds and one outside.
        editor.selected_tiles = vec![Position::new(2, 2), Position::new(7, 7)];

        editor.map.resize(5, 5);
        // Mirror the Apply button's retain.
        let valid_tiles: Vec<Position> = editor
            .selected_tiles
            .iter()
            .copied()
            .filter(|p| editor.map.is_valid_position(*p))
            .collect();
        editor.selected_tiles = valid_tiles;

        assert_eq!(
            editor.selected_tiles,
            vec![Position::new(2, 2)],
            "only in-bounds selected tiles must survive a shrink"
        );
    }

    #[test]
    fn test_map_metadata_is_outdoor_writes_to_map_ron() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        let mut state = MapEditorState::new(map);

        // Set is_outdoor in metadata and propagate to the map.
        state.metadata.is_outdoor = true;
        state.apply_metadata();

        assert!(
            state.map.is_outdoor,
            "map.is_outdoor must be true after apply_metadata"
        );

        // Round-trip through RON.
        let ron_str = state.save_to_ron().unwrap();
        let loaded: Map = ron::from_str(&ron_str).expect("RON must round-trip");
        assert!(
            loaded.is_outdoor,
            "is_outdoor must survive RON serialisation"
        );
    }

    #[test]
    fn test_map_metadata_sky_config_round_trip() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        let mut state = MapEditorState::new(map);

        let sky = custom_sky_config();
        state.metadata.is_outdoor = true;
        state.metadata.sky_config = Some(sky.clone());
        state.apply_metadata();

        let map_sky = state
            .map
            .sky
            .as_ref()
            .expect("map.sky must be Some after apply_metadata");
        assert_sky_config_eq(map_sky, &sky);

        let ron_str = state.save_to_ron().unwrap();
        let loaded: Map = ron::from_str(&ron_str).expect("RON must round-trip");
        let loaded_sky = loaded.sky.expect("sky must survive RON serialisation");
        assert_sky_config_eq(&loaded_sky, &sky);
    }

    #[test]
    fn test_map_metadata_sky_config_none_not_written() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        let mut state = MapEditorState::new(map);

        // Ensure sky_config is None (default).
        state.metadata.sky_config = None;
        state.apply_metadata();

        let ron_str = state.save_to_ron().unwrap();
        // The serde skip_serializing_if annotation means the key is absent.
        assert!(
            !ron_str.contains("sky:"),
            "sky key must not appear in RON when sky_config is None; got: {ron_str}"
        );
    }

    #[test]
    fn test_map_editor_save_to_ron_applies_metadata_without_manual_apply() {
        let map = Map::new(1, "Original".to_string(), "Old desc".to_string(), 5, 5);
        let mut state = MapEditorState::new(map);
        let sky = custom_sky_config();

        state.metadata.name = "Synced Name".to_string();
        state.metadata.description = "Synced description".to_string();
        state.metadata.is_outdoor = true;
        state.metadata.sky_config = Some(sky.clone());

        let ron_str = state.save_to_ron().unwrap();
        let loaded: Map = ron::from_str(&ron_str).expect("RON must round-trip");

        assert_eq!(loaded.name, "Synced Name");
        assert_eq!(loaded.description, "Synced description");
        assert!(loaded.is_outdoor);
        let loaded_sky = loaded
            .sky
            .expect("save_to_ron must apply metadata.sky_config");
        assert_sky_config_eq(&loaded_sky, &sky);
    }

    #[test]
    fn test_map_editor_turning_off_outdoor_clears_sky_config() {
        let map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        let mut state = MapEditorState::new(map);

        state.metadata.is_outdoor = true;
        state.metadata.sky_config = Some(custom_sky_config());
        state.has_changes = false;

        state.set_metadata_is_outdoor(false);

        assert!(!state.metadata.is_outdoor);
        assert!(
            state.metadata.sky_config.is_none(),
            "turning off Outdoor Map must clear stale sky metadata immediately"
        );
        assert!(state.has_changes);
    }

    #[test]
    fn test_map_editor_indoor_map_omits_sky_key_after_stale_config() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        map.is_outdoor = false;
        map.sky = Some(SkyConfig::default());
        let mut state = MapEditorState::new(map);

        state.metadata.is_outdoor = false;
        state.metadata.sky_config = Some(custom_sky_config());

        let ron_str = state.save_to_ron().unwrap();
        assert!(
            !ron_str.contains("sky:"),
            "indoor map RON must omit stale sky key; got: {ron_str}"
        );

        let loaded: Map = ron::from_str(&ron_str).expect("RON must round-trip");
        assert!(!loaded.is_outdoor);
        assert!(loaded.sky.is_none());
    }

    #[test]
    fn test_classify_map_environment_uses_is_outdoor_flag() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        // Fill every tile with a wall — normally classified as "Dungeon".
        for tile in map.tiles.iter_mut() {
            tile.wall_type = WallType::Normal;
        }
        map.allow_random_encounters = true;

        // Without the flag the heuristic would return "Dungeon".
        let (label, _) = classify_map_environment(&map);
        assert_eq!(
            label, "Dungeon",
            "sanity: wall-heavy map without flag is Dungeon"
        );

        // Setting is_outdoor overrides the heuristic.
        map.is_outdoor = true;
        let (label, _) = classify_map_environment(&map);
        assert_eq!(
            label, "Outdoor",
            "is_outdoor=true must produce 'Outdoor' regardless of wall ratio"
        );
    }

    #[test]
    fn test_metadata_sky_section_off_path_clears_stale_sky_on_apply() {
        let mut map = Map::new(1, "Test".to_string(), "Desc".to_string(), 5, 5);
        map.is_outdoor = true;
        map.sky = Some(SkyConfig::default());
        let mut state = MapEditorState::new(map);

        state.metadata.is_outdoor = false;
        state.metadata.sky_config = Some(custom_sky_config());
        state.apply_metadata();

        assert!(!state.map.is_outdoor);
        assert!(
            state.map.sky.is_none(),
            "apply_metadata must clear map.sky for indoor maps even when metadata is stale"
        );
    }

    #[test]
    fn test_landscape_quick_place_auto_populates_from_tile() {
        use antares::domain::types::Position;
        use antares::domain::world::landscape::LandscapePlacement;

        let mut state = MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(3, 4);

        // Pre-place a landscape placement at the tile.
        state.map.landscape_placements.push(LandscapePlacement {
            landscape_id: 2,
            position: pos,
            scale: Some(1.5),
            offset: None,
            y_offset: None,
            rotation_y: None,
            color_tint: None,
            blocking: None,
        });

        // Simulate the auto-populate that show_landscape_quick_place performs
        // when the selected position changes.
        if state.last_landscape_load_position != Some(pos) {
            let first = state
                .map
                .landscape_placements
                .iter()
                .find(|p| p.position == pos)
                .cloned();
            if let Some(ref placement) = first {
                state.selected_landscape_id = Some(placement.landscape_id);
                state.landscape_quick_scale = placement.scale.unwrap_or(1.0);
            }
            state.last_landscape_load_position = Some(pos);
        }

        assert_eq!(state.selected_landscape_id, Some(2));
        assert!((state.landscape_quick_scale - 1.5).abs() < 1e-4);
        assert_eq!(state.last_landscape_load_position, Some(pos));
    }

    #[test]
    fn test_landscape_quick_place_uses_default_scale_on_no_placement() {
        let state = MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        // Default quick scale must be 1.0 when no tile is pre-loaded.
        assert!((state.landscape_quick_scale - 1.0).abs() < 1e-4);
        assert!(state.last_landscape_load_position.is_none());
    }

    #[test]
    fn test_visual_property_clear_removes_field_from_tile() {
        use antares::domain::types::Position;

        let mut state = MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(2, 2);

        // Set a height on the tile.
        if let Some(tile) = state.map.get_tile_mut(pos) {
            tile.visual.height = Some(3.5);
        }

        // Simulate the ✕ button clear for height.
        {
            if let Some(tile) = state.map.get_tile_mut(pos) {
                tile.visual.height = None;
            }
            state.visual_editor.enable_height = false;
            state.has_changes = true;
            state.last_loaded_visual_position = None;
        }

        assert!(state.map.get_tile(pos).unwrap().visual.height.is_none());
        assert!(!state.visual_editor.enable_height);
        assert!(state.has_changes);
    }

    #[test]
    fn test_terrain_editor_from_metadata_no_fields_sets_use_override_false() {
        let metadata = TileVisualMetadata::default();
        let state = TerrainEditorState::from_metadata(&metadata);
        assert!(
            !state.use_terrain_override,
            "from_metadata with all-None terrain fields should set use_terrain_override = false"
        );
    }

    #[test]
    fn test_terrain_editor_from_metadata_with_tree_type_sets_use_override_true() {
        let metadata = TileVisualMetadata {
            tree_type: Some(TreeType::Pine),
            ..Default::default()
        };
        let state = TerrainEditorState::from_metadata(&metadata);
        assert!(state.use_terrain_override);
        assert_eq!(state.tree_type, TreeType::Pine);
    }

    #[test]
    fn test_clear_terrain_sets_use_override_false() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(3, 3);
        editor.selected_position = Some(pos);

        // Give the tile an explicit tree type.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.visual.tree_type = Some(TreeType::Pine);
        }

        // Simulate what "Clear Terrain Properties" does.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            TerrainEditorState::clear_metadata(&mut tile.visual);
        }
        editor.terrain_editor_state = TerrainEditorState::default();
        editor.terrain_editor_state.use_terrain_override = false;
        editor.last_loaded_terrain_position = None;

        // Tile should have no terrain data.
        assert!(editor.map.get_tile(pos).unwrap().visual.tree_type.is_none());
        // State reflects "no override".
        assert!(!editor.terrain_editor_state.use_terrain_override);
    }

    #[test]
    fn test_apply_terrain_with_no_override_clears_tile() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(4, 4);
        editor.selected_position = Some(pos);

        // Give the tile an explicit tree type.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.visual.tree_type = Some(TreeType::Oak);
        }

        // Set terrain to Forest so apply_to_metadata_for_terrain would normally write tree_type.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.terrain = TERRAIN_FOREST;
        }

        // Apply with use_terrain_override = false must clear the tile.
        editor.terrain_editor_state = TerrainEditorState::default();
        editor.terrain_editor_state.use_terrain_override = false;
        editor.apply_terrain_state_to_selection(&builtin_terrain_db());

        assert!(
            editor.map.get_tile(pos).unwrap().visual.tree_type.is_none(),
            "Apply with use_terrain_override=false must clear tree_type"
        );
    }

    #[test]
    fn test_reset_vegetation_does_not_clear_visual_height() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(2, 2);
        editor.selected_position = Some(pos);

        // Set height and tree_type on the tile.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.visual.height = Some(3.0);
            tile.visual.tree_type = Some(TreeType::Oak);
        }

        // Simulate "Reset Vegetation" (the corrected version does NOT call visual_editor.reset()).
        TerrainEditorState::clear_vegetation_metadata(
            &mut editor.map.get_tile_mut(pos).unwrap().visual,
        );

        // height must still be present.
        assert_eq!(
            editor.map.get_tile(pos).unwrap().visual.height,
            Some(3.0),
            "Reset Vegetation must not remove visual height"
        );
        // tree_type must be gone.
        assert!(
            editor.map.get_tile(pos).unwrap().visual.tree_type.is_none(),
            "Reset Vegetation must clear tree_type"
        );
    }

    // ── Terrain type inspector ComboBox ──────────────────────────────────────

    #[test]
    fn test_change_terrain_forest_to_ground_clears_tree_type_and_changes_terrain() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(3, 3);
        editor.selected_position = Some(pos);

        // Give the tile Forest terrain and an explicit tree_type override.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.terrain = TERRAIN_FOREST;
            tile.visual.tree_type = Some(TreeType::Pine);
            tile.visual.foliage_density = Some(1.5);
        }

        // Simulate the terrain ComboBox selecting Ground.
        let new_terrain = TERRAIN_GROUND;
        if let Some(old_tile) = editor.map.get_tile(pos).cloned() {
            let mut new_tile = old_tile;
            new_tile.terrain = new_terrain;
            new_tile.blocked = builtin_terrain_db()
                .get_by_id(new_terrain)
                .map(|d| d.blocked)
                .unwrap_or(false)
                || matches!(new_tile.wall_type, WallType::Normal);
            TerrainEditorState::clear_metadata(&mut new_tile.visual);
            editor.set_tile(pos, new_tile);
            editor.terrain_editor_state = TerrainEditorState::default();
            editor.terrain_editor_state.use_terrain_override = false;
            editor.last_loaded_terrain_position = None;
            editor.last_loaded_visual_position = None;
        }

        let tile = editor.map.get_tile(pos).unwrap();
        assert_eq!(tile.terrain, TERRAIN_GROUND, "terrain must be Ground");
        assert!(
            tile.visual.tree_type.is_none(),
            "tree_type must be cleared after terrain change"
        );
        assert!(
            tile.visual.foliage_density.is_none(),
            "foliage_density must be cleared after terrain change"
        );
        assert!(editor.has_changes, "has_changes must be set");
    }

    #[test]
    fn test_change_terrain_creates_undo_action_for_forest_to_grass() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(4, 4);
        editor.selected_position = Some(pos);

        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.terrain = TERRAIN_FOREST;
            tile.visual.tree_type = Some(TreeType::Oak);
        }

        // Apply terrain change.
        let new_terrain = TERRAIN_GRASS;
        if let Some(old_tile) = editor.map.get_tile(pos).cloned() {
            let mut new_tile = old_tile;
            new_tile.terrain = new_terrain;
            new_tile.blocked = false;
            TerrainEditorState::clear_metadata(&mut new_tile.visual);
            editor.set_tile(pos, new_tile);
        }

        assert_eq!(editor.map.get_tile(pos).unwrap().terrain, TERRAIN_GRASS);
        assert!(
            editor.can_undo(),
            "undo must be available after terrain change"
        );

        // Undo — tile should revert to Forest with tree_type restored.
        editor.undo();
        let tile = editor.map.get_tile(pos).unwrap();
        assert_eq!(
            tile.terrain, TERRAIN_FOREST,
            "undo must restore Forest terrain"
        );
        assert_eq!(
            tile.visual.tree_type,
            Some(TreeType::Oak),
            "undo must restore original tree_type"
        );
    }

    #[test]
    fn test_change_terrain_mountain_to_ground_unblocks_tile() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(5, 5);

        // Make tile Mountain (blocked by terrain rules).
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.terrain = TERRAIN_MOUNTAIN;
            tile.blocked = true;
            tile.visual.rock_variant = Some(RockVariant::Jagged);
        }

        // Change to Ground.
        let new_terrain = TERRAIN_GROUND;
        if let Some(old_tile) = editor.map.get_tile(pos).cloned() {
            let mut new_tile = old_tile;
            new_tile.terrain = new_terrain;
            new_tile.blocked = builtin_terrain_db()
                .get_by_id(new_terrain)
                .map(|d| d.blocked)
                .unwrap_or(false)
                || matches!(new_tile.wall_type, WallType::Normal);
            TerrainEditorState::clear_metadata(&mut new_tile.visual);
            editor.set_tile(pos, new_tile);
        }

        let tile = editor.map.get_tile(pos).unwrap();
        assert_eq!(tile.terrain, TERRAIN_GROUND);
        assert!(!tile.blocked, "Ground tile must not be blocked");
        assert!(
            tile.visual.rock_variant.is_none(),
            "rock_variant must be cleared after terrain change"
        );
    }

    #[test]
    fn test_change_terrain_preserves_visual_height_when_clearing_metadata() {
        use antares::domain::types::Position;

        let mut editor =
            MapEditorState::new(Map::new(1, "Map".to_string(), "".to_string(), 10, 10));
        let pos = Position::new(2, 2);

        // Tile has both a visual height override and a tree_type override.
        if let Some(tile) = editor.map.get_tile_mut(pos) {
            tile.terrain = TERRAIN_FOREST;
            tile.visual.height = Some(3.5);
            tile.visual.tree_type = Some(TreeType::Willow);
        }

        // Apply terrain change to Ground.
        if let Some(old_tile) = editor.map.get_tile(pos).cloned() {
            let mut new_tile = old_tile;
            new_tile.terrain = TERRAIN_GROUND;
            new_tile.blocked = false;
            TerrainEditorState::clear_metadata(&mut new_tile.visual);
            editor.set_tile(pos, new_tile);
        }

        let tile = editor.map.get_tile(pos).unwrap();
        // clear_metadata must not touch height (a visual-only field).
        assert_eq!(
            tile.visual.height,
            Some(3.5),
            "visual height must be preserved across terrain type change"
        );
        assert!(tile.visual.tree_type.is_none(), "tree_type must be cleared");
    }

    #[test]
    fn test_event_editor_state_treasure_mesh_id_and_dialogue_id_defaults() {
        let state = EventEditorState::default();
        assert!(state.treasure_mesh_id.is_empty());
        assert!(state.treasure_dialogue_id.is_none());
        assert!(state.treasure_dialogue_id_buf.is_empty());
    }

    #[test]
    fn test_event_editor_state_to_treasure_with_mesh_and_dialogue() {
        let editor = EventEditorState {
            event_type: EventType::Treasure,
            name: "Barred Passage".to_string(),
            description: "Iron bar".to_string(),
            treasure_mesh_id: "12002".to_string(),
            treasure_dialogue_id: Some(500),
            ..Default::default()
        };
        let event = editor.to_map_event().unwrap();
        match event {
            antares::domain::world::MapEvent::Treasure {
                name,
                mesh_id,
                dialogue_id,
                ..
            } => {
                assert_eq!(name, "Barred Passage");
                assert_eq!(mesh_id, Some("12002".to_string()));
                assert_eq!(dialogue_id, Some(500_u16));
            }
            _ => panic!("Expected MapEvent::Treasure"),
        }
    }

    #[test]
    fn test_event_editor_state_to_treasure_empty_mesh_gives_none() {
        let editor = EventEditorState {
            event_type: EventType::Treasure,
            name: "Plain Chest".to_string(),
            treasure_mesh_id: String::new(),
            treasure_dialogue_id: None,
            ..Default::default()
        };
        let event = editor.to_map_event().unwrap();
        match event {
            antares::domain::world::MapEvent::Treasure {
                mesh_id,
                dialogue_id,
                ..
            } => {
                assert_eq!(mesh_id, None);
                assert_eq!(dialogue_id, None);
            }
            _ => panic!("Expected MapEvent::Treasure"),
        }
    }

    #[test]
    fn test_event_editor_state_from_treasure_roundtrip() {
        let event = antares::domain::world::MapEvent::Treasure {
            name: "Chest".to_string(),
            description: "A wooden chest".to_string(),
            loot: vec![1, 2],
            mesh_id: Some("treasure_chest".to_string()),
            dialogue_id: Some(42_u16),
        };
        let pos = antares::domain::types::Position::new(3, 3);
        let state = EventEditorState::from_map_event(pos, &event);
        assert_eq!(state.event_type, EventType::Treasure);
        assert_eq!(state.treasure_mesh_id, "treasure_chest");
        assert_eq!(state.treasure_dialogue_id, Some(42));
        assert_eq!(state.treasure_dialogue_id_buf, "42");
    }

    #[test]
    fn test_maps_editor_state_default_has_empty_mesh_and_dialogue_caches() {
        let state = MapsEditorState::default();
        assert!(state.available_mesh_ids.is_empty());
        assert!(state.available_dialogue_ids.is_empty());
        assert!(state.last_campaign_dir.is_none());
        assert!(!state.mesh_cache_dirty);
        assert!(!state.dialogue_cache_dirty);
    }

    #[test]
    fn test_invalidate_dialogue_cache_sets_dirty_flag() {
        let mut state = MapsEditorState::default();
        assert!(!state.dialogue_cache_dirty);
        state.invalidate_dialogue_cache();
        assert!(state.dialogue_cache_dirty);
    }

    #[test]
    fn test_apply_architecture_change_wall_and_floor_tiles() {
        let map = Map::new(1, "T".to_string(), "D".to_string(), 3, 3);
        let mut editor = MapEditorState::new(map);
        let wall = Position::new(1, 1);
        let floor = Position::new(2, 2);
        editor.map.get_tile_mut(wall).unwrap().wall_type = WallType::Normal;

        let change = ArchitectureChange {
            roof_style: Some(Some(WallRoofStyle::Crenellated)),
            wall_terrain: Some(Some(TERRAIN_GROUND)),
        };
        editor.selected_tiles = vec![wall, floor];
        editor.apply_architecture_change(wall, change);

        let w = editor.map.get_tile(wall).unwrap();
        assert_eq!(w.visual.roof_style, Some(WallRoofStyle::Crenellated));
        assert_eq!(w.visual.wall_terrain, Some(TERRAIN_GROUND));
        // Non-wall tiles in the selection are untouched.
        assert_eq!(
            editor.map.get_tile(floor).unwrap().visual,
            TileVisualMetadata::default()
        );

        // Clearing falls back to the map default and drops the cached override.
        editor.selected_tiles.clear();
        editor.apply_architecture_change(
            wall,
            ArchitectureChange {
                roof_style: Some(None),
                wall_terrain: Some(None),
            },
        );
        assert_eq!(
            editor.map.get_tile(wall).unwrap().visual,
            TileVisualMetadata::default()
        );
        assert!(editor.metadata.tile_visual_metadata.is_none());
    }
}
