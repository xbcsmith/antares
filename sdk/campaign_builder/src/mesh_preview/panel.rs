// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! The egui mesh preview: view presets, mouse camera controls and caching.
//!
//! Geometry is reloaded only when the definition's meshes, GLB path, scene or a
//! referenced file changes. The image is redrawn only when the geometry,
//! placement, tint, eye height, camera or image size changes, and at half
//! resolution while the camera is being dragged.

use crate::mesh_bounds::{
    MeshBounds, PlacementContext, PlacementProfile, placement_profile, uses_glb,
};
use crate::mesh_preview::overlay::{ARROW_REACH, HALF_TILE, OverlayLabel, draw_overlays};
use crate::mesh_preview::raster::{
    Camera, Frame, Lighting, Projection, Vec3, add, cross, scale, sub,
};
use crate::mesh_preview::scene::{
    FileStamp, Geometry, TextureCache, applied_tint, place, referenced_files,
};
use crate::mesh_store::MeshKind;
use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
use antares::domain::world::DEFAULT_WALL_HEIGHT;
use antares::sdk::game_config::GameConfig;
use eframe::egui;
use std::f32::consts::FRAC_PI_2;
use std::path::{Path, PathBuf};

/// Width and height of the rendered preview in pixels.
pub const PREVIEW_SIZE: usize = 512;

/// Resolution divisor while the camera is dragged.
const DRAG_DIVISOR: usize = 2;

/// Smallest side of the displayed preview in points.
const MIN_DISPLAY_SIZE: f32 = 160.0;

const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(44, 46, 54);
const ORBIT_FOV: f32 = 0.8;
const DEFAULT_YAW: f32 = 0.6;
const DEFAULT_PITCH: f32 = 0.35;
const MAX_PITCH: f32 = 1.5;
const ORBIT_SPEED: f32 = 0.01;
const ZOOM_SPEED: f32 = 0.002;
const ZOOM_RANGE: (f32, f32) = (0.2, 20.0);

/// Camera presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewPreset {
    /// Parallel view of the front, looking along −Z.
    Front,
    /// Parallel view from +X.
    Side,
    /// Parallel view from above, with +Z (south) at the bottom.
    Top,
    /// Perspective view that can be rotated.
    #[default]
    Orbit,
}

impl ViewPreset {
    /// All presets in button order.
    pub const ALL: [Self; 4] = [Self::Front, Self::Side, Self::Top, Self::Orbit];

    /// Button label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "Front",
            Self::Side => "Side",
            Self::Top => "Top",
            Self::Orbit => "Orbit",
        }
    }
}

/// Where the preview camera is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewState {
    /// Selected preset.
    pub preset: ViewPreset,
    /// Orbit angle about Y in radians.
    pub yaw: f32,
    /// Orbit angle above the floor in radians.
    pub pitch: f32,
    /// Magnification.
    pub zoom: f32,
    /// Offset of the look-at point.
    pub pan: Vec3,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            preset: ViewPreset::Orbit,
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
            zoom: 1.0,
            pan: [0.0; 3],
        }
    }
}

