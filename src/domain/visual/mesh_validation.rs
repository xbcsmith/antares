// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Mesh validation functions
//!
//! This module provides validation for mesh definitions to ensure they are
//! well-formed and can be safely rendered.
//!
//! # Validation Rules
//!
//! - Meshes must have at least 3 vertices (minimum for a triangle)
//! - Index count must be divisible by 3 (triangles only)
//! - All indices must be within vertex bounds
//! - If normals provided, count must match vertex count
//! - If UVs provided, count must match vertex count
//! - No degenerate triangles (duplicate vertex indices in same triangle)
//!
//! # Examples
//!
/// ```
/// use antares::domain::visual::{MeshDefinition, mesh_validation};
///
/// let valid_mesh = MeshDefinition {
///     name: None,
///     vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
///     indices: vec![0, 1, 2],
///     normals: None,
///     uvs: None,
///     color: [1.0, 1.0, 1.0, 1.0],
///     lod_levels: None,
///     lod_distances: None,
///     material: None,
///     texture_path: None,
/// };
///
/// assert!(mesh_validation::validate_mesh_definition(&valid_mesh).is_ok());
/// ```
use super::MaterialDefinition;
use super::MeshDefinition;
use crate::domain::validation::ValidationError;

/// Validates a mesh definition for correctness
///
/// Performs comprehensive validation to ensure the mesh can be safely rendered.
///
/// # Errors
///
/// Returns `Err(ValidationError)` with a descriptive message if validation fails.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::{MeshDefinition, mesh_validation};
///
/// let mesh = MeshDefinition {
///     name: None,
///     vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
///     indices: vec![0, 1, 2],
///     normals: None,
///     uvs: None,
///     color: [1.0, 1.0, 1.0, 1.0],
///     lod_levels: None,
///     lod_distances: None,
///     material: None,
///     texture_path: None,
/// };
///
/// assert!(mesh_validation::validate_mesh_definition(&mesh).is_ok());
/// ```
pub fn validate_mesh_definition(mesh: &MeshDefinition) -> Result<(), ValidationError> {
    validate_vertices(&mesh.vertices)?;
    validate_indices(&mesh.indices, mesh.vertices.len())?;

    if let Some(ref normals) = mesh.normals {
        validate_normals(normals, mesh.vertices.len())?;
    }

    if let Some(ref uvs) = mesh.uvs {
        validate_uvs(uvs, mesh.vertices.len())?;
    }

    validate_color(&mesh.color)?;

    if let Some(ref mat) = mesh.material {
        validate_material_texture_paths(mat)?;
    }

    Ok(())
}

/// Validates the texture path fields on a [`MaterialDefinition`].
///
/// Each `Option<String>` path field, when `Some`, must start with `"assets/"`.
///
/// # Errors
///
/// Returns `Err(ValidationError::Structural(...))` for any path that does not
/// start with `"assets/"`.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::{MaterialDefinition, mesh_validation};
///
/// let mat = MaterialDefinition {
///     normal_map_path: Some("assets/textures/normal.png".to_string()),
///     ..Default::default()
/// };
/// assert!(mesh_validation::validate_material_texture_paths(&mat).is_ok());
/// ```
pub fn validate_material_texture_paths(mat: &MaterialDefinition) -> Result<(), ValidationError> {
    for (field, path_opt) in [
        ("normal_map_path", mat.normal_map_path.as_deref()),
        ("occlusion_map_path", mat.occlusion_map_path.as_deref()),
        (
            "metallic_roughness_map_path",
            mat.metallic_roughness_map_path.as_deref(),
        ),
        ("emissive_map_path", mat.emissive_map_path.as_deref()),
    ] {
        if let Some(path) = path_opt
            && !path.starts_with("assets/")
        {
            return Err(ValidationError::Structural(format!(
                "MaterialDefinition {field} '{path}' must start with 'assets/'"
            )));
        }
    }
    Ok(())
}

