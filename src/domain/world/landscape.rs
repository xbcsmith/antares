// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Landscape definition, placement, and mesh registry support.
//!
//! Landscape data represents static environmental decoration such as trees,
//! shrubs, brush, rocks, ground cover, and ruins. Unlike furniture, landscape
//! objects are usually non-interactable and are placed many times on outdoor
//! maps. Unlike [`TileVisualMetadata`](crate::domain::world::TileVisualMetadata),
//! landscape placements are authored objects that can share a tile and can use
//! imported mesh assets.
//!
//! # Examples
//!
//! ```
//! use antares::domain::types::Position;
//! use antares::domain::world::landscape::{
//!     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
//!     LandscapePlacement,
//! };
//!
//! let mut db = LandscapeDatabase::new();
//! db.add(LandscapeDefinition {
//!     id: 1,
//!     name: "Oak Tree".to_string(),
//!     category: LandscapeCategory::Tree,
//!     default_scale: 1.0,
//!     color_tint: None,
//!     flags: LandscapeFlags::default(),
//!     icon: Some("🌳".to_string()),
//!     tags: vec!["tree".to_string()],
//!     mesh_id: None,
//!     description: None,
//! })
//! .unwrap();
//!
//! let placement = LandscapePlacement::new(1, Position::new(4, 5));
//! assert_eq!(placement.landscape_id, 1);
//! assert!(db.has_definition(1));
//! ```

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::types::{
    LandscapeId, LandscapeMeshId, Position, LANDSCAPE_ID_MIN, LANDSCAPE_MESH_ID_MIN,
};
use crate::domain::visual::creature_database::{CreatureDatabase, CreatureDatabaseError};
use crate::domain::world::{Map, WallType};

/// Errors that can occur when working with landscape definitions and mesh registries.
///
/// # Examples
///
/// ```
/// use antares::domain::world::landscape::LandscapeDatabaseError;
///
/// let error = LandscapeDatabaseError::NotFound(42);
/// assert!(error.to_string().contains("Landscape ID 42"));
/// ```
#[derive(Error, Debug)]
pub enum LandscapeDatabaseError {
    /// File could not be read from disk.
    #[error("Failed to read landscape data file: {0}")]
    ReadError(#[from] std::io::Error),

    /// RON parsing failed.
    #[error("Failed to parse landscape RON data: {0}")]
    ParseError(#[from] ron::error::SpannedError),

    /// A definition with the given ID was not found.
    #[error("Landscape ID {0} not found in database")]
    NotFound(LandscapeId),

    /// An entry with the same ID already exists.
    #[error("Duplicate landscape ID {0} detected")]
    DuplicateId(LandscapeId),

    /// A landscape definition used the reserved zero ID.
    #[error("Landscape ID {id} is invalid; IDs must be >= {min}")]
    InvalidLandscapeId {
        /// Invalid landscape definition ID.
        id: LandscapeId,
        /// Minimum valid landscape definition ID.
        min: LandscapeId,
    },

    /// A landscape definition referenced a mesh ID outside the landscape mesh range.
    #[error("Landscape ID {landscape_id} references invalid landscape mesh ID {mesh_id}; mesh IDs must be >= {min}")]
    InvalidLandscapeMeshId {
        /// Landscape definition containing the invalid mesh reference.
        landscape_id: LandscapeId,
        /// Invalid mesh ID.
        mesh_id: LandscapeMeshId,
        /// Minimum valid landscape mesh ID.
        min: LandscapeMeshId,
    },

    /// A landscape definition referenced a mesh ID that is not registered.
    #[error("Landscape ID {landscape_id} references missing landscape mesh ID {mesh_id}")]
    MissingMeshReference {
        /// Landscape definition containing the bad reference.
        landscape_id: LandscapeId,
        /// Missing mesh ID.
        mesh_id: LandscapeMeshId,
    },

    /// A map placement referenced a landscape definition that does not exist.
    #[error("Landscape placement at ({x}, {y}) references missing landscape ID {landscape_id}")]
    MissingPlacementDefinition {
        /// Missing landscape definition ID.
        landscape_id: LandscapeId,
        /// Placement x coordinate.
        x: i32,
        /// Placement y coordinate.
        y: i32,
    },

    /// A map placement is outside the map bounds.
    #[error("Landscape placement for ID {landscape_id} at ({x}, {y}) is outside map bounds {width}x{height}")]
    PlacementOutOfBounds {
        /// Landscape definition ID used by the placement.
        landscape_id: LandscapeId,
        /// Placement x coordinate.
        x: i32,
        /// Placement y coordinate.
        y: i32,
        /// Map width.
        width: u32,
        /// Map height.
        height: u32,
    },

    /// A blocking landscape placement conflicts with movement-critical map content.
    #[error("Blocking landscape ID {landscape_id} at ({x}, {y}) conflicts with movement rules: {reason}")]
    BlockingPlacementConflict {
        /// Landscape definition ID used by the placement.
        landscape_id: LandscapeId,
        /// Placement x coordinate.
        x: i32,
        /// Placement y coordinate.
        y: i32,
        /// Human-readable conflict reason.
        reason: String,
    },

    /// Landscape mesh registry or one of its asset files failed to load.
    #[error("Failed to load landscape mesh registry: {0}")]
    MeshRegistryError(#[from] CreatureDatabaseError),
}

/// Broad palette grouping for reusable landscape definitions.
///
/// # Examples
///
/// ```
/// use antares::domain::world::landscape::LandscapeCategory;
///
/// let category = LandscapeCategory::Tree;
/// assert_eq!(category.name(), "Tree");
/// assert_eq!(category.default_icon(), "🌳");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum LandscapeCategory {
    /// Trees with trunks and canopies, such as oak, pine, palm, willow, or dead trees.
    #[default]
    Tree,
    /// Low woody plants, bushes, and hedges.
    Shrub,
    /// Dense brush or thickets.
    Brush,
    /// Boulders, rock clusters, crystals, and similar mineral props.
    Rock,
    /// Tall grass clumps or authored grass meshes.
    Grass,
    /// Non-blocking small ground-cover details such as flowers or moss.
    GroundCover,
    /// Broken columns, wall fragments, and outdoor ruins.
    Ruin,
    /// Campaign-specific landscape that does not fit a standard category.
    Custom,
}

impl LandscapeCategory {
    /// Returns all categories in the display order used by SDK controls.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeCategory;
    ///
    /// assert!(LandscapeCategory::all().contains(&LandscapeCategory::Tree));
    /// ```
    pub const fn all() -> &'static [LandscapeCategory] {
        &[
            LandscapeCategory::Tree,
            LandscapeCategory::Shrub,
            LandscapeCategory::Brush,
            LandscapeCategory::Rock,
            LandscapeCategory::Grass,
            LandscapeCategory::GroundCover,
            LandscapeCategory::Ruin,
            LandscapeCategory::Custom,
        ]
    }

    /// Returns the human-readable category name.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeCategory;
    ///
    /// assert_eq!(LandscapeCategory::GroundCover.name(), "Ground Cover");
    /// ```
    pub const fn name(self) -> &'static str {
        match self {
            LandscapeCategory::Tree => "Tree",
            LandscapeCategory::Shrub => "Shrub",
            LandscapeCategory::Brush => "Brush",
            LandscapeCategory::Rock => "Rock",
            LandscapeCategory::Grass => "Grass",
            LandscapeCategory::GroundCover => "Ground Cover",
            LandscapeCategory::Ruin => "Ruin",
            LandscapeCategory::Custom => "Custom",
        }
    }