impl ViewState {
    /// Rotates the view. Dragging a parallel preset continues from its angle in
    /// the orbit view.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::mesh_preview::panel::{ViewPreset, ViewState};
    ///
    /// let mut view = ViewState { preset: ViewPreset::Front, ..ViewState::default() };
    /// view.orbit(0.5, 0.0);
    /// assert_eq!((view.preset, view.yaw), (ViewPreset::Orbit, 0.5));
    /// ```
    pub fn orbit(&mut self, delta_yaw: f32, delta_pitch: f32) {
        let angles = match self.preset {
            ViewPreset::Front => Some((0.0, 0.0)),
            ViewPreset::Side => Some((FRAC_PI_2, 0.0)),
            ViewPreset::Top => Some((0.0, MAX_PITCH)),
            ViewPreset::Orbit => None,
        };
        if let Some((yaw, pitch)) = angles {
            self.yaw = yaw;
            self.pitch = pitch;
            self.preset = ViewPreset::Orbit;
        }
        self.yaw += delta_yaw;
        self.pitch = (self.pitch + delta_pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Multiplies the magnification, within limits.
    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
    }

    /// The camera that frames `content`, and the world height half the image
    /// spans at the look-at point.
    pub fn camera(&self, content: &MeshBounds) -> (Camera, f32) {
        let center: Vec3 = std::array::from_fn(|i| (content.min[i] + content.max[i]) * 0.5);
        let half = scale(sub(content.max, content.min), 0.5);
        let radius = (half[0] * half[0] + half[1] * half[1] + half[2] * half[2])
            .sqrt()
            .max(0.1);
        let target = add(center, self.pan);
        let (back, up) = match self.preset {
            ViewPreset::Front => ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ViewPreset::Side => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ViewPreset::Top => ([0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
            ViewPreset::Orbit => {
                let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
                let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
                (
                    [cos_pitch * sin_yaw, sin_pitch, cos_pitch * cos_yaw],
                    [0.0, 1.0, 0.0],
                )
            }
        };
        let forward = scale(back, -1.0);
        if self.preset == ViewPreset::Orbit {
            let distance = radius / (ORBIT_FOV * 0.5).sin() / self.zoom;
            let camera = Camera::new(
                add(target, scale(back, distance)),
                forward,
                up,
                Projection::Perspective { fov_y: ORBIT_FOV },
            );
            (camera, distance * (ORBIT_FOV * 0.5).tan())
        } else {
            let right = cross(forward, up);
            let extent = |axis: Vec3| (0..3).map(|i| (axis[i] * half[i]).abs()).sum::<f32>();
            let half_height = extent(right).max(extent(up)).max(0.1) * 1.1 / self.zoom;
            let camera = Camera::new(
                add(target, scale(back, radius * 4.0)),
                forward,
                up,
                Projection::Orthographic { half_height },
            );
            (camera, half_height)
        }
    }
}

/// The tile, wall and eye references together with the placed mesh.
fn content_bounds(geometry: &Geometry, profile: &PlacementProfile, eye_height: f32) -> MeshBounds {
    let mut content = MeshBounds {
        min: [-HALF_TILE, 0.0, -HALF_TILE],
        max: [HALF_TILE, DEFAULT_WALL_HEIGHT.max(eye_height), ARROW_REACH],
    };
    if let Some(model) = geometry.bounds() {
        // All eight corners: a yaw turns the box, so two opposite corners no
        // longer span it.
        for corner in 0..8 {
            let point = place(
                std::array::from_fn(|axis| {
                    if corner & (1 << axis) == 0 {
                        model.min[axis]
                    } else {
                        model.max[axis]
                    }
                }),
                profile,
            );
            for (axis, value) in point.into_iter().enumerate() {
                content.min[axis] = content.min[axis].min(value);
                content.max[axis] = content.max[axis].max(value);
            }
        }
    }
    content
}

/// What to preview.
#[derive(Debug, Clone, Copy)]
pub struct PreviewRequest<'a> {
    /// Open campaign, used to read GLB files, textures and `config.ron`.
    pub campaign_dir: Option<&'a Path>,
    /// Which kind of mesh this is.
    pub kind: MeshKind,
    /// The definition, including unsaved edits.
    pub definition: &'a CreatureDefinition,
    /// Placement data that affects size and height.
    pub placement: PlacementContext,
    /// Tint of the furniture or landscape using the mesh.
    pub context_tint: Option<[f32; 3]>,
}

/// Loaded geometry and what it was built from.
#[derive(Debug)]
struct CachedGeometry {
    campaign_dir: Option<PathBuf>,
    kind: MeshKind,
    glb: Option<(Option<String>, usize)>,
    meshes: Vec<MeshDefinition>,
    transforms: Vec<MeshTransform>,
    files: Vec<(PathBuf, Option<FileStamp>)>,
    result: Result<Geometry, String>,
}

fn glb_source(definition: &CreatureDefinition) -> Option<(Option<String>, usize)> {
    uses_glb(definition).then(|| (definition.glb_path.clone(), definition.glb_scene_index))
}

impl CachedGeometry {
    fn is_current(&self, request: &PreviewRequest<'_>) -> bool {
        let definition = request.definition;
        self.kind == request.kind
            && self.campaign_dir.as_deref() == request.campaign_dir
            && self.glb == glb_source(definition)
            && self.meshes == definition.meshes
            && self.transforms == definition.mesh_transforms
            && self
                .files
                .iter()
                .all(|(path, stamp)| FileStamp::of(path) == *stamp)
    }
}

/// Everything the image depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Signature {
    generation: usize,
    profile: PlacementProfile,
    tint: [f32; 3],
    eye_height: f32,
    view: ViewState,
    size: usize,
}

/// The campaign's camera eye height, re-read when `config.ron` changes.
#[derive(Debug, Default)]
struct EyeHeight {
    source: Option<(PathBuf, Option<FileStamp>)>,
    value: f32,
    warning: Option<String>,
}

impl EyeHeight {
    fn get(&mut self, campaign_dir: Option<&Path>) -> f32 {
        let default = || GameConfig::default().camera.eye_height;
        let Some(dir) = campaign_dir else {
            self.source = None;
            self.warning = None;
            return default();
        };
        let path = dir.join("config.ron");
        let source = (path.clone(), FileStamp::of(&path));
        if self.source.as_ref() != Some(&source) {
            match GameConfig::load_or_default(&path) {
                Ok(config) => {
                    self.value = config.camera.eye_height;
                    self.warning = None;
                }
                Err(error) => {
                    self.value = default();
                    self.warning = Some(format!("Using the default eye height: {error}"));
                }
            }
            self.source = Some(source);
        }
        self.value
    }
}

/// State of one mesh preview.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::PlacementContext;
/// use campaign_builder::mesh_preview::{MeshPreview, PreviewRequest};
/// use campaign_builder::mesh_store::MeshKind;
///
/// let definition = CreatureDefinition::default();
/// let request = PreviewRequest {
///     campaign_dir: None,
///     kind: MeshKind::Object,
///     definition: &definition,
///     placement: PlacementContext::default(),
///     context_tint: None,
/// };
/// // There is nothing to draw, so the preview reports why.
/// assert!(MeshPreview::default().update(&request, 64).is_err());
/// ```
#[derive(Default)]
pub struct MeshPreview {
    /// Camera position.
    pub view: ViewState,
    textures: TextureCache,
    geometry: Option<CachedGeometry>,
    generation: usize,
    eye_height: EyeHeight,
    rendered: Option<Signature>,
    labels: Vec<OverlayLabel>,
    texture: Option<egui::TextureHandle>,
}

impl std::fmt::Debug for MeshPreview {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MeshPreview")
            .field("view", &self.view)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl MeshPreview {
    /// Forgets the loaded mesh and restores the default view.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Redraws the preview at `size` × `size` pixels if anything it shows has
    /// changed, and returns the new image in that case.
    ///
    /// # Errors
    ///
    /// Returns the reason when the mesh cannot be shown, for example a missing
    /// GLB file.
    pub fn update(
        &mut self,
        request: &PreviewRequest<'_>,
        size: usize,
    ) -> Result<Option<Frame>, String> {
        if !self
            .geometry
            .as_ref()
            .is_some_and(|cached| cached.is_current(request))
        {
            self.load(request);
        }
        let eye_height = self.eye_height.get(request.campaign_dir);
        let Some(cached) = &self.geometry else {
            return Err("nothing to preview".to_string());
        };
        let geometry = match &cached.result {
            Ok(geometry) => geometry,
            Err(error) => {
                self.rendered = None;
                return Err(error.clone());
            }
        };
        let signature = Signature {
            generation: self.generation,
            profile: placement_profile(request.kind, request.definition, &request.placement),
            tint: applied_tint(request.kind, request.definition, request.context_tint),
            eye_height,
            view: self.view,
            size,
        };
        if self.rendered == Some(signature) {
            return Ok(None);
        }
        let content = content_bounds(geometry, &signature.profile, eye_height);
        let (camera, _) = signature.view.camera(&content);
        let mut frame = Frame::new(size, size, BACKGROUND);
        geometry.draw(
            &mut frame,
            &camera,
            &signature.profile,
            signature.tint,
            Lighting::default(),
        );
        self.labels = draw_overlays(&mut frame, &camera, eye_height);
        self.rendered = Some(signature);
        Ok(Some(frame))
    }

    fn load(&mut self, request: &PreviewRequest<'_>) {
        let definition = request.definition;
        // Stamps are taken before reading, so a file changing meanwhile is
        // loaded again.
        let files = referenced_files(request.campaign_dir, definition)
            .into_iter()
            .map(|path| {
                let stamp = FileStamp::of(&path);
                (path, stamp)
            })
            .collect();
        let result = Geometry::load(
            request.campaign_dir,
            request.kind,
            definition,
            &mut self.textures,
        )
        .map_err(|error| error.to_string());
        self.generation += 1;
        self.geometry = Some(CachedGeometry {
            campaign_dir: request.campaign_dir.map(Path::to_path_buf),
            kind: request.kind,
            glb: glb_source(definition),
            meshes: definition.meshes.clone(),
            transforms: definition.mesh_transforms.clone(),
            files,
            result,
        });
    }

    /// Applies drag and scroll input. Returns whether the camera is being
    /// dragged.
    fn handle_input(&mut self, ui: &egui::Ui, response: &egui::Response, side: f32) -> bool {
        if response.dragged() {
            let delta = response.drag_delta();
            if ui.input(|i| i.modifiers.shift) {
                self.pan_by(delta, side);
            } else {
                self.view
                    .orbit(-delta.x * ORBIT_SPEED, delta.y * ORBIT_SPEED);
            }
        }
        if response.hovered() {
            // Taken so the surrounding scroll area does not move as well.
            let scroll = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta));
            if scroll.y != 0.0 {
                self.view.zoom_by((scroll.y * ZOOM_SPEED).exp());
                ui.ctx().request_repaint();
            }
        }
        if response.drag_stopped() {
            // Redraw at full resolution.
            ui.ctx().request_repaint();
        }
        response.dragged()
    }

