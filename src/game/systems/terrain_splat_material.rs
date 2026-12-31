// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! GPU terrain splatting material, 2D array atlas builder, and control/weight
//! map synthesis.
//!
//! [`TerrainSplatMaterial`] extends Bevy's [`StandardMaterial`] with
//! [`TerrainSplatExtension`], binding 2D array albedo and normal/roughness
//! atlases alongside per-map `control_map` (`Rgba8Unorm`) and `weight_map`
//! (`Rgba8Unorm`) textures so [`TerrainChunk`](crate::game::components::TerrainChunk)
//! meshes blend smoothly across terrain transitions with stochastic UV
//! anti-tiling and triplanar cliff projection.

use crate::domain::types::{Position, TerrainId};
use crate::domain::world::Map;
use crate::domain::world::terrain::{
    TERRAIN_MOUNTAIN, TERRAIN_STONE, TerrainDatabase, TerrainMeshStyle,
};
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use image::imageops::FilterType;
use std::collections::HashMap;
use std::path::Path;

/// Square pixel resolution (`512x512`) for every layer in the terrain 2D texture arrays.
pub const TERRAIN_ATLAS_RESOLUTION: u32 = 512;

/// Maximum number of terrain texture layers packed into a single splat atlas.
pub const MAX_TERRAIN_LAYERS: usize = 32;

/// Fixed UUID-backed shader handle for `assets/shaders/terrain_splat.wgsl`.
///
/// Using an embedded `include_str!` shader registered under a deterministic
/// UUID ensures terrain splatting works regardless of `BEVY_ASSET_ROOT`
/// pointing at a campaign directory.
pub const TERRAIN_SPLAT_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("9f31d2a4-6b18-4e72-9c41-8a50e3c1b201");

/// Embedded WGSL source for [`TerrainSplatExtension`].
pub const TERRAIN_SPLAT_SHADER_SOURCE: &str =
    include_str!("../../../assets/shaders/terrain_splat.wgsl");

/// Default triplanar projection sharpness exponent for steep mountain slopes.
pub const DEFAULT_TRIPLANAR_SHARPNESS: f32 = 4.0;

/// Default cosine of the slope angle where triplanar cliff projection begins
/// (`abs(world_normal.y) < 0.82`, roughly a 35° cliff onset).
pub const DEFAULT_TRIPLANAR_SLOPE_COS: f32 = 0.82;

/// Registers [`TERRAIN_SPLAT_SHADER_HANDLE`] in `shaders` from the embedded WGSL source.
///
/// # Examples
///
/// ```
/// use antares::game::systems::terrain_splat_material::{
///     register_terrain_splat_shader, TERRAIN_SPLAT_SHADER_HANDLE,
/// };
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_terrain_splat_shader(&mut shaders);
/// assert!(shaders.get(&TERRAIN_SPLAT_SHADER_HANDLE).is_some());
/// ```
pub fn register_terrain_splat_shader(shaders: &mut Assets<Shader>) {
    if shaders.get(&TERRAIN_SPLAT_SHADER_HANDLE).is_none()
        && let Err(err) = shaders.insert(
            TERRAIN_SPLAT_SHADER_HANDLE.id(),
            Shader::from_wgsl(TERRAIN_SPLAT_SHADER_SOURCE, "shaders/terrain_splat.wgsl"),
        )
    {
        tracing::warn!("Failed to register terrain splat shader: {}", err);
    }
}

/// Complete PBR material type used by [`TerrainChunk`](crate::game::components::TerrainChunk) meshes.
pub type TerrainSplatMaterial = ExtendedMaterial<StandardMaterial, TerrainSplatExtension>;

/// Uniform block uploaded to `@binding(100)` of [`TerrainSplatExtension`].
#[derive(ShaderType, Reflect, Clone, Copy, Debug)]
pub struct TerrainSplatUniform {
    /// Active map dimensions `[map.width as f32, map.height as f32]`.
    pub map_size: Vec2,
    /// Number of valid terrain layers in `albedo_array` and `normal_array`.
    pub layer_count: u32,
    /// `1` when `GraphicsConfig.terrain_splatting` is enabled; `0` for planar fallback.
    pub splatting_enabled: u32,
    /// Exponent controlling triplanar projection blend sharpness on steep faces.
    pub triplanar_sharpness: f32,
    /// Cosine threshold (`world_normal.y < triplanar_slope_cos`) triggering cliff triplanar UVs.
    pub triplanar_slope_cos: f32,
    /// Texture-array layer displayed on steep slopes (Mountain, else Stone, else `0`).
    pub cliff_layer_index: u32,
    /// Explicit padding so the following `[Vec4; 8]` arrays stay 16-byte aligned.
    pub _pad_cliff: u32,
    /// Packed `uv_scale` values for up to 32 terrain layers (`[Vec4; 8]`).
    pub uv_scales: [Vec4; 8],
    /// Packed `roughness` values for up to 32 terrain layers (`[Vec4; 8]`).
    pub roughness_values: [Vec4; 8],
}

