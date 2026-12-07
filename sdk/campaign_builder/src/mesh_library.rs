// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The item, furniture and landscape mesh registries of the open campaign, and
//! the rules that connect game definitions to registry entries.
//!
//! Creature and object meshes keep their own stores in the Creatures and
//! Objects editors; [`MeshRegistries`] borrows them next to this library so a
//! mesh ID can be resolved the way the game resolves it:
//!
//! | Definition | Registries searched, first match wins |
//! | --- | --- |
//! | Item | item |
//! | Furniture, landscape | object, landscape, furniture |
//!
//! A landscape definition must also be listed in the landscape registry, or the
//! game refuses to load the campaign.

use crate::mesh_store::{LoadReport, MeshEntry, MeshKind, MeshStore, MeshStoreError, SaveReport};
use antares::domain::items::types::Item;
use antares::domain::{FurnitureDefinition, LandscapeDefinition};
use std::collections::BTreeMap;
use std::path::Path;

/// One mesh registry with its entries.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_library::MeshCollection;
/// use campaign_builder::mesh_store::MeshKind;
///
/// let collection = MeshCollection::new(MeshKind::Item);
/// assert!(collection.entries.is_empty());
/// assert!(!collection.loaded_from_file);
/// ```
#[derive(Debug)]
pub struct MeshCollection {
    /// Tracks what is on disk so external changes are never overwritten.
    pub store: MeshStore,
    /// The registered meshes.
    pub entries: Vec<MeshEntry>,
    /// Whether the registry was read from disk. Guards campaign saves so an
    /// empty list never replaces a registry that failed to load.
    pub loaded_from_file: bool,
}

impl MeshCollection {
    /// Creates an empty collection for `kind`.
    pub fn new(kind: MeshKind) -> Self {
        Self {
            store: MeshStore::new(kind),
            entries: Vec::new(),
            loaded_from_file: false,
        }
    }

    /// Forgets everything. Call when a campaign is closed or replaced.
    pub fn reset(&mut self) {
        *self = Self::new(self.store.kind());
    }

    /// Replaces the contents with the registry on disk. A missing registry is
    /// valid and leaves the collection empty.
    ///
    /// # Errors
    ///
    /// Returns [`MeshStoreError`] when the registry cannot be parsed; the
    /// collection is then empty.
    pub fn load(&mut self, campaign_dir: &Path) -> Result<LoadReport, MeshStoreError> {
        self.reset();
        let (entries, report) = self.store.load(campaign_dir)?;
        self.entries = entries;
        self.loaded_from_file = report.registry_found;
        Ok(report)
    }

    /// Adopts changes made on disk, for example by the importer.
    ///
    /// # Errors
    ///
    /// As for [`MeshStore::refresh`].
    pub fn refresh(&mut self, campaign_dir: &Path) -> Result<SaveReport, MeshStoreError> {
        let report = self.store.refresh(campaign_dir, &mut self.entries)?;
        if campaign_dir.join(self.store.registry_path()).exists() {
            self.loaded_from_file = true;
        }
        Ok(report)
    }

    /// Saves the collection. Returns `None`, touching nothing, when there is
    /// neither a loaded registry nor any entry to write.
    pub fn save(&mut self, campaign_dir: &Path) -> Option<Result<SaveReport, MeshStoreError>> {
        if !self.loaded_from_file && self.entries.is_empty() {
            return None;
        }
        Some(self.store.save(campaign_dir, &mut self.entries))
    }
}

/// The registries owned by no single editor.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_library::MeshLibrary;
/// use campaign_builder::mesh_store::MeshKind;
///
/// assert_eq!(MeshLibrary::default().furniture.store.kind(), MeshKind::Furniture);
/// ```
#[derive(Debug)]
pub struct MeshLibrary {
    /// `data/item_mesh_registry.ron`.
    pub item: MeshCollection,
    /// `data/furniture_mesh_registry.ron`.
    pub furniture: MeshCollection,
    /// `data/landscape_mesh_registry.ron`.
    pub landscape: MeshCollection,
}

