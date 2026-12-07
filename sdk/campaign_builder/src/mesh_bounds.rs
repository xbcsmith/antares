// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Size and ground placement of mesh definitions.
//!
//! Bounding boxes are measured in *model space*: before the definition's own
//! `scale` and before any placement scale. [`placement_profile`] supplies the
//! scale and origin height the game applies for each [`MeshKind`], so the
//! editor reports the size a mesh really has in game.
//!
//! GLB bounds come from the `POSITION` accessor bounds of every primitive in the
//! selected scene, transformed by the composed node matrices. Under rotations
//! that are not multiples of 90 degrees the resulting box can be slightly larger
//! than the geometry it encloses.

use crate::mesh_store::MeshKind;
use antares::domain::visual::{CreatureDefinition, MeshTransform};
use antares::game::systems::furniture_rendering::imported_furniture_scale;
use antares::game::systems::item_world_events::{dropped_item_spawn_y, stand_item_meshes_upright};
use antares::game::systems::map::ground_lift;
use std::borrow::Cow;
use std::path::{Component, Path};
use thiserror::Error;

/// Default footprint, in tiles, that "Fit to tile" scales a mesh to.
pub const FIT_TILE_TARGET: f32 = 0.9;

/// Smallest placement scale the game applies to landscape.
const MIN_LANDSCAPE_SCALE: f32 = 0.0001;

/// Column-major 4×4 transform, as stored by glTF.
pub(crate) type Matrix = [[f32; 4]; 4];

pub(crate) const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Why a size could not be computed.
#[derive(Debug, Clone, Error, PartialEq)]
pub enum MeshBoundsError {
    /// The GLB file could not be read.
    #[error("cannot read {path}: {message}")]
    Read {
        /// File that was read.
        path: String,
        /// Operating system message.
        message: String,
    },
    /// The GLB file is not valid glTF.
    #[error("invalid GLB: {0}")]
    Parse(String),
    /// The selected scene does not exist.
    #[error("scene {index} does not exist; the file has {count} scene(s)")]
    NoScene {
        /// Requested scene index.
        index: usize,
        /// Number of scenes in the file.
        count: usize,
    },
    /// There are no vertices to measure.
    #[error("the mesh has no geometry")]
    NoGeometry,
    /// A primitive lacks the `POSITION` minimum and maximum glTF requires.
    #[error("a primitive of mesh {0} has no POSITION bounds")]
    MissingPositionBounds(String),
    /// A GLB path that must stay inside the campaign does not.
    #[error("unsafe GLB path '{0}'")]
    UnsafePath(String),
    /// A GLB definition was measured without an open campaign.
    #[error("no campaign is open")]
    NoCampaign,
    /// The mesh is flat along both horizontal axes.
    #[error("the mesh has no width or depth to fit")]
    ZeroExtent,
    /// The context multiplier is not a positive number.
    #[error("the placement scale must be positive, got {0}")]
    InvalidMultiplier(f32),
    /// The target size is not a positive number.
    #[error("the target size must be positive, got {0}")]
    InvalidTarget(f32),
}

/// Axis-aligned bounding box in model space.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::MeshBounds;
///
/// let bounds = MeshBounds { min: [-1.0, 0.0, -0.5], max: [1.0, 3.0, 0.5] };
/// assert_eq!(bounds.size(), [2.0, 3.0, 1.0]);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshBounds {
    /// Smallest X, Y and Z.
    pub min: [f32; 3],
    /// Largest X, Y and Z.
    pub max: [f32; 3],
}

impl MeshBounds {
    /// Extent along X, Y and Z.
    pub fn size(&self) -> [f32; 3] {
        std::array::from_fn(|axis| self.max[axis] - self.min[axis])
    }

    pub(crate) fn include(bounds: &mut Option<Self>, point: [f32; 3]) {
        let current = bounds.get_or_insert(Self {
            min: point,
            max: point,
        });
        for (axis, value) in point.into_iter().enumerate() {
            current.min[axis] = current.min[axis].min(value);
            current.max[axis] = current.max[axis].max(value);
        }
    }
}

/// What was learned from parsing a GLB file.
#[derive(Debug, Clone, PartialEq)]
pub struct GlbInspection {
    /// Number of scenes in the file.
    pub scene_count: usize,
    /// Bounds of the requested scene.
    pub bounds: Result<MeshBounds, MeshBoundsError>,
}