impl Default for TerrainSplatUniform {
    fn default() -> Self {
        Self {
            map_size: Vec2::ONE,
            layer_count: 2,
            splatting_enabled: 1,
            triplanar_sharpness: DEFAULT_TRIPLANAR_SHARPNESS,
            triplanar_slope_cos: DEFAULT_TRIPLANAR_SLOPE_COS,
            cliff_layer_index: 0,
            _pad_cliff: 0,
            uv_scales: [Vec4::ONE; 8],
            roughness_values: [Vec4::splat(0.85); 8],
        }
    }
}

impl TerrainSplatUniform {
    /// Builds a [`TerrainSplatUniform`] from a map, layer mapping, and splatting toggle.
    pub fn from_mapping(map: &Map, mapping: &TerrainLayerMapping, splatting_enabled: bool) -> Self {
        let mut uv_scales = [Vec4::ONE; 8];
        let mut roughness_values = [Vec4::splat(0.85); 8];

        for (idx, (&uv_scale, &roughness)) in mapping
            .uv_scales
            .iter()
            .zip(mapping.roughness_values.iter())
            .take(MAX_TERRAIN_LAYERS)
            .enumerate()
        {
            let vec_idx = idx / 4;
            let comp_idx = idx % 4;
            uv_scales[vec_idx][comp_idx] = uv_scale;
            roughness_values[vec_idx][comp_idx] = roughness;
        }

        Self {
            map_size: Vec2::new(map.width.max(1) as f32, map.height.max(1) as f32),
            layer_count: mapping.layer_count() as u32,
            splatting_enabled: u32::from(splatting_enabled),
            triplanar_sharpness: DEFAULT_TRIPLANAR_SHARPNESS,
            triplanar_slope_cos: DEFAULT_TRIPLANAR_SLOPE_COS,
            cliff_layer_index: mapping.cliff_layer(),
            _pad_cliff: 0,
            uv_scales,
            roughness_values,
        }
    }
}

/// Bevy `MaterialExtension` binding terrain splat textures and parameters at `@binding(100..=107)`.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct TerrainSplatExtension {
    /// Splatting parameters, map size, and per-layer UV scale / roughness arrays.
    #[uniform(100)]
    pub params: TerrainSplatUniform,
    /// `512x512xN` `Rgba8UnormSrgb` 2D array texture of terrain diffuse layers.
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub albedo_array: Handle<Image>,
    /// `512x512xN` `Rgba8Unorm` linear 2D array texture of terrain normal+roughness layers.
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub normal_array: Handle<Image>,
    /// `W x H` `Rgba8Unorm` float texture storing 4 normalised layer indices `(id0, id1, id2, id3)` per tile.
    /// Layer indices 0–31 are stored as `u8` bytes in the CPU data; the GPU receives each as `layer/255.0`.
    /// The shader converts back via `u32(round(val * 255.0))`.
    #[texture(105, dimension = "2d", sample_type = "float")]
    pub control_map: Handle<Image>,
    /// `(2W) x (2H)` `Rgba8Unorm` linear texture storing normalized 4-layer blend weights.
    #[texture(106, dimension = "2d")]
    #[sampler(107)]
    pub weight_map: Handle<Image>,
    /// `W x H` `Rgba8Unorm` float texture storing per-tile visual metadata.
    /// R channel: `rock_variant` encoded as `variant_u8 / 255.0` (0=Smooth, 1=Jagged, 2=Layered, 3=Crystal).
    /// Non-Mountain tiles store 0. Load with `textureLoad` and convert: `u32(round(r * 255.0))`.
    #[texture(108, dimension = "2d", sample_type = "float")]
    pub metadata_map: Handle<Image>,
}

impl MaterialExtension for TerrainSplatExtension {
    fn fragment_shader() -> ShaderRef {
        TERRAIN_SPLAT_SHADER_HANDLE.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        TERRAIN_SPLAT_SHADER_HANDLE.into()
    }
}

/// Deterministic mapping from [`TerrainId`] to 2D texture array layer indices.
#[derive(Clone, Debug, Default)]
pub struct TerrainLayerMapping {
    /// Sorted terrain IDs matching array layer order (`0..layer_count`).
    pub ordered_ids: Vec<TerrainId>,
    /// Lookup from `TerrainId` to zero-based array layer index.
    pub id_to_layer: HashMap<TerrainId, u8>,
    /// Per-layer UV tiling scale matching `ordered_ids`.
    pub uv_scales: Vec<f32>,
    /// Per-layer perceptual roughness matching `ordered_ids`.
    pub roughness_values: Vec<f32>,
}