impl Default for MeshLibrary {
    fn default() -> Self {
        Self {
            item: MeshCollection::new(MeshKind::Item),
            furniture: MeshCollection::new(MeshKind::Furniture),
            landscape: MeshCollection::new(MeshKind::Landscape),
        }
    }
}

impl MeshLibrary {
    /// The three collections, for lifecycle operations.
    pub fn collections_mut(&mut self) -> [&mut MeshCollection; 3] {
        [&mut self.item, &mut self.furniture, &mut self.landscape]
    }
}

/// A borrowed registry: its store and entries.
#[derive(Debug)]
pub struct Registry<'a> {
    /// Store of the registry.
    pub store: &'a mut MeshStore,
    /// Entries of the registry.
    pub entries: &'a mut Vec<MeshEntry>,
}

impl<'a> From<&'a mut MeshCollection> for Registry<'a> {
    fn from(collection: &'a mut MeshCollection) -> Self {
        Self {
            store: &mut collection.store,
            entries: &mut collection.entries,
        }
    }
}

/// Every registry a definition's mesh ID can resolve to.
#[derive(Debug)]
pub struct MeshRegistries<'a> {
    /// Item meshes.
    pub item: Registry<'a>,
    /// Furniture meshes.
    pub furniture: Registry<'a>,
    /// Landscape meshes.
    pub landscape: Registry<'a>,
    /// Object meshes.
    pub object: Registry<'a>,
}

/// Registries the game searches, in order, for a definition of `kind`.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_library::search_order;
/// use campaign_builder::mesh_store::MeshKind;
///
/// assert_eq!(search_order(MeshKind::Furniture)[0], MeshKind::Object);
/// assert_eq!(search_order(MeshKind::Item), [MeshKind::Item]);
/// ```
pub fn search_order(kind: MeshKind) -> &'static [MeshKind] {
    match kind {
        MeshKind::Item => &[MeshKind::Item],
        MeshKind::Furniture | MeshKind::Landscape => {
            &[MeshKind::Object, MeshKind::Landscape, MeshKind::Furniture]
        }
        MeshKind::Object => &[MeshKind::Object],
        MeshKind::Creature => &[],
    }
}

impl<'a> MeshRegistries<'a> {
    /// The registry of `source`; `None` for creatures, which are not held here.
    pub fn registry(&self, source: MeshKind) -> Option<&Registry<'a>> {
        match source {
            MeshKind::Item => Some(&self.item),
            MeshKind::Furniture => Some(&self.furniture),
            MeshKind::Landscape => Some(&self.landscape),
            MeshKind::Object => Some(&self.object),
            MeshKind::Creature => None,
        }
    }

    /// Mutable access to the registry of `source`.
    pub fn registry_mut(&mut self, source: MeshKind) -> Option<&mut Registry<'a>> {
        match source {
            MeshKind::Item => Some(&mut self.item),
            MeshKind::Furniture => Some(&mut self.furniture),
            MeshKind::Landscape => Some(&mut self.landscape),
            MeshKind::Object => Some(&mut self.object),
            MeshKind::Creature => None,
        }
    }

    fn find(&self, source: MeshKind, id: u32) -> Option<&MeshEntry> {
        self.registry(source)?.entries.iter().find(|e| e.id == id)
    }

    /// The entry the game uses for mesh `id` of a `kind` definition, and the
    /// registry holding it. `None` when the game could not use the ID.
    pub fn resolve(&self, kind: MeshKind, id: u32) -> Option<(MeshKind, &MeshEntry)> {
        if kind == MeshKind::Landscape && self.find(MeshKind::Landscape, id).is_none() {
            return None;
        }
        search_order(kind)
            .iter()
            .find_map(|&source| Some((source, self.find(source, id)?)))
    }

    /// Mesh IDs a `kind` definition may use, with the name of the entry the
    /// game would pick, in ID order.
    pub fn candidates(&self, kind: MeshKind) -> Vec<(u32, String)> {
        let mut found = BTreeMap::new();
        for &source in search_order(kind) {
            for entry in self
                .registry(source)
                .into_iter()
                .flat_map(|r| r.entries.iter())
            {
                if let Some((_, used)) = self.resolve(kind, entry.id) {
                    found.entry(entry.id).or_insert_with(|| used.name.clone());
                }
            }
        }
        found.into_iter().collect()
    }
}

