// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Reusable panel that edits the placement fields of a mesh definition:
//! name, scale, ground offset, GLB file, scene and color tint.
//!
//! Sizes and offsets come from [`crate::mesh_bounds`], so what the panel shows
//! matches what the game spawns. GLB files are parsed only when their path,
//! modification time, length or selected scene changes.

use crate::mesh_bounds::{
    adjust_for_glb, fit_scale, inline_bounds, inspect_glb_file, placement_profile,
    posed_definition, size_in_game, snap_y_offset, uses_glb, validate_glb_path, GlbInspection,
    MeshBounds, MeshBoundsError, PlacementContext, FIT_TILE_TARGET,
};
use crate::mesh_store::MeshKind;
use antares::domain::visual::{CreatureDefinition, DEFAULT_GLB_AXIS_SCALE};
use eframe::egui;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use thiserror::Error;

/// Allowed mesh scales.
pub const SCALE_RANGE: RangeInclusive<f32> = 0.001..=100.0;

/// Allowed values of one `glb_axis_scale` component.
pub const AXIS_SCALE_RANGE: RangeInclusive<f32> = 0.01..=100.0;

/// Returns `axes` after axis `edited` was set to `new_value` with proportions
/// locked: every axis is multiplied by the same ratio, so the shape of the
/// stretch is kept. An unusable old value or ratio leaves the other axes alone.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_definition_editor::scale_axes_locked;
///
/// let scaled = scale_axes_locked([1.0, 2.0, 4.0], 1, 4.0);
/// assert_eq!(scaled, [2.0, 4.0, 8.0]);
/// ```
pub fn scale_axes_locked(axes: [f32; 3], edited: usize, new_value: f32) -> [f32; 3] {
    let old = axes[edited];
    if !(old.is_finite() && old > 0.0 && new_value.is_finite() && new_value > 0.0) {
        let mut unchanged = axes;
        unchanged[edited] = new_value;
        return unchanged;
    }
    let ratio = new_value / old;
    let mut scaled = axes.map(|axis| axis * ratio);
    scaled[edited] = new_value;
    scaled
}

/// Width or depth above this many tiles is flagged.
const TILE_SIZE: f32 = 1.0;

/// Decimals the scale field may show. A `DragValue` re-parses its own text, so
/// too few would round an untouched value.
const SCALE_MAX_DECIMALS: usize = 12;