impl TerrainLayerMapping {
    /// Returns the number of mapped terrain layers (always `>= 2` for valid 2D array textures).
    pub fn layer_count(&self) -> usize {
        self.ordered_ids.len().max(2)
    }

    /// Resolves the layer shown on steep cliff faces.
    ///
    /// Prefers the `TERRAIN_MOUNTAIN` layer, then `TERRAIN_STONE`, then `0`.
    pub fn cliff_layer(&self) -> u32 {
        [TERRAIN_MOUNTAIN, TERRAIN_STONE]
            .iter()
            .find_map(|id| self.id_to_layer.get(id).copied())
            .map_or(0, u32::from)
    }

    /// Resolves a [`TerrainId`] to its zero-based array layer index, defaulting to `0`.
    pub fn layer_for(&self, terrain_id: TerrainId) -> u8 {
        self.id_to_layer.get(&terrain_id).copied().unwrap_or(0)
    }
}

/// Cached GPU 2D array atlases keyed by the sorted terrain ID list.
///
/// Avoids re-decoding and re-uploading `512x512xN` terrain textures on every map
/// transition within the same campaign.
#[derive(Resource, Default, Clone, Debug)]
pub struct TerrainSplatAtlasCache {
    cached_root: Option<std::path::PathBuf>,
    cached_key: Vec<TerrainId>,
    mapping: Option<TerrainLayerMapping>,
    albedo_array: Option<Handle<Image>>,
    normal_array: Option<Handle<Image>>,
}

impl TerrainSplatAtlasCache {
    /// Clears cached atlas handles so the next map spawn rebuilds them from
    /// the active campaign's terrain database.
    pub fn clear(&mut self) {
        self.cached_root = None;
        self.cached_key.clear();
        self.mapping = None;
        self.albedo_array = None;
        self.normal_array = None;
    }

    /// Returns cached `(TerrainLayerMapping, albedo_handle, normal_handle)` for `terrain_db`,
    /// building and uploading the 2D array images on first access or when the
    /// campaign root or terrain set changes.
    pub fn get_or_build(
        &mut self,
        campaign_root: Option<&Path>,
        terrain_db: &TerrainDatabase,
        images: &mut Assets<Image>,
    ) -> (TerrainLayerMapping, Handle<Image>, Handle<Image>) {
        let mut key: Vec<TerrainId> = terrain_db
            .all_definitions()
            .into_iter()
            .map(|d| d.id)
            .collect();
        key.sort_unstable();
        key.truncate(MAX_TERRAIN_LAYERS);

        let root_owned = campaign_root.map(Path::to_path_buf);

        if self.cached_root == root_owned
            && self.cached_key == key
            && let (Some(mapping), Some(albedo), Some(normal)) = (
                self.mapping.as_ref(),
                self.albedo_array.as_ref(),
                self.normal_array.as_ref(),
            )
        {
            return (mapping.clone(), albedo.clone(), normal.clone());
        }

        let (mapping, albedo_img, normal_img) =
            build_terrain_layer_atlas(campaign_root, terrain_db);
        let albedo_handle = images.add(albedo_img);
        let normal_handle = images.add(normal_img);

        self.cached_root = root_owned;
        self.cached_key = key;
        self.mapping = Some(mapping.clone());
        self.albedo_array = Some(albedo_handle.clone());
        self.normal_array = Some(normal_handle.clone());

        (mapping, albedo_handle, normal_handle)
    }
}