    /// Returns the default icon used when a definition has no explicit icon.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeCategory;
    ///
    /// assert_eq!(LandscapeCategory::Rock.default_icon(), "🪨");
    /// ```
    pub const fn default_icon(self) -> &'static str {
        match self {
            LandscapeCategory::Tree => "🌳",
            LandscapeCategory::Shrub => "🌿",
            LandscapeCategory::Brush => "🌾",
            LandscapeCategory::Rock => "🪨",
            LandscapeCategory::Grass => "☘️",
            LandscapeCategory::GroundCover => "🌱",
            LandscapeCategory::Ruin => "🏛️",
            LandscapeCategory::Custom => "◇",
        }
    }
}

/// Default behavior flags for a landscape definition.
///
/// # Examples
///
/// ```
/// use antares::domain::world::landscape::LandscapeFlags;
///
/// let flags = LandscapeFlags { blocking: true };
/// assert!(flags.blocking);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LandscapeFlags {
    /// Whether the landscape object blocks party movement when map systems opt into collision.
    #[serde(default)]
    pub blocking: bool,
}

/// A reusable landscape template loaded from `data/landscape.ron`.
///
/// # Examples
///
/// ```
/// use antares::domain::world::landscape::{
///     LandscapeCategory, LandscapeDefinition, LandscapeFlags,
/// };
///
/// let oak = LandscapeDefinition {
///     id: 1,
///     name: "Oak Tree".to_string(),
///     category: LandscapeCategory::Tree,
///     default_scale: 1.0,
///     color_tint: None,
///     flags: LandscapeFlags { blocking: true },
///     icon: Some("🌳".to_string()),
///     tags: vec!["tree".to_string(), "oak".to_string()],
///     mesh_id: Some(11001),
///     description: Some("Imported oak tree mesh.".to_string()),
/// };
/// assert!(oak.has_custom_mesh());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LandscapeDefinition {
    /// Unique landscape definition identifier within a campaign.
    pub id: LandscapeId,
    /// Human-readable display name.
    pub name: String,
    /// Palette category used by the importer and map editor.
    pub category: LandscapeCategory,
    /// Default scale multiplier applied to placements without overrides.
    pub default_scale: f32,
    /// Optional default RGB tint applied multiplicatively to the mesh material.
    #[serde(default)]
    pub color_tint: Option<[f32; 3]>,
    /// Default behavior flags.
    #[serde(default)]
    pub flags: LandscapeFlags,
    /// Optional emoji/icon override for SDK palettes.
    #[serde(default)]
    pub icon: Option<String>,
    /// Free-form tags for SDK filtering.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional custom mesh from `landscape_mesh_registry.ron`.
    #[serde(default)]
    pub mesh_id: Option<LandscapeMeshId>,
    /// Optional flavor text displayed in editor previews.
    #[serde(default)]
    pub description: Option<String>,
}

impl LandscapeDefinition {
    /// Returns the icon shown in SDK palettes.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::{LandscapeCategory, LandscapeDefinition, LandscapeFlags};
    ///
    /// let def = LandscapeDefinition {
    ///     id: 1,
    ///     name: "Boulder".to_string(),
    ///     category: LandscapeCategory::Rock,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// };
    /// assert_eq!(def.display_icon(), "🪨");
    /// ```
    pub fn display_icon(&self) -> &str {
        self.icon
            .as_deref()
            .unwrap_or_else(|| self.category.default_icon())
    }

    /// Returns `true` when this definition references an imported mesh.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::{LandscapeCategory, LandscapeDefinition, LandscapeFlags};
    ///
    /// let def = LandscapeDefinition {
    ///     id: 1,
    ///     name: "Imported Oak".to_string(),
    ///     category: LandscapeCategory::Tree,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: Some(11001),
    ///     description: None,
    /// };
    /// assert!(def.has_custom_mesh());
    /// ```
    pub fn has_custom_mesh(&self) -> bool {
        self.mesh_id.is_some()
    }
}

/// A single authored landscape instance on a map.
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use antares::domain::world::landscape::LandscapePlacement;
///
/// let mut placement = LandscapePlacement::new(1, Position::new(4, 5));
/// placement.rotation_y = Some(90.0);
/// placement.scale = Some(1.25);
/// assert_eq!(placement.position, Position::new(4, 5));
/// assert_eq!(placement.effective_scale(1.0), 1.25);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LandscapePlacement {
    /// Reusable landscape definition to spawn.
    pub landscape_id: LandscapeId,
    /// Tile position of the placement.
    pub position: Position,
    /// Optional sub-tile X/Z offset from the tile center, in world units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f32; 2]>,
    /// Optional vertical offset from the ground plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_offset: Option<f32>,
    /// Optional rotation around the Y axis in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_y: Option<f32>,
    /// Optional scale override. When absent, the definition's default scale is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    /// Optional RGB tint override applied multiplicatively to the mesh material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_tint: Option<[f32; 3]>,
    /// Optional blocking override. When absent, the definition's flags are used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking: Option<bool>,
}

impl LandscapePlacement {
    /// Creates a placement with default transform overrides.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::landscape::LandscapePlacement;
    ///
    /// let placement = LandscapePlacement::new(1, Position::new(2, 3));
    /// assert_eq!(placement.landscape_id, 1);
    /// assert_eq!(placement.position, Position::new(2, 3));
    /// assert_eq!(placement.scale, None);
    /// ```
    pub fn new(landscape_id: LandscapeId, position: Position) -> Self {
        Self {
            landscape_id,
            position,
            offset: None,
            y_offset: None,
            rotation_y: None,
            scale: None,
            color_tint: None,
            blocking: None,
        }
    }

    /// Returns the effective scale for this placement.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::landscape::LandscapePlacement;
    ///
    /// let mut placement = LandscapePlacement::new(1, Position::new(0, 0));
    /// assert_eq!(placement.effective_scale(1.5), 1.5);
    /// placement.scale = Some(2.0);
    /// assert_eq!(placement.effective_scale(1.5), 2.0);
    /// ```
    pub fn effective_scale(&self, definition_scale: f32) -> f32 {
        self.scale.unwrap_or(definition_scale)
    }

