// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Objects editor tab — registry list and edit form for `object_mesh_registry.ron`.
//!
//! Scope: this editor manages registry-level, placement and material
//! properties of an Object entry. The placement fields (mesh name, scale,
//! ground offset, GLB file and scene, color tint) are edited with the shared
//! [`crate::mesh_definition_editor`] panel, beside a
//! [`crate::mesh_preview`] of the mesh at its in-game size; this module adds
//! the registry name and the per-mesh PBR material values of inline meshes.
//! It does **not** edit vertex/index/UV geometry or add/remove meshes; that
//! stays the Importer's job. The "↻ Re-import in Importer" button in the edit
//! form and the "📥 Import Object Mesh" button in the list view both hand off
//! to the Importer tab for that work.
//!
//! Modeled on [`crate::landscape_editor`] for the List/Edit mode skeleton. An
//! [`ObjectEntry`] *is* a mesh asset directly (a [`CreatureDefinition`]), not
//! a wrapper around one with a separate category/tags/flags layer.
//!
//! Rule compliance (`sdk/AGENTS.md`): the list-row loop and the per-mesh
//! material loop in the edit form both wrap their bodies in `push_id` (Rule
//! 1); every `ScrollArea` and `Grid` has a distinct `id_salt`/name (Rule 2,
//! Rule 5); every state-changing click or toggle calls `request_repaint()`
//! (Rule 7); the list/preview split uses [`crate::ui_helpers::TwoColumnLayout`]
//! rather than a raw `SidePanel` (Rule 9); `show_list` pre-computes
//! `filtered_rows` and `preview_snapshot` before calling `show_split` (Rule
//! 10); button rows use `horizontal_wrapped` (Rule 12); `needs_initial_load`
//! drives a lazy auto-load on first render, reset via
//! [`reset_for_new_campaign`](ObjectsEditorState::reset_for_new_campaign) and
//! [`reset_selection`](ObjectsEditorState::reset_selection) (Rule 13); the
//! left-panel list uses `show_standard_list_item` with `MetadataBadge`
//! instead of `selectable_label` (Rule 15); and the edit form ends with Back
//! to List / Save / Cancel, in that order (Rule 16). The Key field is
//! deliberately exempt from Rule 14's autocomplete-selector requirement: it
//! is the primary identifier being assigned, not a reference to another
//! registry. Rules 3, 4, 6, and 8 do not apply — this file uses no
//! `ComboBox`, `CollapsingHeader`, or `egui::Window`, and registers no
//! top-level panel of its own.
//!
//! Integration: [`ObjectsEditorState`] lives at
//! `EditorRegistry::objects_editor_state` and the data it renders lives at
//! `CampaignData::objects: Vec<ObjectEntry>` (both in `editor_state.rs`); this
//! module never owns that `Vec` itself — [`ObjectsEditorState::show`] only
//! ever receives `&mut Vec<ObjectEntry>` from the caller. All disk access goes
//! through the [`MeshStore`] held in [`ObjectsEditorState::store`], so external
//! file changes are never overwritten by stale entries. `campaign_io.rs` wires
//! `load_objects` and `save_objects` into the campaign new/open/save lifecycle.
//! `lib.rs`'s `EditorTab::Objects` arm is the sole caller of `show()`; when the
//! OBJ Importer reports an `ObjectMesh` export, that handler calls
//! `refresh_objects()` and switches to `EditorTab::Objects`, so a freshly
//! imported mesh shows up here immediately without discarding unsaved edits.

use crate::editor_context::EditorContext;
use crate::mesh_bounds::PlacementContext;
use crate::mesh_definition_editor::{
    validate_mesh_edit, MeshDefinitionEditorState, MeshPanelContext,
};
use crate::mesh_preview::{MeshPreview, PreviewRequest};
use crate::mesh_store::{MeshEntry, MeshKind, MeshStore, MeshStoreError, SaveReport};
use crate::ui_helpers::{
    show_standard_list_item, EditorToolbar, ItemAction, MetadataBadge, StandardListItemConfig,
    ToolbarAction, TwoColumnLayout,
};
use antares::domain::visual::{CreatureDefinition, MaterialDefinition};
use eframe::egui;
use std::path::Path;

/// Signal requested by the Objects editor.
///
/// # Examples
///
/// ```
/// use campaign_builder::objects_editor::ObjectsEditorSignal;
///
/// let signal = ObjectsEditorSignal::OpenInObjImporter;
/// assert_eq!(signal, ObjectsEditorSignal::OpenInObjImporter);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectsEditorSignal {
    /// Switch to the Importer tab and prepare it for Object Mesh export.
    OpenInObjImporter,
}

#[derive(Debug, Default, PartialEq)]
enum ObjectsEditorMode {
    #[default]
    List,
    Edit,
}

/// One row in the Objects registry: a numeric ID and display name paired with
/// the [`CreatureDefinition`] loaded from `file_path`.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::objects_editor::ObjectEntry;
///
/// let entry = ObjectEntry {
///     id: 12002,
///     name: "Barred Passage".to_string(),
///     file_path: "assets/meshes/objects/barred_door.ron".to_string(),
///     definition: CreatureDefinition::default(),
/// };
/// assert_eq!(entry.id, 12002);
/// assert_eq!(entry.name, "Barred Passage");
/// ```
pub type ObjectEntry = MeshEntry;

/// Narrowest edit form shown beside the preview.
const EDIT_FORM_MIN_WIDTH: f32 = 380.0;

/// Narrowest preview column shown beside the edit form.
const PREVIEW_COLUMN_MIN_WIDTH: f32 = 260.0;

/// View state for the Objects editor tab.
///
/// # Examples
///
/// ```
/// use campaign_builder::objects_editor::ObjectsEditorState;
///
/// let state = ObjectsEditorState::new();
/// assert!(state.search_query.is_empty());
/// assert!(state.needs_initial_load);
/// ```
#[derive(Debug)]
pub struct ObjectsEditorState {
    /// Search text used to filter entries by key or resolved name.
    pub search_query: String,
    /// Selected entry index in the visible source vector.
    pub selected: Option<usize>,
    /// Deferred signal consumed by `CampaignBuilderApp`.
    pub requested_signal: Option<ObjectsEditorSignal>,
    /// Whether entries should be auto-loaded on the next `show()` call.
    ///
    /// Set to `true` whenever the campaign changes (new / open) by
    /// [`reset_for_new_campaign`](Self::reset_for_new_campaign) so that
    /// `show()` performs a lazy auto-load the first time the Objects tab is
    /// rendered. Cleared once the load attempt completes (success or
    /// file-not-found — never retried every frame). See `sdk/AGENTS.md`
    /// Rule 13.
    pub needs_initial_load: bool,
    /// Loads and saves object meshes, tracking what is on disk so external
    /// changes are never overwritten by stale entries.
    pub store: MeshStore,

