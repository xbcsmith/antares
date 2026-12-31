// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Safe storage for mesh definition files and their registries.
//!
//! The Campaign Builder keeps mesh definitions in memory. Writing them all back
//! blindly would revert anything changed on disk since they were read, so every
//! save goes through [`MeshStore`], which performs a three-way merge between the
//! in-memory entries, the *baseline* (what the Builder last read or wrote) and
//! the current disk contents:
//!
//! - an entry edited in the Builder wins over the disk copy, and a concurrent
//!   disk change is reported as a conflict;
//! - an entry untouched in the Builder takes the disk copy;
//! - entries registered on disk since the baseline are adopted;
//! - untouched entries unregistered on disk since the baseline are dropped;
//! - entries deleted in the Builder stay deleted.
//!
//! Only files and registries whose parsed value differs from disk are written,
//! so untouched files keep their comments and formatting. Files that cannot be
//! parsed are never overwritten.
//!
//! Several registry entries may share one mesh file. A change made through one
//! of them is written once and propagated to the others; differing changes are
//! reported and the file is left alone. For creatures the registry `id` and
//! `name` are authoritative on load, so a shared creature file keeps the `id`
//! and `name` it has on disk. For the other kinds those two fields belong to
//! the mesh data itself and are edited like any other field.

use crate::creature_assets::sanitize_creature_filename;
use antares::domain::visual::{CreatureDefinition, CreatureReference};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

/// The kind of mesh a [`MeshStore`] manages.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_store::MeshKind;
///
/// assert_eq!(
///     MeshKind::Object.default_registry_path(),
///     "data/object_mesh_registry.ron"
/// );
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MeshKind {
    /// Creature and NPC meshes.
    #[default]
    Creature,
    /// Ground item meshes.
    Item,
    /// Furniture meshes.
    Furniture,
    /// Landscape meshes.
    Landscape,
    /// Object meshes (doors, chests and other event props).
    Object,
}

impl MeshKind {
    /// Campaign-relative registry path used unless the campaign overrides it.
    pub fn default_registry_path(self) -> &'static str {
        match self {
            Self::Creature => "data/creatures.ron",
            Self::Item => "data/item_mesh_registry.ron",
            Self::Furniture => "data/furniture_mesh_registry.ron",
            Self::Landscape => "data/landscape_mesh_registry.ron",
            Self::Object => "data/object_mesh_registry.ron",
        }
    }

    /// Campaign-relative directory for the files of newly created entries.
    fn asset_dir(self) -> &'static str {
        match self {
            Self::Creature => "assets/creatures",
            Self::Item => "assets/items",
            Self::Furniture => "assets/furniture",
            Self::Landscape => "assets/meshes/landscape",
            Self::Object => "assets/meshes/objects",
        }
    }

    /// The definition as an entry sees it, given the file contents and the
    /// entry's registry line.
    fn view(self, file: &CreatureDefinition, line: &CreatureReference) -> CreatureDefinition {
        let mut definition = file.clone();
        if self == Self::Creature {
            definition.id = line.id;
            definition.name.clone_from(&line.name);
        }
        definition
    }

    /// Whether two definitions describe the same mesh data.
    fn same_mesh(self, a: &CreatureDefinition, b: &CreatureDefinition) -> bool {
        if self != Self::Creature {
            return a == b;
        }
        let mut b = b.clone();
        b.id = a.id;
        b.name.clone_from(&a.name);
        *a == b
    }
}

/// One registry entry together with the definition stored in its file.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_store::MeshEntry;
///
/// let entry = MeshEntry {
///     id: 12002,
///     name: "Barred Passage".to_string(),
///     file_path: "assets/meshes/objects/barred_door.ron".to_string(),
///     definition: CreatureDefinition::default(),
/// };
/// assert_eq!(entry.id, 12002);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct MeshEntry {
    /// Numeric registry ID.
    pub id: u32,
    /// Display name from the registry.
    pub name: String,
    /// Campaign-relative path of the definition file. Empty for a new entry
    /// whose path has not been allocated yet.
    pub file_path: String,
    /// The mesh definition.
    pub definition: CreatureDefinition,
}

impl MeshEntry {
    fn reference(&self) -> CreatureReference {
        CreatureReference {
            id: self.id,
            name: self.name.clone(),
            filepath: self.file_path.clone(),
        }
    }
}

/// Problems found while reading or writing mesh data.
#[derive(Debug, Error)]
pub enum MeshStoreError {
    /// The registry exists but cannot be read or parsed; nothing was written.
    #[error("cannot parse mesh registry {path}: {message}")]
    RegistryParse {
        /// Registry path.
        path: String,
        /// Parser message.
        message: String,
    },
    /// Two entries use the same ID; nothing was written.
    #[error("duplicate mesh ID {id} in {path}; nothing was written")]
    DuplicateId {
        /// The repeated ID.
        id: u32,
        /// Registry path.
        path: String,
    },
    /// A file path leaves the campaign directory.
    #[error("unsafe mesh file path '{0}'")]
    UnsafePath(String),
    /// A mesh file exists but cannot be read or parsed; it was not written.
    #[error("cannot read mesh file {path}: {message}")]
    UnreadableFile {
        /// Mesh file path.
        path: String,
        /// Reason.
        message: String,
    },
    /// A registered mesh file no longer exists.
    #[error("mesh file {0} is registered but missing")]
    MissingFile(String),
    /// Entries sharing a file were changed in different ways.
    #[error("entries {ids:?} share {path} but were changed differently; file not written")]
    SharedFileConflict {
        /// Mesh file path.
        path: String,
        /// IDs of the entries with differing changes.
        ids: Vec<u32>,
    },
    /// A definition could not be serialized.
    #[error("cannot serialize {path}: {message}")]
    Serialize {
        /// Destination path.
        path: String,
        /// Serializer message.
        message: String,
    },
    /// A file system operation failed.
    #[error("cannot write {path}: {source}")]
    Io {
        /// Destination path.
        path: String,
        /// Underlying error.
        source: std::io::Error,
    },
}