    /// Returns the effective blocking flag for this placement.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::landscape::LandscapePlacement;
    ///
    /// let mut placement = LandscapePlacement::new(1, Position::new(0, 0));
    /// assert!(placement.effective_blocking(true));
    /// placement.blocking = Some(false);
    /// assert!(!placement.effective_blocking(true));
    /// ```
    pub fn effective_blocking(&self, definition_blocking: bool) -> bool {
        self.blocking.unwrap_or(definition_blocking)
    }
}

/// In-memory index of all [`LandscapeDefinition`] entries for a campaign.
///
/// # Examples
///
/// ```
/// use antares::domain::world::landscape::{
///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
/// };
///
/// let mut db = LandscapeDatabase::new();
/// db.add(LandscapeDefinition {
///     id: 1,
///     name: "Boulder".to_string(),
///     category: LandscapeCategory::Rock,
///     default_scale: 1.0,
///     color_tint: None,
///     flags: LandscapeFlags::default(),
///     icon: None,
///     tags: vec![],
///     mesh_id: None,
///     description: None,
/// }).unwrap();
/// assert!(db.has_definition(1));
/// ```
#[derive(Debug, Clone, Default)]
pub struct LandscapeDatabase {
    /// Definitions indexed by `LandscapeId` for O(1) lookup.
    items: HashMap<LandscapeId, LandscapeDefinition>,
}

crate::impl_ron_database!(
    LandscapeDatabase,
    entity: LandscapeDefinition,
    key: LandscapeId,
    error: LandscapeDatabaseError,
    field: items,
    id_of: |d: &LandscapeDefinition| d.id,
    dup_err: LandscapeDatabaseError::DuplicateId,
    read_err: LandscapeDatabaseError::ReadError,
    parse_err: LandscapeDatabaseError::ParseError,
    post_load: |db: &LandscapeDatabase| db.validate_definition_ids(),
);

impl LandscapeDatabase {
    fn validate_definition_ids(&self) -> Result<(), LandscapeDatabaseError> {
        for def in self.items.values() {
            if def.id < LANDSCAPE_ID_MIN {
                return Err(LandscapeDatabaseError::InvalidLandscapeId {
                    id: def.id,
                    min: LANDSCAPE_ID_MIN,
                });
            }
        }

        Ok(())
    }

    /// Creates an empty landscape database.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeDatabase;
    ///
    /// let db = LandscapeDatabase::new();
    /// assert!(db.is_empty());
    /// ```
    pub fn new() -> Self {
        Self {
            items: HashMap::new(),
        }
    }

    /// Adds a definition to the database.
    ///
    /// # Errors
    ///
    /// Returns [`LandscapeDatabaseError::DuplicateId`] if a definition with the
    /// same `id` already exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::{
    ///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
    /// };
    ///
    /// let mut db = LandscapeDatabase::new();
    /// let def = LandscapeDefinition {
    ///     id: 1,
    ///     name: "Oak Tree".to_string(),
    ///     category: LandscapeCategory::Tree,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// };
    /// assert!(db.add(def).is_ok());
    /// ```
    pub fn add(&mut self, def: LandscapeDefinition) -> Result<(), LandscapeDatabaseError> {
        if def.id < LANDSCAPE_ID_MIN {
            return Err(LandscapeDatabaseError::InvalidLandscapeId {
                id: def.id,
                min: LANDSCAPE_ID_MIN,
            });
        }
        if self.items.contains_key(&def.id) {
            return Err(LandscapeDatabaseError::DuplicateId(def.id));
        }
        self.items.insert(def.id, def);
        Ok(())
    }

    /// Returns a reference to the definition with the given ID, if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeDatabase;
    ///
    /// let db = LandscapeDatabase::new();
    /// assert!(db.get_by_id(1).is_none());
    /// ```
    pub fn get_by_id(&self, id: LandscapeId) -> Option<&LandscapeDefinition> {
        self.items.get(&id)
    }

    /// Returns the first definition whose `name` field matches case-sensitively.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::{
    ///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
    /// };
    ///
    /// let mut db = LandscapeDatabase::new();
    /// db.add(LandscapeDefinition {
    ///     id: 1,
    ///     name: "Brush Shrub".to_string(),
    ///     category: LandscapeCategory::Brush,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// }).unwrap();
    /// assert_eq!(db.get_by_name("Brush Shrub").unwrap().id, 1);
    /// ```
    pub fn get_by_name(&self, name: &str) -> Option<&LandscapeDefinition> {
        self.items.values().find(|d| d.name == name)
    }

    /// Returns all definitions belonging to the specified category.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::{
    ///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
    /// };
    ///
    /// let mut db = LandscapeDatabase::new();
    /// db.add(LandscapeDefinition {
    ///     id: 1,
    ///     name: "Pine Tree".to_string(),
    ///     category: LandscapeCategory::Tree,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// }).unwrap();
    /// assert_eq!(db.get_by_category(LandscapeCategory::Tree).len(), 1);
    /// ```
    pub fn get_by_category(&self, category: LandscapeCategory) -> Vec<&LandscapeDefinition> {
        self.items
            .values()
            .filter(|d| d.category == category)
            .collect()
    }

    /// Returns all definitions in the database.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeDatabase;
    ///
    /// let db = LandscapeDatabase::new();
    /// assert!(db.all_definitions().is_empty());
    /// ```
    pub fn all_definitions(&self) -> Vec<&LandscapeDefinition> {
        self.items.values().collect()
    }

    /// Returns the number of definitions in the database.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeDatabase;
    ///
    /// let db = LandscapeDatabase::new();
    /// assert_eq!(db.len(), 0);
    /// ```
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` if the database contains no definitions.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeDatabase;
    ///
    /// assert!(LandscapeDatabase::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Returns `true` if a definition with the given ID exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeDatabase;
    ///
    /// let db = LandscapeDatabase::new();
    /// assert!(!db.has_definition(1));
    /// ```
    pub fn has_definition(&self, id: LandscapeId) -> bool {
        self.items.contains_key(&id)
    }

