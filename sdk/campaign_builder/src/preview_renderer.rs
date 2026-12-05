// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! 3D preview renderer for creature visualization in the campaign builder
//!
//! This module provides an embedded Bevy rendering context that displays
//! procedurally-generated creature meshes in real-time within an egui panel.
//!
//! # Architecture
//!
//! The preview renderer uses a separate Bevy app instance that renders to a
//! texture, which is then displayed in an egui image widget. This provides:
//!
//! - Real-time mesh updates as the user edits creature properties
//! - Camera controls (orbit, zoom, pan)
//! - Grid and axis helpers for spatial reference
//! - Lighting to visualize mesh geometry
//!
//! # Examples
//!
//! ```no_run
//! use campaign_builder::preview_renderer::PreviewRenderer;
//! use antares::domain::visual::CreatureDefinition;
//!
//! let mut renderer = PreviewRenderer::new();
//!
//! // Update the creature being previewed
//! let creature = CreatureDefinition {
//!     id: 1,
//!     name: "Test Creature".to_string(),
//!     meshes: vec![],
//!     mesh_transforms: vec![],
//!     scale: 1.0,
//!     color_tint: None,
//!     glb_path: None,
//!     glb_y_offset: 0.0,
//!     glb_scene_index: 0,
//! };
//! renderer.update_creature(Some(creature));
//!
//! // Render preview in egui context
//! // ui.add(renderer.ui_widget());
//! ```

use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Camera control mode for the 3D preview
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CameraMode {
    /// Orbit around target point
    #[default]
    Orbit,
    /// Free-look camera (not yet implemented)
    FreeLook,
}

/// State for the 3D preview camera
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraState {
    /// Camera control mode
    pub mode: CameraMode,

    /// Distance from target point
    pub distance: f32,

    /// Azimuth angle (rotation around Y axis) in radians
    pub azimuth: f32,

    /// Elevation angle (up/down) in radians
    pub elevation: f32,

    /// Target point the camera looks at
    pub target: [f32; 3],

    /// Field of view in degrees
    pub fov: f32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            mode: CameraMode::Orbit,
            distance: 5.0,
            azimuth: 0.785,   // 45 degrees
            elevation: 0.524, // 30 degrees
            target: [0.0, 0.0, 0.0],
            fov: 60.0,
        }
    }
}

impl CameraState {
    /// Calculate camera position from orbital parameters
    pub fn position(&self) -> [f32; 3] {
        let x = self.target[0] + self.distance * self.elevation.cos() * self.azimuth.sin();
        let y = self.target[1] + self.distance * self.elevation.sin();
        let z = self.target[2] + self.distance * self.elevation.cos() * self.azimuth.cos();
        [x, y, z]
    }

    /// Orbit the camera by delta angles
    pub fn orbit(&mut self, delta_azimuth: f32, delta_elevation: f32) {
        self.azimuth += delta_azimuth;
        self.elevation = (self.elevation + delta_elevation).clamp(-1.57, 1.57); // Clamp to ±90°
    }

    /// Zoom the camera in or out
    pub fn zoom(&mut self, delta: f32) {
        self.distance = (self.distance + delta).max(0.1);
    }

    /// Pan the camera (move target point)
    pub fn pan(&mut self, delta_x: f32, delta_y: f32) {
        // Transform delta based on camera orientation
        let right_x = self.azimuth.cos();
        let right_z = -self.azimuth.sin();

        self.target[0] += delta_x * right_x;
        self.target[2] += delta_x * right_z;
        self.target[1] += delta_y;
    }

    /// Reset camera to default position
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Preview renderer options
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewOptions {
    /// Show grid helper
    pub show_grid: bool,

    /// Show axis helpers (X=red, Y=green, Z=blue)
    pub show_axes: bool,

    /// Show wireframe overlay
    pub show_wireframe: bool,

    /// Show normals as lines
    pub show_normals: bool,

    /// Background color [r, g, b, a]
    pub background_color: [f32; 4],

    /// Enable lighting
    pub enable_lighting: bool,

    /// Render resolution (width, height)
    pub resolution: (u32, u32),

    /// Maximum number of triangles to paint per preview frame.
    ///
    /// Dense imported meshes can contain far more triangles than egui's
    /// immediate-mode painter can comfortably submit every frame. This budget
    /// keeps the UI responsive by drawing an approximate preview instead of
    /// exhausting the frame on every triangle.
    pub max_preview_triangles: usize,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            show_grid: true,
            show_axes: true,
            show_wireframe: false,
            show_normals: false,
            background_color: [0.2, 0.2, 0.25, 1.0],
            enable_lighting: true,
            resolution: (512, 512),
            max_preview_triangles: 20_000,
        }
    }
}

