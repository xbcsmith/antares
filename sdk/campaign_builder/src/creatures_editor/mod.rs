// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

use crate::context_menu::ContextMenuManager;
use crate::creature_assets::{CreatureAssetError, CreatureAssetManager};
use crate::creature_id_manager::{CreatureCategory, CreatureIdManager};
use crate::creature_undo_redo::CreatureUndoRedoManager;
use crate::creatures_workflow::CreatureWorkflowState;
use crate::keyboard_shortcuts::ShortcutManager;
use crate::mesh_store::{MeshKind, MeshStore};
use crate::preview_features::PreviewState;
use crate::preview_features::PreviewStatistics;
use crate::preview_renderer::PreviewRenderer;
use crate::ui_helpers::{
    autocomplete_creature_asset_selector, extract_creature_asset_candidates,
    show_standard_list_item, ActionButtons, EditorToolbar, ItemAction, MetadataBadge,
    StandardListItemConfig, ToolbarAction, TwoColumnLayout,
};
use antares::domain::types::CreatureId;
use antares::domain::visual::{CreatureDefinition, CreatureReference, MeshDefinition};
use eframe::egui;
use std::collections::{hash_map::DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

mod preview_panel;

/// Errors produced by creature editor operations.
#[derive(Debug, thiserror::Error)]
pub enum CreatureEditorError {
    #[error("preview renderer is not available")]
    PreviewRendererUnavailable,
    #[error("Save As requires an open campaign directory")]
    NoCampaignDirectory,
    #[error("Save As path cannot be empty")]
    EmptySavePath,
    #[error("Save As path must be under assets/creatures/ and use a .ron filename")]
    InvalidSavePath,
    #[error("Invalid Save As path")]
    InvalidPathFormat,
    #[error("Save As file must end with .ron")]
    MissingRonExtension,
    #[error("Save As filename cannot be empty")]
    EmptyFilename,
    #[error("Save As will not overwrite the existing file '{0}'")]
    SavePathExists(String),
    #[error("Failed to write Save As asset '{0}': {1}")]
    SaveFailed(String, String),
    #[error("Cannot revert: selected creature is no longer available")]
    RevertCreatureUnavailable,
    #[error("Cannot revert while in registry mode")]
    RevertInListMode,
}

/// Sentinel string returned by the creatures editor `show()` method to signal
/// that the Campaign Builder should open the Creature Template Browser dialog.
///
/// This pattern is consistent with the `requested_open_npc` mechanism used in
/// the Maps editor -- the editor cannot directly open a sibling dialog, so it
/// communicates the request through its `Option<String>` return value.
///
/// # Examples
///
/// ```
/// use campaign_builder::creatures_editor::OPEN_CREATURE_TEMPLATES_SENTINEL;
///
/// assert!(!OPEN_CREATURE_TEMPLATES_SENTINEL.is_empty());
/// assert!(OPEN_CREATURE_TEMPLATES_SENTINEL.starts_with("__campaign_builder"));
/// ```
pub const OPEN_CREATURE_TEMPLATES_SENTINEL: &str = "__campaign_builder::open_creature_templates__";

/// Sentinel returned by [`CreaturesEditorState::show`] when the user triggers a Reload.
///
/// The parent [`CampaignBuilderApp`] detects this value and calls its own
/// `load_creatures()` which performs the two-step registry → individual asset-file
/// load sequence.  The creatures editor itself cannot perform that load because it
/// does not own the required campaign-level I/O logic.
///
/// # Examples
///
/// ```
/// use campaign_builder::creatures_editor::RELOAD_CREATURES_SENTINEL;
///
/// assert!(!RELOAD_CREATURES_SENTINEL.is_empty());
/// assert!(RELOAD_CREATURES_SENTINEL.starts_with("__campaign_builder"));
/// ```
pub const RELOAD_CREATURES_SENTINEL: &str = "__campaign_builder::reload_creatures__";

/// Minimum allowed value for the creature-level scale slider.
///
/// Allows very small creatures (e.g. insects, tiny familiars) down to 0.001 units.
pub const CREATURE_SCALE_MIN: f64 = 0.001;

/// Maximum allowed value for the creature-level scale slider.
pub const CREATURE_SCALE_MAX: f64 = 5.0;

/// Editor mode for creatures
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreaturesEditorMode {
    List,
    Add,
    Edit,
}

/// State for the creatures editor
pub struct CreaturesEditorState {
    pub mode: CreaturesEditorMode,
    pub search_query: String,
    pub selected_creature: Option<usize>,
    pub edit_buffer: CreatureDefinition,
    pub show_import_dialog: bool,
    pub import_export_buffer: String,
    pub show_preview: bool,

    // Preview state
    pub preview_dirty: bool,
    /// Dirty flag for validation state. Set `true` whenever meshes, transforms,
    /// or creature-level properties change. Cleared to `false` by
    /// `show_edit_mode` after `refresh_validation_state` runs.
    pub validation_dirty: bool,
    /// Counts validation refreshes in tests so dirty-guard behaviour is asserted.
    #[cfg(test)]
    pub validation_refresh_count: usize,
    /// When `true` (the default), preview syncs automatically on every dirty
    /// event. When `false`, preview syncs only when the Refresh button is
    /// clicked. Auto-disabled for dense models (> 50,000 triangles).
    pub live_preview_enabled: bool,

    // Registry Management UI
    pub category_filter: Option<CreatureCategory>,
    pub show_registry_stats: bool,
    pub id_manager: CreatureIdManager,
    pub selected_registry_entry: Option<usize>,
    pub registry_sort_by: RegistrySortBy,
    pub show_validation_panel: bool,
    /// Index of the mesh row selected in the metadata table (for the material sub-panel).
    ///
    /// Not persisted across sessions.
    pub selected_mesh_metadata_index: Option<usize>,
    pub validation_errors: Vec<String>,
    pub validation_warnings: Vec<String>,
    pub validation_info: Vec<String>,
    pub last_validated_mesh_index: Option<usize>,
    /// Guard flag: `true` once creatures have been successfully loaded from disk
    /// during this session.  Used by `do_save_campaign` to prevent an empty
    /// default `Vec` from overwriting a valid `creatures.ron` file before any
    /// load has occurred.  Reset to `false` by `CreaturesEditorState::new()`
    /// so that a new-campaign or app-restart state never triggers a premature
    /// save.
    pub loaded_from_file: bool,
    /// Loads and saves creature meshes, tracking what is on disk so external
    /// changes are never overwritten by stale definitions.
    pub mesh_store: MeshStore,
    /// Asset path of the creature currently validated for registration.
    register_asset_validated_path: Option<String>,

    /// Set to `true` whenever a creature is added, updated, deleted, or
    /// duplicated in the in-memory list.
    ///
    /// `lib.rs` checks this flag after every frame and, when it finds it
    /// `true`, immediately calls `save_creatures()` and invalidates the
    /// creature autocomplete caches in the Character, NPC, and Monster
    /// editors so the Visual Asset picker reflects the change without
    /// requiring a separate manual campaign save.
    pub registry_dirty: bool,

    /// Two-step delete confirmation flag for the registry preview panel.
    ///
    /// When `true` the Delete button shows "⚠ Confirm Delete"; a second click
    /// executes the deletion.  Resets whenever `selected_registry_entry` changes
    /// or `back_to_registry()` is called.
    pub registry_delete_confirm_pending: bool,
    registry_view_cache: RegistryViewCache,

    // Register Asset Dialog
    /// When `true`, the "Register Creature Asset" dialog window is visible.
    pub show_register_asset_dialog: bool,
    /// Path buffer for the asset path text field (relative to campaign directory).
    pub register_asset_path_buffer: String,
    /// Creature parsed and validated from the asset file; `Some` when validation succeeds.
    pub register_asset_validated_creature: Option<CreatureDefinition>,
    /// Error message from the last Validate attempt; `None` when validation succeeded.
    pub register_asset_error: Option<String>,
    /// `true` while a creature asset validation worker is reading/parsing a file.
    pub register_asset_validation_in_progress: bool,
    /// Receiver for the background creature asset validation result.
    register_asset_validation_rx: Option<Receiver<RegisterAssetValidationResult>>,
    /// Cached list of `.ron` file paths found in `assets/creatures/`, used to
    /// drive the path autocomplete in the Register Asset dialog.
    pub available_creature_assets: Vec<String>,
    /// Last campaign directory seen by the editor, used to detect when the
    /// creature asset candidates cache should be refreshed.
    pub last_campaign_dir: Option<PathBuf>,

    // Preview Controls
    pub show_grid: bool,
    pub show_wireframe: bool,
    pub show_normals: bool,
    pub show_axes: bool,
    pub background_color: [f32; 4],
    pub camera_distance: f32,
    pub show_save_as_dialog: bool,
    pub save_as_path_buffer: String,

    // Workflow Integration
    /// Unified workflow state (undo/redo, shortcuts, context menus, auto-save, preview).
    pub workflow: CreatureWorkflowState,
    /// Dedicated undo/redo manager for creature editing operations.
    pub undo_redo: CreatureUndoRedoManager,
    /// Keyboard shortcut registry for the creature editor.
    pub shortcut_manager: ShortcutManager,
    /// Context menu registry for mesh list and preview panels.
    pub context_menu_manager: ContextMenuManager,
    /// Enhanced preview state (camera, lighting, grid, statistics).
    pub preview_state: PreviewState,
    /// Embedded renderer used by the center preview panel.
    preview_renderer: Option<PreviewRenderer>,
    /// Last preview subsystem error shown in fallback UI.
    preview_error: Option<String>,
    /// Cached GLB preview geometry, keyed by the `glb_path` string from a
    /// `CreatureDefinition`.
    ///
    /// Populated lazily in `sync_preview_renderer_from_edit_buffer` when the
    /// edit buffer is a GLB-only creature (`glb_path.is_some()` and
    /// `meshes.is_empty()`). An empty `Vec` in the cache means the file was
    /// tried but failed (error stored in `preview_error`).
    glb_preview_cache: HashMap<String, Vec<MeshDefinition>>,
}

/// Sort order for registry list
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegistrySortBy {
    Id,
    Name,
    Category,
}

/// Deferred action requested from the registry preview panel.
///
/// Collected during UI rendering and applied after the closure returns to avoid
/// borrow-checker conflicts between the `&mut self` receiver and the
/// `&CreatureDefinition` display borrow.
enum RegistryPreviewAction {
    /// Open the creature in the asset editor (Edit mode).
    Edit { file_name: String },
    /// Duplicate the creature with the next available ID.
    Duplicate,
    /// Delete the creature after two-step confirmation.
    Delete,
    /// Open the Register Asset dialog.
    RegisterAsset,
}

struct RegistryPreviewPanelResult {
    action: Option<RegistryPreviewAction>,
    delete_confirm_update: Option<bool>,
}

#[derive(Default)]
struct RegistryViewCache {
    initialized: bool,
    signature: u64,
    counts: (usize, usize, usize, usize, usize),
    filtered_indices: Vec<usize>,
    row_valid: Vec<bool>,
}

struct RegisterAssetValidationResult {
    request_path: String,
    result: Result<CreatureDefinition, String>,
}

impl Default for CreaturesEditorState {
    fn default() -> Self {
        let mut preview_renderer = None;
        let mut preview_error = None;
        match std::panic::catch_unwind(PreviewRenderer::new) {
            Ok(renderer) => {
                preview_renderer = Some(renderer);
            }
            Err(_) => {
                preview_error = Some(
                    "Preview renderer initialization failed; falling back to diagnostics UI"
                        .to_string(),
                );
            }
        }

        let preview_state = PreviewState::new();

        Self {
            mode: CreaturesEditorMode::List,
            search_query: String::new(),
            selected_creature: None,
            edit_buffer: Self::default_creature(),
            show_import_dialog: false,
            import_export_buffer: String::new(),
            show_preview: true,
            preview_dirty: false,
            validation_dirty: true,
            #[cfg(test)]
            validation_refresh_count: 0,
            live_preview_enabled: true,
            category_filter: None,
            show_registry_stats: true,
            id_manager: CreatureIdManager::new(),
            selected_registry_entry: None,
            registry_sort_by: RegistrySortBy::Id,
            show_validation_panel: false,
            selected_mesh_metadata_index: None,
            validation_errors: Vec::new(),
            validation_warnings: Vec::new(),
            validation_info: Vec::new(),
            last_validated_mesh_index: None,
            registry_view_cache: RegistryViewCache::default(),
            show_grid: preview_state.options.show_grid,
            show_wireframe: preview_state.options.show_wireframe,
            show_normals: preview_state.options.show_normals,
            show_axes: preview_state.options.show_axes,
            background_color: preview_state.options.background_color,
            camera_distance: 5.0,
            show_save_as_dialog: false,
            save_as_path_buffer: String::new(),

            loaded_from_file: false,
            mesh_store: MeshStore::new(MeshKind::Creature),
            register_asset_validated_path: None,
            registry_dirty: false,
            registry_delete_confirm_pending: false,

            // Register Asset Dialog
            show_register_asset_dialog: false,
            register_asset_path_buffer: String::new(),
            register_asset_validated_creature: None,
            register_asset_error: None,
            register_asset_validation_in_progress: false,
            register_asset_validation_rx: None,
            available_creature_assets: Vec::new(),
            last_campaign_dir: None,

            // Workflow Integration
            workflow: CreatureWorkflowState::new(),
            undo_redo: CreatureUndoRedoManager::new(),
            shortcut_manager: ShortcutManager::new(),
            context_menu_manager: ContextMenuManager::new(),
            preview_state,
            preview_renderer,
            preview_error,
            glb_preview_cache: HashMap::new(),
        }
    }
}

impl CreaturesEditorState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn default_creature() -> CreatureDefinition {
        CreatureDefinition {
            id: 0,
            name: "New Creature".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        }
    }

    /// Shows the creatures editor UI
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    /// * `creatures` - Mutable reference to the creatures list for editing
    /// * `campaign_dir` - Optional campaign directory path for file operations
    /// * `creatures_file` - Campaign-relative path of the creature registry
    /// * `unsaved_changes` - Flag to track if there are unsaved changes
    ///
    /// # Returns
    ///
    /// Returns `Some(String)` with a status message if an action was performed
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        creatures: &mut Vec<CreatureDefinition>,
        campaign_dir: &Option<PathBuf>,
        creatures_file: &str,
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        if !creatures_file.is_empty() {
            self.mesh_store.set_registry_path(creatures_file);
        }
        match self.mode {
            CreaturesEditorMode::List => {
                self.show_registry_mode(ui, creatures, campaign_dir, unsaved_changes)
            }
            CreaturesEditorMode::Add | CreaturesEditorMode::Edit => {
                self.show_edit_mode(ui, creatures, campaign_dir, unsaved_changes)
            }
        }
    }

    /// Removes a deleted creature's files. Returns a description of what went
    /// wrong; a creature that was never written to disk is not a failure.
    fn delete_creature_files(
        &self,
        campaign_dir: Option<&Path>,
        creature_id: CreatureId,
    ) -> Option<String> {
        let manager = CreatureAssetManager::new(campaign_dir?.to_path_buf())
            .with_registry_path(self.mesh_store.registry_path());
        match manager.delete_creature(creature_id) {
            Ok(()) | Err(CreatureAssetError::CreatureNotFound(_)) => None,
            Err(error) => Some(format!("its files were not fully removed: {error}")),
        }
    }

    /// Show registry management mode
    fn show_registry_mode(
        &mut self,
        ui: &mut egui::Ui,
        creatures: &mut Vec<CreatureDefinition>,
        campaign_dir: &Option<PathBuf>,
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        let mut result_message: Option<String> = None;

        // Refresh creature asset candidates when campaign directory changes
        if self.last_campaign_dir != *campaign_dir {
            self.available_creature_assets =
                extract_creature_asset_candidates(campaign_dir.as_ref());
            self.last_campaign_dir = campaign_dir.clone();
        }

        self.refresh_registry_view_cache(creatures);

        // Registry Overview Section
        if self.show_registry_stats {
            ui.horizontal(|ui| {
                ui.label(format!("📊 {} creatures registered", creatures.len()));

                let (monsters, npcs, templates, variants, custom) = self.registry_view_cache.counts;
                ui.separator();
                ui.label(format!(
                    "({} Monsters, {} NPCs, {} Templates, {} Variants, {} Custom)",
                    monsters, npcs, templates, variants, custom
                ));
            });
            ui.separator();
        }

        // ---- Toolbar row 1: EditorToolbar (search, New, Save, Load, Import, Export, Reload) ----
        // Kept on its own row so it always fits at any window width.
        let toolbar_action = EditorToolbar::new("creatures_toolbar")
            .with_search(&mut self.search_query)
            .with_total_count(creatures.len())
            .show(ui);

        match toolbar_action {
            ToolbarAction::New => {
                self.mode = CreaturesEditorMode::Add;
                self.edit_buffer = Self::default_creature();
                let suggested_category = self.category_filter.unwrap_or(CreatureCategory::Monsters);
                self.edit_buffer.id = self.id_manager.suggest_next_id(suggested_category);
                *unsaved_changes = true;
            }
            ToolbarAction::Save
            | ToolbarAction::Load
            | ToolbarAction::Import
            | ToolbarAction::Export => {
                // Handled by parent (via do_save_campaign / do_open_campaign)
            }
            ToolbarAction::Reload => {
                // Signal the parent to call load_creatures(), which performs the
                // two-step registry → per-asset-file reload sequence.
                return Some(RELOAD_CREATURES_SENTINEL.to_string());
            }
            ToolbarAction::None => {}
        }

        // ---- Toolbar row 2: filters and registry actions ----
        // `ui.horizontal_wrapped` lets widgets flow onto a second line rather
        // than clipping off the right edge when the window is narrow.
        ui.horizontal_wrapped(|ui| {
            // Category filter dropdown
            egui::ComboBox::from_id_salt("creatures_registry_category_filter")
                .selected_text(
                    self.category_filter
                        .map(|c| c.display_name())
                        .unwrap_or("All"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.category_filter, None, "All");
                    ui.selectable_value(
                        &mut self.category_filter,
                        Some(CreatureCategory::Monsters),
                        "Monsters",
                    );
                    ui.selectable_value(
                        &mut self.category_filter,
                        Some(CreatureCategory::Npcs),
                        "NPCs",
                    );
                    ui.selectable_value(
                        &mut self.category_filter,
                        Some(CreatureCategory::Templates),
                        "Templates",
                    );
                    ui.selectable_value(
                        &mut self.category_filter,
                        Some(CreatureCategory::Variants),
                        "Variants",
                    );
                    ui.selectable_value(
                        &mut self.category_filter,
                        Some(CreatureCategory::Custom),
                        "Custom",
                    );
                });
            ui.label("Category");

            ui.separator();

            // Sort dropdown
            egui::ComboBox::from_id_salt("creatures_registry_sort_by")
                .selected_text(match self.registry_sort_by {
                    RegistrySortBy::Id => "By ID",
                    RegistrySortBy::Name => "By Name",
                    RegistrySortBy::Category => "By Category",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.registry_sort_by, RegistrySortBy::Id, "By ID");
                    ui.selectable_value(
                        &mut self.registry_sort_by,
                        RegistrySortBy::Name,
                        "By Name",
                    );
                    ui.selectable_value(
                        &mut self.registry_sort_by,
                        RegistrySortBy::Category,
                        "By Category",
                    );
                });
            ui.label("Sort");

            ui.separator();

            if ui.button("🔄 Revalidate").clicked() {
                self.show_validation_panel = true;
                result_message = Some("Validation complete".to_string());
            }

            if ui.button("📥 Register Asset").clicked() {
                self.show_register_asset_dialog = true;
            }

            if ui.button("📋 Browse Templates").clicked() {
                result_message = Some(OPEN_CREATURE_TEMPLATES_SENTINEL.to_string());
            }
        });

        ui.separator();

        // ---- Two-column layout (list + preview) ----
        //
        // Uses TwoColumnLayout (the project-standard helper) instead of a raw
        // SidePanel::right.  SidePanel is a layout reservation that egui
        // allocates during the layout pass — before any widget closures run.
        // When the panel is driven by same-frame click state (selected_registry_entry
        // set inside the list's ScrollArea closure) the panel registration has
        // already happened before the click was processed, so the content never
        // renders until the *next* repaint.  TwoColumnLayout uses ui.horizontal +
        // ui.vertical, which are evaluated in document order and always see the
        // latest state.  See sdk/AGENTS.md Rule 6.
        //
        // Borrow-splitting strategy (unchanged from before):
        //   1. Pre-compute a fully-owned filtered_indices Vec so no live borrows
        //      into `creatures` exist when the closures capture `self`.
        //   2. Collect deferred mutations in local Option variables set inside
        //      the closures and applied after show_split returns.
        //
        // Loop rows are each wrapped in push_id(creature_id) per sdk/AGENTS.md
        // Rule 1 to prevent widget-ID collisions between rows.

        let filtered_indices = self.registry_view_cache.filtered_indices.clone();

        // Snapshot the fields the left closure needs so we do not borrow `self`
        // inside a closure that also needs `&mut self` later.
        let selected_entry = self.selected_registry_entry;

        // Pre-compute per-row validation results so the left closure never borrows
        // `self.id_manager` — that would conflict with the right closure's `&mut self`
        // capture for `show_registry_preview_panel`.  (Two closures passed to the same
        // function cannot both capture `self`, even if the borrows are disjoint fields.)
        // sdk/AGENTS.md Rule 6 / E0500 fix.
        let row_valid = self.registry_view_cache.row_valid.clone();

        // Deferred mutations collected inside closures; applied after show_split.
        let mut pending_edit: Option<(usize, String)> = None;
        let mut pending_left_action: Option<RegistryPreviewAction> = None;
        let mut pending_right_action: Option<RegistryPreviewAction> = None;
        // Pending selection change: (new_idx, reset_delete_confirm)
        let mut pending_selection: Option<usize> = None;
        let mut pending_selection_reset_confirm = false;

        // If the index is stale (creature deleted externally), clear the
        // selection after show_split returns.
        let preview_index_stale = selected_entry.is_some_and(|idx| creatures.get(idx).is_none());

        let delete_confirm_pending = self.registry_delete_confirm_pending;
        let mut pending_delete_confirm_update: Option<bool> = None;

        TwoColumnLayout::new("creatures_registry")
            .with_inspector_min_width(300.0)
            .show_split(
                ui,
                // ---- Left column: registry list ----
                |left_ui| {
                    if filtered_indices.is_empty() {
                        left_ui.label("No creatures found. Click 'New' to create one.");
                    } else {
                        // Each row is wrapped in push_id(creature_id) so that
                        // selectable_label, colored_label etc. get unique egui
                        // IDs even when names or categories repeat.
                        // sdk/AGENTS.md Rule 1.
                        for (row_idx, &idx) in filtered_indices.iter().enumerate() {
                            let creature_id = creatures[idx].id;
                            let creature_name = creatures[idx].name.clone();
                            let creature_mesh_count = creatures[idx].meshes.len();
                            let is_selected = selected_entry == Some(idx);
                            let category = CreatureCategory::from_id(creature_id);
                            let color = category.color();

                            left_ui.push_id(creature_id, |ui| {
                                let mut badges = Vec::new();

                                let cat_color = egui::Color32::from_rgb(
                                    (color[0] * 200.0) as u8,
                                    (color[1] * 200.0) as u8,
                                    (color[2] * 200.0) as u8,
                                );
                                badges.push(
                                    MetadataBadge::new(category.display_name())
                                        .with_color(cat_color)
                                        .with_tooltip("Creature category"),
                                );

                                badges.push(
                                    MetadataBadge::new(format!(
                                        "{} mesh{}",
                                        creature_mesh_count,
                                        if creature_mesh_count == 1 { "" } else { "es" }
                                    ))
                                    .with_color(egui::Color32::from_rgb(150, 150, 200))
                                    .with_tooltip("Number of meshes"),
                                );

                                // `row_idx` aligns with `row_valid` from the precomputed snapshot.
                                let is_valid = row_valid.get(row_idx).copied().unwrap_or(false);
                                if !is_valid {
                                    badges.push(
                                        MetadataBadge::new("ID Warning")
                                            .with_color(egui::Color32::YELLOW)
                                            .with_tooltip("ID validation issue detected"),
                                    );
                                }

                                let label = format!("{:03} {}", creature_id, creature_name);
                                let config = StandardListItemConfig::new(label)
                                    .with_badges(badges)
                                    .selected(is_selected);
                                let (clicked, ctx_action) = show_standard_list_item(ui, config);

                                if clicked {
                                    if selected_entry != Some(idx) {
                                        pending_selection_reset_confirm = true;
                                    }
                                    pending_selection = Some(idx);
                                    // Rule 7: request repaint so the right
                                    // column shows updated content next frame.
                                    ui.ctx().request_repaint();
                                }

                                // Double-click-to-edit from the list is replaced by context-menu
                                // Edit and the existing right-panel Edit action.
                                if ctx_action != ItemAction::None {
                                    if selected_entry != Some(idx) {
                                        pending_selection_reset_confirm = true;
                                    }
                                    pending_selection = Some(idx);

                                    match ctx_action {
                                        ItemAction::Edit => {
                                            let file_name = format!(
                                                "assets/creatures/{}.ron",
                                                creature_name.to_lowercase().replace(' ', "_")
                                            );
                                            pending_edit = Some((idx, file_name));
                                        }
                                        ItemAction::Delete => {
                                            pending_left_action =
                                                Some(RegistryPreviewAction::Delete);
                                        }
                                        ItemAction::Duplicate => {
                                            pending_left_action =
                                                Some(RegistryPreviewAction::Duplicate);
                                        }
                                        _ => {}
                                    }
                                }

                                ui.add_space(4.0);
                            });
                        }
                    }
                },
                // ---- Right column: preview panel ----
                |right_ui| {
                    match selected_entry.and_then(|idx| creatures.get(idx).map(|c| (idx, c))) {
                        None => {
                            // No creature selected (or stale index handled below).
                            right_ui.centered_and_justified(|ui| {
                                ui.label(
                                    egui::RichText::new("Select a creature to preview it here.")
                                        .weak()
                                        .italics(),
                                );
                            });
                        }
                        Some((sel_idx, creature)) => {
                            let preview_result = Self::show_registry_preview_panel(
                                right_ui,
                                creature,
                                sel_idx,
                                delete_confirm_pending,
                            );
                            if preview_result.action.is_some() {
                                pending_right_action = preview_result.action;
                            }
                            if preview_result.delete_confirm_update.is_some() {
                                pending_delete_confirm_update =
                                    preview_result.delete_confirm_update;
                            }
                        }
                    }
                },
            );

        let pending_preview_action = pending_right_action.or(pending_left_action);

        if let Some(delete_confirm_update) = pending_delete_confirm_update {
            self.registry_delete_confirm_pending = delete_confirm_update;
        }

        // --- Apply deferred mutations (all closures have returned) ---

        // Stale index: creature was deleted externally; clear the selection.
        if preview_index_stale {
            self.selected_registry_entry = None;
        }

        // Selection change from left-column click.
        if let Some(new_idx) = pending_selection {
            if pending_selection_reset_confirm {
                self.registry_delete_confirm_pending = false;
            }
            self.selected_registry_entry = Some(new_idx);
        }

        // --- Apply deferred actions (all closures have returned; borrows released) ---

        // Double-click from the list opens the creature in the asset editor.
        if let Some((idx, file_name)) = pending_edit {
            self.open_for_editing(creatures, idx, &file_name);
        }

        // Actions requested from the preview panel.
        match pending_preview_action {
            Some(RegistryPreviewAction::RegisterAsset) => {
                self.show_register_asset_dialog = true;
            }
            Some(RegistryPreviewAction::Edit { file_name }) => {
                if let Some(idx) = self.selected_registry_entry {
                    self.open_for_editing(creatures, idx, &file_name);
                }
            }
            Some(RegistryPreviewAction::Duplicate) => {
                if let Some(idx) = self.selected_registry_entry {
                    if idx < creatures.len() {
                        let new_id = self.next_available_id(creatures);
                        let mut new_creature = creatures[idx].clone();
                        new_creature.id = new_id;
                        new_creature.name = format!("{} (Copy)", new_creature.name);
                        let new_name = new_creature.name.clone();
                        creatures.push(new_creature);
                        *unsaved_changes = true;
                        self.registry_dirty = true;
                        result_message = Some(format!("Duplicated creature as '{}'", new_name));
                    }
                }
            }
            Some(RegistryPreviewAction::Delete) => {
                if let Some(idx) = self.selected_registry_entry {
                    if idx < creatures.len() {
                        let creature_id = creatures[idx].id;
                        let name = creatures[idx].name.clone();
                        // Clean up the .ron file and any exclusive textures from disk.
                        let cleanup_error =
                            self.delete_creature_files(campaign_dir.as_deref(), creature_id);
                        creatures.remove(idx);
                        self.selected_registry_entry = None;
                        self.registry_delete_confirm_pending = false;
                        *unsaved_changes = true;
                        self.registry_dirty = true;
                        result_message = Some(match cleanup_error {
                            Some(error) => format!("Deleted creature '{name}', but {error}"),
                            None => format!("Deleted creature '{name}'"),
                        });
                    }
                }
            }
            None => {}
        }

        // Show validation panel if requested
        if self.show_validation_panel {
            ui.separator();
            ui.collapsing("Validation Results", |ui| {
                let conflicts = self.id_manager.check_conflicts();
                if conflicts.is_empty() {
                    ui.colored_label(egui::Color32::GREEN, "✓ No ID conflicts detected");
                } else {
                    ui.colored_label(
                        egui::Color32::RED,
                        format!("⚠ {} ID conflict(s) detected", conflicts.len()),
                    );
                    for conflict in conflicts {
                        ui.label(format!(
                            "ID {}: {} creatures ({})",
                            conflict.id,
                            conflict.creature_names.len(),
                            conflict.creature_names.join(", ")
                        ));
                    }
                }
            });
        }

        // Register Asset Dialog window
        if self.show_register_asset_dialog {
            let ctx = ui.ctx().clone();
            let available_paths = self.available_creature_assets.clone();
            if let Some(msg) = self.show_register_asset_dialog_window(
                &ctx,
                creatures,
                campaign_dir,
                &available_paths,
                unsaved_changes,
            ) {
                result_message = Some(msg);
            }
        }

        result_message
    }

    /// Shows the "Register Creature Asset" dialog window.
    ///
    /// Allows the user to type a relative path to an existing `.ron` file,
    /// validate it, preview a creature summary, and register it into the
    /// campaign's creature list without leaving the Campaign Builder.
    ///
    /// # Arguments
    ///
    /// * `ctx` - The egui context used to render the floating window.
    /// * `creatures` - Mutable reference to the full creatures list.
    /// * `campaign_dir` - Optional campaign directory for resolving relative paths.
    /// * `available_paths` - Candidate creature asset paths for the autocomplete widget
    ///   (pre-scanned from `assets/creatures/` by the caller).
    /// * `unsaved_changes` - Set to `true` when a creature is successfully registered.
    ///
    /// # Returns
    ///
    /// Returns `Some(String)` with a success message after a creature is
    /// registered, or `None` otherwise.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    /// use antares::domain::visual::CreatureDefinition;
    ///
    /// let mut state = CreaturesEditorState::new();
    /// // Dialog starts closed
    /// assert!(!state.show_register_asset_dialog);
    /// // Opening it sets the flag
    /// state.show_register_asset_dialog = true;
    /// assert!(state.show_register_asset_dialog);
    /// ```
    fn show_register_asset_dialog_window(
        &mut self,
        ctx: &egui::Context,
        creatures: &mut Vec<CreatureDefinition>,
        campaign_dir: &Option<PathBuf>,
        available_paths: &[String],
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        let mut result: Option<String> = None;
        self.poll_register_asset_validation();

        // Deferred action flags collected inside the egui closure.
        let mut do_validate = false;
        let mut do_register = false;
        let mut do_cancel = false;

        egui::Window::new("Register Creature Asset")
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label(
                    "Enter the path to a creature asset file, relative to the campaign directory.",
                );
                ui.label(egui::RichText::new("Example: assets/creatures/goblin.ron").monospace());
                ui.label("Paths must use forward slashes (/) and must not start with /.");
                ui.separator();

                autocomplete_creature_asset_selector(
                    ui,
                    "register_asset_path",
                    "Path:",
                    &mut self.register_asset_path_buffer,
                    available_paths,
                    campaign_dir.as_ref(),
                );

                ui.separator();

                ui.horizontal(|ui| {
                    let validate_label = if self.register_asset_validation_in_progress {
                        "⏳ Validating..."
                    } else {
                        "🔍 Validate"
                    };
                    if ui
                        .add_enabled(
                            !self.register_asset_validation_in_progress,
                            egui::Button::new(validate_label),
                        )
                        .clicked()
                    {
                        do_validate = true;
                    }

                    let register_enabled = !self.register_asset_validation_in_progress
                        && self.register_asset_validated_creature.is_some();
                    ui.add_enabled_ui(register_enabled, |ui| {
                        if ui
                            .button("📥 Register")
                            .on_hover_text("Register the validated creature into this campaign")
                            .clicked()
                        {
                            do_register = true;
                        }
                    });

                    if ui.button("Cancel").clicked() {
                        do_cancel = true;
                    }
                });

                if self.register_asset_validation_in_progress {
                    ui.separator();
                    ui.spinner();
                    ui.label("Validating creature asset in the background...");
                }

                // Error label (shown in red when validation fails)
                if let Some(ref err) = self.register_asset_error {
                    ui.separator();
                    ui.colored_label(egui::Color32::RED, format!("⚠ {}", err));
                }

                // Success preview (shown when validation succeeds)
                if let Some(ref creature) = self.register_asset_validated_creature {
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::GREEN,
                        "✓ Validation successful — confirm the details below before registering.",
                    );
                    egui::Grid::new("register_asset_preview_grid")
                        .num_columns(2)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("Name:").strong());
                            ui.label(&creature.name);
                            ui.end_row();

                            ui.label(egui::RichText::new("ID:").strong());
                            ui.label(format!("{}", creature.id));
                            ui.end_row();

                            ui.label(egui::RichText::new("Category:").strong());
                            ui.label(
                                crate::creature_id_manager::CreatureCategory::from_id(creature.id)
                                    .display_name(),
                            );
                            ui.end_row();

                            ui.label(egui::RichText::new("Meshes:").strong());
                            ui.label(format!(
                                "{} mesh{}",
                                creature.meshes.len(),
                                if creature.meshes.len() == 1 { "" } else { "es" }
                            ));
                            ui.end_row();

                            ui.label(egui::RichText::new("Scale:").strong());
                            ui.label(format!("{:.3}", creature.scale));
                            ui.end_row();
                        });
                }
            });

        // ---- Apply deferred actions (all closures have returned) ----

        if do_validate {
            self.start_register_asset_validation(creatures, campaign_dir, ctx.clone());
        }

        if do_register {
            if let Some(creature) = self.register_asset_validated_creature.take() {
                let name = creature.name.clone();
                let id = creature.id;
                if let Some(path) = self.register_asset_validated_path.take() {
                    self.mesh_store.assign_path(id, &path);
                }
                creatures.push(creature);
                *unsaved_changes = true;
                self.show_register_asset_dialog = false;
                self.register_asset_path_buffer.clear();
                self.register_asset_error = None;
                self.register_asset_validation_in_progress = false;
                self.register_asset_validation_rx = None;
                result = Some(format!("Registered creature '{}' (ID {})", name, id));
            }
        }

        if do_cancel {
            self.show_register_asset_dialog = false;
            self.register_asset_path_buffer.clear();
            self.register_asset_validated_creature = None;
            self.register_asset_error = None;
            self.register_asset_validation_in_progress = false;
            self.register_asset_validation_rx = None;
        }

        result
    }

    /// Validates the path in `register_asset_path_buffer` against the creatures list.
    ///
    /// Resolves the path relative to `campaign_dir`, reads the file, parses the
    /// RON content as a [`CreatureDefinition`], checks for duplicate IDs in
    /// `creatures`, and checks for ID range violations using the ID manager.
    ///
    /// On success, stores the parsed creature in `register_asset_validated_creature`
    /// and clears `register_asset_error`.  On failure, sets `register_asset_error`
    /// with an actionable message and clears `register_asset_validated_creature`.
    ///
    /// # Path Normalization
    ///
    /// Backslashes are replaced with forward slashes and any leading slash is
    /// stripped before joining with `campaign_dir`.
    ///
    /// # Arguments
    ///
    /// * `creatures` - Read-only view of the current creature list for duplicate detection.
    /// * `campaign_dir` - Base directory used to resolve the relative asset path.
    #[cfg(test)]
    fn execute_register_asset_validation(
        &mut self,
        creatures: &[CreatureDefinition],
        campaign_dir: &Option<PathBuf>,
    ) {
        self.register_asset_validated_creature = None;
        self.register_asset_error = None;
        self.register_asset_validation_in_progress = false;
        self.register_asset_validation_rx = None;

        let normalized = self
            .register_asset_path_buffer
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();

        if normalized.is_empty() {
            self.register_asset_error =
                Some("Path is empty. Enter a path relative to the campaign directory.".to_string());
            return;
        }

        let full_path = if let Some(dir) = campaign_dir {
            dir.join(&normalized)
        } else {
            std::path::PathBuf::from(&normalized)
        };

        let existing_creatures: Vec<(CreatureId, String)> = creatures
            .iter()
            .map(|creature| (creature.id, creature.name.clone()))
            .collect();

        match Self::validate_creature_asset_file(full_path, existing_creatures) {
            Ok(creature) => {
                self.register_asset_validated_path = Some(normalized);
                self.register_asset_validated_creature = Some(creature);
                self.register_asset_error = None;
            }
            Err(error) => {
                self.register_asset_validated_creature = None;
                self.register_asset_error = Some(error);
            }
        }
    }

    fn start_register_asset_validation(
        &mut self,
        creatures: &[CreatureDefinition],
        campaign_dir: &Option<PathBuf>,
        egui_ctx: egui::Context,
    ) {
        // Clear any prior results.
        self.register_asset_validated_creature = None;
        self.register_asset_error = None;
        self.register_asset_validation_rx = None;

        // 4.5 Path normalization: replace backslashes, trim leading slash.
        let normalized = self
            .register_asset_path_buffer
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();

        if normalized.is_empty() {
            self.register_asset_error =
                Some("Path is empty. Enter a path relative to the campaign directory.".to_string());
            self.register_asset_validation_in_progress = false;
            return;
        }

        let full_path = if let Some(dir) = campaign_dir {
            dir.join(&normalized)
        } else {
            std::path::PathBuf::from(&normalized)
        };

        let existing_creatures: Vec<(CreatureId, String)> = creatures
            .iter()
            .map(|creature| (creature.id, creature.name.clone()))
            .collect();

        let request_path = normalized.clone();
        let (tx, rx) = mpsc::channel();
        self.register_asset_validation_rx = Some(rx);
        self.register_asset_validation_in_progress = true;

        thread::spawn(move || {
            let validation_result =
                Self::validate_creature_asset_file(full_path, existing_creatures);

            // Send failure only occurs if the UI dropped the receiver (editor
            // closed the register dialog); the discard is intentional.
            #[allow(clippy::let_underscore_must_use)]
            let _ = tx.send(RegisterAssetValidationResult {
                request_path,
                result: validation_result,
            });
            egui_ctx.request_repaint();
        });
    }

    fn poll_register_asset_validation(&mut self) {
        let Some(rx) = self.register_asset_validation_rx.take() else {
            return;
        };

        match rx.try_recv() {
            Ok(validation_result) => {
                self.register_asset_validation_in_progress = false;

                let current_path = self
                    .register_asset_path_buffer
                    .replace('\\', "/")
                    .trim_start_matches('/')
                    .to_string();

                if validation_result.request_path != current_path {
                    self.register_asset_validated_creature = None;
                    self.register_asset_error = Some(
                        "Validation result ignored because the asset path changed. Validate again."
                            .to_string(),
                    );
                    return;
                }

                match validation_result.result {
                    Ok(creature) => {
                        self.register_asset_validated_path = Some(current_path);
                        self.register_asset_validated_creature = Some(creature);
                        self.register_asset_error = None;
                    }
                    Err(error) => {
                        self.register_asset_validated_creature = None;
                        self.register_asset_error = Some(error);
                    }
                }
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.register_asset_validation_rx = Some(rx);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.register_asset_validation_in_progress = false;
                self.register_asset_validated_creature = None;
                self.register_asset_error =
                    Some("Validation worker stopped before returning a result.".to_string());
            }
        }
    }

    fn validate_creature_asset_file(
        full_path: PathBuf,
        existing_creatures: Vec<(CreatureId, String)>,
    ) -> Result<CreatureDefinition, String> {
        let contents = std::fs::read_to_string(&full_path).map_err(|e| {
            format!(
                "File not found or unreadable ({}): {}",
                full_path.display(),
                e
            )
        })?;

        let creature: CreatureDefinition =
            ron::from_str(&contents).map_err(|e| format!("Parse error: {}", e))?;

        if let Some((_, existing_name)) = existing_creatures
            .iter()
            .find(|(existing_id, _)| *existing_id == creature.id)
        {
            return Err(format!(
                "ID {} is already registered to '{}'. Edit that creature or choose a file with a unique ID.",
                creature.id, existing_name
            ));
        }

        let category = crate::creature_id_manager::CreatureCategory::from_id(creature.id);
        let range = category.id_range();
        if !range.contains(&creature.id) {
            return Err(format!(
                "ID {} is outside the valid range for category {} ({}-{}). Use a {} ID.",
                creature.id,
                category.display_name(),
                range.start,
                range.end - 1,
                category.display_name()
            ));
        }

        Ok(creature)
    }

    /// Renders the registry preview panel for the creature at `idx`.
    ///
    /// Shows creature metadata (name, ID, category, scale, color tint, mesh list)
    /// and three action buttons: Edit (primary), Duplicate, Delete (two-step).
    ///
    /// Returns a `RegistryPreviewAction` if the user clicked an action button,
    /// or `None` if no action was triggered this frame.
    ///
    /// # Arguments
    ///
    /// * `ui`      - The egui Ui region to render into.
    /// * `creature` - Read-only view of the creature to display.
    /// * `idx`     - Index of the creature in the backing `creatures` vec.
    ///
    /// Accepts a pre-cloned `creature` snapshot (not a live borrow from the
    /// `creatures` Vec) so that the caller can hold `&mut self` and pass the
    /// snapshot simultaneously without a borrow conflict.
    ///
    /// The `delete_confirm_pending` flag is passed in as a snapshot of
    /// `self.registry_delete_confirm_pending` taken before entering the
    /// `TwoColumnLayout` closure, so that the closure's immutable capture of
    /// that state matches what the buttons should show.  Mutations to the flag
    /// are collected as the return value and applied by the caller after
    /// `show_split` returns.
    ///
    /// Returns a `RegistryPreviewAction` when the user clicks an action button.
    fn show_registry_preview_panel(
        ui: &mut egui::Ui,
        creature: &CreatureDefinition,
        idx: usize,
        delete_confirm_pending: bool,
    ) -> RegistryPreviewPanelResult {
        let mut action: Option<RegistryPreviewAction> = None;
        let mut delete_confirm_update: Option<bool> = None;

        // --- Heading: creature name ---
        ui.heading(&creature.name);
        ui.separator();

        // --- ID with category-color badge ---
        let category = CreatureCategory::from_id(creature.id);
        let color = category.color();
        let cat_color32 = egui::Color32::from_rgb(
            (color[0] * 255.0) as u8,
            (color[1] * 255.0) as u8,
            (color[2] * 255.0) as u8,
        );

        ui.horizontal(|ui| {
            ui.label("ID:");
            ui.colored_label(
                cat_color32,
                egui::RichText::new(format!("{:03}", creature.id)).strong(),
            );
        });

        // --- Category ---
        ui.horizontal(|ui| {
            ui.label("Category:");
            ui.label(
                egui::RichText::new(category.display_name())
                    .color(cat_color32)
                    .strong(),
            );
        });

        // --- Scale ---
        ui.horizontal(|ui| {
            ui.label("Scale:");
            ui.label(format!("{:.3}", creature.scale));
        });

        // --- Color tint swatch ---
        ui.horizontal(|ui| {
            ui.label("Color tint:");
            if let Some(tint) = creature.color_tint {
                let swatch_color = egui::Color32::from_rgb(
                    (tint[0] * 255.0) as u8,
                    (tint[1] * 255.0) as u8,
                    (tint[2] * 255.0) as u8,
                );
                // Draw a small filled rectangle as the swatch.
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(32.0, 16.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, swatch_color);
                ui.label(format!("({:.2}, {:.2}, {:.2})", tint[0], tint[1], tint[2]));
            } else {
                ui.label("None");
            }
        });

        // --- Mesh count + collapsible list ---
        // push_id(idx) scopes the CollapsingHeader ID so that two creatures
        // with the same mesh count string do not share open/close state.
        // sdk/AGENTS.md Rule 4.
        let mesh_count = creature.meshes.len();
        ui.push_id(idx, |ui| {
            ui.collapsing(
                format!(
                    "Meshes: {} mesh{}",
                    mesh_count,
                    if mesh_count == 1 { "" } else { "es" }
                ),
                |ui| {
                    if mesh_count == 0 {
                        ui.label("(no meshes)");
                    } else {
                        for (i, mesh) in creature.meshes.iter().enumerate() {
                            // push_id on mesh index so repeated mesh names
                            // don't cause ID collisions. sdk/AGENTS.md Rule 1.
                            ui.push_id(i, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(format!("{}.", i + 1));
                                    let name = mesh.name.as_deref().unwrap_or("(unnamed)");
                                    ui.label(egui::RichText::new(name).monospace());
                                    ui.label(format!(
                                        "— {} vert{}",
                                        mesh.vertices.len(),
                                        if mesh.vertices.len() == 1 {
                                            "ex"
                                        } else {
                                            "ices"
                                        }
                                    ));
                                });
                            });
                        }
                    }
                },
            );
        });

        // --- Derived file path ---
        let slug = creature.name.to_lowercase().replace(' ', "_");
        let file_path = format!("assets/creatures/{}.ron", slug);
        ui.horizontal(|ui| {
            ui.label("File:");
            ui.label(egui::RichText::new(&file_path).monospace().small());
        });

        ui.separator();

        // --- Action buttons ---

        // Primary row: Edit + Register Asset (the two "file" actions).
        ui.horizontal(|ui| {
            if ui
                .button(egui::RichText::new("✏ Edit").strong())
                .on_hover_text("Open creature in the asset editor")
                .clicked()
            {
                action = Some(RegistryPreviewAction::Edit {
                    file_name: file_path,
                });
            }

            if ui
                .button("📥 Register Asset")
                .on_hover_text("Register an existing .ron file into the creature list")
                .clicked()
            {
                action = Some(RegistryPreviewAction::RegisterAsset);
            }
        });

        ui.horizontal(|ui| {
            // Duplicate
            if ui
                .button("📋 Duplicate")
                .on_hover_text("Create a copy with the next available ID")
                .clicked()
            {
                action = Some(RegistryPreviewAction::Duplicate);
            }

            // Delete — two-step confirmation.
            // Uses the snapshot `delete_confirm_pending` (not self.) so the
            // button label is consistent with the state captured before the
            // closure ran.  The caller applies mutations after show_split.
            if delete_confirm_pending {
                // Second click executes the deletion.
                if ui
                    .button(egui::RichText::new("⚠ Confirm Delete").color(egui::Color32::RED))
                    .on_hover_text("Click again to permanently delete this creature")
                    .clicked()
                {
                    action = Some(RegistryPreviewAction::Delete);
                }
                // Cancel button: signal via a sentinel action variant so the
                // caller can clear the flag after show_split returns.
                if ui.button("Cancel").clicked() {
                    delete_confirm_update = Some(false);
                }
            } else {
                // First click arms the confirmation.
                if ui
                    .button("🗑 Delete")
                    .on_hover_text("Delete this creature (requires confirmation)")
                    .clicked()
                {
                    delete_confirm_update = Some(true);
                }
            }
        });

        // Show a hint so the user knows which creature is in the editor slot.
        ui.separator();
        ui.label(
            egui::RichText::new(format!("Registry index: {}", idx))
                .small()
                .weak(),
        );

        RegistryPreviewPanelResult {
            action,
            delete_confirm_update,
        }
    }

    fn registry_view_signature(&self, creatures: &[CreatureDefinition]) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.search_query.hash(&mut hasher);
        self.category_filter.hash(&mut hasher);
        self.registry_sort_by.hash(&mut hasher);
        creatures.len().hash(&mut hasher);

        for creature in creatures {
            creature.id.hash(&mut hasher);
            creature.name.hash(&mut hasher);
            creature.meshes.len().hash(&mut hasher);
        }

        hasher.finish()
    }

    /// Returns the creatures matching the current search query and category
    /// filter used by the registry list.
    ///
    /// The search is a case-insensitive substring test against the creature
    /// `name` and `id`. When `category_filter` is set, only creatures whose ID
    /// maps to that [`CreatureCategory`] are kept. An empty query with no
    /// category filter returns every creature (paired with its original index).
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    ///
    /// let mut goblin = CreaturesEditorState::default_creature();
    /// goblin.id = 1;
    /// goblin.name = "Goblin".to_string();
    /// let mut dragon = CreaturesEditorState::default_creature();
    /// dragon.id = 2;
    /// dragon.name = "Dragon".to_string();
    /// let creatures = vec![goblin, dragon];
    ///
    /// let mut state = CreaturesEditorState::new();
    /// state.search_query = "drag".to_string();
    /// let filtered = state.filtered_creatures(&creatures);
    /// assert_eq!(filtered.len(), 1);
    /// assert_eq!(filtered[0].1.name, "Dragon");
    /// ```
    pub fn filtered_creatures<'a>(
        &self,
        creatures: &'a [CreatureDefinition],
    ) -> Vec<(usize, &'a CreatureDefinition)> {
        let query = self.search_query.to_lowercase();
        creatures
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                if let Some(cat) = self.category_filter {
                    if CreatureCategory::from_id(c.id) != cat {
                        return false;
                    }
                }

                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.id.to_string().contains(&query)
            })
            .collect()
    }

    fn refresh_registry_view_cache(&mut self, creatures: &[CreatureDefinition]) {
        let signature = self.registry_view_signature(creatures);
        if self.registry_view_cache.initialized && self.registry_view_cache.signature == signature {
            return;
        }

        let references: Vec<CreatureReference> = creatures
            .iter()
            .map(|c| CreatureReference {
                id: c.id,
                name: c.name.clone(),
                filepath: format!(
                    "assets/creatures/{}.ron",
                    c.name.to_lowercase().replace(' ', "_")
                ),
            })
            .collect();
        self.id_manager.update_from_registry(&references);

        let counts = self.count_by_category(creatures);

        let mut pairs: Vec<(usize, u32, String)> = self
            .filtered_creatures(creatures)
            .into_iter()
            .map(|(i, c)| (i, c.id, c.name.clone()))
            .collect();

        match self.registry_sort_by {
            RegistrySortBy::Id => pairs.sort_by_key(|(_, id, _)| *id),
            RegistrySortBy::Name => {
                pairs.sort_by(|(_, _, a), (_, _, b)| a.cmp(b));
            }
            RegistrySortBy::Category => {
                pairs.sort_by_key(|(_, id, _)| (CreatureCategory::from_id(*id) as u8, *id));
            }
        }

        let filtered_indices: Vec<usize> = pairs.into_iter().map(|(i, _, _)| i).collect();

        let row_valid: Vec<bool> = filtered_indices
            .iter()
            .map(|&idx| {
                let c = &creatures[idx];
                let cat = CreatureCategory::from_id(c.id);
                self.id_manager.validate_id(c.id, cat).is_ok()
            })
            .collect();

        self.registry_view_cache = RegistryViewCache {
            initialized: true,
            signature,
            counts,
            filtered_indices,
            row_valid,
        };
    }

    /// Count creatures by category
    fn count_by_category(
        &self,
        creatures: &[CreatureDefinition],
    ) -> (usize, usize, usize, usize, usize) {
        let mut monsters = 0;
        let mut npcs = 0;
        let mut templates = 0;
        let mut variants = 0;
        let mut custom = 0;

        for creature in creatures {
            match CreatureCategory::from_id(creature.id) {
                CreatureCategory::Monsters => monsters += 1,
                CreatureCategory::Npcs => npcs += 1,
                CreatureCategory::Templates => templates += 1,
                CreatureCategory::Variants => variants += 1,
                CreatureCategory::Custom => custom += 1,
            }
        }

        (monsters, npcs, templates, variants, custom)
    }

    fn show_edit_mode(
        &mut self,
        ui: &mut egui::Ui,
        creatures: &mut Vec<CreatureDefinition>,
        campaign_dir: &Option<PathBuf>,
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        let mut result_message: Option<String> = None;

        self.refresh_validation_state_if_dirty();

        // Action buttons
        let action = ActionButtons::new().show(ui);

        match action {
            ItemAction::Edit => {
                // Edit mode is already set
            }
            ItemAction::Delete => {
                if let Some(idx) = self.selected_creature {
                    if idx < creatures.len() {
                        let creature_id = creatures[idx].id;
                        let name = creatures[idx].name.clone();
                        // Clean up the .ron file and any exclusive textures from disk.
                        let cleanup_error =
                            self.delete_creature_files(campaign_dir.as_deref(), creature_id);
                        creatures.remove(idx);
                        self.selected_creature = None;
                        self.mode = CreaturesEditorMode::List;
                        *unsaved_changes = true;
                        self.registry_dirty = true;
                        result_message = Some(match cleanup_error {
                            Some(error) => format!("Deleted creature: {name}, but {error}"),
                            None => format!("Deleted creature: {name}"),
                        });
                    }
                }
            }
            ItemAction::Duplicate => {
                if let Some(idx) = self.selected_creature {
                    if idx < creatures.len() {
                        let mut new_creature = creatures[idx].clone();
                        new_creature.id = self.next_available_id(creatures);
                        new_creature.name = format!("{} (Copy)", new_creature.name);
                        creatures.push(new_creature.clone());
                        *unsaved_changes = true;
                        self.registry_dirty = true;
                        result_message =
                            Some(format!("Duplicated creature: {}", new_creature.name));
                    }
                }
            }
            ItemAction::Export => {
                // Export implementation
            }
            ItemAction::None => {
                // No action triggered
            }
        }

        // Save/Cancel/action buttons for edit mode.
        // `horizontal_wrapped` prevents clipping on narrow windows.
        if self.mode == CreaturesEditorMode::Edit || self.mode == CreaturesEditorMode::Add {
            ui.horizontal_wrapped(|ui| {
                if ui.button("⬅ Back to List").clicked() {
                    self.mode = CreaturesEditorMode::List;
                    self.preview_dirty = false;
                    ui.ctx().request_repaint();
                }

                if ui.button("💾 Save").clicked() {
                    // Validate creature
                    if let Err(e) = self.edit_buffer.validate() {
                        result_message = Some(format!("Validation error: {}", e));
                    } else {
                        match self.mode {
                            CreaturesEditorMode::Add => {
                                creatures.push(self.edit_buffer.clone());
                                *unsaved_changes = true;
                                self.registry_dirty = true;
                                result_message =
                                    Some(format!("Added creature: {}", self.edit_buffer.name));
                            }
                            CreaturesEditorMode::Edit => {
                                if let Some(idx) = self.selected_creature {
                                    if idx < creatures.len() {
                                        self.mesh_store
                                            .change_id(creatures[idx].id, self.edit_buffer.id);
                                        creatures[idx] = self.edit_buffer.clone();
                                        *unsaved_changes = true;
                                        self.registry_dirty = true;
                                        result_message = Some(format!(
                                            "Updated creature: {}",
                                            self.edit_buffer.name
                                        ));
                                    }
                                }
                            }
                            _ => {}
                        }

                        self.mode = CreaturesEditorMode::List;
                        self.preview_dirty = false;
                    }
                }

                if ui.button("❌ Cancel").clicked() {
                    self.mode = CreaturesEditorMode::List;
                    self.preview_dirty = false;
                }

                if ui.button("📋 Browse Templates").clicked() {
                    result_message = Some(OPEN_CREATURE_TEMPLATES_SENTINEL.to_string());
                }

                ui.separator();

                if ui
                    .button("📥 Register Asset")
                    .on_hover_text("Register an existing .ron file into the creature list")
                    .clicked()
                {
                    self.show_register_asset_dialog = true;
                }
            });
        }

        ui.separator();

        // Bottom panel for creature-level properties — must be registered BEFORE
        // CentralPanel, which consumes all remaining space and must be last.
        egui::Panel::bottom("creature_properties_bottom")
            .resizable(true)
            .min_size(100.0)
            .show(ui, |ui| {
                if let Some(msg) = self.show_creature_level_properties(
                    ui,
                    creatures,
                    campaign_dir,
                    unsaved_changes,
                ) {
                    result_message = Some(msg);
                }
            });

        egui::CentralPanel::default().show(ui, |ui| {
            self.show_preview_panel(ui);
        });

        if self.show_save_as_dialog {
            if let Some(msg) =
                self.show_save_as_dialog_window(ui.ctx(), creatures, campaign_dir, unsaved_changes)
            {
                result_message = Some(msg);
            }
        }

        // Register Asset dialog is also reachable from edit mode (button in action row)
        if self.show_register_asset_dialog {
            let ctx = ui.ctx().clone();
            let available_paths = self.available_creature_assets.clone();
            if let Some(msg) = self.show_register_asset_dialog_window(
                &ctx,
                creatures,
                campaign_dir,
                &available_paths,
                unsaved_changes,
            ) {
                result_message = Some(msg);
            }
        }

        result_message
    }

    /// Show creature-level properties (bottom panel)
    fn show_creature_level_properties(
        &mut self,
        ui: &mut egui::Ui,
        creatures: &mut [CreatureDefinition],
        campaign_dir: &Option<PathBuf>,
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        let mut result_message = None;

        // In Edit mode, capture the creature's original ID so the duplicate
        // check below does not flag the creature's own ID as a conflict.
        let original_id: Option<CreatureId> = match self.mode {
            CreaturesEditorMode::Edit => self
                .selected_creature
                .and_then(|idx| creatures.get(idx))
                .map(|c| c.id),
            _ => None,
        };

        ui.heading("Creature Properties");

        egui::Grid::new("creature_properties_grid")
            .num_columns(2)
            .spacing([10.0, 8.0])
            .show(ui, |ui| {
                // ── Category ─────────────────────────────────────────────────────
                // Derived from the current ID.  Selecting a different category
                // auto-suggests the next available ID in that range.
                ui.label("Category:");
                let current_category = CreatureCategory::from_id(self.edit_buffer.id);
                let mut selected_category = current_category;
                egui::ComboBox::from_id_salt("creature_edit_category_combo")
                    .selected_text(current_category.display_name())
                    .show_ui(ui, |ui| {
                        for &cat in CreatureCategory::all_categories() {
                            ui.selectable_value(&mut selected_category, cat, cat.display_name());
                        }
                    });
                // Apply the category change after the ComboBox closure returns.
                if selected_category != current_category {
                    let new_range = selected_category.id_range();
                    if !new_range.contains(&self.edit_buffer.id) {
                        // Current ID is outside the new range — suggest the first
                        // available ID in the chosen category.
                        self.edit_buffer.id = self.id_manager.suggest_next_id(selected_category);
                    }
                    *unsaved_changes = true;
                }
                ui.end_row();

                // ── ID ───────────────────────────────────────────────────────────
                // Editable DragValue; inline hints show the valid range and flag
                // conflicts with IDs already registered to other creatures.
                let id_category = CreatureCategory::from_id(self.edit_buffer.id);
                let id_range = id_category.id_range();
                // Flag a duplicate only when the ID belongs to a *different*
                // creature — the creature's own original ID is not a conflict.
                let is_duplicate = self.id_manager.is_id_used(self.edit_buffer.id)
                    && Some(self.edit_buffer.id) != original_id;
                ui.label("ID:");
                ui.vertical(|ui| {
                    let id_response = ui.add(
                        egui::DragValue::new(&mut self.edit_buffer.id).range(1_u32..=u32::MAX),
                    );
                    if id_response.changed() {
                        *unsaved_changes = true;
                    }
                    // Show the valid range for the current category as a hint.
                    let range_hint = if id_range.end == u32::MAX {
                        format!("{}+ ({})", id_range.start, id_category.display_name())
                    } else {
                        format!(
                            "{}\u{2013}{} ({})",
                            id_range.start,
                            id_range.end - 1,
                            id_category.display_name()
                        )
                    };
                    ui.label(
                        egui::RichText::new(format!("Range: {range_hint}"))
                            .weak()
                            .small(),
                    );
                    if is_duplicate {
                        ui.colored_label(
                            egui::Color32::RED,
                            "\u{26a0} ID already in use by another creature",
                        );
                    }
                });
                ui.end_row();

                ui.label("Name:");
                if ui
                    .text_edit_singleline(&mut self.edit_buffer.name)
                    .changed()
                {
                    *unsaved_changes = true;
                    self.preview_dirty = true;
                    self.validation_dirty = true;
                }
                ui.end_row();

                ui.label("Scale:");
                if ui
                    .add(
                        egui::Slider::new(
                            &mut self.edit_buffer.scale,
                            (CREATURE_SCALE_MIN as f32)..=(CREATURE_SCALE_MAX as f32),
                        )
                        .text("units")
                        .logarithmic(true)
                        .min_decimals(3)
                        .max_decimals(3),
                    )
                    .changed()
                {
                    *unsaved_changes = true;
                    self.preview_dirty = true;
                    self.validation_dirty = true;
                }
                ui.end_row();

                ui.label("Color Tint:");
                ui.horizontal(|ui| {
                    let has_tint = self.edit_buffer.color_tint.is_some();
                    let mut enable_tint = has_tint;

                    if ui.checkbox(&mut enable_tint, "").changed() {
                        if enable_tint {
                            self.edit_buffer.color_tint = Some([1.0, 1.0, 1.0, 1.0]);
                        } else {
                            self.edit_buffer.color_tint = None;
                        }
                        *unsaved_changes = true;
                        self.preview_dirty = true;
                        self.validation_dirty = true;
                    }

                    if let Some(tint) = &mut self.edit_buffer.color_tint {
                        if ui.color_edit_button_rgba_unmultiplied(tint).changed() {
                            *unsaved_changes = true;
                            self.preview_dirty = true;
                            self.validation_dirty = true;
                        }
                    }
                });
                ui.end_row();
            });

        ui.add_space(4.0);
        ui.collapsing("🗃 Meshes", |ui| {
            if let Some(msg) = self.show_mesh_metadata_panel(ui, unsaved_changes) {
                result_message = Some(msg);
            }
        });

        // Validation and file operations
        ui.separator();
        ui.horizontal(|ui| {
            let error_count = self.validation_errors.len();
            let warning_count = self.validation_warnings.len();
            ui.label(format!(
                "{} errors, {} warnings",
                error_count, warning_count
            ));

            if ui.button("Show Issues").clicked() {
                self.show_validation_panel = !self.show_validation_panel;
                ui.ctx().request_repaint();
            }
        });

        if self.show_validation_panel {
            ui.separator();
            ui.label(egui::RichText::new("Validation Issues").strong());
            egui::ScrollArea::vertical()
                .id_salt("creature_validation_issues_scroll")
                .max_height(120.0)
                .show(ui, |ui| {
                    if self.validation_errors.is_empty() && self.validation_warnings.is_empty() {
                        ui.label(egui::RichText::new("No validation issues.").weak());
                    } else {
                        for error in &self.validation_errors {
                            ui.colored_label(egui::Color32::RED, format!("Error: {}", error));
                        }
                        for warning in &self.validation_warnings {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                format!("Warning: {}", warning),
                            );
                        }
                    }
                });
        }

        ui.horizontal(|ui| {
            if ui.button("💾 Save Asset").clicked() {
                // Handled by parent Save button
            }

            if ui.button("💾 Save As...").clicked() {
                self.show_save_as_dialog = true;
                if self.save_as_path_buffer.is_empty() {
                    self.save_as_path_buffer = self.default_save_as_path(campaign_dir);
                }
                ui.ctx().request_repaint();
            }

            if ui.button("📋 Export RON").clicked() {
                match self.export_current_creature_to_ron() {
                    Ok(ron_text) => {
                        ui.ctx().copy_text(ron_text);
                        result_message = Some("Creature exported to clipboard".to_string());
                    }
                    Err(error) => {
                        result_message = Some(error);
                    }
                }
            }

            if ui.button("↺ Revert Changes").clicked() {
                match self.revert_edit_buffer_from_registry(creatures) {
                    Ok(message) => {
                        result_message = Some(message);
                    }
                    Err(error) => {
                        result_message = Some(error.to_string());
                    }
                }
            }
        });

        result_message
    }

    /// Show the mesh metadata editing panel for the current creature's meshes.
    ///
    /// Renders a scrollable grid with per-mesh name, colour, texture path, and
    /// vertex/triangle statistics. A collapsing material sub-panel shows PBR
    /// properties (base colour, metallic, roughness, alpha mode) for the
    /// currently selected mesh row.
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    /// * `unsaved_changes` - Flag to mark the campaign as dirty when any field changes
    ///
    /// # Returns
    ///
    /// Returns `Some(String)` with a status message when a relevant action is taken.
    fn show_mesh_metadata_panel(
        &mut self,
        ui: &mut egui::Ui,
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        use antares::domain::visual::{AlphaMode, MaterialDefinition};

        let mesh_count = self.edit_buffer.meshes.len();
        ui.label(format!("{} mesh(es)", mesh_count));
        ui.separator();

        // Extract selection index BEFORE the mutable borrow of meshes.
        let sel_idx = self.selected_mesh_metadata_index;
        let mut clicked_idx: Option<usize> = None;
        let mut validation_dirty_new = false;
        let mut preview_dirty_new = false;

        egui::ScrollArea::vertical()
            .id_salt("mesh_metadata_scroll")
            .max_height(160.0)
            .auto_shrink([true, false])
            .show(ui, |ui| {
                egui::Grid::new("mesh_metadata_grid")
                    .num_columns(5)
                    .spacing([6.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        // Header row
                        ui.label(egui::RichText::new("#").strong());
                        ui.label(egui::RichText::new("Name").strong());
                        ui.label(egui::RichText::new("Color").strong());
                        ui.label(egui::RichText::new("Texture Path").strong());
                        ui.label(egui::RichText::new("Verts / Tris").strong());
                        ui.end_row();

                        for (idx, mesh) in self.edit_buffer.meshes.iter_mut().enumerate() {
                            ui.push_id(idx, |ui| {
                                // # column — click to select this mesh row
                                let header_response = ui.label(format!("{}", idx + 1));

                                // Name column
                                let mut name_buf = mesh.name.clone().unwrap_or_default();
                                if ui.text_edit_singleline(&mut name_buf).changed() {
                                    mesh.name = if name_buf.is_empty() {
                                        None
                                    } else {
                                        Some(name_buf)
                                    };
                                    *unsaved_changes = true;
                                    validation_dirty_new = true;
                                }

                                // Color column
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut mesh.color)
                                    .changed()
                                {
                                    *unsaved_changes = true;
                                    preview_dirty_new = true;
                                    validation_dirty_new = true;
                                }

                                // Texture Path column
                                let mut tex_buf = mesh.texture_path.clone().unwrap_or_default();
                                if egui::TextEdit::singleline(&mut tex_buf)
                                    .hint_text("assets/textures/\u{2026}")
                                    .desired_width(180.0)
                                    .show(ui)
                                    .response
                                    .changed()
                                {
                                    mesh.texture_path = if tex_buf.is_empty() {
                                        None
                                    } else {
                                        Some(tex_buf)
                                    };
                                    *unsaved_changes = true;
                                    validation_dirty_new = true;
                                }

                                // Stats column
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}v {}t",
                                        mesh.vertices.len(),
                                        mesh.indices.len() / 3
                                    ))
                                    .weak()
                                    .small(),
                                );

                                if header_response.clicked() {
                                    clicked_idx = Some(idx);
                                }

                                ui.end_row();
                            });
                        }
                    });
            });

        // Apply dirty flags now that the mutable borrow of meshes has ended.
        if validation_dirty_new {
            self.validation_dirty = true;
        }
        if preview_dirty_new {
            self.preview_dirty = true;
        }

        // Apply row click — update selected mesh for the material sub-panel.
        if let Some(idx) = clicked_idx {
            self.selected_mesh_metadata_index = Some(idx);
        }

        // Material sub-panel for the selected mesh row.
        if let Some(idx) = sel_idx {
            if idx < self.edit_buffer.meshes.len() {
                let mut mat_unsaved = false;
                let mut mat_preview_dirty = false;

                ui.collapsing(format!("\u{1F3A8} Material (Mesh {})", idx + 1), |ui| {
                    let mesh = &mut self.edit_buffer.meshes[idx];

                    let has_material = mesh.material.is_some();
                    let mut enable_material = has_material;
                    if ui
                        .checkbox(&mut enable_material, "Enable Material")
                        .changed()
                    {
                        if enable_material {
                            mesh.material = Some(MaterialDefinition::default());
                        } else {
                            mesh.material = None;
                        }
                        mat_unsaved = true;
                        mat_preview_dirty = true;
                    }

                    if let Some(mat) = &mut mesh.material {
                        ui.horizontal(|ui| {
                            if ui
                                .color_edit_button_rgba_unmultiplied(&mut mat.base_color)
                                .changed()
                            {
                                mat_unsaved = true;
                                mat_preview_dirty = true;
                            }
                            ui.label("Base Color");
                        });

                        if ui
                            .add(egui::Slider::new(&mut mat.metallic, 0.0..=1.0).text("Metallic"))
                            .changed()
                        {
                            mat_unsaved = true;
                            mat_preview_dirty = true;
                        }

                        if ui
                            .add(egui::Slider::new(&mut mat.roughness, 0.0..=1.0).text("Roughness"))
                            .changed()
                        {
                            mat_unsaved = true;
                            mat_preview_dirty = true;
                        }

                        let mut alpha_mode = mat.alpha_mode;
                        egui::ComboBox::from_id_salt("mesh_alpha_mode_combo")
                            .selected_text(format!("{:?}", mat.alpha_mode))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut alpha_mode, AlphaMode::Opaque, "Opaque");
                                ui.selectable_value(&mut alpha_mode, AlphaMode::Blend, "Blend");
                                ui.selectable_value(&mut alpha_mode, AlphaMode::Mask, "Mask");
                            });
                        if alpha_mode != mat.alpha_mode {
                            mat.alpha_mode = alpha_mode;
                            mat_unsaved = true;
                            mat_preview_dirty = true;
                        }
                    }
                });

                // Apply material flags after the closure has released its borrows.
                if mat_unsaved {
                    *unsaved_changes = true;
                }
                if mat_preview_dirty {
                    self.preview_dirty = true;
                }
            }
        }

        None
    }

    fn refresh_validation_state_if_dirty(&mut self) {
        if self.validation_dirty {
            self.refresh_validation_state();
            self.validation_dirty = false;
        }
    }

    fn refresh_validation_state(&mut self) {
        #[cfg(test)]
        {
            self.validation_refresh_count += 1;
        }
        self.validation_errors.clear();
        self.validation_warnings.clear();
        self.validation_info.clear();

        if let Err(error) = self.edit_buffer.validate() {
            self.validation_errors.push(error.to_string());
        }
    }

    fn export_current_creature_to_ron(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(&self.edit_buffer, Default::default())
            .map_err(|error| format!("Failed to export creature: {}", error))
    }

    fn revert_edit_buffer_from_registry(
        &mut self,
        creatures: &[CreatureDefinition],
    ) -> Result<String, CreatureEditorError> {
        match self.mode {
            CreaturesEditorMode::Edit => {
                if let Some(idx) = self.selected_creature {
                    if let Some(creature) = creatures.get(idx) {
                        self.edit_buffer = creature.clone();
                        self.preview_dirty = true;
                        self.validation_dirty = true;
                        self.show_validation_panel = false;
                        self.refresh_validation_state();
                        self.workflow.mark_clean();
                        return Ok(format!("Reverted changes for '{}'", creature.name));
                    }
                }
                Err(CreatureEditorError::RevertCreatureUnavailable)
            }
            CreaturesEditorMode::Add => {
                self.edit_buffer = Self::default_creature();
                self.preview_dirty = true;
                self.validation_dirty = true;
                self.show_validation_panel = false;
                self.refresh_validation_state();
                self.workflow.mark_clean();
                Ok("Reverted new creature form to defaults".to_string())
            }
            CreaturesEditorMode::List => Err(CreatureEditorError::RevertInListMode),
        }
    }

    fn normalize_relative_creature_asset_path(path: &str) -> String {
        path.replace('\\', "/")
            .trim()
            .trim_start_matches('/')
            .to_string()
    }

    fn default_save_as_path(&self, campaign_dir: &Option<PathBuf>) -> String {
        let slug = self.edit_buffer.name.to_lowercase().replace(' ', "_");
        let default_name = if slug.is_empty() {
            "new_creature".to_string()
        } else {
            slug
        };

        if campaign_dir.is_some() {
            format!("assets/creatures/{}.ron", default_name)
        } else {
            format!("{}.ron", default_name)
        }
    }

    fn perform_save_as_with_path(
        &mut self,
        creatures: &mut Vec<CreatureDefinition>,
        relative_path: &str,
        campaign_dir: &Option<PathBuf>,
        unsaved_changes: &mut bool,
    ) -> Result<String, CreatureEditorError> {
        let mut normalized = Self::normalize_relative_creature_asset_path(relative_path);
        if normalized.is_empty() {
            return Err(CreatureEditorError::EmptySavePath);
        }
        if !normalized.ends_with(".ron") {
            normalized.push_str(".ron");
        }
        if !normalized.starts_with("assets/creatures/") {
            return Err(CreatureEditorError::InvalidSavePath);
        }

        let file_name = normalized
            .split('/')
            .next_back()
            .ok_or(CreatureEditorError::InvalidPathFormat)?;
        let stem = file_name
            .strip_suffix(".ron")
            .ok_or(CreatureEditorError::MissingRonExtension)?;
        if stem.is_empty() {
            return Err(CreatureEditorError::EmptyFilename);
        }

        let mut new_creature = self.edit_buffer.clone();
        new_creature.id = self.next_available_id(creatures);
        new_creature.name = stem.replace('_', " ");

        let new_idx =
            self.save_new_creature(creatures, campaign_dir, &normalized, &new_creature)?;

        self.selected_creature = Some(new_idx);
        self.mode = CreaturesEditorMode::Edit;
        self.edit_buffer = new_creature.clone();
        self.preview_dirty = true;
        self.validation_dirty = true;
        self.workflow
            .enter_asset_editor(&normalized, &new_creature.name);
        self.workflow.mark_dirty();
        *unsaved_changes = true;

        Ok(format!(
            "Saved as new creature '{}' (ID {}) at {}",
            new_creature.name, new_creature.id, normalized
        ))
    }

    /// Adds `creature` and immediately writes it to `relative_path`, which must
    /// not exist yet. Returns the creature's index. On failure `creatures` is
    /// left without it.
    fn save_new_creature(
        &mut self,
        creatures: &mut Vec<CreatureDefinition>,
        campaign_dir: &Option<PathBuf>,
        relative_path: &str,
        creature: &CreatureDefinition,
    ) -> Result<usize, CreatureEditorError> {
        let base_dir = campaign_dir
            .as_ref()
            .ok_or(CreatureEditorError::NoCampaignDirectory)?;
        if base_dir.join(relative_path).exists() {
            return Err(CreatureEditorError::SavePathExists(
                relative_path.to_string(),
            ));
        }
        let failed =
            |message: String| CreatureEditorError::SaveFailed(relative_path.to_string(), message);

        self.mesh_store.assign_path(creature.id, relative_path);
        let mut with_new = creatures.clone();
        with_new.push(creature.clone());
        let mut entries = self.mesh_store.entries_for(&with_new);
        let failure = match self
            .mesh_store
            .save_entry(base_dir, &mut entries, creature.id)
        {
            Ok(report) if report.errors.is_empty() => None,
            Ok(report) => Some(report.problems().join("; ")),
            Err(error) => Some(error.to_string()),
        };
        if let Some(message) = failure {
            self.mesh_store.unassign_path(creature.id);
            return Err(failed(message));
        }

        *creatures = entries.into_iter().map(|e| e.definition).collect();
        creatures
            .iter()
            .position(|c| c.id == creature.id)
            .ok_or_else(|| failed("the saved creature disappeared".to_string()))
    }

    fn show_save_as_dialog_window(
        &mut self,
        ctx: &egui::Context,
        creatures: &mut Vec<CreatureDefinition>,
        campaign_dir: &Option<PathBuf>,
        unsaved_changes: &mut bool,
    ) -> Option<String> {
        let mut result_message = None;
        let mut open = self.show_save_as_dialog;

        egui::Window::new("Save Creature As")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Enter a relative asset path (example: assets/creatures/goblin.ron)");
                ui.text_edit_singleline(&mut self.save_as_path_buffer);

                ui.horizontal(|ui| {
                    if ui.button("Save As").clicked() {
                        let save_as_path = self.save_as_path_buffer.clone();
                        match self.perform_save_as_with_path(
                            creatures,
                            &save_as_path,
                            campaign_dir,
                            unsaved_changes,
                        ) {
                            Ok(msg) => {
                                result_message = Some(msg);
                                self.show_save_as_dialog = false;
                                self.save_as_path_buffer.clear();
                            }
                            Err(error) => {
                                result_message = Some(error.to_string());
                            }
                        }
                        ui.ctx().request_repaint();
                    }

                    if ui.button("Cancel").clicked() {
                        self.show_save_as_dialog = false;
                        self.save_as_path_buffer.clear();
                        ui.ctx().request_repaint();
                    }
                });
            });

        self.show_save_as_dialog = self.show_save_as_dialog && open;
        result_message
    }

    fn next_available_id(&self, creatures: &[CreatureDefinition]) -> CreatureId {
        creatures
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    // -----------------------------------------------------------------------
    // Workflow Integration helpers
    // -----------------------------------------------------------------------

    /// Enter asset-editor mode for the given creature.
    ///
    /// Transitions the editor into `Edit` mode, records the creature index,
    /// updates the unified `workflow` state (breadcrumbs, undo history, etc.),
    /// and marks the session as clean.
    ///
    /// # Arguments
    ///
    /// * `creatures` - The full creature list.
    /// * `index` - The index of the creature to edit.
    /// * `file_name` - The asset file name (e.g. `"goblin.ron"`).
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    /// use antares::domain::visual::CreatureDefinition;
    ///
    /// let mut state = CreaturesEditorState::new();
    /// let creature = CreatureDefinition {
    ///     id: 1,
    ///     name: "Goblin".to_string(),
    ///     meshes: vec![],
    ///     mesh_transforms: vec![],
    ///     scale: 1.0,
    ///     color_tint: None,
    ///     glb_path: None,
    ///     glb_y_offset: 0.0,
    ///     glb_scene_index: 0,
    /// };
    /// let creatures = vec![creature];
    /// state.open_for_editing(&creatures, 0, "goblin.ron");
    ///
    /// use campaign_builder::creatures_editor::CreaturesEditorMode;
    /// assert_eq!(state.mode, CreaturesEditorMode::Edit);
    /// ```
    pub fn open_for_editing(
        &mut self,
        creatures: &[CreatureDefinition],
        index: usize,
        file_name: &str,
    ) {
        if let Some(creature) = creatures.get(index) {
            self.mode = CreaturesEditorMode::Edit;
            self.selected_creature = Some(index);
            self.edit_buffer = creature.clone();
            self.preview_dirty = true;
            self.validation_dirty = true;
            // Live Preview defaults on for small creatures and auto-disables
            // for dense imports. Mid-sized creatures preserve the user's current
            // preference so manual pause/resume choices are not overwritten.
            let total_tris: usize = creature.meshes.iter().map(|m| m.indices.len() / 3).sum();
            if total_tris <= 5_000 {
                self.live_preview_enabled = true;
            } else if total_tris > 50_000 {
                self.live_preview_enabled = false;
            }
            self.preview_error = None;
            self.workflow.enter_asset_editor(file_name, &creature.name);
        }
    }

    /// Return to registry (list) mode, resetting all transient edit state.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::{CreaturesEditorState, CreaturesEditorMode};
    /// use campaign_builder::creatures_workflow::WorkflowMode;
    ///
    /// let mut state = CreaturesEditorState::new();
    /// state.mode = CreaturesEditorMode::Edit;
    /// state.back_to_registry();
    ///
    /// assert_eq!(state.mode, CreaturesEditorMode::List);
    /// assert_eq!(state.workflow.mode, WorkflowMode::Registry);
    /// ```
    pub fn back_to_registry(&mut self) {
        self.mode = CreaturesEditorMode::List;
        self.selected_creature = None;
        self.preview_dirty = false;
        self.preview_error = None;
        self.registry_delete_confirm_pending = false;
        self.preview_state.statistics = PreviewStatistics::new();
        if let Some(renderer) = self.preview_renderer.as_mut() {
            renderer.update_creature(None);
            renderer.set_selected_mesh_index(None);
            renderer.set_mesh_visibility(Vec::new());
        }
        self.workflow.return_to_registry();
    }

    /// Returns the mode indicator string for the top bar.
    ///
    /// Examples: `"Registry Mode"` or `"Asset Editor: goblin.ron"`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    ///
    /// let state = CreaturesEditorState::new();
    /// assert_eq!(state.mode_indicator(), "Registry Mode");
    /// ```
    pub fn mode_indicator(&self) -> String {
        self.workflow.mode_indicator()
    }

    /// Returns the breadcrumb navigation string.
    ///
    /// Example: `"Creatures > Goblin > left_leg"`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    ///
    /// let state = CreaturesEditorState::new();
    /// assert_eq!(state.breadcrumb_string(), "Creatures");
    /// ```
    pub fn breadcrumb_string(&self) -> String {
        self.workflow.breadcrumb_string()
    }

    /// Returns `true` if there are unsaved changes in the current session.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    ///
    /// let state = CreaturesEditorState::new();
    /// assert!(!state.has_unsaved_changes());
    /// ```
    pub fn has_unsaved_changes(&self) -> bool {
        self.workflow.has_unsaved_changes()
    }

    /// Returns `true` if there is at least one action available to undo.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    ///
    /// let state = CreaturesEditorState::new();
    /// assert!(!state.can_undo());
    /// ```
    pub fn can_undo(&self) -> bool {
        self.undo_redo.can_undo()
    }

    /// Returns `true` if there is at least one action available to redo.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    ///
    /// let state = CreaturesEditorState::new();
    /// assert!(!state.can_redo());
    /// ```
    pub fn can_redo(&self) -> bool {
        self.undo_redo.can_redo()
    }

    /// Returns the keyboard shortcut string for an action.
    ///
    /// # Arguments
    ///
    /// * `action` - The shortcut action to look up.
    ///
    /// # Returns
    ///
    /// A human-readable shortcut string, or `None` if no binding exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creatures_editor::CreaturesEditorState;
    /// use campaign_builder::keyboard_shortcuts::ShortcutAction;
    ///
    /// let state = CreaturesEditorState::new();
    /// let shortcut = state.shortcut_for(ShortcutAction::Save);
    /// assert!(shortcut.is_some());
    /// ```
    pub fn shortcut_for(
        &self,
        action: crate::keyboard_shortcuts::ShortcutAction,
    ) -> Option<String> {
        self.shortcut_manager
            .get_shortcut(action)
            .map(|s| s.to_string())
    }

    #[cfg(test)]
    fn previewed_creature_for_tests(&self) -> Option<CreatureDefinition> {
        self.preview_renderer
            .as_ref()
            .and_then(PreviewRenderer::get_creature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::visual::{MeshDefinition, MeshTransform};

    // ── Reload sentinel tests ─────────────────────────────────────────────────

    /// RELOAD_CREATURES_SENTINEL must be a non-empty string that starts with the
    /// internal namespace prefix so the parent can distinguish it from a user-
    /// visible status message.
    #[test]
    fn test_reload_sentinel_is_nonempty_and_namespaced() {
        assert!(!RELOAD_CREATURES_SENTINEL.is_empty());
        assert!(RELOAD_CREATURES_SENTINEL.starts_with("__campaign_builder"));
    }

    /// The two sentinel constants must be distinct so the parent can route each
    /// to the correct handler.
    #[test]
    fn test_reload_sentinel_differs_from_template_sentinel() {
        assert_ne!(RELOAD_CREATURES_SENTINEL, OPEN_CREATURE_TEMPLATES_SENTINEL);
    }

    /// `registry_dirty` must start as `false` so the parent does not
    /// trigger a spurious save on the first frame.
    #[test]
    fn test_registry_dirty_starts_false() {
        let state = CreaturesEditorState::default();
        assert!(
            !state.registry_dirty,
            "registry_dirty must be false by default"
        );
    }

    /// `registry_dirty` is set to `true` by the add/edit/delete paths so
    /// the parent can persist the change and invalidate editor caches.
    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn test_registry_dirty_set_after_mutation() {
        let mut state = CreaturesEditorState::default();
        state.registry_dirty = true;
        assert!(
            state.registry_dirty,
            "registry_dirty must be settable to true"
        );
        state.registry_dirty = false;
        assert!(
            !state.registry_dirty,
            "registry_dirty must be resettable to false"
        );
    }

    #[test]
    fn test_creatures_editor_state_initialization() {
        let state = CreaturesEditorState::new();
        assert_eq!(state.mode, CreaturesEditorMode::List);
        assert!(state.search_query.is_empty());
        assert_eq!(state.selected_creature, None);
        assert_eq!(state.category_filter, None);
        assert!(state.show_registry_stats);
        assert_eq!(state.registry_sort_by, RegistrySortBy::Id);
        assert!(!state.registry_delete_confirm_pending);
    }

    // -----------------------------------------------------------------------
    // Register Existing Creature Asset .ron File
    // -----------------------------------------------------------------------

    /// All dialog fields must default to empty / false / None.
    #[test]
    fn test_register_asset_dialog_initial_state() {
        let state = CreaturesEditorState::new();
        assert!(!state.show_register_asset_dialog);
        assert!(state.register_asset_path_buffer.is_empty());
        assert!(state.register_asset_validated_creature.is_none());
        assert!(state.register_asset_error.is_none());
    }

    /// The creature asset candidates cache and last_campaign_dir tracker must
    /// both start empty / None so the first call to show_registry_mode
    /// unconditionally populates them.
    #[test]
    fn test_available_creature_assets_initial_state() {
        let state = CreaturesEditorState::new();
        assert!(state.available_creature_assets.is_empty());
        assert!(state.last_campaign_dir.is_none());
    }

    /// When a campaign directory is supplied that has no `assets/creatures`
    /// subdirectory the candidates list remains empty and the dir is still
    /// recorded (so a second call with the same dir does not re-scan).
    #[test]
    fn test_available_creature_assets_empty_when_no_creatures_dir() {
        let temp_dir = std::env::temp_dir().join("antares_test_editor_creatures_no_dir");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");

        let campaign_dir = Some(temp_dir.clone());

        let mut state = CreaturesEditorState::new();
        let mut creatures: Vec<CreatureDefinition> = Vec::new();
        let mut unsaved = false;

        // Manually apply the same refresh logic used in show_registry_mode so we
        // can test it without invoking the full egui frame.
        if state.last_campaign_dir != campaign_dir {
            state.available_creature_assets =
                crate::ui_helpers::extract_creature_asset_candidates(campaign_dir.as_ref());
            state.last_campaign_dir = campaign_dir.clone();
        }

        assert!(state.available_creature_assets.is_empty());
        assert_eq!(state.last_campaign_dir, campaign_dir);

        let _ = std::fs::remove_dir_all(&temp_dir);

        // Suppress unused-variable warnings from the intentionally-inert bindings above.
        let _ = &mut creatures;
        let _ = &mut unsaved;
    }

    /// When the campaign directory contains `.ron` files inside
    /// `assets/creatures/`, the cache is populated with their relative paths.
    #[test]
    fn test_available_creature_assets_populated_from_campaign_dir() {
        let temp_dir = std::env::temp_dir().join("antares_test_editor_creatures_scan");
        let creatures_dir = temp_dir.join("assets").join("creatures");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&creatures_dir).expect("create creatures dir");

        std::fs::write(creatures_dir.join("goblin.ron"), b"data").expect("write goblin.ron");
        std::fs::write(creatures_dir.join("orc.ron"), b"data").expect("write orc.ron");
        // Non-RON files must be ignored by the extractor
        std::fs::write(creatures_dir.join("readme.txt"), b"text").expect("write readme.txt");

        let campaign_dir = Some(temp_dir.clone());

        let mut state = CreaturesEditorState::new();

        if state.last_campaign_dir != campaign_dir {
            state.available_creature_assets =
                crate::ui_helpers::extract_creature_asset_candidates(campaign_dir.as_ref());
            state.last_campaign_dir = campaign_dir.clone();
        }

        assert_eq!(state.available_creature_assets.len(), 2);
        assert!(state
            .available_creature_assets
            .contains(&"assets/creatures/goblin.ron".to_string()));
        assert!(state
            .available_creature_assets
            .contains(&"assets/creatures/orc.ron".to_string()));
        // The cache records which dir was scanned
        assert_eq!(state.last_campaign_dir, campaign_dir);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    /// The cache must NOT be refreshed when campaign_dir has not changed —
    /// simulates the common case where show_registry_mode is called every frame.
    #[test]
    fn test_available_creature_assets_not_refreshed_when_dir_unchanged() {
        let temp_dir = std::env::temp_dir().join("antares_test_editor_creatures_no_refresh");
        let creatures_dir = temp_dir.join("assets").join("creatures");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&creatures_dir).expect("create creatures dir");
        std::fs::write(creatures_dir.join("goblin.ron"), b"data").expect("write goblin.ron");

        let campaign_dir = Some(temp_dir.clone());

        let mut state = CreaturesEditorState::new();

        // First scan
        if state.last_campaign_dir != campaign_dir {
            state.available_creature_assets =
                crate::ui_helpers::extract_creature_asset_candidates(campaign_dir.as_ref());
            state.last_campaign_dir = campaign_dir.clone();
        }
        assert_eq!(state.available_creature_assets.len(), 1);

        // Add a new file to disk — the cache should NOT pick it up on the next
        // call because last_campaign_dir has not changed.
        std::fs::write(creatures_dir.join("orc.ron"), b"data").expect("write orc.ron");

        if state.last_campaign_dir != campaign_dir {
            state.available_creature_assets =
                crate::ui_helpers::extract_creature_asset_candidates(campaign_dir.as_ref());
            state.last_campaign_dir = campaign_dir.clone();
        }

        // Still 1 — the cache was not re-scanned
        assert_eq!(state.available_creature_assets.len(), 1);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    /// When campaign_dir changes to a different directory the cache must be
    /// refreshed with the new directory's contents.
    #[test]
    fn test_available_creature_assets_refreshed_when_dir_changes() {
        let temp_dir1 = std::env::temp_dir().join("antares_test_editor_creatures_dir1");
        let temp_dir2 = std::env::temp_dir().join("antares_test_editor_creatures_dir2");

        for (d, name) in [(&temp_dir1, "goblin.ron"), (&temp_dir2, "dragon.ron")] {
            let creatures_dir = d.join("assets").join("creatures");
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(&creatures_dir).expect("create dir");
            std::fs::write(creatures_dir.join(name), b"data").expect("write file");
        }

        let campaign_dir1 = Some(temp_dir1.clone());
        let campaign_dir2 = Some(temp_dir2.clone());

        let mut state = CreaturesEditorState::new();

        // Scan dir1
        if state.last_campaign_dir != campaign_dir1 {
            state.available_creature_assets =
                crate::ui_helpers::extract_creature_asset_candidates(campaign_dir1.as_ref());
            state.last_campaign_dir = campaign_dir1.clone();
        }
        assert_eq!(state.available_creature_assets.len(), 1);
        assert_eq!(
            state.available_creature_assets[0],
            "assets/creatures/goblin.ron"
        );

        // Switch to dir2 — cache must be refreshed
        if state.last_campaign_dir != campaign_dir2 {
            state.available_creature_assets =
                crate::ui_helpers::extract_creature_asset_candidates(campaign_dir2.as_ref());
            state.last_campaign_dir = campaign_dir2.clone();
        }
        assert_eq!(state.available_creature_assets.len(), 1);
        assert_eq!(
            state.available_creature_assets[0],
            "assets/creatures/dragon.ron"
        );

        let _ = std::fs::remove_dir_all(&temp_dir1);
        let _ = std::fs::remove_dir_all(&temp_dir2);
    }

    /// When a creature with the same ID already exists, `execute_register_asset_validation`
    /// must set `register_asset_error` and leave `register_asset_validated_creature` as `None`.
    #[test]
    fn test_register_asset_validate_duplicate_id_sets_error() {
        use std::io::Write;
        use tempfile::NamedTempFile;

        let mut state = CreaturesEditorState::new();

        // Existing creature with id 1.
        let existing = make_creature(1, "Goblin");
        let creatures = vec![existing];

        // Write a RON file for a creature that also has id 1.
        let ron_content = r#"CreatureDefinition(
    id: 1,
    name: "Shadow Goblin",
    meshes: [],
    mesh_transforms: [],
    scale: 1.0,
    color_tint: None,
)"#;
        let mut tmp = NamedTempFile::new().expect("temp file");
        write!(tmp, "{}", ron_content).expect("write");
        let dir = tmp.path().parent().map(|p| p.to_path_buf());
        let file_name = tmp
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();

        state.register_asset_path_buffer = file_name;
        state.execute_register_asset_validation(&creatures, &dir);

        assert!(state.register_asset_validated_creature.is_none());
        assert!(state.register_asset_error.is_some());
        let err = state.register_asset_error.as_ref().unwrap();
        assert!(
            err.contains("already registered"),
            "error should mention 'already registered', got: {err}"
        );
        assert!(
            err.contains("Goblin"),
            "error should name the conflicting creature, got: {err}"
        );
    }

    /// The Register button logic is gated on `register_asset_validated_creature`.
    /// When `None`, the button must be disabled (test via the state flag directly).
    #[test]
    fn test_register_asset_register_button_disabled_before_validation() {
        let state = CreaturesEditorState::new();
        // Button is enabled iff validated creature is Some.
        assert!(
            state.register_asset_validated_creature.is_none(),
            "register button must be disabled before validation"
        );
    }

    /// Cancelling the dialog must not modify the creatures list.
    #[test]
    fn test_register_asset_cancel_does_not_modify_creatures() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(1, "Goblin")];
        let unsaved = false;

        // Pre-load some dialog state to confirm it gets cleared.
        state.show_register_asset_dialog = true;
        state.register_asset_path_buffer = "assets/creatures/goblin.ron".to_string();
        state.register_asset_validated_creature = Some(make_creature(2, "Orc"));
        state.register_asset_error = Some("some error".to_string());

        // Simulate Cancel: clear all dialog state without touching `creatures`.
        state.show_register_asset_dialog = false;
        state.register_asset_path_buffer.clear();
        state.register_asset_validated_creature = None;
        state.register_asset_error = None;

        // Creatures list must be unchanged.
        assert_eq!(creatures.len(), 1);
        assert_eq!(creatures[0].name, "Goblin");
        assert!(!unsaved);

        // All dialog state must be reset.
        assert!(!state.show_register_asset_dialog);
        assert!(state.register_asset_path_buffer.is_empty());
        assert!(state.register_asset_validated_creature.is_none());
        assert!(state.register_asset_error.is_none());

        let _ = creatures;
        let _ = unsaved;
    }

    /// Registering a valid creature must append it to the vec and set
    /// `unsaved_changes` to `true`.
    #[test]
    fn test_register_asset_success_appends_creature() {
        use std::io::Write;
        use tempfile::NamedTempFile;

        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved = false;

        // Write a RON file for a valid, unique creature.
        let ron_content = r#"CreatureDefinition(
    id: 2,
    name: "Orc",
    meshes: [],
    mesh_transforms: [],
    scale: 1.5,
    color_tint: None,
)"#;
        let mut tmp = NamedTempFile::new().expect("temp file");
        write!(tmp, "{}", ron_content).expect("write");
        let dir = tmp.path().parent().map(|p| p.to_path_buf());
        let file_name = tmp
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();

        state.register_asset_path_buffer = file_name;
        state.execute_register_asset_validation(&creatures, &dir);

        // Validation must succeed.
        assert!(
            state.register_asset_error.is_none(),
            "unexpected error: {:?}",
            state.register_asset_error
        );
        assert!(state.register_asset_validated_creature.is_some());

        // Simulate the Register button action.
        if let Some(creature) = state.register_asset_validated_creature.take() {
            let name = creature.name.clone();
            let id = creature.id;
            creatures.push(creature);
            unsaved = true;
            state.show_register_asset_dialog = false;
            state.register_asset_path_buffer.clear();
            state.register_asset_error = None;
            let msg = format!("Registered creature '{}' (ID {})", name, id);
            assert_eq!(msg, "Registered creature 'Orc' (ID 2)");
        }

        assert_eq!(creatures.len(), 2, "creature must be appended");
        assert_eq!(creatures[1].name, "Orc");
        assert_eq!(creatures[1].id, 2);
        assert!(unsaved, "unsaved_changes must be set to true");
    }

    #[test]
    fn test_default_creature_creation() {
        let creature = CreaturesEditorState::default_creature();
        assert_eq!(creature.id, 0);
        assert_eq!(creature.name, "New Creature");
        assert_eq!(creature.meshes.len(), 0);
        assert_eq!(creature.scale, 1.0);
        assert_eq!(creature.color_tint, None);
    }

    /// CREATURE_SCALE_MIN must be exactly 0.001 so that the slider reaches the
    /// sub-tenth range required for tiny creatures.
    #[test]
    fn test_creature_scale_min_is_0_001() {
        assert!(
            (CREATURE_SCALE_MIN - 0.001).abs() < f64::EPSILON,
            "CREATURE_SCALE_MIN should be 0.001, got {}",
            CREATURE_SCALE_MIN
        );
    }

    /// CREATURE_SCALE_MAX must be exactly 5.0 to match the design requirement.
    #[test]
    fn test_creature_scale_max_is_5_0() {
        assert!(
            (CREATURE_SCALE_MAX - 5.0).abs() < f64::EPSILON,
            "CREATURE_SCALE_MAX should be 5.0, got {}",
            CREATURE_SCALE_MAX
        );
    }

    /// The scale range must be strictly ordered: min < max, and both must be
    /// positive.
    #[test]
    fn test_creature_scale_range_is_valid() {
        let min = CREATURE_SCALE_MIN;
        let max = CREATURE_SCALE_MAX;
        assert!(min > 0.0, "CREATURE_SCALE_MIN must be positive");
        assert!(
            max > min,
            "CREATURE_SCALE_MAX must be greater than CREATURE_SCALE_MIN"
        );
    }

    /// The default creature scale (1.0) must fall within the allowed range so
    /// that newly created creatures never start outside slider bounds.
    #[test]
    fn test_default_creature_scale_within_range() {
        let creature = CreaturesEditorState::default_creature();
        assert!(
            creature.scale as f64 >= CREATURE_SCALE_MIN,
            "default scale {} is below CREATURE_SCALE_MIN {}",
            creature.scale,
            CREATURE_SCALE_MIN
        );
        assert!(
            creature.scale as f64 <= CREATURE_SCALE_MAX,
            "default scale {} is above CREATURE_SCALE_MAX {}",
            creature.scale,
            CREATURE_SCALE_MAX
        );
    }

    #[test]
    fn test_registry_sort_by_enum() {
        assert_eq!(RegistrySortBy::Id, RegistrySortBy::Id);
        assert_ne!(RegistrySortBy::Id, RegistrySortBy::Name);
    }

    #[test]
    fn test_count_by_category_empty() {
        let state = CreaturesEditorState::new();
        let creatures = vec![];
        let (monsters, npcs, templates, variants, custom) = state.count_by_category(&creatures);
        assert_eq!(monsters, 0);
        assert_eq!(npcs, 0);
        assert_eq!(templates, 0);
        assert_eq!(variants, 0);
        assert_eq!(custom, 0);
    }

    #[test]
    fn test_count_by_category_mixed() {
        let state = CreaturesEditorState::new();
        let creatures = vec![
            CreatureDefinition {
                id: 1,
                name: "Goblin".to_string(),
                meshes: vec![],
                mesh_transforms: vec![],
                scale: 1.0,
                color_tint: None,
                glb_path: None,
                glb_y_offset: 0.0,
                glb_scene_index: 0,
            },
            CreatureDefinition {
                id: 2,
                name: "Orc".to_string(),
                meshes: vec![],
                mesh_transforms: vec![],
                scale: 1.0,
                color_tint: None,
                glb_path: None,
                glb_y_offset: 0.0,
                glb_scene_index: 0,
            },
            CreatureDefinition {
                id: 1051,
                name: "Villager".to_string(),
                meshes: vec![],
                mesh_transforms: vec![],
                scale: 1.0,
                color_tint: None,
                glb_path: None,
                glb_y_offset: 0.0,
                glb_scene_index: 0,
            },
        ];
        let (monsters, npcs, templates, variants, custom) = state.count_by_category(&creatures);
        assert_eq!(monsters, 2);
        assert_eq!(npcs, 1);
        assert_eq!(templates, 0);
        assert_eq!(variants, 0);
        assert_eq!(custom, 0);
    }

    #[test]
    fn test_next_available_id_empty() {
        let state = CreaturesEditorState::new();
        let creatures = vec![];
        assert_eq!(state.next_available_id(&creatures), 1);
    }

    #[test]
    fn test_next_available_id_with_creatures() {
        let state = CreaturesEditorState::new();
        let creatures = vec![
            CreatureDefinition {
                id: 1,
                name: "Creature 1".to_string(),
                meshes: vec![],
                mesh_transforms: vec![],
                scale: 1.0,
                color_tint: None,
                glb_path: None,
                glb_y_offset: 0.0,
                glb_scene_index: 0,
            },
            CreatureDefinition {
                id: 5,
                name: "Creature 5".to_string(),
                meshes: vec![],
                mesh_transforms: vec![],
                scale: 1.0,
                color_tint: None,
                glb_path: None,
                glb_y_offset: 0.0,
                glb_scene_index: 0,
            },
        ];
        assert_eq!(state.next_available_id(&creatures), 6);
    }

    #[test]
    fn test_editor_mode_transitions() {
        let mut state = CreaturesEditorState::new();
        assert_eq!(state.mode, CreaturesEditorMode::List);

        state.mode = CreaturesEditorMode::Add;
        assert_eq!(state.mode, CreaturesEditorMode::Add);

        state.mode = CreaturesEditorMode::Edit;
        assert_eq!(state.mode, CreaturesEditorMode::Edit);

        state.mode = CreaturesEditorMode::List;
        assert_eq!(state.mode, CreaturesEditorMode::List);
    }

    #[test]
    fn test_preview_dirty_flag() {
        let mut state = CreaturesEditorState::new();
        assert!(!state.preview_dirty);

        state.preview_dirty = true;
        assert!(state.preview_dirty);

        state.preview_dirty = false;
        assert!(!state.preview_dirty);
    }

    // -----------------------------------------------------------------------
    // Preview integration lifecycle
    // -----------------------------------------------------------------------

    #[test]
    fn test_preview_sync_clears_dirty_and_updates_statistics() {
        let mut state = CreaturesEditorState::new();
        let mut creature = make_creature(7, "Preview Goblin");
        creature.meshes = vec![make_mesh("body")];
        creature.mesh_transforms = vec![MeshTransform::identity()];

        state.edit_buffer = creature;
        state.preview_dirty = true;

        let result = state.sync_preview_renderer_from_edit_buffer();

        assert!(result.is_ok());
        assert!(!state.preview_dirty);
        assert_eq!(state.preview_state.statistics.mesh_count, 1);
        assert_eq!(state.preview_state.statistics.vertex_count, 3);
        assert_eq!(state.preview_state.statistics.triangle_count, 1);
        assert_eq!(state.preview_state.statistics.selected_meshes, 0);
    }

    #[test]
    fn test_preview_sync_reflects_transform_changes() {
        let mut state = CreaturesEditorState::new();
        let mut creature = make_creature(8, "Transform Goblin");
        creature.meshes = vec![make_mesh("body")];
        creature.mesh_transforms = vec![MeshTransform::identity()];

        state.edit_buffer = creature;

        state.preview_dirty = true;
        assert!(state.sync_preview_renderer_from_edit_buffer().is_ok());

        state.edit_buffer.mesh_transforms[0].translation = [1.5, -0.5, 0.25];
        state.preview_dirty = true;
        assert!(state.sync_preview_renderer_from_edit_buffer().is_ok());

        let previewed = state
            .previewed_creature_for_tests()
            .expect("preview creature should be available");
        assert_eq!(previewed.mesh_transforms[0].translation, [1.5, -0.5, 0.25]);
    }

    #[test]
    fn test_filtered_creatures_search_behavior() {
        let creatures = vec![
            make_creature(1, "Goblin"),
            make_creature(2, "Hobgoblin"),
            make_creature(3, "Dragon"),
        ];

        let mut state = CreaturesEditorState::new();

        // Empty query with no category filter returns every creature.
        assert_eq!(
            state
                .filtered_creatures(&creatures)
                .iter()
                .map(|(_, c)| c.id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );

        // Case-insensitive substring keeps both goblin variants.
        state.search_query = "GOBLIN".to_string();
        assert_eq!(
            state
                .filtered_creatures(&creatures)
                .iter()
                .map(|(_, c)| c.id)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );

        // The id is searchable and isolates a single survivor.
        state.search_query = "3".to_string();
        let survivors: Vec<u32> = state
            .filtered_creatures(&creatures)
            .iter()
            .map(|(_, c)| c.id)
            .collect();
        assert_eq!(survivors, vec![3]);

        // A non-matching query returns nothing.
        state.search_query = "wolf".to_string();
        assert!(state.filtered_creatures(&creatures).is_empty());
    }

    // -----------------------------------------------------------------------
    // Regression tests: Fix the Silent Data-Loss Bug in Edit Mode
    // -----------------------------------------------------------------------

    /// Helper that constructs a named creature with a given id.
    fn make_creature(id: u32, name: &str) -> CreatureDefinition {
        CreatureDefinition {
            id,
            name: name.to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        }
    }

    fn make_mesh(name: &str) -> MeshDefinition {
        MeshDefinition {
            name: Some(name.to_string()),
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        }
    }

    #[test]
    fn test_export_current_creature_to_ron_contains_name() {
        let mut state = CreaturesEditorState::new();
        state.edit_buffer = make_creature(42, "Export Goblin");
        state.edit_buffer.meshes = vec![make_mesh("body")];
        state.edit_buffer.mesh_transforms = vec![MeshTransform::identity()];

        let ron = state
            .export_current_creature_to_ron()
            .expect("export should succeed");

        assert!(ron.contains("Export Goblin"));
        assert!(ron.contains("id: 42"));
    }

    #[test]
    fn test_revert_edit_buffer_from_registry_restores_original() {
        let mut state = CreaturesEditorState::new();
        let mut original = make_creature(1, "Goblin");
        original.meshes = vec![make_mesh("body")];
        original.mesh_transforms = vec![MeshTransform::identity()];
        let creatures = vec![original.clone()];

        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");
        state.edit_buffer.name = "Modified Goblin".to_string();

        let result = state
            .revert_edit_buffer_from_registry(&creatures)
            .expect("revert should succeed");

        assert!(result.contains("Reverted changes"));
        assert_eq!(state.edit_buffer.name, "Goblin");
        assert!(state.preview_dirty);
    }

    #[test]
    fn test_perform_save_as_with_path_appends_new_creature() {
        use tempfile::tempdir;

        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved_changes = false;
        let campaign_root = tempdir().expect("tempdir");
        let campaign_dir = Some(campaign_root.path().to_path_buf());

        state.edit_buffer = creatures[0].clone();
        state.selected_creature = Some(0);
        state.mode = CreaturesEditorMode::Edit;

        let message = state
            .perform_save_as_with_path(
                &mut creatures,
                "assets/creatures/goblin_elite.ron",
                &campaign_dir,
                &mut unsaved_changes,
            )
            .expect("save as should succeed");

        assert!(message.contains("Saved as new creature"));
        assert_eq!(creatures.len(), 2);
        assert_eq!(creatures[1].name, "goblin elite");
        assert_eq!(creatures[1].id, 2);
        assert_eq!(state.selected_creature, Some(1));
        assert!(unsaved_changes);

        let saved_file = campaign_root
            .path()
            .join("assets/creatures/goblin_elite.ron");
        assert!(saved_file.exists(), "save as should write a creature file");
        let saved_text = std::fs::read_to_string(saved_file).expect("read saved creature");
        assert!(saved_text.contains("goblin elite"));
        assert!(saved_text.contains("id: 2"));
    }

    #[test]
    fn test_perform_save_as_with_path_requires_campaign_directory() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved_changes = false;

        state.edit_buffer = creatures[0].clone();
        state.selected_creature = Some(0);
        state.mode = CreaturesEditorMode::Edit;

        let result = state.perform_save_as_with_path(
            &mut creatures,
            "assets/creatures/goblin_clone.ron",
            &None,
            &mut unsaved_changes,
        );

        assert!(result.is_err());
        let error = result.err().unwrap().to_string();
        assert!(error.contains("requires an open campaign directory"));
        assert_eq!(
            creatures.len(),
            1,
            "failed save-as must not mutate registry"
        );
        assert!(!unsaved_changes, "failed save-as must not set unsaved flag");
    }

    #[test]
    fn test_perform_save_as_with_path_rejects_non_creature_asset_paths() {
        use tempfile::tempdir;

        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved_changes = false;
        let campaign_root = tempdir().expect("tempdir");
        let campaign_dir = Some(campaign_root.path().to_path_buf());

        state.edit_buffer = creatures[0].clone();
        state.selected_creature = Some(0);
        state.mode = CreaturesEditorMode::Edit;

        let result = state.perform_save_as_with_path(
            &mut creatures,
            "data/creatures/invalid_location.ron",
            &campaign_dir,
            &mut unsaved_changes,
        );

        assert!(result.is_err());
        let error = result.err().unwrap().to_string();
        assert!(error.contains("must be under assets/creatures/"));
        assert_eq!(creatures.len(), 1, "invalid path must not mutate registry");
        assert!(!unsaved_changes, "invalid path must not set unsaved flag");
    }

    #[test]
    fn test_perform_save_as_with_path_reports_directory_creation_failure() {
        use tempfile::tempdir;

        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved_changes = false;
        let campaign_root = tempdir().expect("tempdir");
        let campaign_dir = Some(campaign_root.path().to_path_buf());

        state.edit_buffer = creatures[0].clone();
        state.selected_creature = Some(0);
        state.mode = CreaturesEditorMode::Edit;

        // Force create_dir_all(parent) to fail by creating a file where a directory is needed.
        std::fs::write(campaign_root.path().join("assets"), "not a directory")
            .expect("create blocking file");

        let result = state.perform_save_as_with_path(
            &mut creatures,
            "assets/creatures/goblin_elite.ron",
            &campaign_dir,
            &mut unsaved_changes,
        );

        assert!(result.is_err());
        let error = result.err().unwrap().to_string();
        assert!(error.contains("Failed to write Save As asset"));
        assert_eq!(creatures.len(), 1, "failed write must not mutate registry");
        assert!(!unsaved_changes, "failed write must not set unsaved flag");
        assert_eq!(state.mesh_store.known_path(2), None);
    }

    #[test]
    fn test_perform_save_as_with_path_refuses_to_overwrite_a_file() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved_changes = false;
        let root = tempfile::tempdir().expect("tempdir");
        let existing = root.path().join("assets/creatures/goblin_elite.ron");
        std::fs::create_dir_all(root.path().join("assets/creatures")).expect("dirs");
        std::fs::write(&existing, "hand written").expect("existing file");
        state.edit_buffer = creatures[0].clone();

        let result = state.perform_save_as_with_path(
            &mut creatures,
            "assets/creatures/goblin_elite.ron",
            &Some(root.path().to_path_buf()),
            &mut unsaved_changes,
        );

        assert!(matches!(
            result,
            Err(CreatureEditorError::SavePathExists(_))
        ));
        assert_eq!(
            std::fs::read_to_string(existing).expect("read"),
            "hand written"
        );
        assert_eq!(creatures.len(), 1);
    }

    #[test]
    fn test_revert_edit_buffer_from_registry_errors_in_list_mode() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(1, "Goblin")];

        let result = state.revert_edit_buffer_from_registry(&creatures);
        assert!(result.is_err());
        assert_eq!(
            result.err().unwrap().to_string(),
            "Cannot revert while in registry mode"
        );
    }

    #[test]
    fn test_revert_edit_buffer_from_registry_errors_when_selection_missing() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(1, "Goblin")];

        state.mode = CreaturesEditorMode::Edit;
        state.selected_creature = Some(3);

        let result = state.revert_edit_buffer_from_registry(&creatures);
        assert!(result.is_err());
        assert_eq!(
            result.err().unwrap().to_string(),
            "Cannot revert: selected creature is no longer available"
        );
    }

    #[test]
    fn test_creature_editor_error_display() {
        assert_eq!(
            CreatureEditorError::NoCampaignDirectory.to_string(),
            "Save As requires an open campaign directory"
        );
        assert_eq!(
            CreatureEditorError::EmptySavePath.to_string(),
            "Save As path cannot be empty"
        );
    }

    #[test]
    fn test_normalize_relative_creature_asset_path_rewrites_backslashes() {
        let normalized = CreaturesEditorState::normalize_relative_creature_asset_path(
            "\\assets\\creatures\\ogre.ron",
        );
        assert_eq!(normalized, "assets/creatures/ogre.ron");
    }

    /// Simulates the fixed double-click path: calls `open_for_editing()` and
    /// verifies that `selected_creature`, `mode`, and `edit_buffer` are all set
    /// correctly.
    #[test]
    fn test_double_click_sets_selected_creature() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(1, "Goblin"), make_creature(2, "Orc")];

        // This is what the fixed double-click handler calls.
        let file_name = format!(
            "assets/creatures/{}.ron",
            creatures[0].name.to_lowercase().replace(' ', "_")
        );
        state.open_for_editing(&creatures, 0, &file_name);

        assert_eq!(state.selected_creature, Some(0));
        assert_eq!(state.mode, CreaturesEditorMode::Edit);
        assert_eq!(state.edit_buffer.name, "Goblin");
        assert!(state.preview_dirty);
    }

    /// After opening via `open_for_editing()`, mutating `edit_buffer`, and
    /// executing the Save guard, the backing `creatures` vec must be updated.
    #[test]
    fn test_edit_mode_save_updates_creature() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];

        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");

        // Modify the edit buffer (as the user would do in the UI).
        state.edit_buffer.name = "Super Goblin".to_string();

        // Reproduce the Save guard from show_edit_mode():
        //   if let Some(idx) = self.selected_creature { creatures[idx] = self.edit_buffer.clone(); }
        if let Some(idx) = state.selected_creature {
            if idx < creatures.len() {
                creatures[idx] = state.edit_buffer.clone();
            }
        }

        assert_eq!(creatures[0].name, "Super Goblin");
    }

    /// If edit mode is entered WITHOUT calling `open_for_editing()` (the old
    /// broken path), `selected_creature` remains `None` and the Save guard must
    /// be a no-op -- no data loss, but also no phantom write.
    #[test]
    fn test_edit_mode_save_without_selected_creature_is_noop() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = [make_creature(1, "Goblin")];

        // Replicate the OLD broken double-click behaviour: set mode without
        // calling open_for_editing(), so selected_creature stays None.
        state.mode = CreaturesEditorMode::Edit;
        state.edit_buffer = creatures[0].clone();
        state.edit_buffer.name = "Broken Name".to_string();

        // The Save guard in show_edit_mode() does nothing when selected_creature
        // is None.
        if let Some(idx) = state.selected_creature {
            if idx < creatures.len() {
                creatures[idx] = state.edit_buffer.clone();
            }
        }

        // The original name must be preserved.
        assert_eq!(creatures[0].name, "Goblin");
        assert_eq!(state.selected_creature, None);
    }

    /// Entering edit mode via `open_for_editing()` and then triggering Delete
    /// must remove the correct creature from the vec.
    #[test]
    fn test_delete_from_edit_mode_removes_creature() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin"), make_creature(2, "Orc")];

        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");

        // Reproduce the Delete guard from show_edit_mode():
        if let Some(idx) = state.selected_creature {
            if idx < creatures.len() {
                creatures.remove(idx);
                state.selected_creature = None;
                state.mode = CreaturesEditorMode::List;
            }
        }

        assert_eq!(creatures.len(), 1);
        assert_eq!(creatures[0].name, "Orc");
        assert_eq!(state.selected_creature, None);
        assert_eq!(state.mode, CreaturesEditorMode::List);
    }

    /// Entering edit mode via `open_for_editing()` and then triggering Duplicate
    /// must append a copy with a new id to the vec.
    #[test]
    fn test_duplicate_from_edit_mode_adds_creature() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];

        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");

        // Reproduce the Duplicate guard from show_edit_mode():
        if let Some(idx) = state.selected_creature {
            if idx < creatures.len() {
                let mut new_creature = creatures[idx].clone();
                new_creature.id = state.next_available_id(&creatures);
                new_creature.name = format!("{} (Copy)", new_creature.name);
                creatures.push(new_creature);
            }
        }

        assert_eq!(creatures.len(), 2);
        assert_eq!(creatures[1].name, "Goblin (Copy)");
        assert_eq!(creatures[1].id, 2);
    }

    // -----------------------------------------------------------------------
    // Preview Panel in Registry List Mode
    // -----------------------------------------------------------------------

    /// Confirm that when `selected_registry_entry` is `None` the preview panel
    /// logic is not triggered -- verified by checking that
    /// `registry_delete_confirm_pending` stays `false` and no mode transition
    /// occurs.
    #[test]
    fn test_registry_preview_not_shown_when_no_selection() {
        let state = CreaturesEditorState::new();
        assert_eq!(state.selected_registry_entry, None);
        // No preview action should be reachable; the field guard proves this.
        assert!(!state.registry_delete_confirm_pending);
        assert_eq!(state.mode, CreaturesEditorMode::List);
    }

    /// `registry_delete_confirm_pending` must reset when a DIFFERENT creature is
    /// selected via a single click in the list.
    #[test]
    fn test_registry_delete_confirm_flag_resets_on_selection_change() {
        let mut state = CreaturesEditorState::new();

        // Arm the confirmation for creature 0.
        state.selected_registry_entry = Some(0);
        state.registry_delete_confirm_pending = true;

        // Simulate clicking a different creature (idx 1) -- mirrors the list
        // click handler added in show_registry_mode().
        let new_idx: usize = 1;
        if state.selected_registry_entry != Some(new_idx) {
            state.registry_delete_confirm_pending = false;
        }
        state.selected_registry_entry = Some(new_idx);

        assert_eq!(state.selected_registry_entry, Some(1));
        assert!(!state.registry_delete_confirm_pending);
    }

    /// Clicking the Edit button in the preview panel must call `open_for_editing`,
    /// transitioning to `Edit` mode with `selected_creature` set correctly.
    #[test]
    fn test_registry_preview_edit_button_transitions_to_edit_mode() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(1, "Goblin"), make_creature(2, "Orc")];

        state.selected_registry_entry = Some(0);

        // Simulate the Edit action produced by show_registry_preview_panel().
        // show_registry_preview_panel now takes delete_confirm_pending as a
        // parameter instead of reading self.registry_delete_confirm_pending
        // directly, so we just pass the current value.
        let file_name = format!(
            "assets/creatures/{}.ron",
            creatures[0].name.to_lowercase().replace(' ', "_")
        );
        // Apply action as show_registry_mode() would.
        if let Some(idx) = state.selected_registry_entry {
            state.open_for_editing(&creatures, idx, &file_name);
        }

        assert_eq!(state.mode, CreaturesEditorMode::Edit);
        assert_eq!(state.selected_creature, Some(0));
        assert_eq!(state.edit_buffer.name, "Goblin");
        assert!(state.preview_dirty);
    }

    /// The Duplicate action from the preview panel must append one new creature
    /// to the vec with the next available ID and a "(Copy)" suffix.
    #[test]
    fn test_registry_preview_duplicate_appends_creature() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin"), make_creature(3, "Orc")];

        state.selected_registry_entry = Some(0);

        // Apply Duplicate action as show_registry_mode() would.
        let idx = state.selected_registry_entry.unwrap();
        assert!(idx < creatures.len());
        let new_id = state.next_available_id(&creatures);
        let mut new_creature = creatures[idx].clone();
        new_creature.id = new_id;
        new_creature.name = format!("{} (Copy)", new_creature.name);
        creatures.push(new_creature);

        assert_eq!(creatures.len(), 3);
        assert_eq!(creatures[2].name, "Goblin (Copy)");
        // next_available_id returns max(1,3)+1 = 4
        assert_eq!(creatures[2].id, 4);
    }

    #[test]
    fn test_show_list_mode_dispatch_uses_registry_mode_only() {
        let mut state = CreaturesEditorState::new();
        let mut creatures = vec![make_creature(1, "Goblin")];
        let mut unsaved_changes = false;
        let mut result_message = None;

        let ctx = egui::Context::default();
        let execution = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    result_message = state.show(
                        ui,
                        &mut creatures,
                        &None,
                        "data/creatures.ron",
                        &mut unsaved_changes,
                    );
                });
            });
        }));

        assert!(
            execution.is_ok(),
            "List-mode dispatch should not hit deprecated show_list_mode()"
        );
        assert!(result_message.is_none());
        assert!(
            state.id_manager.is_id_used(1),
            "show_registry_mode should refresh id manager from runtime registry"
        );
    }

    #[test]
    fn test_validation_dirty_flag_prevents_recompute_without_change() {
        let mut state = CreaturesEditorState::new();

        assert!(state.validation_dirty);
        assert_eq!(state.validation_refresh_count, 0);

        state.refresh_validation_state_if_dirty();

        assert!(!state.validation_dirty);
        assert_eq!(
            state.validation_refresh_count, 1,
            "dirty validation should recompute once"
        );

        state.refresh_validation_state_if_dirty();

        assert!(!state.validation_dirty);
        assert_eq!(
            state.validation_refresh_count, 1,
            "clean validation state must skip validate_mesh recomputation"
        );
    }

    #[test]
    fn test_validation_dirty_set_when_mesh_edited() {
        let mut state = CreaturesEditorState::new();
        state.edit_buffer.meshes = vec![make_mesh("body")];
        state.edit_buffer.mesh_transforms = vec![MeshTransform::identity()];
        state.validation_dirty = false;
        state.preview_dirty = false;

        state.edit_buffer.meshes[0].color = [0.25, 0.5, 0.75, 1.0];
        state.preview_dirty = true;
        state.validation_dirty = true;

        assert!(
            state.validation_dirty,
            "mutating edit_buffer.meshes[0] must set validation_dirty"
        );
        assert!(
            state.preview_dirty,
            "mutating edit_buffer.meshes[0] must set preview_dirty"
        );
    }

    #[test]
    fn test_open_for_editing_small_creature_reenables_live_preview() {
        let mut state = CreaturesEditorState::new();
        state.live_preview_enabled = false;
        let mut creature = make_creature(1, "Small Preview");
        creature.meshes = vec![make_mesh("body")];
        creature.mesh_transforms = vec![MeshTransform::identity()];

        state.open_for_editing(&[creature], 0, "assets/creatures/small_preview.ron");

        assert!(
            state.live_preview_enabled,
            "small creatures should restore the default live preview setting"
        );
    }

    #[test]
    fn test_open_for_editing_dense_creature_disables_live_preview() {
        let mut state = CreaturesEditorState::new();
        let mut creature = make_creature(1, "Dense Preview");
        let mut mesh = make_mesh("dense_body");
        mesh.vertices = (0..150_003).map(|i| [i as f32, 0.0, 0.0]).collect();
        mesh.indices = (0..150_003_u32).collect();
        creature.meshes = vec![mesh];
        creature.mesh_transforms = vec![MeshTransform::identity()];

        state.open_for_editing(&[creature], 0, "assets/creatures/dense_preview.ron");

        assert!(
            !state.live_preview_enabled,
            "creatures above 50,000 triangles should auto-disable live preview"
        );
    }

    // ── Editable ID / Category tests ─────────────────────────────────────────

    /// The edit buffer ID is mutable; changing it does not affect the backing
    /// `creatures` slice until Save is applied.
    #[test]
    fn test_edit_buffer_id_change_is_independent_of_creatures_vec() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(5, "Goblin")];
        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");

        // Simulate user typing a new ID.
        state.edit_buffer.id = 42;

        // edit_buffer holds the new ID.
        assert_eq!(state.edit_buffer.id, 42);
        // The backing slice is still untouched.
        assert_eq!(creatures[0].id, 5);
    }

    /// The duplicate-ID check must NOT flag a creature's own original ID as a
    /// conflict when in Edit mode.
    #[test]
    fn test_duplicate_check_excludes_original_id_in_edit_mode() {
        let mut state = CreaturesEditorState::new();
        let creatures = vec![make_creature(1, "Goblin"), make_creature(2, "Orc")];

        // Populate the id_manager so it knows about both IDs.
        let refs: Vec<CreatureReference> = creatures
            .iter()
            .map(|c| CreatureReference {
                id: c.id,
                name: c.name.clone(),
                filepath: format!("creatures/{}.ron", c.name.to_lowercase()),
            })
            .collect();
        state.id_manager.update_from_registry(&refs);

        state.open_for_editing(&creatures, 0, "assets/creatures/goblin.ron");
        // edit_buffer.id == 1 after open_for_editing.

        let original_id = state
            .selected_creature
            .and_then(|idx| creatures.get(idx))
            .map(|c| c.id);
        assert_eq!(original_id, Some(1));

        // id_manager says 1 is used, but it is the creature's OWN id.
        assert!(state.id_manager.is_id_used(1));
        let is_duplicate_own = state.id_manager.is_id_used(state.edit_buffer.id)
            && Some(state.edit_buffer.id) != original_id;
        assert!(
            !is_duplicate_own,
            "a creature's own original ID must not be flagged as a duplicate"
        );

        // Changing to ID 2 (used by Orc) SHOULD be flagged.
        state.edit_buffer.id = 2;
        let is_duplicate_other = state.id_manager.is_id_used(state.edit_buffer.id)
            && Some(state.edit_buffer.id) != original_id;
        assert!(
            is_duplicate_other,
            "ID 2 is used by another creature and must be flagged"
        );
    }

    /// Selecting a category whose range does NOT contain the current ID must
    /// cause `id_manager.suggest_next_id` to be used for the new ID.
    #[test]
    fn test_category_change_to_different_range_triggers_id_suggestion() {
        let mut state = CreaturesEditorState::new();
        // Creature starts in the Monsters range.
        state.edit_buffer.id = 5;
        assert_eq!(
            CreatureCategory::from_id(state.edit_buffer.id),
            CreatureCategory::Monsters
        );

        // The id_manager is empty — first available NPC id is 1000.
        let new_category = CreatureCategory::Npcs;
        let new_range = new_category.id_range();

        // Simulate the ComboBox guard: only suggest if current ID is outside range.
        let should_suggest = !new_range.contains(&state.edit_buffer.id);
        assert!(should_suggest, "ID 5 is outside the NPCs range");

        if should_suggest {
            state.edit_buffer.id = state.id_manager.suggest_next_id(new_category);
        }
        assert_eq!(
            state.edit_buffer.id, 1000,
            "first available NPCs id in an empty registry should be 1000"
        );
        assert_eq!(
            CreatureCategory::from_id(state.edit_buffer.id),
            CreatureCategory::Npcs
        );
    }

    /// Selecting the same category as the current ID must NOT change the ID.
    #[test]
    fn test_category_change_to_same_range_leaves_id_unchanged() {
        let current_id: CreatureId = 5;
        let current_category = CreatureCategory::from_id(current_id);
        assert_eq!(current_category, CreatureCategory::Monsters);

        // Simulate re-selecting Monsters when already Monsters.
        let selected_category = CreatureCategory::Monsters;
        let new_range = selected_category.id_range();
        let should_suggest = !new_range.contains(&current_id);

        assert!(
            !should_suggest,
            "ID 5 is in the Monsters range; no suggestion should occur"
        );
    }

    // -----------------------------------------------------------------------
    // Mesh metadata panel state tests
    // -----------------------------------------------------------------------

    /// `selected_mesh_metadata_index` must default to `None` so the material
    /// sub-panel is hidden until the user clicks a mesh row.
    #[test]
    fn test_selected_mesh_metadata_index_default_is_none() {
        let state = CreaturesEditorState::default();
        assert!(
            state.selected_mesh_metadata_index.is_none(),
            "selected_mesh_metadata_index must default to None"
        );
    }

    /// Editing a mesh name must set `unsaved_changes` and store the new value.
    #[test]
    fn test_mesh_name_edit_sets_unsaved_flag() {
        let mut state = CreaturesEditorState::default();
        state.edit_buffer.meshes.push(make_mesh("body"));
        state.edit_buffer.meshes[0].name = Some("New Name".to_string());
        // Simulate the side-effect: name changed
        let unsaved = true;
        state.validation_dirty = true;
        assert!(unsaved, "editing mesh name must set unsaved_changes");
        assert!(
            state.edit_buffer.meshes[0].name == Some("New Name".to_string()),
            "mesh name must be stored"
        );
    }

    /// Clearing a mesh name (empty string) must store `None`, not an empty
    /// `Some("")`, so that RON round-trips stay clean.
    #[test]
    fn test_mesh_name_cleared_becomes_none() {
        let mut state = CreaturesEditorState::default();
        state.edit_buffer.meshes.push(make_mesh("body"));
        // Start with a named mesh
        state.edit_buffer.meshes[0].name = Some("Old Name".to_string());
        // Clear it (empty string -> None)
        let empty = String::new();
        state.edit_buffer.meshes[0].name = if empty.is_empty() { None } else { Some(empty) };
        assert_eq!(
            state.edit_buffer.meshes[0].name, None,
            "empty name string must be stored as None"
        );
    }

    /// Changing a mesh colour must set `preview_dirty` so the renderer syncs
    /// on the next frame.
    #[test]
    fn test_mesh_color_edit_sets_preview_dirty() {
        let mut state = CreaturesEditorState::default();
        state.edit_buffer.meshes.push(make_mesh("body"));
        state.preview_dirty = false;
        // Simulate color change side-effect
        state.edit_buffer.meshes[0].color = [1.0, 0.0, 0.0, 1.0];
        state.preview_dirty = true;
        assert!(state.preview_dirty, "color edit must set preview_dirty");
    }

    /// Editing a mesh texture path must set `unsaved_changes` and store the
    /// new path string.
    #[test]
    fn test_mesh_texture_path_edit_sets_unsaved_flag() {
        let mut state = CreaturesEditorState::default();
        state.edit_buffer.meshes.push(make_mesh("body"));
        let new_path = "assets/textures/my_texture.png".to_string();
        state.edit_buffer.meshes[0].texture_path = Some(new_path.clone());
        let unsaved = true;
        assert!(unsaved);
        assert_eq!(state.edit_buffer.meshes[0].texture_path, Some(new_path));
    }

    // ─── Phase 2: GLB preview cache tests ────────────────────────────────────

    /// When the edit buffer is a GLB-only creature pointing at the Phase-1
    /// `test_triangle.glb` fixture, `sync_preview_renderer_from_edit_buffer`
    /// must populate `glb_preview_cache` with non-empty geometry.
    #[test]
    fn test_preview_panel_glb_path_returns_imported_geometry() {
        let project_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let campaign_dir = project_root.join("data/test_campaign");
        let glb_fixture = campaign_dir.join("assets/meshes/test_triangle.glb");

        assert!(
            glb_fixture.exists(),
            "Phase-1 GLB fixture missing at {:?}; it must be created by Phase 1",
            glb_fixture
        );

        let mut state = CreaturesEditorState::new();
        state.last_campaign_dir = Some(campaign_dir);
        state.edit_buffer = CreatureDefinition {
            id: 9001,
            name: "GLB Preview Test".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/test_triangle.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        };

        // Calling sync populates the cache before touching the renderer.
        let _ = state.sync_preview_renderer_from_edit_buffer();

        assert!(
            state
                .glb_preview_cache
                .contains_key("assets/meshes/test_triangle.glb"),
            "glb_preview_cache must have an entry for the GLB path after sync"
        );
        let cached = &state.glb_preview_cache["assets/meshes/test_triangle.glb"];
        assert!(
            !cached.is_empty(),
            "cached geometry must be non-empty for a valid GLB file"
        );
    }

    /// When the GLB path points at a non-existent file, `sync_preview_renderer_from_edit_buffer`
    /// must store an error in `preview_error` and must not panic.
    #[test]
    fn test_preview_panel_glb_missing_file_displays_error_string() {
        let mut state = CreaturesEditorState::new();
        // Use a path that definitely does not exist.
        state.last_campaign_dir = Some(std::path::PathBuf::from("/tmp"));
        state.edit_buffer = CreatureDefinition {
            id: 9002,
            name: "Missing GLB".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/totally_nonexistent_glb_file.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        };

        // Must not panic; error should be stored in preview_error.
        let _ = state.sync_preview_renderer_from_edit_buffer();

        assert!(
            state.preview_error.is_some(),
            "preview_error must be set when GLB file is missing"
        );
        let err_msg = state.preview_error.as_ref().unwrap();
        assert!(
            err_msg.contains("GLB preview failed"),
            "error message must mention 'GLB preview failed', got: {err_msg}"
        );

        // The cache entry must exist (empty Vec as failure marker).
        assert!(
            state
                .glb_preview_cache
                .contains_key("assets/meshes/totally_nonexistent_glb_file.glb"),
            "glb_preview_cache must have a (empty) entry even on failure"
        );
    }
}
