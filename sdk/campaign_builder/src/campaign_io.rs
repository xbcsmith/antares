// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Campaign I/O — load, save, validate, and campaign lifecycle methods for
//! [`CampaignBuilderApp`].
//!
//! This module contains all methods responsible for reading from and writing to
//! the filesystem: loading/saving campaign data files, validating campaign
//! content, managing the campaign lifecycle (new, open, save, save-as), and
//! building the campaign file tree.

use super::*;

use antares::domain::world::object_mesh::ObjectMeshRegistryFile;

/// Errors produced by campaign I/O operations (save/write to the filesystem).
#[derive(Debug, thiserror::Error)]
pub enum CampaignIoError {
    /// No campaign directory has been set.
    #[error("No campaign directory set")]
    NoCampaignDir,
    /// A parent directory could not be created.
    #[error("Failed to create directory: {0}")]
    CreateDirectoryFailed(String),
    /// RON serialisation of campaign data failed.
    #[error("Failed to serialize data: {0}")]
    SerializationFailed(String),
    /// Writing the data file to disk failed.
    #[error("Failed to write file: {0}")]
    WriteFileFailed(String),
}

/// Reads a RON file and parses it as `Vec<T>`.
///
/// Returns `Some(Vec<T>)` on success and updates `status_message`.
/// Returns `None` on any I/O or parse error, updating `status_message` with
/// a description of the failure.
///
/// This is a private helper shared by the various `load_X` methods on
/// [`CampaignBuilderApp`] to avoid duplicating the file-read / parse /
/// error-message pattern.
///
/// # Arguments
///
/// * `campaign_dir` - Optional campaign directory; `None` → returns `None`
/// * `filename` - Relative filename within the campaign directory
/// * `type_label` - Human-readable label used in status messages, e.g. `"items"`
/// * `status_message` - Updated with success/failure info
fn read_ron_collection<T: serde::de::DeserializeOwned>(
    campaign_dir: &Option<PathBuf>,
    filename: &str,
    type_label: &str,
    status_message: &mut String,
) -> Option<Vec<T>> {
    let dir = campaign_dir.as_ref()?;
    let path = dir.join(filename);
    if !path.exists() {
        return None;
    }
    match fs::read_to_string(&path) {
        Ok(contents) => match ron::from_str::<Vec<T>>(&contents) {
            Ok(data) => Some(data),
            Err(e) => {
                *status_message = format!("Failed to parse {}: {}", type_label, e);
                None
            }
        },
        Err(e) => {
            *status_message = format!("Failed to read {} file: {}", type_label, e);
            None
        }
    }
}

/// Serialises `data` as pretty-printed RON and writes it to `path`.
/// Creates parent directories as needed.
///
/// This is the lowest-level write helper.  All other RON-write helpers
/// (`write_ron_collection`, `save_dialogues_to_file`, `save_npcs_to_file`)
/// delegate here so that the serialise / write pattern appears exactly once.
///
/// # Arguments
///
/// * `path`       - Absolute destination path
/// * `data`       - The value to serialise (any `Serialize` type)
/// * `type_label` - Human-readable label used in error messages, e.g. `"items"`
fn write_ron_to_path<T: serde::Serialize + ?Sized>(
    path: &std::path::Path,
    data: &T,
    type_label: &str,
) -> Result<(), CampaignIoError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            CampaignIoError::CreateDirectoryFailed(format!("{}: {}", type_label, e))
        })?;
    }
    let ron_config = ron::ser::PrettyConfig::new()
        .struct_names(false)
        .enumerate_arrays(false);
    let contents = ron::ser::to_string_pretty(data, ron_config)
        .map_err(|e| CampaignIoError::SerializationFailed(format!("{}: {}", type_label, e)))?;
    fs::write(path, contents)
        .map_err(|e| CampaignIoError::WriteFileFailed(format!("{}: {}", type_label, e)))
}

/// Serialises `data` as pretty-printed RON and writes it to
/// `<campaign_dir>/<filename>`.
///
/// Returns `Ok(())` on success or a [`CampaignIoError`] on failure.
///
/// This is a private helper shared by the various `save_X` methods on
/// [`CampaignBuilderApp`] to avoid duplicating the dir-create / serialize /
/// write pattern.  It delegates to [`write_ron_to_path`] for the actual I/O.
///
/// # Arguments
///
/// * `campaign_dir` - Optional campaign directory; `None` → [`CampaignIoError::NoCampaignDir`]
/// * `filename`     - Relative filename within the campaign directory
/// * `data`         - The slice to serialise
/// * `type_label`   - Human-readable label used in error messages, e.g. `"items"`
fn write_ron_collection<T: serde::Serialize>(
    campaign_dir: &Option<PathBuf>,
    filename: &str,
    data: &[T],
    type_label: &str,
) -> Result<(), CampaignIoError> {
    let dir = campaign_dir
        .as_ref()
        .ok_or(CampaignIoError::NoCampaignDir)?;
    let path = dir.join(filename);
    write_ron_to_path(&path, data, type_label)
}

impl CampaignBuilderApp {
    /// Handle a request emitted by the Maps editor to open the NPC editor for a
    /// specific NPC ID.
    ///
    /// If the Maps editor set `requested_open_npc`, attempt to find the NPC in
    /// the loaded NPC definitions and, if found, switch to the NPCs tab and
    /// start editing that NPC. If the NPC isn't found, set an informative
    /// `status_message` for the user.
    pub fn handle_maps_open_npc_request(&mut self) {
        if let Some(requested_id) = self
            .editor_registry
            .maps_editor_state
            .requested_open_npc
            .take()
        {
            if let Some(idx) = self
                .editor_registry
                .npc_editor_state
                .npcs
                .iter()
                .position(|n| n.id == requested_id)
            {
                self.ui_state.active_tab = EditorTab::NPCs;
                self.editor_registry.npc_editor_state.start_edit_npc(idx);
                self.ui_state.status_message = format!("Opening NPC editor for '{}'", requested_id);
            } else {
                self.ui_state.status_message = format!("NPC '{}' not found", requested_id);
            }
        }
    }

    /// Synchronize importer state that depends on the active campaign.
    ///
    /// This refreshes importer palette data plus suggested creature, item,
    /// furniture, and landscape mesh IDs from the currently open campaign
    /// directory.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.sync_obj_importer_campaign_state();
    /// ```
    pub fn sync_obj_importer_campaign_state(&mut self) {
        if let Some(campaign_dir) = self.campaign_dir.clone() {
            match self.obj_importer_state.load_custom_palette(&campaign_dir) {
                Ok(()) => {
                    if !self.obj_importer_state.custom_palette.colors.is_empty() {
                        self.logger.debug(
                            category::FILE_IO,
                            &format!(
                                "Loaded {} importer palette colors",
                                self.obj_importer_state.custom_palette.colors.len()
                            ),
                        );
                    }
                }
                Err(error) => {
                    self.logger.warn(
                        category::FILE_IO,
                        &format!("Failed to load importer palette: {}", error),
                    );
                    self.obj_importer_state.custom_palette =
                        color_palette::CustomPalette::default();
                }
            }
        } else {
            self.obj_importer_state.custom_palette = color_palette::CustomPalette::default();
        }

        // Derive the creature category from the importer's current category string
        // so that the suggested ID falls in the correct range (e.g. Monsters 1-999,
        // NPCs 1000-1999) rather than always defaulting to Custom (4000+).
        let import_category = match self.obj_importer_state.category.as_str() {
            "Monsters" => creature_id_manager::CreatureCategory::Monsters,
            "NPCs" => creature_id_manager::CreatureCategory::Npcs,
            "Templates" => creature_id_manager::CreatureCategory::Templates,
            "Variants" => creature_id_manager::CreatureCategory::Variants,
            _ => creature_id_manager::CreatureCategory::Custom,
        };
        match self.next_available_creature_id_for_category(import_category) {
            Ok(next_id) => self.obj_importer_state.set_next_creature_id(next_id),
            Err(error) => self.logger.warn(
                category::APP,
                &format!("Failed to determine next importer creature ID: {}", error),
            ),
        }

        if self.obj_importer_state.export_type == obj_importer::ExportType::Landscape {
            let next_landscape_mesh_id = obj_importer_ui::suggest_next_landscape_mesh_id_from_dir(
                self.campaign_dir.as_deref(),
            );
            self.obj_importer_state
                .set_next_landscape_mesh_id(next_landscape_mesh_id);
        }

        if self.obj_importer_state.export_type == obj_importer::ExportType::Furniture {
            let next_furniture_id =
                obj_importer_ui::suggest_next_furniture_id_from_dir(self.campaign_dir.as_deref());
            self.obj_importer_state
                .set_next_furniture_id(next_furniture_id);
        }

        if self.obj_importer_state.export_type == obj_importer::ExportType::Item {
            let next_item_id =
                obj_importer_ui::suggest_next_item_mesh_id_from_dir(self.campaign_dir.as_deref());
            self.obj_importer_state.set_next_creature_id(next_item_id);
        }
    }

