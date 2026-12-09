// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Game Configuration Module
//!
//! This module provides configuration structures for game engine settings,
//! allowing campaigns to customize graphics, audio, controls, and camera behavior.
//!
//! # Overview
//!
//! The configuration system uses a hierarchical structure with `GameConfig` as the root,
//! containing specialized configuration for different subsystems:
//!
//! - `GraphicsConfig`: Resolution, fullscreen, MSAA, shadows
//! - `AudioConfig`: Volume levels and audio enable/disable
//! - `ControlsConfig`: Key bindings and input settings
//! - `CameraConfig`: Camera mode, FOV, clipping planes, lighting
//! - `GameLogConfig`: In-game log panel visibility, toggle key, sizing, opacity,
//!   and default category filters
//!
//! # Usage
//!
//! ```no_run
//! use antares::sdk::game_config::GameConfig;
//! use std::path::Path;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // Load configuration from file, falling back to defaults
//! let config = GameConfig::load_or_default(Path::new("data/test_campaign/config.ron"))?;
//!
//! // Use default configuration
//! let default_config = GameConfig::default();
//!
//! // Validate configuration
//! config.validate()?;
//! # Ok(())
//! # }
//! ```
//!
//! # Data Format
//!
//! Configuration files use RON (Rusty Object Notation) format. Example:
//!
//! ```ron
//! (
//!     graphics: (
//!         resolution: (1280, 720),
//!         fullscreen: false,
//!         vsync: true,
//!         msaa_samples: 4,
//!         shadow_quality: Medium,
//!     ),
//!     audio: (
//!         master_volume: 0.8,
//!         music_volume: 0.6,
//!         sfx_volume: 1.0,
//!         ambient_volume: 0.5,
//!         enable_audio: true,
//!     ),
//!     controls: (
//!         move_forward: ["W", "ArrowUp"],
//!         move_back: ["S", "ArrowDown"],
//!         turn_left: ["A", "ArrowLeft"],
//!         turn_right: ["D", "ArrowRight"],
//!         interact: ["Space", "E"],
//!         menu: ["Escape"],
//!         automap: ["M"],
//!         movement_cooldown: 0.2,
//!     ),
//!     camera: (
//!         mode: FirstPerson,
//!         eye_height: 0.6,
//!         fov: 70.0,
//!         near_clip: 0.1,
//!         far_clip: 1000.0,
//!         smooth_rotation: false,
//!         rotation_speed: 180.0,
//!         light_height: 5.0,
//!         light_intensity: 2000000.0,
//!         light_range: 60.0,
//!         shadows_enabled: true,
//!     ),
//!     game_log: (
//!         max_entries: 200,
//!         visible_by_default: true,
//!         toggle_key: "L",
//!         show_timestamps: false,
//!         panel_width_px: 300.0,
//!         panel_height_px: 200.0,
//!         panel_opacity: 0.88,
//!         default_enabled_categories: ["Combat", "Dialogue", "Item", "Exploration", "System"],
//!     ),
//! )
//! ```

use crate::domain::campaign::LevelUpMode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use thiserror::Error;

/// Game configuration error types
#[derive(Error, Debug)]
pub enum GameConfigError {
    /// Failed to read configuration file
    #[error("Failed to read config file: {0}")]
    ReadError(String),

    /// Failed to parse RON configuration
    #[error("Failed to parse config file: {0}")]
    ParseError(String),

    /// Configuration validation failed
    #[error("Configuration validation failed: {0}")]
    ValidationError(String),
}

/// Root game configuration structure
///
/// Contains all configuration subsystems for the game engine.
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::{FontConfig, GameConfig};
///
/// let config = GameConfig::default();
/// assert_eq!(config.graphics.resolution, (1280, 720));
/// assert_eq!(config.audio.master_volume, 0.8);
/// assert_eq!(config.rest.full_rest_hours, 12);
/// assert_eq!(config.game_log.max_entries, 200);
/// assert_eq!(config.time.movement_step_seconds, 30);
/// assert_eq!(config.leveling.base_xp, 1000);
/// assert_eq!(config.fonts, FontConfig::default());
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct GameConfig {
    /// Graphics and rendering configuration
    pub graphics: GraphicsConfig,

    /// Audio configuration
    pub audio: AudioConfig,

    /// Input controls configuration
    pub controls: ControlsConfig,

    /// Camera configuration
    pub camera: CameraConfig,

    /// Rest system configuration
    #[serde(default)]
    pub rest: RestConfig,

    /// Game log panel configuration
    #[serde(default)]
    pub game_log: GameLogConfig,

    /// Time advancement configuration
    #[serde(default)]
    pub time: TimeConfig,

    /// Leveling and XP curve configuration
    #[serde(default)]
    pub leveling: LevelingConfig,

    /// Custom font configuration for campaign-scoped font paths.
    ///
    /// Both fields default to `None`; omitting this section preserves the
    /// default Bevy engine font for all UI elements.
    #[serde(default)]
    pub fonts: FontConfig,
}

impl GameConfig {
    /// Load configuration from a RON file, or return default if file doesn't exist
    ///
    /// # Arguments
    ///
    /// * `path` - Path to the config.ron file
    ///
    /// # Returns
    ///
    /// Returns the loaded configuration, or default configuration with a warning if file not found
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ReadError` if file exists but cannot be read
    /// Returns `GameConfigError::ParseError` if file content is invalid RON
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use antares::sdk::game_config::GameConfig;
    /// use std::path::Path;
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let config = GameConfig::load_or_default(Path::new("data/test_campaign/config.ron"))?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn load_or_default(path: &Path) -> Result<Self, GameConfigError> {
        if !path.exists() {
            tracing::warn!(
                "Config file not found at {:?}, using default configuration",
                path
            );
            return Ok(Self::default());
        }

        let contents = fs::read_to_string(path)
            .map_err(|e| GameConfigError::ReadError(format!("{}: {}", path.display(), e)))?;

        let config: GameConfig = ron::from_str(&contents)
            .map_err(|e| GameConfigError::ParseError(format!("{}: {}", path.display(), e)))?;

        config.validate()?;
        Ok(config)
    }

    /// Validate all configuration values
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` if all configuration is valid
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ValidationError` if any validation fails
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::GameConfig;
    ///
    /// let config = GameConfig::default();
    /// assert!(config.validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), GameConfigError> {
        self.graphics.validate()?;
        self.audio.validate()?;
        self.controls.validate()?;
        self.camera.validate()?;
        self.rest.validate()?;
        self.game_log.validate()?;
        self.time.validate()?;
        self.leveling.validate()?;
        self.fonts.validate()?;
        Ok(())
    }
}

/// Game log panel configuration
///
/// Controls runtime behavior of the in-game game log panel, including buffer
/// sizing, default visibility, toggle key binding, panel geometry, opacity, and
/// which categories are enabled by default.
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::GameLogConfig;
///
/// let cfg = GameLogConfig::default();
/// assert_eq!(cfg.max_entries, 200);
/// assert_eq!(cfg.toggle_key, "L");
/// assert!(cfg.visible_by_default);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GameLogConfig {
    /// Maximum number of entries retained in the log ring buffer.
    pub max_entries: usize,

    /// Whether the game log panel is visible when a game starts.
    pub visible_by_default: bool,

    /// Toggle key used to show or hide the game log panel.
    pub toggle_key: String,

    /// Toggle key used to open the full-screen game log overlay.
    ///
    /// When pressed in [`Exploration`](crate::application::GameMode::Exploration)
    /// mode, transitions to [`GameLog`](crate::application::GameMode::GameLog).
    /// Defaults to `"G"`.
    #[serde(default = "default_fullscreen_toggle_key")]
    pub fullscreen_toggle_key: String,

    /// Whether timestamps should be shown alongside log entries.
    pub show_timestamps: bool,

    /// Panel width in pixels.
    pub panel_width_px: f32,

    /// Panel height in pixels.
    pub panel_height_px: f32,

    /// Panel background opacity in the range `0.0..=1.0`.
    pub panel_opacity: f32,

    /// Category names enabled by default in the filter bar.
    pub default_enabled_categories: Vec<String>,
}

fn default_fullscreen_toggle_key() -> String {
    "G".to_string()
}

impl Default for GameLogConfig {
    fn default() -> Self {
        Self {
            max_entries: 200,
            visible_by_default: true,
            toggle_key: "L".to_string(),
            fullscreen_toggle_key: "G".to_string(),
            show_timestamps: false,
            panel_width_px: 300.0,
            panel_height_px: 200.0,
            panel_opacity: 0.88,
            default_enabled_categories: vec![
                "Combat".to_string(),
                "Dialogue".to_string(),
                "Item".to_string(),
                "Exploration".to_string(),
                "System".to_string(),
            ],
        }
    }
}

impl GameLogConfig {
    /// Validate the game log configuration.
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ValidationError` if:
    /// - `max_entries` is zero
    /// - `toggle_key` is empty
    /// - `panel_width_px` or `panel_height_px` are non-positive
    /// - `panel_opacity` is outside `0.0..=1.0`
    /// - `default_enabled_categories` is empty
    pub fn validate(&self) -> Result<(), GameConfigError> {
        if self.max_entries == 0 {
            return Err(GameConfigError::ValidationError(
                "game_log.max_entries must be at least 1".to_string(),
            ));
        }

        if self.toggle_key.trim().is_empty() {
            return Err(GameConfigError::ValidationError(
                "game_log.toggle_key must not be empty".to_string(),
            ));
        }

        if self.panel_width_px <= 0.0 {
            return Err(GameConfigError::ValidationError(format!(
                "game_log.panel_width_px must be positive, got {}",
                self.panel_width_px
            )));
        }

        if self.panel_height_px <= 0.0 {
            return Err(GameConfigError::ValidationError(format!(
                "game_log.panel_height_px must be positive, got {}",
                self.panel_height_px
            )));
        }

        if !(0.0..=1.0).contains(&self.panel_opacity) {
            return Err(GameConfigError::ValidationError(format!(
                "game_log.panel_opacity must be in range 0.0-1.0, got {}",
                self.panel_opacity
            )));
        }

        if self.default_enabled_categories.is_empty() {
            return Err(GameConfigError::ValidationError(
                "game_log.default_enabled_categories must not be empty".to_string(),
            ));
        }

        Ok(())
    }
}

/// Default number of terrain mesh subdivisions per tile axis.
pub const DEFAULT_TERRAIN_SUBDIVISIONS: u32 = 4;

/// Minimum allowed number of terrain mesh subdivisions per tile axis.
pub const MIN_TERRAIN_SUBDIVISIONS: u32 = 1;

/// Maximum allowed number of terrain mesh subdivisions per tile axis.
pub const MAX_TERRAIN_SUBDIVISIONS: u32 = 8;

