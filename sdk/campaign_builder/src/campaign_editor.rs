// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Campaign Metadata Editor
//!
//! A dedicated metadata editor for `CampaignMetadata` with a TwoColumn UI.
//!

//! - Finalized API and added examples, targeted unit tests, and developer guidance.
//! - Consolidated validation request flow so the app remains the single source of truth.
//! - Cleaned up UI/UX interactions and added tests for editor state transitions.
//!
//! Developer Notes:
//! - Design Pattern: The editor uses an edit-buffer (`CampaignMetadataEditBuffer`) so all
//!   changes remain transient until persisted. Call `apply_buffer_to_metadata()` to copy
//!   buffer data into the authoritative `metadata`.
//! - Validation: Editors should not directly invoke `validate_campaign()` while they
//!   hold UI-state borrows. Instead, set `validate_requested` to true (callers can
//!   use `consume_validate_request()` to check the flag), then let the main app run the
//!   centralized validator. This avoids borrow issues with egui and maintains a single
//!   validation entry point.
//! - UI ID collision avoidance:
//!   Avoid using `egui::ComboBox::from_label("")` with an empty label. Instead:
//!   - Use `egui::ComboBox::from_id_source("unique_id")` when the UI label is displayed elsewhere (e.g., grid cell `ui.label("...")`).
//!   - Or `egui::ComboBox::from_label("UniqueLabel")` with a unique label when you want the ComboBox to render its own label.
//!     This ensures unique internal control IDs and avoids ID collisions when multiple ComboBoxes coexist in the same UI.
//! - Extensibility checklist for adding a new metadata field:
//!   1. Add the field to `CampaignMetadata` in `domain`.
//!   2. Add a matching field to `CampaignMetadataEditBuffer`.
//!   3. Update `from_metadata()` and `apply_to()` so values are round-tripped.
//!   4. Add UI controls in `show()` under the correct section (Overview/Files/Gameplay).
//!   5. Add validation checks to `validate_campaign()` and unit tests to cover edge-cases.
//!
//! API Notes:
//! - Use `save_to_file()` / `load_from_file()` for RON-based persistence.
//! - `show()` implements a TwoColumn layout and uses `ui_helpers` components for
//!   consistency with other editors.

use crate::editor_context::EditorContext;
use crate::ui_helpers::{
    compute_default_panel_height, show_standard_list_item, EditorToolbar, StandardListItemConfig,
    ToolbarAction, TwoColumnLayout,
};
use antares::domain::campaign::LevelUpMode;
use antares::domain::character::{FOOD_MAX, FOOD_MIN, PARTY_MAX_SIZE};
use antares::domain::world::npc::NpcDefinition;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

/// Editor mode for the campaign metadata editor
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CampaignEditorMode {
    /// Show the list/main entry view
    List,
    /// Creating a new campaign (rare)
    Creating,
    /// Editing an existing campaign
    Editing,
}

/// Logical sections for the two-column UI (for future use)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CampaignSection {
    /// Overview contains general campaign metadata (id, name, description)
    Overview,
    /// Files contains paths to data files used by the campaign
    Files,
    /// Gameplay contains starting positions, levels and difficulty settings
    Gameplay,
    /// Advanced includes extra fields and RON export utilities
    Advanced,
}

/// Edit buffer for the campaign metadata form.
///
/// This mirrors `CampaignMetadata` fields for editing. Using a buffer keeps
/// changes transient until the user confirms a save action.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignMetadataEditBuffer {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub engine_version: String,

    // Campaign configuration
    pub starting_map: String,
    pub starting_position: (u32, u32),
    pub starting_direction: String,
    pub starting_gold: u32,
    pub starting_food: u32,
    pub starting_innkeeper: String,
    pub max_party_size: usize,
    pub max_roster_size: usize,
    pub difficulty: crate::Difficulty,
    pub permadeath: bool,
    pub allow_multiclassing: bool,
    pub starting_level: u8,
    pub max_level: u8,
    pub level_up_mode: LevelUpMode,
    pub base_xp: u64,
    pub xp_multiplier: f64,

    // Starting date/time (split from GameTime for ergonomic drag-value editing)
    /// Starting year (1-based)
    pub starting_year: u32,
    /// Starting month within the year (1-based, 1–12)
    pub starting_month: u32,
    /// Starting day within the month (1-based, 1–30)
    pub starting_day: u32,
    /// Starting hour (0–23)
    pub starting_hour: u8,
    /// Starting minute (0–59)
    pub starting_minute: u8,

    // Data file paths
    pub items_file: String,
    pub spells_file: String,
    pub monsters_file: String,
    pub classes_file: String,
    pub races_file: String,
    pub characters_file: String,
    pub maps_dir: String,
    pub quests_file: String,
    pub dialogue_file: String,
    pub npcs_file: String,
    pub conditions_file: String,
    pub proficiencies_file: String,
    pub skills_file: String,
    pub creatures_file: String,
    pub stock_templates_file: String,
    pub furniture_file: String,
    pub landscape_file: String,
    pub terrain_file: String,
    pub levels_file: String,
}

impl CampaignMetadataEditBuffer {
    /// Create a buffer from an existing `CampaignMetadata` instance.
    pub fn from_metadata(m: &crate::CampaignMetadata) -> Self {
        Self {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            author: m.author.clone(),
            description: m.description.clone(),
            engine_version: m.engine_version.clone(),
            starting_map: m.starting_map.clone(),
            starting_position: m.starting_position,
            starting_direction: m.starting_direction.clone(),
            starting_gold: m.starting_gold,
            starting_food: m.starting_food,
            starting_innkeeper: m.starting_innkeeper.clone(),
            max_party_size: m.max_party_size,
            max_roster_size: m.max_roster_size,
            difficulty: m.difficulty,
            permadeath: m.permadeath,
            allow_multiclassing: m.allow_multiclassing,
            starting_level: m.starting_level,
            max_level: m.max_level,
            level_up_mode: m.level_up_mode.clone(),
            base_xp: m.base_xp,
            xp_multiplier: m.xp_multiplier,
            starting_year: m.starting_time.year,
            starting_month: m.starting_time.month,
            starting_day: m.starting_time.day,
            starting_hour: m.starting_time.hour,
            starting_minute: m.starting_time.minute,
            items_file: m.items_file.clone(),
            spells_file: m.spells_file.clone(),
            monsters_file: m.monsters_file.clone(),
            classes_file: m.classes_file.clone(),
            races_file: m.races_file.clone(),
            characters_file: m.characters_file.clone(),
            maps_dir: m.maps_dir.clone(),
            quests_file: m.quests_file.clone(),
            dialogue_file: m.dialogue_file.clone(),
            npcs_file: m.npcs_file.clone(),
            conditions_file: m.conditions_file.clone(),
            proficiencies_file: m.proficiencies_file.clone(),
            skills_file: m.skills_file.clone(),
            creatures_file: m.creatures_file.clone(),
            stock_templates_file: m.stock_templates_file.clone(),
            furniture_file: m.furniture_file.clone(),
            landscape_file: m.landscape_file.clone(),
            terrain_file: m.terrain_file.clone(),
            levels_file: m.levels_file.clone(),
        }
    }