/// Parses GLB bytes and measures scene `scene_index`.
///
/// # Errors
///
/// Returns [`MeshBoundsError::Parse`] when the bytes are not valid glTF.
/// Problems with the selected scene are reported in
/// [`GlbInspection::bounds`], so the scene count is still available.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::inspect_glb;
///
/// assert!(inspect_glb(b"not a glb", 0).is_err());
/// ```
pub fn inspect_glb(bytes: &[u8], scene_index: usize) -> Result<GlbInspection, MeshBoundsError> {
    let gltf = gltf::Gltf::from_slice(bytes).map_err(|e| MeshBoundsError::Parse(e.to_string()))?;
    let scene_count = gltf.document.scenes().count();
    let bounds = match gltf.document.scenes().nth(scene_index) {
        Some(scene) => scene_bounds(&gltf.document, &scene),
        None => Err(MeshBoundsError::NoScene {
            index: scene_index,
            count: scene_count,
        }),
    };
    Ok(GlbInspection {
        scene_count,
        bounds,
    })
}

/// Reads a GLB file and measures scene `scene_index`.
///
/// # Errors
///
/// As [`inspect_glb`], plus [`MeshBoundsError::Read`].
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::inspect_glb_file;
/// use std::path::Path;
///
/// assert!(inspect_glb_file(Path::new("missing.glb"), 0).is_err());
/// ```
pub fn inspect_glb_file(path: &Path, scene_index: usize) -> Result<GlbInspection, MeshBoundsError> {
    let bytes = std::fs::read(path).map_err(|e| MeshBoundsError::Read {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    inspect_glb(&bytes, scene_index)
}

fn scene_bounds(
    document: &gltf::Document,
    scene: &gltf::Scene<'_>,
) -> Result<MeshBounds, MeshBoundsError> {
    let mut bounds = None;
    let mut visited = vec![false; document.nodes().count()];
    let mut stack: Vec<(gltf::Node<'_>, Matrix)> =
        scene.nodes().map(|node| (node, IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        // A node reached twice means the file is not a tree.
        if std::mem::replace(&mut visited[node.index()], true) {
            continue;
        }
        let world = multiply(&parent, &node.transform().matrix());
        stack.extend(node.children().map(|child| (child, world)));
        let Some(mesh) = node.mesh() else {
            continue;
        };
        // glTF ignores the node transform of skinned meshes.
        let matrix = if node.skin().is_some() {
            IDENTITY
        } else {
            world
        };
        for primitive in mesh.primitives() {
            let (min, max) = position_bounds(&primitive).ok_or_else(|| {
                MeshBoundsError::MissingPositionBounds(
                    mesh.name().unwrap_or("(unnamed)").to_string(),
                )
            })?;
            for corner in 0..8 {
                let point = std::array::from_fn(|axis| {
                    if corner & (1 << axis) == 0 {
                        min[axis]
                    } else {
                        max[axis]
                    }
                });
                MeshBounds::include(&mut bounds, transform_point(&matrix, point));
            }
        }
    }
    bounds.ok_or(MeshBoundsError::NoGeometry)
}

/// The declared minimum and maximum of a primitive's `POSITION` accessor.
fn position_bounds(primitive: &gltf::Primitive<'_>) -> Option<([f32; 3], [f32; 3])> {
    let accessor = primitive.get(&gltf::Semantic::Positions)?;
    let read = |value: gltf::json::Value| -> Option<[f32; 3]> {
        match value.as_array()?.as_slice() {
            [x, y, z] => Some([x.as_f64()? as f32, y.as_f64()? as f32, z.as_f64()? as f32]),
            _ => None,
        }
    };
    Some((read(accessor.min()?)?, read(accessor.max()?)?))
}

pub(crate) fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|column| {
        std::array::from_fn(|row| (0..4).map(|k| a[k][row] * b[column][k]).sum())
    })
}

pub(crate) fn transform_point(matrix: &Matrix, point: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|row| {
        matrix[0][row] * point[0]
            + matrix[1][row] * point[1]
            + matrix[2][row] * point[2]
            + matrix[3][row]
    })
}

/// Applies a mesh transform the way the game does: scale, then intrinsic XYZ
/// Euler rotation (`Rx · Ry · Rz`), then translation.
pub(crate) fn apply_transform(transform: &MeshTransform, point: [f32; 3]) -> [f32; 3] {
    let [x, y, z]: [f32; 3] = std::array::from_fn(|axis| point[axis] * transform.scale[axis]);
    let [pitch, yaw, roll] = transform.rotation;
    let (sin, cos) = roll.sin_cos();
    let (x, y) = (x * cos - y * sin, x * sin + y * cos);
    let (sin, cos) = yaw.sin_cos();
    let (x, z) = (x * cos + z * sin, z * cos - x * sin);
    let (sin, cos) = pitch.sin_cos();
    let (y, z) = (y * cos - z * sin, y * sin + z * cos);
    [
        x + transform.translation[0],
        y + transform.translation[1],
        z + transform.translation[2],
    ]
}

/// Bounds of a definition's inline meshes with their `mesh_transforms` applied,
/// or `None` when there are no vertices.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::inline_bounds;
///
/// assert!(inline_bounds(&CreatureDefinition::default()).is_none());
/// ```
pub fn inline_bounds(definition: &CreatureDefinition) -> Option<MeshBounds> {
    let mut bounds = None;
    let identity = MeshTransform::identity();
    for (index, mesh) in definition.meshes.iter().enumerate() {
        let transform = definition.mesh_transforms.get(index).unwrap_or(&identity);
        for &vertex in &mesh.vertices {
            MeshBounds::include(&mut bounds, apply_transform(transform, vertex));
        }
    }
    bounds
}

/// Whether the game renders `definition` from its GLB file.
pub fn uses_glb(definition: &CreatureDefinition) -> bool {
    definition.glb_path.is_some() && definition.meshes.is_empty()
}

/// Checks that a stored GLB path is campaign-relative, below `assets/`, and
/// does not climb out with `..`.
///
/// # Errors
///
/// Returns [`MeshBoundsError::UnsafePath`] otherwise.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::validate_glb_path;
///
/// assert!(validate_glb_path("assets/meshes/objects/door.glb").is_ok());
/// assert!(validate_glb_path("assets/../secret.glb").is_err());
/// assert!(validate_glb_path("/tmp/door.glb").is_err());
/// ```
pub fn validate_glb_path(path: &str) -> Result<(), MeshBoundsError> {
    let inside = path.starts_with("assets/")
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if inside {
        Ok(())
    } else {
        Err(MeshBoundsError::UnsafePath(path.to_string()))
    }
}

/// Bounds of the model as authored, before `glb_yaw` and `glb_axis_scale`:
/// the selected GLB scene for GLB-only definitions, otherwise the inline meshes.
///
/// This is the box `glb_y_offset` is measured against; see
/// [`definition_bounds`] for the box the game places.
///
/// # Errors
///
/// Returns an error when the GLB path is unsafe, the file cannot be measured,
/// no campaign is open for a GLB definition, or there is no geometry.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::{model_bounds, MeshBoundsError};
///
/// assert_eq!(
///     model_bounds(None, &CreatureDefinition::default()),
///     Err(MeshBoundsError::NoGeometry)
/// );
/// ```
pub fn model_bounds(
    campaign_dir: Option<&Path>,
    definition: &CreatureDefinition,
) -> Result<MeshBounds, MeshBoundsError> {
    match definition.glb_path.as_deref() {
        Some(path) if uses_glb(definition) => {
            validate_glb_path(path)?;
            let dir = campaign_dir.ok_or(MeshBoundsError::NoCampaign)?;
            inspect_glb_file(&dir.join(path), definition.glb_scene_index)?.bounds
        }
        _ => inline_bounds(definition).ok_or(MeshBoundsError::NoGeometry),
    }
}

/// Bounds of a definition as the game spawns it, before the placement root's
/// own scale and rotation: [`model_bounds`] with `glb_axis_scale` and
/// `glb_yaw` applied for GLB-only definitions.
///
/// # Errors
///
/// As [`model_bounds`].
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::{definition_bounds, MeshBoundsError};
///
/// assert_eq!(
///     definition_bounds(None, &CreatureDefinition::default()),
///     Err(MeshBoundsError::NoGeometry)
/// );
/// ```
pub fn definition_bounds(
    campaign_dir: Option<&Path>,
    definition: &CreatureDefinition,
) -> Result<MeshBounds, MeshBoundsError> {
    model_bounds(campaign_dir, definition).map(|bounds| adjust_for_glb(definition, &bounds))
}

/// Applies `glb_axis_scale`, then `glb_yaw`, to `bounds` of a GLB-only
/// definition, as the game does on its `GlbModelNode`. Other definitions and
/// default values return `bounds` unchanged.
///
/// The result is the axis-aligned box around the turned box, so a yaw that is
/// not a multiple of 90 degrees reports a slightly larger footprint than the
/// model's own geometry.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::{adjust_for_glb, MeshBounds};
///
/// let mesh = CreatureDefinition {
///     glb_path: Some("assets/meshes/a.glb".to_string()),
///     glb_yaw: 90.0,
///     glb_axis_scale: [1.0, 2.0, 3.0],
///     ..CreatureDefinition::default()
/// };
/// let bounds = MeshBounds { min: [0.0; 3], max: [1.0, 1.0, 1.0] };
/// let size = adjust_for_glb(&mesh, &bounds).size();
/// // Stretched to 1 x 2 x 3, then turned: width and depth swap.
/// assert!((size[0] - 3.0).abs() < 1e-5 && (size[1] - 2.0).abs() < 1e-5);
/// assert!((size[2] - 1.0).abs() < 1e-5);
/// ```
pub fn adjust_for_glb(definition: &CreatureDefinition, bounds: &MeshBounds) -> MeshBounds {
    if !uses_glb(definition) {
        return *bounds;
    }
    let mut adjusted = None;
    for corner in 0..8 {
        let point = std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                bounds.min[axis]
            } else {
                bounds.max[axis]
            }
        });
        MeshBounds::include(
            &mut adjusted,
            apply_glb_adjustment(definition.glb_yaw, definition.glb_axis_scale, point),
        );
    }
    adjusted.unwrap_or(*bounds)
}