/// Validates vertex data
///
/// Ensures there are at least 3 vertices (minimum for a triangle).
///
/// # Errors
///
/// Returns error if vertex count is less than 3.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::mesh_validation::validate_vertices;
///
/// let vertices = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]];
/// assert!(validate_vertices(&vertices).is_ok());
///
/// let too_few = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
/// assert!(validate_vertices(&too_few).is_err());
/// ```
pub fn validate_vertices(vertices: &[[f32; 3]]) -> Result<(), ValidationError> {
    if vertices.is_empty() {
        return Err(ValidationError::CountMismatch(
            "Mesh must have at least one vertex".to_string(),
        ));
    }

    if vertices.len() < 3 {
        return Err(ValidationError::CountMismatch(format!(
            "Mesh must have at least 3 vertices for a triangle, got {}",
            vertices.len()
        )));
    }

    // Check for NaN or infinite values
    for (i, vertex) in vertices.iter().enumerate() {
        for (j, &coord) in vertex.iter().enumerate() {
            if !coord.is_finite() {
                return Err(ValidationError::NotFinite(format!(
                    "Vertex {} coordinate {} is not finite: {}",
                    i, j, coord
                )));
            }
        }
    }

    Ok(())
}

/// Validates index data
///
/// Ensures indices form valid triangles and reference existing vertices.
///
/// # Errors
///
/// Returns error if:
/// - Index count is not divisible by 3
/// - Any index is out of bounds
/// - A triangle has duplicate indices (degenerate)
///
/// # Examples
///
/// ```
/// use antares::domain::visual::mesh_validation::validate_indices;
///
/// let indices = vec![0, 1, 2];
/// assert!(validate_indices(&indices, 3).is_ok());
///
/// let bad_indices = vec![0, 1, 5]; // Index 5 out of bounds for 3 vertices
/// assert!(validate_indices(&bad_indices, 3).is_err());
/// ```
pub fn validate_indices(indices: &[u32], vertex_count: usize) -> Result<(), ValidationError> {
    if indices.is_empty() {
        return Err(ValidationError::CountMismatch(
            "Mesh must have at least one triangle (3 indices)".to_string(),
        ));
    }

    if !indices.len().is_multiple_of(3) {
        return Err(ValidationError::CountMismatch(format!(
            "Index count must be divisible by 3 (triangles), got {}",
            indices.len()
        )));
    }

    let vertex_count_u32 = vertex_count as u32;

    // Validate each triangle
    for (tri_idx, triangle) in indices.chunks(3).enumerate() {
        let i0 = triangle[0];
        let i1 = triangle[1];
        let i2 = triangle[2];

        // Check bounds
        if i0 >= vertex_count_u32 {
            return Err(ValidationError::Structural(format!(
                "Triangle {} index 0 ({}) out of bounds (vertex count: {})",
                tri_idx, i0, vertex_count
            )));
        }
        if i1 >= vertex_count_u32 {
            return Err(ValidationError::Structural(format!(
                "Triangle {} index 1 ({}) out of bounds (vertex count: {})",
                tri_idx, i1, vertex_count
            )));
        }
        if i2 >= vertex_count_u32 {
            return Err(ValidationError::Structural(format!(
                "Triangle {} index 2 ({}) out of bounds (vertex count: {})",
                tri_idx, i2, vertex_count
            )));
        }

        // Check for degenerate triangles (duplicate indices)
        if i0 == i1 || i1 == i2 || i0 == i2 {
            return Err(ValidationError::Structural(format!(
                "Triangle {} is degenerate (duplicate indices: {}, {}, {})",
                tri_idx, i0, i1, i2
            )));
        }
    }

    Ok(())
}