    fn pan_by(&mut self, delta: egui::Vec2, side: f32) {
        let Some(signature) = self.rendered else {
            return;
        };
        let Some(Ok(geometry)) = self.geometry.as_ref().map(|c| &c.result) else {
            return;
        };
        let content = content_bounds(geometry, &signature.profile, signature.eye_height);
        let (camera, half_height) = self.view.camera(&content);
        let (right, up) = camera.image_axes();
        let per_point = 2.0 * half_height / side;
        self.view.pan = add(
            self.view.pan,
            add(
                scale(right, -delta.x * per_point),
                scale(up, delta.y * per_point),
            ),
        );
    }

    /// Renders the view buttons, the image with its labels, and notes about
    /// what is shown.
    pub fn show(&mut self, ui: &mut egui::Ui, request: &PreviewRequest<'_>) {
        ui.horizontal_wrapped(|ui| {
            for preset in ViewPreset::ALL {
                ui.push_id(preset.label(), |ui| {
                    if ui
                        .selectable_label(self.view.preset == preset, preset.label())
                        .clicked()
                    {
                        self.view.preset = preset;
                        self.view.pan = [0.0; 3];
                        ui.ctx().request_repaint();
                    }
                });
            }
            if ui.button("Reset view").clicked() {
                self.view = ViewState::default();
                ui.ctx().request_repaint();
            }
        });

        let side = ui
            .available_width()
            .clamp(MIN_DISPLAY_SIZE, PREVIEW_SIZE as f32);
        let (rect, response) =
            ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click_and_drag());
        let dragging = self.handle_input(ui, &response, side);
        let size = if dragging {
            PREVIEW_SIZE / DRAG_DIVISOR
        } else {
            PREVIEW_SIZE
        };