/// Builds the `512x512xN` `Rgba8UnormSrgb` albedo array and `Rgba8Unorm` normal+roughness
/// array from `terrain_db`.
///
/// Terrain definitions are sorted deterministically by [`TerrainId`] (capped at
/// [`MAX_TERRAIN_LAYERS`]). Each terrain's `texture_path` is resolved first under
/// `campaign_root` and then relative to the working directory; if absent or
/// unreadable, a solid `512x512` RGBA8 fallback layer is synthesized from
/// `def.color` so headless tests never fail on disk I/O.
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::builtin_terrain_db;
/// use antares::game::systems::terrain_splat_material::{
///     build_terrain_layer_atlas, TERRAIN_ATLAS_RESOLUTION,
/// };
///
/// let db = builtin_terrain_db();
/// let (mapping, albedo, normal) = build_terrain_layer_atlas(None, &db);
/// assert_eq!(albedo.texture_descriptor.size.width, TERRAIN_ATLAS_RESOLUTION);
/// assert_eq!(albedo.texture_descriptor.size.depth_or_array_layers, mapping.layer_count() as u32);
/// assert_eq!(normal.texture_descriptor.size.depth_or_array_layers, mapping.layer_count() as u32);
/// ```
pub fn build_terrain_layer_atlas(
    campaign_root: Option<&Path>,
    terrain_db: &TerrainDatabase,
) -> (TerrainLayerMapping, Image, Image) {
    let mut defs = terrain_db.all_definitions();
    defs.sort_by_key(|d| d.id);
    defs.truncate(MAX_TERRAIN_LAYERS);

    let mut ordered_ids = Vec::with_capacity(defs.len().max(2));
    let mut id_to_layer = HashMap::with_capacity(defs.len());
    let mut uv_scales = Vec::with_capacity(defs.len().max(2));
    let mut roughness_values = Vec::with_capacity(defs.len().max(2));

    let res = TERRAIN_ATLAS_RESOLUTION;
    let layer_byte_len = (res * res * 4) as usize;
    let actual_count = defs.len();
    let array_layers = actual_count.max(2);

    let mut albedo_bytes = Vec::with_capacity(layer_byte_len * array_layers);
    let mut normal_bytes = Vec::with_capacity(layer_byte_len * array_layers);

    for (idx, def) in defs.iter().enumerate() {
        ordered_ids.push(def.id);
        id_to_layer.insert(def.id, idx as u8);
        uv_scales.push(def.uv_scale);
        roughness_values.push(def.roughness);

        let albedo_layer =
            load_or_synthesize_albedo_layer(campaign_root, &def.texture_path, def.color);
        albedo_bytes.extend_from_slice(&albedo_layer);

        let neutral_roughness = (def.roughness.clamp(0.0, 1.0) * 255.0).round() as u8;
        let normal_layer = load_or_synthesize_normal_layer(
            campaign_root,
            def.normal_texture_path.as_deref(),
            neutral_roughness,
        );
        normal_bytes.extend_from_slice(&normal_layer);
    }

    // Bevy/wgpu 2D array textures require at least 2 layers.
    while ordered_ids.len() < 2 {
        let fallback_color = defs.first().map(|d| d.color).unwrap_or([0.5, 0.5, 0.5]);
        let fallback_rough = defs.first().map(|d| d.roughness).unwrap_or(0.85);
        let fallback_uv = defs.first().map(|d| d.uv_scale).unwrap_or(1.0);
        ordered_ids.push(0);
        uv_scales.push(fallback_uv);
        roughness_values.push(fallback_rough);

        albedo_bytes.extend_from_slice(&synthesize_solid_rgba8_layer([
            (fallback_color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (fallback_color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (fallback_color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            255,
        ]));
        normal_bytes.extend_from_slice(&synthesize_solid_rgba8_layer([
            128,
            128,
            255,
            (fallback_rough.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]));
    }

    let layers_u32 = array_layers as u32;
    let albedo_image =
        build_stacked_array_image(res, layers_u32, albedo_bytes, TextureFormat::Rgba8UnormSrgb);
    let normal_image =
        build_stacked_array_image(res, layers_u32, normal_bytes, TextureFormat::Rgba8Unorm);

    let mapping = TerrainLayerMapping {
        ordered_ids,
        id_to_layer,
        uv_scales,
        roughness_values,
    };

    (mapping, albedo_image, normal_image)
}

/// Builds the per-map `control_map` (`W x H`, `Rgba8Uint`) and `weight_map`
/// (`2W x 2H`, `Rgba8Unorm`) images for GPU terrain splatting.
///
/// Each `control_map` texel at `(tx, tz)` holds `(id0, id1, id2, id3)` where
/// `id0` is always the logical tile's own primary terrain layer and `id1..=id3`
/// hold up to three distinct neighboring terrain layers. Each `weight_map`
/// texel holds quantized 4-channel weights `(w0, w1, w2, w3)` summing strictly
/// to `255`.
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::builtin_terrain_db;
/// use antares::domain::world::Map;
/// use antares::game::systems::terrain_splat_material::{
///     build_splat_control_and_weight_maps, build_terrain_layer_atlas,
/// };
///
/// let db = builtin_terrain_db();
/// let (mapping, _, _) = build_terrain_layer_atlas(None, &db);
/// let map = Map::new(1, "Field".to_string(), "Test".to_string(), 4, 4);
/// let (control, weight) = build_splat_control_and_weight_maps(&map, &mapping);
///
/// assert_eq!(control.texture_descriptor.size.width, 4);
/// assert_eq!(weight.texture_descriptor.size.width, 8);
/// ```
pub fn build_splat_control_and_weight_maps(
    map: &Map,
    mapping: &TerrainLayerMapping,
) -> (Image, Image) {
    let w = map.width.max(1);
    let h = map.height.max(1);

    let tile_layer = |tx: i32, tz: i32| -> u8 {
        let cx = tx.clamp(0, w as i32 - 1);
        let cz = tz.clamp(0, h as i32 - 1);
        map.get_tile(Position::new(cx, cz))
            .map(|t| mapping.layer_for(t.terrain))
            .unwrap_or(0)
    };

    let mut control_data = vec![0u8; (w * h * 4) as usize];
    let mut weight_data = vec![0u8; (w * 2 * h * 2 * 4) as usize];

    for tz in 0..h {
        for tx in 0..w {
            let itx = tx as i32;
            let itz = tz as i32;
            let primary = tile_layer(itx, itz);

            // Gather the 4 tile corners' incident 2x2 tile groups to pick the
            // most influential distinct neighbor layers for this tile's 4 slots.
            let corner_groups = [
                // NW corner (qx=0, qz=0)
                [
                    tile_layer(itx - 1, itz - 1),
                    tile_layer(itx, itz - 1),
                    tile_layer(itx - 1, itz),
                    primary,
                ],
                // NE corner (qx=1, qz=0)
                [
                    tile_layer(itx, itz - 1),
                    tile_layer(itx + 1, itz - 1),
                    primary,
                    tile_layer(itx + 1, itz),
                ],
                // SW corner (qx=0, qz=1)
                [
                    tile_layer(itx - 1, itz),
                    primary,
                    tile_layer(itx - 1, itz + 1),
                    tile_layer(itx, itz + 1),
                ],
                // SE corner (qx=1, qz=1)
                [
                    primary,
                    tile_layer(itx + 1, itz),
                    tile_layer(itx, itz + 1),
                    tile_layer(itx + 1, itz + 1),
                ],
            ];

            let mut neighbor_counts: HashMap<u8, u32> = HashMap::new();
            for group in &corner_groups {
                for &layer in group {
                    if layer != primary {
                        *neighbor_counts.entry(layer).or_insert(0) += 1;
                    }
                }
            }
            let mut neighbors: Vec<(u8, u32)> = neighbor_counts.into_iter().collect();
            neighbors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

            let mut slots = [primary; 4];
            for (slot_idx, &(layer, _)) in neighbors.iter().take(3).enumerate() {
                slots[slot_idx + 1] = layer;
            }

            let ctrl_offset = ((tz * w + tx) * 4) as usize;
            control_data[ctrl_offset..ctrl_offset + 4].copy_from_slice(&slots);

            // Write the 2x2 quadrant sub-texels for this tile.
            let quadrant_coords = [(0u32, 0u32), (1, 0), (0, 1), (1, 1)];
            for (corner_idx, &(qx, qz)) in quadrant_coords.iter().enumerate() {
                let mut f_weights = [0.0_f32; 4];
                for &layer in &corner_groups[corner_idx] {
                    if let Some(slot_pos) = slots.iter().position(|&s| s == layer) {
                        f_weights[slot_pos] += 0.25;
                    } else {
                        f_weights[0] += 0.25;
                    }
                }

                let quantized = quantize_weights_to_255(f_weights);
                let sx = tx * 2 + qx;
                let sy = tz * 2 + qz;
                let weight_offset = ((sy * (w * 2) + sx) * 4) as usize;
                weight_data[weight_offset..weight_offset + 4].copy_from_slice(&quantized);
            }
        }
    }

    let control_image = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        control_data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );

    let mut weight_image = Image::new(
        Extent3d {
            width: w * 2,
            height: h * 2,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        weight_data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    weight_image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });

    (control_image, weight_image)
}

/// Builds a `W × H` `Rgba8Unorm` metadata image encoding per-tile visual hints.
///
/// For each tile whose terrain definition has `mesh_style == Mountain`, the R channel
/// stores the tile's [`RockVariant`](crate::domain::world::RockVariant) as a raw byte
/// (`0` = Smooth, `1` = Jagged, `2` = Layered, `3` = Crystal).  All other tiles and
/// channels are zero.
///
/// The map renderer passes this image to [`TerrainSplatExtension`] so the terrain splat
/// shader can apply per-tile rock-variant visual effects without additional atlas layers.
///
/// # Examples
///
/// ```
/// use antares::domain::world::terrain::builtin_terrain_db;
/// use antares::domain::world::Map;
/// use antares::game::systems::terrain_splat_material::build_rock_variant_metadata_map;
///
/// let map = Map::new(1, "Test".to_string(), "".to_string(), 4, 4);
/// let db = builtin_terrain_db();
/// let img = build_rock_variant_metadata_map(&map, &db);
/// assert_eq!(img.texture_descriptor.size.width, 4);
/// assert_eq!(img.texture_descriptor.size.height, 4);
/// ```
pub fn build_rock_variant_metadata_map(map: &Map, terrain_db: &TerrainDatabase) -> Image {
    let w = map.width.max(1);
    let h = map.height.max(1);
    let mut data = vec![0u8; (w * h * 4) as usize];

    for tz in 0..h {
        for tx in 0..w {
            let pos = Position::new(tx as i32, tz as i32);
            if let Some(tile) = map.get_tile(pos) {
                let is_mountain = terrain_db
                    .get_by_id(tile.terrain)
                    .map(|d| d.mesh_style == TerrainMeshStyle::Mountain)
                    .unwrap_or(false);

                if is_mountain {
                    let variant_byte: u8 = match tile.visual.rock_variant() {
                        crate::domain::world::RockVariant::Smooth => 0,
                        crate::domain::world::RockVariant::Jagged => 1,
                        crate::domain::world::RockVariant::Layered => 2,
                        crate::domain::world::RockVariant::Crystal => 3,
                    };
                    let offset = ((tz * w + tx) * 4) as usize;
                    data[offset] = variant_byte; // R channel = rock_variant
                    // G, B, A remain 0
                }
            }
        }
    }

    Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    )
}

/// Quantizes four non-negative weights summing to ~1.0 into `u8` values whose sum is strictly `255`.
fn quantize_weights_to_255(weights: [f32; 4]) -> [u8; 4] {
    let sum: f32 = weights.iter().sum();
    if sum <= 0.0 {
        return [255, 0, 0, 0];
    }

    let mut scaled = [0.0_f32; 4];
    let mut floors = [0u8; 4];
    let mut remainders = [(0usize, 0.0_f32); 4];
    let mut total: u16 = 0;

    for i in 0..4 {
        scaled[i] = (weights[i] / sum) * 255.0;
        let f = scaled[i].floor().clamp(0.0, 255.0) as u8;
        floors[i] = f;
        total += u16::from(f);
        remainders[i] = (i, scaled[i] - f as f32);
    }

    let deficit = 255u16.saturating_sub(total) as usize;
    remainders.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    for &(idx, _) in remainders.iter().take(deficit) {
        floors[idx] = floors[idx].saturating_add(1);
    }

    floors
}

/// Constructs a 2D array `Image` from stacked vertical RGBA8 bytes with Repeat + Linear sampling.
fn build_stacked_array_image(
    resolution: u32,
    layers: u32,
    bytes: Vec<u8>,
    format: TextureFormat,
) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: resolution,
            height: resolution * layers,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        format,
        RenderAssetUsages::default(),
    );

    if let Err(err) = image.reinterpret_stacked_2d_as_array(layers) {
        tracing::warn!(
            "Failed to reinterpret stacked terrain atlas ({} layers) as 2D array: {:?}",
            layers,
            err
        );
    }

    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });

    image
}