/// Scales `point` per axis, then turns it by `yaw_degrees` about Y; the same
/// order as the game's `glb_model_transform`.
pub(crate) fn apply_glb_adjustment(
    yaw_degrees: f32,
    axis_scale: [f32; 3],
    point: [f32; 3],
) -> [f32; 3] {
    let [x, y, z]: [f32; 3] = std::array::from_fn(|axis| point[axis] * axis_scale[axis]);
    let (sin, cos) = yaw_degrees.to_radians().sin_cos();
    [x * cos + z * sin, y, z * cos - x * sin]
}

/// Dimensions of a mesh in world units (one tile is 1.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldSize {
    /// Extent along X.
    pub width: f32,
    /// Extent along Y.
    pub height: f32,
    /// Extent along Z.
    pub depth: f32,
}

/// Size of `bounds` when spawned at `applied_scale`.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::{size_in_game, MeshBounds};
///
/// let bounds = MeshBounds { min: [0.0, 0.0, 0.0], max: [1.0, 2.0, 3.0] };
/// let size = size_in_game(&bounds, 0.5);
/// assert_eq!((size.width, size.height, size.depth), (0.5, 1.0, 1.5));
/// ```
pub fn size_in_game(bounds: &MeshBounds, applied_scale: f32) -> WorldSize {
    let [width, height, depth] = bounds.size().map(|extent| extent * applied_scale);
    WorldSize {
        width,
        height,
        depth,
    }
}

