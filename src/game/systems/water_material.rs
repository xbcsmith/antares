// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Animated PBR water material extension and procedural ripple normal fallback.
//!
//! [`WaterMaterial`] extends Bevy's [`StandardMaterial`] with [`WaterExtension`],
//! binding [`WaterUniform`] parameters and a tiling normal map so
//! [`WaterChunk`](crate::game::components::WaterChunk) meshes render counter-scrolling
//! dual-layer ripples, Schlick Fresnel depth tinting, and animated shoreline foam.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use std::path::Path;

/// Resolution (`64x64`) of the procedural fallback water ripple normal map.
const PROCEDURAL_WATER_NORMAL_SIZE: u32 = 64;

/// Relative path to the terrain water normal map texture.
const WATER_NORMAL_TEXTURE_PATH: &str = "assets/textures/terrain/water_n.png";

/// Fixed UUID-backed shader handle for `assets/shaders/water.wgsl`.
///
/// Using an embedded `include_str!` shader registered under a deterministic
/// UUID ensures animated water works regardless of `BEVY_ASSET_ROOT` pointing
/// at a campaign directory.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::{register_water_shader, WATER_SHADER_HANDLE};
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_water_shader(&mut shaders);
/// assert!(shaders.get(&WATER_SHADER_HANDLE).is_some());
/// ```
pub const WATER_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("4c82e7b1-3d09-4a65-8f12-7b61d4e2c302");

/// Embedded WGSL source for [`WaterExtension`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::WATER_SHADER_SOURCE;
///
/// assert!(WATER_SHADER_SOURCE.contains("struct WaterUniform"));
/// ```
pub const WATER_SHADER_SOURCE: &str = include_str!("../../../assets/shaders/water.wgsl");

/// Registers [`WATER_SHADER_HANDLE`] in `shaders` from the embedded WGSL source.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::{register_water_shader, WATER_SHADER_HANDLE};
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_water_shader(&mut shaders);
/// assert!(shaders.get(&WATER_SHADER_HANDLE).is_some());
/// ```
pub fn register_water_shader(shaders: &mut Assets<Shader>) {
    if shaders.get(&WATER_SHADER_HANDLE).is_none() {
        if let Err(err) = shaders.insert(
            WATER_SHADER_HANDLE.id(),
            Shader::from_wgsl(WATER_SHADER_SOURCE, "shaders/water.wgsl"),
        ) {
            tracing::warn!("Failed to register water shader: {}", err);
        }
    }
}

/// Complete PBR material type used by [`WaterChunk`](crate::game::components::WaterChunk) meshes.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::{build_water_material, WaterMaterial};
/// use bevy::prelude::{AlphaMode, Assets, Image};
///
/// let mut images = Assets::<Image>::default();
/// let material: WaterMaterial = build_water_material(None, &mut images);
/// assert_eq!(material.base.alpha_mode, AlphaMode::Blend);
/// ```
pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterExtension>;

/// Uniform block uploaded to `@binding(100)` of [`WaterExtension`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::WaterUniform;
///
/// let uniform = WaterUniform::default();
/// assert!((uniform.foam_threshold - 0.22).abs() < 1e-6);
/// assert!((uniform.fresnel_power - 4.0).abs() < 1e-6);
/// ```
#[derive(ShaderType, Reflect, Clone, Copy, Debug)]
pub struct WaterUniform {
    /// Linear RGBA color used near grazing/shallow angles.
    pub shallow_color: LinearRgba,
    /// Linear RGBA color blended in at steep Fresnel angles.
    pub deep_color: LinearRgba,
    /// Linear RGBA color used for animated shoreline foam.
    pub foam_color: LinearRgba,
    /// Primary UV scroll velocity `(u_speed, v_speed)` for wave ripples.
    pub wave_speed: Vec2,
    /// World-space UV frequency scale for the two counter-scrolling normal layers.
    pub wave_scale: Vec2,
    /// Shoreline proximity band width (`0.0..1.0`) where foam fades in.
    pub foam_threshold: f32,
    /// Exponent controlling the Schlick Fresnel falloff between shallow and deep tint.
    pub fresnel_power: f32,
}