/// Graphics and rendering configuration
///
/// Controls visual quality settings including resolution, fullscreen mode,
/// anti-aliasing, and shadow quality.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GraphicsConfig {
    /// Window resolution (width, height)
    pub resolution: (u32, u32),

    /// Fullscreen mode enabled
    pub fullscreen: bool,

    /// VSync enabled
    pub vsync: bool,

    /// MSAA sample count (must be power of 2: 1, 2, 4, 8)
    pub msaa_samples: u32,

    /// Shadow rendering quality
    pub shadow_quality: ShadowQuality,

    /// Show combat monster HP hover bars projected above monster visuals.
    #[serde(default = "default_show_combat_monster_hp_bars")]
    pub show_combat_monster_hp_bars: bool,

    /// Show the exploration mini map in the HUD.
    #[serde(default = "default_show_minimap")]
    pub show_minimap: bool,

    /// Number of terrain mesh subdivisions per tile axis (`1..=8`, default `4`).
    #[serde(default = "default_terrain_subdivisions")]
    pub terrain_subdivisions: u32,

    /// Enable GPU terrain texture splatting and anti-tiling shader (default `true`).
    #[serde(default = "default_terrain_splatting")]
    pub terrain_splatting: bool,
}

fn default_show_combat_monster_hp_bars() -> bool {
    true
}

fn default_show_minimap() -> bool {
    true
}

fn default_terrain_subdivisions() -> u32 {
    DEFAULT_TERRAIN_SUBDIVISIONS
}

fn default_terrain_splatting() -> bool {
    true
}

impl Default for GraphicsConfig {
    fn default() -> Self {
        Self {
            resolution: (1280, 720),
            fullscreen: false,
            vsync: true,
            msaa_samples: 4,
            shadow_quality: ShadowQuality::Medium,
            show_combat_monster_hp_bars: true,
            show_minimap: true,
            terrain_subdivisions: DEFAULT_TERRAIN_SUBDIVISIONS,
            terrain_splatting: true,
        }
    }
}

impl GraphicsConfig {
    /// Validate graphics configuration
    ///
    /// # Errors
    ///
    /// Returns error if resolution is zero, MSAA samples is not a power of 2,
    /// or `terrain_subdivisions` is outside `MIN_TERRAIN_SUBDIVISIONS..=MAX_TERRAIN_SUBDIVISIONS`
    pub fn validate(&self) -> Result<(), GameConfigError> {
        if self.resolution.0 == 0 || self.resolution.1 == 0 {
            return Err(GameConfigError::ValidationError(
                "Resolution width and height must be greater than 0".to_string(),
            ));
        }

        if self.msaa_samples > 0 && !self.msaa_samples.is_power_of_two() {
            return Err(GameConfigError::ValidationError(format!(
                "MSAA samples must be a power of 2, got {}",
                self.msaa_samples
            )));
        }

        if !(MIN_TERRAIN_SUBDIVISIONS..=MAX_TERRAIN_SUBDIVISIONS)
            .contains(&self.terrain_subdivisions)
        {
            return Err(GameConfigError::ValidationError(format!(
                "terrain_subdivisions must be in range {}..={}, got {}",
                MIN_TERRAIN_SUBDIVISIONS, MAX_TERRAIN_SUBDIVISIONS, self.terrain_subdivisions
            )));
        }

        Ok(())
    }
}

/// Shadow quality levels
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ShadowQuality {
    /// Low quality shadows
    Low,
    /// Medium quality shadows
    Medium,
    /// High quality shadows
    High,
    /// Ultra quality shadows
    Ultra,
}

/// Audio configuration
///
/// Controls volume levels for different audio channels and global audio enable.
/// All volume values should be in range 0.0-1.0.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioConfig {
    /// Master volume (0.0-1.0)
    pub master_volume: f32,

    /// Music volume (0.0-1.0)
    pub music_volume: f32,

    /// Sound effects volume (0.0-1.0)
    pub sfx_volume: f32,

    /// Ambient sound volume (0.0-1.0)
    pub ambient_volume: f32,

    /// Audio system enabled
    pub enable_audio: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            master_volume: 0.8,
            music_volume: 0.6,
            sfx_volume: 1.0,
            ambient_volume: 0.5,
            enable_audio: true,
        }
    }
}

impl AudioConfig {
    /// Validate audio configuration
    ///
    /// # Errors
    ///
    /// Returns error if any volume is outside 0.0-1.0 range
    pub fn validate(&self) -> Result<(), GameConfigError> {
        let volumes = [
            ("master_volume", self.master_volume),
            ("music_volume", self.music_volume),
            ("sfx_volume", self.sfx_volume),
            ("ambient_volume", self.ambient_volume),
        ];

        for (name, volume) in volumes {
            if !(0.0..=1.0).contains(&volume) {
                return Err(GameConfigError::ValidationError(format!(
                    "{} must be in range 0.0-1.0, got {}",
                    name, volume
                )));
            }
        }

        Ok(())
    }
}

/// Per-campaign audio manifest that maps engine SFX and music event IDs to
/// campaign-specific audio files.
///
/// Campaign authors place an `audio.ron` file in their campaign directory to
/// remap the built-in engine event IDs to arbitrarily-named assets.  When an
/// ID has no mapping the existing `resolve_audio_path` fallback (using the ID
/// as the filename stem) applies unchanged, so campaigns without `audio.ron`
/// continue to work with zero changes.
///
/// # Well-Known Engine IDs
///
/// **SFX** (see [`AudioManifest::well_known_sfx_ids`]):
/// `combat_hit`, `combat_miss`, `combat_heal`, `spell_fizzle`, `victory_fanfare`
///
/// **Music** (see [`AudioManifest::well_known_music_ids`]):
/// `combat_theme`, `exploration_theme`
///
/// # RON Format
///
/// ```text
/// // campaigns/<name>/audio.ron
/// AudioManifest(
///     sfx_mappings: {
///         "combat_hit":      "sounds/heavy_impact.wav",
///         "combat_miss":     "sounds/whoosh.ogg",
///         "combat_heal":     "sounds/heal_chime.ogg",
///         "spell_fizzle":    "sounds/fizzle.ogg",
///         "victory_fanfare": "sounds/victory.mp3",
///     },
///     music_tracks: {
///         "combat_theme":      "music/battle_theme.ogg",
///         "exploration_theme": "music/overworld.ogg",
///     },
/// )
/// ```
///
/// Values are relative to the campaign's `audio_dir` (`assets/audio/` by
/// default).  Extension-handling logic in `resolve_audio_path` applies to
/// mapped values just as it does to bare IDs.
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::AudioManifest;
///
/// let ron_str = r#"(
///     sfx_mappings: {
///         "combat_hit": "sounds/impact.ogg",
///     },
///     music_tracks: {
///         "combat_theme": "music/battle.ogg",
///     },
/// )"#;
/// let manifest: AudioManifest = ron::from_str(ron_str).expect("parse AudioManifest");
/// assert_eq!(manifest.resolve_sfx("combat_hit"), Some("sounds/impact.ogg"));
/// assert_eq!(manifest.resolve_sfx("unknown_id"), None);
///
/// let serialized = ron::to_string(&manifest).expect("serialize AudioManifest");
/// let back: AudioManifest = ron::from_str(&serialized).expect("round-trip AudioManifest");
/// assert_eq!(manifest, back);
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioManifest {
    /// Maps engine SFX event IDs to audio filenames relative to the campaign's `audio_dir`.
    ///
    /// Keys are engine event IDs (e.g. `"combat_hit"`).  Values are filenames
    /// relative to the campaign audio directory; the file extension is optional.
    #[serde(default)]
    pub sfx_mappings: BTreeMap<String, String>,

    /// Maps engine music track IDs to audio filenames relative to the campaign's `audio_dir`.
    ///
    /// Keys are engine track IDs (e.g. `"combat_theme"`).  Values are filenames
    /// relative to the campaign audio directory; the file extension is optional.
    #[serde(default)]
    pub music_tracks: BTreeMap<String, String>,
}

impl AudioManifest {
    /// Returns the mapped audio filename for a SFX engine event ID, if present.
    ///
    /// # Arguments
    ///
    /// * `engine_id` - The engine SFX event ID to look up (e.g. `"combat_hit"`)
    ///
    /// # Returns
    ///
    /// `Some(&str)` with the mapped filename, or `None` if no mapping exists for
    /// `engine_id`.  When `None` is returned the caller should fall back to the
    /// existing filename-by-convention logic (`resolve_audio_path`).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::AudioManifest;
    ///
    /// let mut manifest = AudioManifest::default();
    /// manifest.sfx_mappings.insert("combat_hit".to_string(), "sounds/impact.ogg".to_string());
    ///
    /// assert_eq!(manifest.resolve_sfx("combat_hit"), Some("sounds/impact.ogg"));
    /// assert_eq!(manifest.resolve_sfx("combat_miss"), None);
    /// ```
    pub fn resolve_sfx(&self, engine_id: &str) -> Option<&str> {
        self.sfx_mappings.get(engine_id).map(String::as_str)
    }

    /// Returns the mapped audio filename for a music track ID, if present.
    ///
    /// # Arguments
    ///
    /// * `track_id` - The engine music track ID to look up (e.g. `"combat_theme"`)
    ///
    /// # Returns
    ///
    /// `Some(&str)` with the mapped filename, or `None` if no mapping exists for
    /// `track_id`.  When `None` is returned the caller should fall back to the
    /// existing filename-by-convention logic.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::AudioManifest;
    ///
    /// let mut manifest = AudioManifest::default();
    /// manifest.music_tracks.insert("combat_theme".to_string(), "music/battle.ogg".to_string());
    ///
    /// assert_eq!(manifest.resolve_music("combat_theme"), Some("music/battle.ogg"));
    /// assert_eq!(manifest.resolve_music("exploration_theme"), None);
    /// ```
    pub fn resolve_music(&self, track_id: &str) -> Option<&str> {
        self.music_tracks.get(track_id).map(String::as_str)
    }