    // Edit mode fields.
    mode: ObjectsEditorMode,
    edit_index: Option<usize>,
    /// Name text being edited. This is the registry display name being assigned
    /// to the entry (e.g. "Ironbound Treasure Chest"). The numeric ID (`entry.id`)
    /// is immutable and shown read-only in the edit form.
    name_buffer: String,
    edit_buffer: Option<CreatureDefinition>,
    /// Why the last Save failed; rendered above the action row.
    edit_error: Option<String>,
    /// Shared mesh definition panel.
    mesh_panel: MeshDefinitionEditorState,
    /// Preview shown beside the list and the edit form.
    mesh_preview: MeshPreview,
}

impl Default for ObjectsEditorState {
    fn default() -> Self {
        Self {
            search_query: String::new(),
            selected: None,
            requested_signal: None,
            needs_initial_load: false,
            store: MeshStore::new(MeshKind::Object),
            mode: ObjectsEditorMode::default(),
            edit_index: None,
            name_buffer: String::new(),
            edit_buffer: None,
            edit_error: None,
            mesh_panel: MeshDefinitionEditorState::default(),
            mesh_preview: MeshPreview::default(),
        }
    }
}

impl ObjectsEditorState {
    /// Creates a fresh Objects editor state.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::objects_editor::ObjectsEditorState;
    ///
    /// let state = ObjectsEditorState::new();
    /// assert!(state.search_query.is_empty());
    /// ```
    pub fn new() -> Self {
        Self {
            needs_initial_load: true,
            ..Self::default()
        }
    }

