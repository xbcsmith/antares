// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Subdivided terrain and water chunk mesh generation.
//!
//! Converts a [`TerrainHeightField`] and [`Map`] into `16x16`-tile
//! `TriangleList` meshes whose boundary vertices share exact positions and
//! normals across adjacent chunks.

use crate::domain::types::Position;
use crate::domain::world::terrain::{TerrainDatabase, TerrainMeshStyle};
use crate::domain::world::Map;
use crate::game::systems::terrain_height::TerrainHeightField;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::{Color, LinearRgba, Mesh};

/// Number of logical tiles per terrain chunk along each horizontal axis (`16x16`).
pub const TERRAIN_CHUNK_SIZE: u32 = 16;

/// Default sRGB fallback color when a tile's terrain definition is not found.
const FALLBACK_TERRAIN_COLOR: [f32; 3] = [0.35, 0.35, 0.35];

/// Builds a continuous subdivided terrain chunk `Mesh` for chunk `(chunk_x, chunk_z)`.
///
/// The chunk spans logical tiles
/// `tx in (chunk_x * 16)..((chunk_x + 1) * 16).min(map.width)` and
/// `tz in (chunk_z * 16)..((chunk_z + 1) * 16).min(map.height)` using the
/// subdivision density stored in `height_field`.
///
/// Emitted vertex attributes:
/// - `Mesh::ATTRIBUTE_POSITION`: `[wx, height_field.vertex_height(gx, gz), wz]`
/// - `Mesh::ATTRIBUTE_NORMAL`: `height_field.sample_normal(wx, wz)`
/// - `Mesh::ATTRIBUTE_UV_0`: `[wx, wz]` (world-space tile coordinates)
/// - `Mesh::ATTRIBUTE_COLOR`: bilinearly averaged linear RGBA from incident
///   `TerrainDefinition.color * tile.visual.color_tint`
/// - `Mesh::ATTRIBUTE_TANGENT`: generated via `mesh.generate_tangents()`
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::builtin_terrain_db;
/// use antares::domain::world::Map;
/// use antares::game::systems::terrain_chunks::build_terrain_chunk_mesh;
/// use antares::game::systems::terrain_height::{
///     TerrainHeightField, DEFAULT_TERRAIN_SUBDIVISIONS,
/// };
///
/// let map = Map::new(1, "Plains".to_string(), "Open plains".to_string(), 16, 16);
/// let db = builtin_terrain_db();
/// let hf = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);
/// let mesh = build_terrain_chunk_mesh(&hf, &map, &db, 0, 0);
///
/// assert_eq!(mesh.count_vertices(), 65 * 65);
/// ```
pub fn build_terrain_chunk_mesh(
    height_field: &TerrainHeightField,
    map: &Map,
    terrain_db: &TerrainDatabase,
    chunk_x: u32,
    chunk_z: u32,
) -> Mesh {
    let tx_start = chunk_x.saturating_mul(TERRAIN_CHUNK_SIZE);
    let tz_start = chunk_z.saturating_mul(TERRAIN_CHUNK_SIZE);
    let tx_end = tx_start.saturating_add(TERRAIN_CHUNK_SIZE).min(map.width);
    let tz_end = tz_start.saturating_add(TERRAIN_CHUNK_SIZE).min(map.height);

    let tiles_w = tx_end.saturating_sub(tx_start);
    let tiles_h = tz_end.saturating_sub(tz_start);

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );

    if tiles_w == 0 || tiles_h == 0 {
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, Vec::<[f32; 3]>::new());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, Vec::<[f32; 3]>::new());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, Vec::<[f32; 2]>::new());
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, Vec::<[f32; 4]>::new());
        mesh.insert_indices(Indices::U32(Vec::new()));
        return mesh;
    }

    let subdiv = height_field.subdivisions.max(1);
    let verts_x = (tiles_w * subdiv + 1) as usize;
    let verts_z = (tiles_h * subdiv + 1) as usize;
    let total_verts = verts_x * verts_z;

    let mut positions = Vec::with_capacity(total_verts);
    let mut normals = Vec::with_capacity(total_verts);
    let mut uvs = Vec::with_capacity(total_verts);
    let mut colors = Vec::with_capacity(total_verts);

    let gx_offset = (tx_start * subdiv) as usize;
    let gz_offset = (tz_start * subdiv) as usize;
    let inv_subdiv = 1.0_f32 / subdiv as f32;

    for lz in 0..verts_z {
        let gz = gz_offset + lz;
        let wz = gz as f32 * inv_subdiv;

        for lx in 0..verts_x {
            let gx = gx_offset + lx;
            let wx = gx as f32 * inv_subdiv;

            let wy = height_field.vertex_height(gx, gz);
            let normal = height_field.sample_normal(wx, wz);

            positions.push([wx, wy, wz]);
            normals.push(normal.to_array());
            uvs.push([wx, wz]);
            colors.push(sample_bilinear_vertex_color(map, terrain_db, wx, wz));
        }
    }

    let quads_x = verts_x - 1;
    let quads_z = verts_z - 1;
    let mut indices = Vec::with_capacity(quads_x * quads_z * 6);

    for lz in 0..quads_z {
        for lx in 0..quads_x {
            let i00 = (lz * verts_x + lx) as u32;
            let i10 = i00 + 1;
            let i01 = ((lz + 1) * verts_x + lx) as u32;
            let i11 = i01 + 1;

            // Counter-clockwise upward-facing (+Y) winding.
            indices.push(i00);
            indices.push(i01);
            indices.push(i10);

            indices.push(i10);
            indices.push(i01);
            indices.push(i11);
        }
    }

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));

    if let Err(err) = mesh.generate_tangents() {
        tracing::warn!(
            "Failed to generate tangents for terrain chunk ({}, {}) on map {}: {}",
            chunk_x,
            chunk_z,
            map.id,
            err
        );
    }

    mesh
}