/// Why [`MeshStore::save_edit`] did not write an edited entry.
#[derive(Debug, Error)]
pub enum MeshEditSaveError {
    /// The entry being edited is no longer in the list.
    #[error("mesh {0} is no longer registered")]
    NotRegistered(u32),
    /// Nothing could be written.
    #[error(transparent)]
    Store(#[from] MeshStoreError),
    /// The entry could not be written; the reasons are listed.
    #[error("{0}")]
    NotWritten(String),
}

/// Result of [`MeshStore::load`].
#[derive(Debug, Default)]
pub struct LoadReport {
    /// Whether the registry file exists.
    pub registry_found: bool,
    /// Entries that could not be loaded. Their registry lines are preserved.
    pub warnings: Vec<String>,
}

/// Result of merging and saving.
#[derive(Debug, Default)]
pub struct SaveReport {
    /// Campaign-relative paths that were written.
    pub written: Vec<String>,
    /// IDs whose in-memory entry changed because of an external disk change,
    /// including entries added or removed on disk.
    pub adopted: Vec<u32>,
    /// IDs changed both in the Builder and on disk. The Builder version wins.
    pub conflicts: Vec<u32>,
    /// Problems that prevented something from being written.
    pub errors: Vec<MeshStoreError>,
}

impl SaveReport {
    /// Human-readable descriptions of the conflicts.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_store::SaveReport;
    ///
    /// let report = SaveReport {
    ///     conflicts: vec![7],
    ///     ..SaveReport::default()
    /// };
    /// assert!(report.conflict_messages()[0].contains('7'));
    /// ```
    pub fn conflict_messages(&self) -> Vec<String> {
        self.conflicts
            .iter()
            .map(|id| {
                format!("mesh {id} was also changed on disk; the Campaign Builder version was kept")
            })
            .collect()
    }

    /// Human-readable descriptions of the errors followed by the conflicts.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_store::SaveReport;
    ///
    /// assert!(SaveReport::default().problems().is_empty());
    /// ```
    pub fn problems(&self) -> Vec<String> {
        self.errors
            .iter()
            .map(ToString::to_string)
            .chain(self.conflict_messages())
            .collect()
    }
}

/// State of a mesh file on disk.
enum FileState {
    Present(CreatureDefinition),
    Missing,
    Invalid(String),
}

/// Snapshot of a registry and the files it references.
struct DiskState {
    registry_found: bool,
    lines: Vec<CreatureReference>,
    files: HashMap<String, FileState>,
}

impl DiskState {
    fn entries(&self, kind: MeshKind) -> Vec<MeshEntry> {
        self.lines
            .iter()
            .filter_map(|line| match self.files.get(&line.filepath)? {
                FileState::Present(file) => Some(MeshEntry {
                    id: line.id,
                    name: line.name.clone(),
                    file_path: line.filepath.clone(),
                    definition: kind.view(file, line),
                }),
                FileState::Missing | FileState::Invalid(_) => None,
            })
            .collect()
    }
}

/// Tracks the baseline of one mesh kind and writes changes safely.
///
/// The current entries are owned by the caller (the campaign data); the store
/// remembers what was last read or written so it can tell Builder edits apart
/// from external ones.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_store::{MeshKind, MeshStore};
///
/// let dir = tempfile::tempdir().unwrap();
/// let mut store = MeshStore::new(MeshKind::Object);
/// let (entries, report) = store.load(dir.path()).unwrap();
/// assert!(entries.is_empty());
/// assert!(!report.registry_found);
/// ```
#[derive(Debug, Default)]
pub struct MeshStore {
    kind: MeshKind,
    registry_override: Option<String>,
    baseline: Vec<MeshEntry>,
    /// Paths chosen for entries that are not in the baseline yet.
    assigned_paths: HashMap<u32, String>,
}

impl MeshStore {
    /// Creates an empty store for `kind`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_store::{MeshKind, MeshStore};
    ///
    /// assert_eq!(MeshStore::new(MeshKind::Item).kind(), MeshKind::Item);
    /// ```
    pub fn new(kind: MeshKind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }

    /// The kind of mesh this store manages.
    pub fn kind(&self) -> MeshKind {
        self.kind
    }

    /// Campaign-relative registry path.
    pub fn registry_path(&self) -> &str {
        self.registry_override
            .as_deref()
            .unwrap_or_else(|| self.kind.default_registry_path())
    }

    /// Uses a campaign-specific registry path (the campaign `creatures_file`).
    pub fn set_registry_path(&mut self, path: &str) {
        self.registry_override = Some(path.to_string());
    }

    /// Forgets the baseline. Call when a campaign is closed or replaced.
    pub fn clear(&mut self) {
        self.baseline.clear();
        self.assigned_paths.clear();
    }

    /// Chooses the file path for an entry that has not been saved yet.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::visual::CreatureDefinition;
    /// use campaign_builder::mesh_store::{MeshKind, MeshStore};
    ///
    /// let mut store = MeshStore::new(MeshKind::Creature);
    /// store.assign_path(1, "assets/creatures/custom.ron");
    /// let definition = CreatureDefinition { id: 1, ..CreatureDefinition::default() };
    /// assert_eq!(
    ///     store.entries_for(&[definition])[0].file_path,
    ///     "assets/creatures/custom.ron"
    /// );
    /// ```
    pub fn assign_path(&mut self, id: u32, path: &str) {
        self.assigned_paths.insert(id, path.to_string());
    }

