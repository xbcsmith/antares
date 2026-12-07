// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Item database - Loading and managing item definitions from RON files
//!
//! This module provides functionality to load item definitions from RON data files
//! and query them at runtime.
//!
//! # Architecture Reference
//!
//! See `docs/reference/architecture.md` Section 7.1-7.2 for data file specifications.

use crate::domain::items::types::Item;
use crate::domain::proficiency::ProficiencyDatabase;
use crate::domain::types::ItemId;
use crate::domain::visual::creature_database::CreatureDatabase;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use thiserror::Error;

// ===== Error Types =====

/// Errors that can occur when loading item data
#[derive(Error, Debug)]
pub enum ItemDatabaseError {
    #[error("Failed to read item data file: {0}")]
    ReadError(#[from] std::io::Error),

    #[error("Failed to parse RON data: {0}")]
    ParseError(#[from] ron::error::SpannedError),

    #[error("Item ID {0} not found in database")]
    ItemNotFound(ItemId),

    #[error("Duplicate item ID {0} detected")]
    DuplicateId(ItemId),

    #[error("Item ID {0} references unknown proficiency: {1}")]
    InvalidProficiency(ItemId, String),

    #[error("Item ID {item_id} produced invalid mesh descriptor: {message}")]
    InvalidMeshDescriptor { item_id: ItemId, message: String },

    #[error("Item ID {item_id} references unknown item mesh creature ID {creature_id}")]
    UnknownMeshOverride {
        /// Item whose `mesh_descriptor_override` references an unknown ID
        item_id: ItemId,
        /// The creature ID that was not found in the `ItemMeshDatabase`
        creature_id: u32,
    },
}

// ===== Item Database =====

/// Item database - stores all item definitions
///
/// # Examples
///
/// ```no_run
/// use antares::domain::items::ItemDatabase;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// // Load items from RON file
/// let db = ItemDatabase::load_from_file("data/items.ron")?;
///
/// // Query item by ID
/// if let Some(item) = db.get_item(1) {
///     println!("Found item: {}", item.name);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItemDatabase {
    /// All items indexed by ID
    items: HashMap<ItemId, Item>,
}

crate::impl_ron_database!(
    ItemDatabase,
    entity: Item,
    key: ItemId,
    error: ItemDatabaseError,
    field: items,
    id_of: |i: &Item| i.id,
    dup_err: ItemDatabaseError::DuplicateId,
    read_err: ItemDatabaseError::ReadError,
    parse_err: ItemDatabaseError::ParseError,
);

impl ItemDatabase {
    /// Create an empty item database
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::ItemDatabase;
    ///
    /// let db = ItemDatabase::new();
    /// assert_eq!(db.len(), 0);
    /// ```
    pub fn new() -> Self {
        Self {
            items: HashMap::new(),
        }
    }

    /// Add an item to the database
    ///
    /// # Arguments
    ///
    /// * `item` - Item to add
    ///
    /// # Errors
    ///
    /// Returns `ItemDatabaseError::DuplicateId` if item ID already exists
    pub fn add_item(&mut self, item: Item) -> Result<(), ItemDatabaseError> {
        if self.items.contains_key(&item.id) {
            return Err(ItemDatabaseError::DuplicateId(item.id));
        }
        self.items.insert(item.id, item);
        Ok(())
    }

    /// Get an item by ID
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::{ItemDatabase, Item, ItemType, WeaponData, WeaponClassification};
    /// use antares::domain::types::DiceRoll;
    ///
    /// let mut db = ItemDatabase::new();
    /// let club = Item {
    ///     id: 1,
    ///     name: "Club".to_string(),
    ///     item_type: ItemType::Weapon(WeaponData {
    ///         damage: DiceRoll::new(1, 3, 0),
    ///         bonus: 0,
    ///         hands_required: 1,
    ///         classification: WeaponClassification::Simple,
    ///     }),
    ///     base_cost: 1,
    ///     sell_cost: 0,
    ///     alignment_restriction: None,
    ///     constant_bonus: None,
    ///     temporary_bonus: None,
    ///     spell_effect: None,
    ///     max_charges: 0,
    ///     is_cursed: false,
    ///     icon_path: None,
    ///     tags: vec![],
    ///     mesh_descriptor_override: None,
    ///     mesh_id: None,
    /// };
    /// db.add_item(club).unwrap();
    ///
    /// assert!(db.get_item(1).is_some());
    /// assert!(db.get_item(99).is_none());
    /// ```
    pub fn get_item(&self, id: ItemId) -> Option<&Item> {
        self.items.get(&id)
    }

