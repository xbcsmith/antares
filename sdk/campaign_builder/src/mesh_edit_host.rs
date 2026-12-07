// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Connects the item, furniture and landscape mesh registries to the
//! application: the campaign lifecycle and the mesh edit sub-screen.

use crate::editor_state::{CampaignData, EditorRegistry};
use crate::logging::category;
use crate::mesh_edit_screen::{MeshEditScreen, MeshScreenEnv, MeshScreenOutcome};
use crate::mesh_library::{DefinitionRefs, MeshRegistries, Registry};
use crate::mesh_store::{MeshEntry, MeshKind};
use crate::CampaignBuilderApp;
use eframe::egui;
use std::path::Path;

/// Borrows everything a mesh sub-screen needs.
fn screen_env<'a>(
    data: &'a mut CampaignData,
    objects: &'a mut crate::objects_editor::ObjectsEditorState,
    creatures: &'a [MeshEntry],
    campaign_dir: Option<&'a Path>,
) -> MeshScreenEnv<'a> {
    let object_being_edited = objects.editing_id(&data.objects);
    MeshScreenEnv {
        campaign_dir,
        registries: MeshRegistries {
            item: (&mut data.mesh_library.item).into(),
            furniture: (&mut data.mesh_library.furniture).into(),
            landscape: (&mut data.mesh_library.landscape).into(),
            object: Registry {
                store: &mut objects.store,
                entries: &mut data.objects,
            },
        },
        definitions: DefinitionRefs {
            items: &data.items,
            furniture: &data.furniture_definitions,
            landscape: &data.landscape_definitions,
            creatures,
        },
        object_being_edited,
    }
}

/// The sub-screen slot of the editor for `kind`.
fn screen_slot(
    editors: &mut EditorRegistry,
    kind: MeshKind,
) -> Option<&mut Option<MeshEditScreen>> {
    match kind {
        MeshKind::Item => Some(&mut editors.item_mesh_screen),
        MeshKind::Furniture => Some(&mut editors.furniture_mesh_screen),
        MeshKind::Landscape => Some(&mut editors.landscape_mesh_screen),
        MeshKind::Creature | MeshKind::Object => None,
    }
}

impl CampaignBuilderApp {
    /// Forgets the mesh registries and closes any sub-screen. Call before a
    /// campaign is created or opened.
    pub(crate) fn reset_mesh_library(&mut self) {
        for collection in self.campaign_data.mesh_library.collections_mut() {
            collection.reset();
        }
        self.editor_registry.item_mesh_screen = None;
        self.editor_registry.furniture_mesh_screen = None;
        self.editor_registry.landscape_mesh_screen = None;
    }

    /// Loads the item, furniture and landscape mesh registries of the open
    /// campaign. Missing registries are valid; problems are logged.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.load_mesh_library();
    /// ```
    pub fn load_mesh_library(&mut self) {
        let Some(dir) = self.campaign_dir.clone() else {
            return;
        };
        for collection in self.campaign_data.mesh_library.collections_mut() {
            let kind = collection.store.kind();
            match collection.load(&dir) {
                Ok(report) => {
                    for warning in &report.warnings {
                        self.logger.warn(category::FILE_IO, warning);
                    }
                    self.logger.debug(
                        category::FILE_IO,
                        &format!("Loaded {} {kind:?} mesh(es)", collection.entries.len()),
                    );
                }
                Err(error) => self.logger.warn(category::FILE_IO, &error.to_string()),
            }
        }
    }

    /// Saves the item, furniture and landscape mesh registries, writing only
    /// what differs from disk. Returns warnings and failures.
    pub(crate) fn save_mesh_library(&mut self) -> Vec<String> {
        let Some(dir) = self.campaign_dir.clone() else {
            return Vec::new();
        };
        let mut notes = Vec::new();
        for collection in self.campaign_data.mesh_library.collections_mut() {
            let kind = collection.store.kind();
            let problems = match collection.save(&dir) {
                None => continue,
                Some(Ok(report)) => report.problems(),
                Some(Err(error)) => vec![error.to_string()],
            };
            for problem in problems {
                let note = format!("{kind:?} meshes: {problem}");
                self.logger.warn(category::FILE_IO, &note);
                notes.push(note);
            }
        }
        notes
    }

    /// Adopts mesh changes made on disk, for example by the importer.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use campaign_builder::CampaignBuilderApp;
    ///
    /// let mut app = CampaignBuilderApp::default();
    /// app.refresh_mesh_library();
    /// ```
    pub fn refresh_mesh_library(&mut self) {
        let Some(dir) = self.campaign_dir.clone() else {
            return;
        };
        let mut problems = Vec::new();
        for collection in self.campaign_data.mesh_library.collections_mut() {
            let kind = collection.store.kind();
            match collection.refresh(&dir) {
                Ok(report) => problems.extend(
                    report
                        .problems()
                        .into_iter()
                        .map(|p| format!("{kind:?} meshes: {p}")),
                ),
                Err(error) => problems.push(format!("{kind:?} meshes: {error}")),
            }
        }
        for problem in &problems {
            self.logger.warn(category::FILE_IO, problem);
        }
        if !problems.is_empty() {
            self.ui_state.status_message = problems.join("; ");
        }
    }