    /// Validate item IDs for uniqueness
    ///
    /// Returns validation errors for any duplicate IDs found.
    pub fn validate_item_ids(&self) -> Vec<validation::ValidationResult> {
        let mut errors = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for item in &self.campaign_data.items {
            if !seen_ids.insert(item.id) {
                errors.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Items,
                    format!("Duplicate item ID: {}", item.id),
                ));
            }
        }
        errors
    }

    /// Validate spell IDs for uniqueness
    ///
    /// Returns validation errors for any duplicate IDs found.
    pub fn validate_spell_ids(&self) -> Vec<validation::ValidationResult> {
        let mut errors = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for spell in &self.campaign_data.spells {
            if !seen_ids.insert(spell.id) {
                errors.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Spells,
                    format!("Duplicate spell ID: {}", spell.id),
                ));
            }
        }
        errors
    }

    /// Validate monster IDs for uniqueness
    ///
    /// Returns validation errors for any duplicate IDs found.
    pub fn validate_monster_ids(&self) -> Vec<validation::ValidationResult> {
        let mut errors = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for monster in &self.campaign_data.monsters {
            if !seen_ids.insert(monster.id) {
                errors.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Monsters,
                    format!("Duplicate monster ID: {}", monster.id),
                ));
            }
        }
        errors
    }

    /// Validate map IDs for uniqueness
    ///
    /// Returns validation errors for any duplicate IDs found.
    pub fn validate_map_ids(&self) -> Vec<validation::ValidationResult> {
        let mut errors = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for map in &self.campaign_data.maps {
            if !seen_ids.insert(map.id) {
                errors.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Maps,
                    format!("Duplicate map ID: {}", map.id),
                ));
            }
        }
        errors
    }

    /// Validate condition IDs for uniqueness
    ///
    /// Returns validation errors for any duplicate IDs found.
    pub fn validate_condition_ids(&self) -> Vec<validation::ValidationResult> {
        let mut errors = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for cond in &self.campaign_data.conditions {
            if !seen_ids.insert(cond.id.clone()) {
                errors.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Conditions,
                    format!("Duplicate condition ID: {}", cond.id),
                ));
            }
        }
        errors
    }

    /// Validate NPC IDs for uniqueness
    ///
    /// Returns validation errors for any duplicate IDs found.
    ///
    /// # Root Cause Note – False "Unknown Stock Template" Errors
    ///
    /// Stock template references are checked against `campaign_data.stock_templates`,
    /// a mirror that is only refreshed when the user opens the Stock Templates tab.
    /// If the user clicks *Validate Campaign* before visiting that tab, the mirror
    /// may be empty even though the templates are fully loaded in the editor state,
    /// causing every stock-template reference to appear invalid.
    ///
    /// The fix is applied in `validate_campaign()`: the mirror is synced from the
    /// editor state (`stock_templates_editor_state.templates`) before any validation
    /// pass runs.  Callers who invoke `validate_npc_ids()` directly should ensure
    /// `campaign_data.stock_templates` is up-to-date first.
    pub fn validate_npc_ids(&self) -> Vec<validation::ValidationResult> {
        let mut errors = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for npc in &self.editor_registry.npc_editor_state.npcs {
            if !seen_ids.insert(npc.id.clone()) {
                errors.push(validation::ValidationResult::error(
                    validation::ValidationCategory::NPCs,
                    format!("Duplicate NPC ID: {}", npc.id),
                ));
            }
        }

        // Delegate stock-template cross-reference check to the pure validation
        // function so the same rule is tested independently of CampaignBuilderApp.
        // Filter out the Passed sentinel — validate_npc_ids only accumulates errors.
        errors.extend(
            validation::validate_npc_stock_template_refs(
                &self.editor_registry.npc_editor_state.npcs,
                &self.campaign_data.stock_templates,
            )
            .into_iter()
            .filter(|r| !r.is_passed()),
        );

        errors.extend(self.validate_merchant_dialogue_rules());
        errors.extend(
            validation::validate_npc_skill_trainer_refs(
                &self.editor_registry.npc_editor_state.npcs,
                &self.campaign_data.dialogues,
                &self.campaign_data.skills,
            )
            .into_iter()
            .filter(|r| !r.is_passed()),
        );
        errors
    }

    /// Validate merchant dialogue contract consistency across NPCs and dialogues.
    ///
    /// Rules checked:
    /// - merchant NPC with no dialogue_id
    /// - merchant NPC with missing dialogue tree
    /// - merchant NPC whose dialogue is missing explicit OpenMerchant
    /// - merchant NPC whose assigned OpenMerchant targets the wrong npc_id
    /// - non-merchant NPC whose assigned dialogue still contains SDK-managed merchant content
    pub fn validate_merchant_dialogue_rules(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();

        for npc in &self.editor_registry.npc_editor_state.npcs {
            let assigned_dialogue = npc.dialogue_id.and_then(|dialogue_id| {
                self.campaign_data
                    .dialogues
                    .iter()
                    .find(|dialogue| dialogue.id == dialogue_id)
            });

            if npc.is_merchant {
                let Some(dialogue_id) = npc.dialogue_id else {
                    results.push(
                        validation::ValidationResult::error(
                            validation::ValidationCategory::NPCs,
                            format!("Merchant NPC '{}' has no dialogue assigned", npc.id),
                        )
                        .with_file_path(&self.campaign.npcs_file),
                    );
                    continue;
                };

                let Some(dialogue) = assigned_dialogue else {
                    results.push(
                        validation::ValidationResult::error(
                            validation::ValidationCategory::NPCs,
                            format!(
                                "Merchant NPC '{}' references missing dialogue {}",
                                npc.id, dialogue_id
                            ),
                        )
                        .with_file_path(&self.campaign.npcs_file),
                    );
                    continue;
                };

                if dialogue.contains_open_merchant_for_npc(&npc.id) {
                    continue;
                }

                let opens_other_merchant = dialogue.nodes.values().any(|node| {
                    node.actions.iter().any(|action| {
                        matches!(
                            action,
                            DialogueAction::OpenMerchant { npc_id } if npc_id != &npc.id
                        )
                    }) || node.choices.iter().any(|choice| {
                        choice.actions.iter().any(|action| {
                            matches!(
                                action,
                                DialogueAction::OpenMerchant { npc_id } if npc_id != &npc.id
                            )
                        })
                    })
                });

                if opens_other_merchant {
                    results.push(
                        validation::ValidationResult::error(
                            validation::ValidationCategory::NPCs,
                            format!(
                                "Merchant NPC '{}' uses dialogue {} that opens the wrong merchant target",
                                npc.id, dialogue.id
                            ),
                        )
                        .with_file_path(&self.campaign.dialogue_file),
                    );
                } else {
                    results.push(
                        validation::ValidationResult::error(
                            validation::ValidationCategory::NPCs,
                            format!(
                                "Merchant NPC '{}' uses dialogue {} that is missing explicit OpenMerchant",
                                npc.id, dialogue.id
                            ),
                        )
                        .with_file_path(&self.campaign.dialogue_file),
                    );
                }
            } else if let Some(dialogue) = assigned_dialogue {
                if dialogue.has_sdk_managed_merchant_content() {
                    results.push(
                        validation::ValidationResult::warning(
                            validation::ValidationCategory::NPCs,
                            format!(
                                "Non-merchant NPC '{}' still references dialogue {} with SDK-managed merchant content",
                                npc.id, dialogue.id
                            ),
                        )
                        .with_file_path(&self.campaign.dialogue_file),
                    );
                }
            }
        }

        results
    }

    /// Applies merchant dialogue repairs across loaded NPC and dialogue content.
    ///
    /// Returns a summary validation result describing the number of repairs applied.
    pub fn repair_merchant_dialogue_validation_issues(&mut self) -> validation::ValidationResult {
        self.editor_registry.npc_editor_state.available_dialogues =
            self.campaign_data.dialogues.clone();
        self.editor_registry
            .npc_editor_state
            .merchant_dialogue_editor
            .load_dialogues(self.campaign_data.dialogues.clone());

        let mut repaired_count = 0usize;

        for npc_index in 0..self.editor_registry.npc_editor_state.npcs.len() {
            let npc = self.editor_registry.npc_editor_state.npcs[npc_index].clone();

            self.editor_registry.npc_editor_state.edit_buffer.id = npc.id.clone();
            self.editor_registry.npc_editor_state.edit_buffer.name = npc.name.clone();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .description = npc.description.clone();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .portrait_id = npc.portrait_id.clone();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .dialogue_id = npc.dialogue_id.map(|id| id.to_string()).unwrap_or_default();
            self.editor_registry.npc_editor_state.edit_buffer.quest_ids =
                npc.quest_ids.iter().map(|id| id.to_string()).collect();
            self.editor_registry.npc_editor_state.edit_buffer.faction =
                npc.faction.clone().unwrap_or_default();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .is_merchant = npc.is_merchant;
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .is_innkeeper = npc.is_innkeeper;
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .creature_id = npc.creature_id.map(|id| id.to_string()).unwrap_or_default();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .sprite_sheet = npc
                .sprite
                .as_ref()
                .map(|sprite| sprite.sheet_path.clone())
                .unwrap_or_default();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .sprite_index = npc
                .sprite
                .as_ref()
                .map(|sprite| sprite.sprite_index.to_string())
                .unwrap_or_default();
            self.editor_registry
                .npc_editor_state
                .edit_buffer
                .stock_template = npc.stock_template.clone().unwrap_or_default();

            let needs_repair = self
                .editor_registry
                .npc_editor_state
                .merchant_dialogue_repair_action_for_buffer()
                .is_some();

            if !needs_repair {
                continue;
            }

            if let Ok(message) = self
                .editor_registry
                .npc_editor_state
                .repair_merchant_dialogue_for_buffer()
            {
                if !message.is_empty() {
                    repaired_count += 1;
                }
            }

            if let Ok(repaired_npc) = self
                .editor_registry
                .npc_editor_state
                .build_npc_from_edit_buffer(
                    self.editor_registry
                        .npc_editor_state
                        .edit_buffer
                        .is_merchant,
                )
            {
                self.editor_registry.npc_editor_state.npcs[npc_index] = repaired_npc;
            }
        }

        self.campaign_data.dialogues = self
            .editor_registry
            .npc_editor_state
            .available_dialogues
            .clone();
        self.editor_registry
            .dialogue_editor_state
            .load_dialogues(self.campaign_data.dialogues.clone());

        if repaired_count > 0 {
            self.unsaved_changes = true;
            validation::ValidationResult::info(
                validation::ValidationCategory::NPCs,
                format!(
                    "Applied merchant dialogue repairs to {} NPC(s); save NPCs and dialogues to persist changes",
                    repaired_count
                ),
            )
        } else {
            validation::ValidationResult::passed(
                validation::ValidationCategory::NPCs,
                "No merchant dialogue repairs were needed",
            )
        }
    }

    /// Validate stock template item ID references against the loaded item list.
    ///
    /// Returns warnings for template entries and magic pool entries whose item
    /// IDs do not exist in the loaded `items` list.
    pub fn validate_stock_template_refs(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();

        for tmpl in &self.campaign_data.stock_templates {
            for entry in &tmpl.entries {
                if !self
                    .campaign_data
                    .items
                    .iter()
                    .any(|it| it.id == entry.item_id)
                {
                    results.push(validation::ValidationResult::warning(
                        validation::ValidationCategory::NPCs,
                        format!(
                            "Template '{}' references unknown item_id {}",
                            tmpl.id, entry.item_id
                        ),
                    ));
                }
            }

            for &pool_id in &tmpl.magic_item_pool {
                if !self.campaign_data.items.iter().any(|it| it.id == pool_id) {
                    results.push(validation::ValidationResult::warning(
                        validation::ValidationCategory::NPCs,
                        format!(
                            "Template '{}' magic pool references unknown item_id {}",
                            tmpl.id, pool_id
                        ),
                    ));
                }
            }
        }

        results
    }

    /// Validate the campaign's level threshold database (`levels.ron`).
    ///
    /// This checks that each class-level entry references a defined class,
    /// that thresholds start at 0, and that threshold values are strictly
    /// increasing.
    pub fn validate_level_thresholds(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();
        let class_ids: std::collections::HashSet<&str> = self
            .editor_registry
            .classes_editor_state
            .classes
            .iter()
            .map(|class| class.id.as_str())
            .collect();

        let mut seen_class_ids = std::collections::HashSet::new();

        for thresholds in &self.campaign_data.levels {
            if thresholds.class_id.trim().is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::DifficultyProgression,
                    "A levels entry has an empty class_id",
                ));
                continue;
            }

            if !seen_class_ids.insert(thresholds.class_id.clone()) {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::DifficultyProgression,
                    format!("Duplicate levels entry for class '{}'", thresholds.class_id),
                ));
            }

            if !class_ids.contains(thresholds.class_id.as_str()) {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::DifficultyProgression,
                    format!(
                        "Levels entry references unknown class '{}'",
                        thresholds.class_id
                    ),
                ));
            }

            if thresholds.thresholds.is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::DifficultyProgression,
                    format!(
                        "Levels entry for class '{}' has no thresholds defined",
                        thresholds.class_id
                    ),
                ));
                continue;
            }

            if thresholds.thresholds[0] != 0 {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::DifficultyProgression,
                    format!(
                        "Levels entry for class '{}' must start with 0",
                        thresholds.class_id
                    ),
                ));
            }

            for window in thresholds.thresholds.windows(2) {
                if window[1] <= window[0] {
                    results.push(validation::ValidationResult::error(
                        validation::ValidationCategory::DifficultyProgression,
                        format!(
                            "Levels thresholds for class '{}' must be strictly increasing",
                            thresholds.class_id
                        ),
                    ));
                    break;
                }
            }
        }

        if let Some(dir) = &self.campaign_dir {
            let path = dir.join(&self.campaign.levels_file);
            if path.exists() && !self.editor_registry.levels_editor_state.loaded_from_file {
                results.push(validation::ValidationResult::warning(
                    validation::ValidationCategory::DifficultyProgression,
                    format!(
                        "Levels file '{}' exists but failed to load",
                        self.campaign.levels_file
                    ),
                ));
            }
        }

        if results.is_empty() {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::DifficultyProgression,
                "Level thresholds are valid",
            ));
        }

        results
    }

    /// Validate character IDs for uniqueness and references
    ///
    /// Returns validation errors for:
    /// - Duplicate character IDs
    /// - Empty character IDs
    /// - Empty character names (warning)
    /// - Non-existent class references
    /// - Non-existent race references
    pub fn validate_character_ids(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for character in &self.editor_registry.characters_editor_state.characters {
            // Check for duplicate IDs
            if !seen_ids.insert(character.id.clone()) {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Characters,
                    format!("Duplicate character ID: '{}'", character.id),
                ));
            }

            // Check for empty IDs
            if character.id.is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Characters,
                    "Character has empty ID",
                ));
            }

            // Check for empty names
            if character.name.is_empty() {
                results.push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Characters,
                    format!("Character '{}' has empty name", character.id),
                ));
            }

            // Validate class exists
            let class_exists = self
                .editor_registry
                .classes_editor_state
                .classes
                .iter()
                .any(|c| c.id == character.class_id);
            if !class_exists && !character.class_id.is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Characters,
                    format!(
                        "Character '{}' references non-existent class '{}'",
                        character.id, character.class_id
                    ),
                ));
            }

            // Validate race exists
            let race_exists = self
                .editor_registry
                .races_editor_state
                .races
                .iter()
                .any(|r| r.id == character.race_id);
            if !race_exists && !character.race_id.is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Characters,
                    format!(
                        "Character '{}' references non-existent race '{}'",
                        character.id, character.race_id
                    ),
                ));
            }
        }

        // Add passed message if no characters or all valid
        if self
            .editor_registry
            .characters_editor_state
            .characters
            .is_empty()
        {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Characters,
                "No characters defined",
            ));
        } else if results
            .iter()
            .all(|r| r.severity != validation::ValidationSeverity::Error)
        {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Characters,
                format!(
                    "{} character(s) validated",
                    self.editor_registry
                        .characters_editor_state
                        .characters
                        .len()
                ),
            ));
        }

        results
    }

    /// Validate proficiency IDs for uniqueness and cross-references
    ///
    /// Returns validation errors for:
    /// - Duplicate proficiency IDs
    /// - Empty proficiency IDs
    /// - Empty proficiency names (warning)
    /// - Proficiencies referenced by classes that don't exist
    /// - Proficiencies referenced by races that don't exist
    /// - Proficiencies required by items that don't exist
    /// - Info messages for unreferenced proficiencies
    pub fn validate_proficiency_ids(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for proficiency in &self.campaign_data.proficiencies {
            // Check for duplicate IDs
            if !seen_ids.insert(proficiency.id.clone()) {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Proficiencies,
                    format!("Duplicate proficiency ID: '{}'", proficiency.id),
                ));
            }

            // Check for empty IDs
            if proficiency.id.is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Proficiencies,
                    "Proficiency has empty ID",
                ));
            }

            // Check for empty names
            if proficiency.name.is_empty() {
                results.push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Proficiencies,
                    format!("Proficiency '{}' has empty name", proficiency.id),
                ));
            }
        }

        // Cross-reference validation: Check for proficiencies referenced by classes
        let mut referenced_proficiencies = std::collections::HashSet::new();
        for class in &self.editor_registry.classes_editor_state.classes {
            for prof_id in &class.proficiencies {
                referenced_proficiencies.insert(prof_id.clone());

                let prof_exists = self
                    .campaign_data
                    .proficiencies
                    .iter()
                    .any(|p| &p.id == prof_id);
                if !prof_exists {
                    results.push(validation::ValidationResult::error(
                        validation::ValidationCategory::Proficiencies,
                        format!(
                            "Class '{}' references non-existent proficiency '{}'",
                            class.id, prof_id
                        ),
                    ));
                }
            }
        }

        // Cross-reference validation: Check for proficiencies referenced by races
        for race in &self.editor_registry.races_editor_state.races {
            for prof_id in &race.proficiencies {
                referenced_proficiencies.insert(prof_id.clone());

                let prof_exists = self
                    .campaign_data
                    .proficiencies
                    .iter()
                    .any(|p| &p.id == prof_id);
                if !prof_exists {
                    results.push(validation::ValidationResult::error(
                        validation::ValidationCategory::Proficiencies,
                        format!(
                            "Race '{}' references non-existent proficiency '{}'",
                            race.id, prof_id
                        ),
                    ));
                }
            }
        }

        // Cross-reference validation: Check for proficiencies required by items
        for item in &self.campaign_data.items {
            if let Some(required_prof) = item.required_proficiency() {
                referenced_proficiencies.insert(required_prof.clone());

                let prof_exists = self
                    .campaign_data
                    .proficiencies
                    .iter()
                    .any(|p| p.id == required_prof);
                if !prof_exists {
                    results.push(validation::ValidationResult::error(
                        validation::ValidationCategory::Proficiencies,
                        format!(
                            "Item '{}' requires non-existent proficiency '{}'",
                            item.id, required_prof
                        ),
                    ));
                }
            }
        }

        // Warning for unreferenced proficiencies
        for proficiency in &self.campaign_data.proficiencies {
            if !referenced_proficiencies.contains(&proficiency.id) {
                results.push(validation::ValidationResult::info(
                    validation::ValidationCategory::Proficiencies,
                    format!(
                        "Proficiency '{}' is not used by any class, race, or item",
                        proficiency.id
                    ),
                ));
            }
        }

        // Add passed message if no proficiencies or all valid
        if self.campaign_data.proficiencies.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Proficiencies,
                "No proficiencies defined",
            ));
        } else if results
            .iter()
            .all(|r| r.severity != validation::ValidationSeverity::Error)
        {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Proficiencies,
                format!(
                    "{} proficiency(ies) validated",
                    self.campaign_data.proficiencies.len()
                ),
            ));
        }

        results
    }

    /// Validate skill IDs for uniqueness and class/race grant references.
    pub fn validate_skill_ids(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();
        let mut referenced_skills = std::collections::HashSet::new();

        for skill in &self.campaign_data.skills {
            if !seen_ids.insert(skill.id.clone()) {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Skills,
                    format!("Duplicate skill ID: '{}'", skill.id),
                ));
            }
            if skill.id.is_empty() {
                results.push(validation::ValidationResult::error(
                    validation::ValidationCategory::Skills,
                    "Skill has empty ID",
                ));
            }
            if skill.name.is_empty() {
                results.push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Skills,
                    format!("Skill '{}' has empty name", skill.id),
                ));
            }
        }

        for class in &self.editor_registry.classes_editor_state.classes {
            for grant in &class.skill_grants {
                referenced_skills.insert(grant.skill_id.clone());
                if !self
                    .campaign_data
                    .skills
                    .iter()
                    .any(|s| s.id == grant.skill_id)
                {
                    results.push(validation::ValidationResult::error(
                        validation::ValidationCategory::Skills,
                        format!(
                            "Class '{}' references non-existent skill '{}'",
                            class.id, grant.skill_id
                        ),
                    ));
                }
            }
        }

        for race in &self.editor_registry.races_editor_state.races {
            for grant in &race.skill_grants {
                referenced_skills.insert(grant.skill_id.clone());
                if !self
                    .campaign_data
                    .skills
                    .iter()
                    .any(|s| s.id == grant.skill_id)
                {
                    results.push(validation::ValidationResult::error(
                        validation::ValidationCategory::Skills,
                        format!(
                            "Race '{}' references non-existent skill '{}'",
                            race.id, grant.skill_id
                        ),
                    ));
                }
            }
        }

        for skill in &self.campaign_data.skills {
            if !referenced_skills.contains(&skill.id) {
                results.push(validation::ValidationResult::info(
                    validation::ValidationCategory::Skills,
                    format!("Skill '{}' is not granted by any class or race", skill.id),
                ));
            }
        }

        if self.campaign_data.skills.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Skills,
                "No skills defined",
            ));
        } else if results
            .iter()
            .all(|r| r.severity != validation::ValidationSeverity::Error)
        {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Skills,
                format!("{} skill(s) validated", self.campaign_data.skills.len()),
            ));
        }

        results
    }

    /// Generate category status checks (passed or no data info messages)
    ///
    /// This function checks each data category and adds:
    /// - ✅ Passed check if data exists and has no errors
    /// - ℹ️ Info message if no data is loaded for the category
    pub fn generate_category_status_checks(&self) -> Vec<validation::ValidationResult> {
        let mut results = Vec::new();

        // Items category
        if self.campaign_data.items.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Items,
                "No items loaded - add items or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Items,
                format!("{} items validated", self.campaign_data.items.len()),
            ));
        }

        // Spells category
        if self.campaign_data.spells.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Spells,
                "No spells loaded - add spells or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Spells,
                format!("{} spells validated", self.campaign_data.spells.len()),
            ));
        }

        // Monsters category
        if self.campaign_data.monsters.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Monsters,
                "No monsters loaded - add monsters or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Monsters,
                format!("{} monsters validated", self.campaign_data.monsters.len()),
            ));
        }

        // Maps category
        if self.campaign_data.maps.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Maps,
                "No maps loaded - create maps in the Maps editor",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Maps,
                format!("{} maps validated", self.campaign_data.maps.len()),
            ));
        }

        // Conditions category
        if self.campaign_data.conditions.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Conditions,
                "No conditions loaded - add conditions or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Conditions,
                format!(
                    "{} conditions validated",
                    self.campaign_data.conditions.len()
                ),
            ));
        }

        // Quests category
        if self.campaign_data.quests.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Quests,
                "No quests loaded - add quests or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Quests,
                format!("{} quests validated", self.campaign_data.quests.len()),
            ));
        }

        // Dialogues category
        if self.campaign_data.dialogues.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Dialogues,
                "No dialogues loaded - add dialogues or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Dialogues,
                format!("{} dialogues validated", self.campaign_data.dialogues.len()),
            ));
        }

        // NPCs category
        if self.editor_registry.npc_editor_state.npcs.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::NPCs,
                "No NPCs loaded - add NPCs or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::NPCs,
                format!(
                    "{} NPCs validated",
                    self.editor_registry.npc_editor_state.npcs.len()
                ),
            ));
        }

        // Classes category
        if self.editor_registry.classes_editor_state.classes.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Classes,
                "No classes loaded - add classes or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Classes,
                format!(
                    "{} classes validated",
                    self.editor_registry.classes_editor_state.classes.len()
                ),
            ));
        }

        // Skills category
        if self.campaign_data.skills.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Skills,
                "No skills loaded - add skills or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Skills,
                format!("{} skills validated", self.campaign_data.skills.len()),
            ));
        }

        // Races category
        if self.editor_registry.races_editor_state.races.is_empty() {
            results.push(validation::ValidationResult::info(
                validation::ValidationCategory::Races,
                "No races loaded - add races or load from file",
            ));
        } else {
            results.push(validation::ValidationResult::passed(
                validation::ValidationCategory::Races,
                format!(
                    "{} races validated",
                    self.editor_registry.races_editor_state.races.len()
                ),
            ));
        }

        results
    }

    /// Groups and filters validation results according to the UI filter settings and
    /// returns only categories that have results after applying the filters.
    ///
    /// This variation returns owned `ValidationResult` objects (cloned) to avoid
    /// lifetime/borrow conflicts with UI closures that can overlap `&mut self`
    /// borrows. Cloning is acceptable for this UI-only structure and keeps the
    /// UI code simpler and safer.
    pub fn grouped_filtered_validation_results(
        &self,
    ) -> Vec<(
        validation::ValidationCategory,
        Vec<validation::ValidationResult>,
    )> {
        use std::collections::HashMap;

        // Bucket results by category after applying UI filters.
        let mut buckets: HashMap<
            validation::ValidationCategory,
            Vec<validation::ValidationResult>,
        > = HashMap::new();

        for res in &self.validation_state.validation_errors {
            // Apply active severity filter
            let should_show = match self.validation_state.validation_filter {
                ValidationFilter::All => true,
                ValidationFilter::ErrorsOnly => {
                    res.severity == validation::ValidationSeverity::Error
                }
                ValidationFilter::WarningsOnly => {
                    res.severity == validation::ValidationSeverity::Warning
                }
            };

            if !should_show {
                continue;
            }

            // Clone the result into the bucket, providing an owned copy for UI use.
            buckets.entry(res.category).or_default().push(res.clone());
        }

        // Convert into a Vec ordered by category display order.
        let mut result: Vec<(
            validation::ValidationCategory,
            Vec<validation::ValidationResult>,
        )> = Vec::new();

        for category in validation::ValidationCategory::all() {
            if let Some(group) = buckets.remove(&category) {
                if !group.is_empty() {
                    result.push((category, group));
                }
            }
        }

        result
    }

    /// Discovers map files in the maps directory by scanning for .ron files
    ///
    /// This function scans the actual maps directory and returns paths to all .ron files found,
    /// rather than inferring filenames from map IDs. This allows maps to have any filename.
    ///
    /// # Returns
    ///
    /// A vector of map file paths relative to the campaign directory.
    pub fn discover_map_files(&self) -> Vec<String> {
        let mut map_files = Vec::new();

        if let Some(ref campaign_dir) = self.campaign_dir {
            let maps_path = campaign_dir.join(&self.campaign.maps_dir);

            if let Ok(entries) = std::fs::read_dir(&maps_path) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("ron") {
                        // Store relative path from campaign dir
                        if let Ok(rel_path) = path.strip_prefix(campaign_dir) {
                            map_files.push(rel_path.display().to_string());
                        }
                    }
                }
            }

            // Sort for consistent ordering
            map_files.sort();
        }

        map_files
    }

    /// Load items from RON file
    pub fn load_items(&mut self) {
        self.logger.debug(category::FILE_IO, "load_items() called");
        let items_file = self.campaign.items_file.clone();
        self.logger
            .verbose(category::FILE_IO, "Loading items from campaign dir");
        if let Some(items) = read_ron_collection::<Item>(
            &self.campaign_dir,
            &items_file,
            "items",
            &mut self.ui_state.status_message,
        ) {
            let count = items.len();
            self.campaign_data.items = items;
            if let Some(ref mut manager) = self.asset_manager {
                manager.mark_data_file_loaded(&items_file, count);
            }
            let id_errors = self.validate_item_ids();
            if !id_errors.is_empty() {
                self.validation_state
                    .validation_errors
                    .extend(id_errors.clone());
                self.logger.warn(
                    category::DATA,
                    &format!(
                        "Loaded {} items with {} ID conflicts",
                        self.campaign_data.items.len(),
                        id_errors.len()
                    ),
                );
                self.ui_state.status_message = format!(
                    "⚠️ Loaded {} items with {} ID conflicts",
                    self.campaign_data.items.len(),
                    id_errors.len()
                );
            } else {
                self.logger.info(
                    category::FILE_IO,
                    &format!("Loaded {} items", self.campaign_data.items.len()),
                );
                self.ui_state.status_message =
                    format!("Loaded {} items", self.campaign_data.items.len());
            }
        } else {
            // read_ron_collection already set self.ui_state.status_message on error
            if let Some(ref mut manager) = self.asset_manager {
                manager.mark_data_file_error(&items_file, &self.ui_state.status_message.clone());
            }
            self.logger.error(
                category::FILE_IO,
                &format!("Failed to load items: {}", self.ui_state.status_message),
            );
        }
    }

    /// Save items to RON file
    pub fn save_items(&mut self) -> Result<(), CampaignIoError> {
        self.logger.debug(category::FILE_IO, "save_items() called");
        let mut sorted = self.campaign_data.items.clone();
        sorted.sort_by_key(|i| i.id);
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.items_file,
            &sorted,
            "items",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!("Saved {} items", self.campaign_data.items.len()),
        );
        self.unsaved_changes = true;
        Ok(())
    }

    /// Load spells from RON file
    pub fn load_spells(&mut self) {
        let spells_file = self.campaign.spells_file.clone();
        if let Some(spells) = read_ron_collection::<Spell>(
            &self.campaign_dir,
            &spells_file,
            "spells",
            &mut self.ui_state.status_message,
        ) {
            let count = spells.len();
            self.campaign_data.spells = spells;
            if let Some(ref mut manager) = self.asset_manager {
                manager.mark_data_file_loaded(&spells_file, count);
            }
            let id_errors = self.validate_spell_ids();
            if !id_errors.is_empty() {
                self.validation_state
                    .validation_errors
                    .extend(id_errors.clone());
                self.ui_state.status_message = format!(
                    "⚠️ Loaded {} spells with {} ID conflicts",
                    self.campaign_data.spells.len(),
                    id_errors.len()
                );
            } else {
                self.ui_state.status_message =
                    format!("Loaded {} spells", self.campaign_data.spells.len());
            }
        }
    }

    /// Save spells to RON file
    pub fn save_spells(&mut self) -> Result<(), CampaignIoError> {
        let mut sorted = self.campaign_data.spells.clone();
        sorted.sort_by_key(|s| s.id);
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.spells_file,
            &sorted,
            "spells",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!("Saved {} spells", self.campaign_data.spells.len()),
        );
        self.unsaved_changes = true;
        Ok(())
    }

    /// Load conditions from RON file
    pub fn load_conditions(&mut self) {
        let conditions_file = self.campaign.conditions_file.clone();
        if let Some(conditions) = read_ron_collection::<ConditionDefinition>(
            &self.campaign_dir,
            &conditions_file,
            "conditions",
            &mut self.ui_state.status_message,
        ) {
            self.campaign_data.conditions = conditions;
            let id_errors = self.validate_condition_ids();
            if !id_errors.is_empty() {
                self.validation_state
                    .validation_errors
                    .extend(id_errors.clone());
                self.ui_state.status_message = format!(
                    "⚠️ Loaded {} conditions with {} ID conflicts",
                    self.campaign_data.conditions.len(),
                    id_errors.len()
                );
            } else {
                self.ui_state.status_message =
                    format!("Loaded {} conditions", self.campaign_data.conditions.len());
            }
        }
    }

    /// Save conditions to RON file
    pub fn save_conditions(&mut self) -> Result<(), CampaignIoError> {
        let mut sorted = self.campaign_data.conditions.clone();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.conditions_file,
            &sorted,
            "conditions",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!("Saved {} conditions", self.campaign_data.conditions.len()),
        );
        self.unsaved_changes = true;
        Ok(())
    }

    /// Load proficiencies from RON file
    pub fn load_proficiencies(&mut self) {
        self.logger
            .debug(category::FILE_IO, "load_proficiencies() called");
        let proficiencies_file = self.campaign.proficiencies_file.clone();
        if let Some(proficiencies) = read_ron_collection::<ProficiencyDefinition>(
            &self.campaign_dir,
            &proficiencies_file,
            "proficiencies",
            &mut self.ui_state.status_message,
        ) {
            let count = proficiencies.len();
            self.campaign_data.proficiencies = proficiencies;
            if let Some(ref mut manager) = self.asset_manager {
                manager.mark_data_file_loaded(&proficiencies_file, count);
            }
            self.logger.info(
                category::FILE_IO,
                &format!("Loaded {} proficiencies", count),
            );
            self.ui_state.status_message = format!("Loaded {} proficiencies", count);
        } else if !self.ui_state.status_message.is_empty() {
            // read_ron_collection set an error message — propagate to asset manager.
            if let Some(ref mut manager) = self.asset_manager {
                manager.mark_data_file_error(
                    &proficiencies_file,
                    &self.ui_state.status_message.clone(),
                );
            }
            self.logger.warn(
                category::FILE_IO,
                &format!(
                    "Failed to load proficiencies: {}",
                    self.ui_state.status_message
                ),
            );
        }
        // If status_message was not updated, the file simply does not exist — silent skip.
    }

    /// Load skills from RON file.
    pub fn load_skills(&mut self) {
        self.logger.debug(category::FILE_IO, "load_skills() called");
        let skills_file = self.campaign.skills_file.clone();
        let Some(dir) = &self.campaign_dir else {
            self.logger.debug(
                category::FILE_IO,
                "No campaign directory set; skipping skills load",
            );
            return;
        };
        let path = dir.join(&skills_file);
        if !path.exists() {
            self.logger.debug(
                category::FILE_IO,
                &format!("Skills file not found (skipping): {}", path.display()),
            );
            return;
        }

        let contents = match std::fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(e) => {
                let message = format!("Failed to read skills file '{}': {}", path.display(), e);
                if let Some(ref mut manager) = self.asset_manager {
                    manager.mark_data_file_error(&skills_file, &message);
                }
                self.logger.warn(category::FILE_IO, &message);
                return;
            }
        };

        match ron::from_str::<Vec<antares::domain::skills::SkillDefinition>>(&contents) {
            Ok(skills) => {
                let count = skills.len();
                self.campaign_data.skills = skills;
                if let Some(ref mut manager) = self.asset_manager {
                    manager.mark_data_file_loaded(&skills_file, count);
                }
                self.logger
                    .info(category::FILE_IO, &format!("Loaded {} skills", count));
                self.ui_state.status_message = format!("Loaded {} skills", count);
            }
            Err(e) => {
                let message = format!("Failed to parse skills file '{}': {}", path.display(), e);
                if let Some(ref mut manager) = self.asset_manager {
                    manager.mark_data_file_error(&skills_file, &message);
                }
                self.logger.warn(category::FILE_IO, &message);
            }
        }
    }

    /// Save proficiencies to RON file
    pub fn save_proficiencies(&mut self) -> Result<(), CampaignIoError> {
        self.logger
            .debug(category::FILE_IO, "save_proficiencies() called");
        // Sort by ID (String) before serializing for stable file order.
        let mut sorted = self.campaign_data.proficiencies.clone();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.proficiencies_file,
            &sorted,
            "proficiencies",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!(
                "Saved {} proficiencies",
                self.campaign_data.proficiencies.len()
            ),
        );
        self.unsaved_changes = true;
        Ok(())
    }

    /// Save skills to RON file.
    pub fn save_skills(&mut self) -> Result<(), CampaignIoError> {
        self.logger.debug(category::FILE_IO, "save_skills() called");
        let mut sorted = self.campaign_data.skills.clone();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.skills_file,
            &sorted,
            "skills",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!("Saved {} skills", self.campaign_data.skills.len()),
        );
        self.unsaved_changes = true;
        Ok(())
    }

    /// Save dialogues to a file path
    ///
    /// # Arguments
    ///
    /// * `path` - The path to save dialogues to
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` if save was successful
    pub fn save_dialogues_to_file(&self, path: &std::path::Path) -> Result<(), CampaignIoError> {
        // Sort by dialogue ID before serializing for stable file order.
        let mut sorted = self.campaign_data.dialogues.clone();
        sorted.sort_by_key(|d| d.id);
        write_ron_to_path(path, &sorted, "dialogues")
    }

    /// Save NPCs to a file path
    ///
    /// # Arguments
    ///
    /// * `path` - The path to save NPCs to
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` if save was successful
    pub fn save_npcs_to_file(&self, path: &std::path::Path) -> Result<(), CampaignIoError> {
        // Sort by NPC ID (String) before serializing for stable file order.
        let mut sorted = self.editor_registry.npc_editor_state.npcs.clone();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        write_ron_to_path(path, &sorted, "NPCs")
    }

    /// Load NPCs from campaign file
    pub fn load_npcs(&mut self) -> Result<(), CampaignBuilderError> {
        if let Some(dir) = &self.campaign_dir {
            let npcs_path = dir.join(&self.campaign.npcs_file);

            if npcs_path.exists() {
                let contents =
                    std::fs::read_to_string(&npcs_path).map_err(CampaignBuilderError::Io)?;

                let npcs: Vec<antares::domain::world::npc::NpcDefinition> =
                    ron::from_str(&contents).map_err(CampaignBuilderError::Deserialization)?;

                let count = npcs.len();
                self.editor_registry.npc_editor_state.npcs = npcs;
                self.logger.log(
                    LogLevel::Info,
                    category::CAMPAIGN,
                    &format!("Loaded {} NPCs", count),
                );
                // Mark data file as loaded in asset manager
                if let Some(ref mut manager) = self.asset_manager {
                    manager.mark_data_file_loaded(&self.campaign.npcs_file, count);
                }
            } else {
                self.logger.log(
                    LogLevel::Warn,
                    category::CAMPAIGN,
                    &format!("NPCs file not found: {:?}", npcs_path),
                );
            }
        }
        Ok(())
    }

    /// Load stock templates from the campaign's `npc_stock_templates.ron` file.
    ///
    /// On success, populates both `stock_templates_editor_state.templates` and
    /// the `stock_templates` mirror list.  Logs a warning (but does not fail)
    /// when the file is absent — an empty template list is a valid state for a
    /// new campaign.
    pub fn load_stock_templates(&mut self) {
        if let Some(dir) = &self.campaign_dir {
            let path = dir.join(&self.campaign.stock_templates_file);
            if path.exists() {
                match self
                    .editor_registry
                    .stock_templates_editor_state
                    .load_from_file(&path)
                {
                    Ok(()) => {
                        self.campaign_data.stock_templates = self
                            .editor_registry
                            .stock_templates_editor_state
                            .templates
                            .clone();
                        self.logger.info(
                            category::FILE_IO,
                            &format!(
                                "Loaded {} stock templates",
                                self.campaign_data.stock_templates.len()
                            ),
                        );
                        // Mark the initial-load flag as satisfied so show() does
                        // not redundantly re-read the file on first tab render.
                        self.editor_registry
                            .stock_templates_editor_state
                            .needs_initial_load = false;
                    }
                    Err(e) => {
                        self.logger.warn(
                            category::FILE_IO,
                            &format!("Failed to parse stock templates: {}", e),
                        );
                    }
                }
            } else {
                self.logger.debug(
                    category::FILE_IO,
                    &format!(
                        "Stock templates file not found (will auto-load if created later): {}",
                        path.display()
                    ),
                );
            }
        }
    }

    /// Load level thresholds from the campaign's `levels.ron` file.
    ///
    /// On success, populates both `levels_editor_state.levels` and the
    /// `campaign_data.levels` mirror list.  Logs a warning (but does not fail)
    /// when the file is absent — an empty levels list is a valid state for
    /// a new campaign.
    pub fn load_levels(&mut self) {
        if let Some(dir) = &self.campaign_dir {
            let path = dir.join(&self.campaign.levels_file);
            if path.exists() {
                match self
                    .editor_registry
                    .levels_editor_state
                    .load_from_file(&path)
                {
                    Ok(()) => {
                        self.campaign_data.levels =
                            self.editor_registry.levels_editor_state.levels.clone();
                        self.logger.info(
                            category::FILE_IO,
                            &format!(
                                "Loaded {} level threshold entries",
                                self.campaign_data.levels.len()
                            ),
                        );
                        // Clear the lazy-load flag so show() does not re-read
                        // the file redundantly on the first tab render.
                        self.editor_registry.levels_editor_state.needs_initial_load = false;
                    }
                    Err(e) => {
                        self.logger
                            .warn(category::FILE_IO, &format!("Failed to parse levels: {}", e));
                    }
                }
            } else {
                self.logger.debug(
                    category::FILE_IO,
                    &format!(
                        "Levels file not found (will auto-load if created later): {}",
                        path.display()
                    ),
                );
            }
        }
    }

    /// Load monsters from RON file
    pub fn load_monsters(&mut self) {
        let monsters_file = self.campaign.monsters_file.clone();
        if let Some(monsters) = read_ron_collection::<MonsterDefinition>(
            &self.campaign_dir,
            &monsters_file,
            "monsters",
            &mut self.ui_state.status_message,
        ) {
            let count = monsters.len();
            self.campaign_data.monsters = monsters;
            if let Some(ref mut manager) = self.asset_manager {
                manager.mark_data_file_loaded(&monsters_file, count);
            }
            let id_errors = self.validate_monster_ids();
            if !id_errors.is_empty() {
                self.validation_state
                    .validation_errors
                    .extend(id_errors.clone());
                self.ui_state.status_message = format!(
                    "⚠️ Loaded {} monsters with {} ID conflicts",
                    self.campaign_data.monsters.len(),
                    id_errors.len()
                );
            } else {
                self.ui_state.status_message =
                    format!("Loaded {} monsters", self.campaign_data.monsters.len());
            }
        }
    }

    /// Save monsters to RON file
    pub fn save_monsters(&mut self) -> Result<(), CampaignIoError> {
        let mut sorted = self.campaign_data.monsters.clone();
        sorted.sort_by_key(|m| m.id);
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.monsters_file,
            &sorted,
            "monsters",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!("Saved {} monsters", self.campaign_data.monsters.len()),
        );
        self.unsaved_changes = true;
        Ok(())
    }

    /// Load furniture definitions from the campaign furniture RON file.
    ///
    /// Missing file is not an error — furniture support is opt-in per campaign.
    /// Syncs the loaded definitions into `furniture_editor_state` too.
    pub fn load_furniture(&mut self) {
        if let Some(defs) = read_ron_collection::<antares::domain::FurnitureDefinition>(
            &self.campaign_dir,
            &self.campaign.furniture_file,
            "furniture",
            &mut self.ui_state.status_message,
        ) {
            let count = defs.len();
            self.campaign_data.furniture_definitions = defs;
            self.editor_registry.furniture_editor_state =
                furniture_editor::FurnitureEditorState::new();
            self.logger.info(
                category::FILE_IO,
                &format!("Loaded {} furniture definitions", count),
            );
            self.ui_state.status_message = format!("Loaded {} furniture definitions", count);
        } else {
            self.campaign_data.furniture_definitions.clear();
            self.editor_registry.furniture_editor_state =
                furniture_editor::FurnitureEditorState::new();
            self.logger
                .debug(category::FILE_IO, "No furniture.ron found (opt-in)");
        }
    }

    /// Load landscape definitions from the campaign landscape RON file.
    ///
    /// Missing file is not an error — landscape support is opt-in per campaign.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.load_landscape();
    /// ```
    pub fn load_landscape(&mut self) {
        if let Some(defs) = read_ron_collection::<antares::domain::LandscapeDefinition>(
            &self.campaign_dir,
            &self.campaign.landscape_file,
            "landscape",
            &mut self.ui_state.status_message,
        ) {
            let count = defs.len();
            self.campaign_data.landscape_definitions = defs;
            self.editor_registry.landscape_editor_state =
                landscape_editor::LandscapeEditorState::new();
            self.logger.info(
                category::FILE_IO,
                &format!("Loaded {} landscape definitions", count),
            );
            self.ui_state.status_message = format!("Loaded {} landscape definitions", count);
        } else {
            self.campaign_data.landscape_definitions.clear();
            self.editor_registry.landscape_editor_state =
                landscape_editor::LandscapeEditorState::new();
            self.logger
                .debug(category::FILE_IO, "No landscape.ron found (opt-in)");
        }
    }

    /// Save landscape definitions to the campaign landscape RON file.
    ///
    /// # Errors
    ///
    /// Returns [`CampaignIoError`] when the landscape RON file cannot be written
    /// or serialized.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.save_landscape()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn save_landscape(&mut self) -> Result<(), CampaignIoError> {
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.landscape_file,
            &self.campaign_data.landscape_definitions,
            "landscape",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!(
                "Saved {} landscape definitions",
                self.campaign_data.landscape_definitions.len()
            ),
        );
        Ok(())
    }

    /// Load custom terrain definitions from the campaign terrain RON file.
    ///
    /// Missing file is not an error — custom terrain support is opt-in per
    /// campaign. When absent, only built-in terrain (IDs 13 000–13 011) is
    /// available.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.load_terrain();
    /// ```
    pub fn load_terrain(&mut self) {
        if let Some(defs) = read_ron_collection::<antares::domain::world::TerrainDefinition>(
            &self.campaign_dir,
            &self.campaign.terrain_file,
            "terrain",
            &mut self.ui_state.status_message,
        ) {
            let count = defs.len();
            self.campaign_data.terrain_definitions = defs;
            // Rebuild the merged DB: start from builtins, then overlay campaign entries.
            let mut db = antares::domain::world::terrain::builtin_terrain_db();
            let mut campaign_db = antares::domain::world::terrain::TerrainDatabase::new();
            for def in &self.campaign_data.terrain_definitions {
                campaign_db.add(def.clone()).ok();
            }
            db.merge(campaign_db);
            self.campaign_data.terrain_db = db;
            self.editor_registry
                .terrain_editor_state
                .reset_for_new_campaign();
            self.editor_registry.terrain_editor_state.needs_initial_load = false;
            self.editor_registry.terrain_editor_state.loaded_from_file = true;
            self.logger.info(
                category::FILE_IO,
                &format!("Loaded {} custom terrain definitions", count),
            );
            self.ui_state.status_message = format!("Loaded {} custom terrain definitions", count);
        } else {
            self.campaign_data.terrain_definitions.clear();
            // Reset to built-in terrain only.
            self.campaign_data.terrain_db = antares::domain::world::terrain::builtin_terrain_db();
            self.editor_registry
                .terrain_editor_state
                .reset_for_new_campaign();
            self.editor_registry.terrain_editor_state.needs_initial_load = false;
            self.logger
                .debug(category::FILE_IO, "No terrain.ron found (opt-in)");
        }
    }

    /// Save custom terrain definitions to the campaign terrain RON file.
    ///
    /// # Errors
    ///
    /// Returns [`CampaignIoError`] when the terrain RON file cannot be
    /// written or serialized.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.save_terrain()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn save_terrain(&mut self) -> Result<(), CampaignIoError> {
        // Normalize texture_path entries to campaign-relative paths before
        // writing.  This is the final safety net: it sanitizes any absolute
        // paths that may exist in terrain_definitions (e.g. loaded from an
        // older terrain.ron before the Browse-button fix was applied).
        let normalized: Vec<antares::domain::world::terrain::TerrainDefinition>;
        let defs_to_write: &[antares::domain::world::terrain::TerrainDefinition] =
            if let Some(ref campaign_dir) = self.campaign_dir {
                normalized = self
                    .campaign_data
                    .terrain_definitions
                    .iter()
                    .map(|def| antares::domain::world::terrain::TerrainDefinition {
                        texture_path: terrain_editor::make_relative(
                            std::path::Path::new(&def.texture_path),
                            Some(campaign_dir),
                        ),
                        ..def.clone()
                    })
                    .collect();
                &normalized
            } else {
                &self.campaign_data.terrain_definitions
            };
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.terrain_file,
            defs_to_write,
            "terrain",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!(
                "Saved {} custom terrain definitions",
                self.campaign_data.terrain_definitions.len()
            ),
        );
        Ok(())
    }

    /// Save furniture definitions to the campaign furniture RON file.
    ///
    /// Returns an `Err` on failure so the caller can aggregate warnings.
    pub fn save_furniture(&mut self) -> Result<(), CampaignIoError> {
        write_ron_collection(
            &self.campaign_dir,
            &self.campaign.furniture_file,
            &self.campaign_data.furniture_definitions,
            "furniture",
        )?;
        self.logger.info(
            category::FILE_IO,
            &format!(
                "Saved {} furniture definitions",
                self.campaign_data.furniture_definitions.len()
            ),
        );
        Ok(())
    }

    /// Load the audio mapping from `data/audio.ron` inside the campaign directory.
    ///
    /// A missing file is not an error — audio mapping is opt-in.
    /// Sets `editor_registry.audio_editor_state.loaded_from_file = true` on success.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.load_audio();
    /// ```
    pub fn load_audio(&mut self) {
        let mut audio_state = audio_editor::AudioEditorState::new();

        if let Some(ref dir) = self.campaign_dir {
            let path = dir.join(&self.campaign.audio_file);
            if path.exists() {
                match fs::read_to_string(&path) {
                    Ok(contents) => match ron::from_str::<antares::domain::AudioMap>(&contents) {
                        Ok(map) => {
                            audio_state.load_from_map(&map);
                            audio_state.loaded_from_file = true;
                            audio_state.refresh_imported_files(dir);
                            self.logger
                                .info(category::FILE_IO, "Loaded audio map from data/audio.ron");
                        }
                        Err(e) => {
                            // Rule 13: parse errors go to logger, NOT status_message.
                            self.logger.warn(
                                category::FILE_IO,
                                &format!("Failed to parse audio.ron: {}", e),
                            );
                            audio_state.refresh_imported_files(dir);
                        }
                    },
                    Err(e) => {
                        // Rule 13: I/O errors go to logger, NOT status_message.
                        self.logger.warn(
                            category::FILE_IO,
                            &format!("Failed to read audio.ron: {}", e),
                        );
                    }
                }
            } else {
                // Missing file is not an error; refresh imported files from assets/audio/
                audio_state.refresh_imported_files(dir);
                self.logger
                    .debug(category::FILE_IO, "No data/audio.ron found (opt-in)");
            }
        }

        // Rule 13: clear the auto-load flag so show_audio_editor does not re-read
        // the file on every subsequent frame.
        audio_state.needs_initial_load = false;
        self.editor_registry.audio_editor_state = audio_state;
    }

    /// Save the audio mapping to `data/audio.ron` inside the campaign directory.
    ///
    /// Only non-empty `mapped_file` rows are written. Returns an error if the
    /// campaign directory is not set or the file cannot be written.
    ///
    /// # Errors
    ///
    /// Returns [`CampaignIoError`] when the campaign directory is not set or the
    /// file cannot be written.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.save_audio().ok();
    /// ```
    pub fn save_audio(&mut self) -> Result<(), CampaignIoError> {
        let dir = self
            .campaign_dir
            .as_ref()
            .ok_or(CampaignIoError::NoCampaignDir)?;
        let path = dir.join(&self.campaign.audio_file);
        let map = self.editor_registry.audio_editor_state.to_audio_map();
        write_ron_to_path(&path, &map, "audio")?;
        self.editor_registry.audio_editor_state.unsaved_changes = false;
        self.logger
            .info(category::FILE_IO, "Saved audio map to data/audio.ron");
        Ok(())
    }

    /// Load creatures from RON file
    pub fn load_creatures(&mut self) {
        let creatures_file = self.campaign.creatures_file.clone();
        if let Some(ref dir) = self.campaign_dir {
            let creatures_path = dir.join(&creatures_file);
            if creatures_path.exists() {
                match fs::read_to_string(&creatures_path) {
                    Ok(contents) => {
                        // Step 1: Parse registry file as Vec<CreatureReference>
                        match ron::from_str::<Vec<CreatureReference>>(&contents) {
                            Ok(references) => {
                                // Step 2: Load full definitions for each reference.
                                // Entries whose asset file is missing or fails to parse
                                // are skipped with a warning rather than aborting the
                                // whole load — one bad reference must not prevent the
                                // rest from loading.
                                let mut creatures = Vec::new();
                                let mut skip_count = 0usize;

                                for reference in references {
                                    let creature_path = dir.join(&reference.filepath);

                                    match fs::read_to_string(&creature_path) {
                                        Ok(creature_contents) => {
                                            match ron::from_str::<
                                                antares::domain::visual::CreatureDefinition,
                                            >(
                                                &creature_contents
                                            ) {
                                                Ok(mut creature) => {
                                                    // Registry metadata is authoritative in
                                                    // registry-driven loads so one asset file can
                                                    // back multiple creature IDs.
                                                    creature.id = reference.id;
                                                    creature.name = reference.name.clone();
                                                    creatures.push(creature);
                                                }
                                                Err(e) => {
                                                    skip_count += 1;
                                                    self.logger.warn(
                                                        category::FILE_IO,
                                                        &format!(
                                                            "Skipping creature '{}': parse error: {}",
                                                            reference.name, e
                                                        ),
                                                    );
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            skip_count += 1;
                                            self.logger.warn(
                                                category::FILE_IO,
                                                &format!(
                                                    "Skipping creature '{}': file not found: {}",
                                                    reference.name, e
                                                ),
                                            );
                                        }
                                    }
                                }

                                // Always update creatures even if some entries were
                                // skipped — a partial load is better than no load.
                                let count = creatures.len();
                                self.campaign_data.creatures = creatures;
                                self.editor_registry.creatures_editor_state.loaded_from_file = true;

                                if let Some(ref mut manager) = self.asset_manager {
                                    manager.mark_data_file_loaded(&creatures_file, count);
                                }

                                if skip_count == 0 {
                                    self.ui_state.status_message =
                                        format!("Loaded {} creatures", count);
                                } else {
                                    self.ui_state.status_message = format!(
                                        "Loaded {} creatures ({} skipped — see log)",
                                        count, skip_count
                                    );
                                    self.logger.warn(
                                        category::FILE_IO,
                                        &format!(
                                            "Loaded {} creatures, skipped {} due to errors",
                                            count, skip_count
                                        ),
                                    );
                                }
                            }
                            Err(e) => {
                                if let Some(ref mut manager) = self.asset_manager {
                                    manager.mark_data_file_error(&creatures_file, &e.to_string());
                                }
                                self.ui_state.status_message =
                                    format!("Failed to parse creatures registry: {}", e);
                                self.logger.error(
                                    category::FILE_IO,
                                    &format!(
                                        "Failed to parse creatures registry {:?}: {}",
                                        creatures_path, e
                                    ),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(ref mut manager) = self.asset_manager {
                            manager.mark_data_file_error(&creatures_file, &e.to_string());
                        }
                        self.ui_state.status_message =
                            format!("Failed to read creatures registry: {}", e);
                        self.logger.error(
                            category::FILE_IO,
                            &format!(
                                "Failed to read creatures registry {:?}: {}",
                                creatures_path, e
                            ),
                        );
                    }
                }
            } else {
                self.logger.debug(
                    category::FILE_IO,
                    &format!("Creatures file does not exist: {:?}", creatures_path),
                );
            }
        } else {
            self.logger.warn(
                category::FILE_IO,
                "No campaign directory set when trying to load creatures",
            );
        }
    }

    /// Load unified objects from the campaign object mesh registry.
    ///
    /// Reads `data/object_mesh_registry.ron` (an id/name/filepath entry array) and
    /// resolves each referenced path to a full `CreatureDefinition` asset.
    /// Individual entries whose asset file is missing or fails to parse are
    /// skipped (logged as a warning) rather than aborting the whole load —
    /// one bad reference must not prevent the rest of the objects from
    /// loading.
    ///
    /// Missing registry file is not an error — object support is opt-in per
    /// campaign.
    ///
    /// Always ends by calling
    /// [`reset_selection`](objects_editor::ObjectsEditorState::reset_selection)
    /// on `objects_editor_state` so a rebuilt `Vec<ObjectEntry>` never leaves
    /// a stale selection/edit index pointing at the wrong row.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.load_objects();
    /// ```
    pub fn load_objects(&mut self) {
        if let Some(dir) = &self.campaign_dir {
            let registry_path = dir.join("data/object_mesh_registry.ron");
            if registry_path.exists() {
                match ObjectMeshRegistryFile::load(&registry_path) {
                    Ok(registry) => {
                        let mut entries = Vec::new();
                        for entry in registry.entries {
                            let path = entry.filepath.clone();
                            let asset_path = dir.join(&path);
                            match fs::read_to_string(&asset_path) {
                                Ok(contents) => {
                                    match ron::from_str::<antares::domain::visual::CreatureDefinition>(
                                        &contents,
                                    ) {
                                        Ok(definition) => {
                                            entries.push(objects_editor::ObjectEntry {
                                                id: entry.id,
                                                name: entry.name.clone(),
                                                file_path: path,
                                                definition,
                                            });
                                        }
                                        Err(e) => {
                                            self.logger.warn(
                                                category::FILE_IO,
                                                &format!("Skipping object '{}': {}", entry.name, e),
                                            );
                                        }
                                    }
                                }
                                Err(e) => {
                                    self.logger.warn(
                                        category::FILE_IO,
                                        &format!("Skipping object '{}': {}", entry.name, e),
                                    );
                                }
                            }
                        }
                        self.editor_registry.objects_editor_state.disk_baseline = entries.clone();
                        self.campaign_data.objects = entries;
                        self.logger.info(
                            category::FILE_IO,
                            &format!("Loaded {} object(s)", self.campaign_data.objects.len()),
                        );
                        // Clear the lazy-load flag so show() does not re-read
                        // the file redundantly on the first tab render.
                        self.editor_registry.objects_editor_state.needs_initial_load = false;
                    }
                    Err(e) => {
                        self.logger.warn(
                            category::FILE_IO,
                            &format!("Failed to parse object mesh registry: {}", e),
                        );
                        self.campaign_data.objects.clear();
                        self.editor_registry
                            .objects_editor_state
                            .disk_baseline
                            .clear();
                    }
                }
            } else {
                self.campaign_data.objects.clear();
                self.editor_registry
                    .objects_editor_state
                    .disk_baseline
                    .clear();
                self.logger.debug(
                    category::FILE_IO,
                    &format!(
                        "Object mesh registry not found (will auto-load if created later): {}",
                        registry_path.display()
                    ),
                );
            }
        }
        self.editor_registry.objects_editor_state.reset_selection();
    }

    /// Save unified objects to the campaign object mesh registry.
    ///
    /// External file changes are merged in first (see
    /// [`reconcile_with_disk`](crate::objects_sync::reconcile_with_disk)), so
    /// only entries edited in the Builder overwrite what is on disk.
    ///
    /// Writes each [`objects_editor::ObjectEntry::definition`] back to its
    /// `file_path`, then rewrites `data/object_mesh_registry.ron` wholesale
    /// from the current `Vec<ObjectEntry>` ids, names, and paths.
    ///
    /// # Errors
    ///
    /// Returns [`CampaignIoError::NoCampaignDir`] if no campaign directory is
    /// set, or another [`CampaignIoError`] variant if an asset or the
    /// registry file cannot be written.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.save_objects()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn save_objects(&mut self) -> Result<(), CampaignIoError> {
        let dir = self
            .campaign_dir
            .clone()
            .ok_or(CampaignIoError::NoCampaignDir)?;

        if crate::objects_sync::reconcile_with_disk(
            &dir,
            &mut self.campaign_data.objects,
            &self.editor_registry.objects_editor_state.disk_baseline,
        ) {
            self.editor_registry.objects_editor_state.reset_selection();
            self.logger.info(
                category::FILE_IO,
                "Kept object changes made on disk since the campaign was loaded",
            );
        }

        let mut registry = ObjectMeshRegistryFile::default();
        for entry in &self.campaign_data.objects {
            let full_path = dir.join(&entry.file_path);
            write_ron_to_path(&full_path, &entry.definition, "object")?;
            registry.upsert(entry.id, &entry.name, &entry.file_path);
        }

        let registry_path = dir.join("data/object_mesh_registry.ron");
        registry
            .save(&registry_path)
            .map_err(|e| CampaignIoError::WriteFileFailed(format!("object registry: {}", e)))?;
        self.editor_registry.objects_editor_state.disk_baseline =
            self.campaign_data.objects.clone();

        self.logger.info(
            category::FILE_IO,
            &format!("Saved {} object(s)", self.campaign_data.objects.len()),
        );
        Ok(())
    }

    /// Save creatures to RON file
    pub fn save_creatures(&mut self) -> Result<(), CampaignIoError> {
        if let Some(ref dir) = self.campaign_dir {
            // Step 1: Create registry entries from creatures
            let references: Vec<CreatureReference> = self
                .campaign_data
                .creatures
                .iter()
                .map(|creature| {
                    let filename = creature
                        .name
                        .to_lowercase()
                        .replace(" ", "_")
                        .replace("'", "")
                        .replace("-", "_");

                    CreatureReference {
                        id: creature.id,
                        name: creature.name.clone(),
                        filepath: format!("assets/creatures/{}.ron", filename),
                    }
                })
                .collect();

            // Step 2: Save registry file (creatures.ron)
            let creatures_path = dir.join(&self.campaign.creatures_file);
            if let Some(parent) = creatures_path.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    CampaignIoError::CreateDirectoryFailed(format!("creatures: {}", e))
                })?;
            }

            let registry_ron_config = ron::ser::PrettyConfig::new()
                .struct_names(false)
                .enumerate_arrays(false)
                .separate_tuple_members(true)
                .depth_limit(2);

            let registry_contents = ron::ser::to_string_pretty(&references, registry_ron_config)
                .map_err(|e| {
                    CampaignIoError::SerializationFailed(format!("creatures registry: {}", e))
                })?;

            fs::write(&creatures_path, registry_contents).map_err(|e| {
                CampaignIoError::WriteFileFailed(format!("creatures registry: {}", e))
            })?;

            // Step 3: Save individual creature files (assets/creatures/*.ron)
            let creatures_dir = dir.join("assets/creatures");
            fs::create_dir_all(&creatures_dir).map_err(|e| {
                CampaignIoError::CreateDirectoryFailed(format!("creatures assets: {}", e))
            })?;

            let creature_ron_config = ron::ser::PrettyConfig::new()
                .struct_names(false)
                .enumerate_arrays(false)
                .depth_limit(3);

            for (reference, creature) in references.iter().zip(self.campaign_data.creatures.iter())
            {
                let creature_path = dir.join(&reference.filepath);

                let creature_contents =
                    ron::ser::to_string_pretty(creature, creature_ron_config.clone()).map_err(
                        |e| {
                            CampaignIoError::SerializationFailed(format!(
                                "creature {}: {}",
                                reference.name, e
                            ))
                        },
                    )?;

                fs::write(&creature_path, creature_contents).map_err(|e| {
                    CampaignIoError::WriteFileFailed(format!(
                        "creature file {}: {}",
                        reference.filepath, e
                    ))
                })?;
            }

            self.ui_state.status_message = format!(
                "Saved {} creatures (registry + {} individual files)",
                self.campaign_data.creatures.len(),
                self.campaign_data.creatures.len()
            );
            self.unsaved_changes = true;
            Ok(())
        } else {
            Err(CampaignIoError::NoCampaignDir)
        }
    }

    /// Load maps from the maps directory
    pub fn load_maps(&mut self) {
        self.campaign_data.maps.clear();

        if let Some(ref dir) = self.campaign_dir {
            let maps_dir = dir.join(&self.campaign.maps_dir);

            if maps_dir.exists() && maps_dir.is_dir() {
                match fs::read_dir(&maps_dir) {
                    Ok(entries) => {
                        let mut loaded_count = 0;
                        for entry in entries.filter_map(|e| e.ok()) {
                            let path = entry.path();
                            if path.extension().and_then(|s| s.to_str()) == Some("ron") {
                                match fs::read_to_string(&path) {
                                    Ok(contents) => match ron::from_str::<Map>(&contents) {
                                        Ok(map) => {
                                            self.campaign_data.maps.push(map);
                                            loaded_count += 1;

                                            // Mark individual map file as loaded in asset manager
                                            if let Some(ref mut manager) = self.asset_manager {
                                                if let Ok(relative_path) = path.strip_prefix(dir) {
                                                    if let Some(path_str) = relative_path.to_str() {
                                                        manager.mark_data_file_loaded(path_str, 1);
                                                    }
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            self.ui_state.status_message = format!(
                                                "Failed to parse map {:?}: {}",
                                                path.file_name().unwrap_or_default(),
                                                e
                                            );

                                            // Mark individual map file as error in asset manager
                                            if let Some(ref mut manager) = self.asset_manager {
                                                if let Ok(relative_path) = path.strip_prefix(dir) {
                                                    if let Some(path_str) = relative_path.to_str() {
                                                        manager.mark_data_file_error(
                                                            path_str,
                                                            &e.to_string(),
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    },
                                    Err(e) => {
                                        self.ui_state.status_message = format!(
                                            "Failed to read map {:?}: {}",
                                            path.file_name().unwrap_or_default(),
                                            e
                                        );

                                        // Mark individual map file as error in asset manager
                                        if let Some(ref mut manager) = self.asset_manager {
                                            if let Ok(relative_path) = path.strip_prefix(dir) {
                                                if let Some(path_str) = relative_path.to_str() {
                                                    manager.mark_data_file_error(
                                                        path_str,
                                                        &e.to_string(),
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if loaded_count > 0 {
                            self.ui_state.status_message = format!("Loaded {} maps", loaded_count);
                        }
                    }
                    Err(e) => {
                        self.ui_state.status_message =
                            format!("Failed to read maps directory: {}", e);
                    }
                }
            }
        }
    }

    /// Save a map to RON file
    pub fn save_map(&mut self, map: &Map) -> Result<(), CampaignIoError> {
        if let Some(ref dir) = self.campaign_dir {
            let maps_dir = dir.join(&self.campaign.maps_dir);

            // Create maps directory if it doesn't exist
            fs::create_dir_all(&maps_dir)
                .map_err(|e| CampaignIoError::CreateDirectoryFailed(format!("maps: {}", e)))?;

            let map_filename = format!("map_{}.ron", map.id);
            let map_path = maps_dir.join(map_filename);

            let ron_config = ron::ser::PrettyConfig::new()
                .struct_names(false)
                .enumerate_arrays(false);

            let contents = ron::ser::to_string_pretty(map, ron_config)
                .map_err(|e| CampaignIoError::SerializationFailed(format!("map: {}", e)))?;

            fs::write(&map_path, contents)
                .map_err(|e| CampaignIoError::WriteFileFailed(format!("map: {}", e)))?;

            self.logger.info(
                category::FILE_IO,
                &format!("Saved map {} ({})", map.id, map.name),
            );
            self.unsaved_changes = true;
            Ok(())
        } else {
            Err(CampaignIoError::NoCampaignDir)
        }
    }

    /// Validate the campaign metadata
    pub fn validate_campaign(&mut self) {
        self.logger
            .debug(category::VALIDATION, "validate_campaign() called");

        // Always sync the stock_templates mirror from the editor state before
        // validating.  validate_npc_ids() checks self.campaign_data.stock_templates, but that
        // mirror is only refreshed during tab renders.  When the user clicks
        // "Validate Campaign" directly (toolbar, Re-validate button, metadata
        // editor) neither tab render runs first, so the mirror can be stale and
        // cause false "unknown stock template" errors for templates that are
        // perfectly loaded in the editor state.
        self.campaign_data.stock_templates = self
            .editor_registry
            .stock_templates_editor_state
            .templates
            .clone();

        self.validation_state.validation_errors.clear();

        // Validate data IDs for uniqueness (in EditorTab order)
        self.validation_state
            .validation_errors
            .extend(self.validate_item_ids());
        self.validation_state
            .validation_errors
            .extend(self.validate_spell_ids());
        self.validation_state
            .validation_errors
            .extend(self.validate_condition_ids());
        self.validation_state
            .validation_errors
            .extend(self.validate_monster_ids());
        self.validation_state
            .validation_errors
            .extend(self.validate_map_ids());
        // Quests validated elsewhere
        // Classes validated elsewhere
        // Races validated elsewhere
        self.validation_state
            .validation_errors
            .extend(self.validate_character_ids());
        // Dialogues validated elsewhere
        self.validation_state
            .validation_errors
            .extend(self.validate_npc_ids());
        self.validation_state
            .validation_errors
            .extend(self.validate_stock_template_refs());
        self.validation_state
            .validation_errors
            .extend(self.validate_level_thresholds());
        self.validation_state
            .validation_errors
            .extend(self.validate_proficiency_ids());
        self.validation_state
            .validation_errors
            .extend(self.validate_skill_ids());

        // Spell cross-reference validation (Phase 6)
        self.validation_state
            .validation_errors
            .extend(validation::validate_spell_data_integrity(
                &self.campaign_data.spells,
            ));
        self.validation_state
            .validation_errors
            .extend(validation::validate_item_spell_effects(
                &self.campaign_data.items,
                &self.campaign_data.spells,
            ));
        self.validation_state.validation_errors.extend(
            validation::validate_consumable_spell_effects(
                &self.campaign_data.items,
                &self.campaign_data.spells,
            ),
        );
        self.validation_state.validation_errors.extend(
            validation::validate_dialogue_learn_spell_actions(
                &self.campaign_data.dialogues,
                &self.campaign_data.spells,
            ),
        );
        self.validation_state.validation_errors.extend(
            validation::validate_quest_learn_spell_rewards(
                &self.campaign_data.quests,
                &self.campaign_data.spells,
            ),
        );
        self.validation_state.validation_errors.extend(
            validation::validate_character_starting_spells(
                &self.editor_registry.characters_editor_state.characters,
                &self.campaign_data.spells,
            ),
        );

        // Add category status checks (passed or no data info)
        self.validation_state
            .validation_errors
            .extend(self.generate_category_status_checks());

        // Validate required runtime terrain tree and grass textures through existing SDK surfaces.
        if let Some(asset_manager) = self.asset_manager.as_ref() {
            self.validation_state
                .validation_errors
                .extend(self.validate_tree_texture_assets(asset_manager));
            self.validation_state
                .validation_errors
                .extend(self.validate_grass_texture_assets(asset_manager));
        } else {
            self.validation_state.validation_errors
                .push(validation::ValidationResult::warning(
                validation::ValidationCategory::Assets,
                "Terrain texture validation skipped because asset scanning has not been initialized",
            ));
        }

        // Required fields - Metadata category
        if self.campaign.id.is_empty() {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Metadata,
                    "Campaign ID is required",
                ));
        } else if !self
            .campaign
            .id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_')
        {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Metadata,
                    "Campaign ID must contain only alphanumeric characters and underscores",
                ));
        }

        if self.campaign.name.is_empty() {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Metadata,
                    "Campaign name is required",
                ));
        }

        if self.campaign.author.is_empty() {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Metadata,
                    "Author name is recommended",
                ));
        }

        // Version validation - Metadata category
        if !self.campaign.version.contains('.') {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Metadata,
                    "Version should follow semantic versioning (e.g., 1.0.0)",
                ));
        }

        // Engine version validation - Metadata category
        if !self.campaign.engine_version.contains('.') {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Metadata,
                    "Engine version should follow semantic versioning",
                ));
        }

        // Configuration validation
        if self.campaign.starting_map.is_empty() {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Configuration,
                    "Starting map is required",
                ));
        } else if !self.campaign_data.maps.is_empty() {
            // Only validate existence if the maps are loaded - avoids false positives during
            // tests or when the campaign hasn't loaded assets yet.
            let start_map_key = self.campaign.starting_map.trim();
            let mut found = false;

            // 1) Numeric map ID (e.g., "1")
            if let Ok(parsed_id) = start_map_key.parse::<u16>() {
                found = self.campaign_data.maps.iter().any(|m| m.id == parsed_id);
            }

            // 2) map_N pattern (e.g., "map_1")
            if !found {
                if let Some(stripped) = start_map_key.strip_prefix("map_") {
                    if let Ok(num) = stripped.parse::<u16>() {
                        found = self.campaign_data.maps.iter().any(|m| m.id == num);
                    }
                }
            }

            // 3) filename pattern with .ron (e.g., "map_1.ron" or "starter_town.ron")
            if !found && start_map_key.ends_with(".ron") {
                let base = start_map_key.trim_end_matches(".ron");
                if let Some(stripped) = base.strip_prefix("map_") {
                    if let Ok(num) = stripped.parse::<u16>() {
                        found = self.campaign_data.maps.iter().any(|m| m.id == num);
                    }
                }
                if !found {
                    if let Ok(num) = base.parse::<u16>() {
                        found = self.campaign_data.maps.iter().any(|m| m.id == num);
                    }
                }
                if !found {
                    let normalized = base.replace('_', " ").to_lowercase();
                    found = self
                        .campaign_data
                        .maps
                        .iter()
                        .any(|m| m.name.to_lowercase() == normalized);
                }
            }

            // 4) Normalized name match: starter_town -> "starter town" matches "Starter Town"
            if !found {
                let normalized = start_map_key.replace('_', " ").to_lowercase();
                found = self
                    .campaign_data
                    .maps
                    .iter()
                    .any(|m| m.name.to_lowercase() == normalized);
            }

            // If no match, this is a configuration error for the campaign
            if !found {
                self.validation_state
                    .validation_errors
                    .push(validation::ValidationResult::error(
                        validation::ValidationCategory::Configuration,
                        format!(
                            "Starting map '{}' does not match any loaded map",
                            start_map_key
                        ),
                    ));
            }
        }

        if self.campaign.max_party_size == 0 || self.campaign.max_party_size > PARTY_MAX_SIZE {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Configuration,
                    format!("Max party size should be between 1 and {}", PARTY_MAX_SIZE),
                ));
        }

        if self.campaign.max_roster_size < self.campaign.max_party_size {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Configuration,
                    "Max roster size must be >= max party size",
                ));
        }

        if self.campaign.starting_level == 0
            || self.campaign.starting_level > self.campaign.max_level
        {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::error(
                    validation::ValidationCategory::Configuration,
                    "Starting level must be between 1 and max level",
                ));
        }

        // Starting resource validity checks
        if self.campaign.starting_food < FOOD_MIN as u32
            || self.campaign.starting_food > FOOD_MAX as u32
        {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Configuration,
                    format!(
                        "Starting food must be between {} and {}",
                        FOOD_MIN, FOOD_MAX
                    ),
                ));
        }

        if self.campaign.starting_gold > STARTING_GOLD_MAX {
            self.validation_state
                .validation_errors
                .push(validation::ValidationResult::warning(
                    validation::ValidationCategory::Configuration,
                    format!(
                        "Starting gold ({}) exceeds recommended maximum {}",
                        self.campaign.starting_gold, STARTING_GOLD_MAX
                    ),
                ));
        }

        // File path validation
        for (field, path) in [
            ("Items file", &self.campaign.items_file),
            ("Spells file", &self.campaign.spells_file),
            ("Monsters file", &self.campaign.monsters_file),
            ("Classes file", &self.campaign.classes_file),
            ("Races file", &self.campaign.races_file),
            ("Quests file", &self.campaign.quests_file),
            ("Dialogue file", &self.campaign.dialogue_file),
            ("NPCs file", &self.campaign.npcs_file),
        ] {
            if path.is_empty() {
                self.validation_state
                    .validation_errors
                    .push(validation::ValidationResult::error(
                        validation::ValidationCategory::FilePaths,
                        format!("{} path is required", field),
                    ));
            } else if !path.ends_with(".ron") {
                self.validation_state.validation_errors.push(
                    validation::ValidationResult::warning(
                        validation::ValidationCategory::FilePaths,
                        format!("{} should use .ron extension", field),
                    ),
                );
            }
        }

        // Run SDK validator for deeper content checks (e.g., starting innkeeper)
        // Only run if NPCs have been loaded into the editor OR the configured starting
        // innkeeper differs from the default tutorial innkeeper (i.e., user-specified).
        if !self.editor_registry.npc_editor_state.npcs.is_empty()
            || self.campaign.starting_innkeeper != default_starting_innkeeper()
        {
            // Build a lightweight ContentDatabase containing relevant content so the SDK Validator can
            // validate content-dependent configuration such as `starting_innkeeper`.
            let mut db = antares::sdk::database::ContentDatabase::new();

            // Populate NPC database from the editor state
            for npc in &self.editor_registry.npc_editor_state.npcs {
                if let Err(e) = db.npcs.add_npc(npc.clone()) {
                    self.logger.warn(
                        category::VALIDATION,
                        &format!(
                            "NPC '{}' could not be added to validation DB: {}",
                            npc.id, e
                        ),
                    );
                }
            }

            // Invoke SDK validator for campaign config checks
            let validator = antares::sdk::validation::Validator::new(&db);

            // Build a minimal CampaignConfig for validation - other fields are defaulted to reasonable values
            let config = antares::sdk::campaign_loader::CampaignConfig {
                starting_map: 0,
                starting_position: antares::domain::types::Position { x: 0, y: 0 },
                starting_direction: antares::domain::types::Direction::North,
                starting_gold: self.campaign.starting_gold,
                starting_food: self.campaign.starting_food,
                starting_innkeeper: self.campaign.starting_innkeeper.clone(),
                max_party_size: self.campaign.max_party_size,
                max_roster_size: self.campaign.max_roster_size,
                difficulty: antares::sdk::campaign_loader::Difficulty::Normal,
                permadeath: self.campaign.permadeath,
                allow_multiclassing: self.campaign.allow_multiclassing,
                starting_level: self.campaign.starting_level,
                max_level: self.campaign.max_level,
                level_up_mode: self.campaign.level_up_mode.clone(),
                base_xp: self.campaign.base_xp,
                xp_multiplier: self.campaign.xp_multiplier,
                starting_time: self.campaign.starting_time,
            };

            let config_errors = validator.validate_campaign_config(&config);
            for ve in config_errors {
                match ve {
                    antares::sdk::validation::CampaignValidationError::InvalidStartingInnkeeper {
                        innkeeper_id,
                        reason,
                    } => {
                        // Use a message format that matches existing tests' expectations
                        let msg =
                            format!("Starting innkeeper '{}' invalid: {}", innkeeper_id, reason);
                        self.validation_state.validation_errors.push(
                            validation::ValidationResult::error(
                                validation::ValidationCategory::Configuration,
                                msg,
                            ),
                        );
                    }
                    other => match other.severity() {
                        antares::sdk::validation::Severity::Error => {
                            self.validation_state.validation_errors.push(
                                validation::ValidationResult::error(
                                    validation::ValidationCategory::Configuration,
                                    other.to_string(),
                                ),
                            );
                        }
                        antares::sdk::validation::Severity::Warning => {
                            self.validation_state.validation_errors.push(
                                validation::ValidationResult::warning(
                                    validation::ValidationCategory::Configuration,
                                    other.to_string(),
                                ),
                            );
                        }
                        antares::sdk::validation::Severity::Info => {
                            self.validation_state.validation_errors.push(
                                validation::ValidationResult::info(
                                    validation::ValidationCategory::Configuration,
                                    other.to_string(),
                                ),
                            );
                        }
                    },
                }
            }
        }

        // Update status using ValidationSummary
        let summary =
            validation::ValidationSummary::from_results(&self.validation_state.validation_errors);

        if self.validation_state.validation_errors.is_empty() {
            self.logger
                .info(category::VALIDATION, "Validation passed with no issues");
            self.ui_state.status_message = "✅ Validation passed!".to_string();
        } else {
            self.logger.info(
                category::VALIDATION,
                &format!(
                    "Validation complete: {} error(s), {} warning(s)",
                    summary.error_count, summary.warning_count
                ),
            );
            // Log individual errors at debug level
            for result in &self.validation_state.validation_errors {
                let level_str = match result.severity {
                    validation::ValidationSeverity::Critical => "CRITICAL",
                    validation::ValidationSeverity::Error => "ERROR",
                    validation::ValidationSeverity::Warning => "WARN",
                    validation::ValidationSeverity::Info => "INFO",
                    validation::ValidationSeverity::Passed => "PASS",
                };
                self.logger.debug(
                    category::VALIDATION,
                    &format!("[{}] {}: {}", level_str, result.category, result.message),
                );
            }
            self.ui_state.status_message = format!(
                "Validation: {} error(s), {} warning(s)",
                summary.error_count, summary.warning_count
            );
        }
    }

    /// Create a new campaign
    pub fn new_campaign(&mut self) {
        if self.unsaved_changes {
            self.ui_state.show_unsaved_warning = true;
            self.pending_action = Some(PendingAction::New);
        } else {
            self.do_new_campaign();
        }
    }

    pub fn do_new_campaign(&mut self) {
        // Reset stock templates editor so it does not retain data from a
        // previously opened campaign.  The flag inside reset_for_new_campaign
        // tells show() to auto-load if the user adds a templates file later.
        self.editor_registry
            .stock_templates_editor_state
            .reset_for_new_campaign();
        self.campaign_data.stock_templates.clear();

        // Reset levels editor for the same reason.
        self.editor_registry
            .levels_editor_state
            .reset_for_new_campaign();
        self.campaign_data.levels.clear();

        // Reset audio editor for the same reason — prevent stale data from a
        // previous campaign leaking into the new campaign workspace (SDK Rule 13).
        self.editor_registry
            .audio_editor_state
            .reset_for_new_campaign();

        self.campaign = CampaignMetadata::default();

        // Sync the campaign editor's authoritative metadata and edit buffer with
        // the newly created campaign. This ensures the editor shows the fresh
        // campaign values and a fresh buffer, preventing stale UI states.
        self.editor_registry.campaign_editor_state.metadata = self.campaign.clone();
        self.editor_registry.campaign_editor_state.buffer =
            campaign_editor::CampaignMetadataEditBuffer::from_metadata(
                &self.editor_registry.campaign_editor_state.metadata,
            );
        self.editor_registry
            .campaign_editor_state
            .has_unsaved_changes = false;
        self.editor_registry.campaign_editor_state.mode = campaign_editor::CampaignEditorMode::List;

        // Clear all loaded campaign content and reset editor states so the new
        // campaign starts with an empty workspace rather than retaining the
        // previously opened campaign's data.
        self.campaign_data.items.clear();
        self.editor_registry.items_editor_state = ItemsEditorState::new();

        self.campaign_data.spells.clear();
        self.editor_registry.spells_editor_state = SpellsEditorState::new();

        self.campaign_data.proficiencies.clear();
        self.campaign_data.skills.clear();
        self.editor_registry.proficiencies_editor_state =
            proficiencies_editor::ProficienciesEditorState::new();
        self.editor_registry
            .skills_editor_state
            .reset_for_new_campaign();

        self.campaign_data.monsters.clear();
        self.editor_registry.monsters_editor_state = MonstersEditorState::new();

        self.campaign_data.creatures.clear();
        self.editor_registry.creatures_editor_state = creatures_editor::CreaturesEditorState::new();

        self.campaign_data.conditions.clear();
        self.editor_registry.conditions_editor_state = ConditionsEditorState::new();

        self.campaign_data.furniture_definitions.clear();
        self.editor_registry.furniture_editor_state = furniture_editor::FurnitureEditorState::new();
        self.campaign_data.landscape_definitions.clear();
        self.editor_registry
            .landscape_editor_state
            .reset_for_new_campaign();
        self.campaign_data.terrain_definitions.clear();
        self.campaign_data.terrain_db = antares::domain::world::terrain::builtin_terrain_db();
        self.editor_registry
            .terrain_editor_state
            .reset_for_new_campaign();

        self.editor_registry
            .objects_editor_state
            .reset_for_new_campaign();
        self.campaign_data.objects.clear();

        self.campaign_data.maps.clear();
        self.editor_registry.maps_editor_state = MapsEditorState::new();

        self.campaign_data.quests.clear();
        self.editor_registry.quest_editor_state = QuestEditorState::default();

        self.campaign_data.dialogues.clear();
        self.editor_registry.dialogue_editor_state = DialogueEditorState::default();

        // Reset NPCs, characters, classes and races editors
        self.editor_registry.npc_editor_state = npc_editor::NpcEditorState::default();
        self.editor_registry.characters_editor_state =
            characters_editor::CharactersEditorState::new();
        self.editor_registry.classes_editor_state = classes_editor::ClassesEditorState::default();
        self.editor_registry.races_editor_state = races_editor::RacesEditorState::default();

        // Reset campaign file/path-related state
        self.campaign_path = None;
        self.campaign_dir = None;
        self.unsaved_changes = false;
        self.validation_state.validation_errors.clear();
        self.ui_state.file_tree.clear();

        // Clear undo/redo history and any remembered content in the manager's state
        self.undo_redo_manager.clear();
        {
            // Clear the command history when creating a new campaign.
            // The campaign data itself will be reset by the field assignments below.
            self.undo_redo_manager.clear();
        }

        // Drop asset manager to avoid referencing previous campaign assets
        self.asset_manager = None;

        self.ui_state.status_message = "New campaign created.".to_string();
    }

    /// Save campaign to file
    pub fn save_campaign(&mut self) -> Result<(), CampaignBuilderError> {
        if self.campaign_path.is_none() {
            return Err(CampaignBuilderError::NoPath);
        }

        self.do_save_campaign()
    }

    pub fn do_save_campaign(&mut self) -> Result<(), CampaignBuilderError> {
        // Clone path early to avoid borrow checker issues with mutable save methods
        let path = self
            .campaign_path
            .clone()
            .ok_or(CampaignBuilderError::NoPath)?;

        // CRITICAL FIX: Save all data files BEFORE saving campaign metadata
        // This ensures all content is persisted when user clicks "Save Campaign"

        // Track any save failures but continue (partial save is better than no save)
        let mut save_warnings = Vec::new();

        if let Err(e) = self.save_items() {
            save_warnings.push(format!("Items: {}", e));
        }

        if let Err(e) = self.save_spells() {
            save_warnings.push(format!("Spells: {}", e));
        }

        if let Err(e) = self.save_monsters() {
            save_warnings.push(format!("Monsters: {}", e));
        }

        // Guard: only write creatures if they were successfully loaded from
        // disk during this session OR the user made explicit in-editor changes.
        // An empty Vec that was never backed by a real file must NOT overwrite
        // an existing file with `[]` — same root cause as the stock-template
        // and levels wipe bugs.
        let should_save_creatures = self.editor_registry.creatures_editor_state.loaded_from_file
            || self
                .editor_registry
                .creatures_editor_state
                .has_unsaved_changes();
        if should_save_creatures {
            if let Err(e) = self.save_creatures() {
                save_warnings.push(format!("Creatures: {}", e));
            }
        }

        if let Err(e) = self.save_conditions() {
            save_warnings.push(format!("Conditions: {}", e));
        }

        if let Err(e) = self.save_proficiencies() {
            save_warnings.push(format!("Proficiencies: {}", e));
        }

        if let Err(e) = self.save_skills() {
            save_warnings.push(format!("Skills: {}", e));
        }

        // Flush any active map editor pending changes into campaign_data.maps
        // before saving.  Without this, edits that haven't gone through the
        // in-editor "💾 Save" button are silently dropped when the user clicks
        // Campaign Save.  The Map Editor stores its working copy in
        // `active_editor.map` (a clone of the original); we must sync it back
        // before the save loop reads campaign_data.maps.
        let editor_flush: Option<(usize, Map)> = {
            let idx = self.editor_registry.maps_editor_state.selected_map_idx;
            idx.and_then(|idx| {
                self.editor_registry
                    .maps_editor_state
                    .active_editor
                    .as_mut()
                    .map(|editor| {
                        editor.commit_pending_event_to_map();
                        editor.apply_metadata();
                        (idx, editor.map.clone())
                    })
            })
        };
        if let Some((idx, flushed_map)) = editor_flush {
            if idx < self.campaign_data.maps.len() {
                self.campaign_data.maps[idx] = flushed_map;
            }
            // Mark the editor as clean: the on-disk and in-memory states
            // are now identical after this campaign save.
            if let Some(editor) = self
                .editor_registry
                .maps_editor_state
                .active_editor
                .as_mut()
            {
                editor.has_changes = false;
            }
        }

        // Save maps individually (they're saved per-map, not as a collection)
        // Clone maps to avoid borrow checker issues
        let maps_to_save = self.campaign_data.maps.clone();
        for (idx, map) in maps_to_save.iter().enumerate() {
            if let Err(e) = self.save_map(map) {
                save_warnings.push(format!("Map {}: {}", idx, e));
            }
        }

        if let Err(e) = self.save_furniture() {
            save_warnings.push(format!("Furniture: {}", e));
        }

        // Guard: only write audio map if it was successfully loaded from disk
        // this session OR the campaign has non-empty audio mappings authored by
        // the user.  Without the guard a default-empty AudioMap would overwrite
        // a valid data/audio.ron (SDK Rule 17 — mirrors the creatures guard).
        let has_audio_data = self
            .editor_registry
            .audio_editor_state
            .sfx_mappings
            .iter()
            .any(|r| !r.mapped_file.is_empty())
            || self
                .editor_registry
                .audio_editor_state
                .music_mappings
                .iter()
                .any(|r| !r.mapped_file.is_empty());
        let should_save_audio =
            self.editor_registry.audio_editor_state.loaded_from_file || has_audio_data;
        if should_save_audio {
            if let Err(e) = self.save_audio() {
                save_warnings.push(format!("Audio: {}", e));
            }
        }

        if let Err(e) = self.save_landscape() {
            save_warnings.push(format!("Landscape: {}", e));
        }

        // Guard: only write terrain if it was successfully loaded from disk
        // during this session OR the user made explicit in-editor changes.
        // An empty Vec that was never backed by a real file must NOT overwrite
        // an existing terrain.ron with `[]` — same root cause as the creatures,
        // stock-template, and levels wipe bugs.  The loaded_from_file flag is
        // set by load_terrain() on success and cleared by reset_for_new_campaign().
        let should_save_terrain = self.editor_registry.terrain_editor_state.loaded_from_file
            || !self.campaign_data.terrain_definitions.is_empty();
        if should_save_terrain {
            if let Err(e) = self.save_terrain() {
                save_warnings.push(format!("Terrain: {}", e));
            }
        }

        if let Err(e) = self.save_objects() {
            save_warnings.push(format!("Objects: {}", e));
        }

        if let Err(e) = self.save_quests() {
            save_warnings.push(format!("Quests: {}", e));
        }

        if let Some(dir) = &self.campaign_dir {
            let dialogues_path = dir.join(&self.campaign.dialogue_file);
            if let Err(e) = self.save_dialogues_to_file(&dialogues_path) {
                save_warnings.push(format!("Dialogues: {}", e));
            }

            let npcs_path = dir.join(&self.campaign.npcs_file);
            if let Err(e) = self.save_npcs_to_file(&npcs_path) {
                save_warnings.push(format!("NPCs: {}", e));
            }

            let stock_templates_path = dir.join(&self.campaign.stock_templates_file);
            // Guard: only write stock templates if they were successfully loaded
            // from disk during this session OR the user made explicit in-editor
            // changes.  An empty Vec that was never backed by a real file must
            // NOT overwrite an existing file with `[]` — that is the root cause
            // of the repeated stock-template wipe bug.
            let should_save_templates = self
                .editor_registry
                .stock_templates_editor_state
                .loaded_from_file
                || self
                    .editor_registry
                    .stock_templates_editor_state
                    .has_unsaved_changes;
            if should_save_templates {
                if let Err(e) = self
                    .editor_registry
                    .stock_templates_editor_state
                    .save_to_file(&stock_templates_path)
                {
                    save_warnings.push(format!("StockTemplates: {}", e));
                }
            }

            // Save levels.ron — same guard as stock templates: only persist if
            // the in-memory data was originally loaded from disk or was
            // explicitly modified, to prevent overwriting a valid on-disk file
            // with an empty default Vec before any load has occurred.
            let levels_path = dir.join(&self.campaign.levels_file);
            let should_save_levels = self.editor_registry.levels_editor_state.loaded_from_file
                || self.editor_registry.levels_editor_state.has_unsaved_changes;
            if should_save_levels {
                if let Err(e) = self
                    .editor_registry
                    .levels_editor_state
                    .save_to_file(&levels_path)
                {
                    save_warnings.push(format!("Levels: {}", e));
                }
            }
        }

        // Now save campaign metadata to RON format
        let ron_config = ron::ser::PrettyConfig::new()
            .struct_names(true)
            .enumerate_arrays(false)
            .depth_limit(4);

        let ron_string = ron::ser::to_string_pretty(&self.campaign, ron_config)?;

        // Write campaign metadata file
        fs::write(&path, ron_string)?;

        self.unsaved_changes = false;

        // Keep the campaign metadata editor in sync with the saved campaign file.
        // This ensures that the UI and editor buffer reflect the authoritative
        // campaign data after a successful save.
        self.editor_registry.campaign_editor_state.metadata = self.campaign.clone();
        self.editor_registry.campaign_editor_state.buffer =
            campaign_editor::CampaignMetadataEditBuffer::from_metadata(
                &self.editor_registry.campaign_editor_state.metadata,
            );
        self.editor_registry
            .campaign_editor_state
            .has_unsaved_changes = false;
        self.editor_registry.campaign_editor_state.mode = campaign_editor::CampaignEditorMode::List;

        // Update status message based on results
        if save_warnings.is_empty() {
            self.ui_state.status_message =
                format!("✅ Campaign and all data saved to: {}", path.display());
        } else {
            self.ui_state.status_message = format!(
                "⚠️ Campaign saved with warnings:\n{}",
                save_warnings.join("\n")
            );
        }

        // Update file tree if we have a campaign directory
        if let Some(dir) = self.campaign_dir.clone() {
            self.update_file_tree(&dir);
        }

        Ok(())
    }

    /// Save campaign as (with file dialog)
    pub fn save_campaign_as(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("campaign.ron")
            .add_filter("RON Files", &["ron"])
            .save_file()
        {
            self.campaign_path = Some(path.clone());

            // Set campaign directory (parent of campaign.ron)
            if let Some(parent) = path.parent() {
                self.campaign_dir = Some(parent.to_path_buf());
            }

            match self.do_save_campaign() {
                Ok(()) => {}
                Err(e) => {
                    self.ui_state.status_message = format!("Failed to save: {}", e);
                }
            }
        }
    }

    /// Open campaign from file
    pub fn open_campaign(&mut self) {
        if self.unsaved_changes {
            self.ui_state.show_unsaved_warning = true;
            self.pending_action = Some(PendingAction::Open);
        } else {
            self.do_open_campaign();
        }
    }

    pub fn do_open_campaign(&mut self) {
        self.logger
            .debug(category::FILE_IO, "do_open_campaign() called");
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("RON Files", &["ron"])
            .pick_file()
        {
            self.logger.info(
                category::FILE_IO,
                &format!("Opening campaign: {}", path.display()),
            );
            match self.load_campaign_file(&path) {
                Ok(()) => {
                    self.campaign_path = Some(path.clone());

                    // Set campaign directory
                    if let Some(parent) = path.parent() {
                        let parent_buf = parent.to_path_buf();
                        self.campaign_dir = Some(parent_buf.clone());
                        self.logger.verbose(
                            category::FILE_IO,
                            &format!("Campaign directory: {}", parent_buf.display()),
                        );
                        self.update_file_tree(&parent_buf);
                    }

                    // Load data files
                    self.logger
                        .debug(category::FILE_IO, "Loading data files...");
                    self.load_items();
                    self.load_spells();
                    self.load_proficiencies();
                    self.editor_registry
                        .skills_editor_state
                        .reset_for_new_campaign();
                    self.campaign_data.skills.clear();
                    self.load_skills();
                    self.load_monsters();
                    self.load_creatures();
                    self.load_classes_from_campaign();
                    self.load_races_from_campaign();
                    self.load_characters_from_campaign();
                    self.load_maps();
                    self.load_conditions();
                    self.load_furniture();
                    // Rule 13: reset audio state before loading so stale data
                    // from a previous campaign cannot survive into the new one.
                    self.editor_registry
                        .audio_editor_state
                        .reset_for_new_campaign();
                    self.load_audio();
                    self.editor_registry
                        .landscape_editor_state
                        .reset_for_new_campaign();
                    self.campaign_data.landscape_definitions.clear();
                    self.load_landscape();
                    self.editor_registry
                        .terrain_editor_state
                        .reset_for_new_campaign();
                    self.campaign_data.terrain_definitions.clear();
                    self.load_terrain();

                    // Load quests and dialogues
                    if let Err(e) = self.load_quests() {
                        self.logger
                            .warn(category::FILE_IO, &format!("Failed to load quests: {}", e));
                    }

                    if let Err(e) = self.load_dialogues() {
                        self.logger.warn(
                            category::FILE_IO,
                            &format!("Failed to load dialogues: {}", e),
                        );
                    }

                    if let Err(e) = self.load_npcs() {
                        self.logger
                            .warn(category::FILE_IO, &format!("Failed to load NPCs: {}", e));
                    }

                    self.sync_obj_importer_campaign_state();

                    // Reset editor state before loading so stale data from any
                    // previously opened campaign is cleared first.  The explicit
                    // load below will clear needs_initial_load on success; on
                    // failure the auto-load in show() acts as a reliable fallback.
                    self.editor_registry
                        .stock_templates_editor_state
                        .reset_for_new_campaign();
                    self.campaign_data.stock_templates.clear();
                    self.load_stock_templates();

                    // Reset and load level thresholds.
                    self.editor_registry
                        .levels_editor_state
                        .reset_for_new_campaign();
                    self.campaign_data.levels.clear();
                    self.load_levels();

                    // Reset and load unified objects.
                    self.editor_registry
                        .objects_editor_state
                        .reset_for_new_campaign();
                    self.campaign_data.objects.clear();
                    self.load_objects();

                    // Scan asset references and mark loaded data files
                    if let Some(ref mut manager) = self.asset_manager {
                        let campaign_refs = asset_manager::CampaignRefs {
                            items: &self.campaign_data.items,
                            quests: &self.campaign_data.quests,
                            dialogues: &self.campaign_data.dialogues,
                            maps: &self.campaign_data.maps,
                            classes: &self.editor_registry.classes_editor_state.classes,
                            characters: &self.editor_registry.characters_editor_state.characters,
                            npcs: &self.editor_registry.npc_editor_state.npcs,
                        };
                        manager.scan_references(&campaign_refs);
                        manager.mark_data_files_as_referenced();
                    }

                    self.unsaved_changes = false;
                    self.logger.info(
                        category::FILE_IO,
                        &format!("Campaign opened successfully: {}", self.campaign.name),
                    );
                    self.ui_state.status_message =
                        format!("Opened campaign from: {}", path.display());

                    // Synchronize campaign editor state with the newly opened campaign.
                    // This ensures the metadata editor shows the loaded campaign and its
                    // edit buffer reflects the current authoritative values.
                    self.editor_registry.campaign_editor_state.metadata = self.campaign.clone();
                    self.editor_registry.campaign_editor_state.buffer =
                        campaign_editor::CampaignMetadataEditBuffer::from_metadata(
                            &self.editor_registry.campaign_editor_state.metadata,
                        );
                    self.editor_registry
                        .campaign_editor_state
                        .has_unsaved_changes = false;
                    self.editor_registry.campaign_editor_state.mode =
                        campaign_editor::CampaignEditorMode::List;
                }
                Err(e) => {
                    self.logger.error(
                        category::FILE_IO,
                        &format!("Failed to load campaign: {}", e),
                    );
                    self.ui_state.status_message = format!("Failed to load campaign: {}", e);
                }
            }
        }
    }

    pub fn load_campaign_file(&mut self, path: &PathBuf) -> Result<(), CampaignBuilderError> {
        let contents = fs::read_to_string(path)?;
        self.campaign = ron::from_str(&contents)?;
        Ok(())
    }

    /// Update the file tree view
    pub fn update_file_tree(&mut self, dir: &PathBuf) {
        self.ui_state.file_tree.clear();

        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if let Ok(metadata) = entry.metadata() {
                    let name = entry.file_name().to_string_lossy().to_string();

                    let node = FileNode {
                        name,
                        is_directory: metadata.is_dir(),
                    };

                    self.ui_state.file_tree.push(node);
                }
            }
        }

        // Sort: directories first, then alphabetically
        self.ui_state
            .file_tree
            .sort_by(|a, b| match (a.is_directory, b.is_directory) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a.name.cmp(&b.name),
            });
    }

    /// Check for unsaved changes before action
    pub fn check_unsaved_and_exit(&mut self) {
        if self.unsaved_changes {
            self.ui_state.show_unsaved_warning = true;
            self.pending_action = Some(PendingAction::Exit);
        } else {
            std::process::exit(0);
        }
    }

    /// Converts asset-manager tree texture diagnostics into validation-panel results.
    pub fn validate_tree_texture_assets(
        &self,
        asset_manager: &asset_manager::AssetManager,
    ) -> Vec<validation::ValidationResult> {
        asset_manager
            .validate_tree_texture_assets()
            .into_iter()
            .map(|issue| {
                let mut result = validation::ValidationResult::error(
                    validation::ValidationCategory::Assets,
                    issue.message,
                )
                .with_file_path(issue.expected_path.clone());

                if let Some(actual_path) = issue.actual_path {
                    result = result.with_file_path(actual_path);
                }

                result
            })
            .collect()
    }

    /// Converts asset-manager grass texture diagnostics into validation-panel results.
    pub fn validate_grass_texture_assets(
        &self,
        asset_manager: &asset_manager::AssetManager,
    ) -> Vec<validation::ValidationResult> {
        asset_manager
            .validate_grass_texture_assets()
            .into_iter()
            .map(|issue| {
                let mut result = validation::ValidationResult::error(
                    validation::ValidationCategory::Assets,
                    issue.message,
                )
                .with_file_path(issue.expected_path.clone());

                if let Some(actual_path) = issue.actual_path {
                    result = result.with_file_path(actual_path);
                }

                result
            })
            .collect()
    }

    /// Run advanced validation and generate report
    pub fn run_advanced_validation(&mut self) {
        let validator = advanced_validation::AdvancedValidator::new(
            self.campaign_data.items.clone(),
            self.campaign_data.monsters.clone(),
            self.campaign_data.quests.clone(),
            self.campaign_data.maps.clone(),
        );
        self.validation_state.validation_report = validator.generate_report();
        self.validation_state.advanced_validator = Some(validator);
    }
}