/// Game definitions that can refer to meshes.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefinitionRefs<'a> {
    /// Item definitions.
    pub items: &'a [Item],
    /// Furniture definitions.
    pub furniture: &'a [FurnitureDefinition],
    /// Landscape definitions.
    pub landscape: &'a [LandscapeDefinition],
    /// Creature mesh entries, which may share files with other registries.
    pub creatures: &'a [MeshEntry],
}

/// Something that uses a mesh file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshUser {
    /// Kind of the definition or registry entry.
    pub kind: MeshKind,
    /// Its ID.
    pub id: u32,
    /// Its name.
    pub name: String,
}

impl MeshUser {
    fn new(kind: MeshKind, id: u32, name: &str) -> Self {
        Self {
            kind,
            id,
            name: name.to_string(),
        }
    }

    /// Human-readable description.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_library::MeshUser;
    /// use campaign_builder::mesh_store::MeshKind;
    ///
    /// let user = MeshUser { kind: MeshKind::Item, id: 3, name: "Club".to_string() };
    /// assert_eq!(user.label(), "Item 3 — Club");
    /// ```
    pub fn label(&self) -> String {
        format!("{:?} {} — {}", self.kind, self.id, self.name)
    }
}

/// Everything that uses the mesh file at `path`: item, furniture and landscape
/// definitions whose mesh resolves to it, plus creatures and objects, which are
/// used directly through their registry entry.
///
/// `current` is the definition being edited; it replaces the saved definition
/// with the same kind and ID, so unsaved mesh assignments are counted.
pub fn mesh_users(
    registries: &MeshRegistries<'_>,
    definitions: &DefinitionRefs<'_>,
    path: &str,
    current: Option<(&MeshUser, u32)>,
) -> Vec<MeshUser> {
    let items = definitions
        .items
        .iter()
        .map(|d| (MeshKind::Item, d.id as u32, d.name.as_str(), d.mesh_id));
    let furniture = definitions
        .furniture
        .iter()
        .map(|d| (MeshKind::Furniture, d.id, d.name.as_str(), d.mesh_id));
    let landscape = definitions
        .landscape
        .iter()
        .map(|d| (MeshKind::Landscape, d.id, d.name.as_str(), d.mesh_id));
    let mut references: Vec<(MeshUser, Option<u32>)> = items
        .chain(furniture)
        .chain(landscape)
        .map(|(kind, id, name, mesh)| (MeshUser::new(kind, id, name), mesh))
        .collect();
    if let Some((user, mesh_id)) = current {
        references.retain(|(r, _)| (r.kind, r.id) != (user.kind, user.id));
        references.push((user.clone(), Some(mesh_id)));
    }

    let mut users: Vec<MeshUser> = references
        .into_iter()
        .filter(|(user, mesh)| {
            mesh.and_then(|id| registries.resolve(user.kind, id))
                .is_some_and(|(_, entry)| entry.file_path == path)
        })
        .map(|(user, _)| user)
        .collect();
    let direct = [
        (MeshKind::Creature, definitions.creatures),
        (MeshKind::Object, registries.object.entries.as_slice()),
    ];
    for (kind, entries) in direct {
        users.extend(
            entries
                .iter()
                .filter(|e| e.file_path == path)
                .map(|e| MeshUser::new(kind, e.id, &e.name)),
        );
    }
    users
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::furniture_editor::FurnitureEditorState;
    use antares::domain::visual::CreatureDefinition;

    fn entry(id: u32, path: &str) -> MeshEntry {
        MeshEntry {
            id,
            name: format!("Mesh {id}"),
            file_path: path.to_string(),
            definition: CreatureDefinition::default(),
        }
    }

    fn with_registries<R>(
        library: &mut MeshLibrary,
        objects: &mut MeshCollection,
        run: impl FnOnce(&MeshRegistries<'_>) -> R,
    ) -> R {
        run(&MeshRegistries {
            item: (&mut library.item).into(),
            furniture: (&mut library.furniture).into(),
            landscape: (&mut library.landscape).into(),
            object: objects.into(),
        })
    }

    #[test]
    fn test_resolve_follows_the_game_lookup_order() {
        let mut library = MeshLibrary::default();
        let mut objects = MeshCollection::new(MeshKind::Object);
        library.furniture.entries = vec![entry(1, "f1"), entry(2, "f2")];
        library.landscape.entries = vec![entry(2, "l2"), entry(3, "l3")];
        objects.entries = vec![entry(3, "o3"), entry(4, "o4")];

        with_registries(&mut library, &mut objects, |r| {
            let path = |kind, id| r.resolve(kind, id).map(|(_, e)| e.file_path.clone());
            assert_eq!(path(MeshKind::Furniture, 1).as_deref(), Some("f1"));
            assert_eq!(path(MeshKind::Furniture, 2).as_deref(), Some("l2"));
            assert_eq!(path(MeshKind::Furniture, 3).as_deref(), Some("o3"));
            assert_eq!(path(MeshKind::Landscape, 3).as_deref(), Some("o3"));
            // Not in the landscape registry, so the campaign would not load.
            assert_eq!(path(MeshKind::Landscape, 4), None);
            assert_eq!(path(MeshKind::Item, 1), None);
            let ids: Vec<u32> = r
                .candidates(MeshKind::Landscape)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            assert_eq!(ids, [2, 3]);
        });
    }

    #[test]
    fn test_shared_mesh_reports_all_users() {
        let mut library = MeshLibrary::default();
        let mut objects = MeshCollection::new(MeshKind::Object);
        library.furniture.entries = vec![entry(1, "shared"), entry(2, "shared")];
        objects.entries = vec![entry(9, "shared")];
        let furniture: Vec<FurnitureDefinition> = [(10, 1), (11, 2), (12, 7)]
            .map(|(id, mesh)| FurnitureDefinition {
                id,
                mesh_id: Some(mesh),
                ..FurnitureEditorState::default_furniture()
            })
            .into();
        let creatures = [entry(5, "shared")];
        let definitions = DefinitionRefs {
            furniture: &furniture,
            creatures: &creatures,
            ..DefinitionRefs::default()
        };
        // Definition 12 is being reassigned to the shared mesh but not saved.
        let current = MeshUser::new(MeshKind::Furniture, 12, "Edited");

        let users = with_registries(&mut library, &mut objects, |r| {
            mesh_users(r, &definitions, "shared", Some((&current, 1)))
        });

        let found: Vec<(MeshKind, u32)> = users.iter().map(|u| (u.kind, u.id)).collect();
        assert_eq!(
            found,
            [
                (MeshKind::Furniture, 10),
                (MeshKind::Furniture, 11),
                (MeshKind::Furniture, 12),
                (MeshKind::Creature, 5),
                (MeshKind::Object, 9),
            ]
        );
    }

    #[test]
    fn test_saving_without_a_registry_creates_none() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = MeshLibrary::default();

        for collection in library.collections_mut() {
            collection.load(dir.path()).unwrap();
            assert!(collection.save(dir.path()).is_none());
        }

        assert!(!dir.path().join("data").exists());
    }
}