    /// Renders the Objects registry list and selected entry preview, or the
    /// edit form when in Edit mode.
    ///
    /// On the first call after a campaign change (`needs_initial_load`),
    /// rebuilds `entries` from `data/object_mesh_registry.ron` if
    /// `ctx.campaign_dir` is `Some` (`sdk/AGENTS.md` Rule 13 auto-load guard).
    /// With `ctx.campaign_dir: None` this guard is a no-op and `entries` is
    /// left untouched — this is what keeps isolated-fixture testing valid.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::objects_editor::ObjectsEditorState;
    ///
    /// # fn render(ui: &mut eframe::egui::Ui, ctx: &mut campaign_builder::editor_context::EditorContext<'_>) {
    /// let mut state = ObjectsEditorState::new();
    /// let mut entries = Vec::new();
    /// state.show(ui, &mut entries, ctx);
    /// # }
    /// ```
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        entries: &mut Vec<ObjectEntry>,
        ctx: &mut EditorContext<'_>,
    ) {
        if self.needs_initial_load {
            if let Some(dir) = ctx.campaign_dir {
                if let Err(error) = self.reload_entries(dir, entries) {
                    *ctx.status_message = format!("Failed to load objects: {error}");
                }
            }
            self.needs_initial_load = false;
        }

        let toolbar_action = EditorToolbar::new("Objects")
            .with_search(&mut self.search_query)
            .with_total_count(entries.len())
            .with_id_salt("objects_toolbar")
            .show(ui);

        match toolbar_action {
            ToolbarAction::New => {
                self.requested_signal = Some(ObjectsEditorSignal::OpenInObjImporter);
                ui.ctx().request_repaint();
            }
            ToolbarAction::Reload => {
                if let Some(dir) = ctx.campaign_dir {
                    *ctx.status_message = match self.reload_entries(dir, entries) {
                        Ok(()) => format!("Reloaded {} objects", entries.len()),
                        Err(error) => format!("Failed to reload objects: {error}"),
                    };
                    self.reset_selection();
                }
            }
            ToolbarAction::Save => {
                *ctx.unsaved_changes = true;
                *ctx.status_message = "Objects will be saved with 💾 Save Campaign".to_string();
            }
            _ => {}
        }

        if self.mode == ObjectsEditorMode::Edit {
            self.show_edit(ui, entries, ctx);
        } else {
            self.show_list(ui, entries, ctx);
        }
    }

    /// Reset editor state for a new or freshly-opened campaign.
    ///
    /// Clears search/selection/edit state and sets `needs_initial_load = true`
    /// so that `show()` performs an auto-load the first time the Objects tab
    /// is rendered. Call this from both `do_new_campaign` and
    /// `do_open_campaign` (before the explicit `load_objects()` call) —
    /// `sdk/AGENTS.md` Rule 13.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::objects_editor::ObjectsEditorState;
    ///
    /// let mut state = ObjectsEditorState::default();
    /// state.needs_initial_load = false;
    /// state.reset_for_new_campaign();
    /// assert!(state.needs_initial_load);
    /// ```
    pub fn reset_for_new_campaign(&mut self) {
        self.search_query.clear();
        self.selected = None;
        self.mode = ObjectsEditorMode::List;
        self.edit_index = None;
        self.edit_buffer = None;
        self.name_buffer.clear();
        self.edit_error = None;
        self.mesh_panel.reset();
        self.mesh_preview.reset();
        self.needs_initial_load = true;
        self.store.clear();
    }

    /// Reset transient selection/edit state without touching
    /// `needs_initial_load`.
    ///
    /// `ObjectsEditorState` does not own `Vec<ObjectEntry>` — it receives
    /// `&mut Vec<ObjectEntry>` by reference each frame, same architecture as
    /// `LandscapeEditorState`. Call this every time the campaign-level
    /// `load_objects` rebuilds that `Vec` (including importer-triggered
    /// reloads), so a stale `edit_index` can never point at the wrong entry
    /// after the `Vec` changes out from under an in-progress edit. Unlike
    /// [`reset_for_new_campaign`](Self::reset_for_new_campaign), this must
    /// **not** flip `needs_initial_load` back to `true` — that would
    /// re-trigger an unwanted auto-load on every importer reload of an
    /// already-open campaign.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::objects_editor::ObjectsEditorState;
    ///
    /// let mut state = ObjectsEditorState::default();
    /// state.needs_initial_load = false;
    /// state.selected = Some(2);
    /// state.reset_selection();
    /// assert_eq!(state.selected, None);
    /// assert!(!state.needs_initial_load, "must not touch needs_initial_load");
    /// ```
    pub fn reset_selection(&mut self) {
        self.selected = None;
        self.mode = ObjectsEditorMode::List;
        self.edit_index = None;
        self.edit_buffer = None;
        self.name_buffer.clear();
        self.edit_error = None;
        self.mesh_panel.reset();
    }

    // =========================================================================
    // List view
    // =========================================================================

    fn show_list(
        &mut self,
        ui: &mut egui::Ui,
        entries: &mut Vec<ObjectEntry>,
        ctx: &mut EditorContext<'_>,
    ) {
        let campaign_dir = ctx.campaign_dir.map(|p| p.as_path());

        // SDK Rule 10: pre-compute shared state before multi-closure calls.
        let filtered_rows = self.filtered_rows(entries);
        let selected_idx = self.selected;
        let preview_snapshot: Option<ObjectEntry> = selected_idx
            .filter(|&i| i < entries.len())
            .map(|i| entries[i].clone());

        // Deferred mutations applied after show_split (Rule 10).
        let mut pending_selection: Option<usize> = None;
        let mut pending_edit: Option<usize> = None;
        let mut pending_delete: Option<usize> = None;
        let mut pending_duplicate: Option<usize> = None;

        // SDK Rule 9: always use TwoColumnLayout for list/detail splits.
        // TwoColumnLayout::show_split already wraps both columns in a
        // ScrollArea, so the closures must NOT add another ScrollArea inside.
        TwoColumnLayout::new("objects_editor").show_split(
            ui,
            |left_ui| {
                for &idx in &filtered_rows {
                    let entry = &entries[idx];
                    // SDK Rule 1: use the numeric id as the stable unique identifier
                    // (same convention as landscape and furniture editors).
                    left_ui.push_id(entry.id, |ui| {
                        let selected = selected_idx == Some(idx);
                        let (clicked, action) = show_standard_list_item(
                            ui,
                            StandardListItemConfig::new(&entry.definition.name)
                                .selected(selected)
                                .with_badges(vec![MetadataBadge::new(&entry.name)]),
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
                        if action == ItemAction::Duplicate {
                            pending_duplicate = Some(idx);
                            ui.ctx().request_repaint();
                        }
                    });
                }

                if filtered_rows.is_empty() {
                    left_ui.centered_and_justified(|ui| {
                        ui.label(egui::RichText::new("No objects found.").weak().italics());
                    });
                }
            },
            |right_ui| {
                show_object_preview(
                    right_ui,
                    preview_snapshot.as_ref(),
                    &mut self.mesh_preview,
                    campaign_dir,
                );
            },
        );

        // Apply deferred mutations after show_split — no active closure borrows.
        if let Some(idx) = pending_selection {
            self.selected = Some(idx);
        }
        if let Some(idx) = pending_edit {
            // Pick up external file changes first, so the edit form never
            // starts from (and later saves) a stale definition.
            let id = entries.get(idx).map(|e| e.id);
            if let Some(dir) = campaign_dir {
                match self.store.refresh(dir, entries) {
                    Ok(report) => {
                        if let Some(message) = report_message(&report) {
                            *ctx.status_message = message;
                        }
                    }
                    Err(error) => *ctx.status_message = error.to_string(),
                }
            }
            if let Some(idx) = entries.iter().position(|e| Some(e.id) == id) {
                self.selected = Some(idx);
                self.enter_edit(idx, entries);
            }
        }
        if let Some(idx) = pending_delete {
            if idx < entries.len() {
                entries.remove(idx);
                // Adjust the stored selection so it stays valid after removal.
                // The on-disk registry is reconciled by `save_objects` (Phase
                // 3), which rewrites it wholesale from the current `entries`
                // — no immediate registry write is needed here.
                match self.selected {
                    Some(sel) if sel == idx => self.selected = None,
                    Some(sel) if sel > idx => self.selected = Some(sel - 1),
                    _ => {}
                }
                let _ = campaign_dir; // reserved for a future immediate-delete sync, if ever needed
                *ctx.unsaved_changes = true;
                ui.ctx().request_repaint();
            }
        }
        if let Some(idx) = pending_duplicate {
            if idx < entries.len() {
                let mut new_entry = entries[idx].clone();
                new_entry.id = next_object_id(entries);
                new_entry.name = format!("{} (Copy)", new_entry.name);
                new_entry.definition.name = format!("{} (Copy)", new_entry.definition.name);
                // The store allocates an unused path when the copy is saved.
                new_entry.file_path = String::new();
                let new_idx = entries.len();
                entries.push(new_entry);
                self.selected = Some(new_idx);
                *ctx.unsaved_changes = true;
                ui.ctx().request_repaint();
            }
        }
    }

    // =========================================================================
    // Edit view
    // =========================================================================

    /// Replaces `entries` with the contents of the campaign on disk.
    fn reload_entries(
        &mut self,
        campaign_dir: &Path,
        entries: &mut Vec<ObjectEntry>,
    ) -> Result<(), MeshStoreError> {
        let (loaded, _) = self.store.load(campaign_dir)?;
        *entries = loaded;
        Ok(())
    }

    fn enter_edit(&mut self, idx: usize, entries: &[ObjectEntry]) {
        if idx >= entries.len() {
            return;
        }
        let entry = &entries[idx];
        self.edit_index = Some(idx);
        self.name_buffer = entry.name.clone();
        self.edit_error = None;
        self.mesh_panel.reset();
        self.edit_buffer = Some(entry.definition.clone());
        self.mode = ObjectsEditorMode::Edit;
    }

    /// Leaves the edit form, discarding the edit buffer.
    fn close_edit(&mut self) {
        self.edit_buffer = None;
        self.edit_index = None;
        self.edit_error = None;
        self.mode = ObjectsEditorMode::List;
    }

    /// Validates the edit, applies it to `entries` and, with a campaign open,
    /// writes it through the [`MeshStore`].
    ///
    /// Returns `true` and leaves the edit form on success; conflicts are
    /// reported in `status`. On failure the form stays open with the reason in
    /// `edit_error`, and the edited entry keeps its previous value.
    fn save_edit(
        &mut self,
        entries: &mut Vec<ObjectEntry>,
        campaign_dir: Option<&Path>,
        status: &mut String,
    ) -> bool {
        let (Some(idx), Some(buf)) = (self.edit_index, self.edit_buffer.as_ref()) else {
            return false;
        };
        let Some(original) = entries.get(idx).cloned() else {
            return false;
        };
        let new_name = self.name_buffer.trim().to_string();
        if new_name.is_empty() {
            self.edit_error = Some("Name cannot be empty.".to_string());
            return false;
        }
        if let Err(error) = validate_mesh_edit(buf, campaign_dir) {
            self.edit_error = Some(error.to_string());
            return false;
        }

        let id = original.id;
        let mut candidate = entries.clone();
        candidate[idx].name = new_name;
        candidate[idx].definition = buf.clone();

        if let Some(dir) = campaign_dir {
            match self.store.save_entry(dir, &mut candidate, id) {
                Ok(report) if report.errors.is_empty() => {
                    if let Some(message) = report_message(&report) {
                        *status = message;
                    }
                }
                Ok(report) => {
                    // Keep the external changes the merge adopted, but not the
                    // edit that failed to reach disk.
                    *entries = candidate;
                    if let Some(position) = entries.iter().position(|e| e.id == id) {
                        entries[position] = original;
                        self.edit_index = Some(position);
                        self.selected = Some(position);
                    }
                    self.edit_error = Some(format!(
                        "Object not saved: {}",
                        report.problems().join("; ")
                    ));
                    return false;
                }
                Err(error) => {
                    self.edit_error = Some(format!("Object not saved: {error}"));
                    return false;
                }
            }
        }

        *entries = candidate;
        self.selected = entries.iter().position(|e| e.id == id);
        self.close_edit();
        true
    }

    fn show_edit(
        &mut self,
        ui: &mut egui::Ui,
        entries: &mut Vec<ObjectEntry>,
        ctx: &mut EditorContext<'_>,
    ) {
        let campaign_dir = ctx.campaign_dir.map(|p| p.as_path());
        let Some(buf) = self.edit_buffer.as_mut() else {
            // Shouldn't happen — guard and fall back to list mode.
            self.mode = ObjectsEditorMode::List;
            return;
        };

        ui.heading(format!("Edit: {}", buf.name));
        ui.separator();

        let footer_reserved = if self.edit_error.is_some() {
            88.0
        } else {
            44.0
        };
        let available = ui.available_size();
        let column_height = (available.y - footer_reserved).max(80.0);
        // Registry facts about the edited entry, read before the scroll area.
        let entry = self.edit_index.and_then(|i| entries.get(i));
        let entry_id = entry.map(|e| e.id).unwrap_or(0);
        let users: Vec<(u32, String)> = entry
            .map(|edited| {
                entries
                    .iter()
                    .filter(|e| {
                        e.id == edited.id
                            || (!edited.file_path.is_empty() && e.file_path == edited.file_path)
                    })
                    .map(|e| (e.id, e.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let panel_context = MeshPanelContext {
            campaign_dir,
            kind: MeshKind::Object,
            placement: PlacementContext::default(),
            users: &users,
        };
        // Form and preview side by side when there is room, else stacked.
        let side_by_side = available.x >= EDIT_FORM_MIN_WIDTH + PREVIEW_COLUMN_MIN_WIDTH;
        let form_width = if side_by_side {
            (available.x * 0.55).clamp(EDIT_FORM_MIN_WIDTH, available.x - PREVIEW_COLUMN_MIN_WIDTH)
        } else {
            available.x
        };
        // The separator and the spacing on both sides of it.
        let separator_width = 1.0 + 2.0 * ui.spacing().item_spacing.x;
        let preview_width = if side_by_side {
            (available.x - form_width - separator_width).max(0.0)
        } else {
            available.x
        };
        let mesh_panel = &mut self.mesh_panel;
        let mesh_preview = &mut self.mesh_preview;
        let name_buffer = &mut self.name_buffer;
        let requested_signal = &mut self.requested_signal;
        let mut show_form = |ui: &mut egui::Ui, buf: &mut CreatureDefinition| {
            egui::Grid::new("objects_editor_edit_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("ID:");
                    ui.label(format!("{}", entry_id));
                    ui.end_row();

                    ui.label("Name:");
                    ui.text_edit_singleline(name_buffer);
                    ui.end_row();
                });

            ui.add_space(4.0);
            mesh_panel.show(ui, buf, &panel_context);

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Per-mesh material").strong());
                if ui.button("↻ Re-import in Importer").clicked() {
                    *requested_signal = Some(ObjectsEditorSignal::OpenInObjImporter);
                    ui.ctx().request_repaint();
                }
            });
            ui.add_space(4.0);

            if buf.meshes.is_empty() {
                ui.label(
                    egui::RichText::new("No inline meshes; materials come from the GLB.")
                        .weak()
                        .italics(),
                );
            }

            // SDK Rule 1: loop body wrapped in push_id with a stable key
            // (mesh index — stable for the lifetime of this edit session
            // since meshes are never added/removed/reordered here).
            //
            // Deliberately NOT egui::Grid here, despite the plan's literal
            // wording: each row has interactive widgets (checkbox,
            // DragValue, color pickers), and push_id + Grid::end_row()
            // inside the same closure is an untested combination in this
            // codebase. obj_importer_ui.rs's per-mesh color editor solves
            // this exact problem (interactive per-mesh rows) with
            // push_id + group + horizontal_wrapped, which this mirrors.
            let mesh_count = buf.meshes.len();
            for i in 0..mesh_count {
                ui.push_id(i, |ui| {
                    ui.group(|ui| {
                        let mesh = &mut buf.meshes[i];
                        // SDK plan note: MeshDefinition.material is
                        // Option<MaterialDefinition> — a raw OBJ import
                        // commonly leaves this None. Initialize it before
                        // binding any widgets so the grid is never left
                        // unenterable.
                        mesh.material
                            .get_or_insert_with(MaterialDefinition::default);
                        // `get_or_insert_with` on the line above guarantees
                        // `material` is `Some`, so this cannot panic.
                        #[allow(clippy::expect_used)]
                        let material = mesh.material.as_mut().expect("just inserted above");

                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "Mesh: {}",
                                mesh.name.as_deref().unwrap_or("(unnamed)")
                            ));
                            ui.separator();
                            ui.label("Base color:");
                            ui.color_edit_button_rgba_unmultiplied(&mut material.base_color);
                            ui.separator();
                            ui.label("Metallic:");
                            ui.add(
                                egui::DragValue::new(&mut material.metallic)
                                    .speed(0.01)
                                    .range(0.0..=1.0),
                            );
                            ui.separator();
                            ui.label("Roughness:");
                            ui.add(
                                egui::DragValue::new(&mut material.roughness)
                                    .speed(0.01)
                                    .range(0.0..=1.0),
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            let mut emissive_enabled = material.emissive.is_some();
                            if ui.checkbox(&mut emissive_enabled, "Emissive").changed() {
                                if emissive_enabled {
                                    material.emissive.get_or_insert([0.0, 0.0, 0.0]);
                                } else {
                                    material.emissive = None;
                                }
                                ui.ctx().request_repaint();
                            }
                            if let Some(emissive) = material.emissive.as_mut() {
                                ui.color_edit_button_rgb(emissive);
                            }
                            ui.separator();
                            ui.label(format!(
                                "Texture: {}",
                                mesh.texture_path.as_deref().unwrap_or("none")
                            ));
                        });
                    });
                });
            }
        };
        let mut show_preview = |ui: &mut egui::Ui, definition: &CreatureDefinition| {
            mesh_preview.show(
                ui,
                &PreviewRequest {
                    campaign_dir,
                    kind: MeshKind::Object,
                    definition,
                    placement: PlacementContext::default(),
                    context_tint: None,
                },
            );
        };

        if side_by_side {
            ui.horizontal(|ui| {
                let top_down = egui::Layout::top_down(egui::Align::Min);
                ui.allocate_ui_with_layout(egui::vec2(form_width, column_height), top_down, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("objects_editor_edit_scroll")
                        .max_height(column_height)
                        .auto_shrink([true, false])
                        .show(ui, |ui| show_form(ui, buf));
                });
                ui.separator();
                ui.allocate_ui_with_layout(
                    egui::vec2(preview_width, column_height),
                    top_down,
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("objects_editor_edit_preview_scroll")
                            .max_height(column_height)
                            .auto_shrink([true, false])
                            .show(ui, |ui| show_preview(ui, buf));
                    },
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("objects_editor_edit_scroll")
                .max_height(column_height)
                .show(ui, |ui| {
                    show_form(ui, buf);
                    ui.separator();
                    show_preview(ui, buf);
                });
        }

        if let Some(error) = &self.edit_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }

        ui.separator();

        // SDK Rule 16: edit screens must end with Back to List / Save / Cancel.
        // SDK Rule 12: use horizontal_wrapped so buttons don't clip.
        ui.horizontal_wrapped(|ui| {
            if ui.button("⬅ Back to List").clicked() {
                self.close_edit();
                ui.ctx().request_repaint();
            }
            if ui.button("💾 Save").clicked() {
                if self.save_edit(entries, campaign_dir, ctx.status_message) {
                    *ctx.unsaved_changes = true;
                }
                // Rule 7: repaint on failure too, so the error appears.
                ui.ctx().request_repaint();
            }
            if ui.button("✕ Cancel").clicked() {
                self.close_edit();
                ui.ctx().request_repaint();
            }
        });
    }

    fn filtered_rows(&self, entries: &[ObjectEntry]) -> Vec<usize> {
        let query = self.search_query.trim().to_lowercase();
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.definition.name.to_lowercase().contains(&query)
            })
            .map(|(idx, _)| idx)
            .collect()
    }
}