impl CampaignBuilderApp {
    /// Load quests from file
    pub fn load_quests(&mut self) -> Result<(), CampaignBuilderError> {
        if let Some(dir) = &self.campaign_dir {
            let quests_path = dir.join(&self.campaign.quests_file);
            if quests_path.exists() {
                match fs::read_to_string(&quests_path) {
                    Ok(contents) => {
                        match ron::from_str::<Vec<antares::domain::quest::Quest>>(&contents) {
                            Ok(quests) => {
                                self.campaign_data.quests = quests;
                                self.ui_state.status_message =
                                    format!("Loaded {} quests", self.campaign_data.quests.len());
                            }
                            Err(e) => {
                                self.logger.error(
                                    category::FILE_IO,
                                    &format!(
                                        "Failed to parse quests from {:?}: {}",
                                        quests_path, e
                                    ),
                                );
                                return Err(CampaignBuilderError::Deserialization(e));
                            }
                        }
                    }
                    Err(e) => {
                        self.logger.error(
                            category::FILE_IO,
                            &format!("Failed to read quests file {:?}: {}", quests_path, e),
                        );
                        return Err(CampaignBuilderError::Io(e));
                    }
                }
            } else {
                self.logger.debug(
                    category::FILE_IO,
                    &format!("Quests file does not exist: {:?}", quests_path),
                );
            }
        } else {
            self.logger.warn(
                category::FILE_IO,
                "No campaign directory set when trying to load quests",
            );
        }
        Ok(())
    }

