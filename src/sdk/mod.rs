// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! SDK Foundation Module - Content management and validation for game campaigns
//!
//! This module provides unified content database access, cross-reference validation,
//! RON serialization helpers, and content templates for campaign creation tools.
//!
//! # Architecture Reference
//!
//! See `docs/explanation/sdk_implementation_plan.md` for implementation details.
//!
//! # Module Organization
//!
//! - `database`: Unified content database for all game content types
//! - `validation`: Cross-reference validation and balance checking
//! - `serialization`: RON format helpers and utilities
//! - `templates`: Pre-configured content templates for quick creation
//!
//! # Examples
//!
//! ```no_run
//! use antares::sdk::database::ContentDatabase;
//! use antares::sdk::validation::Validator;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // Load a campaign's content
//! let db = ContentDatabase::load_campaign("campaigns/my_campaign")?;
//!
//! // Validate all content and cross-references
//! let validator = Validator::new(&db);
//! let errors = validator.validate_all()?;
//!
//! if errors.is_empty() {
//!     println!("Campaign is valid!");
//! } else {
//!     for error in errors {
//!         eprintln!("Validation error: {}", error);
//!     }
//! }
//! # Ok(())
//! # }
//! ```

pub mod cache;
pub mod campaign_loader;
pub mod campaign_packager;
pub mod cli;
pub mod creature_validation;
pub mod database;
pub mod dialogue_editor;
pub mod error_formatter;
pub mod game_config;
pub mod map_editor;
pub mod name_generator;
pub mod normal_map;
pub mod quest_editor;
pub mod serialization;
pub mod templates;
pub mod tool_config;
pub mod validation;

// Re-export commonly used types
pub use cache::{CacheConfig, CacheStats, ContentCache, ValidationCache};
pub use campaign_loader::{
    Campaign, CampaignConfig, CampaignInfo, CampaignLoadError, CampaignLoader, ValidationReport,
};
pub use campaign_packager::{CampaignPackager, PackageError, PackageManifest};
pub use database::{ContentDatabase, ContentStats, DatabaseError};
pub use dialogue_editor::{
    analyze_dialogue, generate_dialogue_summary, validate_dialogue, DialogueStats,
    DialogueValidationError,
};
pub use error_formatter::{ErrorContext, ErrorFormatter, ProgressReporter};
pub use game_config::{
    AudioConfig, AudioManifest, CameraConfig, CameraMode, ControlsConfig, GameConfig,
    GameConfigError, GraphicsConfig, ShadowQuality,
};
pub use map_editor::{
    browse_items, browse_maps, browse_monsters, browse_spells, is_valid_item_id, is_valid_map_id,
    is_valid_monster_id, is_valid_spell_id, suggest_item_ids, suggest_map_ids, suggest_monster_ids,
    suggest_spell_ids, validate_map,
};
pub use name_generator::{NameGenerator, NameTheme};
pub use normal_map::{
    default_terrain_roughness_for_stem, generate_normal_roughness_map, NormalMapConfig,
    NormalMapError,
};
pub use quest_editor::{
    generate_quest_summary, get_quest_dependencies, validate_quest, QuestValidationError,
};
pub use serialization::{format_ron, merge_ron_data, validate_ron_syntax, SerializationError};
pub use templates::{basic_armor, basic_weapon, dungeon_map, town_map};
pub use tool_config::{DisplayConfig, EditorPreferences, PathConfig, ToolConfig, ValidationConfig};
pub use validation::{CampaignValidationError, Severity, Validator};
