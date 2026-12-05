// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Landscape definition list and palette editor for the Campaign Builder.
//!
//! The Landscape editor gives authors a focused palette of reusable static
//! environment definitions loaded from `data/landscape.ron`. Imported OBJ/GLB
//! meshes are created through the Importer tab and upserted into this list.

use crate::editor_context::EditorContext;
use crate::ui_helpers::{
    handle_reload, handle_toolbar_action, show_standard_list_item, EditorToolbar, ItemAction,
    MetadataBadge, StandardListItemConfig, ToolbarAction, TwoColumnLayout,
};
use antares::domain::types::LandscapeId;
use antares::domain::visual::{CreatureDefinition, CreatureReference};
use antares::domain::world::landscape::{LandscapeCategory, LandscapeDefinition};
use antares::sdk::database::MapDatabase;
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Smallest mesh scale the author can enter in the edit form.
const MESH_SCALE_MIN: f32 = 0.001;
/// Largest mesh scale the author can enter in the edit form.
const MESH_SCALE_MAX: f32 = 100.0;
/// Decimal places the mesh scale widget may use. The `DragValue` re-parses its
/// own text when it loses focus, so too few decimals would round an untouched
/// value and make it look edited.
const MESH_SCALE_MAX_DECIMALS: usize = 12;
/// Relative difference below which two mesh scales count as the same value.
/// Absorbs the few-ulp noise of a widget text round-trip.
const MESH_SCALE_TOLERANCE: f32 = 32.0 * f32::EPSILON;

/// Why a mesh scale could not be written to its mesh file.
#[derive(Debug, Error)]
enum MeshScaleError {
    #[error("mesh #{0} is not in the landscape mesh registry")]
    UnknownMesh(u32),
    #[error("failed to read {}: {source}", .path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("no top-level scale field found in {}", .path.display())]
    ScaleNotFound { path: PathBuf },
    #[error("failed to write {}: {source}", .path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Why `landscape.ron` or the landscape mesh registry could not be accessed.
#[derive(Debug, Error)]
enum LandscapeFileError {
    #[error("failed to read {}: {source}", .path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse {}: {message}", .path.display())]
    Parse { path: PathBuf, message: String },
    #[error("failed to serialize {}: {source}", .path.display())]
    Serialize { path: PathBuf, source: ron::Error },
    #[error("failed to write {}: {source}", .path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// The mesh scale as it was read from disk when the author started editing it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct MeshScaleBaseline {
    /// Mesh the scale belongs to; `None` when no mesh is linked.
    mesh_id: Option<u32>,
    /// Value first shown in the scale widget for that mesh.
    scale: f32,
}

impl MeshScaleBaseline {
    /// Reads the current scale of `mesh_id` from disk.
    fn load(
        mesh_id: Option<u32>,
        available_meshes: &[CreatureReference],
        campaign_dir: Option<&Path>,
    ) -> Self {
        Self {
            mesh_id,
            scale: load_mesh_scale(mesh_id, available_meshes, campaign_dir),
        }
    }
}

/// Re-reads the baseline and the widget buffer when the selected mesh no longer
/// matches the one they were read from. Returns `true` when they were reloaded.
fn sync_mesh_scale(
    selected_mesh: Option<u32>,
    available_meshes: &[CreatureReference],
    campaign_dir: Option<&Path>,
    baseline: &mut MeshScaleBaseline,
    buffer: &mut f32,
) -> bool {
    if baseline.mesh_id == selected_mesh {
        return false;
    }
    *baseline = MeshScaleBaseline::load(selected_mesh, available_meshes, campaign_dir);
    *buffer = baseline.scale;
    true
}

/// Decides whether saving must write a mesh scale.
///
/// Returns the mesh to update only when a mesh is selected, `value` belongs to
/// that mesh, and the author changed it from the value read from disk.
fn mesh_scale_to_write(
    selected_mesh: Option<u32>,
    baseline: MeshScaleBaseline,
    value: f32,
) -> Option<u32> {
    let mesh_id = selected_mesh?;
    if baseline.mesh_id != Some(mesh_id) {
        return None;
    }
    let unchanged = value.to_bits() == baseline.scale.to_bits()
        || (value - baseline.scale).abs()
            <= value.abs().max(baseline.scale.abs()) * MESH_SCALE_TOLERANCE;
    (!unchanged).then_some(mesh_id)
}

/// Signal requested by the Landscape editor.
///
/// # Examples
///
/// ```
/// use campaign_builder::landscape_editor::LandscapeEditorSignal;
///
/// let signal = LandscapeEditorSignal::OpenInObjImporter;
/// assert_eq!(signal, LandscapeEditorSignal::OpenInObjImporter);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandscapeEditorSignal {
    /// Switch to the Importer tab and prepare it for landscape mesh export.
    OpenInObjImporter,
}

#[derive(Debug, Default, PartialEq)]
enum LandscapeEditorMode {
    #[default]
    List,
    Edit,
}

/// View state for the Landscape editor tab.
///
/// # Examples
///
/// ```
/// use campaign_builder::landscape_editor::LandscapeEditorState;
///
/// let state = LandscapeEditorState::new();
/// assert!(state.search_query.is_empty());
/// assert!(state.category_filter.is_none());
/// ```
#[derive(Debug, Default)]
pub struct LandscapeEditorState {
    /// Search text used to filter landscape definitions by name or tag.
    pub search_query: String,
    /// Optional category filter.
    pub category_filter: Option<LandscapeCategory>,
    /// Selected definition index in the visible source vector.
    pub selected_landscape: Option<usize>,
    /// Deferred signal consumed by `CampaignBuilderApp`.
    pub requested_signal: Option<LandscapeEditorSignal>,

    // Edit mode fields.
    mode: LandscapeEditorMode,
    /// Definition being edited. Its `id` locates the entry to replace, so the
    /// list may be reordered or reloaded while the form is open.
    edit_buffer: Option<LandscapeDefinition>,
    /// Comma-separated tags string edited as a single text field.
    tags_buffer: String,
    /// Description string buffer (empty means None).
    description_buffer: String,
    /// Icon/emoji buffer (empty means None).
    icon_buffer: String,

    // Texture validation cache: (definition_id, status_string).
    // Only recomputed when the selected definition ID changes, so the
    // blocking file reads in landscape_texture_validation_status are not
    // called on every render frame (which caused the right-click "timeout").
    texture_validation_cache: Option<(u32, String)>,
    // Mesh scale cache: (definition_id, scale_or_None_if_no_mesh).
    // Mirrors texture_validation_cache — refreshed once per selection change.
    mesh_scale_preview_cache: Option<(u32, Option<f32>)>,
    /// Cached mesh options loaded from `landscape_mesh_registry.ron` when
    /// entering edit mode. Populated once per edit session; used to drive
    /// the Mesh picker ComboBox without re-reading the registry every frame.
    available_meshes: Vec<CreatureReference>,
    /// Scale value read from the linked mesh file's `CreatureDefinition.scale`
    /// when entering edit mode. Allows the author to correct import-time scale
    /// errors (e.g. OBJ imported at 0.01 instead of 1.0) without leaving the
    /// Landscape Editor. Only meaningful when `edit_buffer.mesh_id` is `Some`.
    mesh_scale_buffer: f32,
    /// Mesh and scale that `mesh_scale_buffer` was loaded from. Saving writes
    /// the mesh file only when the buffer differs from this.
    mesh_scale_baseline: MeshScaleBaseline,

    /// Pending delete awaiting confirmation because the definition is still
    /// placed on one or more maps. `None` when no delete is in progress, or
    /// once a delete with zero map placements has already gone through
    /// (those are removed immediately without a confirmation step).
    pending_delete_confirm: Option<PendingDeleteConfirm>,
    /// Whether the editor should auto-load landscape definitions on the next
    /// `show()` call. Set to `true` by `reset_for_new_campaign()` so that the
    /// first render after opening a campaign populates `defs` from disk.
    pub needs_initial_load: bool,
    /// Set when the definitions were read from disk successfully. Guards
    /// campaign saves against writing `[]` over a file that was never loaded.
    pub loaded_from_file: bool,
    /// Why the last attempt to read the definitions file failed, if it did.
    load_error: Option<String>,
}

/// State for a landscape-definition delete that requires confirmation
/// because it is still referenced by at least one map placement.
///
/// Deleting a [`LandscapeDefinition`] that's still placed on a map leaves a
/// dangling `landscape_id` behind — the campaign then fails to load with a
/// "references missing landscape ID" error the next time it's opened. This
/// struct captures the id/name at the moment Delete was clicked so the
/// confirmation dialog can show what would break, and so the actual removal
/// (triggered separately, once confirmed) can re-locate the entry by id
/// rather than trusting a list index that may have shifted by then.
#[derive(Debug, Clone)]
struct PendingDeleteConfirm {
    id: LandscapeId,
    name: String,
    usage_count: usize,
}

impl LandscapeEditorState {
    /// Creates a fresh Landscape editor state.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::landscape_editor::LandscapeEditorState;
    ///
    /// let state = LandscapeEditorState::new();
    /// assert!(state.search_query.is_empty());
    /// ```
    pub fn new() -> Self {
        Self {
            needs_initial_load: true,
            ..Self::default()
        }
    }

