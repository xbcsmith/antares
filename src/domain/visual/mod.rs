// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Visual representation system for creatures and monsters
//!
//! This module defines the core types for procedural mesh-based visuals,
//! including mesh definitions, creature definitions, and transformations.
//!
//! # Architecture
//!
//! The visual system is separate from game logic (monsters, NPCs) and linked
//! via `CreatureId` references. This allows multiple monsters to share the
//! same visual representation and enables visual variants without duplicating
//! game data.
//!
//! # Examples
//!
//! ```
//! use antares::domain::visual::{MeshDefinition, CreatureDefinition, MeshTransform};
//!
//! // Create a simple cube mesh
//! let cube = MeshDefinition {
//!     name: None,
//!     vertices: vec![
//!         [-1.0, -1.0, -1.0], [1.0, -1.0, -1.0],
//!         [1.0, 1.0, -1.0], [-1.0, 1.0, -1.0],
//!         [-1.0, -1.0, 1.0], [1.0, -1.0, 1.0],
//!         [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0],
//!     ],
//!     indices: vec![
//!         0, 1, 2, 2, 3, 0, // Front
//!         4, 5, 6, 6, 7, 4, // Back
//!         // ... more faces
//!     ],
//!     normals: None,
//!     uvs: None,
//!     color: [1.0, 1.0, 1.0, 1.0],
//!     lod_levels: None,
//!     lod_distances: None,
//!     material: None,
//!     texture_path: None,
//! };
//!
//! // Create a creature from the mesh
//! let creature = CreatureDefinition {
//!     id: 1,
//!     name: "Simple Cube".to_string(),
//!     meshes: vec![cube],
//!     mesh_transforms: vec![MeshTransform::identity()],
//!     scale: 1.0,
//!     color_tint: None,
//!     glb_path: None,
//!     glb_y_offset: 0.0,
//!     glb_scene_index: 0,
//!     glb_yaw: 0.0,
//!     glb_axis_scale: [1.0, 1.0, 1.0],
//! };
//! ```

pub mod animation;
pub mod animation_state_machine;
pub mod blend_tree;
pub mod creature_database;
pub mod creature_variations;
pub mod item_mesh;
pub mod lod;

pub use item_mesh::{ItemMeshCategory, ItemMeshDescriptor, ItemMeshDescriptorOverride};
pub mod mesh_validation;
pub mod performance;
pub mod skeletal_animation;
pub mod skeleton;
pub mod template_metadata;
pub mod texture_atlas;

use serde::{Deserialize, Serialize};

use crate::domain::types::CreatureId;
use crate::domain::validation::ValidationError;

/// A single mesh definition with vertices, indices, and optional attributes
///
/// Represents a 3D mesh that can be rendered. Vertices define points in 3D space,
/// indices define triangles, and optional attributes provide normals and UVs.
///
/// # Coordinate System
///
/// Uses a right-handed coordinate system:
/// - X: right
/// - Y: up
/// - Z: forward
///
/// # Examples
///
/// ```
/// use antares::domain::visual::MeshDefinition;
///
/// // Triangle mesh
/// let triangle = MeshDefinition {
///     name: None,
///     vertices: vec![
///         [0.0, 1.0, 0.0],
///         [-1.0, -1.0, 0.0],
///         [1.0, -1.0, 0.0],
///     ],
///     indices: vec![0, 1, 2],
///     normals: Some(vec![
///         [0.0, 0.0, 1.0],
///         [0.0, 0.0, 1.0],
///         [0.0, 0.0, 1.0],
///     ]),
///     uvs: None,
///     color: [1.0, 0.0, 0.0, 1.0], // Red
///     lod_levels: None,
///     lod_distances: None,
///     material: None,
///     texture_path: None,
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshDefinition {
    /// Optional name for the mesh (e.g., "left_leg", "head", "torso")
    ///
    /// Used for debugging, editor display, and mesh identification.
    #[serde(default)]
    pub name: Option<String>,

    /// Vertex positions as [x, y, z] coordinates
    pub vertices: Vec<[f32; 3]>,

    /// Triangle indices (groups of 3 form triangles)
    pub indices: Vec<u32>,

    /// Optional vertex normals as [x, y, z] unit vectors
    ///
    /// If None, flat normals will be auto-calculated per triangle.
    /// If Some, length must match vertices.len().
    #[serde(default)]
    pub normals: Option<Vec<[f32; 3]>>,

    /// Optional UV texture coordinates as [u, v]
    ///
    /// If Some, length must match vertices.len().
    #[serde(default)]
    pub uvs: Option<Vec<[f32; 2]>>,

    /// Base color as [r, g, b, a] in range 0.0-1.0
    #[serde(default = "default_color")]
    pub color: [f32; 4],

    /// Optional Level of Detail (LOD) levels
    ///
    /// Contains simplified versions of this mesh for rendering at different distances.
    /// LOD0 is the full detail mesh (this mesh), LOD1 is simplified, etc.
    #[serde(default)]
    pub lod_levels: Option<Vec<MeshDefinition>>,

    /// Optional distance thresholds for LOD switching
    ///
    /// Specifies camera distances at which to switch to each LOD level.
    /// If Some, length must match lod_levels.len().
    /// Example: [10.0, 25.0, 50.0] means switch to LOD1 at 10 units, LOD2 at 25, etc.
    #[serde(default)]
    pub lod_distances: Option<Vec<f32>>,

    /// Optional material definition
    #[serde(default)]
    pub material: Option<MaterialDefinition>,

    /// Optional texture path relative to the campaign root.
    ///
    /// The path **must** start with `"assets/"` so that the Bevy `AssetServer`
    /// can resolve it correctly when `BEVY_ASSET_ROOT` is set to the campaign
    /// directory.  Omitting the prefix causes a silent load failure at runtime.
    ///
    /// Example: `"assets/textures/dragon_scales.png"`
    #[serde(default)]
    pub texture_path: Option<String>,
}