/// Validates normal data
///
/// Ensures normal count matches vertex count.
///
/// # Errors
///
/// Returns error if normal count doesn't match vertex count.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::mesh_validation::validate_normals;
///
/// let normals = vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
/// assert!(validate_normals(&normals, 3).is_ok());
///
/// let wrong_count = vec![[0.0, 0.0, 1.0]];
/// assert!(validate_normals(&wrong_count, 3).is_err());
/// ```
pub fn validate_normals(normals: &[[f32; 3]], vertex_count: usize) -> Result<(), ValidationError> {
    if normals.len() != vertex_count {
        return Err(ValidationError::CountMismatch(format!(
            "Normal count ({}) must match vertex count ({})",
            normals.len(),
            vertex_count
        )));
    }

    // Check for NaN or infinite values
    for (i, normal) in normals.iter().enumerate() {
        for (j, &coord) in normal.iter().enumerate() {
            if !coord.is_finite() {
                return Err(ValidationError::NotFinite(format!(
                    "Normal {} coordinate {} is not finite: {}",
                    i, j, coord
                )));
            }
        }
    }

    Ok(())
}

/// Validates UV coordinate data
///
/// Ensures UV count matches vertex count.
///
/// # Errors
///
/// Returns error if UV count doesn't match vertex count.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::mesh_validation::validate_uvs;
///
/// let uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]];
/// assert!(validate_uvs(&uvs, 3).is_ok());
///
/// let wrong_count = vec![[0.0, 0.0]];
/// assert!(validate_uvs(&wrong_count, 3).is_err());
/// ```
pub fn validate_uvs(uvs: &[[f32; 2]], vertex_count: usize) -> Result<(), ValidationError> {
    if uvs.len() != vertex_count {
        return Err(ValidationError::CountMismatch(format!(
            "UV count ({}) must match vertex count ({})",
            uvs.len(),
            vertex_count
        )));
    }

    // Check for NaN or infinite values
    for (i, uv) in uvs.iter().enumerate() {
        for (j, &coord) in uv.iter().enumerate() {
            if !coord.is_finite() {
                return Err(ValidationError::NotFinite(format!(
                    "UV {} coordinate {} is not finite: {}",
                    i, j, coord
                )));
            }
        }
    }

    Ok(())
}