    /// Adopts object mesh changes without disturbing an open object edit form.
    fn refresh_objects_for_meshes(&mut self) {
        let Some(dir) = self.campaign_dir.clone() else {
            return;
        };
        let state = &mut self.editor_registry.objects_editor_state;
        if state.editing_id(&self.campaign_data.objects).is_some() {
            return;
        }
        match state.store.refresh(&dir, &mut self.campaign_data.objects) {
            Ok(report) => {
                if !report.adopted.is_empty() {
                    state.reset_selection();
                }
            }
            Err(error) => self.logger.warn(category::FILE_IO, &error.to_string()),
        }
    }

    /// Creature entries with their file paths, for listing shared files.
    fn creature_mesh_entries(&self) -> Vec<MeshEntry> {
        self.editor_registry
            .creatures_editor_state
            .mesh_store
            .entries_for(&self.campaign_data.creatures)
    }

    /// Opens a mesh sub-screen if the editor for `kind` asked for one.
    pub(crate) fn open_requested_mesh_screen(&mut self, kind: MeshKind) {
        let editors = &mut self.editor_registry;
        let caller = match kind {
            MeshKind::Item => std::mem::take(&mut editors.items_editor_state.mesh_edit_requested)
                .then(|| editors.items_editor_state.mesh_caller()),
            MeshKind::Furniture => {
                std::mem::take(&mut editors.furniture_editor_state.mesh_edit_requested)
                    .then(|| editors.furniture_editor_state.mesh_caller())
            }
            MeshKind::Landscape => {
                std::mem::take(&mut editors.landscape_editor_state.mesh_edit_requested)
                    .then(|| editors.landscape_editor_state.mesh_caller())
            }
            MeshKind::Creature | MeshKind::Object => None,
        };
        let Some((caller, mesh_id)) = caller.flatten() else {
            return;
        };
        if self.campaign_dir.is_none() {
            self.ui_state.status_message = "Open a campaign to edit its meshes".to_string();
            return;
        }
        // Start from what is on disk, so the edit is never based on stale data.
        self.refresh_mesh_library();
        self.refresh_objects_for_meshes();
        let creatures = self.creature_mesh_entries();
        let env = screen_env(
            &mut self.campaign_data,
            &mut self.editor_registry.objects_editor_state,
            &creatures,
            self.campaign_dir.as_deref(),
        );
        let screen = MeshEditScreen::open(caller, mesh_id, &env.registries);
        if let Some(slot) = screen_slot(&mut self.editor_registry, kind) {
            *slot = Some(screen);
        }
    }

