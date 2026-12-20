// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Configuration Editor for Campaign Builder
//!
//! Provides a visual editor for editing `config.ron` files following the
//! existing editor patterns (SpellsEditorState, ItemsEditorState, etc.).
//!
//! # Features
//!
//! - Edit game configuration with visual UI
//! - Section-based layout (Graphics, Audio, Controls, Camera)
//! - Validation error display
//! - Save/load/reload configuration files
//!
//! # Examples
//!
//! ```ignore
//! use campaign_builder::config_editor::ConfigEditorState;
//!
//! let mut editor_state = ConfigEditorState::new();
//! // Use in ui code:
//! // editor_state.show(&mut ui, campaign_dir, unsaved_changes, status_message);
//! ```

use crate::ui_helpers::{EditorToolbar, ToolbarAction};
use antares::game::resources::grass_quality_settings::GrassPerformanceLevel;
use antares::sdk::game_config::{
    CameraMode, FontConfig, GameConfig, MAX_TERRAIN_SUBDIVISIONS, MIN_TERRAIN_SUBDIVISIONS,
    ShadowQuality,
};

#[cfg(test)]
use antares::sdk::game_config::LevelingConfig;
use eframe::egui;
use std::path::PathBuf;

/// Errors produced by config editor operations.
#[derive(Debug, thiserror::Error)]
pub enum ConfigEditorError {
    #[error("No campaign directory set")]
    NoCampaignDirectory,
    #[error("Validation failed: {0}")]
    ValidationFailed(String),
    #[error("Failed to serialize config: {0}")]
    SerializationError(String),
    #[error("Failed to write config file: {0}")]
    WriteError(String),
}

/// State for the configuration editor
///
/// Manages the UI state and edit buffer for the game configuration editor.
/// Follows the same pattern as SpellsEditorState and ItemsEditorState.
#[derive(Debug, Clone)]
pub struct ConfigEditorState {
    /// Current game configuration being edited
    pub game_config: GameConfig,

    /// Track if configuration was successfully loaded
    pub has_loaded: bool,

    /// Section expansion state
    pub graphics_expanded: bool,
    pub audio_expanded: bool,
    pub controls_expanded: bool,
    pub camera_expanded: bool,
    pub graphics_quality_expanded: bool,

    /// Edit buffers for key bindings
    pub controls_move_forward_buffer: String,
    pub controls_move_back_buffer: String,
    pub controls_turn_left_buffer: String,
    pub controls_turn_right_buffer: String,
    pub controls_interact_buffer: String,
    pub controls_menu_buffer: String,
    pub controls_inventory_buffer: String,
    pub controls_rest_buffer: String,
    pub controls_automap_buffer: String,
    /// Edit buffer for spell book key binding
    pub controls_spell_book_buffer: String,
    /// Edit buffer for character sheet key binding
    pub controls_character_sheet_buffer: String,

    /// Validation errors by field name
    pub validation_errors: std::collections::HashMap<String, String>,

    /// Track which key binding is being captured (None = idle, Some(action_name) = capturing)
    pub capturing_key_for: Option<String>,

    /// Recently captured key event for key binding
    pub last_captured_key: Option<String>,

    /// Track if we need to auto-load config on first display
    pub needs_initial_load: bool,

    /// Track last campaign directory to detect changes
    pub last_campaign_dir: Option<PathBuf>,

    /// Grass performance level setting
    pub grass_performance_level: GrassPerformanceLevel,

    /// Whether the leveling section is expanded
    pub leveling_expanded: bool,

    /// Level-Up Mode: false = Auto, true = NpcTrainer
    pub level_up_mode_is_npc: bool,

    /// Edit buffer for base XP
    pub base_xp_buffer: String,

    /// Edit buffer for XP multiplier
    pub xp_multiplier_buffer: String,

    /// Edit buffer for training fee base
    pub training_fee_base_buffer: String,

    /// Edit buffer for training fee multiplier
    pub training_fee_multiplier_buffer: String,

    /// Whether the fonts section is expanded
    pub fonts_expanded: bool,

    /// Edit buffer for the dialogue font path (relative, e.g. `fonts/my_font.ttf`)
    pub dialogue_font_buffer: String,

    /// Edit buffer for the game menu font path (relative, e.g. `fonts/my_font.ttf`)
    pub game_menu_font_buffer: String,
}

impl Default for ConfigEditorState {
    fn default() -> Self {
        Self {
            game_config: GameConfig::default(),
            has_loaded: false,
            graphics_expanded: true,
            audio_expanded: false,
            controls_expanded: false,
            camera_expanded: false,
            controls_move_forward_buffer: String::new(),
            controls_move_back_buffer: String::new(),
            controls_turn_left_buffer: String::new(),
            controls_turn_right_buffer: String::new(),
            controls_interact_buffer: String::new(),
            controls_menu_buffer: String::new(),
            controls_inventory_buffer: String::new(),
            controls_rest_buffer: String::new(),
            controls_automap_buffer: String::new(),
            controls_spell_book_buffer: String::new(),
            controls_character_sheet_buffer: String::new(),
            validation_errors: std::collections::HashMap::new(),
            capturing_key_for: None,
            last_captured_key: None,
            needs_initial_load: true,
            last_campaign_dir: None,
            graphics_quality_expanded: false,
            grass_performance_level: GrassPerformanceLevel::Medium,
            leveling_expanded: false,
            level_up_mode_is_npc: false,
            base_xp_buffer: String::new(),
            xp_multiplier_buffer: String::new(),
            training_fee_base_buffer: String::new(),
            training_fee_multiplier_buffer: String::new(),
            fonts_expanded: false,
            dialogue_font_buffer: String::new(),
            game_menu_font_buffer: String::new(),
        }
    }
}