/// Loads and resizes an albedo texture to `512x512` RGBA8, falling back to `color`.
fn load_or_synthesize_albedo_layer(
    campaign_root: Option<&Path>,
    texture_path: &str,
    fallback_color: [f32; 3],
) -> Vec<u8> {
    if !texture_path.is_empty()
        && let Some(rgba) = load_resized_rgba8(campaign_root, texture_path)
    {
        return rgba;
    }

    synthesize_solid_rgba8_layer([
        (fallback_color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (fallback_color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (fallback_color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        255,
    ])
}

/// Loads and resizes a normal+roughness texture to `512x512` RGBA8, falling back to neutral up normal.
fn load_or_synthesize_normal_layer(
    campaign_root: Option<&Path>,
    normal_path: Option<&str>,
    fallback_roughness_u8: u8,
) -> Vec<u8> {
    if let Some(path) = normal_path.filter(|p| !p.is_empty())
        && let Some(rgba) = load_resized_rgba8(campaign_root, path)
    {
        return rgba;
    }

    synthesize_solid_rgba8_layer([128, 128, 255, fallback_roughness_u8])
}

/// Resolves `relative_path` under `campaign_root` (or repo root fallback) and decodes to `512x512` RGBA8.
fn load_resized_rgba8(campaign_root: Option<&Path>, relative_path: &str) -> Option<Vec<u8>> {
    let candidate = campaign_root
        .map(|root| root.join(relative_path))
        .filter(|p| p.exists())
        .or_else(|| {
            let direct = Path::new(relative_path);
            direct.exists().then(|| direct.to_path_buf())
        })?;

    let dyn_img = match image::open(&candidate) {
        Ok(img) => img,
        Err(err) => {
            tracing::warn!(
                "Failed to decode terrain texture '{}': {}",
                candidate.display(),
                err
            );
            return None;
        }
    };

    let rgba = dyn_img.to_rgba8();
    if rgba.width() == TERRAIN_ATLAS_RESOLUTION && rgba.height() == TERRAIN_ATLAS_RESOLUTION {
        Some(rgba.into_raw())
    } else {
        let resized = image::imageops::resize(
            &rgba,
            TERRAIN_ATLAS_RESOLUTION,
            TERRAIN_ATLAS_RESOLUTION,
            FilterType::Lanczos3,
        );
        Some(resized.into_raw())
    }
}

/// Synthesizes a uniform `512x512` RGBA8 layer buffer filled with `pixel`.
fn synthesize_solid_rgba8_layer(pixel: [u8; 4]) -> Vec<u8> {
    let pixel_count = (TERRAIN_ATLAS_RESOLUTION * TERRAIN_ATLAS_RESOLUTION) as usize;
    let mut bytes = Vec::with_capacity(pixel_count * 4);
    for _ in 0..pixel_count {
        bytes.extend_from_slice(&pixel);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::world::terrain::{
        TERRAIN_DIRT, TERRAIN_GRASS, TERRAIN_MOUNTAIN, TERRAIN_STONE, builtin_terrain_db,
    };

    #[test]
    fn test_build_splat_control_and_weight_maps_weights_sum_to_255() {
        let db = builtin_terrain_db();
        let (mapping, _, _) = build_terrain_layer_atlas(None, &db);
        let mut map = Map::new(1, "Multi".to_string(), "Splat test".to_string(), 4, 4);

        let palette = [TERRAIN_GRASS, TERRAIN_DIRT, TERRAIN_STONE, TERRAIN_MOUNTAIN];
        for z in 0..4 {
            for x in 0..4 {
                if let Some(tile) = map.get_tile_mut(Position::new(x, z)) {
                    tile.terrain = palette[((x / 2) + (z / 2) * 2) as usize];
                }
            }
        }

        let (control, weight) = build_splat_control_and_weight_maps(&map, &mapping);
        assert_eq!(control.texture_descriptor.size.width, 4);
        assert_eq!(control.texture_descriptor.size.height, 4);
        assert_eq!(control.texture_descriptor.format, TextureFormat::Rgba8Unorm);

        assert_eq!(weight.texture_descriptor.size.width, 8);
        assert_eq!(weight.texture_descriptor.size.height, 8);
        assert_eq!(weight.texture_descriptor.format, TextureFormat::Rgba8Unorm);

        let layer_count = mapping.layer_count() as u8;
        let ctrl_bytes = control.data.as_ref().expect("control map bytes");
        for chunk in ctrl_bytes.as_chunks::<4>().0 {
            for &layer_idx in chunk {
                assert!(
                    layer_idx < layer_count,
                    "Control map layer index {layer_idx} >= layer_count {layer_count}"
                );
            }
        }

        let weight_bytes = weight.data.as_ref().expect("weight map bytes");
        for chunk in weight_bytes.as_chunks::<4>().0 {
            let sum: u16 = u16::from(chunk[0])
                + u16::from(chunk[1])
                + u16::from(chunk[2])
                + u16::from(chunk[3]);
            assert_eq!(
                sum, 255,
                "Weight map texel {:?} must sum to 255, got {}",
                chunk, sum
            );
        }
    }

    #[test]
    fn test_build_terrain_layer_atlas_synthesizes_fallback_when_png_missing() {
        let campaign_dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/test_campaign");
        let db = crate::sdk::database::ContentDatabase::load_campaign(&campaign_dir)
            .expect("data/test_campaign must load");

        let (mapping, albedo, normal) = build_terrain_layer_atlas(Some(&campaign_dir), &db.terrain);

        let expected_layers = mapping.layer_count() as u32;
        assert!(expected_layers >= 2);
        assert_eq!(
            albedo.texture_descriptor.size.width,
            TERRAIN_ATLAS_RESOLUTION
        );
        assert_eq!(
            albedo.texture_descriptor.size.height,
            TERRAIN_ATLAS_RESOLUTION
        );
        assert_eq!(
            albedo.texture_descriptor.size.depth_or_array_layers,
            expected_layers
        );
        assert_eq!(
            albedo.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );

        assert_eq!(
            normal.texture_descriptor.size.width,
            TERRAIN_ATLAS_RESOLUTION
        );
        assert_eq!(
            normal.texture_descriptor.size.height,
            TERRAIN_ATLAS_RESOLUTION
        );
        assert_eq!(
            normal.texture_descriptor.size.depth_or_array_layers,
            expected_layers
        );
        assert_eq!(normal.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    }

    #[test]
    fn test_terrain_splat_wgsl_parses_cleanly() {
        let mut shaders = Assets::<Shader>::default();
        register_terrain_splat_shader(&mut shaders);

        let shader = shaders
            .get(&TERRAIN_SPLAT_SHADER_HANDLE)
            .expect("TERRAIN_SPLAT_SHADER_HANDLE must be registered");
        assert!(shader.path.contains("terrain_splat.wgsl"));

        for binding in 100..=108 {
            let needle = format!("@binding({binding})");
            assert!(
                TERRAIN_SPLAT_SHADER_SOURCE.contains(&needle),
                "terrain_splat.wgsl missing {needle} declaration"
            );
        }
        assert!(TERRAIN_SPLAT_SHADER_SOURCE.contains("@group(#{MATERIAL_BIND_GROUP})"));
        assert!(TERRAIN_SPLAT_SHADER_SOURCE.contains("textureSampleGrad"));
        assert!(TERRAIN_SPLAT_SHADER_SOURCE.contains("textureLoad(control_map"));
    }

    #[test]
    fn test_terrain_splat_uniform_cliff_layer_and_triplanar_shader_valid() {
        let db = builtin_terrain_db();
        let (mapping, _, _) = build_terrain_layer_atlas(None, &db);
        let map = Map::new(1, "Cliff".to_string(), String::new(), 2, 2);
        let uniform = TerrainSplatUniform::from_mapping(&map, &mapping, true);
        assert_eq!(
            uniform.cliff_layer_index,
            u32::from(mapping.layer_for(TERRAIN_MOUNTAIN))
        );
        assert!(uniform.cliff_layer_index > 0);
        assert_eq!(DEFAULT_TRIPLANAR_SLOPE_COS, 0.82);

        // Fallback chain: Mountain -> Stone -> 0.
        let cases: [(&[(TerrainId, u8)], u32); 4] = [
            (&[(TERRAIN_STONE, 3), (TERRAIN_MOUNTAIN, 5)], 5),
            (&[(TERRAIN_STONE, 3)], 3),
            (&[(TERRAIN_DIRT, 2)], 0),
            (&[], 0),
        ];
        for (entries, expected) in cases {
            let partial = TerrainLayerMapping {
                id_to_layer: entries.iter().copied().collect(),
                ..Default::default()
            };
            assert_eq!(partial.cliff_layer(), expected, "entries: {entries:?}");
        }

        for needle in [
            "cliff_layer_index",
            "cliff_factor",
            "sign_nonzero",
            "n_zy.z * sign_nonzero(world_n.x)",
            "n_xy.z * sign_nonzero(world_n.z)",
        ] {
            assert!(
                TERRAIN_SPLAT_SHADER_SOURCE.contains(needle),
                "terrain_splat.wgsl missing `{needle}`"
            );
        }
    }

    #[test]
    fn test_mountain_terrain_maps_to_different_layer_than_ground() {
        use crate::domain::world::terrain::{TERRAIN_GROUND, TERRAIN_MOUNTAIN, builtin_terrain_db};
        let db = builtin_terrain_db();
        let (mapping, _, _) = build_terrain_layer_atlas(None, &db);
        let ground_layer = mapping.layer_for(TERRAIN_GROUND);
        let mountain_layer = mapping.layer_for(TERRAIN_MOUNTAIN);
        assert_eq!(
            ground_layer, 0,
            "Ground must be layer 0 (sorted first by ID 13000)"
        );
        assert_ne!(
            mountain_layer, ground_layer,
            "Mountain must NOT share layer with Ground"
        );
        assert!(
            mountain_layer > 0,
            "Mountain layer must be > 0 (it sorts after Ground by ID)"
        );
    }

    #[test]
    fn test_build_rock_variant_metadata_map_mountain_tiles_encoded() {
        use crate::domain::types::Position;
        use crate::domain::world::terrain::{TERRAIN_GROUND, TERRAIN_MOUNTAIN, builtin_terrain_db};
        use crate::domain::world::{Map, Tile, WallType};

        let db = builtin_terrain_db();
        let mut map = Map::new(1, "Meta".to_string(), "".to_string(), 2, 2);

        // Tile (0,0): Ground
        if let Some(t) = map.get_tile_mut(Position::new(0, 0)) {
            *t = Tile::new(0, 0, TERRAIN_GROUND, WallType::None, &db);
        }
        // Tile (1,0): Mountain with Jagged variant
        if let Some(t) = map.get_tile_mut(Position::new(1, 0)) {
            *t = Tile::new(1, 0, TERRAIN_MOUNTAIN, WallType::None, &db);
            t.visual.rock_variant = Some(crate::domain::world::RockVariant::Jagged);
        }

        let img = build_rock_variant_metadata_map(&map, &db);
        let bytes = img.data.as_ref().expect("metadata bytes");

        // Tile (0,0) = Ground → R = 0
        assert_eq!(bytes[0], 0, "Ground tile R channel must be 0");
        // Tile (1,0) = Mountain Jagged → R = 1
        assert_eq!(bytes[4], 1, "Mountain Jagged tile R channel must be 1");
    }
}