/// The `glb_y_offset` that puts the lowest point of `bounds` on the floor:
/// `max(-min_y, 0)`, rounded to four decimals. Meshes that already start above
/// the origin cannot be lowered by an offset.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::{snap_y_offset, MeshBounds};
///
/// let sunk = MeshBounds { min: [0.0, -0.123_45, 0.0], max: [1.0, 1.0, 1.0] };
/// assert_eq!(snap_y_offset(&sunk), 0.1235);
/// ```
pub fn snap_y_offset(bounds: &MeshBounds) -> f32 {
    let lift = (-bounds.min[1]).max(0.0);
    (lift * 10_000.0).round() / 10_000.0
}

/// The mesh `scale` at which the wider of width and depth equals `target`
/// once `context_multiplier` is applied on top.
///
/// # Errors
///
/// Returns an error for a non-positive multiplier or target, or when the mesh
/// has neither width nor depth.
///
/// # Examples
///
/// ```
/// use campaign_builder::mesh_bounds::{fit_scale, MeshBounds, FIT_TILE_TARGET};
///
/// let bounds = MeshBounds { min: [-1.0, 0.0, -0.5], max: [1.0, 1.0, 0.5] };
/// let scale = fit_scale(&bounds, 1.0, FIT_TILE_TARGET).unwrap();
/// assert!((scale - 0.45).abs() < 1e-6);
/// ```
pub fn fit_scale(
    bounds: &MeshBounds,
    context_multiplier: f32,
    target: f32,
) -> Result<f32, MeshBoundsError> {
    let positive = |value: f32| value.is_finite() && value > 0.0;
    if !positive(context_multiplier) {
        return Err(MeshBoundsError::InvalidMultiplier(context_multiplier));
    }
    if !positive(target) {
        return Err(MeshBoundsError::InvalidTarget(target));
    }
    let [width, _, depth] = bounds.size();
    let footprint = width.max(depth);
    if !positive(footprint) {
        return Err(MeshBoundsError::ZeroExtent);
    }
    Ok(target / (footprint * context_multiplier))
}