/// Why a mesh edit cannot be saved.
#[derive(Debug, Error, PartialEq)]
pub enum MeshEditError {
    /// The mesh name is blank.
    #[error("Mesh name cannot be empty")]
    EmptyName,
    /// [`CreatureDefinition::validate`] rejected the definition.
    #[error("Invalid mesh: {0}")]
    Invalid(String),
    /// The GLB path or scene index is unusable.
    #[error(transparent)]
    Glb(#[from] MeshBoundsError),
    /// A picked file is not inside the campaign's `assets` directory.
    #[error("'{0}' is not inside the campaign's assets folder")]
    OutsideAssets(String),
    /// A picked file is not a `.glb`.
    #[error("'{0}' is not a .glb file")]
    NotGlb(String),
}

/// Checks that an edited definition may be saved.
///
/// A GLB file that is missing or unreadable does not block saving other fields,
/// but a scene index that the file does not contain does.
///
/// # Errors
///
/// Returns the first problem found.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_definition_editor::{validate_mesh_edit, MeshEditError};
///
/// let blank = CreatureDefinition { name: " ".to_string(), ..CreatureDefinition::default() };
/// assert_eq!(validate_mesh_edit(&blank, None), Err(MeshEditError::EmptyName));
/// ```
pub fn validate_mesh_edit(
    definition: &CreatureDefinition,
    campaign_dir: Option<&Path>,
) -> Result<(), MeshEditError> {
    if definition.name.trim().is_empty() {
        return Err(MeshEditError::EmptyName);
    }
    definition
        .validate()
        .map_err(|e| MeshEditError::Invalid(e.to_string()))?;
    let Some(path) = definition.glb_path.as_deref() else {
        return Ok(());
    };
    validate_glb_path(path)?;
    if let Some(dir) = campaign_dir {
        if let Ok(inspection) = inspect_glb_file(&dir.join(path), definition.glb_scene_index) {
            if let Err(error @ MeshBoundsError::NoScene { .. }) = inspection.bounds {
                return Err(error.into());
            }
        }
    }
    Ok(())
}

/// Converts a picked file into the campaign-relative path stored in `glb_path`.
///
/// # Errors
///
/// Rejects files that are not `.glb` or are not below the campaign's `assets`
/// directory.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_definition_editor::campaign_glb_path;
/// use std::path::Path;
///
/// let stored = campaign_glb_path(
///     Path::new("/campaign"),
///     Path::new("/campaign/assets/meshes/door.glb"),
/// );
/// assert_eq!(stored.unwrap(), "assets/meshes/door.glb");
/// ```
pub fn campaign_glb_path(campaign_dir: &Path, picked: &Path) -> Result<String, MeshEditError> {
    let shown = picked.display().to_string();
    let is_glb = picked
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("glb"));
    if !is_glb {
        return Err(MeshEditError::NotGlb(shown));
    }
    let outside = || MeshEditError::OutsideAssets(shown.clone());
    // Try the paths as given, then with symlinks and `..` resolved.
    let relative = match picked.strip_prefix(campaign_dir) {
        Ok(relative) if !relative.components().any(|c| c.as_os_str() == "..") => {
            relative.to_path_buf()
        }
        _ => {
            let root = campaign_dir.canonicalize().map_err(|_| outside())?;
            let file = picked.canonicalize().map_err(|_| outside())?;
            file.strip_prefix(root)
                .map_err(|_| outside())?
                .to_path_buf()
        }
    };
    let stored = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    validate_glb_path(&stored).map_err(|_| outside())?;
    Ok(stored)
}

#[derive(Debug, Clone, PartialEq)]
struct GlbKey {
    path: PathBuf,
    modified: Option<SystemTime>,
    length: u64,
    scene_index: usize,
}

/// The last GLB inspection, reused until the file or scene changes.
#[derive(Debug, Default)]
struct GlbCache {
    entry: Option<(GlbKey, Result<GlbInspection, MeshBoundsError>)>,
    parses: usize,
}

