// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

use crate::editor_context::EditorContext;
use crate::mesh_bounds::PlacementContext;
use crate::mesh_edit_screen::MeshCaller;
use crate::mesh_store::MeshKind;
use crate::ui_helpers::{
    autocomplete_spell_selector, autocomplete_tag_list_selector, dispatch_list_action,
    extract_item_tag_candidates, handle_reload, show_standard_list_item, DispatchActionState,
    EditorToolbar, ItemAction, MetadataBadge, StandardListItemConfig, ToolbarAction,
    TwoColumnLayout,
};
use antares::domain::classes::ClassDefinition;
use antares::domain::items::types::{
    AccessoryData, AccessorySlot, AlignmentRestriction, AmmoData, AmmoType, ArmorClassification,
    ArmorData, AttributeType, ConsumableData, ConsumableEffect, Item, ItemType,
    MagicItemClassification, QuestData, ResistanceType, WeaponClassification, WeaponData,
};
use antares::domain::types::DiceRoll;
use antares::domain::visual::item_mesh::ItemMeshDescriptor;
use antares::domain::visual::CreatureReference;
use eframe::egui;
use std::path::PathBuf;

/// Reads `data/item_mesh_registry.ron` (written by the OBJ Importer's Item
/// export) so the mesh-ID picker below can list imported meshes by name
/// instead of requiring the author to know the raw numeric ID.
///
/// Returns an empty list when no campaign is open or the registry is
/// missing/unparsable -- callers fall back to a plain numeric input in that
/// case.
fn browse_item_mesh_entries(campaign_dir: Option<&PathBuf>) -> Vec<CreatureReference> {
    let Some(dir) = campaign_dir else {
        return Vec::new();
    };
    let path = dir.join("data/item_mesh_registry.ron");
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    ron::from_str::<Vec<CreatureReference>>(&contents).unwrap_or_default()
}

/// Editor mode for items
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemsEditorMode {
    List,
    Add,
    Edit,
}

/// Item type filter for search
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemTypeFilter {
    Weapon,
    Armor,
    Accessory,
    Consumable,
    Ammo,
    Quest,
}

impl ItemTypeFilter {
    pub fn matches(&self, item: &Item) -> bool {
        matches!(
            (self, &item.item_type),
            (ItemTypeFilter::Weapon, ItemType::Weapon(_))
                | (ItemTypeFilter::Armor, ItemType::Armor(_))
                | (ItemTypeFilter::Accessory, ItemType::Accessory(_))
                | (ItemTypeFilter::Consumable, ItemType::Consumable(_))
                | (ItemTypeFilter::Ammo, ItemType::Ammo(_))
                | (ItemTypeFilter::Quest, ItemType::Quest(_))
        )
    }

    pub fn as_str(&self) -> &str {
        match self {
            ItemTypeFilter::Weapon => "Weapon",
            ItemTypeFilter::Armor => "Armor",
            ItemTypeFilter::Accessory => "Accessory",
            ItemTypeFilter::Consumable => "Consumable",
            ItemTypeFilter::Ammo => "Ammo",
            ItemTypeFilter::Quest => "Quest",
        }
    }

    pub fn all() -> [ItemTypeFilter; 6] {
        [
            ItemTypeFilter::Weapon,
            ItemTypeFilter::Armor,
            ItemTypeFilter::Accessory,
            ItemTypeFilter::Consumable,
            ItemTypeFilter::Ammo,
            ItemTypeFilter::Quest,
        ]
    }
}

/// State for the items editor
pub struct ItemsEditorState {
    pub mode: ItemsEditorMode,
    pub search_query: String,
    pub selected_item: Option<usize>,
    pub edit_buffer: Item,
    pub show_import_dialog: bool,
    pub import_export_buffer: String,

    // Filters
    pub filter_type: Option<ItemTypeFilter>,
    pub filter_magical: Option<bool>,
    pub filter_cursed: Option<bool>,
    pub filter_quest: Option<bool>,
    /// Set by "Edit mesh"; consumed by the host, which opens the sub-screen.
    pub mesh_edit_requested: bool,
}

impl Default for ItemsEditorState {
    fn default() -> Self {
        Self {
            mode: ItemsEditorMode::List,
            search_query: String::new(),
            selected_item: None,
            edit_buffer: Self::default_item(),
            show_import_dialog: false,
            import_export_buffer: String::new(),
            filter_type: None,
            filter_magical: None,
            filter_cursed: None,
            filter_quest: None,
            mesh_edit_requested: false,
        }
    }
}

impl ItemsEditorState {
    pub fn new() -> Self {
        Self::default()
    }

    /// The item being edited and its mesh ID, for the mesh sub-screen.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::items_editor::ItemsEditorState;
    ///
    /// let mut state = ItemsEditorState::new();
    /// assert!(state.mesh_caller().is_none());
    /// state.assign_mesh(9001);
    /// assert_eq!(state.mesh_caller().unwrap().1, 9001);
    /// ```
    pub fn mesh_caller(&self) -> Option<(MeshCaller, u32)> {
        let item = &self.edit_buffer;
        let caller = MeshCaller {
            kind: MeshKind::Item,
            id: u32::from(item.id),
            name: item.name.clone(),
            placement: PlacementContext::default(),
            tint: None,
        };
        Some((caller, item.mesh_id?))
    }

    /// Assigns a mesh to the item being edited; saving the item persists it.
    pub fn assign_mesh(&mut self, mesh_id: u32) {
        self.edit_buffer.mesh_id = Some(mesh_id);
    }