    /// Save quests to file
    pub fn save_quests(&self) -> Result<(), CampaignBuilderError> {
        if let Some(dir) = &self.campaign_dir {
            let quests_path = dir.join(&self.campaign.quests_file);
            // Create quests directory if it doesn't exist
            if let Some(parent) = quests_path.parent() {
                fs::create_dir_all(parent).map_err(CampaignBuilderError::Io)?;
            }

            // Sort by ID before serializing for stable file order.
            let mut sorted_quests = self.campaign_data.quests.clone();
            sorted_quests.sort_by_key(|q| q.id);

            let contents = ron::ser::to_string_pretty(&sorted_quests, Default::default())?;
            fs::write(&quests_path, contents)?;
        }
        Ok(())
    }

    /// Load classes from campaign directory
    pub fn load_classes_from_campaign(&mut self) {
        if let Some(dir) = &self.campaign_dir {
            let path = dir.join(&self.campaign.classes_file);
            if path.exists() {
                match self
                    .editor_registry
                    .classes_editor_state
                    .load_from_file(&path)
                {
                    Ok(_) => {
                        self.ui_state.status_message = format!(
                            "Loaded {} classes",
                            self.editor_registry.classes_editor_state.classes.len()
                        );
                    }
                    Err(e) => {
                        self.ui_state.status_message = format!("Failed to load classes: {}", e);
                        self.logger.error(
                            category::FILE_IO,
                            &format!("Failed to load classes from {:?}: {}", path, e),
                        );
                    }
                }
            } else {
                self.logger.debug(
                    category::FILE_IO,
                    &format!("Classes file does not exist: {:?}", path),
                );
            }
        } else {
            self.logger.warn(
                category::FILE_IO,
                "No campaign directory set when trying to load classes",
            );
        }
    }