/// Placement data outside the mesh definition that affects its size or height.
/// Each [`MeshKind`] reads only its own fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacementContext {
    /// Creature: scale replacing the mesh `scale`.
    pub creature_scale_override: Option<f32>,
    /// Furniture: the resolved `FurnitureDefinition.scale`.
    pub furniture_scale: f32,
    /// Landscape: the definition's `default_scale`.
    pub landscape_default_scale: f32,
    /// Landscape: scale of one placement, replacing the default.
    pub landscape_placement_scale: Option<f32>,
    /// Landscape: manual height adjustment of one placement.
    pub landscape_y_offset: f32,
    /// Item: whether the tile grows grass or trees.
    pub item_on_vegetation: bool,
}

impl Default for PlacementContext {
    fn default() -> Self {
        Self {
            creature_scale_override: None,
            furniture_scale: 1.0,
            landscape_default_scale: 1.0,
            landscape_placement_scale: None,
            landscape_y_offset: 0.0,
            item_on_vegetation: false,
        }
    }
}

/// How the game sizes and places a mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacementProfile {
    /// Scale of the spawned root entity.
    pub applied_scale: f32,
    /// World Y of the model origin above the floor.
    pub origin_height: f32,
    /// `applied_scale` divided by the mesh `scale`: what the context multiplies
    /// on top of it. `1.0` when the context replaces the mesh scale.
    pub context_multiplier: f32,
    /// `glb_yaw` in degrees for a GLB-only definition, otherwise `0.0`.
    pub model_yaw: f32,
    /// `glb_axis_scale` for a GLB-only definition, otherwise all ones.
    pub model_axis_scale: [f32; 3],
}

/// The applied scale and origin height the game uses for `definition` as `kind`.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::{placement_profile, PlacementContext};
/// use campaign_builder::mesh_store::MeshKind;
///
/// let mesh = CreatureDefinition { scale: 0.5, ..CreatureDefinition::default() };
/// let context = PlacementContext { furniture_scale: 3.0, ..PlacementContext::default() };
/// let profile = placement_profile(MeshKind::Furniture, &mesh, &context);
/// assert_eq!(profile.applied_scale, 1.5);
/// ```
pub fn placement_profile(
    kind: MeshKind,
    definition: &CreatureDefinition,
    context: &PlacementContext,
) -> PlacementProfile {
    let mesh_scale = definition.scale;
    let (applied_scale, context_multiplier, origin_height) = match kind {
        MeshKind::Creature => (
            context.creature_scale_override.unwrap_or(mesh_scale),
            1.0,
            definition.foot_ground_offset(),
        ),
        MeshKind::Object => (mesh_scale, 1.0, definition.foot_ground_offset()),
        MeshKind::Furniture => {
            let applied = imported_furniture_scale(context.furniture_scale, definition);
            (
                applied,
                context.furniture_scale,
                ground_lift(definition, applied),
            )
        }
        MeshKind::Landscape => {
            let placement = context
                .landscape_placement_scale
                .unwrap_or(context.landscape_default_scale)
                .max(MIN_LANDSCAPE_SCALE);
            let applied = placement * mesh_scale;
            (
                applied,
                placement,
                context.landscape_y_offset + ground_lift(definition, applied),
            )
        }
        MeshKind::Item => (
            mesh_scale,
            1.0,
            dropped_item_spawn_y(definition, context.item_on_vegetation),
        ),
    };
    let (model_yaw, model_axis_scale) = if uses_glb(definition) {
        (definition.glb_yaw, definition.glb_axis_scale)
    } else {
        (0.0, [1.0; 3])
    };
    PlacementProfile {
        applied_scale,
        origin_height,
        context_multiplier,
        model_yaw,
        model_axis_scale,
    }
}

