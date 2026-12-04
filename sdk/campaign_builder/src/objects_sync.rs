// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Reconciles the Objects editor's in-memory entries with the files on disk.
//!
//! The Campaign Builder keeps every object definition in memory and writes them
//! all back on "Save Campaign". Without reconciliation, anything changed on
//! disk after the campaign was opened (a hand-edited `scale`, a newly
//! registered mesh) would be silently replaced by the stale in-memory copy.
//!
//! [`reconcile_with_disk`] performs a three-way merge between the in-memory
//! entries, the baseline (what the Builder last read or wrote) and the current
//! disk contents:
//!
//! - an entry edited in the Builder wins over the disk copy;
//! - an entry untouched in the Builder takes the disk copy;
//! - entries registered on disk since the baseline are adopted;
//! - untouched entries unregistered on disk since the baseline are dropped;
//! - entries deleted in the Builder stay deleted.

use crate::objects_editor::{load_object_entries_from_registry, ObjectEntry};
use antares::domain::world::object_mesh::ObjectMeshRegistryFile;
use std::collections::HashSet;
use std::path::Path;

/// Merges external disk changes into `entries`, using `baseline` to tell which
/// entries were edited in the Builder.
///
/// Returns `true` if `entries` was modified. When the registry is missing or
/// cannot be parsed, `entries` is left untouched and `false` is returned.
///
/// # Examples
///
/// ```
/// use campaign_builder::objects_sync::reconcile_with_disk;
///
/// let mut entries = Vec::new();
/// let changed = reconcile_with_disk(std::path::Path::new("/nonexistent"), &mut entries, &[]);
/// assert!(!changed);
/// ```
pub fn reconcile_with_disk(
    campaign_dir: &Path,
    entries: &mut Vec<ObjectEntry>,
    baseline: &[ObjectEntry],
) -> bool {
    let registry_path = campaign_dir.join("data/object_mesh_registry.ron");
    let Ok(registry) = ObjectMeshRegistryFile::load(&registry_path) else {
        return false;
    };
    let registered: HashSet<u32> = registry.entries.iter().map(|e| e.id).collect();
    let disk = load_object_entries_from_registry(campaign_dir);
    let merged = merge_entries(entries, baseline, &disk, &registered);
    let changed = merged != *entries;
    *entries = merged;
    changed
}

/// Pure three-way merge behind [`reconcile_with_disk`].
///
/// `registered` holds every ID listed in the on-disk registry, including those
/// whose asset file could not be read and are therefore absent from `disk`.
fn merge_entries(
    mine: &[ObjectEntry],
    baseline: &[ObjectEntry],
    disk: &[ObjectEntry],
    registered: &HashSet<u32>,
) -> Vec<ObjectEntry> {
    let find = |list: &[ObjectEntry], id: u32| list.iter().find(|e| e.id == id).cloned();

    let mut merged: Vec<ObjectEntry> = mine
        .iter()
        .filter_map(|entry| match find(baseline, entry.id) {
            // Untouched in the Builder: the disk is authoritative.
            Some(base) if base == *entry => match find(disk, entry.id) {
                Some(on_disk) => Some(on_disk),
                None => registered.contains(&entry.id).then(|| entry.clone()),
            },
            // New or edited in the Builder.
            _ => Some(entry.clone()),
        })
        .collect();

    let added_on_disk = disk
        .iter()
        .filter(|d| find(mine, d.id).is_none() && find(baseline, d.id).is_none());
    merged.extend(added_on_disk.cloned());
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::visual::CreatureDefinition;

    fn entry(id: u32, scale: f32) -> ObjectEntry {
        ObjectEntry {
            id,
            name: format!("Object {id}"),
            file_path: format!("assets/meshes/objects/object_{id}.ron"),
            definition: CreatureDefinition {
                id,
                name: format!("Object{id}"),
                scale,
                ..CreatureDefinition::default()
            },
        }
    }

    fn ids(list: &[ObjectEntry]) -> HashSet<u32> {
        list.iter().map(|e| e.id).collect()
    }

    #[test]
    fn test_merge_entries_untouched_entry_takes_disk_scale() {
        let base = vec![entry(1, 1.0)];
        let disk = vec![entry(1, 0.47)];
        let merged = merge_entries(&base, &base, &disk, &ids(&disk));
        assert_eq!(merged, disk);
    }

    #[test]
    fn test_merge_entries_builder_edit_wins_over_disk() {
        let base = vec![entry(1, 1.0)];
        let mine = vec![entry(1, 2.0)];
        let disk = vec![entry(1, 0.47)];
        let merged = merge_entries(&mine, &base, &disk, &ids(&disk));
        assert_eq!(merged, mine);
    }

    #[test]
    fn test_merge_entries_adopts_entry_added_on_disk() {
        let base = vec![entry(1, 1.0)];
        let disk = vec![entry(1, 1.0), entry(2, 1.0)];
        let merged = merge_entries(&base, &base, &disk, &ids(&disk));
        assert_eq!(merged, disk);
    }

    #[test]
    fn test_merge_entries_keeps_builder_addition_and_deletion() {
        let base = vec![entry(1, 1.0)];
        let mine = vec![entry(3, 1.0)];
        let merged = merge_entries(&mine, &base, &base, &ids(&base));
        assert_eq!(merged, mine);
    }

    #[test]
    fn test_merge_entries_drops_untouched_entry_removed_on_disk() {
        let base = vec![entry(1, 1.0)];
        let merged = merge_entries(&base, &base, &[], &HashSet::new());
        assert!(merged.is_empty());
    }

    #[test]
    fn test_merge_entries_keeps_registered_entry_with_unreadable_asset() {
        let base = vec![entry(1, 1.0)];
        let merged = merge_entries(&base, &base, &[], &ids(&base));
        assert_eq!(merged, base);
    }
}
