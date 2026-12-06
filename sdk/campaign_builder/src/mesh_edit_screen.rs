// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The mesh edit sub-screen opened from the Items, Furniture and Landscape
//! editors: the shared definition panel beside the preview.
//!
//! The calling editor is not rendered while its sub-screen is open, so its
//! unsaved edit buffer stays as it was. The screen holds its own copy of the
//! mesh and writes it through the registry's
//! [`MeshStore`](crate::mesh_store::MeshStore) only on Save.

use crate::mesh_bounds::PlacementContext;
use crate::mesh_definition_editor::{
    validate_mesh_edit, MeshDefinitionEditorState, MeshPanelContext,
};
use crate::mesh_library::{mesh_users, DefinitionRefs, MeshRegistries, MeshUser};
use crate::mesh_preview::{MeshPreview, PreviewRequest};
use crate::mesh_store::MeshKind;
use crate::ui_helpers::{autocomplete_entity_selector_generic, AutocompleteSelectorConfig};
use antares::domain::visual::CreatureDefinition;
use eframe::egui;
use std::path::Path;

/// Narrowest width of the form column of a mesh edit screen.
const FORM_MIN_WIDTH: f32 = 380.0;

/// Narrowest preview column shown beside the form; below this they stack.
const PREVIEW_COLUMN_MIN_WIDTH: f32 = 260.0;

/// Range of the landscape preview placement scale.
const PLACEMENT_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.01..=100.0;

/// Which half of a mesh edit screen is being drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MeshPane {
    /// The editable fields.
    Form,
    /// The preview.
    Preview,
}

/// Draws a form beside its preview, or above it when the window is narrow,
/// leaving `footer_height` free below for messages and the action row.
///
/// `body` is called once per [`MeshPane`], so both halves can borrow the same
/// state.
pub(crate) fn show_mesh_panes(
    ui: &mut egui::Ui,
    id_salt: &str,
    footer_height: f32,
    mut body: impl FnMut(&mut egui::Ui, MeshPane),
) {
    let available = ui.available_size();
    let height = (available.y - footer_height).max(80.0);
    if available.x < FORM_MIN_WIDTH + PREVIEW_COLUMN_MIN_WIDTH {
        egui::ScrollArea::vertical()
            .id_salt(format!("{id_salt}_scroll"))
            .max_height(height)
            .show(ui, |ui| {
                body(ui, MeshPane::Form);
                ui.separator();
                body(ui, MeshPane::Preview);
            });
        return;
    }
    let form_width =
        (available.x * 0.55).clamp(FORM_MIN_WIDTH, available.x - PREVIEW_COLUMN_MIN_WIDTH);
    // The separator and the spacing on both sides of it.
    let separator_width = 1.0 + 2.0 * ui.spacing().item_spacing.x;
    let preview_width = (available.x - form_width - separator_width).max(0.0);
    ui.horizontal(|ui| {
        let columns = [
            (MeshPane::Form, form_width, format!("{id_salt}_scroll")),
            (
                MeshPane::Preview,
                preview_width,
                format!("{id_salt}_preview_scroll"),
            ),
        ];
        for (pane, width, salt) in columns {
            if pane == MeshPane::Preview {
                ui.separator();
            }
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(salt)
                        .max_height(height)
                        .auto_shrink([true, false])
                        .show(ui, |ui| ui.push_id(pane, |ui| body(ui, pane)));
                },
            );
        }
    });
}

/// The definition a sub-screen was opened from.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshCaller {
    /// Item, furniture or landscape.
    pub kind: MeshKind,
    /// ID of the definition.
    pub id: u32,
    /// Name of the definition, including unsaved edits.
    pub name: String,
    /// Placement data of the definition.
    pub placement: PlacementContext,
    /// Tint of the definition.
    pub tint: Option<[f32; 3]>,
}

impl MeshCaller {
    fn user(&self) -> MeshUser {
        MeshUser {
            kind: self.kind,
            id: self.id,
            name: self.name.clone(),
        }
    }
}