    /// Returns the built-in engine SFX event IDs known to the game engine.
    ///
    /// These five IDs are hardcoded in `src/game/systems/combat.rs` and are the
    /// canonical keys the SDK populates when seeding a new `sfx_mappings` table.
    /// Campaign authors may remap any subset of them in `audio.ron`.
    ///
    /// | Engine ID         | Triggered by |
    /// |-------------------|--------------|
    /// | `combat_hit`      | Successful attack or spell hit |
    /// | `combat_miss`     | Missed attack |
    /// | `combat_heal`     | Healing item use |
    /// | `spell_fizzle`    | Spell cast with no effect |
    /// | `victory_fanfare` | Combat victory |
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::AudioManifest;
    ///
    /// let ids = AudioManifest::well_known_sfx_ids();
    /// assert_eq!(ids.len(), 5);
    /// assert!(ids.contains(&"combat_hit"));
    /// assert!(ids.contains(&"victory_fanfare"));
    /// ```
    pub fn well_known_sfx_ids() -> &'static [&'static str] {
        &[
            "combat_hit",
            "combat_miss",
            "combat_heal",
            "spell_fizzle",
            "victory_fanfare",
        ]
    }

    /// Returns the built-in engine music track IDs known to the game engine.
    ///
    /// These two IDs are hardcoded in `src/game/systems/combat.rs` and are the
    /// canonical keys the SDK populates when seeding a new `music_tracks` table.
    /// Campaign authors may remap either of them in `audio.ron`.
    ///
    /// | Engine ID           | Triggered by |
    /// |---------------------|--------------|
    /// | `combat_theme`      | Combat start |
    /// | `exploration_theme` | Combat victory (return to exploration) |
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::AudioManifest;
    ///
    /// let ids = AudioManifest::well_known_music_ids();
    /// assert_eq!(ids.len(), 2);
    /// assert!(ids.contains(&"combat_theme"));
    /// assert!(ids.contains(&"exploration_theme"));
    /// ```
    pub fn well_known_music_ids() -> &'static [&'static str] {
        &["combat_theme", "exploration_theme"]
    }
}

/// Input controls configuration
///
/// Defines key bindings for game actions. Each action can have multiple keys.
/// Keys are represented as strings matching Bevy's KeyCode naming.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ControlsConfig {
    /// Keys for moving forward
    pub move_forward: Vec<String>,

    /// Keys for moving backward
    pub move_back: Vec<String>,

    /// Keys for turning left
    pub turn_left: Vec<String>,

    /// Keys for turning right
    pub turn_right: Vec<String>,

    /// Keys for interaction
    pub interact: Vec<String>,

    /// Keys for opening menu
    pub menu: Vec<String>,

    /// Keys for opening the inventory screen
    #[serde(default = "default_inventory_keys")]
    pub inventory: Vec<String>,

    /// Keys for initiating a party rest sequence
    #[serde(default = "default_rest_keys")]
    pub rest: Vec<String>,

    /// Keys for opening or closing the automap overlay
    #[serde(default = "default_automap_keys")]
    pub automap: Vec<String>,

    /// Keys for opening or closing the full-screen game log overlay
    #[serde(default = "default_game_log_keys")]
    pub game_log: Vec<String>,

    /// Keys for opening the exploration-mode spell casting menu.
    ///
    /// Default: `["C"]`
    #[serde(default = "default_cast_keys")]
    pub cast: Vec<String>,

    /// Keys for opening the in-game Spell Book management screen.
    ///
    /// Default: `["B"]`
    #[serde(default = "default_spell_book_keys")]
    pub spell_book: Vec<String>,

    /// Keys for opening the character sheet viewer.
    ///
    /// Default: `["P"]`
    #[serde(default = "default_character_sheet_keys")]
    pub character_sheet: Vec<String>,

    /// Keys for selecting party slot 1 (index 0) while the character sheet is open.
    ///
    /// Default: `["1"]`
    #[serde(default = "default_character_select_1_keys")]
    pub character_select_1: Vec<String>,

    /// Keys for selecting party slot 2 (index 1) while the character sheet is open.
    ///
    /// Default: `["2"]`
    #[serde(default = "default_character_select_2_keys")]
    pub character_select_2: Vec<String>,

    /// Keys for selecting party slot 3 (index 2) while the character sheet is open.
    ///
    /// Default: `["3"]`
    #[serde(default = "default_character_select_3_keys")]
    pub character_select_3: Vec<String>,

    /// Keys for selecting party slot 4 (index 3) while the character sheet is open.
    ///
    /// Default: `["4"]`
    #[serde(default = "default_character_select_4_keys")]
    pub character_select_4: Vec<String>,

    /// Keys for selecting party slot 5 (index 4) while the character sheet is open.
    ///
    /// Default: `["5"]`
    #[serde(default = "default_character_select_5_keys")]
    pub character_select_5: Vec<String>,

    /// Keys for selecting party slot 6 (index 5) while the character sheet is open.
    ///
    /// Default: `["6"]`
    #[serde(default = "default_character_select_6_keys")]
    pub character_select_6: Vec<String>,

    /// Movement cooldown in seconds (prevents double-moves)
    pub movement_cooldown: f32,
}

fn default_inventory_keys() -> Vec<String> {
    vec!["I".to_string()]
}

fn default_rest_keys() -> Vec<String> {
    vec!["R".to_string()]
}

fn default_automap_keys() -> Vec<String> {
    vec!["M".to_string()]
}

fn default_game_log_keys() -> Vec<String> {
    vec!["G".to_string()]
}

fn default_cast_keys() -> Vec<String> {
    vec!["C".to_string()]
}

fn default_spell_book_keys() -> Vec<String> {
    vec!["B".to_string()]
}

fn default_character_sheet_keys() -> Vec<String> {
    vec!["P".to_string()]
}

fn default_character_select_1_keys() -> Vec<String> {
    vec!["1".to_string()]
}

fn default_character_select_2_keys() -> Vec<String> {
    vec!["2".to_string()]
}

fn default_character_select_3_keys() -> Vec<String> {
    vec!["3".to_string()]
}

fn default_character_select_4_keys() -> Vec<String> {
    vec!["4".to_string()]
}

fn default_character_select_5_keys() -> Vec<String> {
    vec!["5".to_string()]
}

fn default_character_select_6_keys() -> Vec<String> {
    vec!["6".to_string()]
}

impl Default for ControlsConfig {
    fn default() -> Self {
        Self {
            move_forward: vec!["W".to_string(), "ArrowUp".to_string()],
            move_back: vec!["S".to_string(), "ArrowDown".to_string()],
            turn_left: vec!["A".to_string(), "ArrowLeft".to_string()],
            turn_right: vec!["D".to_string(), "ArrowRight".to_string()],
            interact: vec!["Space".to_string(), "E".to_string()],
            menu: vec!["Escape".to_string()],
            inventory: default_inventory_keys(),
            rest: default_rest_keys(),
            automap: default_automap_keys(),
            game_log: default_game_log_keys(),
            cast: default_cast_keys(),
            spell_book: default_spell_book_keys(),
            character_sheet: default_character_sheet_keys(),
            character_select_1: default_character_select_1_keys(),
            character_select_2: default_character_select_2_keys(),
            character_select_3: default_character_select_3_keys(),
            character_select_4: default_character_select_4_keys(),
            character_select_5: default_character_select_5_keys(),
            character_select_6: default_character_select_6_keys(),
            movement_cooldown: 0.2,
        }
    }
}

impl ControlsConfig {
    /// Validate controls configuration
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ValidationError` if movement cooldown is negative,
    /// if the inventory key list is empty, if the rest key list is empty, if
    /// the automap key list is empty, or if the character_sheet key list is empty.
    pub fn validate(&self) -> Result<(), GameConfigError> {
        if self.movement_cooldown < 0.0 {
            return Err(GameConfigError::ValidationError(format!(
                "movement_cooldown must be non-negative, got {}",
                self.movement_cooldown
            )));
        }

        if self.inventory.is_empty() {
            return Err(GameConfigError::ValidationError(
                "inventory key list must not be empty".to_string(),
            ));
        }

        if self.rest.is_empty() {
            return Err(GameConfigError::ValidationError(
                "rest key list must not be empty".to_string(),
            ));
        }

        if self.automap.is_empty() {
            return Err(GameConfigError::ValidationError(
                "automap key list must not be empty".to_string(),
            ));
        }

        if self.character_sheet.is_empty() {
            return Err(GameConfigError::ValidationError(
                "character_sheet key list must not be empty".to_string(),
            ));
        }

        for (field_name, keys) in [
            ("character_select_1", &self.character_select_1),
            ("character_select_2", &self.character_select_2),
            ("character_select_3", &self.character_select_3),
            ("character_select_4", &self.character_select_4),
            ("character_select_5", &self.character_select_5),
            ("character_select_6", &self.character_select_6),
        ] {
            if keys.is_empty() {
                return Err(GameConfigError::ValidationError(format!(
                    "{field_name} key list must not be empty"
                )));
            }
        }

        Ok(())
    }
}

/// Camera configuration
///
/// Controls camera behavior, field of view, clipping planes, and associated lighting.
/// Matches current hardcoded values in camera.rs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CameraConfig {
    /// Camera mode (first-person, tactical, isometric)
    pub mode: CameraMode,

    /// Eye height above ground in world units (1 unit = 10 feet)
    pub eye_height: f32,

    /// Field of view in degrees
    pub fov: f32,

    /// Near clipping plane distance
    pub near_clip: f32,

    /// Far clipping plane distance
    pub far_clip: f32,

    /// Enable smooth camera rotation
    pub smooth_rotation: bool,

    /// Rotation speed in degrees per second (used if smooth_rotation is true)
    pub rotation_speed: f32,

    /// Light source height above ground
    pub light_height: f32,

    /// Light intensity in lumens
    pub light_intensity: f32,

    /// Light range in world units
    pub light_range: f32,

    /// Enable shadow rendering
    pub shadows_enabled: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            mode: CameraMode::FirstPerson,
            eye_height: 0.6, // 6 feet (1 unit = 10 feet)
            fov: 70.0,
            near_clip: 0.1,
            far_clip: 1000.0,
            smooth_rotation: false,
            rotation_speed: 180.0,
            light_height: 5.0,
            light_intensity: 2_000_000.0,
            light_range: 60.0,
            shadows_enabled: true,
        }
    }
}

impl CameraConfig {
    /// Validate camera configuration
    ///
    /// # Errors
    ///
    /// Returns error if values are out of reasonable ranges
    pub fn validate(&self) -> Result<(), GameConfigError> {
        if self.eye_height <= 0.0 {
            return Err(GameConfigError::ValidationError(format!(
                "eye_height must be positive, got {}",
                self.eye_height
            )));
        }

        if !(30.0..=120.0).contains(&self.fov) {
            return Err(GameConfigError::ValidationError(format!(
                "fov must be in range 30.0-120.0 degrees, got {}",
                self.fov
            )));
        }

        if self.near_clip <= 0.0 {
            return Err(GameConfigError::ValidationError(format!(
                "near_clip must be positive, got {}",
                self.near_clip
            )));
        }

        if self.far_clip <= self.near_clip {
            return Err(GameConfigError::ValidationError(format!(
                "far_clip ({}) must be greater than near_clip ({})",
                self.far_clip, self.near_clip
            )));
        }

        Ok(())
    }
}

/// Camera mode selection
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CameraMode {
    /// First-person view (like Might and Magic 1)
    FirstPerson,
    /// Tactical overhead view
    Tactical,
    /// Isometric view
    Isometric,
}

/// Rest system configuration
///
/// Controls tunable parameters for the party rest mechanic.  Place a `rest:`
/// block inside `GameConfig` in `config.ron` to override any of these values.
/// All fields default to sensible values so the block may be omitted entirely.
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::RestConfig;
///
/// let cfg = RestConfig::default();
/// assert_eq!(cfg.full_rest_hours, 12);
/// assert!((cfg.rest_encounter_rate_multiplier - 1.0).abs() < f32::EPSILON);
/// assert!(!cfg.allow_partial_rest);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RestConfig {
    /// Full-rest duration in hours.
    ///
    /// The number of in-game hours required for a complete rest cycle that
    /// fully restores HP and SP.  Defaults to `12`.  Must be at least `1`.
    pub full_rest_hours: u32,

    /// Encounter check probability multiplier during rest.
    ///
    /// Scales the chance that each rest-hour triggers a random encounter.
    /// `0.0` disables encounters entirely (useful for town or safe-area maps).
    /// `1.0` uses the map's unmodified encounter rate.
    /// Values above `1.0` increase the encounter chance beyond normal.
    ///
    /// Must be `>= 0.0`.  Defaults to `1.0`.
    pub rest_encounter_rate_multiplier: f32,

    /// Allow partial rest (rest for fewer than `full_rest_hours`).
    ///
    /// When `true`, the player will eventually be able to choose a shorter
    /// rest duration via the UI.  Currently not fully implemented; set to
    /// `false` (default) to keep the standard full-rest behaviour.
    pub allow_partial_rest: bool,
}

impl Default for RestConfig {
    fn default() -> Self {
        Self {
            full_rest_hours: 12,
            rest_encounter_rate_multiplier: 1.0,
            allow_partial_rest: false,
        }
    }
}

impl RestConfig {
    /// Validate the rest configuration.
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ValidationError` if:
    /// - `full_rest_hours` is zero.
    /// - `rest_encounter_rate_multiplier` is negative.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::RestConfig;
    ///
    /// assert!(RestConfig::default().validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), GameConfigError> {
        if self.full_rest_hours == 0 {
            return Err(GameConfigError::ValidationError(
                "full_rest_hours must be at least 1".to_string(),
            ));
        }
        if self.rest_encounter_rate_multiplier < 0.0 {
            return Err(GameConfigError::ValidationError(format!(
                "rest_encounter_rate_multiplier must be >= 0.0, got {}",
                self.rest_encounter_rate_multiplier
            )));
        }
        Ok(())
    }
}