/// Renders the read-only preview panel for a single Object entry: its mesh at
/// in-game size followed by its registry details.
///
/// Shows a placeholder when `entry` is `None`.
fn show_object_preview(
    ui: &mut egui::Ui,
    entry: Option<&ObjectEntry>,
    preview: &mut MeshPreview,
    campaign_dir: Option<&Path>,
) {
    let Some(entry) = entry else {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new("Select an object to preview it.")
                    .weak()
                    .italics(),
            );
        });
        return;
    };

    let def = &entry.definition;
    ui.heading(&def.name);
    ui.separator();
    preview.show(
        ui,
        &PreviewRequest {
            campaign_dir,
            kind: MeshKind::Object,
            definition: def,
            placement: PlacementContext::default(),
            context_tint: None,
        },
    );
    ui.separator();
    ui.label(format!("ID: {}", entry.id));
    ui.label(format!("Name: {}", entry.name));
    if let Some(glb) = &def.glb_path {
        ui.label(format!("GLB: {glb}"));
    } else {
        ui.label(format!("Mesh count: {}", def.meshes.len()));
    }
    ui.label(format!("Scale: {:.3}", def.scale));
    ui.label(format!(
        "Color tint: {}",
        def.color_tint
            .map(|c| format!("[{:.2}, {:.2}, {:.2}, {:.2}]", c[0], c[1], c[2], c[3]))
            .unwrap_or_else(|| "None".to_string())
    ));

    if !def.meshes.is_empty() {
        ui.separator();
        // Read-only display: plain `ui.label` calls allocate no persistent
        // egui widget IDs, so no push_id is needed for this Grid's rows.
        egui::Grid::new("objects_editor_preview_mesh_grid")
            .num_columns(3)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(egui::RichText::new("Mesh").strong());
                ui.label(egui::RichText::new("Vertices").strong());
                ui.label(egui::RichText::new("Texture").strong());
                ui.end_row();
                for mesh in &def.meshes {
                    ui.label(mesh.name.as_deref().unwrap_or("(unnamed)"));
                    ui.label(mesh.vertices.len().to_string());
                    ui.label(mesh.texture_path.as_deref().unwrap_or("—"));
                    ui.end_row();
                }
            });
    }
}

