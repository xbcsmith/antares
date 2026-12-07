// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! OBJ and GLB importer tab UI.
//!
//! This module renders the Campaign Builder Importer tab, lets users inspect
//! imported OBJ and GLB meshes, edit per-mesh colors, manage custom palette
//! entries, and export the result as a `CreatureDefinition` RON asset.
//!
//! # Examples
//!
//! ```ignore
//! use campaign_builder::logging::Logger;
//! use campaign_builder::obj_importer::ObjImporterState;
//! use campaign_builder::obj_importer_ui::show_obj_importer_tab;
//! use eframe::egui;
//! use std::path::PathBuf;
//!
//! let ctx = egui::Context::default();
//! let mut importer = ObjImporterState::new();
//! let mut logger = Logger::default();
//! let campaign_dir = Some(PathBuf::from("/tmp/campaign"));
//!
//! egui::CentralPanel::default().show(&ctx, |ui| {
//!     let _ = show_obj_importer_tab(
//!         ui,
//!         &mut importer,
//!         campaign_dir.as_ref(),
//!         "data/landscape.ron",
//!         &mut logger,
//!     );
//! });
//! ```

use crate::color_palette::{palette_entries, PaletteEntry};
use crate::creature_assets::{CreatureAssetError, CreatureAssetManager};
use crate::creature_id_manager::CreatureCategory;
use crate::logging::{category, Logger};
use crate::mesh_bounds::MeshBoundsError;
use crate::mesh_glb_io::{glb_y_offset_from_file, TextureKind};
use crate::obj_importer::{
    ExportType, GlbExportMode, ImportSourceFormat, ImportedMaterialSwatch, ImportedMesh,
    ImportedMeshColorSource, ImportedMtlSourceKind, ImportedTexturePayload, ImporterMode,
    ObjImporterState,
};
use crate::ui_helpers::TwoColumnLayout;
use antares::domain::items::{
    AccessoryData, AccessorySlot, AmmoData, AmmoType, ArmorClassification, ArmorData,
    ConsumableData, ConsumableEffect, Item, ItemType, QuestData, WeaponClassification, WeaponData,
};
use antares::domain::types::{
    CreatureId, DiceRoll, FurnitureMeshId, ItemId, LandscapeId, LandscapeMeshId, LANDSCAPE_ID_MIN,
    LANDSCAPE_MESH_ID_MIN,
};
use antares::domain::visual::item_mesh::ItemMeshCategory;
use antares::domain::visual::{CreatureDefinition, CreatureReference, MeshTransform};
use antares::domain::world::furniture::FurnitureDefinition;
use antares::domain::world::landscape::{LandscapeCategory, LandscapeDefinition, LandscapeFlags};
use antares::domain::world::object_mesh::{ObjectMeshError, ObjectMeshRegistryFile};
use antares::domain::world::{FurnitureCategory, FurnitureFlags, FurnitureMaterial, FurnitureType};
use eframe::egui;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors that can occur when importing a model file into editor state.
#[derive(Debug, thiserror::Error)]
enum ObjImportError {
    /// The file could not be loaded or parsed.
    #[error("Failed to load '{path}': {message}")]
    LoadFailed { path: String, message: String },
    /// The file extension is not a supported import format.
    #[error("Unsupported file format '.{extension}'; supported formats are .obj and .glb")]
    UnknownFormat { extension: String },
}

/// Signal emitted by the importer tab when an export completes.
///
/// # Examples
///
/// ```ignore
/// use campaign_builder::obj_importer_ui::ObjImporterUiSignal;
///
/// let signal = ObjImporterUiSignal::Landscape;
/// assert_eq!(signal, ObjImporterUiSignal::Landscape);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjImporterUiSignal {
    /// A creature asset was exported and the creature registry should be reloaded.
    Creature,
    /// An item asset was exported.
    Item,
    /// A furniture mesh asset was exported.
    Furniture,
    /// A landscape mesh asset was exported.
    Landscape,
    /// An object mesh asset was exported and the object mesh registry was updated.
    ObjectMesh,
}

#[derive(Debug, Clone, PartialEq)]
struct MeshRowSnapshot {
    index: usize,
    name: String,
    vertex_count: usize,
    triangle_count: usize,
    color: [f32; 4],
    selected: bool,
    is_active: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ExportOutcome {
    export_type: ExportType,
    absolute_path: PathBuf,
    status_message: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TextureExportReport {
    unknown_mime_texture_count: usize,
}

impl TextureExportReport {
    fn merge_unknown_mime(&mut self) {
        self.unknown_mime_texture_count += 1;
    }

    fn warning_suffix(self) -> String {
        match self.unknown_mime_texture_count {
            0 => String::new(),
            1 => " Warning: 1 embedded GLB texture had an unknown MIME type and was exported with a .bin extension.".to_string(),
            count => format!(
                " Warning: {count} embedded GLB textures had unknown MIME types and were exported with .bin extensions."
            ),
        }
    }
}

#[derive(Debug, Error)]
enum ObjImporterExportError {
    #[error("Open a campaign before exporting importer output")]
    MissingCampaignDir,

    #[error("Load a model file before exporting")]
    NoMeshesLoaded,

    #[error("Enter a name before exporting")]
    MissingName,

    #[error("Landscape mesh ID {id} is invalid; importer landscape mesh IDs must be >= {min}")]
    InvalidLandscapeMeshId {
        id: LandscapeMeshId,
        min: LandscapeMeshId,
    },

    #[error("Failed to save creature asset: {0}")]
    CreatureAsset(#[from] CreatureAssetError),

    #[error("Cannot measure the GLB ground offset: {0}")]
    GroundOffset(#[from] MeshBoundsError),

    #[error("Failed to serialize RON asset: {0}")]
    Serialization(#[from] ron::Error),

    #[error("Failed to parse RON registry data: {0}")]
    RegistryParse(#[from] ron::error::SpannedError),

    #[error("Object mesh registry error: {0}")]
    ObjectMeshRegistry(#[from] ObjectMeshError),

    #[error("Texture for mesh '{mesh_name}' could not be resolved.")]
    MissingTexture { mesh_name: String },

    #[error("Texture source path has no filename: {0}")]
    TextureMissingFileName(PathBuf),

    #[error("Failed to write asset file: {0}")]
    Io(#[from] std::io::Error),

    #[error("Cannot create a new item: all {} item IDs are in use", u8::MAX as u16 + 1)]
    ItemIdSpaceExhausted,

    /// The source GLB file could not be copied to the campaign asset directory.
    #[error("Failed to copy GLB file to campaign assets: {0}")]
    GlbCopy(String),
}

/// Renders the OBJ importer tab and returns a signal when export completes.
///
/// # Examples
///
/// ```ignore
/// use campaign_builder::logging::Logger;
/// use campaign_builder::obj_importer::ObjImporterState;
/// use campaign_builder::obj_importer_ui::show_obj_importer_tab;
///
/// # fn render(ui: &mut eframe::egui::Ui) {
/// let mut state = ObjImporterState::new();
/// let mut logger = Logger::default();
/// let signal = show_obj_importer_tab(ui, &mut state, None, "data/landscape.ron", &mut logger);
/// assert!(signal.is_none());
/// # }
/// ```
pub(crate) fn show_obj_importer_tab(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    campaign_dir: Option<&PathBuf>,
    landscape_file: &str,
    logger: &mut Logger,
) -> Option<ObjImporterUiSignal> {
    ui.heading("Model Importer");
    ui.label("Load a Wavefront OBJ or binary glTF (GLB) model, adjust mesh colors, then export a creature, item, furniture, or landscape RON asset.");

    if !state.status_message.is_empty() {
        ui.add_space(4.0);
        if state.is_error {
            ui.colored_label(egui::Color32::RED, &state.status_message);
        } else {
            ui.label(egui::RichText::new(&state.status_message).italics());
        }
    }

    if campaign_dir.is_none() {
        ui.colored_label(
            egui::Color32::from_rgb(220, 170, 90),
            "Open a campaign to enable RON export destinations.",
        );
    }

    ui.separator();

    match state.mode {
        ImporterMode::Idle => {
            render_idle_mode(ui, state, campaign_dir, logger);
            None
        }
        ImporterMode::Loaded => render_loaded_mode(ui, state, campaign_dir, landscape_file, logger),
        ImporterMode::Exporting => {
            ui.add(egui::Spinner::new());
            ui.label("Exporting importer asset...");
            None
        }
    }
}

/// All selectable creature categories in display order.
const ALL_CREATURE_CATEGORIES: &[CreatureCategory] = &[
    CreatureCategory::Monsters,
    CreatureCategory::Npcs,
    CreatureCategory::Templates,
    CreatureCategory::Variants,
    CreatureCategory::Custom,
];

/// All selectable item mesh categories in importer display order.
const ALL_ITEM_MESH_CATEGORIES: &[ItemMeshCategory] = &[
    ItemMeshCategory::Sword,
    ItemMeshCategory::Dagger,
    ItemMeshCategory::Blunt,
    ItemMeshCategory::Staff,
    ItemMeshCategory::Bow,
    ItemMeshCategory::BodyArmor,
    ItemMeshCategory::Helmet,
    ItemMeshCategory::Shield,
    ItemMeshCategory::Boots,
    ItemMeshCategory::Ring,
    ItemMeshCategory::Amulet,
    ItemMeshCategory::Belt,
    ItemMeshCategory::Cloak,
    ItemMeshCategory::Potion,
    ItemMeshCategory::Scroll,
    ItemMeshCategory::Ammo,
    ItemMeshCategory::QuestItem,
];

/// All selectable landscape categories in importer display order.
const ALL_LANDSCAPE_CATEGORIES: &[LandscapeCategory] = &[
    LandscapeCategory::Tree,
    LandscapeCategory::Shrub,
    LandscapeCategory::Brush,
    LandscapeCategory::Rock,
    LandscapeCategory::Grass,
    LandscapeCategory::GroundCover,
    LandscapeCategory::Ruin,
    LandscapeCategory::Custom,
];

/// Maps a category display-name string back to a [`CreatureCategory`].
///
/// Accepts the canonical display names produced by
/// [`CreatureCategory::display_name`]: `"Monsters"`, `"NPCs"`,
/// `"Templates"`, `"Variants"`, `"Custom"`. Any other input
/// (including the empty string) returns [`CreatureCategory::Custom`].
fn creature_category_from_str(s: &str) -> CreatureCategory {
    match s {
        "Monsters" => CreatureCategory::Monsters,
        "NPCs" => CreatureCategory::Npcs,
        "Templates" => CreatureCategory::Templates,
        "Variants" => CreatureCategory::Variants,
        _ => CreatureCategory::Custom,
    }
}

fn item_mesh_category_name(category: ItemMeshCategory) -> &'static str {
    match category {
        ItemMeshCategory::Sword => "Sword",
        ItemMeshCategory::Dagger => "Dagger",
        ItemMeshCategory::Blunt => "Blunt",
        ItemMeshCategory::Staff => "Staff",
        ItemMeshCategory::Bow => "Bow",
        ItemMeshCategory::BodyArmor => "Body Armor",
        ItemMeshCategory::Helmet => "Helmet",
        ItemMeshCategory::Shield => "Shield",
        ItemMeshCategory::Boots => "Boots",
        ItemMeshCategory::Ring => "Ring",
        ItemMeshCategory::Amulet => "Amulet",
        ItemMeshCategory::Belt => "Belt",
        ItemMeshCategory::Cloak => "Cloak",
        ItemMeshCategory::Potion => "Potion",
        ItemMeshCategory::Scroll => "Scroll",
        ItemMeshCategory::Ammo => "Ammo",
        ItemMeshCategory::QuestItem => "Quest Item",
    }
}

fn item_mesh_category_from_str(s: &str) -> ItemMeshCategory {
    match s {
        "Sword" => ItemMeshCategory::Sword,
        "Dagger" => ItemMeshCategory::Dagger,
        "Blunt" => ItemMeshCategory::Blunt,
        "Staff" => ItemMeshCategory::Staff,
        "Bow" => ItemMeshCategory::Bow,
        "Body Armor" => ItemMeshCategory::BodyArmor,
        "Helmet" => ItemMeshCategory::Helmet,
        "Shield" => ItemMeshCategory::Shield,
        "Boots" => ItemMeshCategory::Boots,
        "Ring" => ItemMeshCategory::Ring,
        "Amulet" => ItemMeshCategory::Amulet,
        "Belt" => ItemMeshCategory::Belt,
        "Cloak" => ItemMeshCategory::Cloak,
        "Potion" => ItemMeshCategory::Potion,
        "Scroll" => ItemMeshCategory::Scroll,
        "Ammo" => ItemMeshCategory::Ammo,
        "Quest Item" => ItemMeshCategory::QuestItem,
        _ => ItemMeshCategory::Sword,
    }
}

fn furniture_category_from_str(s: &str) -> FurnitureCategory {
    FurnitureCategory::all()
        .iter()
        .copied()
        .find(|category| category.name() == s)
        .unwrap_or(FurnitureCategory::Seating)
}

fn landscape_category_name(category: LandscapeCategory) -> &'static str {
    category.name()
}

fn landscape_category_from_str(s: &str) -> LandscapeCategory {
    LandscapeCategory::all()
        .iter()
        .copied()
        .find(|category| category.name() == s)
        .unwrap_or(LandscapeCategory::Custom)
}

fn default_furniture_type_for_category(category: FurnitureCategory) -> FurnitureType {
    match category {
        FurnitureCategory::Seating => FurnitureType::Chair,
        FurnitureCategory::Storage => FurnitureType::Chest,
        FurnitureCategory::Decoration => FurnitureType::Table,
        FurnitureCategory::Lighting => FurnitureType::Torch,
        FurnitureCategory::Utility => FurnitureType::Table,
        FurnitureCategory::Passage => FurnitureType::Door,
    }
}

fn render_export_category_control(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    campaign_dir: Option<&Path>,
    id_salt: &'static str,
) {
    match state.export_type {
        ExportType::Creature => {
            let category_before = state.category.clone();
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(creature_category_from_str(&state.category).display_name())
                .show_ui(ui, |ui| {
                    for cat in ALL_CREATURE_CATEGORIES {
                        ui.push_id(cat.display_name(), |ui| {
                            ui.selectable_value(
                                &mut state.category,
                                cat.display_name().to_string(),
                                cat.display_name(),
                            );
                        });
                    }
                });
            if state.category != category_before {
                let new_cat = creature_category_from_str(&state.category);
                state.creature_id =
                    suggest_next_creature_id_from_dir(campaign_dir, &state.creatures_file, new_cat);
                ui.ctx().request_repaint();
            }
        }
        ExportType::Item => {
            let selected = item_mesh_category_from_str(&state.category);
            let selected_name = item_mesh_category_name(selected);
            if state.category != selected_name {
                state.category = selected_name.to_string();
            }
            let category_before = state.category.clone();
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(selected_name)
                .show_ui(ui, |ui| {
                    for category in ALL_ITEM_MESH_CATEGORIES {
                        ui.push_id(item_mesh_category_name(*category), |ui| {
                            ui.selectable_value(
                                &mut state.category,
                                item_mesh_category_name(*category).to_string(),
                                item_mesh_category_name(*category),
                            );
                        });
                    }
                });
            if state.category != category_before {
                ui.ctx().request_repaint();
            }
        }
        ExportType::Furniture => {
            let selected = furniture_category_from_str(&state.category);
            if state.category != selected.name() {
                state.category = selected.name().to_string();
            }
            let category_before = state.category.clone();
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(selected.name())
                .show_ui(ui, |ui| {
                    for category in FurnitureCategory::all() {
                        ui.push_id(category.name(), |ui| {
                            ui.selectable_value(
                                &mut state.category,
                                category.name().to_string(),
                                category.name(),
                            );
                        });
                    }
                });
            if state.category != category_before {
                ui.ctx().request_repaint();
            }
        }
        ExportType::Landscape => {
            let selected = landscape_category_from_str(&state.category);
            let selected_name = landscape_category_name(selected);
            if state.category != selected_name {
                state.category = selected_name.to_string();
            }
            let category_before = state.category.clone();
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(selected_name)
                .show_ui(ui, |ui| {
                    for category in ALL_LANDSCAPE_CATEGORIES {
                        ui.push_id(landscape_category_name(*category), |ui| {
                            ui.selectable_value(
                                &mut state.category,
                                landscape_category_name(*category).to_string(),
                                landscape_category_name(*category),
                            );
                        });
                    }
                });
            if state.category != category_before {
                ui.ctx().request_repaint();
            }
        }
        ExportType::ObjectMesh => {
            // Object meshes use the name as the registry key — no category needed.
        }
    }
}

/// Returns the next available creature ID in `category`'s range.
///
/// Loads the campaign's creature registry from disk (if `campaign_dir` is
/// `Some`) to skip IDs that are already in use. Falls back to the first ID in
/// the range when:
/// - `campaign_dir` is `None`.
/// - The registry cannot be read or parsed.
/// - Every ID in the range is already taken.
fn suggest_next_creature_id_from_dir(
    campaign_dir: Option<&Path>,
    creatures_file: &str,
    category: CreatureCategory,
) -> u32 {
    let range = category.id_range();
    let used_ids: std::collections::HashSet<u32> = campaign_dir
        .map(|dir| {
            CreatureAssetManager::new(dir.to_path_buf())
                .with_registry_path(creatures_file)
                .list_creature_stubs()
                .unwrap_or_default()
        })
        .unwrap_or_default()
        .iter()
        .filter(|(id, _)| range.contains(id))
        .map(|(id, _)| *id)
        .collect();
    for id in range.clone() {
        if !used_ids.contains(&id) {
            return id;
        }
    }
    range.start
}

/// Returns the next available landscape mesh registry ID for importer exports.
///
/// The helper reads `data/landscape_mesh_registry.ron` when a campaign is open
/// and returns the first unused ID in the landscape importer allocation range.
/// Missing or unparsable registries fall back to [`LANDSCAPE_MESH_ID_MIN`] so a
/// new campaign can export its first landscape mesh without setup.
///
/// # Examples
///
/// ```ignore
/// use antares::domain::types::LANDSCAPE_MESH_ID_MIN;
/// use campaign_builder::obj_importer_ui::suggest_next_landscape_mesh_id_from_dir;
///
/// assert_eq!(suggest_next_landscape_mesh_id_from_dir(None), LANDSCAPE_MESH_ID_MIN);
/// ```
pub(crate) fn suggest_next_landscape_mesh_id_from_dir(
    campaign_dir: Option<&Path>,
) -> LandscapeMeshId {
    let Some(campaign_dir) = campaign_dir else {
        return LANDSCAPE_MESH_ID_MIN;
    };

    let registry_path = campaign_dir.join("data/landscape_mesh_registry.ron");
    let Ok(refs) = read_ron_vec_or_empty::<CreatureReference>(&registry_path) else {
        return LANDSCAPE_MESH_ID_MIN;
    };

    let used_ids: std::collections::HashSet<LandscapeMeshId> = refs
        .iter()
        .filter_map(|entry| (entry.id >= LANDSCAPE_MESH_ID_MIN).then_some(entry.id))
        .collect();

    for id in LANDSCAPE_MESH_ID_MIN..=LandscapeMeshId::MAX {
        if !used_ids.contains(&id) {
            return id;
        }
    }

    LANDSCAPE_MESH_ID_MIN
}

/// Returns the next available furniture mesh registry ID for importer exports.
///
/// The helper reads `data/furniture_mesh_registry.ron` when a campaign is open
/// and returns the first unused ID starting at `10001`. Missing or unparsable
/// registries fall back to `10001` so a new campaign can export its first
/// furniture mesh without setup.
pub(crate) fn suggest_next_furniture_id_from_dir(campaign_dir: Option<&Path>) -> FurnitureMeshId {
    const FURNITURE_MESH_ID_MIN: FurnitureMeshId = 10001;

    let Some(campaign_dir) = campaign_dir else {
        return FURNITURE_MESH_ID_MIN;
    };

    let registry_path = campaign_dir.join("data/furniture_mesh_registry.ron");
    let Ok(refs) = read_ron_vec_or_empty::<CreatureReference>(&registry_path) else {
        return FURNITURE_MESH_ID_MIN;
    };

    let used_ids: std::collections::HashSet<FurnitureMeshId> = refs
        .iter()
        .filter_map(|entry| (entry.id >= FURNITURE_MESH_ID_MIN).then_some(entry.id))
        .collect();

    for id in FURNITURE_MESH_ID_MIN..=FurnitureMeshId::MAX {
        if !used_ids.contains(&id) {
            return id;
        }
    }

    FURNITURE_MESH_ID_MIN
}

/// Returns the next available item mesh registry ID for importer exports.
///
/// The helper reads `data/item_mesh_registry.ron` when a campaign is open
/// and returns the first unused ID starting at `4000` (the importer's
/// existing default for the shared `creature_id`/item-mesh-ID field).
/// Missing or unparsable registries fall back to `4000` so a new campaign
/// can export its first item mesh without setup.
///
/// Mirrors [`suggest_next_furniture_id_from_dir`]. Without this, the
/// importer never advanced its suggested ID after an Item export (unlike
/// Furniture and Landscape), so every subsequent item mesh export reused the
/// same ID and silently overwrote the previous item's mesh registry entry
/// and `data/items.ron` definition.
pub(crate) fn suggest_next_item_mesh_id_from_dir(campaign_dir: Option<&Path>) -> CreatureId {
    const ITEM_MESH_ID_MIN: CreatureId = 4000;

    let Some(campaign_dir) = campaign_dir else {
        return ITEM_MESH_ID_MIN;
    };

    let registry_path = campaign_dir.join("data/item_mesh_registry.ron");
    let Ok(refs) = read_ron_vec_or_empty::<CreatureReference>(&registry_path) else {
        return ITEM_MESH_ID_MIN;
    };

    let used_ids: std::collections::HashSet<CreatureId> = refs
        .iter()
        .filter_map(|entry| (entry.id >= ITEM_MESH_ID_MIN).then_some(entry.id))
        .collect();

    for id in ITEM_MESH_ID_MIN..=CreatureId::MAX {
        if !used_ids.contains(&id) {
            return id;
        }
    }

    ITEM_MESH_ID_MIN
}

fn render_idle_mode(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    campaign_dir: Option<&PathBuf>,
    logger: &mut Logger,
) {
    let selected_path = state
        .source_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "No model selected".to_string());

    egui::Grid::new("obj_importer_idle_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Source File:");
            ui.horizontal(|ui| {
                ui.monospace(selected_path.as_str());
                if ui.button("Browse...").clicked() {
                    if let Some(path) = pick_model_file(state.source_path.as_deref()) {
                        state.source_path = Some(path.clone());
                        if state.creature_name.trim().is_empty() {
                            state.creature_name = display_name_from_path(&path);
                        }
                        state.status_message = format!("Selected file: {}", path.display());
                        state.is_error = false;
                        ui.ctx().request_repaint();
                    }
                }
            });
            ui.end_row();

            ui.label("Export Type:");
            ui.horizontal(|ui| {
                if ui
                    .radio_value(&mut state.export_type, ExportType::Creature, "Creature")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(&mut state.export_type, ExportType::Item, "Item")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(&mut state.export_type, ExportType::Furniture, "Furniture")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(&mut state.export_type, ExportType::Landscape, "Landscape")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(
                        &mut state.export_type,
                        ExportType::ObjectMesh,
                        "Object Mesh",
                    )
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
            });
            ui.end_row();

            if state.export_type != ExportType::ObjectMesh {
                ui.label("Category:");
                render_export_category_control(
                    ui,
                    state,
                    campaign_dir.map(|p| p.as_path()),
                    "obj_importer_idle_export_category",
                );
                ui.end_row();
            }

            ui.label("Scale:");
            if ui
                .add(
                    egui::DragValue::new(&mut state.scale)
                        .speed(0.001)
                        .range(0.0001..=100.0)
                        .fixed_decimals(3),
                )
                .changed()
            {
                ui.ctx().request_repaint();
            }
            ui.end_row();

            ui.label("Name:");
            if ui.text_edit_singleline(&mut state.creature_name).changed() {
                ui.ctx().request_repaint();
            }
            ui.end_row();
        });

    ui.add_space(8.0);

    if ui.button("Load Model").clicked() {
        let path = if let Some(path) = state.source_path.clone() {
            path
        } else if let Some(path) = pick_model_file(None) {
            state.source_path = Some(path.clone());
            path
        } else {
            state.status_message = "Choose a model file before loading.".to_string();
            return;
        };

        match load_model_into_state(state, &path) {
            Ok(()) => {
                // Re-suggest the creature ID for the current category so the ID
                // field in the Loaded form is immediately correct for the selected
                // category, even if the user hasn't touched the Category ComboBox
                // since the previous export session.
                if state.export_type == ExportType::Creature {
                    let current_cat = creature_category_from_str(&state.category);
                    state.creature_id = suggest_next_creature_id_from_dir(
                        campaign_dir.map(|p| p.as_path()),
                        &state.creatures_file,
                        current_cat,
                    );
                }
                state.is_error = false;
                logger.info(
                    category::EDITOR,
                    &format!("Loaded model importer source {}", path.display()),
                );
                ui.ctx().request_repaint();
            }
            Err(error) => {
                state.status_message = error.to_string();
                state.is_error = true;
                logger.error(category::FILE_IO, &state.status_message);
            }
        }
    }
}

fn render_loaded_mode(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    campaign_dir: Option<&PathBuf>,
    landscape_file: &str,
    logger: &mut Logger,
) -> Option<ObjImporterUiSignal> {
    if state.active_mesh_index.is_none() && !state.meshes.is_empty() {
        state.set_active_mesh(Some(0));
    }

    let total_vertices: usize = state.meshes.iter().map(|mesh| mesh.vertex_count).sum();
    let total_triangles: usize = state.meshes.iter().map(|mesh| mesh.triangle_count).sum();
    let source_path_text = state
        .source_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "(loaded from memory)".to_string());

    ui.horizontal_wrapped(|ui| {
        ui.label("Source:");
        ui.monospace(source_path_text);
    });

    ui.add_space(6.0);

    egui::Grid::new("obj_importer_loaded_metadata_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Format:");
            match state.source_format {
                ImportSourceFormat::Obj => {
                    ui.label("OBJ");
                }
                ImportSourceFormat::Glb => {
                    ui.label("GLB (binary glTF)");
                }
            }
            ui.end_row();

            if state.source_format == ImportSourceFormat::Obj {
                ui.label("MTL Source:");
                render_mtl_source_controls(ui, state, logger, true);
                ui.end_row();
            }

            if state.source_format == ImportSourceFormat::Glb {
                if let Some(count) = parse_glb_embedded_image_count(&state.status_message) {
                    ui.label("Embedded textures:");
                    ui.label(count.to_string());
                    ui.end_row();
                }
            }

            ui.label("Export Type:");
            ui.horizontal(|ui| {
                if ui
                    .radio_value(&mut state.export_type, ExportType::Creature, "Creature")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(&mut state.export_type, ExportType::Item, "Item")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(&mut state.export_type, ExportType::Furniture, "Furniture")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(&mut state.export_type, ExportType::Landscape, "Landscape")
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
                if ui
                    .radio_value(
                        &mut state.export_type,
                        ExportType::ObjectMesh,
                        "Object Mesh",
                    )
                    .changed()
                {
                    ui.ctx().request_repaint();
                }
            });
            ui.end_row();

            if state.source_format == ImportSourceFormat::Glb {
                ui.label("Export Format:");
                ui.horizontal(|ui| {
                    if ui
                        .radio_value(
                            &mut state.glb_export_mode,
                            GlbExportMode::ConvertToRon,
                            "RON Mesh (convert geometry)",
                        )
                        .changed()
                    {
                        ui.ctx().request_repaint();
                    }
                    if ui
                        .radio_value(
                            &mut state.glb_export_mode,
                            GlbExportMode::RawGlb,
                            "Raw GLB (copy file, preserve full PBR)",
                        )
                        .changed()
                    {
                        ui.ctx().request_repaint();
                    }
                });
                ui.end_row();
            }

            if state.export_type != ExportType::ObjectMesh {
                ui.label("Category:");
                render_export_category_control(
                    ui,
                    state,
                    campaign_dir.map(|p| p.as_path()),
                    "obj_importer_loaded_export_category",
                );
                ui.end_row();

                ui.label("ID:");
                ui.horizontal(|ui| {
                    match state.export_type {
                        ExportType::Furniture => {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut state.furniture_id)
                                        .range(0..=u32::MAX),
                                )
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        }
                        ExportType::Landscape => {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut state.landscape_mesh_id)
                                        .range(LANDSCAPE_MESH_ID_MIN..=u32::MAX),
                                )
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        }
                        ExportType::Creature | ExportType::Item => {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut state.creature_id)
                                        .range(0..=u32::MAX),
                                )
                                .changed()
                            {
                                ui.ctx().request_repaint();
                            }
                        }
                        ExportType::ObjectMesh => {}
                    }
                    // For creature exports: show the expected ID range and warn when
                    // the current value falls outside it.
                    if state.export_type == ExportType::Creature {
                        let cat = creature_category_from_str(&state.category);
                        let r = cat.id_range();
                        let range_str = if r.end == u32::MAX {
                            format!("{}+", r.start)
                        } else {
                            format!("{}\u{2013}{}", r.start, r.end - 1)
                        };
                        ui.label(egui::RichText::new(format!("({})", range_str)).weak());
                        if !r.contains(&state.creature_id) {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                format!(
                                    "\u{26a0} {} is outside {} range",
                                    state.creature_id,
                                    cat.display_name()
                                ),
                            );
                        }
                    }
                });
                ui.end_row();
            } else {
                ui.label("Registry Key:");
                ui.label(
                    egui::RichText::new("The mesh name below is used as the registry key.")
                        .weak()
                        .italics(),
                );
                ui.end_row();
            }

            ui.label("Name:");
            if ui.text_edit_singleline(&mut state.creature_name).changed() {
                ui.ctx().request_repaint();
            }
            ui.end_row();

            ui.label("Import Scale:");
            if ui
                .add(
                    egui::DragValue::new(&mut state.scale)
                        .speed(0.001)
                        .range(0.0001..=100.0)
                        .fixed_decimals(3),
                )
                .changed()
            {
                ui.ctx().request_repaint();
            }
            ui.end_row();

            ui.label("Export Path:");
            ui.monospace(preview_export_relative_path(
                state.export_type,
                &state.creature_name,
                match state.export_type {
                    ExportType::Furniture => state.furniture_id,
                    ExportType::Landscape => state.landscape_mesh_id,
                    ExportType::Creature | ExportType::Item => state.creature_id,
                    ExportType::ObjectMesh => 0,
                },
                &state.category,
            ));
            ui.end_row();
        });

    if state.source_format == ImportSourceFormat::Glb
        && state.status_message.contains("Skinning/animations present")
    {
        ui.add_space(4.0);
        ui.colored_label(
            egui::Color32::from_rgb(220, 170, 90),
            "\u{26a0} Skinning/animations present but not imported",
        );
    }

    ui.add_space(6.0);
    let mut export_signal = None;
    let mut cleared_importer = false;
    let has_textured_glb_meshes = has_texture_backed_glb_meshes(state);

    ui.horizontal_wrapped(|ui| {
        ui.label(format!(
            "Summary: {} meshes, {} vertices, {} triangles",
            state.meshes.len(),
            total_vertices,
            total_triangles
        ));

        if has_textured_glb_meshes {
            ui.label(
                egui::RichText::new(
                    "Textured GLB meshes keep neutral texture tint; Auto-Assign is disabled.",
                )
                .italics(),
            );
        } else if ui.button("Auto-Assign All").clicked() {
            state.auto_assign_colors();
            state.status_message = "Reapplied automatic colors to all meshes.".to_string();
            ui.ctx().request_repaint();
        }

        if ui.button("Load Another Model").clicked() {
            if let Some(path) = pick_model_file(state.source_path.as_deref()) {
                match load_model_into_state(state, &path) {
                    Ok(()) => {
                        // Re-suggest the creature ID for the current category after
                        // loading a replacement model.
                        if state.export_type == ExportType::Creature {
                            let current_cat = creature_category_from_str(&state.category);
                            state.creature_id = suggest_next_creature_id_from_dir(
                                campaign_dir.map(|p| p.as_path()),
                                &state.creatures_file,
                                current_cat,
                            );
                        }
                        state.is_error = false;
                        logger.info(
                            category::EDITOR,
                            &format!("Reloaded importer model {}", path.display()),
                        );
                        ui.ctx().request_repaint();
                    }
                    Err(error) => {
                        state.status_message = error.to_string();
                        state.is_error = true;
                        logger.error(category::FILE_IO, &state.status_message);
                        ui.ctx().request_repaint();
                    }
                }
            }
        }

        if ui.button("Back / Clear").clicked() {
            state.clear();
            state.status_message = "Importer cleared.".to_string();
            cleared_importer = true;
            ui.ctx().request_repaint();
        }

        if state.export_type == ExportType::Creature
            && ui
                .checkbox(
                    &mut state.open_after_export,
                    "Open exported creature in editor after export",
                )
                .changed()
        {
            ui.ctx().request_repaint();
        }

        let is_raw_glb = state.glb_export_mode == GlbExportMode::RawGlb
            && state.source_format == ImportSourceFormat::Glb;
        let export_enabled = campaign_dir.is_some()
            && (!state.meshes.is_empty() || (is_raw_glb && state.source_path.is_some()));
        let export_button_label = if is_raw_glb {
            "Export GLB"
        } else {
            "Export RON"
        };
        if ui
            .add_enabled(export_enabled, egui::Button::new(export_button_label))
            .clicked()
        {
            state.mode = ImporterMode::Exporting;
            match export_state_to_campaign_with_landscape_file(
                state,
                campaign_dir.map(|path| path.as_path()),
                landscape_file,
            ) {
                Ok(outcome) => {
                    let signal = match outcome.export_type {
                        ExportType::Creature => ObjImporterUiSignal::Creature,
                        ExportType::Item => ObjImporterUiSignal::Item,
                        ExportType::Furniture => ObjImporterUiSignal::Furniture,
                        ExportType::Landscape => ObjImporterUiSignal::Landscape,
                        ExportType::ObjectMesh => ObjImporterUiSignal::ObjectMesh,
                    };
                    logger.info(category::FILE_IO, &outcome.status_message);
                    state.clear();
                    state.status_message = outcome.status_message;
                    ui.ctx().request_repaint();
                    export_signal = Some(signal);
                }
                Err(error) => {
                    state.mode = ImporterMode::Loaded;
                    state.status_message = error.to_string();
                    state.is_error = true;
                    logger.error(category::FILE_IO, &state.status_message);
                }
            }
        }
    });

    if export_signal.is_some() {
        return export_signal;
    }
    if cleared_importer {
        return None;
    }

    ui.separator();

    let row_snapshots: Vec<MeshRowSnapshot> = state
        .meshes
        .iter()
        .enumerate()
        .map(|(index, mesh)| MeshRowSnapshot {
            index,
            name: mesh.name.clone(),
            vertex_count: mesh.vertex_count,
            triangle_count: mesh.triangle_count,
            color: mesh.color,
            selected: mesh.selected,
            is_active: state.active_mesh_index == Some(index),
        })
        .collect();

    let mut pending_active_mesh = state.active_mesh_index;
    let mut pending_select_updates: Vec<(usize, bool)> = Vec::new();
    let mut pending_color_updates: Vec<(usize, [f32; 4])> = Vec::new();
    let mut pending_select_all = false;
    let mut pending_select_none = false;

    TwoColumnLayout::new("obj_importer_loaded_layout")
        .with_inspector_min_width(340.0)
        .show_split(
            ui,
            |left_ui| {
                left_ui.heading("Meshes");
                left_ui.horizontal(|ui| {
                    if ui.button("Select All").clicked() {
                        pending_select_all = true;
                        ui.ctx().request_repaint();
                    }
                    if ui.button("Clear Selection").clicked() {
                        pending_select_none = true;
                        ui.ctx().request_repaint();
                    }
                });
                left_ui.separator();

                // Compute row height for show_rows virtualization.
                // Each row is a group containing two lines of content.
                let body_h = left_ui.text_style_height(&egui::TextStyle::Body);
                let spacing = left_ui.spacing().item_spacing.y;
                let row_height = body_h * 2.0 + spacing * 2.0 + 12.0;
                let num_rows = row_snapshots.len();
                egui::ScrollArea::vertical()
                    .id_salt("importer_mesh_list_scroll")
                    .show_rows(left_ui, row_height, num_rows, |ui, row_range| {
                        for i in row_range {
                            let row = &row_snapshots[i];
                            ui.push_id(row.index, |ui| {
                                let mut selected = row.selected;
                                ui.group(|ui| {
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut selected, "").changed() {
                                            pending_select_updates.push((row.index, selected));
                                            ui.ctx().request_repaint();
                                        }

                                        if ui
                                            .selectable_label(row.is_active, row.name.as_str())
                                            .clicked()
                                        {
                                            pending_active_mesh = Some(row.index);
                                            ui.ctx().request_repaint();
                                        }

                                        render_color_swatch(ui, row.color, egui::vec2(18.0, 18.0));

                                        let mut row_color = row.color;
                                        let color_response =
                                            ui.color_edit_button_rgba_unmultiplied(&mut row_color);
                                        if color_response.changed() {
                                            pending_color_updates.push((row.index, row_color));
                                            pending_active_mesh = Some(row.index);
                                            ui.ctx().request_repaint();
                                        }
                                        color_response.on_hover_text("Edit mesh color");
                                    });
                                    ui.small(format!(
                                        "{} vertices, {} triangles",
                                        row.vertex_count, row.triangle_count
                                    ));
                                });
                            });
                        }
                    });
            },
            |right_ui| {
                render_color_editor(right_ui, state, campaign_dir, logger);
            },
        );

    if pending_select_all {
        for mesh in &mut state.meshes {
            mesh.selected = true;
        }
    }
    if pending_select_none {
        for mesh in &mut state.meshes {
            mesh.selected = false;
        }
    }
    for (index, selected) in pending_select_updates {
        if let Some(mesh) = state.meshes.get_mut(index) {
            mesh.selected = selected;
        }
    }
    for (index, color) in pending_color_updates {
        if let Some(mesh) = state.meshes.get_mut(index) {
            mesh.set_color(color);
            state.status_message = format!("Updated mesh color for {}.", mesh.name);
        }
    }
    if pending_active_mesh != state.active_mesh_index {
        state.set_active_mesh(pending_active_mesh);
    }

    None
}