/// The definition as the game poses it: dropped items with inline meshes stand
/// upright (without their floor shadow); every other kind is unchanged.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_bounds::posed_definition;
/// use campaign_builder::mesh_store::MeshKind;
///
/// let mesh = CreatureDefinition::default();
/// assert_eq!(*posed_definition(MeshKind::Object, &mesh), mesh);
/// ```
pub fn posed_definition(
    kind: MeshKind,
    definition: &CreatureDefinition,
) -> Cow<'_, CreatureDefinition> {
    if kind != MeshKind::Item || uses_glb(definition) {
        return Cow::Borrowed(definition);
    }
    let mut posed = definition.clone();
    posed
        .mesh_transforms
        .resize(posed.meshes.len(), MeshTransform::identity());
    stand_item_meshes_upright(&mut posed);
    let (meshes, transforms) = posed
        .meshes
        .into_iter()
        .zip(posed.mesh_transforms)
        .filter(|(mesh, _)| mesh.name.as_deref() != Some("shadow_quad"))
        .unzip();
    posed.meshes = meshes;
    posed.mesh_transforms = transforms;
    Cow::Owned(posed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use antares::domain::visual::MeshDefinition;
    use std::f32::consts::FRAC_PI_2;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/test_campaign/assets/meshes/objects")
            .join(name)
    }

    fn assert_close(actual: [f32; 3], expected: [f32; 3]) {
        for axis in 0..3 {
            assert!(
                (actual[axis] - expected[axis]).abs() < 1e-4,
                "{actual:?} != {expected:?}"
            );
        }
    }

    fn fixture_bounds(name: &str, scene: usize) -> MeshBounds {
        inspect_glb_file(&fixture(name), scene)
            .expect("fixture parses")
            .bounds
            .expect("fixture has bounds")
    }

    fn boxed(min: [f32; 3], max: [f32; 3]) -> MeshBounds {
        MeshBounds { min, max }
    }

    fn inline(vertices: Vec<[f32; 3]>, transform: MeshTransform) -> CreatureDefinition {
        CreatureDefinition {
            meshes: vec![MeshDefinition {
                name: None,
                vertices,
                indices: vec![0, 1, 2],
                normals: None,
                uvs: None,
                color: [1.0; 4],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: None,
            }],
            mesh_transforms: vec![transform],
            ..CreatureDefinition::default()
        }
    }

    // The fixtures hold a unit cube centred on its origin.

    #[test]
    fn test_glb_bounds_compose_parent_and_child_node_transforms() {
        // Parent translates by (1, 2, 3); child translates by (0.5, 0, 0) and
        // scales by (2, 3, 0.5).
        let bounds = fixture_bounds("node_transform.glb", 0);

        assert_close(bounds.min, [0.5, 0.5, 2.75]);
        assert_close(bounds.max, [2.5, 3.5, 3.25]);
        assert!((snap_y_offset(&bounds) - 0.0).abs() < 1e-4);
        let scale = fit_scale(&bounds, 1.0, FIT_TILE_TARGET).unwrap();
        assert!((scale - 0.45).abs() < 1e-4);
    }

    #[test]
    fn test_glb_bounds_follow_the_scene_index() {
        let first = fixture_bounds("two_scenes.glb", 0);
        // The second scene moves the cube down by 2 and doubles it.
        let second = fixture_bounds("two_scenes.glb", 1);

        assert_close(first.size(), [1.0, 1.0, 1.0]);
        assert_close(second.size(), [2.0, 2.0, 2.0]);
        assert!((snap_y_offset(&first) - 0.5).abs() < 1e-4);
        assert!((snap_y_offset(&second) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn test_glb_missing_scene_still_reports_the_scene_count() {
        let inspection = inspect_glb_file(&fixture("two_scenes.glb"), 5).unwrap();

        assert_eq!(inspection.scene_count, 2);
        assert_eq!(
            inspection.bounds,
            Err(MeshBoundsError::NoScene { index: 5, count: 2 })
        );
    }

    #[test]
    fn test_inline_bounds_apply_scale_rotation_then_translation() {
        // Rotating 90 degrees about X turns +Y into +Z.
        let definition = inline(
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            MeshTransform {
                translation: [10.0, 20.0, 30.0],
                rotation: [FRAC_PI_2, 0.0, 0.0],
                scale: [2.0, 3.0, 1.0],
            },
        );

        let bounds = inline_bounds(&definition).unwrap();

        assert_close(bounds.min, [10.0, 20.0, 30.0]);
        assert_close(bounds.max, [12.0, 20.0, 33.0]);
    }

    #[test]
    fn test_apply_transform_rotates_z_before_y_before_x() {
        // Intrinsic XYZ: Rz acts on the point first, Rx last.
        let transform = MeshTransform {
            rotation: [FRAC_PI_2, FRAC_PI_2, FRAC_PI_2],
            ..MeshTransform::identity()
        };

        // Rz: +X -> +Y; Ry leaves +Y; Rx: +Y -> +Z.
        assert_close(
            apply_transform(&transform, [1.0, 0.0, 0.0]),
            [0.0, 0.0, 1.0],
        );
    }

    #[test]
    fn test_snap_y_offset_below_at_and_above_zero() {
        for (min_y, expected) in [(-0.25, 0.25), (0.0, 0.0), (0.4, 0.0)] {
            let bounds = boxed([0.0, min_y, 0.0], [1.0, 1.0, 1.0]);
            assert_eq!(snap_y_offset(&bounds), expected, "min_y {min_y}");
        }
    }

    #[test]
    fn test_fit_scale_uses_the_longer_footprint_axis_and_multiplier() {
        let wide = boxed([0.0; 3], [4.0, 9.0, 1.0]);
        let deep = boxed([0.0; 3], [1.0, 9.0, 2.0]);

        assert!((fit_scale(&wide, 1.0, 0.8).unwrap() - 0.2).abs() < 1e-6);
        assert!((fit_scale(&deep, 1.0, 0.8).unwrap() - 0.4).abs() < 1e-6);
        assert!((fit_scale(&deep, 4.0, 0.8).unwrap() - 0.1).abs() < 1e-6);
    }

    #[test]
    fn test_fit_scale_rejects_degenerate_input() {
        let flat = boxed([0.0; 3], [0.0, 1.0, 0.0]);
        let cube = boxed([0.0; 3], [1.0; 3]);

        assert_eq!(fit_scale(&flat, 1.0, 0.9), Err(MeshBoundsError::ZeroExtent));
        assert!(fit_scale(&cube, 0.0, 0.9).is_err());
        assert!(fit_scale(&cube, 1.0, 0.0).is_err());
        assert!(fit_scale(&cube, f32::NAN, 0.9).is_err());
    }

    #[test]
    fn test_validate_glb_path_rejects_unsafe_paths() {
        assert!(validate_glb_path("assets/a/b.glb").is_ok());
        for path in [
            "/abs/assets/b.glb",
            "assets/../b.glb",
            "../assets/b.glb",
            "meshes/b.glb",
            "assets\\b.glb",
            "",
        ] {
            assert!(validate_glb_path(path).is_err(), "{path}");
        }
    }

    fn turned_glb(yaw: f32, axis: [f32; 3]) -> CreatureDefinition {
        CreatureDefinition {
            glb_path: Some("assets/meshes/objects/node_transform.glb".to_string()),
            glb_y_offset: 0.5,
            glb_yaw: yaw,
            glb_axis_scale: axis,
            ..CreatureDefinition::default()
        }
    }

    #[test]
    fn test_adjust_for_glb_stretches_then_turns_the_box() {
        let bounds = boxed([-1.0, 0.0, -0.5], [1.0, 2.0, 0.5]);
        let adjusted = adjust_for_glb(&turned_glb(90.0, [1.0, 2.0, 3.0]), &bounds);
        // Stretched to 2 x 4 x 3, then a quarter turn swaps width and depth.
        assert_close(adjusted.size(), [3.0, 4.0, 2.0]);
        assert_close(adjusted.min, [-1.5, 0.0, -1.0]);
    }

    #[test]
    fn test_adjust_for_glb_defaults_and_inline_meshes_are_unchanged() {
        let bounds = boxed([0.0; 3], [1.0, 2.0, 3.0]);
        assert_eq!(adjust_for_glb(&turned_glb(0.0, [1.0; 3]), &bounds), bounds);
        let inline = CreatureDefinition {
            glb_yaw: 45.0,
            glb_axis_scale: [2.0; 3],
            ..inline(vec![[0.0; 3]], MeshTransform::identity())
        };
        assert_eq!(adjust_for_glb(&inline, &bounds), bounds);
    }

    #[test]
    fn test_definition_bounds_follow_the_fields_and_model_bounds_do_not() {
        let dir = fixture("node_transform.glb");
        let dir = dir.ancestors().nth(4).unwrap();
        let plain = turned_glb(0.0, [1.0; 3]);
        let stretched = turned_glb(0.0, [2.0, 3.0, 4.0]);
        let raw = model_bounds(Some(dir), &plain).unwrap();
        assert_eq!(model_bounds(Some(dir), &stretched).unwrap(), raw);
        let size = definition_bounds(Some(dir), &stretched).unwrap().size();
        assert_close(
            size,
            [
                raw.size()[0] * 2.0,
                raw.size()[1] * 3.0,
                raw.size()[2] * 4.0,
            ],
        );
    }

    #[test]
    fn test_placement_profile_carries_glb_fields_only_for_glb_definitions() {
        let context = PlacementContext::default();
        let profile = placement_profile(
            MeshKind::Object,
            &turned_glb(30.0, [1.0, 2.0, 1.0]),
            &context,
        );
        assert_eq!(
            (profile.model_yaw, profile.model_axis_scale),
            (30.0, [1.0, 2.0, 1.0])
        );
        // glb_y_offset 0.5 * scale 1.0 * axis y 2.0
        assert!((profile.origin_height - 1.0).abs() < 1e-6);
        let inline = CreatureDefinition {
            glb_yaw: 30.0,
            ..inline(vec![[0.0; 3]], MeshTransform::identity())
        };
        let profile = placement_profile(MeshKind::Object, &inline, &context);
        assert_eq!(
            (profile.model_yaw, profile.model_axis_scale),
            (0.0, [1.0; 3])
        );
    }

    #[test]
    fn test_placement_profile_matches_the_game_for_every_kind() {
        let mesh = CreatureDefinition {
            scale: 0.5,
            glb_path: Some("assets/m.glb".to_string()),
            glb_y_offset: 0.8,
            ..CreatureDefinition::default()
        };
        let context = PlacementContext {
            creature_scale_override: Some(2.0),
            furniture_scale: 3.0,
            landscape_default_scale: 4.0,
            landscape_y_offset: 0.25,
            ..PlacementContext::default()
        };
        let profile = |kind| placement_profile(kind, &mesh, &context);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;

        // Creature: the override replaces the scale; the lift stays at mesh scale.
        let creature = profile(MeshKind::Creature);
        assert!(close(creature.applied_scale, 2.0) && close(creature.origin_height, 0.4));
        let object = profile(MeshKind::Object);
        assert!(close(object.applied_scale, 0.5) && close(object.origin_height, 0.4));
        let furniture = profile(MeshKind::Furniture);
        assert!(close(furniture.applied_scale, 1.5) && close(furniture.origin_height, 1.2));
        assert!(close(furniture.context_multiplier, 3.0));
        let landscape = profile(MeshKind::Landscape);
        assert!(close(landscape.applied_scale, 2.0) && close(landscape.origin_height, 1.85));
        let item = profile(MeshKind::Item);
        assert!(close(item.applied_scale, 0.5));
        assert!(close(
            item.origin_height,
            dropped_item_spawn_y(&mesh, false)
        ));

        let placed = PlacementContext {
            landscape_placement_scale: Some(1.0),
            ..context
        };
        assert!(close(
            placement_profile(MeshKind::Landscape, &mesh, &placed).applied_scale,
            0.5
        ));
    }

    #[test]
    fn test_posed_definition_stands_inline_items_upright() {
        // A flat blade pointing along +Z becomes upright.
        let definition = inline(
            vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.0, 1.0]],
            MeshTransform::identity(),
        );

        let posed = posed_definition(MeshKind::Item, &definition);

        assert_close(inline_bounds(&posed).unwrap().size(), [0.1, 1.0, 0.0]);
        assert_eq!(*posed_definition(MeshKind::Object, &definition), definition);
    }
}
