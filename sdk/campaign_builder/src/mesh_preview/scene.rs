// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Builds the triangles of a mesh definition the way the game poses and colors
//! them.
//!
//! Geometry is kept in model space (after node transforms and
//! `mesh_transforms`), so changing the scale or ground offset needs no reload.
//! [`Geometry::draw`] places it using a [`PlacementProfile`].
//!
//! Matching the game:
//!
//! - GLB meshes use their own materials; the game ignores `color_tint` on them.
//! - Inline meshes multiply the mesh color (as vertex color) with the material
//!   or texture, and back faces are culled.
//! - Dropped items stand upright and show no textures.

use crate::mesh_bounds::{
    IDENTITY, Matrix, MeshBounds, MeshBoundsError, PlacementProfile, apply_glb_adjustment,
    apply_transform, multiply, posed_definition, transform_point, uses_glb, validate_glb_path,
};
use crate::mesh_preview::raster::{
    Camera, Frame, Lighting, Surface, Texture, Vec3, WorldTriangle, Wrap,
};
use crate::mesh_store::MeshKind;
use antares::domain::visual::{AlphaMode, CreatureDefinition, MeshDefinition, MeshTransform};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Alpha below which blended materials are not drawn; the preview does not blend.
const BLEND_CUTOFF: f32 = 0.05;

/// Alpha cutoff the game uses for masked inline materials.
const MASK_CUTOFF: f32 = 0.5;

/// Number of decoded textures kept before the cache starts over.
const TEXTURE_CACHE_LIMIT: usize = 64;

/// Identifies one version of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileStamp {
    modified: Option<SystemTime>,
    length: u64,
}

impl FileStamp {
    /// The stamp of `path`, or `None` when it cannot be inspected.
    pub fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self {
            modified: metadata.modified().ok(),
            length: metadata.len(),
        })
    }
}

type TextureKey = (PathBuf, Option<FileStamp>, Option<usize>);

/// Decoded textures, one per image file or per image embedded in a GLB.
#[derive(Debug, Default)]
pub struct TextureCache {
    entries: HashMap<TextureKey, Result<Arc<Texture>, String>>,
    decodes: usize,
}

impl TextureCache {
    /// How many images have been decoded.
    pub fn decodes(&self) -> usize {
        self.decodes
    }

    fn get(
        &mut self,
        key: TextureKey,
        bytes: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Result<Arc<Texture>, String> {
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        if self.entries.len() >= TEXTURE_CACHE_LIMIT {
            self.entries.clear();
        }
        self.decodes += 1;
        let decoded = bytes().and_then(|bytes| {
            let image = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
            Texture::from_image(image)
                .map(Arc::new)
                .ok_or_else(|| "empty image".to_string())
        });
        self.entries.insert(key, decoded.clone());
        decoded
    }
}

#[derive(Debug, Clone, Copy)]
struct ModelTriangle {
    positions: [Vec3; 3],
    uvs: [[f32; 2]; 3],
    color: [f32; 3],
    surface: u32,
}

/// The triangles and materials of one mesh definition, in model space.
#[derive(Debug, Default)]
pub struct Geometry {
    triangles: Vec<ModelTriangle>,
    surfaces: Vec<Surface>,
    bounds: Option<MeshBounds>,
    /// Things the preview could not show, such as a missing texture.
    pub warnings: Vec<String>,
}

impl Geometry {
    /// Loads the geometry of `definition` as a mesh of `kind`.
    ///
    /// # Errors
    ///
    /// Returns an error when the GLB path is unsafe, the GLB cannot be read or
    /// parsed, the selected scene does not exist, no campaign is open for a GLB
    /// definition, or there are no triangles.
    ///
    /// # Examples
    ///
    /// ```
    /// use antares::domain::visual::CreatureDefinition;
    /// use campaign_builder::mesh_preview::scene::{Geometry, TextureCache};
    /// use campaign_builder::mesh_store::MeshKind;
    ///
    /// let empty = CreatureDefinition::default();
    /// let loaded = Geometry::load(None, MeshKind::Object, &empty, &mut TextureCache::default());
    /// assert!(loaded.is_err());
    /// ```
    pub fn load(
        campaign_dir: Option<&Path>,
        kind: MeshKind,
        definition: &CreatureDefinition,
        textures: &mut TextureCache,
    ) -> Result<Self, MeshBoundsError> {
        let mut geometry = Self::default();
        match definition.glb_path.as_deref() {
            Some(path) if uses_glb(definition) => {
                validate_glb_path(path)?;
                let dir = campaign_dir.ok_or(MeshBoundsError::NoCampaign)?;
                geometry.load_glb(&dir.join(path), definition.glb_scene_index, textures)?;
            }
            _ => geometry.load_inline(campaign_dir, kind, definition, textures),
        }
        if geometry.triangles.is_empty() {
            return Err(MeshBoundsError::NoGeometry);
        }
        Ok(geometry)
    }

    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Bounds of the triangles in model space.
    pub fn bounds(&self) -> Option<MeshBounds> {
        self.bounds
    }