        match self.update(request, size) {
            Ok(Some(frame)) => match &mut self.texture {
                Some(texture) => texture.set(frame.into_image(), egui::TextureOptions::LINEAR),
                None => {
                    self.texture = Some(ui.ctx().load_texture(
                        "mesh_preview_image",
                        frame.into_image(),
                        egui::TextureOptions::LINEAR,
                    ));
                }
            },
            Ok(None) => {}
            Err(reason) => {
                show_placeholder(ui, rect, &reason);
                return;
            }
        }
        self.paint(ui, rect);
        self.show_notes(ui, request);
    }

    fn paint(&self, ui: &egui::Ui, rect: egui::Rect) {
        let (Some(texture), Some(signature)) = (&self.texture, &self.rendered) else {
            return;
        };
        let painter = ui.painter_at(rect);
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        let points_per_pixel = rect.width() / signature.size as f32;
        for label in &self.labels {
            let [x, y] = label.position;
            painter.text(
                rect.min + egui::vec2(x, y) * points_per_pixel,
                egui::Align2::LEFT_BOTTOM,
                &label.text,
                egui::FontId::proportional(11.0),
                label.color,
            );
        }
    }

    fn show_notes(&self, ui: &mut egui::Ui, request: &PreviewRequest<'_>) {
        let Some(Ok(geometry)) = self.geometry.as_ref().map(|c| &c.result) else {
            return;
        };
        ui.label(
            egui::RichText::new(format!(
                "{} triangles · drag to orbit, Shift-drag to pan, scroll to zoom",
                geometry.triangle_count()
            ))
            .weak()
            .small(),
        );
        if uses_glb(request.definition) && request.definition.color_tint.is_some() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "The game does not apply the color tint to GLB meshes.",
            );
        }
        let warnings = geometry.warnings.iter().chain(&self.eye_height.warning);
        for (index, warning) in warnings.enumerate() {
            ui.push_id(index, |ui| {
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            });
        }
    }
}