fn render_color_editor(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    campaign_dir: Option<&PathBuf>,
    logger: &mut Logger,
) {
    let active_mesh_texture_backed_glb = state
        .active_mesh_index
        .and_then(|index| state.meshes.get(index))
        .is_some_and(|mesh| {
            state.source_format == ImportSourceFormat::Glb && is_texture_backed_importer_mesh(mesh)
        });

    ui.heading(if active_mesh_texture_backed_glb {
        "Texture Tint Editor"
    } else {
        "Color Editor"
    });
    ui.separator();

    let Some(active_index) = state.active_mesh_index else {
        ui.label("Select a mesh to edit its color.");
        return;
    };

    if active_index >= state.meshes.len() {
        ui.label("Select a mesh to edit its color.");
        return;
    }

    ui.label(format!("Active Mesh: {}", state.meshes[active_index].name));
    ui.small(format!(
        "{} vertices, {} triangles",
        state.meshes[active_index].vertex_count, state.meshes[active_index].triangle_count
    ));
    ui.small(describe_mesh_color_source(&state.meshes[active_index]));
    if let Some(texture_path) = state.meshes[active_index].mesh_def.texture_path.as_deref() {
        ui.small(format!("Texture: {}", texture_path));
    }
    if active_mesh_texture_backed_glb {
        ui.small(
            egui::RichText::new(
                "Texture-backed GLB meshes export with neutral white tint by default. Change colors only when you want an explicit tint override.",
            )
            .italics(),
        );
    }
    let ctx = ui.ctx().clone();

    let mut active_color = state.meshes[active_index].color;
    if ui
        .color_edit_button_rgba_unmultiplied(&mut active_color)
        .changed()
    {
        state.meshes[active_index].set_color(active_color);
        state.status_message = format!(
            "Updated mesh color for {}.",
            state.meshes[active_index].name
        );
        ctx.request_repaint();
    }

    ui.horizontal(|ui| {
        if ui.button("Apply Active Color To Selected").clicked() {
            apply_color_to_selected(state, active_color);
            state.status_message = "Applied active mesh color to selected meshes.".to_string();
            ctx.request_repaint();
        }
        if ui.button("Only Select Active Mesh").clicked() {
            for (index, mesh) in state.meshes.iter_mut().enumerate() {
                mesh.selected = index == active_index;
            }
            ctx.request_repaint();
        }
    });

    ui.add_space(8.0);
    ui.label(egui::RichText::new("Imported MTL Palette").strong());
    render_imported_palette_section(ui, state, active_index);

    ui.add_space(8.0);
    ui.label(egui::RichText::new("Built-In Palette").strong());
    render_palette_grid(ui, palette_entries(), |color| {
        state.meshes[active_index].set_color(color);
        state.status_message = format!(
            "Applied palette color to {}.",
            state.meshes[active_index].name
        );
        ctx.request_repaint();
    });

    ui.add_space(8.0);
    ui.label(egui::RichText::new("Custom Palette").strong());
    render_custom_palette_section(ui, state, campaign_dir, logger, active_index);

    ui.add_space(8.0);
    if active_mesh_texture_backed_glb {
        ui.small(
            "Auto-Assign is disabled for textured GLB meshes to avoid tinting baked textures.",
        );
    } else if ui.button("Auto-Assign All").clicked() {
        state.auto_assign_colors();
        state.status_message = "Reapplied automatic colors to all meshes.".to_string();
        ctx.request_repaint();
    }
}

fn render_imported_palette_section(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    active_index: usize,
) {
    if state.imported_material_palette.is_empty() {
        match state.active_mtl_source {
            ImportedMtlSourceKind::None => {
                ui.label("No imported MTL swatches available for this session.");
            }
            ImportedMtlSourceKind::AutoDetected | ImportedMtlSourceKind::ManualOverride => {
                ui.label("The current MTL data did not include diffuse Kd colors to surface as swatches.");
            }
        }
        return;
    }

    ui.small(
        "Session-only imported swatches. Apply one to the active mesh or stage it for the existing custom-palette save flow.",
    );

    let swatches = state.imported_material_palette.clone();
    egui::ScrollArea::vertical()
        .id_salt("obj_importer_imported_palette_scroll")
        .max_height(140.0)
        .show(ui, |ui| {
            for (index, swatch) in swatches.iter().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        let apply_clicked = ui
                            .add(
                                egui::Button::new("")
                                    .fill(color32(swatch.color))
                                    .min_size(egui::vec2(24.0, 24.0)),
                            )
                            .on_hover_text(imported_swatch_hover_text(swatch))
                            .clicked();
                        if apply_clicked {
                            state.meshes[active_index].set_color(swatch.color);
                            state.status_message = format!(
                                "Applied imported material '{}' to {}.",
                                swatch.label, state.meshes[active_index].name
                            );
                            ui.ctx().request_repaint();
                        }

                        ui.vertical(|ui| {
                            ui.label(&swatch.label);
                            if let Some(texture_path) = swatch.texture_path.as_deref() {
                                ui.small(format!("Texture: {}", texture_path));
                            }
                        });

                        if ui.button("Use As Draft").clicked() {
                            stage_imported_swatch_as_custom_draft(state, swatch);
                            ui.ctx().request_repaint();
                        }
                    });
                });
            }
        });
}

