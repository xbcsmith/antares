// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Creature asset persistence for the campaign builder.
//!
//! Active persistence model:
//! - The creature registry (`data/creatures.ron` unless the campaign's
//!   `creatures_file` says otherwise) stores `Vec<CreatureReference>`.
//! - `assets/creatures/*.ron` stores one `CreatureDefinition` per file.
//!
//! Legacy compatibility guard:
//! - If the registry is detected as inline `Vec<CreatureDefinition>`,
//!   operations return `LegacyInlineRegistryDetected` until migrated.

use crate::asset_refs::find_asset_references;
use crate::mesh_store::MeshKind;
use antares::domain::types::CreatureId;
use antares::domain::visual::{CreatureDefinition, CreatureReference};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors that can occur during creature asset operations
#[derive(Error, Debug)]
pub enum CreatureAssetError {
    #[error("I/O error: {0}")]
    IoError(#[from] io::Error),

    #[error("RON serialization error: {0}")]
    SerializationError(#[from] ron::Error),

    #[error("RON deserialization error: {0}")]
    DeserializationError(String),

    #[error("Creature '{0}' not found")]
    CreatureNotFound(String),

    #[error("Campaign directory not found: {0:?}")]
    CampaignNotFound(PathBuf),

    #[error("Creature '{0}' already exists")]
    CreatureExists(String),

    #[error(
        "Legacy creature registry format detected in {} ({count} inline definitions). Run migrate_legacy_inline_registry() first",
        .path.display()
    )]
    LegacyInlineRegistryDetected { path: PathBuf, count: usize },
}

/// Manages creature asset files within a campaign
///
/// Provides high-level operations for creature file management including
/// save, load, list, delete, and duplicate functionality.
#[derive(Debug, Clone)]
pub struct CreatureAssetManager {
    campaign_dir: PathBuf,
    /// Campaign-relative path of the creature registry.
    registry_path: String,
}

impl CreatureAssetManager {
    /// Creates a creature asset manager rooted at a campaign directory, using
    /// the default registry `data/creatures.ron`.
    pub fn new(campaign_dir: PathBuf) -> Self {
        Self {
            campaign_dir,
            registry_path: MeshKind::Creature.default_registry_path().to_string(),
        }
    }

    /// Uses the campaign's `creatures_file` as the registry. An empty path
    /// keeps the current one.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creature_assets::CreatureAssetManager;
    /// use std::path::PathBuf;
    ///
    /// let manager = CreatureAssetManager::new(PathBuf::from("data/test_campaign"))
    ///     .with_registry_path("data/beasts.ron");
    /// assert!(manager.list_creature_stubs().unwrap().is_empty());
    /// ```
    pub fn with_registry_path(mut self, registry_path: &str) -> Self {
        if !registry_path.is_empty() {
            self.registry_path = registry_path.to_string();
        }
        self
    }

    fn registry_file(&self) -> PathBuf {
        self.campaign_dir.join(&self.registry_path)
    }

    fn creature_assets_dir(&self) -> PathBuf {
        self.campaign_dir.join("assets").join("creatures")
    }

    fn ensure_reference_storage_dirs(&self) -> Result<(), CreatureAssetError> {
        if let Some(parent) = self.registry_file().parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir_all(self.creature_assets_dir())?;
        Ok(())
    }

    fn creature_asset_path(&self, relative_path: &str) -> PathBuf {
        self.campaign_dir.join(relative_path)
    }

    fn default_filepath_for_creature(creature: &CreatureDefinition) -> String {
        let base = sanitize_creature_filename(&creature.name);
        let file_stem = if base.is_empty() {
            format!("creature_{}", creature.id)
        } else {
            base
        };
        format!("assets/creatures/{}.ron", file_stem)
    }