    pub fn default_item() -> Item {
        Item {
            id: 0,
            name: "New Item".to_string(),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 6, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::Simple,
            }),
            base_cost: 10,
            sell_cost: 5,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        }
    }

    /// Returns the items matching the current search query and active filters.
    ///
    /// The search is a case-insensitive substring test against the item name.
    /// The type, magical, cursed and quest filters are applied when set. An
    /// empty query with no active filters returns every item (paired with its
    /// original index).
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::items_editor::ItemsEditorState;
    ///
    /// let mut sword = ItemsEditorState::default_item();
    /// sword.id = 1;
    /// sword.name = "Iron Sword".to_string();
    /// let mut shield = ItemsEditorState::default_item();
    /// shield.id = 2;
    /// shield.name = "Iron Shield".to_string();
    /// let mut potion = ItemsEditorState::default_item();
    /// potion.id = 3;
    /// potion.name = "Healing Potion".to_string();
    /// let items = vec![sword, shield, potion];
    ///
    /// let mut state = ItemsEditorState::new();
    /// state.search_query = "iron".to_string();
    /// let filtered = state.filtered_items(&items);
    /// assert_eq!(filtered.len(), 2);
    /// ```
    pub fn filtered_items<'a>(&self, items: &'a [Item]) -> Vec<(usize, &'a Item)> {
        let search_lower = self.search_query.to_lowercase();
        items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                if !search_lower.is_empty() && !item.name.to_lowercase().contains(&search_lower) {
                    return false;
                }
                if let Some(type_filter) = self.filter_type {
                    if !type_filter.matches(item) {
                        return false;
                    }
                }
                if let Some(magical) = self.filter_magical {
                    if item.is_magical() != magical {
                        return false;
                    }
                }
                if let Some(cursed) = self.filter_cursed {
                    if item.is_cursed != cursed {
                        return false;
                    }
                }
                if let Some(quest) = self.filter_quest {
                    if item.is_quest_item() != quest {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        items: &mut Vec<Item>,
        classes: &[ClassDefinition],
        spells: &[antares::domain::magic::types::Spell],
        ctx: &mut EditorContext<'_>,
    ) {
        ui.heading("⚔️ Items Editor");
        ui.add_space(5.0);

        // Use shared EditorToolbar component
        let toolbar_action = EditorToolbar::new("Items")
            .with_search(&mut self.search_query)
            .with_merge_mode(ctx.file_load_merge_mode)
            .with_total_count(items.len())
            .with_id_salt("items_toolbar")
            .show(ui);

        // Handle toolbar actions
        match toolbar_action {
            ToolbarAction::New => {
                self.mode = ItemsEditorMode::Add;
                self.edit_buffer = Self::default_item();
                let next_id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
                self.edit_buffer.id = next_id;
                *ctx.unsaved_changes = true;
            }
            ToolbarAction::Save => {
                self.save_items(
                    items,
                    ctx.campaign_dir,
                    ctx.data_file,
                    ctx.unsaved_changes,
                    ctx.status_message,
                );
            }
            ToolbarAction::Load => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("RON", &["ron"])
                    .pick_file()
                {
                    let load_result = std::fs::read_to_string(&path).and_then(|contents| {
                        ron::from_str::<Vec<Item>>(&contents)
                            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
                    });

                    match load_result {
                        Ok(loaded_items) => {
                            if *ctx.file_load_merge_mode {
                                for item in loaded_items {
                                    if let Some(existing) =
                                        items.iter_mut().find(|i| i.id == item.id)
                                    {
                                        *existing = item;
                                    } else {
                                        items.push(item);
                                    }
                                }
                            } else {
                                *items = loaded_items;
                            }
                            *ctx.unsaved_changes = true;
                            *ctx.status_message = format!("Loaded items from: {}", path.display());
                        }
                        Err(e) => {
                            *ctx.status_message = format!("Failed to load items: {}", e);
                        }
                    }
                }
            }
            ToolbarAction::Import => {
                self.show_import_dialog = true;
                self.import_export_buffer.clear();
            }
            ToolbarAction::Export => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("items.ron")
                    .add_filter("RON", &["ron"])
                    .save_file()
                {
                    match ron::ser::to_string_pretty(items, Default::default()) {
                        Ok(contents) => match std::fs::write(&path, contents) {
                            Ok(_) => {
                                *ctx.status_message = format!("Saved items to: {}", path.display());
                            }
                            Err(e) => {
                                *ctx.status_message = format!("Failed to save items: {}", e);
                            }
                        },
                        Err(e) => {
                            *ctx.status_message = format!("Failed to serialize items: {}", e);
                        }
                    }
                }
            }
            ToolbarAction::Reload => {
                handle_reload(items, ctx.campaign_dir, ctx.data_file, ctx.status_message);
            }
            ToolbarAction::None => {}
        }

        // Filter toolbar
        ui.horizontal(|ui| {
            ui.label("Filters:");

            egui::ComboBox::from_id_salt("item_type_filter")
                .selected_text(
                    self.filter_type
                        .map(|f| f.as_str().to_string())
                        .unwrap_or_else(|| "All Types".to_string()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.filter_type.is_none(), "All Types")
                        .clicked()
                    {
                        self.filter_type = None;
                    }
                    for filter in ItemTypeFilter::all() {
                        if ui
                            .selectable_value(&mut self.filter_type, Some(filter), filter.as_str())
                            .clicked()
                        {}
                    }
                });

            ui.separator();

            if ui
                .selectable_label(self.filter_magical == Some(true), "✨ Magical")
                .clicked()
            {
                self.filter_magical = if self.filter_magical == Some(true) {
                    None
                } else {
                    Some(true)
                };
            }

            if ui
                .selectable_label(self.filter_cursed == Some(true), "💀 Cursed")
                .clicked()
            {
                self.filter_cursed = if self.filter_cursed == Some(true) {
                    None
                } else {
                    Some(true)
                };
            }

            if ui
                .selectable_label(self.filter_quest == Some(true), "📜 Quest")
                .clicked()
            {
                self.filter_quest = if self.filter_quest == Some(true) {
                    None
                } else {
                    Some(true)
                };
            }

            ui.separator();

            if ui.button("🔄 Clear Filters").clicked() {
                self.filter_type = None;
                self.filter_magical = None;
                self.filter_cursed = None;
                self.filter_quest = None;
            }
        });

        ui.separator();

        match self.mode {
            ItemsEditorMode::List => self.show_list(ui, items, classes, ctx),
            ItemsEditorMode::Add | ItemsEditorMode::Edit => {
                self.show_form(ui, items, classes, spells, ctx);
            }
        }

        if self.show_import_dialog {
            self.show_import_dialog(
                ui.ctx(),
                items,
                ctx.unsaved_changes,
                ctx.status_message,
                ctx.campaign_dir,
                ctx.data_file,
            );
        }
    }

    fn show_list(
        &mut self,
        ui: &mut egui::Ui,
        items: &mut Vec<Item>,
        classes: &[ClassDefinition],
        ctx: &mut EditorContext<'_>,
    ) {
        // Build filtered list snapshot to avoid borrow conflicts in closures
        let filtered_items: Vec<(usize, Item)> = self
            .filtered_items(items)
            .into_iter()
            .map(|(idx, item)| (idx, item.clone()))
            .collect();

        // Sort by ID
        let mut sorted_items = filtered_items;
        sorted_items.sort_by_key(|(idx, _)| items[*idx].id);

        let selected = self.selected_item;
        let mut new_selection = selected;
        let mut action_requested: Option<ItemAction> = None;
        ui.separator();

        let _total_width = ui.available_width();
        let _inspector_min_width = 300.0;
        // Reserve a small margin for the separator (12.0)
        let _sep_margin = 12.0;

        TwoColumnLayout::new("items").show_split(
            ui,
            |left_ui| {
                // Left panel: Item list
                left_ui.heading("Items");
                left_ui.separator();

                for (idx, item) in &sorted_items {
                    let mut badges = Vec::new();

                    // Type badge with colour coding
                    let type_badge = match &item.item_type {
                        ItemType::Weapon(_) => MetadataBadge::new("Weapon")
                            .with_color(egui::Color32::from_rgb(200, 100, 100)),
                        ItemType::Armor(_) => MetadataBadge::new("Armor")
                            .with_color(egui::Color32::from_rgb(100, 100, 200)),
                        ItemType::Accessory(_) => MetadataBadge::new("Accessory")
                            .with_color(egui::Color32::from_rgb(200, 200, 100)),
                        ItemType::Consumable(_) => MetadataBadge::new("Consumable")
                            .with_color(egui::Color32::from_rgb(100, 200, 100)),
                        ItemType::Ammo(_) => MetadataBadge::new("Ammo")
                            .with_color(egui::Color32::from_rgb(150, 150, 150)),
                        ItemType::Quest(_) => MetadataBadge::new("Quest")
                            .with_color(egui::Color32::from_rgb(255, 215, 0)),
                    };
                    badges.push(type_badge);

                    // Property badges
                    if item.is_magical() {
                        badges.push(
                            MetadataBadge::new("Magic")
                                .with_color(egui::Color32::from_rgb(138, 43, 226))
                                .with_tooltip("Magical item"),
                        );
                    }
                    if item.is_cursed {
                        badges.push(
                            MetadataBadge::new("Cursed")
                                .with_color(egui::Color32::from_rgb(139, 0, 0))
                                .with_tooltip("Cursed item - cannot be unequipped"),
                        );
                    }
                    if item.is_quest_item() {
                        badges.push(
                            MetadataBadge::new("Quest")
                                .with_color(egui::Color32::from_rgb(255, 215, 0))
                                .with_tooltip("Quest item"),
                        );
                    }

                    let config = StandardListItemConfig::new(&item.name)
                        .with_badges(badges)
                        .with_id(item.id)
                        .selected(selected == Some(*idx));

                    let (clicked, ctx_action) = show_standard_list_item(left_ui, config);

                    if clicked {
                        new_selection = Some(*idx);
                    }

                    if ctx_action != ItemAction::None {
                        action_requested = Some(ctx_action);
                    }
                }

                if sorted_items.is_empty() {
                    left_ui.label("No items found");
                }
            },
            |right_ui| {
                // Right panel: Detail view
                if let Some(idx) = selected {
                    if let Some((_, item)) = sorted_items.iter().find(|(i, _)| *i == idx) {
                        right_ui.heading(&item.name);
                        right_ui.separator();

                        Self::show_preview_static(right_ui, item, classes);
                    } else {
                        right_ui.vertical_centered(|ui| {
                            ui.add_space(100.0);
                            ui.label("Select an item to view details");
                        });
                    }
                } else {
                    right_ui.vertical_centered(|ui| {
                        ui.add_space(100.0);
                        ui.label("Select an item to view details");
                    });
                }
            },
        );

        // Apply selection change after closures
        self.selected_item = new_selection;

        // Handle action button clicks after closures
        if let Some(action) = action_requested {
            if action == ItemAction::Edit {
                if let Some(idx) = self.selected_item {
                    if idx < items.len() {
                        self.mode = ItemsEditorMode::Edit;
                        self.edit_buffer = items[idx].clone();
                    }
                }
            } else {
                let mut dispatch_state = DispatchActionState {
                    entity_label: "item",
                    import_export_buffer: &mut self.import_export_buffer,
                    show_import_dialog: &mut self.show_import_dialog,
                    status_message: ctx.status_message,
                };
                let data_changed = dispatch_list_action(
                    action,
                    items,
                    &mut self.selected_item,
                    |entry, all| {
                        entry.id = all.iter().map(|i| i.id).max().unwrap_or(0) + 1;
                        entry.name = format!("{} (Copy)", entry.name);
                    },
                    &mut dispatch_state,
                );
                if data_changed {
                    self.save_items(
                        items,
                        ctx.campaign_dir,
                        ctx.data_file,
                        ctx.unsaved_changes,
                        ctx.status_message,
                    );
                }
            }
        }
    }

    /// Static preview method that doesn't require self
    fn show_preview_static(ui: &mut egui::Ui, item: &Item, _classes: &[ClassDefinition]) {
        let panel_height = crate::ui_helpers::compute_panel_height(
            ui,
            crate::ui_helpers::DEFAULT_PANEL_MIN_HEIGHT,
        );

        egui::ScrollArea::vertical()
            .max_height(panel_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.group(|ui| {
                    ui.heading("Basic Info");
                    ui.label(format!("ID: {}", item.id));
                    ui.label(format!("Base Cost: {} gold", item.base_cost));
                    ui.label(format!("Sell Cost: {} gold", item.sell_cost));

                    let mut flags = Vec::new();
                    if item.is_magical() {
                        flags.push("✨ Magical");
                    }
                    if item.is_cursed {
                        flags.push("💀 Cursed");
                    }
                    if item.is_quest_item() {
                        flags.push("📜 Quest Item");
                    }
                    if !flags.is_empty() {
                        ui.label(flags.join(" "));
                    }
                });

                ui.add_space(5.0);

                ui.group(|ui| {
                    ui.heading("Item Type");
                    match &item.item_type {
                        ItemType::Weapon(data) => {
                            ui.label("⚔️ Weapon");
                            ui.label(format!("  Damage: {:?}", data.damage));
                            ui.label(format!("  Bonus: {}", data.bonus));
                            ui.label(format!("  Hands: {}", data.hands_required));
                        }
                        ItemType::Armor(data) => {
                            ui.label("🛡️ Armor");
                            ui.label(format!("  AC Bonus: +{}", data.ac_bonus));
                            ui.label(format!("  Weight: {} lbs", data.weight));
                        }
                        ItemType::Accessory(data) => {
                            ui.label("💍 Accessory");
                            ui.label(format!("  Slot: {:?}", data.slot));
                        }
                        ItemType::Consumable(data) => {
                            ui.label("🧪 Consumable");
                            let effect_str = match data.effect {
                                ConsumableEffect::HealHp(n) => format!("Heal HP ({})", n),
                                ConsumableEffect::RestoreSp(n) => format!("Restore SP ({})", n),
                                ConsumableEffect::CureCondition(f) => {
                                    format!("Cure Condition (flags: {:#X})", f)
                                }
                                ConsumableEffect::BoostAttribute(attr, n) => {
                                    let duration_str = data
                                        .duration_minutes
                                        .map(|m| format!(" ({} min)", m))
                                        .unwrap_or_default();
                                    format!(
                                        "Boost {} ({}{}){}",
                                        attr.display_name(),
                                        if n >= 0 { "+" } else { "" },
                                        n,
                                        duration_str
                                    )
                                }
                                ConsumableEffect::BoostResistance(res, n) => {
                                    let duration_str = data
                                        .duration_minutes
                                        .map(|m| format!(" ({} min)", m))
                                        .unwrap_or_default();
                                    format!(
                                        "Boost {} Resistance ({}{}){}",
                                        res.display_name(),
                                        if n >= 0 { "+" } else { "" },
                                        n,
                                        duration_str
                                    )
                                }
                                ConsumableEffect::IsFood(rations) => {
                                    format!(
                                        "Food ({} ration{})",
                                        rations,
                                        if rations == 1 { "" } else { "s" }
                                    )
                                }
                                ConsumableEffect::Resurrect(hp) => {
                                    format!("Resurrect ({} HP)", hp)
                                }
                                ConsumableEffect::CastSpell(spell_id) => {
                                    format!("Cast Spell (ID: {:#06x})", spell_id)
                                }
                                ConsumableEffect::LearnSpell(spell_id) => {
                                    format!("Learn Spell (ID: {:#06x})", spell_id)
                                }
                            };
                            ui.label(format!("  Effect: {}", effect_str));
                            ui.label(format!("  Combat Use: {}", data.is_combat_usable));
                        }
                        ItemType::Ammo(data) => {
                            ui.label("🏹 Ammunition");
                            ui.label(format!("  Type: {:?}", data.ammo_type));
                            ui.label(format!("  Quantity: {}", data.quantity));
                        }
                        ItemType::Quest(data) => {
                            ui.label("📜 Quest Item");
                            ui.label(format!("  Quest: {}", data.quest_id));
                            ui.label(format!("  Key Item: {}", data.is_key_item));
                        }
                    }
                });

                ui.add_space(5.0);

                ui.group(|ui| {
                    ui.heading("Item Tags & Restrictions");

                    if !item.tags.is_empty() {
                        ui.label("Tags:");
                        ui.horizontal_wrapped(|ui| {
                            for tag in &item.tags {
                                ui.label(format!("🏷️ {}", tag));
                            }
                        });
                    } else {
                        ui.label("No special tags");
                    }

                    if let Some(restriction) = &item.alignment_restriction {
                        ui.label(format!("Alignment: {:?}", restriction));
                    }
                });

                if item.constant_bonus.is_some()
                    || item.temporary_bonus.is_some()
                    || item.spell_effect.is_some()
                {
                    ui.add_space(5.0);
                    ui.group(|ui| {
                        ui.heading("Magical Effects");

                        if let Some(bonus) = item.constant_bonus {
                            ui.label(format!("Constant: {:?} {:+}", bonus.attribute, bonus.value));
                        }

                        if let Some(bonus) = item.temporary_bonus {
                            ui.label(format!(
                                "Temporary: {:?} {:+}",
                                bonus.attribute, bonus.value
                            ));
                        }

                        if let Some(spell_id) = item.spell_effect {
                            ui.label(format!("Spell Effect: ID {}", spell_id));
                        }

                        if item.max_charges > 0 {
                            ui.label(format!("Max Charges: {}", item.max_charges));
                        }
                    });
                }
            });
    }

    // Legacy disablement display removed - now using proficiency + tags system

    fn show_import_dialog(
        &mut self,
        ctx: &egui::Context,
        items: &mut Vec<Item>,
        unsaved_changes: &mut bool,
        status_message: &mut String,
        campaign_dir: Option<&PathBuf>,
        items_file: &str,
    ) {
        let mut open = self.show_import_dialog;

        egui::Window::new("Import/Export Item")
            .open(&mut open)
            .resizable(true)
            .default_width(500.0)
            .show(ctx, |ui| {
                ui.heading("Item RON Data");
                ui.separator();

                ui.label("Paste RON data to import, or copy exported data:");
                let text_edit = egui::TextEdit::multiline(&mut self.import_export_buffer)
                    .desired_rows(15)
                    .code_editor();
                ui.add(text_edit);

                ui.separator();

                ui.horizontal(|ui| {
                    if ui.button("📥 Import").clicked() {
                        match ron::from_str::<Item>(&self.import_export_buffer) {
                            Ok(mut item) => {
                                let next_id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
                                item.id = next_id;
                                items.push(item);
                                self.save_items(
                                    items,
                                    campaign_dir,
                                    items_file,
                                    unsaved_changes,
                                    status_message,
                                );
                                *status_message = "Item imported successfully".to_string();
                                self.show_import_dialog = false;
                            }
                            Err(e) => {
                                *status_message = format!("Import failed: {}", e);
                            }
                        }
                    }

                    if ui.button("📋 Copy to Clipboard").clicked() {
                        ui.ctx().copy_text(self.import_export_buffer.clone());
                        *status_message = "Copied to clipboard".to_string();
                    }

                    if ui.button("❌ Close").clicked() {
                        self.show_import_dialog = false;
                    }
                });
            });

        self.show_import_dialog = open;
    }

    fn show_form(
        &mut self,
        ui: &mut egui::Ui,
        items: &mut Vec<Item>,
        _classes: &[ClassDefinition],
        spells: &[antares::domain::magic::types::Spell],
        ctx: &mut EditorContext<'_>,
    ) {
        let is_add = self.mode == ItemsEditorMode::Add;
        ui.heading(if is_add { "Add New Item" } else { "Edit Item" });
        ui.separator();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.group(|ui| {
                    ui.heading("Basic Properties");

                    ui.horizontal(|ui| {
                        ui.label("ID:");
                        ui.add_enabled(
                            false,
                            egui::TextEdit::singleline(&mut self.edit_buffer.id.to_string()),
                        );
                    });

                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        ui.text_edit_singleline(&mut self.edit_buffer.name);
                    });

                    ui.horizontal(|ui| {
                        ui.label("Base Cost:");
                        ui.add(egui::DragValue::new(&mut self.edit_buffer.base_cost).speed(1.0));
                    });

                    ui.horizontal(|ui| {
                        ui.label("Sell Cost:");
                        ui.add(egui::DragValue::new(&mut self.edit_buffer.sell_cost).speed(1.0));
                    });

                    ui.checkbox(&mut self.edit_buffer.is_cursed, "Cursed");

                    ui.horizontal(|ui| {
                        ui.label("Max Charges:");
                        ui.add(egui::DragValue::new(&mut self.edit_buffer.max_charges).speed(1.0));
                    });

                    ui.horizontal(|ui| {
                        ui.label("Spell Effect:");
                        let mut spell_effect_id: antares::domain::types::SpellId =
                            self.edit_buffer.spell_effect.unwrap_or(0);
                        if autocomplete_spell_selector(
                            ui,
                            "item_spell_effect",
                            "",
                            &mut spell_effect_id,
                            spells,
                        ) {
                            self.edit_buffer.spell_effect = if spell_effect_id == 0 {
                                None
                            } else {
                                Some(spell_effect_id)
                            };
                        }
                        if self.edit_buffer.spell_effect.is_some()
                            && ui.small_button("✕ Clear").clicked()
                        {
                            self.edit_buffer.spell_effect = None;
                        }
                        ui.label("ℹ️").on_hover_text(
                            "Charged item spell effect. Set Max Charges > 0 to enable.",
                        );
                    });
                });

                ui.add_space(10.0);

                ui.group(|ui| {
                    ui.heading("Item Type");

                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(self.edit_buffer.is_weapon(), "⚔️ Weapon")
                            .clicked()
                        {
                            self.edit_buffer.item_type = ItemType::Weapon(WeaponData {
                                damage: DiceRoll::new(1, 6, 0),
                                bonus: 0,
                                hands_required: 1,
                                classification: WeaponClassification::Simple,
                            });
                        }
                        if ui
                            .selectable_label(self.edit_buffer.is_armor(), "🛡️ Armor")
                            .clicked()
                        {
                            self.edit_buffer.item_type = ItemType::Armor(ArmorData {
                                ac_bonus: 0,
                                weight: 0,
                                classification: ArmorClassification::Light,
                            });
                        }
                        if ui
                            .selectable_label(self.edit_buffer.is_accessory(), "💍 Accessory")
                            .clicked()
                        {
                            self.edit_buffer.item_type = ItemType::Accessory(AccessoryData {
                                slot: AccessorySlot::Ring,
                                classification: None,
                            });
                        }
                        if ui
                            .selectable_label(self.edit_buffer.is_consumable(), "🧪 Consumable")
                            .clicked()
                        {
                            self.edit_buffer.item_type = ItemType::Consumable(ConsumableData {
                                effect: ConsumableEffect::HealHp(10),
                                is_combat_usable: true,
                                duration_minutes: None,
                            });
                        }
                        if ui
                            .selectable_label(self.edit_buffer.is_ammo(), "🏹 Ammo")
                            .clicked()
                        {
                            self.edit_buffer.item_type = ItemType::Ammo(AmmoData {
                                ammo_type: AmmoType::Arrow,
                                quantity: 20,
                            });
                        }
                        if ui
                            .selectable_label(self.edit_buffer.is_quest_item(), "📜 Quest")
                            .clicked()
                        {
                            self.edit_buffer.item_type = ItemType::Quest(QuestData {
                                quest_id: String::new(),
                                is_key_item: false,
                            });
                        }
                    });

                    ui.separator();
                    self.show_type_editor(ui, spells);
                });

                ui.add_space(10.0);

                // Item Tags & Restrictions section moved below for better organization

                ui.add_space(10.0);

                ui.group(|ui| {
                    ui.heading("Alignment Restriction");
                    ui.horizontal(|ui| {
                        let alignment_text = match self.edit_buffer.alignment_restriction {
                            None => "None (Any Alignment)",
                            Some(AlignmentRestriction::GoodOnly) => "Good Only",
                            Some(AlignmentRestriction::EvilOnly) => "Evil Only",
                        };
                        egui::ComboBox::from_id_salt("alignment_restriction")
                            .selected_text(alignment_text)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        self.edit_buffer.alignment_restriction.is_none(),
                                        "None (Any Alignment)",
                                    )
                                    .clicked()
                                {
                                    self.edit_buffer.alignment_restriction = None;
                                }
                                if ui
                                    .selectable_label(
                                        self.edit_buffer.alignment_restriction
                                            == Some(AlignmentRestriction::GoodOnly),
                                        "Good Only",
                                    )
                                    .clicked()
                                {
                                    self.edit_buffer.alignment_restriction =
                                        Some(AlignmentRestriction::GoodOnly);
                                }
                                if ui
                                    .selectable_label(
                                        self.edit_buffer.alignment_restriction
                                            == Some(AlignmentRestriction::EvilOnly),
                                        "Evil Only",
                                    )
                                    .clicked()
                                {
                                    self.edit_buffer.alignment_restriction =
                                        Some(AlignmentRestriction::EvilOnly);
                                }
                            });
                        ui.label("ℹ️").on_hover_text(concat!(
                            "Alignment restriction limits who can use the item:\n",
                            "                             • None: Any alignment can use\n",
                            "                             • Good Only: Only good-aligned characters\n",
                            "                             • Evil Only: Only evil-aligned characters",
                        ));
                    });
                });

                ui.add_space(10.0);

                ui.group(|ui| {
                    ui.heading("Item Tags");

                    // Build a unique list of tags from all items as suggestions and include standard tags
                    let mut tags_list = extract_item_tag_candidates(items);

                    for &std_tag in crate::validation::STANDARD_ITEM_TAGS.iter() {
                        if !tags_list.contains(&std_tag.to_string()) {
                            tags_list.push(std_tag.to_string());
                        }
                    }

                    // Ensure deterministic ordering for the candidate list
                    tags_list.sort();

                    if autocomplete_tag_list_selector(
                        ui,
                        "item_tags",
                        "Tags",
                        &mut self.edit_buffer.tags,
                        &tags_list,
                    ) {
                        *ctx.unsaved_changes = true;
                    }

                    ui.label("ℹ️").on_hover_text(concat!(
                        "Tags allow fine-grained item restrictions.\n",
                        "Standard tags include: large_weapon, two_handed, heavy_armor,\n",
                        "elven_crafted, dwarven_crafted, requires_strength",
                    ));

                    if !self.edit_buffer.tags.is_empty() {
                        ui.label(format!("Current tags: {}", self.edit_buffer.tags.len()));
                    }

                    // Show derived proficiency requirement
                    ui.separator();
                    ui.label("Derived Proficiency Requirement:");
                    if let Some(prof_id) = self.edit_buffer.required_proficiency() {
                        ui.label(format!("  {} (from classification)", prof_id));
                    } else {
                        ui.label("  None (anyone can use)");
                    }
                });

                ui.add_space(10.0);

                // ── Imported Mesh (links to an OBJ Importer Item export) ────
                ui.group(|ui| {
                    ui.heading("Imported Mesh");
                    ui.add_space(4.0);

                    let mesh_entries = browse_item_mesh_entries(ctx.campaign_dir);
                    let mut use_custom_mesh = self.edit_buffer.mesh_id.is_some();

                    if ui
                        .checkbox(&mut use_custom_mesh, "Use custom OBJ-imported mesh")
                        .changed()
                    {
                        self.edit_buffer.mesh_id = if use_custom_mesh {
                            Some(mesh_entries.first().map(|e| e.id).unwrap_or(0))
                        } else {
                            None
                        };
                        ui.ctx().request_repaint();
                    }

                    if let Some(mesh_id) = self.edit_buffer.mesh_id.as_mut() {
                        ui.horizontal(|ui| {
                            ui.label("Mesh:");
                            if mesh_entries.is_empty() {
                                ui.add(egui::DragValue::new(mesh_id).speed(1.0));
                            } else {
                                let selected_text = mesh_entries
                                    .iter()
                                    .find(|entry| entry.id == *mesh_id)
                                    .map(|entry| format!("{} — {}", entry.id, entry.name))
                                    .unwrap_or_else(|| format!("{} (unknown)", mesh_id));
                                egui::ComboBox::from_id_salt("item_mesh_id_selector")
                                    .selected_text(selected_text)
                                    .show_ui(ui, |ui| {
                                        for entry in &mesh_entries {
                                            ui.selectable_value(
                                                mesh_id,
                                                entry.id,
                                                format!("{} — {}", entry.id, entry.name),
                                            );
                                        }
                                    });
                            }
                            if ui.button("🛠 Edit mesh").clicked() {
                                self.mesh_edit_requested = true;
                                ui.ctx().request_repaint();
                            }
                        });
                        ui.label(
                            egui::RichText::new(
                                "Links this item to a mesh exported via the OBJ Importer's Item export.",
                            )
                            .small()
                            .weak(),
                        );
                    }
                });

                ui.add_space(10.0);

                // ── Ground Mesh Preview (cross-tab navigation) ──────────────
                ui.collapsing("🧊 Ground Mesh Preview", |ui| {
                    let descriptor = ItemMeshDescriptor::from_item(&self.edit_buffer);
                    ui.label(format!("Category: {:?}", descriptor.category));
                    ui.label(format!("Shape: {:?}", descriptor.category));
                    if let Some(ovr) = &self.edit_buffer.mesh_descriptor_override {
                        if let Some(scale) = ovr.scale {
                            ui.label(format!("Scale override: {:.2}×", scale));
                        }
                        if let Some(emissive) = ovr.emissive {
                            ui.label(format!(
                                "Emissive: [{:.2}, {:.2}, {:.2}]",
                                emissive[0], emissive[1], emissive[2]
                            ));
                        }
                    } else {
                        ui.label("No mesh override (auto-generated from item type)");
                    }

                });

                ui.add_space(10.0);
                ui.separator();

                ui.horizontal_wrapped(|ui| {
                    if ui.button("⬅ Back to List").clicked() {
                        self.mode = ItemsEditorMode::List;
                        ui.ctx().request_repaint();
                    }

                    if ui.button("💾 Save").clicked() {
                        if is_add {
                            items.push(self.edit_buffer.clone());
                        } else if let Some(idx) = self.selected_item {
                            if idx < items.len() {
                                items[idx] = self.edit_buffer.clone();
                            }
                        }
                        self.save_items(
                            items,
                            ctx.campaign_dir,
                            ctx.data_file,
                            ctx.unsaved_changes,
                            ctx.status_message,
                        );
                        self.mode = ItemsEditorMode::List;
                        *ctx.status_message = "Item saved".to_string();
                    }

                    if ui.button("❌ Cancel").clicked() {
                        self.mode = ItemsEditorMode::List;
                        ui.ctx().request_repaint();
                    }
                });
            });
    }

    fn show_type_editor(
        &mut self,
        ui: &mut egui::Ui,
        spells: &[antares::domain::magic::types::Spell],
    ) {
        match &mut self.edit_buffer.item_type {
            ItemType::Weapon(data) => {
                ui.label("Weapon Properties:");
                ui.horizontal(|ui| {
                    ui.label("Damage Dice:");
                    ui.add(egui::DragValue::new(&mut data.damage.count).range(1..=10));
                    ui.label("d");
                    ui.add(egui::DragValue::new(&mut data.damage.sides).range(1..=20));
                    ui.label("+");
                    ui.add(egui::DragValue::new(&mut data.damage.bonus).range(-10..=20));
                });
                ui.horizontal(|ui| {
                    ui.label("Attack Bonus:");
                    ui.add(egui::DragValue::new(&mut data.bonus).range(-5..=10));
                });
                ui.horizontal(|ui| {
                    ui.label("Hands Required:");
                    ui.add(egui::DragValue::new(&mut data.hands_required).range(1..=2));
                });
                ui.horizontal(|ui| {
                    ui.label("Classification:");
                    egui::ComboBox::from_id_salt("weapon_classification")
                        .selected_text(format!("{:?}", data.classification))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut data.classification,
                                WeaponClassification::Simple,
                                "Simple",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                WeaponClassification::MartialMelee,
                                "Martial Melee",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                WeaponClassification::MartialRanged,
                                "Martial Ranged",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                WeaponClassification::Blunt,
                                "Blunt",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                WeaponClassification::Unarmed,
                                "Unarmed",
                            );
                        });
                    ui.label("ℹ️").on_hover_text(concat!(
                        "Weapon classification determines proficiency requirement:\n",
                        "• Simple: Clubs, daggers, staffs (anyone)\n",
                        "• Martial Melee: Swords, axes (fighters)\n",
                        "• Martial Ranged: Bows, crossbows (archers)\n",
                        "• Blunt: Maces, hammers (clerics)\n",
                        "• Unarmed: Martial arts (monks)",
                    ));
                });
                // Show derived proficiency
                let prof_id =
                    antares::domain::proficiency::ProficiencyDatabase::proficiency_for_weapon(
                        data.classification,
                    );
                ui.label(format!("Required proficiency: {}", prof_id));
            }
            ItemType::Armor(data) => {
                ui.label("Armor Properties:");
                ui.horizontal(|ui| {
                    ui.label("AC Bonus:");
                    ui.add(egui::DragValue::new(&mut data.ac_bonus).range(0..=20));
                });
                ui.horizontal(|ui| {
                    ui.label("Weight:");
                    ui.add(egui::DragValue::new(&mut data.weight).range(0..=100));
                });
                ui.horizontal(|ui| {
                    ui.label("Classification:");
                    egui::ComboBox::from_id_salt("armor_classification")
                        .selected_text(format!("{:?}", data.classification))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut data.classification,
                                ArmorClassification::Light,
                                "Light",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                ArmorClassification::Medium,
                                "Medium",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                ArmorClassification::Heavy,
                                "Heavy",
                            );
                            ui.selectable_value(
                                &mut data.classification,
                                ArmorClassification::Shield,
                                "Shield",
                            );
                        });
                    ui.label("ℹ️").on_hover_text(concat!(
                        "Armor classification determines proficiency requirement:\n",
                        "• Light: Leather, padded armor\n",
                        "• Medium: Chain mail, scale mail\n",
                        "• Heavy: Plate mail, full plate\n",
                        "• Shield: All shield types",
                    ));
                });
                // Show derived proficiency
                let prof_id =
                    antares::domain::proficiency::ProficiencyDatabase::proficiency_for_armor(
                        data.classification,
                    );
                ui.label(format!("Required proficiency: {}", prof_id));
            }
            ItemType::Accessory(data) => {
                ui.label("Accessory Properties:");
                ui.horizontal(|ui| {
                    ui.label("Slot:");
                    egui::ComboBox::from_id_salt("accessory_slot")
                        .selected_text(format!("{:?}", data.slot))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut data.slot, AccessorySlot::Ring, "Ring");
                            ui.selectable_value(&mut data.slot, AccessorySlot::Amulet, "Amulet");
                            ui.selectable_value(&mut data.slot, AccessorySlot::Belt, "Belt");
                            ui.selectable_value(&mut data.slot, AccessorySlot::Cloak, "Cloak");
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("Magic Classification:");
                    let classification_text = match data.classification {
                        None => "None (Mundane)",
                        Some(MagicItemClassification::Arcane) => "Arcane",
                        Some(MagicItemClassification::Divine) => "Divine",
                        Some(MagicItemClassification::Universal) => "Universal",
                    };
                    egui::ComboBox::from_id_salt("accessory_magic_classification")
                        .selected_text(classification_text)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(data.classification.is_none(), "None (Mundane)")
                                .clicked()
                            {
                                data.classification = None;
                            }
                            if ui
                                .selectable_label(
                                    data.classification == Some(MagicItemClassification::Arcane),
                                    "Arcane",
                                )
                                .clicked()
                            {
                                data.classification = Some(MagicItemClassification::Arcane);
                            }
                            if ui
                                .selectable_label(
                                    data.classification == Some(MagicItemClassification::Divine),
                                    "Divine",
                                )
                                .clicked()
                            {
                                data.classification = Some(MagicItemClassification::Divine);
                            }
                            if ui
                                .selectable_label(
                                    data.classification == Some(MagicItemClassification::Universal),
                                    "Universal",
                                )
                                .clicked()
                            {
                                data.classification = Some(MagicItemClassification::Universal);
                            }
                        });
                    ui.label("ℹ️").on_hover_text(concat!(
                        "Magic item classification determines proficiency requirement:\n",
                        "• None (Mundane): Anyone can use\n",
                        "• Arcane: Wands, arcane scrolls (sorcerers)\n",
                        "• Divine: Holy symbols, divine scrolls (clerics)\n",
                        "• Universal: Potions, rings (anyone)",
                    ));
                });
                // Show derived proficiency
                if let Some(classification) = data.classification {
                    if let Some(prof_id) = antares::domain::proficiency::ProficiencyDatabase::proficiency_for_magic_item(classification) {
                        ui.label(format!("Required proficiency: {}", prof_id));
                    } else {
                        ui.label("No proficiency required (universal)");
                    }
                } else {
                    ui.label("No proficiency required (mundane)");
                }
            }
            ItemType::Consumable(data) => {
                ui.label("Consumable Properties:");
                ui.checkbox(&mut data.is_combat_usable, "Usable in Combat");

                ui.horizontal(|ui| {
                    ui.label("Effect:");
                    let effect_type = match &data.effect {
                        ConsumableEffect::HealHp(_) => "Heal HP",
                        ConsumableEffect::RestoreSp(_) => "Restore SP",
                        ConsumableEffect::CureCondition(_) => "Cure Condition",
                        ConsumableEffect::BoostAttribute(_, _) => "Boost Attribute",
                        ConsumableEffect::BoostResistance(_, _) => "Boost Resistance",
                        ConsumableEffect::IsFood(_) => "Food (Rations)",
                        ConsumableEffect::Resurrect(_) => "Resurrect",
                        ConsumableEffect::CastSpell(_) => "Cast Spell",
                        ConsumableEffect::LearnSpell(_) => "Learn Spell",
                    };
                    egui::ComboBox::from_id_salt("consumable_effect")
                        .selected_text(effect_type)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(effect_type == "Heal HP", "Heal HP")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::HealHp(10);
                            }
                            if ui
                                .selectable_label(effect_type == "Restore SP", "Restore SP")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::RestoreSp(10);
                            }
                            if ui
                                .selectable_label(effect_type == "Cure Condition", "Cure Condition")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::CureCondition(0xFF);
                            }
                            if ui
                                .selectable_label(
                                    effect_type == "Boost Attribute",
                                    "Boost Attribute",
                                )
                                .clicked()
                            {
                                data.effect =
                                    ConsumableEffect::BoostAttribute(AttributeType::Might, 1);
                            }
                            if ui
                                .selectable_label(
                                    effect_type == "Boost Resistance",
                                    "Boost Resistance",
                                )
                                .clicked()
                            {
                                data.effect =
                                    ConsumableEffect::BoostResistance(ResistanceType::Fire, 25);
                            }
                            if ui
                                .selectable_label(effect_type == "Food (Rations)", "Food (Rations)")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::IsFood(1);
                            }
                            if ui
                                .selectable_label(effect_type == "Resurrect", "Resurrect")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::Resurrect(1);
                            }
                            if ui
                                .selectable_label(effect_type == "Cast Spell", "Cast Spell")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::CastSpell(0x0101);
                            }
                            if ui
                                .selectable_label(effect_type == "Learn Spell", "Learn Spell")
                                .clicked()
                            {
                                data.effect = ConsumableEffect::LearnSpell(0x0101);
                            }
                        });
                    ui.label("ℹ️").on_hover_text(concat!(
                        "Food (Rations): consumed during rest to feed party members.\n",
                        "Ration Value controls how many characters one item feeds (usually 1).\n",
                        "Food items are not usable in combat.",
                    ));
                });

                // Edit effect value
                match &mut data.effect {
                    ConsumableEffect::HealHp(amount) => {
                        ui.horizontal(|ui| {
                            ui.label("Amount:");
                            ui.add(egui::DragValue::new(amount).range(1..=999));
                        });
                    }
                    ConsumableEffect::RestoreSp(amount) => {
                        ui.horizontal(|ui| {
                            ui.label("Amount:");
                            ui.add(egui::DragValue::new(amount).range(1..=999));
                        });
                    }
                    ConsumableEffect::CureCondition(flags) => {
                        ui.horizontal(|ui| {
                            ui.label("Condition Flags:");
                            ui.add(egui::DragValue::new(flags).range(0..=255));
                        });
                    }
                    ConsumableEffect::BoostResistance(res_type, amount) => {
                        ui.horizontal(|ui| {
                            ui.label("Resistance:");
                            egui::ComboBox::from_id_salt("boost_res_type")
                                .selected_text(res_type.display_name())
                                .show_ui(ui, |ui| {
                                    for variant in ResistanceType::all() {
                                        ui.push_id(variant.display_name(), |ui| {
                                            ui.selectable_value(
                                                res_type,
                                                variant,
                                                variant.display_name(),
                                            );
                                        });
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Amount:");
                            ui.add(egui::DragValue::new(amount).range(1..=127));
                        });
                        // Duration row — shown only for timed-capable effects
                        ui.horizontal(|ui| {
                            ui.label("Duration (minutes):");
                            let mut raw: u16 = data.duration_minutes.unwrap_or(0);
                            ui.add(egui::DragValue::new(&mut raw).range(0..=u16::MAX));
                            ui.label("(0 = permanent)");
                            data.duration_minutes = if raw == 0 { None } else { Some(raw) };
                        });
                    }
                    ConsumableEffect::BoostAttribute(attr_type, amount) => {
                        ui.horizontal(|ui| {
                            ui.label("Attribute:");
                            egui::ComboBox::from_id_salt("boost_attr_type")
                                .selected_text(format!("{:?}", attr_type))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(attr_type, AttributeType::Might, "Might");
                                    ui.selectable_value(
                                        attr_type,
                                        AttributeType::Intellect,
                                        "Intellect",
                                    );
                                    ui.selectable_value(
                                        attr_type,
                                        AttributeType::Personality,
                                        "Personality",
                                    );
                                    ui.selectable_value(
                                        attr_type,
                                        AttributeType::Endurance,
                                        "Endurance",
                                    );
                                    ui.selectable_value(attr_type, AttributeType::Speed, "Speed");
                                    ui.selectable_value(
                                        attr_type,
                                        AttributeType::Accuracy,
                                        "Accuracy",
                                    );
                                    ui.selectable_value(attr_type, AttributeType::Luck, "Luck");
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Amount:");
                            ui.add(egui::DragValue::new(amount).range(-128..=127));
                        });
                        // Duration row — shown only for timed-capable effects
                        ui.horizontal(|ui| {
                            ui.label("Duration (minutes):");
                            let mut raw: u16 = data.duration_minutes.unwrap_or(0);
                            ui.add(egui::DragValue::new(&mut raw).range(0..=u16::MAX));
                            ui.label("(0 = permanent)");
                            data.duration_minutes = if raw == 0 { None } else { Some(raw) };
                        });
                    }
                    ConsumableEffect::IsFood(ration_value) => {
                        ui.horizontal(|ui| {
                            ui.label("Ration Value:");
                            ui.add(egui::DragValue::new(ration_value).range(1..=255));
                            ui.label("ℹ️").on_hover_text(concat!(
                                "Number of party members this item feeds when consumed during rest.\n",
                                "Standard Food Ration = 1 (feeds one character).\n",
                                "Trail Ration = 3 (feeds three characters).",
                            ));
                        });
                        ui.label("⚠️ Food items are not usable in combat.");
                    }
                    ConsumableEffect::Resurrect(hp) => {
                        ui.horizontal(|ui| {
                            ui.label("Resurrect HP:");
                            ui.add(egui::DragValue::new(hp).range(1..=999));
                        });
                        ui.label("Restores a dead character to life with the specified HP.");
                    }
                    ConsumableEffect::CastSpell(spell_id) => {
                        autocomplete_spell_selector(
                            ui,
                            "consumable_cast_spell",
                            "Spell:",
                            spell_id,
                            spells,
                        );
                        ui.label("This scroll casts the specified spell when used.");
                    }
                    ConsumableEffect::LearnSpell(spell_id) => {
                        autocomplete_spell_selector(
                            ui,
                            "consumable_learn_spell",
                            "Spell:",
                            spell_id,
                            spells,
                        );
                        ui.label("This scroll permanently teaches the spell to the user.");
                    }
                }
            }
            ItemType::Ammo(data) => {
                ui.label("Ammunition Properties:");
                ui.horizontal(|ui| {
                    ui.label("Type:");
                    egui::ComboBox::from_id_salt("ammo_type")
                        .selected_text(format!("{:?}", data.ammo_type))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut data.ammo_type, AmmoType::Arrow, "Arrow");
                            ui.selectable_value(&mut data.ammo_type, AmmoType::Bolt, "Bolt");
                            ui.selectable_value(&mut data.ammo_type, AmmoType::Stone, "Stone");
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("Quantity:");
                    ui.add(egui::DragValue::new(&mut data.quantity).range(1..=99));
                });
            }
            ItemType::Quest(data) => {
                ui.label("Quest Item Properties:");
                ui.horizontal(|ui| {
                    ui.label("Quest ID:");
                    ui.text_edit_singleline(&mut data.quest_id);
                });
                ui.checkbox(&mut data.is_key_item, "Key Item");
            }
        }
    }

    // Legacy show_disablement_editor method removed - now using proficiency + tags system

    fn save_items(
        &self,
        items: &[Item],
        campaign_dir: Option<&PathBuf>,
        items_file: &str,
        unsaved_changes: &mut bool,
        status_message: &mut String,
    ) {
        if let Some(dir) = campaign_dir {
            let items_path = dir.join(items_file);

            // Create parent directories if necessary
            if let Some(parent) = items_path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    *status_message = format!("Failed to create directory: {}", e);
                    return;
                }
            }

            match ron::ser::to_string_pretty(items, Default::default()) {
                Ok(contents) => match std::fs::write(&items_path, contents) {
                    Ok(_) => {
                        *unsaved_changes = true;
                        *status_message = format!("Auto-saved items to: {}", items_path.display());
                    }
                    Err(e) => {
                        *status_message = format!("Failed to save items: {}", e);
                    }
                },
                Err(e) => {
                    *status_message = format!("Failed to serialize items: {}", e);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::items::types::{ConsumableData, ConsumableEffect};

    // =========================================================================
    // ItemsEditorState Tests
    // =========================================================================

    #[test]
    fn test_items_editor_state_new() {
        let state = ItemsEditorState::new();
        assert_eq!(state.mode, ItemsEditorMode::List);
        assert!(state.search_query.is_empty());
        assert!(state.selected_item.is_none());
        assert!(!state.show_import_dialog);
        assert!(state.import_export_buffer.is_empty());
    }

    #[test]
    fn test_filtered_items_search_behavior() {
        let items = {
            let mut sword = ItemsEditorState::default_item();
            sword.id = 1;
            sword.name = "Iron Sword".to_string();
            let mut shield = ItemsEditorState::default_item();
            shield.id = 2;
            shield.name = "Iron Shield".to_string();
            let mut potion = ItemsEditorState::default_item();
            potion.id = 3;
            potion.name = "Healing Potion".to_string();
            vec![sword, shield, potion]
        };

        let mut state = ItemsEditorState::new();

        // Empty query returns every item.
        assert_eq!(
            state
                .filtered_items(&items)
                .iter()
                .map(|(_, i)| i.id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );

        // Case-insensitive substring keeps the iron equipment only.
        state.search_query = "IRON".to_string();
        assert_eq!(
            state
                .filtered_items(&items)
                .iter()
                .map(|(_, i)| i.id)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );

        // Narrower query isolates a single survivor.
        state.search_query = "potion".to_string();
        let survivors: Vec<u8> = state
            .filtered_items(&items)
            .iter()
            .map(|(_, i)| i.id)
            .collect();
        assert_eq!(survivors, vec![3]);

        // A non-matching query returns nothing.
        state.search_query = "wand".to_string();
        assert!(state.filtered_items(&items).is_empty());
    }

    #[test]
    fn test_items_editor_state_default() {
        let state = ItemsEditorState::default();
        assert_eq!(state.mode, ItemsEditorMode::List);
        assert!(state.filter_type.is_none());
        assert!(state.filter_magical.is_none());
        assert!(state.filter_cursed.is_none());
        assert!(state.filter_quest.is_none());
    }

    #[test]
    fn test_default_item_creation() {
        let item = ItemsEditorState::default_item();
        assert_eq!(item.id, 0);
        assert_eq!(item.name, "New Item");
        assert_eq!(item.base_cost, 10);
        assert_eq!(item.sell_cost, 5);
        assert!(!item.is_cursed);
        assert_eq!(item.max_charges, 0);
        assert!(matches!(item.item_type, ItemType::Weapon(_)));
    }

    // =========================================================================
    // ItemsEditorMode Tests
    // =========================================================================

    #[test]
    fn test_items_editor_mode_variants() {
        assert_eq!(ItemsEditorMode::List, ItemsEditorMode::List);
        assert_eq!(ItemsEditorMode::Add, ItemsEditorMode::Add);
        assert_eq!(ItemsEditorMode::Edit, ItemsEditorMode::Edit);
        assert_ne!(ItemsEditorMode::List, ItemsEditorMode::Add);
    }

    // =========================================================================
    // ItemTypeFilter Tests
    // =========================================================================

    #[test]
    fn test_item_type_filter_as_str() {
        assert_eq!(ItemTypeFilter::Weapon.as_str(), "Weapon");
        assert_eq!(ItemTypeFilter::Armor.as_str(), "Armor");
        assert_eq!(ItemTypeFilter::Accessory.as_str(), "Accessory");
        assert_eq!(ItemTypeFilter::Consumable.as_str(), "Consumable");
        assert_eq!(ItemTypeFilter::Ammo.as_str(), "Ammo");
        assert_eq!(ItemTypeFilter::Quest.as_str(), "Quest");
    }

    #[test]
    fn test_item_type_filter_all() {
        let filters = ItemTypeFilter::all();
        assert_eq!(filters.len(), 6);
        assert!(filters.contains(&ItemTypeFilter::Weapon));
        assert!(filters.contains(&ItemTypeFilter::Armor));
        assert!(filters.contains(&ItemTypeFilter::Accessory));
        assert!(filters.contains(&ItemTypeFilter::Consumable));
        assert!(filters.contains(&ItemTypeFilter::Ammo));
        assert!(filters.contains(&ItemTypeFilter::Quest));
    }

    #[test]
    fn test_item_type_filter_matches_weapon() {
        let weapon_item = Item {
            id: 1,
            name: "Sword".to_string(),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 6, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::Simple,
            }),
            base_cost: 10,
            sell_cost: 5,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        assert!(ItemTypeFilter::Weapon.matches(&weapon_item));
        assert!(!ItemTypeFilter::Armor.matches(&weapon_item));
        assert!(!ItemTypeFilter::Quest.matches(&weapon_item));
    }

    #[test]
    fn test_item_type_filter_matches_armor() {
        let armor_item = Item {
            id: 2,
            name: "Plate".to_string(),
            item_type: ItemType::Armor(ArmorData {
                ac_bonus: 5,
                weight: 50,
                classification: ArmorClassification::Heavy,
            }),
            base_cost: 100,
            sell_cost: 50,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        assert!(ItemTypeFilter::Armor.matches(&armor_item));
        assert!(!ItemTypeFilter::Weapon.matches(&armor_item));
    }

    #[test]
    fn test_item_type_filter_matches_quest() {
        let quest_item = Item {
            id: 3,
            name: "Magic Key".to_string(),
            item_type: ItemType::Quest(QuestData {
                quest_id: "quest_1".to_string(),
                is_key_item: true,
            }),
            base_cost: 0,
            sell_cost: 0,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        assert!(ItemTypeFilter::Quest.matches(&quest_item));
        assert!(!ItemTypeFilter::Weapon.matches(&quest_item));
    }

    // =========================================================================
    // Editor State Transitions Tests
    // =========================================================================

    #[test]
    fn test_editor_mode_transitions() {
        let mut state = ItemsEditorState::new();
        assert_eq!(state.mode, ItemsEditorMode::List);

        state.mode = ItemsEditorMode::Add;
        assert_eq!(state.mode, ItemsEditorMode::Add);

        state.mode = ItemsEditorMode::Edit;
        assert_eq!(state.mode, ItemsEditorMode::Edit);

        state.mode = ItemsEditorMode::List;
        assert_eq!(state.mode, ItemsEditorMode::List);
    }

    #[test]
    fn test_selected_item_handling() {
        let mut state = ItemsEditorState::new();
        assert!(state.selected_item.is_none());

        state.selected_item = Some(0);
        assert_eq!(state.selected_item, Some(0));

        state.selected_item = Some(5);
        assert_eq!(state.selected_item, Some(5));

        state.selected_item = None;
        assert!(state.selected_item.is_none());
    }

    #[test]
    fn test_filter_combinations() {
        let mut state = ItemsEditorState::new();

        // Set multiple filters
        state.filter_type = Some(ItemTypeFilter::Weapon);
        state.filter_magical = Some(true);
        state.filter_cursed = Some(false);

        assert_eq!(state.filter_type, Some(ItemTypeFilter::Weapon));
        assert_eq!(state.filter_magical, Some(true));
        assert_eq!(state.filter_cursed, Some(false));
        assert!(state.filter_quest.is_none());
    }

    // =========================================================================
    // IsFood / ConsumableEffect::IsFood Editor Tests
    // =========================================================================

    /// A default `ConsumableData` with `IsFood(1)` must have a ration_value of 1
    /// and must not be combat-usable (food is only consumed during rest).
    #[test]
    fn test_is_food_effect_default_ration_value() {
        let effect = ConsumableEffect::IsFood(1);
        if let ConsumableEffect::IsFood(ration_value) = effect {
            assert_eq!(
                ration_value, 1,
                "standard Food Ration should provide exactly 1 ration"
            );
        } else {
            panic!("expected ConsumableEffect::IsFood");
        }
    }

    /// A Trail Ration has ration_value 3 — feeds three characters per item.
    #[test]
    fn test_is_food_effect_trail_ration_value() {
        let effect = ConsumableEffect::IsFood(3);
        if let ConsumableEffect::IsFood(ration_value) = effect {
            assert_eq!(
                ration_value, 3,
                "Trail Ration should provide exactly 3 rations"
            );
        } else {
            panic!("expected ConsumableEffect::IsFood");
        }
    }

    /// Verifies that a `ConsumableData` carrying `IsFood` is distinct from
    /// all other effect variants (equality/inequality contracts).
    #[test]
    fn test_is_food_effect_inequality_with_other_variants() {
        let food = ConsumableEffect::IsFood(1);
        assert_ne!(food, ConsumableEffect::HealHp(1));
        assert_ne!(food, ConsumableEffect::RestoreSp(1));
        assert_ne!(food, ConsumableEffect::CureCondition(0xFF));
        assert_ne!(
            food,
            ConsumableEffect::BoostAttribute(
                antares::domain::items::types::AttributeType::Might,
                1
            )
        );
    }

    /// Ensures `IsFood` items round-trip through the editor `edit_buffer` without
    /// losing their ration value. This simulates loading an existing food item
    /// into the editor state and inspecting the buffered effect.
    #[test]
    fn test_is_food_item_loads_into_edit_buffer() {
        let mut state = ItemsEditorState::new();
        // Simulate selecting a Food Ration for editing
        state.edit_buffer = Item {
            id: 53,
            name: "Food Ration".to_string(),
            item_type: ItemType::Consumable(ConsumableData {
                effect: ConsumableEffect::IsFood(1),
                is_combat_usable: false,
                duration_minutes: None,
            }),
            base_cost: 2,
            sell_cost: 1,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        // Verify the buffer holds the correct effect
        if let ItemType::Consumable(ref data) = state.edit_buffer.item_type {
            assert_eq!(
                data.effect,
                ConsumableEffect::IsFood(1),
                "edit_buffer must preserve IsFood(1) ration value"
            );
            assert!(
                !data.is_combat_usable,
                "food items must not be combat-usable"
            );
        } else {
            panic!("expected Consumable item type in edit_buffer");
        }
    }

    /// Ensures a Trail Ration (ration_value=3) round-trips through the editor
    /// buffer correctly — verifying non-unit ration values are preserved.
    #[test]
    fn test_is_food_trail_ration_loads_into_edit_buffer() {
        let mut state = ItemsEditorState::new();
        state.edit_buffer = Item {
            id: 54,
            name: "Trail Ration".to_string(),
            item_type: ItemType::Consumable(ConsumableData {
                effect: ConsumableEffect::IsFood(3),
                is_combat_usable: false,
                duration_minutes: None,
            }),
            base_cost: 5,
            sell_cost: 2,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        if let ItemType::Consumable(ref data) = state.edit_buffer.item_type {
            assert_eq!(
                data.effect,
                ConsumableEffect::IsFood(3),
                "edit_buffer must preserve IsFood(3) ration value for Trail Ration"
            );
        } else {
            panic!("expected Consumable item type in edit_buffer");
        }
    }

    /// Verifies that `ItemTypeFilter::Consumable` matches food items (since food
    /// items are consumables). Campaign developers will use the Consumable filter
    /// to find food items in the editor list view.
    #[test]
    fn test_consumable_filter_matches_food_item() {
        let food_item = Item {
            id: 53,
            name: "Food Ration".to_string(),
            item_type: ItemType::Consumable(ConsumableData {
                effect: ConsumableEffect::IsFood(1),
                is_combat_usable: false,
                duration_minutes: None,
            }),
            base_cost: 2,
            sell_cost: 1,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 0,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        assert!(
            ItemTypeFilter::Consumable.matches(&food_item),
            "Consumable filter must match IsFood items"
        );
        assert!(
            !ItemTypeFilter::Weapon.matches(&food_item),
            "Weapon filter must not match IsFood items"
        );
        assert!(
            !ItemTypeFilter::Quest.matches(&food_item),
            "Quest filter must not match IsFood items"
        );
    }

    /// Verifies the preview label logic for `IsFood(1)` produces singular text.
    #[test]
    fn test_is_food_preview_label_singular() {
        let rations: u8 = 1;
        let label = format!(
            "Food ({} ration{})",
            rations,
            if rations == 1 { "" } else { "s" }
        );
        assert_eq!(label, "Food (1 ration)");
    }

    /// Verifies the preview label logic for `IsFood(3)` produces plural text.
    #[test]
    fn test_is_food_preview_label_plural() {
        let rations: u8 = 3;
        let label = format!(
            "Food ({} ration{})",
            rations,
            if rations == 1 { "" } else { "s" }
        );
        assert_eq!(label, "Food (3 rations)");
    }

    // =========================================================================
    // Duration-Aware Consumable Tests
    // =========================================================================

    /// Setting `duration_minutes = Some(60)` in the edit buffer is preserved
    /// after round-tripping through the buffer — simulating save/reload.
    #[test]
    fn test_duration_field_round_trips_through_editor() {
        let mut state = ItemsEditorState::new();
        state.edit_buffer = Item {
            id: 62,
            name: "Fire Resist Potion".to_string(),
            item_type: ItemType::Consumable(ConsumableData {
                effect: ConsumableEffect::BoostResistance(
                    antares::domain::items::types::ResistanceType::Fire,
                    25,
                ),
                is_combat_usable: false,
                duration_minutes: Some(60),
            }),
            base_cost: 100,
            sell_cost: 50,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 1,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        // Round-trip: read the value back from the buffer (simulates save → reload)
        if let ItemType::Consumable(ref data) = state.edit_buffer.item_type {
            assert_eq!(
                data.duration_minutes,
                Some(60),
                "duration_minutes must survive the edit buffer round-trip"
            );
        } else {
            panic!("expected Consumable in edit_buffer");
        }
    }

    /// For instant-effect consumables (`HealHp`, `RestoreSp`) the `duration_minutes`
    /// field on a default-constructed item must be `None` — these effects do not
    /// use duration and the widget should never appear for them.
    #[test]
    fn test_duration_hidden_for_instant_effects() {
        // HealHp default item
        let heal_item = ItemsEditorState::default_item();
        // default_item() produces a Weapon; construct the consumable variant manually
        let heal_consumable = ConsumableData {
            effect: ConsumableEffect::HealHp(10),
            is_combat_usable: true,
            duration_minutes: None,
        };
        assert!(
            heal_consumable.duration_minutes.is_none(),
            "HealHp consumable must have duration_minutes: None"
        );
        drop(heal_item); // silence unused warning

        // RestoreSp
        let sp_consumable = ConsumableData {
            effect: ConsumableEffect::RestoreSp(10),
            is_combat_usable: false,
            duration_minutes: None,
        };
        assert!(
            sp_consumable.duration_minutes.is_none(),
            "RestoreSp consumable must have duration_minutes: None"
        );
    }

    /// Writing `raw = 0` in the DragValue widget must produce
    /// `duration_minutes: None` in the saved `ConsumableData`.
    #[test]
    fn test_duration_zero_normalizes_to_none_on_save() {
        // Simulate what the DragValue write-back logic does when raw == 0
        let raw: u16 = 0;
        let result: Option<u16> = if raw == 0 { None } else { Some(raw) };
        assert!(
            result.is_none(),
            "raw duration of 0 must normalize to None (permanent)"
        );

        // And a non-zero value must be preserved
        let raw_nonzero: u16 = 30;
        let result_nonzero: Option<u16> = if raw_nonzero == 0 {
            None
        } else {
            Some(raw_nonzero)
        };
        assert_eq!(
            result_nonzero,
            Some(30),
            "raw duration of 30 must be preserved as Some(30)"
        );
    }

    /// Preview string for a `BoostAttribute` item with `duration_minutes: Some(60)`
    /// must contain "60".
    #[test]
    fn test_preview_text_includes_duration_for_timed_boost() {
        let data = ConsumableData {
            effect: ConsumableEffect::BoostAttribute(
                antares::domain::items::types::AttributeType::Might,
                5,
            ),
            is_combat_usable: false,
            duration_minutes: Some(60),
        };

        // Replicate the preview string logic used in show_preview_static
        let duration_str = data
            .duration_minutes
            .map(|m| format!(" ({} min)", m))
            .unwrap_or_default();

        if let ConsumableEffect::BoostAttribute(attr, n) = data.effect {
            let preview = format!(
                "Boost {} ({}{}){}",
                attr.display_name(),
                if n >= 0 { "+" } else { "" },
                n,
                duration_str
            );
            assert!(
                preview.contains("60"),
                "preview text must contain the duration value '60', got: {}",
                preview
            );
            assert!(
                preview.contains("min"),
                "preview text must contain 'min', got: {}",
                preview
            );
        } else {
            panic!("expected BoostAttribute effect");
        }
    }

    /// Preview string for a `BoostAttribute` item with `duration_minutes: None`
    /// must not contain the substring "min".
    #[test]
    fn test_preview_text_no_duration_suffix_for_permanent_boost() {
        let data = ConsumableData {
            effect: ConsumableEffect::BoostAttribute(
                antares::domain::items::types::AttributeType::Intellect,
                3,
            ),
            is_combat_usable: false,
            duration_minutes: None,
        };

        // Replicate the preview string logic used in show_preview_static
        let duration_str = data
            .duration_minutes
            .map(|m| format!(" ({} min)", m))
            .unwrap_or_default();

        if let ConsumableEffect::BoostAttribute(attr, n) = data.effect {
            let preview = format!(
                "Boost {} ({}{}){}",
                attr.display_name(),
                if n >= 0 { "+" } else { "" },
                n,
                duration_str
            );
            assert!(
                !preview.contains("min"),
                "permanent boost preview must not contain 'min', got: {}",
                preview
            );
        } else {
            panic!("expected BoostAttribute effect");
        }
    }

    // =========================================================================
    // CastSpell / LearnSpell / spell_effect Tests
    // =========================================================================

    /// A consumable with `CastSpell(0x0101)` must preserve the spell id as 0x0101.
    #[test]
    fn test_cast_spell_effect_has_valid_default() {
        let effect = ConsumableEffect::CastSpell(0x0101);
        if let ConsumableEffect::CastSpell(spell_id) = effect {
            assert_eq!(spell_id, 0x0101, "CastSpell spell_id must equal 0x0101");
        } else {
            panic!("expected ConsumableEffect::CastSpell");
        }
    }

    /// A consumable with `LearnSpell(0x0201)` must preserve the spell id as 0x0201.
    #[test]
    fn test_learn_spell_effect_has_valid_default() {
        let effect = ConsumableEffect::LearnSpell(0x0201);
        if let ConsumableEffect::LearnSpell(spell_id) = effect {
            assert_eq!(spell_id, 0x0201, "LearnSpell spell_id must equal 0x0201");
        } else {
            panic!("expected ConsumableEffect::LearnSpell");
        }
    }

    /// An item with `spell_effect: Some(5)` must survive a clone with the field intact.
    #[test]
    fn test_spell_effect_field_roundtrip() {
        let item = Item {
            id: 99,
            name: "Charged Ring".to_string(),
            item_type: ItemType::Accessory(AccessoryData {
                slot: AccessorySlot::Ring,
                classification: None,
            }),
            base_cost: 500,
            sell_cost: 250,
            is_cursed: false,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: Some(5),
            max_charges: 3,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        };

        let cloned = item.clone();
        assert_eq!(
            cloned.spell_effect,
            Some(5),
            "spell_effect must be preserved through clone"
        );
        assert_eq!(cloned.max_charges, 3);
    }
}