    /// Get all items in the database
    pub fn all_items(&self) -> Vec<&Item> {
        self.items.values().collect()
    }

    /// Get number of items in database
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Check if database is empty
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Check if an item exists in the database
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::{ItemDatabase, Item, ItemType, WeaponData, WeaponClassification};
    /// use antares::domain::types::DiceRoll;
    ///
    /// let mut db = ItemDatabase::new();
    /// let club = Item {
    ///     id: 1,
    ///     name: "Club".to_string(),
    ///     item_type: ItemType::Weapon(WeaponData {
    ///         damage: DiceRoll::new(1, 3, 0),
    ///         bonus: 0,
    ///         hands_required: 1,
    ///         classification: WeaponClassification::Simple,
    ///     }),
    ///     base_cost: 1,
    ///     sell_cost: 0,
    ///     alignment_restriction: None,
    ///     constant_bonus: None,
    ///     temporary_bonus: None,
    ///     spell_effect: None,
    ///     max_charges: 0,
    ///     is_cursed: false,
    ///     icon_path: None,
    ///     tags: vec![],
    ///     mesh_descriptor_override: None,
    ///     mesh_id: None,
    /// };
    /// db.add_item(club.clone()).unwrap();
    ///
    /// assert_eq!(db.all_items().len(), 1);
    /// assert!(db.has_item(&1));
    /// assert!(!db.has_item(&99));
    /// ```
    pub fn has_item(&self, id: &ItemId) -> bool {
        self.items.contains_key(id)
    }

    /// Validates that every item in the database produces a well-formed
    /// [`ItemMeshDescriptor`] and a valid [`CreatureDefinition`].
    ///
    /// Calls [`ItemMeshDescriptor::from_item`] for every loaded item and then
    /// calls [`CreatureDefinition::validate`] on the resulting definition.
    /// This catches configuration errors early — before the game engine tries
    /// to spawn the item mesh at runtime.
    ///
    /// # Errors
    ///
    /// Returns `ItemDatabaseError::InvalidMeshDescriptor` for the first item
    /// whose auto-generated [`CreatureDefinition`] fails validation.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::{ItemDatabase, Item, ItemType, WeaponData, WeaponClassification};
    /// use antares::domain::types::DiceRoll;
    ///
    /// let mut db = ItemDatabase::new();
    /// let sword = Item {
    ///     id: 1,
    ///     name: "Short Sword".to_string(),
    ///     item_type: ItemType::Weapon(WeaponData {
    ///         damage: DiceRoll::new(1, 6, 0),
    ///         bonus: 0,
    ///         hands_required: 1,
    ///         classification: WeaponClassification::MartialMelee,
    ///     }),
    ///     base_cost: 10,
    ///     sell_cost: 5,
    ///     alignment_restriction: None,
    ///     constant_bonus: None,
    ///     temporary_bonus: None,
    ///     spell_effect: None,
    ///     max_charges: 0,
    ///     is_cursed: false,
    ///     icon_path: None,
    ///     tags: vec![],
    ///     mesh_descriptor_override: None,
    ///     mesh_id: None,
    /// };
    /// db.add_item(sword).unwrap();
    /// assert!(db.validate_mesh_descriptors().is_ok());
    /// ```
    pub fn validate_mesh_descriptors(&self) -> Result<(), ItemDatabaseError> {
        use crate::domain::visual::item_mesh::ItemMeshDescriptor;

        for (id, item) in &self.items {
            let descriptor = ItemMeshDescriptor::from_item(item);
            let creature_def = descriptor.to_creature_definition();
            creature_def
                .validate()
                .map_err(|e| ItemDatabaseError::InvalidMeshDescriptor {
                    item_id: *id,
                    message: e.to_string(),
                })?;
        }
        Ok(())
    }