impl Default for MeshDefinition {
    fn default() -> Self {
        Self {
            name: None,
            vertices: Vec::new(),
            indices: Vec::new(),
            normals: None,
            uvs: None,
            color: default_color(),
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        }
    }
}

/// Material definition for physically-based rendering
///
/// Defines the visual properties of a mesh surface using PBR parameters.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::{MaterialDefinition, AlphaMode};
///
/// // Shiny metallic material
/// let metal = MaterialDefinition {
///     base_color: [0.8, 0.8, 0.8, 1.0],
///     metallic: 1.0,
///     roughness: 0.2,
///     emissive: None,
///     alpha_mode: AlphaMode::Opaque,
///     ..Default::default()
/// };
///
/// // Glowing emissive material
/// let glowing = MaterialDefinition {
///     base_color: [1.0, 1.0, 1.0, 1.0],
///     metallic: 0.0,
///     roughness: 0.9,
///     emissive: Some([1.0, 0.5, 0.0]),
///     alpha_mode: AlphaMode::Opaque,
///     ..Default::default()
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialDefinition {
    /// Base color as [r, g, b, a] in range 0.0-1.0
    pub base_color: [f32; 4],

    /// Metallic factor (0.0 = non-metal, 1.0 = metal)
    #[serde(default)]
    pub metallic: f32,

    /// Roughness factor (0.0 = smooth/shiny, vy1.0 = rough/matte)
    #[serde(default = "default_roughness")]
    pub roughness: f32,

    /// Optional emissive color as [r, g, b]
    ///
    /// Makes the material glow with the specified color.
    #[serde(default)]
    pub emissive: Option<[f32; 3]>,

    /// Alpha blending mode
    #[serde(default)]
    pub alpha_mode: AlphaMode,

    /// Campaign-relative path to a tangent-space normal map texture.
    ///
    /// Must start with `"assets/"` when `Some`.
    #[serde(default)]
    pub normal_map_path: Option<String>,

    /// Campaign-relative path to an ambient-occlusion texture.
    ///
    /// Must start with `"assets/"` when `Some`.
    #[serde(default)]
    pub occlusion_map_path: Option<String>,

    /// Campaign-relative path to a combined metallic (B channel) / roughness (G channel) texture.
    ///
    /// Must start with `"assets/"` when `Some`.
    #[serde(default)]
    pub metallic_roughness_map_path: Option<String>,

    /// Campaign-relative path to an emissive texture.
    ///
    /// Must start with `"assets/"` when `Some`.
    #[serde(default)]
    pub emissive_map_path: Option<String>,
}

impl Default for MaterialDefinition {
    fn default() -> Self {
        Self {
            base_color: default_color(),
            metallic: 0.0,
            roughness: default_roughness(),
            emissive: None,
            alpha_mode: AlphaMode::Opaque,
            normal_map_path: None,
            occlusion_map_path: None,
            metallic_roughness_map_path: None,
            emissive_map_path: None,
        }
    }
}

/// Alpha blending mode for materials
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AlphaMode {
    /// Fully opaque, no transparency
    #[default]
    Opaque,
    /// Alpha blending based on alpha channel
    Blend,
    /// Alpha masking with cutoff threshold
    Mask,
}

/// Transformation applied to a mesh within a creature
///
/// Allows positioning, rotating, and scaling individual meshes
/// when building multi-mesh creatures.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::MeshTransform;
///
/// // Identity transform (no change)
/// let identity = MeshTransform::identity();
///
/// // Translate up by 2 units
/// let raised = MeshTransform {
///     translation: [0.0, 2.0, 0.0],
///     rotation: [0.0, 0.0, 0.0],
///     scale: [1.0, 1.0, 1.0],
/// };
///
/// // Scale to half size
/// let small = MeshTransform {
///     translation: [0.0, 0.0, 0.0],
///     rotation: [0.0, 0.0, 0.0],
///     scale: [0.5, 0.5, 0.5],
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeshTransform {
    /// Translation offset as [x, y, z]
    #[serde(default)]
    pub translation: [f32; 3],

    /// Rotation in Euler angles [pitch, yaw, roll] in radians
    #[serde(default)]
    pub rotation: [f32; 3],

    /// Scale factors as [x, y, z]
    #[serde(default = "default_scale")]
    pub scale: [f32; 3],
}