    /// Draws every triangle, scaled and raised as `profile` says, around the
    /// center of the tile at the world origin. Returns how many triangles were
    /// submitted.
    pub fn draw(
        &self,
        frame: &mut Frame,
        camera: &Camera,
        profile: &PlacementProfile,
        tint: [f32; 3],
        lighting: Lighting,
    ) -> usize {
        let mut submitted = 0;
        for triangle in &self.triangles {
            let Some(surface) = self.surfaces.get(triangle.surface as usize) else {
                continue;
            };
            let world = WorldTriangle {
                positions: triangle.positions.map(|p| place(p, profile)),
                uvs: triangle.uvs,
                color: std::array::from_fn(|i| triangle.color[i] * tint[i]),
            };
            frame.draw_triangle(camera, &world, surface, lighting);
            submitted += 1;
        }
        submitted
    }

    fn push(&mut self, triangle: ModelTriangle) {
        for position in triangle.positions {
            MeshBounds::include(&mut self.bounds, position);
        }
        self.triangles.push(triangle);
    }

    fn warn(&mut self, warning: String) {
        if !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }

    // ── Inline meshes ───────────────────────────────────────────────────────

    fn load_inline(
        &mut self,
        campaign_dir: Option<&Path>,
        kind: MeshKind,
        definition: &CreatureDefinition,
        textures: &mut TextureCache,
    ) {
        let posed = posed_definition(kind, definition);
        let identity = MeshTransform::identity();
        for (index, mesh) in posed.meshes.iter().enumerate() {
            let transform = posed.mesh_transforms.get(index).unwrap_or(&identity);
            let texture = match mesh.texture_path.as_deref() {
                // The game does not texture dropped items.
                Some(path) if kind != MeshKind::Item => {
                    match load_texture_file(campaign_dir, path, textures) {
                        Ok(texture) => Some(texture),
                        Err(error) => {
                            self.warn(format!("Texture '{path}' not shown: {error}"));
                            None
                        }
                    }
                }
                _ => None,
            };
            let surface = self.surfaces.len() as u32;
            self.surfaces.push(inline_surface(mesh, texture));
            let corner = |i: u32| mesh.vertices.get(i as usize).copied();
            let uv = |i: u32| {
                mesh.uvs
                    .as_ref()
                    .and_then(|uvs| uvs.get(i as usize).copied())
                    .unwrap_or_default()
            };
            for face in mesh.indices.as_chunks::<3>().0 {
                let (Some(a), Some(b), Some(c)) =
                    (corner(face[0]), corner(face[1]), corner(face[2]))
                else {
                    self.warn("Some triangles use vertices that do not exist".to_string());
                    continue;
                };
                self.push(ModelTriangle {
                    positions: [a, b, c].map(|p| apply_transform(transform, p)),
                    uvs: [uv(face[0]), uv(face[1]), uv(face[2])],
                    color: [1.0; 3],
                    surface,
                });
            }
        }
    }

    // ── GLB meshes ──────────────────────────────────────────────────────────