    /// Validate that each item's required proficiency (derived from classification) exists
    /// in the given `ProficiencyDatabase`.
    ///
    /// # Arguments
    ///
    /// * `prof_db` - Reference to the loaded `ProficiencyDatabase` for cross-reference validation
    ///
    /// # Errors
    ///
    /// Returns `ItemDatabaseError::InvalidProficiency` if any item references a proficiency that
    /// does not exist in `prof_db`.
    pub fn validate_with_proficiency_db(
        &self,
        prof_db: &ProficiencyDatabase,
    ) -> Result<(), ItemDatabaseError> {
        for (id, item) in &self.items {
            if let Some(prof) = item.required_proficiency() {
                if !prof_db.has(&prof) {
                    return Err(ItemDatabaseError::InvalidProficiency(*id, prof.clone()));
                }
            }
        }
        Ok(())
    }
}

// ===== ItemMeshDatabase =====

/// Thin wrapper around [`CreatureDatabase`] dedicated to item-mesh assets.
///
/// Item mesh RON files share the same [`CreatureDefinition`] format as creature
/// meshes.  A separate wrapper type prevents accidental mixing of creature IDs
/// (1–8999) with item mesh IDs (9000+) and provides a named type that the
/// campaign loader and SDK can pass around without confusion.
///
/// # Examples
///
/// ```
/// use antares::domain::items::database::ItemMeshDatabase;
///
/// let db = ItemMeshDatabase::new();
/// assert!(db.is_empty());
/// assert_eq!(db.count(), 0);
/// ```
#[derive(Debug, Clone, Default)]
pub struct ItemMeshDatabase {
    inner: CreatureDatabase,
}

impl ItemMeshDatabase {
    /// Creates a new, empty `ItemMeshDatabase`.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert!(db.is_empty());
    /// ```
    pub fn new() -> Self {
        Self {
            inner: CreatureDatabase::new(),
        }
    }

    /// Creates an `ItemMeshDatabase` by loading from a registry RON file.
    ///
    /// The registry file is a `Vec<CreatureReference>` (same format as
    /// `data/creatures.ron`) where each entry points at a per-item mesh file.
    ///
    /// # Arguments
    ///
    /// * `registry_path` - Path to the `item_mesh_registry.ron` file.
    /// * `campaign_root` - Root of the campaign directory; asset file paths in
    ///   the registry are resolved relative to this root.
    ///
    /// # Errors
    ///
    /// Returns `CreatureDatabaseError` (wrapped) if the registry or any asset
    /// file cannot be read or parsed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use antares::domain::items::database::ItemMeshDatabase;
    /// use std::path::Path;
    ///
    /// let db = ItemMeshDatabase::load_from_registry(
    ///     Path::new("data/test_campaign/data/item_mesh_registry.ron"),
    ///     Path::new("data/test_campaign"),
    /// ).unwrap();
    /// assert!(!db.is_empty());
    /// ```
    pub fn load_from_registry(
        registry_path: &std::path::Path,
        campaign_root: &std::path::Path,
    ) -> Result<Self, crate::domain::visual::creature_database::CreatureDatabaseError> {
        let inner = CreatureDatabase::load_from_registry(registry_path, campaign_root)?;
        Ok(Self { inner })
    }

    /// Returns a reference to the underlying [`CreatureDatabase`].
    ///
    /// Useful for querying mesh definitions directly via the creature API.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert!(db.as_creature_database().is_empty());
    /// ```
    pub fn as_creature_database(&self) -> &CreatureDatabase {
        &self.inner
    }

    /// Returns `true` if the database has no entries.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert!(db.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Returns the number of item mesh entries.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert_eq!(db.count(), 0);
    /// ```
    pub fn count(&self) -> usize {
        self.inner.count()
    }

    /// Returns `true` if a mesh entry with the given ID exists.
    ///
    /// # Arguments
    ///
    /// * `id` - Creature ID to look up (should be in the 9000+ range).
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert!(!db.has_mesh(9001));
    /// ```
    pub fn has_mesh(&self, id: u32) -> bool {
        self.inner.has_creature(id)
    }

    /// Validates all mesh entries in the database.
    ///
    /// # Errors
    ///
    /// Returns `CreatureDatabaseError::ValidationError` if any mesh is malformed.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert!(db.validate().is_ok());
    /// ```
    pub fn validate(
        &self,
    ) -> Result<(), crate::domain::visual::creature_database::CreatureDatabaseError> {
        self.inner.validate()
    }