/// Validates color data
///
/// Ensures color components are in valid range [0.0, 1.0].
///
/// # Errors
///
/// Returns error if any color component is out of range or not finite.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::mesh_validation::validate_color;
///
/// let valid_color = [1.0, 0.5, 0.0, 1.0];
/// assert!(validate_color(&valid_color).is_ok());
///
/// let invalid_color = [1.5, 0.0, 0.0, 1.0]; // Red > 1.0
/// assert!(validate_color(&invalid_color).is_err());
/// ```
pub fn validate_color(color: &[f32; 4]) -> Result<(), ValidationError> {
    let components = ["red", "green", "blue", "alpha"];

    for (i, &value) in color.iter().enumerate() {
        if !value.is_finite() {
            return Err(ValidationError::NotFinite(format!(
                "Color component {} ({}) is not finite: {}",
                components[i], i, value
            )));
        }

        if !(0.0..=1.0).contains(&value) {
            return Err(ValidationError::OutOfRange(format!(
                "Color component {} ({}) must be in range [0.0, 1.0], got {}",
                components[i], i, value
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_valid_triangle() -> MeshDefinition {
        MeshDefinition {
            name: None,
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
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
    fn test_validate_mesh_valid_triangle() {
        let mesh = create_valid_triangle();
        assert!(validate_mesh_definition(&mesh).is_ok());
    }

    #[test]
    fn test_validate_vertices_empty() {
        let vertices: Vec<[f32; 3]> = vec![];
        assert!(validate_vertices(&vertices).is_err());
        assert!(
            validate_vertices(&vertices)
                .unwrap_err()
                .to_string()
                .contains("at least one vertex")
        );
    }

    #[test]
    fn test_validate_vertices_too_few() {
        let vertices = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        assert!(validate_vertices(&vertices).is_err());
        assert!(
            validate_vertices(&vertices)
                .unwrap_err()
                .to_string()
                .contains("at least 3 vertices")
        );
    }

    #[test]
    fn test_validate_vertices_valid() {
        let vertices = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]];
        assert!(validate_vertices(&vertices).is_ok());
    }

    #[test]
    fn test_validate_vertices_nan() {
        let vertices = vec![[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]];
        assert!(validate_vertices(&vertices).is_err());
        assert!(
            validate_vertices(&vertices)
                .unwrap_err()
                .to_string()
                .contains("not finite")
        );
    }

    #[test]
    fn test_validate_vertices_infinite() {
        let vertices = vec![[f32::INFINITY, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]];
        assert!(validate_vertices(&vertices).is_err());
    }

    #[test]
    fn test_validate_indices_empty() {
        let indices: Vec<u32> = vec![];
        assert!(validate_indices(&indices, 3).is_err());
        assert!(
            validate_indices(&indices, 3)
                .unwrap_err()
                .to_string()
                .contains("at least one triangle")
        );
    }

    #[test]
    fn test_validate_indices_not_divisible_by_three() {
        let indices = vec![0, 1]; // Only 2 indices
        assert!(validate_indices(&indices, 3).is_err());
        assert!(
            validate_indices(&indices, 3)
                .unwrap_err()
                .to_string()
                .contains("divisible by 3")
        );
    }

    #[test]
    fn test_validate_indices_out_of_bounds() {
        let indices = vec![0, 1, 5]; // Index 5 out of bounds for 3 vertices
        assert!(validate_indices(&indices, 3).is_err());
        assert!(
            validate_indices(&indices, 3)
                .unwrap_err()
                .to_string()
                .contains("out of bounds")
        );
    }

    #[test]
    fn test_validate_indices_degenerate_triangle() {
        let indices = vec![0, 1, 1]; // Duplicate index 1
        assert!(validate_indices(&indices, 3).is_err());
        assert!(
            validate_indices(&indices, 3)
                .unwrap_err()
                .to_string()
                .contains("degenerate")
        );
    }

    #[test]
    fn test_validate_indices_valid() {
        let indices = vec![0, 1, 2, 2, 1, 0]; // Two triangles
        assert!(validate_indices(&indices, 3).is_ok());
    }

    #[test]
    fn test_validate_normals_wrong_count() {
        let normals = vec![[0.0, 0.0, 1.0]]; // Only 1 normal for 3 vertices
        assert!(validate_normals(&normals, 3).is_err());
        assert!(
            validate_normals(&normals, 3)
                .unwrap_err()
                .to_string()
                .contains("must match vertex count")
        );
    }

    #[test]
    fn test_validate_normals_valid() {
        let normals = vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        assert!(validate_normals(&normals, 3).is_ok());
    }

    #[test]
    fn test_validate_normals_nan() {
        let normals = vec![[f32::NAN, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        assert!(validate_normals(&normals, 3).is_err());
    }

    #[test]
    fn test_validate_uvs_wrong_count() {
        let uvs = vec![[0.0, 0.0]]; // Only 1 UV for 3 vertices
        assert!(validate_uvs(&uvs, 3).is_err());
        assert!(
            validate_uvs(&uvs, 3)
                .unwrap_err()
                .to_string()
                .contains("must match vertex count")
        );
    }

    #[test]
    fn test_validate_uvs_valid() {
        let uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]];
        assert!(validate_uvs(&uvs, 3).is_ok());
    }

    #[test]
    fn test_validate_uvs_nan() {
        let uvs = vec![[f32::NAN, 0.0], [1.0, 0.0], [0.5, 1.0]];
        assert!(validate_uvs(&uvs, 3).is_err());
    }

    #[test]
    fn test_validate_color_valid() {
        let color = [1.0, 0.5, 0.0, 1.0];
        assert!(validate_color(&color).is_ok());
    }

    #[test]
    fn test_validate_color_out_of_range_high() {
        let color = [1.5, 0.0, 0.0, 1.0]; // Red > 1.0
        assert!(validate_color(&color).is_err());
        assert!(
            validate_color(&color)
                .unwrap_err()
                .to_string()
                .contains("must be in range")
        );
    }

    #[test]
    fn test_validate_color_out_of_range_low() {
        let color = [-0.1, 0.0, 0.0, 1.0]; // Red < 0.0
        assert!(validate_color(&color).is_err());
    }

    #[test]
    fn test_validate_color_nan() {
        let color = [f32::NAN, 0.0, 0.0, 1.0];
        assert!(validate_color(&color).is_err());
        assert!(
            validate_color(&color)
                .unwrap_err()
                .to_string()
                .contains("not finite")
        );
    }

    #[test]
    fn test_validate_mesh_with_normals() {
        let mut mesh = create_valid_triangle();
        mesh.normals = Some(vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]]);
        assert!(validate_mesh_definition(&mesh).is_ok());
    }

    #[test]
    fn test_validate_mesh_with_invalid_normals() {
        let mut mesh = create_valid_triangle();
        mesh.normals = Some(vec![[0.0, 0.0, 1.0]]); // Wrong count
        assert!(validate_mesh_definition(&mesh).is_err());
    }

    #[test]
    fn test_validate_mesh_with_uvs() {
        let mut mesh = create_valid_triangle();
        mesh.uvs = Some(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]);
        assert!(validate_mesh_definition(&mesh).is_ok());
    }

    #[test]
    fn test_validate_mesh_with_invalid_uvs() {
        let mut mesh = create_valid_triangle();
        mesh.uvs = Some(vec![[0.0, 0.0]]); // Wrong count
        assert!(validate_mesh_definition(&mesh).is_err());
    }

    #[test]
    fn test_validate_mesh_invalid_color() {
        let mut mesh = create_valid_triangle();
        mesh.color = [2.0, 0.0, 0.0, 1.0]; // Invalid red component
        assert!(validate_mesh_definition(&mesh).is_err());
    }

    #[test]
    fn test_validate_mesh_cube() {
        let cube = MeshDefinition {
            name: None,
            vertices: vec![
                [-1.0, -1.0, -1.0],
                [1.0, -1.0, -1.0],
                [1.0, 1.0, -1.0],
                [-1.0, 1.0, -1.0],
                [-1.0, -1.0, 1.0],
                [1.0, -1.0, 1.0],
                [1.0, 1.0, 1.0],
                [-1.0, 1.0, 1.0],
            ],
            indices: vec![
                0, 1, 2, 2, 3, 0, 1, 5, 6, 6, 2, 1, 7, 6, 5, 5, 4, 7, 4, 0, 3, 3, 7, 4, 4, 5, 1, 1,
                0, 4, 3, 2, 6, 6, 7, 3,
            ],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };

        assert!(validate_mesh_definition(&cube).is_ok());
    }

    #[test]
    fn test_validate_material_texture_paths_valid() {
        let mat = MaterialDefinition {
            normal_map_path: Some("assets/textures/normal.png".to_string()),
            occlusion_map_path: Some("assets/textures/occlusion.png".to_string()),
            metallic_roughness_map_path: Some("assets/textures/metallic_roughness.png".to_string()),
            emissive_map_path: Some("assets/textures/emissive.png".to_string()),
            ..Default::default()
        };
        assert!(validate_material_texture_paths(&mat).is_ok());
    }

    #[test]
    fn test_validate_material_texture_paths_invalid_prefix() {
        let mat = MaterialDefinition {
            normal_map_path: Some("textures/normal.png".to_string()), // missing "assets/" prefix
            ..Default::default()
        };
        let result = validate_material_texture_paths(&mat);
        assert!(
            result.is_err(),
            "should fail for path without 'assets/' prefix"
        );
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("normal_map_path"),
            "error should mention the field name"
        );
    }
}
