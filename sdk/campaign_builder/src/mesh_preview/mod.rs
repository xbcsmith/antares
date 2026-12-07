// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Preview of a mesh definition at its in-game size, drawn on the CPU.
//!
//! - [`scene`] builds triangles from a definition the way the game poses them.
//! - [`raster`] draws them with a depth buffer.
//! - [`overlay`] adds the floor, tile, wall height, eye height and front
//!   references.
//! - [`panel`] is the egui widget with camera controls and caching.

pub mod overlay;
pub mod panel;
pub mod raster;
pub mod scene;

pub use panel::{MeshPreview, PreviewRequest, ViewPreset, PREVIEW_SIZE};