/// Reads `data/object_mesh_registry.ron` and resolves each entry to a full
/// [`ObjectEntry`], skipping (not failing on) any entry whose asset file is
/// missing or unparsable.
///
/// Returns an empty `Vec` when the registry file does not exist or cannot be
/// parsed at all — neither condition is an error from this auto-load guard's
/// perspective (no logger is available here; the App-level `load_objects`,
/// Phase 3, is the primary load path and does log these conditions).
/// Returns the next available numeric ID for a new [`ObjectEntry`].
///
/// Scans all entries and returns `max_id + 1`. Returns `1` when the slice is
/// empty, and saturates at `u32::MAX` to guard against overflow on absurdly
/// large registries (in practice registries have tens of entries).
fn next_object_id(entries: &[ObjectEntry]) -> u32 {
    entries
        .iter()
        .map(|e| e.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// Status text for the conflicts and errors of a save, if there are any.
fn report_message(report: &SaveReport) -> Option<String> {
    let problems = report.problems();
    (!problems.is_empty()).then(|| problems.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_context::EditorContext;

    fn object_entry(name: &str, def_name: &str) -> ObjectEntry {
        ObjectEntry {
            id: 0,
            name: name.to_string(),
            file_path: format!("assets/meshes/objects/{name}.ron"),
            definition: CreatureDefinition {
                id: 1,
                name: def_name.to_string(),
                meshes: Vec::new(),
                mesh_transforms: Vec::new(),
                scale: 1.0,
                color_tint: None,
                glb_path: Some(format!("assets/meshes/objects/{name}.glb")),
                glb_y_offset: 0.0,
                glb_scene_index: 0,
            },
        }
    }

    /// Saves the open edit without a campaign directory.
    fn apply(state: &mut ObjectsEditorState, entries: &mut Vec<ObjectEntry>) -> bool {
        state.save_edit(entries, None, &mut String::new())
    }

    #[test]
    fn test_objects_editor_new_defaults() {
        let state = ObjectsEditorState::new();
        assert!(state.search_query.is_empty());
        assert_eq!(state.selected, None);
        assert_eq!(state.requested_signal, None);
        assert!(state.needs_initial_load);
        assert_eq!(state.mode, ObjectsEditorMode::List);
        assert!(state.edit_buffer.is_none());
    }

    #[test]
    fn test_filtered_rows_matches_key_and_name() {
        let entries = vec![
            object_entry("barred_door", "Barred Door"),
            object_entry("treasure_chest", "Treasure Chest"),
        ];
        let mut state = ObjectsEditorState::new();

        state.search_query = "chest".to_string();
        assert_eq!(state.filtered_rows(&entries), vec![1]);

        state.search_query = "barred".to_string();
        assert_eq!(state.filtered_rows(&entries), vec![0]);

        state.search_query = String::new();
        assert_eq!(state.filtered_rows(&entries), vec![0, 1]);
    }

    #[test]
    fn test_enter_edit_populates_buffers() {
        let entries = vec![object_entry("barred_door", "Barred Door")];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);

        assert_eq!(state.mode, ObjectsEditorMode::Edit);
        assert_eq!(state.edit_index, Some(0));
        assert_eq!(state.name_buffer, "barred_door");
        assert!(state.edit_buffer.is_some());
        assert!(state.edit_error.is_none());
    }

    #[test]
    fn test_enter_edit_keeps_existing_color_tint() {
        let mut entry = object_entry("oak_tree", "Oak Tree");
        entry.definition.color_tint = Some([0.5, 0.5, 0.5, 1.0]);
        let entries = vec![entry];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);

        assert_eq!(
            state.edit_buffer.and_then(|b| b.color_tint),
            Some([0.5, 0.5, 0.5, 1.0])
        );
    }

    #[test]
    fn test_objects_editor_enter_edit_populates_name_buffer_not_key_buffer() {
        let entries = vec![object_entry("barred_door", "Barred Door")];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);

        // name_buffer holds the registry name (ObjectEntry.name)
        assert_eq!(state.name_buffer, "barred_door");
        // The edit session is active
        assert_eq!(state.edit_index, Some(0));
        assert!(state.edit_buffer.is_some());
    }

    #[test]
    fn test_save_edit_renames_key_and_updates_definition() {
        let mut entries = vec![object_entry("old_chest", "Old Chest")];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);

        state.name_buffer = "new_chest".to_string();
        state.edit_buffer.as_mut().unwrap().name = "New Chest".to_string();

        assert!(apply(&mut state, &mut entries));
        assert_eq!(entries[0].name, "new_chest");
        assert_eq!(entries[0].definition.name, "New Chest");
        assert!(state.edit_buffer.is_none());
        assert!(state.edit_index.is_none());
        assert!(state.edit_error.is_none());
    }

    #[test]
    fn test_save_edit_allows_rename_to_existing_name() {
        let mut entries = vec![
            object_entry("old_chest", "Old Chest"),
            object_entry("other_key", "Other"),
        ];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);
        state.name_buffer = "other_key".to_string();

        // After Phase 4, duplicate names are allowed (IDs are the unique key).
        assert!(apply(&mut state, &mut entries));
        assert!(state.edit_error.is_none());
        // After successful apply, entry 0 now has name "other_key" (duplicate is allowed).
        assert_eq!(entries[0].name, "other_key");
        // Edit session cleared on success.
        assert!(state.edit_buffer.is_none());
    }

    #[test]
    fn test_save_edit_rejects_empty_key() {
        let mut entries = vec![object_entry("old_chest", "Old Chest")];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);
        state.name_buffer = "   ".to_string();

        assert!(!apply(&mut state, &mut entries));
        assert!(state.edit_error.is_some());
        assert_eq!(entries[0].name, "old_chest");
    }

    #[test]
    fn test_save_edit_allows_duplicate_names() {
        // After Phase 4, duplicate names are allowed (IDs are the unique key).
        let mut entries = vec![
            object_entry("old_chest", "Old Chest"),
            object_entry("other_key", "Other"),
        ];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);
        state.name_buffer = "other_key".to_string(); // same name as entries[1]

        // Must succeed — duplicate names are now allowed
        assert!(apply(&mut state, &mut entries));
        assert_eq!(entries[0].name, "other_key");
        assert!(state.edit_error.is_none());
        assert!(state.edit_buffer.is_none());
    }

    #[test]
    fn test_save_edit_renames_name_and_updates_registry() {
        // Phase 4.7: name uniqueness is no longer enforced — only IDs are unique.
        // Renaming an entry's name to an already-used name must succeed and
        // write the new name into the entry (registry sync is caller-side via
        // sync_object_mesh_registry_entry, not tested here).
        let mut entries = vec![
            object_entry("chest_a", "Treasure Chest"),
            object_entry("chest_b", "Treasure Chest"), // same name already exists
        ];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);
        // Rename entry 0 to the same name as entry 1.
        state.name_buffer = "Treasure Chest".to_string();

        // Must succeed — duplicate names are allowed (IDs are the unique key).
        assert!(apply(&mut state, &mut entries));
        assert_eq!(entries[0].name, "Treasure Chest");
        assert!(state.edit_error.is_none());
        assert!(state.edit_buffer.is_none());
        assert!(state.edit_index.is_none());
    }

    #[test]
    fn test_save_edit_accepts_rename_to_unique_key() {
        let mut entries = vec![
            object_entry("old_chest", "Old Chest"),
            object_entry("other_key", "Other"),
        ];
        let mut state = ObjectsEditorState::new();
        state.enter_edit(0, &entries);
        state.name_buffer = "brand_new_key".to_string();

        assert!(apply(&mut state, &mut entries));
        assert_eq!(entries[0].name, "brand_new_key");
        assert_eq!(entries[1].name, "other_key");
    }

    #[test]
    fn test_delete_clears_selection_when_selected_item_removed() {
        let mut entries = vec![
            object_entry("a", "A"),
            object_entry("b", "B"),
            object_entry("c", "C"),
        ];
        let mut state = ObjectsEditorState::new();
        state.selected = Some(1);

        let idx = 1;
        entries.remove(idx);
        match state.selected {
            Some(sel) if sel == idx => state.selected = None,
            Some(sel) if sel > idx => state.selected = Some(sel - 1),
            _ => {}
        }

        assert_eq!(entries.len(), 2);
        assert_eq!(state.selected, None);
    }

    #[test]
    fn test_delete_shifts_selection_down_when_earlier_item_removed() {
        let mut entries = vec![
            object_entry("a", "A"),
            object_entry("b", "B"),
            object_entry("c", "C"),
        ];
        let mut state = ObjectsEditorState::new();
        state.selected = Some(2);

        let idx = 0;
        entries.remove(idx);
        match state.selected {
            Some(sel) if sel == idx => state.selected = None,
            Some(sel) if sel > idx => state.selected = Some(sel - 1),
            _ => {}
        }

        assert_eq!(entries.len(), 2);
        assert_eq!(state.selected, Some(1));
    }

    #[test]
    fn test_delete_leaves_selection_unchanged_when_later_item_removed() {
        let mut entries = vec![
            object_entry("a", "A"),
            object_entry("b", "B"),
            object_entry("c", "C"),
        ];
        let mut state = ObjectsEditorState::new();
        state.selected = Some(0);

        let idx = 2;
        entries.remove(idx);
        match state.selected {
            Some(sel) if sel == idx => state.selected = None,
            Some(sel) if sel > idx => state.selected = Some(sel - 1),
            _ => {}
        }

        assert_eq!(entries.len(), 2);
        assert_eq!(state.selected, Some(0));
    }

    #[test]
    fn test_reset_for_new_campaign_sets_needs_initial_load_and_clears_state() {
        let mut state = ObjectsEditorState::new();
        let entries = vec![object_entry("a", "A")];
        state.needs_initial_load = false;
        state.enter_edit(0, &entries);
        state.search_query = "something".to_string();
        state.selected = Some(0);

        state.reset_for_new_campaign();

        assert!(state.needs_initial_load);
        assert_eq!(state.selected, None);
        assert_eq!(state.mode, ObjectsEditorMode::List);
        assert!(state.edit_buffer.is_none());
        assert!(state.search_query.is_empty());
    }

    #[test]
    fn test_reset_selection_clears_state_but_preserves_needs_initial_load_true() {
        let mut state = ObjectsEditorState::new();
        let entries = vec![object_entry("a", "A")];
        state.needs_initial_load = true;
        state.enter_edit(0, &entries);
        state.selected = Some(0);

        state.reset_selection();

        assert_eq!(state.selected, None);
        assert_eq!(state.mode, ObjectsEditorMode::List);
        assert!(state.edit_buffer.is_none());
        assert!(state.needs_initial_load, "must remain true, untouched");
    }

    #[test]
    fn test_reset_selection_clears_state_but_preserves_needs_initial_load_false() {
        let mut state = ObjectsEditorState::new();
        let entries = vec![object_entry("a", "A")];
        state.needs_initial_load = false;
        state.enter_edit(0, &entries);
        state.selected = Some(0);

        state.reset_selection();

        assert_eq!(state.selected, None);
        assert!(!state.needs_initial_load, "must remain false, untouched");
    }

    /// Runs `body` inside a real `egui::Ui` via the same harness used by
    /// `obj_importer_ui.rs`'s `test_show_obj_importer_tab_renders_*` smoke
    /// tests, so `show()` itself — not just its extracted logic — is
    /// exercised and proven not to panic.
    fn with_test_ui(body: impl FnOnce(&mut egui::Ui)) {
        let mut body = Some(body);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(body) = body.take() {
                    body(ui);
                }
            });
        });
    }

    #[test]
    fn test_show_auto_load_guard_with_no_campaign_dir_leaves_entries_untouched() {
        let mut state = ObjectsEditorState::new();
        assert!(state.needs_initial_load);
        let mut entries = vec![object_entry("fixture_only", "Fixture Only")];
        let mut unsaved = false;
        let mut status = String::new();
        let mut merge = false;

        with_test_ui(|ui| {
            let mut ctx = EditorContext::new(
                None,
                "data/object_mesh_registry.ron",
                &mut unsaved,
                &mut status,
                &mut merge,
            );
            state.show(ui, &mut entries, &mut ctx);
        });

        assert!(!state.needs_initial_load);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "fixture_only");
        assert!(!unsaved);
    }

    #[test]
    fn test_show_list_mode_renders_without_panicking() {
        let mut state = ObjectsEditorState::new();
        state.needs_initial_load = false;
        let mut entries = vec![
            object_entry("barred_door", "Barred Door"),
            object_entry("treasure_chest", "Treasure Chest"),
        ];
        let mut unsaved = false;
        let mut status = String::new();
        let mut merge = false;

        with_test_ui(|ui| {
            let mut ctx = EditorContext::new(
                None,
                "data/object_mesh_registry.ron",
                &mut unsaved,
                &mut status,
                &mut merge,
            );
            state.show(ui, &mut entries, &mut ctx);
        });

        assert_eq!(entries.len(), 2);
        assert_eq!(state.mode, ObjectsEditorMode::List);
    }

    #[test]
    fn test_show_edit_mode_renders_without_panicking() {
        let mut state = ObjectsEditorState::new();
        state.needs_initial_load = false;
        let mut entry = object_entry("oak_tree", "Oak Tree");
        entry.definition.glb_path = None;
        entry
            .definition
            .meshes
            .push(antares::domain::visual::MeshDefinition {
                name: Some("trunk".to_string()),
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                normals: None,
                uvs: None,
                color: [1.0, 1.0, 1.0, 1.0],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: None,
            });
        entry
            .definition
            .mesh_transforms
            .push(antares::domain::visual::MeshTransform::identity());
        let mut entries = vec![entry];
        state.enter_edit(0, &entries);
        let mut unsaved = false;
        let mut status = String::new();
        let mut merge = false;

        with_test_ui(|ui| {
            let mut ctx = EditorContext::new(
                None,
                "data/object_mesh_registry.ron",
                &mut unsaved,
                &mut status,
                &mut merge,
            );
            state.show(ui, &mut entries, &mut ctx);
        });

        // No Save click occurred (this is a single render pass with no
        // input), so the edit form must not have mutated the source-of-truth
        // `entries` Vec — only `self.edit_buffer` (a clone) is touched until
        // Save is clicked. Confirms the edit form rendered (no panic) while
        // leaving the original entry alone.
        assert_eq!(state.mode, ObjectsEditorMode::Edit);
        assert_eq!(entries[0].name, "oak_tree");
        assert!(entries[0].definition.meshes[0].material.is_none());
    }

    #[test]
    fn test_edit_screen_with_preview_keeps_the_action_row_on_screen() {
        let dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/test_campaign");
        let mut entry = object_entry("two_scenes", "Two Scenes");
        entry.definition.glb_path = Some("assets/meshes/objects/two_scenes.glb".to_string());
        let mut entries = vec![entry];
        // Wide enough for two columns, then narrow enough to stack them.
        for size in [egui::vec2(1100.0, 720.0), egui::vec2(560.0, 600.0)] {
            let mut state = ObjectsEditorState::new();
            state.needs_initial_load = false;
            state.enter_edit(0, &entries);
            let (mut unsaved, mut merge) = (false, false);
            let mut status = String::new();
            let ctx = egui::Context::default();
            let mut used = egui::Rect::NOTHING;
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut editor = EditorContext::new(
                            Some(&dir),
                            "data/object_mesh_registry.ron",
                            &mut unsaved,
                            &mut status,
                            &mut merge,
                        );
                        state.show(ui, &mut entries, &mut editor);
                        used = ui.min_rect();
                    });
                });
            }

            assert!(used.max.y <= size.y, "{used:?} exceeds {size:?}");
            assert!(used.max.x <= size.x, "{used:?} exceeds {size:?}");
        }
    }

    // =========================================================================
    // Duplicate helpers
    // =========================================================================

    #[test]
    fn test_next_object_id_empty_returns_one() {
        assert_eq!(next_object_id(&[]), 1);
    }

    #[test]
    fn test_next_object_id_returns_max_plus_one() {
        let entries = vec![
            ObjectEntry {
                id: 12001,
                ..object_entry("a", "A")
            },
            ObjectEntry {
                id: 12003,
                ..object_entry("b", "B")
            },
        ];
        assert_eq!(next_object_id(&entries), 12004);
    }

    #[test]
    fn test_duplicate_entry_clones_definition_with_new_id_and_copy_suffix() {
        let mut base = object_entry("old_chest", "Old Treasure Chest");
        base.id = 12001;
        base.definition.scale = 2.5;
        let mut entries = vec![base];

        // Replicate the logic executed by show_list for pending_duplicate.
        let idx = 0;
        let mut new_entry = entries[idx].clone();
        new_entry.id = next_object_id(&entries);
        new_entry.name = format!("{} (Copy)", new_entry.name);
        new_entry.definition.name = format!("{} (Copy)", new_entry.definition.name);
        new_entry.file_path = String::new();
        entries.push(new_entry);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].id, 12002);
        assert_eq!(entries[1].name, "old_chest (Copy)");
        assert_eq!(entries[1].definition.name, "Old Treasure Chest (Copy)");
        assert!(entries[1].file_path.is_empty(), "path allocated on save");
        // Scale (and all other definition fields) are preserved in the copy.
        assert_eq!(entries[1].definition.scale, 2.5);
        // Original is unchanged.
        assert_eq!(entries[0].id, 12001);
        assert_eq!(entries[0].definition.scale, 2.5);
    }

    #[test]
    fn test_duplicate_does_not_modify_original_id_or_path() {
        let mut base = object_entry("oak_tree", "Oak Tree");
        base.id = 5;
        let mut entries = vec![base];

        let idx = 0;
        let orig_id = entries[idx].id;
        let orig_path = entries[idx].file_path.clone();

        let mut new_entry = entries[idx].clone();
        new_entry.id = next_object_id(&entries);
        new_entry.name = format!("{} (Copy)", new_entry.name);
        new_entry.definition.name = format!("{} (Copy)", new_entry.definition.name);
        new_entry.file_path = String::new();
        entries.push(new_entry);

        assert_eq!(entries[0].id, orig_id);
        assert_eq!(entries[0].file_path, orig_path);
        assert_ne!(entries[1].id, orig_id);
        assert_ne!(entries[1].file_path, orig_path);
    }

    /// Two saved GLB objects in a temporary campaign, loaded into `state`.
    fn saved_campaign(state: &mut ObjectsEditorState) -> (tempfile::TempDir, Vec<ObjectEntry>) {
        let tmp = tempfile::TempDir::new().unwrap();
        let entry = |id: u32, name: &str| {
            let mut entry = object_entry(name, name);
            entry.id = id;
            entry.definition.id = id;
            entry
        };
        let mut entries = vec![entry(1, "chest"), entry(2, "door")];
        state.store.save(tmp.path(), &mut entries).unwrap();
        (tmp, entries)
    }

    fn reload(dir: &Path) -> Vec<ObjectEntry> {
        let mut entries = Vec::new();
        ObjectsEditorState::new()
            .reload_entries(dir, &mut entries)
            .unwrap();
        entries
    }

    #[test]
    fn test_save_edit_writes_the_edited_object_and_keeps_external_changes() {
        let mut state = ObjectsEditorState::new();
        let (tmp, mut entries) = saved_campaign(&mut state);

        // Another tool rescales the door after the Builder loaded it.
        let mut other = ObjectsEditorState::new();
        let mut theirs = Vec::new();
        other.reload_entries(tmp.path(), &mut theirs).unwrap();
        theirs[1].definition.scale = 0.5;
        other.store.save(tmp.path(), &mut theirs).unwrap();

        state.enter_edit(0, &entries);
        state.edit_buffer.as_mut().unwrap().scale = 2.0;
        let mut status = String::new();
        assert!(state.save_edit(&mut entries, Some(tmp.path()), &mut status));

        assert_eq!(status, "");
        assert_eq!(state.mode, ObjectsEditorMode::List);
        let saved = reload(tmp.path());
        assert_eq!(saved[0].definition.scale, 2.0);
        assert_eq!(saved[1].definition.scale, 0.5);
    }

    #[test]
    fn test_save_edit_invalid_definition_stays_in_edit_mode_without_writing() {
        let mut state = ObjectsEditorState::new();
        let (tmp, mut entries) = saved_campaign(&mut state);
        state.enter_edit(0, &entries);
        state.edit_buffer.as_mut().unwrap().glb_path = Some("../escape.glb".to_string());

        assert!(!state.save_edit(&mut entries, Some(tmp.path()), &mut String::new()));

        assert_eq!(state.mode, ObjectsEditorMode::Edit);
        assert!(state.edit_error.is_some());
        assert_eq!(reload(tmp.path()), entries);
    }

    #[test]
    fn test_save_edit_write_failure_keeps_form_open_and_entry_unchanged() {
        let mut state = ObjectsEditorState::new();
        let (tmp, mut entries) = saved_campaign(&mut state);
        let before = entries.clone();
        // The mesh file becomes unreadable after loading.
        std::fs::write(tmp.path().join(&entries[0].file_path), "not ron").unwrap();
        state.enter_edit(0, &entries);
        state.edit_buffer.as_mut().unwrap().scale = 2.0;

        assert!(!state.save_edit(&mut entries, Some(tmp.path()), &mut String::new()));

        assert_eq!(state.mode, ObjectsEditorMode::Edit);
        assert!(state.edit_error.is_some());
        assert_eq!(entries, before);
        assert_eq!(state.edit_buffer.as_ref().map(|b| b.scale), Some(2.0));
    }

    #[test]
    fn test_default_state_manages_object_meshes() {
        assert_eq!(ObjectsEditorState::default().store.kind(), MeshKind::Object);
        assert_eq!(ObjectsEditorState::new().store.kind(), MeshKind::Object);
    }
}