    /// Apply buffer values into an existing `CampaignMetadata` instance.
    pub fn apply_to(&self, dest: &mut crate::CampaignMetadata) {
        dest.id = self.id.clone();
        dest.name = self.name.clone();
        dest.version = self.version.clone();
        dest.author = self.author.clone();
        dest.description = self.description.clone();
        dest.engine_version = self.engine_version.clone();
        dest.starting_map = self.starting_map.clone();
        dest.starting_position = self.starting_position;
        dest.starting_direction = self.starting_direction.clone();
        dest.starting_gold = self.starting_gold;
        dest.starting_food = self.starting_food;
        dest.starting_innkeeper = self.starting_innkeeper.clone();
        dest.max_party_size = self.max_party_size;
        dest.max_roster_size = self.max_roster_size;
        dest.difficulty = self.difficulty;
        dest.permadeath = self.permadeath;
        dest.allow_multiclassing = self.allow_multiclassing;
        dest.starting_level = self.starting_level;
        dest.max_level = self.max_level;
        dest.level_up_mode = self.level_up_mode.clone();
        dest.base_xp = self.base_xp;
        dest.xp_multiplier = self.xp_multiplier;
        dest.starting_time = antares::domain::types::GameTime::new_full(
            self.starting_year.max(1),
            self.starting_month.clamp(1, 12),
            self.starting_day.max(1),
            self.starting_hour.min(23),
            self.starting_minute.min(59),
        );
        dest.items_file = self.items_file.clone();
        dest.spells_file = self.spells_file.clone();
        dest.monsters_file = self.monsters_file.clone();
        dest.classes_file = self.classes_file.clone();
        dest.races_file = self.races_file.clone();
        dest.characters_file = self.characters_file.clone();
        dest.maps_dir = self.maps_dir.clone();
        dest.quests_file = self.quests_file.clone();
        dest.dialogue_file = self.dialogue_file.clone();
        dest.npcs_file = self.npcs_file.clone();
        dest.conditions_file = self.conditions_file.clone();
        dest.proficiencies_file = self.proficiencies_file.clone();
        dest.skills_file = self.skills_file.clone();
        dest.creatures_file = self.creatures_file.clone();
        dest.stock_templates_file = self.stock_templates_file.clone();
        dest.furniture_file = self.furniture_file.clone();
        dest.landscape_file = self.landscape_file.clone();
        dest.terrain_file = self.terrain_file.clone();
        dest.levels_file = self.levels_file.clone();
    }
}

impl Default for CampaignMetadataEditBuffer {
    fn default() -> Self {
        // Use the canonical CampaignMetadata defaults to seed the editor buffer.
        CampaignMetadataEditBuffer::from_metadata(&crate::CampaignMetadata::default())
    }
}

/// Editor state for the campaign metadata editor.
///
/// Stores the in-memory metadata and an edit buffer.
///
/// # Examples
///
/// ```
/// use campaign_builder::campaign_editor::{CampaignMetadataEditorState, CampaignEditorMode};
///
/// let mut state = CampaignMetadataEditorState::new();
/// assert_eq!(state.mode, CampaignEditorMode::List);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignMetadataEditorState {
    /// Editor mode: List / Creating / Editing
    pub mode: CampaignEditorMode,

    /// Metadata currently loaded (authoritative)
    pub metadata: crate::CampaignMetadata,

    /// Edit buffer that mirrors `metadata` while editing
    pub buffer: CampaignMetadataEditBuffer,

    /// Search filter for the Starting Innkeeper ComboBox (case-insensitive)
    pub innkeeper_search: String,

    /// Selected left-side section
    pub selected_section: Option<CampaignSection>,

    /// Unsaved changes in the buffer
    pub has_unsaved_changes: bool,

    /// Import/export dialog and buffer (future)
    pub show_import_dialog: bool,
    pub import_export_buffer: String,

    /// Flag set when the editor requests app-level validation (e.g., user clicked Validate)
    pub validate_requested: bool,
}

impl Default for CampaignMetadataEditorState {
    fn default() -> Self {
        Self {
            mode: CampaignEditorMode::List,
            metadata: crate::CampaignMetadata::default(),
            buffer: CampaignMetadataEditBuffer::default(),
            innkeeper_search: String::new(),
            selected_section: Some(CampaignSection::Overview),
            has_unsaved_changes: false,
            show_import_dialog: false,
            import_export_buffer: String::new(),
            validate_requested: false,
        }
    }
}

impl CampaignMetadataEditorState {
    /// Create a new campaign metadata editor state
    pub fn new() -> Self {
        Self::default()
    }

    /// Begin editing the currently loaded metadata
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::{CampaignMetadataEditorState, CampaignEditorMode};
    ///
    /// let mut state = CampaignMetadataEditorState::new();
    /// // Set initial metadata using the public edit buffer and apply it
    /// state.buffer.id = "x".to_string();
    /// state.apply_buffer_to_metadata();
    /// state.start_edit();
    /// assert_eq!(state.mode, CampaignEditorMode::Editing);
    /// assert_eq!(state.buffer.id, "x");
    /// ```
    pub fn start_edit(&mut self) {
        self.mode = CampaignEditorMode::Editing;
        self.buffer = CampaignMetadataEditBuffer::from_metadata(&self.metadata);
        self.has_unsaved_changes = false;
    }

    /// Cancel the current edit, restoring the buffer to the loaded metadata.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::{CampaignMetadataEditorState, CampaignEditorMode};
    ///
    /// let mut state = CampaignMetadataEditorState::new();
    /// // Set authoritative metadata via the public buffer API
    /// state.buffer.id = "orig_id".to_string();
    /// state.apply_buffer_to_metadata();
    /// state.start_edit();
    /// state.buffer.id = "modified".to_string();
    /// state.cancel_edit();
    /// assert_eq!(state.mode, CampaignEditorMode::List);
    /// assert_eq!(state.buffer.id, "orig_id");
    /// ```
    pub fn cancel_edit(&mut self) {
        self.buffer = CampaignMetadataEditBuffer::from_metadata(&self.metadata);
        self.has_unsaved_changes = false;
        self.mode = CampaignEditorMode::List;
    }

    /// Apply the buffer to the authoritative metadata and mark unsaved.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::CampaignMetadataEditorState;
    ///
    /// let mut state = CampaignMetadataEditorState::new();
    /// state.start_edit();
    /// state.buffer.id = "my_campaign".to_string();
    /// state.apply_buffer_to_metadata();
    /// assert!(state.has_unsaved_changes);
    /// // Verify via public API: cancel then restart edit to repopulate the buffer from metadata
    /// state.cancel_edit();
    /// state.start_edit();
    /// assert_eq!(state.buffer.id, "my_campaign");
    /// ```
    pub fn apply_buffer_to_metadata(&mut self) {
        self.buffer.apply_to(&mut self.metadata);
        self.has_unsaved_changes = true;
    }

    /// Set the starting innkeeper ID in the edit buffer, marking the editor as having unsaved changes.
    ///
    /// This centralizes the mutation so tests can assert expected side-effects without
    /// needing to run egui UI interactions.
    pub fn set_starting_innkeeper(&mut self, id: impl Into<String>, unsaved_changes: &mut bool) {
        self.buffer.starting_innkeeper = id.into();
        self.has_unsaved_changes = true;
        *unsaved_changes = true;
    }