impl Default for WaterUniform {
    fn default() -> Self {
        Self {
            shallow_color: LinearRgba::new(0.08, 0.36, 0.48, 0.72),
            deep_color: LinearRgba::new(0.02, 0.11, 0.26, 0.92),
            foam_color: LinearRgba::new(0.88, 0.94, 0.98, 0.95),
            wave_speed: Vec2::new(0.06, 0.04),
            wave_scale: Vec2::new(1.8, 3.1),
            foam_threshold: 0.22,
            fresnel_power: 4.0,
        }
    }
}

/// Bevy `MaterialExtension` binding water shading parameters and ripple normal map at `@binding(100..=102)`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::{
///     build_procedural_water_normal_image, WaterExtension, WaterUniform,
/// };
/// use bevy::prelude::{Assets, Image};
///
/// let mut images = Assets::<Image>::default();
/// let ext = WaterExtension {
///     params: WaterUniform::default(),
///     water_normal_map: images.add(build_procedural_water_normal_image()),
/// };
/// assert!((ext.params.fresnel_power - 4.0).abs() < 1e-6);
/// ```
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct WaterExtension {
    /// Water colors, scrolling wave velocity/scale, foam threshold, and Fresnel power.
    #[uniform(100)]
    pub params: WaterUniform,
    /// Seamless tiling tangent-space normal map (`Rgba8Unorm`, `ImageAddressMode::Repeat`).
    #[texture(101, dimension = "2d")]
    #[sampler(102)]
    pub water_normal_map: Handle<Image>,
}

impl MaterialExtension for WaterExtension {
    fn fragment_shader() -> ShaderRef {
        WATER_SHADER_HANDLE.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        WATER_SHADER_HANDLE.into()
    }
}