/// Builds a subdivided `y = 0.0` water surface `Mesh` covering only
/// `TerrainMeshStyle::Water` tiles in chunk `(chunk_x, chunk_z)`.
///
/// Returns `None` if no water tiles exist inside the chunk. Shoreline
/// proximity (`1.0` at vertices adjacent to non-water tiles, `0.0` in deep
/// interior water) is encoded into `Mesh::ATTRIBUTE_COLOR` alpha so Phase 3's
/// animated water shader can render shoreline foam.
///
/// # Examples
///
/// ```
/// use antares::domain::types::Position;
/// use antares::domain::world::terrain::{builtin_terrain_db, TERRAIN_WATER};
/// use antares::domain::world::Map;
/// use antares::game::systems::terrain_chunks::build_water_chunk_mesh;
///
/// let mut map = Map::new(1, "Lake".to_string(), "Small pond".to_string(), 4, 4);
/// let db = builtin_terrain_db();
/// assert!(build_water_chunk_mesh(&map, &db, 0, 0, 2).is_none());
///
/// if let Some(tile) = map.get_tile_mut(Position::new(1, 1)) {
///     tile.terrain = TERRAIN_WATER;
/// }
/// let mesh = build_water_chunk_mesh(&map, &db, 0, 0, 2);
/// assert!(mesh.is_some());
/// ```
pub fn build_water_chunk_mesh(
    map: &Map,
    terrain_db: &TerrainDatabase,
    chunk_x: u32,
    chunk_z: u32,
    subdivisions: u32,
) -> Option<Mesh> {
    let tx_start = chunk_x.saturating_mul(TERRAIN_CHUNK_SIZE);
    let tz_start = chunk_z.saturating_mul(TERRAIN_CHUNK_SIZE);
    let tx_end = tx_start.saturating_add(TERRAIN_CHUNK_SIZE).min(map.width);
    let tz_end = tz_start.saturating_add(TERRAIN_CHUNK_SIZE).min(map.height);

    let subdiv = subdivisions.clamp(1, 8);
    let step = 1.0_f32 / subdiv as f32;

    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();

    for tz in tz_start..tz_end {
        for tx in tx_start..tx_end {
            if !is_water_tile(map, terrain_db, tx as i32, tz as i32) {
                continue;
            }

            let shore_n = !is_water_tile(map, terrain_db, tx as i32, tz as i32 - 1);
            let shore_s = !is_water_tile(map, terrain_db, tx as i32, tz as i32 + 1);
            let shore_w = !is_water_tile(map, terrain_db, tx as i32 - 1, tz as i32);
            let shore_e = !is_water_tile(map, terrain_db, tx as i32 + 1, tz as i32);

            let base_vert = positions.len() as u32;
            let row_verts = subdiv + 1;

            for sz in 0..=subdiv {
                let fz = sz as f32 * step;
                let wz = tz as f32 + fz;
                for sx in 0..=subdiv {
                    let fx = sx as f32 * step;
                    let wx = tx as f32 + fx;

                    let mut shore_prox = 0.0_f32;
                    if shore_n {
                        shore_prox = shore_prox.max(1.0 - fz);
                    }
                    if shore_s {
                        shore_prox = shore_prox.max(fz);
                    }
                    if shore_w {
                        shore_prox = shore_prox.max(1.0 - fx);
                    }
                    if shore_e {
                        shore_prox = shore_prox.max(fx);
                    }

                    positions.push([wx, 0.0, wz]);
                    normals.push([0.0, 1.0, 0.0]);
                    uvs.push([wx, wz]);
                    colors.push([1.0, 1.0, 1.0, shore_prox.clamp(0.0, 1.0)]);
                }
            }

            for sz in 0..subdiv {
                for sx in 0..subdiv {
                    let i00 = base_vert + sz * row_verts + sx;
                    let i10 = i00 + 1;
                    let i01 = base_vert + (sz + 1) * row_verts + sx;
                    let i11 = i01 + 1;

                    indices.push(i00);
                    indices.push(i01);
                    indices.push(i10);

                    indices.push(i10);
                    indices.push(i01);
                    indices.push(i11);
                }
            }
        }
    }

    if positions.is_empty() {
        return None;
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));

    if let Err(err) = mesh.generate_tangents() {
        tracing::warn!(
            "Failed to generate tangents for water chunk ({}, {}) on map {}: {}",
            chunk_x,
            chunk_z,
            map.id,
            err
        );
    }

    Some(mesh)
}