    fn allocate_unique_filepath(
        &self,
        creature: &CreatureDefinition,
        registry: &[CreatureReference],
    ) -> String {
        let preferred = Self::default_filepath_for_creature(creature);
        if !registry.iter().any(|r| r.filepath == preferred) {
            return preferred;
        }

        let base = sanitize_creature_filename(&creature.name);
        let stem = if base.is_empty() {
            format!("creature_{}", creature.id)
        } else {
            base
        };

        let with_id = format!("assets/creatures/{}_{}.ron", stem, creature.id);
        if !registry.iter().any(|r| r.filepath == with_id) {
            return with_id;
        }

        for n in 1..=1000 {
            let candidate = format!("assets/creatures/{}_{}_{}.ron", stem, creature.id, n);
            if !registry.iter().any(|r| r.filepath == candidate) {
                return candidate;
            }
        }

        format!("assets/creatures/creature_{}_fallback.ron", creature.id)
    }

    fn load_registry_references(&self) -> Result<Vec<CreatureReference>, CreatureAssetError> {
        let registry_file = self.registry_file();
        if !registry_file.exists() {
            return Ok(Vec::new());
        }

        let contents = fs::read_to_string(&registry_file)?;
        if contents.trim().is_empty() {
            return Ok(Vec::new());
        }

        if let Ok(references) = ron::from_str::<Vec<CreatureReference>>(&contents) {
            return Ok(references);
        }

        if let Ok(legacy_inline) = ron::from_str::<Vec<CreatureDefinition>>(&contents) {
            return Err(CreatureAssetError::LegacyInlineRegistryDetected {
                path: registry_file,
                count: legacy_inline.len(),
            });
        }

        ron::from_str::<Vec<CreatureReference>>(&contents)
            .map_err(|e| CreatureAssetError::DeserializationError(e.to_string()))
    }

    fn write_registry_references(
        &self,
        references: &[CreatureReference],
    ) -> Result<(), CreatureAssetError> {
        self.ensure_reference_storage_dirs()?;

        let pretty = ron::ser::PrettyConfig::new()
            .struct_names(false)
            .enumerate_arrays(true)
            .separate_tuple_members(true)
            .depth_limit(2);
        let content = ron::ser::to_string_pretty(references, pretty)?;
        fs::write(self.registry_file(), content)?;
        Ok(())
    }

    fn write_creature_asset(
        &self,
        relative_path: &str,
        creature: &CreatureDefinition,
    ) -> Result<(), CreatureAssetError> {
        self.ensure_reference_storage_dirs()?;
        let asset_path = self.creature_asset_path(relative_path);
        if let Some(parent) = asset_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let content = ron::ser::to_string_pretty(creature, ron::ser::PrettyConfig::new())?;
        fs::write(asset_path, content)?;
        Ok(())
    }

    fn read_creature_asset(
        &self,
        reference: &CreatureReference,
    ) -> Result<CreatureDefinition, CreatureAssetError> {
        let asset_path = self.creature_asset_path(&reference.filepath);
        let content = fs::read_to_string(&asset_path).map_err(|e| {
            CreatureAssetError::DeserializationError(format!(
                "Failed to read creature asset {}: {}",
                asset_path.display(),
                e
            ))
        })?;

        let mut creature = ron::from_str::<CreatureDefinition>(&content)
            .map_err(|e| CreatureAssetError::DeserializationError(e.to_string()))?;

        // Registry metadata is authoritative for reference-backed loads.
        creature.id = reference.id;
        creature.name = reference.name.clone();

        Ok(creature)
    }

    /// Converts a legacy inline `Vec<CreatureDefinition>` registry into the
    /// current reference-backed format.
    pub fn migrate_legacy_inline_registry(&self) -> Result<usize, CreatureAssetError> {
        let registry_file = self.registry_file();
        if !registry_file.exists() {
            return Ok(0);
        }

        let contents = fs::read_to_string(&registry_file)?;
        if contents.trim().is_empty() {
            return Ok(0);
        }

        if ron::from_str::<Vec<CreatureReference>>(&contents).is_ok() {
            return Ok(0);
        }

        let legacy_creatures = ron::from_str::<Vec<CreatureDefinition>>(&contents)
            .map_err(|e| CreatureAssetError::DeserializationError(e.to_string()))?;

        self.ensure_reference_storage_dirs()?;

        let mut references = Vec::with_capacity(legacy_creatures.len());
        for creature in legacy_creatures {
            let filepath = self.allocate_unique_filepath(&creature, &references);
            self.write_creature_asset(&filepath, &creature)?;
            references.push(CreatureReference {
                id: creature.id,
                name: creature.name,
                filepath,
            });
        }

        self.write_registry_references(&references)?;
        Ok(references.len())
    }