    /// Reset editor state for a new or freshly-opened campaign.
    ///
    /// Clears all transient state and sets `needs_initial_load = true` so that
    /// `show()` performs an auto-load the first time the Landscape tab is
    /// rendered after opening a campaign.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::landscape_editor::LandscapeEditorState;
    ///
    /// let mut state = LandscapeEditorState::new();
    /// state.needs_initial_load = false;
    /// state.reset_for_new_campaign();
    /// assert!(state.needs_initial_load);
    /// ```
    pub fn reset_for_new_campaign(&mut self) {
        self.search_query.clear();
        self.category_filter = None;
        self.selected_landscape = None;
        self.mode = LandscapeEditorMode::List;
        self.edit_buffer = None;
        self.tags_buffer.clear();
        self.description_buffer.clear();
        self.icon_buffer.clear();
        self.texture_validation_cache = None;
        self.mesh_scale_preview_cache = None;
        self.available_meshes.clear();
        self.mesh_scale_buffer = 1.0;
        self.mesh_scale_baseline = MeshScaleBaseline::default();
        self.pending_delete_confirm = None;
        self.needs_initial_load = true;
        self.loaded_from_file = false;
        self.load_error = None;
    }

    /// Renders the landscape definition list and selected definition preview.
    ///
    /// On the first call after a campaign change (`needs_initial_load`),
    /// auto-loads `defs` from disk if `ctx.campaign_dir` is `Some`.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::landscape_editor::LandscapeEditorState;
    ///
    /// # fn render(ui: &mut eframe::egui::Ui, ctx: &mut campaign_builder::editor_context::EditorContext<'_>) {
    /// let mut state = LandscapeEditorState::new();
    /// let mut definitions = Vec::new();
    /// state.show(ui, &mut definitions, ctx);
    /// # }
    /// ```
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        defs: &mut Vec<LandscapeDefinition>,
        ctx: &mut EditorContext<'_>,
    ) {
        if self.needs_initial_load {
            self.auto_load(defs, ctx);
            self.needs_initial_load = false;
        }

        let toolbar_action = EditorToolbar::new("Landscape")
            .with_search(&mut self.search_query)
            .with_merge_mode(ctx.file_load_merge_mode)
            .with_total_count(defs.len())
            .with_id_salt("landscape_toolbar")
            .show(ui);

        if toolbar_action != ToolbarAction::None {
            self.apply_toolbar_action(toolbar_action, defs, ctx);
            ui.ctx().request_repaint();
        }

        if self.mode == LandscapeEditorMode::Edit {
            self.show_edit(ui, defs, ctx);
        } else {
            self.show_list(ui, defs, ctx);
        }
    }

    /// Reads the definitions file on the first render after a campaign change.
    /// A missing file is valid; an unreadable one is reported and remembered.
    fn auto_load(&mut self, defs: &mut Vec<LandscapeDefinition>, ctx: &mut EditorContext<'_>) {
        let Some(dir) = ctx.campaign_dir else {
            return;
        };
        let path = dir.join(ctx.data_file);
        if !path.exists() {
            return;
        }
        match read_landscape_file(&path) {
            Ok(loaded) => {
                *defs = loaded;
                self.loaded_from_file = true;
                self.load_error = None;
            }
            Err(error) => {
                let message = error.to_string();
                *ctx.status_message = format!("Landscape definitions not loaded: {message}");
                self.load_error = Some(message);
            }
        }
    }

    /// Runs a toolbar action. If it changes or removes the definition being
    /// edited, the form is closed so that stale values cannot be saved over it.
    fn apply_toolbar_action(
        &mut self,
        action: ToolbarAction,
        defs: &mut Vec<LandscapeDefinition>,
        ctx: &mut EditorContext<'_>,
    ) {
        if action == ToolbarAction::New {
            self.requested_signal = Some(LandscapeEditorSignal::OpenInObjImporter);
            return;
        }
        if action == ToolbarAction::Save && defs.is_empty() {
            if let Some(error) = &self.load_error {
                *ctx.status_message =
                    format!("Not saving an empty list over a file that failed to load: {error}");
                return;
            }
        }

        let edited = self.edit_buffer.as_ref().map(|buffer| buffer.id);
        let before = edited.and_then(|id| defs.iter().find(|def| def.id == id).cloned());

        if action == ToolbarAction::Reload {
            if handle_reload(defs, ctx.campaign_dir, ctx.data_file, ctx.status_message) {
                self.loaded_from_file = true;
                self.load_error = None;
            }
        } else {
            handle_toolbar_action(
                action,
                defs,
                |d: &LandscapeDefinition| d.id,
                &mut false,
                ctx,
                "landscape.ron",
                "landscape definitions",
            );
        }
        self.texture_validation_cache = None;
        self.mesh_scale_preview_cache = None;

        if let Some(id) = edited {
            if defs.iter().find(|def| def.id == id) != before.as_ref() {
                self.close_edit();
                ctx.status_message.push_str(&format!(
                    " \u{2013} closed the edit form because definition #{id} changed"
                ));
            }
        }
    }

    // =========================================================================
    // List view
    // =========================================================================

    fn show_list(
        &mut self,
        ui: &mut egui::Ui,
        defs: &mut Vec<LandscapeDefinition>,
        ctx: &mut EditorContext<'_>,
    ) {
        let campaign_dir = ctx.campaign_dir.map(|p| p.as_path());
        // SDK Rule 12: use horizontal_wrapped for filter rows so they reflow
        // rather than clip when the window is narrow.
        ui.horizontal_wrapped(|ui| {
            ui.label("Category:");
            egui::ComboBox::from_id_salt("landscape_editor_category_filter")
                .selected_text(
                    self.category_filter
                        .map(|category| category.name())
                        .unwrap_or("All"),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut self.category_filter, None, "All")
                        .changed()
                    {
                        ui.ctx().request_repaint();
                    }
                    for category in LandscapeCategory::all() {
                        ui.push_id(*category as u8, |ui| {
                            if ui
                                .selectable_value(
                                    &mut self.category_filter,
                                    Some(*category),
                                    category.name(),
                                )
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        });
                    }
                });
        });

        // SDK Rule 10: pre-compute shared state before multi-closure calls.
        let filtered_rows = self.filtered_rows(defs);
        let selected_idx = self.selected_landscape;
        let preview_snapshot: Option<LandscapeDefinition> = selected_idx
            .filter(|&i| i < defs.len())
            .map(|i| defs[i].clone());

        // Texture validation + mesh scale: only do the blocking file reads when
        // the selected definition changes — not on every render frame. Without
        // these caches the fs::read_to_string calls run at 60 fps and stall the
        // frame loop long enough to time out the right-click context menu.
        if let Some(def) = &preview_snapshot {
            let cached_id = self.texture_validation_cache.as_ref().map(|(id, _)| *id);
            if cached_id != Some(def.id) {
                let status = landscape_texture_validation_status(def, campaign_dir);
                self.texture_validation_cache = Some((def.id, status));

                // Load mesh scale for the preview panel at the same time so we
                // don't need a second registry read on the next frame.
                let meshes = load_available_meshes(campaign_dir);
                let mesh_scale = if def.mesh_id.is_some() {
                    Some(load_mesh_scale(def.mesh_id, &meshes, campaign_dir))
                } else {
                    None
                };
                self.mesh_scale_preview_cache = Some((def.id, mesh_scale));
            }
        } else {
            self.texture_validation_cache = None;
            self.mesh_scale_preview_cache = None;
        }
        let texture_status: Option<String> = self
            .texture_validation_cache
            .as_ref()
            .map(|(_, s)| s.clone());
        let mesh_scale_preview: Option<f32> = self
            .mesh_scale_preview_cache
            .as_ref()
            .and_then(|(_, ms)| *ms);

        // Deferred mutations applied after show_split (Rule 10).
        let mut pending_selection: Option<usize> = None;
        let mut pending_edit: Option<usize> = None;
        let mut pending_delete: Option<usize> = None;

        // SDK Rule 9: always use TwoColumnLayout for list/detail splits.
        // TwoColumnLayout::show_split already wraps both columns in a ScrollArea,
        // so the closures must NOT add another ScrollArea inside — nesting them
        // produces near-zero inner height and hides all list content.
        TwoColumnLayout::new("landscape_editor").show_split(
            ui,
            |left_ui| {
                // Group rows by category.
                for category in LandscapeCategory::all() {
                    let category_rows: Vec<usize> = filtered_rows
                        .iter()
                        .copied()
                        .filter(|&idx| defs[idx].category == *category)
                        .collect();
                    if category_rows.is_empty() {
                        continue;
                    }

                    // SDK Rule 1: wrap loop body in push_id with stable key.
                    left_ui.push_id(*category as u8, |ui| {
                        ui.heading(category.name());
                        for idx in category_rows {
                            let definition = &defs[idx];
                            ui.push_id(definition.id, |ui| {
                                let selected = selected_idx == Some(idx);
                                let (clicked, action) = show_standard_list_item(
                                    ui,
                                    StandardListItemConfig::new(&definition.name)
                                        .selected(selected)
                                        .with_icon(definition.display_icon())
                                        .with_id(definition.id)
                                        .with_badges(vec![
                                            MetadataBadge::new(definition.category.name()),
                                            if definition.mesh_id.is_some() {
                                                MetadataBadge::new("mesh")
                                            } else {
                                                MetadataBadge::new("procedural")
                                            },
                                        ]),
                                );
                                if clicked {
                                    pending_selection = Some(idx);
                                    ui.ctx().request_repaint();
                                }
                                if action == ItemAction::Edit {
                                    pending_edit = Some(idx);
                                    ui.ctx().request_repaint();
                                }
                                if action == ItemAction::Delete {
                                    pending_delete = Some(idx);
                                    ui.ctx().request_repaint();
                                }
                            });
                        }
                        ui.add_space(6.0);
                    });
                }

                if filtered_rows.is_empty() {
                    left_ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new("No landscape definitions found.")
                                .weak()
                                .italics(),
                        );
                    });
                }
            },
            |right_ui| {
                show_landscape_preview(
                    right_ui,
                    preview_snapshot.as_ref(),
                    texture_status.as_deref(),
                    mesh_scale_preview,
                );
            },
        );

        // Apply deferred mutations after show_split — no active closure borrows.
        if let Some(idx) = pending_selection {
            self.selected_landscape = Some(idx);
        }
        if let Some(idx) = pending_edit {
            self.selected_landscape = Some(idx);
            self.enter_edit(idx, defs, campaign_dir);
        }
        if let Some(idx) = pending_delete {
            if idx < defs.len() {
                let usage_count = count_landscape_placements(campaign_dir, defs[idx].id);
                if usage_count == 0 {
                    self.remove_landscape_definition(idx, defs, ctx);
                    ui.ctx().request_repaint();
                } else {
                    // Still placed on at least one map — deleting now would leave
                    // a dangling landscape_id behind and break campaign loading.
                    // Defer to a confirmation dialog instead of deleting outright.
                    self.pending_delete_confirm = Some(PendingDeleteConfirm {
                        id: defs[idx].id,
                        name: defs[idx].name.clone(),
                        usage_count,
                    });
                }
            }
        }

        self.show_delete_confirmation(ui, defs, ctx);
    }

    /// Removes `defs[idx]`, writes the definitions file, and unregisters the
    /// definition's mesh once no other definition uses it.
    ///
    /// The mesh is unregistered only after the definitions file was written, so
    /// the file on disk never refers to a missing mesh. Failures are reported
    /// through `ctx.status_message`.
    ///
    /// Shared by the immediate-delete path (unused definitions) and the
    /// confirmation dialog's "Delete Anyway" button (definitions still
    /// placed on a map, deleted only after the author explicitly confirms).
    fn remove_landscape_definition(
        &mut self,
        idx: usize,
        defs: &mut Vec<LandscapeDefinition>,
        ctx: &mut EditorContext<'_>,
    ) {
        let deleted = defs.remove(idx);
        // Adjust the stored selection so it stays valid after the removal.
        match self.selected_landscape {
            Some(sel) if sel == idx => self.selected_landscape = None,
            Some(sel) if sel > idx => self.selected_landscape = Some(sel - 1),
            _ => {}
        }
        self.texture_validation_cache = None;
        self.mesh_scale_preview_cache = None;
        *ctx.unsaved_changes = true;

        let Some(dir) = ctx.campaign_dir else {
            return;
        };
        if let Err(error) = write_landscape_file(&dir.join(ctx.data_file), defs) {
            *ctx.status_message = format!("Deleted '{}', but {error}", deleted.name);
            return;
        }
        let Some(mesh_id) = deleted.mesh_id else {
            return;
        };
        if defs.iter().any(|def| def.mesh_id == Some(mesh_id)) {
            return;
        }
        if let Err(error) = remove_landscape_mesh_registry_entry(dir, mesh_id) {
            *ctx.status_message = format!(
                "Deleted '{}', but mesh #{mesh_id} is still registered: {error}",
                deleted.name
            );
        }
    }

    /// Renders the "still placed on a map" delete confirmation dialog, if a
    /// delete is pending one. No-op when `pending_delete_confirm` is `None`.
    fn show_delete_confirmation(
        &mut self,
        ui: &mut egui::Ui,
        defs: &mut Vec<LandscapeDefinition>,
        ctx: &mut EditorContext<'_>,
    ) {
        let Some(pending) = self.pending_delete_confirm.clone() else {
            return;
        };
        let mut open = true;
        egui::Window::new("Confirm Landscape Deletion")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ui.ctx(), |dialog_ui| {
                dialog_ui.colored_label(
                    egui::Color32::YELLOW,
                    format!(
                        "'{}' is placed on the map {} time(s).",
                        pending.name, pending.usage_count
                    ),
                );
                dialog_ui.label(
                    "Deleting it now will leave those placements pointing at a \
                     missing landscape ID — the campaign will fail to load until \
                     they're removed or repointed in the Map Editor.",
                );
                dialog_ui.separator();
                dialog_ui.horizontal_wrapped(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.pending_delete_confirm = None;
                    }
                    if ui.button("Delete Anyway").clicked() {
                        if let Some(idx) = defs.iter().position(|def| def.id == pending.id) {
                            self.remove_landscape_definition(idx, defs, ctx);
                        }
                        self.pending_delete_confirm = None;
                    }
                });
            });
        if !open {
            self.pending_delete_confirm = None;
        }
    }

    // =========================================================================
    // Edit view
    // =========================================================================

    fn enter_edit(
        &mut self,
        idx: usize,
        defs: &[LandscapeDefinition],
        campaign_dir: Option<&Path>,
    ) {
        if idx >= defs.len() {
            return;
        }
        let def = &defs[idx];
        self.tags_buffer = def.tags.join(", ");
        self.description_buffer = def.description.clone().unwrap_or_default();
        self.icon_buffer = def.icon.clone().unwrap_or_default();
        self.available_meshes = load_available_meshes(campaign_dir);
        self.mesh_scale_baseline =
            MeshScaleBaseline::load(def.mesh_id, &self.available_meshes, campaign_dir);
        self.mesh_scale_buffer = self.mesh_scale_baseline.scale;
        self.edit_buffer = Some(def.clone());
        self.mode = LandscapeEditorMode::Edit;
    }

    /// The edit buffer combined with the text fields edited beside it.
    fn edited_definition(&self) -> Option<LandscapeDefinition> {
        let mut definition = self.edit_buffer.clone()?;
        definition.tags = self
            .tags_buffer
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        definition.description =
            Some(self.description_buffer.clone()).filter(|text| !text.is_empty());
        definition.icon = Some(self.icon_buffer.clone()).filter(|text| !text.is_empty());
        Some(definition)
    }

    /// Discards the edit buffer and returns to the list.
    fn close_edit(&mut self) {
        self.edit_buffer = None;
        self.mode = LandscapeEditorMode::List;
    }

    fn show_edit(
        &mut self,
        ui: &mut egui::Ui,
        defs: &mut [LandscapeDefinition],
        ctx: &mut EditorContext<'_>,
    ) {
        let Some(buf) = self.edit_buffer.as_mut() else {
            // Shouldn't happen — guard and fall back to list mode.
            self.mode = LandscapeEditorMode::List;
            return;
        };

        ui.heading(format!("Edit: {}", buf.name));
        ui.separator();

        // Pre-compute mesh options from the cached list before entering the
        // ScrollArea/Grid closures to avoid closure-capture conflicts between
        // the `buf` borrow (from self.edit_buffer) and self.available_meshes.
        let mesh_options_snapshot: Vec<(u32, String)> = self
            .available_meshes
            .iter()
            .map(|m| (m.id, format!("#{} \u{2013} {}", m.id, m.name)))
            .collect();

        // Reserve ~44px for the separator + button row below, so the ScrollArea
        // never consumes all available height and the action buttons stay visible.
        let footer_reserved = 44.0;
        let scroll_max_height = (ui.available_height() - footer_reserved).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("landscape_editor_edit_scroll")
            .max_height(scroll_max_height)
            .show(ui, |ui| {
                egui::Grid::new("landscape_editor_edit_grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("ID:");
                        ui.label(buf.id.to_string());
                        ui.end_row();

                        ui.label("Name:");
                        ui.text_edit_singleline(&mut buf.name);
                        ui.end_row();

                        ui.label("Category:");
                        egui::ComboBox::from_id_salt("landscape_edit_category")
                            .selected_text(buf.category.name())
                            .show_ui(ui, |ui| {
                                for category in LandscapeCategory::all() {
                                    ui.selectable_value(
                                        &mut buf.category,
                                        *category,
                                        category.name(),
                                    );
                                }
                            });
                        ui.end_row();

                        ui.label("Default scale:");
                        ui.add(
                            egui::DragValue::new(&mut buf.default_scale)
                                .speed(0.01)
                                .range(0.01..=100.0),
                        );
                        ui.end_row();

                        ui.label("Blocking:");
                        ui.checkbox(&mut buf.flags.blocking, "");
                        ui.end_row();

                        ui.label("Mesh:");
                        {
                            let mesh_options: Vec<(u32, String)> = mesh_options_snapshot
                                .iter()
                                .map(|(id, label)| (*id, label.clone()))
                                .collect();
                            if mesh_options.is_empty() {
                                ui.label(
                                    buf.mesh_id
                                        .map(|id| format!("#{id}"))
                                        .unwrap_or_else(|| "None (procedural)".to_string()),
                                )
                                .on_hover_text(
                                    "Open a campaign with imported landscape meshes to assign one here.",
                                );
                            } else {
                                let selected_text = mesh_options
                                    .iter()
                                    .find(|(id, _)| Some(*id) == buf.mesh_id)
                                    .map(|(_, label)| label.clone())
                                    .unwrap_or_else(|| "None (procedural)".to_string());
                                egui::ComboBox::from_id_salt("landscape_edit_mesh_id")
                                    .selected_text(selected_text)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut buf.mesh_id,
                                            None,
                                            "None (procedural)",
                                        );
                                        ui.separator();
                                        for (mesh_id, label) in &mesh_options {
                                            ui.selectable_value(
                                                &mut buf.mesh_id,
                                                Some(*mesh_id),
                                                label.as_str(),
                                            );
                                        }
                                    });
                            }
                        }
                        ui.end_row();

                        // The scale buffer must follow the mesh picked above.
                        if sync_mesh_scale(
                            buf.mesh_id,
                            &self.available_meshes,
                            ctx.campaign_dir.map(|p| p.as_path()),
                            &mut self.mesh_scale_baseline,
                            &mut self.mesh_scale_buffer,
                        ) {
                            ui.ctx().request_repaint();
                        }

                        // Mesh scale is only meaningful when a mesh is linked.
                        // Editing this value updates CreatureDefinition.scale in the
                        // mesh .ron file on Save, correcting import-time scale errors.
                        if buf.mesh_id.is_some() {
                            ui.label("Mesh scale:");
                            // The range includes the on-disk value, and existing
                            // values are not clamped, so merely showing or
                            // focusing the widget never counts as an edit.
                            let loaded = self.mesh_scale_baseline.scale;
                            ui.add(
                                egui::DragValue::new(&mut self.mesh_scale_buffer)
                                    .speed(0.001)
                                    .range(
                                        MESH_SCALE_MIN.min(loaded)..=MESH_SCALE_MAX.max(loaded),
                                    )
                                    .clamp_existing_to_range(false)
                                    .max_decimals(MESH_SCALE_MAX_DECIMALS),
                            );
                            ui.end_row();
                        }

                        ui.label("Icon:");
                        ui.text_edit_singleline(&mut self.icon_buffer);
                        ui.end_row();

                        ui.label("Tags:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.tags_buffer)
                                .hint_text("comma-separated, e.g. forest, oak"),
                        );
                        ui.end_row();

                        ui.label("Description:");
                        ui.add(
                            egui::TextEdit::multiline(&mut self.description_buffer)
                                .desired_rows(3)
                                .hint_text("Optional flavor text"),
                        );
                        ui.end_row();
                    });
            });

        ui.separator();

        // SDK Rule 16: edit screens must end with Back to List / Save / Cancel.
        // SDK Rule 12: use horizontal_wrapped so buttons don't clip on narrow windows.
        ui.horizontal_wrapped(|ui| {
            if ui.button("⬅ Back to List").clicked() {
                self.close_edit();
                ui.ctx().request_repaint();
            }
            if ui.button("💾 Save").clicked() {
                self.save_edit(defs, ctx);
                ui.ctx().request_repaint();
            }
            if ui.button("✕ Cancel").clicked() {
                self.close_edit();
                ui.ctx().request_repaint();
            }
        });
    }

    /// Writes `landscape.ron` with the edited definition, writes the mesh scale
    /// if the author changed it, and returns to the list.
    ///
    /// On any failure the form stays open with the author's values so the save
    /// can be retried, and the reason is reported through `ctx.status_message`.
    /// `defs` is only updated once the definitions file has been written.
    fn save_edit(&mut self, defs: &mut [LandscapeDefinition], ctx: &mut EditorContext<'_>) {
        let Some(edited) = self.edited_definition() else {
            return;
        };
        let Some(idx) = defs.iter().position(|def| def.id == edited.id) else {
            *ctx.status_message = format!(
                "Cannot save: landscape definition #{} no longer exists",
                edited.id
            );
            return;
        };
        let mesh_id = edited.mesh_id;

        let Some(dir) = ctx.campaign_dir else {
            defs[idx] = edited;
            *ctx.unsaved_changes = true;
            self.close_edit();
            return;
        };

        // Write immediately so changes persist even if the user exits without
        // doing File > Save Campaign.
        let mut updated = defs.to_vec();
        updated[idx] = edited.clone();
        if let Err(error) = write_landscape_file(&dir.join(ctx.data_file), &updated) {
            *ctx.status_message = format!("Landscape not saved: {error}");
            return;
        }
        defs[idx] = edited;
        *ctx.unsaved_changes = true;

        if let Some(mid) =
            mesh_scale_to_write(mesh_id, self.mesh_scale_baseline, self.mesh_scale_buffer)
        {
            if let Err(error) =
                save_mesh_scale(dir, mid, &self.available_meshes, self.mesh_scale_buffer)
            {
                *ctx.status_message = format!(
                    "Failed to save mesh scale {}: {error}",
                    self.mesh_scale_buffer
                );
                return;
            }
        }
        self.close_edit();
    }

    fn filtered_rows(&self, defs: &[LandscapeDefinition]) -> Vec<usize> {
        let query = self.search_query.trim().to_lowercase();
        defs.iter()
            .enumerate()
            .filter(|(_, definition)| {
                self.category_filter
                    .is_none_or(|category| definition.category == category)
            })
            .filter(|(_, definition)| {
                query.is_empty()
                    || definition.name.to_lowercase().contains(&query)
                    || definition
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
            })
            .map(|(idx, _)| idx)
            .collect()
    }
}