    /// Validates every definition-to-mesh reference.
    ///
    /// # Errors
    ///
    /// Returns [`LandscapeDatabaseError::MissingMeshReference`] if a definition
    /// references a mesh that is not registered.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::{LandscapeDatabase, LandscapeMeshDatabase};
    ///
    /// let definitions = LandscapeDatabase::new();
    /// let meshes = LandscapeMeshDatabase::new();
    /// assert!(definitions.validate_mesh_references(&meshes).is_ok());
    /// ```
    pub fn validate_mesh_references(
        &self,
        meshes: &LandscapeMeshDatabase,
    ) -> Result<(), LandscapeDatabaseError> {
        for def in self.items.values() {
            if let Some(mesh_id) = def.mesh_id {
                if mesh_id < LANDSCAPE_MESH_ID_MIN {
                    return Err(LandscapeDatabaseError::InvalidLandscapeMeshId {
                        landscape_id: def.id,
                        mesh_id,
                        min: LANDSCAPE_MESH_ID_MIN,
                    });
                }

                if !meshes.has_mesh(mesh_id) {
                    return Err(LandscapeDatabaseError::MissingMeshReference {
                        landscape_id: def.id,
                        mesh_id,
                    });
                }
            }
        }

        Ok(())
    }

    /// Validates that all placements reference known definitions and are in bounds.
    ///
    /// # Errors
    ///
    /// Returns a landscape validation error for the first invalid placement.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::landscape::{
    ///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
    ///     LandscapePlacement,
    /// };
    ///
    /// let mut db = LandscapeDatabase::new();
    /// db.add(LandscapeDefinition {
    ///     id: 1,
    ///     name: "Oak".to_string(),
    ///     category: LandscapeCategory::Tree,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// }).unwrap();
    /// let placements = [LandscapePlacement::new(1, Position::new(1, 1))];
    /// assert!(db.validate_placements(&placements, 4, 4).is_ok());
    /// ```
    pub fn validate_placements(
        &self,
        placements: &[LandscapePlacement],
        width: u32,
        height: u32,
    ) -> Result<(), LandscapeDatabaseError> {
        for placement in placements {
            if !self.has_definition(placement.landscape_id) {
                return Err(LandscapeDatabaseError::MissingPlacementDefinition {
                    landscape_id: placement.landscape_id,
                    x: placement.position.x,
                    y: placement.position.y,
                });
            }

            if placement.position.x < 0
                || placement.position.y < 0
                || placement.position.x >= width as i32
                || placement.position.y >= height as i32
            {
                return Err(LandscapeDatabaseError::PlacementOutOfBounds {
                    landscape_id: placement.landscape_id,
                    x: placement.position.x,
                    y: placement.position.y,
                    width,
                    height,
                });
            }
        }

        Ok(())
    }

    /// Returns whether a position is blocked by an effective blocking landscape placement.
    ///
    /// A placement is considered blocking when its own `blocking` override is
    /// `Some(true)` or, when no override is present, its referenced definition's
    /// [`LandscapeFlags::blocking`] flag is true.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::landscape::{
    ///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
    ///     LandscapePlacement,
    /// };
    ///
    /// let mut db = LandscapeDatabase::new();
    /// db.add(LandscapeDefinition {
    ///     id: 1,
    ///     name: "Boulder".to_string(),
    ///     category: LandscapeCategory::Rock,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags { blocking: true },
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// }).unwrap();
    ///
    /// let placements = [LandscapePlacement::new(1, Position::new(2, 3))];
    /// assert!(db.is_position_blocked_by_landscape(&placements, Position::new(2, 3)));
    /// ```
    pub fn is_position_blocked_by_landscape(
        &self,
        placements: &[LandscapePlacement],
        position: Position,
    ) -> bool {
        placements.iter().any(|placement| {
            placement.position == position
                && self
                    .get_by_id(placement.landscape_id)
                    .is_some_and(|definition| {
                        placement.effective_blocking(definition.flags.blocking)
                    })
        })
    }

    /// Validates all landscape placements on a map, including movement conflicts.
    ///
    /// This extends [`Self::validate_placements`] with map-aware checks for
    /// blocking landscape placements that would hide or prevent access to map
    /// events, NPC placements, dropped items, wall tiles, or already-blocked tiles.
    ///
    /// # Errors
    ///
    /// Returns a landscape validation error for the first invalid placement or
    /// blocking movement conflict.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::types::Position;
    /// use antares::domain::world::{Map, landscape::{
    ///     LandscapeCategory, LandscapeDatabase, LandscapeDefinition, LandscapeFlags,
    ///     LandscapePlacement,
    /// }};
    ///
    /// let mut map = Map::new(1, "Forest".to_string(), "Test map".to_string(), 8, 8);
    /// map.landscape_placements.push(LandscapePlacement::new(1, Position::new(2, 2)));
    ///
    /// let mut db = LandscapeDatabase::new();
    /// db.add(LandscapeDefinition {
    ///     id: 1,
    ///     name: "Oak".to_string(),
    ///     category: LandscapeCategory::Tree,
    ///     default_scale: 1.0,
    ///     color_tint: None,
    ///     flags: LandscapeFlags::default(),
    ///     icon: None,
    ///     tags: vec![],
    ///     mesh_id: None,
    ///     description: None,
    /// }).unwrap();
    /// assert!(db.validate_map_placements(&map).is_ok());
    /// ```
    pub fn validate_map_placements(&self, map: &Map) -> Result<(), LandscapeDatabaseError> {
        self.validate_placements(&map.landscape_placements, map.width, map.height)?;

        for placement in &map.landscape_placements {
            let definition = self.get_by_id(placement.landscape_id).ok_or(
                LandscapeDatabaseError::MissingPlacementDefinition {
                    landscape_id: placement.landscape_id,
                    x: placement.position.x,
                    y: placement.position.y,
                },
            )?;

            if !placement.effective_blocking(definition.flags.blocking) {
                continue;
            }

            if let Some(tile) = map.get_tile(placement.position) {
                if tile.blocked || tile.wall_type != WallType::None {
                    return Err(Self::blocking_conflict(
                        placement,
                        "tile is already blocked or contains a wall",
                    ));
                }
            }

            if map.events.contains_key(&placement.position) {
                return Err(Self::blocking_conflict(
                    placement,
                    "tile contains a map event",
                ));
            }

            if map
                .npc_placements
                .iter()
                .any(|npc| npc.position == placement.position)
            {
                return Err(Self::blocking_conflict(
                    placement,
                    "tile contains an NPC placement",
                ));
            }

            if map
                .dropped_items
                .iter()
                .any(|item| item.position == placement.position)
            {
                return Err(Self::blocking_conflict(
                    placement,
                    "tile contains a dropped item",
                ));
            }
        }

        Ok(())
    }

    fn blocking_conflict(placement: &LandscapePlacement, reason: &str) -> LandscapeDatabaseError {
        LandscapeDatabaseError::BlockingPlacementConflict {
            landscape_id: placement.landscape_id,
            x: placement.position.x,
            y: placement.position.y,
            reason: reason.to_string(),
        }
    }
}