    fn load_glb(
        &mut self,
        path: &Path,
        scene_index: usize,
        textures: &mut TextureCache,
    ) -> Result<(), MeshBoundsError> {
        let stamp = FileStamp::of(path);
        let bytes = std::fs::read(path).map_err(|e| MeshBoundsError::Read {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let gltf =
            gltf::Gltf::from_slice(&bytes).map_err(|e| MeshBoundsError::Parse(e.to_string()))?;
        let blob: &[u8] = gltf.blob.as_deref().unwrap_or(&[]);
        let document = &gltf.document;
        let scene = document
            .scenes()
            .nth(scene_index)
            .ok_or_else(|| MeshBoundsError::NoScene {
                index: scene_index,
                count: document.scenes().count(),
            })?;

        let mut surfaces: HashMap<Option<usize>, u32> = HashMap::new();
        let mut visited = vec![false; document.nodes().count()];
        let mut stack: Vec<(gltf::Node<'_>, Matrix)> =
            scene.nodes().map(|node| (node, IDENTITY)).collect();
        while let Some((node, parent)) = stack.pop() {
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
                let material = primitive.material();
                let surface = match surfaces.get(&material.index()) {
                    Some(&surface) => surface,
                    None => {
                        let built = self.glb_surface(&material, blob, path, stamp, textures);
                        let surface = self.surfaces.len() as u32;
                        self.surfaces.push(built);
                        surfaces.insert(material.index(), surface);
                        surface
                    }
                };
                self.load_primitive(&primitive, blob, &matrix, surface)?;
            }
        }
        Ok(())
    }

    fn load_primitive<'a>(
        &mut self,
        primitive: &gltf::Primitive<'a>,
        blob: &'a [u8],
        matrix: &Matrix,
        surface: u32,
    ) -> Result<(), MeshBoundsError> {
        use gltf::mesh::Mode;
        let mode = primitive.mode();
        if !matches!(
            mode,
            Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
        ) {
            self.warn("Points and lines are not shown".to_string());
            return Ok(());
        }
        let reader = primitive.reader(|buffer| {
            if buffer.index() == 0 && !blob.is_empty() {
                Some(blob)
            } else {
                None
            }
        });
        let invalid = |what: &str| MeshBoundsError::Parse(what.to_string());
        let positions: Vec<Vec3> = reader
            .read_positions()
            .ok_or_else(|| invalid("a primitive has no readable positions"))?
            .map(|p| transform_point(matrix, p))
            .collect();
        let indices: Vec<u32> = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..positions.len() as u32).collect(),
        };
        let uv_set = primitive
            .material()
            .pbr_metallic_roughness()
            .base_color_texture()
            .map_or(0, |info| info.tex_coord());
        let uvs: Vec<[f32; 2]> = reader
            .read_tex_coords(uv_set)
            .map(|uvs| uvs.into_f32().collect())
            .unwrap_or_default();
        let colors: Vec<[f32; 3]> = reader
            .read_colors(0)
            .map(|colors| colors.into_rgb_f32().collect())
            .unwrap_or_default();

        for face in faces(mode, &indices) {
            let corner = |i: u32| positions.get(i as usize).copied();
            let (Some(a), Some(b), Some(c)) = (corner(face[0]), corner(face[1]), corner(face[2]))
            else {
                return Err(invalid("a triangle index is out of range"));
            };
            let uv = face.map(|i| uvs.get(i as usize).copied().unwrap_or_default());
            let color = if colors.is_empty() {
                [1.0; 3]
            } else {
                std::array::from_fn(|channel| {
                    let sum: f32 = face
                        .iter()
                        .map(|&i| colors.get(i as usize).map_or(1.0, |c| c[channel]))
                        .sum();
                    to_srgb(sum / 3.0)
                })
            };
            self.push(ModelTriangle {
                positions: [a, b, c],
                uvs: uv,
                color,
                surface,
            });
        }
        Ok(())
    }

