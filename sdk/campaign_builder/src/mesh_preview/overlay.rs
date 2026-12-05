// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! In-game size references drawn around a previewed mesh: the floor, the tile it
//! stands on, wall and eye height, and the front direction.
//!
//! The tile is 1.0 × 1.0 world units centered on the origin, with the floor at
//! Y = 0.

use crate::mesh_preview::raster::{Camera, Frame, Vec3};
use antares::domain::world::DEFAULT_WALL_HEIGHT;
use eframe::egui::Color32;

/// Half of a tile's width and depth.
pub const HALF_TILE: f32 = 0.5;

/// How far the front arrow reaches along +Z.
pub const ARROW_REACH: f32 = 0.95;

const FLOOR_FILL: Color32 = Color32::from_rgba_premultiplied(20, 30, 45, 110);
const GRID_COLOR: Color32 = Color32::from_rgb(95, 95, 105);
const TILE_COLOR: Color32 = Color32::from_rgb(235, 235, 235);
const WALL_COLOR: Color32 = Color32::from_rgb(230, 165, 70);
const EYE_COLOR: Color32 = Color32::from_rgb(90, 200, 235);
const FRONT_COLOR: Color32 = Color32::from_rgb(120, 220, 100);

/// Text to place over the finished image.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayLabel {
    /// Image coordinates in pixels.
    pub position: [f32; 2],
    /// Text of the label.
    pub text: String,
    /// Text color, matching its line.
    pub color: Color32,
}

/// The corners of the tile outline at height `y`.
fn tile_corners(y: f32) -> [Vec3; 4] {
    [
        [-HALF_TILE, y, -HALF_TILE],
        [HALF_TILE, y, -HALF_TILE],
        [HALF_TILE, y, HALF_TILE],
        [-HALF_TILE, y, HALF_TILE],
    ]
}

fn outline(frame: &mut Frame, camera: &Camera, y: f32, color: Color32) {
    let corners = tile_corners(y);
    for i in 0..4 {
        frame.draw_line(camera, corners[i], corners[(i + 1) % 4], color);
    }
}

/// Draws the references into `frame` after the mesh, so geometry hides the
/// parts behind it and geometry below the floor shows through the tinted floor.
/// Returns the labels to put on top.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_preview::overlay::draw_overlays;
/// use campaign_builder::mesh_preview::raster::{Camera, Frame, Projection};
/// use eframe::egui::Color32;
///
/// let camera = Camera::new(
///     [0.0, 1.0, 10.0],
///     [0.0, 0.0, -1.0],
///     [0.0, 1.0, 0.0],
///     Projection::Orthographic { half_height: 2.0 },
/// );
/// let mut frame = Frame::new(64, 64, Color32::BLACK);
/// let labels = draw_overlays(&mut frame, &camera, 0.6);
/// assert_eq!(labels.len(), 3);
/// ```
pub fn draw_overlays(frame: &mut Frame, camera: &Camera, eye_height: f32) -> Vec<OverlayLabel> {
    let floor = tile_corners(0.0);
    frame.blend_triangle(camera, [floor[0], floor[1], floor[2]], FLOOR_FILL);
    frame.blend_triangle(camera, [floor[0], floor[2], floor[3]], FLOOR_FILL);

    // Neighbouring tiles.
    for step in [-1.5_f32, -0.5, 0.5, 1.5] {
        frame.draw_line(camera, [step, 0.0, -1.5], [step, 0.0, 1.5], GRID_COLOR);
        frame.draw_line(camera, [-1.5, 0.0, step], [1.5, 0.0, step], GRID_COLOR);
    }
    outline(frame, camera, 0.0, TILE_COLOR);

    outline(frame, camera, DEFAULT_WALL_HEIGHT, WALL_COLOR);
    for corner in tile_corners(0.0) {
        frame.draw_line(
            camera,
            corner,
            [corner[0], DEFAULT_WALL_HEIGHT, corner[2]],
            WALL_COLOR,
        );
    }
    outline(frame, camera, eye_height, EYE_COLOR);

    let tip = [0.0, 0.0, ARROW_REACH];
    frame.draw_line(camera, [0.0, 0.0, HALF_TILE], tip, FRONT_COLOR);
    for side in [-0.12, 0.12] {
        frame.draw_line(camera, [side, 0.0, ARROW_REACH - 0.15], tip, FRONT_COLOR);
    }

    let size = frame.size();
    let label = |point: Vec3, text: String, color: Color32| {
        camera.project(point, size).map(|position| OverlayLabel {
            position,
            text,
            color,
        })
    };
    [
        label(
            [-HALF_TILE, DEFAULT_WALL_HEIGHT, HALF_TILE],
            format!("wall {DEFAULT_WALL_HEIGHT}"),
            WALL_COLOR,
        ),
        label(
            [-HALF_TILE, eye_height, HALF_TILE],
            format!("eye {eye_height}"),
            EYE_COLOR,
        ),
        label(tip, "South (rotation 0)".to_string(), FRONT_COLOR),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_preview::raster::Projection;

    #[test]
    fn test_front_view_draws_floor_wall_and_eye_lines_at_their_heights() {
        // 100 pixels show Y from -0.5 to 3.5.
        let camera = Camera::new(
            [0.0, 1.5, 10.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            Projection::Orthographic { half_height: 2.0 },
        );
        let mut frame = Frame::new(100, 100, Color32::BLACK);

        let labels = draw_overlays(&mut frame, &camera, 1.0);

        let row = |y: f32| camera.project([0.2, y, 0.0], [100, 100]).unwrap()[1] as usize;
        assert_eq!(frame.pixel(55, row(DEFAULT_WALL_HEIGHT)), WALL_COLOR);
        assert_eq!(frame.pixel(55, row(1.0)), EYE_COLOR);
        assert_ne!(frame.pixel(55, row(0.0)), Color32::BLACK);
        assert!(labels.iter().any(|l| l.text == "South (rotation 0)"));
    }
}