    /// Withdraws a path chosen with [`assign_path`](Self::assign_path), for
    /// example after the first save of that entry failed.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_store::{MeshKind, MeshStore};
    ///
    /// let mut store = MeshStore::new(MeshKind::Creature);
    /// store.assign_path(1, "assets/creatures/custom.ron");
    /// store.unassign_path(1);
    /// assert_eq!(store.known_path(1), None);
    /// ```
    pub fn unassign_path(&mut self, id: u32) {
        self.assigned_paths.remove(&id);
    }

    /// Keeps an entry on its current file when its ID changes.
    pub fn change_id(&mut self, old_id: u32, new_id: u32) {
        if old_id == new_id {
            return;
        }
        if let Some(path) = self.known_path(old_id) {
            self.assigned_paths.remove(&old_id);
            self.assign_path(new_id, &path);
        }
    }

    /// The file path this store associates with `id`, if any.
    pub fn known_path(&self, id: u32) -> Option<String> {
        self.assigned_paths.get(&id).cloned().or_else(|| {
            self.baseline
                .iter()
                .find(|b| b.id == id)
                .map(|b| b.file_path.clone())
        })
    }

    /// Reads the registry and its files, and records them as the baseline.
    ///
    /// A missing registry yields no entries. Entries whose file cannot be read
    /// are reported in the [`LoadReport`] and left registered on disk.
    ///
    /// # Errors
    ///
    /// Returns [`MeshStoreError::RegistryParse`] when the registry exists but
    /// cannot be parsed; the previous baseline is kept.
    pub fn load(
        &mut self,
        campaign_dir: &Path,
    ) -> Result<(Vec<MeshEntry>, LoadReport), MeshStoreError> {
        let disk = self.read_disk(campaign_dir)?;
        let mut report = LoadReport {
            registry_found: disk.registry_found,
            warnings: Vec::new(),
        };
        for line in &disk.lines {
            let reason = match disk.files.get(&line.filepath) {
                Some(FileState::Present(_)) => continue,
                Some(FileState::Invalid(message)) => message.clone(),
                Some(FileState::Missing) | None => "file not found".to_string(),
            };
            report.warnings.push(format!(
                "Skipping '{}' ({}): {}",
                line.name, line.filepath, reason
            ));
        }
        let entries = disk.entries(self.kind);
        self.clear();
        self.baseline.clone_from(&entries);
        Ok((entries, report))
    }

    /// Builds entries from bare definitions, taking each file path from
    /// [`known_path`](Self::known_path). Unknown entries get an empty path,
    /// which is resolved when saving.
    pub fn entries_for(&self, definitions: &[CreatureDefinition]) -> Vec<MeshEntry> {
        definitions
            .iter()
            .map(|definition| MeshEntry {
                id: definition.id,
                name: definition.name.clone(),
                file_path: self.known_path(definition.id).unwrap_or_default(),
                definition: definition.clone(),
            })
            .collect()
    }

    /// Adopts external disk changes into `entries` without writing anything.
    ///
    /// # Errors
    ///
    /// Returns an error, leaving `entries` untouched, when the registry cannot
    /// be parsed or IDs are duplicated.
    pub fn refresh(
        &mut self,
        campaign_dir: &Path,
        entries: &mut Vec<MeshEntry>,
    ) -> Result<SaveReport, MeshStoreError> {
        let disk = self.read_disk(campaign_dir)?;
        self.check_unique(entries, &disk)?;
        let mut report = SaveReport::default();
        self.merge(entries, &disk, &mut report);
        Ok(report)
    }

    /// Merges external changes into `entries` and writes everything that differs
    /// from disk.
    ///
    /// # Errors
    ///
    /// Returns an error, writing nothing, when the registry cannot be parsed or
    /// IDs are duplicated. Per-file problems are listed in
    /// [`SaveReport::errors`].
    pub fn save(
        &mut self,
        campaign_dir: &Path,
        entries: &mut Vec<MeshEntry>,
    ) -> Result<SaveReport, MeshStoreError> {
        self.commit(campaign_dir, entries, None)
    }

    /// Like [`save`](Self::save), but writes only the entry `id` (and its file),
    /// leaving other pending Builder changes unsaved.
    ///
    /// # Errors
    ///
    /// As for [`save`](Self::save).
    pub fn save_entry(
        &mut self,
        campaign_dir: &Path,
        entries: &mut Vec<MeshEntry>,
        id: u32,
    ) -> Result<SaveReport, MeshStoreError> {
        self.commit(campaign_dir, entries, Some(id))
    }