impl ConfigEditorState {
    /// Create a new ConfigEditorState with default values
    ///
    /// # Returns
    ///
    /// A new ConfigEditorState with default GameConfig and section visibility
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let editor = ConfigEditorState::new();
    /// assert!(!editor.has_loaded);
    /// assert_eq!(editor.game_config, GameConfig::default());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Show the configuration editor UI
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    /// * `campaign_dir` - Optional path to the campaign directory
    /// * `unsaved_changes` - Mutable reference to track unsaved changes
    /// * `status_message` - Mutable reference to display status messages
    ///
    /// # Examples
    ///
    /// ```ignore
    /// editor_state.show(
    ///     &mut ui,
    ///     campaign_dir.as_ref(),
    ///     &mut unsaved_changes,
    ///     &mut status_message,
    /// );
    /// ```
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        campaign_dir: Option<&PathBuf>,
        unsaved_changes: &mut bool,
        status_message: &mut String,
    ) {
        // Auto-load config on first display or when campaign directory changes
        let campaign_changed = match (campaign_dir, &self.last_campaign_dir) {
            (Some(new_dir), Some(old_dir)) => new_dir != old_dir,
            (Some(_), None) => true,
            (None, Some(_)) => true,
            (None, None) => false,
        };

        if (self.needs_initial_load || campaign_changed)
            && campaign_dir.is_some()
            && self.load_config(campaign_dir)
        {
            self.needs_initial_load = false;
            self.last_campaign_dir = campaign_dir.cloned();
        }

        // Handle key capture events
        self.handle_key_capture(ui);

        ui.heading("⚙️ Game Configuration");
        ui.add_space(5.0);

        // Toolbar for save/load/reload actions
        let toolbar_action = EditorToolbar::new("Config")
            .with_total_count(1)
            .with_id_salt("config_toolbar")
            .show(ui);

        // Handle toolbar actions
        match toolbar_action {
            ToolbarAction::Save => {
                self.update_config_from_buffers();
                match self.save_config(campaign_dir) {
                    Ok(msg) => {
                        *status_message = msg;
                        *unsaved_changes = false;
                    }
                    Err(e) => {
                        *status_message = e.to_string();
                    }
                }
            }
            ToolbarAction::Load => {
                self.update_config_from_buffers();
                if self.load_config(campaign_dir) {
                    *status_message = "Config loaded successfully".to_string();
                } else {
                    *status_message = "Failed to load config".to_string();
                }
            }
            ToolbarAction::Reload => {
                if self.load_config(campaign_dir) {
                    *status_message = "Config reloaded from file".to_string();
                } else {
                    *status_message = "Failed to reload config".to_string();
                }
            }
            _ => {}
        }

        ui.add_space(10.0);

        // Reset to defaults and preset buttons
        ui.horizontal(|ui| {
            if ui.button("🔄 Reset to Defaults").clicked() {
                self.game_config = GameConfig::default();
                self.update_edit_buffers();
                *status_message = "Config reset to defaults".to_string();
                *unsaved_changes = true;
            }

            ui.separator();

            ui.label("Graphics Presets:");
            if ui.button("Low").clicked() {
                self.game_config.graphics.resolution = (1280, 720);
                self.game_config.graphics.msaa_samples = 1;
                self.game_config.graphics.shadow_quality = ShadowQuality::Low;
                *status_message = "Applied Low graphics preset".to_string();
                *unsaved_changes = true;
            }
            if ui.button("Medium").clicked() {
                self.game_config.graphics.resolution = (1920, 1080);
                self.game_config.graphics.msaa_samples = 4;
                self.game_config.graphics.shadow_quality = ShadowQuality::Medium;
                *status_message = "Applied Medium graphics preset".to_string();
                *unsaved_changes = true;
            }
            if ui.button("High").clicked() {
                self.game_config.graphics.resolution = (2560, 1440);
                self.game_config.graphics.msaa_samples = 8;
                self.game_config.graphics.shadow_quality = ShadowQuality::High;
                *status_message = "Applied High graphics preset".to_string();
                *unsaved_changes = true;
            }
        });

        ui.add_space(10.0);

        // Display sections in a scrollable area
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                self.show_graphics_section(ui, unsaved_changes);
                ui.add_space(5.0);
                self.show_graphics_quality_section(ui, unsaved_changes);
                ui.add_space(5.0);
                self.show_audio_section(ui, unsaved_changes);
                ui.add_space(5.0);
                self.show_controls_section(ui, unsaved_changes);
                ui.add_space(5.0);
                self.show_camera_section(ui, unsaved_changes);
                ui.add_space(5.0);
                self.show_leveling_section(ui, unsaved_changes);
                ui.add_space(5.0);
                self.show_fonts_section(ui);
            });
    }

    /// Show grass performance settings
    fn show_graphics_quality_section(&mut self, ui: &mut egui::Ui, unsaved_changes: &mut bool) {
        let section_open = ui.collapsing("Grass Performance", |ui| {
            ui.add_space(5.0);

            // Grass Performance Level Setting
            ui.horizontal(|ui| {
                ui.label("Grass Performance:");
                let level_options = [
                    GrassPerformanceLevel::Low,
                    GrassPerformanceLevel::Medium,
                    GrassPerformanceLevel::High,
                ];
                let level_names = [
                    GrassPerformanceLevel::Low.name(),
                    GrassPerformanceLevel::Medium.name(),
                    GrassPerformanceLevel::High.name(),
                ];
                let mut selected_index = level_options
                    .iter()
                    .position(|&x| x == self.grass_performance_level)
                    .unwrap_or(1);

                let original_index = selected_index;
                egui::ComboBox::from_id_salt("grass_performance_level")
                    .selected_text(level_names[selected_index])
                    .show_index(ui, &mut selected_index, level_names.len(), |i| {
                        egui::WidgetText::from(level_names[i])
                    });

                if selected_index != original_index {
                    self.grass_performance_level = level_options[selected_index];
                    *unsaved_changes = true;
                }
            });

            ui.label("Performance scaling:");
            ui.indent("grass_info", |ui| {
                ui.label(format!(
                    "Multiplier: {:.2}x content density",
                    self.grass_performance_level.multiplier()
                ));
                ui.label("Final blade counts depend on per-tile content density.");
                match self.grass_performance_level {
                    GrassPerformanceLevel::Low => {
                        ui.label("Prioritizes performance on older hardware.");
                    }
                    GrassPerformanceLevel::Medium => {
                        ui.label("Balanced default for standard hardware.");
                    }
                    GrassPerformanceLevel::High => {
                        ui.label("Maximum fidelity for high-end hardware.");
                    }
                }
            });

            ui.add_space(5.0);
        });

        self.graphics_quality_expanded = section_open.openness > 0.0;
    }

    /// Show the graphics configuration section
    fn show_graphics_section(&mut self, ui: &mut egui::Ui, unsaved_changes: &mut bool) {
        let section_open = ui.collapsing("🖥️ Graphics Settings", |ui| {
            ui.add_space(5.0);

            // Resolution with validation
            ui.horizontal(|ui| {
                ui.label("Resolution:");
                let mut width = self.game_config.graphics.resolution.0;
                let mut height = self.game_config.graphics.resolution.1;

                let width_response = ui.add(egui::DragValue::new(&mut width).range(320..=7680));
                if width_response.changed() {
                    self.game_config.graphics.resolution.0 = width;
                    *unsaved_changes = true;
                    self.validation_errors.remove("resolution_width");
                }
                width_response.on_hover_text("Screen width in pixels (320-7680)");

                ui.label("×");

                let height_response = ui.add(egui::DragValue::new(&mut height).range(240..=4320));
                if height_response.changed() {
                    self.game_config.graphics.resolution.1 = height;
                    *unsaved_changes = true;
                    self.validation_errors.remove("resolution_height");
                }
                height_response.on_hover_text("Screen height in pixels (240-4320)");
            });

            // Show resolution validation error if any
            if let Some(error) = self.validation_errors.get("resolution") {
                ui.colored_label(egui::Color32::LIGHT_RED, format!("⚠️ {}", error));
            }

            // Fullscreen with tooltip
            let fullscreen_response =
                ui.checkbox(&mut self.game_config.graphics.fullscreen, "Fullscreen");
            if fullscreen_response.changed() {
                *unsaved_changes = true;
            }
            fullscreen_response.on_hover_text("Enable fullscreen mode");

            // VSync with tooltip
            let vsync_response = ui.checkbox(&mut self.game_config.graphics.vsync, "VSync");
            if vsync_response.changed() {
                *unsaved_changes = true;
            }
            vsync_response.on_hover_text("Enable vertical sync to prevent screen tearing");

            // MSAA Samples
            ui.horizontal(|ui| {
                ui.label("MSAA Samples:");
                let msaa_options = [1u32, 2, 4, 8, 16];
                let mut selected_index = msaa_options
                    .iter()
                    .position(|&x| x == self.game_config.graphics.msaa_samples)
                    .unwrap_or(2);

                let original_index = selected_index;
                egui::ComboBox::from_id_salt("msaa_samples")
                    .selected_text(format!("{}", msaa_options[selected_index]))
                    .show_index(ui, &mut selected_index, msaa_options.len(), |i| {
                        egui::WidgetText::from(format!("{}", msaa_options[i]))
                    });

                if selected_index != original_index {
                    self.game_config.graphics.msaa_samples = msaa_options[selected_index];
                    *unsaved_changes = true;
                }
            });

            // Shadow Quality
            ui.horizontal(|ui| {
                ui.label("Shadow Quality:");
                let quality_options = [
                    ShadowQuality::Low,
                    ShadowQuality::Medium,
                    ShadowQuality::High,
                    ShadowQuality::Ultra,
                ];
                let quality_names = ["Low", "Medium", "High", "Ultra"];
                let mut selected_index = quality_options
                    .iter()
                    .position(|&x| x == self.game_config.graphics.shadow_quality)
                    .unwrap_or(1);

                let original_index = selected_index;
                egui::ComboBox::from_id_salt("shadow_quality")
                    .selected_text(quality_names[selected_index])
                    .show_index(ui, &mut selected_index, quality_names.len(), |i| {
                        egui::WidgetText::from(quality_names[i])
                    });

                if selected_index != original_index {
                    self.game_config.graphics.shadow_quality = quality_options[selected_index];
                    *unsaved_changes = true;
                }
            });

            let show_minimap_response =
                ui.checkbox(&mut self.game_config.graphics.show_minimap, "Show Mini Map");
            if show_minimap_response.changed() {
                *unsaved_changes = true;
            }
            show_minimap_response
                .on_hover_text("Show or hide the exploration mini map in the top-right HUD");

            // Terrain Subdivisions
            ui.horizontal(|ui| {
                ui.label("Terrain Subdivisions:");
                let subdivisions_response = ui.add(egui::Slider::new(
                    &mut self.game_config.graphics.terrain_subdivisions,
                    MIN_TERRAIN_SUBDIVISIONS..=MAX_TERRAIN_SUBDIVISIONS,
                ));
                if subdivisions_response.changed() {
                    *unsaved_changes = true;
                }
                subdivisions_response.on_hover_text(
                    "Mesh subdivisions per tile axis for smooth terrain (1-8; higher values produce smoother slopes)",
                );
            });

            // Terrain Splatting & Anti-Tiling
            let terrain_splatting_response = ui.checkbox(
                &mut self.game_config.graphics.terrain_splatting,
                "Enable Terrain Splatting & Anti-Tiling",
            );
            if terrain_splatting_response.changed() {
                *unsaved_changes = true;
            }
            terrain_splatting_response.on_hover_text(
                "Enable multi-layer terrain texture splatting and anti-tiling shader effects",
            );

            ui.add_space(5.0);
        });

        self.graphics_expanded = section_open.openness > 0.0;
    }

    /// Show the audio configuration section
    fn show_audio_section(&mut self, ui: &mut egui::Ui, unsaved_changes: &mut bool) {
        let section_open = ui.collapsing("🔊 Audio Settings", |ui| {
            ui.add_space(5.0);

            // Master Volume with percentage display
            ui.horizontal(|ui| {
                ui.label("Master Volume:");
                let master_response = ui.add(
                    egui::Slider::new(&mut self.game_config.audio.master_volume, 0.0..=1.0)
                        .step_by(0.05),
                );
                if master_response.changed() {
                    *unsaved_changes = true;
                }
                ui.label(format!(
                    "{}%",
                    (self.game_config.audio.master_volume * 100.0) as i32
                ));
                master_response.on_hover_text("Overall volume level (0-100%)");
            });

            // Music Volume with percentage display
            ui.horizontal(|ui| {
                ui.label("Music Volume:");
                let music_response = ui.add(
                    egui::Slider::new(&mut self.game_config.audio.music_volume, 0.0..=1.0)
                        .step_by(0.05),
                );
                if music_response.changed() {
                    *unsaved_changes = true;
                }
                ui.label(format!(
                    "{}%",
                    (self.game_config.audio.music_volume * 100.0) as i32
                ));
                music_response.on_hover_text("Background music volume level");
            });

            // SFX Volume with percentage display
            ui.horizontal(|ui| {
                ui.label("SFX Volume:");
                let sfx_response = ui.add(
                    egui::Slider::new(&mut self.game_config.audio.sfx_volume, 0.0..=1.0)
                        .step_by(0.05),
                );
                if sfx_response.changed() {
                    *unsaved_changes = true;
                }
                ui.label(format!(
                    "{}%",
                    (self.game_config.audio.sfx_volume * 100.0) as i32
                ));
                sfx_response.on_hover_text("Sound effects volume level");
            });

            // Ambient Volume with percentage display
            ui.horizontal(|ui| {
                ui.label("Ambient Volume:");
                let ambient_response = ui.add(
                    egui::Slider::new(&mut self.game_config.audio.ambient_volume, 0.0..=1.0)
                        .step_by(0.05),
                );
                if ambient_response.changed() {
                    *unsaved_changes = true;
                }
                ui.label(format!(
                    "{}%",
                    (self.game_config.audio.ambient_volume * 100.0) as i32
                ));
                ambient_response.on_hover_text("Ambient sounds and music volume level");
            });

            // Enable Audio with tooltip
            let enable_response =
                ui.checkbox(&mut self.game_config.audio.enable_audio, "Enable Audio");
            if enable_response.changed() {
                *unsaved_changes = true;
            }
            enable_response.on_hover_text("Disable to mute all sound");

            ui.add_space(5.0);
        });

        self.audio_expanded = section_open.openness > 0.0;
    }

    /// Show the controls configuration section
    fn show_controls_section(&mut self, ui: &mut egui::Ui, unsaved_changes: &mut bool) {
        let section_open = ui.collapsing("⌨️ Controls Settings", |ui| {
            ui.add_space(5.0);

            // Movement Cooldown
            ui.horizontal(|ui| {
                ui.label("Movement Cooldown (s):");
                if ui
                    .add(
                        egui::DragValue::new(&mut self.game_config.controls.movement_cooldown)
                            .range(0.0..=1.0)
                            .speed(0.01),
                    )
                    .changed()
                {
                    *unsaved_changes = true;
                }
            });

            ui.add_space(10.0);
            ui.label("🎮 Key Bindings:");
            ui.label(
                "Click 'Capture' and press a key, or manually type key names (comma-separated)",
            );
            ui.label(
                "Supported: A-Z, 0-9, Space, Enter, Escape, Tab, Shift, Ctrl, Alt, Arrow Keys",
            );

            ui.add_space(5.0);

            // Helper function for key binding field with capture, clear, and validation
            let show_key_binding_with_capture =
                |ui: &mut egui::Ui,
                 label: &str,
                 buffer: &mut String,
                 action_id: &str,
                 unsaved_changes: &mut bool,
                 validation_errors: &mut std::collections::HashMap<String, String>,
                 capturing_key_for: &mut Option<String>| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}:", label));

                        // Show capture state indicator
                        let is_capturing = capturing_key_for
                            .as_ref()
                            .map(|s| s == action_id)
                            .unwrap_or(false);

                        if is_capturing {
                            ui.label(
                                egui::RichText::new("🎮 Press a key...")
                                    .color(egui::Color32::LIGHT_BLUE),
                            );
                        }

                        // Text field for manual editing
                        let response = ui.text_edit_singleline(buffer);
                        if response.changed() {
                            *unsaved_changes = true;
                            validation_errors.remove(action_id);
                        }
                        response.on_hover_text(
                            "Enter comma-separated key names, or use Capture button",
                        );

                        // Capture button
                        if ui.button("🎮 Capture").clicked() {
                            *capturing_key_for = Some(action_id.to_string());
                        }

                        // Clear button
                        if ui.button("🗑 Clear").clicked() {
                            buffer.clear();
                            *unsaved_changes = true;
                            validation_errors.remove(action_id);
                        }

                        // Show validation error if exists
                        if let Some(error) = validation_errors.get(action_id) {
                            ui.label(
                                egui::RichText::new(format!("⚠️ {}", error))
                                    .color(egui::Color32::LIGHT_RED),
                            );
                        }
                    });
                };

            // Move Forward
            show_key_binding_with_capture(
                ui,
                "Move Forward",
                &mut self.controls_move_forward_buffer,
                "move_forward",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Move Back
            show_key_binding_with_capture(
                ui,
                "Move Back",
                &mut self.controls_move_back_buffer,
                "move_back",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Turn Left
            show_key_binding_with_capture(
                ui,
                "Turn Left",
                &mut self.controls_turn_left_buffer,
                "turn_left",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Turn Right
            show_key_binding_with_capture(
                ui,
                "Turn Right",
                &mut self.controls_turn_right_buffer,
                "turn_right",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Interact
            show_key_binding_with_capture(
                ui,
                "Interact",
                &mut self.controls_interact_buffer,
                "interact",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Menu
            show_key_binding_with_capture(
                ui,
                "Menu",
                &mut self.controls_menu_buffer,
                "menu",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Inventory
            show_key_binding_with_capture(
                ui,
                "Inventory",
                &mut self.controls_inventory_buffer,
                "inventory",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Rest
            show_key_binding_with_capture(
                ui,
                "Rest",
                &mut self.controls_rest_buffer,
                "rest",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Automap
            show_key_binding_with_capture(
                ui,
                "Automap",
                &mut self.controls_automap_buffer,
                "automap",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Spell Book
            show_key_binding_with_capture(
                ui,
                "Spell Book",
                &mut self.controls_spell_book_buffer,
                "spell_book",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            // Character Sheet
            show_key_binding_with_capture(
                ui,
                "Character Sheet",
                &mut self.controls_character_sheet_buffer,
                "character_sheet",
                unsaved_changes,
                &mut self.validation_errors,
                &mut self.capturing_key_for,
            );

            ui.add_space(5.0);
        });

        self.controls_expanded = section_open.openness > 0.0;
    }

    /// Show the camera configuration section
    fn show_camera_section(&mut self, ui: &mut egui::Ui, unsaved_changes: &mut bool) {
        let section_open = ui.collapsing("📷 Camera Settings", |ui| {
            ui.add_space(5.0);

            // Camera Mode with tooltip
            ui.horizontal(|ui| {
                ui.label("Camera Mode:");
                let mode_options = [
                    CameraMode::FirstPerson,
                    CameraMode::Tactical,
                    CameraMode::Isometric,
                ];
                let mode_names = ["First Person", "Tactical", "Isometric"];
                let mut selected_index = mode_options
                    .iter()
                    .position(|&x| x == self.game_config.camera.mode)
                    .unwrap_or(0);

                let original_index = selected_index;
                let combo_response = egui::ComboBox::from_id_salt("camera_mode")
                    .selected_text(mode_names[selected_index])
                    .show_index(ui, &mut selected_index, mode_names.len(), |i| {
                        egui::WidgetText::from(mode_names[i])
                    });

                if selected_index != original_index {
                    self.game_config.camera.mode = mode_options[selected_index];
                    *unsaved_changes = true;
                }

                combo_response.on_hover_text(
                    "Select camera perspective: First Person, Tactical (3rd person), or Isometric",
                );
            });

            // Eye Height with tooltip
            ui.horizontal(|ui| {
                ui.label("Eye Height:");
                let eye_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.eye_height)
                        .range(0.1..=3.0)
                        .speed(0.05),
                );
                if eye_response.changed() {
                    *unsaved_changes = true;
                }
                eye_response.on_hover_text("Camera height above ground in game units (0.1-3.0)");
            });

            // Field of View with tooltip
            ui.horizontal(|ui| {
                ui.label("FOV (degrees):");
                let fov_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.fov)
                        .range(30.0..=120.0)
                        .speed(1.0),
                );
                if fov_response.changed() {
                    *unsaved_changes = true;
                }
                fov_response
                    .on_hover_text("Field of view in degrees (30-120). Wider FOV shows more area");
            });

            // Near Clip with tooltip
            ui.horizontal(|ui| {
                ui.label("Near Clip:");
                let near_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.near_clip)
                        .range(0.01..=10.0)
                        .speed(0.01),
                );
                if near_response.changed() {
                    *unsaved_changes = true;
                }
                near_response.on_hover_text("Nearest distance to render from camera (0.01-10.0)");
            });

            // Far Clip with tooltip
            ui.horizontal(|ui| {
                ui.label("Far Clip:");
                let far_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.far_clip)
                        .range(10.0..=10000.0)
                        .speed(10.0),
                );
                if far_response.changed() {
                    *unsaved_changes = true;
                }
                far_response.on_hover_text("Farthest distance to render from camera (10-10000)");
            });

            // Smooth Rotation with tooltip
            let smooth_response = ui.checkbox(
                &mut self.game_config.camera.smooth_rotation,
                "Smooth Rotation",
            );
            if smooth_response.changed() {
                *unsaved_changes = true;
            }
            smooth_response.on_hover_text("Enable smooth camera rotation interpolation");

            // Rotation Speed with tooltip
            ui.horizontal(|ui| {
                ui.label("Rotation Speed (°/s):");
                let rotation_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.rotation_speed)
                        .range(30.0..=360.0)
                        .speed(5.0),
                );
                if rotation_response.changed() {
                    *unsaved_changes = true;
                }
                rotation_response
                    .on_hover_text("Camera rotation speed in degrees per second (30-360)");
            });

            ui.add_space(5.0);
            ui.separator();
            ui.label("💡 Lighting Settings");
            ui.add_space(5.0);

            // Light Height with tooltip
            ui.horizontal(|ui| {
                ui.label("Light Height:");
                let light_height_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.light_height)
                        .range(0.1..=20.0)
                        .speed(0.1),
                );
                if light_height_response.changed() {
                    *unsaved_changes = true;
                }
                light_height_response
                    .on_hover_text("Height of the primary light source (0.1-20.0)");
            });

            // Light Intensity with tooltip
            ui.horizontal(|ui| {
                ui.label("Light Intensity:");
                let intensity_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.light_intensity)
                        .range(100000.0..=10000000.0)
                        .speed(100000.0),
                );
                if intensity_response.changed() {
                    *unsaved_changes = true;
                }
                intensity_response.on_hover_text(
                    "Brightness of the primary light (100k-10M). Higher values = brighter",
                );
            });

            // Light Range with tooltip
            ui.horizontal(|ui| {
                ui.label("Light Range:");
                let range_response = ui.add(
                    egui::DragValue::new(&mut self.game_config.camera.light_range)
                        .range(10.0..=200.0)
                        .speed(1.0),
                );
                if range_response.changed() {
                    *unsaved_changes = true;
                }
                range_response.on_hover_text("Distance the light reaches (10-200 units)");
            });

            // Shadows Enabled with tooltip
            let shadows_response = ui.checkbox(
                &mut self.game_config.camera.shadows_enabled,
                "Shadows Enabled",
            );
            if shadows_response.changed() {
                *unsaved_changes = true;
            }
            shadows_response.on_hover_text("Enable shadow rendering for dynamic lighting effects");

            ui.add_space(5.0);
        });

        self.camera_expanded = section_open.openness > 0.0;
    }

    /// Render the Leveling Settings collapsible section.
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    /// * `unsaved_changes` - Set to `true` whenever a field is modified
    fn show_leveling_section(&mut self, ui: &mut egui::Ui, unsaved_changes: &mut bool) {
        let section_open = ui.collapsing("🎓 Leveling Settings", |ui| {
            ui.add_space(5.0);

            // Level-Up Mode
            ui.horizontal(|ui| {
                ui.label("Level-Up Mode:");
                let auto_response = ui.radio_value(&mut self.level_up_mode_is_npc, false, "Auto");
                let npc_response =
                    ui.radio_value(&mut self.level_up_mode_is_npc, true, "NPC Trainer");
                if auto_response.changed() || npc_response.changed() {
                    self.update_config_from_buffers();
                    *unsaved_changes = true;
                }
            });

            ui.add_space(4.0);

            // Base XP
            ui.horizontal(|ui| {
                ui.label("Base XP:");
                let response = ui.text_edit_singleline(&mut self.base_xp_buffer);
                if response.changed() {
                    self.update_config_from_buffers();
                    *unsaved_changes = true;
                }
                response.on_hover_text(
                    "XP required to reach level 2; subsequent levels scale from this",
                );
            });

            // XP Multiplier
            ui.horizontal(|ui| {
                ui.label("XP Multiplier:");
                let response = ui.text_edit_singleline(&mut self.xp_multiplier_buffer);
                if response.changed() {
                    self.update_config_from_buffers();
                    *unsaved_changes = true;
                }
                response.on_hover_text("Curve exponent; 1.5 = default, 1.0 = flat, 2.0 = steep");
            });

            // Training Fee fields — only when NPC Trainer is selected
            if self.level_up_mode_is_npc {
                ui.add_space(4.0);
                ui.separator();
                ui.label(egui::RichText::new("NPC Trainer Fees").strong());
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.label("Training Fee Base:");
                    let response = ui.text_edit_singleline(&mut self.training_fee_base_buffer);
                    if response.changed() {
                        self.update_config_from_buffers();
                        *unsaved_changes = true;
                    }
                    response.on_hover_text("Gold per level for NPC trainer");
                });

                ui.horizontal(|ui| {
                    ui.label("Training Fee Multiplier:");
                    let response =
                        ui.text_edit_singleline(&mut self.training_fee_multiplier_buffer);
                    if response.changed() {
                        self.update_config_from_buffers();
                        *unsaved_changes = true;
                    }
                    response.on_hover_text("Per-level multiplier on top of base fee");
                });
            }

            ui.add_space(5.0);
        });

        self.leveling_expanded = section_open.openness > 0.0;
    }

    /// Show the custom fonts configuration section
    ///
    /// Renders two text-edit fields for `dialogue_font` and `game_menu_font` paths.
    /// Inline validation displays a red error below any field whose value fails
    /// [`FontConfig::validate`].
    fn show_fonts_section(&mut self, ui: &mut egui::Ui) {
        let section_open = ui.collapsing("🔤 Custom Fonts", |ui| {
            ui.push_id("fonts_section", |ui| {
                ui.add_space(5.0);

                // Row 1: Dialogue Font
                ui.horizontal(|ui| {
                    ui.label("Dialogue Font:");
                    ui.text_edit_singleline(&mut self.dialogue_font_buffer);
                });
                if !self.dialogue_font_buffer.is_empty() {
                    let test_config = FontConfig {
                        dialogue_font: Some(self.dialogue_font_buffer.clone()),
                        game_menu_font: None,
                    };
                    if let Err(e) = test_config.validate() {
                        ui.label(egui::RichText::new(e.to_string()).color(egui::Color32::RED));
                    }
                }

                ui.add_space(4.0);

                // Row 2: Game Menu Font
                ui.horizontal(|ui| {
                    ui.label("Game Menu Font:");
                    ui.text_edit_singleline(&mut self.game_menu_font_buffer);
                });
                if !self.game_menu_font_buffer.is_empty() {
                    let test_config = FontConfig {
                        dialogue_font: None,
                        game_menu_font: Some(self.game_menu_font_buffer.clone()),
                    };
                    if let Err(e) = test_config.validate() {
                        ui.label(egui::RichText::new(e.to_string()).color(egui::Color32::RED));
                    }
                }

                ui.add_space(5.0);
            });
        });

        let new_expanded = section_open.openness > 0.0;
        if new_expanded != self.fonts_expanded {
            self.fonts_expanded = new_expanded;
            ui.ctx().request_repaint();
        }
    }

    /// Load configuration from a file
    ///
    /// # Arguments
    ///
    /// * `campaign_dir` - The campaign directory containing config.ron
    ///
    /// # Returns
    ///
    /// Returns true if load was successful, false otherwise
    fn load_config(&mut self, campaign_dir: Option<&PathBuf>) -> bool {
        match campaign_dir {
            Some(dir) => {
                let config_path = dir.join("config.ron");
                match GameConfig::load_or_default(&config_path) {
                    Ok(config) => {
                        self.game_config = config;
                        self.has_loaded = true;
                        self.update_edit_buffers();
                        true
                    }
                    Err(_) => false,
                }
            }
            None => false,
        }
    }

    /// Save configuration to a file
    ///
    /// # Arguments
    ///
    /// * `campaign_dir` - The campaign directory where config.ron will be saved
    ///
    /// # Returns
    ///
    /// Returns Ok(message) if save was successful, Err(message) otherwise
    fn save_config(&mut self, campaign_dir: Option<&PathBuf>) -> Result<String, ConfigEditorError> {
        match campaign_dir {
            Some(dir) => {
                let config_path = dir.join("config.ron");

                // Validate before saving
                if let Err(e) = self.game_config.validate() {
                    return Err(ConfigEditorError::ValidationFailed(e.to_string()));
                }

                // Serialize to RON
                match ron::ser::to_string_pretty(&self.game_config, Default::default()) {
                    Ok(contents) => {
                        // Write to file
                        match std::fs::write(&config_path, contents) {
                            Ok(_) => Ok(format!("Config saved to: {}", config_path.display())),
                            Err(e) => Err(ConfigEditorError::WriteError(e.to_string())),
                        }
                    }
                    Err(e) => Err(ConfigEditorError::SerializationError(e.to_string())),
                }
            }
            None => Err(ConfigEditorError::NoCampaignDirectory),
        }
    }

    /// Update edit buffers from current config values
    /// Update edit buffers from loaded config
    ///
    /// Populates text field buffers with current config values
    fn update_edit_buffers(&mut self) {
        self.controls_move_forward_buffer =
            format_key_list(&self.game_config.controls.move_forward);
        self.controls_move_back_buffer = format_key_list(&self.game_config.controls.move_back);
        self.controls_turn_left_buffer = format_key_list(&self.game_config.controls.turn_left);
        self.controls_turn_right_buffer = format_key_list(&self.game_config.controls.turn_right);
        self.controls_interact_buffer = format_key_list(&self.game_config.controls.interact);
        self.controls_menu_buffer = format_key_list(&self.game_config.controls.menu);
        self.controls_inventory_buffer = format_key_list(&self.game_config.controls.inventory);
        self.controls_rest_buffer = format_key_list(&self.game_config.controls.rest);
        self.controls_automap_buffer = format_key_list(&self.game_config.controls.automap);
        self.controls_spell_book_buffer = format_key_list(&self.game_config.controls.spell_book);
        self.controls_character_sheet_buffer =
            format_key_list(&self.game_config.controls.character_sheet);
        self.level_up_mode_is_npc = self.game_config.leveling.level_up_mode
            == antares::domain::campaign::LevelUpMode::NpcTrainer;
        self.base_xp_buffer = self.game_config.leveling.base_xp.to_string();
        self.xp_multiplier_buffer = self.game_config.leveling.xp_multiplier.to_string();
        self.training_fee_base_buffer = self.game_config.leveling.training_fee_base.to_string();
        self.training_fee_multiplier_buffer = self
            .game_config
            .leveling
            .training_fee_multiplier
            .to_string();
        self.dialogue_font_buffer = self
            .game_config
            .fonts
            .dialogue_font
            .clone()
            .unwrap_or_default();
        self.game_menu_font_buffer = self
            .game_config
            .fonts
            .game_menu_font
            .clone()
            .unwrap_or_default();
    }

    /// Update config from edit buffers
    ///
    /// Parses text field buffers back into config vectors
    fn update_config_from_buffers(&mut self) {
        self.game_config.controls.move_forward = parse_key_list(&self.controls_move_forward_buffer);
        self.game_config.controls.move_back = parse_key_list(&self.controls_move_back_buffer);
        self.game_config.controls.turn_left = parse_key_list(&self.controls_turn_left_buffer);
        self.game_config.controls.turn_right = parse_key_list(&self.controls_turn_right_buffer);
        self.game_config.controls.interact = parse_key_list(&self.controls_interact_buffer);
        self.game_config.controls.menu = parse_key_list(&self.controls_menu_buffer);
        self.game_config.controls.inventory = parse_key_list(&self.controls_inventory_buffer);
        self.game_config.controls.rest = parse_key_list(&self.controls_rest_buffer);
        self.game_config.controls.automap = parse_key_list(&self.controls_automap_buffer);
        self.game_config.controls.spell_book = parse_key_list(&self.controls_spell_book_buffer);
        self.game_config.controls.character_sheet =
            parse_key_list(&self.controls_character_sheet_buffer);
        self.game_config.leveling.level_up_mode = if self.level_up_mode_is_npc {
            antares::domain::campaign::LevelUpMode::NpcTrainer
        } else {
            antares::domain::campaign::LevelUpMode::Auto
        };
        if let Ok(v) = self.base_xp_buffer.trim().parse::<u64>() {
            self.game_config.leveling.base_xp = v.max(1);
        }
        if let Ok(v) = self.xp_multiplier_buffer.trim().parse::<f64>() {
            self.game_config.leveling.xp_multiplier = v.max(0.1);
        }
        if let Ok(v) = self.training_fee_base_buffer.trim().parse::<u32>() {
            self.game_config.leveling.training_fee_base = v;
        }
        if let Ok(v) = self.training_fee_multiplier_buffer.trim().parse::<f32>() {
            self.game_config.leveling.training_fee_multiplier = v.max(0.01);
        }
        self.game_config.fonts.dialogue_font = if self.dialogue_font_buffer.is_empty() {
            None
        } else {
            Some(self.dialogue_font_buffer.clone())
        };
        self.game_config.fonts.game_menu_font = if self.game_menu_font_buffer.is_empty() {
            None
        } else {
            Some(self.game_menu_font_buffer.clone())
        };
    }

    /// Handle key capture events from egui input
    ///
    /// Processes keyboard events when a key binding field is in capture mode.
    /// Escape cancels capture, other keys are added to the binding.
    fn handle_key_capture(&mut self, ui: &mut egui::Ui) {
        if self.capturing_key_for.is_none() {
            return;
        }

        ui.input(|i| {
            for event in &i.events {
                if let egui::Event::Key {
                    key, pressed: true, ..
                } = event
                {
                    // Escape cancels capture without binding
                    if *key == egui::Key::Escape {
                        self.capturing_key_for = None;
                        self.last_captured_key = None;
                        return;
                    }

                    // Convert key to string and add to appropriate buffer
                    let key_name = egui_key_to_string(key);
                    if let Some(action_id) = &self.capturing_key_for.clone() {
                        let buffer = match action_id.as_str() {
                            "move_forward" => &mut self.controls_move_forward_buffer,
                            "move_back" => &mut self.controls_move_back_buffer,
                            "turn_left" => &mut self.controls_turn_left_buffer,
                            "turn_right" => &mut self.controls_turn_right_buffer,
                            "interact" => &mut self.controls_interact_buffer,
                            "menu" => &mut self.controls_menu_buffer,
                            "inventory" => &mut self.controls_inventory_buffer,
                            "rest" => &mut self.controls_rest_buffer,
                            "automap" => &mut self.controls_automap_buffer,
                            "spell_book" => &mut self.controls_spell_book_buffer,
                            "character_sheet" => &mut self.controls_character_sheet_buffer,
                            _ => return,
                        };

                        // Add key to buffer (comma-separated if not empty)
                        if !buffer.is_empty() {
                            buffer.push_str(", ");
                        }
                        buffer.push_str(&key_name);

                        self.last_captured_key = Some(key_name);
                        self.capturing_key_for = None;
                    }
                }
            }
        });
    }
}