/// Campaign data a sub-screen reads and writes.
#[derive(Debug)]
pub struct MeshScreenEnv<'a> {
    /// Open campaign.
    pub campaign_dir: Option<&'a Path>,
    /// The mesh registries.
    pub registries: MeshRegistries<'a>,
    /// Definitions that may use meshes.
    pub definitions: DefinitionRefs<'a>,
    /// Object whose edit form is open in the Objects editor.
    pub object_being_edited: Option<u32>,
}

/// What the host should do after a frame of the sub-screen.
#[derive(Debug, Clone, PartialEq)]
pub enum MeshScreenOutcome {
    /// Keep showing the screen.
    Open,
    /// Close it without saving.
    Closed,
    /// The mesh was saved; close the screen and show this message.
    Saved(String),
    /// The author picked a registered mesh for a definition whose ID was
    /// missing. Assign it to the caller's edit buffer.
    Assigned(u32),
}

/// Result of [`MeshEditScreen::save`].
#[derive(Debug, Clone, PartialEq)]
pub enum MeshSaveResult {
    /// Written; the message describes what happened.
    Saved(String),
    /// The mesh is shared; saving again confirms.
    NeedsConfirmation,
    /// Not written; see [`MeshEditScreen::error`].
    Failed,
}

/// The mesh copy being edited.
#[derive(Debug, Clone)]
struct MeshTarget {
    /// Registry holding the entry.
    source: MeshKind,
    /// Campaign-relative path of its file.
    path: String,
    /// The edit buffer.
    definition: CreatureDefinition,
}

/// State of one open mesh sub-screen.
#[derive(Debug)]
pub struct MeshEditScreen {
    caller: MeshCaller,
    mesh_id: u32,
    /// `None` when the game could not use `mesh_id`.
    target: Option<MeshTarget>,
    panel: MeshDefinitionEditorState,
    preview: MeshPreview,
    confirm_shared: bool,
    error: Option<String>,
}

impl MeshEditScreen {
    /// Opens the screen for the mesh `mesh_id` of `caller`.
    pub fn open(caller: MeshCaller, mesh_id: u32, registries: &MeshRegistries<'_>) -> Self {
        let target = registries
            .resolve(caller.kind, mesh_id)
            .map(|(source, entry)| MeshTarget {
                source,
                path: entry.file_path.clone(),
                definition: entry.definition.clone(),
            });
        Self {
            caller,
            mesh_id,
            target,
            panel: MeshDefinitionEditorState::default(),
            preview: MeshPreview::default(),
            confirm_shared: false,
            error: None,
        }
    }

    /// The definition the screen was opened from.
    pub fn caller(&self) -> &MeshCaller {
        &self.caller
    }

    /// The mesh being edited, when the ID could be resolved.
    pub fn definition_mut(&mut self) -> Option<&mut CreatureDefinition> {
        self.target.as_mut().map(|t| &mut t.definition)
    }

    /// Placement data used for sizes and the preview.
    pub fn placement(&self) -> PlacementContext {
        self.caller.placement
    }

    /// Why the last Save failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Everything that uses the mesh file being edited.
    pub fn users(&self, env: &MeshScreenEnv<'_>) -> Vec<MeshUser> {
        let Some(target) = &self.target else {
            return Vec::new();
        };
        let caller = self.caller.user();
        let mut users = mesh_users(
            &env.registries,
            &env.definitions,
            &target.path,
            Some((&caller, self.mesh_id)),
        );
        // The object entry being edited is the mesh itself, not another user.
        users.retain(|u| (u.kind, u.id) != (MeshKind::Object, self.mesh_id));
        users
    }