    /// Replaces the entry with `edited`'s ID and writes it, leaving other
    /// pending Builder changes unsaved.
    ///
    /// # Errors
    ///
    /// Returns [`MeshEditSaveError`] when the edit could not be written. The
    /// entry then keeps its previous value, although external changes adopted
    /// during the attempt remain in `entries`.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_store::{MeshEntry, MeshKind, MeshStore};
    ///
    /// let dir = tempfile::tempdir().unwrap();
    /// let mut store = MeshStore::new(MeshKind::Item);
    /// let mut entries = vec![MeshEntry {
    ///     id: 9001,
    ///     name: "Sword".to_string(),
    ///     file_path: "assets/items/sword.ron".to_string(),
    ///     definition: Default::default(),
    /// }];
    /// store.save(dir.path(), &mut entries).unwrap();
    ///
    /// let mut edited = entries[0].clone();
    /// edited.definition.scale = 0.5;
    /// let report = store.save_edit(dir.path(), &mut entries, edited).unwrap();
    /// assert_eq!(report.written, ["assets/items/sword.ron"]);
    /// assert_eq!(entries[0].definition.scale, 0.5);
    /// ```
    pub fn save_edit(
        &mut self,
        campaign_dir: &Path,
        entries: &mut Vec<MeshEntry>,
        edited: MeshEntry,
    ) -> Result<SaveReport, MeshEditSaveError> {
        let id = edited.id;
        let position = entries
            .iter()
            .position(|e| e.id == id)
            .ok_or(MeshEditSaveError::NotRegistered(id))?;
        let original = entries[position].clone();
        let mut candidate = entries.clone();
        candidate[position] = edited;
        let report = self.save_entry(campaign_dir, &mut candidate, id)?;
        *entries = candidate;
        if report.errors.is_empty() {
            return Ok(report);
        }
        if let Some(entry) = entries.iter_mut().find(|e| e.id == id) {
            *entry = original;
        }
        Err(MeshEditSaveError::NotWritten(report.problems().join("; ")))
    }

    fn read_disk(&self, campaign_dir: &Path) -> Result<DiskState, MeshStoreError> {
        let path = self.registry_path();
        let parse_error = |message: String| MeshStoreError::RegistryParse {
            path: path.to_string(),
            message,
        };
        let (registry_found, lines) = match fs::read_to_string(campaign_dir.join(path)) {
            Ok(text) if text.trim().is_empty() => (true, Vec::new()),
            Ok(text) => (
                true,
                ron::from_str::<Vec<CreatureReference>>(&text)
                    .map_err(|e| parse_error(e.to_string()))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, Vec::new()),
            Err(e) => return Err(parse_error(e.to_string())),
        };
        let mut files = HashMap::new();
        for line in &lines {
            files
                .entry(line.filepath.clone())
                .or_insert_with(|| read_file(campaign_dir, &line.filepath));
        }
        Ok(DiskState {
            registry_found,
            lines,
            files,
        })
    }

    fn check_unique(&self, entries: &[MeshEntry], disk: &DiskState) -> Result<(), MeshStoreError> {
        let memory: Vec<u32> = entries.iter().map(|e| e.id).collect();
        let registry: Vec<u32> = disk.lines.iter().map(|l| l.id).collect();
        for ids in [memory, registry] {
            let mut seen = HashSet::new();
            if let Some(&id) = ids.iter().find(|&&id| !seen.insert(id)) {
                return Err(MeshStoreError::DuplicateId {
                    id,
                    path: self.registry_path().to_string(),
                });
            }
        }
        Ok(())
    }

    /// Three-way merge of `entries` with `disk`, updating the baseline for every
    /// entry that now matches what the disk says.
    fn merge(&mut self, entries: &mut Vec<MeshEntry>, disk: &DiskState, report: &mut SaveReport) {
        let on_disk = disk.entries(self.kind);
        let find = |list: &[MeshEntry], id: u32| list.iter().find(|e| e.id == id).cloned();
        let registered: HashSet<u32> = disk.lines.iter().map(|l| l.id).collect();

        let mut merged = Vec::with_capacity(entries.len());
        for entry in entries.iter() {
            let theirs = find(&on_disk, entry.id);
            match find(&self.baseline, entry.id) {
                // Untouched in the Builder: the disk is authoritative.
                Some(base) if base == *entry => match theirs {
                    Some(theirs) => {
                        if theirs != *entry {
                            report.adopted.push(entry.id);
                        }
                        self.set_baseline(theirs.clone());
                        merged.push(theirs);
                    }
                    None if disk.registry_found && !registered.contains(&entry.id) => {
                        report.adopted.push(entry.id);
                        self.baseline.retain(|b| b.id != entry.id);
                    }
                    None => merged.push(entry.clone()),
                },
                // New or edited in the Builder: the Builder wins.
                base => {
                    let mut mine = entry.clone();
                    if let Some(theirs) = theirs {
                        let changed_on_disk = base.as_ref() != Some(&theirs);
                        if changed_on_disk && theirs != mine {
                            report.conflicts.push(mine.id);
                        }
                        // A file moved on disk stays moved unless the Builder
                        // moved it too.
                        if base.is_some_and(|b| b.file_path == mine.file_path) {
                            mine.file_path = theirs.file_path;
                        }
                    }
                    merged.push(mine);
                }
            }
        }

        let added: Vec<MeshEntry> = on_disk
            .into_iter()
            .filter(|d| find(entries, d.id).is_none() && find(&self.baseline, d.id).is_none())
            .collect();
        for entry in added {
            report.adopted.push(entry.id);
            self.set_baseline(entry.clone());
            merged.push(entry);
        }
        *entries = merged;
    }

    fn set_baseline(&mut self, entry: MeshEntry) {
        self.assigned_paths.remove(&entry.id);
        match self.baseline.iter_mut().find(|b| b.id == entry.id) {
            Some(slot) => *slot = entry,
            None => self.baseline.push(entry),
        }
    }