struct ProjectedMeshCacheEntry {
    signature: u64,
    projected: Vec<egui::Pos2>,
}

struct MeshWireframeDrawParams<'a> {
    painter: &'a egui::Painter,
    rect: egui::Rect,
    mesh_idx: usize,
    mesh: &'a MeshDefinition,
    transform: &'a MeshTransform,
    global_scale: f32,
    camera: &'a CameraState,
    is_selected: bool,
}

/// 3D preview renderer for creatures
///
/// This renderer manages a separate rendering context (conceptually a Bevy app)
/// that renders creature meshes to a texture for display in egui.
///
/// # Note
///
/// This is a simplified implementation that does not actually
/// spawn a full Bevy app (to avoid complexity with nested event loops).
/// Instead, it provides the state management and will render using egui's
/// built-in painting primitives or a simple software rasterizer.
///
/// Future phases can integrate a true offscreen Bevy renderer using
/// render-to-texture techniques.
pub struct PreviewRenderer {
    /// Current creature being previewed
    creature: Arc<Mutex<Option<CreatureDefinition>>>,

    /// Camera state
    pub camera: CameraState,

    /// Render options
    pub options: PreviewOptions,

    /// Needs redraw flag
    needs_update: bool,

    /// Currently selected mesh index for highlight rendering.
    selected_mesh_index: Option<usize>,

    /// Per-mesh visibility flags provided by editor state.
    mesh_visibility: Vec<bool>,

    /// Cached projected vertices by mesh index.
    projected_mesh_cache: RefCell<Vec<Option<ProjectedMeshCacheEntry>>>,

    /// Last mouse position for drag interactions
    _last_mouse_pos: Option<(f32, f32)>,

    /// Last render signature stored after calling `render_preview`.
    /// When this matches the current camera+needs_update signature, the
    /// expensive `render_preview` pass is skipped.
    last_rendered_signature: Option<u64>,

    /// Number of expensive preview render passes invoked during tests.
    #[cfg(test)]
    render_preview_call_count: usize,
}

impl Default for PreviewRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewRenderer {
    /// Create a new preview renderer
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::preview_renderer::PreviewRenderer;
    ///
    /// let renderer = PreviewRenderer::new();
    /// ```
    pub fn new() -> Self {
        Self {
            creature: Arc::new(Mutex::new(None)),
            camera: CameraState::default(),
            options: PreviewOptions::default(),
            needs_update: true,
            selected_mesh_index: None,
            mesh_visibility: Vec::new(),
            projected_mesh_cache: RefCell::new(Vec::new()),
            _last_mouse_pos: None,
            last_rendered_signature: None,
            #[cfg(test)]
            render_preview_call_count: 0,
        }
    }

    /// Update the creature being previewed
    ///
    /// This triggers a re-render on the next frame.
    ///
    /// # Arguments
    ///
    /// * `creature` - The creature definition to preview, or None to clear
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::preview_renderer::PreviewRenderer;
    /// use antares::domain::visual::CreatureDefinition;
    ///
    /// let mut renderer = PreviewRenderer::new();
    /// let creature = CreatureDefinition {
    ///     id: 1,
    ///     name: "Test".to_string(),
    ///     meshes: vec![],
    ///     mesh_transforms: vec![],
    ///     scale: 1.0,
    ///     color_tint: None,
    ///     glb_path: None,
    ///     glb_y_offset: 0.0,
    ///     glb_scene_index: 0,
    /// };
    /// renderer.update_creature(Some(creature));
    /// ```
    pub fn update_creature(&mut self, creature: Option<CreatureDefinition>) {
        if let Ok(mut locked) = self.creature.lock() {
            *locked = creature;
            self.projected_mesh_cache.borrow_mut().clear();
            self.needs_update = true;
        }
    }

    /// Get the current creature being previewed
    pub fn get_creature(&self) -> Option<CreatureDefinition> {
        self.creature.lock().ok().and_then(|c| c.clone())
    }

    /// Reset camera to default position
    pub fn reset_camera(&mut self) {
        self.camera.reset();
        self.needs_update = true;
    }

    /// Set selected mesh index used for highlight overlay.
    pub fn set_selected_mesh_index(&mut self, selected_mesh_index: Option<usize>) {
        if self.selected_mesh_index != selected_mesh_index {
            self.selected_mesh_index = selected_mesh_index;
            self.needs_update = true;
        }
    }