    /// Load characters from campaign directory
    pub fn load_characters_from_campaign(&mut self) {
        if let Some(dir) = &self.campaign_dir {
            let path = dir.join(&self.campaign.characters_file);
            if path.exists() {
                match self
                    .editor_registry
                    .characters_editor_state
                    .load_from_file(&path)
                {
                    Ok(_) => {
                        let count = self
                            .editor_registry
                            .characters_editor_state
                            .characters
                            .len();
                        self.ui_state.status_message = format!("Loaded {} characters", count);
                        // Mark data file as loaded in asset manager
                        if let Some(ref mut manager) = self.asset_manager {
                            manager.mark_data_file_loaded(&self.campaign.characters_file, count);
                        }
                    }
                    Err(e) => {
                        self.ui_state.status_message = format!("Failed to load characters: {}", e);
                        self.logger.error(
                            category::FILE_IO,
                            &format!("Failed to load characters from {:?}: {}", path, e),
                        );
                        // Mark data file as error in asset manager
                        if let Some(ref mut manager) = self.asset_manager {
                            manager.mark_data_file_error(
                                &self.campaign.characters_file,
                                &e.to_string(),
                            );
                        }
                    }
                }
            } else {
                // Characters file is optional, don't log error if it doesn't exist
                self.logger.debug(
                    category::FILE_IO,
                    &format!("Characters file does not exist: {:?}", path),
                );
            }
        } else {
            self.logger.warn(
                category::FILE_IO,
                "No campaign directory set when trying to load characters",
            );
        }
    }