    /// Gives every entry without a path one: its registered path, else a new
    /// path that no entry or file uses yet.
    fn resolve_paths(&self, campaign_dir: &Path, entries: &mut [MeshEntry], disk: &DiskState) {
        let mut used: HashSet<String> = disk
            .lines
            .iter()
            .map(|l| l.filepath.clone())
            .chain(entries.iter().map(|e| e.file_path.clone()))
            .collect();
        for entry in entries.iter_mut().filter(|e| e.file_path.is_empty()) {
            let known = disk
                .lines
                .iter()
                .find(|l| l.id == entry.id)
                .map(|l| l.filepath.clone())
                .or_else(|| self.known_path(entry.id));
            entry.file_path = known.unwrap_or_else(|| {
                allocate_path(self.kind, entry, |candidate| {
                    used.contains(candidate) || campaign_dir.join(candidate).exists()
                })
            });
            used.insert(entry.file_path.clone());
        }
    }

    fn commit(
        &mut self,
        campaign_dir: &Path,
        entries: &mut Vec<MeshEntry>,
        only: Option<u32>,
    ) -> Result<SaveReport, MeshStoreError> {
        let mut disk = self.read_disk(campaign_dir)?;
        self.check_unique(entries, &disk)?;
        self.resolve_paths(campaign_dir, entries, &disk);
        let mut report = SaveReport::default();
        self.merge(entries, &disk, &mut report);

        let deleted: HashSet<u32> = self
            .baseline
            .iter()
            .map(|b| b.id)
            .filter(|&id| entries.iter().all(|e| e.id != id))
            .collect();
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, entry) in entries.iter().enumerate() {
            groups
                .entry(entry.file_path.clone())
                .or_default()
                .push(index);
        }

        let mut failed: HashSet<u32> = HashSet::new();
        for (path, members) in groups {
            if only.is_some_and(|id| members.iter().all(|&i| entries[i].id != id)) {
                continue;
            }
            disk.files
                .entry(path.clone())
                .or_insert_with(|| read_file(campaign_dir, &path));
            let mut users: HashSet<u32> = members.iter().map(|&i| entries[i].id).collect();
            users.extend(
                disk.lines
                    .iter()
                    .filter(|l| l.filepath == path && !deleted.contains(&l.id))
                    .map(|l| l.id),
            );
            let group = FileGroup {
                path: &path,
                members: &members,
                shared: users.len() > 1,
            };
            match self.write_group(campaign_dir, &group, entries, &disk) {
                Ok(true) => report.written.push(path),
                Ok(false) => {}
                Err(error) => {
                    failed.extend(members.iter().map(|&i| entries[i].id));
                    report.errors.push(error);
                }
            }
        }

        let lines = self.registry_lines(entries, &disk, only, &failed);
        let mut registry_current = true;
        if lines != disk.lines && (disk.registry_found || !lines.is_empty()) {
            let path = self.registry_path().to_string();
            match write_ron(campaign_dir, &path, &lines) {
                Ok(()) => report.written.push(path),
                Err(error) => {
                    registry_current = false;
                    report.errors.push(error);
                }
            }
        }

        if registry_current {
            let saved = |id: u32| only.is_none_or(|target| target == id) && !failed.contains(&id);
            // Deletions that reached the registry are no longer pending.
            self.baseline
                .retain(|b| !saved(b.id) || entries.iter().any(|e| e.id == b.id));
            for entry in entries.iter().filter(|e| saved(e.id)) {
                self.set_baseline(entry.clone());
            }
        }
        Ok(report)
    }

    /// Writes the file of `group` if its entries' data requires it, then
    /// propagates the written data to all of them. Returns whether it wrote.
    fn write_group(
        &self,
        campaign_dir: &Path,
        group: &FileGroup<'_>,
        entries: &mut [MeshEntry],
        disk: &DiskState,
    ) -> Result<bool, MeshStoreError> {
        let kind = self.kind;
        let path = group.path;
        let edited = |entry: &MeshEntry| !self.baseline.contains(entry);

        let file = match disk.files.get(path) {
            Some(FileState::Present(file)) => Some(file),
            Some(FileState::Invalid(message)) => {
                return Err(MeshStoreError::UnreadableFile {
                    path: path.to_string(),
                    message: message.clone(),
                });
            }
            Some(FileState::Missing) | None => None,
        };

        // Entries whose data has to reach the file.
        let candidates: Vec<usize> = group
            .members
            .iter()
            .copied()
            .filter(|&i| {
                let entry = &entries[i];
                let Some(file) = file else {
                    return edited(entry) || !disk.registry_found;
                };
                let seen = kind.view(file, &entry.reference());
                // A renamed or renumbered creature updates its own file.
                let renamed = kind == MeshKind::Creature
                    && !group.shared
                    && edited(entry)
                    && (file.id != entry.definition.id || file.name != entry.definition.name);
                renamed || !kind.same_mesh(&entry.definition, &seen)
            })
            .collect();

        let Some(&first) = candidates.first() else {
            return match file {
                Some(_) => Ok(false),
                None => Err(MeshStoreError::MissingFile(path.to_string())),
            };
        };
        let mut output = entries[first].definition.clone();
        if candidates
            .iter()
            .any(|&i| !kind.same_mesh(&output, &entries[i].definition))
        {
            return Err(MeshStoreError::SharedFileConflict {
                path: path.to_string(),
                ids: candidates.iter().map(|&i| entries[i].id).collect(),
            });
        }

        if let (MeshKind::Creature, true, Some(file)) = (kind, group.shared, file) {
            output.id = file.id;
            output.name.clone_from(&file.name);
        }
        let write = file != Some(&output);
        if write {
            write_ron(campaign_dir, path, &output)?;
        }
        for &i in group.members {
            let line = entries[i].reference();
            entries[i].definition = kind.view(&output, &line);
        }
        Ok(write)
    }