/// Database of custom landscape meshes loaded from `landscape_mesh_registry.ron`.
///
/// Landscape mesh assets reuse the same underlying
/// [`crate::domain::visual::CreatureDefinition`] format as creature, item, and
/// furniture mesh assets. This wrapper keeps landscape mesh concerns separate
/// while reusing the validated registry loader.
///
/// # Examples
///
/// ```
/// use antares::domain::world::landscape::LandscapeMeshDatabase;
///
/// let db = LandscapeMeshDatabase::new();
/// assert_eq!(db.count(), 0);
/// ```
#[derive(Debug, Clone, Default)]
pub struct LandscapeMeshDatabase {
    /// Wrapped creature-style registry database for landscape mesh assets.
    inner: CreatureDatabase,
}

impl LandscapeMeshDatabase {
    /// Creates a new, empty landscape mesh database.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// let db = LandscapeMeshDatabase::new();
    /// assert!(db.is_empty());
    /// ```
    pub fn new() -> Self {
        Self {
            inner: CreatureDatabase::new(),
        }
    }

    /// Loads a landscape mesh database from a registry RON file.
    ///
    /// The registry uses the same `CreatureReference` format as creature,
    /// item, and furniture mesh registries. Each entry points at a
    /// `CreatureDefinition` RON file under the campaign root.
    ///
    /// # Errors
    ///
    /// Returns an error if the registry file or any referenced mesh asset file
    /// cannot be read, parsed, or validated.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    /// use std::path::Path;
    ///
    /// let db = LandscapeMeshDatabase::load_from_registry(
    ///     Path::new("data/test_campaign/data/landscape_mesh_registry.ron"),
    ///     Path::new("data/test_campaign"),
    /// ).unwrap();
    /// assert!(db.has_mesh(11001));
    /// ```
    pub fn load_from_registry(
        registry_path: &Path,
        campaign_root: &Path,
    ) -> Result<Self, CreatureDatabaseError> {
        let inner = CreatureDatabase::load_from_registry(registry_path, campaign_root)?;
        Ok(Self { inner })
    }

    /// Returns the underlying creature-style mesh database.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// let db = LandscapeMeshDatabase::new();
    /// assert!(db.as_creature_database().is_empty());
    /// ```
    pub fn as_creature_database(&self) -> &CreatureDatabase {
        &self.inner
    }

    /// Returns `true` when no landscape mesh entries are loaded.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// assert!(LandscapeMeshDatabase::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Returns the number of registered landscape mesh entries.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// assert_eq!(LandscapeMeshDatabase::new().count(), 0);
    /// ```
    pub fn count(&self) -> usize {
        self.inner.count()
    }

    /// Returns `true` if a mesh with the given landscape mesh ID exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// assert!(!LandscapeMeshDatabase::new().has_mesh(11001));
    /// ```
    pub fn has_mesh(&self, id: LandscapeMeshId) -> bool {
        self.inner.has_creature(id)
    }

    /// Returns a registered mesh asset by landscape mesh ID.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// assert!(LandscapeMeshDatabase::new().get_mesh(11001).is_none());
    /// ```
    pub fn get_mesh(
        &self,
        id: LandscapeMeshId,
    ) -> Option<&crate::domain::visual::CreatureDefinition> {
        self.inner.get_creature(id)
    }