impl MeshTransform {
    /// Creates an identity transform (no transformation)
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::visual::MeshTransform;
    ///
    /// let transform = MeshTransform::identity();
    /// assert_eq!(transform.translation, [0.0, 0.0, 0.0]);
    /// assert_eq!(transform.rotation, [0.0, 0.0, 0.0]);
    /// assert_eq!(transform.scale, [1.0, 1.0, 1.0]);
    /// ```
    pub fn identity() -> Self {
        Self {
            translation: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }

    /// Creates a translation-only transform
    pub fn translation(x: f32, y: f32, z: f32) -> Self {
        Self {
            translation: [x, y, z],
            rotation: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }

    /// Creates a scale-only transform
    pub fn scale(x: f32, y: f32, z: f32) -> Self {
        Self {
            translation: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            scale: [x, y, z],
        }
    }

    /// Creates a uniform scale transform
    pub fn uniform_scale(s: f32) -> Self {
        Self::scale(s, s, s)
    }
}

impl Default for MeshTransform {
    fn default() -> Self {
        Self::identity()
    }
}

/// A complete creature visual definition with one or more meshes
///
/// Creatures are composed of one or more meshes, each with its own transform.
/// This allows building complex creatures from simple parts (e.g., body, head, limbs).
///
/// # Examples
///
/// ```
/// use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
///
/// let body = MeshDefinition {
///     name: None,
///     vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]],
///     indices: vec![0, 1, 2],
///     normals: None,
///     uvs: None,
///     color: [0.5, 0.5, 0.5, 1.0],
///     lod_levels: None,
///     lod_distances: None,
///     material: None,
///     texture_path: None,
/// };
///
/// let head = MeshDefinition {
///     name: None,
///     vertices: vec![[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.25, 0.5, 0.0]],
///     indices: vec![0, 1, 2],
///     normals: None,
///     uvs: None,
///     color: [0.7, 0.7, 0.7, 1.0],
///     lod_levels: None,
///     lod_distances: None,
///     material: None,
///     texture_path: None,
/// };
///
/// let creature = CreatureDefinition {
///     id: 42,
///     name: "Simple Biped".to_string(),
///     meshes: vec![body, head],
///     mesh_transforms: vec![
///         MeshTransform::identity(),
///         MeshTransform::translation(0.0, 1.5, 0.0), // Head above body
///     ],
///     scale: 1.0,
///     color_tint: None,
///     glb_path: None,
///     glb_y_offset: 0.0,
///     glb_scene_index: 0,
///     glb_yaw: 0.0,
///     glb_axis_scale: [1.0, 1.0, 1.0],
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreatureDefinition {
    /// Unique creature identifier
    pub id: CreatureId,

    /// Display name for editor/debugging
    pub name: String,

    /// List of meshes that compose this creature
    pub meshes: Vec<MeshDefinition>,

    /// Transform for each mesh (must have same length as meshes)
    pub mesh_transforms: Vec<MeshTransform>,

    /// Global scale multiplier applied to entire creature
    #[serde(default = "default_scale_f32")]
    pub scale: f32,

    /// Optional color tint applied to all meshes [r, g, b, a]
    ///
    /// If Some, multiplies with each mesh's base color.
    /// If None, meshes use their own colors.
    #[serde(default)]
    pub color_tint: Option<[f32; 4]>,

    /// Campaign-relative path to a GLB file (e.g. `"assets/meshes/creatures/foo.glb"`).
    /// When set, the runtime uses Bevy's GLTF loader instead of inline mesh data.
    /// Must start with `"assets/"`. Mutually exclusive with non-empty `meshes`.
    #[serde(default)]
    pub glb_path: Option<String>,

    /// Y-axis lift (in model-space units, pre-scale) applied when spawning a GLB-only
    /// creature so its lowest vertex rests on the ground plane.
    ///
    /// For GLB-only creatures (`glb_path.is_some() && meshes.is_empty()`) the
    /// runtime calls `foot_ground_offset()`, which returns `glb_y_offset * scale * glb_axis_scale[1]`
    /// when this value is positive.  Ignored when `meshes` is non-empty (the RON
    /// inline vertex path computes the offset from actual vertex data).
    ///
    /// Set this to `(-min_Y_in_GLB)` so that adding the offset to the spawn
    /// position moves the model's lowest point exactly to world Y = 0.
    #[serde(default)]
    pub glb_y_offset: f32,

    /// Index of the GLTF scene within the GLB file to load (default: 0).
    /// Allows multi-scene GLB files.
    #[serde(default)]
    pub glb_scene_index: usize,

    /// Rotation in degrees about the Y axis applied to a GLB model, relative
    /// to the rotation of the placement (default: `0.0`).
    ///
    /// Use this to turn a model that was authored facing the wrong way.  The
    /// runtime applies it on a child entity (`GlbModelNode`) so facing,
    /// billboard and door systems that overwrite the placement root's rotation
    /// never discard it.  Ignored for inline meshes, which use
    /// `mesh_transforms`.
    #[serde(default)]
    pub glb_yaw: f32,

    /// Per-axis scale `[x, y, z]` applied to a GLB model in model space,
    /// together with `scale` (default: `[1.0, 1.0, 1.0]`).
    ///
    /// Must be finite and positive on every axis.  `glb_axis_scale[1]` also
    /// scales [`CreatureDefinition::foot_ground_offset`].  Ignored for inline
    /// meshes, which use `mesh_transforms`.
    #[serde(default = "default_glb_axis_scale")]
    pub glb_axis_scale: [f32; 3],
}

impl Default for CreatureDefinition {
    fn default() -> Self {
        Self {
            id: 0,
            name: "New Creature".to_string(),
            meshes: Vec::new(),
            mesh_transforms: Vec::new(),
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        }
    }
}

impl CreatureDefinition {
    /// Validates that the creature definition is well-formed
    ///
    /// Checks:
    /// - `glb_yaw` is finite and every `glb_axis_scale` component is finite and positive
    /// - `glb_path` and inline `meshes` are mutually exclusive
    /// - GLB-only path: scale is positive
    /// - Inline mesh path: at least one mesh, mesh_transforms length matches meshes length,
    ///   scale is positive, each mesh is valid
    ///
    /// # Errors
    ///
    /// Returns `Err` if validation fails with a descriptive message.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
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
    /// let creature = CreatureDefinition {
    ///     id: 1,
    ///     name: "Test".to_string(),
    ///     meshes: vec![mesh],
    ///     mesh_transforms: vec![MeshTransform::identity()],
    ///     scale: 1.0,
    ///     color_tint: None,
    ///     glb_path: None,
    ///     glb_y_offset: 0.0,
    ///     glb_scene_index: 0,
    ///     glb_yaw: 0.0,
    ///     glb_axis_scale: [1.0, 1.0, 1.0],
    /// };
    ///
    /// assert!(creature.validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), ValidationError> {
        if !self.glb_yaw.is_finite() {
            return Err(ValidationError::OutOfRange(format!(
                "glb_yaw must be finite, got {}",
                self.glb_yaw
            )));
        }
        if let Some(bad) = self
            .glb_axis_scale
            .iter()
            .find(|v| !v.is_finite() || **v <= 0.0)
        {
            return Err(ValidationError::OutOfRange(format!(
                "glb_axis_scale must be finite and positive on every axis, got {} in {:?}",
                bad, self.glb_axis_scale
            )));
        }

        // Mutually exclusive: cannot have both glb_path and inline meshes
        if self.glb_path.is_some() && !self.meshes.is_empty() {
            return Err(ValidationError::Structural(
                "CreatureDefinition has both glb_path and inline meshes; use one or the other"
                    .to_string(),
            ));
        }

        // GLB-only path: just validate scale, no inline mesh requirements
        if self.glb_path.is_some() {
            if self.scale <= 0.0 {
                return Err(ValidationError::OutOfRange(format!(
                    "Scale must be positive, got {}",
                    self.scale
                )));
            }
            return Ok(());
        }

        // RON inline mesh path: require at least one mesh
        if self.meshes.is_empty() {
            return Err(ValidationError::EmptyField(
                "Creature must have at least one mesh".to_string(),
            ));
        }

        if self.meshes.len() != self.mesh_transforms.len() {
            return Err(ValidationError::CountMismatch(format!(
                "Mesh count ({}) must match transform count ({})",
                self.meshes.len(),
                self.mesh_transforms.len()
            )));
        }

        if self.scale <= 0.0 {
            return Err(ValidationError::OutOfRange(format!(
                "Scale must be positive, got {}",
                self.scale
            )));
        }

        // Validate each mesh
        for (i, mesh) in self.meshes.iter().enumerate() {
            mesh_validation::validate_mesh_definition(mesh).map_err(|e| {
                ValidationError::Nested {
                    context: format!("Mesh {}", i),
                    source: Box::new(e),
                }
            })?;
        }

        Ok(())
    }

    /// Returns the total number of vertices across all meshes
    pub fn total_vertices(&self) -> usize {
        self.meshes.iter().map(|m| m.vertices.len()).sum()
    }

    /// Returns the total number of triangles across all meshes
    pub fn total_triangles(&self) -> usize {
        self.meshes.iter().map(|m| m.indices.len() / 3).sum()
    }

    /// Computes the Y offset needed to raise the creature so its lowest vertex
    /// sits exactly on the ground plane (world Y = 0).
    ///
    /// Creature meshes are authored with the body origin (waist) at local Y = 0
    /// and the feet extending into negative Y.  When spawned at world Y = 0 the
    /// legs would sink through the floor.  This method returns the amount to
    /// add to the spawn Y so the creature's lowest vertex touches the floor.
    ///
    /// The calculation accounts for per-mesh Y translation and Y scale stored in
    /// `mesh_transforms`, then multiplies by the global `scale` field.
    ///
    /// # Returns
    ///
    /// `(-min_local_y * self.scale).max(0.0)` — the world-space lift to apply.
    /// Returns `0.0` when all vertices are at or above the local origin.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::visual::{CreatureDefinition, MeshDefinition, MeshTransform};
    ///
    /// // A creature with legs extending 0.6 units below the origin at scale 0.72
    /// let creature = CreatureDefinition {
    ///     id: 1,
    ///     name: "Goblin".to_string(),
    ///     meshes: vec![MeshDefinition {
    ///         name: Some("left_leg".to_string()),
    ///         vertices: vec![
    ///             [-0.15, -0.6, -0.1],
    ///             [ 0.15, -0.6, -0.1],
    ///             [ 0.15,  0.0, -0.1],
    ///             [-0.15,  0.0, -0.1],
    ///         ],
    ///         indices: vec![0, 1, 2, 2, 3, 0],
    ///         normals: None,
    ///         uvs: None,
    ///         color: [0.36, 0.5, 0.22, 1.0],
    ///         lod_levels: None,
    ///         lod_distances: None,
    ///         material: None,
    ///         texture_path: None,
    ///     }],
    ///     mesh_transforms: vec![MeshTransform::identity()],
    ///     scale: 0.72,
    ///     color_tint: None,
    ///     glb_path: None,
    ///     glb_y_offset: 0.0,
    ///     glb_scene_index: 0,
    ///     glb_yaw: 0.0,
    ///     glb_axis_scale: [1.0, 1.0, 1.0],
    /// };
    ///
    /// // min vertex Y = -0.6; at scale 0.72 the offset is 0.432
    /// let offset = creature.foot_ground_offset();
    /// assert!((offset - 0.432).abs() < 1e-5, "offset was {}", offset);
    ///
    /// // GLB-only creature: offset comes from the glb_y_offset field
    /// let glb_creature = CreatureDefinition {
    ///     id: 2,
    ///     name: "Goblin GLB".to_string(),
    ///     meshes: vec![],
    ///     mesh_transforms: vec![],
    ///     scale: 1.0,
    ///     color_tint: None,
    ///     glb_path: Some("assets/meshes/creatures/goblin.glb".to_string()),
    ///     glb_y_offset: 0.9534,
    ///     glb_scene_index: 0,
    ///     glb_yaw: 0.0,
    ///     glb_axis_scale: [1.0, 1.0, 1.0],
    /// };
    /// let glb_offset = glb_creature.foot_ground_offset();
    /// assert!((glb_offset - 0.9534).abs() < 1e-5, "glb offset was {}", glb_offset);
    /// ```
    pub fn foot_ground_offset(&self) -> f32 {
        // GLB-only path: use the designer-specified offset extracted from the
        // GLTF accessor min[] data.  The RON vertex path below only makes sense
        // when inline mesh data is present.
        if self.glb_path.is_some() && self.meshes.is_empty() && self.glb_y_offset > 0.0 {
            return self.glb_y_offset * self.scale * self.glb_axis_scale[1];
        }

        // Find the minimum Y in the creature's local mesh space, respecting
        // per-mesh Y translation and Y scale from mesh_transforms.
        // (Mesh-level rotations are not accounted for here; all shipped RON
        // assets use identity rotations for individual mesh parts.)
        let min_local_y = self
            .meshes
            .iter()
            .zip(self.mesh_transforms.iter())
            .flat_map(|(mesh, transform)| {
                let ty = transform.translation[1];
                let sy = transform.scale[1];
                mesh.vertices.iter().map(move |v| v[1] * sy + ty)
            })
            .fold(f32::INFINITY, f32::min);

        if min_local_y.is_finite() && min_local_y < 0.0 {
            -min_local_y * self.scale
        } else {
            0.0
        }
    }
}

/// Lightweight creature registry entry
///
/// Used in campaign creature registries to reference external creature mesh files
/// instead of embedding full MeshDefinition data inline.
///
/// This struct is designed for registry files (e.g., `creatures.ron`) that map
/// creature IDs to their corresponding definition files. The actual creature
/// definitions are loaded from individual files at campaign startup.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureReference;
///
/// let reference = CreatureReference {
///     id: 1,
///     name: "Goblin".to_string(),
///     filepath: "assets/creatures/goblin.ron".to_string(),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatureReference {
    /// Unique creature identifier for this registry entry.
    ///
    /// This ID is authoritative for registry-driven loads and may intentionally
    /// differ from the ID stored in the referenced asset file to support
    /// many-to-one mesh reuse.
    pub id: CreatureId,