    /// Saves or updates a creature in the reference-backed registry.
    pub fn save_creature(&self, creature: &CreatureDefinition) -> Result<(), CreatureAssetError> {
        let mut references = self.load_registry_references()?;

        let existing_index = references.iter().position(|r| r.id == creature.id);
        let filepath = if let Some(idx) = existing_index {
            references[idx].filepath.clone()
        } else {
            self.allocate_unique_filepath(creature, &references)
        };

        self.write_creature_asset(&filepath, creature)?;

        if let Some(idx) = existing_index {
            references[idx].name = creature.name.clone();
            references[idx].filepath = filepath;
        } else {
            references.push(CreatureReference {
                id: creature.id,
                name: creature.name.clone(),
                filepath,
            });
        }

        references.sort_by_key(|r| r.id);
        self.write_registry_references(&references)
    }

    /// Saves or updates a creature in the registry using an explicit relative asset path.
    pub(crate) fn save_creature_at_path(
        &self,
        relative_path: &str,
        creature: &CreatureDefinition,
    ) -> Result<(), CreatureAssetError> {
        let mut references = self.load_registry_references()?;
        self.write_creature_asset(relative_path, creature)?;

        if let Some(idx) = references.iter().position(|r| r.id == creature.id) {
            references[idx].name = creature.name.clone();
            references[idx].filepath = relative_path.to_string();
        } else {
            references.push(CreatureReference {
                id: creature.id,
                name: creature.name.clone(),
                filepath: relative_path.to_string(),
            });
        }

        references.sort_by_key(|r| r.id);
        self.write_registry_references(&references)
    }

    /// Loads a creature by ID from the reference-backed registry.
    pub fn load_creature(
        &self,
        creature_id: CreatureId,
    ) -> Result<CreatureDefinition, CreatureAssetError> {
        let references = self.load_registry_references()?;
        let reference = references
            .iter()
            .find(|r| r.id == creature_id)
            .ok_or_else(|| CreatureAssetError::CreatureNotFound(creature_id.to_string()))?;

        self.read_creature_asset(reference)
    }

    /// Loads all creatures in registry order.
    pub fn load_all_creatures(&self) -> Result<Vec<CreatureDefinition>, CreatureAssetError> {
        let references = self.load_registry_references()?;
        let mut creatures = Vec::with_capacity(references.len());
        for reference in &references {
            creatures.push(self.read_creature_asset(reference)?);
        }
        Ok(creatures)
    }

    /// Lists creature names from the registry.
    pub fn list_creatures(&self) -> Result<Vec<String>, CreatureAssetError> {
        let references = self.load_registry_references()?;
        Ok(references.into_iter().map(|r| r.name).collect())
    }

    /// Returns `(id, name)` pairs for every creature in the registry without
    /// reading individual creature asset files.
    ///
    /// Use this instead of [`load_all_creatures`] whenever only IDs and names
    /// are needed (e.g. autocomplete dropdowns, ID-range suggestions).
    /// It performs exactly one file read regardless of creature count.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::creature_assets::CreatureAssetManager;
    /// use std::path::PathBuf;
    ///
    /// let manager = CreatureAssetManager::new(PathBuf::from("data/test_campaign"));
    /// // Returns an empty vec when no campaign is open
    /// let stubs = manager.list_creature_stubs().unwrap_or_default();
    /// assert!(stubs.iter().all(|(id, _)| *id > 0));
    /// ```
    pub fn list_creature_stubs(&self) -> Result<Vec<(CreatureId, String)>, CreatureAssetError> {
        let references = self.load_registry_references()?;
        Ok(references.into_iter().map(|r| (r.id, r.name)).collect())
    }