/// Builds a deterministic `64x64` seamlessly tiling tangent-space ripple normal map.
///
/// Uses periodic trigonometric height derivatives so opposite borders wrap cleanly
/// and every texel encodes a valid `+Z` tangent-space normal in `TextureFormat::Rgba8Unorm`.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::build_procedural_water_normal_image;
/// use bevy::render::render_resource::TextureFormat;
///
/// let img = build_procedural_water_normal_image();
/// assert_eq!(img.texture_descriptor.size.width, 64);
/// assert_eq!(img.texture_descriptor.size.height, 64);
/// assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8Unorm);
/// ```
pub fn build_procedural_water_normal_image() -> Image {
    let size = PROCEDURAL_WATER_NORMAL_SIZE;
    let tau = std::f32::consts::TAU;
    let mut bytes = Vec::with_capacity((size * size * 4) as usize);

    for y in 0..size {
        let v = y as f32 / size as f32;
        for x in 0..size {
            let u = x as f32 / size as f32;

            // Periodic multi-frequency wave derivatives (integer harmonics wrap seamlessly).
            let p1 = 2.0 * tau * u + tau * v;
            let p2 = 3.0 * tau * v - 2.0 * tau * u;
            let p3 = 4.0 * tau * u + 3.0 * tau * v;

            let dh_du = 0.08 * p1.cos() + 0.06 * p2.sin() + 0.08 * p3.cos();
            let dh_dv = 0.04 * p1.cos() - 0.09 * p2.sin() + 0.06 * p3.cos();

            let n = Vec3::new(-dh_du, -dh_dv, 1.0).normalize();
            let r = ((n.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = ((n.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            let b = ((n.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            // Store low water roughness (~0.08) in alpha to match terrain normal+roughness layout.
            let a = 20u8;

            bytes.extend_from_slice(&[r, g, b, a]);
        }
    }

    build_repeat_normal_image(size, size, bytes)
}

/// Loads `assets/textures/terrain/water_n.png` from `campaign_root` (or the working
/// directory fallback) as a linear `Rgba8Unorm` repeating texture, falling back to
/// [`build_procedural_water_normal_image`] when absent or unreadable.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::load_or_build_water_normal_image;
/// use bevy::render::render_resource::TextureFormat;
/// use std::path::Path;
///
/// let img = load_or_build_water_normal_image(Some(Path::new("/nonexistent/campaign")));
/// assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8Unorm);
/// assert!(img.texture_descriptor.size.width >= 64);
/// ```
pub fn load_or_build_water_normal_image(campaign_root: Option<&Path>) -> Image {
    let candidate = campaign_root
        .map(|root| root.join(WATER_NORMAL_TEXTURE_PATH))
        .filter(|p| p.exists())
        .or_else(|| {
            let direct = Path::new(WATER_NORMAL_TEXTURE_PATH);
            direct.exists().then(|| direct.to_path_buf())
        });

    if let Some(path) = candidate {
        match image::open(&path) {
            Ok(dyn_img) => {
                let rgba = dyn_img.to_rgba8();
                let (width, height) = rgba.dimensions();
                if width > 0 && height > 0 {
                    return build_repeat_normal_image(width, height, rgba.into_raw());
                }
            }
            Err(err) => {
                tracing::warn!(
                    "Failed to decode water normal map '{}': {}; using procedural fallback",
                    path.display(),
                    err
                );
            }
        }
    }

    build_procedural_water_normal_image()
}

/// Constructs a complete [`WaterMaterial`] backed by `water_n.png` or the procedural
/// ripple normal fallback.
///
/// # Examples
///
/// ```
/// use antares::game::systems::water_material::build_water_material;
/// use bevy::prelude::{AlphaMode, Assets, Image};
///
/// let mut images = Assets::<Image>::default();
/// let mat = build_water_material(None, &mut images);
/// assert_eq!(mat.base.alpha_mode, AlphaMode::Blend);
/// assert!((mat.base.perceptual_roughness - 0.08).abs() < 1e-6);
/// assert!((mat.base.reflectance - 0.5).abs() < 1e-6);
/// ```
pub fn build_water_material(
    campaign_root: Option<&Path>,
    images: &mut Assets<Image>,
) -> WaterMaterial {
    let normal_image = load_or_build_water_normal_image(campaign_root);
    let water_normal_map = images.add(normal_image);

    ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.08,
            reflectance: 0.5,
            ..default()
        },
        extension: WaterExtension {
            params: WaterUniform::default(),
            water_normal_map,
        },
    }
}

/// Wraps raw linear RGBA8 normal bytes in a Bevy [`Image`] with `Repeat` + `Linear` sampling.
fn build_repeat_normal_image(width: u32, height: u32, bytes: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::resources::GameContent;
    use crate::application::GameState;
    use crate::domain::types::Position;
    use crate::domain::world::terrain::{builtin_terrain_db, TERRAIN_GRASS, TERRAIN_WATER};
    use crate::domain::world::Map;
    use crate::game::components::terrain::{TerrainChunk, WaterChunk};
    use crate::game::resources::sprite_assets::SpriteAssets;
    use crate::game::resources::{GlobalState, TerrainMaterialCache};
    use crate::game::systems::map::MapRenderingPlugin;
    use crate::sdk::database::ContentDatabase;

    fn build_headless_map_app(map: Map) -> App {
        let mut db = ContentDatabase::new();
        db.terrain = builtin_terrain_db();

        let map_id = map.id;
        let mut game_state = GameState::new();
        game_state.world.add_map(map);
        game_state.world.set_current_map(map_id);

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.init_asset::<Image>();
        app.init_asset::<bevy::world_serialization::WorldAsset>();
        app.add_plugins(MapRenderingPlugin);
        app.insert_resource(GameContent::new(db));
        app.insert_resource(SpriteAssets::default());
        app.insert_resource(Assets::<Mesh>::default());
        app.insert_resource(Assets::<StandardMaterial>::default());
        app.insert_resource(TerrainMaterialCache::default());
        app.insert_resource(GlobalState(game_state));
        app.update();
        app
    }

    #[test]
    fn test_water_wgsl_parses_and_water_chunk_spawns_only_when_water_present() {
        // 1. Register shader handle and verify embedded WGSL source parses via Shader::from_wgsl.
        let mut shaders = Assets::<Shader>::default();
        register_water_shader(&mut shaders);

        let registered = shaders
            .get(&WATER_SHADER_HANDLE)
            .expect("WATER_SHADER_HANDLE must be registered");
        assert!(registered.path.contains("water.wgsl"));

        let parsed = Shader::from_wgsl(WATER_SHADER_SOURCE, "shaders/water.wgsl");
        assert!(parsed.path.contains("water.wgsl"));
        for needle in [
            "@group(#{MATERIAL_BIND_GROUP})",
            "@binding(100)",
            "@binding(101)",
            "@binding(102)",
            "struct WaterUniform",
            "globals.time",
        ] {
            assert!(
                WATER_SHADER_SOURCE.contains(needle),
                "water.wgsl missing expected token '{needle}'"
            );
        }

        // 2. Dry 8x8 map spawns TerrainChunk entities and zero WaterChunk entities.
        let mut dry_map = Map::new(
            1,
            "Dry Meadow".to_string(),
            "Dry test map".to_string(),
            8,
            8,
        );
        for z in 0..8 {
            for x in 0..8 {
                if let Some(tile) = dry_map.get_tile_mut(Position::new(x, z)) {
                    tile.terrain = TERRAIN_GRASS;
                }
            }
        }
        let mut dry_app = build_headless_map_app(dry_map);
        let dry_water_count = {
            let world = dry_app.world_mut();
            let mut q = world.query::<&WaterChunk>();
            q.iter(world).count()
        };
        let dry_terrain_count = {
            let world = dry_app.world_mut();
            let mut q = world.query::<&TerrainChunk>();
            q.iter(world).count()
        };
        assert_eq!(
            dry_terrain_count, 1,
            "8x8 dry map should emit 1 TerrainChunk"
        );
        assert_eq!(
            dry_water_count, 0,
            "Dry map without TERRAIN_WATER tiles must spawn 0 WaterChunk entities"
        );

        // 3. Wet 8x8 map containing TERRAIN_WATER tiles spawns >= 1 WaterChunk with WaterMaterial.
        let mut wet_map = Map::new(
            2,
            "Pond Clearing".to_string(),
            "Wet test map".to_string(),
            8,
            8,
        );
        for z in 0..8 {
            for x in 0..8 {
                if let Some(tile) = wet_map.get_tile_mut(Position::new(x, z)) {
                    tile.terrain = if (3..=4).contains(&x) && (3..=4).contains(&z) {
                        TERRAIN_WATER
                    } else {
                        TERRAIN_GRASS
                    };
                }
            }
        }
        let mut wet_app = build_headless_map_app(wet_map);
        let wet_chunks: Vec<(WaterChunk, bool)> = {
            let world = wet_app.world_mut();
            let mut q = world.query::<(&WaterChunk, Option<&MeshMaterial3d<WaterMaterial>>)>();
            q.iter(world)
                .map(|(chunk, mat)| (*chunk, mat.is_some()))
                .collect()
        };
        assert!(
            !wet_chunks.is_empty(),
            "Map containing TERRAIN_WATER tiles must spawn at least 1 WaterChunk entity"
        );
        for (chunk, has_water_material) in &wet_chunks {
            assert_eq!(chunk.map_id, 2);
            assert!(
                *has_water_material,
                "WaterChunk ({}, {}) must carry MeshMaterial3d<WaterMaterial>",
                chunk.chunk_x, chunk.chunk_z
            );
        }
    }

    #[test]
    fn test_build_procedural_water_normal_image_produces_valid_tangent_normals() {
        let img = build_procedural_water_normal_image();
        assert_eq!(img.texture_descriptor.size.width, 64);
        assert_eq!(img.texture_descriptor.size.height, 64);
        assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8Unorm);

        let bytes = img.data.as_ref().expect("procedural normal bytes");
        assert_eq!(bytes.len(), 64 * 64 * 4);

        let blue_sum: u64 = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u64::from(px[2]))
            .sum();
        let mean_blue = blue_sum as f64 / (64.0 * 64.0);
        assert!(
            mean_blue > 200.0,
            "Procedural water normal map must encode +Z tangent normals (mean blue={mean_blue:.1})"
        );
    }
}