    /// Display name for editor/debugging
    pub name: String,

    /// Relative path to creature definition file from campaign root
    ///
    /// Example: "assets/creatures/goblin.ron"
    pub filepath: String,
}

// ===== Default value functions for serde =====

fn default_color() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0] // White
}

fn default_scale() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

fn default_scale_f32() -> f32 {
    1.0
}

/// The identity value of [`CreatureDefinition::glb_axis_scale`].
pub const DEFAULT_GLB_AXIS_SCALE: [f32; 3] = [1.0, 1.0, 1.0];

fn default_glb_axis_scale() -> [f32; 3] {
    DEFAULT_GLB_AXIS_SCALE
}

fn default_roughness() -> f32 {
    0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_triangle_mesh() -> MeshDefinition {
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
    fn test_mesh_definition_creation() {
        let mesh = create_test_triangle_mesh();
        assert_eq!(mesh.vertices.len(), 3);
        assert_eq!(mesh.indices.len(), 3);
        assert_eq!(mesh.color, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn test_mesh_transform_identity() {
        let transform = MeshTransform::identity();
        assert_eq!(transform.translation, [0.0, 0.0, 0.0]);
        assert_eq!(transform.rotation, [0.0, 0.0, 0.0]);
        assert_eq!(transform.scale, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn test_mesh_transform_translation() {
        let transform = MeshTransform::translation(1.0, 2.0, 3.0);
        assert_eq!(transform.translation, [1.0, 2.0, 3.0]);
        assert_eq!(transform.scale, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn test_mesh_transform_scale() {
        let transform = MeshTransform::scale(2.0, 3.0, 4.0);
        assert_eq!(transform.scale, [2.0, 3.0, 4.0]);
        assert_eq!(transform.translation, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn test_mesh_transform_uniform_scale() {
        let transform = MeshTransform::uniform_scale(2.5);
        assert_eq!(transform.scale, [2.5, 2.5, 2.5]);
    }

    #[test]
    fn test_mesh_transform_default() {
        let transform = MeshTransform::default();
        assert_eq!(transform, MeshTransform::identity());
    }

    #[test]
    fn test_creature_definition_creation() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 1,
            name: "Test Creature".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert_eq!(creature.id, 1);
        assert_eq!(creature.meshes.len(), 1);
        assert_eq!(creature.mesh_transforms.len(), 1);
    }

    #[test]
    fn test_creature_definition_validate_success() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 1,
            name: "Valid".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert!(creature.validate().is_ok());
    }

    #[test]
    fn test_creature_definition_validate_no_meshes() {
        let creature = CreatureDefinition {
            id: 1,
            name: "Empty".to_string(),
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

        assert!(creature.validate().is_err());
        assert!(
            creature
                .validate()
                .unwrap_err()
                .to_string()
                .contains("at least one mesh")
        );
    }

    #[test]
    fn test_creature_definition_validate_transform_mismatch() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 1,
            name: "Mismatch".to_string(),
            meshes: vec![mesh.clone(), mesh],
            mesh_transforms: vec![MeshTransform::identity()], // Only 1 transform for 2 meshes
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert!(creature.validate().is_err());
        assert!(
            creature
                .validate()
                .unwrap_err()
                .to_string()
                .contains("must match")
        );
    }

    #[test]
    fn test_creature_definition_validate_negative_scale() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 1,
            name: "Negative Scale".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: -1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert!(creature.validate().is_err());
        assert!(
            creature
                .validate()
                .unwrap_err()
                .to_string()
                .contains("must be positive")
        );
    }

    #[test]
    fn test_creature_definition_total_vertices() {
        let mesh1 = create_test_triangle_mesh(); // 3 vertices
        let mesh2 = create_test_triangle_mesh(); // 3 vertices

        let creature = CreatureDefinition {
            id: 1,
            name: "Multi-mesh".to_string(),
            meshes: vec![mesh1, mesh2],
            mesh_transforms: vec![MeshTransform::identity(), MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert_eq!(creature.total_vertices(), 6);
    }

    #[test]
    fn test_creature_definition_total_triangles() {
        let mesh1 = create_test_triangle_mesh(); // 1 triangle (3 indices / 3)
        let mesh2 = create_test_triangle_mesh(); // 1 triangle

        let creature = CreatureDefinition {
            id: 1,
            name: "Multi-mesh".to_string(),
            meshes: vec![mesh1, mesh2],
            mesh_transforms: vec![MeshTransform::identity(), MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert_eq!(creature.total_triangles(), 2);
    }

    #[test]
    fn test_creature_definition_with_color_tint() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 1,
            name: "Tinted".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: Some([0.5, 0.5, 1.0, 1.0]), // Blue tint
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        assert!(creature.color_tint.is_some());
        assert_eq!(creature.color_tint.unwrap(), [0.5, 0.5, 1.0, 1.0]);
    }

    #[test]
    fn test_foot_ground_offset_legs_below_origin() {
        // Creature with legs extending 0.6 units below origin at scale 0.72
        let leg_mesh = MeshDefinition {
            name: Some("left_leg".to_string()),
            vertices: vec![
                [-0.15, -0.6, -0.1],
                [0.15, -0.6, -0.1],
                [0.15, 0.0, -0.1],
                [-0.15, 0.0, -0.1],
            ],
            indices: vec![0, 1, 2, 2, 3, 0],
            normals: None,
            uvs: None,
            color: [0.36, 0.5, 0.22, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let creature = CreatureDefinition {
            id: 1,
            name: "Goblin-like".to_string(),
            meshes: vec![leg_mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 0.72,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        // min_y = -0.6, scale = 0.72  →  offset = 0.6 × 0.72 = 0.432
        let offset = creature.foot_ground_offset();
        assert!(
            (offset - 0.432).abs() < 1e-5,
            "expected 0.432, got {offset}"
        );
    }

    #[test]
    fn test_foot_ground_offset_all_above_origin() {
        // Creature whose geometry is entirely above Y = 0 (e.g. a hat or floating orb)
        let orb_mesh = MeshDefinition {
            name: Some("orb".to_string()),
            vertices: vec![[0.0, 0.5, 0.0], [0.5, 1.0, 0.0], [-0.5, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let creature = CreatureDefinition {
            id: 2,
            name: "FloatingOrb".to_string(),
            meshes: vec![orb_mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        // All vertices at Y >= 0 → no lift needed
        assert_eq!(creature.foot_ground_offset(), 0.0);
    }

    #[test]
    fn test_foot_ground_offset_exactly_at_origin() {
        // Mesh with lowest vertex exactly at Y = 0
        let mesh = MeshDefinition {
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
        };
        let creature = CreatureDefinition {
            id: 3,
            name: "FloorLevel".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 2.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        assert_eq!(creature.foot_ground_offset(), 0.0);
    }

    #[test]
    fn test_foot_ground_offset_bandit_scale() {
        // Simulate Bandit: legs from Y = -1.0 to 0.0 at scale = 1.0
        let leg_mesh = MeshDefinition {
            name: Some("left_leg".to_string()),
            vertices: vec![
                [-0.15, -1.0, -0.1],
                [0.15, -1.0, -0.1],
                [0.15, 0.0, -0.1],
                [-0.15, 0.0, -0.1],
            ],
            indices: vec![0, 1, 2, 2, 3, 0],
            normals: None,
            uvs: None,
            color: [0.7, 0.72, 0.76, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let creature = CreatureDefinition {
            id: 4,
            name: "Bandit-like".to_string(),
            meshes: vec![leg_mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        // min_y = -1.0, scale = 1.0  →  offset = 1.0
        let offset = creature.foot_ground_offset();
        assert!((offset - 1.0).abs() < 1e-5, "expected 1.0, got {offset}");
    }

    #[test]
    fn test_foot_ground_offset_multi_mesh_deepest_wins() {
        // Two meshes: one with feet at -0.3, one with feet at -0.8 — the deeper one wins
        let shallow_mesh = MeshDefinition {
            name: Some("torso".to_string()),
            vertices: vec![[0.0, -0.3, 0.0], [0.5, 0.5, 0.0], [-0.5, 0.5, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let deep_mesh = MeshDefinition {
            name: Some("left_leg".to_string()),
            vertices: vec![[0.0, -0.8, 0.0], [0.2, 0.0, 0.0], [-0.2, 0.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let creature = CreatureDefinition {
            id: 5,
            name: "MultiMesh".to_string(),
            meshes: vec![shallow_mesh, deep_mesh],
            mesh_transforms: vec![MeshTransform::identity(), MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        // min_y = -0.8, scale = 1.0  →  offset = 0.8
        let offset = creature.foot_ground_offset();
        assert!((offset - 0.8).abs() < 1e-5, "expected 0.8, got {offset}");
    }

    #[test]
    fn test_foot_ground_offset_respects_mesh_transform_y_translation() {
        // A mesh with lowest vertex at Y = -0.2, but its mesh_transform translates it down by -0.4.
        // Effective min_y in parent space = -0.2 + (-0.4) = -0.6
        let mesh = MeshDefinition {
            name: None,
            vertices: vec![[0.0, -0.2, 0.0], [0.5, 0.5, 0.0], [-0.5, 0.5, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let shifted_transform = MeshTransform {
            translation: [0.0, -0.4, 0.0],
            rotation: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        };
        let creature = CreatureDefinition {
            id: 6,
            name: "ShiftedMesh".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![shifted_transform],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        // min_y (in parent space) = -0.2 * 1.0 + (-0.4) = -0.6; scale = 1.0  →  offset = 0.6
        let offset = creature.foot_ground_offset();
        assert!((offset - 0.6).abs() < 1e-5, "expected 0.6, got {offset}");
    }

    #[test]
    fn test_mesh_definition_serialization() {
        let mesh = create_test_triangle_mesh();
        let serialized = ron::to_string(&mesh).expect("Failed to serialize");
        let deserialized: MeshDefinition =
            ron::from_str(&serialized).expect("Failed to deserialize");
        assert_eq!(mesh, deserialized);
    }

    #[test]
    fn test_creature_definition_serialization() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 1,
            name: "Test".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };

        let serialized = ron::to_string(&creature).expect("Failed to serialize");
        let deserialized: CreatureDefinition =
            ron::from_str(&serialized).expect("Failed to deserialize");
        assert_eq!(creature.id, deserialized.id);
        assert_eq!(creature.name, deserialized.name);
    }

    #[test]
    fn test_creature_definition_glb_path_only_is_valid() {
        let creature = CreatureDefinition {
            id: 100,
            name: "GlbOnly".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/test.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        assert!(creature.validate().is_ok());
    }

    #[test]
    fn test_creature_definition_glb_and_meshes_both_set_returns_error() {
        let mesh = create_test_triangle_mesh();
        let creature = CreatureDefinition {
            id: 101,
            name: "Ambiguous".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/test.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        let err = creature.validate().unwrap_err();
        assert!(matches!(err, ValidationError::Structural(_)));
    }

    #[test]
    fn test_creature_definition_no_glb_no_meshes_returns_error() {
        let creature = CreatureDefinition {
            id: 102,
            name: "Neither".to_string(),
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
        let err = creature.validate().unwrap_err();
        assert!(matches!(err, ValidationError::EmptyField(_)));
    }

    #[test]
    fn test_foot_ground_offset_glb_only_uses_glb_y_offset() {
        // GLB-only creature: foot_ground_offset() returns glb_y_offset * scale
        let creature = CreatureDefinition {
            id: 200,
            name: "GLB Goblin".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/creatures/goblin.glb".to_string()),
            glb_y_offset: 0.9534,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        let offset = creature.foot_ground_offset();
        assert!(
            (offset - 0.9534).abs() < 1e-5,
            "expected 0.9534, got {}",
            offset
        );
    }

    #[test]
    fn test_foot_ground_offset_glb_only_with_scale() {
        // GLB-only creature with scale != 1.0: offset is glb_y_offset * scale
        let creature = CreatureDefinition {
            id: 201,
            name: "Big GLB Ogre".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 2.0,
            color_tint: None,
            glb_path: Some("assets/meshes/creatures/ogre.glb".to_string()),
            glb_y_offset: 0.9553,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        let offset = creature.foot_ground_offset();
        let expected = 0.9553_f32 * 2.0;
        assert!(
            (offset - expected).abs() < 1e-4,
            "expected {}, got {}",
            expected,
            offset
        );
    }

    #[test]
    fn test_glb_fields_missing_from_ron_load_with_defaults() {
        let ron_text = "(id: 7, name: \"Old\", meshes: [], mesh_transforms: [], scale: 1.0, \
                        glb_path: Some(\"assets/meshes/old.glb\"))";
        let def: CreatureDefinition = ron::from_str(ron_text).unwrap();
        assert_eq!(def.glb_yaw, 0.0);
        assert_eq!(def.glb_axis_scale, [1.0, 1.0, 1.0]);
        assert!(def.validate().is_ok());
    }

    #[test]
    fn test_glb_fields_round_trip_through_ron() {
        let def = CreatureDefinition {
            id: 8,
            name: "Turned".to_string(),
            glb_path: Some("assets/meshes/turned.glb".to_string()),
            glb_yaw: 135.5,
            glb_axis_scale: [0.5, 2.0, 1.25],
            ..CreatureDefinition::default()
        };
        let text = ron::to_string(&def).unwrap();
        let back: CreatureDefinition = ron::from_str(&text).unwrap();
        assert_eq!(back, def);
    }

    #[test]
    fn test_foot_ground_offset_glb_scales_with_axis_scale_y() {
        let def = CreatureDefinition {
            glb_path: Some("assets/meshes/tall.glb".to_string()),
            glb_y_offset: 0.5,
            scale: 2.0,
            glb_axis_scale: [1.0, 3.0, 1.0],
            ..CreatureDefinition::default()
        };
        assert!((def.foot_ground_offset() - 3.0).abs() < 1e-6);
        // X and Z stretch and yaw do not move the model's base.
        let wide = CreatureDefinition {
            glb_axis_scale: [4.0, 1.0, 4.0],
            glb_yaw: 77.0,
            ..def
        };
        assert!((wide.foot_ground_offset() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_validate_rejects_bad_glb_yaw_and_axis_scale() {
        let base = CreatureDefinition {
            glb_path: Some("assets/meshes/x.glb".to_string()),
            ..CreatureDefinition::default()
        };
        assert!(base.validate().is_ok());
        for axis in [
            [0.0, 1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, f32::NAN],
            [f32::INFINITY, 1.0, 1.0],
        ] {
            let def = CreatureDefinition {
                glb_axis_scale: axis,
                ..base.clone()
            };
            assert!(def.validate().is_err(), "{axis:?} must be rejected");
        }
        let def = CreatureDefinition {
            glb_yaw: f32::NAN,
            ..base
        };
        assert!(def.validate().is_err());
    }

    #[test]
    fn test_foot_ground_offset_glb_zero_offset_returns_zero() {
        // GLB-only creature with glb_y_offset = 0.0 returns 0.0 (base already at ground)
        let creature = CreatureDefinition {
            id: 202,
            name: "Flat GLB".to_string(),
            meshes: vec![],
            mesh_transforms: vec![],
            scale: 1.0,
            color_tint: None,
            glb_path: Some("assets/meshes/landscape/brush/shrub.glb".to_string()),
            glb_y_offset: 0.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        assert_eq!(creature.foot_ground_offset(), 0.0);
    }

    #[test]
    fn test_foot_ground_offset_ron_inline_ignores_glb_y_offset() {
        // Inline-mesh creature: glb_y_offset is ignored; vertex data drives the offset
        let mesh = MeshDefinition {
            name: None,
            vertices: vec![[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.0, 0.0, 0.0]],
            indices: vec![0, 1, 2],
            normals: None,
            uvs: None,
            color: [1.0, 1.0, 1.0, 1.0],
            lod_levels: None,
            lod_distances: None,
            material: None,
            texture_path: None,
        };
        let creature = CreatureDefinition {
            id: 203,
            name: "RON Mesh".to_string(),
            meshes: vec![mesh],
            mesh_transforms: vec![MeshTransform::identity()],
            scale: 1.0,
            color_tint: None,
            glb_path: None,
            // Even if a non-zero glb_y_offset is accidentally set, the RON path ignores it
            glb_y_offset: 99.0,
            glb_scene_index: 0,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
        };
        // min vertex Y = -0.5; scale = 1.0; expected offset = 0.5 (from vertex data, not 99.0)
        let offset = creature.foot_ground_offset();
        assert!(
            (offset - 0.5).abs() < 1e-5,
            "expected 0.5 from vertex data, got {}",
            offset
        );
    }
}