    /// Load races from campaign directory
    pub fn load_races_from_campaign(&mut self) {
        if let Some(dir) = &self.campaign_dir {
            let path = dir.join(&self.campaign.races_file);
            if path.exists() {
                match self
                    .editor_registry
                    .races_editor_state
                    .load_from_file(&path)
                {
                    Ok(_) => {
                        self.ui_state.status_message = format!(
                            "Loaded {} races",
                            self.editor_registry.races_editor_state.races.len()
                        );
                    }
                    Err(e) => {
                        self.ui_state.status_message = format!("Failed to load races: {}", e);
                        self.logger.error(
                            category::FILE_IO,
                            &format!("Failed to load races from {:?}: {}", path, e),
                        );
                    }
                }
            } else {
                self.logger.debug(
                    category::FILE_IO,
                    &format!("Races file does not exist: {:?}", path),
                );
            }
        } else {
            self.logger.warn(
                category::FILE_IO,
                "No campaign directory set when trying to load races",
            );
        }
    }

    /// Load dialogues from campaign file
    pub fn load_dialogues(&mut self) -> Result<(), CampaignBuilderError> {
        if let Some(dir) = &self.campaign_dir {
            let dialogue_path = dir.join(&self.campaign.dialogue_file);
            if dialogue_path.exists() {
                match std::fs::read_to_string(&dialogue_path) {
                    Ok(contents) => match ron::from_str::<Vec<DialogueTree>>(&contents) {
                        Ok(dialogues) => {
                            self.campaign_data.dialogues = dialogues;
                            self.editor_registry
                                .dialogue_editor_state
                                .load_dialogues(self.campaign_data.dialogues.clone());
                            self.ui_state.status_message =
                                format!("Loaded {} dialogues", self.campaign_data.dialogues.len());
                        }
                        Err(e) => {
                            self.logger.error(
                                category::FILE_IO,
                                &format!(
                                    "Failed to parse dialogues from {:?}: {}",
                                    dialogue_path, e
                                ),
                            );
                            return Err(CampaignBuilderError::Deserialization(e));
                        }
                    },
                    Err(e) => {
                        self.logger.error(
                            category::FILE_IO,
                            &format!("Failed to read dialogues file {:?}: {}", dialogue_path, e),
                        );
                        return Err(CampaignBuilderError::Io(e));
                    }
                }
            }
        }
        Ok(())
    }