    /// Validates the edit and writes it. A changed mesh with more than one user
    /// must be saved twice, so the author sees who else is affected.
    pub fn save(&mut self, env: &mut MeshScreenEnv<'_>) -> MeshSaveResult {
        let users = self.users(env);
        let mesh_id = self.mesh_id;
        let Some(target) = &self.target else {
            return MeshSaveResult::Failed;
        };
        let fail = |screen: &mut Self, reason: String| {
            screen.error = Some(format!("Mesh not saved: {reason}"));
            MeshSaveResult::Failed
        };
        let Some(dir) = env.campaign_dir else {
            return fail(self, "no campaign is open".to_string());
        };
        if target.source == MeshKind::Object && env.object_being_edited == Some(mesh_id) {
            return fail(
                self,
                "it is being edited on the Objects tab; save or cancel there first".to_string(),
            );
        }
        if let Err(error) = validate_mesh_edit(&target.definition, Some(dir)) {
            return fail(self, error.to_string());
        }
        let Some(registry) = env.registries.registry_mut(target.source) else {
            return fail(self, "its registry is not available".to_string());
        };
        let Some(mut edited) = registry.entries.iter().find(|e| e.id == mesh_id).cloned() else {
            return fail(self, format!("mesh {mesh_id} is no longer registered"));
        };
        let changed = edited.definition != target.definition;
        if changed && users.len() > 1 && !self.confirm_shared {
            self.confirm_shared = true;
            self.error = None;
            return MeshSaveResult::NeedsConfirmation;
        }
        edited.definition = target.definition.clone();
        match registry.store.save_edit(dir, registry.entries, edited) {
            Ok(report) => {
                let mut message = format!("Saved mesh {mesh_id}");
                for problem in report.problems() {
                    message.push_str("; ");
                    message.push_str(&problem);
                }
                MeshSaveResult::Saved(message)
            }
            Err(error) => fail(self, error.to_string()),
        }
    }

    /// Renders the screen.
    pub fn show(&mut self, ui: &mut egui::Ui, env: &mut MeshScreenEnv<'_>) -> MeshScreenOutcome {
        ui.heading(format!(
            "Mesh {} of {:?} '{}'",
            self.mesh_id, self.caller.kind, self.caller.name
        ));
        ui.separator();
        if self.target.is_none() {
            return self.show_missing(ui, env);
        }

        let users = self.users(env);
        let shared_warning = self.confirm_shared && users.len() > 1;
        let footer = 44.0
            + if self.error.is_some() { 44.0 } else { 0.0 }
            + if shared_warning { 110.0 } else { 0.0 };
        self.show_body(ui, env, footer);

        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if shared_warning {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "⚠ This mesh is shared. Press Save again to change all of these:",
            );
            egui::ScrollArea::vertical()
                .id_salt("mesh_edit_screen_users_scroll")
                .max_height(70.0)
                .show(ui, |ui| {
                    for (index, user) in users.iter().enumerate() {
                        ui.push_id(index, |ui| ui.label(user.label()));
                    }
                });
        }
        ui.separator();