/// Fills the preview area with the reason nothing can be shown.
fn show_placeholder(ui: &egui::Ui, rect: egui::Rect, reason: &str) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, BACKGROUND);
    let text = painter.layout(
        format!("No preview\n{reason}"),
        egui::FontId::proportional(13.0),
        egui::Color32::LIGHT_GRAY,
        rect.width() - 24.0,
    );
    painter.galley(
        rect.center() - text.size() * 0.5,
        text,
        egui::Color32::LIGHT_GRAY,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_bounds::{model_bounds, snap_y_offset};
    use eframe::egui::Color32;

    fn campaign_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/test_campaign")
    }

    fn glb(name: &str) -> CreatureDefinition {
        CreatureDefinition {
            glb_path: Some(format!("assets/meshes/objects/{name}")),
            ..CreatureDefinition::default()
        }
    }

    fn request<'a>(dir: &'a Path, definition: &'a CreatureDefinition) -> PreviewRequest<'a> {
        PreviewRequest {
            campaign_dir: Some(dir),
            kind: MeshKind::Object,
            definition,
            placement: PlacementContext::default(),
            context_tint: None,
        }
    }

    /// A wavy sheet of `2 * cells * cells` textured triangles facing +Z.
    fn sheet(cells: u32) -> CreatureDefinition {
        let step = 1.0 / cells as f32;
        let mut vertices = Vec::new();
        let mut uvs = Vec::new();
        for row in 0..=cells {
            for column in 0..=cells {
                let (u, v) = (column as f32 * step, row as f32 * step);
                vertices.push([u - 0.5, v * 2.0, (u * 20.0).sin() * 0.05]);
                uvs.push([u, 1.0 - v]);
            }
        }
        let mut indices = Vec::new();
        for row in 0..cells {
            for column in 0..cells {
                let a = row * (cells + 1) + column;
                let b = a + cells + 1;
                indices.extend([a, a + 1, b + 1, a, b + 1, b]);
            }
        }
        CreatureDefinition {
            meshes: vec![MeshDefinition {
                name: None,
                vertices,
                indices,
                normals: None,
                uvs: Some(uvs),
                color: [1.0; 4],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: Some("assets/skin.png".to_string()),
            }],
            mesh_transforms: vec![MeshTransform::identity()],
            ..CreatureDefinition::default()
        }
    }

    fn sheet_campaign() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        image::RgbaImage::from_fn(512, 512, |x, y| image::Rgba([x as u8, y as u8, 128, 255]))
            .save(dir.path().join("assets/skin.png"))
            .unwrap();
        dir
    }

    #[test]
    fn test_snapped_mesh_rests_on_the_floor_line() {
        let dir = campaign_fixture();
        let mut definition = glb("two_scenes.glb");
        definition.glb_scene_index = 1;
        definition.glb_y_offset = snap_y_offset(&model_bounds(Some(&dir), &definition).unwrap());
        let geometry = Geometry::load(
            Some(&dir),
            MeshKind::Object,
            &definition,
            &mut TextureCache::default(),
        )
        .unwrap();
        let profile =
            placement_profile(MeshKind::Object, &definition, &PlacementContext::default());
        let view = ViewState {
            preset: ViewPreset::Front,
            ..ViewState::default()
        };
        let (camera, _) = view.camera(&content_bounds(&geometry, &profile, 0.6));
        let mut frame = Frame::new(200, 200, Color32::BLACK);

        geometry.draw(&mut frame, &camera, &profile, [1.0; 3], Lighting::UNLIT);

        let floor = camera.project([0.0, 0.0, 0.0], [200, 200]).unwrap()[1];
        let lowest = (0..200)
            .rev()
            .find(|&y| (0..200).any(|x| frame.pixel(x, y) != Color32::BLACK))
            .expect("the mesh is visible");
        assert!(
            (lowest as f32 + 1.0 - floor).abs() <= 1.0,
            "{lowest} vs {floor}"
        );
    }

    #[test]
    fn test_unchanged_preview_is_not_redrawn() {
        let dir = campaign_fixture();
        let mut definition = glb("two_scenes.glb");
        let mut preview = MeshPreview::default();

        assert!(
            preview
                .update(&request(&dir, &definition), 64)
                .unwrap()
                .is_some()
        );
        assert!(
            preview
                .update(&request(&dir, &definition), 64)
                .unwrap()
                .is_none()
        );

        definition.scale = 0.5;
        assert!(
            preview
                .update(&request(&dir, &definition), 64)
                .unwrap()
                .is_some()
        );
        preview.view.orbit(0.1, 0.0);
        assert!(
            preview
                .update(&request(&dir, &definition), 64)
                .unwrap()
                .is_some()
        );
        assert!(
            preview
                .update(&request(&dir, &definition), 32)
                .unwrap()
                .is_some()
        );
        // None of those changes needed the file again.
        assert_eq!(preview.generation, 1);

        definition.glb_scene_index = 1;
        assert!(
            preview
                .update(&request(&dir, &definition), 32)
                .unwrap()
                .is_some()
        );
        assert_eq!(preview.generation, 2);
    }

    #[test]
    fn test_changed_texture_file_is_reloaded() {
        let dir = sheet_campaign();
        let definition = sheet(1);
        let mut preview = MeshPreview::default();
        preview
            .update(&request(dir.path(), &definition), 32)
            .unwrap();

        std::fs::write(dir.path().join("assets/skin.png"), b"broken").unwrap();

        assert!(
            preview
                .update(&request(dir.path(), &definition), 32)
                .unwrap()
                .is_some()
        );
        assert_eq!(preview.generation, 2);
    }

    #[test]
    fn test_eye_height_comes_from_the_campaign_config() {
        let mut eye = EyeHeight::default();
        let dir = tempfile::tempdir().unwrap();
        let mut config = GameConfig::default();
        config.camera.eye_height = 1.25;
        let text = ron::to_string(&config).unwrap();
        std::fs::write(dir.path().join("config.ron"), text).unwrap();

        assert_eq!(eye.get(Some(dir.path())), 1.25);

        std::fs::write(dir.path().join("config.ron"), "broken").unwrap();
        assert_eq!(
            eye.get(Some(dir.path())),
            GameConfig::default().camera.eye_height
        );
        assert!(eye.warning.is_some());
    }

    #[test]
    fn test_missing_glb_shows_a_placeholder_without_panicking() {
        let dir = campaign_fixture();
        let definition = glb("missing.glb");
        let mut preview = MeshPreview::default();
        assert!(preview.update(&request(&dir, &definition), 64).is_err());

        let ctx = egui::Context::default();
        for definition in [definition, glb("two_scenes.glb")] {
            let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    preview.show(ui, &request(&dir, &definition));
                });
            });
        }
        assert!(preview.texture.is_some());
    }

    #[test]
    fn test_every_triangle_is_drawn() {
        let dir = sheet_campaign();
        // More than the 20,000 triangles the old preview sampled.
        let definition = sheet(150);
        let geometry = Geometry::load(
            Some(dir.path()),
            MeshKind::Object,
            &definition,
            &mut TextureCache::default(),
        )
        .unwrap();
        let profile =
            placement_profile(MeshKind::Object, &definition, &PlacementContext::default());
        let (camera, _) = ViewState::default().camera(&content_bounds(&geometry, &profile, 0.6));
        let mut frame = Frame::new(64, 64, Color32::BLACK);

        let drawn = geometry.draw(&mut frame, &camera, &profile, [1.0; 3], Lighting::default());

        assert_eq!(drawn, 2 * 150 * 150);
        assert_eq!(drawn, geometry.triangle_count());
    }

    /// Run with `cargo test --release -p campaign_builder -- --ignored
    /// preview_timing --nocapture`.
    #[test]
    #[ignore = "timing measurement; run in release mode"]
    fn test_preview_timing_150k_triangles_under_100ms() {
        let dir = sheet_campaign();
        let definition = sheet(274);
        let mut preview = MeshPreview::default();
        preview.view.zoom = 2.0;
        preview
            .update(&request(dir.path(), &definition), 8)
            .unwrap();
        let mut worst = std::time::Duration::ZERO;
        for preset in ViewPreset::ALL {
            preview.view.preset = preset;
            let start = std::time::Instant::now();
            let frame = preview
                .update(&request(dir.path(), &definition), PREVIEW_SIZE)
                .unwrap();
            let elapsed = start.elapsed();
            assert!(frame.is_some());
            println!("{}: {elapsed:?}", preset.label());
            worst = worst.max(elapsed);
        }
        assert!(worst.as_millis() < 100, "slowest frame took {worst:?}");
    }
}