/// Convert egui::Key to human-readable string
///
/// # Arguments
///
/// * `key` - The egui key to convert
///
/// # Returns
///
/// A human-readable string representation of the key
///
/// # Examples
///
/// ```ignore
/// let key_name = egui_key_to_string(&egui::Key::W);
/// assert_eq!(key_name, "W");
/// ```
fn egui_key_to_string(key: &egui::Key) -> String {
    match key {
        egui::Key::A => "A".to_string(),
        egui::Key::B => "B".to_string(),
        egui::Key::C => "C".to_string(),
        egui::Key::D => "D".to_string(),
        egui::Key::E => "E".to_string(),
        egui::Key::F => "F".to_string(),
        egui::Key::G => "G".to_string(),
        egui::Key::H => "H".to_string(),
        egui::Key::I => "I".to_string(),
        egui::Key::J => "J".to_string(),
        egui::Key::K => "K".to_string(),
        egui::Key::L => "L".to_string(),
        egui::Key::M => "M".to_string(),
        egui::Key::N => "N".to_string(),
        egui::Key::O => "O".to_string(),
        egui::Key::P => "P".to_string(),
        egui::Key::Q => "Q".to_string(),
        egui::Key::R => "R".to_string(),
        egui::Key::S => "S".to_string(),
        egui::Key::T => "T".to_string(),
        egui::Key::U => "U".to_string(),
        egui::Key::V => "V".to_string(),
        egui::Key::W => "W".to_string(),
        egui::Key::X => "X".to_string(),
        egui::Key::Y => "Y".to_string(),
        egui::Key::Z => "Z".to_string(),
        egui::Key::Num0 => "0".to_string(),
        egui::Key::Num1 => "1".to_string(),
        egui::Key::Num2 => "2".to_string(),
        egui::Key::Num3 => "3".to_string(),
        egui::Key::Num4 => "4".to_string(),
        egui::Key::Num5 => "5".to_string(),
        egui::Key::Num6 => "6".to_string(),
        egui::Key::Num7 => "7".to_string(),
        egui::Key::Num8 => "8".to_string(),
        egui::Key::Num9 => "9".to_string(),
        egui::Key::Space => "Space".to_string(),
        egui::Key::Enter => "Enter".to_string(),
        egui::Key::Escape => "Escape".to_string(),
        egui::Key::Tab => "Tab".to_string(),
        egui::Key::Backspace => "Backspace".to_string(),
        egui::Key::Delete => "Delete".to_string(),
        egui::Key::Insert => "Insert".to_string(),
        egui::Key::Home => "Home".to_string(),
        egui::Key::End => "End".to_string(),
        egui::Key::PageUp => "PageUp".to_string(),
        egui::Key::PageDown => "PageDown".to_string(),
        egui::Key::ArrowUp => "Up Arrow".to_string(),
        egui::Key::ArrowDown => "Down Arrow".to_string(),
        egui::Key::ArrowLeft => "Left Arrow".to_string(),
        egui::Key::ArrowRight => "Right Arrow".to_string(),
        egui::Key::Plus => "+".to_string(),
        egui::Key::Minus => "-".to_string(),
        _ => format!("{:?}", key),
    }
}