    fn glb_surface(
        &mut self,
        material: &gltf::Material<'_>,
        blob: &[u8],
        path: &Path,
        stamp: Option<FileStamp>,
        textures: &mut TextureCache,
    ) -> Surface {
        let pbr = material.pbr_metallic_roughness();
        let [r, g, b, a] = pbr.base_color_factor();
        let mut surface = Surface {
            color: [to_srgb(r), to_srgb(g), to_srgb(b), a],
            texture: None,
            wrap: [Wrap::Repeat; 2],
            alpha_cutoff: match material.alpha_mode() {
                gltf::material::AlphaMode::Opaque => None,
                gltf::material::AlphaMode::Mask => {
                    Some(material.alpha_cutoff().unwrap_or(MASK_CUTOFF))
                }
                gltf::material::AlphaMode::Blend => Some(BLEND_CUTOFF),
            },
            double_sided: material.double_sided(),
        };
        let Some(info) = pbr.base_color_texture() else {
            return surface;
        };
        let texture = info.texture();
        surface.wrap = [
            wrap_mode(texture.sampler().wrap_s()),
            wrap_mode(texture.sampler().wrap_t()),
        ];
        let image = texture.source();
        let key = (path.to_path_buf(), stamp, Some(image.index()));
        let decoded = textures.get(key, || match image.source() {
            gltf::image::Source::View { view, .. } => blob
                .get(view.offset()..view.offset() + view.length())
                .map(<[u8]>::to_vec)
                .ok_or_else(|| "image data is outside the file".to_string()),
            gltf::image::Source::Uri { .. } => Err("images must be embedded".to_string()),
        });
        match decoded {
            Ok(texture) => surface.texture = Some(texture),
            Err(error) => self.warn(format!("Embedded texture not shown: {error}")),
        }
        surface
    }
}

/// The world position of a model-space point.
pub fn place(point: Vec3, profile: &PlacementProfile) -> Vec3 {
    let adjusted = apply_glb_adjustment(profile.model_yaw, profile.model_axis_scale, point);
    let [x, y, z] = adjusted.map(|v| v * profile.applied_scale);
    [x, y + profile.origin_height, z]
}

/// The color tint the game multiplies onto a mesh of `kind`.
///
/// Objects use their own `color_tint`; furniture and landscape use the tint of
/// their definition or placement (`context_tint`). GLB meshes, creatures and
/// items are not tinted.
///
/// # Examples
///
/// ```
/// use antares::domain::visual::CreatureDefinition;
/// use campaign_builder::mesh_preview::scene::applied_tint;
/// use campaign_builder::mesh_store::MeshKind;
///
/// let mesh = CreatureDefinition {
///     color_tint: Some([0.5, 1.0, 1.0, 1.0]),
///     ..CreatureDefinition::default()
/// };
/// assert_eq!(applied_tint(MeshKind::Object, &mesh, None), [0.5, 1.0, 1.0]);
/// assert_eq!(applied_tint(MeshKind::Item, &mesh, None), [1.0; 3]);
/// ```
pub fn applied_tint(
    kind: MeshKind,
    definition: &CreatureDefinition,
    context_tint: Option<[f32; 3]>,
) -> [f32; 3] {
    if uses_glb(definition) {
        return [1.0; 3];
    }
    let tint = match kind {
        MeshKind::Object => definition.color_tint.map(|[r, g, b, _]| [r, g, b]),
        MeshKind::Furniture | MeshKind::Landscape => context_tint,
        MeshKind::Creature | MeshKind::Item => None,
    };
    tint.unwrap_or([1.0; 3])
}

/// The files whose contents the geometry of `definition` depends on.
pub fn referenced_files(
    campaign_dir: Option<&Path>,
    definition: &CreatureDefinition,
) -> Vec<PathBuf> {
    let Some(dir) = campaign_dir else {
        return Vec::new();
    };
    let glb = definition.glb_path.iter().filter(|_| uses_glb(definition));
    let textures = definition
        .meshes
        .iter()
        .filter_map(|m| m.texture_path.as_ref());
    glb.chain(textures)
        .filter(|path| validate_glb_path(path).is_ok())
        .map(|path| dir.join(path))
        .collect()
}