    /// The registry contents after saving, keeping the on-disk line order.
    fn registry_lines(
        &self,
        entries: &[MeshEntry],
        disk: &DiskState,
        only: Option<u32>,
        failed: &HashSet<u32>,
    ) -> Vec<CreatureReference> {
        let applies = |id: u32| only.is_none_or(|target| target == id);
        let mut lines = Vec::with_capacity(entries.len());
        for line in &disk.lines {
            match entries.iter().find(|e| e.id == line.id) {
                // Do not repoint a line at a file that could not be written.
                Some(entry)
                    if applies(line.id)
                        && !(failed.contains(&line.id) && entry.file_path != line.filepath) =>
                {
                    lines.push(entry.reference());
                }
                Some(_) => lines.push(line.clone()),
                // Deleted in the Builder.
                None if applies(line.id) && self.baseline.iter().any(|b| b.id == line.id) => {}
                // Not loadable, or not part of this save.
                None => lines.push(line.clone()),
            }
        }
        let new_entries = entries.iter().filter(|e| {
            applies(e.id) && !failed.contains(&e.id) && disk.lines.iter().all(|l| l.id != e.id)
        });
        lines.extend(new_entries.map(MeshEntry::reference));
        lines
    }
}

/// The entries of one save that share a file.
struct FileGroup<'a> {
    path: &'a str,
    members: &'a [usize],
    /// Whether any other registry entry also uses the file.
    shared: bool,
}

/// Resolves a campaign-relative path, rejecting anything that escapes it.
fn campaign_path(campaign_dir: &Path, relative: &str) -> Result<PathBuf, MeshStoreError> {
    let path = Path::new(relative);
    let safe = !relative.is_empty()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if safe {
        Ok(campaign_dir.join(path))
    } else {
        Err(MeshStoreError::UnsafePath(relative.to_string()))
    }
}