fn render_palette_grid(
    ui: &mut egui::Ui,
    entries: Vec<PaletteEntry>,
    mut apply_color: impl FnMut([f32; 4]),
) {
    egui::Grid::new("obj_importer_builtin_palette_grid")
        .num_columns(6)
        .spacing([6.0, 6.0])
        .show(ui, |ui| {
            for (index, entry) in entries.iter().enumerate() {
                ui.push_id(index, |ui| {
                    let response = ui
                        .add(
                            egui::Button::new("")
                                .fill(color32(entry.color))
                                .min_size(egui::vec2(24.0, 24.0)),
                        )
                        .on_hover_text(entry.label);
                    if response.clicked() {
                        apply_color(entry.color);
                    }
                });
                if (index + 1) % 6 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn render_custom_palette_section(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    campaign_dir: Option<&PathBuf>,
    logger: &mut Logger,
    active_index: usize,
) {
    if state.custom_palette.colors.is_empty() {
        ui.label("No custom colors saved for this campaign yet.");
    } else {
        let mut remove_label: Option<String> = None;
        egui::ScrollArea::vertical()
            .id_salt("obj_importer_custom_palette_scroll")
            .max_height(120.0)
            .show(ui, |ui| {
                for (index, (label, color)) in
                    state.custom_palette.colors.clone().iter().enumerate()
                {
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            let apply_clicked = ui
                                .add(
                                    egui::Button::new("")
                                        .fill(color32(*color))
                                        .min_size(egui::vec2(24.0, 24.0)),
                                )
                                .on_hover_text(label)
                                .clicked();
                            if apply_clicked {
                                state.meshes[active_index].set_color(*color);
                                state.status_message = format!(
                                    "Applied custom color '{}' to {}.",
                                    label, state.meshes[active_index].name
                                );
                                ui.ctx().request_repaint();
                            }
                            ui.label(label);
                            if ui.button("Remove").clicked() {
                                remove_label = Some(label.clone());
                            }
                        });
                    });
                }
            });

        if let Some(label) = remove_label {
            if state.remove_custom_color(&label)
                && persist_custom_palette(state, campaign_dir, logger)
            {
                state.status_message = format!("Removed custom color '{}'.", label);
                ui.ctx().request_repaint();
            }
        }
    }

    ui.separator();
    ui.label("Add Current Draft As Custom Color");
    ui.horizontal(|ui| {
        ui.label("Label:");
        if ui
            .text_edit_singleline(&mut state.new_custom_color_label)
            .changed()
        {
            ui.ctx().request_repaint();
        }
    });
    if ui
        .color_edit_button_rgba_unmultiplied(&mut state.new_custom_color)
        .changed()
    {
        ui.ctx().request_repaint();
    }

    ui.horizontal(|ui| {
        if ui.button("Use Active Mesh Color").clicked() {
            state.new_custom_color = state.meshes[active_index].color;
            ui.ctx().request_repaint();
        }

        if ui.button("Add Custom Color").clicked() {
            let label = state.new_custom_color_label.trim().to_string();
            if label.is_empty() {
                state.status_message = "Enter a label before saving a custom color.".to_string();
            } else {
                state.add_custom_color(label, state.new_custom_color);
                state.new_custom_color_label.clear();
                if persist_custom_palette(state, campaign_dir, logger) {
                    state.status_message = "Saved custom importer color.".to_string();
                    ui.ctx().request_repaint();
                }
            }
        }
    });
}

fn persist_custom_palette(
    state: &mut ObjImporterState,
    campaign_dir: Option<&PathBuf>,
    logger: &mut Logger,
) -> bool {
    let Some(campaign_dir) = campaign_dir else {
        state.status_message =
            "Open a campaign before saving custom importer palette colors.".to_string();
        return false;
    };

    if let Err(error) = state.save_custom_palette(campaign_dir) {
        state.status_message = format!("Failed to save custom palette: {}", error);
        logger.error(category::FILE_IO, &state.status_message);
        false
    } else {
        true
    }
}