impl GlbCache {
    fn inspect(
        &mut self,
        path: &Path,
        scene_index: usize,
    ) -> Result<GlbInspection, MeshBoundsError> {
        let metadata = std::fs::metadata(path).map_err(|e| MeshBoundsError::Read {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let key = GlbKey {
            path: path.to_path_buf(),
            modified: metadata.modified().ok(),
            length: metadata.len(),
            scene_index,
        };
        if let Some((cached, result)) = &self.entry {
            if *cached == key {
                return result.clone();
            }
        }
        self.parses += 1;
        let result = inspect_glb_file(path, scene_index);
        self.entry = Some((key, result.clone()));
        result
    }
}

/// What the panel needs to know about the mesh being edited.
#[derive(Debug, Clone, Copy)]
pub struct MeshPanelContext<'a> {
    /// Open campaign, needed to read GLB files and to pick new ones.
    pub campaign_dir: Option<&'a Path>,
    /// Which kind of mesh this is.
    pub kind: MeshKind,
    /// Placement data that affects size and height.
    pub placement: PlacementContext,
    /// Registry entries (ID and name) that share this mesh file.
    pub users: &'a [(u32, String)],
}

/// Measurements shown by the panel for one frame.
struct Measurement {
    /// Bounds in the pose the game uses, including `glb_yaw` and
    /// `glb_axis_scale`.
    posed: Result<MeshBounds, MeshBoundsError>,
    /// Bounds before `glb_yaw` and `glb_axis_scale`; `glb_y_offset` is
    /// measured against these.
    model: Result<MeshBounds, MeshBoundsError>,
    /// Number of scenes, when the GLB could be parsed.
    scene_count: Option<usize>,
}

/// State of the shared mesh editor panel.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::FIT_TILE_TARGET;
/// use campaign_builder::mesh_definition_editor::MeshDefinitionEditorState;
///
/// assert_eq!(MeshDefinitionEditorState::default().fit_target, FIT_TILE_TARGET);
/// ```
#[derive(Debug)]
pub struct MeshDefinitionEditorState {
    /// Footprint, in tiles, used by "Fit to tile".
    pub fit_target: f32,
    /// Problem from the last button press.
    message: Option<String>,
    cache: GlbCache,
    /// Whether editing one stretch axis scales all three.
    lock_proportions: bool,
}

impl Default for MeshDefinitionEditorState {
    fn default() -> Self {
        Self {
            fit_target: FIT_TILE_TARGET,
            message: None,
            cache: GlbCache::default(),
            lock_proportions: false,
        }
    }
}

impl MeshDefinitionEditorState {
    /// Clears per-edit state. The fit target and parsed GLB data are reset too,
    /// so nothing carries over to another mesh or campaign.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn measure(
        &mut self,
        definition: &CreatureDefinition,
        context: &MeshPanelContext<'_>,
    ) -> Measurement {
        if !uses_glb(definition) {
            let posed = inline_bounds(&posed_definition(context.kind, definition))
                .ok_or(MeshBoundsError::NoGeometry);
            return Measurement {
                model: posed.clone(),
                posed,
                scene_count: None,
            };
        }
        let path = definition.glb_path.as_deref().unwrap_or_default();
        let inspection = validate_glb_path(path)
            .and_then(|()| context.campaign_dir.ok_or(MeshBoundsError::NoCampaign))
            .and_then(|dir| {
                self.cache
                    .inspect(&dir.join(path), definition.glb_scene_index)
            });
        match inspection {
            Ok(inspection) => Measurement {
                posed: inspection
                    .bounds
                    .clone()
                    .map(|bounds| adjust_for_glb(definition, &bounds)),
                model: inspection.bounds,
                scene_count: Some(inspection.scene_count),
            },
            Err(error) => Measurement {
                posed: Err(error.clone()),
                model: Err(error),
                scene_count: None,
            },
        }
    }

    /// Sets the mesh scale so the footprint matches [`fit_target`](Self::fit_target).
    fn apply_fit(
        &mut self,
        definition: &mut CreatureDefinition,
        bounds: &MeshBounds,
        context: &MeshPanelContext<'_>,
    ) {
        let profile = placement_profile(context.kind, definition, &context.placement);
        self.message = match fit_scale(bounds, profile.context_multiplier, self.fit_target) {
            Ok(scale) if SCALE_RANGE.contains(&scale) => {
                definition.scale = scale;
                None
            }
            Ok(scale) => Some(format!(
                "Fitting needs scale {scale:.5}, outside {} to {}",
                SCALE_RANGE.start(),
                SCALE_RANGE.end()
            )),
            Err(error) => Some(format!("Cannot fit: {error}")),
        };
    }

    /// Replaces the GLB file with a picked one, keeping the scene index if the
    /// new file has that scene.
    fn set_glb_file(
        &mut self,
        definition: &mut CreatureDefinition,
        campaign_dir: &Path,
        picked: &Path,
    ) {
        match campaign_glb_path(campaign_dir, picked) {
            Ok(path) => {
                let scenes = self
                    .cache
                    .inspect(&campaign_dir.join(&path), 0)
                    .map(|inspection| inspection.scene_count);
                match scenes {
                    Ok(count) => {
                        if definition.glb_scene_index >= count {
                            definition.glb_scene_index = 0;
                        }
                        definition.glb_path = Some(path);
                        self.message = None;
                    }
                    Err(error) => self.message = Some(error.to_string()),
                }
            }
            Err(error) => self.message = Some(error.to_string()),
        }
    }