    /// Deletes a creature and removes its registry entry, asset file, and exclusive textures.
    ///
    /// This method performs a complete cleanup of all files associated with the
    /// creature, respecting shared resources:
    ///
    /// - Texture files referenced by the creature's meshes are deleted only when no
    ///   remaining campaign RON file mentions them. This covers other creatures
    ///   as well as item, furniture, landscape, object and terrain data. If the
    ///   campaign files cannot all be read, textures are kept and an error is
    ///   returned after the creature has been unregistered.
    ///
    /// # Errors
    ///
    /// Returns [`CreatureAssetError::CreatureNotFound`] when `creature_id` has no
    /// registry entry. Other errors are returned for I/O or serialization failures.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use campaign_builder::creature_assets::CreatureAssetManager;
    /// use std::path::PathBuf;
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let manager = CreatureAssetManager::new(PathBuf::from("data/test_campaign"));
    /// manager.delete_creature(42)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn delete_creature(&self, creature_id: CreatureId) -> Result<(), CreatureAssetError> {
        let mut references = self.load_registry_references()?;

        let idx = references
            .iter()
            .position(|r| r.id == creature_id)
            .ok_or_else(|| CreatureAssetError::CreatureNotFound(creature_id.to_string()))?;

        let removed = references.remove(idx);

        // Collect texture paths from the creature being deleted BEFORE updating the
        // registry or removing the asset file so we still have access to the file.
        let deleted_texture_paths: HashSet<String> = {
            let asset_path = self.creature_asset_path(&removed.filepath);
            if asset_path.exists() {
                match fs::read_to_string(&asset_path)
                    .ok()
                    .and_then(|c| ron::from_str::<CreatureDefinition>(&c).ok())
                {
                    Some(creature) => creature
                        .meshes
                        .iter()
                        .filter_map(|m| m.texture_path.clone())
                        .collect(),
                    None => HashSet::new(),
                }
            } else {
                HashSet::new()
            }
        };

        // Persist the updated registry (without the deleted entry).
        self.write_registry_references(&references)?;

        // Other creatures, the other kinds of mesh registry and other campaign
        // data may share the asset file or its textures, so only delete what no
        // remaining RON file mentions.
        let references = find_asset_references(&self.campaign_dir)?;
        let normalize = |path: &str| path.strip_prefix("./").unwrap_or(path).to_string();
        let asset_key = normalize(&removed.filepath);
        let delete_asset = !references.contains_key(&asset_key);
        if delete_asset {
            let asset_path = self.creature_asset_path(&removed.filepath);
            if asset_path.exists() {
                fs::remove_file(asset_path)?;
            }
        }

        for texture_path in &deleted_texture_paths {
            let used_elsewhere = references
                .get(&normalize(texture_path))
                .is_some_and(|files| {
                    files
                        .iter()
                        .any(|file| !(delete_asset && file == Path::new(&asset_key)))
                });
            // The asset file survives, so it still needs its textures.
            if used_elsewhere || !delete_asset {
                continue;
            }
            let full_path = self.campaign_dir.join(texture_path);
            if full_path.exists() {
                fs::remove_file(full_path)?;
            }
        }

        Ok(())
    }

    /// Duplicates a creature into a new creature ID and name.
    pub fn duplicate_creature(
        &self,
        source_id: CreatureId,
        new_id: CreatureId,
        new_name: String,
    ) -> Result<CreatureDefinition, CreatureAssetError> {
        let mut duplicate = self.load_creature(source_id)?;
        if self.has_creature(new_id)? {
            return Err(CreatureAssetError::CreatureExists(new_id.to_string()));
        }

        duplicate.id = new_id;
        duplicate.name = new_name;
        self.save_creature(&duplicate)?;

        Ok(duplicate)
    }

    /// Returns true if the creature ID exists in the registry.
    pub fn has_creature(&self, creature_id: CreatureId) -> Result<bool, CreatureAssetError> {
        let references = self.load_registry_references()?;
        Ok(references.iter().any(|r| r.id == creature_id))
    }

    /// Returns the next available creature ID.
    pub fn next_creature_id(&self) -> Result<CreatureId, CreatureAssetError> {
        let references = self.load_registry_references()?;
        let max_id = references.iter().map(|r| r.id).max().unwrap_or(0);
        Ok(max_id + 1)
    }
}