    /// Renders the mesh sub-screen of the editor for `kind`, if one is open.
    /// The editor itself must not be rendered when this returns `true`.
    pub(crate) fn show_mesh_screen(&mut self, ui: &mut egui::Ui, kind: MeshKind) -> bool {
        let Some(mut screen) = screen_slot(&mut self.editor_registry, kind).and_then(Option::take)
        else {
            return false;
        };
        let creatures = self.creature_mesh_entries();
        let mut env = screen_env(
            &mut self.campaign_data,
            &mut self.editor_registry.objects_editor_state,
            &creatures,
            self.campaign_dir.as_deref(),
        );
        let outcome = screen.show(ui, &mut env);
        let mut assigned = None;
        let reopened = match outcome {
            MeshScreenOutcome::Open => Some(screen),
            MeshScreenOutcome::Closed => None,
            MeshScreenOutcome::Assigned(mesh_id) => {
                assigned = Some(mesh_id);
                let mut caller = screen.caller().clone();
                caller.placement = screen.placement();
                Some(MeshEditScreen::open(caller, mesh_id, &env.registries))
            }
            MeshScreenOutcome::Saved(message) => {
                self.ui_state.status_message = message;
                // Other registries may share the written file.
                self.refresh_mesh_library();
                self.refresh_objects_for_meshes();
                self.editor_registry
                    .maps_editor_state
                    .invalidate_mesh_cache();
                self.editor_registry
                    .landscape_editor_state
                    .invalidate_mesh_cache();
                None
            }
        };
        if let Some(mesh_id) = assigned {
            match kind {
                MeshKind::Item => self.editor_registry.items_editor_state.assign_mesh(mesh_id),
                MeshKind::Furniture => self
                    .editor_registry
                    .furniture_editor_state
                    .assign_mesh(mesh_id),
                MeshKind::Landscape => self
                    .editor_registry
                    .landscape_editor_state
                    .assign_mesh(mesh_id),
                MeshKind::Creature | MeshKind::Object => {}
            }
        }
        if let Some(slot) = screen_slot(&mut self.editor_registry, kind) {
            *slot = reopened;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_edit_screen::MeshSaveResult;
    use crate::mesh_store::MeshStore;
    use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
    use std::fs;
    use std::path::PathBuf;

    const ALL_KINDS: [MeshKind; 5] = [
        MeshKind::Creature,
        MeshKind::Item,
        MeshKind::Furniture,
        MeshKind::Landscape,
        MeshKind::Object,
    ];

    fn app_for(dir: &Path) -> CampaignBuilderApp {
        CampaignBuilderApp {
            campaign_dir: Some(dir.to_path_buf()),
            ..CampaignBuilderApp::default()
        }
    }

    fn triangle() -> CreatureDefinition {
        CreatureDefinition {
            name: "Sword".to_string(),
            meshes: vec![MeshDefinition {
                name: None,
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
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
        }
    }

    fn write_item_mesh(dir: &Path) {
        let mut entries = vec![MeshEntry {
            id: 9001,
            name: "Sword".to_string(),
            file_path: "assets/items/sword.ron".to_string(),
            definition: triangle(),
        }];
        MeshStore::new(MeshKind::Item)
            .save(dir, &mut entries)
            .unwrap();
    }

    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    #[test]
    fn test_second_campaign_shows_no_meshes_from_the_first() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        write_item_mesh(first.path());
        let mut app = app_for(first.path());
        app.load_mesh_library();
        assert_eq!(app.campaign_data.mesh_library.item.entries.len(), 1);

        app.campaign_dir = Some(second.path().to_path_buf());
        app.reset_mesh_library();
        app.load_mesh_library();

        assert!(app.campaign_data.mesh_library.item.entries.is_empty());
        app.do_new_campaign();
        assert!(!app.campaign_data.mesh_library.item.loaded_from_file);
    }

    #[test]
    fn test_saving_campaign_without_mesh_registries_creates_none() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_for(dir.path());
        app.campaign_path = Some(dir.path().join("campaign.ron"));
        app.load_mesh_library();

        app.do_save_campaign().unwrap();

        for kind in [MeshKind::Item, MeshKind::Furniture, MeshKind::Landscape] {
            assert!(!dir.path().join(kind.default_registry_path()).exists());
        }
    }

    #[test]
    fn test_sub_screen_keeps_the_callers_unsaved_edits() {
        let dir = tempfile::tempdir().unwrap();
        write_item_mesh(dir.path());
        let mut app = app_for(dir.path());
        app.load_mesh_library();
        let items = &mut app.editor_registry.items_editor_state;
        items.edit_buffer.name = "Unsaved Sword".to_string();
        items.assign_mesh(9001);
        items.mesh_edit_requested = true;
        let before = items.edit_buffer.clone();

        app.open_requested_mesh_screen(MeshKind::Item);
        let mut shown = false;
        egui::__run_test_ui(|ui| shown = app.show_mesh_screen(ui, MeshKind::Item));

        assert!(shown);
        assert!(app.editor_registry.item_mesh_screen.is_some());
        assert_eq!(app.editor_registry.items_editor_state.edit_buffer, before);
    }

    #[test]
    fn test_every_registry_entry_of_the_test_campaign_can_be_edited_and_saved() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/test_campaign");
        for part in ["data", "assets"] {
            copy_tree(&fixture.join(part), &dir.path().join(part));
        }

        // One registry at a time, because registries share some files.
        for kind in ALL_KINDS {
            let mut store = MeshStore::new(kind);
            let (mut entries, report) = store.load(dir.path()).unwrap();
            assert!(
                report.warnings.is_empty(),
                "{kind:?}: {:?}",
                report.warnings
            );
            assert!(!entries.is_empty(), "{kind:?}");
            for entry in &mut entries {
                entry.definition.scale = 0.625;
            }

            let saved = store.save(dir.path(), &mut entries).unwrap();

            assert!(saved.errors.is_empty(), "{kind:?}: {:?}", saved.errors);
            let (reloaded, _) = MeshStore::new(kind).load(dir.path()).unwrap();
            assert_eq!(reloaded.len(), entries.len(), "{kind:?}");
            assert!(
                reloaded.iter().all(|e| e.definition.scale == 0.625),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn test_sub_screen_saves_through_the_application() {
        let dir = tempfile::tempdir().unwrap();
        write_item_mesh(dir.path());
        let mut app = app_for(dir.path());
        app.load_mesh_library();
        let items = &mut app.editor_registry.items_editor_state;
        items.assign_mesh(9001);
        items.mesh_edit_requested = true;
        app.open_requested_mesh_screen(MeshKind::Item);
        let mut screen = app.editor_registry.item_mesh_screen.take().unwrap();
        screen.definition_mut().unwrap().name = "Long Sword".to_string();

        let result = {
            let creatures = app.creature_mesh_entries();
            let mut env = screen_env(
                &mut app.campaign_data,
                &mut app.editor_registry.objects_editor_state,
                &creatures,
                app.campaign_dir.as_deref(),
            );
            screen.save(&mut env)
        };

        assert!(matches!(result, MeshSaveResult::Saved(_)), "{result:?}");
        let (saved, _) = MeshStore::new(MeshKind::Item).load(dir.path()).unwrap();
        assert_eq!(saved[0].definition.name, "Long Sword");
    }
}