/// Loads a model file (OBJ or GLB) into importer state, dispatching on file extension.
///
/// # Errors
///
/// Returns [`ObjImportError::LoadFailed`] when parsing fails.
/// Returns [`ObjImportError::UnknownFormat`] when the extension is not `.obj` or `.glb`.
fn load_model_into_state(state: &mut ObjImporterState, path: &Path) -> Result<(), ObjImportError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());

    match ext.as_deref() {
        Some("obj") => {
            state
                .load_obj_file(path)
                .map_err(|error| ObjImportError::LoadFailed {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
            if state.creature_name.trim().is_empty() {
                state.creature_name = display_name_from_path(path);
            }
            state.set_active_mesh((!state.meshes.is_empty()).then_some(0));
            state.status_message = format!(
                "Loaded {} mesh(es) from {}",
                state.meshes.len(),
                path.display()
            );
        }
        Some("glb") => {
            state
                .load_glb_file(path)
                .map_err(|error| ObjImportError::LoadFailed {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
            if state.creature_name.trim().is_empty() {
                state.creature_name = display_name_from_path(path);
            }
            state.set_active_mesh((!state.meshes.is_empty()).then_some(0));
            // GLB sets its own rich status_message via load_imported_glb_scene.
        }
        _ => {
            return Err(ObjImportError::UnknownFormat {
                extension: path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }

    Ok(())
}

fn render_mtl_source_controls(
    ui: &mut egui::Ui,
    state: &mut ObjImporterState,
    logger: &mut Logger,
    reload_on_change: bool,
) {
    ui.vertical(|ui| {
        ui.monospace(format_mtl_source_summary(state));

        if let Some(detail) = format_mtl_source_detail(state) {
            ui.small(detail);
        }

        ui.horizontal(|ui| {
            if ui.button("Browse .mtl...").clicked() {
                if let Some(path) = pick_mtl_file(preferred_mtl_dialog_path(state)) {
                    state.manual_mtl_path = Some(path.clone());
                    if reload_on_change {
                        reload_obj_after_mtl_change(state, logger, "manual MTL override", path);
                    } else {
                        state.status_message = format!(
                            "Selected manual MTL override for next import: {}",
                            path.display()
                        );
                        ui.ctx().request_repaint();
                    }
                }
            }

            if ui
                .add_enabled(
                    state.manual_mtl_path.is_some(),
                    egui::Button::new("Clear Override"),
                )
                .clicked()
            {
                state.manual_mtl_path = None;
                if reload_on_change {
                    if let Some(source_path) = state.source_path.clone() {
                        reload_obj_after_mtl_change(
                            state,
                            logger,
                            "auto-detected MTL",
                            source_path,
                        );
                    } else {
                        state.status_message = "Cleared manual MTL override.".to_string();
                        ui.ctx().request_repaint();
                    }
                } else {
                    state.status_message = "Cleared manual MTL override.".to_string();
                    ui.ctx().request_repaint();
                }
            }
        });
    });
}

fn preferred_mtl_dialog_path(state: &ObjImporterState) -> Option<&Path> {
    state
        .manual_mtl_path
        .as_deref()
        .or(state.source_path.as_deref())
}

fn reload_obj_after_mtl_change(
    state: &mut ObjImporterState,
    logger: &mut Logger,
    action_label: &str,
    status_path: PathBuf,
) {
    let Some(source_path) = state.source_path.clone() else {
        state.status_message = format!(
            "Selected {} at {}. Load an OBJ file to apply it.",
            action_label,
            status_path.display()
        );
        return;
    };

    match load_model_into_state(state, &source_path) {
        Ok(()) => {
            state.status_message = format!(
                "Reloaded {} using {}.",
                source_path.display(),
                short_mtl_source_label(state)
            );
            logger.info(
                category::EDITOR,
                &format!(
                    "Reloaded importer OBJ {} after updating MTL settings",
                    source_path.display()
                ),
            );
        }
        Err(error) => {
            state.status_message = error.to_string();
            state.is_error = true;
            logger.error(category::FILE_IO, &state.status_message);
        }
    }
}

fn format_mtl_source_summary(state: &ObjImporterState) -> String {
    match state.active_mtl_source {
        ImportedMtlSourceKind::ManualOverride => state
            .manual_mtl_path
            .as_ref()
            .map(|path| format!("Manual override: {}", path.display()))
            .unwrap_or_else(|| "Manual override selected".to_string()),
        ImportedMtlSourceKind::AutoDetected => match state.resolved_mtl_paths.as_slice() {
            [] => "Auto-detect ready on next load".to_string(),
            [path] => format!("Auto-detected: {}", path.display()),
            paths => format!("Auto-detected {} material libraries", paths.len()),
        },
        ImportedMtlSourceKind::None => state
            .manual_mtl_path
            .as_ref()
            .map(|path| format!("Manual override queued: {}", path.display()))
            .or_else(|| {
                (!state.declared_mtl_libraries.is_empty())
                    .then(|| "OBJ declares MTL libraries, but none were resolved".to_string())
            })
            .unwrap_or_else(|| "No MTL file in use".to_string()),
    }
}

fn format_mtl_source_detail(state: &ObjImporterState) -> Option<String> {
    if state.resolved_mtl_paths.len() > 1 {
        Some(
            state
                .resolved_mtl_paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        )
    } else if !state.declared_mtl_libraries.is_empty() && state.resolved_mtl_paths.is_empty() {
        Some(format!(
            "Declared by OBJ: {}",
            state.declared_mtl_libraries.join(", ")
        ))
    } else if matches!(state.active_mtl_source, ImportedMtlSourceKind::None)
        && state.source_path.is_some()
    {
        Some("Browse a .mtl file to override missing or incorrect mtllib detection.".to_string())
    } else {
        None
    }
}

fn short_mtl_source_label(state: &ObjImporterState) -> &'static str {
    match state.active_mtl_source {
        ImportedMtlSourceKind::ManualOverride => "a manual MTL override",
        ImportedMtlSourceKind::AutoDetected => "auto-detected MTL data",
        ImportedMtlSourceKind::None => "OBJ geometry without MTL data",
    }
}

fn describe_mesh_color_source(mesh: &crate::obj_importer::ImportedMesh) -> &'static str {
    match mesh.color_source {
        ImportedMeshColorSource::ImportedMaterial => {
            "Color Source: imported from MTL diffuse color (Kd)."
        }
        ImportedMeshColorSource::AutoAssigned => {
            "Color Source: built-in mesh-name fallback; imported alpha and other material metadata may still be preserved."
        }
        ImportedMeshColorSource::TextureNeutral => {
            "Color Source: texture-backed GLB neutral tint; texture color is preserved unless you apply an explicit tint override."
        }
        ImportedMeshColorSource::ManualOverride => {
            "Color Source: manual importer override from the color picker or palette."
        }
    }
}

fn has_texture_backed_glb_meshes(state: &ObjImporterState) -> bool {
    state.source_format == ImportSourceFormat::Glb
        && state.meshes.iter().any(is_texture_backed_importer_mesh)
}

fn is_texture_backed_importer_mesh(mesh: &ImportedMesh) -> bool {
    mesh.mesh_def.texture_path.is_some()
        || mesh
            .texture_payloads
            .iter()
            .any(|(k, _)| *k == TextureKind::BaseColor)
}

fn imported_swatch_hover_text(swatch: &ImportedMaterialSwatch) -> String {
    swatch
        .texture_path
        .as_deref()
        .map(|texture_path| format!("{}\nTexture: {}", swatch.label, texture_path))
        .unwrap_or_else(|| swatch.label.clone())
}

fn stage_imported_swatch_as_custom_draft(
    state: &mut ObjImporterState,
    swatch: &ImportedMaterialSwatch,
) {
    state.new_custom_color_label = swatch.label.clone();
    state.new_custom_color = swatch.color;
    state.status_message = format!(
        "Staged imported material '{}' for custom palette saving.",
        swatch.label
    );
}

/// Opens a file-picker dialog that accepts both Wavefront OBJ and binary glTF (GLB) files.
fn pick_model_file(initial_path: Option<&Path>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .add_filter("Wavefront OBJ", &["obj"])
        .add_filter("Binary glTF", &["glb"]);
    if let Some(path) = initial_path {
        let directory = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent().unwrap_or(path).to_path_buf()
        };
        dialog = dialog.set_directory(directory);
    }
    dialog.pick_file()
}

fn pick_mtl_file(initial_path: Option<&Path>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().add_filter("Wavefront MTL", &["mtl"]);
    if let Some(path) = initial_path {
        let directory = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent().unwrap_or(path).to_path_buf()
        };
        dialog = dialog.set_directory(directory);
    }
    dialog.pick_file()
}

fn display_name_from_path(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(|stem| stem.replace(['_', '-'], " "))
        .unwrap_or_else(|| "Imported Asset".to_string())
}

fn color32(color: [f32; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(
        (color[0].clamp(0.0, 1.0) * 255.0) as u8,
        (color[1].clamp(0.0, 1.0) * 255.0) as u8,
        (color[2].clamp(0.0, 1.0) * 255.0) as u8,
        (color[3].clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn render_color_swatch(ui: &mut egui::Ui, color: [f32; 4], size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color32(color));
}

fn apply_color_to_selected(state: &mut ObjImporterState, color: [f32; 4]) {
    for mesh in &mut state.meshes {
        if mesh.selected {
            mesh.set_color(color);
        }
    }
}

fn build_creature_definition(
    state: &ObjImporterState,
) -> Result<CreatureDefinition, ObjImporterExportError> {
    if state.meshes.is_empty() {
        return Err(ObjImporterExportError::NoMeshesLoaded);
    }

    let name = state.creature_name.trim();
    if name.is_empty() {
        return Err(ObjImporterExportError::MissingName);
    }

    let meshes = state
        .meshes
        .iter()
        .map(|mesh| mesh.mesh_def.clone())
        .collect::<Vec<_>>();

    Ok(CreatureDefinition {
        id: state.creature_id,
        name: name.to_string(),
        mesh_transforms: vec![MeshTransform::identity(); meshes.len()],
        meshes,
        scale: state.scale,
        color_tint: None,
        glb_path: None,
        glb_y_offset: 0.0,
        glb_scene_index: 0,
        glb_yaw: 0.0,
        glb_axis_scale: [1.0, 1.0, 1.0],
    })
}

/// Export a source `.glb` file directly into the campaign asset tree without
/// converting geometry to RON vertex data.
///
/// Copies `state.source_path` to `assets/meshes/{type}/{name}.glb` and writes a
/// companion `CreatureDefinition` `.ron` file (with `meshes: []` and `glb_path`
/// set to the campaign-relative GLB path) at the same location with a `.ron`
/// extension.  Registry entries are updated the same way as the ConvertToRon path.
///
/// # Errors
///
/// Returns [`ObjImporterExportError::MissingName`] when the creature name is empty.
/// Returns [`ObjImporterExportError::GlbCopy`] when the source path is absent or
/// the file copy fails.
fn export_raw_glb(
    state: &ObjImporterState,
    campaign_dir: &Path,
    landscape_file: &str,
) -> Result<ExportOutcome, ObjImporterExportError> {
    let name = state.creature_name.trim();
    if name.is_empty() {
        return Err(ObjImporterExportError::MissingName);
    }

    let source_glb = state
        .source_path
        .as_ref()
        .ok_or_else(|| ObjImporterExportError::GlbCopy("No source GLB path set".to_string()))?;

    // Determine the numeric ID used by this export type.
    let export_id = match state.export_type {
        ExportType::Furniture => state.furniture_id,
        ExportType::Landscape => state.landscape_mesh_id,
        ExportType::Creature | ExportType::Item | ExportType::ObjectMesh => state.creature_id,
    };

    let file_stem = sanitized_export_stem(name, export_id, state.export_type);
    let category_path = sanitize_category_path(&state.category);

    // Compute campaign-relative GLB destination and absolute destination path.
    let (glb_relative, glb_absolute) = match state.export_type {
        ExportType::Creature => {
            let rel = format!("assets/meshes/creatures/{}.glb", file_stem);
            let abs = campaign_dir
                .join("assets/meshes/creatures")
                .join(format!("{}.glb", file_stem));
            (rel, abs)
        }
        ExportType::Item => {
            if category_path.is_empty() {
                let rel = format!("assets/meshes/items/{}.glb", file_stem);
                let abs = campaign_dir
                    .join("assets/meshes/items")
                    .join(format!("{}.glb", file_stem));
                (rel, abs)
            } else {
                let rel = format!("assets/meshes/items/{}/{}.glb", category_path, file_stem);
                let abs = campaign_dir
                    .join("assets/meshes/items")
                    .join(&category_path)
                    .join(format!("{}.glb", file_stem));
                (rel, abs)
            }
        }
        ExportType::Furniture => {
            if category_path.is_empty() {
                let rel = format!("assets/meshes/furniture/{}.glb", file_stem);
                let abs = campaign_dir
                    .join("assets/meshes/furniture")
                    .join(format!("{}.glb", file_stem));
                (rel, abs)
            } else {
                let rel = format!(
                    "assets/meshes/furniture/{}/{}.glb",
                    category_path, file_stem
                );
                let abs = campaign_dir
                    .join("assets/meshes/furniture")
                    .join(&category_path)
                    .join(format!("{}.glb", file_stem));
                (rel, abs)
            }
        }
        ExportType::Landscape => {
            if category_path.is_empty() {
                let rel = format!("assets/meshes/landscape/{}.glb", file_stem);
                let abs = campaign_dir
                    .join("assets/meshes/landscape")
                    .join(format!("{}.glb", file_stem));
                (rel, abs)
            } else {
                let rel = format!(
                    "assets/meshes/landscape/{}/{}.glb",
                    category_path, file_stem
                );
                let abs = campaign_dir
                    .join("assets/meshes/landscape")
                    .join(&category_path)
                    .join(format!("{}.glb", file_stem));
                (rel, abs)
            }
        }
        ExportType::ObjectMesh => {
            let rel = format!("assets/meshes/objects/{}.glb", file_stem);
            let abs = campaign_dir
                .join("assets/meshes/objects")
                .join(format!("{}.glb", file_stem));
            (rel, abs)
        }
    };

    // Companion .ron file lives at the same path but with a .ron extension.
    let ron_relative = glb_relative.replace(".glb", ".ron");
    let ron_absolute = campaign_dir.join(&ron_relative);

    // Ground offset so the base of the scene the game loads (index 0) sits at
    // Y = 0. Measured before anything is written, so a failure leaves no files.
    let glb_scene_index = 0;
    let glb_y_offset = glb_y_offset_from_file(source_glb, glb_scene_index)?;

    // Create destination directory (same for both .glb and .ron).
    if let Some(parent) = glb_absolute.parent() {
        fs::create_dir_all(parent).map_err(|e| ObjImporterExportError::GlbCopy(e.to_string()))?;
    }

    // Copy source .glb to campaign assets.
    fs::copy(source_glb, &glb_absolute)
        .map_err(|e| ObjImporterExportError::GlbCopy(format!("copy failed: {}", e)))?;

    // Build a GLB-only CreatureDefinition (no inline vertex data).
    let creature = CreatureDefinition {
        id: export_id,
        name: name.to_string(),
        meshes: vec![],
        mesh_transforms: vec![],
        scale: state.scale,
        color_tint: None,
        glb_path: Some(glb_relative.clone()),
        glb_y_offset,
        glb_scene_index,
        glb_yaw: 0.0,
        glb_axis_scale: [1.0, 1.0, 1.0],
    };

    // Write companion .ron file.
    if let Some(parent) = ron_absolute.parent() {
        fs::create_dir_all(parent)?;
    }
    let ron_contents = ron::ser::to_string_pretty(&creature, ron::ser::PrettyConfig::new())?;
    fs::write(&ron_absolute, ron_contents)?;

    // Update registries (same logic as the RON export path).
    match state.export_type {
        ExportType::Creature => {
            let manager = CreatureAssetManager::new(campaign_dir.to_path_buf())
                .with_registry_path(&state.creatures_file);
            manager.save_creature_at_path(&ron_relative, &creature)?;
        }
        ExportType::Item => {
            upsert_mesh_registry_entry(
                campaign_dir,
                "data/item_mesh_registry.ron",
                creature.id,
                &creature.name,
                &ron_relative,
            )?;
            upsert_item_definition(campaign_dir, state, &creature)?;
        }
        ExportType::Furniture => {
            upsert_mesh_registry_entry(
                campaign_dir,
                "data/furniture_mesh_registry.ron",
                creature.id,
                &creature.name,
                &ron_relative,
            )?;
            upsert_furniture_definition(campaign_dir, state, &creature)?;
        }
        ExportType::Landscape => {
            upsert_mesh_registry_entry(
                campaign_dir,
                "data/landscape_mesh_registry.ron",
                creature.id,
                &creature.name,
                &ron_relative,
            )?;
            upsert_landscape_definition(campaign_dir, landscape_file, state, &creature)?;
        }
        ExportType::ObjectMesh => {
            upsert_object_mesh_registry_entry(campaign_dir, &creature.name, &ron_relative)?;
        }
    }

    Ok(ExportOutcome {
        export_type: state.export_type,
        absolute_path: ron_absolute,
        status_message: format!(
            "Exported Raw GLB '{}' to {} (companion .ron at {})",
            creature.name,
            glb_absolute.display(),
            ron_relative
        ),
    })
}

#[cfg(test)]
fn export_state_to_campaign(
    state: &ObjImporterState,
    campaign_dir: Option<&Path>,
) -> Result<ExportOutcome, ObjImporterExportError> {
    export_state_to_campaign_with_landscape_file(state, campaign_dir, "data/landscape.ron")
}

fn export_state_to_campaign_with_landscape_file(
    state: &ObjImporterState,
    campaign_dir: Option<&Path>,
    landscape_file: &str,
) -> Result<ExportOutcome, ObjImporterExportError> {
    let campaign_dir = campaign_dir.ok_or(ObjImporterExportError::MissingCampaignDir)?;
    if state.export_type == ExportType::Landscape && state.landscape_mesh_id < LANDSCAPE_MESH_ID_MIN
    {
        return Err(ObjImporterExportError::InvalidLandscapeMeshId {
            id: state.landscape_mesh_id,
            min: LANDSCAPE_MESH_ID_MIN,
        });
    }

    // Raw GLB export: bypass RON geometry conversion, copy file directly.
    // Only available when the source is actually a GLB file; OBJ sources fall through.
    if state.glb_export_mode == GlbExportMode::RawGlb
        && state.source_format == ImportSourceFormat::Glb
    {
        return export_raw_glb(state, campaign_dir, landscape_file);
    }

    let mut creature = build_creature_definition(state)?;
    match state.export_type {
        ExportType::Furniture => creature.id = state.furniture_id,
        ExportType::Landscape => creature.id = state.landscape_mesh_id,
        ExportType::Creature | ExportType::Item | ExportType::ObjectMesh => {}
    }
    let relative_path = preview_export_relative_path(
        state.export_type,
        &creature.name,
        creature.id,
        &state.category,
    );
    let texture_report =
        copy_imported_textures_into_campaign(state, &mut creature, campaign_dir, &relative_path)?;
    let absolute_path = campaign_dir.join(&relative_path);

    match state.export_type {
        ExportType::Creature => {
            let manager = CreatureAssetManager::new(campaign_dir.to_path_buf())
                .with_registry_path(&state.creatures_file);
            manager.save_creature_at_path(&relative_path, &creature)?;
        }
        ExportType::Item => {
            if let Some(parent) = absolute_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let contents = ron::ser::to_string_pretty(&creature, ron::ser::PrettyConfig::new())?;
            fs::write(&absolute_path, contents)?;
            upsert_mesh_registry_entry(
                campaign_dir,
                "data/item_mesh_registry.ron",
                creature.id,
                &creature.name,
                &relative_path,
            )?;
            upsert_item_definition(campaign_dir, state, &creature)?;
        }
        ExportType::Furniture => {
            if let Some(parent) = absolute_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let contents = ron::ser::to_string_pretty(&creature, ron::ser::PrettyConfig::new())?;
            fs::write(&absolute_path, contents)?;
            upsert_mesh_registry_entry(
                campaign_dir,
                "data/furniture_mesh_registry.ron",
                creature.id,
                &creature.name,
                &relative_path,
            )?;
            upsert_furniture_definition(campaign_dir, state, &creature)?;
        }
        ExportType::Landscape => {
            if let Some(parent) = absolute_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let contents = ron::ser::to_string_pretty(&creature, ron::ser::PrettyConfig::new())?;
            fs::write(&absolute_path, contents)?;
            upsert_mesh_registry_entry(
                campaign_dir,
                "data/landscape_mesh_registry.ron",
                creature.id,
                &creature.name,
                &relative_path,
            )?;
            upsert_landscape_definition(campaign_dir, landscape_file, state, &creature)?;
        }
        ExportType::ObjectMesh => {
            if let Some(parent) = absolute_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let contents = ron::ser::to_string_pretty(&creature, ron::ser::PrettyConfig::new())?;
            fs::write(&absolute_path, contents)?;
            upsert_object_mesh_registry_entry(campaign_dir, &creature.name, &relative_path)?;
        }
    }

    Ok(ExportOutcome {
        export_type: state.export_type,
        absolute_path: absolute_path.clone(),
        status_message: format!(
            "Exported {} '{}' to {}{}",
            export_type_label(state.export_type),
            creature.name,
            absolute_path.display(),
            texture_report.warning_suffix()
        ),
    })
}

fn read_ron_vec_or_empty<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> Result<Vec<T>, ObjImporterExportError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let contents = fs::read_to_string(path)?;
    ron::from_str::<Vec<T>>(&contents).map_err(ObjImporterExportError::RegistryParse)
}

fn write_ron_vec<T: serde::Serialize>(
    path: &Path,
    values: &[T],
) -> Result<(), ObjImporterExportError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let contents = ron::ser::to_string_pretty(values, ron::ser::PrettyConfig::new())?;
    fs::write(path, contents)?;
    Ok(())
}

fn upsert_mesh_registry_entry(
    campaign_dir: &Path,
    registry_file: &str,
    id: u32,
    name: &str,
    filepath: &str,
) -> Result<(), ObjImporterExportError> {
    let registry_path = campaign_dir.join(registry_file);
    let mut refs = read_ron_vec_or_empty::<CreatureReference>(&registry_path)?;
    if let Some(existing) = refs.iter_mut().find(|entry| entry.id == id) {
        existing.name = name.to_string();
        existing.filepath = filepath.to_string();
    } else {
        refs.push(CreatureReference {
            id,
            name: name.to_string(),
            filepath: filepath.to_string(),
        });
    }
    refs.sort_by_key(|entry| entry.id);
    write_ron_vec(&registry_path, &refs)
}

fn next_furniture_definition_id(defs: &[FurnitureDefinition]) -> u32 {
    defs.iter()
        .map(|definition| definition.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

fn upsert_furniture_definition(
    campaign_dir: &Path,
    state: &ObjImporterState,
    creature: &CreatureDefinition,
) -> Result<(), ObjImporterExportError> {
    let furniture_path = campaign_dir.join("data/furniture.ron");
    let mut defs = read_ron_vec_or_empty::<FurnitureDefinition>(&furniture_path)?;
    let category = furniture_category_from_str(&state.category);
    let definition = FurnitureDefinition {
        id: defs
            .iter()
            .find(|definition| definition.mesh_id == Some(creature.id))
            .map(|definition| definition.id)
            .unwrap_or_else(|| next_furniture_definition_id(&defs)),
        name: creature.name.clone(),
        category,
        base_type: default_furniture_type_for_category(category),
        material: FurnitureMaterial::Wood,
        scale: state.scale,
        color_tint: None,
        flags: FurnitureFlags::default(),
        icon: None,
        tags: vec!["imported".to_string()],
        mesh_id: Some(creature.id),
        description: Some(format!("Imported furniture mesh '{}'", creature.name)),
    };

    if let Some(existing) = defs
        .iter_mut()
        .find(|existing| existing.mesh_id == Some(creature.id))
    {
        *existing = definition;
    } else {
        defs.push(definition);
    }
    defs.sort_by_key(|definition| definition.id);
    write_ron_vec(&furniture_path, &defs)
}

fn next_landscape_definition_id(defs: &[LandscapeDefinition]) -> LandscapeId {
    defs.iter()
        .map(|definition| definition.id)
        .max()
        .map(|max_id| max_id.saturating_add(1).max(LANDSCAPE_ID_MIN))
        .unwrap_or(LANDSCAPE_ID_MIN)
}

fn upsert_landscape_definition(
    campaign_dir: &Path,
    landscape_file: &str,
    state: &ObjImporterState,
    creature: &CreatureDefinition,
) -> Result<(), ObjImporterExportError> {
    let landscape_path = campaign_dir.join(landscape_file);
    let mut defs = read_ron_vec_or_empty::<LandscapeDefinition>(&landscape_path)?;
    let category = landscape_category_from_str(&state.category);
    let definition = LandscapeDefinition {
        id: defs
            .iter()
            .find(|definition| definition.mesh_id == Some(creature.id))
            .map(|definition| definition.id)
            .unwrap_or_else(|| next_landscape_definition_id(&defs)),
        name: creature.name.clone(),
        category,
        default_scale: state.scale,
        color_tint: None,
        flags: LandscapeFlags { blocking: false },
        icon: None,
        tags: vec!["imported".to_string()],
        mesh_id: Some(creature.id),
        description: Some(format!("Imported landscape mesh '{}'", creature.name)),
    };

    if let Some(existing) = defs
        .iter_mut()
        .find(|existing| existing.mesh_id == Some(creature.id))
    {
        *existing = definition;
    } else {
        defs.push(definition);
    }
    defs.sort_by_key(|definition| definition.id);
    write_ron_vec(&landscape_path, &defs)
}

/// Returns the next available [`ItemId`], or `None` when the `u8` ID space
/// (0-255) is exhausted.
///
/// Unlike furniture/landscape IDs (`u32`, allocated from a range starting in
/// the thousands), item IDs are a `u8`, so overflow is a real possibility on
/// a large item roster and must be reported rather than silently wrapping or
/// saturating into a duplicate ID.
fn next_item_id(items: &[Item]) -> Option<ItemId> {
    items
        .iter()
        .map(|item| item.id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
}

/// Picks a reasonable default [`ItemType`] for a freshly-imported item mesh
/// based on the category selected in the importer, so a brand-new
/// `data/items.ron` entry is playable immediately. Campaign authors are
/// expected to fine-tune the generated stats afterward in the Items editor.
fn default_item_type_for_mesh_category(category: ItemMeshCategory) -> ItemType {
    match category {
        ItemMeshCategory::Sword => ItemType::Weapon(WeaponData {
            damage: DiceRoll::new(1, 8, 0),
            bonus: 0,
            hands_required: 1,
            classification: WeaponClassification::MartialMelee,
        }),
        ItemMeshCategory::Dagger => ItemType::Weapon(WeaponData {
            damage: DiceRoll::new(1, 4, 0),
            bonus: 0,
            hands_required: 1,
            classification: WeaponClassification::Simple,
        }),
        ItemMeshCategory::Blunt => ItemType::Weapon(WeaponData {
            damage: DiceRoll::new(1, 6, 0),
            bonus: 0,
            hands_required: 1,
            classification: WeaponClassification::Blunt,
        }),
        ItemMeshCategory::Staff => ItemType::Weapon(WeaponData {
            damage: DiceRoll::new(1, 6, 0),
            bonus: 0,
            hands_required: 2,
            classification: WeaponClassification::Blunt,
        }),
        ItemMeshCategory::Bow => ItemType::Weapon(WeaponData {
            damage: DiceRoll::new(1, 6, 0),
            bonus: 0,
            hands_required: 2,
            classification: WeaponClassification::MartialRanged,
        }),
        ItemMeshCategory::BodyArmor => ItemType::Armor(ArmorData {
            ac_bonus: 1,
            weight: 10,
            classification: ArmorClassification::Light,
        }),
        ItemMeshCategory::Helmet => ItemType::Armor(ArmorData {
            ac_bonus: 1,
            weight: 2,
            classification: ArmorClassification::Helmet,
        }),
        ItemMeshCategory::Shield => ItemType::Armor(ArmorData {
            ac_bonus: 1,
            weight: 5,
            classification: ArmorClassification::Shield,
        }),
        ItemMeshCategory::Boots => ItemType::Armor(ArmorData {
            ac_bonus: 0,
            weight: 2,
            classification: ArmorClassification::Boots,
        }),
        ItemMeshCategory::Ring => ItemType::Accessory(AccessoryData {
            slot: AccessorySlot::Ring,
            classification: None,
        }),
        ItemMeshCategory::Amulet => ItemType::Accessory(AccessoryData {
            slot: AccessorySlot::Amulet,
            classification: None,
        }),
        ItemMeshCategory::Belt => ItemType::Accessory(AccessoryData {
            slot: AccessorySlot::Belt,
            classification: None,
        }),
        ItemMeshCategory::Cloak => ItemType::Accessory(AccessoryData {
            slot: AccessorySlot::Cloak,
            classification: None,
        }),
        ItemMeshCategory::Potion => ItemType::Consumable(ConsumableData {
            effect: ConsumableEffect::HealHp(10),
            is_combat_usable: true,
            duration_minutes: None,
        }),
        ItemMeshCategory::Scroll => ItemType::Consumable(ConsumableData {
            effect: ConsumableEffect::HealHp(10),
            is_combat_usable: true,
            duration_minutes: None,
        }),
        ItemMeshCategory::Ammo => ItemType::Ammo(AmmoData {
            ammo_type: AmmoType::Arrow,
            quantity: 20,
        }),
        ItemMeshCategory::QuestItem => ItemType::Quest(QuestData {
            quest_id: String::new(),
            is_key_item: false,
        }),
    }
}

/// Creates or updates the `data/items.ron` entry for an imported item mesh,
/// mirroring [`upsert_furniture_definition`] / [`upsert_landscape_definition`].
///
/// Without this, exporting a brand-new item mesh (one with no existing
/// `items.ron` entry whose `mesh_id` matches) only wrote the mesh RON file
/// and the `item_mesh_registry.ron` entry -- the mesh was never playable
/// because nothing in `items.ron` referenced it.
fn upsert_item_definition(
    campaign_dir: &Path,
    state: &ObjImporterState,
    creature: &CreatureDefinition,
) -> Result<(), ObjImporterExportError> {
    let items_path = campaign_dir.join("data/items.ron");
    let mut items = read_ron_vec_or_empty::<Item>(&items_path)?;
    let category = item_mesh_category_from_str(&state.category);
    let id = match items.iter().find(|item| item.mesh_id == Some(creature.id)) {
        Some(existing) => existing.id,
        None => next_item_id(&items).ok_or(ObjImporterExportError::ItemIdSpaceExhausted)?,
    };
    let definition = Item {
        id,
        name: creature.name.clone(),
        item_type: default_item_type_for_mesh_category(category),
        base_cost: 10,
        sell_cost: 5,
        alignment_restriction: None,
        constant_bonus: None,
        temporary_bonus: None,
        spell_effect: None,
        max_charges: 0,
        is_cursed: false,
        icon_path: None,
        tags: vec!["imported".to_string()],
        mesh_descriptor_override: None,
        mesh_id: Some(creature.id),
    };

    if let Some(existing) = items
        .iter_mut()
        .find(|existing| existing.mesh_id == Some(creature.id))
    {
        *existing = definition;
    } else {
        items.push(definition);
    }
    items.sort_by_key(|item| item.id);
    write_ron_vec(&items_path, &items)
}

/// Updates `data/object_mesh_registry.ron`, inserting or replacing the entry for `mesh_key`.
///
/// Delegates to [`ObjectMeshRegistryFile`] for both parsing and serialization
/// rather than hand-building RON text, so the registry stays in sync with the
/// shape the domain layer (and the Objects editor, when it lands) expects.
fn upsert_object_mesh_registry_entry(
    campaign_dir: &Path,
    mesh_key: &str,
    relative_path: &str,
) -> Result<(), ObjImporterExportError> {
    let registry_path = campaign_dir.join("data/object_mesh_registry.ron");
    let mut registry = if registry_path.exists() {
        ObjectMeshRegistryFile::load(&registry_path)?
    } else {
        ObjectMeshRegistryFile::default()
    };

    // Preserve existing ID if an entry with this name already exists,
    // otherwise assign the next available ID.
    let id = registry
        .entries
        .iter()
        .find(|e| e.name == mesh_key)
        .map(|e| e.id)
        .unwrap_or_else(|| registry.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1);
    registry.upsert(id, mesh_key, relative_path);
    registry.save(&registry_path)?;
    Ok(())
}

/// Describes how a mesh texture will be obtained during campaign export.
///
/// Returned by [`resolve_imported_texture_source`] and consumed by
/// [`copy_imported_textures_into_campaign`] to determine which write strategy
/// to apply without mixing resolution logic into the copy loop.
#[derive(Debug)]
enum ResolvedTextureSource {
    /// The texture path already points inside the campaign directory; no copy needed.
    AlreadyCampaignRelative,
    /// Copy (or write) from this filesystem path into the campaign texture directory.
    FilesystemPath(PathBuf),
    /// Write these raw bytes to a new destination file.
    EmbeddedBytes {
        /// Raw image bytes extracted from a GLB buffer view.
        bytes: Vec<u8>,
        /// Preferred export filename including extension (e.g. `"albedo_0.png"`).
        /// May be empty; [`embedded_texture_file_name`] handles the fallback chain.
        file_name_hint: String,
        /// Whether the source MIME type was unknown and therefore exported as `.bin`.
        unknown_mime: bool,
    },
    /// No valid source was found; export must fail with `MissingTexture`.
    Missing,
}

/// Writes campaign texture files for every mesh that declares a texture path,
/// then rewrites `mesh_def.texture_path` to the new campaign-relative destination.
///
/// Textures are deduplicated by content hash: two mesh payloads whose bytes are
/// identical will both point at the same destination file without writing it twice.
///
/// # Errors
///
/// Returns [`ObjImporterExportError::MissingTexture`] when a mesh has a texture
/// path but no usable source (no embedded bytes, no resolvable filesystem path).
/// This error fires **before** any RON write.
fn copy_imported_textures_into_campaign(
    state: &ObjImporterState,
    creature: &mut CreatureDefinition,
    campaign_dir: &Path,
    exported_asset_relative_path: &str,
) -> Result<TextureExportReport, ObjImporterExportError> {
    let export_stem = Path::new(exported_asset_relative_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("imported_model");
    let texture_root = if state.export_type == ExportType::Landscape {
        PathBuf::from("assets/textures/landscape")
    } else {
        PathBuf::from("assets/textures/imported")
    };
    let texture_dir = texture_root.join(export_stem);
    // Keyed on a 64-bit hash of the file/byte content to deduplicate identical payloads.
    let mut content_hash_to_dest: HashMap<u64, String> = HashMap::new();
    let mut used_destinations: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut report = TextureExportReport::default();

    for (mesh_index, mesh_def) in creature.meshes.iter_mut().enumerate() {
        let Some(texture_path) = mesh_def.texture_path.clone() else {
            continue;
        };

        let mesh_name = mesh_def
            .name
            .clone()
            .unwrap_or_else(|| format!("mesh_{}", mesh_index));

        match resolve_imported_texture_source(state, mesh_index, &texture_path, campaign_dir) {
            ResolvedTextureSource::AlreadyCampaignRelative => {
                // Reserve the existing path so no other mesh can collide with it.
                used_destinations.insert(texture_path);
            }
            ResolvedTextureSource::FilesystemPath(source_path) => {
                // Read once for both hashing and writing.
                let content = fs::read(&source_path)?;
                let hash = compute_content_hash(&content);
                if let Some(existing_dest) = content_hash_to_dest.get(&hash) {
                    mesh_def.texture_path = Some(existing_dest.clone());
                } else {
                    let dest_relative = unique_texture_destination(
                        &texture_dir,
                        &source_path,
                        &mut used_destinations,
                    )?;
                    let dest_absolute = campaign_dir.join(&dest_relative);
                    if let Some(parent) = dest_absolute.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&dest_absolute, &content)?;
                    let dest_str = dest_relative.to_string_lossy().replace('\\', "/");
                    content_hash_to_dest.insert(hash, dest_str.clone());
                    mesh_def.texture_path = Some(dest_str);
                }
            }
            ResolvedTextureSource::EmbeddedBytes {
                bytes,
                file_name_hint,
                unknown_mime,
            } => {
                if unknown_mime {
                    report.merge_unknown_mime();
                }
                let hash = compute_content_hash(&bytes);
                if let Some(existing_dest) = content_hash_to_dest.get(&hash) {
                    mesh_def.texture_path = Some(existing_dest.clone());
                } else {
                    // Use the enum-captured hint as the primary naming source;
                    // fall back to the full payload when the hint is empty
                    // (source_label + MIME extension).
                    let hint = if !file_name_hint.is_empty() {
                        file_name_hint
                    } else {
                        let payload = state.meshes.get(mesh_index).and_then(|m| {
                            m.texture_payloads
                                .iter()
                                .find(|(k, _)| *k == TextureKind::BaseColor)
                                .map(|(_, p)| p)
                        });
                        embedded_texture_file_name(payload, mesh_index)
                    };
                    let dest_relative = unique_texture_destination_by_hint(
                        &texture_dir,
                        &hint,
                        &mut used_destinations,
                    );
                    let dest_absolute = campaign_dir.join(&dest_relative);
                    if let Some(parent) = dest_absolute.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&dest_absolute, &bytes)?;
                    let dest_str = dest_relative.to_string_lossy().replace('\\', "/");
                    content_hash_to_dest.insert(hash, dest_str.clone());
                    mesh_def.texture_path = Some(dest_str);
                }
            }
            ResolvedTextureSource::Missing => {
                return Err(ObjImporterExportError::MissingTexture { mesh_name });
            }
        }
    }

    // ── Write additional PBR texture payloads (normal, occlusion, metallic_roughness, emissive) ──
    for (mesh_index, mesh_def) in creature.meshes.iter_mut().enumerate() {
        let state_mesh = match state.meshes.get(mesh_index) {
            Some(m) => m,
            None => continue,
        };

        for (kind, payload) in state_mesh
            .texture_payloads
            .iter()
            .filter(|(k, _)| *k != TextureKind::BaseColor)
        {
            let Some(bytes) = payload.bytes.as_ref() else {
                continue;
            };
            let kind_prefix = match kind {
                TextureKind::NormalMap => "normal",
                TextureKind::OcclusionMap => "occlusion",
                TextureKind::MetallicRoughness => "metallic_roughness",
                TextureKind::Emissive => "emissive",
                TextureKind::BaseColor => unreachable!(),
            };
            let hint = format!("{}_{}", kind_prefix, payload.file_name_hint);
            let hash = compute_content_hash(bytes);
            let dest_str = if let Some(existing) = content_hash_to_dest.get(&hash) {
                existing.clone()
            } else {
                let dest_relative =
                    unique_texture_destination_by_hint(&texture_dir, &hint, &mut used_destinations);
                let dest_absolute = campaign_dir.join(&dest_relative);
                if let Some(parent) = dest_absolute.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&dest_absolute, bytes)?;
                let dest_str = dest_relative.to_string_lossy().replace('\\', "/");
                content_hash_to_dest.insert(hash, dest_str.clone());
                dest_str
            };

            let mat = mesh_def.material.get_or_insert_with(Default::default);
            match kind {
                TextureKind::NormalMap => mat.normal_map_path = Some(dest_str),
                TextureKind::OcclusionMap => mat.occlusion_map_path = Some(dest_str),
                TextureKind::MetallicRoughness => mat.metallic_roughness_map_path = Some(dest_str),
                TextureKind::Emissive => mat.emissive_map_path = Some(dest_str),
                TextureKind::BaseColor => unreachable!(),
            }
        }
    }

    Ok(report)
}

/// Resolves the texture source for a single mesh during campaign export.
///
/// Checks in priority order:
/// 1. If the texture path is already campaign-relative, returns
///    [`ResolvedTextureSource::AlreadyCampaignRelative`].
/// 2. If the mesh payload carries embedded bytes, returns
///    [`ResolvedTextureSource::EmbeddedBytes`].
/// 3. If the mesh payload or fallback paths point at an existing file, returns
///    [`ResolvedTextureSource::FilesystemPath`].
/// 4. Returns [`ResolvedTextureSource::Missing`] when no usable source exists.
fn resolve_imported_texture_source(
    state: &ObjImporterState,
    mesh_index: usize,
    texture_path: &str,
    campaign_dir: &Path,
) -> ResolvedTextureSource {
    // 1. Already inside the campaign directory — nothing to copy.
    if campaign_dir.join(texture_path).exists() {
        return ResolvedTextureSource::AlreadyCampaignRelative;
    }

    // 2. Embedded GLB bytes take priority over filesystem paths.
    if let Some(payload) = state.meshes.get(mesh_index).and_then(|mesh| {
        mesh.texture_payloads
            .iter()
            .find(|(k, _)| *k == TextureKind::BaseColor)
            .map(|(_, p)| p)
    }) {
        if let Some(bytes) = payload.bytes.clone() {
            return ResolvedTextureSource::EmbeddedBytes {
                bytes,
                file_name_hint: payload.file_name_hint.clone(),
                unknown_mime: mime_to_extension(payload.mime_type.as_deref()) == "bin",
            };
        }

        // 3a. Payload carries an OBJ filesystem source path.
        if let Some(source_path) = payload.source_path.as_ref().filter(|p| p.exists()) {
            return ResolvedTextureSource::FilesystemPath(source_path.clone());
        }
    }

    // 3b. Absolute path encoded directly in the texture_path string.
    let texture_path_ref = Path::new(texture_path);
    if texture_path_ref.is_absolute() && texture_path_ref.exists() {
        return ResolvedTextureSource::FilesystemPath(texture_path_ref.to_path_buf());
    }

    // 3c. Paths relative to MTL file directories.
    for mtl_path in &state.resolved_mtl_paths {
        if let Some(parent) = mtl_path.parent() {
            let candidate = parent.join(texture_path_ref);
            if candidate.exists() {
                return ResolvedTextureSource::FilesystemPath(candidate);
            }
        }
    }

    // 3d. Path relative to the source OBJ/GLB file's parent directory.
    if let Some(parent) = state.source_path.as_ref().and_then(|p| p.parent()) {
        let candidate = parent.join(texture_path_ref);
        if candidate.exists() {
            return ResolvedTextureSource::FilesystemPath(candidate);
        }
    }

    ResolvedTextureSource::Missing
}

/// Finds a unique campaign-relative destination path for a texture file, given
/// its source path. Delegates filename derivation to
/// [`unique_texture_destination_by_hint`] after extracting the filename component.
///
/// # Errors
///
/// Returns [`ObjImporterExportError::TextureMissingFileName`] when `source_path`
/// has no filename component (e.g. a bare root path).
fn unique_texture_destination(
    texture_dir: &Path,
    source_path: &Path,
    used_destinations: &mut std::collections::HashSet<String>,
) -> Result<PathBuf, ObjImporterExportError> {
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ObjImporterExportError::TextureMissingFileName(source_path.to_path_buf()))?;
    Ok(unique_texture_destination_by_hint(
        texture_dir,
        file_name,
        used_destinations,
    ))
}

/// Finds a unique campaign-relative destination path for a texture file given a
/// filename hint string (stem + optional extension).
///
/// Sanitizes the stem with [`sanitized_texture_stem`], lowercases the extension,
/// and appends a numeric suffix (`_2`, `_3`, …) until a name not present in
/// `used_destinations` is found.
///
/// The returned path is inserted into `used_destinations` before returning.
fn unique_texture_destination_by_hint(
    texture_dir: &Path,
    file_name_hint: &str,
    used_destinations: &mut std::collections::HashSet<String>,
) -> PathBuf {
    let hint_path = Path::new(file_name_hint);
    let stem = hint_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("texture");
    let extension = hint_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let sanitized_stem = sanitized_texture_stem(stem);

    for suffix in 0.. {
        let candidate_name = if suffix == 0 {
            format_texture_file_name(&sanitized_stem, extension.as_deref())
        } else {
            format_texture_file_name(
                &format!("{}_{}", sanitized_stem, suffix + 1),
                extension.as_deref(),
            )
        };
        let candidate = texture_dir.join(candidate_name);
        let candidate_string = candidate.to_string_lossy().replace('\\', "/");
        if used_destinations.insert(candidate_string.clone()) {
            return PathBuf::from(candidate_string);
        }
    }

    unreachable!("unbounded suffix loop must return a unique texture destination")
}

fn sanitized_texture_stem(stem: &str) -> String {
    let sanitized = stem
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect::<String>();
    let mut collapsed = sanitized;
    while collapsed.contains("__") {
        collapsed = collapsed.replace("__", "_");
    }
    let collapsed = collapsed.trim_matches('_').to_string();
    if collapsed.is_empty() {
        "texture".to_string()
    } else {
        collapsed
    }
}

fn format_texture_file_name(stem: &str, extension: Option<&str>) -> String {
    extension
        .filter(|extension| !extension.is_empty())
        .map(|extension| format!("{}.{}", stem, extension))
        .unwrap_or_else(|| stem.to_string())
}

/// Computes a 64-bit content hash for deduplication of texture payloads.
///
/// Two payloads with identical bytes produce the same hash and will be mapped
/// to the same destination file by [`copy_imported_textures_into_campaign`].
fn compute_content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Maps a MIME type string to a lowercase file extension.
///
/// | MIME           | Extension |
/// |----------------|-----------|
/// | `image/png`    | `png`     |
/// | `image/jpeg`   | `jpg`     |
/// | anything else  | `bin`     |
fn mime_to_extension(mime: Option<&str>) -> &'static str {
    match mime {
        Some("image/png") => "png",
        Some("image/jpeg") | Some("image/jpg") => "jpg",
        _ => "bin",
    }
}

/// Derives a sanitized export filename (with extension) for a GLB embedded
/// texture, applying the following priority chain:
///
/// 1. `payload.file_name_hint` if non-empty — sanitized stem, lowercased extension.
/// 2. `payload.source_label` if non-empty — sanitized stem, extension from MIME.
/// 3. Fallback: `"texture_{mesh_index}"` plus extension from MIME (or `.bin`).
fn embedded_texture_file_name(
    payload: Option<&ImportedTexturePayload>,
    mesh_index: usize,
) -> String {
    let Some(p) = payload else {
        return format!("texture_{}.bin", mesh_index);
    };

    // 1. Prefer the pre-computed file_name_hint (already includes extension).
    if !p.file_name_hint.is_empty() {
        let hint_path = Path::new(&p.file_name_hint);
        let stem = hint_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("texture");
        let ext = hint_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        return format_texture_file_name(&sanitized_texture_stem(stem), ext.as_deref());
    }

    // 2. Fall back to source_label + MIME-derived extension.
    let ext = mime_to_extension(p.mime_type.as_deref());
    if !p.source_label.is_empty() {
        return format!("{}.{}", sanitized_texture_stem(&p.source_label), ext);
    }

    // 3. Last resort: positional name.
    format!("texture_{}.{}", mesh_index, ext)
}

fn preview_export_relative_path(
    export_type: ExportType,
    name: &str,
    id: u32,
    category: &str,
) -> String {
    let file_stem = sanitized_export_stem(name, id, export_type);
    let category_path = sanitize_category_path(category);

    match export_type {
        ExportType::Creature => format!("assets/creatures/{}.ron", file_stem),
        ExportType::Item => {
            if category_path.is_empty() {
                format!("assets/items/{}.ron", file_stem)
            } else {
                format!("assets/items/{}/{}.ron", category_path, file_stem)
            }
        }
        ExportType::Furniture => {
            if category_path.is_empty() {
                format!("assets/furniture/{}.ron", file_stem)
            } else {
                format!("assets/furniture/{}/{}.ron", category_path, file_stem)
            }
        }
        ExportType::Landscape => {
            if category_path.is_empty() {
                format!("assets/meshes/landscape/{}.ron", file_stem)
            } else {
                format!(
                    "assets/meshes/landscape/{}/{}.ron",
                    category_path, file_stem
                )
            }
        }
        ExportType::ObjectMesh => format!("assets/meshes/objects/{}.ron", file_stem),
    }
}

fn sanitized_export_stem(name: &str, id: u32, export_type: ExportType) -> String {
    let mut sanitized = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect::<String>();

    while sanitized.contains("__") {
        sanitized = sanitized.replace("__", "_");
    }

    let sanitized = sanitized.trim_matches('_').to_string();
    if sanitized.is_empty() {
        match export_type {
            ExportType::Creature => format!("creature_{}", id),
            ExportType::Item => format!("item_{}", id),
            ExportType::Furniture => format!("furniture_{}", id),
            ExportType::Landscape => format!("landscape_{}", id),
            ExportType::ObjectMesh => "object_mesh".to_string(),
        }
    } else {
        sanitized
    }
}

fn sanitize_category_path(category: &str) -> String {
    category
        .split('/')
        .map(|segment| {
            let mut sanitized = segment
                .trim()
                .to_ascii_lowercase()
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
                .collect::<String>();

            while sanitized.contains("__") {
                sanitized = sanitized.replace("__", "_");
            }

            sanitized.trim_matches('_').to_string()
        })
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

fn export_type_label(export_type: ExportType) -> &'static str {
    match export_type {
        ExportType::Creature => "creature",
        ExportType::Item => "item",
        ExportType::Furniture => "furniture",
        ExportType::Landscape => "landscape",
        ExportType::ObjectMesh => "object mesh",
    }
}

/// Extracts the embedded image count from a GLB status message.
///
/// The status message format produced by `load_imported_glb_scene` is:
/// `"GLB: N mesh(es), M embedded image(s), K material(s)..."`.  This helper
/// finds the token immediately before the literal `" embedded image"` substring
/// and parses it as a [`u32`].
///
/// Returns `None` when the substring is absent or the preceding token is not a
/// valid integer.
fn parse_glb_embedded_image_count(status: &str) -> Option<u32> {
    let pos = status.find(" embedded image")?;
    let before = &status[..pos];
    before.split_whitespace().last()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{
        build_creature_definition, creature_category_from_str, describe_mesh_color_source,
        export_state_to_campaign, export_state_to_campaign_with_landscape_file,
        format_mtl_source_detail, format_mtl_source_summary, furniture_category_from_str,
        item_mesh_category_from_str, item_mesh_category_name, landscape_category_from_str,
        load_model_into_state, persist_custom_palette, preview_export_relative_path,
        show_obj_importer_tab, stage_imported_swatch_as_custom_draft,
        suggest_next_creature_id_from_dir, suggest_next_furniture_id_from_dir,
        suggest_next_item_mesh_id_from_dir, suggest_next_landscape_mesh_id_from_dir,
        ObjImportError, ObjImporterExportError,
    };
    use crate::creature_id_manager::CreatureCategory;
    use crate::logging::Logger;
    use crate::mesh_glb_io::TextureKind;
    use crate::obj_importer::{
        ExportType, GlbExportMode, ImportSourceFormat, ImportedMaterialSwatch,
        ImportedMeshColorSource, ImportedMtlSourceKind, ImportedTexturePayload, ImporterMode,
        ObjImporterState,
    };
    use antares::domain::items::{Item, ItemType};
    use antares::domain::types::{LANDSCAPE_ID_MIN, LANDSCAPE_MESH_ID_MIN};
    use antares::domain::visual::item_mesh::ItemMeshCategory;
    use antares::domain::visual::{
        AlphaMode, CreatureDefinition, CreatureReference, MaterialDefinition,
    };
    use antares::domain::world::furniture::FurnitureDefinition;
    use antares::domain::world::landscape::{
        LandscapeCategory, LandscapeDefinition, LandscapeFlags,
    };
    use antares::domain::world::object_mesh::ObjectMeshRegistryFile;
    use antares::domain::world::FurnitureCategory;
    use eframe::egui;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::tempdir;

    fn fixture_path(relative_path: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(relative_path)
    }

    fn triangle_mesh_state() -> ObjImporterState {
        let mut state = ObjImporterState::new();
        state.creature_id = 4123;
        state.creature_name = "Test Import".to_string();
        state.load_mesh_definitions(
            None,
            vec![antares::domain::visual::MeshDefinition {
                name: Some("body".to_string()),
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                normals: None,
                uvs: None,
                color: [1.0, 1.0, 1.0, 1.0],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: None,
            }],
        );
        state
    }

    #[test]
    fn test_importer_state_loads_skeleton_fixture_into_loaded_mode() {
        let path = fixture_path("data/test_fixtures/skeleton.obj");
        let mut state = ObjImporterState::new();

        assert_eq!(state.mode, ImporterMode::Idle);
        state.load_obj_file(&path).unwrap();

        assert_eq!(state.mode, ImporterMode::Loaded);
        assert!(!state.meshes.is_empty());
    }

    #[test]
    fn test_build_creature_definition_uses_updated_mesh_colors() {
        let mut state = triangle_mesh_state();
        state.meshes[0].set_color([0.25, 0.5, 0.75, 1.0]);

        let creature = build_creature_definition(&state).unwrap();

        assert_eq!(creature.meshes[0].color, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(creature.mesh_transforms.len(), creature.meshes.len());
    }

    #[test]
    fn test_build_creature_definition_updates_material_base_color_from_importer_state() {
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.material = Some(MaterialDefinition {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.2,
            roughness: 0.7,
            emissive: None,
            alpha_mode: AlphaMode::Opaque,
            ..Default::default()
        });
        state.meshes[0].set_color([0.25, 0.5, 0.75, 0.5]);

        let creature = build_creature_definition(&state).unwrap();
        let material = creature.meshes[0].material.as_ref().unwrap();

        assert_eq!(material.base_color, [0.25, 0.5, 0.75, 0.5]);
        assert_eq!(material.alpha_mode, AlphaMode::Blend);
    }

    #[test]
    fn test_export_creature_writes_valid_ron_and_registry_entry() {
        let temp_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.meshes[0].name = "body_piece".to_string();
        state.meshes[0].mesh_def.name = Some("body_piece".to_string());
        state.meshes[0].set_color([0.9, 0.2, 0.3, 1.0]);

        let outcome = export_state_to_campaign(&state, Some(temp_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        assert_eq!(
            outcome.absolute_path,
            temp_dir.path().join("assets/creatures/test_import.ron")
        );
        assert_eq!(round_trip.name, "Test Import");
        assert_eq!(round_trip.meshes.len(), 1);
        assert_eq!(round_trip.meshes[0].name.as_deref(), Some("body_piece"));
        assert_eq!(round_trip.meshes[0].color, [0.9, 0.2, 0.3, 1.0]);
        assert!(temp_dir.path().join("data/creatures.ron").exists());
    }

    #[test]
    fn test_export_item_writes_ron_to_items_directory() {
        let temp_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Item;
        state.creature_name = "Bronze Dagger".to_string();

        let outcome = export_state_to_campaign(&state, Some(temp_dir.path())).unwrap();

        assert_eq!(
            outcome.absolute_path,
            temp_dir.path().join("assets/items/bronze_dagger.ron")
        );
        assert!(outcome.absolute_path.exists());
    }

    #[test]
    fn test_export_item_updates_item_mesh_registry() {
        let temp_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Item;
        state.creature_id = 9007;
        state.creature_name = "Bronze Dagger".to_string();
        state.category = "Dagger".to_string();

        let outcome = export_state_to_campaign(&state, Some(temp_dir.path())).unwrap();
        let registry_path = temp_dir.path().join("data/item_mesh_registry.ron");
        let registry =
            ron::from_str::<Vec<CreatureReference>>(&fs::read_to_string(registry_path).unwrap())
                .unwrap();

        assert_eq!(registry.len(), 1);
        assert_eq!(registry[0].id, 9007);
        assert_eq!(registry[0].name, "Bronze Dagger");
        assert_eq!(
            registry[0].filepath,
            "assets/items/dagger/bronze_dagger.ron"
        );
        assert_eq!(
            outcome.absolute_path,
            temp_dir.path().join(&registry[0].filepath)
        );
    }

    #[test]
    fn test_export_creature_copies_imported_texture_maps_and_updates_paths() {
        let campaign_dir = tempdir().unwrap();
        let source_dir = tempdir().unwrap();
        let body_texture = source_dir.path().join("Body Texture.PNG");
        let wing_texture = source_dir.path().join("wing-diffuse.jpg");
        fs::write(&body_texture, b"body texture").unwrap();
        fs::write(&wing_texture, b"wing texture").unwrap();

        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("textures/body.png".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "Body Texture.PNG".to_string(),
                file_name_hint: "Body Texture.PNG".to_string(),
                bytes: None,
                source_path: Some(body_texture.clone()),
                mime_type: None,
            },
        )];
        let mut second_mesh = state.meshes[0].clone();
        second_mesh.name = "wing".to_string();
        second_mesh.mesh_def.name = Some("wing".to_string());
        second_mesh.mesh_def.texture_path = Some("textures/wing.jpg".to_string());
        second_mesh.texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "wing-diffuse.jpg".to_string(),
                file_name_hint: "wing-diffuse.jpg".to_string(),
                bytes: None,
                source_path: Some(wing_texture.clone()),
                mime_type: None,
            },
        )];
        state.meshes.push(second_mesh);

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let body_path = round_trip.meshes[0].texture_path.as_ref().unwrap();
        let wing_path = round_trip.meshes[1].texture_path.as_ref().unwrap();
        assert!(body_path.starts_with("assets/textures/imported/test_import/"));
        assert!(wing_path.starts_with("assets/textures/imported/test_import/"));
        assert_ne!(body_path, wing_path);
        assert!(campaign_dir.path().join(body_path).exists());
        assert!(campaign_dir.path().join(wing_path).exists());
    }

    #[test]
    fn test_export_creature_errors_when_imported_texture_is_missing() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("textures/missing.png".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "missing.png".to_string(),
                file_name_hint: "missing.png".to_string(),
                bytes: None,
                source_path: Some(campaign_dir.path().join("missing.png")),
                mime_type: None,
            },
        )];

        let error = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap_err();
        assert!(matches!(
            error,
            ObjImporterExportError::MissingTexture { .. }
        ));
    }

    #[test]
    fn test_preview_export_relative_path_uses_expected_directories() {
        assert_eq!(
            preview_export_relative_path(ExportType::Creature, "Stone Golem", 44, ""),
            "assets/creatures/stone_golem.ron"
        );
        assert_eq!(
            preview_export_relative_path(ExportType::Item, "", 9, ""),
            "assets/items/item_9.ron"
        );
        assert_eq!(
            preview_export_relative_path(ExportType::Item, "Sword", 9, "Weapons"),
            "assets/items/weapons/sword.ron"
        );
        assert_eq!(
            preview_export_relative_path(ExportType::Furniture, "Oak Table", 10001, "Tables"),
            "assets/furniture/tables/oak_table.ron"
        );
        assert_eq!(
            preview_export_relative_path(
                ExportType::Landscape,
                "Oak Tree",
                LANDSCAPE_MESH_ID_MIN,
                "Tree"
            ),
            "assets/meshes/landscape/tree/oak_tree.ron"
        );
        assert_eq!(
            preview_export_relative_path(ExportType::Landscape, "", LANDSCAPE_MESH_ID_MIN, ""),
            format!("assets/meshes/landscape/landscape_{LANDSCAPE_MESH_ID_MIN}.ron")
        );
    }

    #[test]
    fn test_format_mtl_source_summary_reports_manual_override() {
        let mut state = ObjImporterState::new();
        state.manual_mtl_path = Some(PathBuf::from("materials/hero_override.mtl"));
        state.active_mtl_source = ImportedMtlSourceKind::ManualOverride;

        assert_eq!(
            format_mtl_source_summary(&state),
            "Manual override: materials/hero_override.mtl"
        );
    }

    #[test]
    fn test_format_mtl_source_detail_reports_declared_but_missing_libraries() {
        let mut state = ObjImporterState::new();
        state.source_path = Some(PathBuf::from("models/hero.obj"));
        state.declared_mtl_libraries = vec!["hero.mtl".to_string(), "shared.mtl".to_string()];

        assert_eq!(
            format_mtl_source_detail(&state).as_deref(),
            Some("Declared by OBJ: hero.mtl, shared.mtl")
        );
    }

    #[test]
    fn test_describe_mesh_color_source_covers_phase_six_messages() {
        let mut state = triangle_mesh_state();
        state.meshes[0].color_source = ImportedMeshColorSource::ImportedMaterial;
        assert!(describe_mesh_color_source(&state.meshes[0]).contains("MTL diffuse color"));

        state.meshes[0].color_source = ImportedMeshColorSource::AutoAssigned;
        assert!(describe_mesh_color_source(&state.meshes[0]).contains("mesh-name fallback"));

        state.meshes[0].color_source = ImportedMeshColorSource::TextureNeutral;
        assert!(describe_mesh_color_source(&state.meshes[0]).contains("neutral tint"));

        state.meshes[0].color_source = ImportedMeshColorSource::ManualOverride;
        assert!(describe_mesh_color_source(&state.meshes[0]).contains("manual importer override"));
    }

    #[test]
    fn test_stage_imported_swatch_as_custom_draft_copies_label_and_color() {
        let mut state = triangle_mesh_state();
        let swatch = ImportedMaterialSwatch {
            label: "HeroSkin".to_string(),
            color: [0.7, 0.6, 0.5, 1.0],
            texture_path: Some("textures/hero.png".to_string()),
            texture_source_path: None,
        };

        stage_imported_swatch_as_custom_draft(&mut state, &swatch);

        assert_eq!(state.new_custom_color_label, "HeroSkin");
        assert_eq!(state.new_custom_color, [0.7, 0.6, 0.5, 1.0]);
    }

    #[test]
    fn test_persist_custom_palette_writes_importer_palette_file() {
        let temp_dir = tempdir().unwrap();
        let campaign_dir = temp_dir.path().to_path_buf();
        let mut state = triangle_mesh_state();
        let mut logger = Logger::default();
        state.add_custom_color("HeroSkin", [0.7, 0.6, 0.5, 1.0]);

        assert!(persist_custom_palette(
            &mut state,
            Some(&campaign_dir),
            &mut logger,
        ));

        let palette_path = campaign_dir.join("config/importer_palette.ron");
        assert!(palette_path.exists());
        let saved = fs::read_to_string(palette_path).unwrap();
        assert!(saved.contains("HeroSkin"));
    }

    #[test]
    fn test_show_obj_importer_tab_renders_phase_six_sections_without_panicking() {
        let mut state = triangle_mesh_state();
        state.active_mtl_source = ImportedMtlSourceKind::AutoDetected;
        state.resolved_mtl_paths = vec![PathBuf::from("models/hero.mtl")];
        state.imported_material_palette = vec![ImportedMaterialSwatch {
            label: "HeroSkin".to_string(),
            color: [0.7, 0.6, 0.5, 1.0],
            texture_path: Some("textures/hero.png".to_string()),
            texture_source_path: None,
        }];
        state.meshes[0].color_source = ImportedMeshColorSource::ImportedMaterial;
        let ctx = egui::Context::default();
        let mut logger = Logger::default();

        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let signal =
                    show_obj_importer_tab(ui, &mut state, None, "data/landscape.ron", &mut logger);
                assert!(signal.is_none());
            });
        });

        assert_eq!(state.mode, ImporterMode::Loaded);
    }

    #[test]
    fn test_show_obj_importer_tab_renders_error_status_in_red() {
        let mut state = ObjImporterState::new();
        state.status_message = "Error: could not load file.".to_string();
        state.is_error = true;
        let ctx = egui::Context::default();
        let mut logger = Logger::default();

        // Verify that rendering does not panic when is_error is true.
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let signal =
                    show_obj_importer_tab(ui, &mut state, None, "data/landscape.ron", &mut logger);
                assert!(signal.is_none());
            });
        });

        // is_error and status_message should be unchanged by rendering.
        assert!(state.is_error, "is_error should remain true after render");
        assert!(!state.status_message.is_empty());
    }

    #[test]
    fn test_render_idle_mode_sets_is_error_on_unknown_format() {
        use std::io::Write;
        let temp_dir = tempfile::tempdir().unwrap();
        let fake_file = temp_dir.path().join("model.xyz");
        std::fs::File::create(&fake_file)
            .unwrap()
            .write_all(b"fake")
            .unwrap();

        let mut state = ObjImporterState::new();
        state.source_path = Some(fake_file.clone());

        // load_model_into_state should return an error for .xyz
        let result = load_model_into_state(&mut state, &fake_file);
        assert!(result.is_err(), "should error for unknown format");

        // The caller (render_idle_mode) sets is_error; simulate that here.
        state.status_message = result.unwrap_err().to_string();
        state.is_error = true;

        assert!(state.is_error, "is_error should be true after load failure");
        assert!(
            !state.status_message.is_empty(),
            "status_message should be set"
        );
    }

    // ─── GLB builder helpers (local copies for UI-layer tests) ──────────────

    /// Build a minimal valid GLB binary from a JSON chunk and optional binary chunk.
    fn build_test_glb(json: &str, bin: Option<&[u8]>) -> Vec<u8> {
        let mut json_bytes = json.as_bytes().to_vec();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let bin_chunk_total = bin.map_or(0usize, |b| {
            let padded = (b.len() + 3) & !3;
            8 + padded
        });
        let total_len = 12 + 8 + json_bytes.len() + bin_chunk_total;
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(&0x46546C67u32.to_le_bytes()); // magic "glTF"
        out.extend_from_slice(&2u32.to_le_bytes()); // version
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes()); // "JSON"
        out.extend_from_slice(&json_bytes);
        if let Some(bin_data) = bin {
            let padded = (bin_data.len() + 3) & !3;
            out.extend_from_slice(&(padded as u32).to_le_bytes());
            out.extend_from_slice(&0x004E4942u32.to_le_bytes()); // "BIN\0"
            out.extend_from_slice(bin_data);
            let pad = padded - bin_data.len();
            out.resize(out.len() + pad, 0x00);
        }
        out
    }

    /// A minimal GLB with one triangle mesh and no texture.
    fn build_minimal_triangle_glb() -> Vec<u8> {
        let mut bin = Vec::new();
        for pos in [[-1.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for f in pos {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        for idx in [0u16, 1, 2] {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        build_test_glb(
            r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"name":"TestMesh","primitives":[{"attributes":{"POSITION":0},"indices":1,"mode":4}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1,0,0],"max":[1,1,0]},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],"buffers":[{"byteLength":42}]}"#,
            Some(&bin),
        )
    }

    /// A minimal GLB whose POSITION accessor min Y is negative (model is half underground).
    fn build_sunken_triangle_glb() -> Vec<u8> {
        let mut bin = Vec::new();
        // Positions: Y ranges from -0.5 to 0.5 (model straddles Y=0)
        for pos in [[-1.0f32, -0.5, 0.0], [1.0, -0.5, 0.0], [0.0, 0.5, 0.0]] {
            for f in pos {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        for idx in [0u16, 1, 2] {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        build_test_glb(
            r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"name":"Sunken","primitives":[{"attributes":{"POSITION":0},"indices":1,"mode":4}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1.0,-0.5,0.0],"max":[1.0,0.5,0.0]},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],"buffers":[{"byteLength":42}]}"#,
            Some(&bin),
        )
    }

    // ─── Phase 3 tests ────────────────────────────────────────────────────────

    /// OBJ path dispatches to the OBJ loader and leaves `source_format == Obj`.
    #[test]
    fn test_load_model_into_state_dispatches_obj() {
        let path = fixture_path("data/test_fixtures/skeleton.obj");
        let mut state = ObjImporterState::new();

        let result = load_model_into_state(&mut state, &path);

        assert!(result.is_ok(), "Expected Ok, got {result:?}");
        assert_eq!(state.source_format, ImportSourceFormat::Obj);
        assert_eq!(state.mode, ImporterMode::Loaded);
    }

    /// GLB path dispatches to the GLB loader and leaves `source_format == Glb`.
    #[test]
    fn test_load_model_into_state_dispatches_glb() {
        let temp_dir = tempdir().unwrap();
        let glb_path = temp_dir.path().join("model.glb");
        fs::write(&glb_path, build_minimal_triangle_glb()).unwrap();
        let mut state = ObjImporterState::new();

        let result = load_model_into_state(&mut state, &glb_path);

        assert!(result.is_ok(), "Expected Ok, got {result:?}");
        assert_eq!(state.source_format, ImportSourceFormat::Glb);
        assert_eq!(state.mode, ImporterMode::Loaded);
    }

    /// An unrecognised extension returns `ObjImportError::UnknownFormat`.
    #[test]
    fn test_load_model_into_state_rejects_unknown_extension() {
        let mut state = ObjImporterState::new();
        let path = PathBuf::from("model.fbx");

        let result = load_model_into_state(&mut state, &path);

        assert!(
            matches!(result, Err(ObjImportError::UnknownFormat { ref extension }) if extension == "fbx"),
            "Expected UnknownFormat{{extension: fbx}}, got {result:?}"
        );
    }

    // ─── Phase 4 tests: Embedded Texture Export ───────────────────────────────

    /// Returns a minimal `ImportedTexturePayload` with embedded PNG bytes.
    fn glb_embedded_payload(file_name_hint: &str, bytes: Vec<u8>) -> ImportedTexturePayload {
        ImportedTexturePayload {
            source_label: "albedo".to_string(),
            file_name_hint: file_name_hint.to_string(),
            bytes: Some(bytes),
            source_path: None,
            mime_type: Some("image/png".to_string()),
        }
    }

    /// After exporting a GLB creature, the embedded texture bytes are written to
    /// `assets/textures/imported/<asset>/<hint>` with the expected content.
    #[test]
    fn test_export_glb_embedded_texture_writes_campaign_texture_file() {
        let campaign_dir = tempdir().unwrap();
        let texture_bytes = b"PNG_FAKE_BYTES_FOR_TEST".to_vec();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("texture_0.png", texture_bytes.clone()),
        )];

        let _outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();

        let expected = campaign_dir
            .path()
            .join("assets/textures/imported/test_import/texture_0.png");
        assert!(expected.exists(), "Texture file should have been written");
        assert_eq!(
            fs::read(&expected).unwrap(),
            texture_bytes,
            "Texture file content must match the embedded bytes"
        );
    }

    /// The RON creature file must reference the campaign-relative texture path
    /// produced during export, not the placeholder embedded in the GLB.
    #[test]
    fn test_export_glb_rewrites_mesh_texture_path_to_campaign_relative() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("texture_0.png", b"fake_png_data".to_vec()),
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let texture_path = round_trip.meshes[0].texture_path.as_ref().unwrap();
        assert_eq!(
            texture_path,
            "assets/textures/imported/test_import/texture_0.png"
        );
    }

    /// Two meshes with distinct embedded payloads must produce two distinct
    /// texture files under the same asset directory.
    #[test]
    fn test_export_glb_multiple_embedded_textures_get_distinct_paths() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("texture_0.png", b"body_bytes".to_vec()),
        )];

        let mut wing = state.meshes[0].clone();
        wing.name = "wing".to_string();
        wing.mesh_def.name = Some("wing".to_string());
        wing.mesh_def.texture_path = Some("__glb_embedded_1".to_string());
        wing.texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("texture_1.png", b"wing_bytes".to_vec()),
        )];
        state.meshes.push(wing);

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let path0 = round_trip.meshes[0].texture_path.as_ref().unwrap();
        let path1 = round_trip.meshes[1].texture_path.as_ref().unwrap();
        assert_ne!(
            path0, path1,
            "Distinct payloads must produce distinct texture paths"
        );
        assert!(
            campaign_dir.path().join(path0).exists(),
            "First texture file must exist"
        );
        assert!(
            campaign_dir.path().join(path1).exists(),
            "Second texture file must exist"
        );
    }

    /// Two meshes whose embedded byte payloads are **identical** must both
    /// reference the same destination file; only one file should be written.
    #[test]
    fn test_export_glb_deduplicates_identical_texture_payload() {
        let campaign_dir = tempdir().unwrap();
        let shared_bytes = b"shared_texture_data".to_vec();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("texture_0.png", shared_bytes.clone()),
        )];

        let mut second = state.meshes[0].clone();
        second.name = "detail".to_string();
        second.mesh_def.name = Some("detail".to_string());
        second.mesh_def.texture_path = Some("__glb_embedded_1".to_string());
        second.texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("texture_0.png", shared_bytes),
        )];
        state.meshes.push(second);

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let path0 = round_trip.meshes[0].texture_path.as_ref().unwrap();
        let path1 = round_trip.meshes[1].texture_path.as_ref().unwrap();
        assert_eq!(
            path0, path1,
            "Identical payloads must deduplicate to the same path"
        );

        let texture_dir = campaign_dir
            .path()
            .join("assets/textures/imported/test_import");
        let file_count = fs::read_dir(&texture_dir).map(|d| d.count()).unwrap_or(0);
        assert_eq!(
            file_count, 1,
            "Only one texture file should be written for identical payloads"
        );
    }

    /// When a mesh declares a texture path but the payload has neither embedded
    /// bytes nor a valid filesystem path, export must fail with `MissingTexture`
    /// **before** any RON file is created.
    #[test]
    fn test_export_glb_missing_texture_payload_fails_before_ron_write() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "missing".to_string(),
                file_name_hint: "texture_0.png".to_string(),
                bytes: None,       // No embedded bytes
                source_path: None, // No filesystem path
                mime_type: Some("image/png".to_string()),
            },
        )];

        let error = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap_err();

        assert!(
            matches!(error, ObjImporterExportError::MissingTexture { .. }),
            "Expected MissingTexture, got {error:?}"
        );
        let ron_path = campaign_dir.path().join("assets/creatures/test_import.ron");
        assert!(
            !ron_path.exists(),
            "RON file must not be created when texture resolution fails"
        );
    }

    #[test]
    fn test_export_glb_unknown_mime_writes_bin_and_warns() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "Mystery Texture".to_string(),
                file_name_hint: "mystery_texture.bin".to_string(),
                bytes: Some(b"unknown_mime_texture".to_vec()),
                source_path: None,
                mime_type: Some("image/webp".to_string()),
            },
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();
        let texture_path = round_trip.meshes[0].texture_path.as_ref().unwrap();

        assert!(
            texture_path.ends_with("mystery_texture.bin"),
            "unknown MIME textures must export with .bin, got: {texture_path}"
        );
        assert!(campaign_dir.path().join(texture_path).exists());
        assert!(
            outcome.status_message.contains("unknown MIME type")
                && outcome.status_message.contains(".bin"),
            "unknown MIME export should warn in status_message, got: {}",
            outcome.status_message
        );
    }

    #[test]
    fn test_missing_texture_display_message_matches_spec() {
        let error = ObjImporterExportError::MissingTexture {
            mesh_name: "body".to_string(),
        };

        assert_eq!(
            error.to_string(),
            "Texture for mesh 'body' could not be resolved."
        );
    }

    #[test]
    fn test_no_meshes_loaded_display_message_mentions_model() {
        let campaign_dir = tempdir().unwrap();
        let mut state = ObjImporterState::new();
        state.creature_name = "Empty Export".to_string();

        let error = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap_err();

        assert_eq!(error.to_string(), "Load a model file before exporting");
    }

    /// OBJ-style texture export (filesystem `source_path`, no embedded bytes)
    /// must continue to work after the Phase 4 refactor.
    #[test]
    fn test_export_obj_texture_copy_still_passes() {
        let campaign_dir = tempdir().unwrap();
        let source_dir = tempdir().unwrap();
        let body_texture = source_dir.path().join("body.png");
        fs::write(&body_texture, b"obj_body_texture").unwrap();

        let mut state = triangle_mesh_state();
        state.meshes[0].mesh_def.texture_path = Some("textures/body.png".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "body.png".to_string(),
                file_name_hint: "body.png".to_string(),
                bytes: None,                             // OBJ: no embedded bytes
                source_path: Some(body_texture.clone()), // OBJ: resolved filesystem path
                mime_type: None,
            },
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let texture_path = round_trip.meshes[0].texture_path.as_ref().unwrap();
        assert!(
            texture_path.starts_with("assets/textures/imported/test_import/"),
            "Expected campaign-relative prefix, got: {texture_path}"
        );
        assert!(
            campaign_dir.path().join(texture_path).exists(),
            "Exported texture file must exist"
        );
        assert_eq!(
            fs::read(campaign_dir.path().join(texture_path)).unwrap(),
            b"obj_body_texture",
            "Copied texture content must match the source file"
        );
    }

    // ── Phase 5 tests: Runtime and Domain Compatibility ─────────────────────

    /// A `CreatureDefinition` whose `texture_path` follows the GLB-import
    /// campaign-relative convention (`assets/textures/imported/<name>/<file>`)
    /// must survive a full RON serialization/deserialization round-trip without
    /// any path corruption (back-slash conversion, extra escaping, etc.).
    #[test]
    fn test_glb_exported_texture_path_round_trips_through_ron() {
        let original_path = "assets/textures/imported/dragon/dragon_albedo.png";

        // Pre-create the texture so resolve_imported_texture_source recognises
        // it as AlreadyCampaignRelative and leaves mesh_def.texture_path intact.
        let campaign_dir = tempdir().unwrap();
        let texture_file = campaign_dir.path().join(original_path);
        fs::create_dir_all(texture_file.parent().unwrap()).unwrap();
        fs::write(&texture_file, b"dummy").unwrap();

        let mut state = triangle_mesh_state();
        state.creature_name = "Dragon".to_string();
        state.meshes[0].mesh_def.texture_path = Some(original_path.to_string());
        state.meshes[0].texture_payloads = Vec::new(); // already campaign-relative, no copy needed

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        assert_eq!(
            round_trip.meshes[0].texture_path.as_deref(),
            Some(original_path),
            "texture_path must survive RON round-trip without path corruption"
        );
    }

    /// Exporting with `ExportType::Item` must preserve `texture_path` in the
    /// written RON so the runtime can locate the texture asset.
    #[test]
    fn test_glb_item_export_preserves_texture_path() {
        let campaign_dir = tempdir().unwrap();
        let texture_bytes = b"fake_sword_texture".to_vec();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Item;
        state.creature_name = "Magic Sword".to_string();
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("sword_albedo.png", texture_bytes),
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let texture_path = round_trip.meshes[0]
            .texture_path
            .as_ref()
            .expect("Item export must preserve texture_path in RON");
        assert!(
            texture_path.starts_with("assets/textures/imported/magic_sword/"),
            "Item texture_path must be campaign-relative under \
             assets/textures/imported/, got: {texture_path}"
        );
        assert!(
            campaign_dir.path().join(texture_path).exists(),
            "Item texture file must exist at the exported campaign-relative path"
        );
    }

    /// Exporting with `ExportType::Furniture` must preserve `texture_path` in
    /// the written RON so the runtime can locate the texture asset.
    #[test]
    fn test_importer_large_mesh_list_renders_bounded_rows() {
        // Build a state with 200 meshes. The show_rows virtualization should
        // handle this without panicking and without rendering all 200 rows.
        let mut state = ObjImporterState {
            mode: crate::obj_importer::ImporterMode::Loaded,
            ..Default::default()
        };

        for i in 0..200_usize {
            use antares::domain::visual::MeshDefinition;
            let mesh_def = MeshDefinition {
                name: Some(format!("mesh_{}", i)),
                vertices: vec![[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                normals: None,
                uvs: None,
                color: [1.0, 1.0, 1.0, 1.0],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: None,
            };
            state
                .meshes
                .push(crate::obj_importer::ImportedMesh::from_mesh_definition(
                    mesh_def,
                ));
        }

        // Render the loaded mode in a small fixed-height egui context.
        // The test passes as long as show_rows does not panic on large lists.
        let ctx = egui::Context::default();
        let mut logger = crate::logging::Logger::default();
        let did_not_panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    crate::obj_importer_ui::show_obj_importer_tab(
                        ui,
                        &mut state,
                        None,
                        "data/landscape.ron",
                        &mut logger,
                    );
                });
            });
        }));
        assert!(
            did_not_panic.is_ok(),
            "show_rows must handle 200-mesh importer state without panicking"
        );
    }

    #[test]
    fn test_export_furniture_updates_registry_and_furniture_file() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Furniture;
        state.creature_name = "Oak Table".to_string();
        state.category = "Utility".to_string();
        state.furniture_id = 10042;

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();

        let mesh_registry = ron::from_str::<Vec<CreatureReference>>(
            &fs::read_to_string(campaign_dir.path().join("data/furniture_mesh_registry.ron"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(mesh_registry.len(), 1);
        assert_eq!(mesh_registry[0].id, 10042);
        assert_eq!(
            mesh_registry[0].filepath,
            "assets/furniture/utility/oak_table.ron"
        );
        assert_eq!(
            outcome.absolute_path,
            campaign_dir.path().join(&mesh_registry[0].filepath)
        );

        let furniture_defs = ron::from_str::<Vec<FurnitureDefinition>>(
            &fs::read_to_string(campaign_dir.path().join("data/furniture.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(furniture_defs.len(), 1);
        assert_eq!(furniture_defs[0].id, 1);
        assert_eq!(furniture_defs[0].name, "Oak Table");
        assert_eq!(furniture_defs[0].category, FurnitureCategory::Utility);
        assert_eq!(furniture_defs[0].mesh_id, Some(10042));
    }

    #[test]
    fn test_export_furniture_upserts_existing_definition_by_mesh_id() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let existing = FurnitureDefinition {
            id: 12,
            name: "Old Table".to_string(),
            category: FurnitureCategory::Seating,
            base_type: antares::domain::world::FurnitureType::Chair,
            material: antares::domain::world::FurnitureMaterial::Wood,
            scale: 1.0,
            color_tint: None,
            flags: antares::domain::world::FurnitureFlags::default(),
            icon: None,
            tags: vec![],
            mesh_id: Some(10042),
            description: None,
        };
        fs::write(
            campaign_dir.path().join("data/furniture.ron"),
            ron::ser::to_string_pretty(&vec![existing], ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Furniture;
        state.creature_name = "Updated Table".to_string();
        state.category = "Decoration".to_string();
        state.furniture_id = 10042;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let furniture_defs = ron::from_str::<Vec<FurnitureDefinition>>(
            &fs::read_to_string(campaign_dir.path().join("data/furniture.ron")).unwrap(),
        )
        .unwrap();

        assert_eq!(furniture_defs.len(), 1);
        assert_eq!(furniture_defs[0].id, 12);
        assert_eq!(furniture_defs[0].name, "Updated Table");
        assert_eq!(furniture_defs[0].category, FurnitureCategory::Decoration);
        assert_eq!(furniture_defs[0].mesh_id, Some(10042));
    }

    /// Regression test: exporting a brand-new item mesh (no existing
    /// `items.ron` entry references its mesh ID yet) must create a new
    /// `data/items.ron` entry, exactly like Furniture and Landscape already
    /// do. Previously the Item export path only wrote the mesh RON file and
    /// the mesh registry entry, leaving the mesh unreferenced by any
    /// playable item.
    #[test]
    fn test_export_item_creates_new_items_ron_entry_when_none_exists() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Item;
        state.creature_name = "Blazing Short Sword".to_string();
        state.category = "Sword".to_string();
        state.creature_id = 9042;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();

        let mesh_registry = ron::from_str::<Vec<CreatureReference>>(
            &fs::read_to_string(campaign_dir.path().join("data/item_mesh_registry.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(mesh_registry.len(), 1);
        assert_eq!(mesh_registry[0].id, 9042);

        let items = ron::from_str::<Vec<Item>>(
            &fs::read_to_string(campaign_dir.path().join("data/items.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Blazing Short Sword");
        assert_eq!(items[0].mesh_id, Some(9042));
        assert!(matches!(items[0].item_type, ItemType::Weapon(_)));
    }

    /// A second import of a mesh whose ID already has an `items.ron` entry
    /// (matched via `mesh_id`) must update that entry in place rather than
    /// creating a duplicate, mirroring furniture/landscape upsert semantics.
    #[test]
    fn test_export_item_upserts_existing_item_by_mesh_id() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let mut existing = crate::items_editor::ItemsEditorState::default_item();
        existing.id = 5;
        existing.name = "Old Short Sword".to_string();
        existing.mesh_id = Some(9042);
        fs::write(
            campaign_dir.path().join("data/items.ron"),
            ron::ser::to_string_pretty(&vec![existing], ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Item;
        state.creature_name = "Blazing Short Sword".to_string();
        state.category = "Sword".to_string();
        state.creature_id = 9042;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();

        let items = ron::from_str::<Vec<Item>>(
            &fs::read_to_string(campaign_dir.path().join("data/items.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, 5, "existing item ID must be preserved");
        assert_eq!(items[0].name, "Blazing Short Sword");
        assert_eq!(items[0].mesh_id, Some(9042));
    }

    /// A different mesh (distinct `creature.id`) must create a second,
    /// independent `items.ron` entry rather than colliding with an existing
    /// item that already exists under the same name (e.g. importing "Short
    /// Sword" after "Blazing Short Sword" already exists).
    #[test]
    fn test_export_item_creates_separate_entries_for_distinct_mesh_ids() {
        let campaign_dir = tempdir().unwrap();

        let mut first = triangle_mesh_state();
        first.export_type = ExportType::Item;
        first.creature_name = "Short Sword".to_string();
        first.category = "Sword".to_string();
        first.creature_id = 9001;
        export_state_to_campaign(&first, Some(campaign_dir.path())).unwrap();

        let mut second = triangle_mesh_state();
        second.export_type = ExportType::Item;
        second.creature_name = "Blazing Short Sword".to_string();
        second.category = "Sword".to_string();
        second.creature_id = 9002;
        export_state_to_campaign(&second, Some(campaign_dir.path())).unwrap();

        let items = ron::from_str::<Vec<Item>>(
            &fs::read_to_string(campaign_dir.path().join("data/items.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert!(items
            .iter()
            .any(|i| i.name == "Short Sword" && i.mesh_id == Some(9001)));
        assert!(items
            .iter()
            .any(|i| i.name == "Blazing Short Sword" && i.mesh_id == Some(9002)));
        assert_ne!(items[0].id, items[1].id);
    }

    /// Exhausting the `u8` item ID space must surface a clear error instead
    /// of silently wrapping/duplicating an ID.
    #[test]
    fn test_export_item_id_space_exhausted_returns_error() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let items: Vec<Item> = (1..=255u8)
            .map(|id| {
                let mut item = crate::items_editor::ItemsEditorState::default_item();
                item.id = id;
                item.mesh_id = Some(20000 + id as u32);
                item
            })
            .collect();
        fs::write(
            campaign_dir.path().join("data/items.ron"),
            ron::ser::to_string_pretty(&items, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Item;
        state.creature_name = "One Item Too Many".to_string();
        state.category = "Sword".to_string();
        state.creature_id = 30000;

        let result = export_state_to_campaign(&state, Some(campaign_dir.path()));
        assert!(matches!(
            result,
            Err(ObjImporterExportError::ItemIdSpaceExhausted)
        ));
    }

    #[test]
    fn test_suggest_next_landscape_mesh_id_uses_domain_min_without_registry() {
        let campaign_dir = tempdir().unwrap();

        assert_eq!(
            suggest_next_landscape_mesh_id_from_dir(Some(campaign_dir.path())),
            LANDSCAPE_MESH_ID_MIN
        );
    }

    #[test]
    fn test_suggest_next_landscape_mesh_id_skips_used_registry_ids() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN,
                name: "Oak".to_string(),
                filepath: "assets/meshes/landscape/tree/oak.ron".to_string(),
            },
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN + 1,
                name: "Pine".to_string(),
                filepath: "assets/meshes/landscape/tree/pine.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_landscape_mesh_id_from_dir(Some(campaign_dir.path())),
            LANDSCAPE_MESH_ID_MIN + 2
        );
    }

    #[test]
    fn test_suggest_next_landscape_mesh_id_fills_first_hole() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN,
                name: "Oak".to_string(),
                filepath: "assets/meshes/landscape/tree/oak.ron".to_string(),
            },
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN + 2,
                name: "Dead Tree".to_string(),
                filepath: "assets/meshes/landscape/tree/dead_tree.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_landscape_mesh_id_from_dir(Some(campaign_dir.path())),
            LANDSCAPE_MESH_ID_MIN + 1
        );
    }

    #[test]
    fn test_suggest_next_landscape_mesh_id_ignores_non_landscape_ids() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN - 1,
                name: "Furniture Range Entry".to_string(),
                filepath: "assets/meshes/furniture/table.ron".to_string(),
            },
            CreatureReference {
                id: 42,
                name: "Creature Range Entry".to_string(),
                filepath: "assets/creatures/monster.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_landscape_mesh_id_from_dir(Some(campaign_dir.path())),
            LANDSCAPE_MESH_ID_MIN
        );
    }

    #[test]
    fn test_suggest_next_furniture_id_uses_default_min_without_registry() {
        let campaign_dir = tempdir().unwrap();

        assert_eq!(
            suggest_next_furniture_id_from_dir(Some(campaign_dir.path())),
            10001
        );
    }

    #[test]
    fn test_suggest_next_furniture_id_skips_used_registry_ids() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: 10001,
                name: "Oak Table".to_string(),
                filepath: "assets/meshes/furniture/oak_table.ron".to_string(),
            },
            CreatureReference {
                id: 10002,
                name: "Pine Chair".to_string(),
                filepath: "assets/meshes/furniture/pine_chair.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/furniture_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_furniture_id_from_dir(Some(campaign_dir.path())),
            10003
        );
    }

    #[test]
    fn test_suggest_next_furniture_id_fills_first_hole() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: 10001,
                name: "Oak Table".to_string(),
                filepath: "assets/meshes/furniture/oak_table.ron".to_string(),
            },
            CreatureReference {
                id: 10003,
                name: "Old Chair".to_string(),
                filepath: "assets/meshes/furniture/old_chair.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/furniture_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_furniture_id_from_dir(Some(campaign_dir.path())),
            10002
        );
    }

    #[test]
    fn test_suggest_next_item_mesh_id_uses_default_min_without_registry() {
        let campaign_dir = tempdir().unwrap();

        assert_eq!(
            suggest_next_item_mesh_id_from_dir(Some(campaign_dir.path())),
            4000
        );
    }

    #[test]
    fn test_suggest_next_item_mesh_id_skips_used_registry_ids() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: 4000,
                name: "Short Sword".to_string(),
                filepath: "assets/meshes/items/short_sword.ron".to_string(),
            },
            CreatureReference {
                id: 4001,
                name: "Blazing Short Sword".to_string(),
                filepath: "assets/meshes/items/blazing_short_sword.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/item_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_item_mesh_id_from_dir(Some(campaign_dir.path())),
            4002
        );
    }

    #[test]
    fn test_suggest_next_item_mesh_id_fills_first_hole() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let registry = vec![
            CreatureReference {
                id: 4000,
                name: "Short Sword".to_string(),
                filepath: "assets/meshes/items/short_sword.ron".to_string(),
            },
            CreatureReference {
                id: 4002,
                name: "Long Sword".to_string(),
                filepath: "assets/meshes/items/long_sword.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/item_mesh_registry.ron"),
            ron::ser::to_string_pretty(&registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        assert_eq!(
            suggest_next_item_mesh_id_from_dir(Some(campaign_dir.path())),
            4001
        );
    }

    /// End-to-end regression test for the reported bug: exporting two
    /// distinct item meshes back-to-back, refreshing the suggested ID via
    /// [`suggest_next_item_mesh_id_from_dir`] between exports exactly like
    /// the app's `ObjImporterUiSignal::Item` handler does, must not
    /// overwrite the first mesh's registry entry or `items.ron` definition.
    #[test]
    fn test_sequential_item_exports_with_id_refresh_do_not_clobber_each_other() {
        let campaign_dir = tempdir().unwrap();

        let mut first = triangle_mesh_state();
        first.export_type = ExportType::Item;
        first.creature_name = "Short Sword".to_string();
        first.category = "Sword".to_string();
        first.creature_id = suggest_next_item_mesh_id_from_dir(Some(campaign_dir.path()));
        export_state_to_campaign(&first, Some(campaign_dir.path())).unwrap();

        // Simulate the app refreshing the suggested ID after the first
        // export completes, then the author importing a second mesh without
        // manually touching the ID field.
        let mut second = triangle_mesh_state();
        second.export_type = ExportType::Item;
        second.creature_name = "Blazing Short Sword".to_string();
        second.category = "Sword".to_string();
        second.creature_id = suggest_next_item_mesh_id_from_dir(Some(campaign_dir.path()));
        export_state_to_campaign(&second, Some(campaign_dir.path())).unwrap();

        assert_ne!(
            first.creature_id, second.creature_id,
            "the suggested ID must advance between sequential item exports"
        );

        let mesh_registry = ron::from_str::<Vec<CreatureReference>>(
            &fs::read_to_string(campaign_dir.path().join("data/item_mesh_registry.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            mesh_registry.len(),
            2,
            "both mesh registry entries must survive"
        );

        let items = ron::from_str::<Vec<Item>>(
            &fs::read_to_string(campaign_dir.path().join("data/items.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(items.len(), 2, "both items.ron definitions must survive");
        assert!(items.iter().any(|i| i.name == "Short Sword"));
        assert!(items.iter().any(|i| i.name == "Blazing Short Sword"));
    }

    #[test]
    fn test_export_landscape_rejects_mesh_id_below_landscape_min() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Invalid Tree".to_string();
        state.category = "Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN - 1;

        assert!(matches!(
            export_state_to_campaign(&state, Some(campaign_dir.path())),
            Err(ObjImporterExportError::InvalidLandscapeMeshId {
                id,
                min: LANDSCAPE_MESH_ID_MIN,
            }) if id == LANDSCAPE_MESH_ID_MIN - 1
        ));
        assert!(!campaign_dir
            .path()
            .join("data/landscape_mesh_registry.ron")
            .exists());
        assert!(!campaign_dir.path().join("data/landscape.ron").exists());
    }

    #[test]
    fn test_export_landscape_updates_registry_and_landscape_file() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Oak Tree".to_string();
        state.category = "Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 42;
        state.scale = 0.75;

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();

        let mesh_registry = ron::from_str::<Vec<CreatureReference>>(
            &fs::read_to_string(campaign_dir.path().join("data/landscape_mesh_registry.ron"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(mesh_registry.len(), 1);
        assert_eq!(mesh_registry[0].id, LANDSCAPE_MESH_ID_MIN + 42);
        assert_eq!(
            mesh_registry[0].filepath,
            "assets/meshes/landscape/tree/oak_tree.ron"
        );
        assert_eq!(
            outcome.absolute_path,
            campaign_dir.path().join(&mesh_registry[0].filepath)
        );

        let landscape_defs = ron::from_str::<Vec<LandscapeDefinition>>(
            &fs::read_to_string(campaign_dir.path().join("data/landscape.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(landscape_defs.len(), 1);
        assert_eq!(landscape_defs[0].id, LANDSCAPE_ID_MIN);
        assert_eq!(landscape_defs[0].name, "Oak Tree");
        assert_eq!(landscape_defs[0].category, LandscapeCategory::Tree);
        assert_eq!(landscape_defs[0].default_scale, 0.75);
        assert_eq!(landscape_defs[0].mesh_id, Some(LANDSCAPE_MESH_ID_MIN + 42));
        assert!(!landscape_defs[0].flags.blocking);
        assert_eq!(landscape_defs[0].tags, vec!["imported".to_string()]);

        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let mesh_asset = ron::from_str::<CreatureDefinition>(&exported).unwrap();
        assert_eq!(mesh_asset.id, LANDSCAPE_MESH_ID_MIN + 42);
        assert_eq!(mesh_asset.scale, 0.75);

        let mesh_db = antares::domain::world::landscape::LandscapeMeshDatabase::load_from_registry(
            &campaign_dir.path().join("data/landscape_mesh_registry.ron"),
            campaign_dir.path(),
        )
        .expect("exported landscape registry should load");
        assert!(mesh_db.has_mesh(LANDSCAPE_MESH_ID_MIN + 42));
    }

    #[test]
    fn test_export_landscape_upserts_existing_definition_by_mesh_id() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let existing = LandscapeDefinition {
            id: 12,
            name: "Old Oak".to_string(),
            category: LandscapeCategory::Shrub,
            default_scale: 1.0,
            color_tint: None,
            flags: LandscapeFlags::default(),
            icon: None,
            tags: vec![],
            mesh_id: Some(LANDSCAPE_MESH_ID_MIN + 42),
            description: None,
        };
        fs::write(
            campaign_dir.path().join("data/landscape.ron"),
            ron::ser::to_string_pretty(&vec![existing], ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Updated Oak".to_string();
        state.category = "Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 42;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let landscape_defs = ron::from_str::<Vec<LandscapeDefinition>>(
            &fs::read_to_string(campaign_dir.path().join("data/landscape.ron")).unwrap(),
        )
        .unwrap();

        assert_eq!(landscape_defs.len(), 1);
        assert_eq!(landscape_defs[0].id, 12);
        assert_eq!(landscape_defs[0].name, "Updated Oak");
        assert_eq!(landscape_defs[0].category, LandscapeCategory::Tree);
        assert_eq!(landscape_defs[0].mesh_id, Some(LANDSCAPE_MESH_ID_MIN + 42));
    }

    #[test]
    fn test_export_landscape_appends_new_definition_after_existing_definitions() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let existing = vec![
            LandscapeDefinition {
                id: LANDSCAPE_ID_MIN,
                name: "Existing Oak".to_string(),
                category: LandscapeCategory::Tree,
                default_scale: 1.0,
                color_tint: None,
                flags: LandscapeFlags::default(),
                icon: None,
                tags: vec!["existing".to_string()],
                mesh_id: Some(LANDSCAPE_MESH_ID_MIN),
                description: None,
            },
            LandscapeDefinition {
                id: LANDSCAPE_ID_MIN + 2,
                name: "Existing Rock".to_string(),
                category: LandscapeCategory::Rock,
                default_scale: 0.8,
                color_tint: None,
                flags: LandscapeFlags::default(),
                icon: None,
                tags: vec!["existing".to_string()],
                mesh_id: Some(LANDSCAPE_MESH_ID_MIN + 2),
                description: None,
            },
        ];
        fs::write(
            campaign_dir.path().join("data/landscape.ron"),
            ron::ser::to_string_pretty(&existing, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "New Brush".to_string();
        state.category = "Brush".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 42;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let landscape_defs = ron::from_str::<Vec<LandscapeDefinition>>(
            &fs::read_to_string(campaign_dir.path().join("data/landscape.ron")).unwrap(),
        )
        .unwrap();

        assert_eq!(landscape_defs.len(), 3);
        assert_eq!(landscape_defs[0].id, LANDSCAPE_ID_MIN);
        assert_eq!(landscape_defs[1].id, LANDSCAPE_ID_MIN + 2);
        assert_eq!(landscape_defs[2].id, LANDSCAPE_ID_MIN + 3);
        assert_eq!(landscape_defs[2].name, "New Brush");
        assert_eq!(landscape_defs[2].category, LandscapeCategory::Brush);
        assert_eq!(landscape_defs[2].mesh_id, Some(LANDSCAPE_MESH_ID_MIN + 42));
    }

    #[test]
    fn test_export_landscape_upserts_existing_mesh_registry_entry_by_id() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let existing_registry = vec![CreatureReference {
            id: LANDSCAPE_MESH_ID_MIN + 42,
            name: "Old Tree".to_string(),
            filepath: "assets/meshes/landscape/tree/old_tree.ron".to_string(),
        }];
        fs::write(
            campaign_dir.path().join("data/landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&existing_registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Updated Tree".to_string();
        state.category = "Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 42;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let registry = ron::from_str::<Vec<CreatureReference>>(
            &fs::read_to_string(campaign_dir.path().join("data/landscape_mesh_registry.ron"))
                .unwrap(),
        )
        .unwrap();

        assert_eq!(registry.len(), 1);
        assert_eq!(registry[0].id, LANDSCAPE_MESH_ID_MIN + 42);
        assert_eq!(registry[0].name, "Updated Tree");
        assert_eq!(
            registry[0].filepath,
            "assets/meshes/landscape/tree/updated_tree.ron"
        );
    }

    #[test]
    fn test_export_object_mesh_upserts_existing_registry_entry_by_key() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();

        // Seed the registry with two entries: one we'll re-export (keyed by
        // the exact creature name, since ObjectMesh registry keys are the
        // raw name, not a numeric ID), and one that must survive untouched.
        let mut existing_registry = ObjectMeshRegistryFile::default();
        existing_registry.upsert(0, "Old Chest", "assets/meshes/objects/old_chest_v1.ron");
        existing_registry.upsert(1, "Other Key", "assets/meshes/objects/other_key.ron");
        existing_registry
            .save(&campaign_dir.path().join("data/object_mesh_registry.ron"))
            .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::ObjectMesh;
        state.creature_name = "Old Chest".to_string();

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();

        let registry = ObjectMeshRegistryFile::load(
            &campaign_dir.path().join("data/object_mesh_registry.ron"),
        )
        .unwrap();

        // Re-exporting "Old Chest" must replace its path, not duplicate the
        // entry, and must not disturb the unrelated "Other Key" entry.
        assert_eq!(registry.entries.len(), 2);
        assert_eq!(
            registry
                .entries
                .iter()
                .find(|e| e.name == "Old Chest")
                .map(|e| e.filepath.as_str()),
            Some("assets/meshes/objects/old_chest.ron")
        );
        assert_eq!(
            registry
                .entries
                .iter()
                .find(|e| e.name == "Other Key")
                .map(|e| e.filepath.as_str()),
            Some("assets/meshes/objects/other_key.ron")
        );

        // Exporting the same key a second time must still replace in place,
        // not append a duplicate.
        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let registry_after_second_export = ObjectMeshRegistryFile::load(
            &campaign_dir.path().join("data/object_mesh_registry.ron"),
        )
        .unwrap();
        assert_eq!(registry_after_second_export.entries.len(), 2);
        assert_eq!(
            registry_after_second_export
                .entries
                .iter()
                .find(|e| e.name == "Old Chest")
                .map(|e| e.filepath.as_str()),
            Some("assets/meshes/objects/old_chest.ron")
        );
    }

    #[test]
    fn test_export_landscape_preserves_and_sorts_existing_mesh_registry_entries() {
        let campaign_dir = tempdir().unwrap();
        fs::create_dir_all(campaign_dir.path().join("data")).unwrap();
        let existing_registry = vec![
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN + 90,
                name: "Late Tree".to_string(),
                filepath: "assets/meshes/landscape/tree/late_tree.ron".to_string(),
            },
            CreatureReference {
                id: LANDSCAPE_MESH_ID_MIN + 1,
                name: "Early Tree".to_string(),
                filepath: "assets/meshes/landscape/tree/early_tree.ron".to_string(),
            },
        ];
        fs::write(
            campaign_dir.path().join("data/landscape_mesh_registry.ron"),
            ron::ser::to_string_pretty(&existing_registry, ron::ser::PrettyConfig::new()).unwrap(),
        )
        .unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Middle Tree".to_string();
        state.category = "Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 42;

        export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let registry = ron::from_str::<Vec<CreatureReference>>(
            &fs::read_to_string(campaign_dir.path().join("data/landscape_mesh_registry.ron"))
                .unwrap(),
        )
        .unwrap();

        assert_eq!(registry.len(), 3);
        assert_eq!(registry[0].id, LANDSCAPE_MESH_ID_MIN + 1);
        assert_eq!(registry[1].id, LANDSCAPE_MESH_ID_MIN + 42);
        assert_eq!(registry[1].name, "Middle Tree");
        assert_eq!(
            registry[1].filepath,
            "assets/meshes/landscape/tree/middle_tree.ron"
        );
        assert_eq!(registry[2].id, LANDSCAPE_MESH_ID_MIN + 90);
    }

    #[test]
    fn test_export_landscape_honors_configured_landscape_file() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Custom File Rock".to_string();
        state.category = "Rock".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 77;

        export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign_dir.path()),
            "data/custom_landscape.ron",
        )
        .unwrap();

        assert!(!campaign_dir.path().join("data/landscape.ron").exists());
        let landscape_defs = ron::from_str::<Vec<LandscapeDefinition>>(
            &fs::read_to_string(campaign_dir.path().join("data/custom_landscape.ron")).unwrap(),
        )
        .unwrap();
        assert_eq!(landscape_defs.len(), 1);
        assert_eq!(landscape_defs[0].category, LandscapeCategory::Rock);
        assert_eq!(landscape_defs[0].mesh_id, Some(LANDSCAPE_MESH_ID_MIN + 77));
    }

    #[test]
    fn test_show_obj_importer_tab_renders_landscape_controls_without_panicking() {
        let campaign_dir = tempdir().unwrap();
        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.category = "Ground Cover".to_string();
        let ctx = egui::Context::default();
        let mut logger = Logger::default();

        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let signal = show_obj_importer_tab(
                    ui,
                    &mut state,
                    Some(&campaign_dir.path().to_path_buf()),
                    "data/landscape.ron",
                    &mut logger,
                );
                assert!(signal.is_none());
            });
        });

        assert_eq!(state.export_type, ExportType::Landscape);
        assert_eq!(state.category, "Ground Cover");
    }

    #[test]
    fn test_glb_landscape_export_uses_landscape_texture_path() {
        let campaign_dir = tempdir().unwrap();
        let texture_bytes = b"fake_leaf_texture".to_vec();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Oak Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 42;
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("oak_leaves.png", texture_bytes),
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let texture_path = round_trip.meshes[0]
            .texture_path
            .as_ref()
            .expect("Landscape export must preserve texture_path in RON");
        assert!(
            texture_path.starts_with("assets/textures/landscape/oak_tree/"),
            "Landscape texture_path must be campaign-relative under \
             assets/textures/landscape/, got: {texture_path}"
        );
        assert!(campaign_dir.path().join(texture_path).exists());
    }

    #[test]
    fn test_export_landscape_obj_texture_copy_writes_landscape_texture_file() {
        let campaign_dir = tempdir().unwrap();
        let source_dir = tempdir().unwrap();
        let bark_texture = source_dir.path().join("Bark Texture.PNG");
        fs::write(&bark_texture, b"landscape_bark_texture").unwrap();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Landscape;
        state.creature_name = "Oak Tree".to_string();
        state.category = "Tree".to_string();
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN + 77;
        state.meshes[0].mesh_def.texture_path = Some("textures/bark.png".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            ImportedTexturePayload {
                source_label: "Bark Texture.PNG".to_string(),
                file_name_hint: "Bark Texture.PNG".to_string(),
                bytes: None,
                source_path: Some(bark_texture),
                mime_type: None,
            },
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();
        let texture_path = round_trip.meshes[0].texture_path.as_ref().unwrap();

        assert!(
            texture_path.starts_with("assets/textures/landscape/oak_tree/"),
            "landscape OBJ texture must use the landscape texture root, got: {texture_path}"
        );
        assert!(
            !texture_path.starts_with("assets/textures/imported/"),
            "landscape OBJ texture must not use the generic imported texture root"
        );
        assert_eq!(
            fs::read(campaign_dir.path().join(texture_path)).unwrap(),
            b"landscape_bark_texture"
        );
    }

    #[test]
    fn test_glb_furniture_export_preserves_texture_path() {
        let campaign_dir = tempdir().unwrap();
        let texture_bytes = b"fake_wood_texture".to_vec();

        let mut state = triangle_mesh_state();
        state.export_type = ExportType::Furniture;
        state.creature_name = "Oak Table".to_string();
        state.furniture_id = 10042;
        state.meshes[0].mesh_def.texture_path = Some("__glb_embedded_0".to_string());
        state.meshes[0].texture_payloads = vec![(
            TextureKind::BaseColor,
            glb_embedded_payload("table_wood.png", texture_bytes),
        )];

        let outcome = export_state_to_campaign(&state, Some(campaign_dir.path())).unwrap();
        let exported = fs::read_to_string(&outcome.absolute_path).unwrap();
        let round_trip = ron::from_str::<CreatureDefinition>(&exported).unwrap();

        let texture_path = round_trip.meshes[0]
            .texture_path
            .as_ref()
            .expect("Furniture export must preserve texture_path in RON");
        assert!(
            texture_path.starts_with("assets/textures/imported/oak_table/"),
            "Furniture texture_path must be campaign-relative under \
             assets/textures/imported/, got: {texture_path}"
        );
        assert!(
            campaign_dir.path().join(texture_path).exists(),
            "Furniture texture file must exist at the exported campaign-relative path"
        );
    }

    // ── creature_category_from_str ────────────────────────────────────────────

    #[test]
    fn test_item_and_furniture_category_helpers_map_dropdown_values() {
        assert_eq!(
            item_mesh_category_name(ItemMeshCategory::BodyArmor),
            "Body Armor"
        );
        assert_eq!(
            item_mesh_category_from_str("Body Armor"),
            ItemMeshCategory::BodyArmor
        );
        assert_eq!(
            item_mesh_category_from_str("Quest Item"),
            ItemMeshCategory::QuestItem
        );
        assert_eq!(
            item_mesh_category_from_str("unknown"),
            ItemMeshCategory::Sword
        );
        assert_eq!(
            furniture_category_from_str("Lighting"),
            FurnitureCategory::Lighting
        );
        assert_eq!(
            furniture_category_from_str("unknown"),
            FurnitureCategory::Seating
        );
        assert_eq!(
            landscape_category_from_str("Ground Cover"),
            LandscapeCategory::GroundCover
        );
        assert_eq!(
            landscape_category_from_str("unknown"),
            LandscapeCategory::Custom
        );
    }

    #[test]
    fn test_landscape_category_helpers_map_all_dropdown_values() {
        for category in LandscapeCategory::all() {
            let display_name = super::landscape_category_name(*category);
            assert_eq!(
                landscape_category_from_str(display_name),
                *category,
                "landscape category display name {display_name} should round-trip"
            );
        }
        assert_eq!(landscape_category_from_str(""), LandscapeCategory::Custom);
        assert_eq!(
            landscape_category_from_str("ground cover"),
            LandscapeCategory::Custom,
            "category parsing is intentionally exact so ComboBox labels remain canonical"
        );
    }

    #[test]
    fn test_creature_category_from_str_maps_all_display_names() {
        assert_eq!(
            creature_category_from_str("Monsters"),
            CreatureCategory::Monsters
        );
        assert_eq!(creature_category_from_str("NPCs"), CreatureCategory::Npcs);
        assert_eq!(
            creature_category_from_str("Templates"),
            CreatureCategory::Templates
        );
        assert_eq!(
            creature_category_from_str("Variants"),
            CreatureCategory::Variants
        );
        assert_eq!(
            creature_category_from_str("Custom"),
            CreatureCategory::Custom
        );
    }

    #[test]
    fn test_creature_category_from_str_empty_or_unknown_defaults_to_custom() {
        assert_eq!(creature_category_from_str(""), CreatureCategory::Custom);
        assert_eq!(
            creature_category_from_str("unknown_category"),
            CreatureCategory::Custom
        );
        assert_eq!(
            creature_category_from_str("monsters"), // wrong case
            CreatureCategory::Custom
        );
    }

    // ── suggest_next_creature_id_from_dir ────────────────────────────────────

    #[test]
    fn test_suggest_next_creature_id_no_campaign_dir_returns_range_start() {
        // Without a campaign directory every category should fall back to the
        // first ID in its range.
        assert_eq!(
            suggest_next_creature_id_from_dir(None, "", CreatureCategory::Monsters),
            1
        );
        assert_eq!(
            suggest_next_creature_id_from_dir(None, "", CreatureCategory::Npcs),
            1000
        );
        assert_eq!(
            suggest_next_creature_id_from_dir(None, "", CreatureCategory::Templates),
            2000
        );
        assert_eq!(
            suggest_next_creature_id_from_dir(None, "", CreatureCategory::Variants),
            3000
        );
        assert_eq!(
            suggest_next_creature_id_from_dir(None, "", CreatureCategory::Custom),
            4000
        );
    }

    #[test]
    fn test_suggest_next_creature_id_skips_used_ids_in_range() {
        use crate::creature_assets::CreatureAssetManager;
        use antares::domain::visual::CreatureDefinition;

        let temp_dir = tempdir().unwrap();
        let manager = CreatureAssetManager::new(temp_dir.path().to_path_buf());

        // Register two monster-range creatures (IDs 1 and 2).
        for id in [1u32, 2u32] {
            let creature = CreatureDefinition {
                id,
                name: format!("Creature {id}"),
                meshes: vec![],
                mesh_transforms: vec![],
                scale: 1.0,
                color_tint: None,
                glb_path: None,
                glb_y_offset: 0.0,
                glb_scene_index: 0,
                glb_yaw: 0.0,
                glb_axis_scale: [1.0, 1.0, 1.0],
            };
            manager.save_creature(&creature).unwrap();
        }

        // The next available monster ID should be 3, skipping 1 and 2.
        assert_eq!(
            suggest_next_creature_id_from_dir(
                Some(temp_dir.path()),
                "",
                CreatureCategory::Monsters
            ),
            3
        );

        // NPCs and other categories are untouched, so should still return
        // their respective range starts.
        assert_eq!(
            suggest_next_creature_id_from_dir(Some(temp_dir.path()), "", CreatureCategory::Npcs),
            1000
        );
    }

    #[test]
    fn test_suggest_next_creature_id_empty_campaign_returns_range_start() {
        let temp_dir = tempdir().unwrap();
        // No creatures saved — should return the first ID of each range.
        assert_eq!(
            suggest_next_creature_id_from_dir(
                Some(temp_dir.path()),
                "",
                CreatureCategory::Monsters
            ),
            1
        );
        assert_eq!(
            suggest_next_creature_id_from_dir(Some(temp_dir.path()), "", CreatureCategory::Custom),
            4000
        );
    }

    // ── idle-mode category change detection ──────────────────────────────────

    /// Changing the category in idle mode must update `creature_id` to the
    /// start of the new range (with no campaign dir, so no disk I/O).
    #[test]
    fn test_idle_mode_category_change_updates_creature_id_no_campaign() {
        // Simulate what the idle-mode ComboBox now does when category changes.
        let mut state = ObjImporterState::new();
        state.category = "NPCs".to_string();
        state.creature_id = 1001;

        // User switches to Monsters.
        let new_cat = creature_category_from_str("Monsters");
        state.creature_id = suggest_next_creature_id_from_dir(None, "", new_cat);
        state.category = "Monsters".to_string();

        assert!(
            new_cat.id_range().contains(&state.creature_id),
            "creature_id {} must be in the Monsters range after switching category",
            state.creature_id
        );
    }

    /// After a successful model load the creature_id must reflect the current
    /// category's range, not carry over a stale ID from a previous export session.
    #[test]
    fn test_model_load_suggests_id_for_current_category_no_campaign() {
        let mut state = ObjImporterState::new();
        // Simulate state preserved from a previous NPC export.
        state.category = "NPCs".to_string();
        state.creature_id = 1042; // arbitrary NPC-range leftover

        // The user loads a new model and the importer re-suggests the ID.
        // (No campaign_dir, so disk I/O is skipped and range-start is returned.)
        if state.export_type == ExportType::Creature {
            let current_cat = creature_category_from_str(&state.category);
            state.creature_id = suggest_next_creature_id_from_dir(None, "", current_cat);
        }

        // With no campaign dir, suggest_next_creature_id_from_dir returns the
        // range start for NPCs (1000).  The point is it's a valid NPC-range ID.
        let npc_range = CreatureCategory::Npcs.id_range();
        assert!(
            npc_range.contains(&state.creature_id),
            "creature_id {} must be in NPC range after model load with NPC category",
            state.creature_id
        );
    }

    /// Switching category then loading a model must produce an ID in the
    /// post-switch category's range.
    #[test]
    fn test_model_load_after_category_switch_gives_correct_range_id() {
        let mut state = ObjImporterState::new();
        // Previous session left NPC state.
        state.category = "NPCs".to_string();
        state.creature_id = 1042;

        // User switches category to Monsters in idle mode.
        let new_cat = creature_category_from_str("Monsters");
        state.creature_id = suggest_next_creature_id_from_dir(None, "", new_cat);
        state.category = "Monsters".to_string();

        // Then loads a model; the load also re-suggests (same result when no campaign).
        if state.export_type == ExportType::Creature {
            let current_cat = creature_category_from_str(&state.category);
            state.creature_id = suggest_next_creature_id_from_dir(None, "", current_cat);
        }

        let monster_range = CreatureCategory::Monsters.id_range();
        assert!(
            monster_range.contains(&state.creature_id),
            "creature_id {} must be in Monster range",
            state.creature_id
        );
        assert_eq!(
            state.creature_id, 1,
            "no monsters in campaign, so ID must be 1"
        );
    }

    // ─── Phase 2 Raw GLB export tests ────────────────────────────────────────

    /// Raw GLB export copies the source .glb file to the expected destination
    /// under `assets/meshes/landscape/`.
    #[test]
    fn test_raw_glb_export_copies_file_to_campaign_assets() {
        let campaign = tempdir().unwrap();
        let glb_bytes = build_minimal_triangle_glb();

        // Write source GLB to a temp file.
        let src_dir = tempdir().unwrap();
        let src_path = src_dir.path().join("source.glb");
        fs::write(&src_path, &glb_bytes).unwrap();

        let mut state = ObjImporterState::new();
        state.source_format = ImportSourceFormat::Glb;
        state.glb_export_mode = GlbExportMode::RawGlb;
        state.export_type = ExportType::Landscape;
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN;
        state.creature_name = "test_mesh".to_string();
        state.source_path = Some(src_path);

        let result = export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign.path()),
            "data/landscape.ron",
        );
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);

        let expected_glb = campaign
            .path()
            .join("assets/meshes/landscape/test_mesh.glb");
        assert!(expected_glb.exists(), "Expected GLB at {:?}", expected_glb);
    }

    /// The companion .ron written during Raw GLB export must have `glb_path` set
    /// and `meshes` empty.
    #[test]
    fn test_raw_glb_export_registry_entry_has_glb_path_and_empty_meshes() {
        let campaign = tempdir().unwrap();
        let glb_bytes = build_minimal_triangle_glb();

        let src_dir = tempdir().unwrap();
        let src_path = src_dir.path().join("dragon.glb");
        fs::write(&src_path, &glb_bytes).unwrap();

        let mut state = ObjImporterState::new();
        state.source_format = ImportSourceFormat::Glb;
        state.glb_export_mode = GlbExportMode::RawGlb;
        state.export_type = ExportType::Landscape;
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN;
        state.creature_name = "dragon".to_string();
        state.source_path = Some(src_path);

        let result = export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign.path()),
            "data/landscape.ron",
        );
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);

        // Read and parse the companion .ron.
        let ron_path = campaign.path().join("assets/meshes/landscape/dragon.ron");
        assert!(
            ron_path.exists(),
            "Companion .ron must exist at {:?}",
            ron_path
        );

        let ron_contents = fs::read_to_string(&ron_path).unwrap();
        let creature: CreatureDefinition = ron::from_str(&ron_contents).unwrap();

        assert!(
            creature.meshes.is_empty(),
            "Raw GLB registry entry must have empty meshes"
        );
        assert_eq!(
            creature.glb_path,
            Some("assets/meshes/landscape/dragon.glb".to_string()),
            "Registry entry must have glb_path set to the campaign-relative GLB path"
        );
    }

    /// When `source_format` is `Obj`, the `RawGlb` export mode is ignored and
    /// the export falls through to the standard RON path (which requires non-empty meshes).
    #[test]
    fn test_raw_glb_export_not_available_for_obj_source() {
        let campaign = tempdir().unwrap();

        let mut state = ObjImporterState::new();
        state.source_format = ImportSourceFormat::Obj; // NOT Glb
        state.glb_export_mode = GlbExportMode::RawGlb;
        state.export_type = ExportType::Creature;
        state.creature_name = "test_creature".to_string();
        // No meshes loaded — the RON path requires them.

        let result = export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign.path()),
            "data/landscape.ron",
        );

        // Must fall through to the RON path which requires non-empty meshes.
        assert!(
            matches!(result, Err(ObjImporterExportError::NoMeshesLoaded)),
            "OBJ source with RawGlb mode must fall through to RON path; got: {:?}",
            result
        );
    }

    /// Raw GLB creature export writes the companion .ron to
    /// `assets/meshes/creatures/` and updates `data/creatures.ron` registry.
    #[test]
    fn test_raw_glb_creature_export_writes_registry_entry() {
        let campaign = tempdir().unwrap();
        let glb_bytes = build_minimal_triangle_glb();

        let src_dir = tempdir().unwrap();
        let src_path = src_dir.path().join("goblin.glb");
        fs::write(&src_path, &glb_bytes).unwrap();

        let mut state = ObjImporterState::new();
        state.source_format = ImportSourceFormat::Glb;
        state.glb_export_mode = GlbExportMode::RawGlb;
        state.export_type = ExportType::Creature;
        state.creature_id = 4001;
        state.creature_name = "goblin".to_string();
        state.source_path = Some(src_path);

        let result = export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign.path()),
            "data/landscape.ron",
        );
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);

        // The creatures registry must be updated.
        let registry_path = campaign.path().join("data/creatures.ron");
        assert!(registry_path.exists(), "creatures.ron must exist");
        let registry_contents = fs::read_to_string(&registry_path).unwrap();
        assert!(
            registry_contents.contains("goblin"),
            "creatures.ron must contain the exported creature name"
        );

        // The companion .ron must have glb_path set.
        let ron_path = campaign.path().join("assets/meshes/creatures/goblin.ron");
        let ron_contents = fs::read_to_string(&ron_path).unwrap();
        let creature: CreatureDefinition = ron::from_str(&ron_contents).unwrap();
        assert!(creature.meshes.is_empty());
        assert_eq!(
            creature.glb_path,
            Some("assets/meshes/creatures/goblin.glb".to_string())
        );
    }

    /// Raw GLB export must compute `glb_y_offset` from the source file's POSITION
    /// accessor min Y and write it into the companion RON.
    ///
    /// When the model is half-buried (min Y = -0.5), the RON must record
    /// `glb_y_offset: 0.5` so the game-world renderer lifts it to ground level.
    #[test]
    fn test_raw_glb_export_writes_computed_glb_y_offset() {
        let campaign = tempdir().unwrap();
        // Source GLB: POSITION accessor min Y = -0.5 → expected offset = 0.5
        let glb_bytes = build_sunken_triangle_glb();

        let src_dir = tempdir().unwrap();
        let src_path = src_dir.path().join("sunken.glb");
        fs::write(&src_path, &glb_bytes).unwrap();

        let mut state = ObjImporterState::new();
        state.source_format = ImportSourceFormat::Glb;
        state.glb_export_mode = GlbExportMode::RawGlb;
        state.export_type = ExportType::Landscape;
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN;
        state.creature_name = "sunken".to_string();
        state.source_path = Some(src_path);

        let result = export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign.path()),
            "data/landscape.ron",
        );
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);

        let ron_path = campaign.path().join("assets/meshes/landscape/sunken.ron");
        let ron_contents = fs::read_to_string(&ron_path).unwrap();
        let creature: CreatureDefinition = ron::from_str(&ron_contents).unwrap();

        assert!(
            (creature.glb_y_offset - 0.5).abs() < 1e-4,
            "expected glb_y_offset ~0.5 for min Y = -0.5, got {}",
            creature.glb_y_offset
        );
    }

    /// When the source GLB's model base is already at Y=0, the companion RON
    /// must record `glb_y_offset: 0.0` (no lift needed).
    #[test]
    fn test_raw_glb_export_writes_zero_y_offset_when_no_lift_needed() {
        let campaign = tempdir().unwrap();
        // Minimal triangle: POSITION min Y = 0.0 → no lift needed
        let glb_bytes = build_minimal_triangle_glb();

        let src_dir = tempdir().unwrap();
        let src_path = src_dir.path().join("flat.glb");
        fs::write(&src_path, &glb_bytes).unwrap();

        let mut state = ObjImporterState::new();
        state.source_format = ImportSourceFormat::Glb;
        state.glb_export_mode = GlbExportMode::RawGlb;
        state.export_type = ExportType::Landscape;
        state.landscape_mesh_id = LANDSCAPE_MESH_ID_MIN;
        state.creature_name = "flat".to_string();
        state.source_path = Some(src_path);

        let result = export_state_to_campaign_with_landscape_file(
            &state,
            Some(campaign.path()),
            "data/landscape.ron",
        );
        assert!(result.is_ok(), "Expected Ok, got: {:?}", result);

        let ron_path = campaign.path().join("assets/meshes/landscape/flat.ron");
        let ron_contents = fs::read_to_string(&ron_path).unwrap();
        let creature: CreatureDefinition = ron::from_str(&ron_contents).unwrap();

        assert_eq!(
            creature.glb_y_offset, 0.0,
            "model base at Y=0 must produce glb_y_offset 0.0"
        );
    }
}