pub(crate) fn sanitize_creature_filename(name: &str) -> String {
    let mut sanitized = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();

    while sanitized.contains("__") {
        sanitized = sanitized.replace("__", "_");
    }

    sanitized.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashSet;
    use tempfile::TempDir;

    fn create_test_creature(id: CreatureId, name: &str) -> CreatureDefinition {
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
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        }
    }

    fn create_test_creature_with_texture(
        id: CreatureId,
        name: &str,
        texture_relative_path: &str,
    ) -> CreatureDefinition {
        use antares::domain::visual::{MeshDefinition, MeshTransform};

        let mesh = MeshDefinition {
            name: Some("body".to_string()),
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: Some(texture_relative_path.to_string()),
        };

        CreatureDefinition {
            id,
            name: name.to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        }
    }

    fn read_registry(campaign_dir: &Path) -> Vec<CreatureReference> {
        let path = campaign_dir.join("data/creatures.ron");
        let content = fs::read_to_string(path).unwrap();
        ron::from_str::<Vec<CreatureReference>>(&content).unwrap()
    }

    #[test]
    fn test_save_and_load_creature_uses_reference_backed_files() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        let creature = create_test_creature(1, "Test Creature");
        manager.save_creature(&creature).unwrap();

        let registry = read_registry(temp_dir.path());
        assert_eq!(registry.len(), 1);
        assert_eq!(registry[0].id, 1);
        assert_eq!(registry[0].name, "Test Creature");

        let asset_file = temp_dir.path().join(&registry[0].filepath);
        assert!(asset_file.exists(), "creature asset file should be written");

        let loaded = manager.load_creature(1).unwrap();
        assert_eq!(loaded.id, 1);
        assert_eq!(loaded.name, "Test Creature");
    }

    #[test]
    fn test_round_trip_multiple_creatures_and_registry_integrity() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        manager
            .save_creature(&create_test_creature(1, "Goblin"))
            .unwrap();
        manager
            .save_creature(&create_test_creature(2, "Orc"))
            .unwrap();
        manager
            .save_creature(&create_test_creature(3, "Troll"))
            .unwrap();

        let loaded = manager.load_all_creatures().unwrap();
        assert_eq!(loaded.len(), 3);

        let ids: HashSet<CreatureId> = loaded.into_iter().map(|c| c.id).collect();
        assert!(ids.contains(&1));
        assert!(ids.contains(&2));
        assert!(ids.contains(&3));

        let registry = read_registry(temp_dir.path());
        assert_eq!(registry.len(), 3);
        for reference in &registry {
            assert!(
                temp_dir.path().join(&reference.filepath).exists(),
                "asset path from registry must exist: {}",
                reference.filepath
            );
        }
    }

    #[test]
    fn test_delete_creature_removes_registry_entry_and_asset_file() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        manager
            .save_creature(&create_test_creature(1, "Goblin"))
            .unwrap();
        let registry_before = read_registry(temp_dir.path());
        let asset = temp_dir.path().join(&registry_before[0].filepath);
        assert!(asset.exists());

        manager.delete_creature(1).unwrap();

        let registry_after = read_registry(temp_dir.path());
        assert!(registry_after.is_empty());
        assert!(!asset.exists());
    }

    #[test]
    fn test_duplicate_creature_creates_new_registry_entry_and_asset_file() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        manager
            .save_creature(&create_test_creature(7, "Original"))
            .unwrap();

        let duplicate = manager
            .duplicate_creature(7, 8, "Original Copy".to_string())
            .unwrap();
        assert_eq!(duplicate.id, 8);
        assert_eq!(duplicate.name, "Original Copy");

        let registry = read_registry(temp_dir.path());
        assert_eq!(registry.len(), 2);
        assert!(registry.iter().any(|r| r.id == 7));
        assert!(registry.iter().any(|r| r.id == 8));
    }

    #[test]
    fn test_legacy_inline_registry_detection_guard() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());
        fs::create_dir_all(temp_dir.path().join("data")).unwrap();

        let legacy = vec![create_test_creature(1, "Legacy Goblin")];
        let legacy_content =
            ron::ser::to_string_pretty(&legacy, ron::ser::PrettyConfig::new()).unwrap();
        fs::write(temp_dir.path().join("data/creatures.ron"), legacy_content).unwrap();

        let result = manager.load_all_creatures();
        assert!(matches!(
            result,
            Err(CreatureAssetError::LegacyInlineRegistryDetected { count: 1, .. })
        ));
    }

    #[test]
    fn test_migrate_legacy_inline_registry_to_reference_model() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());
        fs::create_dir_all(temp_dir.path().join("data")).unwrap();

        let legacy = vec![
            create_test_creature(1, "Legacy Goblin"),
            create_test_creature(2, "Legacy Orc"),
        ];
        let legacy_content =
            ron::ser::to_string_pretty(&legacy, ron::ser::PrettyConfig::new()).unwrap();
        fs::write(temp_dir.path().join("data/creatures.ron"), legacy_content).unwrap();

        let migrated = manager.migrate_legacy_inline_registry().unwrap();
        assert_eq!(migrated, 2);

        let loaded = manager.load_all_creatures().unwrap();
        assert_eq!(loaded.len(), 2);

        let registry = read_registry(temp_dir.path());
        assert_eq!(registry.len(), 2);
        assert!(
            temp_dir.path().join(&registry[0].filepath).exists(),
            "first migrated asset file should exist"
        );
        assert!(
            temp_dir.path().join(&registry[1].filepath).exists(),
            "second migrated asset file should exist"
        );
    }

    #[test]
    fn test_next_creature_id_and_has_creature_with_reference_registry() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        assert_eq!(manager.next_creature_id().unwrap(), 1);
        assert!(!manager.has_creature(1).unwrap());

        manager
            .save_creature(&create_test_creature(5, "Five"))
            .unwrap();
        manager
            .save_creature(&create_test_creature(11, "Eleven"))
            .unwrap();

        assert!(manager.has_creature(5).unwrap());
        assert!(manager.has_creature(11).unwrap());
        assert!(!manager.has_creature(4).unwrap());
        assert_eq!(manager.next_creature_id().unwrap(), 12);
    }

    #[test]
    fn test_load_all_creatures_supports_shared_asset_filepath_aliasing() {
        let temp_dir = TempDir::new().unwrap();
        let campaign_dir = temp_dir.path();
        let manager = CreatureAssetManager::new(campaign_dir.to_path_buf());

        fs::create_dir_all(campaign_dir.join("data")).unwrap();
        fs::create_dir_all(campaign_dir.join("assets/creatures")).unwrap();

        let shared_creature = create_test_creature(12, "Wolf");
        let shared_content =
            ron::ser::to_string_pretty(&shared_creature, ron::ser::PrettyConfig::new()).unwrap();
        fs::write(
            campaign_dir.join("assets/creatures/wolf.ron"),
            shared_content,
        )
        .unwrap();

        let references = vec![
            CreatureReference {
                id: 4,
                name: "DireWolf".to_string(),
                filepath: "assets/creatures/wolf.ron".to_string(),
            },
            CreatureReference {
                id: 5,
                name: "DireWolfLeader".to_string(),
                filepath: "assets/creatures/wolf.ron".to_string(),
            },
            CreatureReference {
                id: 12,
                name: "Wolf".to_string(),
                filepath: "assets/creatures/wolf.ron".to_string(),
            },
        ];

        let registry_content =
            ron::ser::to_string_pretty(&references, ron::ser::PrettyConfig::new()).unwrap();
        fs::write(campaign_dir.join("data/creatures.ron"), registry_content).unwrap();

        let creatures = manager.load_all_creatures().unwrap();
        assert_eq!(creatures.len(), 3);
        assert!(creatures.iter().any(|c| c.id == 4 && c.name == "DireWolf"));
        assert!(
            creatures
                .iter()
                .any(|c| c.id == 5 && c.name == "DireWolfLeader")
        );
        assert!(creatures.iter().any(|c| c.id == 12 && c.name == "Wolf"));
    }

    #[test]
    fn test_delete_creature_also_removes_exclusive_texture_file() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        // Simulate a texture file placed by the importer.
        let texture_relative = "assets/textures/imported/goblin/body.png";
        let texture_abs = temp_dir.path().join(texture_relative);
        fs::create_dir_all(texture_abs.parent().unwrap()).unwrap();
        fs::write(&texture_abs, b"fake png data").unwrap();
        assert!(texture_abs.exists());

        let creature = create_test_creature_with_texture(1, "Goblin", texture_relative);
        manager.save_creature(&creature).unwrap();

        manager.delete_creature(1).unwrap();

        let registry = read_registry(temp_dir.path());
        assert!(registry.is_empty(), "registry must be empty after deletion");
        assert!(
            !texture_abs.exists(),
            "exclusive texture must be removed when the creature is deleted"
        );
    }

    #[test]
    fn test_delete_creature_preserves_texture_shared_with_another_creature() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        // Both creatures reference the same texture path.
        let shared_texture = "assets/textures/imported/shared/skin.png";
        let texture_abs = temp_dir.path().join(shared_texture);
        fs::create_dir_all(texture_abs.parent().unwrap()).unwrap();
        fs::write(&texture_abs, b"shared texture data").unwrap();

        let goblin = create_test_creature_with_texture(1, "Goblin", shared_texture);
        let orc = create_test_creature_with_texture(2, "Orc", shared_texture);
        manager.save_creature(&goblin).unwrap();
        manager.save_creature(&orc).unwrap();

        // Delete Goblin only — Orc still references the same texture.
        manager.delete_creature(1).unwrap();

        let registry = read_registry(temp_dir.path());
        assert_eq!(registry.len(), 1, "Orc must remain in registry");
        assert_eq!(registry[0].id, 2);
        assert!(
            texture_abs.exists(),
            "shared texture must not be removed while Orc still references it"
        );
    }

    #[test]
    fn test_delete_creature_preserves_aliased_ron_file() {
        // When two registry entries share the same .ron filepath, deleting one
        // must NOT delete the .ron file because the other entry still needs it.
        let temp_dir = TempDir::new().unwrap();
        let campaign_dir = temp_dir.path();
        let manager = CreatureAssetManager::new(campaign_dir.to_path_buf());

        fs::create_dir_all(campaign_dir.join("data")).unwrap();
        fs::create_dir_all(campaign_dir.join("assets/creatures")).unwrap();

        let shared_creature = create_test_creature(12, "Wolf");
        let shared_content =
            ron::ser::to_string_pretty(&shared_creature, ron::ser::PrettyConfig::new()).unwrap();
        let shared_filepath = "assets/creatures/wolf.ron";
        fs::write(campaign_dir.join(shared_filepath), shared_content).unwrap();

        let references = vec![
            CreatureReference {
                id: 4,
                name: "DireWolf".to_string(),
                filepath: shared_filepath.to_string(),
            },
            CreatureReference {
                id: 5,
                name: "DireWolfLeader".to_string(),
                filepath: shared_filepath.to_string(),
            },
        ];
        let registry_content =
            ron::ser::to_string_pretty(&references, ron::ser::PrettyConfig::new()).unwrap();
        fs::write(campaign_dir.join("data/creatures.ron"), registry_content).unwrap();

        // Delete creature 4 (DireWolf). Creature 5 (DireWolfLeader) still
        // references the same .ron file so it must not be deleted.
        manager.delete_creature(4).unwrap();

        let registry_after = read_registry(campaign_dir);
        assert_eq!(registry_after.len(), 1, "only DireWolfLeader should remain");
        assert_eq!(registry_after[0].id, 5);
        assert!(
            campaign_dir.join(shared_filepath).exists(),
            "shared .ron file must not be deleted while DireWolfLeader still references it"
        );
    }

    #[test]
    fn test_list_creature_stubs_returns_id_name_pairs() {
        let temp_dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());
        manager
            .save_creature(&create_test_creature(1, "Goblin"))
            .unwrap();
        manager
            .save_creature(&create_test_creature(2, "Orc"))
            .unwrap();

        let stubs = manager.list_creature_stubs().unwrap();
        assert_eq!(stubs.len(), 2);
        assert!(stubs.contains(&(1, "Goblin".to_string())));
        assert!(stubs.contains(&(2, "Orc".to_string())));
    }

    #[test]
    fn test_list_creature_stubs_does_not_read_asset_files() {
        // Verify stubs work even when the registry has an entry whose .ron file
        // is absent (i.e. no individual file I/O is attempted).
        let temp_dir = TempDir::new().unwrap();
        let campaign_dir = temp_dir.path();
        let manager = CreatureAssetManager::new(campaign_dir.to_path_buf());

        // Write a registry that references a non-existent asset file.
        fs::create_dir_all(campaign_dir.join("data")).unwrap();
        let registry_content =
            r#"[(id: 99, name: "Ghost", filepath: "assets/creatures/ghost.ron")]"#;
        fs::write(campaign_dir.join("data/creatures.ron"), registry_content).unwrap();

        // list_creature_stubs must succeed (no file I/O for the .ron asset).
        let stubs = manager.list_creature_stubs().unwrap();
        assert_eq!(stubs.len(), 1);
        assert_eq!(stubs[0], (99, "Ghost".to_string()));

        // load_all_creatures must fail (the .ron asset file is missing).
        assert!(manager.load_all_creatures().is_err());
    }

    #[test]
    fn test_delete_creature_keeps_texture_used_by_another_mesh_kind() {
        let dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(dir.path().to_path_buf());
        let texture = "assets/textures/shared.png";
        fs::create_dir_all(dir.path().join("assets/textures")).unwrap();
        fs::create_dir_all(dir.path().join("assets/items")).unwrap();
        fs::write(dir.path().join(texture), b"png").unwrap();
        fs::write(
            dir.path().join("assets/items/sword.ron"),
            format!("(texture_path: Some(\"{texture}\"))"),
        )
        .unwrap();
        manager
            .save_creature(&create_test_creature_with_texture(1, "Wolf", texture))
            .unwrap();

        manager.delete_creature(1).unwrap();

        assert!(dir.path().join(texture).exists());
        assert!(!dir.path().join("assets/creatures/wolf.ron").exists());
    }

    #[test]
    fn test_delete_creature_keeps_file_registered_as_another_mesh_kind() {
        let dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(dir.path().to_path_buf());
        let texture = "assets/textures/skin.png";
        fs::create_dir_all(dir.path().join("assets/textures")).unwrap();
        fs::write(dir.path().join(texture), b"png").unwrap();
        manager
            .save_creature(&create_test_creature_with_texture(1, "Statue", texture))
            .unwrap();
        fs::write(
            dir.path().join("data/object_mesh_registry.ron"),
            r#"[(id: 9, name: "Statue", filepath: "assets/creatures/statue.ron")]"#,
        )
        .unwrap();

        manager.delete_creature(1).unwrap();

        assert!(dir.path().join("assets/creatures/statue.ron").exists());
        assert!(dir.path().join(texture).exists());
        assert!(!manager.has_creature(1).unwrap());
    }

    #[test]
    fn test_custom_registry_path_is_used_for_save_and_delete() {
        let dir = TempDir::new().unwrap();
        let manager = CreatureAssetManager::new(dir.path().to_path_buf())
            .with_registry_path("content/beasts.ron");

        manager
            .save_creature(&create_test_creature(1, "Wolf"))
            .unwrap();

        assert!(dir.path().join("content/beasts.ron").exists());
        assert!(!dir.path().join("data/creatures.ron").exists());
        manager.delete_creature(1).unwrap();
        assert!(!manager.has_creature(1).unwrap());
    }
}