/// Renders the preview panel for a single landscape definition.
///
/// `texture_status` is the pre-computed result of `landscape_texture_validation_status`,
/// cached by the caller so this function never touches the filesystem.
///
/// Shows a placeholder when `definition` is `None`.
fn show_landscape_preview(
    ui: &mut egui::Ui,
    definition: Option<&LandscapeDefinition>,
    texture_status: Option<&str>,
    mesh_scale: Option<f32>,
) {
    let Some(definition) = definition else {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new("Select a landscape definition to preview it.")
                    .weak()
                    .italics(),
            );
        });
        return;
    };

    ui.heading(format!("{} {}", definition.display_icon(), definition.name));
    ui.separator();
    ui.label(format!("ID: {}", definition.id));
    ui.label(format!("Category: {}", definition.category.name()));
    ui.label(format!("Default scale: {:.3}", definition.default_scale));
    if let Some(scale) = mesh_scale {
        ui.label(format!("Mesh scale: {:.4}", scale));
    }
    ui.label(format!("Blocking: {}", definition.flags.blocking));
    ui.label(format!(
        "Mesh ID: {}",
        definition
            .mesh_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "None".to_string())
    ));
    ui.label(format!(
        "Texture status: {}",
        texture_status.unwrap_or("unknown")
    ));
    if !definition.tags.is_empty() {
        ui.label(format!("Tags: {}", definition.tags.join(", ")));
    }
    if let Some(description) = &definition.description {
        ui.separator();
        ui.label(description);
    }
}