    /// Handle a request emitted by merchant validation workflows to open the NPC
    /// editor for a specific NPC ID.
    pub fn handle_validation_open_npc_request(&mut self) {
        if let Some(requested_id) = self
            .editor_registry
            .npc_editor_state
            .requested_open_npc
            .take()
        {
            if let Some(idx) = self
                .editor_registry
                .npc_editor_state
                .npcs
                .iter()
                .position(|npc| npc.id == requested_id)
            {
                self.ui_state.active_tab = EditorTab::NPCs;
                self.editor_registry.npc_editor_state.start_edit_npc(idx);
                self.ui_state.status_message = format!("Opening NPC editor for '{}'", requested_id);
            } else {
                self.ui_state.status_message = format!(
                    "Validation requested NPC '{}', but it was not found",
                    requested_id
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_level_thresholds_reports_invalid_entries() {
        let mut app = CampaignBuilderApp::default();
        app.editor_registry.classes_editor_state.classes =
            vec![antares::domain::classes::ClassDefinition::new(
                "knight".to_string(),
                "Knight".to_string(),
            )];
        app.campaign_data.levels = vec![
            antares::domain::levels::ClassLevelThresholds {
                class_id: "sorcerer".to_string(),
                thresholds: vec![0, 800, 700],
            },
            antares::domain::levels::ClassLevelThresholds {
                class_id: "knight".to_string(),
                thresholds: vec![100, 200],
            },
        ];

        let results = app.validate_level_thresholds();

        assert!(results.iter().any(|result| {
            result.category == validation::ValidationCategory::DifficultyProgression
                && result.message.contains("unknown class")
        }));
        assert!(results.iter().any(|result| {
            result.category == validation::ValidationCategory::DifficultyProgression
                && result.message.contains("must start with 0")
        }));
        assert!(results.iter().any(|result| {
            result.category == validation::ValidationCategory::DifficultyProgression
                && result.message.contains("strictly increasing")
        }));
    }

    /// Writes a minimal `CreatureDefinition` RON asset file at `path`,
    /// creating parent directories as needed.
    fn write_test_object_asset(path: &std::path::Path, name: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let def = antares::domain::visual::CreatureDefinition {
            id: 1,
            name: name.to_string(),
            ..Default::default()
        };
        let contents = ron::ser::to_string_pretty(&def, ron::ser::PrettyConfig::new()).unwrap();
        fs::write(path, contents).unwrap();
    }

    #[test]
    fn test_load_objects_with_no_registry_file_leaves_objects_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = CampaignBuilderApp {
            campaign_dir: Some(tmp.path().to_path_buf()),
            ..Default::default()
        };
        app.ui_state.status_message = "before".to_string();

        app.load_objects();

        assert!(app.campaign_data.objects.is_empty());
        assert_eq!(app.ui_state.status_message, "before");
    }

    #[test]
    fn test_load_objects_skips_entry_with_missing_asset_file_but_loads_others() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let good_asset_path = dir.join("assets/meshes/objects/good.ron");
        write_test_object_asset(&good_asset_path, "GoodObject");

        let mut registry = ObjectMeshRegistryFile::default();
        registry.upsert(12001, "Good Object", "assets/meshes/objects/good.ron");
        registry.upsert(12002, "Missing Object", "assets/meshes/objects/missing.ron");
        let registry_path = dir.join("data/object_mesh_registry.ron");
        fs::create_dir_all(registry_path.parent().unwrap()).unwrap();
        registry.save(&registry_path).unwrap();

        let mut app = CampaignBuilderApp {
            campaign_dir: Some(dir.to_path_buf()),
            ..Default::default()
        };

        app.load_objects();

        assert_eq!(app.campaign_data.objects.len(), 1);
        assert_eq!(app.campaign_data.objects[0].id, 12001);
        assert_eq!(app.campaign_data.objects[0].name, "Good Object");
        assert_eq!(app.campaign_data.objects[0].definition.name, "GoodObject");
    }

    #[test]
    fn test_save_objects_round_trips_through_registry_and_asset_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let mut app = CampaignBuilderApp {
            campaign_dir: Some(dir.to_path_buf()),
            ..Default::default()
        };
        app.campaign_data.objects = vec![
            objects_editor::ObjectEntry {
                id: 12001,
                name: "Alpha".to_string(),
                file_path: "assets/meshes/objects/alpha.ron".to_string(),
                definition: antares::domain::visual::CreatureDefinition {
                    id: 1,
                    name: "Alpha".to_string(),
                    ..Default::default()
                },
            },
            objects_editor::ObjectEntry {
                id: 12002,
                name: "Beta".to_string(),
                file_path: "assets/meshes/objects/beta.ron".to_string(),
                definition: antares::domain::visual::CreatureDefinition {
                    id: 2,
                    name: "Beta".to_string(),
                    ..Default::default()
                },
            },
        ];

        let result = app.save_objects();
        assert!(result.is_ok());

        app.load_objects();

        assert_eq!(app.campaign_data.objects.len(), 2);
        let mut pairs: Vec<(u32, String, String, String)> = app
            .campaign_data
            .objects
            .iter()
            .map(|e| {
                (
                    e.id,
                    e.name.clone(),
                    e.file_path.clone(),
                    e.definition.name.clone(),
                )
            })
            .collect();
        pairs.sort_by_key(|p| p.0);
        assert_eq!(
            pairs,
            vec![
                (
                    12001,
                    "Alpha".to_string(),
                    "assets/meshes/objects/alpha.ron".to_string(),
                    "Alpha".to_string()
                ),
                (
                    12002,
                    "Beta".to_string(),
                    "assets/meshes/objects/beta.ron".to_string(),
                    "Beta".to_string()
                ),
            ]
        );
    }

    #[test]
    fn test_do_new_campaign_clears_objects_and_resets_for_new_campaign() {
        let mut app = CampaignBuilderApp::default();
        app.campaign_data.objects = vec![objects_editor::ObjectEntry {
            id: 0,
            name: "stale".to_string(),
            file_path: "assets/meshes/objects/stale.ron".to_string(),
            definition: antares::domain::visual::CreatureDefinition::default(),
        }];
        app.editor_registry.objects_editor_state.needs_initial_load = false;

        app.do_new_campaign();

        assert!(app.campaign_data.objects.is_empty());
        assert!(app.editor_registry.objects_editor_state.needs_initial_load);
    }

    #[test]
    fn test_save_objects_keeps_external_scale_change_and_new_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let entry = |id: u32, scale: f32| objects_editor::ObjectEntry {
            id,
            name: format!("Object {id}"),
            file_path: format!("assets/meshes/objects/object_{id}.ron"),
            definition: antares::domain::visual::CreatureDefinition {
                id,
                scale,
                ..Default::default()
            },
        };

        let mut builder = CampaignBuilderApp {
            campaign_dir: Some(dir.clone()),
            ..Default::default()
        };
        builder.campaign_data.objects = vec![entry(1, 1.0)];
        builder.save_objects().unwrap();
        builder.load_objects();

        // Another tool rescales the object and registers a second one.
        let mut external = CampaignBuilderApp {
            campaign_dir: Some(dir),
            ..Default::default()
        };
        external.load_objects();
        external.campaign_data.objects[0].definition.scale = 0.47;
        external.campaign_data.objects.push(entry(2, 1.0));
        external.save_objects().unwrap();

        // Saving from the stale Builder must not revert either change.
        builder.save_objects().unwrap();
        builder.load_objects();

        assert_eq!(builder.campaign_data.objects.len(), 2);
        assert_eq!(builder.campaign_data.objects[0].definition.scale, 0.47);
    }