/// Configuration for time advancement rates.
///
/// Controls how many in-game seconds each action costs. These defaults
/// can be overridden per-campaign via the campaign `config.ron` file.
///
/// # Defaults
///
/// | Field | Default | Meaning |
/// |---|---|---|
/// | `movement_step_seconds` | 30 | Seconds per tile step |
/// | `combat_turn_seconds` | 10 | Seconds per combat turn |
/// | `map_transition_seconds` | 1800 | Seconds per map transition (30 min) |
/// | `portal_transition_seconds` | 0 | Seconds for portal (instant) |
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::TimeConfig;
///
/// let cfg = TimeConfig::default();
/// assert_eq!(cfg.movement_step_seconds, 30);
/// assert_eq!(cfg.combat_turn_seconds, 10);
/// assert_eq!(cfg.map_transition_seconds, 1800);
/// assert_eq!(cfg.portal_transition_seconds, 0);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimeConfig {
    /// Seconds of game time consumed per tile step in exploration mode.
    #[serde(default = "default_movement_step_seconds")]
    pub movement_step_seconds: u32,

    /// Seconds of game time consumed per combat turn.
    #[serde(default = "default_combat_turn_seconds")]
    pub combat_turn_seconds: u32,

    /// Seconds of game time consumed when transitioning between maps.
    #[serde(default = "default_map_transition_seconds")]
    pub map_transition_seconds: u32,

    /// Seconds of game time consumed for portal transitions (default 0 = instant).
    #[serde(default)]
    pub portal_transition_seconds: u32,
}

/// Default value for [`TimeConfig::movement_step_seconds`].
fn default_movement_step_seconds() -> u32 {
    30
}

/// Default value for [`TimeConfig::combat_turn_seconds`].
fn default_combat_turn_seconds() -> u32 {
    10
}

/// Default value for [`TimeConfig::map_transition_seconds`].
fn default_map_transition_seconds() -> u32 {
    1800
}

impl Default for TimeConfig {
    fn default() -> Self {
        Self {
            movement_step_seconds: default_movement_step_seconds(),
            combat_turn_seconds: default_combat_turn_seconds(),
            map_transition_seconds: default_map_transition_seconds(),
            portal_transition_seconds: 0,
        }
    }
}

impl TimeConfig {
    /// Validate the time configuration.
    ///
    /// All fields are `u32`, so negative values are impossible.
    /// Zero is a valid value for any field (meaning "instant").
    ///
    /// # Errors
    ///
    /// Currently this always returns `Ok(())`. The method exists so that
    /// future constraints can be added without changing the `GameConfig`
    /// validation pipeline.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::TimeConfig;
    ///
    /// assert!(TimeConfig::default().validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), GameConfigError> {
        // movement_step_seconds can be 0 (instant) or positive
        // combat_turn_seconds can be 0 or positive
        // map_transition_seconds can be 0 or positive
        // portal_transition_seconds can be 0 or positive
        // All values are u32, so no negative values possible
        Ok(())
    }
}

/// Campaign leveling configuration stored in `config.ron`.
///
/// Controls XP curve shape and whether characters must visit trainer NPCs
/// to apply accumulated levels.
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::LevelingConfig;
///
/// let cfg = LevelingConfig::default();
/// assert_eq!(cfg.base_xp, 1000);
/// assert_eq!(cfg.xp_multiplier, 1.5);
/// assert_eq!(cfg.training_fee_base, 500);
/// assert_eq!(cfg.training_fee_multiplier, 1.0);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LevelingConfig {
    /// Base XP required to reach level 2 (default: 1000).
    ///
    /// Subsequent levels scale from this value according to `xp_multiplier`.
    #[serde(default = "default_leveling_base_xp")]
    pub base_xp: u64,

    /// XP curve exponent (default: 1.5).
    ///
    /// - `1.0` = flat (every level costs the same)
    /// - `1.5` = default (moderate curve)
    /// - `2.0` = steep (levels become much more expensive)
    #[serde(default = "default_leveling_xp_multiplier")]
    pub xp_multiplier: f64,

    /// Whether characters level up automatically or must visit a trainer NPC.
    #[serde(default)]
    pub level_up_mode: LevelUpMode,

    /// Base gold fee per level-up for NPC trainer mode (default: 500).
    ///
    /// Only used when `level_up_mode` is [`LevelUpMode::NpcTrainer`].
    #[serde(default = "default_leveling_fee_base")]
    pub training_fee_base: u32,

    /// Per-level fee multiplier for NPC trainer mode (default: 1.0).
    ///
    /// The total cost for level N is `training_fee_base * training_fee_multiplier^(N-1)`.
    /// Only used when `level_up_mode` is [`LevelUpMode::NpcTrainer`].
    #[serde(default = "default_leveling_fee_multiplier")]
    pub training_fee_multiplier: f32,
}

fn default_leveling_base_xp() -> u64 {
    1000
}

fn default_leveling_xp_multiplier() -> f64 {
    1.5
}

fn default_leveling_fee_base() -> u32 {
    500
}

fn default_leveling_fee_multiplier() -> f32 {
    1.0
}

impl Default for LevelingConfig {
    fn default() -> Self {
        Self {
            base_xp: default_leveling_base_xp(),
            xp_multiplier: default_leveling_xp_multiplier(),
            level_up_mode: LevelUpMode::default(),
            training_fee_base: default_leveling_fee_base(),
            training_fee_multiplier: default_leveling_fee_multiplier(),
        }
    }
}

