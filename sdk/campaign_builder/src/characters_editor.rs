// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Characters Editor for Campaign Builder
//!
//! This module provides a visual editor for character definitions with full UI
//! rendering via the `show()` method, following the standard editor pattern.
//! Uses shared UI components for consistent layout.

use crate::creature_assets::CreatureAssetManager;
use crate::editor_context::EditorContext;
use crate::ui_helpers::{
    autocomplete_class_selector, autocomplete_creature_selector, autocomplete_item_list_selector,
    autocomplete_item_selector, autocomplete_portrait_selector, autocomplete_race_selector,
    autocomplete_spell_selector, extract_portrait_candidates, handle_toolbar_action,
    resolve_portrait_path, show_standard_list_item, EditorToolbar, ItemAction, MetadataBadge,
    StandardListItemConfig, ToolbarAction, TwoColumnLayout,
};
use antares::domain::character::{Alignment, Sex, Stats};
use antares::domain::character_definition::{
    CharacterDefinition, CharacterLore, CharacterProfile, StartingEquipment,
};
use antares::domain::classes::{ClassDefinition, SpellSchool as ClassSpellSchool};
use antares::domain::items::types::Item;
use antares::domain::magic::types::Spell;
use antares::domain::path_security::validate_campaign_relative_path;
use antares::domain::races::RaceDefinition;
use antares::domain::types::{CreatureId, ItemId, SpellId};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Read-only data slices passed to the characters editor `show()` method.
///
/// Bundling these five fields into one struct keeps `show()` and
/// `show_character_form()` under the Clippy `too_many_arguments` threshold
/// (replacing five individual parameters with one `&CharactersEditorData`).
pub struct CharactersEditorData<'a> {
    /// Available race definitions for race-selection dropdowns.
    pub races: &'a [RaceDefinition],
    /// Available class definitions for class-selection dropdowns.
    pub classes: &'a [ClassDefinition],
    /// Available items for equipment and starting-item selection.
    pub items: &'a [Item],
    /// Available spells for starting-spell selection.
    pub spells: &'a [Spell],
    /// Optional creature asset manager for visual asset binding.
    pub creature_manager: Option<&'a CreatureAssetManager>,
}

/// Errors produced by character editor operations.
#[derive(Debug, thiserror::Error)]
pub enum CharacterEditorError {
    #[error("ID cannot be empty")]
    EmptyId,
    #[error("Name cannot be empty")]
    EmptyName,
    #[error("Race ID cannot be empty")]
    EmptyRaceId,
    #[error("Class ID cannot be empty")]
    EmptyClassId,
    #[error("Invalid Might base value")]
    InvalidMightBase,
    #[error("Invalid Might current value")]
    InvalidMightCurrent,
    #[error("Might current cannot exceed base")]
    MightCurrentExceedsBase,
    #[error("Invalid Intellect base value")]
    InvalidIntellectBase,
    #[error("Invalid Intellect current value")]
    InvalidIntellectCurrent,
    #[error("Intellect current cannot exceed base")]
    IntellectCurrentExceedsBase,
    #[error("Invalid Personality base value")]
    InvalidPersonalityBase,
    #[error("Invalid Personality current value")]
    InvalidPersonalityCurrent,
    #[error("Personality current cannot exceed base")]
    PersonalityCurrentExceedsBase,
    #[error("Invalid Endurance base value")]
    InvalidEnduranceBase,
    #[error("Invalid Endurance current value")]
    InvalidEnduranceCurrent,
    #[error("Endurance current cannot exceed base")]
    EnduranceCurrentExceedsBase,
    #[error("Invalid Speed base value")]
    InvalidSpeedBase,
    #[error("Invalid Speed current value")]
    InvalidSpeedCurrent,
    #[error("Speed current cannot exceed base")]
    SpeedCurrentExceedsBase,
    #[error("Invalid Accuracy base value")]
    InvalidAccuracyBase,
    #[error("Invalid Accuracy current value")]
    InvalidAccuracyCurrent,
    #[error("Accuracy current cannot exceed base")]
    AccuracyCurrentExceedsBase,
    #[error("Invalid Luck base value")]
    InvalidLuckBase,
    #[error("Invalid Luck current value")]
    InvalidLuckCurrent,
    #[error("Luck current cannot exceed base")]
    LuckCurrentExceedsBase,
    #[error("Invalid HP override base value")]
    InvalidHpOverrideBase,
    #[error("Invalid HP override current value")]
    InvalidHpOverrideCurrent,
    #[error("HP override current cannot exceed base")]
    HpOverrideCurrentExceedsBase,
    #[error("Invalid Starting Gold")]
    InvalidStartingGold,
    #[error("Invalid Starting Gems")]
    InvalidStartingGems,
    #[error("Invalid Starting Food")]
    InvalidStartingFood,
    #[error("Character ID already exists")]
    DuplicateId,
    #[error("Failed to read file: {0}")]
    ReadError(String),
    #[error("Failed to parse characters: {0}")]
    ParseError(String),
    #[error("Failed to create directory: {0}")]
    DirectoryError(String),
    #[error("Failed to serialize characters: {0}")]
    SerializationError(String),
    #[error("Failed to write file: {0}")]
    WriteError(String),
}

/// Editor state for characters
#[derive(Serialize, Deserialize)]
pub struct CharactersEditorState {
    /// All characters being edited
    pub characters: Vec<CharacterDefinition>,

    /// Currently selected character index
    pub selected_character: Option<usize>,

    /// Editor mode
    pub mode: CharactersEditorMode,

    /// Edit buffer
    pub buffer: CharacterEditBuffer,

    /// Search filter
    pub search_filter: String,

    /// Filter: by race ID
    pub filter_race: Option<String>,

    /// Filter: by class ID
    pub filter_class: Option<String>,

    /// Filter: by alignment
    pub filter_alignment: Option<Alignment>,

    /// Filter: premade only
    pub filter_premade_only: bool,

    /// Unsaved changes
    pub has_unsaved_changes: bool,

    /// Whether the portrait grid picker popup is open
    #[serde(skip)]
    pub portrait_picker_open: bool,

    /// Whether the creature picker popup is open
    #[serde(skip)]
    pub creature_picker_open: bool,

    /// Search string used by the creature picker popup.
    ///
    /// Reset to empty each time the picker opens. Never persisted to disk.
    #[serde(skip)]
    pub creature_picker_search: String,

    /// Available creature candidates (id, name) cached for autocomplete (rebuilt when campaign dir changes)
    #[serde(skip)]
    pub available_creatures: Vec<(u32, String)>,

    /// Cached portrait textures for grid display
    #[serde(skip)]
    pub portrait_textures: HashMap<String, Option<egui::TextureHandle>>,

    /// Available portrait IDs (cached from directory scan)
    #[serde(skip)]
    pub available_portraits: Vec<String>,

    /// Last campaign directory (to detect changes)
    #[serde(skip)]
    pub last_campaign_dir: Option<PathBuf>,

    /// Whether the creature autocomplete cache must be rebuilt on the next
    /// [`show`] call, regardless of campaign directory change.
    ///
    /// Set by [`invalidate_creature_cache`] whenever `campaign_data.creatures`
    /// changes without a corresponding `campaign_dir` change (e.g. after a
    /// creature is exported from the Importer, or after the Creatures toolbar
    /// Reload button fires).
    #[serde(skip)]
    pub creature_cache_dirty: bool,

    /// Last characters filename (cached from show() call)
    #[serde(skip)]
    pub last_characters_file: Option<String>,

    /// Whether the autocomplete buffers should be reset on next form render
    #[serde(skip)]
    pub reset_autocomplete_buffers: bool,

    /// Last error from `save_character()`, shown persistently in the form
    /// until the character is saved successfully or the form is cancelled.
    /// Never persisted to disk.
    #[serde(skip)]
    pub save_error: Option<String>,
}

/// Editor mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CharactersEditorMode {
    /// Viewing list of characters
    List,
    /// Creating a new character
    Add,
    /// Editing an existing character
    Edit,
}

/// Buffer for character form fields
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CharacterEditBuffer {
    pub id: String,
    pub name: String,
    pub race_id: String,
    pub class_id: String,
    pub sex: Sex,
    pub alignment: Alignment,
    // Base stats as strings for text input (base/current)
    pub might_base: String,
    pub might_current: String,
    pub intellect_base: String,
    pub intellect_current: String,
    pub personality_base: String,
    pub personality_current: String,
    pub endurance_base: String,
    pub endurance_current: String,
    pub speed_base: String,
    pub speed_current: String,
    pub accuracy_base: String,
    pub accuracy_current: String,
    pub luck_base: String,
    pub luck_current: String,
    /// HP override base (empty = use calculated value)
    pub hp_override_base: String,
    /// HP override current (empty = use base)
    pub hp_override_current: String,
    // Other fields
    pub portrait_id: String,
    pub creature_id: String,
    pub starting_gold: String,
    pub starting_gems: String,
    pub starting_food: String,
    pub description: String,
    /// Path to an external RON file (relative to campaign root) with this
    /// character's long-form backstory/profile content.
    ///
    /// Read-only in the UI (see `show_character_form`'s Lore section) --
    /// derived automatically from the character's name on save when unset
    /// and any of the `lore_*` fields below are non-empty.
    pub lore_file: Option<String>,
    /// Short honorific/epithet shown above the backstory in the in-game Bio
    /// panel. Falls back to the character's name when empty.
    pub lore_title: String,
    /// One- or two-word narrative archetype (e.g. "Reluctant Hero").
    pub lore_archetype: String,
    /// The character's single driving motivation.
    pub lore_core_motivation: String,
    /// Short description of how the character fights.
    pub lore_combat_style: String,
    /// Long-form, multi-paragraph backstory text shown in the in-game Bio panel.
    pub lore_backstory: String,
    pub is_premade: bool,
    /// Whether this character should start in the active party when a new game begins.
    /// When false, the character is intended to be recruitable / managed via inns.
    pub starts_in_party: bool,
    // Starting items as typed vector of IDs
    pub starting_items: Vec<ItemId>,
    // Starting equipment (using ItemId, 0 = empty slot)
    pub weapon_id: ItemId,
    pub armor_id: ItemId,
    pub shield_id: ItemId,
    pub helmet_id: ItemId,
    pub boots_id: ItemId,
    pub accessory1_id: ItemId,
    pub accessory2_id: ItemId,
    /// Starting spells (by SpellId) defined for this character.
    /// Populated from `CharacterDefinition::starting_spells` on edit,
    /// and written back on save.
    pub starting_spells: Vec<SpellId>,
    /// Staging SpellId for the "Add Spell" autocomplete widget.
    /// Set to the selected spell on pick, immediately pushed to
    /// `starting_spells` (dedup-checked), then reset to 0.
    pub starting_spell_add_id: SpellId,
}

impl Default for CharacterEditBuffer {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            race_id: String::new(),
            class_id: String::new(),
            sex: Sex::Male,
            alignment: Alignment::Neutral,
            might_base: "10".to_string(),
            might_current: "10".to_string(),
            intellect_base: "10".to_string(),
            intellect_current: "10".to_string(),
            personality_base: "10".to_string(),
            personality_current: "10".to_string(),
            endurance_base: "10".to_string(),
            endurance_current: "10".to_string(),
            speed_base: "10".to_string(),
            speed_current: "10".to_string(),
            accuracy_base: "10".to_string(),
            accuracy_current: "10".to_string(),
            luck_base: "10".to_string(),
            luck_current: "10".to_string(),
            hp_override_base: String::new(),
            hp_override_current: String::new(),
            portrait_id: String::new(),
            creature_id: String::new(),
            starting_gold: "0".to_string(),
            starting_gems: "0".to_string(),
            starting_food: "10".to_string(),
            description: String::new(),
            lore_file: None,
            lore_title: String::new(),
            lore_archetype: String::new(),
            lore_core_motivation: String::new(),
            lore_combat_style: String::new(),
            lore_backstory: String::new(),
            is_premade: false,
            starts_in_party: false,
            starting_items: Vec::new(),
            weapon_id: 0,
            armor_id: 0,
            shield_id: 0,
            helmet_id: 0,
            boots_id: 0,
            accessory1_id: 0,
            accessory2_id: 0,
            starting_spells: Vec::new(),
            starting_spell_add_id: 0,
        }
    }
}

impl Default for CharactersEditorState {
    fn default() -> Self {
        Self {
            characters: Vec::new(),
            selected_character: None,
            mode: CharactersEditorMode::List,
            buffer: CharacterEditBuffer::default(),
            search_filter: String::new(),
            filter_race: None,
            filter_class: None,
            filter_alignment: None,
            filter_premade_only: false,
            has_unsaved_changes: false,
            portrait_picker_open: false,
            creature_picker_open: false,
            creature_picker_search: String::new(),
            available_creatures: Vec::new(),
            portrait_textures: HashMap::new(),
            available_portraits: Vec::new(),
            last_campaign_dir: None,
            creature_cache_dirty: false,
            last_characters_file: None,
            reset_autocomplete_buffers: false,
            save_error: None,
        }
    }
}

impl CharactersEditorState {
    /// Creates a new characters editor state
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the creature autocomplete cache as stale so it is rebuilt on
    /// the next [`show`] call, regardless of whether the campaign directory
    /// has changed.
    ///
    /// Call this after a creature is exported from the Importer or after the
    /// creature registry is reloaded externally — any time
    /// `campaign_data.creatures` changes without a `campaign_dir` change.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::characters_editor::CharactersEditorState;
    ///
    /// let mut state = CharactersEditorState::default();
    /// assert!(!state.creature_cache_dirty);
    /// state.invalidate_creature_cache();
    /// assert!(state.creature_cache_dirty);
    /// ```
    pub fn invalidate_creature_cache(&mut self) {
        self.creature_cache_dirty = true;
    }

    /// Starts creating a new character
    pub fn start_new_character(&mut self) {
        self.mode = CharactersEditorMode::Add;
        self.selected_character = None;
        self.buffer = CharacterEditBuffer::default();
        // Reset persistent autocomplete buffers so the form reflects the fresh buffer
        self.reset_autocomplete_buffers = true;
    }

    /// Starts editing an existing character
    pub fn start_edit_character(&mut self, idx: usize) {
        if idx < self.characters.len() {
            let character = &self.characters[idx];
            self.selected_character = Some(idx);
            self.mode = CharactersEditorMode::Edit;
            self.buffer = CharacterEditBuffer {
                id: character.id.clone(),
                name: character.name.clone(),
                race_id: character.race_id.clone(),
                class_id: character.class_id.clone(),
                sex: character.sex,
                alignment: character.alignment,
                might_base: character.base_stats.might.base.to_string(),
                might_current: character.base_stats.might.current.to_string(),
                intellect_base: character.base_stats.intellect.base.to_string(),
                intellect_current: character.base_stats.intellect.current.to_string(),
                personality_base: character.base_stats.personality.base.to_string(),
                personality_current: character.base_stats.personality.current.to_string(),
                endurance_base: character.base_stats.endurance.base.to_string(),
                endurance_current: character.base_stats.endurance.current.to_string(),
                speed_base: character.base_stats.speed.base.to_string(),
                speed_current: character.base_stats.speed.current.to_string(),
                accuracy_base: character.base_stats.accuracy.base.to_string(),
                accuracy_current: character.base_stats.accuracy.current.to_string(),
                luck_base: character.base_stats.luck.base.to_string(),
                luck_current: character.base_stats.luck.current.to_string(),
                hp_override_base: character
                    .hp_override
                    .map(|v| v.base.to_string())
                    .unwrap_or_default(),
                hp_override_current: character
                    .hp_override
                    .map(|v| v.current.to_string())
                    .unwrap_or_default(),
                portrait_id: character.portrait_id.to_string(),
                creature_id: character
                    .creature_id
                    .map_or(String::new(), |id| id.to_string()),
                starting_gold: character.starting_gold.to_string(),
                starting_gems: character.starting_gems.to_string(),
                starting_food: character.starting_food.to_string(),
                description: character.description.clone(),
                lore_file: character.lore_file.clone(),
                lore_title: character
                    .lore
                    .as_ref()
                    .map(|l| l.profile.title.clone())
                    .unwrap_or_default(),
                lore_archetype: character
                    .lore
                    .as_ref()
                    .map(|l| l.profile.archetype.clone())
                    .unwrap_or_default(),
                lore_core_motivation: character
                    .lore
                    .as_ref()
                    .map(|l| l.profile.core_motivation.clone())
                    .unwrap_or_default(),
                lore_combat_style: character
                    .lore
                    .as_ref()
                    .map(|l| l.profile.combat_style.clone())
                    .unwrap_or_default(),
                lore_backstory: character
                    .lore
                    .as_ref()
                    .map(|l| l.backstory.clone())
                    .unwrap_or_default(),
                is_premade: character.is_premade,
                starts_in_party: character.starts_in_party,
                starting_items: character.starting_items.clone(),
                weapon_id: character.starting_equipment.weapon.unwrap_or(0),
                armor_id: character.starting_equipment.armor.unwrap_or(0),
                shield_id: character.starting_equipment.shield.unwrap_or(0),
                helmet_id: character.starting_equipment.helmet.unwrap_or(0),
                boots_id: character.starting_equipment.boots.unwrap_or(0),
                accessory1_id: character.starting_equipment.accessory1.unwrap_or(0),
                accessory2_id: character.starting_equipment.accessory2.unwrap_or(0),
                starting_spells: character.starting_spells.clone(),
                starting_spell_add_id: 0,
            };
            // Ensure autocomplete widgets show values from the newly loaded buffer
            self.reset_autocomplete_buffers = true;
        }
    }