fn landscape_texture_validation_status(
    definition: &LandscapeDefinition,
    campaign_dir: Option<&Path>,
) -> String {
    let Some(mesh_id) = definition.mesh_id else {
        return "procedural fallback (no mesh)".to_string();
    };
    let Some(campaign_dir) = campaign_dir else {
        return "open a campaign to validate textures".to_string();
    };

    let registry_path = campaign_dir.join("data/landscape_mesh_registry.ron");
    let Ok(registry_contents) = fs::read_to_string(&registry_path) else {
        return "mesh registry not found".to_string();
    };
    let Ok(registry) = ron::from_str::<Vec<CreatureReference>>(&registry_contents) else {
        return "mesh registry parse error".to_string();
    };
    let Some(reference) = registry.iter().find(|entry| entry.id == mesh_id) else {
        return "mesh ID missing from registry".to_string();
    };

    let mesh_path = campaign_dir.join(&reference.filepath);
    let Ok(mesh_contents) = fs::read_to_string(&mesh_path) else {
        return "mesh asset missing".to_string();
    };
    let Ok(creature) = ron::from_str::<CreatureDefinition>(&mesh_contents) else {
        return "mesh asset parse error".to_string();
    };

    let mut checked_textures = 0usize;
    for mesh in &creature.meshes {
        if let Some(texture_path) = &mesh.texture_path {
            checked_textures += 1;
            if !texture_path.starts_with("assets/") {
                return format!("invalid texture path: {texture_path}");
            }
            if !campaign_dir.join(texture_path).exists() {
                return format!("missing texture: {texture_path}");
            }
        }
    }

    if checked_textures == 0 {
        "mesh has no texture paths".to_string()
    } else {
        format!("{checked_textures} texture path(s) valid")
    }
}

