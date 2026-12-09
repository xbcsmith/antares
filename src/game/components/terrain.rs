// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Terrain and water chunk ECS components.
//!
//! Each map's continuous terrain surface is partitioned into `16x16`-tile
//! chunk entities tagged with [`TerrainChunk`], and any chunk containing
//! `TerrainMeshStyle::Water` tiles spawns a corresponding [`WaterChunk`].

use crate::domain::types::MapId;
use bevy::prelude::Component;

/// Marker component identifying a continuous subdivided terrain chunk mesh.
///
/// Chunks partition a map into `16x16`-tile regions (`TERRAIN_CHUNK_SIZE`)
/// so large maps avoid spawning one entity per logical tile while keeping
/// individual draw calls frustum-cullable.
///
/// # Examples
///
/// ```
/// use antares::game::components::TerrainChunk;
///
/// let chunk = TerrainChunk {
///     map_id: 1,
///     chunk_x: 0,
///     chunk_z: 2,
/// };
/// assert_eq!(chunk.map_id, 1);
/// assert_eq!(chunk.chunk_x, 0);
/// assert_eq!(chunk.chunk_z, 2);
/// ```
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerrainChunk {
    /// Identifier of the map owning this terrain chunk.
    pub map_id: MapId,
    /// Zero-based chunk column index along the world `+X` axis.
    pub chunk_x: u32,
    /// Zero-based chunk row index along the world `+Z` axis.
    pub chunk_z: u32,
}

/// Marker component identifying an animated water surface chunk mesh.
///
/// Water chunks are spawned alongside [`TerrainChunk`] entities only for
/// `16x16`-tile chunks that contain at least one `TerrainMeshStyle::Water`
/// tile.
///
/// # Examples
///
/// ```
/// use antares::game::components::WaterChunk;
///
/// let chunk = WaterChunk {
///     map_id: 2,
///     chunk_x: 1,
///     chunk_z: 0,
/// };
/// assert_eq!(chunk.map_id, 2);
/// assert_eq!(chunk.chunk_x, 1);
/// assert_eq!(chunk.chunk_z, 0);
/// ```
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterChunk {
    /// Identifier of the map owning this water chunk.
    pub map_id: MapId,
    /// Zero-based chunk column index along the world `+X` axis.
    pub chunk_x: u32,
    /// Zero-based chunk row index along the world `+Z` axis.
    pub chunk_z: u32,
}