/// Returns `true` if logical tile `(tx, tz)` is inside the map and uses
/// `TerrainMeshStyle::Water`.
fn is_water_tile(map: &Map, terrain_db: &TerrainDatabase, tx: i32, tz: i32) -> bool {
    if tx < 0 || tz < 0 || tx >= map.width as i32 || tz >= map.height as i32 {
        return false;
    }
    let Some(tile) = map.get_tile(Position::new(tx, tz)) else {
        return false;
    };
    terrain_db
        .get_by_id(tile.terrain)
        .is_some_and(|def| def.mesh_style == TerrainMeshStyle::Water)
}

/// Bilinearly averages the linear RGB colors of the four tile centers surrounding `(wx, wz)`.
fn sample_bilinear_vertex_color(
    map: &Map,
    terrain_db: &TerrainDatabase,
    wx: f32,
    wz: f32,
) -> [f32; 4] {
    let max_x = (map.width.saturating_sub(1)) as f32;
    let max_z = (map.height.saturating_sub(1)) as f32;

    let fx = (wx - 0.5).clamp(0.0, max_x);
    let fz = (wz - 0.5).clamp(0.0, max_z);

    let x0 = fx.floor() as i32;
    let z0 = fz.floor() as i32;
    let x1 = (x0 + 1).min(map.width.saturating_sub(1) as i32);
    let z1 = (z0 + 1).min(map.height.saturating_sub(1) as i32);

    let tx = fx - x0 as f32;
    let tz = fz - z0 as f32;

    let c00 = tile_linear_rgb(map, terrain_db, x0, z0);
    let c10 = tile_linear_rgb(map, terrain_db, x1, z0);
    let c01 = tile_linear_rgb(map, terrain_db, x0, z1);
    let c11 = tile_linear_rgb(map, terrain_db, x1, z1);

    let mut out = [0.0_f32; 4];
    for ch in 0..3 {
        let top = c00[ch] + (c10[ch] - c00[ch]) * tx;
        let bottom = c01[ch] + (c11[ch] - c01[ch]) * tx;
        out[ch] = top + (bottom - top) * tz;
    }
    out[3] = 1.0;
    out
}