    /// Validates all registered landscape mesh assets.
    ///
    /// # Errors
    ///
    /// Returns a validation error if any referenced mesh asset is malformed.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// assert!(LandscapeMeshDatabase::new().validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), CreatureDatabaseError> {
        self.inner.validate()
    }

    /// Validates mesh texture paths and optional on-disk texture existence.
    ///
    /// Mesh texture paths must start with `assets/`. When `campaign_root` is
    /// provided, every texture path must also exist below that root.
    ///
    /// # Errors
    ///
    /// Returns a validation error for the first invalid texture path.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::world::landscape::LandscapeMeshDatabase;
    ///
    /// let db = LandscapeMeshDatabase::new();
    /// assert!(db.validate_texture_paths(None).is_ok());
    /// ```
    pub fn validate_texture_paths(
        &self,
        campaign_root: Option<&Path>,
    ) -> Result<(), CreatureDatabaseError> {
        for creature in self.inner.all_creatures() {
            for mesh in &creature.meshes {
                if let Some(texture_path) = &mesh.texture_path {
                    let mesh_name = mesh.name.as_deref().unwrap_or("<unnamed>");
                    if !texture_path.starts_with("assets/") {
                        return Err(CreatureDatabaseError::ValidationError(
                            creature.id,
                            format!(
                                "Landscape mesh '{}' (ID {}, part '{}') texture path '{}' must start with 'assets/'",
                                creature.name, creature.id, mesh_name, texture_path
                            ),
                        ));
                    }

                    // Reject `..` traversal even when the path is under
                    // `assets/`, e.g. "assets/../../secret.png": a parent-dir
                    // component would escape the campaign root when joined.
                    if Path::new(texture_path)
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                    {
                        return Err(CreatureDatabaseError::ValidationError(
                            creature.id,
                            format!(
                                "Landscape mesh '{}' (ID {}, part '{}') texture path '{}' must not contain '..'",
                                creature.name, creature.id, mesh_name, texture_path
                            ),
                        ));
                    }

                    if let Some(root) = campaign_root {
                        let absolute = root.join(texture_path);
                        if !absolute.exists() {
                            return Err(CreatureDatabaseError::ValidationError(
                                creature.id,
                                format!(
                                    "Landscape mesh '{}' (ID {}, part '{}') texture '{}' does not exist under campaign root '{}'",
                                    creature.name,
                                    creature.id,
                                    mesh_name,
                                    texture_path,
                                    root.display()
                                ),
                            ));
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::visual::{
        AlphaMode, CreatureDefinition, CreatureReference, MaterialDefinition, MeshDefinition,
        MeshTransform,
    };
    use std::fs;
    use tempfile::TempDir;

    fn make_definition(id: LandscapeId, name: &str) -> LandscapeDefinition {
        LandscapeDefinition {
            id,
            name: name.to_string(),
            category: LandscapeCategory::Tree,
            default_scale: 1.0,
            color_tint: None,
            flags: LandscapeFlags::default(),
            icon: None,
            tags: vec![],
            mesh_id: None,
            description: None,
        }
    }

    fn write_mesh_registry_fixture(
        root: &std::path::Path,
        texture_path: &str,
    ) -> std::path::PathBuf {
        let mesh_dir = root.join("assets/meshes/landscape");
        fs::create_dir_all(&mesh_dir).unwrap();
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let mesh = MeshDefinition {
            name: Some("leaf_card".to_string()),
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
            uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: Some(MaterialDefinition {
                base_color: [1.0, 1.0, 1.0, 1.0],
                metallic: 0.0,
                roughness: 0.8,
                emissive: None,
                alpha_mode: AlphaMode::Mask,
                ..Default::default()
            }),
            texture_path: Some(texture_path.to_string()),
        };
        let creature = CreatureDefinition {
            id: 11042,
            name: "Fixture Landscape Mesh".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        let mesh_path = mesh_dir.join("fixture.ron");
        fs::write(
            &mesh_path,
            ron::ser::to_string_pretty(&creature, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let registry = vec![CreatureReference {
            id: 11042,
            name: "Fixture Landscape Mesh".to_string(),
            filepath: "assets/meshes/landscape/fixture.ron".to_string(),
        }];
        let registry_path = data_dir.join("landscape_mesh_registry.ron");
        fs::write(
            &registry_path,
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();
        registry_path
    }

    #[test]
    fn test_landscape_category_names_and_icons() {
        assert_eq!(LandscapeCategory::Tree.name(), "Tree");
        assert_eq!(LandscapeCategory::GroundCover.name(), "Ground Cover");
        assert_eq!(LandscapeCategory::Rock.default_icon(), "🪨");
        assert!(LandscapeCategory::all().contains(&LandscapeCategory::Custom));
    }

    #[test]
    fn test_landscape_category_ron_roundtrip_all_variants() {
        for category in LandscapeCategory::all() {
            let ron = ron::to_string(category).unwrap();
            let roundtrip: LandscapeCategory = ron::from_str(&ron).unwrap();
            assert_eq!(
                roundtrip, *category,
                "category {category:?} must round-trip"
            );
        }
    }

    #[test]
    fn test_landscape_category_and_flags_defaults() {
        assert_eq!(LandscapeCategory::default(), LandscapeCategory::Tree);
        assert_eq!(
            LandscapeFlags::default(),
            LandscapeFlags { blocking: false }
        );
    }

    #[test]
    fn test_landscape_definition_display_icon_override() {
        let def = LandscapeDefinition {
            icon: Some("🌴".to_string()),
            ..make_definition(1, "Palm")
        };

        assert_eq!(def.display_icon(), "🌴");
    }

    #[test]
    fn test_landscape_definition_display_icon_fallback() {
        let def = LandscapeDefinition {
            category: LandscapeCategory::Brush,
            ..make_definition(1, "Brush")
        };

        assert_eq!(def.display_icon(), LandscapeCategory::Brush.default_icon());
    }

    #[test]
    fn test_landscape_definition_has_custom_mesh() {
        let def = LandscapeDefinition {
            mesh_id: Some(11001),
            ..make_definition(1, "Oak")
        };

        assert!(def.has_custom_mesh());
    }

    #[test]
    fn test_landscape_placement_defaults() {
        let placement = LandscapePlacement::new(1, Position::new(3, 4));

        assert_eq!(placement.landscape_id, 1);
        assert_eq!(placement.position, Position::new(3, 4));
        assert_eq!(placement.effective_scale(1.25), 1.25);
        assert!(!placement.effective_blocking(false));
    }

    #[test]
    fn test_landscape_placement_overrides() {
        let mut placement = LandscapePlacement::new(1, Position::new(3, 4));
        placement.scale = Some(2.0);
        placement.blocking = Some(false);

        assert_eq!(placement.effective_scale(1.25), 2.0);
        assert!(!placement.effective_blocking(true));
    }

    #[test]
    fn test_landscape_database_add_and_lookup() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Oak")).unwrap();

        assert_eq!(db.len(), 1);
        assert!(db.has_definition(1));
        assert!(db.get_by_id(1).is_some());
        assert!(db.get_by_name("Oak").is_some());
        assert_eq!(db.get_by_category(LandscapeCategory::Tree).len(), 1);
    }

    #[test]
    fn test_landscape_database_rejects_duplicate_id() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Oak")).unwrap();

        assert!(matches!(
            db.add(make_definition(1, "Pine")),
            Err(LandscapeDatabaseError::DuplicateId(1))
        ));
    }

    #[test]
    fn test_landscape_database_rejects_zero_id() {
        let mut db = LandscapeDatabase::new();

        assert!(matches!(
            db.add(make_definition(0, "Invalid Oak")),
            Err(LandscapeDatabaseError::InvalidLandscapeId {
                id: 0,
                min: LANDSCAPE_ID_MIN
            })
        ));
    }

    #[test]
    fn test_landscape_database_load_from_string_rejects_zero_id() {
        let ron = r#"[
            (
                id: 0,
                name: "Invalid Oak",
                category: Tree,
                default_scale: 1.0,
            ),
        ]"#;

        assert!(matches!(
            LandscapeDatabase::load_from_string(ron),
            Err(LandscapeDatabaseError::InvalidLandscapeId {
                id: 0,
                min: LANDSCAPE_ID_MIN
            })
        ));
    }

    #[test]
    fn test_landscape_database_load_from_string() {
        let ron = r#"[
            (
                id: 1,
                name: "Oak Tree",
                category: Tree,
                default_scale: 1.0,
                color_tint: None,
                flags: (blocking: false),
                icon: Some("🌳"),
                tags: ["tree"],
                mesh_id: None,
                description: None,
            ),
        ]"#;

        let db = LandscapeDatabase::load_from_string(ron).unwrap();
        assert!(db.has_definition(1));
    }

    #[test]
    fn test_landscape_definition_minimal_ron_defaults_optional_fields() {
        let ron = r#"[
            (
                id: 1,
                name: "Minimal Brush",
                category: Brush,
                default_scale: 1.0,
            ),
        ]"#;

        let db = LandscapeDatabase::load_from_string(ron).unwrap();
        let def = db.get_by_id(1).unwrap();

        assert_eq!(def.color_tint, None);
        assert_eq!(def.flags, LandscapeFlags::default());
        assert_eq!(def.icon, None);
        assert!(def.tags.is_empty());
        assert_eq!(def.mesh_id, None);
        assert_eq!(def.description, None);
    }

    #[test]
    fn test_landscape_definition_ron_roundtrip_preserves_all_fields() {
        let definition = LandscapeDefinition {
            id: 7,
            name: "Crystal Ruin".to_string(),
            category: LandscapeCategory::Ruin,
            default_scale: 1.35,
            color_tint: Some([0.7, 0.8, 1.0]),
            flags: LandscapeFlags { blocking: true },
            icon: Some("🏛️".to_string()),
            tags: vec!["ruin".to_string(), "crystal".to_string()],
            mesh_id: Some(11077),
            description: Some("A luminous ruin fragment.".to_string()),
        };

        let ron = ron::to_string(&definition).unwrap();
        let roundtrip: LandscapeDefinition = ron::from_str(&ron).unwrap();

        assert_eq!(roundtrip, definition);
    }

    #[test]
    fn test_landscape_placement_ron_roundtrip() {
        let placement = LandscapePlacement {
            landscape_id: 1,
            position: Position::new(2, 3),
            offset: Some([0.1, -0.2]),
            y_offset: Some(0.05),
            rotation_y: Some(45.0),
            scale: Some(1.2),
            color_tint: Some([0.8, 0.9, 1.0]),
            blocking: Some(true),
        };

        let ron = ron::to_string(&placement).unwrap();
        let roundtrip: LandscapePlacement = ron::from_str(&ron).unwrap();
        assert_eq!(roundtrip, placement);
    }

    #[test]
    fn test_validate_placements_rejects_missing_definition() {
        let db = LandscapeDatabase::new();
        let placements = [LandscapePlacement::new(99, Position::new(1, 1))];

        assert!(matches!(
            db.validate_placements(&placements, 10, 10),
            Err(LandscapeDatabaseError::MissingPlacementDefinition { .. })
        ));
    }

    #[test]
    fn test_validate_placements_rejects_out_of_bounds() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Oak")).unwrap();
        let placements = [LandscapePlacement::new(1, Position::new(10, 1))];

        assert!(matches!(
            db.validate_placements(&placements, 10, 10),
            Err(LandscapeDatabaseError::PlacementOutOfBounds { .. })
        ));
    }

    #[test]
    fn test_validate_placements_rejects_negative_x() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Oak")).unwrap();
        let placements = [LandscapePlacement::new(1, Position::new(-1, 0))];

        assert!(matches!(
            db.validate_placements(&placements, 10, 10),
            Err(LandscapeDatabaseError::PlacementOutOfBounds { x: -1, y: 0, .. })
        ));
    }

    #[test]
    fn test_validate_placements_rejects_negative_y() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Oak")).unwrap();
        let placements = [LandscapePlacement::new(1, Position::new(0, -1))];

        assert!(matches!(
            db.validate_placements(&placements, 10, 10),
            Err(LandscapeDatabaseError::PlacementOutOfBounds { x: 0, y: -1, .. })
        ));
    }

    #[test]
    fn test_validate_mesh_references_rejects_mesh_id_below_landscape_range() {
        let mut db = LandscapeDatabase::new();
        db.add(LandscapeDefinition {
            mesh_id: Some(LANDSCAPE_MESH_ID_MIN - 1),
            ..make_definition(1, "Oak")
        })
        .unwrap();
        let meshes = LandscapeMeshDatabase::new();

        assert!(matches!(
            db.validate_mesh_references(&meshes),
            Err(LandscapeDatabaseError::InvalidLandscapeMeshId {
                landscape_id: 1,
                mesh_id,
                min: LANDSCAPE_MESH_ID_MIN,
            }) if mesh_id == LANDSCAPE_MESH_ID_MIN - 1
        ));
    }

    #[test]
    fn test_validate_mesh_references_rejects_missing_mesh() {
        let mut db = LandscapeDatabase::new();
        db.add(LandscapeDefinition {
            mesh_id: Some(11001),
            ..make_definition(1, "Oak")
        })
        .unwrap();
        let meshes = LandscapeMeshDatabase::new();

        assert!(matches!(
            db.validate_mesh_references(&meshes),
            Err(LandscapeDatabaseError::MissingMeshReference {
                landscape_id: 1,
                mesh_id: 11001
            })
        ));
    }

    #[test]
    fn test_is_position_blocked_by_landscape_respects_definition_and_override() {
        let mut db = LandscapeDatabase::new();
        db.add(LandscapeDefinition {
            flags: LandscapeFlags { blocking: true },
            ..make_definition(1, "Blocking Oak")
        })
        .unwrap();
        let mut placement = LandscapePlacement::new(1, Position::new(2, 2));

        assert!(db.is_position_blocked_by_landscape(&[placement.clone()], Position::new(2, 2)));

        placement.blocking = Some(false);
        assert!(!db.is_position_blocked_by_landscape(&[placement], Position::new(2, 2)));
    }

    fn blocking_landscape_database() -> LandscapeDatabase {
        let mut db = LandscapeDatabase::new();
        db.add(LandscapeDefinition {
            flags: LandscapeFlags { blocking: true },
            ..make_definition(1, "Blocking Oak")
        })
        .unwrap();
        db
    }

    #[test]
    fn test_validate_map_placements_rejects_blocking_event_conflict() {
        let db = blocking_landscape_database();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        map.events.insert(
            Position::new(1, 1),
            crate::domain::world::MapEvent::Sign {
                name: "Sign".to_string(),
                description: String::new(),
                text: "Read me".to_string(),
                time_condition: None,
                facing: None,
                mesh_id: None,
                dialogue_id: None,
            },
        );
        map.landscape_placements
            .push(LandscapePlacement::new(1, Position::new(1, 1)));

        assert!(matches!(
            db.validate_map_placements(&map),
            Err(LandscapeDatabaseError::BlockingPlacementConflict { .. })
        ));
    }

    #[test]
    fn test_validate_map_placements_rejects_blocking_wall_tile_conflict() {
        let db = blocking_landscape_database();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        let position = Position::new(1, 1);
        let tile = map.get_tile_mut(position).unwrap();
        tile.wall_type = WallType::Normal;
        tile.blocked = false;
        map.landscape_placements
            .push(LandscapePlacement::new(1, position));

        let error = db.validate_map_placements(&map).unwrap_err().to_string();

        assert!(error.contains("tile is already blocked or contains a wall"));
    }

    #[test]
    fn test_validate_map_placements_rejects_blocking_blocked_tile_conflict() {
        let db = blocking_landscape_database();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        let position = Position::new(1, 1);
        let tile = map.get_tile_mut(position).unwrap();
        tile.wall_type = WallType::None;
        tile.blocked = true;
        map.landscape_placements
            .push(LandscapePlacement::new(1, position));

        let error = db.validate_map_placements(&map).unwrap_err().to_string();

        assert!(error.contains("tile is already blocked or contains a wall"));
    }

    #[test]
    fn test_validate_map_placements_rejects_blocking_npc_conflict() {
        let db = blocking_landscape_database();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        let position = Position::new(1, 1);
        map.npc_placements
            .push(crate::domain::world::NpcPlacement::new("guard", position));
        map.landscape_placements
            .push(LandscapePlacement::new(1, position));

        let error = db.validate_map_placements(&map).unwrap_err().to_string();

        assert!(error.contains("tile contains an NPC placement"));
    }

    #[test]
    fn test_validate_map_placements_rejects_blocking_dropped_item_conflict() {
        let db = blocking_landscape_database();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        let position = Position::new(1, 1);
        map.dropped_items.push(crate::domain::world::DroppedItem {
            item_id: 1,
            charges: 0,
            position,
            map_id: map.id,
        });
        map.landscape_placements
            .push(LandscapePlacement::new(1, position));

        let error = db.validate_map_placements(&map).unwrap_err().to_string();

        assert!(error.contains("tile contains a dropped item"));
    }

    #[test]
    fn test_validate_map_placements_allows_non_blocking_event_overlap() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Nonblocking Brush")).unwrap();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        map.events.insert(
            Position::new(1, 1),
            crate::domain::world::MapEvent::Sign {
                name: "Sign".to_string(),
                description: String::new(),
                text: "Read me".to_string(),
                time_condition: None,
                facing: None,
                mesh_id: None,
                dialogue_id: None,
            },
        );
        map.landscape_placements
            .push(LandscapePlacement::new(1, Position::new(1, 1)));

        db.validate_map_placements(&map).unwrap();
    }

    #[test]
    fn test_validate_map_placements_allows_multiple_non_blocking_placements_on_same_tile() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Nonblocking Brush")).unwrap();
        db.add(make_definition(2, "Nonblocking Grass")).unwrap();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        map.landscape_placements
            .push(LandscapePlacement::new(1, Position::new(1, 1)));
        map.landscape_placements
            .push(LandscapePlacement::new(2, Position::new(1, 1)));

        db.validate_map_placements(&map).unwrap();
    }

    #[test]
    fn test_validate_map_placements_respects_blocking_override_true() {
        let mut db = LandscapeDatabase::new();
        db.add(make_definition(1, "Nonblocking Brush")).unwrap();
        let mut map = Map::new(1, "Map".to_string(), "Desc".to_string(), 4, 4);
        map.events.insert(
            Position::new(1, 1),
            crate::domain::world::MapEvent::Sign {
                name: "Sign".to_string(),
                description: String::new(),
                text: "Read me".to_string(),
                time_condition: None,
                facing: None,
                mesh_id: None,
                dialogue_id: None,
            },
        );

        let mut placement = LandscapePlacement::new(1, Position::new(1, 1));
        placement.blocking = Some(true);
        map.landscape_placements.push(placement);

        let error = db.validate_map_placements(&map).unwrap_err().to_string();

        assert!(error.contains("tile contains a map event"));
    }

    #[test]
    fn test_validate_texture_paths_rejects_non_assets_prefix_with_context() {
        let temp = TempDir::new().unwrap();
        let registry_path = write_mesh_registry_fixture(temp.path(), "textures/trees/leaf.png");
        let db = LandscapeMeshDatabase::load_from_registry(&registry_path, temp.path()).unwrap();

        let error = db.validate_texture_paths(None).unwrap_err().to_string();

        assert!(error.contains("Fixture Landscape Mesh"));
        assert!(error.contains("leaf_card"));
        assert!(error.contains("textures/trees/leaf.png"));
        assert!(error.contains("assets/"));
    }

    #[test]
    fn test_validate_texture_paths_reports_missing_texture_with_context() {
        let temp = TempDir::new().unwrap();
        let registry_path =
            write_mesh_registry_fixture(temp.path(), "assets/textures/trees/missing.png");
        let db = LandscapeMeshDatabase::load_from_registry(&registry_path, temp.path()).unwrap();

        let error = db
            .validate_texture_paths(Some(temp.path()))
            .unwrap_err()
            .to_string();

        assert!(error.contains("Fixture Landscape Mesh"));
        assert!(error.contains("leaf_card"));
        assert!(error.contains("assets/textures/trees/missing.png"));
        assert!(error.contains(&temp.path().display().to_string()));
    }

    #[test]
    fn test_validate_texture_paths_rejects_parent_traversal() {
        // A texture path that starts with `assets/` but embeds `..` would
        // escape the campaign root when joined; it must be rejected.
        let temp = TempDir::new().unwrap();
        let registry_path = write_mesh_registry_fixture(temp.path(), "assets/../../secret.png");
        let db = LandscapeMeshDatabase::load_from_registry(&registry_path, temp.path()).unwrap();

        // Validate without campaign_root so the `..` check fires before any
        // exists() check.
        let error = db.validate_texture_paths(None).unwrap_err().to_string();

        assert!(error.contains("Fixture Landscape Mesh"));
        assert!(error.contains("leaf_card"));
        assert!(error.contains("assets/../../secret.png"));
        assert!(
            error.contains(".."),
            "expected '..' rejection message, got: {error}"
        );
    }

    #[test]
    fn test_validate_texture_paths_accepts_valid_assets_texture() {
        let temp = TempDir::new().unwrap();
        let texture_path = temp.path().join("assets/textures/trees/leaf.png");
        fs::create_dir_all(texture_path.parent().unwrap()).unwrap();
        fs::write(&texture_path, b"fake png bytes").unwrap();
        let registry_path =
            write_mesh_registry_fixture(temp.path(), "assets/textures/trees/leaf.png");
        let db = LandscapeMeshDatabase::load_from_registry(&registry_path, temp.path()).unwrap();

        db.validate_texture_paths(Some(temp.path())).unwrap();
    }

    #[test]
    fn test_test_campaign_landscape_mesh_fixture_integrity() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/test_campaign");
        let registry_path = root.join("data/landscape_mesh_registry.ron");
        let db = LandscapeMeshDatabase::load_from_registry(&registry_path, &root).unwrap();

        assert_eq!(db.count(), 6);
        db.validate_texture_paths(Some(&root)).unwrap();

        let mut mesh_count = 0;
        for creature in db.as_creature_database().all_creatures() {
            // GLB-only entries have no inline meshes — skip inline mesh checks for them
            if creature.glb_path.is_some() {
                continue;
            }
            assert!(
                !creature.meshes.is_empty(),
                "{} has no meshes",
                creature.name
            );
            for mesh in &creature.meshes {
                mesh_count += 1;
                assert!(
                    !mesh.vertices.is_empty(),
                    "{} has no vertices",
                    creature.name
                );
                assert!(!mesh.indices.is_empty(), "{} has no indices", creature.name);
                if let Some(normals) = &mesh.normals {
                    assert_eq!(normals.len(), mesh.vertices.len());
                }
                if let Some(uvs) = &mesh.uvs {
                    assert_eq!(uvs.len(), mesh.vertices.len());
                }
                assert!(mesh.material.is_some(), "{} has no material", creature.name);
                let texture_path = mesh
                    .texture_path
                    .as_deref()
                    .expect("landscape fixture texture");
                assert!(texture_path.starts_with("assets/"));
                assert!(
                    root.join(texture_path).exists(),
                    "missing texture {texture_path}"
                );
                if texture_path.contains("foliage_") {
                    assert_eq!(
                        mesh.material.as_ref().unwrap().alpha_mode,
                        AlphaMode::Mask,
                        "foliage texture {texture_path} should use alpha masking"
                    );
                }
            }
        }
        assert!(mesh_count >= 5);
    }
}