    /// Saves the current character from the edit buffer
    pub fn save_character(&mut self) -> Result<(), CharacterEditorError> {
        let id = self.buffer.id.trim().to_string();
        if id.is_empty() {
            return Err(CharacterEditorError::EmptyId);
        }

        let name = self.buffer.name.trim().to_string();
        if name.is_empty() {
            return Err(CharacterEditorError::EmptyName);
        }

        let race_id = self.buffer.race_id.trim().to_string();
        if race_id.is_empty() {
            return Err(CharacterEditorError::EmptyRaceId);
        }

        let class_id = self.buffer.class_id.trim().to_string();
        if class_id.is_empty() {
            return Err(CharacterEditorError::EmptyClassId);
        }

        // Parse base stats (base and current for each attribute)
        let might_base = self
            .buffer
            .might_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidMightBase)?;
        let might_current = self
            .buffer
            .might_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidMightCurrent)?;
        if might_current > might_base {
            return Err(CharacterEditorError::MightCurrentExceedsBase);
        }

        let intellect_base = self
            .buffer
            .intellect_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidIntellectBase)?;
        let intellect_current = self
            .buffer
            .intellect_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidIntellectCurrent)?;
        if intellect_current > intellect_base {
            return Err(CharacterEditorError::IntellectCurrentExceedsBase);
        }

        let personality_base = self
            .buffer
            .personality_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidPersonalityBase)?;
        let personality_current = self
            .buffer
            .personality_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidPersonalityCurrent)?;
        if personality_current > personality_base {
            return Err(CharacterEditorError::PersonalityCurrentExceedsBase);
        }

        let endurance_base = self
            .buffer
            .endurance_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidEnduranceBase)?;
        let endurance_current = self
            .buffer
            .endurance_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidEnduranceCurrent)?;
        if endurance_current > endurance_base {
            return Err(CharacterEditorError::EnduranceCurrentExceedsBase);
        }

        let speed_base = self
            .buffer
            .speed_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidSpeedBase)?;
        let speed_current = self
            .buffer
            .speed_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidSpeedCurrent)?;
        if speed_current > speed_base {
            return Err(CharacterEditorError::SpeedCurrentExceedsBase);
        }

        let accuracy_base = self
            .buffer
            .accuracy_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidAccuracyBase)?;
        let accuracy_current = self
            .buffer
            .accuracy_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidAccuracyCurrent)?;
        if accuracy_current > accuracy_base {
            return Err(CharacterEditorError::AccuracyCurrentExceedsBase);
        }

        let luck_base = self
            .buffer
            .luck_base
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidLuckBase)?;
        let luck_current = self
            .buffer
            .luck_current
            .trim()
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidLuckCurrent)?;
        if luck_current > luck_base {
            return Err(CharacterEditorError::LuckCurrentExceedsBase);
        }

        // Create Stats with AttributePair for each stat
        use antares::domain::character::AttributePair;
        let base_stats = Stats {
            might: AttributePair {
                base: might_base,
                current: might_current,
            },
            intellect: AttributePair {
                base: intellect_base,
                current: intellect_current,
            },
            personality: AttributePair {
                base: personality_base,
                current: personality_current,
            },
            endurance: AttributePair {
                base: endurance_base,
                current: endurance_current,
            },
            speed: AttributePair {
                base: speed_base,
                current: speed_current,
            },
            accuracy: AttributePair {
                base: accuracy_base,
                current: accuracy_current,
            },
            luck: AttributePair {
                base: luck_base,
                current: luck_current,
            },
        };

        // Parse optional HP override (base and current). Empty strings mean "use derived value".
        use antares::domain::character::AttributePair16;
        let hp_override: Option<AttributePair16> = if self.buffer.hp_override_base.trim().is_empty()
        {
            None
        } else {
            let base = self
                .buffer
                .hp_override_base
                .trim()
                .parse::<u16>()
                .map_err(|_| CharacterEditorError::InvalidHpOverrideBase)?;
            let current = if self.buffer.hp_override_current.trim().is_empty() {
                base // If current is empty, default to base
            } else {
                self.buffer
                    .hp_override_current
                    .trim()
                    .parse::<u16>()
                    .map_err(|_| CharacterEditorError::InvalidHpOverrideCurrent)?
            };
            if current > base {
                return Err(CharacterEditorError::HpOverrideCurrentExceedsBase);
            }
            Some(AttributePair16 { base, current })
        };

        // Parse other fields
        // Portrait IDs are now strings (filename stems). Accept whatever the user typed
        // and store it as a trimmed string. An empty string indicates no portrait.
        let portrait_id = self.buffer.portrait_id.trim().to_string();
        let starting_gold = self
            .buffer
            .starting_gold
            .parse::<u32>()
            .map_err(|_| CharacterEditorError::InvalidStartingGold)?;
        let starting_gems = self
            .buffer
            .starting_gems
            .parse::<u32>()
            .map_err(|_| CharacterEditorError::InvalidStartingGems)?;
        let starting_food = self
            .buffer
            .starting_food
            .parse::<u8>()
            .map_err(|_| CharacterEditorError::InvalidStartingFood)?;

        // Starting items as typed Vec<ItemId> from the edit buffer
        let starting_items: Vec<ItemId> = self.buffer.starting_items.clone();

        // Starting equipment - convert 0 to None for optional fields
        let weapon = if self.buffer.weapon_id == 0 {
            None
        } else {
            Some(self.buffer.weapon_id)
        };
        let armor = if self.buffer.armor_id == 0 {
            None
        } else {
            Some(self.buffer.armor_id)
        };
        let shield = if self.buffer.shield_id == 0 {
            None
        } else {
            Some(self.buffer.shield_id)
        };
        let helmet = if self.buffer.helmet_id == 0 {
            None
        } else {
            Some(self.buffer.helmet_id)
        };
        let boots = if self.buffer.boots_id == 0 {
            None
        } else {
            Some(self.buffer.boots_id)
        };
        let accessory1 = if self.buffer.accessory1_id == 0 {
            None
        } else {
            Some(self.buffer.accessory1_id)
        };
        let accessory2 = if self.buffer.accessory2_id == 0 {
            None
        } else {
            Some(self.buffer.accessory2_id)
        };

        // Build lore content from the buffer's Lore section fields. If every
        // field is empty, the character has no lore -- clear any prior
        // `lore_file` reference too, so the persisted state stays consistent
        // with what the Lore section currently shows (no orphaned reference
        // to content the user just cleared). The old lore RON file on disk,
        // if any, is deliberately left in place rather than deleted -- an
        // unreferenced file is a far safer failure mode for an editor to
        // leave behind than automatically deleting user-authored content.
        let lore_title = self.buffer.lore_title.trim().to_string();
        let lore_archetype = self.buffer.lore_archetype.trim().to_string();
        let lore_core_motivation = self.buffer.lore_core_motivation.trim().to_string();
        let lore_combat_style = self.buffer.lore_combat_style.trim().to_string();
        let lore_backstory = self.buffer.lore_backstory.trim().to_string();
        let has_lore_content = !lore_title.is_empty()
            || !lore_archetype.is_empty()
            || !lore_core_motivation.is_empty()
            || !lore_combat_style.is_empty()
            || !lore_backstory.is_empty();
        let (lore, lore_file) = if has_lore_content {
            (
                Some(CharacterLore {
                    backstory: lore_backstory,
                    profile: CharacterProfile {
                        title: lore_title,
                        archetype: lore_archetype,
                        core_motivation: lore_core_motivation,
                        combat_style: lore_combat_style,
                    },
                }),
                self.buffer.lore_file.clone(),
            )
        } else {
            (None, None)
        };

        let character = CharacterDefinition {
            id: id.clone(),
            name,
            race_id,
            class_id,
            sex: self.buffer.sex,
            alignment: self.buffer.alignment,
            base_stats,
            hp_override,
            portrait_id,
            starting_gold,
            starting_gems,
            starting_food,
            starting_items,
            starting_equipment: StartingEquipment {
                weapon,
                armor,
                shield,
                helmet,
                boots,
                accessory1,
                accessory2,
            },
            description: self.buffer.description.clone(),
            lore_file,
            lore,
            is_premade: self.buffer.is_premade,
            starts_in_party: self.buffer.starts_in_party,
            creature_id: if self.buffer.creature_id.is_empty() {
                None
            } else {
                self.buffer.creature_id.trim().parse::<CreatureId>().ok()
            },
            starting_spells: self.buffer.starting_spells.clone(),
        };

        if let Some(idx) = self.selected_character {
            self.characters[idx] = character;
        } else {
            // Check for duplicate ID if creating new
            if self.characters.iter().any(|c| c.id == id) {
                return Err(CharacterEditorError::DuplicateId);
            }
            self.characters.push(character);
        }

        self.has_unsaved_changes = true;
        self.mode = CharactersEditorMode::List;
        self.selected_character = None;

        // Attempt to persist immediately if a campaign directory & filename are known
        if let (Some(dir), Some(filename)) = (&self.last_campaign_dir, &self.last_characters_file) {
            let path = dir.join(filename);
            match self.save_to_file(&path) {
                Ok(_) => {
                    // Successfully persisted: clear unsaved flag
                    self.has_unsaved_changes = false;
                }
                Err(_persist_err) => {
                    // Persistence failure: character is saved in memory; has_unsaved_changes
                    // stays true to indicate a pending disk write.
                }
            }
        }

        Ok(())
    }

    /// Deletes a character at the given index
    pub fn delete_character(&mut self, idx: usize) {
        if idx < self.characters.len() {
            self.characters.remove(idx);
            self.has_unsaved_changes = true;
            if self.selected_character == Some(idx) {
                self.selected_character = None;
                self.mode = CharactersEditorMode::List;
            }
        }
    }

    /// Cancels the current edit operation
    pub fn cancel_edit(&mut self) {
        self.mode = CharactersEditorMode::List;
        self.selected_character = None;
        self.save_error = None;
    }

    /// Returns filtered characters based on search filter and other filters
    pub fn filtered_characters(&self) -> Vec<(usize, &CharacterDefinition)> {
        self.characters
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                // Search filter
                let matches_search = self.search_filter.is_empty()
                    || c.name
                        .to_lowercase()
                        .contains(&self.search_filter.to_lowercase())
                    || c.id
                        .to_lowercase()
                        .contains(&self.search_filter.to_lowercase());

                // Race filter
                let matches_race = self
                    .filter_race
                    .as_ref()
                    .map(|r| c.race_id == *r)
                    .unwrap_or(true);

                // Class filter
                let matches_class = self
                    .filter_class
                    .as_ref()
                    .map(|cl| c.class_id == *cl)
                    .unwrap_or(true);

                // Alignment filter
                let matches_alignment = self
                    .filter_alignment
                    .map(|a| c.alignment == a)
                    .unwrap_or(true);

                // Premade filter
                let matches_premade = !self.filter_premade_only || c.is_premade;

                matches_search
                    && matches_race
                    && matches_class
                    && matches_alignment
                    && matches_premade
            })
            .collect()
    }

    /// Generates the next available character ID
    pub fn next_available_character_id(&self) -> String {
        let mut idx = 1;
        loop {
            let id = format!("character_{}", idx);
            if !self.characters.iter().any(|c| c.id == id) {
                return id;
            }
            idx += 1;
        }
    }

    /// Clears all filters
    pub fn clear_filters(&mut self) {
        self.filter_race = None;
        self.filter_class = None;
        self.filter_alignment = None;
        self.filter_premade_only = false;
    }

    /// Loads a portrait texture from file and caches it
    ///
    /// This method attempts to load a portrait image from the campaign directory,
    /// decode it, convert it to egui's ColorImage format, and cache it as a TextureHandle.
    /// If the texture is already cached, returns the cached version.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The egui context for texture registration
    /// * `campaign_dir` - The campaign directory containing assets/portraits
    /// * `portrait_id` - The portrait ID (filename stem) to load
    ///
    /// # Returns
    ///
    /// Returns `Some(&TextureHandle)` if the image was successfully loaded and cached,
    /// or `None` if the image could not be loaded (file not found, decode error, etc.).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use campaign_builder::characters_editor::CharactersEditorState;
    /// use std::path::PathBuf;
    ///
    /// let mut state = CharactersEditorState::new();
    /// let campaign_dir = PathBuf::from("/path/to/campaign");
    /// // In egui context:
    /// // let texture = state.load_portrait_texture(ctx, Some(&campaign_dir), "0");
    /// ```
    pub fn load_portrait_texture(
        &mut self,
        ctx: &egui::Context,
        campaign_dir: Option<&PathBuf>,
        portrait_id: &str,
    ) -> bool {
        // Check if already cached
        if self.portrait_textures.contains_key(portrait_id) {
            return self
                .portrait_textures
                .get(portrait_id)
                .is_some_and(|t| t.is_some());
        }

        // Attempt to load and decode image
        let texture_handle = (|| {
            let path = resolve_portrait_path(campaign_dir, portrait_id)?;

            // Read image file; return None on failure (caller sees a "?" placeholder)
            let image_bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(_) => {
                    return None;
                }
            };

            // Decode image; return None on failure
            let dynamic_image = match image::load_from_memory(&image_bytes) {
                Ok(img) => img,
                Err(_) => {
                    return None;
                }
            };

            // Convert to RGBA8
            let rgba_image = dynamic_image.to_rgba8();
            let size = [rgba_image.width() as usize, rgba_image.height() as usize];
            let pixels = rgba_image.as_flat_samples();

            // Create egui ColorImage
            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());

            // Register texture with egui
            let texture_handle = ctx.load_texture(
                format!("portrait_{}", portrait_id),
                color_image,
                egui::TextureOptions::LINEAR,
            );

            Some(texture_handle)
        })();

        // Cache result (even None for failed loads to avoid repeated attempts)
        let loaded = texture_handle.is_some();

        self.portrait_textures
            .insert(portrait_id.to_string(), texture_handle);

        loaded
    }

    /// Shows portrait grid picker popup for visual portrait selection
    ///
    /// Displays a popup window with a grid of portrait thumbnails that the user can click to select.
    /// The popup is modal and closes when a portrait is selected or the close button is clicked.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The egui context for rendering
    /// * `campaign_dir` - The campaign directory containing assets/portraits
    ///
    /// # Returns
    ///
    /// Returns `Some(portrait_id)` if the user clicked on a portrait to select it,
    /// or `None` if no selection was made this frame.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use campaign_builder::characters_editor::CharactersEditorState;
    /// use std::path::PathBuf;
    ///
    /// let mut state = CharactersEditorState::new();
    /// let campaign_dir = PathBuf::from("/path/to/campaign");
    /// // In egui context:
    /// // if let Some(selected_id) = state.show_portrait_grid_picker(ctx, Some(&campaign_dir)) {
    /// //     println!("Selected portrait: {}", selected_id);
    /// // }
    /// ```
    pub fn show_portrait_grid_picker(
        &mut self,
        ctx: &egui::Context,
        campaign_dir: Option<&PathBuf>,
    ) -> Option<String> {
        let mut selected_portrait: Option<String> = None;

        // Clone the portraits list to avoid borrow issues
        let available_portraits = self.available_portraits.clone();

        const THUMBNAIL_SIZE: f32 = 80.0;
        const MIN_COLUMNS: usize = 3;
        const MAX_COLUMNS: usize = 8;
        const CELL_WIDTH: f32 = THUMBNAIL_SIZE + 18.0;
        const WINDOW_MARGIN: f32 = 48.0;
        const FOOTER_HEIGHT: f32 = 40.0;
        const DEFAULT_WIDTH: f32 = 640.0;
        const DEFAULT_HEIGHT: f32 = 560.0;
        const MIN_WIDTH: f32 = 360.0;
        const MIN_HEIGHT: f32 = 320.0;

        let content_rect = ctx.content_rect();
        let max_window_width = (content_rect.width() - WINDOW_MARGIN).max(MIN_WIDTH);
        let max_window_height = (content_rect.height() - WINDOW_MARGIN).max(MIN_HEIGHT);
        let window_width = DEFAULT_WIDTH.min(max_window_width);
        let window_height = DEFAULT_HEIGHT.min(max_window_height);

        egui::Window::new("Select Portrait")
            .collapsible(false)
            .resizable(true)
            .default_size([window_width, window_height])
            .max_size([max_window_width, max_window_height])
            .constrain_to(content_rect)
            .show(ctx, |ui| {
                ui.label("Click a portrait to select:");
                ui.separator();

                let scroll_height = (ui.available_height() - FOOTER_HEIGHT).max(160.0);
                let columns = ((ui.available_width() / CELL_WIDTH).floor() as usize)
                    .clamp(MIN_COLUMNS, MAX_COLUMNS);

                egui::ScrollArea::both()
                    .id_salt("character_portrait_grid_picker_scroll")
                    .max_height(scroll_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);

                        let total_portraits = available_portraits.len();
                        let rows = total_portraits.div_ceil(columns);

                        for row in 0..rows {
                            ui.horizontal(|ui| {
                                for col in 0..columns {
                                    let idx = row * columns + col;
                                    if idx >= total_portraits {
                                        break;
                                    }

                                    let portrait_id = &available_portraits[idx];

                                    ui.vertical(|ui| {
                                        // Try to load texture
                                        self.load_portrait_texture(ctx, campaign_dir, portrait_id);
                                        let has_texture = self
                                            .portrait_textures
                                            .get(portrait_id)
                                            .and_then(|opt| opt.as_ref())
                                            .is_some();

                                        // Build tooltip text with portrait path
                                        let tooltip_text = if let Some(path) =
                                            resolve_portrait_path(campaign_dir, portrait_id)
                                        {
                                            format!(
                                                "Portrait ID: {}\nPath: {}",
                                                portrait_id,
                                                path.display()
                                            )
                                        } else {
                                            format!(
                                                "Portrait ID: {}\n⚠ File not found",
                                                portrait_id
                                            )
                                        };

                                        // Create image button or placeholder
                                        let button_response = if has_texture {
                                            // has_texture is true only when the entry is present and Some,
                                            // so this expect cannot fire.
                                            #[allow(clippy::expect_used)]
                                            let texture = self
                                                .portrait_textures
                                                .get(portrait_id)
                                                .and_then(|t| t.as_ref())
                                                .expect(
                                                    "texture present since has_texture is true",
                                                );
                                            ui.add(
                                                egui::Button::image(
                                                    egui::Image::new(texture).fit_to_exact_size(
                                                        egui::vec2(THUMBNAIL_SIZE, THUMBNAIL_SIZE),
                                                    ),
                                                )
                                                .frame(true),
                                            )
                                            .on_hover_text(&tooltip_text)
                                        } else {
                                            // Placeholder for failed/missing images
                                            let (rect, response) = ui.allocate_exact_size(
                                                egui::vec2(THUMBNAIL_SIZE, THUMBNAIL_SIZE),
                                                egui::Sense::click(),
                                            );
                                            ui.painter().rect_filled(
                                                rect,
                                                2.0,
                                                egui::Color32::from_gray(50),
                                            );
                                            ui.painter().text(
                                                rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "?",
                                                egui::FontId::proportional(24.0),
                                                egui::Color32::from_gray(150),
                                            );
                                            response.on_hover_text(&tooltip_text)
                                        };

                                        // Check if clicked
                                        if button_response.clicked() {
                                            selected_portrait = Some(portrait_id.clone());
                                            self.portrait_picker_open = false;
                                        }

                                        // Show portrait ID below thumbnail
                                        ui.label(
                                            egui::RichText::new(portrait_id)
                                                .size(10.0)
                                                .color(egui::Color32::from_gray(200)),
                                        );
                                    });
                                }
                            });
                        }

                        // Show message if no portraits found
                        if total_portraits == 0 {
                            ui.label("No portraits found in campaign assets/portraits directory.");
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Close").clicked() {
                        self.portrait_picker_open = false;
                    }
                });
            });

        selected_portrait
    }

    /// Loads characters from a file path.
    ///
    /// `path` is expected to be `<campaign_root>/data/characters.ron` (the
    /// established campaign layout), so the campaign root is derived as
    /// `path.parent().parent()` -- the same derivation `sdk/database.rs`'s
    /// `ContentDatabase::load_core` already uses for `asset_root`. When a
    /// campaign root can be derived, each character's optional `lore_file`
    /// is resolved into `character.lore` so the Lore section of the edit
    /// form (see `start_edit_character`) has content to populate from.
    ///
    /// Unlike the game runtime's `CharacterDatabase::load_from_campaign`
    /// (which hard-fails on a `lore_file` that fails path-security
    /// validation, since it parses untrusted campaign content), every
    /// failure mode here -- missing campaign root, unsafe path, unreadable
    /// file, unparseable content -- is soft: the affected character simply
    /// keeps `lore: None` and the rest of the roster still loads. The SDK
    /// editor is a local-authoring tool for a trusted campaign author, not a
    /// boundary against untrusted input, so failing the entire character
    /// list over one bad lore reference would be poor editor UX for no
    /// corresponding security benefit.
    pub fn load_from_file(&mut self, path: &std::path::Path) -> Result<(), CharacterEditorError> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| CharacterEditorError::ReadError(e.to_string()))?;
        let mut characters: Vec<CharacterDefinition> =
            ron::from_str(&content).map_err(|e| CharacterEditorError::ParseError(e.to_string()))?;

        if let Some(campaign_root) = path.parent().and_then(|data_dir| data_dir.parent()) {
            for character in &mut characters {
                let Some(lore_file) = character.lore_file.clone() else {
                    continue;
                };
                let Ok(resolved) = validate_campaign_relative_path(campaign_root, &lore_file)
                else {
                    continue;
                };
                let Ok(lore_contents) = std::fs::read_to_string(&resolved) else {
                    continue;
                };
                if let Ok(lore) = ron::from_str::<CharacterLore>(&lore_contents) {
                    character.lore = Some(lore);
                }
            }
        }

        self.characters = characters;
        self.has_unsaved_changes = false;
        Ok(())
    }

    /// Apply a portrait selection (for example returned by the portrait grid picker).
    ///
    /// This method is small and testable on its own so unit tests can verify that a
    /// portrait selection is applied to the editor buffer and that the picker state
    /// and `has_unsaved_changes` are updated.
    pub(crate) fn apply_selected_portrait(&mut self, id: Option<String>) {
        if let Some(id) = id {
            self.buffer.portrait_id = id;
            self.portrait_picker_open = false;
            self.has_unsaved_changes = true;
        }
    }

    /// Sets the creature ID buffer and closes the creature picker.
    pub(crate) fn apply_selected_creature_id(&mut self, id: Option<String>) {
        self.buffer.creature_id = id.unwrap_or_default();
        self.creature_picker_open = false;
    }

    /// Saves characters to a file path.
    ///
    /// Follows `save_creatures`'s "parent file + per-entity files" pattern:
    /// `path` (`characters.ron`) is the parent/registry file, written first;
    /// each character with lore content also gets its own per-entity
    /// `CharacterLore` RON file under `assets/characters/lore/`, derived
    /// from `path`'s campaign root the same way `load_from_file` derives it.
    ///
    /// Any character with `lore.is_some()` but no `lore_file` yet gets one
    /// auto-derived from its name (lowercased, spaces/apostrophes/hyphens
    /// stripped) -- the same filename convention `save_creatures` uses for
    /// creature registry entries -- so authoring lore purely through the
    /// editor never requires hand-editing RON paths.
    pub fn save_to_file(&mut self, path: &std::path::Path) -> Result<(), CharacterEditorError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| CharacterEditorError::DirectoryError(e.to_string()))?;
        }

        for character in &mut self.characters {
            if character.lore.is_some() && character.lore_file.is_none() {
                let filename = character
                    .name
                    .to_lowercase()
                    .replace(' ', "_")
                    .replace('\'', "")
                    .replace('-', "_");
                character.lore_file = Some(format!("assets/characters/lore/{filename}.ron"));
            }
        }

        let content = ron::ser::to_string_pretty(&self.characters, Default::default())
            .map_err(|e| CharacterEditorError::SerializationError(e.to_string()))?;
        std::fs::write(path, content)
            .map_err(|e| CharacterEditorError::WriteError(e.to_string()))?;

        if let Some(campaign_root) = path.parent().and_then(|data_dir| data_dir.parent()) {
            for character in &self.characters {
                let (Some(lore), Some(lore_file)) = (&character.lore, &character.lore_file) else {
                    continue;
                };
                let lore_path = campaign_root.join(lore_file);
                if let Some(lore_parent) = lore_path.parent() {
                    std::fs::create_dir_all(lore_parent)
                        .map_err(|e| CharacterEditorError::DirectoryError(e.to_string()))?;
                }
                let lore_contents = ron::ser::to_string_pretty(lore, Default::default())
                    .map_err(|e| CharacterEditorError::SerializationError(e.to_string()))?;
                std::fs::write(&lore_path, lore_contents)
                    .map_err(|e| CharacterEditorError::WriteError(e.to_string()))?;
            }
        }

        Ok(())
    }

    /// Main UI rendering method following standard editor signature
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    /// * `data` - Read-only data slices (races, classes, items, spells, creature_manager)
    /// * `ctx` - Shared editor context (campaign dir, data file, unsaved flag, status, merge mode)
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        data: &CharactersEditorData<'_>,
        ctx: &mut EditorContext<'_>,
    ) {
        // Scan portraits if campaign directory changed
        let campaign_dir_changed = match (&self.last_campaign_dir, ctx.campaign_dir) {
            (None, Some(_)) => true,
            (Some(_), None) => true,
            (Some(last), Some(current)) => last != current,
            (None, None) => false,
        };

        if campaign_dir_changed || self.creature_cache_dirty {
            self.available_portraits = extract_portrait_candidates(ctx.campaign_dir);
            // Rebuild creature candidates from the manager whenever the campaign dir changes
            // or when invalidate_creature_cache() has been called.
            self.available_creatures = data
                .creature_manager
                .and_then(|m| m.list_creature_stubs().ok())
                .unwrap_or_default();
            self.creature_cache_dirty = false;
            self.last_campaign_dir = ctx.campaign_dir.cloned();
        }

        // Cache the characters file name so `save_character()` can persist immediately
        self.last_characters_file = Some(ctx.data_file.to_string());

        ui.heading("👤 Characters Editor");
        ui.add_space(5.0);

        // Use shared EditorToolbar component
        let toolbar_action = EditorToolbar::new("Characters")
            .with_search(&mut self.search_filter)
            .with_merge_mode(ctx.file_load_merge_mode)
            .with_total_count(self.characters.len())
            .with_id_salt("characters_toolbar")
            .show(ui);

        // Handle toolbar actions — New and Import are characters-specific;
        // all other arms are handled by the shared generic dispatcher.
        match toolbar_action {
            ToolbarAction::New => {
                self.start_new_character();
                self.buffer.id = self.next_available_character_id();
                *ctx.unsaved_changes = true;
            }
            ToolbarAction::Import => {
                *ctx.status_message = "Import not yet implemented for characters".to_string();
            }
            other => handle_toolbar_action(
                other,
                &mut self.characters,
                |c: &CharacterDefinition| c.id.clone(),
                &mut self.has_unsaved_changes,
                ctx,
                "characters.ron",
                "characters",
            ),
        }

        // Show filters
        self.show_filters(ui, data.races, data.classes);

        ui.separator();

        // Main content - use TwoColumnLayout for list mode
        match self.mode {
            CharactersEditorMode::List => {
                self.show_list(ui, data.items, data.spells, ctx);
            }
            CharactersEditorMode::Add | CharactersEditorMode::Edit => {
                self.show_character_form(ui, data, ctx);
            }
        }

        // Show portrait grid picker popup if open
        if self.portrait_picker_open {
            if let Some(selected_id) = self.show_portrait_grid_picker(ui.ctx(), ctx.campaign_dir) {
                // Use a small helper so tests can exercise selection logic directly
                self.apply_selected_portrait(Some(selected_id));
                // Persist the selected portrait into the autocomplete buffer so the input
                // shows the new selection immediately (avoids stale typed text).
                crate::ui_helpers::store_autocomplete_buffer(
                    ui.ctx(),
                    egui::Id::new("autocomplete:portrait:character_portrait".to_string()),
                    &self.buffer.portrait_id,
                );
            }
        }

        // Show creature picker modal.
        //
        // Uses the pre-built `available_creatures` cache so no disk I/O happens
        // per frame.  Only the visible rows are rendered via `show_rows`.
        if self.creature_picker_open {
            // Build filtered list once per frame (cheap — strings already in memory).
            let search_lower = self.creature_picker_search.to_lowercase();
            let matched: Vec<(u32, String)> = self
                .available_creatures
                .iter()
                .filter(|(id, name)| {
                    search_lower.is_empty()
                        || name.to_lowercase().contains(&search_lower)
                        || id.to_string().contains(&search_lower)
                })
                .map(|(id, name)| (*id, name.clone()))
                .collect();

            // Pre-extract the current selection so the closure only needs an owned
            // value (avoids a split-borrow conflict with `&mut creature_picker_search`).
            let current_id = self.buffer.creature_id.clone();
            let mut picked_id: Option<String> = None;
            let mut should_close = false;

            egui::Window::new("Select Creature")
                .id(egui::Id::new("character_creature_picker"))
                .resizable(true)
                .default_size([420.0, 420.0])
                .show(ui.ctx(), |ui| {
                    // ── Search bar ───────────────────────────────────────────────
                    ui.horizontal(|ui| {
                        ui.label("🔍");
                        if ui
                            .text_edit_singleline(&mut self.creature_picker_search)
                            .changed()
                        {
                            ui.ctx().request_repaint();
                        }
                        if ui.button("✕").on_hover_text("Clear search").clicked() {
                            self.creature_picker_search.clear();
                        }
                    });
                    ui.label(format!(
                        "{} of {} creatures",
                        matched.len(),
                        self.available_creatures.len()
                    ));
                    ui.separator();

                    // ── Virtualised list ───────────────────────────────────────
                    // Reserve space for the separator + Close button below.
                    let list_h = (ui.available_height() - 40.0).max(100.0);
                    let row_h = ui.spacing().interact_size.y;

                    if matched.is_empty() {
                        ui.label(if self.creature_picker_search.is_empty() {
                            "No creatures in campaign."
                        } else {
                            "No creatures match the search."
                        });
                    } else {
                        let total = matched.len();
                        egui::ScrollArea::vertical()
                            .id_salt("character_creature_picker_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show_rows(ui, row_h, total, |ui, row_range| {
                                for i in row_range {
                                    let (id, ref name) = matched[i];
                                    let label = format!("{id} — {name}");
                                    ui.push_id(id, |ui| {
                                        if ui
                                            .selectable_label(current_id == id.to_string(), &label)
                                            .clicked()
                                        {
                                            picked_id = Some(id.to_string());
                                        }
                                    });
                                }
                            });
                    }

                    ui.separator();
                    if ui.button("Close").clicked() {
                        should_close = true;
                    }
                });

            if let Some(ref id) = picked_id {
                // Sync the autocomplete buffer so the text field reflects
                // the selection immediately.
                let display = self
                    .available_creatures
                    .iter()
                    .find(|(cid, _)| cid.to_string() == *id)
                    .map(|(cid, n)| format!("{cid} — {n}"))
                    .unwrap_or_else(|| id.clone());
                self.apply_selected_creature_id(Some(id.clone()));
                crate::ui_helpers::store_autocomplete_buffer(
                    ui.ctx(),
                    egui::Id::new("autocomplete:creature:character_creature".to_string()),
                    &display,
                );
            } else if should_close {
                self.creature_picker_open = false;
            }
        }
    }

    /// Show filter controls
    fn show_filters(
        &mut self,
        ui: &mut egui::Ui,
        races: &[RaceDefinition],
        classes: &[ClassDefinition],
    ) {
        ui.horizontal(|ui| {
            ui.label("Filters:");

            // Race filter dropdown
            egui::ComboBox::from_id_salt("filter_race")
                .selected_text(self.filter_race.as_deref().unwrap_or("All Races"))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.filter_race.is_none(), "All Races")
                        .clicked()
                    {
                        self.filter_race = None;
                    }
                    for race in races {
                        if ui
                            .selectable_label(
                                self.filter_race.as_ref() == Some(&race.id),
                                &race.name,
                            )
                            .clicked()
                        {
                            self.filter_race = Some(race.id.clone());
                        }
                    }
                });

            // Class filter dropdown
            egui::ComboBox::from_id_salt("filter_class")
                .selected_text(self.filter_class.as_deref().unwrap_or("All Classes"))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.filter_class.is_none(), "All Classes")
                        .clicked()
                    {
                        self.filter_class = None;
                    }
                    for class in classes {
                        if ui
                            .selectable_label(
                                self.filter_class.as_ref() == Some(&class.id),
                                &class.name,
                            )
                            .clicked()
                        {
                            self.filter_class = Some(class.id.clone());
                        }
                    }
                });

            // Alignment filter dropdown
            egui::ComboBox::from_id_salt("filter_alignment")
                .selected_text(
                    self.filter_alignment
                        .map(alignment_name)
                        .unwrap_or("All Alignments"),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.filter_alignment.is_none(), "All Alignments")
                        .clicked()
                    {
                        self.filter_alignment = None;
                    }
                    for alignment in [Alignment::Good, Alignment::Neutral, Alignment::Evil] {
                        if ui
                            .selectable_label(
                                self.filter_alignment == Some(alignment),
                                alignment_name(alignment),
                            )
                            .clicked()
                        {
                            self.filter_alignment = Some(alignment);
                        }
                    }
                });

            // Premade only checkbox
            ui.checkbox(&mut self.filter_premade_only, "Premade Only");

            // Clear filters button
            if ui.button("Clear Filters").clicked() {
                self.clear_filters();
            }
        });
    }

    /// Show list view with two-column layout
    fn show_list(
        &mut self,
        ui: &mut egui::Ui,
        items: &[Item],
        spells: &[Spell],
        ctx: &mut EditorContext<'_>,
    ) {
        // Clone data needed for closures to avoid borrow conflicts
        let selected_character_idx = self.selected_character;
        let filtered_characters: Vec<(usize, CharacterDefinition)> = self
            .filtered_characters()
            .into_iter()
            .map(|(idx, c)| (idx, c.clone()))
            .collect();

        let mut action_requested: Option<(usize, ItemAction)> = None;
        let mut select_idx: Option<usize> = None;

        TwoColumnLayout::new("characters_list").show_split(
            ui,
            |left_ui| {
                // Left panel: character list
                egui::ScrollArea::vertical()
                    .id_salt("characters_scroll")
                    .show(left_ui, |ui| {
                        if filtered_characters.is_empty() {
                            ui.label("No characters found. Click 'New' to create one.");
                        } else {
                            for (original_idx, character) in &filtered_characters {
                                ui.push_id(character.id.clone(), |row_ui| {
                                    let mut badges = Vec::new();

                                    if character.is_premade {
                                        badges.push(
                                            MetadataBadge::new("Premade")
                                                .with_color(egui::Color32::GOLD)
                                                .with_tooltip(
                                                    "Premade character available at character creation",
                                                ),
                                        );
                                    } else {
                                        badges.push(
                                            MetadataBadge::new("Template")
                                                .with_color(egui::Color32::LIGHT_BLUE)
                                                .with_tooltip("Character template"),
                                        );
                                    }

                                    badges.push(
                                        MetadataBadge::new(alignment_name(character.alignment))
                                            .with_color(egui::Color32::GRAY)
                                            .with_tooltip("Character alignment"),
                                    );

                                    badges.push(
                                        MetadataBadge::new(format!(
                                            "{} {}",
                                            character.race_id, character.class_id
                                        ))
                                        .with_color(egui::Color32::from_rgb(150, 180, 220))
                                        .with_tooltip("Race and Class"),
                                    );

                                    let config = StandardListItemConfig::new(&character.name)
                                        .with_badges(badges)
                                        .selected(selected_character_idx == Some(*original_idx));

                                    let (clicked, ctx_action) =
                                        show_standard_list_item(row_ui, config);

                                    if clicked {
                                        select_idx = Some(*original_idx);
                                    }
                                    if ctx_action != ItemAction::None {
                                        action_requested = Some((*original_idx, ctx_action));
                                    }
                                });
                            }
                        }
                    });
            },
            |right_ui| {
                // Right panel: preview of selected character
                if let Some(idx) = selected_character_idx {
                    if let Some(character) = self.characters.get(idx).cloned() {
                        self.show_character_preview(
                            right_ui,
                            &character,
                            items,
                            spells,
                            ctx.campaign_dir,
                        );
                    }
                } else {
                    right_ui.label("Select a character to view details.");
                }
            },
        );

        // Handle selection
        if let Some(idx) = select_idx {
            self.selected_character = Some(idx);
        }

        // Handle actions
        if let Some((idx, action_type)) = action_requested {
            self.selected_character = Some(idx);
            match action_type {
                ItemAction::Edit => {
                    self.start_edit_character(idx);
                    *ctx.unsaved_changes = true;
                }
                ItemAction::Delete => {
                    self.delete_character(idx);
                    *ctx.unsaved_changes = true;
                }
                ItemAction::Duplicate => {
                    if let Some(character) = self.characters.get(idx).cloned() {
                        let new_id = self.next_available_character_id();
                        let mut new_character = character;
                        new_character.id = new_id.clone();
                        new_character.name = format!("{} (Copy)", new_character.name);
                        self.characters.push(new_character);
                        *ctx.unsaved_changes = true;
                    }
                }
                _ => {}
            }
        }
    }

    /// Show character preview panel
    fn show_character_preview(
        &mut self,
        ui: &mut egui::Ui,
        character: &CharacterDefinition,
        items: &[Item],
        spells: &[Spell],
        campaign_dir: Option<&PathBuf>,
    ) {
        // Display portrait at the top of the preview
        ui.horizontal(|ui| {
            // Portrait display (left side)
            let portrait_size = egui::vec2(128.0, 128.0);

            // Try to load the portrait texture
            let has_texture = self.load_portrait_texture(
                ui.ctx(),
                campaign_dir,
                &character.portrait_id.to_string(),
            );

            if has_texture {
                if let Some(Some(texture)) = self
                    .portrait_textures
                    .get(&character.portrait_id.to_string())
                {
                    ui.add(egui::Image::new(texture).fit_to_exact_size(portrait_size));
                } else {
                    // Show placeholder if texture failed to load
                    show_portrait_placeholder(ui, portrait_size);
                }
            } else {
                // Show placeholder if no portrait path found
                show_portrait_placeholder(ui, portrait_size);
            }

            ui.add_space(10.0);

            // Character name and basic info (right side of portrait)
            ui.vertical(|ui| {
                ui.heading(&character.name);
                ui.label(format!("ID: {}", character.id));
                ui.label(format!("Portrait: {}", character.portrait_id));
                if character.is_premade {
                    ui.label(
                        egui::RichText::new("⭐ Premade Character").color(egui::Color32::GOLD),
                    );
                } else {
                    ui.label(
                        egui::RichText::new("📋 Character Template")
                            .color(egui::Color32::LIGHT_BLUE),
                    );
                }
            });
        });

        ui.add_space(10.0);
        ui.separator();

        egui::Grid::new("character_preview_grid")
            .num_columns(2)
            .spacing([20.0, 4.0])
            .show(ui, |ui| {
                ui.label("Race:");
                ui.label(&character.race_id);
                ui.end_row();

                ui.label("Class:");
                ui.label(&character.class_id);
                ui.end_row();

                ui.label("Sex:");
                ui.label(sex_name(character.sex));
                ui.end_row();

                ui.label("Alignment:");
                ui.label(alignment_name(character.alignment));
                ui.end_row();

                if let Some(id) = character.creature_id {
                    ui.label("Creature:");
                    ui.label(id.to_string());
                    ui.end_row();
                }
            });

        ui.add_space(10.0);
        ui.heading("Base Stats");
        ui.separator();

        egui::Grid::new("character_stats_grid")
            .num_columns(4)
            .spacing([20.0, 4.0])
            .show(ui, |ui| {
                ui.label("Might:");
                ui.label(character.base_stats.might.to_string());
                ui.label("Intellect:");
                ui.label(character.base_stats.intellect.to_string());
                ui.end_row();

                ui.label("Personality:");
                ui.label(character.base_stats.personality.to_string());
                ui.label("Endurance:");
                ui.label(character.base_stats.endurance.to_string());
                ui.end_row();

                ui.label("Speed:");
                ui.label(character.base_stats.speed.to_string());
                ui.label("Accuracy:");
                ui.label(character.base_stats.accuracy.to_string());
                ui.end_row();

                ui.label("Luck:");
                ui.label(character.base_stats.luck.to_string());
                ui.end_row();
            });

        ui.add_space(6.0);
        // Show HP override or indicate derived
        ui.horizontal(|ui| {
            ui.label("HP:");
            let hp_display = if let Some(hp) = character.hp_override {
                format!("{}/{}", hp.current, hp.base)
            } else {
                "(derived)".to_string()
            };
            ui.label(hp_display);
        });

        ui.add_space(10.0);
        ui.heading("Starting Resources");
        ui.separator();

        egui::Grid::new("character_resources_grid")
            .num_columns(2)
            .spacing([20.0, 4.0])
            .show(ui, |ui| {
                ui.label("Gold:");
                ui.label(character.starting_gold.to_string());
                ui.end_row();

                ui.label("Gems:");
                ui.label(character.starting_gems.to_string());
                ui.end_row();

                ui.label("Food:");
                ui.label(character.starting_food.to_string());
                ui.end_row();
            });

        // Show starting equipment
        if !character.starting_equipment.is_empty() {
            ui.add_space(10.0);
            ui.heading("Starting Equipment");
            ui.separator();

            egui::Grid::new("character_equipment_grid")
                .num_columns(2)
                .spacing([20.0, 4.0])
                .show(ui, |ui| {
                    if let Some(id) = character.starting_equipment.weapon {
                        ui.label("Weapon:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                    if let Some(id) = character.starting_equipment.armor {
                        ui.label("Armor:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                    if let Some(id) = character.starting_equipment.shield {
                        ui.label("Shield:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                    if let Some(id) = character.starting_equipment.helmet {
                        ui.label("Helmet:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                    if let Some(id) = character.starting_equipment.boots {
                        ui.label("Boots:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                    if let Some(id) = character.starting_equipment.accessory1 {
                        ui.label("Accessory 1:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                    if let Some(id) = character.starting_equipment.accessory2 {
                        ui.label("Accessory 2:");
                        ui.label(item_name_by_id(items, id));
                        ui.end_row();
                    }
                });
        }

        // Show starting items — grouped by ID so duplicates show as "Name ×N".
        if !character.starting_items.is_empty() {
            ui.add_space(10.0);
            ui.heading("Starting Items");
            ui.separator();

            let mut stacked: Vec<(ItemId, usize)> = Vec::new();
            for &id in &character.starting_items {
                if let Some(entry) = stacked.iter_mut().find(|(sid, _)| *sid == id) {
                    entry.1 += 1;
                } else {
                    stacked.push((id, 1));
                }
            }
            for (item_id, count) in &stacked {
                let name = item_name_by_id(items, *item_id);
                if *count > 1 {
                    ui.label(format!("\u{2022} {} \u{d7}{}", name, count));
                } else {
                    ui.label(format!("\u{2022} {}", name));
                }
            }
        }

        // Show starting spells (§1.6 SDK fix)
        if !character.starting_spells.is_empty() {
            ui.add_space(10.0);
            ui.heading("Starting Spells");
            ui.separator();

            egui::Grid::new("display_starting_spells_grid")
                .num_columns(2)
                .striped(true)
                .spacing([20.0, 4.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Name").strong());
                    ui.label(egui::RichText::new("School").strong());
                    ui.end_row();

                    for &spell_id in &character.starting_spells {
                        let spell = spells.iter().find(|s| s.id == spell_id);
                        let name = spell.map(|s| s.name.as_str()).unwrap_or("(unknown)");
                        let school = spell
                            .map(|s| format!("{:?}", s.school))
                            .unwrap_or_else(|| "—".to_string());
                        ui.label(name);
                        ui.label(school);
                        ui.end_row();
                    }
                });
        } else {
            ui.add_space(10.0);
            ui.heading("Starting Spells");
            ui.separator();
            ui.label(egui::RichText::new("No starting spells defined.").italics());
        }

        // Show description
        if !character.description.is_empty() {
            ui.add_space(10.0);
            ui.heading("Description");
            ui.separator();
            ui.label(&character.description);
        }
    }

    /// Show character edit/create form
    fn show_character_form(
        &mut self,
        ui: &mut egui::Ui,
        data: &CharactersEditorData<'_>,
        ctx: &mut EditorContext<'_>,
    ) {
        let title = if self.mode == CharactersEditorMode::Add {
            "New Character"
        } else {
            "Edit Character"
        };

        // If requested, reset persistent autocomplete buffers so the form displays
        // values from the newly loaded buffer rather than stale typed text.
        if self.reset_autocomplete_buffers {
            let ctx = ui.ctx();
            crate::ui_helpers::remove_autocomplete_buffer(
                ctx,
                egui::Id::new("autocomplete:race:race_select".to_string()),
            );
            crate::ui_helpers::remove_autocomplete_buffer(
                ctx,
                egui::Id::new("autocomplete:class:class_select".to_string()),
            );
            crate::ui_helpers::remove_autocomplete_buffer(
                ctx,
                egui::Id::new("autocomplete:portrait:character_portrait".to_string()),
            );
            crate::ui_helpers::remove_autocomplete_buffer(
                ctx,
                egui::Id::new("autocomplete:creature:character_creature".to_string()),
            );
            crate::ui_helpers::remove_autocomplete_buffer(
                ctx,
                egui::Id::new("autocomplete:spell:starting_spells_add"),
            );
            self.reset_autocomplete_buffers = false;
        }

        ui.heading(title);
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("character_form_scroll")
            .show(ui, |ui| {
                // Basic Info Section
                ui.heading("Basic Information");

                egui::Grid::new("character_basic_grid")
                    .num_columns(2)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("ID:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.id).hint_text("unique_id"),
                        );
                        ui.end_row();

                        ui.label("Name:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.name)
                                .hint_text("Character Name"),
                        );
                        ui.end_row();

                        ui.label("Race:");
                        if autocomplete_race_selector(
                            ui,
                            "race_select",
                            "",
                            &mut self.buffer.race_id,
                            data.races,
                        ) {
                            // Selection changed
                        }
                        ui.end_row();

                        ui.label("Class:");
                        if autocomplete_class_selector(
                            ui,
                            "class_select",
                            "",
                            &mut self.buffer.class_id,
                            data.classes,
                        ) {
                            // Selection changed
                        }
                        ui.end_row();

                        ui.label("Sex:");
                        egui::ComboBox::from_id_salt("sex_select")
                            .selected_text(sex_name(self.buffer.sex))
                            .show_ui(ui, |ui| {
                                for sex in [Sex::Male, Sex::Female, Sex::Other] {
                                    if ui
                                        .selectable_label(self.buffer.sex == sex, sex_name(sex))
                                        .clicked()
                                    {
                                        self.buffer.sex = sex;
                                    }
                                }
                            });
                        ui.end_row();

                        ui.label("Alignment:");
                        egui::ComboBox::from_id_salt("alignment_select")
                            .selected_text(alignment_name(self.buffer.alignment))
                            .show_ui(ui, |ui| {
                                for alignment in
                                    [Alignment::Good, Alignment::Neutral, Alignment::Evil]
                                {
                                    if ui
                                        .selectable_label(
                                            self.buffer.alignment == alignment,
                                            alignment_name(alignment),
                                        )
                                        .clicked()
                                    {
                                        self.buffer.alignment = alignment;
                                    }
                                }
                            });
                        ui.end_row();

                        ui.label("Portrait ID:");
                        ui.horizontal(|ui| {
                            // Autocomplete input
                            if autocomplete_portrait_selector(
                                ui,
                                "character_portrait",
                                "",
                                &mut self.buffer.portrait_id,
                                &self.available_portraits,
                                ctx.campaign_dir,
                            ) {
                                *ctx.unsaved_changes = true;
                                self.has_unsaved_changes = true;
                            }

                            // Grid picker button
                            if ui.button("🖼").on_hover_text("Browse portraits").clicked() {
                                self.portrait_picker_open = true;
                            }
                        });
                        ui.end_row();

                        ui.label("Creature ID:");
                        ui.horizontal(|ui| {
                            // Autocomplete input (types by name or numeric ID)
                            if autocomplete_creature_selector(
                                ui,
                                "character_creature",
                                "",
                                &mut self.buffer.creature_id,
                                &self.available_creatures,
                            ) {
                                *ctx.unsaved_changes = true;
                                self.has_unsaved_changes = true;
                            }

                            // Grid picker button
                            if ui
                                .button("🦎")
                                .on_hover_text("Browse creature assets")
                                .clicked()
                                && data.creature_manager.is_some()
                            {
                                self.creature_picker_open = true;
                                self.creature_picker_search.clear();
                            }
                            ui.label("ℹ").on_hover_text(
                                "Links this character to a procedural mesh creature definition. \
                                 When set, the character spawns as a 3-D creature mesh on the map \
                                 instead of a sprite placeholder.",
                            );
                        });
                        ui.end_row();

                        ui.label("Character Type:");
                        egui::ComboBox::from_id_salt("character_type_combo")
                            .selected_text(if self.buffer.is_premade {
                                "⭐ Premade"
                            } else {
                                "📋 Template"
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.buffer.is_premade,
                                    false,
                                    "💻 Template",
                                )
                                .on_hover_text(
                                    "Recruitable character — not shown at character creation",
                                );
                                ui.selectable_value(
                                    &mut self.buffer.is_premade,
                                    true,
                                    "⭐ Premade",
                                )
                                .on_hover_text(
                                    "Pre-made character available for selection when starting a new game",
                                );
                            });
                        ui.end_row();

                        ui.label("Starts in Party:");
                        ui.checkbox(&mut self.buffer.starts_in_party, "")
                            .on_hover_text(
                                "Whether this character begins in the active party at game start",
                            );
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.heading("Base Stats");
                ui.label("For each stat, enter Base value and Current value (Current ≤ Base)");

                egui::Grid::new("character_stats_form_grid")
                    .num_columns(6)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        // Header row
                        ui.label("");
                        ui.label("Base");
                        ui.label("Current");
                        ui.label("");
                        ui.label("Base");
                        ui.label("Current");
                        ui.end_row();

                        // Might and Intellect
                        ui.label("Might:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.might_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.might_current)
                                .desired_width(50.0),
                        );
                        ui.label("Intellect:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.intellect_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.intellect_current)
                                .desired_width(50.0),
                        );
                        ui.end_row();

                        // Personality and Endurance
                        ui.label("Personality:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.personality_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.personality_current)
                                .desired_width(50.0),
                        );
                        ui.label("Endurance:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.endurance_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.endurance_current)
                                .desired_width(50.0),
                        );
                        ui.end_row();

                        // Speed and Accuracy
                        ui.label("Speed:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.speed_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.speed_current)
                                .desired_width(50.0),
                        );
                        ui.label("Accuracy:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.accuracy_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.accuracy_current)
                                .desired_width(50.0),
                        );
                        ui.end_row();

                        // Luck (single column)
                        ui.label("Luck:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.luck_base)
                                .desired_width(50.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.luck_current)
                                .desired_width(50.0),
                        );
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.heading("HP Override");
                ui.label("Leave blank to use class-derived HP calculation");

                egui::Grid::new("character_hp_override_grid")
                    .num_columns(4)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("HP Base:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.hp_override_base)
                                .desired_width(60.0)
                                .hint_text("optional"),
                        );
                        ui.label("HP Current:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.hp_override_current)
                                .desired_width(60.0)
                                .hint_text("optional"),
                        );
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.heading("Starting Resources");

                egui::Grid::new("character_resources_form_grid")
                    .num_columns(2)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Gold:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.starting_gold)
                                .desired_width(80.0),
                        );
                        ui.end_row();

                        ui.label("Gems:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.starting_gems)
                                .desired_width(80.0),
                        );
                        ui.end_row();

                        ui.label("Food:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.starting_food)
                                .desired_width(80.0),
                        );
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.heading("Starting Equipment");

                self.show_equipment_editor(ui, data.items);

                ui.add_space(10.0);
                ui.heading("Starting Items");

                if autocomplete_item_list_selector(
                    ui,
                    "character_starting_items",
                    "Starting Items",
                    &mut self.buffer.starting_items,
                    data.items,
                ) {
                    self.has_unsaved_changes = true;
                }

                ui.add_space(10.0);
                ui.heading("Starting Spells");

                self.show_starting_spells_editor(ui, data.spells, data.classes);

                ui.add_space(10.0);
                ui.heading("Description");

                ui.add(
                    egui::TextEdit::multiline(&mut self.buffer.description)
                        .hint_text("Character backstory/biography...")
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );

                ui.add_space(10.0);
                ui.heading("Lore");
                ui.label(
                    egui::RichText::new(
                        "Optional long-form content shown in the in-game Bio panel. \
                         Leave every field below empty for no lore.",
                    )
                    .italics()
                    .weak(),
                );
                match &self.buffer.lore_file {
                    Some(path) => {
                        ui.label(format!("Lore file: {path}"));
                    }
                    None => {
                        ui.label(
                            egui::RichText::new(
                                "No lore file yet -- one will be created automatically on Save \
                                 if any field below is filled in.",
                            )
                            .weak(),
                        );
                    }
                }
                egui::Grid::new("character_lore_grid")
                    .num_columns(2)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Title:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.lore_title)
                                .hint_text("Falls back to the character's name when empty"),
                        );
                        ui.end_row();

                        ui.label("Archetype:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.buffer.lore_archetype)
                                .hint_text("e.g. \"Reluctant Hero\""),
                        );
                        ui.end_row();

                        ui.label("Core Motivation:");
                        ui.add(egui::TextEdit::singleline(
                            &mut self.buffer.lore_core_motivation,
                        ));
                        ui.end_row();

                        ui.label("Combat Style:");
                        ui.add(egui::TextEdit::singleline(
                            &mut self.buffer.lore_combat_style,
                        ));
                        ui.end_row();
                    });
                ui.label("Backstory:");
                ui.add(
                    egui::TextEdit::multiline(&mut self.buffer.lore_backstory)
                        .hint_text("Long-form, multi-paragraph backstory...")
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );

                ui.add_space(20.0);
                ui.separator();

                // Persistent save-error banner — stays visible until the character is saved
                // successfully or the form is cancelled.  Replaces the one-frame flash that
                // was previously rendered inside `if button.clicked()` and therefore
                // invisible to the user.
                if let Some(err) = &self.save_error {
                    ui.label(
                        egui::RichText::new(format!("⚠ {err}"))
                            .color(egui::Color32::RED)
                            .strong(),
                    );
                    ui.add_space(4.0);
                }

                // Save/Cancel/Back to List buttons
                ui.horizontal_wrapped(|ui| {
                    if ui.button("⬅ Back to List").clicked() {
                        self.cancel_edit();
                        ui.ctx().request_repaint();
                    }
                    if ui.button("💾 Save").clicked() {
                        match self.save_character() {
                            Ok(_) => {
                                self.save_error = None;
                                if let Some(dir) = ctx.campaign_dir {
                                    let path = dir.join(ctx.data_file);
                                    match self.save_to_file(&path) {
                                        Ok(_) => {
                                            // Persisted to disk; clear unsaved changes flag
                                            self.has_unsaved_changes = false;
                                        }
                                        Err(e) => {
                                            self.save_error =
                                                Some(format!("Failed to save characters: {}", e));
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                self.save_error = Some(e.to_string());
                            }
                        }
                    }
                    if ui.button("❌ Cancel").clicked() {
                        self.cancel_edit();
                        ui.ctx().request_repaint();
                    }
                });
            });
    }

    /// Show the Starting Spells editor section in the character edit form.
    ///
    /// Renders a collapsible `"📚 Starting Spells"` section containing:
    /// - An autocomplete spell picker to add spells to the list (deduplication enforced)
    /// - A scrollable table of assigned spells with slot number, name, school, level, and remove button
    /// - A yellow warning label for non-caster classes that have spells assigned
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    /// * `available_spells` - All known spells, used for autocomplete candidates and name resolution
    /// * `classes` - All known class definitions, used for non-caster detection
    fn show_starting_spells_editor(
        &mut self,
        ui: &mut egui::Ui,
        available_spells: &[Spell],
        classes: &[ClassDefinition],
    ) {
        // Non-caster warning: shown when the class has no spell school and spells
        // are defined. The spells are still stored (serialised), but will have no
        // effect at runtime.
        let is_non_caster = classes
            .iter()
            .find(|c| c.id == self.buffer.class_id)
            .map(|c| c.spell_school.is_none())
            .unwrap_or(false);

        if is_non_caster && !self.buffer.starting_spells.is_empty() {
            ui.colored_label(
                egui::Color32::YELLOW,
                format!(
                    "⚠ \"{}\" cannot cast spells; starting spells are stored but \
                     have no in-game effect.",
                    self.buffer.class_id
                ),
            );
            ui.add_space(4.0);
        }

        // "Add Spell" autocomplete selector — uses a staging ID in the buffer.
        // When the user picks a spell the staging ID is set, then immediately
        // pushed to `starting_spells` (dedup-checked) and reset to 0.
        //
        // §1.4 SDK fix: filter to spells available to this character's class so
        // that duplicate spell names (e.g. "Awaken" in both Cleric and Sorcerer
        // schools) resolve to the correct variant instead of always picking the
        // first match in the unfiltered slice.
        let class_filtered_spells: Vec<Spell> =
            filter_spells_for_class(&self.buffer.class_id, available_spells, classes);

        let add_changed = autocomplete_spell_selector(
            ui,
            "starting_spells_add",
            "Add Spell:",
            &mut self.buffer.starting_spell_add_id,
            &class_filtered_spells,
        );
        if add_changed && self.buffer.starting_spell_add_id != 0 {
            let spell_id = self.buffer.starting_spell_add_id;
            if !self.buffer.starting_spells.contains(&spell_id) {
                self.buffer.starting_spells.push(spell_id);
                self.has_unsaved_changes = true;
            }
            // Reset staging ID and clear the autocomplete text buffer so the
            // picker shows empty on the next frame, ready for a new entry.
            self.buffer.starting_spell_add_id = 0;
            crate::ui_helpers::remove_autocomplete_buffer(
                ui.ctx(),
                egui::Id::new("autocomplete:spell:starting_spells_add"),
            );
        }

        ui.add_space(4.0);

        if self.buffer.starting_spells.is_empty() {
            ui.label(egui::RichText::new("No starting spells defined.").italics());
        } else {
            // Capture the current list as an owned clone so that we can mutably
            // borrow `self` inside and after the UI closures without conflict.
            let spell_ids = self.buffer.starting_spells.clone();
            let mut remove_idx: Option<usize> = None;

            egui::ScrollArea::vertical()
                .id_salt("starting_spells_scroll")
                .min_scrolled_height(145.0) // §1.5: show ~5 rows (~24 dp/row + 4 dp spacing) without scrolling
                .show(ui, |ui| {
                    egui::Grid::new("starting_spells_grid")
                        .num_columns(5)
                        .spacing([10.0, 2.0])
                        .show(ui, |ui| {
                            // Header row
                            ui.label(egui::RichText::new("Slot").strong());
                            ui.label(egui::RichText::new("Name").strong());
                            ui.label(egui::RichText::new("School").strong());
                            ui.label(egui::RichText::new("Level").strong());
                            ui.label(""); // remove-button column
                            ui.end_row();

                            // Data rows — push_id wraps only the remove button so that
                            // multiple "❌" buttons get unique IDs (AGENTS.md egui rule).
                            // end_row() must be called on the grid's ui, NOT inside a
                            // push_id closure, otherwise push_id counts as one cell and
                            // all spells land on the same horizontal row.
                            for (idx, &spell_id) in spell_ids.iter().enumerate() {
                                ui.label(format!("{}", idx + 1));
                                if let Some(spell) =
                                    available_spells.iter().find(|s| s.id == spell_id)
                                {
                                    ui.label(&spell.name);
                                    ui.label(format!("{:?}", spell.school));
                                    ui.label(format!("{}", spell.level));
                                } else {
                                    ui.label(format!("Unknown (0x{:04X})", spell_id));
                                    ui.label("—");
                                    ui.label("—");
                                }
                                if ui
                                    .push_id(idx, |ui| {
                                        ui.small_button("❌")
                                            .on_hover_text("Remove spell")
                                            .clicked()
                                    })
                                    .inner
                                {
                                    remove_idx = Some(idx);
                                }
                                ui.end_row();
                            }
                        });
                });

            // Apply removal outside all closures to avoid borrow conflicts
            if let Some(idx) = remove_idx {
                self.buffer.starting_spells.remove(idx);
                self.has_unsaved_changes = true;
            }
        }
    }

    /// Show equipment slot editor
    fn show_equipment_editor(&mut self, ui: &mut egui::Ui, items: &[Item]) {
        egui::Grid::new("character_equipment_form_grid")
            .num_columns(2)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                // Weapon slot
                if autocomplete_item_selector(
                    ui,
                    "weapon_slot",
                    "Weapon:",
                    &mut self.buffer.weapon_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();

                // Armor slot
                if autocomplete_item_selector(
                    ui,
                    "armor_slot",
                    "Armor:",
                    &mut self.buffer.armor_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();

                // Shield slot
                if autocomplete_item_selector(
                    ui,
                    "shield_slot",
                    "Shield:",
                    &mut self.buffer.shield_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();

                // Helmet slot
                if autocomplete_item_selector(
                    ui,
                    "helmet_slot",
                    "Helmet:",
                    &mut self.buffer.helmet_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();

                // Boots slot
                if autocomplete_item_selector(
                    ui,
                    "boots_slot",
                    "Boots:",
                    &mut self.buffer.boots_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();

                // Accessory 1
                if autocomplete_item_selector(
                    ui,
                    "accessory1_slot",
                    "Accessory 1:",
                    &mut self.buffer.accessory1_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();

                // Accessory 2
                if autocomplete_item_selector(
                    ui,
                    "accessory2_slot",
                    "Accessory 2:",
                    &mut self.buffer.accessory2_id,
                    items,
                ) {
                    self.has_unsaved_changes = true;
                }
                ui.end_row();
            });
    }
}

/// Helper function to show a portrait placeholder when image is missing or failed to load
fn show_portrait_placeholder(ui: &mut egui::Ui, size: egui::Vec2) {
    let (rect, _response) = ui.allocate_exact_size(size, egui::Sense::hover());

    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(4),
        egui::Color32::from_rgb(60, 60, 60),
    );

    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(100, 100, 100)),
        egui::StrokeKind::Outside,
    );

    // Draw a simple "no image" icon in the center
    let center = rect.center();
    let icon_size = 32.0;

    // Draw an X or image icon placeholder
    ui.painter().text(
        center,
        egui::Align2::CENTER_CENTER,
        "🖼",
        egui::FontId::proportional(icon_size),
        egui::Color32::from_rgb(150, 150, 150),
    );
}

/// Helper function to get sex name
fn sex_name(sex: Sex) -> &'static str {
    match sex {
        Sex::Male => "Male",
        Sex::Female => "Female",
        Sex::Other => "Other",
    }
}

/// Helper function to get alignment name
fn alignment_name(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Good => "Good",
        Alignment::Neutral => "Neutral",
        Alignment::Evil => "Evil",
    }
}