    /// Renders the panel and edits `definition` in place. The caller owns
    /// saving; see [`validate_mesh_edit`].
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        definition: &mut CreatureDefinition,
        context: &MeshPanelContext<'_>,
    ) {
        let measurement = self.measure(definition, context);
        // Inline meshes cannot also carry a GLB file.
        let glb_allowed = definition.meshes.is_empty();
        let glb = uses_glb(definition);
        // A shared creature file keeps its own name; the registry names win.
        let name_locked = context.kind == MeshKind::Creature && context.users.len() > 1;

        egui::Grid::new("mesh_definition_editor_grid")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Mesh name:");
                ui.add_enabled(
                    !name_locked,
                    egui::TextEdit::singleline(&mut definition.name),
                )
                .on_disabled_hover_text("Entries sharing this file are named in the registry");
                ui.end_row();

                ui.label("Scale:");
                ui.add(
                    egui::DragValue::new(&mut definition.scale)
                        .speed(0.01)
                        .range(SCALE_RANGE)
                        // Showing or focusing the field must not change a
                        // value read from disk.
                        .clamp_existing_to_range(false)
                        .max_decimals(SCALE_MAX_DECIMALS),
                );
                ui.end_row();

                ui.label("Fit to tile:");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.fit_target)
                            .speed(0.01)
                            .range(0.05..=10.0)
                            .suffix(" tiles"),
                    );
                    let fit = ui.add_enabled(measurement.posed.is_ok(), egui::Button::new("Fit"));
                    if fit.clicked() {
                        if let Ok(bounds) = &measurement.posed {
                            self.apply_fit(definition, bounds, context);
                            ui.ctx().request_repaint();
                        }
                    }
                });
                ui.end_row();

                ui.label("Y offset:");
                ui.horizontal(|ui| {
                    ui.add_enabled(
                        glb,
                        egui::DragValue::new(&mut definition.glb_y_offset).speed(0.01),
                    )
                    .on_disabled_hover_text("Inline meshes are grounded from their vertices");
                    let snap = ui.add_enabled(
                        glb && measurement.model.is_ok(),
                        egui::Button::new("Snap to floor"),
                    );
                    if snap.clicked() {
                        if let Ok(bounds) = &measurement.model {
                            definition.glb_y_offset = snap_y_offset(bounds);
                            self.message = None;
                            ui.ctx().request_repaint();
                        }
                    }
                });
                ui.end_row();

                ui.label("Rotation:");
                ui.add_enabled(
                    glb,
                    egui::DragValue::new(&mut definition.glb_yaw)
                        .speed(1.0)
                        .range(-360.0..=360.0)
                        .clamp_existing_to_range(false)
                        .suffix("° about Y"),
                )
                .on_hover_text("Turns the model relative to the way it is placed")
                .on_disabled_hover_text("Inline meshes rotate through their mesh transforms");
                ui.end_row();

                ui.label("Stretch:");
                ui.horizontal(|ui| {
                    let before = definition.glb_axis_scale;
                    let mut edited = None;
                    for (axis, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                        ui.label(label);
                        let response = ui.add_enabled(
                            glb,
                            egui::DragValue::new(&mut definition.glb_axis_scale[axis])
                                .speed(0.01)
                                .range(AXIS_SCALE_RANGE)
                                .clamp_existing_to_range(false)
                                .max_decimals(SCALE_MAX_DECIMALS),
                        );
                        if response.changed() {
                            edited = Some(axis);
                        }
                    }
                    if let (Some(axis), true) = (edited, self.lock_proportions) {
                        definition.glb_axis_scale =
                            scale_axes_locked(before, axis, definition.glb_axis_scale[axis]);
                    }
                    ui.add_enabled(glb, egui::Checkbox::new(&mut self.lock_proportions, "🔒"))
                        .on_hover_text("Lock proportions: changing one axis scales all three");
                    let default = definition.glb_yaw == 0.0
                        && definition.glb_axis_scale == DEFAULT_GLB_AXIS_SCALE;
                    if ui
                        .add_enabled(glb && !default, egui::Button::new("Reset"))
                        .on_hover_text("Restore rotation 0 and stretch 1 × 1 × 1")
                        .clicked()
                    {
                        definition.glb_yaw = 0.0;
                        definition.glb_axis_scale = DEFAULT_GLB_AXIS_SCALE;
                        ui.ctx().request_repaint();
                    }
                })
                .response
                .on_disabled_hover_text("Inline meshes stretch through their mesh transforms");
                ui.end_row();

                ui.label("GLB file:");
                ui.horizontal(|ui| {
                    let browse = ui
                        .add_enabled(
                            glb_allowed && context.campaign_dir.is_some(),
                            egui::Button::new("Browse…"),
                        )
                        .on_disabled_hover_text(
                            "A GLB file needs an open campaign and no inline meshes",
                        );
                    if browse.clicked() {
                        if let Some(dir) = context.campaign_dir {
                            let picked = rfd::FileDialog::new()
                                .add_filter("Binary glTF", &["glb"])
                                .set_directory(dir.join("assets"))
                                .pick_file();
                            if let Some(picked) = picked {
                                self.set_glb_file(definition, dir, &picked);
                                ui.ctx().request_repaint();
                            }
                        }
                    }
                    ui.label(definition.glb_path.as_deref().unwrap_or("none"));
                });
                ui.end_row();

                ui.label("Scene index:");
                match measurement.scene_count {
                    Some(count) => {
                        egui::ComboBox::from_id_salt("mesh_definition_editor_scene_selector")
                            .selected_text(definition.glb_scene_index.to_string())
                            .show_ui(ui, |ui| {
                                for index in 0..count {
                                    ui.push_id(index, |ui| {
                                        let chosen = ui.selectable_value(
                                            &mut definition.glb_scene_index,
                                            index,
                                            index.to_string(),
                                        );
                                        if chosen.changed() {
                                            ui.ctx().request_repaint();
                                        }
                                    });
                                }
                            });
                    }
                    None => {
                        ui.label(definition.glb_scene_index.to_string());
                    }
                }
                ui.end_row();

                ui.label("Color tint:");
                ui.horizontal(|ui| {
                    let mut enabled = definition.color_tint.is_some();
                    if ui.checkbox(&mut enabled, "").changed() {
                        definition.color_tint = enabled.then_some([1.0; 4]);
                        ui.ctx().request_repaint();
                    }
                    if let Some(tint) = definition.color_tint.as_mut() {
                        ui.color_edit_button_rgba_unmultiplied(tint);
                    }
                });
                ui.end_row();

                ui.label("Size in game:");
                self.show_size(ui, definition, &measurement, context);
                ui.end_row();

                ui.label("Used by:");
                ui.vertical(|ui| {
                    if context.users.is_empty() {
                        ui.label("not registered yet");
                    }
                    for (id, name) in context.users {
                        ui.push_id(id, |ui| ui.label(format!("{id} — {name}")));
                    }
                });
                ui.end_row();
            });

        if glb && measurement.posed.as_ref().is_ok_and(|b| b.min[1] > 0.0) {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "The model starts above its origin; the Y offset cannot lower it.",
            );
        }
        if let Some(message) = &self.message {
            ui.colored_label(ui.visuals().error_fg_color, message);
        }
    }

    fn show_size(
        &self,
        ui: &mut egui::Ui,
        definition: &CreatureDefinition,
        measurement: &Measurement,
        context: &MeshPanelContext<'_>,
    ) {
        match &measurement.posed {
            Ok(bounds) => {
                // The definition may have been edited earlier in this frame.
                let profile = placement_profile(context.kind, definition, &context.placement);
                let size = size_in_game(bounds, profile.applied_scale);
                ui.vertical(|ui| {
                    ui.label(format!(
                        "width {:.3}, height {:.3}, depth {:.3} tiles",
                        size.width, size.height, size.depth
                    ));
                    if size.width > TILE_SIZE || size.depth > TILE_SIZE {
                        ui.colored_label(ui.visuals().warn_fg_color, "⚠ Larger than one tile");
                    }
                });
            }
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::visual::{MeshDefinition, MeshTransform};

    fn campaign_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/test_campaign")
    }

    fn glb_definition(scene: usize) -> CreatureDefinition {
        CreatureDefinition {
            glb_path: Some("assets/meshes/objects/two_scenes.glb".to_string()),
            glb_scene_index: scene,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
            ..CreatureDefinition::default()
        }
    }

    fn inline_definition() -> CreatureDefinition {
        CreatureDefinition {
            meshes: vec![MeshDefinition {
                name: None,
                vertices: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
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

    fn context(dir: &Path) -> MeshPanelContext<'_> {
        MeshPanelContext {
            campaign_dir: Some(dir),
            kind: MeshKind::Object,
            placement: PlacementContext::default(),
            users: &[],
        }
    }

    /// Renders one frame of the panel and returns the definition afterwards.
    fn render(definition: CreatureDefinition) -> CreatureDefinition {
        let dir = campaign_fixture();
        let users = [(1, "first".to_string()), (2, "second".to_string())];
        let mut state = MeshDefinitionEditorState::default();
        let mut edited = definition;
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let context = MeshPanelContext {
                    users: &users,
                    ..context(&dir)
                };
                state.show(ui, &mut edited, &context);
            });
        });
        edited
    }

    #[test]
    fn test_scale_axes_locked_keeps_the_shape_of_the_stretch() {
        assert_eq!(scale_axes_locked([1.0, 2.0, 4.0], 1, 4.0), [2.0, 4.0, 8.0]);
        // An unusable old value only changes the edited axis.
        assert_eq!(scale_axes_locked([0.0, 2.0, 4.0], 0, 3.0), [3.0, 2.0, 4.0]);
    }

    #[test]
    fn test_measure_reports_adjusted_size_but_snaps_against_model_bounds() {
        let dir = campaign_fixture();
        let mut state = MeshDefinitionEditorState::default();
        let plain = glb_definition(0);
        let stretched = CreatureDefinition {
            glb_axis_scale: [1.0, 2.0, 1.0],
            ..plain.clone()
        };
        let before = state.measure(&plain, &context(&dir));
        let after = state.measure(&stretched, &context(&dir));
        let (before_posed, after_posed) = (before.posed.unwrap(), after.posed.unwrap());
        assert!((after_posed.size()[1] - before_posed.size()[1] * 2.0).abs() < 1e-5);
        assert_eq!(after.model.unwrap(), before.model.unwrap());
    }

    #[test]
    fn test_panel_shows_glb_rotation_and_stretch_without_editing_them() {
        let definition = CreatureDefinition {
            glb_yaw: 400.0,
            glb_axis_scale: [0.001, 250.0, 1.0],
            ..glb_definition(0)
        };
        assert_eq!(render(definition.clone()), definition);
    }

    #[test]
    fn test_panel_renders_glb_inline_and_broken_buffers_without_editing_them() {
        let missing = CreatureDefinition {
            glb_path: Some("assets/missing.glb".to_string()),
            ..CreatureDefinition::default()
        };
        for definition in [
            glb_definition(1),
            glb_definition(9),
            inline_definition(),
            missing,
        ] {
            assert_eq!(render(definition.clone()), definition);
        }
    }

    #[test]
    fn test_glb_is_parsed_only_when_file_or_scene_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("model.glb");
        std::fs::copy(
            campaign_fixture().join("assets/meshes/objects/two_scenes.glb"),
            &file,
        )
        .unwrap();
        let mut cache = GlbCache::default();

        cache.inspect(&file, 0).unwrap();
        cache.inspect(&file, 0).unwrap();
        assert_eq!(cache.parses, 1);

        cache.inspect(&file, 1).unwrap();
        assert_eq!(cache.parses, 2);

        std::fs::write(&file, b"broken").unwrap();
        assert!(cache.inspect(&file, 1).is_err());
        assert!(cache.inspect(&file, 1).is_err());
        assert_eq!(cache.parses, 3);
    }

    #[test]
    fn test_apply_fit_sets_scale_from_fixture_bounds() {
        let dir = campaign_fixture();
        let mut state = MeshDefinitionEditorState::default();
        let mut definition = glb_definition(1);
        let context = context(&dir);
        let bounds = state.measure(&definition, &context).posed.unwrap();

        state.apply_fit(&mut definition, &bounds, &context);

        // The second scene is 2 wide.
        assert!((definition.scale - FIT_TILE_TARGET / 2.0).abs() < 1e-4);
        assert_eq!(state.message, None);
    }

    #[test]
    fn test_apply_fit_outside_scale_range_keeps_scale_and_explains() {
        let mut state = MeshDefinitionEditorState::default();
        let mut definition = inline_definition();
        let bounds = MeshBounds {
            min: [0.0; 3],
            max: [1_000_000.0, 1.0, 1.0],
        };

        state.apply_fit(&mut definition, &bounds, &context(Path::new(".")));

        assert_eq!(definition.scale, 1.0);
        assert!(state.message.is_some());
    }

    #[test]
    fn test_set_glb_file_resets_a_scene_the_new_file_lacks() {
        let dir = campaign_fixture();
        let mut state = MeshDefinitionEditorState::default();
        let mut definition = glb_definition(1);

        state.set_glb_file(
            &mut definition,
            &dir,
            &dir.join("assets/meshes/objects/node_transform.glb"),
        );

        assert_eq!(
            definition.glb_path.as_deref(),
            Some("assets/meshes/objects/node_transform.glb")
        );
        assert_eq!(definition.glb_scene_index, 0);
    }

    #[test]
    fn test_campaign_glb_path_rejects_files_outside_assets() {
        let dir = tempfile::tempdir().unwrap();
        let campaign = dir.path().join("campaign");
        std::fs::create_dir_all(campaign.join("assets")).unwrap();
        std::fs::write(dir.path().join("outside.glb"), b"x").unwrap();
        std::fs::write(campaign.join("loose.glb"), b"x").unwrap();

        for picked in [
            dir.path().join("outside.glb"),
            campaign.join("loose.glb"),
            campaign.join("assets/../../outside.glb"),
        ] {
            assert!(matches!(
                campaign_glb_path(&campaign, &picked),
                Err(MeshEditError::OutsideAssets(_))
            ));
        }
        assert!(matches!(
            campaign_glb_path(&campaign, &campaign.join("assets/a.png")),
            Err(MeshEditError::NotGlb(_))
        ));
    }

    #[test]
    fn test_validate_mesh_edit_rejects_missing_scene_and_unsafe_path() {
        let dir = campaign_fixture();

        assert_eq!(validate_mesh_edit(&glb_definition(1), Some(&dir)), Ok(()));
        assert!(matches!(
            validate_mesh_edit(&glb_definition(2), Some(&dir)),
            Err(MeshEditError::Glb(MeshBoundsError::NoScene { .. }))
        ));
        let unsafe_path = CreatureDefinition {
            glb_path: Some("assets/../x.glb".to_string()),
            ..CreatureDefinition::default()
        };
        assert!(validate_mesh_edit(&unsafe_path, Some(&dir)).is_err());
        let zero_scale = CreatureDefinition {
            scale: 0.0,
            ..inline_definition()
        };
        assert!(matches!(
            validate_mesh_edit(&zero_scale, None),
            Err(MeshEditError::Invalid(_))
        ));
    }
}