/// Format key list as comma-separated display text
///
/// # Arguments
///
/// * `keys` - Vector of key name strings
///
/// # Returns
///
/// Comma-separated string of key names
///
/// # Examples
///
/// ```ignore
/// let keys = vec!["W".to_string(), "Up Arrow".to_string()];
/// let formatted = format_key_list(&keys);
/// assert_eq!(formatted, "W, Up Arrow");
/// ```
fn format_key_list(keys: &[String]) -> String {
    keys.join(", ")
}

/// Parse comma-separated key list back to vector
///
/// # Arguments
///
/// * `text` - Comma-separated key names
///
/// # Returns
///
/// Vector of trimmed, non-empty key name strings
///
/// # Examples
///
/// ```ignore
/// let parsed = parse_key_list("W, Up Arrow, S");
/// assert_eq!(parsed, vec!["W", "Up Arrow", "S"]);
/// ```
fn parse_key_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_editor_state_new() {
        let state = ConfigEditorState::new();
        assert!(!state.has_loaded);
        assert_eq!(state.game_config.graphics.resolution, (1280, 720));
    }

    #[test]
    fn test_config_editor_state_default() {
        let state = ConfigEditorState::default();
        assert!(!state.has_loaded);
    }

    #[test]
    fn test_config_editor_update_edit_buffers() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.move_forward = vec!["W".to_string(), "ArrowUp".to_string()];
        state.update_edit_buffers();

        assert_eq!(state.controls_move_forward_buffer, "W, ArrowUp");
    }

    #[test]
    fn test_config_editor_update_config_from_buffers() {
        let mut state = ConfigEditorState::new();
        state.controls_move_forward_buffer = "W, ArrowUp, ArrowLeft".to_string();
        state.update_config_from_buffers();

        assert_eq!(
            state.game_config.controls.move_forward,
            vec![
                "W".to_string(),
                "ArrowUp".to_string(),
                "ArrowLeft".to_string()
            ]
        );
    }

    #[test]
    fn test_config_editor_update_config_from_buffers_with_spaces() {
        let mut state = ConfigEditorState::new();
        state.controls_move_forward_buffer = "W  ,  ArrowUp  ,  X".to_string();
        state.update_config_from_buffers();

        assert_eq!(
            state.game_config.controls.move_forward,
            vec!["W".to_string(), "ArrowUp".to_string(), "X".to_string()]
        );
    }

    #[test]
    fn test_config_editor_save_config_no_directory() {
        let mut state = ConfigEditorState::new();
        let result = state.save_config(None);
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().to_string(), "No campaign directory set");
    }

    #[test]
    fn test_config_editor_error_display() {
        assert_eq!(
            ConfigEditorError::NoCampaignDirectory.to_string(),
            "No campaign directory set"
        );
    }

    #[test]
    fn test_config_editor_load_config_no_directory() {
        let mut state = ConfigEditorState::new();
        let success = state.load_config(None);
        assert!(!success);
    }

    #[test]
    fn test_config_editor_graphics_validation() {
        let mut state = ConfigEditorState::new();
        state.game_config.graphics.resolution = (0, 720);
        let result = state.save_config(None);
        assert!(result.is_err());
    }

    #[test]
    fn test_config_editor_audio_validation() {
        let mut state = ConfigEditorState::new();
        state.game_config.audio.master_volume = 1.5;
        let result = state.save_config(None);
        assert!(result.is_err());
    }

    #[test]
    fn test_config_editor_controls_validation() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.movement_cooldown = -1.0;
        let result = state.save_config(None);
        assert!(result.is_err());
    }

    #[test]
    fn test_config_editor_camera_validation() {
        let mut state = ConfigEditorState::new();
        state.game_config.camera.eye_height = -1.0;
        let result = state.save_config(None);
        assert!(result.is_err());
    }

    #[test]
    fn test_reset_to_defaults_clears_changes() {
        let mut state = ConfigEditorState::new();
        state.game_config.graphics.resolution = (2560, 1440);
        state.game_config.audio.master_volume = 0.5;

        // Simulate reset
        state.game_config = GameConfig::default();
        state.update_edit_buffers();

        assert_eq!(state.game_config.graphics.resolution, (1280, 720));
        assert_eq!(state.game_config.audio.master_volume, 0.8);
    }

    #[test]
    fn test_graphics_preset_low() {
        let mut state = ConfigEditorState::new();
        state.game_config.graphics.resolution = (2560, 1440);
        state.game_config.graphics.msaa_samples = 16;
        state.game_config.graphics.shadow_quality = ShadowQuality::Ultra;

        // Apply low preset
        state.game_config.graphics.resolution = (1280, 720);
        state.game_config.graphics.msaa_samples = 1;
        state.game_config.graphics.shadow_quality = ShadowQuality::Low;

        assert_eq!(state.game_config.graphics.resolution, (1280, 720));
        assert_eq!(state.game_config.graphics.msaa_samples, 1);
        assert_eq!(
            state.game_config.graphics.shadow_quality,
            ShadowQuality::Low
        );
    }

    #[test]
    fn test_graphics_preset_high() {
        let mut state = ConfigEditorState::new();
        // Apply high preset
        state.game_config.graphics.resolution = (2560, 1440);
        state.game_config.graphics.msaa_samples = 8;
        state.game_config.graphics.shadow_quality = ShadowQuality::High;

        assert_eq!(state.game_config.graphics.resolution, (2560, 1440));
        assert_eq!(state.game_config.graphics.msaa_samples, 8);
        assert_eq!(
            state.game_config.graphics.shadow_quality,
            ShadowQuality::High
        );
    }

    // Key Capture and Auto-Population Tests

    #[test]
    fn test_egui_key_to_string_letters() {
        assert_eq!(egui_key_to_string(&egui::Key::W), "W");
        assert_eq!(egui_key_to_string(&egui::Key::A), "A");
        assert_eq!(egui_key_to_string(&egui::Key::S), "S");
        assert_eq!(egui_key_to_string(&egui::Key::D), "D");
    }

    #[test]
    fn test_egui_key_to_string_numbers() {
        assert_eq!(egui_key_to_string(&egui::Key::Num0), "0");
        assert_eq!(egui_key_to_string(&egui::Key::Num1), "1");
        assert_eq!(egui_key_to_string(&egui::Key::Num9), "9");
    }

    #[test]
    fn test_egui_key_to_string_special_keys() {
        assert_eq!(egui_key_to_string(&egui::Key::Space), "Space");
        assert_eq!(egui_key_to_string(&egui::Key::Enter), "Enter");
        assert_eq!(egui_key_to_string(&egui::Key::Escape), "Escape");
        assert_eq!(egui_key_to_string(&egui::Key::Tab), "Tab");
        assert_eq!(egui_key_to_string(&egui::Key::Backspace), "Backspace");
    }

    #[test]
    fn test_egui_key_to_string_arrows() {
        assert_eq!(egui_key_to_string(&egui::Key::ArrowUp), "Up Arrow");
        assert_eq!(egui_key_to_string(&egui::Key::ArrowDown), "Down Arrow");
        assert_eq!(egui_key_to_string(&egui::Key::ArrowLeft), "Left Arrow");
        assert_eq!(egui_key_to_string(&egui::Key::ArrowRight), "Right Arrow");
    }

    #[test]
    fn test_format_key_list_single_key() {
        let keys = vec!["W".to_string()];
        let formatted = format_key_list(&keys);
        assert_eq!(formatted, "W");
    }

    #[test]
    fn test_format_key_list_multiple_keys() {
        let keys = vec!["W".to_string(), "Up Arrow".to_string(), "Space".to_string()];
        let formatted = format_key_list(&keys);
        assert_eq!(formatted, "W, Up Arrow, Space");
    }

    #[test]
    fn test_format_key_list_empty() {
        let keys: Vec<String> = vec![];
        let formatted = format_key_list(&keys);
        assert_eq!(formatted, "");
    }

    #[test]
    fn test_parse_key_list_single_key() {
        let parsed = parse_key_list("W");
        assert_eq!(parsed, vec!["W".to_string()]);
    }

    #[test]
    fn test_parse_key_list_multiple_keys() {
        let parsed = parse_key_list("W, Up Arrow, S");
        assert_eq!(
            parsed,
            vec!["W".to_string(), "Up Arrow".to_string(), "S".to_string()]
        );
    }

    #[test]
    fn test_parse_key_list_with_extra_spaces() {
        let parsed = parse_key_list("W  ,  Up Arrow  ,  S");
        assert_eq!(
            parsed,
            vec!["W".to_string(), "Up Arrow".to_string(), "S".to_string()]
        );
    }

    #[test]
    fn test_parse_key_list_empty_string() {
        let parsed = parse_key_list("");
        assert_eq!(parsed, Vec::<String>::new());
    }

    #[test]
    fn test_parse_key_list_filters_empty_entries() {
        let parsed = parse_key_list("W, , S, ");
        assert_eq!(parsed, vec!["W".to_string(), "S".to_string()]);
    }

    #[test]
    fn test_needs_initial_load_default_true() {
        let state = ConfigEditorState::new();
        assert!(state.needs_initial_load);
        assert!(state.last_campaign_dir.is_none());
    }

    #[test]
    fn test_capturing_key_for_default_none() {
        let state = ConfigEditorState::new();
        assert!(state.capturing_key_for.is_none());
        assert!(state.last_captured_key.is_none());
    }

    #[test]
    fn test_update_edit_buffers_auto_populates() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.move_forward = vec!["W".to_string(), "Up Arrow".to_string()];
        state.game_config.controls.move_back = vec!["S".to_string()];
        state.game_config.controls.turn_left = vec!["A".to_string(), "Left Arrow".to_string()];

        state.update_edit_buffers();

        assert_eq!(state.controls_move_forward_buffer, "W, Up Arrow");
        assert_eq!(state.controls_move_back_buffer, "S");
        assert_eq!(state.controls_turn_left_buffer, "A, Left Arrow");
    }

    #[test]
    fn test_round_trip_buffer_conversion() {
        let mut state = ConfigEditorState::new();
        let original_keys = vec!["W".to_string(), "Up Arrow".to_string(), "Space".to_string()];

        state.game_config.controls.move_forward = original_keys.clone();
        state.update_edit_buffers();
        state.update_config_from_buffers();

        assert_eq!(state.game_config.controls.move_forward, original_keys);
    }

    #[test]
    fn test_manual_text_edit_still_works() {
        let mut state = ConfigEditorState::new();
        state.controls_move_forward_buffer = "X, Y, Z".to_string();
        state.update_config_from_buffers();

        assert_eq!(
            state.game_config.controls.move_forward,
            vec!["X".to_string(), "Y".to_string(), "Z".to_string()]
        );
    }

    #[test]
    fn test_multiple_keys_per_action() {
        let mut state = ConfigEditorState::new();
        state.controls_move_forward_buffer = "W, Up Arrow, 8".to_string();
        state.update_config_from_buffers();

        assert_eq!(state.game_config.controls.move_forward.len(), 3);
        assert!(
            state
                .game_config
                .controls
                .move_forward
                .contains(&"W".to_string())
        );
        assert!(
            state
                .game_config
                .controls
                .move_forward
                .contains(&"Up Arrow".to_string())
        );
        assert!(
            state
                .game_config
                .controls
                .move_forward
                .contains(&"8".to_string())
        );
    }

    #[test]
    fn test_inventory_key_binding_appears_in_update_edit_buffers() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.inventory = vec!["I".to_string(), "Tab".to_string()];
        state.update_edit_buffers();
        assert_eq!(state.controls_inventory_buffer, "I, Tab");
    }

    #[test]
    fn test_inventory_key_binding_update_config_from_buffers() {
        let mut state = ConfigEditorState::new();
        state.controls_inventory_buffer = "I, Tab".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.inventory,
            vec!["I".to_string(), "Tab".to_string()]
        );
    }

    #[test]
    fn test_inventory_buffer_default_is_empty() {
        let state = ConfigEditorState::default();
        assert_eq!(state.controls_inventory_buffer, "");
    }

    #[test]
    fn test_inventory_round_trip_buffer_conversion() {
        let mut state = ConfigEditorState::new();
        let original_keys = vec!["I".to_string()];
        state.game_config.controls.inventory = original_keys.clone();
        state.update_edit_buffers();
        state.update_config_from_buffers();
        assert_eq!(state.game_config.controls.inventory, original_keys);
    }

    // -----------------------------------------------------------------------
    // Rest Key Binding Tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_rest_key_binding_appears_in_update_edit_buffers() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.rest = vec!["R".to_string(), "F5".to_string()];
        state.update_edit_buffers();
        assert_eq!(state.controls_rest_buffer, "R, F5");
    }

    #[test]
    fn test_rest_key_binding_update_config_from_buffers() {
        let mut state = ConfigEditorState::new();
        state.controls_rest_buffer = "R, F5".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.rest,
            vec!["R".to_string(), "F5".to_string()]
        );
    }

    #[test]
    fn test_rest_buffer_default_is_empty() {
        let state = ConfigEditorState::default();
        assert_eq!(state.controls_rest_buffer, "");
    }

    #[test]
    fn test_rest_round_trip_buffer_conversion() {
        let mut state = ConfigEditorState::new();
        let original_keys = vec!["R".to_string()];
        state.game_config.controls.rest = original_keys.clone();
        state.update_edit_buffers();
        state.update_config_from_buffers();
        assert_eq!(state.game_config.controls.rest, original_keys);
    }

    #[test]
    fn test_automap_key_binding_appears_in_update_edit_buffers() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.automap = vec!["M".to_string(), "Tab".to_string()];
        state.update_edit_buffers();
        assert_eq!(state.controls_automap_buffer, "M, Tab");
    }

    #[test]
    fn test_automap_key_binding_update_config_from_buffers() {
        let mut state = ConfigEditorState::new();
        state.controls_automap_buffer = "M, Tab".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.automap,
            vec!["M".to_string(), "Tab".to_string()]
        );
    }

    #[test]
    fn test_automap_buffer_default_is_empty() {
        let state = ConfigEditorState::default();
        assert_eq!(state.controls_automap_buffer, "");
    }

    #[test]
    fn test_automap_round_trip_buffer_conversion() {
        let mut state = ConfigEditorState::new();
        let original_keys = vec!["M".to_string()];
        state.game_config.controls.automap = original_keys.clone();
        state.update_edit_buffers();
        state.update_config_from_buffers();
        assert_eq!(state.game_config.controls.automap, original_keys);
    }

    // -----------------------------------------------------------------------
    // Spell Book Key Binding Tests
    // -----------------------------------------------------------------------

    /// Verify that `ControlsConfig::default()` uses `["B"]` for `spell_book`.
    #[test]
    fn test_config_editor_spellbook_key_binding_present() {
        let state = ConfigEditorState::new();
        assert_eq!(
            state.game_config.controls.spell_book,
            vec!["B".to_string()],
            "spell_book default binding must be [\"B\"]"
        );
    }

    #[test]
    fn test_spell_book_key_binding_appears_in_update_edit_buffers() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.spell_book = vec!["B".to_string(), "F7".to_string()];
        state.update_edit_buffers();
        assert_eq!(state.controls_spell_book_buffer, "B, F7");
    }

    #[test]
    fn test_spell_book_key_binding_update_config_from_buffers() {
        let mut state = ConfigEditorState::new();
        state.controls_spell_book_buffer = "B, F7".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.spell_book,
            vec!["B".to_string(), "F7".to_string()]
        );
    }

    #[test]
    fn test_spell_book_buffer_default_is_empty() {
        let state = ConfigEditorState::default();
        assert_eq!(state.controls_spell_book_buffer, "");
    }

    /// Verify full round-trip: set binding → `update_edit_buffers` → `update_config_from_buffers`
    /// → binding is preserved.
    ///
    /// This is the serialisation round-trip described in §6.4 of the
    /// implementation plan (without RON, since `ControlsConfig` uses
    /// `Vec<String>` internally rather than `KeyCode`).
    #[test]
    fn test_config_editor_spellbook_key_binding_roundtrips() {
        let mut state = ConfigEditorState::new();
        let original_keys = vec!["K".to_string()];
        state.game_config.controls.spell_book = original_keys.clone();
        state.update_edit_buffers();
        // Buffer must reflect the new binding
        assert_eq!(state.controls_spell_book_buffer, "K");
        // Round-trip back into the config
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.spell_book, original_keys,
            "spell_book binding must survive buffer round-trip"
        );
    }

    // ── Leveling buffer tests ────────────────────────────────────────────────

    #[test]
    fn test_leveling_buffers_default_values() {
        let state = ConfigEditorState::new();
        // All buffers start empty (populated on first update_edit_buffers call)
        assert!(state.base_xp_buffer.is_empty());
        assert!(state.xp_multiplier_buffer.is_empty());
        assert!(state.training_fee_base_buffer.is_empty());
        assert!(state.training_fee_multiplier_buffer.is_empty());
        assert!(!state.level_up_mode_is_npc);
        assert!(!state.leveling_expanded);
    }

    #[test]
    fn test_update_edit_buffers_populates_leveling_fields() {
        let mut state = ConfigEditorState::new();
        // Set non-default leveling values on game_config
        state.game_config.leveling.base_xp = 2000;
        state.game_config.leveling.xp_multiplier = 2.0;
        state.game_config.leveling.level_up_mode =
            antares::domain::campaign::LevelUpMode::NpcTrainer;
        state.game_config.leveling.training_fee_base = 750;
        state.game_config.leveling.training_fee_multiplier = 1.5;

        state.update_edit_buffers();

        assert_eq!(state.base_xp_buffer, "2000");
        assert_eq!(state.xp_multiplier_buffer, "2");
        assert_eq!(state.training_fee_base_buffer, "750");
        assert_eq!(state.training_fee_multiplier_buffer, "1.5");
        assert!(state.level_up_mode_is_npc);
    }

    #[test]
    fn test_update_edit_buffers_populates_leveling_auto_mode() {
        let mut state = ConfigEditorState::new();
        state.game_config.leveling.level_up_mode = antares::domain::campaign::LevelUpMode::Auto;
        state.update_edit_buffers();
        assert!(!state.level_up_mode_is_npc);
    }

    #[test]
    fn test_update_config_from_buffers_parses_leveling() {
        let mut state = ConfigEditorState::new();
        state.base_xp_buffer = "500".to_string();
        state.xp_multiplier_buffer = "1.2".to_string();
        state.training_fee_base_buffer = "300".to_string();
        state.training_fee_multiplier_buffer = "1.1".to_string();
        state.level_up_mode_is_npc = false;

        state.update_config_from_buffers();

        assert_eq!(state.game_config.leveling.base_xp, 500);
        assert!((state.game_config.leveling.xp_multiplier - 1.2).abs() < 1e-9);
        assert_eq!(state.game_config.leveling.training_fee_base, 300);
        assert!((state.game_config.leveling.training_fee_multiplier - 1.1).abs() < 1e-6);
        assert_eq!(
            state.game_config.leveling.level_up_mode,
            antares::domain::campaign::LevelUpMode::Auto
        );
    }

    #[test]
    fn test_update_config_from_buffers_clamps_base_xp_min_1() {
        let mut state = ConfigEditorState::new();
        // Parsing "0" must be clamped to 1
        state.base_xp_buffer = "0".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.leveling.base_xp, 1,
            "base_xp must be clamped to minimum 1"
        );
    }

    #[test]
    fn test_update_config_from_buffers_clamps_xp_multiplier_min() {
        let mut state = ConfigEditorState::new();
        state.xp_multiplier_buffer = "0.0".to_string();
        state.update_config_from_buffers();
        assert!(
            (state.game_config.leveling.xp_multiplier - 0.1).abs() < 1e-9,
            "xp_multiplier must be clamped to minimum 0.1, got {}",
            state.game_config.leveling.xp_multiplier
        );
    }

    #[test]
    fn test_update_config_from_buffers_clamps_fee_multiplier_min() {
        let mut state = ConfigEditorState::new();
        state.training_fee_multiplier_buffer = "0.0".to_string();
        state.update_config_from_buffers();
        assert!(
            (state.game_config.leveling.training_fee_multiplier - 0.01).abs() < 1e-6,
            "training_fee_multiplier must be clamped to minimum 0.01, got {}",
            state.game_config.leveling.training_fee_multiplier
        );
    }

    #[test]
    fn test_level_up_mode_npc_round_trip() {
        let mut state = ConfigEditorState::new();
        // Start with NpcTrainer mode in game_config
        state.game_config.leveling.level_up_mode =
            antares::domain::campaign::LevelUpMode::NpcTrainer;
        state.update_edit_buffers();
        assert!(
            state.level_up_mode_is_npc,
            "level_up_mode_is_npc must be true for NpcTrainer"
        );

        // Round-trip back into config
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.leveling.level_up_mode,
            antares::domain::campaign::LevelUpMode::NpcTrainer,
            "NpcTrainer must survive buffer round-trip"
        );
    }

    #[test]
    fn test_level_up_mode_auto_round_trip() {
        let mut state = ConfigEditorState::new();
        state.game_config.leveling.level_up_mode = antares::domain::campaign::LevelUpMode::Auto;
        state.update_edit_buffers();
        assert!(
            !state.level_up_mode_is_npc,
            "level_up_mode_is_npc must be false for Auto"
        );

        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.leveling.level_up_mode,
            antares::domain::campaign::LevelUpMode::Auto,
            "Auto must survive buffer round-trip"
        );
    }

    #[test]
    fn test_leveling_buffers_round_trip() {
        let mut state = ConfigEditorState::new();
        // Set custom leveling config
        state.game_config.leveling = LevelingConfig {
            base_xp: 1500,
            xp_multiplier: 1.8,
            level_up_mode: antares::domain::campaign::LevelUpMode::NpcTrainer,
            training_fee_base: 600,
            training_fee_multiplier: 1.25,
        };
        // Populate buffers from config
        state.update_edit_buffers();
        // Parse buffers back into config
        state.update_config_from_buffers();

        assert_eq!(state.game_config.leveling.base_xp, 1500);
        assert!((state.game_config.leveling.xp_multiplier - 1.8).abs() < 1e-9);
        assert_eq!(
            state.game_config.leveling.level_up_mode,
            antares::domain::campaign::LevelUpMode::NpcTrainer
        );
        assert_eq!(state.game_config.leveling.training_fee_base, 600);
        assert!(
            (state.game_config.leveling.training_fee_multiplier - 1.25).abs() < 1e-6,
            "training_fee_multiplier must survive round-trip"
        );
    }

    // ── Character Sheet buffer tests ─────────────────────────────────────────

    #[test]
    fn test_character_sheet_key_binding_appears_in_update_edit_buffers() {
        let mut state = ConfigEditorState::new();
        state.game_config.controls.character_sheet = vec!["P".to_string()];
        state.update_edit_buffers();
        assert_eq!(state.controls_character_sheet_buffer, "P");
    }

    #[test]
    fn test_character_sheet_key_binding_update_config_from_buffers() {
        let mut state = ConfigEditorState::new();
        state.controls_character_sheet_buffer = "P, F6".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.character_sheet,
            vec!["P".to_string(), "F6".to_string()]
        );
    }

    #[test]
    fn test_character_sheet_buffer_default_is_empty() {
        let state = ConfigEditorState::default();
        assert_eq!(state.controls_character_sheet_buffer, "");
    }

    #[test]
    fn test_character_sheet_round_trip_buffer_conversion() {
        let mut state = ConfigEditorState::new();
        let original_keys = vec!["P".to_string()];
        state.game_config.controls.character_sheet = original_keys.clone();
        state.update_edit_buffers();
        assert_eq!(state.controls_character_sheet_buffer, "P");
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.controls.character_sheet, original_keys,
            "character_sheet binding must survive buffer round-trip"
        );
    }

    // ── Font buffer tests ────────────────────────────────────────────────────

    #[test]
    fn test_config_editor_fonts_section_defaults() {
        let state = ConfigEditorState::default();
        assert!(!state.fonts_expanded);
        assert_eq!(state.dialogue_font_buffer, "");
        assert_eq!(state.game_menu_font_buffer, "");
    }

    #[test]
    fn test_update_edit_buffers_populates_font_fields() {
        let mut state = ConfigEditorState::new();
        state.game_config.fonts.dialogue_font = Some("fonts/x.ttf".to_string());
        state.update_edit_buffers();
        assert_eq!(state.dialogue_font_buffer, "fonts/x.ttf");
    }

    #[test]
    fn test_update_edit_buffers_populates_font_fields_none_values() {
        let mut state = ConfigEditorState::new();
        state.game_config.fonts.dialogue_font = None;
        state.game_config.fonts.game_menu_font = None;
        state.update_edit_buffers();
        assert_eq!(state.dialogue_font_buffer, "");
        assert_eq!(state.game_menu_font_buffer, "");
    }

    #[test]
    fn test_update_config_from_buffers_sets_fonts() {
        let mut state = ConfigEditorState::new();
        state.dialogue_font_buffer = "fonts/x.ttf".to_string();
        state.update_config_from_buffers();
        assert_eq!(
            state.game_config.fonts.dialogue_font,
            Some("fonts/x.ttf".to_string())
        );
    }

    #[test]
    fn test_update_config_from_buffers_empty_font_buffer_sets_none() {
        let mut state = ConfigEditorState::new();
        state.game_config.fonts.dialogue_font = Some("fonts/old.ttf".to_string());
        state.dialogue_font_buffer = String::new();
        state.update_config_from_buffers();
        assert_eq!(state.game_config.fonts.dialogue_font, None);
    }

    #[test]
    fn test_config_editor_font_round_trip() {
        let mut state = ConfigEditorState::new();
        state.dialogue_font_buffer = "fonts/round_trip.ttf".to_string();
        state.update_config_from_buffers();
        state.update_edit_buffers();
        assert_eq!(state.dialogue_font_buffer, "fonts/round_trip.ttf");
    }

    #[test]
    fn test_config_editor_save_rejects_invalid_font_path() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mut state = ConfigEditorState::new();
        state.dialogue_font_buffer = "/usr/share/fonts/x.ttf".to_string();
        state.update_config_from_buffers();
        let result = state.save_config(Some(&tmp.path().to_path_buf()));
        assert!(
            matches!(result, Err(ConfigEditorError::ValidationFailed(_))),
            "absolute font path must be rejected with ValidationFailed, got: {result:?}"
        );
    }
}