    /// Returns the selected mesh index used by preview rendering.
    pub fn selected_mesh_index(&self) -> Option<usize> {
        self.selected_mesh_index
    }

    /// Set per-mesh visibility flags used during rendering.
    pub fn set_mesh_visibility(&mut self, mesh_visibility: Vec<bool>) {
        if self.mesh_visibility != mesh_visibility {
            self.mesh_visibility = mesh_visibility;
            self.needs_update = true;
        }
    }

    /// Returns the current mesh visibility mask.
    pub fn mesh_visibility(&self) -> &[bool] {
        &self.mesh_visibility
    }

    /// Compute a hash that uniquely identifies the current render state.
    ///
    /// When this value matches `last_rendered_signature` and `needs_update` is
    /// `false`, the expensive `render_preview` drawing pass can be skipped.
    fn compute_render_signature(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        Self::hash_f32(&mut hasher, self.camera.distance);
        Self::hash_f32(&mut hasher, self.camera.azimuth);
        Self::hash_f32(&mut hasher, self.camera.elevation);
        Self::hash_f32(&mut hasher, self.camera.fov);
        for v in self.camera.target {
            Self::hash_f32(&mut hasher, v);
        }
        hasher.finish()
    }

    /// Show the preview renderer UI
    ///
    /// Renders the 3D preview and camera controls in an egui panel.
    ///
    /// # Arguments
    ///
    /// * `ui` - The egui UI context
    ///
    /// # Returns
    ///
    /// Returns true if the preview was interacted with (camera moved, etc.)
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;

        // Preview viewport
        let (response, painter) = ui.allocate_painter(
            egui::vec2(
                self.options.resolution.0 as f32,
                self.options.resolution.1 as f32,
            ),
            egui::Sense::click_and_drag(),
        );

        // Draw background
        painter.rect_filled(
            response.rect,
            0.0,
            egui::Color32::from_rgba_premultiplied(
                (self.options.background_color[0] * 255.0) as u8,
                (self.options.background_color[1] * 255.0) as u8,
                (self.options.background_color[2] * 255.0) as u8,
                (self.options.background_color[3] * 255.0) as u8,
            ),
        );

        // Handle mouse interaction for camera controls
        if response.dragged() {
            let delta = response.drag_delta();

            if ui.input(|i| i.modifiers.shift) {
                // Pan
                let pan_speed = 0.01;
                self.camera.pan(-delta.x * pan_speed, delta.y * pan_speed);
                changed = true;
                self.needs_update = true;
            } else {
                // Orbit
                let orbit_speed = 0.01;
                self.camera
                    .orbit(delta.x * orbit_speed, -delta.y * orbit_speed);
                changed = true;
                self.needs_update = true;
            }
        }