        // SDK Rule 16: edit screens end with Back / Save / Cancel.
        let mut outcome = MeshScreenOutcome::Open;
        ui.horizontal_wrapped(|ui| {
            if ui.button("⬅ Back").clicked() {
                outcome = MeshScreenOutcome::Closed;
                ui.ctx().request_repaint();
            }
            let label = if shared_warning {
                "💾 Save shared mesh"
            } else {
                "💾 Save"
            };
            if ui.button(label).clicked() {
                if let MeshSaveResult::Saved(message) = self.save(env) {
                    outcome = MeshScreenOutcome::Saved(message);
                }
                ui.ctx().request_repaint();
            }
            if ui.button("✕ Cancel").clicked() {
                outcome = MeshScreenOutcome::Closed;
                ui.ctx().request_repaint();
            }
        });
        outcome
    }

    fn show_body(&mut self, ui: &mut egui::Ui, env: &MeshScreenEnv<'_>, footer: f32) {
        let Some(target) = self.target.as_mut() else {
            return;
        };
        // Registry entries sharing the file, as the panel lists them.
        let sharing: Vec<(u32, String)> = env
            .registries
            .registry(target.source)
            .map(|registry| {
                registry
                    .entries
                    .iter()
                    .filter(|e| e.file_path == target.path)
                    .map(|e| (e.id, e.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let campaign_dir = env.campaign_dir;
        let kind = self.caller.kind;
        let tint = self.caller.tint;
        let placement = &mut self.caller.placement;
        let panel = &mut self.panel;
        let preview = &mut self.preview;
        show_mesh_panes(ui, "mesh_edit_screen", footer, |ui, pane| match pane {
            MeshPane::Form => {
                ui.label(
                    egui::RichText::new(format!("{:?} registry — {}", target.source, target.path))
                        .weak(),
                );
                show_placement_controls(ui, kind, placement);
                let context = MeshPanelContext {
                    campaign_dir,
                    kind,
                    placement: *placement,
                    users: &sharing,
                };
                panel.show(ui, &mut target.definition, &context);
            }
            MeshPane::Preview => preview.show(
                ui,
                &PreviewRequest {
                    campaign_dir,
                    kind,
                    definition: &target.definition,
                    placement: *placement,
                    context_tint: tint,
                },
            ),
        });
    }

    /// The error and registered-mesh selector for an unusable mesh ID.
    fn show_missing(
        &mut self,
        ui: &mut egui::Ui,
        env: &mut MeshScreenEnv<'_>,
    ) -> MeshScreenOutcome {
        let kind = self.caller.kind;
        let registry = if kind == MeshKind::Item {
            "item mesh registry"
        } else if kind == MeshKind::Landscape {
            "landscape mesh registry"
        } else {
            "object, landscape or furniture mesh registry"
        };
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!(
                "Mesh {} is not in the {registry}, or its file could not be read.",
                self.mesh_id
            ),
        );

        let candidates = env.registries.candidates(kind);
        let mut picked = None;
        if candidates.is_empty() {
            ui.label("No meshes are registered. Import one first.");
        } else {
            let labels: Vec<String> = candidates
                .iter()
                .map(|(id, name)| format!("{id} — {name}"))
                .collect();
            autocomplete_entity_selector_generic(
                ui,
                &AutocompleteSelectorConfig {
                    id_salt: "mesh_edit_screen_missing",
                    buffer_tag: "mesh",
                    label: "Registered mesh:",
                    placeholder: "Type an ID or name",
                    max_width: Some(320.0),
                },
                labels.clone(),
                String::new(),
                false,
                |text| {
                    picked = labels
                        .iter()
                        .position(|label| label == text)
                        .map(|index| candidates[index].0);
                    picked.is_some()
                },
                || {},
            );
        }
        ui.separator();

        let mut outcome = MeshScreenOutcome::Open;
        ui.horizontal_wrapped(|ui| {
            if ui.button("⬅ Back").clicked() {
                outcome = MeshScreenOutcome::Closed;
                ui.ctx().request_repaint();
            }
        });
        if let Some(id) = picked {
            outcome = MeshScreenOutcome::Assigned(id);
            ui.ctx().request_repaint();
        }
        outcome
    }
}

/// Preview-only placement settings that are not part of any file.
fn show_placement_controls(ui: &mut egui::Ui, kind: MeshKind, placement: &mut PlacementContext) {
    match kind {
        MeshKind::Landscape => {
            ui.horizontal_wrapped(|ui| {
                let mut custom = placement.landscape_placement_scale.is_some();
                if ui
                    .checkbox(&mut custom, "Preview placement scale")
                    .changed()
                {
                    placement.landscape_placement_scale =
                        custom.then_some(placement.landscape_default_scale);
                    ui.ctx().request_repaint();
                }
                match placement.landscape_placement_scale.as_mut() {
                    Some(scale) => {
                        ui.add(
                            egui::DragValue::new(scale)
                                .speed(0.01)
                                .range(PLACEMENT_SCALE_RANGE),
                        );
                    }
                    None => {
                        ui.label(format!(
                            "definition default {}",
                            placement.landscape_default_scale
                        ));
                    }
                }
            });
        }
        MeshKind::Furniture => {
            ui.label(format!(
                "Furniture definition scale {} multiplies the mesh scale.",
                placement.furniture_scale
            ));
        }
        MeshKind::Item => {
            if ui
                .checkbox(&mut placement.item_on_vegetation, "On a vegetated tile")
                .changed()
            {
                ui.ctx().request_repaint();
            }
        }
        MeshKind::Creature | MeshKind::Object => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::furniture_editor::FurnitureEditorState;
    use crate::mesh_bounds::{fit_scale, inline_bounds, placement_profile, FIT_TILE_TARGET};
    use crate::mesh_library::{MeshCollection, MeshLibrary};
    use crate::mesh_store::{MeshEntry, MeshStore};
    use antares::domain::visual::{MeshDefinition, MeshTransform};
    use antares::domain::FurnitureDefinition;
    use antares::game::systems::furniture_rendering::imported_furniture_scale;
    use tempfile::TempDir;

    fn wide_mesh(id: u32) -> MeshEntry {
        MeshEntry {
            id,
            name: format!("Mesh {id}"),
            file_path: format!("assets/meshes/mesh_{id}.ron"),
            definition: CreatureDefinition {
                id,
                name: format!("Mesh {id}"),
                meshes: vec![MeshDefinition {
                    name: None,
                    vertices: vec![[-2.0, 0.0, -1.0], [2.0, 0.0, -1.0], [0.0, 1.0, 1.0]],
                    indices: vec![0, 1, 2],
                    normals: None,
                    uvs: None,
                    color: [1.0; 4],
                    lod_levels: None,
                    lod_distances: None,
                    material: None,
                    texture_path: None,
                }],
                mesh_transforms: vec![MeshTransform::identity()],
                ..CreatureDefinition::default()
            },
        }
    }

    struct Campaign {
        dir: TempDir,
        library: MeshLibrary,
        objects: MeshCollection,
        furniture: Vec<FurnitureDefinition>,
    }

    impl Campaign {
        /// A temporary campaign with one mesh in each registry.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut library = MeshLibrary::default();
            let mut objects = MeshCollection::new(MeshKind::Object);
            let [item, furniture, landscape] = library.collections_mut();
            for (collection, id) in [
                (item, 9001),
                (furniture, 10001),
                (landscape, 11001),
                (&mut objects, 12001),
            ] {
                collection.entries = vec![wide_mesh(id)];
                let report = collection.save(dir.path()).unwrap().unwrap();
                assert!(report.errors.is_empty());
            }
            Self {
                dir,
                library,
                objects,
                furniture: Vec::new(),
            }
        }

        fn add_furniture(&mut self, id: u32, mesh_id: u32, scale: f32) {
            self.furniture.push(FurnitureDefinition {
                id,
                mesh_id: Some(mesh_id),
                scale,
                ..FurnitureEditorState::default_furniture()
            });
        }

        fn run<R>(&mut self, run: impl FnOnce(&mut MeshScreenEnv<'_>) -> R) -> R {
            run(&mut MeshScreenEnv {
                campaign_dir: Some(self.dir.path()),
                registries: MeshRegistries {
                    item: (&mut self.library.item).into(),
                    furniture: (&mut self.library.furniture).into(),
                    landscape: (&mut self.library.landscape).into(),
                    object: (&mut self.objects).into(),
                },
                definitions: DefinitionRefs {
                    furniture: &self.furniture,
                    ..DefinitionRefs::default()
                },
                object_being_edited: None,
            })
        }

        fn on_disk(&self, kind: MeshKind) -> CreatureDefinition {
            let (entries, _) = MeshStore::new(kind).load(self.dir.path()).unwrap();
            entries[0].definition.clone()
        }
    }

    fn caller(kind: MeshKind, placement: PlacementContext) -> MeshCaller {
        MeshCaller {
            kind,
            id: 1,
            name: "Caller".to_string(),
            placement,
            tint: None,
        }
    }

    fn open(campaign: &mut Campaign, kind: MeshKind, mesh_id: u32) -> MeshEditScreen {
        campaign.run(|env| {
            MeshEditScreen::open(
                caller(kind, PlacementContext::default()),
                mesh_id,
                &env.registries,
            )
        })
    }

    #[test]
    fn test_edit_and_save_each_kind_persists() {
        for (caller_kind, source, mesh_id) in [
            (MeshKind::Item, MeshKind::Item, 9001),
            (MeshKind::Furniture, MeshKind::Furniture, 10001),
            (MeshKind::Landscape, MeshKind::Landscape, 11001),
            (MeshKind::Furniture, MeshKind::Object, 12001),
        ] {
            let mut campaign = Campaign::new();
            let mut screen = open(&mut campaign, caller_kind, mesh_id);
            screen.definition_mut().expect("resolved").scale = 0.25;

            let result = campaign.run(|env| screen.save(env));

            assert!(matches!(result, MeshSaveResult::Saved(_)), "{result:?}");
            assert_eq!(campaign.on_disk(source).scale, 0.25, "{source:?}");
        }
    }

    #[test]
    fn test_furniture_fit_accounts_for_definition_scale() {
        let mut campaign = Campaign::new();
        let placement = PlacementContext {
            furniture_scale: 2.0,
            ..PlacementContext::default()
        };
        let mut screen = campaign.run(|env| {
            MeshEditScreen::open(
                caller(MeshKind::Furniture, placement),
                10001,
                &env.registries,
            )
        });
        let placement = screen.placement();
        let definition = screen.definition_mut().unwrap();
        let bounds = inline_bounds(definition).unwrap();
        let profile = placement_profile(MeshKind::Furniture, definition, &placement);
        definition.scale = fit_scale(&bounds, profile.context_multiplier, FIT_TILE_TARGET).unwrap();

        // The footprint the game spawns is the target.
        let spawned = imported_furniture_scale(2.0, definition);
        assert!((4.0 * spawned - FIT_TILE_TARGET).abs() < 1e-5, "{spawned}");
    }

    #[test]
    fn test_shared_mesh_needs_a_second_save() {
        let mut campaign = Campaign::new();
        campaign.add_furniture(2, 10001, 1.0);
        let mut screen = open(&mut campaign, MeshKind::Furniture, 10001);
        screen.definition_mut().unwrap().scale = 0.5;

        let first = campaign.run(|env| screen.save(env));
        assert_eq!(first, MeshSaveResult::NeedsConfirmation);
        assert_eq!(campaign.on_disk(MeshKind::Furniture).scale, 1.0);
        let ids: Vec<u32> = campaign.run(|env| screen.users(env).iter().map(|u| u.id).collect());
        assert_eq!(ids, [2, 1]);

        let second = campaign.run(|env| screen.save(env));
        assert!(matches!(second, MeshSaveResult::Saved(_)));
        assert_eq!(campaign.on_disk(MeshKind::Furniture).scale, 0.5);
    }

    #[test]
    fn test_object_open_in_the_objects_tab_is_not_overwritten() {
        let mut campaign = Campaign::new();
        let mut screen = open(&mut campaign, MeshKind::Furniture, 12001);
        screen.definition_mut().unwrap().scale = 0.5;

        let result = campaign.run(|env| {
            env.object_being_edited = Some(12001);
            screen.save(env)
        });

        assert_eq!(result, MeshSaveResult::Failed);
        assert!(screen.error().unwrap().contains("Objects tab"));
        assert_eq!(campaign.on_disk(MeshKind::Object).scale, 1.0);
    }

    #[test]
    fn test_screen_keeps_the_action_row_on_screen() {
        // Wide enough for two columns, then narrow enough to stack them.
        for size in [egui::vec2(1100.0, 720.0), egui::vec2(560.0, 600.0)] {
            let mut campaign = Campaign::new();
            campaign.add_furniture(2, 10001, 1.0);
            let mut screen = open(&mut campaign, MeshKind::Furniture, 10001);
            screen.definition_mut().unwrap().scale = 0.5;
            // Show the shared-mesh warning, the tallest footer.
            campaign.run(|env| screen.save(env));
            let ctx = egui::Context::default();
            let mut used = egui::Rect::NOTHING;
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        campaign.run(|env| screen.show(ui, env));
                        used = ui.min_rect();
                    });
                });
            }

            assert!(used.max.y <= size.y, "{used:?} exceeds {size:?}");
            assert!(used.max.x <= size.x, "{used:?} exceeds {size:?}");
        }
    }

    #[test]
    fn test_missing_mesh_id_shows_the_selector() {
        let mut campaign = Campaign::new();
        let mut screen = open(&mut campaign, MeshKind::Item, 4242);
        assert!(screen.definition_mut().is_none());

        let mut outcome = None;
        egui::__run_test_ui(|ui| {
            campaign.run(|env| outcome = Some(screen.show(ui, env)));
        });

        assert_eq!(outcome, Some(MeshScreenOutcome::Open));
    }
}