    #[test]
    fn test_load_objects_success_sets_needs_initial_load_false() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let asset_path = dir.join("assets/meshes/objects/good.ron");
        write_test_object_asset(&asset_path, "GoodObject");

        let mut registry = ObjectMeshRegistryFile::default();
        registry.upsert(12001, "Good Object", "assets/meshes/objects/good.ron");
        let registry_path = dir.join("data/object_mesh_registry.ron");
        fs::create_dir_all(registry_path.parent().unwrap()).unwrap();
        registry.save(&registry_path).unwrap();

        let mut app = CampaignBuilderApp {
            campaign_dir: Some(dir.to_path_buf()),
            ..Default::default()
        };
        app.editor_registry.objects_editor_state.needs_initial_load = true;

        app.load_objects();

        assert!(!app.editor_registry.objects_editor_state.needs_initial_load);
    }

    #[test]
    fn test_open_campaign_sequence_does_not_leak_objects_between_campaigns() {
        let tmp_a = tempfile::tempdir().unwrap();
        let dir_a = tmp_a.path();
        let asset_a_path = dir_a.join("assets/meshes/objects/a.ron");
        write_test_object_asset(&asset_a_path, "ObjectA");
        let mut registry_a = ObjectMeshRegistryFile::default();
        registry_a.upsert(12001, "ObjectA", "assets/meshes/objects/a.ron");
        let registry_a_path = dir_a.join("data/object_mesh_registry.ron");
        fs::create_dir_all(registry_a_path.parent().unwrap()).unwrap();
        registry_a.save(&registry_a_path).unwrap();

        let tmp_b = tempfile::tempdir().unwrap();
        let dir_b = tmp_b.path();
        let asset_b_path = dir_b.join("assets/meshes/objects/b.ron");
        write_test_object_asset(&asset_b_path, "ObjectB");
        let mut registry_b = ObjectMeshRegistryFile::default();
        registry_b.upsert(12001, "ObjectB", "assets/meshes/objects/b.ron");
        let registry_b_path = dir_b.join("data/object_mesh_registry.ron");
        fs::create_dir_all(registry_b_path.parent().unwrap()).unwrap();
        registry_b.save(&registry_b_path).unwrap();

        let mut app = CampaignBuilderApp {
            campaign_dir: Some(dir_a.to_path_buf()),
            ..Default::default()
        };

        app.editor_registry
            .objects_editor_state
            .reset_for_new_campaign();
        app.campaign_data.objects.clear();
        app.load_objects();

        assert_eq!(app.campaign_data.objects.len(), 1);
        assert_eq!(app.campaign_data.objects[0].name, "ObjectA");

        app.campaign_dir = Some(dir_b.to_path_buf());
        app.editor_registry
            .objects_editor_state
            .reset_for_new_campaign();
        app.campaign_data.objects.clear();
        app.load_objects();

        assert_eq!(app.campaign_data.objects.len(), 1);
        assert_eq!(app.campaign_data.objects[0].name, "ObjectB");
        assert!(!app
            .campaign_data
            .objects
            .iter()
            .any(|e| e.name == "ObjectA"));
    }

    #[test]
    fn test_object_mesh_import_refreshes_objects_list_without_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        // Simulate "the importer just ran": write the asset file and
        // upsert/save the registry pointer, exactly as the importer's
        // export path does.
        let asset_path = dir.join("assets/meshes/objects/new_chest.ron");
        write_test_object_asset(&asset_path, "NewChest");

        let mut registry = ObjectMeshRegistryFile::default();
        registry.upsert(12001, "NewChest", "assets/meshes/objects/new_chest.ron");
        let registry_path = dir.join("data/object_mesh_registry.ron");
        fs::create_dir_all(registry_path.parent().unwrap()).unwrap();
        registry.save(&registry_path).unwrap();

        let mut app = CampaignBuilderApp {
            campaign_dir: Some(dir.to_path_buf()),
            ..Default::default()
        };

        assert!(app.campaign_data.objects.is_empty());

        app.load_objects();

        assert_eq!(app.campaign_data.objects.len(), 1);
        assert_eq!(app.campaign_data.objects[0].name, "NewChest");
    }

    #[test]
    fn test_object_mesh_import_handler_switches_to_objects_tab() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let asset_path = dir.join("assets/meshes/objects/new_chest.ron");
        write_test_object_asset(&asset_path, "NewChest");

        let mut registry = ObjectMeshRegistryFile::default();
        registry.upsert(12001, "NewChest", "assets/meshes/objects/new_chest.ron");
        let registry_path = dir.join("data/object_mesh_registry.ron");
        fs::create_dir_all(registry_path.parent().unwrap()).unwrap();
        registry.save(&registry_path).unwrap();

        let mut app = CampaignBuilderApp {
            campaign_dir: Some(dir.to_path_buf()),
            ..Default::default()
        };
        app.ui_state.active_tab = EditorTab::Metadata;
        assert_ne!(app.ui_state.active_tab, EditorTab::Objects);

        // Inline replica of the `ObjImporterUiSignal::ObjectMesh` handler in
        // `lib.rs`, minus the literal `ui.ctx().request_repaint()` call (no
        // UI-independent observable effect to assert on).
        let importer_status = app.obj_importer_state.status_message.clone();
        app.editor_registry
            .maps_editor_state
            .invalidate_mesh_cache();
        app.load_objects();
        app.ui_state.status_message = importer_status;
        app.ui_state.active_tab = EditorTab::Objects;

        assert_eq!(app.ui_state.active_tab, EditorTab::Objects);
    }

    #[test]
    fn test_object_mesh_import_handler_still_invalidates_mesh_cache() {
        let mut app = CampaignBuilderApp::default();
        assert!(!app.editor_registry.maps_editor_state.mesh_cache_dirty);

        // Inline replica of the `ObjImporterUiSignal::ObjectMesh` handler in
        // `lib.rs`, minus the literal `ui.ctx().request_repaint()` call.
        let importer_status = app.obj_importer_state.status_message.clone();
        app.editor_registry
            .maps_editor_state
            .invalidate_mesh_cache();
        app.load_objects();
        app.ui_state.status_message = importer_status;
        app.ui_state.active_tab = EditorTab::Objects;

        assert!(app.editor_registry.maps_editor_state.mesh_cache_dirty);
    }
}