impl LevelingConfig {
    /// Validate the leveling configuration.
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ValidationError` if:
    /// - `base_xp` is 0 (must be at least 1)
    /// - `xp_multiplier` is below 0.1
    /// - `training_fee_multiplier` is below 0.01
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::LevelingConfig;
    ///
    /// assert!(LevelingConfig::default().validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), GameConfigError> {
        if self.base_xp < 1 {
            return Err(GameConfigError::ValidationError(
                "leveling.base_xp must be at least 1".to_string(),
            ));
        }
        if self.xp_multiplier < 0.1 {
            return Err(GameConfigError::ValidationError(
                "leveling.xp_multiplier must be at least 0.1".to_string(),
            ));
        }
        if self.training_fee_multiplier < 0.01 {
            return Err(GameConfigError::ValidationError(
                "leveling.training_fee_multiplier must be at least 0.01".to_string(),
            ));
        }
        Ok(())
    }
}

/// Custom font configuration for campaign-scoped font overrides.
///
/// Both fields default to `None`, preserving the Bevy engine default font
/// unless a campaign author explicitly supplies a path.
///
/// # Examples
///
/// ```
/// use antares::sdk::game_config::FontConfig;
///
/// let cfg = FontConfig::default();
/// assert!(cfg.dialogue_font.is_none());
/// assert!(cfg.game_menu_font.is_none());
/// assert!(cfg.validate().is_ok());
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct FontConfig {
    /// Path to a `.ttf` font file for dialogue text, relative to the campaign root.
    ///
    /// Must start with `fonts/` and end with `.ttf`. Omit or set to `None` to
    /// use the Bevy engine default font for dialogue UI.
    #[serde(default)]
    pub dialogue_font: Option<String>,

    /// Path to a `.ttf` font file for game menu text, relative to the campaign root.
    ///
    /// Applies to all text in `spawn_main_menu`, `spawn_save_load_menu`, and
    /// `spawn_settings_menu`. Omit or set to `None` to use the Bevy engine default.
    #[serde(default)]
    pub game_menu_font: Option<String>,
}

impl FontConfig {
    /// Validate the font configuration.
    ///
    /// Each configured path is independently checked:
    /// - `None` → always valid.
    /// - Must be a relative path (must not start with `/` or contain `:\`).
    /// - Must not contain `..` (no directory traversal).
    /// - Must start with `fonts/`.
    /// - Must end with `.ttf`.
    ///
    /// # Errors
    ///
    /// Returns `GameConfigError::ValidationError` with a descriptive message when
    /// any rule is violated.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::sdk::game_config::{GameConfigError, FontConfig};
    ///
    /// // None fields always pass.
    /// assert!(FontConfig::default().validate().is_ok());
    ///
    /// // Valid path passes.
    /// let valid = FontConfig {
    ///     dialogue_font: Some("fonts/my_font.ttf".to_string()),
    ///     ..Default::default()
    /// };
    /// assert!(valid.validate().is_ok());
    ///
    /// // Wrong extension fails.
    /// let bad = FontConfig {
    ///     dialogue_font: Some("fonts/my_font.otf".to_string()),
    ///     ..Default::default()
    /// };
    /// assert!(matches!(bad.validate(), Err(GameConfigError::ValidationError(_))));
    /// ```
    pub fn validate(&self) -> Result<(), GameConfigError> {
        for (field_name, opt_path) in [
            ("fonts.dialogue_font", &self.dialogue_font),
            ("fonts.game_menu_font", &self.game_menu_font),
        ] {
            if let Some(path) = opt_path {
                if path.starts_with('/') || path.contains(":\\") {
                    return Err(GameConfigError::ValidationError(format!(
                        "{field_name} must be a relative path (got {path:?})"
                    )));
                }
                if path.contains("..") {
                    return Err(GameConfigError::ValidationError(format!(
                        "{field_name} must not contain '..' (got {path:?})"
                    )));
                }
                if !path.starts_with("fonts/") {
                    return Err(GameConfigError::ValidationError(format!(
                        "{field_name} must start with 'fonts/' (got {path:?})"
                    )));
                }
                if !path.ends_with(".ttf") {
                    return Err(GameConfigError::ValidationError(format!(
                        "{field_name} must end with '.ttf' (got {path:?})"
                    )));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    // ── RestConfig tests ──────────────────────────────────────────────────────

    #[test]
    fn test_rest_config_default_values() {
        let config = RestConfig::default();
        assert_eq!(config.full_rest_hours, 12);
        assert!((config.rest_encounter_rate_multiplier - 1.0).abs() < f32::EPSILON);
        assert!(!config.allow_partial_rest);
    }

    #[test]
    fn test_rest_config_validation_success() {
        assert!(RestConfig::default().validate().is_ok());
    }

    #[test]
    fn test_rest_config_validation_zero_hours_fails() {
        let config = RestConfig {
            full_rest_hours: 0,
            ..Default::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_rest_config_validation_negative_multiplier_fails() {
        let config = RestConfig {
            rest_encounter_rate_multiplier: -0.1,
            ..Default::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_rest_config_multiplier_zero_is_valid() {
        let config = RestConfig {
            rest_encounter_rate_multiplier: 0.0,
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_rest_config_multiplier_above_one_is_valid() {
        let config = RestConfig {
            rest_encounter_rate_multiplier: 2.5,
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_rest_config_ron_roundtrip() {
        let original = RestConfig {
            full_rest_hours: 8,
            rest_encounter_rate_multiplier: 0.5,
            allow_partial_rest: true,
        };
        let ron_string = ron::to_string(&original).expect("serialization must succeed");
        let deserialized: RestConfig =
            ron::from_str(&ron_string).expect("deserialization must succeed");
        assert_eq!(deserialized, original);
    }

    #[test]
    fn test_game_config_rest_field_default() {
        let config = GameConfig::default();
        assert_eq!(config.rest.full_rest_hours, 12);
        assert!((config.rest.rest_encounter_rate_multiplier - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_game_log_config_default_values() {
        let cfg = GameLogConfig::default();
        assert_eq!(cfg.max_entries, 200);
        assert!(cfg.visible_by_default);
        assert_eq!(cfg.toggle_key, "L");
        assert!(!cfg.show_timestamps);
        assert!((cfg.panel_width_px - 300.0).abs() < f32::EPSILON);
        assert!((cfg.panel_height_px - 200.0).abs() < f32::EPSILON);
        assert!((cfg.panel_opacity - 0.88).abs() < f32::EPSILON);
        assert_eq!(
            cfg.default_enabled_categories,
            vec![
                "Combat".to_string(),
                "Dialogue".to_string(),
                "Item".to_string(),
                "Exploration".to_string(),
                "System".to_string(),
            ]
        );
    }

    #[test]
    fn test_game_log_config_validates() {
        let mut config = GameConfig::default();
        config.game_log.max_entries = 0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_game_log_config_round_trip() {
        let original = GameLogConfig::default();
        let ron_string = ron::to_string(&original).expect("serialization must succeed");
        let deserialized: GameLogConfig =
            ron::from_str(&ron_string).expect("deserialization must succeed");
        assert_eq!(deserialized, original);
    }

    #[test]
    fn test_game_log_config_validation_success() {
        assert!(GameLogConfig::default().validate().is_ok());
    }

    #[test]
    fn test_game_log_config_validation_empty_toggle_key_fails() {
        let config = GameLogConfig {
            toggle_key: String::new(),
            ..Default::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_game_log_config_validation_invalid_panel_opacity_fails() {
        let config = GameLogConfig {
            panel_opacity: 1.5,
            ..Default::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_game_log_config_validation_empty_default_categories_fails() {
        let config = GameLogConfig {
            default_enabled_categories: vec![],
            ..Default::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_game_config_validates_rest_block() {
        let mut config = GameConfig::default();
        config.rest.full_rest_hours = 0; // invalid
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_game_config_rest_defaults_when_missing_from_ron() {
        // A RON config without a `rest:` block must deserialise with defaults.
        let ron_without_rest = r#"GameConfig(
            graphics: GraphicsConfig(
                resolution: (1280, 720),
                fullscreen: false,
                vsync: true,
                msaa_samples: 4,
                shadow_quality: Medium,
            ),
            audio: AudioConfig(
                master_volume: 0.8,
                music_volume: 0.6,
                sfx_volume: 1.0,
                ambient_volume: 0.5,
                enable_audio: true,
            ),
            controls: ControlsConfig(
                move_forward: ["W", "ArrowUp"],
                move_back: ["S", "ArrowDown"],
                turn_left: ["A", "ArrowLeft"],
                turn_right: ["D", "ArrowRight"],
                interact: ["Space", "E"],
                menu: ["Escape"],
                movement_cooldown: 0.2,
            ),
            camera: CameraConfig(
                mode: FirstPerson,
                eye_height: 0.6,
                fov: 70.0,
                near_clip: 0.1,
                far_clip: 1000.0,
                smooth_rotation: false,
                rotation_speed: 180.0,
                light_height: 5.0,
                light_intensity: 2000000.0,
                light_range: 60.0,
                shadows_enabled: true,
            ),
            game_log: GameLogConfig(
                max_entries: 200,
                visible_by_default: true,
                toggle_key: "L",
                show_timestamps: false,
                panel_width_px: 300.0,
                panel_height_px: 200.0,
                panel_opacity: 0.88,

                default_enabled_categories: ["Combat", "Dialogue", "Item", "Exploration", "System"],
            ),
        )"#;
        let config: GameConfig =
            ron::from_str(ron_without_rest).expect("deserialization must succeed");
        assert_eq!(
            config.rest.full_rest_hours, 12,
            "rest.full_rest_hours must default to 12 when absent"
        );
        assert!(
            (config.rest.rest_encounter_rate_multiplier - 1.0).abs() < f32::EPSILON,
            "rest.rest_encounter_rate_multiplier must default to 1.0 when absent"
        );
    }

    #[test]
    fn test_game_config_default_values() {
        let config = GameConfig::default();

        // Verify graphics defaults match current hardcoded values
        assert_eq!(config.graphics.resolution, (1280, 720));
        assert!(!config.graphics.fullscreen);
        assert!(config.graphics.vsync);
        assert_eq!(config.graphics.msaa_samples, 4);
        assert_eq!(config.graphics.shadow_quality, ShadowQuality::Medium);
        assert!(config.graphics.show_combat_monster_hp_bars);
        assert!(config.graphics.show_minimap);
        assert_eq!(
            config.graphics.terrain_subdivisions,
            DEFAULT_TERRAIN_SUBDIVISIONS
        );
        assert!(config.graphics.terrain_splatting);

        // Verify audio defaults
        assert_eq!(config.audio.master_volume, 0.8);
        assert_eq!(config.audio.music_volume, 0.6);
        assert_eq!(config.audio.sfx_volume, 1.0);
        assert_eq!(config.audio.ambient_volume, 0.5);
        assert!(config.audio.enable_audio);

        // Verify camera defaults match camera.rs hardcoded values
        assert_eq!(config.camera.mode, CameraMode::FirstPerson);
        assert_eq!(config.camera.eye_height, 0.6);
        assert_eq!(config.camera.fov, 70.0);
        assert_eq!(config.camera.near_clip, 0.1);
        assert_eq!(config.camera.far_clip, 1000.0);
        assert!(!config.camera.smooth_rotation);
        assert_eq!(config.camera.rotation_speed, 180.0);
        assert_eq!(config.camera.light_height, 5.0);
        assert_eq!(config.camera.light_intensity, 2_000_000.0);
        assert_eq!(config.camera.light_range, 60.0);
        assert!(config.camera.shadows_enabled);

        // Verify controls defaults
        assert_eq!(config.controls.move_forward, vec!["W", "ArrowUp"]);
        assert_eq!(config.controls.move_back, vec!["S", "ArrowDown"]);
        assert_eq!(config.controls.turn_left, vec!["A", "ArrowLeft"]);
        assert_eq!(config.controls.turn_right, vec!["D", "ArrowRight"]);
        assert_eq!(config.controls.interact, vec!["Space", "E"]);
        assert_eq!(config.controls.menu, vec!["Escape"]);
        assert_eq!(config.controls.automap, vec!["M"]);
        assert_eq!(config.controls.movement_cooldown, 0.2);

        // Verify game log defaults
        assert_eq!(config.game_log.max_entries, 200);
        assert!(config.game_log.visible_by_default);
        assert_eq!(config.game_log.toggle_key, "L");
        assert!(!config.game_log.show_timestamps);
        assert!((config.game_log.panel_width_px - 300.0).abs() < f32::EPSILON);
        assert!((config.game_log.panel_height_px - 200.0).abs() < f32::EPSILON);
        assert!((config.game_log.panel_opacity - 0.88).abs() < f32::EPSILON);
        assert_eq!(
            config.game_log.default_enabled_categories,
            vec![
                "Combat".to_string(),
                "Dialogue".to_string(),
                "Item".to_string(),
                "Exploration".to_string(),
                "System".to_string(),
            ]
        );

        // Verify time defaults
        assert_eq!(config.time.movement_step_seconds, 30);
        assert_eq!(config.time.combat_turn_seconds, 10);
        assert_eq!(config.time.map_transition_seconds, 1800);
        assert_eq!(config.time.portal_transition_seconds, 0);
    }

    // ── TimeConfig tests ──────────────────────────────────────────────────────

    #[test]
    fn test_time_config_default_values() {
        let config = TimeConfig::default();
        assert_eq!(config.movement_step_seconds, 30);
        assert_eq!(config.combat_turn_seconds, 10);
        assert_eq!(config.map_transition_seconds, 1800);
        assert_eq!(config.portal_transition_seconds, 0);
    }

    #[test]
    fn test_time_config_validates() {
        assert!(TimeConfig::default().validate().is_ok());
    }

    #[test]
    fn test_time_config_ron_roundtrip() {
        let config = TimeConfig {
            movement_step_seconds: 60,
            combat_turn_seconds: 20,
            map_transition_seconds: 3600,
            portal_transition_seconds: 5,
        };
        let ron_str = ron::to_string(&config).expect("serialize TimeConfig");
        let deserialized: TimeConfig = ron::from_str(&ron_str).expect("deserialize TimeConfig");
        assert_eq!(config, deserialized);
    }

    #[test]
    fn test_game_config_time_field_default() {
        let config = GameConfig::default();
        assert_eq!(config.time, TimeConfig::default());
    }

    #[test]
    fn test_time_config_deserialization_with_missing_fields() {
        // Only supply one field; the rest should get their serde defaults
        let ron_str = "(movement_step_seconds: 45)";
        let config: TimeConfig = ron::from_str(ron_str).expect("deserialize partial TimeConfig");
        assert_eq!(config.movement_step_seconds, 45);
        assert_eq!(config.combat_turn_seconds, 10);
        assert_eq!(config.map_transition_seconds, 1800);
        assert_eq!(config.portal_transition_seconds, 0);
    }

    #[test]
    fn test_graphics_config_validation_success() {
        let config = GraphicsConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_graphics_config_validation_zero_resolution() {
        let config = GraphicsConfig {
            resolution: (0, 720),
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = GraphicsConfig {
            resolution: (1280, 0),
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_graphics_config_validation_invalid_msaa() {
        let config = GraphicsConfig {
            msaa_samples: 3, // Not a power of 2
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_graphics_config_validation_valid_msaa() {
        let mut config = GraphicsConfig::default();
        for samples in [1, 2, 4, 8, 16] {
            config.msaa_samples = samples;
            assert!(config.validate().is_ok());
        }
    }

    #[test]
    fn test_graphics_config_terrain_subdivisions_validation() {
        for valid in [
            MIN_TERRAIN_SUBDIVISIONS,
            DEFAULT_TERRAIN_SUBDIVISIONS,
            MAX_TERRAIN_SUBDIVISIONS,
        ] {
            let config = GraphicsConfig {
                terrain_subdivisions: valid,
                ..Default::default()
            };
            assert!(
                config.validate().is_ok(),
                "terrain_subdivisions = {valid} should pass validation"
            );
        }

        for invalid in [0, 9] {
            let config = GraphicsConfig {
                terrain_subdivisions: invalid,
                ..Default::default()
            };
            assert!(
                matches!(config.validate(), Err(GameConfigError::ValidationError(_))),
                "terrain_subdivisions = {invalid} should fail validation"
            );
        }
    }

    #[test]
    fn test_audio_config_validation_success() {
        let config = AudioConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_audio_config_validation_out_of_range() {
        let config = AudioConfig {
            master_volume: -0.1,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = AudioConfig {
            master_volume: 1.5,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = AudioConfig {
            master_volume: 0.5,
            music_volume: 2.0,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_audio_config_validation_boundary() {
        let config = AudioConfig {
            master_volume: 0.0,
            ..Default::default()
        };
        assert!(config.validate().is_ok());

        let config = AudioConfig {
            master_volume: 1.0,
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_camera_config_validation_success() {
        let config = CameraConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_camera_config_validation_invalid_eye_height() {
        let config = CameraConfig {
            eye_height: 0.0,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = CameraConfig {
            eye_height: -0.5,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_camera_config_validation_fov_range() {
        let config = CameraConfig {
            fov: 29.0,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = CameraConfig {
            fov: 121.0,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = CameraConfig {
            fov: 30.0,
            ..Default::default()
        };
        assert!(config.validate().is_ok());

        let config = CameraConfig {
            fov: 120.0,
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_camera_config_validation_clip_planes() {
        let config = CameraConfig {
            near_clip: 0.0,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));

        let config = CameraConfig {
            near_clip: 0.1,
            far_clip: 0.05, // Less than near_clip
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_controls_config_inventory_default() {
        let config = ControlsConfig::default();
        assert_eq!(config.inventory, vec!["I".to_string()]);
    }

    #[test]
    fn test_controls_config_validate_empty_inventory_keys() {
        let config = ControlsConfig {
            inventory: vec![],
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_controls_config_validate_non_empty_inventory_keys() {
        assert!(ControlsConfig::default().validate().is_ok());
    }

    #[test]
    fn test_controls_config_validation_success() {
        let config = ControlsConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_controls_config_validation_negative_cooldown() {
        let config = ControlsConfig {
            movement_cooldown: -0.1,
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_controls_config_rest_default() {
        let config = ControlsConfig::default();
        assert_eq!(config.rest, vec!["R".to_string()]);
    }

    #[test]
    fn test_controls_config_default_automap_key() {
        let config = ControlsConfig::default();
        assert_eq!(config.automap, vec!["M".to_string()]);
    }

    #[test]
    fn test_controls_config_validates_empty_rest_list() {
        let config = ControlsConfig {
            rest: vec![],
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_controls_config_validate_non_empty_rest_keys() {
        let config = ControlsConfig {
            rest: vec!["R".to_string()],
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_controls_config_validates_empty_automap_list() {
        let config = ControlsConfig {
            automap: vec![],
            ..Default::default()
        };
        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_controls_config_validate_non_empty_automap_keys() {
        let config = ControlsConfig {
            automap: vec!["M".to_string()],
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_character_sheet_key_default_is_p() {
        let config = ControlsConfig::default();
        assert_eq!(config.character_sheet, vec!["P".to_string()]);
    }

    #[test]
    fn test_character_sheet_key_binding_round_trip() {
        let config = ControlsConfig {
            character_sheet: vec!["F2".to_string(), "KeyP".to_string()],
            ..ControlsConfig::default()
        };
        let ron = ron::to_string(&config).expect("serialize");
        let back: ControlsConfig = ron::from_str(&ron).expect("deserialize");
        assert_eq!(
            back.character_sheet,
            vec!["F2".to_string(), "KeyP".to_string()]
        );
    }

    #[test]
    fn test_controls_config_character_sheet_defaults_when_missing_from_ron() {
        // A RON string that omits `character_sheet` entirely — the serde
        // default must kick in and produce `["P"]`.
        let ron_str = r#"(
            move_forward: ["W", "ArrowUp"],
            move_back: ["S", "ArrowDown"],
            turn_left: ["A", "ArrowLeft"],
            turn_right: ["D", "ArrowRight"],
            interact: ["Space", "E"],
            menu: ["Escape"],
            movement_cooldown: 0.2,
        )"#;
        let config: ControlsConfig = ron::from_str(ron_str).expect("deserialize");
        assert_eq!(config.character_sheet, vec!["P".to_string()]);
    }

    #[test]
    fn test_controls_validation_empty_character_sheet_keys_fails() {
        let config = ControlsConfig {
            character_sheet: vec![],
            ..ControlsConfig::default()
        };
        let result = config.validate();
        assert!(result.is_err());
        if let Err(GameConfigError::ValidationError(msg)) = result {
            assert!(
                msg.contains("character_sheet"),
                "error message should mention character_sheet, got: {msg}"
            );
        }
    }

    #[test]
    fn test_load_valid_config_file() {
        let ron_content = r#"(
            graphics: (
                resolution: (1920, 1080),
                fullscreen: true,
                vsync: false,
                msaa_samples: 8,
                shadow_quality: High,
                show_combat_monster_hp_bars: false,
                show_minimap: false,
                terrain_splatting: false,
            ),
            audio: (
                master_volume: 0.7,
                music_volume: 0.5,
                sfx_volume: 0.9,
                ambient_volume: 0.4,
                enable_audio: true,
            ),
            controls: (
                move_forward: ["W"],
                move_back: ["S"],
                turn_left: ["A"],
                turn_right: ["D"],
                interact: ["E"],
                menu: ["Escape"],
                movement_cooldown: 0.15,
            ),
            camera: (
                mode: FirstPerson,
                eye_height: 0.5,
                fov: 80.0,
                near_clip: 0.1,
                far_clip: 2000.0,
                smooth_rotation: true,
                rotation_speed: 90.0,
                light_height: 6.0,
                light_intensity: 3000000.0,
                light_range: 80.0,
                shadows_enabled: true,
            ),
        )"#;

        let mut temp_file = NamedTempFile::new().unwrap();
        temp_file.write_all(ron_content.as_bytes()).unwrap();
        temp_file.flush().unwrap();

        let config = GameConfig::load_or_default(temp_file.path()).unwrap();

        assert_eq!(config.graphics.resolution, (1920, 1080));
        assert!(config.graphics.fullscreen);
        assert!(!config.graphics.show_combat_monster_hp_bars);
        assert!(!config.graphics.show_minimap);
        assert!(!config.graphics.terrain_splatting);
        assert_eq!(config.audio.master_volume, 0.7);
        assert_eq!(config.camera.fov, 80.0);
    }

    #[test]
    fn test_load_valid_config_file_without_combat_hp_toggle_defaults_true() {
        let ron_content = r#"(
            graphics: (
                resolution: (1024, 768),
                fullscreen: false,
                vsync: true,
                msaa_samples: 4,
                shadow_quality: Medium,
            ),
            audio: (
                master_volume: 0.8,
                music_volume: 0.6,
                sfx_volume: 1.0,
                ambient_volume: 0.5,
                enable_audio: true,
            ),
            controls: (
                move_forward: ["W"],
                move_back: ["S"],
                turn_left: ["A"],
                turn_right: ["D"],
                interact: ["E"],
                menu: ["Escape"],
                movement_cooldown: 0.2,
            ),
            camera: (
                mode: FirstPerson,
                eye_height: 0.6,
                fov: 70.0,
                near_clip: 0.1,
                far_clip: 1000.0,
                smooth_rotation: false,
                rotation_speed: 180.0,
                light_height: 5.0,
                light_intensity: 2000000.0,
                light_range: 60.0,
                shadows_enabled: true,
            ),
        )"#;

        let mut temp_file = NamedTempFile::new().unwrap();
        temp_file.write_all(ron_content.as_bytes()).unwrap();
        temp_file.flush().unwrap();

        let config = GameConfig::load_or_default(temp_file.path()).unwrap();
        assert!(config.graphics.show_combat_monster_hp_bars);
        assert!(config.graphics.show_minimap);
        assert_eq!(
            config.graphics.terrain_subdivisions,
            DEFAULT_TERRAIN_SUBDIVISIONS
        );
        assert!(config.graphics.terrain_splatting);
    }

    #[test]
    fn test_load_invalid_config_returns_error() {
        let invalid_ron = r#"(this is not valid RON"#;

        let mut temp_file = NamedTempFile::new().unwrap();
        temp_file.write_all(invalid_ron.as_bytes()).unwrap();
        temp_file.flush().unwrap();

        let result = GameConfig::load_or_default(temp_file.path());
        assert!(matches!(result, Err(GameConfigError::ParseError(_))));
    }

    #[test]
    fn test_load_missing_config_uses_defaults() {
        let non_existent_path = Path::new("/tmp/this_file_does_not_exist_12345.ron");
        let config = GameConfig::load_or_default(non_existent_path).unwrap();

        assert_eq!(config, GameConfig::default());
    }

    #[test]
    fn test_game_config_validation_propagates_errors() {
        let config = GameConfig {
            graphics: GraphicsConfig {
                resolution: (0, 0),
                ..Default::default()
            },
            ..Default::default()
        };

        assert!(matches!(
            config.validate(),
            Err(GameConfigError::ValidationError(_))
        ));
    }

    #[test]
    fn test_shadow_quality_variants() {
        use ShadowQuality::*;
        let qualities = vec![Low, Medium, High, Ultra];

        for quality in qualities {
            let config = GraphicsConfig {
                shadow_quality: quality,
                ..Default::default()
            };
            assert!(config.validate().is_ok());
        }
    }

    #[test]
    fn test_camera_mode_variants() {
        use CameraMode::*;
        let modes = vec![FirstPerson, Tactical, Isometric];

        for mode in modes {
            let config = CameraConfig {
                mode,
                ..Default::default()
            };
            assert!(config.validate().is_ok());
        }
    }

    #[test]
    fn test_tutorial_config_deserializes_with_inventory_key() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let config_path = std::path::Path::new(manifest_dir).join("data/test_campaign/config.ron");
        let config = GameConfig::load_or_default(&config_path).unwrap();
        assert_eq!(config.controls.inventory, vec!["I".to_string()]);
    }

    #[test]
    fn test_controls_config_ron_roundtrip_includes_inventory() {
        let original = ControlsConfig {
            inventory: vec!["I".to_string(), "F1".to_string()],
            ..Default::default()
        };
        let ron_string = ron::to_string(&original).expect("serialization must succeed");
        let deserialized: ControlsConfig =
            ron::from_str(&ron_string).expect("deserialization must succeed");
        assert_eq!(
            deserialized.inventory,
            vec!["I".to_string(), "F1".to_string()],
            "inventory field must survive a RON round-trip"
        );
    }

    #[test]
    fn test_controls_config_ron_roundtrip_includes_rest() {
        let original = ControlsConfig {
            rest: vec!["R".to_string(), "F5".to_string()],
            ..Default::default()
        };
        let ron_string = ron::to_string(&original).expect("serialization must succeed");
        let deserialized: ControlsConfig =
            ron::from_str(&ron_string).expect("deserialization must succeed");
        assert_eq!(
            deserialized.rest,
            vec!["R".to_string(), "F5".to_string()],
            "rest key bindings must survive RON round-trip"
        );
    }

    #[test]
    fn test_controls_config_ron_roundtrip_includes_automap() {
        let original = ControlsConfig {
            automap: vec!["M".to_string(), "Tab".to_string()],
            ..Default::default()
        };
        let ron_string = ron::to_string(&original).expect("serialization must succeed");
        let deserialized: ControlsConfig =
            ron::from_str(&ron_string).expect("deserialization must succeed");
        assert_eq!(
            deserialized.automap,
            vec!["M".to_string(), "Tab".to_string()],
            "automap key bindings must survive RON round-trip"
        );
    }

    #[test]
    fn test_controls_config_rest_defaults_when_missing_from_ron() {
        // RON that omits the `rest` field — serde default must kick in.
        let ron_without_rest = r#"(
            move_forward: ["W"],
            move_back: ["S"],
            turn_left: ["A"],
            turn_right: ["D"],
            interact: ["E"],
            menu: ["Escape"],
            inventory: ["I"],
            movement_cooldown: 0.2,
        )"#;
        let config: ControlsConfig =
            ron::from_str(ron_without_rest).expect("deserialization must succeed");
        assert_eq!(
            config.rest,
            vec!["R".to_string()],
            "missing `rest` field must default to ['R']"
        );
        assert_eq!(
            config.automap,
            vec!["M".to_string()],
            "missing `automap` field must default to ['M']"
        );
    }

    #[test]
    fn test_graphics_config_serde_show_minimap_default() {
        let ron_without_show_minimap = r#"(
            resolution: (1280, 720),
            fullscreen: false,
            vsync: true,
            msaa_samples: 4,
            shadow_quality: Medium,
            show_combat_monster_hp_bars: true,
        )"#;
        let config: GraphicsConfig =
            ron::from_str(ron_without_show_minimap).expect("deserialization must succeed");
        assert!(
            config.show_minimap,
            "missing `show_minimap` field must default to true"
        );
        assert!(
            config.terrain_splatting,
            "missing `terrain_splatting` field must default to true"
        );
    }

    #[test]
    fn test_graphics_config_terrain_splatting_ron_roundtrip() {
        let original = GraphicsConfig {
            terrain_splatting: false,
            ..Default::default()
        };
        let serialized = ron::to_string(&original).expect("serialization must succeed");
        let deserialized: GraphicsConfig =
            ron::from_str(&serialized).expect("deserialization must succeed");
        assert!(!deserialized.terrain_splatting);
        assert_eq!(original, deserialized);
    }

    #[test]
    fn test_controls_config_automap_defaults_when_missing_from_ron() {
        let ron_without_automap = r#"(
            move_forward: ["W"],
            move_back: ["S"],
            turn_left: ["A"],
            turn_right: ["D"],
            interact: ["E"],
            menu: ["Escape"],
            inventory: ["I"],
            rest: ["R"],
            movement_cooldown: 0.2,
        )"#;
        let config: ControlsConfig =
            ron::from_str(ron_without_automap).expect("deserialization must succeed");
        assert_eq!(
            config.automap,
            vec!["M".to_string()],
            "missing `automap` field must default to ['M']"
        );
    }

    // ── LevelingConfig tests ─────────────────────────────────────────────────

    #[test]
    fn test_leveling_config_default_values() {
        let cfg = LevelingConfig::default();
        assert_eq!(cfg.base_xp, 1000);
        assert_eq!(cfg.xp_multiplier, 1.5);
        assert_eq!(
            cfg.level_up_mode,
            crate::domain::campaign::LevelUpMode::Auto
        );
        assert_eq!(cfg.training_fee_base, 500);
        assert_eq!(cfg.training_fee_multiplier, 1.0);
    }

    #[test]
    fn test_leveling_config_validate_ok() {
        assert!(LevelingConfig::default().validate().is_ok());
    }

    #[test]
    fn test_leveling_config_validate_base_xp_zero_fails() {
        let cfg = LevelingConfig {
            base_xp: 0,
            ..LevelingConfig::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("base_xp"),
            "error must mention base_xp: {err}"
        );
    }

    #[test]
    fn test_leveling_config_validate_xp_multiplier_too_low_fails() {
        let cfg = LevelingConfig {
            xp_multiplier: 0.05,
            ..LevelingConfig::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("xp_multiplier"),
            "error must mention xp_multiplier: {err}"
        );
    }

    #[test]
    fn test_leveling_config_validate_xp_multiplier_at_minimum_ok() {
        let cfg = LevelingConfig {
            xp_multiplier: 0.1,
            ..LevelingConfig::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_leveling_config_validate_fee_multiplier_too_low_fails() {
        let cfg = LevelingConfig {
            training_fee_multiplier: 0.005,
            ..LevelingConfig::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("training_fee_multiplier"),
            "error must mention training_fee_multiplier: {err}"
        );
    }

    #[test]
    fn test_leveling_config_validate_fee_multiplier_at_minimum_ok() {
        let cfg = LevelingConfig {
            training_fee_multiplier: 0.01,
            ..LevelingConfig::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_leveling_config_ron_roundtrip() {
        let cfg = LevelingConfig {
            base_xp: 2000,
            xp_multiplier: 2.0,
            level_up_mode: crate::domain::campaign::LevelUpMode::NpcTrainer,
            training_fee_base: 750,
            training_fee_multiplier: 1.25,
        };
        let ron_str = ron::to_string(&cfg).expect("serialize LevelingConfig");
        let back: LevelingConfig = ron::from_str(&ron_str).expect("deserialize LevelingConfig");
        assert_eq!(back, cfg);
    }

    #[test]
    fn test_leveling_config_missing_fields_use_defaults() {
        // Only supply base_xp; everything else should default.
        let ron_str = r#"(base_xp: 500)"#;
        let cfg: LevelingConfig =
            ron::from_str(ron_str).expect("partial LevelingConfig must deserialize");
        assert_eq!(cfg.base_xp, 500);
        assert_eq!(cfg.xp_multiplier, 1.5);
        assert_eq!(cfg.training_fee_base, 500);
        assert_eq!(cfg.training_fee_multiplier, 1.0);
        assert_eq!(
            cfg.level_up_mode,
            crate::domain::campaign::LevelUpMode::Auto
        );
    }

    #[test]
    fn test_game_config_leveling_field_default() {
        let cfg = GameConfig::default();
        assert_eq!(cfg.leveling.base_xp, 1000);
        assert_eq!(cfg.leveling.xp_multiplier, 1.5);
        assert_eq!(
            cfg.leveling.level_up_mode,
            crate::domain::campaign::LevelUpMode::Auto
        );
    }

    #[test]
    fn test_game_config_validate_propagates_leveling_error() {
        let mut cfg = GameConfig::default();
        cfg.leveling.base_xp = 0;
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("base_xp"),
            "validate must propagate leveling error: {err}"
        );
    }

    #[test]
    fn test_game_config_leveling_defaults_when_missing_from_ron() {
        // A minimal RON that omits the `leveling` block entirely.
        let ron_str = r#"(
            graphics: (
                resolution: (1280, 720),
                fullscreen: false,
                vsync: true,
                msaa_samples: 4,
                shadow_quality: Medium,
            ),
            audio: (
                master_volume: 0.8,
                music_volume: 0.6,
                sfx_volume: 1.0,
                ambient_volume: 0.5,
                enable_audio: true,
            ),
            controls: (
                move_forward: ["W"],
                move_back: ["S"],
                turn_left: ["A"],
                turn_right: ["D"],
                interact: ["E"],
                menu: ["Escape"],
                inventory: ["I"],
                rest: ["R"],
                automap: ["M"],
                spell_book: ["B"],
                movement_cooldown: 0.2,
            ),
            camera: (
                mode: FirstPerson,
                eye_height: 0.6,
                fov: 70.0,
                near_clip: 0.1,
                far_clip: 1000.0,
                smooth_rotation: false,
                rotation_speed: 180.0,
                light_height: 5.0,
                light_intensity: 2000000.0,
                light_range: 60.0,
                shadows_enabled: true,
            ),
        )"#;
        let config: GameConfig =
            ron::from_str(ron_str).expect("GameConfig without leveling must deserialize");
        assert_eq!(
            config.leveling,
            LevelingConfig::default(),
            "missing leveling block must produce defaults"
        );
    }

    #[test]
    fn test_controls_config_character_select_defaults() {
        let config = ControlsConfig::default();
        assert_eq!(config.character_select_1, vec!["1".to_string()]);
        assert_eq!(config.character_select_2, vec!["2".to_string()]);
        assert_eq!(config.character_select_3, vec!["3".to_string()]);
        assert_eq!(config.character_select_4, vec!["4".to_string()]);
        assert_eq!(config.character_select_5, vec!["5".to_string()]);
        assert_eq!(config.character_select_6, vec!["6".to_string()]);
    }

    #[test]
    fn test_controls_validation_empty_character_select_key_fails() {
        for (idx, config) in [
            ControlsConfig {
                character_select_1: vec![],
                ..ControlsConfig::default()
            },
            ControlsConfig {
                character_select_2: vec![],
                ..ControlsConfig::default()
            },
            ControlsConfig {
                character_select_3: vec![],
                ..ControlsConfig::default()
            },
            ControlsConfig {
                character_select_4: vec![],
                ..ControlsConfig::default()
            },
            ControlsConfig {
                character_select_5: vec![],
                ..ControlsConfig::default()
            },
            ControlsConfig {
                character_select_6: vec![],
                ..ControlsConfig::default()
            },
        ]
        .iter()
        .enumerate()
        {
            let result = config.validate();
            assert!(
                result.is_err(),
                "character_select_{} empty list must fail validation",
                idx + 1
            );
            if let Err(GameConfigError::ValidationError(ref msg)) = result {
                assert!(
                    msg.contains(&format!("character_select_{}", idx + 1)),
                    "error message should mention character_select_{}, got: {msg}",
                    idx + 1
                );
            }
        }
    }

    #[test]
    fn test_controls_config_character_select_defaults_when_missing_from_ron() {
        // A RON string without any character_select_* fields — serde defaults must kick in.
        let ron_str = r#"(
            move_forward: ["W", "ArrowUp"],
            move_back: ["S", "ArrowDown"],
            turn_left: ["A", "ArrowLeft"],
            turn_right: ["D", "ArrowRight"],
            interact: ["Space", "E"],
            menu: ["Escape"],
            movement_cooldown: 0.2,
        )"#;
        let config: ControlsConfig = ron::from_str(ron_str).expect("deserialize");
        assert_eq!(config.character_select_1, vec!["1".to_string()]);
        assert_eq!(config.character_select_6, vec!["6".to_string()]);
    }

    // ── FontConfig tests ──────────────────────────────────────────────────────

    #[test]
    fn test_font_config_default_both_none() {
        let cfg = FontConfig::default();
        assert!(cfg.dialogue_font.is_none());
        assert!(cfg.game_menu_font.is_none());
    }

    #[test]
    fn test_font_config_validate_none_fields_ok() {
        assert!(FontConfig::default().validate().is_ok());
    }

    #[test]
    fn test_font_config_validate_valid_ttf_path_ok() {
        let cfg = FontConfig {
            dialogue_font: Some("fonts/foo.ttf".to_string()),
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_font_config_validate_invalid_extension_fails() {
        let cfg = FontConfig {
            dialogue_font: Some("fonts/foo.otf".to_string()),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains(".ttf"),
            "error must mention .ttf: {err}"
        );
    }

    #[test]
    fn test_font_config_validate_absolute_path_fails() {
        let cfg = FontConfig {
            dialogue_font: Some("/usr/share/fonts/foo.ttf".to_string()),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("relative"),
            "error must mention relative path: {err}"
        );
    }

    #[test]
    fn test_font_config_validate_traversal_path_fails() {
        let cfg = FontConfig {
            dialogue_font: Some("fonts/../secret.ttf".to_string()),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains(".."),
            "error must mention '..': {err}"
        );
    }

    #[test]
    fn test_font_config_validate_missing_fonts_prefix_fails() {
        let cfg = FontConfig {
            dialogue_font: Some("myfile.ttf".to_string()),
            ..Default::default()
        };
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("fonts/"),
            "error must mention 'fonts/' prefix: {err}"
        );
    }

    #[test]
    fn test_font_config_ron_roundtrip_both_none() {
        let original = FontConfig::default();
        let ron_str = ron::to_string(&original).expect("serialize FontConfig");
        let back: FontConfig = ron::from_str(&ron_str).expect("deserialize FontConfig");
        assert_eq!(back, original);
    }

    #[test]
    fn test_font_config_ron_roundtrip_dialogue_only() {
        let original = FontConfig {
            dialogue_font: Some("fonts/dialogue.ttf".to_string()),
            game_menu_font: None,
        };
        let ron_str = ron::to_string(&original).expect("serialize FontConfig");
        let back: FontConfig = ron::from_str(&ron_str).expect("deserialize FontConfig");
        assert_eq!(back.dialogue_font, Some("fonts/dialogue.ttf".to_string()));
        assert!(back.game_menu_font.is_none());
    }

    #[test]
    fn test_font_config_ron_roundtrip_both_set() {
        let original = FontConfig {
            dialogue_font: Some("fonts/dialogue.ttf".to_string()),
            game_menu_font: Some("fonts/menu.ttf".to_string()),
        };
        let ron_str = ron::to_string(&original).expect("serialize FontConfig");
        let back: FontConfig = ron::from_str(&ron_str).expect("deserialize FontConfig");
        assert_eq!(back, original);
    }

    #[test]
    fn test_game_config_fonts_field_default() {
        assert_eq!(GameConfig::default().fonts, FontConfig::default());
    }

    #[test]
    fn test_game_config_fonts_defaults_when_missing_from_ron() {
        // A minimal RON that omits the `fonts` block entirely.
        let ron_str = r#"(
            graphics: (
                resolution: (1280, 720),
                fullscreen: false,
                vsync: true,
                msaa_samples: 4,
                shadow_quality: Medium,
            ),
            audio: (
                master_volume: 0.8,
                music_volume: 0.6,
                sfx_volume: 1.0,
                ambient_volume: 0.5,
                enable_audio: true,
            ),
            controls: (
                move_forward: ["W"],
                move_back: ["S"],
                turn_left: ["A"],
                turn_right: ["D"],
                interact: ["E"],
                menu: ["Escape"],
                inventory: ["I"],
                rest: ["R"],
                automap: ["M"],
                spell_book: ["B"],
                movement_cooldown: 0.2,
            ),
            camera: (
                mode: FirstPerson,
                eye_height: 0.6,
                fov: 70.0,
                near_clip: 0.1,
                far_clip: 1000.0,
                smooth_rotation: false,
                rotation_speed: 180.0,
                light_height: 5.0,
                light_intensity: 2000000.0,
                light_range: 60.0,
                shadows_enabled: true,
            ),
        )"#;
        let config: GameConfig =
            ron::from_str(ron_str).expect("GameConfig without fonts must deserialize");
        assert_eq!(
            config.fonts,
            FontConfig::default(),
            "missing fonts block must produce defaults"
        );
    }

    #[test]
    fn test_game_config_validate_propagates_font_error() {
        let mut cfg = GameConfig::default();
        cfg.fonts.dialogue_font = Some("/absolute/path/font.ttf".to_string());
        let err = cfg.validate().unwrap_err();
        assert!(
            err.to_string().contains("relative"),
            "validate must propagate font error: {err}"
        );
    }

    // ── AudioManifest tests ───────────────────────────────────────────────────

    #[test]
    fn test_audio_manifest_resolve_sfx_returns_mapped_value_when_present() {
        let mut manifest = AudioManifest::default();
        manifest
            .sfx_mappings
            .insert("combat_hit".to_string(), "sounds/impact.ogg".to_string());
        assert_eq!(
            manifest.resolve_sfx("combat_hit"),
            Some("sounds/impact.ogg")
        );
    }

    #[test]
    fn test_audio_manifest_resolve_sfx_returns_none_when_absent() {
        let manifest = AudioManifest::default();
        assert_eq!(manifest.resolve_sfx("combat_hit"), None);
    }

    #[test]
    fn test_audio_manifest_resolve_music_returns_mapped_value_when_present() {
        let mut manifest = AudioManifest::default();
        manifest
            .music_tracks
            .insert("combat_theme".to_string(), "music/battle.ogg".to_string());
        assert_eq!(
            manifest.resolve_music("combat_theme"),
            Some("music/battle.ogg")
        );
    }

    #[test]
    fn test_audio_manifest_resolve_music_returns_none_when_absent() {
        let manifest = AudioManifest::default();
        assert_eq!(manifest.resolve_music("combat_theme"), None);
    }

    #[test]
    fn test_audio_manifest_well_known_sfx_ids_contains_five_entries() {
        let ids = AudioManifest::well_known_sfx_ids();
        assert_eq!(ids.len(), 5, "expected exactly 5 well-known SFX IDs");
        assert!(ids.contains(&"combat_hit"));
        assert!(ids.contains(&"combat_miss"));
        assert!(ids.contains(&"combat_heal"));
        assert!(ids.contains(&"spell_fizzle"));
        assert!(ids.contains(&"victory_fanfare"));
    }

    #[test]
    fn test_audio_manifest_well_known_music_ids_contains_two_entries() {
        let ids = AudioManifest::well_known_music_ids();
        assert_eq!(
            ids.len(),
            2,
            "expected exactly 2 well-known music track IDs"
        );
        assert!(ids.contains(&"combat_theme"));
        assert!(ids.contains(&"exploration_theme"));
    }

    #[test]
    fn test_audio_manifest_default_is_empty_maps() {
        let manifest = AudioManifest::default();
        assert!(
            manifest.sfx_mappings.is_empty(),
            "default AudioManifest must have no SFX mappings"
        );
        assert!(
            manifest.music_tracks.is_empty(),
            "default AudioManifest must have no music track mappings"
        );
    }

    #[test]
    fn test_audio_manifest_ron_roundtrip() {
        let ron_str = r#"(
            sfx_mappings: {
                "combat_hit": "sounds/impact.ogg",
                "combat_miss": "sounds/whoosh.ogg",
            },
            music_tracks: {
                "combat_theme": "music/battle.ogg",
            },
        )"#;
        let manifest: AudioManifest =
            ron::from_str(ron_str).expect("AudioManifest must parse from RON");
        assert_eq!(
            manifest.resolve_sfx("combat_hit"),
            Some("sounds/impact.ogg")
        );
        assert_eq!(
            manifest.resolve_sfx("combat_miss"),
            Some("sounds/whoosh.ogg")
        );
        assert_eq!(
            manifest.resolve_music("combat_theme"),
            Some("music/battle.ogg")
        );
        let serialized = ron::to_string(&manifest).expect("AudioManifest must serialize to RON");
        let back: AudioManifest =
            ron::from_str(&serialized).expect("AudioManifest must round-trip through RON");
        assert_eq!(manifest, back);
    }
}