fn load_texture_file(
    campaign_dir: Option<&Path>,
    path: &str,
    textures: &mut TextureCache,
) -> Result<Arc<Texture>, String> {
    // Texture paths follow the same rules as GLB paths.
    validate_glb_path(path).map_err(|_| "the path must stay below assets/".to_string())?;
    let file = campaign_dir.ok_or("no campaign is open")?.join(path);
    let key = (file.clone(), FileStamp::of(&file), None);
    textures.get(key, || std::fs::read(&file).map_err(|e| e.to_string()))
}

/// The game's material for an inline mesh, with the mesh color applied once more
/// as vertex color.
fn inline_surface(mesh: &MeshDefinition, texture: Option<Arc<Texture>>) -> Surface {
    let base = match &mesh.material {
        Some(material) => material.base_color,
        None if texture.is_some() => [1.0; 4],
        None => mesh.color,
    };
    let [r, g, b, a] = mesh.color;
    let vertex = [to_srgb(r), to_srgb(g), to_srgb(b), a];
    let alpha_mode = mesh.material.as_ref().map(|m| m.alpha_mode);
    Surface {
        color: std::array::from_fn(|i| base[i] * vertex[i]),
        texture,
        wrap: [Wrap::Clamp; 2],
        alpha_cutoff: match alpha_mode {
            Some(AlphaMode::Mask) => Some(MASK_CUTOFF),
            Some(AlphaMode::Blend) => Some(BLEND_CUTOFF),
            _ => None,
        },
        // The game draws both sides of masked (foliage) meshes only.
        double_sided: matches!(alpha_mode, Some(AlphaMode::Mask)),
    }
}