    /// Returns an iterator over the GLB path of every item mesh entry
    /// that has a `glb_path` set.
    ///
    /// Used by the Phase 3 `GlbHandleCache` pre-loader to discover all GLB
    /// assets that need to be queued for loading at campaign startup.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::items::database::ItemMeshDatabase;
    ///
    /// let db = ItemMeshDatabase::new();
    /// assert_eq!(db.glb_paths().count(), 0);
    /// ```
    pub fn glb_paths(&self) -> impl Iterator<Item = &str> {
        self.inner
            .all_creatures()
            .filter_map(|def| def.glb_path.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::proficiency::{
        ProficiencyCategory, ProficiencyDatabase, ProficiencyDefinition,
    };
    use crate::domain::types::DiceRoll;

    #[test]
    fn test_item_validate_with_proficiency_db_rejects_unknown_proficiency() {
        let mut db = ItemDatabase::new();

        let sword = Item {
            id: 250,
            name: "Test Sword".to_string(),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 8, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::MartialMelee,
            }),
            base_cost: 10,
            sell_cost: 5,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        db.add_item(sword).unwrap();

        // Proficiency DB missing "martial_melee", validation must fail
        let prof_db = ProficiencyDatabase::new();
        let res = db.validate_with_proficiency_db(&prof_db);
        assert!(matches!(
            res,
            Err(ItemDatabaseError::InvalidProficiency(_, _))
        ));
    }

    #[test]
    fn test_item_validate_with_proficiency_db_accepts_known_proficiency() {
        let mut db = ItemDatabase::new();

        let sword = Item {
            id: 251,
            name: "Test Sword 2".to_string(),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 8, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::MartialMelee,
            }),
            base_cost: 10,
            sell_cost: 5,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        db.add_item(sword).unwrap();

        // Proficiency DB contains "martial_melee"
        let mut prof_db = ProficiencyDatabase::new();
        let prof_def = ProficiencyDefinition::new(
            "martial_melee".to_string(),
            "Martial Melee".to_string(),
            ProficiencyCategory::Weapon,
        );
        prof_db.add(prof_def).unwrap();

        let res_ok = db.validate_with_proficiency_db(&prof_db);
        assert!(res_ok.is_ok());
    }
    use crate::domain::items::{ItemType, WeaponClassification, WeaponData};