        // Handle scroll for zoom
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            self.camera.zoom(-scroll * 0.01);
            changed = true;
            self.needs_update = true;
        }

        // Render 3D preview only when camera or data changed
        let render_sig = self.compute_render_signature();
        let should_render = self.needs_update || self.last_rendered_signature != Some(render_sig);
        if should_render {
            #[cfg(test)]
            {
                self.render_preview_call_count += 1;
            }
            self.render_preview(&painter, response.rect);
            self.last_rendered_signature = Some(render_sig);
            self.needs_update = false;
        }

        // Show preview info overlay
        let builder = egui::UiBuilder::new().max_rect(response.rect);
        ui.scope_builder(builder, |ui| {
            ui.with_layout(
                egui::Layout::top_down(egui::Align::LEFT).with_cross_justify(false),
                |ui| {
                    ui.group(|ui| {
                        ui.set_width(200.0);
                        ui.label(
                            egui::RichText::new("Camera Controls")
                                .color(egui::Color32::WHITE)
                                .small(),
                        );
                        ui.label(
                            egui::RichText::new("Drag: Orbit")
                                .color(egui::Color32::LIGHT_GRAY)
                                .small(),
                        );
                        ui.label(
                            egui::RichText::new("Shift+Drag: Pan")
                                .color(egui::Color32::LIGHT_GRAY)
                                .small(),
                        );
                        ui.label(
                            egui::RichText::new("Scroll: Zoom")
                                .color(egui::Color32::LIGHT_GRAY)
                                .small(),
                        );
                    });
                },
            );
        });

        changed
    }

    /// Render the 3D preview (simplified implementation)
    ///
    /// This renders a basic wireframe representation of the creature.
    /// Future phases will integrate full Bevy rendering.
    // Both unwraps are guarded by the preceding is_err()/is_none() early returns, so they cannot panic.
    #[allow(clippy::unwrap_used)]
    fn render_preview(&self, painter: &egui::Painter, rect: egui::Rect) {
        let creature_guard = self.creature.lock();
        if creature_guard.is_err() {
            return;
        }

        let creature_opt = creature_guard.unwrap();
        if creature_opt.is_none() {
            // Draw "No creature" text
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "No creature loaded",
                egui::FontId::proportional(16.0),
                egui::Color32::GRAY,
            );
            return;
        }

        let creature = creature_opt.as_ref().unwrap();

        // Draw grid if enabled
        if self.options.show_grid {
            self.draw_grid(painter, rect);
        }

        // Draw axes if enabled
        if self.options.show_axes {
            self.draw_axes(painter, rect);
        }

        // Draw creature meshes (simplified wireframe)
        let mut visible_mesh_count = 0usize;
        let mut visible_vertex_count = 0usize;
        let mut remaining_triangle_budget = self.options.max_preview_triangles;
        let mut drawn_triangle_count = 0usize;
        let mut skipped_triangle_count = 0usize;

        for (mesh_idx, mesh) in creature.meshes.iter().enumerate() {
            if !self.mesh_visibility.get(mesh_idx).copied().unwrap_or(true) {
                continue;
            }

            visible_mesh_count += 1;
            visible_vertex_count += mesh.vertices.len();

            let transform = creature
                .mesh_transforms
                .get(mesh_idx)
                .cloned()
                .unwrap_or_default();

            let is_selected = self.selected_mesh_index == Some(mesh_idx);

            let draw_params = MeshWireframeDrawParams {
                painter,
                rect,
                mesh_idx,
                mesh,
                transform: &transform,
                global_scale: creature.scale,
                camera: &self.camera,
                is_selected,
            };
            let (drawn, skipped) =
                self.draw_mesh_wireframe(draw_params, &mut remaining_triangle_budget);
            drawn_triangle_count += drawn;
            skipped_triangle_count += skipped;
        }

        // Draw mesh count info
        let info_text = if skipped_triangle_count > 0 {
            format!(
                "{} - {} visible meshes, {} visible vertices, {} / {} budgeted triangles drawn ({} skipped by preview budget)",
                creature.name,
                visible_mesh_count,
                visible_vertex_count,
                drawn_triangle_count,
                self.options.max_preview_triangles,
                skipped_triangle_count
            )
        } else {
            format!(
                "{} - {} visible meshes, {} visible vertices, {} / {} budgeted triangles drawn",
                creature.name,
                visible_mesh_count,
                visible_vertex_count,
                drawn_triangle_count,
                self.options.max_preview_triangles
            )
        };

        painter.text(
            egui::pos2(rect.min.x + 10.0, rect.max.y - 20.0),
            egui::Align2::LEFT_BOTTOM,
            info_text,
            egui::FontId::proportional(12.0),
            egui::Color32::WHITE,
        );
    }

    /// Draw grid helper
    fn draw_grid(&self, painter: &egui::Painter, rect: egui::Rect) {
        let grid_color = egui::Color32::from_rgba_premultiplied(100, 100, 100, 128);
        let center = rect.center();
        let spacing = 30.0;

        // Horizontal lines
        for i in -5..=5 {
            let y = center.y + i as f32 * spacing;
            painter.line_segment(
                [
                    egui::pos2(rect.min.x + 20.0, y),
                    egui::pos2(rect.max.x - 20.0, y),
                ],
                egui::Stroke::new(1.0_f32, grid_color),
            );
        }

        // Vertical lines
        for i in -5..=5 {
            let x = center.x + i as f32 * spacing;
            painter.line_segment(
                [
                    egui::pos2(x, rect.min.y + 20.0),
                    egui::pos2(x, rect.max.y - 20.0),
                ],
                egui::Stroke::new(1.0_f32, grid_color),
            );
        }
    }

    /// Draw axis helpers (X=red, Y=green, Z=blue)
    fn draw_axes(&self, painter: &egui::Painter, rect: egui::Rect) {
        let origin = egui::pos2(rect.min.x + 50.0, rect.max.y - 50.0);
        let axis_length = 30.0;

        // Project 3D axes to 2D screen space (simplified orthographic)
        let x_end = egui::pos2(origin.x + axis_length, origin.y);
        let y_end = egui::pos2(origin.x, origin.y - axis_length);
        let z_end = egui::pos2(origin.x - axis_length * 0.7, origin.y + axis_length * 0.7);

        // Draw axes
        painter.line_segment(
            [origin, x_end],
            egui::Stroke::new(2.0_f32, egui::Color32::RED),
        );
        painter.line_segment(
            [origin, y_end],
            egui::Stroke::new(2.0_f32, egui::Color32::GREEN),
        );
        painter.line_segment(
            [origin, z_end],
            egui::Stroke::new(2.0_f32, egui::Color32::BLUE),
        );

        // Draw labels
        painter.text(
            x_end + egui::vec2(5.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "X",
            egui::FontId::proportional(12.0),
            egui::Color32::RED,
        );
        painter.text(
            y_end + egui::vec2(0.0, -5.0),
            egui::Align2::CENTER_BOTTOM,
            "Y",
            egui::FontId::proportional(12.0),
            egui::Color32::GREEN,
        );
        painter.text(
            z_end + egui::vec2(-5.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            "Z",
            egui::FontId::proportional(12.0),
            egui::Color32::BLUE,
        );
    }

    fn hash_f32(hasher: &mut DefaultHasher, value: f32) {
        value.to_bits().hash(hasher);
    }

    fn projected_mesh_signature(
        rect: egui::Rect,
        mesh: &MeshDefinition,
        transform: &MeshTransform,
        global_scale: f32,
        camera: &CameraState,
    ) -> u64 {
        let mut hasher = DefaultHasher::new();

        Self::hash_f32(&mut hasher, rect.center().x);
        Self::hash_f32(&mut hasher, rect.center().y);
        Self::hash_f32(&mut hasher, global_scale);
        Self::hash_f32(&mut hasher, camera.distance);
        Self::hash_f32(&mut hasher, camera.azimuth);
        Self::hash_f32(&mut hasher, camera.elevation);
        Self::hash_f32(&mut hasher, camera.fov);
        for value in camera.target {
            Self::hash_f32(&mut hasher, value);
        }

        for value in transform.translation {
            Self::hash_f32(&mut hasher, value);
        }
        for value in transform.scale {
            Self::hash_f32(&mut hasher, value);
        }

        mesh.vertices.len().hash(&mut hasher);
        for vertex in &mesh.vertices {
            for value in vertex {
                Self::hash_f32(&mut hasher, *value);
            }
        }

        hasher.finish()
    }

    fn project_mesh_vertices(
        rect: egui::Rect,
        mesh: &MeshDefinition,
        transform: &MeshTransform,
        global_scale: f32,
        camera: &CameraState,
    ) -> Vec<egui::Pos2> {
        let center = rect.center();
        let distance = camera.distance.max(0.1);
        let fov_scale = (60.0 / camera.fov.max(1.0)).clamp(0.25, 4.0);
        let scale = (240.0 / distance) * global_scale * fov_scale;

        let azimuth_cos = camera.azimuth.cos();
        let azimuth_sin = camera.azimuth.sin();
        let elevation_cos = camera.elevation.cos();
        let elevation_sin = camera.elevation.sin();

        mesh.vertices
            .iter()
            .map(|v| {
                // Apply mesh transform.
                let x = v[0] * transform.scale[0] + transform.translation[0] - camera.target[0];
                let y = v[1] * transform.scale[1] + transform.translation[1] - camera.target[1];
                let z = v[2] * transform.scale[2] + transform.translation[2] - camera.target[2];

                // Rotate the mesh into camera orbit space so drag/orbit changes
                // visibly alter the preview projection.
                let orbit_x = x * azimuth_cos - z * azimuth_sin;
                let orbit_z = x * azimuth_sin + z * azimuth_cos;
                let orbit_y = y * elevation_cos - orbit_z * elevation_sin;

                let screen_x = center.x + orbit_x * scale;
                let screen_y = center.y - orbit_y * scale;

                egui::pos2(screen_x, screen_y)
            })
            .collect()
    }

    /// Draw mesh as wireframe (simplified 3D projection).
    ///
    /// Returns `(drawn_triangles, skipped_triangles)`.
    fn draw_mesh_wireframe(
        &self,
        params: MeshWireframeDrawParams<'_>,
        remaining_triangle_budget: &mut usize,
    ) -> (usize, usize) {
        // Simple orthographic-ish projection
        // TODO: use proper 3D rendering

        let MeshWireframeDrawParams {
            painter,
            rect,
            mesh_idx,
            mesh,
            transform,
            global_scale,
            camera,
            is_selected,
        } = params;

        let signature = Self::projected_mesh_signature(rect, mesh, transform, global_scale, camera);
        let mut projected_cache = self.projected_mesh_cache.borrow_mut();
        if projected_cache.len() <= mesh_idx {
            projected_cache.resize_with(mesh_idx + 1, || None);
        }

        let cache_entry =
            projected_cache[mesh_idx].get_or_insert_with(|| ProjectedMeshCacheEntry {
                signature,
                projected: Self::project_mesh_vertices(rect, mesh, transform, global_scale, camera),
            });

        if cache_entry.signature != signature {
            cache_entry.signature = signature;
            cache_entry.projected =
                Self::project_mesh_vertices(rect, mesh, transform, global_scale, camera);
        }

        let projected = &cache_entry.projected;

        // Draw mesh color as a filled polygon (if not too many triangles)
        let mesh_color = egui::Color32::from_rgba_premultiplied(
            (mesh.color[0] * 255.0) as u8,
            (mesh.color[1] * 255.0) as u8,
            (mesh.color[2] * 255.0) as u8,
            (mesh.color[3] * 128.0) as u8, // Semi-transparent
        );
        let selected_stroke = egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 165, 0));

        let mut drawn_triangles = 0usize;

        let triangle_count = mesh.indices.len() / 3;
        if triangle_count == 0 {
            return (0, 0);
        }

        if *remaining_triangle_budget == 0 {
            return (0, triangle_count);
        }

        let budget_for_mesh = (*remaining_triangle_budget).min(triangle_count);
        let sample_stride = triangle_count.div_ceil(budget_for_mesh).max(1);
        let sampled_triangle_count = triangle_count.div_ceil(sample_stride);
        let mut skipped_triangles = triangle_count.saturating_sub(sampled_triangle_count);

        // Draw sampled triangles across the whole mesh instead of drawing only
        // the first N triangles. Step over unsampled triangles directly so dense
        // previews do not still spend a frame scanning every triangle.
        for tri_start in (0..triangle_count * 3).step_by(sample_stride * 3) {
            if *remaining_triangle_budget == 0 {
                skipped_triangles += 1;
                continue;
            }

            let i0 = mesh.indices[tri_start] as usize;
            let i1 = mesh.indices[tri_start + 1] as usize;
            let i2 = mesh.indices[tri_start + 2] as usize;

            if i0 < projected.len() && i1 < projected.len() && i2 < projected.len() {
                let p0 = projected[i0];
                let p1 = projected[i1];
                let p2 = projected[i2];

                let min_x = p0.x.min(p1.x).min(p2.x);
                let max_x = p0.x.max(p1.x).max(p2.x);
                let min_y = p0.y.min(p1.y).min(p2.y);
                let max_y = p0.y.max(p1.y).max(p2.y);
                let triangle_bounds =
                    egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y));

                if !triangle_bounds.intersects(rect) {
                    continue;
                }

                *remaining_triangle_budget -= 1;
                drawn_triangles += 1;

                // Fill triangle
                let points = vec![p0, p1, p2];
                painter.add(egui::Shape::convex_polygon(
                    points,
                    mesh_color,
                    egui::Stroke::NONE,
                ));

                // Draw wireframe edges
                if self.options.show_wireframe {
                    painter
                        .line_segment([p0, p1], egui::Stroke::new(1.0_f32, egui::Color32::BLACK));
                    painter
                        .line_segment([p1, p2], egui::Stroke::new(1.0_f32, egui::Color32::BLACK));
                    painter
                        .line_segment([p2, p0], egui::Stroke::new(1.0_f32, egui::Color32::BLACK));
                }

                if is_selected {
                    painter.line_segment([p0, p1], selected_stroke);
                    painter.line_segment([p1, p2], selected_stroke);
                    painter.line_segment([p2, p0], selected_stroke);
                }
            }
        }

        (drawn_triangles, skipped_triangles)
    }

    /// Show preview options UI
    ///
    /// Displays controls for toggling grid, axes, wireframe, etc.
    pub fn show_options(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;

        ui.group(|ui| {
            ui.label(egui::RichText::new("Preview Options").strong());

            if ui
                .checkbox(&mut self.options.show_grid, "Show Grid")
                .changed()
            {
                changed = true;
                self.needs_update = true;
            }

            if ui
                .checkbox(&mut self.options.show_axes, "Show Axes")
                .changed()
            {
                changed = true;
                self.needs_update = true;
            }

            if ui
                .checkbox(&mut self.options.show_wireframe, "Show Wireframe")
                .changed()
            {
                changed = true;
                self.needs_update = true;
            }

            ui.separator();

            ui.label("Background Color");
            let mut bg_color = egui::Color32::from_rgba_premultiplied(
                (self.options.background_color[0] * 255.0) as u8,
                (self.options.background_color[1] * 255.0) as u8,
                (self.options.background_color[2] * 255.0) as u8,
                255,
            );

            if ui.color_edit_button_srgba(&mut bg_color).changed() {
                self.options.background_color = [
                    bg_color.r() as f32 / 255.0,
                    bg_color.g() as f32 / 255.0,
                    bg_color.b() as f32 / 255.0,
                    1.0,
                ];
                changed = true;
                self.needs_update = true;
            }

            ui.separator();

            if ui.button("Reset Camera").clicked() {
                self.reset_camera();
                changed = true;
            }
        });

        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preview_renderer_new() {
        let renderer = PreviewRenderer::new();
        assert!(renderer.get_creature().is_none());
        assert!(renderer.needs_update);
    }

    #[test]
    fn test_update_creature() {
        let mut renderer = PreviewRenderer::new();
        let creature = CreatureDefinition {
            id: 1,
            name: "Test Creature".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        };

        renderer.update_creature(Some(creature.clone()));
        let result = renderer.get_creature();
        assert!(result.is_some());
        assert_eq!(result.unwrap().name, "Test Creature");
    }

    #[test]
    fn test_camera_state_position() {
        let camera = CameraState::default();
        let pos = camera.position();
        assert_eq!(pos.len(), 3);
        // Position should be non-zero given default distance
        assert!(pos[0].abs() > 0.0 || pos[1].abs() > 0.0 || pos[2].abs() > 0.0);
    }

    #[test]
    fn test_camera_orbit() {
        let mut camera = CameraState::default();
        let initial_azimuth = camera.azimuth;

        camera.orbit(0.1, 0.0);
        assert!((camera.azimuth - (initial_azimuth + 0.1)).abs() < 0.001);
    }

    #[test]
    fn test_camera_zoom() {
        let mut camera = CameraState::default();
        let initial_distance = camera.distance;

        camera.zoom(-1.0);
        assert!((camera.distance - (initial_distance - 1.0)).abs() < 0.001);

        // Test minimum zoom
        camera.distance = 0.5;
        camera.zoom(-1.0);
        assert!(camera.distance >= 0.1);
    }

    #[test]
    fn test_camera_pan() {
        let mut camera = CameraState::default();
        let initial_target = camera.target;

        camera.pan(1.0, 0.5);
        assert_ne!(camera.target, initial_target);
    }

    #[test]
    fn test_camera_reset() {
        let mut camera = CameraState::default();
        camera.orbit(1.0, 0.5);
        camera.zoom(2.0);

        camera.reset();
        assert_eq!(camera.distance, CameraState::default().distance);
        assert_eq!(camera.azimuth, CameraState::default().azimuth);
    }

    #[test]
    fn test_preview_options_default() {
        let options = PreviewOptions::default();
        assert!(options.show_grid);
        assert!(options.show_axes);
        assert!(!options.show_wireframe);
        assert!(!options.show_normals);
        assert!(options.enable_lighting);
    }

    #[test]
    fn test_camera_elevation_clamp() {
        let mut camera = CameraState::default();

        // Try to orbit beyond limits
        camera.orbit(0.0, 10.0); // Large positive elevation
        assert!(camera.elevation <= 1.57);

        camera.orbit(0.0, -20.0); // Large negative elevation
        assert!(camera.elevation >= -1.57);
    }

    #[test]
    fn test_reset_camera() {
        let mut renderer = PreviewRenderer::new();
        renderer.camera.orbit(1.0, 0.5);
        renderer.camera.zoom(2.0);

        renderer.reset_camera();
        assert_eq!(renderer.camera.distance, CameraState::default().distance);
        assert!(renderer.needs_update);
    }

    #[test]
    fn test_preview_renderer_creature_clear() {
        let mut renderer = PreviewRenderer::new();
        let creature = CreatureDefinition {
            id: 1,
            name: "Test".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        };

        renderer.update_creature(Some(creature));
        assert!(renderer.get_creature().is_some());

        renderer.update_creature(None);
        assert!(renderer.get_creature().is_none());
    }

    #[test]
    fn test_preview_renderer_selected_mesh_round_trip() {
        let mut renderer = PreviewRenderer::new();
        assert_eq!(renderer.selected_mesh_index(), None);

        renderer.set_selected_mesh_index(Some(2));
        assert_eq!(renderer.selected_mesh_index(), Some(2));

        renderer.set_selected_mesh_index(None);
        assert_eq!(renderer.selected_mesh_index(), None);
    }

    #[test]
    fn test_preview_renderer_mesh_visibility_round_trip() {
        let mut renderer = PreviewRenderer::new();
        renderer.set_mesh_visibility(vec![true, false, true]);
        assert_eq!(renderer.mesh_visibility(), &[true, false, true]);
    }

    fn test_mesh() -> MeshDefinition {
        MeshDefinition {
            name: Some("Test Triangle".to_string()),
            vertices: vec![[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        }
    }

    #[test]
    fn test_project_mesh_vertices_responds_to_camera_distance() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let mesh = test_mesh();
        let transform = MeshTransform::identity();

        let near_camera = CameraState {
            distance: 2.0,
            ..Default::default()
        };

        let far_camera = CameraState {
            distance: 8.0,
            ..Default::default()
        };

        let near_projected =
            PreviewRenderer::project_mesh_vertices(rect, &mesh, &transform, 1.0, &near_camera);
        let far_projected =
            PreviewRenderer::project_mesh_vertices(rect, &mesh, &transform, 1.0, &far_camera);

        let center = rect.center();
        let near_radius = near_projected[0].distance(center);
        let far_radius = far_projected[0].distance(center);

        assert!(
            near_radius > far_radius,
            "closer camera distance should project vertices farther from center"
        );
    }

    #[test]
    fn test_projected_mesh_signature_changes_with_camera_distance() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let mesh = test_mesh();
        let transform = MeshTransform::identity();

        let near_camera = CameraState {
            distance: 2.0,
            ..Default::default()
        };

        let far_camera = CameraState {
            distance: 8.0,
            ..Default::default()
        };

        let near_signature =
            PreviewRenderer::projected_mesh_signature(rect, &mesh, &transform, 1.0, &near_camera);
        let far_signature =
            PreviewRenderer::projected_mesh_signature(rect, &mesh, &transform, 1.0, &far_camera);

        assert_ne!(
            near_signature, far_signature,
            "projection cache signature must include camera distance"
        );
    }

    #[test]
    fn test_draw_mesh_wireframe_respects_triangle_budget() {
        let renderer = PreviewRenderer::new();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let mesh = MeshDefinition {
            name: Some("Two Triangles".to_string()),
            vertices: vec![
                [-1.0, -1.0, 0.0],
                [1.0, -1.0, 0.0],
                [1.0, 1.0, 0.0],
                [-1.0, 1.0, 0.0],
            ],
            indices: vec![0, 1, 2, 2, 3, 0],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let transform = MeshTransform::identity();
        let ctx = egui::Context::default();

        let mut observed: Option<(usize, usize)> = None;
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let (_, painter) =
                    ui.allocate_painter(egui::vec2(400.0, 400.0), egui::Sense::hover());
                let params = MeshWireframeDrawParams {
                    painter: &painter,
                    rect,
                    mesh_idx: 0,
                    mesh: &mesh,
                    transform: &transform,
                    global_scale: 1.0,
                    camera: &renderer.camera,
                    is_selected: false,
                };
                let mut remaining_triangle_budget = 1;
                observed =
                    Some(renderer.draw_mesh_wireframe(params, &mut remaining_triangle_budget));
            });
        });

        let (drawn, skipped) = observed.expect("draw result should be captured");
        assert_eq!(drawn, 1);
        assert_eq!(skipped, 1);
    }

    #[test]
    fn test_preview_renderer_skips_render_when_signature_unchanged() {
        let mut renderer = PreviewRenderer::new();
        let creature = CreatureDefinition {
            id: 1,
            name: "Sig Test".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
        };
        renderer.update_creature(Some(creature));

        // needs_update starts true; first show should render and store signature.
        assert!(renderer.needs_update);
        assert!(renderer.last_rendered_signature.is_none());

        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                renderer.show(ui);
            });
        });

        let sig_after_first = renderer.last_rendered_signature;
        assert!(
            sig_after_first.is_some(),
            "Signature must be recorded after first render"
        );
        assert!(
            !renderer.needs_update,
            "needs_update must be cleared after render"
        );

        // Second show with identical camera and no needs_update must NOT re-render.
        let _ = ctx.run_ui(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                renderer.show(ui);
            });
        });

        assert_eq!(
            renderer.last_rendered_signature, sig_after_first,
            "Signature must be unchanged after a skipped render"
        );
        assert_eq!(
            renderer.render_preview_call_count, 1,
            "render_preview must be called only once for two identical frames"
        );
        assert!(
            !renderer.needs_update,
            "needs_update must remain false after skipped render"
        );
    }
}