fn read_file(campaign_dir: &Path, relative: &str) -> FileState {
    let path = match campaign_path(campaign_dir, relative) {
        Ok(path) => path,
        Err(error) => return FileState::Invalid(error.to_string()),
    };
    match fs::read_to_string(path) {
        Ok(text) => match ron::from_str::<CreatureDefinition>(&text) {
            Ok(definition) => FileState::Present(definition),
            Err(e) => FileState::Invalid(e.to_string()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => FileState::Missing,
        Err(e) => FileState::Invalid(e.to_string()),
    }
}

fn write_ron<T: serde::Serialize + ?Sized>(
    campaign_dir: &Path,
    relative: &str,
    value: &T,
) -> Result<(), MeshStoreError> {
    let path = campaign_path(campaign_dir, relative)?;
    let io_error = |source| MeshStoreError::Io {
        path: relative.to_string(),
        source,
    };
    let text = ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::new()).map_err(|e| {
        MeshStoreError::Serialize {
            path: relative.to_string(),
            message: e.to_string(),
        }
    })?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    fs::write(&path, text).map_err(io_error)
}

/// Allocates an unused file path for a new entry, following the
/// `CreatureAssetManager` naming rules.
fn allocate_path(kind: MeshKind, entry: &MeshEntry, taken: impl Fn(&str) -> bool) -> String {
    let dir = kind.asset_dir();
    let sanitized = sanitize_creature_filename(&entry.name);
    let stem = if sanitized.is_empty() {
        format!("mesh_{}", entry.id)
    } else {
        sanitized
    };
    let preferred = format!("{dir}/{stem}.ron");
    if !taken(&preferred) {
        return preferred;
    }
    let with_id = format!("{dir}/{stem}_{}.ron", entry.id);
    if !taken(&with_id) {
        return with_id;
    }
    let mut n = 1_u32;
    loop {
        let candidate = format!("{dir}/{stem}_{}_{n}.ron", entry.id);
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn entry(id: u32, scale: f32) -> MeshEntry {
        entry_at(id, scale, &format!("assets/meshes/objects/mesh_{id}.ron"))
    }

    fn entry_at(id: u32, scale: f32, path: &str) -> MeshEntry {
        MeshEntry {
            id,
            name: format!("Mesh {id}"),
            file_path: path.to_string(),
            definition: CreatureDefinition {
                id,
                name: format!("Mesh {id}"),
                scale,
                ..CreatureDefinition::default()
            },
        }
    }

    /// A campaign on disk holding `entries`, plus a store that has loaded it.
    fn loaded(kind: MeshKind, entries: &[MeshEntry]) -> (TempDir, MeshStore, Vec<MeshEntry>) {
        let dir = tempfile::tempdir().unwrap();
        let mut seed = entries.to_vec();
        let report = MeshStore::new(kind).save(dir.path(), &mut seed).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let mut store = MeshStore::new(kind);
        let (current, _) = store.load(dir.path()).unwrap();
        (dir, store, current)
    }

    fn disk(dir: &TempDir, kind: MeshKind) -> Vec<MeshEntry> {
        MeshStore::new(kind).load(dir.path()).unwrap().0
    }

    /// Changes the campaign the way another tool would.
    fn external(dir: &TempDir, kind: MeshKind, change: impl FnOnce(&mut Vec<MeshEntry>)) {
        let mut store = MeshStore::new(kind);
        let (mut entries, _) = store.load(dir.path()).unwrap();
        change(&mut entries);
        let report = store.save(dir.path(), &mut entries).unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }

    fn read(dir: &TempDir, path: &str) -> String {
        fs::read_to_string(dir.path().join(path)).unwrap()
    }

    #[test]
    fn test_save_external_creature_scale_change_survives_stale_save() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Creature, &[entry(1, 1.0)]);
        external(&dir, MeshKind::Creature, |e| e[0].definition.scale = 0.47);

        let report = store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(report.adopted, vec![1]);
        assert!(report.written.is_empty());
        assert_eq!(mine[0].definition.scale, 0.47);
        assert_eq!(disk(&dir, MeshKind::Creature)[0].definition.scale, 0.47);
    }

    #[test]
    fn test_save_builder_edit_wins_and_reports_conflict() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        external(&dir, MeshKind::Object, |e| e[0].definition.scale = 0.47);
        mine[0].definition.scale = 2.0;

        let report = store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(report.conflicts, vec![1]);
        assert_eq!(disk(&dir, MeshKind::Object)[0].definition.scale, 2.0);
    }

    #[test]
    fn test_save_unbased_entry_replacing_a_disk_entry_reports_conflict() {
        let (dir, _, _) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        let mut mine = vec![entry(1, 2.0)];

        let report = MeshStore::new(MeshKind::Object)
            .save(dir.path(), &mut mine)
            .unwrap();

        assert_eq!(report.conflicts, vec![1]);
    }

    #[test]
    fn test_save_keeps_registry_path_that_does_not_match_name() {
        let path = "assets/creatures/custom/odd_file.ron";
        let (dir, mut store, mine) = loaded(MeshKind::Creature, &[entry_at(1, 1.0, path)]);
        let mut definitions = vec![mine[0].definition.clone()];
        definitions[0].name = "Renamed Wolf".to_string();
        definitions[0].scale = 2.0;

        let mut entries = store.entries_for(&definitions);
        store.save(dir.path(), &mut entries).unwrap();

        let saved = disk(&dir, MeshKind::Creature);
        assert_eq!(saved[0].file_path, path);
        assert_eq!(saved[0].name, "Renamed Wolf");
        assert!(read(&dir, path).contains("Renamed Wolf"));
        assert!(
            !dir.path()
                .join("assets/creatures/renamed_wolf.ron")
                .exists()
        );
    }

    #[test]
    fn test_change_id_keeps_the_creature_on_its_file() {
        let path = "assets/creatures/custom.ron";
        let (dir, mut store, mine) = loaded(MeshKind::Creature, &[entry_at(1, 1.0, path)]);
        let mut definition = mine[0].definition.clone();
        definition.id = 9;
        store.change_id(1, 9);

        let mut entries = store.entries_for(&[definition]);
        store.save(dir.path(), &mut entries).unwrap();

        let saved = disk(&dir, MeshKind::Creature);
        assert_eq!(saved.len(), 1);
        assert_eq!((saved[0].id, saved[0].file_path.as_str()), (9, path));
        let file: CreatureDefinition = ron::from_str(&read(&dir, path)).unwrap();
        assert_eq!(file.id, 9);
    }

    #[test]
    fn test_save_shared_file_edit_is_written_once_and_propagated() {
        let path = "assets/creatures/shared.ron";
        let (dir, mut store, mut mine) = loaded(
            MeshKind::Creature,
            &[entry_at(1, 1.0, path), entry_at(2, 1.0, path)],
        );
        let before: CreatureDefinition = ron::from_str(&read(&dir, path)).unwrap();
        mine[1].definition.scale = 3.0;

        let report = store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(report.written, vec![path.to_string()]);
        assert_eq!(mine[0].definition.scale, 3.0);
        let file: CreatureDefinition = ron::from_str(&read(&dir, path)).unwrap();
        assert_eq!(file.scale, 3.0);
        assert_eq!((file.id, file.name), (before.id, before.name));
        assert_eq!(disk(&dir, MeshKind::Creature)[1].name, "Mesh 2");
    }

    #[test]
    fn test_save_shared_file_with_differing_edits_is_not_written() {
        let path = "assets/creatures/shared.ron";
        let (dir, mut store, mut mine) = loaded(
            MeshKind::Creature,
            &[entry_at(1, 1.0, path), entry_at(2, 1.0, path)],
        );
        let before = read(&dir, path);
        mine[0].definition.scale = 3.0;
        mine[1].definition.scale = 4.0;

        // The edits stay pending, so a second save reports them again.
        for _ in 0..2 {
            let report = store.save(dir.path(), &mut mine).unwrap();
            assert!(matches!(
                report.errors.as_slice(),
                [MeshStoreError::SharedFileConflict { ids, .. }] if ids == &vec![1, 2]
            ));
            assert_eq!(read(&dir, path), before);
            assert_eq!(mine[0].definition.scale, 3.0);
            assert_eq!(mine[1].definition.scale, 4.0);
        }
    }

    #[test]
    fn test_save_unchanged_files_keep_their_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let registry = "// registry comment\n[(id: 5, name: \"Registry Name\", filepath: \"assets/creatures/a.ron\")]\n";
        let asset = "// asset comment\n(id: 99, name: \"File Name\", meshes: [], mesh_transforms: [], scale: 1.0)\n";
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("assets/creatures")).unwrap();
        fs::write(dir.path().join("data/creatures.ron"), registry).unwrap();
        fs::write(dir.path().join("assets/creatures/a.ron"), asset).unwrap();
        let mut store = MeshStore::new(MeshKind::Creature);
        let (mut entries, _) = store.load(dir.path()).unwrap();

        let report = store.save(dir.path(), &mut entries).unwrap();

        assert!(report.written.is_empty(), "{:?}", report.written);
        assert_eq!(read(&dir, "data/creatures.ron"), registry);
        assert_eq!(read(&dir, "assets/creatures/a.ron"), asset);
    }

    #[test]
    fn test_save_unparsable_registry_is_left_untouched() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        let registry = "data/object_mesh_registry.ron";
        fs::write(dir.path().join(registry), "[ broken").unwrap();
        let asset = read(&dir, &mine[0].file_path);
        mine[0].definition.scale = 2.0;

        let result = store.save(dir.path(), &mut mine);

        assert!(matches!(result, Err(MeshStoreError::RegistryParse { .. })));
        assert_eq!(read(&dir, registry), "[ broken");
        assert_eq!(read(&dir, &mine[0].file_path), asset);
    }

    #[test]
    fn test_save_never_overwrites_unparsable_file_and_keeps_its_line() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0), entry(2, 1.0)]);
        let broken = mine[0].file_path.clone();
        fs::write(dir.path().join(&broken), "( broken").unwrap();
        mine[0].definition.scale = 2.0;

        let report = store.save(dir.path(), &mut mine).unwrap();

        assert!(matches!(
            report.errors.as_slice(),
            [MeshStoreError::UnreadableFile { .. }]
        ));
        assert_eq!(read(&dir, &broken), "( broken");

        // A fresh session cannot load it, but must keep it registered.
        let mut fresh = MeshStore::new(MeshKind::Object);
        let (mut entries, load) = fresh.load(dir.path()).unwrap();
        assert_eq!(load.warnings.len(), 1);
        entries[0].definition.scale = 5.0;
        fresh.save(dir.path(), &mut entries).unwrap();
        assert!(read(&dir, "data/object_mesh_registry.ron").contains(&broken));
    }

    // Merge rules ported from the former `objects_sync` module.

    #[test]
    fn test_save_adopts_entry_added_on_disk() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        external(&dir, MeshKind::Object, |e| e.push(entry(2, 1.0)));

        store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(mine.len(), 2);
        assert_eq!(disk(&dir, MeshKind::Object).len(), 2);
    }

    #[test]
    fn test_save_keeps_builder_addition_and_deletion() {
        let (dir, mut store, _) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        let mut mine = vec![entry(3, 1.0)];

        store.save(dir.path(), &mut mine).unwrap();
        store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(disk(&dir, MeshKind::Object), mine);
    }

    #[test]
    fn test_save_drops_untouched_entry_removed_on_disk() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        external(&dir, MeshKind::Object, Vec::clear);

        store.save(dir.path(), &mut mine).unwrap();

        assert!(mine.is_empty());
        assert!(disk(&dir, MeshKind::Object).is_empty());
    }

    #[test]
    fn test_save_keeps_registered_entry_whose_file_was_removed() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        fs::remove_file(dir.path().join(&mine[0].file_path)).unwrap();

        let report = store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(mine.len(), 1);
        assert!(matches!(
            report.errors.as_slice(),
            [MeshStoreError::MissingFile(_)]
        ));
        assert!(!dir.path().join(&mine[0].file_path).exists());
    }

    #[test]
    fn test_save_entry_leaves_other_pending_changes_unsaved() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0), entry(2, 1.0)]);
        mine[0].definition.scale = 2.0;
        mine[1].definition.scale = 3.0;

        store.save_entry(dir.path(), &mut mine, 1).unwrap();

        let saved = disk(&dir, MeshKind::Object);
        assert_eq!(saved[0].definition.scale, 2.0);
        assert_eq!(saved[1].definition.scale, 1.0);
        assert_eq!(mine[1].definition.scale, 3.0);
        store.save(dir.path(), &mut mine).unwrap();
        assert_eq!(disk(&dir, MeshKind::Object)[1].definition.scale, 3.0);
    }

    #[test]
    fn test_save_new_entry_gets_unused_path() {
        let (dir, mut store, mut mine) = loaded(
            MeshKind::Creature,
            &[entry_at(1, 1.0, "assets/creatures/wolf.ron")],
        );
        let mut wolf = entry_at(2, 2.0, "");
        wolf.name = "Wolf".to_string();
        wolf.definition.name = "Wolf".to_string();
        mine.push(wolf);

        store.save(dir.path(), &mut mine).unwrap();

        assert_eq!(mine[1].file_path, "assets/creatures/wolf_2.ron");
        assert_eq!(disk(&dir, MeshKind::Creature)[0].definition.scale, 1.0);
    }

    #[test]
    fn test_save_rejects_paths_outside_the_campaign() {
        let dir = tempfile::tempdir().unwrap();
        let campaign = dir.path().join("campaign");
        let mut entries = vec![entry_at(1, 1.0, "../escape.ron")];

        let report = MeshStore::new(MeshKind::Object)
            .save(&campaign, &mut entries)
            .unwrap();

        assert!(!report.errors.is_empty());
        assert!(!dir.path().join("escape.ron").exists());
    }

    #[test]
    fn test_save_duplicate_ids_writes_nothing() {
        let (dir, mut store, mut mine) = loaded(MeshKind::Object, &[entry(1, 1.0)]);
        mine.push(entry_at(1, 2.0, "assets/meshes/objects/other.ron"));

        let result = store.save(dir.path(), &mut mine);

        assert!(matches!(
            result,
            Err(MeshStoreError::DuplicateId { id: 1, .. })
        ));
        assert!(!dir.path().join("assets/meshes/objects/other.ron").exists());
    }

    #[test]
    fn test_save_without_entries_creates_no_registry() {
        let dir = tempfile::tempdir().unwrap();

        MeshStore::new(MeshKind::Object)
            .save(dir.path(), &mut Vec::new())
            .unwrap();

        assert!(!dir.path().join("data/object_mesh_registry.ron").exists());
    }
}