    fn create_test_item(id: ItemId, name: &str) -> Item {
        Item {
            id,
            name: name.to_string(),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 6, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::Simple,
            }),
            base_cost: 10,
            sell_cost: 5,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        }
    }

    #[test]
    fn test_new_database_is_empty() {
        let db = ItemDatabase::new();
        assert_eq!(db.len(), 0);
        assert!(db.is_empty());
    }

    #[test]
    fn test_add_and_retrieve_item() {
        let mut db = ItemDatabase::new();
        let item = create_test_item(1, "Test Sword");

        db.add_item(item.clone()).unwrap();

        assert_eq!(db.len(), 1);
        assert!(!db.is_empty());

        let retrieved = db.get_item(1).unwrap();
        assert_eq!(retrieved.name, "Test Sword");
    }

    #[test]
    fn test_duplicate_id_error() {
        let mut db = ItemDatabase::new();
        let item1 = create_test_item(1, "First");
        let item2 = create_test_item(1, "Second");

        db.add_item(item1).unwrap();
        let result = db.add_item(item2);

        assert!(result.is_err());
        assert!(matches!(result, Err(ItemDatabaseError::DuplicateId(1))));
    }

    #[test]
    fn test_get_nonexistent_item() {
        let db = ItemDatabase::new();
        assert!(db.get_item(99).is_none());
    }

    #[test]
    fn test_load_from_ron_string() {
        let ron_data = r#"
[
    (
        id: 1,
        name: "Club",
        item_type: Weapon((
            damage: (count: 1, sides: 3, bonus: 0),
            bonus: 0,
            hands_required: 1,
        )),
        base_cost: 1,
        sell_cost: 0,
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
        icon_path: None,
    ),
    (
        id: 2,
        name: "Sword",
        item_type: Weapon((
            damage: (count: 1, sides: 8, bonus: 0),
            bonus: 0,
            hands_required: 1,
        )),
        base_cost: 10,
        sell_cost: 5,
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
        icon_path: None,
    ),
]
"#;

        let db = ItemDatabase::load_from_string(ron_data).unwrap();
        assert_eq!(db.len(), 2);
        assert!(db.get_item(1).is_some());
        assert!(db.get_item(2).is_some());
    }

    #[test]
    fn test_all_items() {
        let mut db = ItemDatabase::new();
        db.add_item(create_test_item(1, "Item1")).unwrap();
        db.add_item(create_test_item(2, "Item2")).unwrap();
        db.add_item(create_test_item(3, "Item3")).unwrap();

        let all = db.all_items();
        assert_eq!(all.len(), 3);
    }

    /// Loads `data/items.ron` and asserts that every item in it produces a
    /// valid procedural mesh descriptor.  This is the canonical regression
    /// test that catches any future item additions that break the mesh
    /// generation pipeline.
    #[test]
    fn test_validate_mesh_descriptors_all_base_items() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let path = std::path::PathBuf::from(manifest_dir).join("data/items.ron");

        // If the file does not exist (e.g., stripped CI image) skip gracefully.
        if !path.exists() {
            eprintln!("SKIP: data/items.ron not found at {:?}", path);
            return;
        }

        let db = ItemDatabase::load_from_file(&path)
            .unwrap_or_else(|e| panic!("Failed to load data/items.ron: {}", e));

        assert!(
            !db.is_empty(),
            "data/items.ron loaded but contained no items"
        );

        db.validate_mesh_descriptors().unwrap_or_else(|e| {
            panic!("validate_mesh_descriptors failed for data/items.ron: {}", e)
        });
    }

    /// Verifies that validate_mesh_descriptors returns Ok for an empty database.
    #[test]
    fn test_validate_mesh_descriptors_empty_db() {
        let db = ItemDatabase::new();
        assert!(db.validate_mesh_descriptors().is_ok());
    }

    /// Verifies that validate_mesh_descriptors returns Ok for a single
    /// hand-crafted item of every ItemType variant.
    #[test]
    fn test_validate_mesh_descriptors_all_item_types() {
        use crate::domain::items::types::{
            AccessoryData, AccessorySlot, AmmoData, AmmoType, ArmorClassification, ArmorData,
            ConsumableData, ConsumableEffect, QuestData,
        };

        let mut db = ItemDatabase::new();

        // Weapon
        db.add_item(Item {
            id: 1,
            name: "Test Sword".to_string(),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 8, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::MartialMelee,
            }),
            base_cost: 15,
            sell_cost: 7,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        })
        .unwrap();

        // Armor
        db.add_item(Item {
            id: 2,
            name: "Leather Armor".to_string(),
            item_type: ItemType::Armor(ArmorData {
                ac_bonus: 2,
                weight: 15,
                classification: ArmorClassification::Light,
            }),
            base_cost: 5,
            sell_cost: 2,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        })
        .unwrap();

        // Accessory
        db.add_item(Item {
            id: 3,
            name: "Plain Ring".to_string(),
            item_type: ItemType::Accessory(AccessoryData {
                slot: AccessorySlot::Ring,
                classification: None,
            }),
            base_cost: 10,
            sell_cost: 5,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        })
        .unwrap();

        // Consumable
        db.add_item(Item {
            id: 4,
            name: "Healing Potion".to_string(),
            item_type: ItemType::Consumable(ConsumableData {
                effect: ConsumableEffect::HealHp(20),
                is_combat_usable: true,
                duration_minutes: None,
            }),
            base_cost: 50,
            sell_cost: 25,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        })
        .unwrap();

        // Ammo
        db.add_item(Item {
            id: 5,
            name: "Arrows".to_string(),
            item_type: ItemType::Ammo(AmmoData {
                ammo_type: AmmoType::Arrow,
                quantity: 20,
            }),
            base_cost: 2,
            sell_cost: 1,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        })
        .unwrap();

        // Quest
        db.add_item(Item {
            id: 6,
            name: "Ancient Key".to_string(),
            item_type: ItemType::Quest(QuestData {
                quest_id: "main_quest".to_string(),
                is_key_item: true,
            }),
            base_cost: 0,
            sell_cost: 0,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        })
        .unwrap();

        assert!(
            db.validate_mesh_descriptors().is_ok(),
            "All base item types must produce valid mesh descriptors"
        );
    }

    // ── ItemMeshDatabase unit tests ────────────────────────────────────────

    /// `ItemMeshDatabase::new()` starts empty.
    #[test]
    fn test_item_mesh_database_new_is_empty() {
        let db = ItemMeshDatabase::new();
        assert!(db.is_empty());
        assert_eq!(db.count(), 0);
    }

    /// `ItemMeshDatabase::default()` is equivalent to `new()`.
    #[test]
    fn test_item_mesh_database_default_is_empty() {
        let db = ItemMeshDatabase::default();
        assert!(db.is_empty());
    }

    /// `has_mesh` returns `false` for an id that has never been inserted.
    #[test]
    fn test_item_mesh_database_has_mesh_absent() {
        let db = ItemMeshDatabase::new();
        assert!(!db.has_mesh(9001));
        assert!(!db.has_mesh(0));
    }

    /// `validate()` on an empty database succeeds.
    #[test]
    fn test_item_mesh_database_validate_empty() {
        let db = ItemMeshDatabase::new();
        assert!(db.validate().is_ok());
    }

    /// `as_creature_database()` returns the inner database.
    #[test]
    fn test_item_mesh_database_as_creature_database() {
        let db = ItemMeshDatabase::new();
        assert!(db.as_creature_database().is_empty());
    }

    /// `load_from_registry` with a non-existent path returns an error.
    #[test]
    fn test_item_mesh_database_load_from_registry_missing_file() {
        let result = ItemMeshDatabase::load_from_registry(
            std::path::Path::new("nonexistent/item_mesh_registry.ron"),
            std::path::Path::new("nonexistent"),
        );
        assert!(result.is_err(), "Expected error for missing registry file");
    }

    /// `load_from_registry` correctly loads the test-campaign fixture with
    /// at least two entries (sword id=9001 and potion id=9201).
    #[test]
    fn test_item_mesh_database_load_from_registry_test_campaign() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let campaign_root = std::path::PathBuf::from(manifest_dir).join("data/test_campaign");
        let registry_path = campaign_root.join("data/item_mesh_registry.ron");

        if !registry_path.exists() {
            eprintln!("SKIP: data/test_campaign/data/item_mesh_registry.ron not found");
            return;
        }

        let db = ItemMeshDatabase::load_from_registry(&registry_path, &campaign_root)
            .expect("load_from_registry should succeed for test_campaign");

        assert!(
            db.count() >= 2,
            "Expected ≥ 2 item mesh entries, got {}",
            db.count()
        );
        assert!(db.has_mesh(9001), "Expected sword mesh (id 9001)");
        assert!(db.has_mesh(9201), "Expected potion mesh (id 9201)");
        assert!(!db.is_empty());
    }

    /// `validate()` on the loaded test-campaign registry succeeds.
    #[test]
    fn test_item_mesh_database_validate_test_campaign() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let campaign_root = std::path::PathBuf::from(manifest_dir).join("data/test_campaign");
        let registry_path = campaign_root.join("data/item_mesh_registry.ron");

        if !registry_path.exists() {
            eprintln!("SKIP: data/test_campaign/data/item_mesh_registry.ron not found");
            return;
        }

        let db = ItemMeshDatabase::load_from_registry(&registry_path, &campaign_root)
            .expect("load_from_registry should succeed");

        assert!(
            db.validate().is_ok(),
            "ItemMeshDatabase loaded from test_campaign must validate without errors"
        );
    }

    /// Magic Potion (id 51) must be combat-usable so `RestoreSp` is a
    /// classic mid-combat action, matching Healing/Cure/Resurrect potions.
    #[test]
    fn test_magic_potion_is_combat_usable() {
        use crate::domain::items::types::ConsumableEffect;

        let db = ItemDatabase::load_from_file("data/items.ron").expect("Failed to load items.ron");
        let magic_potion = db.get_item(51).expect("Item 51 (Magic Potion) must exist");
        assert_eq!(magic_potion.name, "Magic Potion");
        match &magic_potion.item_type {
            ItemType::Consumable(data) => {
                assert!(
                    data.is_combat_usable,
                    "Magic Potion must be usable in combat"
                );
                assert_eq!(data.effect, ConsumableEffect::RestoreSp(10));
            }
            other => panic!("Expected Consumable item_type, got {other:?}"),
        }
    }

    #[test]
    fn test_item_mesh_database_glb_paths_returns_glb_entries() {
        use crate::domain::visual::CreatureDefinition;

        let mut db = ItemMeshDatabase::new();

        // Add a GLB-only creature via the inner database
        let glb_creature = CreatureDefinition {
            id: 9999,
            name: "GlbItem".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/items/test_item.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        db.inner.add_creature(glb_creature).unwrap();

        let paths: Vec<&str> = db.glb_paths().collect();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0], "assets/meshes/items/test_item.glb");
    }
}