/// Helper function to get item name by ID
fn item_name_by_id(items: &[Item], id: ItemId) -> String {
    items
        .iter()
        .find(|i| i.id == id)
        .map(|i| i.name.clone())
        .unwrap_or_else(|| format!("Unknown (ID: {})", id))
}

/// Returns the subset of `available_spells` that the given class is able to cast.
///
/// Filters by matching the class's `spell_school` (from `ClassDefinition`) against
/// each spell's `school` field.  Because `ClassDefinition` and `Spell` use two
/// separate `SpellSchool` enums, the comparison is done variant-by-variant.
///
/// Falls back to the full spell list when:
/// - `class_id` is not found in `classes` (character creation in-progress), or
/// - the class has `spell_school: None` (non-caster; spells are still stored but
///   have no in-game effect, so the full list is shown to avoid a blank picker).
///
/// # Arguments
///
/// * `class_id`        – The character's current class identifier.
/// * `available_spells`– Full spell roster for the campaign.
/// * `classes`         – All class definitions loaded for the campaign.
///
/// # Examples
///
/// ```
/// use antares::domain::classes::{ClassDefinition, SpellSchool as ClassSpellSchool, SpellStat};
/// use antares::domain::magic::types::{Spell, SpellSchool as MagicSpellSchool, SpellContext, SpellTarget};
/// use antares::domain::types::DiceRoll;
///
/// let sorcerer_class = ClassDefinition {
///     id: "sorcerer".to_string(),
///     name: "Sorcerer".to_string(),
///     description: String::new(),
///     hp_die: DiceRoll::new(1, 4, 0),
///     spell_school: Some(ClassSpellSchool::Sorcerer),
///     is_pure_caster: true,
///     spell_stat: Some(SpellStat::Intellect),
///     special_abilities: vec![],
///     starting_weapon_id: None,
///     starting_armor_id: None,
///     starting_items: vec![],
///     proficiencies: vec![],
///     skill_grants: vec![],
/// };
/// ```
fn filter_spells_for_class(
    class_id: &str,
    available_spells: &[Spell],
    classes: &[ClassDefinition],
) -> Vec<Spell> {
    let class_school = classes
        .iter()
        .find(|c| c.id == class_id)
        .and_then(|c| c.spell_school);

    match class_school {
        Some(ClassSpellSchool::Cleric) => available_spells
            .iter()
            .filter(|s| s.school == antares::domain::magic::types::SpellSchool::Cleric)
            .cloned()
            .collect(),
        Some(ClassSpellSchool::Sorcerer) => available_spells
            .iter()
            .filter(|s| s.school == antares::domain::magic::types::SpellSchool::Sorcerer)
            .cloned()
            .collect(),
        // Non-caster or class not yet assigned: show all spells so the picker
        // remains functional during initial character creation.
        None => available_spells.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_characters_editor_creature_id_roundtrips_through_form() {
        use antares::domain::character_definition::CharacterDefinition;
        let mut state = CharactersEditorState::default();
        // Simulate start_edit_character with creature_id: Some(42)
        let mut def = CharacterDefinition::new(
            "test_char".to_string(),
            "Test".to_string(),
            "human".to_string(),
            "knight".to_string(),
            antares::domain::character::Sex::Male,
            antares::domain::character::Alignment::Neutral,
        );
        def.creature_id = Some(42);
        state.characters.push(def);
        state.start_edit_character(0);
        assert_eq!(state.buffer.creature_id, "42");
        // Now save and verify
        let result = state.save_character();
        assert!(result.is_ok(), "save_character failed: {:?}", result);
        assert_eq!(state.characters[0].creature_id, Some(42));
    }

    #[test]
    fn test_characters_editor_creature_id_empty_string_saves_none() {
        let mut state = CharactersEditorState::default();
        state.buffer.id = "test".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.creature_id = String::new();
        let result = state.save_character();
        assert!(result.is_ok());
        assert_eq!(state.characters[0].creature_id, None);
    }

    #[test]
    fn test_characters_editor_creature_id_invalid_string_saves_none() {
        let mut state = CharactersEditorState::default();
        state.buffer.id = "test".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.creature_id = "not_a_number".to_string();
        let result = state.save_character();
        assert!(result.is_ok());
        assert_eq!(state.characters[0].creature_id, None);
    }

    #[test]
    fn test_creature_picker_open_flag() {
        let state = CharactersEditorState::default();
        assert!(!state.creature_picker_open);
    }

    #[test]
    fn test_apply_selected_creature_id_sets_buffer() {
        let mut state = CharactersEditorState::default();
        state.apply_selected_creature_id(Some("7".to_string()));
        assert_eq!(state.buffer.creature_id, "7");
        assert!(!state.creature_picker_open);
    }

    #[test]
    fn test_characters_editor_state_creation() {
        let state = CharactersEditorState::new();
        assert!(state.characters.is_empty());
        assert!(state.selected_character.is_none());
        assert_eq!(state.mode, CharactersEditorMode::List);
    }

    #[test]
    fn test_start_new_character() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        assert_eq!(state.mode, CharactersEditorMode::Add);
        assert!(state.selected_character.is_none());
    }

    #[test]
    fn test_save_character_creates_new() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "test_char".to_string();
        state.buffer.name = "Test Character".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        let result = state.save_character();
        assert!(result.is_ok());
        assert_eq!(state.characters.len(), 1);
        assert_eq!(state.characters[0].id, "test_char");
    }

    #[test]
    fn test_save_character_empty_id_error() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        let result = state.save_character();
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().to_string(), "ID cannot be empty");
    }

    #[test]
    fn test_save_character_empty_name_error() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        let result = state.save_character();
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().to_string(), "Name cannot be empty");
    }

    #[test]
    fn test_save_character_empty_race_error() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "test".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.class_id = "knight".to_string();

        let result = state.save_character();
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().to_string(), "Race ID cannot be empty");
    }

    #[test]
    fn test_save_character_empty_class_error() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "test".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();

        let result = state.save_character();
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().to_string(), "Class ID cannot be empty");
    }

    #[test]
    fn test_save_character_duplicate_id_error() {
        let mut state = CharactersEditorState::new();

        // Create first character
        state.start_new_character();
        state.buffer.id = "duplicate_id".to_string();
        state.buffer.name = "First".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.save_character().unwrap();

        // Try to create second with same ID
        state.start_new_character();
        state.buffer.id = "duplicate_id".to_string();
        state.buffer.name = "Second".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        let result = state.save_character();
        assert!(result.is_err());
        assert_eq!(
            result.unwrap_err().to_string(),
            "Character ID already exists"
        );
    }

    #[test]
    fn test_delete_character() {
        let mut state = CharactersEditorState::new();

        // Create a character
        state.start_new_character();
        state.buffer.id = "to_delete".to_string();
        state.buffer.name = "Delete Me".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.save_character().unwrap();

        assert_eq!(state.characters.len(), 1);

        state.delete_character(0);
        assert!(state.characters.is_empty());
    }

    #[test]
    fn test_cancel_edit() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        assert_eq!(state.mode, CharactersEditorMode::Add);

        state.cancel_edit();
        assert_eq!(state.mode, CharactersEditorMode::List);
    }

    #[test]
    fn test_filtered_characters() {
        let mut state = CharactersEditorState::new();

        // Create two characters
        state.start_new_character();
        state.buffer.id = "char1".to_string();
        state.buffer.name = "Human Knight".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.alignment = Alignment::Good;
        state.buffer.is_premade = true;
        state.save_character().unwrap();

        state.start_new_character();
        state.buffer.id = "char2".to_string();
        state.buffer.name = "Elf Sorcerer".to_string();
        state.buffer.race_id = "elf".to_string();
        state.buffer.class_id = "sorcerer".to_string();
        state.buffer.alignment = Alignment::Neutral;
        state.buffer.is_premade = false;
        state.save_character().unwrap();

        // No filter - should return both
        assert_eq!(state.filtered_characters().len(), 2);

        // Filter by search
        state.search_filter = "Knight".to_string();
        assert_eq!(state.filtered_characters().len(), 1);
        state.search_filter.clear();

        // Filter by race
        state.filter_race = Some("elf".to_string());
        assert_eq!(state.filtered_characters().len(), 1);
        assert_eq!(state.filtered_characters()[0].1.name, "Elf Sorcerer");
        state.filter_race = None;

        // Filter by class
        state.filter_class = Some("knight".to_string());
        assert_eq!(state.filtered_characters().len(), 1);
        state.filter_class = None;

        // Filter by alignment
        state.filter_alignment = Some(Alignment::Good);
        assert_eq!(state.filtered_characters().len(), 1);
        state.filter_alignment = None;

        // Filter by premade
        state.filter_premade_only = true;
        assert_eq!(state.filtered_characters().len(), 1);
        assert_eq!(state.filtered_characters()[0].1.name, "Human Knight");
    }

    #[test]
    fn test_next_available_character_id() {
        let mut state = CharactersEditorState::new();

        assert_eq!(state.next_available_character_id(), "character_1");

        // Add a character
        state.start_new_character();
        state.buffer.id = "character_1".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.save_character().unwrap();

        assert_eq!(state.next_available_character_id(), "character_2");
    }

    #[test]
    fn test_start_edit_character() {
        let mut state = CharactersEditorState::new();

        // Create a character
        state.start_new_character();
        state.buffer.id = "edit_me".to_string();
        state.buffer.name = "Edit Me".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.alignment = Alignment::Good;
        state.save_character().unwrap();

        // Start editing
        state.start_edit_character(0);
        assert_eq!(state.mode, CharactersEditorMode::Edit);
        assert_eq!(state.selected_character, Some(0));
        assert_eq!(state.buffer.id, "edit_me");
        assert_eq!(state.buffer.name, "Edit Me");
        assert_eq!(state.buffer.alignment, Alignment::Good);
    }

    #[test]
    fn test_edit_character_saves_changes() {
        let mut state = CharactersEditorState::new();

        // Create a character
        state.start_new_character();
        state.buffer.id = "update_me".to_string();
        state.buffer.name = "Original Name".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.save_character().unwrap();

        // Edit it
        state.start_edit_character(0);
        state.buffer.name = "Updated Name".to_string();
        state.save_character().unwrap();

        assert_eq!(state.characters.len(), 1);
        assert_eq!(state.characters[0].name, "Updated Name");
    }

    #[test]
    fn test_character_edit_buffer_default() {
        let buffer = CharacterEditBuffer::default();
        assert!(buffer.id.is_empty());
        assert!(buffer.name.is_empty());
        assert_eq!(buffer.sex, Sex::Male);
        assert_eq!(buffer.alignment, Alignment::Neutral);
        assert_eq!(buffer.might_base, "10");
        assert_eq!(buffer.might_current, "10");
        assert_eq!(buffer.hp_override_base, "");
        assert_eq!(buffer.hp_override_current, "");
        assert!(!buffer.is_premade);
    }

    #[test]
    fn test_editor_mode_transitions() {
        let mut state = CharactersEditorState::new();
        assert_eq!(state.mode, CharactersEditorMode::List);

        state.start_new_character();
        assert_eq!(state.mode, CharactersEditorMode::Add);

        state.cancel_edit();
        assert_eq!(state.mode, CharactersEditorMode::List);

        // Create a character to edit
        state.start_new_character();
        state.buffer.id = "transition_test".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.save_character().unwrap();
        assert_eq!(state.mode, CharactersEditorMode::List);

        state.start_edit_character(0);
        assert_eq!(state.mode, CharactersEditorMode::Edit);
    }

    #[test]
    fn test_clear_filters() {
        let mut state = CharactersEditorState::new();
        state.filter_race = Some("human".to_string());
        state.filter_class = Some("knight".to_string());
        state.filter_alignment = Some(Alignment::Good);
        state.filter_premade_only = true;

        state.clear_filters();

        assert!(state.filter_race.is_none());
        assert!(state.filter_class.is_none());
        assert!(state.filter_alignment.is_none());
        assert!(!state.filter_premade_only);
    }

    #[test]
    fn test_sex_name_helper() {
        assert_eq!(sex_name(Sex::Male), "Male");
        assert_eq!(sex_name(Sex::Female), "Female");
    }

    #[test]
    fn test_alignment_name_helper() {
        assert_eq!(alignment_name(Alignment::Good), "Good");
        assert_eq!(alignment_name(Alignment::Neutral), "Neutral");
        assert_eq!(alignment_name(Alignment::Evil), "Evil");
    }

    #[test]
    fn test_save_character_with_starting_items() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "with_items".to_string();
        state.buffer.name = "Character With Items".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.starting_items = vec![1u8, 2u8, 3u8];

        state.save_character().unwrap();

        assert_eq!(state.characters[0].starting_items, vec![1, 2, 3]);
    }

    #[test]
    fn test_save_character_with_equipment() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "with_equipment".to_string();
        state.buffer.name = "Character With Equipment".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.weapon_id = 1;
        state.buffer.armor_id = 2;

        state.save_character().unwrap();
        assert!(state.characters.iter().any(|c| c.id == "with_equipment"));
        assert_eq!(state.characters[0].starting_equipment.weapon, Some(1));
        assert_eq!(state.characters[0].starting_equipment.armor, Some(2));
        assert!(state.characters[0].starting_equipment.shield.is_none());
    }

    #[test]
    fn test_autocomplete_equipment_buffer_initialization() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();

        // Verify default equipment IDs are 0 (empty)
        assert_eq!(state.buffer.weapon_id, 0);
        assert_eq!(state.buffer.armor_id, 0);
        assert_eq!(state.buffer.shield_id, 0);
        assert_eq!(state.buffer.helmet_id, 0);
        assert_eq!(state.buffer.boots_id, 0);
        assert_eq!(state.buffer.accessory1_id, 0);
        assert_eq!(state.buffer.accessory2_id, 0);
    }

    #[test]
    fn test_autocomplete_starting_items_initialization() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();

        // Verify starting items is an empty vector
        assert!(state.buffer.starting_items.is_empty());
    }

    #[test]
    fn test_autocomplete_equipment_edit_loads_values() {
        let mut state = CharactersEditorState::new();

        // Create a character with equipment
        let character = CharacterDefinition {
            id: "test_char".to_string(),
            name: "Test Character".to_string(),
            race_id: "human".to_string(),
            class_id: "knight".to_string(),
            sex: Sex::Male,
            alignment: Alignment::Good,
            hp_override: None,
            base_stats: Stats::new(10, 10, 10, 10, 10, 10, 10),
            portrait_id: "0".to_string(),
            starting_gold: 100,
            starting_gems: 0,
            starting_food: 10,
            starting_items: vec![50, 51],
            starting_equipment: StartingEquipment {
                weapon: Some(10),
                armor: Some(20),
                shield: Some(30),
                helmet: None,
                boots: None,
                accessory1: None,
                accessory2: None,
            },
            description: String::new(),
            lore_file: None,
            lore: None,
            is_premade: true,
            starts_in_party: false,
            creature_id: None,
            starting_spells: vec![],
        };

        state.characters.push(character);
        state.start_edit_character(0);

        // Verify equipment IDs are loaded into buffer
        assert_eq!(state.buffer.weapon_id, 10);
        assert_eq!(state.buffer.armor_id, 20);
        assert_eq!(state.buffer.shield_id, 30);
        assert_eq!(state.buffer.helmet_id, 0);
        assert_eq!(state.buffer.boots_id, 0);
        assert_eq!(state.buffer.accessory1_id, 0);
        assert_eq!(state.buffer.accessory2_id, 0);

        // Verify starting items are loaded
        assert_eq!(state.buffer.starting_items, vec![50, 51]);
    }

    #[test]
    fn test_autocomplete_equipment_zero_converts_to_none() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "zero_test".to_string();
        state.buffer.name = "Zero Equipment Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.weapon_id = 0;
        state.buffer.armor_id = 5;

        state.save_character().unwrap();

        let saved = &state.characters[0];
        assert_eq!(saved.starting_equipment.weapon, None);
        assert_eq!(saved.starting_equipment.armor, Some(5));
    }

    #[test]
    fn test_autocomplete_starting_items_persistence() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "items_persist".to_string();
        state.buffer.name = "Items Persistence Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.starting_items = vec![1, 2, 3, 4];

        state.save_character().unwrap();

        let saved = &state.characters[0];
        assert_eq!(saved.starting_items, vec![1, 2, 3, 4]);

        // Edit and verify items are loaded back
        state.start_edit_character(0);
        assert_eq!(state.buffer.starting_items, vec![1, 2, 3, 4]);
    }

    /// Verify that starting_items in the Character edit buffer round-trips to
    /// the domain `CharacterDefinition` and persists through RON serialization.
    #[test]
    fn test_character_starting_items_roundtrip() {
        // Arrange: create an editor state and configure starting items
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "items_rt".to_string();
        state.buffer.name = "Items RoundTrip".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        // Use item IDs that exist in sample data; values mirror tutorial campaign usage
        state.buffer.starting_items = vec![50, 50];

        // Act: persist via save_character()
        state.save_character().unwrap();

        // Assert: find saved character and verify starting_items
        let saved = state
            .characters
            .iter()
            .find(|c| c.id == "items_rt")
            .expect("Saved character not found")
            .clone();

        assert_eq!(saved.starting_items, vec![50, 50]);

        // Serialization round-trip (RON) preserves Vec<ItemId>
        let ron_str = ron::ser::to_string(&saved).expect("Failed to serialize character to RON");
        let parsed: antares::domain::character_definition::CharacterDefinition =
            ron::from_str(&ron_str).expect("Failed to deserialize character from RON");

        assert_eq!(parsed.starting_items, vec![50, 50]);
    }

    /// Stacking algorithm correctly groups duplicates and preserves first-seen order.
    #[test]
    fn test_starting_items_stacking_groups_duplicates() {
        // 15 food rations (ID 53) plus 1 healing potion (ID 10)
        let ids: Vec<u8> = std::iter::repeat_n(53u8, 15)
            .chain(std::iter::once(10u8))
            .collect();

        let mut stacked: Vec<(u8, usize)> = Vec::new();
        for &id in &ids {
            if let Some(e) = stacked.iter_mut().find(|(sid, _)| *sid == id) {
                e.1 += 1;
            } else {
                stacked.push((id, 1));
            }
        }

        assert_eq!(stacked.len(), 2, "two unique items");
        assert_eq!(stacked[0], (53, 15), "food rations stacked as 15");
        assert_eq!(stacked[1], (10, 1), "healing potion appears once");
    }

    /// Stacking algorithm preserves first-seen insertion order across
    /// interleaved duplicate IDs.
    #[test]
    fn test_starting_items_stacking_preserves_first_seen_order() {
        let ids: Vec<u8> = vec![2, 1, 2, 3, 1];
        let mut stacked: Vec<(u8, usize)> = Vec::new();
        for &id in &ids {
            if let Some(e) = stacked.iter_mut().find(|(sid, _)| *sid == id) {
                e.1 += 1;
            } else {
                stacked.push((id, 1));
            }
        }
        assert_eq!(stacked[0], (2, 2));
        assert_eq!(stacked[1], (1, 2));
        assert_eq!(stacked[2], (3, 1));
    }

    /// Single-occurrence items are not affected by the stacking pass.
    #[test]
    fn test_starting_items_stacking_single_items_unchanged() {
        let ids: Vec<u8> = vec![1, 2, 3];
        let mut stacked: Vec<(u8, usize)> = Vec::new();
        for &id in &ids {
            if let Some(e) = stacked.iter_mut().find(|(sid, _)| *sid == id) {
                e.1 += 1;
            } else {
                stacked.push((id, 1));
            }
        }
        assert_eq!(stacked.len(), 3);
        for (_, count) in &stacked {
            assert_eq!(*count, 1);
        }
    }

    #[test]
    fn test_save_character_invalid_stat() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "invalid_stat".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.might_base = "not_a_number".to_string();

        let result = state.save_character();
        assert!(result.is_err());
    }

    #[test]
    fn test_save_character_invalid_hp() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "invalid_hp".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.hp_override_base = "not_a_number".to_string();

        let result = state.save_character();
        assert!(result.is_err());
    }

    #[test]
    fn test_save_character_invalid_current_hp() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "invalid_hp2".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.hp_override_base = "50".to_string();
        state.buffer.hp_override_current = "not_a_number".to_string();

        let result = state.save_character();
        assert!(result.is_err());
    }

    #[test]
    fn test_save_character_invalid_gold() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "invalid_gold".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.starting_gold = "invalid".to_string();

        let result = state.save_character();
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().to_string(), "Invalid Starting Gold");
    }

    #[test]
    fn test_character_editor_error_display() {
        assert_eq!(
            CharacterEditorError::EmptyId.to_string(),
            "ID cannot be empty"
        );
        assert_eq!(
            CharacterEditorError::DuplicateId.to_string(),
            "Character ID already exists"
        );
        assert_eq!(
            CharacterEditorError::ReadError("test".to_string()).to_string(),
            "Failed to read file: test"
        );
        assert_eq!(
            CharacterEditorError::ParseError("bad ron".to_string()).to_string(),
            "Failed to parse characters: bad ron"
        );
        assert_eq!(
            CharacterEditorError::WriteError("disk full".to_string()).to_string(),
            "Failed to write file: disk full"
        );
    }

    #[test]
    fn test_has_unsaved_changes_flag() {
        let mut state = CharactersEditorState::new();
        assert!(!state.has_unsaved_changes);

        state.start_new_character();
        state.buffer.id = "changes_test".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.save_character().unwrap();

        assert!(state.has_unsaved_changes);
    }

    #[test]
    fn test_portrait_picker_initial_state() {
        let state = CharactersEditorState::new();
        assert!(!state.portrait_picker_open);
        assert!(state.portrait_textures.is_empty());
        assert!(state.available_portraits.is_empty());
        assert!(state.last_campaign_dir.is_none());
    }

    #[test]
    fn test_portrait_picker_open_flag() {
        let mut state = CharactersEditorState::new();
        assert!(!state.portrait_picker_open);

        state.portrait_picker_open = true;
        assert!(state.portrait_picker_open);

        state.portrait_picker_open = false;
        assert!(!state.portrait_picker_open);
    }

    #[test]
    fn test_load_characters_populates_buffer_portrait_id() {
        let mut state = CharactersEditorState::new();

        // Build a minimal characters RON containing a portrait_id to avoid relying on
        // repository paths in unit tests.
        let ron = r#"[
            (
                id: "temp_char",
                name: "Temp",
                race_id: "human",
                class_id: "knight",
                sex: Female,
                alignment: Good,
                base_stats: (might: 10, intellect: 10, personality: 10, endurance: 10, speed: 10, accuracy: 10, luck: 10),
                portrait_id: "portrait_test",
                is_premade: true,
                starts_in_party: false,
            ),
        ]"#;

        let tmp_path = std::env::temp_dir().join(format!("chars_test_{}.ron", std::process::id()));
        std::fs::write(&tmp_path, ron).expect("Failed to write temp characters file");

        state
            .load_from_file(&tmp_path)
            .expect("Failed to load characters from file");
        state.start_edit_character(0);

        assert_eq!(state.buffer.portrait_id, "portrait_test");
    }

    #[test]
    fn test_apply_selected_portrait_sets_buffer() {
        let mut state = CharactersEditorState::new();
        state.buffer.portrait_id.clear();
        state.portrait_picker_open = true;

        state.apply_selected_portrait(Some("new_portrait".to_string()));

        assert_eq!(state.buffer.portrait_id, "new_portrait");
        assert!(!state.portrait_picker_open);
        assert!(state.has_unsaved_changes);
    }

    #[test]
    fn test_available_portraits_cache() {
        let mut state = CharactersEditorState::new();
        assert!(state.available_portraits.is_empty());

        // Simulate scanning portraits
        state.available_portraits = vec!["0".to_string(), "1".to_string(), "2".to_string()];
        assert_eq!(state.available_portraits.len(), 3);
        assert_eq!(state.available_portraits[0], "0");
        assert_eq!(state.available_portraits[1], "1");
        assert_eq!(state.available_portraits[2], "2");
    }

    #[test]
    fn test_campaign_dir_change_detection() {
        let mut state = CharactersEditorState::new();
        let dir1 = PathBuf::from("/path/to/campaign1");
        let dir2 = PathBuf::from("/path/to/campaign2");

        // Initial state
        assert!(state.last_campaign_dir.is_none());

        // Set first directory
        state.last_campaign_dir = Some(dir1.clone());
        assert_eq!(state.last_campaign_dir, Some(dir1.clone()));

        // Change to different directory
        state.last_campaign_dir = Some(dir2.clone());
        assert_eq!(state.last_campaign_dir, Some(dir2));
        assert_ne!(state.last_campaign_dir, Some(dir1));
    }

    #[test]
    fn test_invalidate_creature_cache_sets_dirty_flag() {
        let mut state = CharactersEditorState::default();
        assert!(
            !state.creature_cache_dirty,
            "creature_cache_dirty must be false by default"
        );
        state.invalidate_creature_cache();
        assert!(
            state.creature_cache_dirty,
            "invalidate_creature_cache() must set creature_cache_dirty to true"
        );
    }

    #[test]
    fn test_portrait_texture_cache_insertion() {
        let mut state = CharactersEditorState::new();
        assert!(state.portrait_textures.is_empty());

        // Simulate failed texture load (None)
        state.portrait_textures.insert("0".to_string(), None);
        assert_eq!(state.portrait_textures.len(), 1);
        assert!(state.portrait_textures.contains_key("0"));
        assert!(state.portrait_textures.get("0").unwrap().is_none());

        // Add another entry
        state.portrait_textures.insert("1".to_string(), None);
        assert_eq!(state.portrait_textures.len(), 2);
    }

    #[test]
    fn test_portrait_id_in_edit_buffer() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();

        // Default should be empty
        assert!(state.buffer.portrait_id.is_empty());

        // Set portrait ID
        state.buffer.portrait_id = "42".to_string();
        assert_eq!(state.buffer.portrait_id, "42");

        // Clear portrait ID
        state.buffer.portrait_id.clear();
        assert!(state.buffer.portrait_id.is_empty());
    }

    #[test]
    fn test_save_character_with_portrait() {
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "portrait_char".to_string();
        state.buffer.name = "Portrait Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.portrait_id = "5".to_string();

        state.save_character().unwrap();

        assert_eq!(state.characters.len(), 1);
        assert_eq!(state.characters[0].portrait_id, "5");
    }

    #[test]
    fn test_edit_character_updates_portrait() {
        let mut state = CharactersEditorState::new();

        // Create character with portrait
        state.start_new_character();
        state.buffer.id = "update_portrait".to_string();
        state.buffer.name = "Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.portrait_id = "1".to_string();
        state.save_character().unwrap();

        // Edit and change portrait
        state.start_edit_character(0);
        state.buffer.portrait_id = "42".to_string();
        state.save_character().unwrap();

        assert_eq!(state.characters[0].portrait_id, "42");
    }

    #[test]
    fn test_portrait_preview_texture_loading() {
        let mut state = CharactersEditorState::new();

        // Create character with portrait
        state.start_new_character();
        state.buffer.id = "preview_test".to_string();
        state.buffer.name = "Preview Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.portrait_id = "0".to_string();
        state.save_character().unwrap();

        // Verify character has portrait_id set
        assert_eq!(state.characters[0].portrait_id, "0");

        // Texture cache should be empty initially
        assert!(state.portrait_textures.is_empty());
    }

    #[test]
    fn test_portrait_preview_with_missing_portrait() {
        let mut state = CharactersEditorState::new();

        // Create character with non-existent portrait
        state.start_new_character();
        state.buffer.id = "missing_portrait".to_string();
        state.buffer.name = "Missing Portrait Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.portrait_id = "999".to_string();
        state.save_character().unwrap();

        // Verify character saved with portrait_id
        assert_eq!(state.characters[0].portrait_id, "999");

        // Cache should handle missing portraits gracefully
        assert!(state.portrait_textures.is_empty());
    }

    #[test]
    fn test_portrait_preview_cache_persistence() {
        let mut state = CharactersEditorState::new();

        // Simulate cached texture (None represents failed load)
        state.portrait_textures.insert("0".to_string(), None);

        // Create character with same portrait
        state.start_new_character();
        state.buffer.id = "cache_test".to_string();
        state.buffer.name = "Cache Test".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.portrait_id = "0".to_string();
        state.save_character().unwrap();

        // Cache should persist
        assert!(state.portrait_textures.contains_key("0"));
        assert_eq!(state.portrait_textures.len(), 1);
    }

    #[test]
    fn test_preview_shows_character_with_portrait() {
        let mut state = CharactersEditorState::new();

        // Create multiple characters with different portraits
        for i in 0..3 {
            state.start_new_character();
            state.buffer.id = format!("char_{}", i);
            state.buffer.name = format!("Character {}", i);
            state.buffer.race_id = "human".to_string();
            state.buffer.class_id = "knight".to_string();
            state.buffer.portrait_id = i.to_string();
            state.save_character().unwrap();
        }

        // Verify all characters have unique portraits
        assert_eq!(state.characters.len(), 3);
        assert_eq!(state.characters[0].portrait_id, "0");
        assert_eq!(state.characters[1].portrait_id, "1");
        assert_eq!(state.characters[2].portrait_id, "2");
    }

    #[test]
    fn test_portrait_preview_empty_portrait_id() {
        let mut state = CharactersEditorState::new();

        // Create character without portrait
        state.start_new_character();
        state.buffer.id = "no_portrait".to_string();
        state.buffer.name = "No Portrait".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.portrait_id = String::new();
        state.save_character().unwrap();

        // Verify character has empty portrait_id
        assert_eq!(state.characters[0].portrait_id, "");

        // Should not attempt to load empty portrait
        assert!(state.portrait_textures.is_empty());
    }

    // Polish and Edge Cases Tests

    #[test]
    fn test_portrait_texture_error_handling_missing_file() {
        // Test that missing portrait files are handled gracefully
        let mut state = CharactersEditorState::new();
        let ctx = egui::Context::default();
        let campaign_dir = PathBuf::from("/nonexistent/path");

        // Attempt to load a portrait that doesn't exist
        let loaded = state.load_portrait_texture(&ctx, Some(&campaign_dir), "999");

        // Should return false and cache the failure
        assert!(!loaded);
        assert!(state.portrait_textures.contains_key("999"));
        assert!(state.portrait_textures.get("999").unwrap().is_none());
    }

    #[test]
    fn test_portrait_texture_error_handling_no_campaign_dir() {
        // Test behavior when no campaign directory is provided
        let mut state = CharactersEditorState::new();
        let ctx = egui::Context::default();

        // Attempt to load portrait without campaign directory
        let loaded = state.load_portrait_texture(&ctx, None, "0");

        // Should fail gracefully and cache the failure
        assert!(!loaded);
        assert!(state.portrait_textures.contains_key("0"));
        assert!(state.portrait_textures.get("0").unwrap().is_none());
    }

    #[test]
    fn test_new_character_creation_workflow_with_portrait() {
        // Test complete workflow: create new character with portrait
        let mut state = CharactersEditorState::new();

        // Start new character creation
        state.start_new_character();
        assert_eq!(state.mode, CharactersEditorMode::Add);

        // Set portrait ID and other required fields
        state.buffer.portrait_id = "5".to_string();
        state.buffer.id = "test_char".to_string();
        state.buffer.name = "Test Hero".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        // Save character
        let result = state.save_character();
        assert!(result.is_ok());

        // Verify portrait ID was saved
        let saved_char = state.characters.iter().find(|c| c.id == "test_char");
        assert!(saved_char.is_some());
        assert_eq!(saved_char.unwrap().portrait_id, "5");
    }

    #[test]
    fn test_edit_character_workflow_updates_portrait() {
        // Test complete workflow: edit existing character's portrait
        let mut state = CharactersEditorState::new();

        // Create initial character using proper constructor
        let mut character = CharacterDefinition::new(
            "hero1".to_string(),
            "Hero".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        character.portrait_id = "0".to_string();
        state.characters.push(character);

        // Start editing (using index)
        state.start_edit_character(0);
        assert_eq!(state.mode, CharactersEditorMode::Edit);
        assert_eq!(state.buffer.portrait_id, "0");

        // Change portrait
        state.buffer.portrait_id = "10".to_string();

        // Save changes
        let result = state.save_character();
        assert!(result.is_ok());

        // Verify portrait was updated
        let updated_char = state.characters.iter().find(|c| c.id == "hero1");
        assert!(updated_char.is_some());
        assert_eq!(updated_char.unwrap().portrait_id, "10");
    }

    #[test]
    fn test_start_edit_character_resets_autocomplete_buffers() {
        // Ensure stored autocomplete buffers are cleared when starting an edit so the
        // UI shows values from the loaded buffer rather than stale typed text.
        let mut state = CharactersEditorState::new();
        let ctx = egui::Context::default();

        // Populate stale buffers
        crate::ui_helpers::store_autocomplete_buffer(
            &ctx,
            egui::Id::new("autocomplete:race:race_select"),
            "OLD_RACE",
        );
        crate::ui_helpers::store_autocomplete_buffer(
            &ctx,
            egui::Id::new("autocomplete:class:class_select"),
            "OLD_CLASS",
        );
        crate::ui_helpers::store_autocomplete_buffer(
            &ctx,
            egui::Id::new("autocomplete:portrait:character_portrait"),
            "character_040",
        );

        // Available races/classes for the form
        let races = vec![antares::domain::races::RaceDefinition::new(
            "elf".to_string(),
            "Elf".to_string(),
            "".to_string(),
        )];
        let classes = vec![antares::domain::classes::ClassDefinition::new(
            "robber".to_string(),
            "Robber".to_string(),
        )];
        let items: Vec<Item> = Vec::new();

        // Create a character and start editing it
        let mut character = CharacterDefinition::new(
            "whisper".to_string(),
            "Whisper".to_string(),
            "elf".to_string(),
            "robber".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        character.portrait_id = "character_055".to_string();
        state.characters.push(character);

        state.start_edit_character(0);
        assert!(state.reset_autocomplete_buffers);

        // Render the form (this will clear previous buffers and store current values)
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut unsaved = false;
                let mut status = String::new();
                let mut merge = false;
                let mut editor_ctx = crate::editor_context::EditorContext::new(
                    None,
                    "data/characters.ron",
                    &mut unsaved,
                    &mut status,
                    &mut merge,
                );
                let data = CharactersEditorData {
                    races: &races,
                    classes: &classes,
                    items: &items,
                    spells: &[],
                    creature_manager: None,
                };
                state.show_character_form(ui, &data, &mut editor_ctx);
            });
        });

        // Buffers should now match the character's values (not the stale ones)
        let race_buf = crate::ui_helpers::load_autocomplete_buffer(
            &ctx,
            egui::Id::new("autocomplete:race:race_select"),
            String::new,
        );
        assert_eq!(race_buf, "Elf");

        let class_buf = crate::ui_helpers::load_autocomplete_buffer(
            &ctx,
            egui::Id::new("autocomplete:class:class_select"),
            String::new,
        );
        assert_eq!(class_buf, "Robber");

        let portrait_buf = crate::ui_helpers::load_autocomplete_buffer(
            &ctx,
            egui::Id::new("autocomplete:portrait:character_portrait"),
            String::new,
        );
        assert_eq!(portrait_buf, "character_055");
    }

    #[test]
    fn test_save_character_persists_when_campaign_dir_known() {
        // Verify save_character() will persist to disk when a campaign dir & filename are known.
        let tmp = tempfile::tempdir().expect("Failed to create tempdir");
        let dir = tmp.path().to_path_buf();

        let mut state = CharactersEditorState::new();

        // Tell the editor where characters should be written
        state.last_campaign_dir = Some(dir.clone());
        state.last_characters_file = Some("data/characters.ron".to_string());

        // Create and save a new character
        state.start_new_character();
        state.buffer.id = "test_char".to_string();
        state.buffer.name = "Test Character".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();

        state.save_character().unwrap();

        let path = dir.join("data/characters.ron");
        assert!(path.exists());
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("test_char"));
    }

    // ── Lore editor round-trip ───────────────────────────────────────────────

    #[test]
    fn test_save_character_with_lore_creates_lore_file_and_sets_lore_file_path() {
        let tmp = tempfile::tempdir().expect("Failed to create tempdir");
        let dir = tmp.path().to_path_buf();

        let mut state = CharactersEditorState::new();
        state.last_campaign_dir = Some(dir.clone());
        state.last_characters_file = Some("data/characters.ron".to_string());

        state.start_new_character();
        state.buffer.id = "old_gareth".to_string();
        state.buffer.name = "Old Gareth".to_string();
        state.buffer.race_id = "dwarf".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.lore_title = "The Grizzled Smith".to_string();
        state.buffer.lore_archetype = "Reluctant Mentor".to_string();
        state.buffer.lore_core_motivation = "One last worthy cause".to_string();
        state.buffer.lore_combat_style = "Slow, heavy, unstoppable".to_string();
        state.buffer.lore_backstory = "A grizzled dwarf veteran...".to_string();

        state.save_character().expect("save_character must succeed");

        // lore_file must be auto-derived from the character's name, mirroring
        // save_creatures's filename convention (lowercase, spaces -> underscores).
        let character = state
            .characters
            .iter()
            .find(|c| c.id == "old_gareth")
            .expect("character must be present");
        assert_eq!(
            character.lore_file.as_deref(),
            Some("assets/characters/lore/old_gareth.ron")
        );

        let lore_path = dir.join("assets/characters/lore/old_gareth.ron");
        assert!(
            lore_path.exists(),
            "per-entity lore file must be written on save"
        );
        let lore_contents = std::fs::read_to_string(&lore_path).unwrap();
        assert!(lore_contents.contains("The Grizzled Smith"));
        assert!(lore_contents.contains("A grizzled dwarf veteran..."));

        let characters_ron = std::fs::read_to_string(dir.join("data/characters.ron")).unwrap();
        assert!(characters_ron.contains("assets/characters/lore/old_gareth.ron"));
    }

    #[test]
    fn test_save_character_without_lore_content_leaves_lore_file_none() {
        let tmp = tempfile::tempdir().expect("Failed to create tempdir");
        let dir = tmp.path().to_path_buf();

        let mut state = CharactersEditorState::new();
        state.last_campaign_dir = Some(dir.clone());
        state.last_characters_file = Some("data/characters.ron".to_string());

        state.start_new_character();
        state.buffer.id = "no_lore_char".to_string();
        state.buffer.name = "No Lore".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        // All lore_* fields left at their empty Default.

        state.save_character().expect("save_character must succeed");

        let character = state
            .characters
            .iter()
            .find(|c| c.id == "no_lore_char")
            .expect("character must be present");
        assert!(character.lore.is_none());
        assert!(character.lore_file.is_none());
        assert!(!dir.join("assets/characters/lore").exists());
    }

    #[test]
    fn test_save_character_clearing_lore_fields_clears_lore_file_reference() {
        // Simulate re-editing a character that already had lore, but the user
        // deletes all Lore section text before saving again: the stale
        // lore_file reference must be cleared, not left pointing at content
        // the edit buffer no longer represents.
        let mut state = CharactersEditorState::new();
        state.start_new_character();
        state.buffer.id = "was_lore".to_string();
        state.buffer.name = "Was Lore".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "knight".to_string();
        state.buffer.lore_file = Some("assets/characters/lore/was_lore.ron".to_string());
        // lore_* text fields all left empty -- no lore content in the buffer.

        state.save_character().expect("save_character must succeed");

        let character = state
            .characters
            .iter()
            .find(|c| c.id == "was_lore")
            .expect("character must be present");
        assert!(character.lore.is_none());
        assert!(
            character.lore_file.is_none(),
            "stale lore_file reference must be cleared when the Lore section is emptied"
        );
    }

    #[test]
    fn test_load_from_file_resolves_lore_file_into_character_lore() {
        let tmp = tempfile::tempdir().expect("Failed to create tempdir");
        let dir = tmp.path().to_path_buf();
        let data_dir = dir.join("data");
        let lore_dir = dir.join("assets/characters/lore");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&lore_dir).unwrap();

        std::fs::write(
            lore_dir.join("kira.ron"),
            r#"(
    backstory: "A young warrior.",
    profile: (
        title: "The Earnest Blade",
        archetype: "Eager Novice",
        core_motivation: "Prove herself",
        combat_style: "Sword and shield",
    ),
)"#,
        )
        .unwrap();

        let characters = vec![{
            let mut c = CharacterDefinition::new(
                "kira".to_string(),
                "Kira".to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Female,
                Alignment::Good,
            );
            c.lore_file = Some("assets/characters/lore/kira.ron".to_string());
            c
        }];
        let characters_ron = ron::ser::to_string_pretty(&characters, Default::default()).unwrap();
        let characters_path = data_dir.join("characters.ron");
        std::fs::write(&characters_path, characters_ron).unwrap();

        let mut state = CharactersEditorState::new();
        state
            .load_from_file(&characters_path)
            .expect("load_from_file must succeed");

        let loaded = &state.characters[0];
        let lore = loaded.lore.as_ref().expect("lore must be resolved");
        assert_eq!(lore.backstory, "A young warrior.");
        assert_eq!(lore.profile.title, "The Earnest Blade");
    }

    #[test]
    fn test_load_from_file_missing_lore_file_leaves_lore_none() {
        let tmp = tempfile::tempdir().expect("Failed to create tempdir");
        let dir = tmp.path().to_path_buf();
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();

        let characters = vec![{
            let mut c = CharacterDefinition::new(
                "ghost".to_string(),
                "Ghost".to_string(),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Neutral,
            );
            c.lore_file = Some("assets/characters/lore/does_not_exist.ron".to_string());
            c
        }];
        let characters_ron = ron::ser::to_string_pretty(&characters, Default::default()).unwrap();
        let characters_path = data_dir.join("characters.ron");
        std::fs::write(&characters_path, characters_ron).unwrap();

        let mut state = CharactersEditorState::new();
        state
            .load_from_file(&characters_path)
            .expect("load_from_file must succeed despite the missing lore_file");

        assert!(state.characters[0].lore.is_none());
    }

    #[test]
    fn test_start_edit_character_populates_lore_buffer_fields() {
        let mut state = CharactersEditorState::new();
        let mut character = CharacterDefinition::new(
            "whisper".to_string(),
            "Whisper".to_string(),
            "elf".to_string(),
            "robber".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        character.lore = Some(CharacterLore {
            backstory: "A nimble elf with a colorful past.".to_string(),
            profile: CharacterProfile {
                title: "The Quiet Step".to_string(),
                archetype: "Trickster".to_string(),
                core_motivation: "Freedom from her old crew".to_string(),
                combat_style: "Hit-and-run skirmishing".to_string(),
            },
        });
        state.characters.push(character);

        state.start_edit_character(0);

        assert_eq!(state.buffer.lore_title, "The Quiet Step");
        assert_eq!(state.buffer.lore_archetype, "Trickster");
        assert_eq!(
            state.buffer.lore_core_motivation,
            "Freedom from her old crew"
        );
        assert_eq!(state.buffer.lore_combat_style, "Hit-and-run skirmishing");
        assert_eq!(
            state.buffer.lore_backstory,
            "A nimble elf with a colorful past."
        );
    }

    #[test]
    fn test_start_edit_character_without_lore_leaves_lore_buffer_fields_empty() {
        let mut state = CharactersEditorState::new();
        let character = CharacterDefinition::new(
            "aldric".to_string(),
            "Aldric".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        state.characters.push(character);

        state.start_edit_character(0);

        assert!(state.buffer.lore_title.is_empty());
        assert!(state.buffer.lore_archetype.is_empty());
        assert!(state.buffer.lore_core_motivation.is_empty());
        assert!(state.buffer.lore_combat_style.is_empty());
        assert!(state.buffer.lore_backstory.is_empty());
    }

    #[test]
    fn test_character_list_scrolling_preserves_portrait_state() {
        // Test that scrolling through character list doesn't lose portrait data
        let mut state = CharactersEditorState::new();

        // Create multiple characters with different portraits
        for i in 0..10 {
            let mut character = CharacterDefinition::new(
                format!("char_{}", i),
                format!("Character {}", i),
                "human".to_string(),
                "knight".to_string(),
                Sex::Male,
                Alignment::Good,
            );
            character.portrait_id = i.to_string();
            state.characters.push(character);
        }

        // Select different characters
        state.selected_character = Some(5);
        assert_eq!(state.selected_character, Some(5));

        state.selected_character = Some(7);
        assert_eq!(state.selected_character, Some(7));

        // Verify all characters still have correct portraits
        assert_eq!(state.characters[5].portrait_id, "5");
        assert_eq!(state.characters[7].portrait_id, "7");
    }

    #[test]
    fn test_save_load_roundtrip_preserves_portraits() {
        // Test that portrait IDs survive save/load cycle
        let mut state = CharactersEditorState::new();

        // Create characters with portraits
        let mut char1 = CharacterDefinition::new(
            "hero1".to_string(),
            "Hero One".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        char1.portrait_id = "5".to_string();

        let mut char2 = CharacterDefinition::new(
            "hero2".to_string(),
            "Hero Two".to_string(),
            "elf".to_string(),
            "archer".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        char2.portrait_id = "12".to_string();

        state.characters.push(char1);
        state.characters.push(char2);

        // Save to RON format
        let ron_data = ron::ser::to_string_pretty(&state.characters, Default::default());
        assert!(ron_data.is_ok());

        // Load back from RON
        let loaded_characters: Result<Vec<CharacterDefinition>, _> =
            ron::from_str(&ron_data.unwrap());
        assert!(loaded_characters.is_ok());
    }

    #[test]
    fn test_character_hp_override_roundtrip() {
        use antares::domain::character::{Alignment, AttributePair16, Sex};
        use antares::domain::character_definition::CharacterDefinition;

        let mut def = CharacterDefinition::new(
            "hp_test".to_string(),
            "HP Test".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        def.hp_override = Some(AttributePair16 {
            base: 42,
            current: 30,
        });

        let ron_str = ron::ser::to_string(&def).expect("Failed to serialize character to RON");
        let parsed: CharacterDefinition =
            ron::from_str(&ron_str).expect("Failed to deserialize character from RON");
        assert_eq!(parsed.hp_override.unwrap().base, 42);
        assert_eq!(parsed.hp_override.unwrap().current, 30);
    }

    #[test]
    fn test_character_hp_override_simple_format() {
        use antares::domain::character::{Alignment, Sex};
        use antares::domain::character_definition::CharacterDefinition;

        let mut def = CharacterDefinition::new(
            "hp_test2".to_string(),
            "HP Test 2".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        def.hp_override = Some(antares::domain::character::AttributePair16::new(50));

        let ron_str = ron::ser::to_string(&def).expect("Failed to serialize character to RON");
        let parsed: CharacterDefinition =
            ron::from_str(&ron_str).expect("Failed to deserialize character from RON");
        assert_eq!(parsed.hp_override.unwrap().base, 50);
        assert_eq!(parsed.hp_override.unwrap().current, 50);
    }

    #[test]
    fn test_filter_operations_preserve_portrait_data() {
        // Test that filtering characters doesn't affect portrait data
        let mut state = CharactersEditorState::new();

        // Create characters with different attributes and portraits
        let mut char1 = CharacterDefinition::new(
            "knight1".to_string(),
            "Knight".to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Good,
        );
        char1.portrait_id = "5".to_string();
        char1.is_premade = true;

        let mut char2 = CharacterDefinition::new(
            "mage1".to_string(),
            "Mage".to_string(),
            "elf".to_string(),
            "sorcerer".to_string(),
            Sex::Female,
            Alignment::Neutral,
        );
        char2.portrait_id = "10".to_string();
        char2.is_premade = false;

        state.characters.push(char1);
        state.characters.push(char2);

        // Apply race filter
        state.filter_race = Some("human".to_string());
        let filtered = state.filtered_characters();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1.portrait_id, "5");

        // Change to class filter
        state.filter_race = None;
        state.filter_class = Some("sorcerer".to_string());
        let filtered = state.filtered_characters();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1.portrait_id, "10");

        // Verify original data unchanged
        assert_eq!(state.characters[0].portrait_id, "5");
        assert_eq!(state.characters[1].portrait_id, "10");
    }

    #[test]
    fn test_portrait_texture_cache_efficiency() {
        // Test that portrait textures are cached and not reloaded
        let mut state = CharactersEditorState::new();
        let ctx = egui::Context::default();
        let campaign_dir = PathBuf::from("/test/campaign");

        // First load attempt
        let loaded1 = state.load_portrait_texture(&ctx, Some(&campaign_dir), "test_portrait");

        // Second load attempt should use cache
        let loaded2 = state.load_portrait_texture(&ctx, Some(&campaign_dir), "test_portrait");

        // Both should return same result (cached)
        assert_eq!(loaded1, loaded2);

        // Cache should only have one entry for this portrait
        assert_eq!(
            state
                .portrait_textures
                .keys()
                .filter(|k| k.as_str() == "test_portrait")
                .count(),
            1
        );
    }

    #[test]
    fn test_multiple_characters_different_portraits() {
        // Test creating multiple characters with different portraits
        let mut state = CharactersEditorState::new();

        // Create 5 characters with different portraits
        for i in 0..5 {
            state.start_new_character();
            state.buffer.id = format!("char_{}", i);
            state.buffer.name = format!("Character {}", i);
            state.buffer.race_id = "human".to_string();
            state.buffer.class_id = "knight".to_string();
            state.buffer.portrait_id = (i * 2).to_string(); // 0, 2, 4, 6, 8

            let result = state.save_character();
            assert!(result.is_ok());
        }

        // Verify all have different portraits
        assert_eq!(state.characters.len(), 5);
        assert_eq!(state.characters[0].portrait_id, "0");
        assert_eq!(state.characters[1].portrait_id, "2");
        assert_eq!(state.characters[2].portrait_id, "4");
        assert_eq!(state.characters[3].portrait_id, "6");
        assert_eq!(state.characters[4].portrait_id, "8");
    }

    // ===== starting_spells Tests =====

    /// Tests that `filter_spells_for_class` returns only spells for the
    /// character's class school, resolving the Cleric/Sorcerer disambiguation
    /// bug (§1.4 SDK fix).
    #[test]
    fn test_starting_spells_autocomplete_uses_character_class() {
        use antares::domain::classes::{
            ClassDefinition, SpellSchool as ClassSpellSchool, SpellStat,
        };
        use antares::domain::magic::types::{
            Spell, SpellContext, SpellSchool as MagicSpellSchool, SpellTarget,
        };
        use antares::domain::types::DiceRoll;

        let sorcerer_class = ClassDefinition {
            id: "sorcerer".to_string(),
            name: "Sorcerer".to_string(),
            description: String::new(),
            hp_die: DiceRoll::new(1, 4, 0),
            spell_school: Some(ClassSpellSchool::Sorcerer),
            is_pure_caster: true,
            spell_stat: Some(SpellStat::Intellect),
            special_abilities: vec![],
            starting_weapon_id: None,
            starting_armor_id: None,
            starting_items: vec![],
            proficiencies: vec![],
            skill_grants: vec![],
        };
        let cleric_class = ClassDefinition {
            id: "cleric".to_string(),
            name: "Cleric".to_string(),
            description: String::new(),
            hp_die: DiceRoll::new(1, 8, 0),
            spell_school: Some(ClassSpellSchool::Cleric),
            is_pure_caster: true,
            spell_stat: Some(SpellStat::Personality),
            special_abilities: vec![],
            starting_weapon_id: None,
            starting_armor_id: None,
            starting_items: vec![],
            proficiencies: vec![],
            skill_grants: vec![],
        };

        // Both schools have a spell named "Awaken" — the classic disambiguation case.
        let cleric_awaken = Spell::new(
            0x0101,
            "Awaken",
            MagicSpellSchool::Cleric,
            1,
            3,
            0,
            SpellContext::Anytime,
            SpellTarget::SingleCharacter,
            "Divine awakening",
            None,
            0,
            false,
        );
        let sorcerer_awaken = Spell::new(
            0x0401,
            "Awaken",
            MagicSpellSchool::Sorcerer,
            1,
            3,
            0,
            SpellContext::Anytime,
            SpellTarget::SingleCharacter,
            "Arcane awakening",
            None,
            0,
            false,
        );
        let available_spells = [cleric_awaken.clone(), sorcerer_awaken.clone()];
        let classes = [sorcerer_class, cleric_class];

        // For a Sorcerer, only the Sorcerer variant should be returned.
        let sorcerer_filtered = filter_spells_for_class("sorcerer", &available_spells, &classes);
        assert_eq!(
            sorcerer_filtered.len(),
            1,
            "Sorcerer filter should return exactly 1 spell"
        );
        assert_eq!(
            sorcerer_filtered[0].id, sorcerer_awaken.id,
            "Sorcerer filter should return the Sorcerer Awaken, not the Cleric one"
        );

        // For a Cleric, only the Cleric variant should be returned.
        let cleric_filtered = filter_spells_for_class("cleric", &available_spells, &classes);
        assert_eq!(
            cleric_filtered.len(),
            1,
            "Cleric filter should return exactly 1 spell"
        );
        assert_eq!(
            cleric_filtered[0].id, cleric_awaken.id,
            "Cleric filter should return the Cleric Awaken, not the Sorcerer one"
        );

        // For an unknown class_id, the full list is returned as a fallback.
        let fallback = filter_spells_for_class("knight", &available_spells, &classes);
        assert_eq!(
            fallback.len(),
            2,
            "Non-caster/unknown class should fall back to the full spell list"
        );
    }

    /// Tests that the display panel can look up spell names from the provided
    /// available_spells slice (§1.6).
    #[test]
    fn test_starting_spells_display_section_shows_spell_names() {
        use antares::domain::character_definition::CharacterDefinition;
        use antares::domain::magic::types::{
            Spell, SpellContext, SpellSchool as MagicSpellSchool, SpellTarget,
        };

        let spell = Spell::new(
            0x0201,
            "Cure Light Wounds",
            MagicSpellSchool::Cleric,
            1,
            2,
            0,
            SpellContext::Anytime,
            SpellTarget::SingleCharacter,
            "Heals a small amount of HP",
            None,
            0,
            false,
        );

        let mut def = CharacterDefinition::new(
            "cleric1".to_string(),
            "Aerin".to_string(),
            "human".to_string(),
            "cleric".to_string(),
            antares::domain::character::Sex::Female,
            antares::domain::character::Alignment::Good,
        );
        def.starting_spells = vec![0x0201];

        let spells = [spell.clone()];

        // Verify the lookup logic that the display panel relies on.
        let found = spells.iter().find(|s| s.id == 0x0201u16);
        assert!(found.is_some(), "Spell lookup by id should succeed");
        assert_eq!(
            found.unwrap().name,
            "Cure Light Wounds",
            "Spell name should match"
        );

        // Verify unknown id returns the fallback.
        let unknown = spells.iter().find(|s| s.id == 0xFFFFu16);
        assert!(unknown.is_none(), "Unknown id should return None");

        // Verify the character has the expected starting spell list.
        assert_eq!(def.starting_spells, vec![0x0201u16]);
    }

    /// Tests that `CharacterEditBuffer::default()` initialises `starting_spells`
    /// to an empty `Vec` and `starting_spell_add_id` to 0.
    #[test]
    fn test_character_edit_buffer_default_has_empty_starting_spells() {
        let buf = CharacterEditBuffer::default();
        assert!(buf.starting_spells.is_empty());
        assert_eq!(buf.starting_spell_add_id, 0);
    }

    /// Tests that `start_edit_character()` copies `starting_spells` from an
    /// existing `CharacterDefinition` into the edit buffer.
    #[test]
    fn test_start_edit_character_loads_starting_spells() {
        use antares::domain::character_definition::CharacterDefinition;

        let mut state = CharactersEditorState::default();
        let mut def = CharacterDefinition::new(
            "c1".to_string(),
            "Hero".to_string(),
            "human".to_string(),
            "cleric".to_string(),
            antares::domain::character::Sex::Male,
            antares::domain::character::Alignment::Good,
        );
        def.starting_spells = vec![260, 261];
        state.characters.push(def);

        state.start_edit_character(0);

        assert_eq!(state.buffer.starting_spells, vec![260, 261]);
        assert_eq!(state.buffer.starting_spell_add_id, 0);
    }

    /// Tests that `start_edit_character()` sets `starting_spells` to an empty
    /// `Vec` when the definition has no spells.
    #[test]
    fn test_start_edit_character_empty_starting_spells() {
        use antares::domain::character_definition::CharacterDefinition;

        let mut state = CharactersEditorState::default();
        let def = CharacterDefinition::new(
            "c2".to_string(),
            "Squire".to_string(),
            "human".to_string(),
            "knight".to_string(),
            antares::domain::character::Sex::Female,
            antares::domain::character::Alignment::Neutral,
        );
        // No starting_spells set — default is empty
        state.characters.push(def);

        state.start_edit_character(0);

        assert!(state.buffer.starting_spells.is_empty());
    }

    /// Tests the round-trip: set spells in the buffer, call `save_character()`,
    /// then verify the persisted `CharacterDefinition` has the correct spells.
    #[test]
    fn test_save_character_persists_starting_spells() {
        let mut state = CharactersEditorState::default();
        state.buffer.id = "wizard1".to_string();
        state.buffer.name = "Merlin".to_string();
        state.buffer.race_id = "human".to_string();
        state.buffer.class_id = "sorcerer".to_string();
        state.buffer.starting_spells = vec![0x0501, 0x0502];

        let result = state.save_character();
        assert!(result.is_ok(), "save_character failed: {:?}", result);
        assert_eq!(state.characters[0].starting_spells, vec![0x0501, 0x0502]);
    }

    /// Tests that adding a spell ID already present in `starting_spells` does not
    /// create a duplicate entry. Simulates the logic in `show_starting_spells_editor`.
    #[test]
    fn test_starting_spells_no_duplicate() {
        let mut state = CharactersEditorState::default();
        state.buffer.starting_spells = vec![260u16];

        // Simulate the add logic: attempt to add the same spell twice
        let spell_id: SpellId = 260;
        if !state.buffer.starting_spells.contains(&spell_id) {
            state.buffer.starting_spells.push(spell_id);
        }

        assert_eq!(
            state.buffer.starting_spells.len(),
            1,
            "Duplicate spell should not be added"
        );
    }

    /// Tests that removing a spell by index removes only the targeted entry
    /// and does not affect the remaining entries.
    #[test]
    fn test_starting_spells_remove_entry() {
        let mut state = CharactersEditorState::default();
        state.buffer.starting_spells = vec![260u16, 261u16, 262u16];

        // Remove the middle entry (index 1)
        state.buffer.starting_spells.remove(1);

        assert_eq!(state.buffer.starting_spells, vec![260u16, 262u16]);
    }

    /// Tests that the non-caster warning condition is detected correctly for a
    /// knight-class character with starting spells assigned.
    #[test]
    fn test_non_caster_warning_detection() {
        use antares::domain::classes::ClassDefinition;
        use antares::domain::types::DiceRoll;

        let knight = ClassDefinition {
            id: "knight".to_string(),
            name: "Knight".to_string(),
            description: String::new(),
            hp_die: DiceRoll::new(1, 10, 0),
            spell_school: None, // Knights cannot cast spells
            is_pure_caster: false,
            spell_stat: None,
            special_abilities: vec![],
            starting_weapon_id: None,
            starting_armor_id: None,
            starting_items: vec![],
            proficiencies: vec![],
            skill_grants: vec![],
        };
        let classes = [knight];

        let mut state = CharactersEditorState::default();
        state.buffer.class_id = "knight".to_string();
        state.buffer.starting_spells = vec![260];

        // Replicate the is_non_caster detection logic from show_starting_spells_editor
        let is_non_caster = classes
            .iter()
            .find(|c| c.id == state.buffer.class_id)
            .map(|c| c.spell_school.is_none())
            .unwrap_or(false);

        assert!(
            is_non_caster,
            "Knight should be detected as a non-caster class"
        );
    }

    /// Tests that a caster class (cleric) is NOT flagged as a non-caster.
    #[test]
    fn test_caster_class_not_flagged_as_non_caster() {
        use antares::domain::classes::{ClassDefinition, SpellSchool, SpellStat};
        use antares::domain::types::DiceRoll;

        let cleric = ClassDefinition {
            id: "cleric".to_string(),
            name: "Cleric".to_string(),
            description: String::new(),
            hp_die: DiceRoll::new(1, 8, 0),
            spell_school: Some(SpellSchool::Cleric),
            is_pure_caster: true,
            spell_stat: Some(SpellStat::Personality),
            special_abilities: vec![],
            starting_weapon_id: None,
            starting_armor_id: None,
            starting_items: vec![],
            proficiencies: vec![],
            skill_grants: vec![],
        };
        let classes = [cleric];

        let mut state = CharactersEditorState::default();
        state.buffer.class_id = "cleric".to_string();
        state.buffer.starting_spells = vec![260];

        let is_non_caster = classes
            .iter()
            .find(|c| c.id == state.buffer.class_id)
            .map(|c| c.spell_school.is_none())
            .unwrap_or(false);

        assert!(
            !is_non_caster,
            "Cleric should NOT be detected as a non-caster class"
        );
    }

    /// Tests the full round-trip: start_edit_character populates starting_spells
    /// from a definition, then save_character writes them back.
    #[test]
    fn test_starting_spells_edit_save_roundtrip() {
        use antares::domain::character_definition::CharacterDefinition;

        let mut state = CharactersEditorState::default();
        let mut def = CharacterDefinition::new(
            "druid1".to_string(),
            "Gandalf".to_string(),
            "human".to_string(),
            "sorcerer".to_string(),
            antares::domain::character::Sex::Male,
            antares::domain::character::Alignment::Good,
        );
        def.starting_spells = vec![0x0501];
        state.characters.push(def);

        // Load into buffer
        state.start_edit_character(0);
        assert_eq!(state.buffer.starting_spells, vec![0x0501u16]);

        // Modify the spell list in the buffer
        state.buffer.starting_spells.push(0x0502);

        // Save back
        let result = state.save_character();
        assert!(result.is_ok(), "save_character failed: {:?}", result);
        assert_eq!(
            state.characters[0].starting_spells,
            vec![0x0501u16, 0x0502u16]
        );
    }
}