/// Converts a linear color channel to sRGB.
fn to_srgb(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

fn wrap_mode(mode: gltf::texture::WrappingMode) -> Wrap {
    match mode {
        gltf::texture::WrappingMode::ClampToEdge => Wrap::Clamp,
        gltf::texture::WrappingMode::MirroredRepeat => Wrap::Mirror,
        gltf::texture::WrappingMode::Repeat => Wrap::Repeat,
    }
}

/// The triangles described by an index list in the given mode.
fn faces(mode: gltf::mesh::Mode, indices: &[u32]) -> Vec<[u32; 3]> {
    match mode {
        gltf::mesh::Mode::TriangleStrip => indices
            .windows(3)
            .enumerate()
            .map(|(i, w)| {
                if i % 2 == 0 {
                    [w[0], w[1], w[2]]
                } else {
                    [w[1], w[0], w[2]]
                }
            })
            .collect(),
        gltf::mesh::Mode::TriangleFan => indices
            .get(1..)
            .unwrap_or_default()
            .windows(2)
            .map(|w| [indices[0], w[0], w[1]])
            .collect(),
        _ => indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_bounds::model_bounds;
    use antares::domain::visual::{MaterialDefinition, MeshDefinition};

    fn campaign_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/test_campaign")
    }

    fn fixture_glb(name: &str, scene: usize) -> CreatureDefinition {
        CreatureDefinition {
            glb_path: Some(format!("assets/meshes/objects/{name}")),
            glb_scene_index: scene,
            glb_yaw: 0.0,
            glb_axis_scale: [1.0, 1.0, 1.0],
            ..CreatureDefinition::default()
        }
    }

    fn textured_inline(texture: &str) -> CreatureDefinition {
        CreatureDefinition {
            meshes: vec![MeshDefinition {
                name: None,
                vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                normals: None,
                uvs: Some(vec![[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]),
                color: [1.0; 4],
                lod_levels: None,
                lod_distances: None,
                material: None,
                texture_path: Some(texture.to_string()),
            }],
            mesh_transforms: vec![MeshTransform::identity()],
            ..CreatureDefinition::default()
        }
    }

    fn load(dir: &Path, definition: &CreatureDefinition) -> Geometry {
        Geometry::load(
            Some(dir),
            MeshKind::Object,
            definition,
            &mut TextureCache::default(),
        )
        .expect("geometry loads")
    }

    #[test]
    fn test_glb_geometry_applies_scene_and_node_transforms() {
        let dir = campaign_fixture();
        for definition in [
            fixture_glb("node_transform.glb", 0),
            fixture_glb("two_scenes.glb", 1),
        ] {
            let geometry = load(&dir, &definition);

            // The fixture cube has twelve triangles, and vertices fill its box.
            assert_eq!(geometry.triangle_count(), 12);
            assert_eq!(
                geometry.bounds(),
                Some(model_bounds(Some(&dir), &definition).unwrap())
            );
        }
    }

    #[test]
    fn test_place_applies_axis_scale_then_yaw_then_scale_and_lift() {
        let profile = PlacementProfile {
            applied_scale: 2.0,
            origin_height: 0.5,
            context_multiplier: 1.0,
            model_yaw: 90.0,
            model_axis_scale: [1.0, 3.0, 2.0],
        };
        let placed = place([1.0, 1.0, 1.0], &profile);
        // Stretched to (1, 3, 2), turned a quarter about Y to (2, 3, -1),
        // scaled by 2 and lifted by 0.5.
        for (actual, expected) in placed.into_iter().zip([4.0, 6.5, -2.0]) {
            assert!((actual - expected).abs() < 1e-5, "{placed:?}");
        }
    }

    #[test]
    fn test_glb_missing_file_and_scene_are_errors() {
        let dir = campaign_fixture();
        for definition in [
            fixture_glb("missing.glb", 0),
            fixture_glb("two_scenes.glb", 7),
        ] {
            let loaded = Geometry::load(
                Some(&dir),
                MeshKind::Object,
                &definition,
                &mut TextureCache::default(),
            );
            assert!(loaded.is_err());
        }
    }

    #[test]
    fn test_inline_texture_is_decoded_once_and_missing_texture_warns() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]))
            .save(dir.path().join("assets/skin.png"))
            .unwrap();
        let mut definition = textured_inline("assets/skin.png");
        definition.meshes.push(definition.meshes[0].clone());
        let mut textures = TextureCache::default();

        let geometry = Geometry::load(
            Some(dir.path()),
            MeshKind::Object,
            &definition,
            &mut textures,
        )
        .unwrap();

        assert_eq!(textures.decodes(), 1);
        assert!(geometry.warnings.is_empty());
        let missing = load(dir.path(), &textured_inline("assets/none.png"));
        assert_eq!(missing.warnings.len(), 1);
    }

    #[test]
    fn test_inline_masked_meshes_are_double_sided_like_the_game() {
        let mut mesh = textured_inline("assets/skin.png").meshes.remove(0);
        assert!(!inline_surface(&mesh, None).double_sided);

        for (alpha_mode, expected) in [
            (AlphaMode::Opaque, false),
            (AlphaMode::Blend, false),
            (AlphaMode::Mask, true),
        ] {
            mesh.material = Some(MaterialDefinition {
                alpha_mode,
                ..MaterialDefinition::default()
            });
            assert_eq!(inline_surface(&mesh, None).double_sided, expected);
        }
    }

    #[test]
    fn test_applied_tint_follows_the_game() {
        let mut inline = textured_inline("assets/skin.png");
        inline.color_tint = Some([0.5, 0.5, 0.5, 1.0]);
        let mut glb = fixture_glb("two_scenes.glb", 0);
        glb.color_tint = inline.color_tint;
        let context = Some([0.2, 0.2, 0.2]);

        assert_eq!(applied_tint(MeshKind::Object, &inline, context), [0.5; 3]);
        assert_eq!(
            applied_tint(MeshKind::Furniture, &inline, context),
            [0.2; 3]
        );
        assert_eq!(applied_tint(MeshKind::Creature, &inline, context), [1.0; 3]);
        assert_eq!(applied_tint(MeshKind::Object, &glb, context), [1.0; 3]);
    }

    #[test]
    fn test_faces_expand_strips_and_fans() {
        use gltf::mesh::Mode;
        let indices = [0, 1, 2, 3];
        assert_eq!(faces(Mode::TriangleStrip, &indices), [[0, 1, 2], [2, 1, 3]]);
        assert_eq!(faces(Mode::TriangleFan, &indices), [[0, 1, 2], [0, 2, 3]]);
        assert!(faces(Mode::TriangleFan, &[]).is_empty());
    }
}