    /// Returns innkeeper NPCs filtered by the current `innkeeper_search` string.
    ///
    /// The search is case-insensitive and matches against the NPC's `id` or `name`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::CampaignMetadataEditorState;
    /// use antares::domain::world::npc::NpcDefinition;
    /// let mut state = CampaignMetadataEditorState::new();
    /// state.innkeeper_search = "mary".to_string();
    /// let npc = NpcDefinition {
    ///     id: "inn_mary".to_string(),
    ///     name: "Mary".to_string(),
    ///     description: String::new(),
    ///     portrait_id: "p.png".to_string(),
    ///     dialogue_id: None,
    ///     creature_id: None,
    ///     sprite: None,
    ///     quest_ids: Vec::new(),
    ///     faction: None,
    ///     is_merchant: false,
    ///     is_innkeeper: true,
    ///     is_priest: false,
    ///     is_trainer: false,
    ///     stock_template: None,
    ///     service_catalog: None,
    ///     economy: None,
    ///     training_fee_base: None,
    ///     training_fee_multiplier: None,
    ///     is_skill_trainer: false,
    ///     trainable_skill_ids: vec![],
    ///     skill_training_fee_base: None,
    ///     skill_training_fee_multiplier: None,
    ///     skill_training_max_rank: None,
    ///     combat_switch: None,
    ///     suppress_flag: None,
    /// };
    /// let npcs = [npc];
    /// let filtered = state.visible_innkeepers(&npcs);
    /// assert_eq!(filtered.len(), 1);
    /// ```
    pub fn visible_innkeepers<'a>(&self, npcs: &'a [NpcDefinition]) -> Vec<&'a NpcDefinition> {
        let search = self.innkeeper_search.trim().to_lowercase();
        npcs.iter()
            .filter(|n| n.is_innkeeper)
            .filter(|n| {
                if search.is_empty() {
                    true
                } else {
                    n.id.to_lowercase().contains(&search) || n.name.to_lowercase().contains(&search)
                }
            })
            .collect()
    }

    /// Consume the current validation request flag.
    /// Consume the current validation request flag.
    ///
    /// Returns `true` if a validation was requested since the last call, and resets the flag.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::CampaignMetadataEditorState;
    ///
    /// let mut state = CampaignMetadataEditorState::new();
    /// state.validate_requested = true;
    /// assert!(state.consume_validate_request());
    /// assert!(!state.validate_requested);
    /// ```
    pub fn consume_validate_request(&mut self) -> bool {
        let requested = self.validate_requested;
        self.validate_requested = false;
        requested
    }

    /// Save the current authoritative metadata to the given path using RON.
    ///
    /// Returns `crate::CampaignBuilderError` on error.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::CampaignMetadataEditorState;
    ///
    /// let state = CampaignMetadataEditorState::new();
    /// let tmpdir = tempfile::tempdir().unwrap();
    /// let path = tmpdir.path().join("campaign_save.ron");
    /// let _ = state.save_to_file(path.as_path());
    /// ```
    pub fn save_to_file(&self, path: &Path) -> Result<(), crate::CampaignBuilderError> {
        let s = ron::ser::to_string_pretty(&self.metadata, ron::ser::PrettyConfig::default())?;
        fs::write(path, s)?;
        Ok(())
    }

    /// Load campaign metadata from a RON file and replace the current authoritative metadata.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::campaign_editor::CampaignMetadataEditorState;
    ///
    /// let mut state = CampaignMetadataEditorState::new();
    /// let tmpdir = tempfile::tempdir().unwrap();
    /// let path = tmpdir.path().join("campaign_load.ron");
    /// // If a valid RON file exists at `path`, the following loads the metadata.
    /// let _ = state.load_from_file(path.as_path());
    /// ```
    pub fn load_from_file(&mut self, path: &Path) -> Result<(), crate::CampaignBuilderError> {
        let contents = fs::read_to_string(path)?;
        let parsed: crate::CampaignMetadata = ron::from_str(&contents)?;
        self.metadata = parsed;
        self.buffer = CampaignMetadataEditBuffer::from_metadata(&self.metadata);
        self.has_unsaved_changes = false;
        Ok(())
    }

    /// Show the editor UI within the main campaign builder panel.
    ///
    /// This mirrors the previous `show_metadata_editor` in `main.rs` but delegates
    /// rendering and form state to `CampaignMetadataEditorState`. The function
    /// accepts references to the running app's `campaign` and state helpers to
    /// persist and save files.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        metadata: &mut crate::CampaignMetadata,
        campaign_path: &mut Option<PathBuf>,
        npcs: &[NpcDefinition],
        ctx: &mut EditorContext<'_>,
    ) {
        // Render using the provided NPC list so the UI can show the innkeeper dropdown
        self.render_ui(ui, metadata, campaign_path, npcs, ctx);
    }

    // Note: `show_with_npcs()` wrapper removed — call `show(..., npcs)` directly.

    /// Internal renderer shared by `show()` and `show_with_npcs()`.
    ///
    /// This function contains the full UI logic previously hosted in `show()`.
    /// It accepts an `npcs` slice to allow the starting-innkeeper control to
    /// render a filtered ComboBox when NPCs are available.
    fn render_ui(
        &mut self,
        ui: &mut egui::Ui,
        metadata: &mut crate::CampaignMetadata,
        campaign_path: &mut Option<PathBuf>,
        npcs: &[NpcDefinition],
        ctx: &mut EditorContext<'_>,
    ) {
        ui.heading("Campaign Metadata");
        ui.add_space(5.0);
        ui.label("Basic information about your campaign");
        ui.separator();

        // Toolbar (basic) - supports Search / Save / Load / Import / Export
        let toolbar_action = EditorToolbar::new("Campaign").with_total_count(1).show(ui);

        match toolbar_action {
            ToolbarAction::Save => {
                self.apply_buffer_to_metadata();
                if let Some(path) = campaign_path.as_ref() {
                    if let Err(e) = self.save_to_file(path.as_path()) {
                        *ctx.status_message = format!("Save failed: {}", e);
                    } else {
                        *ctx.unsaved_changes = false;
                        *ctx.status_message = format!("Saved campaign to: {}", path.display());
                        // Apply the updated metadata back to the shared campaign metadata
                        *metadata = self.metadata.clone();
                        // Request a validation run so the Validation panel reflects the saved changes
                        self.validate_requested = true;
                    }
                } else if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("campaign.ron")
                    .add_filter("RON", &["ron"])
                    .save_file()
                {
                    if let Err(e) = self.save_to_file(path.as_path()) {
                        *ctx.status_message = format!("Save failed: {}", e);
                    } else {
                        *ctx.unsaved_changes = false;
                        *ctx.status_message = format!("Saved campaign to: {}", path.display());
                        *campaign_path = Some(path);
                        // Also update the shared campaign metadata and request validation on Save As
                        *metadata = self.metadata.clone();
                        self.validate_requested = true;
                    }
                }
            }
            ToolbarAction::Load => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("RON", &["ron"])
                    .pick_file()
                {
                    match self.load_from_file(path.as_path()) {
                        Ok(_) => {
                            *metadata = self.metadata.clone();
                            *ctx.unsaved_changes = false;
                            *ctx.status_message =
                                format!("Loaded campaign from: {}", path.display());
                        }
                        Err(e) => {
                            *ctx.status_message = format!("Failed to load campaign: {}", e);
                        }
                    }
                }
            }
            _ => {}
        }

        // Two-column layout: left side lists sections, right side shows the form for that section.
        // Two-column layout: sections on left, form on right.
        let new_selected = Cell::new(self.selected_section.unwrap_or(CampaignSection::Overview));
        let meta_id = self.metadata.id.clone();
        let meta_name = self.metadata.name.clone();
        let meta_version = self.metadata.version.clone();
        let meta_description = self.metadata.description.clone();

        TwoColumnLayout::new("campaign_metadata_layout")
            .with_left_width(300.0)
            .with_min_height(compute_default_panel_height(ui))
            .show_split(
                ui,
                |left_ui| {
                    left_ui.heading("Sections");
                    left_ui.separator();

                    // List of sections (mutate local `new_selected`, not `self`).
                    let sections: [(&str, &str, CampaignSection); 4] = [
                        ("📋", "Overview", CampaignSection::Overview),
                        ("⚔️", "Gameplay", CampaignSection::Gameplay),
                        ("📁", "Files", CampaignSection::Files),
                        ("⚙️", "Advanced", CampaignSection::Advanced),
                    ];

                    for (icon, label, section) in sections {
                        let is_selected = new_selected.get() == section;
                        let config = StandardListItemConfig::new(label)
                            .with_icon(icon)
                            .selected(is_selected)
                            .with_context_menu(false);
                        let (clicked, _) = show_standard_list_item(left_ui, config);
                        if clicked {
                            new_selected.set(section);
                        }
                    }

                    left_ui.separator();
                    left_ui.heading("Preview");
                    left_ui.add_space(6.0);
                    left_ui.label(format!("ID: {}", meta_id));
                    left_ui.label(format!("Name: {}", meta_name));
                    left_ui.label(format!("Version: {}", meta_version));
                    left_ui.add_space(4.0);
                    if !meta_description.is_empty() {
                        left_ui.label(egui::RichText::new(&meta_description).small());
                    } else {
                        left_ui.colored_label(egui::Color32::GRAY, "No description");
                    }
                },
                |right_ui| {
                    // Show the selected section's form
                    let selected = new_selected.get();
                    match selected {
                        CampaignSection::Overview => {
                            // Overview grid: ID, Name, Version, Author, Engine, Description
                            egui::Grid::new("campaign_overview_grid")
                                .num_columns(2)
                                .spacing([10.0, 8.0])
                                .striped(true)
                                .show(right_ui, |ui| {
                                    ui.label("Campaign ID:");
                                    if ui.text_edit_singleline(&mut self.buffer.id).changed() {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Name:");
                                    if ui.text_edit_singleline(&mut self.buffer.name).changed() {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Version:");
                                    if ui.text_edit_singleline(&mut self.buffer.version).changed() {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Author:");
                                    if ui.text_edit_singleline(&mut self.buffer.author).changed() {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Engine Version:");
                                    if ui
                                        .text_edit_singleline(&mut self.buffer.engine_version)
                                        .changed()
                                    {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();
                                });

                            right_ui.add_space(10.0);
                            right_ui.label("Description:");
                            let response = right_ui.add(
                                egui::TextEdit::multiline(&mut self.buffer.description)
                                    .desired_rows(6),
                            );
                            if response.changed() {
                                self.has_unsaved_changes = true;
                                *ctx.unsaved_changes = true;
                            }
                        }

                        CampaignSection::Files => {
                            // Files grid ordered to match EditorTab sequence:
                            // Items, Spells, Conditions, Monsters, Maps, Quests, Classes, Races, Characters, Dialogues, NPCs, Stock Templates, Proficiencies, Creatures
                            egui::Grid::new("campaign_files_grid")
                                .num_columns(2)
                                .spacing([10.0, 8.0])
                                .striped(true)
                                .show(right_ui, |ui| {
                                    // Items File
                                    ui.label("Items File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.items_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.items_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Spells File
                                    ui.label("Spells File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.spells_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.spells_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Conditions File
                                    ui.label("Conditions File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.conditions_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.conditions_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Monsters File
                                    ui.label("Monsters File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.monsters_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.monsters_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Maps Directory
                                    ui.label("Maps Directory:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.maps_dir)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📂").on_hover_text("Browse Folder").clicked()
                                        {
                                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                                self.buffer.maps_dir = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Quests File
                                    ui.label("Quests File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.quests_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.quests_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Classes File
                                    ui.label("Classes File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.classes_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.classes_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Races File
                                    ui.label("Races File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.races_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.races_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Characters File
                                    ui.label("Characters File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.characters_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.characters_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Dialogues File
                                    ui.label("Dialogues File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.dialogue_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.dialogue_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // NPCs File
                                    ui.label("NPCs File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.npcs_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.npcs_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // NPC Stock Templates File
                                    ui.label("NPC Stock Templates File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.stock_templates_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.stock_templates_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Proficiencies File
                                    ui.label("Proficiencies File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.proficiencies_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.proficiencies_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Skills File
                                    ui.label("Skills File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.skills_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.skills_file = p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Creatures File
                                    ui.label("Creatures File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.creatures_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.creatures_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Furniture File
                                    ui.label("Furniture File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.furniture_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.furniture_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Landscape File
                                    ui.label("Landscape File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.landscape_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.landscape_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Terrain File
                                    ui.label("Terrain File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.terrain_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.terrain_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    // Levels File
                                    ui.label("Levels File:");
                                    ui.horizontal(|ui| {
                                        if ui
                                            .text_edit_singleline(&mut self.buffer.levels_file)
                                            .changed()
                                        {
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.button("📁").on_hover_text("Browse").clicked() {
                                            if let Some(p) = rfd::FileDialog::new()
                                                .add_filter("RON", &["ron"])
                                                .pick_file()
                                            {
                                                self.buffer.levels_file =
                                                    p.display().to_string();
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        }
                                    });
                                    ui.end_row();
                                });
                        }

                        CampaignSection::Gameplay => {
                            // Gameplay grid: starting map/position/direction, gold/food, difficulty, flags, levels, limits
                            egui::Grid::new("campaign_gameplay_grid")
                                .num_columns(2)
                                .spacing([10.0, 8.0])
                                .striped(true)
                                .show(right_ui, |ui| {
                                    ui.label("Starting Map:");
                                    if ui
                                        .text_edit_singleline(&mut self.buffer.starting_map)
                                        .changed()
                                    {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Starting Position (X, Y):");
                                    ui.horizontal(|ui| {
                                        let mut x = self.buffer.starting_position.0 as i32;
                                        let mut y = self.buffer.starting_position.1 as i32;
                                        if ui.add(egui::DragValue::new(&mut x)).changed() {
                                            self.buffer.starting_position.0 = x.max(0) as u32;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                        if ui.add(egui::DragValue::new(&mut y)).changed() {
                                            self.buffer.starting_position.1 = y.max(0) as u32;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }
                                    });
                                    ui.end_row();

                                    ui.label("Starting Direction:");
                                    let mut dir = self.buffer.starting_direction.clone();
                                    // Use `from_id_source` to avoid ID collisions with other ComboBoxes in the UI
                                    egui::ComboBox::from_id_salt("campaign_starting_direction")
                                        .selected_text(dir.clone())
                                        .show_ui(ui, |ui| {
                                            for d in &["North", "East", "South", "West"] {
                                                if ui.selectable_label(dir == *d, *d).clicked() {
                                                    dir = (*d).to_string();
                                                    self.buffer.starting_direction = dir.clone();
                                                    self.has_unsaved_changes = true;
                                                    *ctx.unsaved_changes = true;
                                                }
                                            }
                                        });
                                    ui.end_row();

                                    ui.label("Starting Date/Time:")
                                        .on_hover_text("Year, month (1–12), day, hour (0–23), and minute (0–59) at which the campaign begins");
                                    ui.horizontal(|ui| {
                                        ui.label("Year");
                                        let mut year = self.buffer.starting_year as i32;
                                        if ui
                                            .add(egui::DragValue::new(&mut year).range(1..=9999))
                                            .changed()
                                        {
                                            self.buffer.starting_year = year.max(1) as u32;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }

                                        ui.label("Month");
                                        let mut month = self.buffer.starting_month as i32;
                                        if ui
                                            .add(egui::DragValue::new(&mut month).range(1..=12))
                                            .changed()
                                        {
                                            self.buffer.starting_month =
                                                month.clamp(1, 12) as u32;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }

                                        ui.label("Day");
                                        let mut day = self.buffer.starting_day as i32;
                                        if ui
                                            .add(egui::DragValue::new(&mut day).range(1..=30))
                                            .changed()
                                        {
                                            self.buffer.starting_day = day.max(1) as u32;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }

                                        ui.label("Hour");
                                        let mut hour = self.buffer.starting_hour as i32;
                                        if ui
                                            .add(egui::DragValue::new(&mut hour).range(0..=23))
                                            .changed()
                                        {
                                            self.buffer.starting_hour = hour.clamp(0, 23) as u8;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }

                                        ui.label("Min");
                                        let mut minute = self.buffer.starting_minute as i32;
                                        if ui
                                            .add(egui::DragValue::new(&mut minute).range(0..=59))
                                            .changed()
                                        {
                                            self.buffer.starting_minute =
                                                minute.clamp(0, 59) as u8;
                                            self.has_unsaved_changes = true;
                                            *ctx.unsaved_changes = true;
                                        }

                                        // Preview the time-of-day period next to the spinners
                                        let preview_time =
                                            antares::domain::types::GameTime::new_full(
                                                self.buffer.starting_year.max(1),
                                                self.buffer.starting_month.clamp(1, 12),
                                                self.buffer.starting_day.max(1),
                                                self.buffer.starting_hour.min(23),
                                                self.buffer.starting_minute.min(59),
                                            );
                                        ui.colored_label(
                                            egui::Color32::GRAY,
                                            format!(
                                                "({})",
                                                period_label(preview_time.time_of_day())
                                            ),
                                        );
                                    });
                                    ui.end_row();

                                    ui.label("Starting Gold:");
                                    let mut gold = self.buffer.starting_gold as i64;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut gold)
                                                .range(0..=crate::STARTING_GOLD_MAX as i64),
                                        )
                                        .changed()
                                    {
                                        self.buffer.starting_gold = gold.max(0) as u32;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Starting Food:");
                                    let mut food = self.buffer.starting_food as i64;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut food)
                                                .range(FOOD_MIN as i64..=FOOD_MAX as i64),
                                        )
                                        .changed()
                                    {
                                        self.buffer.starting_food =
                                            (food.max(FOOD_MIN as i64)) as u32;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Starting Innkeeper:")
                                        .on_hover_text("Default innkeeper NPC where non-party premade characters start (choose an innkeeper or enter a custom ID)");
                                    // Build the list of innkeeper NPCs (filtered by search)
                                    let innkeeper_list = self.visible_innkeepers(npcs);

                                    ui.horizontal(|ui| {
                                        if !innkeeper_list.is_empty() {
                                            // Display selected NPC name/id if it exists in the full npc list,
                                            // otherwise show raw buffer content.
                                            let selected_text = npcs
                                                .iter()
                                                .find(|n| n.id == self.buffer.starting_innkeeper)
                                                .map(|npc| format!("{} ({})", npc.name, npc.id))
                                                .unwrap_or_else(|| self.buffer.starting_innkeeper.clone());

                                            egui::ComboBox::from_id_salt("campaign_starting_innkeeper")
                                                .selected_text(selected_text)
                                                .show_ui(ui, |ui| {
                                                    // Simple in-dropdown search box (updates `innkeeper_search` in state)
                                                    ui.horizontal(|ui| {
                                                        ui.label("Search:");
                                                        if ui
                                                            .add(
                                                                egui::TextEdit::singleline(&mut self.innkeeper_search)
                                                                    .desired_width(180.0),
                                                            )
                                                            .changed()
                                                        {
                                                            // Search term updated; filtered list will reflect it
                                                        }
                                                    });

                                                    for npc in innkeeper_list {
                                                        let label = format!("{} ({})", npc.name, npc.id);
                                                        if ui
                                                            .selectable_label(
                                                                self.buffer.starting_innkeeper == npc.id,
                                                                &label,
                                                            )
                                                            .clicked()
                                                        {
                                                            self.set_starting_innkeeper(npc.id.clone(), ctx.unsaved_changes);
                                                        }
                                                    }
                                                });
                                        } else {
                                            ui.colored_label(egui::Color32::GRAY, "[No innkeepers available]");
                                        }

                                        // Allow manual override or direct entry
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut self.buffer.starting_innkeeper)
                                                    .desired_width(200.0),
                                            )
                                            .changed()
                                        {
                                            // Trim and store the new innkeeper ID
                                            let new_id = self.buffer.starting_innkeeper.trim().to_string();
                                            self.set_starting_innkeeper(new_id, ctx.unsaved_changes);
                                        }
                                    });
                                    ui.end_row();

                                    ui.label("Difficulty:");
                                    // Use `from_id_source` to avoid ID collisions with other ComboBoxes in the UI
                                    egui::ComboBox::from_id_salt("campaign_difficulty")
                                        .selected_text(self.buffer.difficulty.as_str())
                                        .show_ui(ui, |ui| {
                                            for &diff in &crate::Difficulty::all() {
                                                if ui
                                                    .selectable_label(
                                                        self.buffer.difficulty == diff,
                                                        diff.as_str(),
                                                    )
                                                    .clicked()
                                                {
                                                    self.buffer.difficulty = diff;
                                                    self.has_unsaved_changes = true;
                                                    *ctx.unsaved_changes = true;
                                                }
                                            }
                                        });
                                    ui.end_row();

                                    ui.label("Permadeath:");
                                    if ui.checkbox(&mut self.buffer.permadeath, "").changed() {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Allow Multiclassing:");
                                    if ui
                                        .checkbox(&mut self.buffer.allow_multiclassing, "")
                                        .changed()
                                    {
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Starting Level:");
                                    let mut start_level = self.buffer.starting_level as i32;
                                    if ui
                                        .add(egui::DragValue::new(&mut start_level).range(1..=255))
                                        .changed()
                                    {
                                        self.buffer.starting_level = (start_level.max(1)) as u8;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Max Level:");
                                    let mut max_level = self.buffer.max_level as i32;
                                    if ui
                                        .add(egui::DragValue::new(&mut max_level).range(1..=255))
                                        .changed()
                                    {
                                        self.buffer.max_level = (max_level.max(1)) as u8;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Leveling System:");
                                    let current_level_up_mode = self.buffer.level_up_mode.clone();
                                    egui::ComboBox::from_id_salt("campaign_leveling_system")
                                        .selected_text(match current_level_up_mode {
                                            LevelUpMode::Auto => "Auto",
                                            LevelUpMode::NpcTrainer => "NPC Trainer",
                                        })
                                        .show_ui(ui, |ui| {
                                            if ui
                                                .selectable_label(
                                                    current_level_up_mode == LevelUpMode::Auto,
                                                    "Auto",
                                                )
                                                .clicked()
                                            {
                                                self.buffer.level_up_mode = LevelUpMode::Auto;
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                            if ui
                                                .selectable_label(
                                                    current_level_up_mode == LevelUpMode::NpcTrainer,
                                                    "NPC Trainer",
                                                )
                                                .clicked()
                                            {
                                                self.buffer.level_up_mode = LevelUpMode::NpcTrainer;
                                                self.has_unsaved_changes = true;
                                                *ctx.unsaved_changes = true;
                                            }
                                        });
                                    ui.end_row();

                                    ui.label("Base XP:");
                                    let mut base_xp = self.buffer.base_xp as i64;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut base_xp)
                                                .range(1..=100_000),
                                        )
                                        .changed()
                                    {
                                        self.buffer.base_xp = base_xp.max(1) as u64;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("XP Multiplier:");
                                    let mut xp_multiplier = self.buffer.xp_multiplier;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut xp_multiplier)
                                                .speed(0.1)
                                                .range(0.1..=10.0),
                                        )
                                        .changed()
                                    {
                                        self.buffer.xp_multiplier = xp_multiplier.max(0.1);
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Max Party Size:");
                                    let mut max_party = self.buffer.max_party_size as i32;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut max_party)
                                                .range(1..=(PARTY_MAX_SIZE as i32)),
                                        )
                                        .changed()
                                    {
                                        self.buffer.max_party_size = max_party.max(1) as usize;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();

                                    ui.label("Max Roster Size:");
                                    let mut roster = self.buffer.max_roster_size as i32;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut roster)
                                                .range(self.buffer.max_party_size as i32..=1000),
                                        )
                                        .changed()
                                    {
                                        self.buffer.max_roster_size =
                                            roster.max(self.buffer.max_party_size as i32) as usize;
                                        self.has_unsaved_changes = true;
                                        *ctx.unsaved_changes = true;
                                    }
                                    ui.end_row();
                                });

                            // Inline feedback for common configuration mistakes
                            if self.buffer.max_roster_size < self.buffer.max_party_size {
                                right_ui.colored_label(
                                    egui::Color32::RED,
                                    "Max roster size must be >= max party size.",
                                );
                            }
                            if (self.buffer.starting_level == 0)
                                || (self.buffer.starting_level > self.buffer.max_level)
                            {
                                right_ui.colored_label(
                                    egui::Color32::RED,
                                    "Starting level must be between 1 and max level.",
                                );
                            }
                        }

                        CampaignSection::Advanced => {
                            // Advanced shows a concise representation of all fields not included above, and a RON export utility
                            right_ui.label("Advanced");
                            right_ui.add_space(6.0);
                            right_ui.label("Engine & File Metadata (short)");
                            egui::Grid::new("campaign_advanced_grid")
                                .num_columns(2)
                                .spacing([10.0, 8.0])
                                .striped(true)
                                .show(right_ui, |ui| {
                                    ui.label("Engine Version:");
                                    ui.label(&self.buffer.engine_version);
                                    ui.end_row();

                                    ui.label("Starting Map:");
                                    ui.label(&self.buffer.starting_map);
                                    ui.end_row();

                                    ui.label("Data files path preview:");
                                    ui.label(&self.buffer.items_file);
                                    ui.end_row();
                                });

                            right_ui.add_space(10.0);
                            right_ui.horizontal(|ui| {
                                if ui.button("Export RON").clicked() {
                                    // Show dialog with RON content pre-filled (uses import/export dialog in ui_helpers)
                                    self.show_import_dialog = true;
                                    if let Ok(serialized) = ron::ser::to_string_pretty(
                                        &self.buffer,
                                        ron::ser::PrettyConfig::default(),
                                    ) {
                                        self.import_export_buffer = serialized;
                                    }
                                }
                            });

                            // Render import/export dialog if requested
                            if self.show_import_dialog {
                                let mut dlg_state =
                                    crate::ui_helpers::ImportExportDialogState::new();
                                dlg_state.open_export(self.import_export_buffer.clone());
                                let result = crate::ui_helpers::ImportExportDialog::new(
                                    "Export Campaign Metadata",
                                    &mut dlg_state,
                                )
                                .show(right_ui.ctx());
                                // import/export state is ephemeral for now
                                if let crate::ui_helpers::ImportExportResult::Cancel = result {
                                    self.show_import_dialog = false;
                                }
                            }
                        }
                    }

                    // Inspector bottom actions (Back, Save, Validate)
                    right_ui.add_space(10.0);
                    right_ui.separator();
                    right_ui.add_space(6.0);
                    right_ui.horizontal_wrapped(|ui| {
                        if ui.button("⬅ Back to List").clicked() {
                            self.mode = CampaignEditorMode::List;
                            ui.ctx().request_repaint();
                        }

                        if ui.button("💾 Save").clicked() {
                            self.apply_buffer_to_metadata();
                            if let Some(path) = campaign_path.as_ref() {
                                match self.save_to_file(path.as_path()) {
                                    Ok(_) => {
                                        *ctx.unsaved_changes = false;
                                        *ctx.status_message =
                                            format!("Saved campaign to {}", path.display());
                                        *metadata = self.metadata.clone();
                                        // Request a validation run after a successful save so the
                                        // Validation panel shows updated results.
                                        self.validate_requested = true;
                                    }
                                    Err(e) => *ctx.status_message = format!("Save failed: {}", e),
                                }
                            } else if let Some(path) = rfd::FileDialog::new()
                                .set_file_name("campaign.ron")
                                .add_filter("RON", &["ron"])
                                .save_file()
                            {
                                match self.save_to_file(path.as_path()) {
                                    Ok(_) => {
                                        *campaign_path = Some(path.clone());
                                        *ctx.unsaved_changes = false;
                                        *ctx.status_message =
                                            format!("Saved campaign to {}", path.display());
                                        *metadata = self.metadata.clone();
                                        // Request a validation run after a successful Save As
                                        // so the Validation panel shows updated results.
                                        self.validate_requested = true;
                                    }
                                    Err(e) => *ctx.status_message = format!("Save failed: {}", e),
                                }
                            }
                        }

                        if ui.button("❌ Cancel").clicked() {
                            self.cancel_edit();
                            ui.ctx().request_repaint();
                        }

                        if ui.button("✅ Validate").clicked() {
                            // Apply pending edits in the buffer to the editor's metadata and
                            // update the shared `metadata` reference so the app-level validator
                            // validates the latest values without requiring an explicit save.
                            self.apply_buffer_to_metadata();
                            *metadata = self.metadata.clone();

                            // Signal to the app that validation was requested. The app should
                            // call `validate_campaign()` and switch to the Validation tab when
                            // this flag is set.
                            self.validate_requested = true;

                            *ctx.status_message =
                                "Validation requested from Campaign metadata editor".to_string();
                            ui.ctx().request_repaint();
                        }
                    });
                },
            );

        // Persist the potentially changed selection back into the state
        self.selected_section = Some(new_selected.get());

        // End TwoColumnLayout
    }

    pub fn innkeepers_from_npcs(npcs: &[NpcDefinition]) -> Vec<NpcDefinition> {
        npcs.iter().filter(|n| n.is_innkeeper).cloned().collect()
    }
}

/// Returns a short display label for a [`antares::domain::types::TimeOfDay`] period,
/// used as a preview hint next to the Starting Date/Time spinners in the Gameplay section.
///
/// # Examples
///
/// ```
/// use antares::domain::types::TimeOfDay;
/// use campaign_builder::campaign_editor::period_label;
///
/// assert_eq!(period_label(TimeOfDay::Morning), "Morning");
/// assert_eq!(period_label(TimeOfDay::Night),   "Night");
/// ```
pub fn period_label(tod: antares::domain::types::TimeOfDay) -> &'static str {
    match tod {
        antares::domain::types::TimeOfDay::Dawn => "Dawn",
        antares::domain::types::TimeOfDay::Morning => "Morning",
        antares::domain::types::TimeOfDay::Afternoon => "Afternoon",
        antares::domain::types::TimeOfDay::Dusk => "Dusk",
        antares::domain::types::TimeOfDay::Evening => "Evening",
        antares::domain::types::TimeOfDay::Night => "Night",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use tempfile::tempdir;

    /// Test that the editor state initializes correctly
    #[test]
    fn test_campaign_metadata_editor_new() {
        let s = CampaignMetadataEditorState::new();
        assert_eq!(s.mode, CampaignEditorMode::List);
        assert!(
            s.buffer.id.is_empty(),
            "default campaign id should be empty string"
        );
    }

    /// Roundtrip save and load to/from a temporary file
    #[test]
    fn test_save_and_load_roundtrip() {
        let mut s = CampaignMetadataEditorState::new();
        s.metadata.id = "test_campaign".to_string();
        s.metadata.name = "Test Campaign".to_string();
        s.buffer = CampaignMetadataEditBuffer::from_metadata(&s.metadata);

        let dir = tempdir().expect("Failed to create tempdir");
        let path = dir.path().join("campaign_test.ron");

        // Ensure the file does not exist before save
        assert!(!path.exists());

        s.apply_buffer_to_metadata();
        s.save_to_file(path.as_path())
            .expect("Failed to save campaign");

        assert!(path.exists());

        // Load into a new state
        let mut loaded = CampaignMetadataEditorState::new();
        loaded
            .load_from_file(path.as_path())
            .expect("Failed to load campaign");
        assert_eq!(loaded.metadata.id, "test_campaign");
        assert_eq!(loaded.metadata.name, "Test Campaign");
    }

    /// Cancel operation should reset buffer to authoritative metadata
    #[test]
    fn test_cancel_edit_restores_buffer() {
        let mut s = CampaignMetadataEditorState::new();
        s.metadata.id = "orig_id".to_string();
        s.metadata.name = "Original".to_string();
        s.buffer = CampaignMetadataEditBuffer::from_metadata(&s.metadata);

        // User starts editing
        s.start_edit();
        s.buffer.id = "modified".to_string();
        s.buffer.name = "Modified".to_string();

        // Cancel should restore buffer
        s.cancel_edit();
        assert_eq!(s.buffer.id, "orig_id");
        assert_eq!(s.buffer.name, "Original");
        assert_eq!(s.mode, CampaignEditorMode::List);
    }

    /// apply_buffer_to_metadata should update authoritative metadata and mark unsaved
    #[test]
    fn test_apply_buffer_to_metadata_updates_metadata_and_unsaved() {
        let mut s = CampaignMetadataEditorState::new();
        s.buffer.id = "new_id".to_string();
        s.buffer.name = "New Name".to_string();
        s.buffer.starting_gold = 123u32;

        s.apply_buffer_to_metadata();

        assert_eq!(s.metadata.id, "new_id");
        assert_eq!(s.metadata.name, "New Name");
        assert_eq!(s.metadata.starting_gold, 123u32);
        assert!(
            s.has_unsaved_changes,
            "apply_buffer_to_metadata should set has_unsaved_changes"
        );
    }

    /// consume_validate_request should return the current value and reset the flag
    #[test]
    fn test_consume_validate_request_resets_flag() {
        let mut s = CampaignMetadataEditorState::new();

        // Initially, no validation requested
        assert!(!s.consume_validate_request());

        // Request validation and check that it is consumed
        s.validate_requested = true;
        assert!(s.consume_validate_request());

        // After consuming, it should be reset
        assert!(!s.consume_validate_request());
    }

    /// Test filtering for innkeepers from a mixed NPC list
    #[test]
    fn test_innkeepers_filter() {
        use antares::domain::world::npc::NpcDefinition;
        let npc_inn = NpcDefinition::innkeeper("inn1", "The Tipsy Tavern", "portrait_inn.png");
        let npc_non = NpcDefinition::new("npc2", "Villager", "portrait.png");
        let npcs = vec![npc_inn.clone(), npc_non];
        let inns = CampaignMetadataEditorState::innkeepers_from_npcs(&npcs);
        assert_eq!(inns.len(), 1);
        assert_eq!(inns[0].id, "inn1");
    }

    /// set_starting_innkeeper should update buffer and mark unsaved flags
    #[test]
    fn test_set_starting_innkeeper_marks_unsaved() {
        let mut s = CampaignMetadataEditorState::new();
        let mut unsaved = false;
        s.set_starting_innkeeper("innkeeper_1".to_string(), &mut unsaved);
        assert_eq!(s.buffer.starting_innkeeper, "innkeeper_1");
        assert!(s.has_unsaved_changes);
        assert!(unsaved);
    }

    /// starting_innkeeper should persist to metadata via apply_buffer_to_metadata
    #[test]
    fn test_starting_innkeeper_persists() {
        let mut s = CampaignMetadataEditorState::new();
        s.buffer.starting_innkeeper = "innkeeper_abc".to_string();
        s.apply_buffer_to_metadata();
        assert_eq!(s.metadata.starting_innkeeper, "innkeeper_abc".to_string());
    }

    /// visible_innkeepers filters by `is_innkeeper` and search term
    #[test]
    fn test_visible_innkeepers_filters_and_matches() {
        use antares::domain::world::npc::NpcDefinition;

        let mut s = CampaignMetadataEditorState::new();
        let npcs = vec![
            NpcDefinition::innkeeper("inn_mary", "Mary the Innkeeper", "p.png"),
            NpcDefinition::new("npc_bob", "Bob the Merchant", "p.png"),
            NpcDefinition::innkeeper("inn_joe", "Joe's Inn", "p2.png"),
        ];

        // empty search => returns all innkeepers (2)
        s.innkeeper_search = "".to_string();
        let all = s.visible_innkeepers(&npcs);
        assert_eq!(all.len(), 2);

        // search by name substring (case-insensitive)
        s.innkeeper_search = "mary".to_string();
        let mary = s.visible_innkeepers(&npcs);
        assert_eq!(mary.len(), 1);
        assert_eq!(mary[0].id, "inn_mary");

        // search by id substring
        s.innkeeper_search = "inn_jo".to_string();
        let joe = s.visible_innkeepers(&npcs);
        assert_eq!(joe.len(), 1);
        assert_eq!(joe[0].id, "inn_joe");
    }

    /// `from_metadata` must copy all three starting-time components into the
    /// split buffer fields.
    #[test]
    fn test_buffer_from_metadata_copies_leveling_fields() {
        let meta = crate::CampaignMetadata {
            level_up_mode: LevelUpMode::NpcTrainer,
            base_xp: 500,
            xp_multiplier: 2.0,
            ..crate::CampaignMetadata::default()
        };

        let buf = CampaignMetadataEditBuffer::from_metadata(&meta);

        assert_eq!(buf.level_up_mode, LevelUpMode::NpcTrainer);
        assert_eq!(buf.base_xp, 500);
        assert!((buf.xp_multiplier - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_buffer_apply_to_writes_leveling_fields() {
        let buf = CampaignMetadataEditBuffer {
            level_up_mode: LevelUpMode::NpcTrainer,
            base_xp: 500,
            xp_multiplier: 2.0,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(dest.level_up_mode, LevelUpMode::NpcTrainer);
        assert_eq!(dest.base_xp, 500);
        assert!((dest.xp_multiplier - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_buffer_from_metadata_copies_starting_time() {
        let meta = crate::CampaignMetadata {
            starting_time: antares::domain::types::GameTime::new(2, 20, 45),
            ..crate::CampaignMetadata::default()
        };

        let buf = CampaignMetadataEditBuffer::from_metadata(&meta);

        assert_eq!(buf.starting_day, 2, "day should be copied");
        assert_eq!(buf.starting_hour, 20, "hour should be copied");
        assert_eq!(buf.starting_minute, 45, "minute should be copied");
    }

    /// `apply_to` must write the three split buffer fields back into a single
    /// `GameTime` on the destination metadata.
    #[test]
    fn test_buffer_apply_to_writes_starting_time() {
        let buf = CampaignMetadataEditBuffer {
            starting_day: 5,
            starting_hour: 6,
            starting_minute: 30,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(dest.starting_time.day, 5);
        assert_eq!(dest.starting_time.hour, 6);
        assert_eq!(dest.starting_time.minute, 30);
    }

    /// `from_metadata` must copy `year` and `month` into the new split buffer
    /// fields `starting_year` and `starting_month`.
    #[test]
    fn test_buffer_from_metadata_copies_starting_year_month() {
        let meta = crate::CampaignMetadata {
            starting_time: antares::domain::types::GameTime::new_full(3, 7, 15, 10, 30),
            ..crate::CampaignMetadata::default()
        };

        let buf = CampaignMetadataEditBuffer::from_metadata(&meta);

        assert_eq!(buf.starting_year, 3, "year should be copied");
        assert_eq!(buf.starting_month, 7, "month should be copied");
        assert_eq!(buf.starting_day, 15, "day should be copied");
        assert_eq!(buf.starting_hour, 10, "hour should be copied");
        assert_eq!(buf.starting_minute, 30, "minute should be copied");
    }

    /// `apply_to` must write `starting_year` and `starting_month` from the
    /// buffer back into the destination metadata via `GameTime::new_full`.
    #[test]
    fn test_buffer_apply_to_writes_starting_year_month() {
        let buf = CampaignMetadataEditBuffer {
            starting_year: 4,
            starting_month: 11,
            starting_day: 20,
            starting_hour: 14,
            starting_minute: 45,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(dest.starting_time.year, 4, "year should be written");
        assert_eq!(dest.starting_time.month, 11, "month should be written");
        assert_eq!(dest.starting_time.day, 20, "day should be written");
        assert_eq!(dest.starting_time.hour, 14, "hour should be written");
        assert_eq!(dest.starting_time.minute, 45, "minute should be written");
    }

    /// `apply_to` must clamp `starting_month` to the valid range 1–12.
    #[test]
    fn test_buffer_starting_time_clamps_month() {
        // Month 0 is invalid — must clamp to 1
        let buf_zero = CampaignMetadataEditBuffer {
            starting_year: 1,
            starting_month: 0,
            starting_day: 1,
            starting_hour: 8,
            starting_minute: 0,
            ..CampaignMetadataEditBuffer::default()
        };
        let mut dest = crate::CampaignMetadata::default();
        buf_zero.apply_to(&mut dest);
        assert_eq!(dest.starting_time.month, 1, "month 0 must be clamped to 1");

        // Month 13 is invalid — must clamp to 12
        let buf_overflow = CampaignMetadataEditBuffer {
            starting_year: 1,
            starting_month: 13,
            starting_day: 1,
            starting_hour: 8,
            starting_minute: 0,
            ..CampaignMetadataEditBuffer::default()
        };
        let mut dest2 = crate::CampaignMetadata::default();
        buf_overflow.apply_to(&mut dest2);
        assert_eq!(
            dest2.starting_time.month, 12,
            "month 13 must be clamped to 12"
        );
    }

    /// `apply_to` must clamp `starting_hour` to 23 when the buffer holds an
    /// out-of-range value (e.g. set programmatically to 25).
    #[test]
    fn test_buffer_starting_time_clamps_hour() {
        let buf = CampaignMetadataEditBuffer {
            starting_day: 1,
            starting_hour: 25, // out of range
            starting_minute: 0,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(dest.starting_time.hour, 23, "hour 25 must be clamped to 23");
    }

    /// `apply_to` must clamp `starting_minute` to 59 when the buffer holds an
    /// out-of-range value (e.g. set programmatically to 75).
    #[test]
    fn test_buffer_starting_time_clamps_minute() {
        let buf = CampaignMetadataEditBuffer {
            starting_day: 1,
            starting_hour: 0,
            starting_minute: 75, // out of range
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(
            dest.starting_time.minute, 59,
            "minute 75 must be clamped to 59"
        );
    }

    /// `apply_to` must clamp `starting_year` to 1 when the buffer holds zero
    /// (year is 1-based; 0 is invalid).
    #[test]
    fn test_buffer_starting_time_clamps_year_zero() {
        let buf = CampaignMetadataEditBuffer {
            starting_year: 0, // invalid — must clamp to 1
            starting_month: 1,
            starting_day: 1,
            starting_hour: 8,
            starting_minute: 0,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(dest.starting_time.year, 1, "year 0 must be clamped to 1");
    }

    /// `apply_to` must clamp `starting_day` to 1 when the buffer holds zero
    /// (day is 1-based; 0 is invalid).
    #[test]
    fn test_buffer_starting_time_clamps_day_zero() {
        let buf = CampaignMetadataEditBuffer {
            starting_year: 1,
            starting_month: 1,
            starting_day: 0, // invalid — must clamp to 1
            starting_hour: 8,
            starting_minute: 0,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut dest = crate::CampaignMetadata::default();
        buf.apply_to(&mut dest);

        assert_eq!(dest.starting_time.day, 1, "day 0 must be clamped to 1");
    }

    /// `period_label` must return the correct string for every `TimeOfDay` variant.
    #[test]
    fn test_period_label_all_variants() {
        use antares::domain::types::TimeOfDay;

        assert_eq!(period_label(TimeOfDay::Dawn), "Dawn");
        assert_eq!(period_label(TimeOfDay::Morning), "Morning");
        assert_eq!(period_label(TimeOfDay::Afternoon), "Afternoon");
        assert_eq!(period_label(TimeOfDay::Dusk), "Dusk");
        assert_eq!(period_label(TimeOfDay::Evening), "Evening");
        assert_eq!(period_label(TimeOfDay::Night), "Night");
    }

    /// `period_label` must agree with `GameTime::time_of_day` for representative hours.
    #[test]
    fn test_period_label_matches_game_time_time_of_day() {
        use antares::domain::types::GameTime;

        // Hour 8 → Morning
        assert_eq!(
            period_label(GameTime::new(1, 8, 0).time_of_day()),
            "Morning"
        );
        // Hour 22 → Night
        assert_eq!(period_label(GameTime::new(1, 22, 0).time_of_day()), "Night");
        // Hour 5 → Dawn
        assert_eq!(period_label(GameTime::new(1, 5, 0).time_of_day()), "Dawn");
    }

    /// The default buffer must seed starting_year=1, starting_month=1, starting_day=1,
    /// starting_hour=8, starting_minute=0 (matching the `default_starting_time()` in
    /// CampaignMetadata).
    #[test]
    fn test_buffer_default_starting_time_fields() {
        let buf = CampaignMetadataEditBuffer::default();
        assert_eq!(buf.starting_year, 1, "default year should be 1");
        assert_eq!(buf.starting_month, 1, "default month should be 1");
        assert_eq!(buf.starting_day, 1, "default day should be 1");
        assert_eq!(buf.starting_hour, 8, "default hour should be 8");
        assert_eq!(buf.starting_minute, 0, "default minute should be 0");
    }

    /// Round-trip: set all five buffer fields → apply_to → from_metadata → buffer fields
    /// should survive unchanged.
    #[test]
    fn test_buffer_starting_time_roundtrip_via_metadata() {
        let buf = CampaignMetadataEditBuffer {
            starting_year: 2,
            starting_month: 6,
            starting_day: 7,
            starting_hour: 19,
            starting_minute: 45,
            ..CampaignMetadataEditBuffer::default()
        };

        let mut meta = crate::CampaignMetadata::default();
        buf.apply_to(&mut meta);

        // Reconstruct buffer from the updated metadata
        let buf2 = CampaignMetadataEditBuffer::from_metadata(&meta);
        assert_eq!(buf2.starting_year, 2);
        assert_eq!(buf2.starting_month, 6);
        assert_eq!(buf2.starting_day, 7);
        assert_eq!(buf2.starting_hour, 19);
        assert_eq!(buf2.starting_minute, 45);
    }
}