/// Returns the linear RGB color for tile `(tx, tz)` combining `TerrainDefinition.color`
/// and optional `tile.visual.color_tint`.
fn tile_linear_rgb(map: &Map, terrain_db: &TerrainDatabase, tx: i32, tz: i32) -> [f32; 3] {
    let Some(tile) = map.get_tile(Position::new(tx, tz)) else {
        let lin: LinearRgba = Color::srgb(
            FALLBACK_TERRAIN_COLOR[0],
            FALLBACK_TERRAIN_COLOR[1],
            FALLBACK_TERRAIN_COLOR[2],
        )
        .into();
        return [lin.red, lin.green, lin.blue];
    };

    let base_srgb = terrain_db
        .get_by_id(tile.terrain)
        .map(|d| d.color)
        .unwrap_or(FALLBACK_TERRAIN_COLOR);

    let (tr, tg, tb) = tile.visual.color_tint.unwrap_or((1.0, 1.0, 1.0));
    let srgb = Color::srgb(
        (base_srgb[0] * tr).clamp(0.0, 1.0),
        (base_srgb[1] * tg).clamp(0.0, 1.0),
        (base_srgb[2] * tb).clamp(0.0, 1.0),
    );
    let lin: LinearRgba = srgb.into();
    [lin.red, lin.green, lin.blue]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::world::terrain::{builtin_terrain_db, TERRAIN_GRASS, TERRAIN_MOUNTAIN};
    use crate::game::systems::terrain_height::DEFAULT_TERRAIN_SUBDIVISIONS;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn test_build_terrain_chunk_mesh_vertex_and_index_counts() {
        let map = Map::new(1, "Chunk".to_string(), "16x16 test".to_string(), 16, 16);
        let db = builtin_terrain_db();
        let hf = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);

        let mesh = build_terrain_chunk_mesh(&hf, &map, &db, 0, 0);

        assert_eq!(mesh.count_vertices(), 65 * 65);
        match mesh.indices() {
            Some(Indices::U32(idx)) => assert_eq!(idx.len(), 64 * 64 * 6),
            other => panic!("Expected Indices::U32, got {other:?}"),
        }
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
    }

    #[test]
    fn test_adjacent_terrain_chunks_share_seam_positions_and_normals() {
        let mut map = Map::new(
            2,
            "Seam Test".to_string(),
            "32x16 outdoor map".to_string(),
            32,
            16,
        );
        map.is_outdoor = true;
        for z in 0..16 {
            for x in 0..32 {
                if let Some(tile) = map.get_tile_mut(Position::new(x, z)) {
                    tile.terrain = if x == 15 || x == 16 {
                        TERRAIN_MOUNTAIN
                    } else {
                        TERRAIN_GRASS
                    };
                }
            }
        }

        let db = builtin_terrain_db();
        let hf = TerrainHeightField::from_map(&map, &db, DEFAULT_TERRAIN_SUBDIVISIONS);

        let left_mesh = build_terrain_chunk_mesh(&hf, &map, &db, 0, 0);
        let right_mesh = build_terrain_chunk_mesh(&hf, &map, &db, 1, 0);

        let left_pos = match left_mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(v)) => v,
            _ => panic!("Missing left positions"),
        };
        let right_pos = match right_mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(v)) => v,
            _ => panic!("Missing right positions"),
        };
        let left_norm = match left_mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) => v,
            _ => panic!("Missing left normals"),
        };
        let right_norm = match right_mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) => v,
            _ => panic!("Missing right normals"),
        };

        let verts_x = (16 * DEFAULT_TERRAIN_SUBDIVISIONS + 1) as usize;
        let verts_z = verts_x;

        for lz in 0..verts_z {
            let left_idx = lz * verts_x + (verts_x - 1);
            let right_idx = lz * verts_x;

            for axis in 0..3 {
                assert!(
                    (left_pos[left_idx][axis] - right_pos[right_idx][axis]).abs() < 1e-6,
                    "Position seam mismatch at row {lz}, axis {axis}: {} vs {}",
                    left_pos[left_idx][axis],
                    right_pos[right_idx][axis]
                );
                assert!(
                    (left_norm[left_idx][axis] - right_norm[right_idx][axis]).abs() < 1e-6,
                    "Normal seam mismatch at row {lz}, axis {axis}: {} vs {}",
                    left_norm[left_idx][axis],
                    right_norm[right_idx][axis]
                );
            }
            assert!((left_pos[left_idx][0] - 16.0).abs() < 1e-6);
        }
    }
}