fn read_landscape_file(path: &Path) -> Result<Vec<LandscapeDefinition>, LandscapeFileError> {
    let contents = fs::read_to_string(path).map_err(|source| LandscapeFileError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    ron::from_str(&contents).map_err(|error| LandscapeFileError::Parse {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

fn write_landscape_file(
    path: &Path,
    defs: &[LandscapeDefinition],
) -> Result<(), LandscapeFileError> {
    let config = ron::ser::PrettyConfig::new()
        .struct_names(false)
        .enumerate_arrays(false);
    let contents = ron::ser::to_string_pretty(defs, config).map_err(|source| {
        LandscapeFileError::Serialize {
            path: path.to_path_buf(),
            source,
        }
    })?;
    fs::write(path, contents).map_err(|source| LandscapeFileError::Write {
        path: path.to_path_buf(),
        source,
    })
}

/// Reads `data/landscape_mesh_registry.ron` and returns the list of available
/// mesh entries for the Mesh picker ComboBox in the edit form.
///
/// Returns an empty `Vec` when `campaign_dir` is `None`, the file does not
/// exist, or it cannot be parsed — none of those conditions are errors from the
/// editor's perspective.
fn load_available_meshes(campaign_dir: Option<&Path>) -> Vec<CreatureReference> {
    let Some(dir) = campaign_dir else {
        return Vec::new();
    };
    let registry_path = dir.join("data/landscape_mesh_registry.ron");
    let Ok(contents) = fs::read_to_string(&registry_path) else {
        return Vec::new();
    };
    ron::from_str::<Vec<CreatureReference>>(&contents).unwrap_or_default()
}

/// Reads `CreatureDefinition.scale` from the mesh file by scanning the last 20
/// lines for the top-level `scale: <float>` field.
///
/// Avoids a full RON parse of large mesh files (which can be 50 000+ lines).
/// Returns `1.0` when `mesh_id` is `None`, `campaign_dir` is `None`, the entry
/// is not found, the file cannot be read, or the scale line is absent.
fn load_mesh_scale(
    mesh_id: Option<u32>,
    available_meshes: &[CreatureReference],
    campaign_dir: Option<&Path>,
) -> f32 {
    let Some(mid) = mesh_id else { return 1.0 };
    let Some(dir) = campaign_dir else { return 1.0 };
    let Some(reference) = available_meshes.iter().find(|m| m.id == mid) else {
        return 1.0;
    };
    let mesh_path = dir.join(&reference.filepath);
    let Ok(contents) = fs::read_to_string(&mesh_path) else {
        return 1.0;
    };
    parse_top_level_scale(&contents).unwrap_or(1.0)
}

/// Extracts the top-level `scale: <float>` value from a `CreatureDefinition`
/// RON file by scanning the last 20 lines.
///
/// Skips `scale: (...)` tuples (those are `mesh_transforms` per-mesh scale
/// vectors, not the global `CreatureDefinition.scale`).
fn parse_top_level_scale(contents: &str) -> Option<f32> {
    for line in contents.lines().rev().take(20) {
        if let Some(rest) = line.trim().strip_prefix("scale:") {
            let value = rest.trim().trim_end_matches(',');
            // Skip Vec3 tuples like "(1.0, 1.0, 1.0)".
            if !value.starts_with('(') {
                return value.parse::<f32>().ok();
            }
        }
    }
    None
}

/// Updates the top-level `scale:` field in a `CreatureDefinition` RON file
/// by replacing just that one line in-place.
///
/// The file is read immediately before writing, so changes made to it since the
/// edit began are kept. Does NOT deserialize/reserialize the full struct — that
/// would reformat a 50 000-line mesh file and lose all original
/// whitespace/structure.
///
/// # Errors
///
/// Returns [`MeshScaleError`] when the mesh is not registered, the file cannot
/// be read or written, or it has no top-level scale line.
fn save_mesh_scale(
    campaign_dir: &Path,
    mesh_id: u32,
    available_meshes: &[CreatureReference],
    scale: f32,
) -> Result<(), MeshScaleError> {
    let reference = available_meshes
        .iter()
        .find(|m| m.id == mesh_id)
        .ok_or(MeshScaleError::UnknownMesh(mesh_id))?;
    let path = campaign_dir.join(&reference.filepath);
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(source) => return Err(MeshScaleError::Read { path, source }),
    };
    let Some(updated) = replace_top_level_scale(&contents, scale) else {
        return Err(MeshScaleError::ScaleNotFound { path });
    };
    fs::write(&path, updated).map_err(|source| MeshScaleError::Write { path, source })
}

/// Replaces the top-level `scale: <float>` line in a `CreatureDefinition` RON
/// string without touching the rest of the file, including its line endings.
///
/// Scans the last 20 lines to locate the line. Returns `None` if not found.
fn replace_top_level_scale(contents: &str, new_scale: f32) -> Option<String> {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let start = lines.len().saturating_sub(20);

    // Find the last top-level `scale: <float>` line (not a Vec3 tuple).
    let target_idx = (start..lines.len()).rev().find(|&i| {
        lines[i]
            .trim()
            .strip_prefix("scale:")
            .is_some_and(|rest| rest.trim().trim_end_matches(',').parse::<f32>().is_ok())
    })?;

    let line = lines[target_idx];
    let indent = &line[..line.len() - line.trim_start().len()];
    let ending = &line[line.trim_end_matches(['\r', '\n']).len()..];

    // Format the float so it always has a decimal point (RON requires it for f32).
    let scale_str = if new_scale.fract() == 0.0 {
        format!("{:.1}", new_scale)
    } else {
        format!("{}", new_scale)
    };
    let replacement = format!("{indent}scale: {scale_str},{ending}");

    Some(
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                if i == target_idx {
                    replacement.as_str()
                } else {
                    line
                }
            })
            .collect(),
    )
}

/// Counts how many map placements across the whole campaign reference
/// `landscape_id`.
///
/// Used to warn before deleting a [`LandscapeDefinition`] that's still
/// placed somewhere — deleting it without checking leaves those placements
/// pointing at a landscape ID that no longer exists, which the campaign
/// loader treats as a fatal validation error the next time it's opened.
///
/// Returns `0` when there is no open campaign (`campaign_dir` is `None`) or
/// the campaign has no `data/maps` directory yet.
fn count_landscape_placements(campaign_dir: Option<&Path>, landscape_id: LandscapeId) -> usize {
    let Some(campaign_dir) = campaign_dir else {
        return 0;
    };
    let maps_dir = campaign_dir.join("data/maps");
    let Ok(maps) = MapDatabase::load_from_directory(&maps_dir) else {
        return 0;
    };
    maps.all_maps()
        .into_iter()
        .filter_map(|map_id| maps.get_map(map_id))
        .map(|map| {
            map.landscape_placements
                .iter()
                .filter(|placement| placement.landscape_id == landscape_id)
                .count()
        })
        .sum()
}

/// Removes the `landscape_mesh_registry.ron` entry whose `id` matches `mesh_id`.
///
/// Called when the last [`LandscapeDefinition`] that references a custom mesh
/// is deleted, so the registry stays in sync with the definition list.
///
/// Returns `true` when an entry was removed and the file rewritten, and `false`
/// when there is no registry or it does not list `mesh_id`.
///
/// # Errors
///
/// Returns [`LandscapeFileError`] when the registry exists but cannot be read,
/// parsed or rewritten.
fn remove_landscape_mesh_registry_entry(
    campaign_dir: &Path,
    mesh_id: u32,
) -> Result<bool, LandscapeFileError> {
    let path = campaign_dir.join("data/landscape_mesh_registry.ron");
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(source) => return Err(LandscapeFileError::Read { path, source }),
    };
    let mut refs: Vec<CreatureReference> = match ron::from_str(&contents) {
        Ok(refs) => refs,
        Err(error) => {
            return Err(LandscapeFileError::Parse {
                path,
                message: error.to_string(),
            })
        }
    };
    let before = refs.len();
    refs.retain(|entry| entry.id != mesh_id);
    if refs.len() == before {
        return Ok(false);
    }
    let updated = match ron::ser::to_string_pretty(&refs, ron::ser::PrettyConfig::new()) {
        Ok(updated) => updated,
        Err(source) => return Err(LandscapeFileError::Serialize { path, source }),
    };
    fs::write(&path, updated)
        .map(|()| true)
        .map_err(|source| LandscapeFileError::Write { path, source })
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::world::landscape::LandscapeFlags;

    fn landscape_definition(
        id: antares::domain::types::LandscapeId,
        name: &str,
        category: LandscapeCategory,
        tags: &[&str],
    ) -> LandscapeDefinition {
        LandscapeDefinition {
            id,
            name: name.to_string(),
            category,
            default_scale: 1.0,
            color_tint: None,
            flags: LandscapeFlags::default(),
            icon: None,
            tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
            mesh_id: None,
            description: None,
        }
    }

    #[test]
    fn test_landscape_editor_new_defaults_empty_state() {
        let state = LandscapeEditorState::new();
        assert!(state.search_query.is_empty());
        assert_eq!(state.category_filter, None);
        assert_eq!(state.selected_landscape, None);
        assert_eq!(state.requested_signal, None);
        assert_eq!(state.mode, LandscapeEditorMode::List);
        assert!(state.edit_buffer.is_none());
    }

    #[test]
    fn test_filtered_rows_matches_name_and_tags() {
        let defs = vec![
            landscape_definition(1, "Oak Tree", LandscapeCategory::Tree, &["forest"]),
            landscape_definition(2, "Granite Rock", LandscapeCategory::Rock, &["stone"]),
        ];
        let mut state = LandscapeEditorState::new();
        state.search_query = "stone".to_string();

        assert_eq!(state.filtered_rows(&defs), vec![1]);

        state.search_query = "oak".to_string();
        assert_eq!(state.filtered_rows(&defs), vec![0]);
    }

    #[test]
    fn test_filtered_rows_combines_search_and_category() {
        let defs = vec![
            landscape_definition(1, "Oak Tree", LandscapeCategory::Tree, &["forest"]),
            landscape_definition(2, "Pine Tree", LandscapeCategory::Tree, &["needle"]),
            landscape_definition(3, "Forest Rock", LandscapeCategory::Rock, &["forest"]),
        ];
        let mut state = LandscapeEditorState::new();
        state.search_query = "forest".to_string();
        state.category_filter = Some(LandscapeCategory::Tree);

        assert_eq!(state.filtered_rows(&defs), vec![0]);
    }

    #[test]
    fn test_texture_validation_reports_procedural_fallback() {
        let def = landscape_definition(1, "Grass", LandscapeCategory::Grass, &[]);

        assert_eq!(
            landscape_texture_validation_status(&def, None),
            "procedural fallback (no mesh)"
        );
    }

    #[test]
    fn test_enter_edit_populates_buffers() {
        let defs = vec![landscape_definition(
            42,
            "Short Oak",
            LandscapeCategory::Tree,
            &["oak", "short"],
        )];
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, None);

        assert_eq!(state.mode, LandscapeEditorMode::Edit);
        assert_eq!(state.edit_buffer.as_ref().map(|def| def.id), Some(42));
        assert_eq!(state.tags_buffer, "oak, short");
        assert!(state.description_buffer.is_empty());
        assert!(state.icon_buffer.is_empty());
    }

    #[test]
    fn test_save_edit_writes_back_to_defs() {
        let mut defs = vec![landscape_definition(
            1,
            "Oak Tree",
            LandscapeCategory::Tree,
            &[],
        )];
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, None);

        // Mutate the buffer as the user would.
        state.edit_buffer.as_mut().unwrap().name = "Short Oak".to_string();
        state.tags_buffer = "oak, short".to_string();
        state.description_buffer = "A small oak.".to_string();

        save(&mut state, &mut defs, None);

        assert_eq!(defs[0].name, "Short Oak");
        assert_eq!(defs[0].tags, vec!["oak", "short"]);
        assert_eq!(defs[0].description.as_deref(), Some("A small oak."));
        assert!(state.edit_buffer.is_none());
        assert_eq!(state.mode, LandscapeEditorMode::List);
    }

    #[test]
    fn test_save_edit_empty_description_becomes_none() {
        let mut defs = vec![landscape_definition(
            1,
            "Rock",
            LandscapeCategory::Rock,
            &[],
        )];
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, None);
        state.description_buffer = String::new();

        save(&mut state, &mut defs, None);

        assert!(defs[0].description.is_none());
    }

    #[test]
    fn test_delete_clears_selection_when_selected_item_removed() {
        let mut defs = vec![
            landscape_definition(1, "Oak Tree", LandscapeCategory::Tree, &[]),
            landscape_definition(2, "Pine Tree", LandscapeCategory::Tree, &[]),
            landscape_definition(3, "Granite Rock", LandscapeCategory::Rock, &[]),
        ];
        let mut state = LandscapeEditorState::new();
        state.selected_landscape = Some(1); // Pine Tree selected

        // Simulate delete of index 1 (the selected item).
        let idx = 1;
        defs.remove(idx);
        match state.selected_landscape {
            Some(sel) if sel == idx => state.selected_landscape = None,
            Some(sel) if sel > idx => state.selected_landscape = Some(sel - 1),
            _ => {}
        }

        assert_eq!(defs.len(), 2);
        assert_eq!(defs[0].name, "Oak Tree");
        assert_eq!(defs[1].name, "Granite Rock");
        assert_eq!(state.selected_landscape, None);
    }

    #[test]
    fn test_delete_shifts_selection_down_when_earlier_item_removed() {
        let mut defs = vec![
            landscape_definition(1, "Oak Tree", LandscapeCategory::Tree, &[]),
            landscape_definition(2, "Pine Tree", LandscapeCategory::Tree, &[]),
            landscape_definition(3, "Granite Rock", LandscapeCategory::Rock, &[]),
        ];
        let mut state = LandscapeEditorState::new();
        state.selected_landscape = Some(2); // Granite Rock selected

        // Simulate delete of index 0 (an earlier item).
        let idx = 0;
        defs.remove(idx);
        match state.selected_landscape {
            Some(sel) if sel == idx => state.selected_landscape = None,
            Some(sel) if sel > idx => state.selected_landscape = Some(sel - 1),
            _ => {}
        }

        assert_eq!(defs.len(), 2);
        // Selection shifted from 2 → 1 after the item at 0 was removed.
        assert_eq!(state.selected_landscape, Some(1));
        assert_eq!(defs[1].name, "Granite Rock");
    }

    #[test]
    fn test_delete_leaves_selection_unchanged_when_later_item_removed() {
        let mut defs = vec![
            landscape_definition(1, "Oak Tree", LandscapeCategory::Tree, &[]),
            landscape_definition(2, "Pine Tree", LandscapeCategory::Tree, &[]),
            landscape_definition(3, "Granite Rock", LandscapeCategory::Rock, &[]),
        ];
        let mut state = LandscapeEditorState::new();
        state.selected_landscape = Some(0); // Oak Tree selected

        // Simulate delete of index 2 (a later item).
        let idx = 2;
        defs.remove(idx);
        match state.selected_landscape {
            Some(sel) if sel == idx => state.selected_landscape = None,
            Some(sel) if sel > idx => state.selected_landscape = Some(sel - 1),
            _ => {}
        }

        // Selection at 0 is unaffected by deleting index 2.
        assert_eq!(defs.len(), 2);
        assert_eq!(state.selected_landscape, Some(0));
    }

    #[test]
    fn test_count_landscape_placements_returns_zero_without_campaign_dir() {
        assert_eq!(count_landscape_placements(None, 1), 0);
    }

    #[test]
    fn test_count_landscape_placements_returns_zero_without_maps_dir() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        // No `data/maps` directory created.
        assert_eq!(count_landscape_placements(Some(dir.path()), 1), 0);
    }

    #[test]
    fn test_count_landscape_placements_counts_across_maps() {
        use antares::domain::types::Position;
        use antares::domain::world::landscape::LandscapePlacement;
        use antares::domain::world::Map;
        use std::fs;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let maps_dir = dir.path().join("data/maps");
        fs::create_dir_all(&maps_dir).unwrap();

        let placement = |landscape_id: LandscapeId, x: i32, y: i32| LandscapePlacement {
            landscape_id,
            position: Position { x, y },
            offset: None,
            y_offset: None,
            rotation_y: None,
            scale: None,
            color_tint: None,
            blocking: None,
        };

        let mut map_1 = Map::new(1, "Map One".into(), "".into(), 20, 20);
        map_1.landscape_placements.push(placement(1, 5, 5));
        map_1.landscape_placements.push(placement(1, 6, 6));
        map_1.landscape_placements.push(placement(2, 7, 7));

        let mut map_2 = Map::new(2, "Map Two".into(), "".into(), 20, 20);
        map_2.landscape_placements.push(placement(1, 1, 1));

        fs::write(
            maps_dir.join("map_1.ron"),
            ron::ser::to_string_pretty(&map_1, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();
        fs::write(
            maps_dir.join("map_2.ron"),
            ron::ser::to_string_pretty(&map_2, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        // landscape_id 1 is placed 2 times on map 1 and 1 time on map 2.
        assert_eq!(count_landscape_placements(Some(dir.path()), 1), 3);
        // landscape_id 2 is placed once, only on map 1.
        assert_eq!(count_landscape_placements(Some(dir.path()), 2), 1);
        // landscape_id 99 is never placed.
        assert_eq!(count_landscape_placements(Some(dir.path()), 99), 0);
    }

    #[test]
    fn test_remove_landscape_mesh_registry_entry_removes_matching_id() {
        use antares::domain::visual::CreatureReference;
        use std::fs;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let registry = vec![
            CreatureReference {
                id: 11000,
                name: "Mesh A".into(),
                filepath: "assets/landscape/mesh_a.ron".into(),
            },
            CreatureReference {
                id: 11001,
                name: "Mesh B".into(),
                filepath: "assets/landscape/mesh_b.ron".into(),
            },
            CreatureReference {
                id: 11002,
                name: "Mesh C".into(),
                filepath: "assets/landscape/mesh_c.ron".into(),
            },
        ];
        let registry_path = data_dir.join("landscape_mesh_registry.ron");
        fs::write(
            &registry_path,
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let removed = remove_landscape_mesh_registry_entry(dir.path(), 11001).unwrap();
        assert!(removed, "should report that an entry was removed");

        let contents = fs::read_to_string(&registry_path).unwrap();
        let updated: Vec<CreatureReference> = ron::from_str(&contents).unwrap();
        assert_eq!(updated.len(), 2);
        assert!(updated.iter().all(|e| e.id != 11001));
        assert!(updated.iter().any(|e| e.id == 11000));
        assert!(updated.iter().any(|e| e.id == 11002));
    }

    #[test]
    fn test_remove_landscape_mesh_registry_entry_returns_false_for_missing_id() {
        use antares::domain::visual::CreatureReference;
        use std::fs;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let registry = vec![CreatureReference {
            id: 11000,
            name: "Mesh A".into(),
            filepath: "assets/landscape/mesh_a.ron".into(),
        }];
        let registry_path = data_dir.join("landscape_mesh_registry.ron");
        fs::write(
            &registry_path,
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let removed = remove_landscape_mesh_registry_entry(dir.path(), 99999).unwrap();
        assert!(!removed, "should return false when id is not in registry");

        // File should be unchanged.
        let contents = fs::read_to_string(&registry_path).unwrap();
        let unchanged: Vec<CreatureReference> = ron::from_str(&contents).unwrap();
        assert_eq!(unchanged.len(), 1);
    }

    #[test]
    fn test_remove_landscape_mesh_registry_entry_returns_false_when_no_file() {
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        // No registry file created.
        let removed = remove_landscape_mesh_registry_entry(dir.path(), 11000).unwrap();
        assert!(!removed);
    }

    #[test]
    fn test_enter_edit_populates_available_meshes_from_registry() {
        use antares::domain::visual::CreatureReference;
        use std::fs;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let registry = vec![
            CreatureReference {
                id: 11000,
                name: "Oak Tree Mesh".into(),
                filepath: "assets/landscape/oak_tree.ron".into(),
            },
            CreatureReference {
                id: 11001,
                name: "Pine Tree Mesh".into(),
                filepath: "assets/landscape/pine_tree.ron".into(),
            },
        ];
        fs::write(
            data_dir.join("landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let defs = vec![landscape_definition(
            1,
            "Oak Tree",
            LandscapeCategory::Tree,
            &[],
        )];
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(dir.path()));

        assert_eq!(state.available_meshes.len(), 2);
        assert_eq!(state.available_meshes[0].id, 11000);
        assert_eq!(state.available_meshes[0].name, "Oak Tree Mesh");
        assert_eq!(state.available_meshes[1].id, 11001);
    }

    #[test]
    fn test_enter_edit_with_no_campaign_dir_produces_empty_mesh_list() {
        let defs = vec![landscape_definition(
            1,
            "Rock",
            LandscapeCategory::Rock,
            &[],
        )];
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, None);

        assert!(
            state.available_meshes.is_empty(),
            "no campaign dir → no available meshes"
        );
    }

    #[test]
    fn test_save_edit_saves_mesh_id_assignment() {
        use antares::domain::world::landscape::LandscapeFlags;

        let mut defs = vec![antares::domain::world::landscape::LandscapeDefinition {
            id: 5,
            name: "Oak Tree".to_string(),
            category: LandscapeCategory::Tree,
            default_scale: 1.0,
            color_tint: None,
            flags: LandscapeFlags::default(),
            icon: None,
            tags: vec![],
            mesh_id: None,
            description: None,
        }];
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, None);

        // Simulate the user picking mesh #11000 in the ComboBox.
        state.edit_buffer.as_mut().unwrap().mesh_id = Some(11000);

        save(&mut state, &mut defs, None);

        assert_eq!(
            defs[0].mesh_id,
            Some(11000),
            "mesh_id should be saved back to the definition"
        );
    }

    // =========================================================================
    // parse_top_level_scale / replace_top_level_scale unit tests
    // =========================================================================

    fn make_creature_ron(scale: f32) -> String {
        format!(
            r#"(
    id: 1,
    name: "test",
    meshes: [],
    mesh_transforms: [
        (
            translation: (0.0, 0.0, 0.0),
            rotation: (0.0, 0.0, 0.0),
            scale: (1.0, 1.0, 1.0),
        ),
    ],
    scale: {},
    color_tint: None,
)"#,
            if scale.fract() == 0.0 {
                format!("{:.1}", scale)
            } else {
                format!("{}", scale)
            }
        )
    }

    #[test]
    fn test_parse_top_level_scale_reads_float() {
        let ron = make_creature_ron(0.01);
        assert!(
            (parse_top_level_scale(&ron).unwrap() - 0.01).abs() < 1e-6,
            "should parse 0.01"
        );
    }

    #[test]
    fn test_parse_top_level_scale_skips_vec3_tuple() {
        // The file has `scale: (1.0, 1.0, 1.0)` in mesh_transforms AND
        // `scale: 0.5` at the top level — must return 0.5, not panic.
        let ron = make_creature_ron(0.5);
        assert!(
            (parse_top_level_scale(&ron).unwrap() - 0.5).abs() < 1e-6,
            "should return top-level scale not the tuple"
        );
    }

    #[test]
    fn test_parse_top_level_scale_returns_none_when_missing() {
        let ron = "(id: 1, name: \"test\", meshes: [])";
        assert!(parse_top_level_scale(ron).is_none());
    }

    #[test]
    fn test_replace_top_level_scale_updates_value() {
        let original = make_creature_ron(0.01);
        let updated = replace_top_level_scale(&original, 1.0).unwrap();
        assert!(
            updated.contains("scale: 1.0,"),
            "updated file should contain 'scale: 1.0,'"
        );
        assert!(
            !updated.contains("scale: 0.01,"),
            "old value should be gone"
        );
    }

    #[test]
    fn test_replace_top_level_scale_preserves_mesh_transforms_scale() {
        let original = make_creature_ron(0.01);
        let updated = replace_top_level_scale(&original, 2.5).unwrap();
        // The mesh_transforms scale tuple must be untouched.
        assert!(
            updated.contains("scale: (1.0, 1.0, 1.0),"),
            "mesh_transforms scale tuple should be preserved"
        );
        assert!(
            updated.contains("scale: 2.5,"),
            "top-level scale should be updated to 2.5"
        );
    }

    #[test]
    fn test_replace_top_level_scale_returns_none_when_not_found() {
        let ron = "(id: 1, name: \"test\", meshes: [])";
        assert!(replace_top_level_scale(ron, 1.0).is_none());
    }

    #[test]
    fn test_parse_and_replace_roundtrip() {
        let original = make_creature_ron(0.01);
        assert!((parse_top_level_scale(&original).unwrap() - 0.01).abs() < 1e-6);
        let updated = replace_top_level_scale(&original, 1.0).unwrap();
        assert!((parse_top_level_scale(&updated).unwrap() - 1.0).abs() < 1e-6);
    }

    // =========================================================================
    // Change-only mesh scale writes
    // =========================================================================

    const MESH_A: u32 = 11000;
    const MESH_B: u32 = 11001;
    const MESH_A_PATH: &str = "assets/landscape/mesh_a.ron";
    const MESH_B_PATH: &str = "assets/landscape/mesh_b.ron";

    /// Temporary campaign with two registered meshes and one definition that
    /// links mesh A.
    fn mesh_campaign(
        scale_a: f32,
        scale_b: f32,
    ) -> (tempfile::TempDir, PathBuf, Vec<LandscapeDefinition>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("assets/landscape")).unwrap();
        let registry: Vec<CreatureReference> = [(MESH_A, MESH_A_PATH), (MESH_B, MESH_B_PATH)]
            .iter()
            .map(|(id, path)| CreatureReference {
                id: *id,
                name: format!("Mesh {id}"),
                filepath: (*path).to_string(),
            })
            .collect();
        fs::write(
            root.join("data/landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();
        fs::write(root.join(MESH_A_PATH), make_creature_ron(scale_a)).unwrap();
        fs::write(root.join(MESH_B_PATH), make_creature_ron(scale_b)).unwrap();
        let mut def = landscape_definition(1, "Oak Tree", LandscapeCategory::Tree, &[]);
        def.mesh_id = Some(MESH_A);
        (dir, root, vec![def])
    }

    /// Runs the Save button's logic and returns the resulting status message.
    fn save(
        state: &mut LandscapeEditorState,
        defs: &mut [LandscapeDefinition],
        root: Option<&PathBuf>,
    ) -> String {
        let mut unsaved = false;
        let mut status = String::new();
        let mut merge = false;
        let mut ctx = EditorContext::new(
            root,
            "data/landscape.ron",
            &mut unsaved,
            &mut status,
            &mut merge,
        );
        state.save_edit(defs, &mut ctx);
        status
    }

    /// Picks another mesh and refreshes the scale buffer as the edit form does.
    fn select_mesh(state: &mut LandscapeEditorState, mesh_id: Option<u32>, root: &Path) {
        state.edit_buffer.as_mut().unwrap().mesh_id = mesh_id;
        sync_mesh_scale(
            mesh_id,
            &state.available_meshes,
            Some(root),
            &mut state.mesh_scale_baseline,
            &mut state.mesh_scale_buffer,
        );
    }

    #[test]
    fn test_mesh_scale_to_write_only_for_changed_value_of_selected_mesh() {
        let baseline = MeshScaleBaseline {
            mesh_id: Some(MESH_A),
            scale: 0.5,
        };

        assert_eq!(mesh_scale_to_write(Some(MESH_A), baseline, 0.5), None);
        assert_eq!(
            mesh_scale_to_write(Some(MESH_A), baseline, 0.5 + f32::EPSILON),
            None
        );
        assert_eq!(
            mesh_scale_to_write(Some(MESH_A), baseline, 0.501),
            Some(MESH_A)
        );
        assert_eq!(mesh_scale_to_write(Some(MESH_B), baseline, 2.0), None);
        assert_eq!(mesh_scale_to_write(None, baseline, 2.0), None);
    }

    #[test]
    fn test_save_edit_untouched_landscape_scale_does_not_overwrite_disk() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));

        // CRLF endings would not survive any rewrite of the file.
        let external = make_creature_ron(3.0).replace('\n', "\r\n");
        fs::write(root.join(MESH_A_PATH), &external).unwrap();

        let status = save(&mut state, &mut defs, Some(&root));

        assert_eq!(
            fs::read(root.join(MESH_A_PATH)).unwrap(),
            external.as_bytes()
        );
        assert!(status.is_empty(), "unexpected status: {status}");
        assert_eq!(state.mode, LandscapeEditorMode::List);
    }

    #[test]
    fn test_save_edit_changed_scale_preserves_external_changes() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        let external = make_creature_ron(3.0).replace("\"test\"", "\"renamed\"");
        fs::write(root.join(MESH_A_PATH), external).unwrap();

        state.mesh_scale_buffer = 2.5;
        let status = save(&mut state, &mut defs, Some(&root));

        assert_eq!(
            fs::read_to_string(root.join(MESH_A_PATH)).unwrap(),
            make_creature_ron(2.5).replace("\"test\"", "\"renamed\"")
        );
        assert!(status.is_empty(), "unexpected status: {status}");
    }

    #[test]
    fn test_save_edit_mesh_switch_does_not_clobber_either_mesh() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 4.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        state.mesh_scale_buffer = 2.5;

        select_mesh(&mut state, Some(MESH_B), &root);
        assert_eq!(state.mesh_scale_buffer, 4.0);
        save(&mut state, &mut defs, Some(&root));

        assert_eq!(defs[0].mesh_id, Some(MESH_B));
        assert_eq!(
            fs::read_to_string(root.join(MESH_A_PATH)).unwrap(),
            make_creature_ron(0.5)
        );
        assert_eq!(
            fs::read_to_string(root.join(MESH_B_PATH)).unwrap(),
            make_creature_ron(4.0)
        );
    }

    #[test]
    fn test_save_edit_unsynced_mesh_switch_writes_no_scale() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 4.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        state.mesh_scale_buffer = 2.5;
        state.edit_buffer.as_mut().unwrap().mesh_id = Some(MESH_B);

        save(&mut state, &mut defs, Some(&root));

        assert_eq!(
            fs::read_to_string(root.join(MESH_B_PATH)).unwrap(),
            make_creature_ron(4.0)
        );
    }

    #[test]
    fn test_show_edit_mesh_switch_refreshes_scale_buffer() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 4.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        state.edit_buffer.as_mut().unwrap().mesh_id = Some(MESH_B);

        render_edit_form(&mut state, &mut defs, &root);

        assert_eq!(state.mesh_scale_buffer, 4.0);
        assert_eq!(state.mesh_scale_baseline.mesh_id, Some(MESH_B));
    }

    #[test]
    fn test_show_edit_keeps_out_of_range_scale_untouched() {
        let (_dir, root, mut defs) = mesh_campaign(250.0, 1.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));

        render_edit_form(&mut state, &mut defs, &root);

        assert_eq!(state.mesh_scale_buffer, 250.0);
        assert_eq!(
            mesh_scale_to_write(
                Some(MESH_A),
                state.mesh_scale_baseline,
                state.mesh_scale_buffer
            ),
            None
        );
    }

    /// Renders one headless frame of the edit form.
    fn render_edit_form(
        state: &mut LandscapeEditorState,
        defs: &mut [LandscapeDefinition],
        root: &PathBuf,
    ) {
        let mut unsaved = false;
        let mut status = String::new();
        let mut merge = false;
        let egui_ctx = egui::Context::default();
        let _ = egui_ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut ctx = EditorContext::new(
                Some(root),
                "data/landscape.ron",
                &mut unsaved,
                &mut status,
                &mut merge,
            );
            state.show_edit(ui, defs, &mut ctx);
        });
    }

    #[test]
    fn test_save_edit_reports_mesh_scale_write_failure() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        fs::remove_file(root.join(MESH_A_PATH)).unwrap();

        state.mesh_scale_buffer = 2.5;
        let status = save(&mut state, &mut defs, Some(&root));

        assert!(status.contains("Failed to save mesh scale"), "{status}");
        assert!(status.contains("mesh_a.ron"), "{status}");
        assert!(!root.join(MESH_A_PATH).exists());
        assert_eq!(state.mode, LandscapeEditorMode::Edit);
        assert_eq!(state.mesh_scale_buffer, 2.5);
    }

    #[test]
    fn test_save_edit_reports_landscape_write_failure() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        // A directory at the target path makes the write fail.
        fs::create_dir(root.join("data/landscape.ron")).unwrap();

        let status = save(&mut state, &mut defs, Some(&root));

        assert!(status.contains("failed to write"), "{status}");
        assert!(status.contains("landscape.ron"), "{status}");
        assert_eq!(state.mode, LandscapeEditorMode::Edit);
        assert!(state.edit_buffer.is_some());
    }

    #[test]
    fn test_save_mesh_scale_unknown_mesh_returns_error() {
        let dir = tempfile::tempdir().unwrap();

        assert!(matches!(
            save_mesh_scale(dir.path(), MESH_A, &[], 1.0),
            Err(MeshScaleError::UnknownMesh(MESH_A))
        ));
    }

    // =========================================================================
    // Failed saves, reloads and deletes
    // =========================================================================

    /// Runs `body` with a context for the campaign at `root`; returns the
    /// resulting status message.
    fn with_ctx(root: &PathBuf, body: impl FnOnce(&mut EditorContext<'_>)) -> String {
        let mut unsaved = false;
        let mut status = String::new();
        let mut merge = false;
        let mut ctx = EditorContext::new(
            Some(root),
            "data/landscape.ron",
            &mut unsaved,
            &mut status,
            &mut merge,
        );
        body(&mut ctx);
        status
    }

    #[test]
    fn test_failed_save_edit_leaves_definitions_unchanged_and_can_be_retried() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let path = root.join("data/landscape.ron");
        fs::create_dir(&path).unwrap();
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        state.edit_buffer.as_mut().unwrap().name = "Tall Oak".to_string();

        save(&mut state, &mut defs, Some(&root));
        assert_eq!(defs[0].name, "Oak Tree");

        fs::remove_dir(&path).unwrap();
        save(&mut state, &mut defs, Some(&root));

        assert_eq!(defs[0].name, "Tall Oak");
        assert_eq!(read_landscape_file(&path).unwrap(), defs);
        assert_eq!(state.mode, LandscapeEditorMode::List);
    }

    #[test]
    fn test_save_edit_follows_definition_id_after_reorder() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        defs.push(landscape_definition(
            2,
            "Rock",
            LandscapeCategory::Rock,
            &[],
        ));
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        state.edit_buffer.as_mut().unwrap().name = "Tall Oak".to_string();
        defs.reverse();

        save(&mut state, &mut defs, Some(&root));

        assert_eq!(defs[0].name, "Rock");
        assert_eq!(defs[1].name, "Tall Oak");
    }

    #[test]
    fn test_save_edit_of_removed_definition_overwrites_nothing() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        defs[0] = landscape_definition(2, "Rock", LandscapeCategory::Rock, &[]);

        let status = save(&mut state, &mut defs, Some(&root));

        assert!(status.contains("no longer exists"), "{status}");
        assert_eq!(defs[0].name, "Rock");
        assert!(!root.join("data/landscape.ron").exists());
    }

    #[test]
    fn test_reload_closes_edit_form_when_edited_definition_changed() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let on_disk = vec![landscape_definition(
            2,
            "Rock",
            LandscapeCategory::Rock,
            &[],
        )];
        write_landscape_file(&root.join("data/landscape.ron"), &on_disk).unwrap();
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));

        let status = with_ctx(&root, |ctx| {
            state.apply_toolbar_action(ToolbarAction::Reload, &mut defs, ctx);
        });

        assert_eq!(defs, on_disk);
        assert_eq!(state.mode, LandscapeEditorMode::List);
        assert!(state.edit_buffer.is_none());
        assert!(status.contains("closed the edit form"), "{status}");
    }

    #[test]
    fn test_reload_keeps_edit_form_when_edited_definition_is_unchanged() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        write_landscape_file(&root.join("data/landscape.ron"), &defs).unwrap();
        let mut state = LandscapeEditorState::new();
        state.enter_edit(0, &defs, Some(&root));
        state.edit_buffer.as_mut().unwrap().name = "Tall Oak".to_string();

        with_ctx(&root, |ctx| {
            state.apply_toolbar_action(ToolbarAction::Reload, &mut defs, ctx);
        });

        assert_eq!(state.mode, LandscapeEditorMode::Edit);
        assert_eq!(state.edit_buffer.as_ref().unwrap().name, "Tall Oak");
    }

    #[test]
    fn test_auto_load_reports_unparsable_file_and_blocks_empty_save() {
        let (_dir, root, _) = mesh_campaign(0.5, 1.0);
        let path = root.join("data/landscape.ron");
        fs::write(&path, "not ron").unwrap();
        let mut defs = Vec::new();
        let mut state = LandscapeEditorState::new();

        let status = with_ctx(&root, |ctx| state.auto_load(&mut defs, ctx));
        assert!(status.contains("failed to parse"), "{status}");
        assert!(!state.loaded_from_file);

        let status = with_ctx(&root, |ctx| {
            state.apply_toolbar_action(ToolbarAction::Save, &mut defs, ctx);
        });
        assert!(status.contains("Not saving"), "{status}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "not ron");
    }

    #[test]
    fn test_auto_load_success_marks_definitions_as_loaded() {
        let (_dir, root, defs) = mesh_campaign(0.5, 1.0);
        write_landscape_file(&root.join("data/landscape.ron"), &defs).unwrap();
        let mut loaded = Vec::new();
        let mut state = LandscapeEditorState::new();

        let status = with_ctx(&root, |ctx| state.auto_load(&mut loaded, ctx));

        assert!(status.is_empty(), "unexpected status: {status}");
        assert_eq!(loaded, defs);
        assert!(state.loaded_from_file);
    }

    #[test]
    fn test_delete_writes_definitions_and_unregisters_unused_mesh() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut state = LandscapeEditorState::new();

        let status = with_ctx(&root, |ctx| {
            state.remove_landscape_definition(0, &mut defs, ctx);
        });

        assert!(status.is_empty(), "unexpected status: {status}");
        let on_disk = read_landscape_file(&root.join("data/landscape.ron")).unwrap();
        assert!(on_disk.is_empty());
        let meshes = load_available_meshes(Some(&root));
        assert!(meshes.iter().all(|mesh| mesh.id != MESH_A));
        assert!(meshes.iter().any(|mesh| mesh.id == MESH_B));
    }

    #[test]
    fn test_delete_keeps_mesh_that_another_definition_uses() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        let mut twin = defs[0].clone();
        twin.id = 2;
        defs.push(twin);
        let mut state = LandscapeEditorState::new();

        with_ctx(&root, |ctx| {
            state.remove_landscape_definition(0, &mut defs, ctx)
        });

        assert!(load_available_meshes(Some(&root))
            .iter()
            .any(|mesh| mesh.id == MESH_A));
    }

    #[test]
    fn test_delete_reports_unparsable_mesh_registry() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        fs::write(root.join("data/landscape_mesh_registry.ron"), "not ron").unwrap();
        let mut state = LandscapeEditorState::new();

        let status = with_ctx(&root, |ctx| {
            state.remove_landscape_definition(0, &mut defs, ctx);
        });

        assert!(status.contains("still registered"), "{status}");
        assert!(status.contains("landscape_mesh_registry.ron"), "{status}");
    }

    #[test]
    fn test_delete_keeps_mesh_registered_when_definitions_cannot_be_written() {
        let (_dir, root, mut defs) = mesh_campaign(0.5, 1.0);
        fs::create_dir(root.join("data/landscape.ron")).unwrap();
        let mut state = LandscapeEditorState::new();

        let status = with_ctx(&root, |ctx| {
            state.remove_landscape_definition(0, &mut defs, ctx);
        });

        assert!(status.contains("failed to write"), "{status}");
        assert!(load_available_meshes(Some(&root))
            .iter()
            .any(|mesh| mesh.id == MESH_A));
    }

    #[test]
    fn test_replace_top_level_scale_preserves_crlf_endings() {
        let original = make_creature_ron(0.01).replace('\n', "\r\n");

        let updated = replace_top_level_scale(&original, 2.5).unwrap();

        assert_eq!(updated, make_creature_ron(2.5).replace('\n', "\r\n"));
    }
}
