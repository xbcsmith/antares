// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Foliage wind material extension and sprig texture atlas.
//!
//! [`FoliageWindMaterial`] extends Bevy's [`StandardMaterial`] with
//! [`FoliageWindExtension`], binding [`FoliageWindUniform`] at
//! `@group(2) @binding(100)`.  Foliage meshes are displaced by trunk sway
//! and per-leaf flutter each frame, then shaded with simple Lambert diffuse,
//! scene ambient, and a warm backlit translucency wrap.
//!
//! [`FoliageMaterialPlugin`] registers the embedded WGSL shader, the material
//! type, the [`FoliageSprigAtlas`] resource, and the atlas-builder startup
//! system.
//!
//! # Examples
//!
//! ```
//! use antares::game::systems::foliage_material::{
//!     build_sprig_atlas_image, FoliageWindUniform, WindFieldUniform,
//! };
//!
//! // Size assertions — both structs are bytemuck-compatible with no padding.
//! assert_eq!(std::mem::size_of::<WindFieldUniform>(), 32);
//! assert_eq!(std::mem::size_of::<FoliageWindUniform>(), 64);
//!
//! // Atlas image sanity check.
//! let img = build_sprig_atlas_image();
//! let data = img.data.as_ref().expect("image has pixel data");
//! assert_eq!(data.len(), 512 * 256 * 4);
//! ```

use bevy::asset::RenderAssetUsages;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};

use bevy::shader::ShaderRef;
use bytemuck::{Pod, Zeroable};

// ── Shader handle ─────────────────────────────────────────────────────────────

/// Fixed UUID-backed shader handle for `assets/shaders/foliage_wind.wgsl`.
///
/// Embedding the shader via `include_str!` ensures it loads from the compiled
/// binary and cannot be shadowed by a stale campaign-local copy.
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::{
///     register_foliage_wind_shader, FOLIAGE_WIND_SHADER_HANDLE,
/// };
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_foliage_wind_shader(&mut shaders);
/// assert!(shaders.get(&FOLIAGE_WIND_SHADER_HANDLE).is_some());
/// ```
pub const FOLIAGE_WIND_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("9a47d3e2-51c8-4b09-8e14-2c6f93a8b520");

/// Embedded WGSL source for [`FoliageWindExtension`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::FOLIAGE_WIND_SHADER_SOURCE;
///
/// assert!(FOLIAGE_WIND_SHADER_SOURCE.contains("FoliageWindUniform"));
/// ```
pub const FOLIAGE_WIND_SHADER_SOURCE: &str =
    include_str!("../../../assets/shaders/foliage_wind.wgsl");

/// Inserts the foliage wind shader into `shaders` from the embedded WGSL source.
///
/// Idempotent: does nothing if the handle is already registered.
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::{
///     register_foliage_wind_shader, FOLIAGE_WIND_SHADER_HANDLE,
/// };
/// use bevy::prelude::{Assets, Shader};
///
/// let mut shaders = Assets::<Shader>::default();
/// register_foliage_wind_shader(&mut shaders);
/// // Calling twice must not overwrite the first registration.
/// register_foliage_wind_shader(&mut shaders);
/// assert!(shaders.get(&FOLIAGE_WIND_SHADER_HANDLE).is_some());
/// ```
pub fn register_foliage_wind_shader(shaders: &mut Assets<Shader>) {
    if shaders.get(&FOLIAGE_WIND_SHADER_HANDLE).is_none()
        && let Err(err) = shaders.insert(
            FOLIAGE_WIND_SHADER_HANDLE.id(),
            Shader::from_wgsl(
                FOLIAGE_WIND_SHADER_SOURCE,
                "assets/shaders/foliage_wind.wgsl",
            ),
        )
    {
        tracing::warn!("Failed to register foliage wind shader: {}", err);
    }
}

// ── Uniform structs ───────────────────────────────────────────────────────────

/// Shared wind parameter block sent to the GPU. Exactly **32 bytes**.
///
/// Mirrors the WGSL `WindFieldUniform` struct imported from
/// `antares::wind_common` in `foliage_wind.wgsl`.  Field order and types
/// must stay in sync with that declaration.
///
/// | Field           | Offset | WGSL type    | Description                             |
/// |-----------------|--------|--------------|-----------------------------------------|
/// | `direction`     |  0     | `vec2<f32>`  | Normalised XZ wind direction            |
/// | `strength`      |  8     | `f32`        | Sway amplitude in world units           |
/// | `frequency`     | 12     | `f32`        | Oscillation frequency in Hz             |
/// | `gust_strength` | 16     | `f32`        | Additional gust amplitude               |
/// | `turbulence`    | 20     | `f32`        | High-frequency flutter scale            |
/// | `wind_system`   | 24     | `u32`        | 0 = None, 1 = Sine, 2 = Perlin         |
/// | `elapsed_time`  | 28     | `f32`        | Pause-safe elapsed time (seconds)       |
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::WindFieldUniform;
///
/// assert_eq!(std::mem::size_of::<WindFieldUniform>(), 32);
/// let w = WindFieldUniform::default();
/// assert_eq!(w.wind_system, 0); // "no wind" by default
/// ```
#[derive(Clone, Copy, Default, ShaderType, Pod, Zeroable)]
#[repr(C)]
pub struct WindFieldUniform {
    /// Normalised XZ wind direction vector (`[x, z]` in world space).
    pub direction: [f32; 2],
    /// Sway amplitude in world units.
    pub strength: f32,
    /// Base oscillation frequency in cycles per second.
    pub frequency: f32,
    /// Additional gust amplitude layered on top of the base sway.
    pub gust_strength: f32,
    /// High-frequency turbulence amount (per-leaf flutter scale).
    pub turbulence: f32,
    /// Active wind algorithm: `0` = None, `1` = Sine, `2` = Perlin.
    pub wind_system: u32,
    /// Pause-safe elapsed time in seconds supplied by the CPU-side `WindClock`.
    /// Advances only during Exploration and Combat; freezes in menus/dialogue.
    pub elapsed_time: f32,
}

/// Per-material foliage wind and tinting uniform. Exactly **64 bytes**.
///
/// Mirrors the WGSL `FoliageWindUniform` struct in `foliage_wind.wgsl`.
/// Bound at `@group(2) @binding(100)` via [`FoliageWindExtension`].
///
/// | Field            | Offset | WGSL type         | Description                            |
/// |------------------|--------|-------------------|----------------------------------------|
/// | `wind`           |  0     | `WindFieldUniform`| Wind parameters (32 bytes)             |
/// | `foliage_params` | 32     | `vec4<f32>`       | `[trunk_sway, flutter, translucency, ao_strength]` |
/// | `canopy_tint`    | 48     | `vec4<f32>`       | Linear RGBA multiplier                 |
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::FoliageWindUniform;
///
/// assert_eq!(std::mem::size_of::<FoliageWindUniform>(), 64);
/// let u = FoliageWindUniform::default();
/// assert!((u.foliage_params[2] - 0.35).abs() < 1e-6, "sun_translucency default");
/// assert_eq!(u.canopy_tint, [1.0, 1.0, 1.0, 1.0]);
/// ```
#[derive(Clone, Copy, ShaderType, Pod, Zeroable)]
#[repr(C)]
pub struct FoliageWindUniform {
    /// Wind parameters (trunk sway + flutter input).
    pub wind: WindFieldUniform,
    /// Foliage shading scalars:
    /// - `[0]` trunk_sway_scale   (default `0.08`)
    /// - `[1]` leaf_flutter_scale (default `0.12`)
    /// - `[2]` sun_translucency   (default `0.35`)
    /// - `[3]` crown_ao_strength  (default `0.65`, reserved)
    pub foliage_params: [f32; 4],
    /// Linear RGBA multiplier applied to the final fragment colour.
    pub canopy_tint: [f32; 4],
}

impl Default for FoliageWindUniform {
    fn default() -> Self {
        Self {
            wind: WindFieldUniform::default(),
            foliage_params: [0.08, 0.12, 0.35, 0.65],
            canopy_tint: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

// ── Material extension ────────────────────────────────────────────────────────

/// Bevy `MaterialExtension` that adds foliage wind displacement and tinting
/// to any mesh using [`FoliageWindMaterial`].
///
/// Binds [`FoliageWindUniform`] at `@group(2) @binding(100)` and routes all
/// three shader stages (vertex, fragment, prepass vertex) through the same
/// embedded WGSL source (`foliage_wind.wgsl`).
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::{FoliageWindExtension, FoliageWindUniform};
/// use bevy::math::Vec4;
///
/// let ext = FoliageWindExtension::default();
/// assert_eq!(ext.uniform.canopy_tint, [1.0, 1.0, 1.0, 1.0]);
/// ```
#[derive(Clone, Asset, TypePath, AsBindGroup, Default)]
pub struct FoliageWindExtension {
    /// Wind and tinting parameters uploaded to `@group(2) @binding(100)`.
    #[uniform(100)]
    pub uniform: FoliageWindUniform,
}

impl MaterialExtension for FoliageWindExtension {
    /// Vertex stage: applies trunk sway and per-leaf flutter displacement.
    fn vertex_shader() -> ShaderRef {
        FOLIAGE_WIND_SHADER_HANDLE.into()
    }

    /// Fragment stage: Lambert diffuse + backlit translucency + canopy tint.
    fn fragment_shader() -> ShaderRef {
        FOLIAGE_WIND_SHADER_HANDLE.into()
    }

    /// Prepass vertex stage: forwards displaced clip position and UVs for
    /// accurate depth and shadow maps.
    fn prepass_vertex_shader() -> ShaderRef {
        FOLIAGE_WIND_SHADER_HANDLE.into()
    }
}

/// Complete PBR material type for foliage meshes (trees, shrubs, palm fronds).
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::{FoliageWindExtension, FoliageWindMaterial};
/// use bevy::pbr::StandardMaterial;
///
/// let _mat: FoliageWindMaterial = bevy::pbr::ExtendedMaterial {
///     base: StandardMaterial::default(),
///     extension: FoliageWindExtension::default(),
/// };
/// ```
pub type FoliageWindMaterial = ExtendedMaterial<StandardMaterial, FoliageWindExtension>;

// ── Sprig atlas resource ──────────────────────────────────────────────────────

/// Bevy resource holding the procedurally-generated foliage sprig atlas.
///
/// Populated at startup by [`build_sprig_atlas_system`] via
/// [`FoliageMaterialPlugin`].
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::FoliageSprigAtlas;
///
/// let atlas = FoliageSprigAtlas::default();
/// assert!(atlas.handle.is_none(), "empty before startup system runs");
/// ```
#[derive(Resource, Default)]
pub struct FoliageSprigAtlas {
    /// GPU image handle. `None` until [`build_sprig_atlas_system`] runs.
    pub handle: Option<Handle<Image>>,
}

// ── Sprig atlas builder ───────────────────────────────────────────────────────

/// Builds a 512 × 256 `Rgba8UnormSrgb` procedural sprig atlas.
///
/// The atlas is divided into a **3 × 2 grid** of species cells
/// (≈ 170 × 128 pixels each).  Each cell contains 14 leaf ellipses
/// alternating left/right along a central petiole, coloured per species:
///
/// | Index | Species | Colour                  |
/// |-------|---------|-------------------------|
/// | 0     | Oak     | Dark green              |
/// | 1     | Pine    | Dark blue-green         |
/// | 2     | Birch   | Light green             |
/// | 3     | Willow  | Yellow-green            |
/// | 4     | Palm    | Bright green            |
/// | 5     | Shrub   | Medium green            |
///
/// A one-pass **RGB dilation** step copies the RGB of any opaque neighbour
/// into transparent border texels (keeping `alpha = 0`) to eliminate dark
/// mipmap fringes at leaf-card edges.
///
/// # Examples
///
/// ```
/// use antares::game::systems::foliage_material::build_sprig_atlas_image;
///
/// let img = build_sprig_atlas_image();
/// let data = img.data.as_ref().expect("image has pixel data");
/// assert_eq!(data.len(), 512 * 256 * 4);
/// let opaque = data.chunks(4).filter(|p| p[3] > 128).count();
/// assert!(opaque > 1000, "atlas must contain leaf pixels");
/// ```
pub fn build_sprig_atlas_image() -> Image {
    const WIDTH: usize = 512;
    const HEIGHT: usize = 256;
    const COLS: usize = 3;
    const ROWS: usize = 2;
    const LEAVES_PER_CELL: usize = 14;

    let cell_w = WIDTH / COLS; // 170
    let cell_h = HEIGHT / ROWS; // 128

    let mut data = vec![0u8; WIDTH * HEIGHT * 4];

    // Per-species leaf colours (R, G, B).  Alpha is always 255 for drawn pixels.
    let species_colors: [(u8, u8, u8); 6] = [
        (34, 85, 34),   // 0 – Oak      dark green
        (20, 80, 60),   // 1 – Pine     dark blue-green (needles)
        (100, 160, 60), // 2 – Birch    light green
        (140, 170, 30), // 3 – Willow   yellow-green
        (40, 200, 60),  // 4 – Palm     bright green
        (60, 120, 40),  // 5 – Shrub    medium green
    ];

    for (species, &(r, g, b)) in species_colors.iter().enumerate() {
        let col = species % COLS;
        let row = species / COLS;

        let cell_x0 = col * cell_w;
        let cell_y0 = row * cell_h;

        // Draw LEAVES_PER_CELL leaf ellipses along the central petiole.
        for leaf_idx in 0..LEAVES_PER_CELL {
            // t in [0, 1]: position along the petiole from base to tip.
            let t = (leaf_idx as f32 + 0.5) / LEAVES_PER_CELL as f32;

            // Petiole runs vertically; leaves are centred at (cx, cy) inside the cell.
            let cx = cell_w as f32 * 0.5;
            let cy = cell_h as f32 * (0.1 + t * 0.8); // 10 % to 90 % vertically

            // Leaves alternate left and right of the petiole.
            let sign = if leaf_idx % 2 == 0 { 1.0f32 } else { -1.0 };

            // Ellipse semi-axes scale down toward the tip for a natural silhouette.
            let scale = 1.0 - 0.5 * t;
            let half_w = (cell_w as f32 * 0.18 * scale) as i32;
            let half_h = (cell_h as f32 * 0.07 * scale) as i32;

            // Lateral offset from the petiole centre.
            let leaf_cx = (cx + sign * cell_w as f32 * 0.15) as i32;
            let leaf_cy = cy as i32;

            // Rasterise the ellipse: (dx/half_w)² + (dy/half_h)² ≤ 1.
            for dy in -half_h..=half_h {
                for dx in -half_w..=half_w {
                    let fx = dx as f32 / (half_w.max(1) as f32);
                    let fy = dy as f32 / (half_h.max(1) as f32);
                    if fx * fx + fy * fy > 1.0 {
                        continue;
                    }
                    let px = leaf_cx + dx;
                    let py = leaf_cy + dy;
                    if px >= 0 && py >= 0 {
                        let px = px as usize;
                        let py = py as usize;
                        if px < cell_w && py < cell_h {
                            let gx = cell_x0 + px;
                            let gy = cell_y0 + py;
                            let idx = (gy * WIDTH + gx) * 4;
                            data[idx] = r;
                            data[idx + 1] = g;
                            data[idx + 2] = b;
                            data[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    }

    // ── RGB dilation ──────────────────────────────────────────────────────────
    // One pass over all texels: for every transparent pixel, if any of its four
    // cardinal neighbours is opaque (alpha > 128), copy that neighbour's RGB
    // while keeping alpha = 0.  This fills the one-pixel border with a
    // meaningful colour so bilinear sampling / mipmap generation never blends
    // leaf pigment against zero-black, eliminating dark fringe artefacts.
    let orig = data.clone();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let idx = (y * WIDTH + x) * 4;
            if orig[idx + 3] == 0 {
                for (nx, ny) in [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ] {
                    if nx < WIDTH && ny < HEIGHT {
                        let nidx = (ny * WIDTH + nx) * 4;
                        if orig[nidx + 3] > 128 {
                            data[idx] = orig[nidx];
                            data[idx + 1] = orig[nidx + 1];
                            data[idx + 2] = orig[nidx + 2];
                            // Keep alpha = 0: transparent, but RGB is dilated.
                            break;
                        }
                    }
                }
            }
        }
    }

    Image::new(
        Extent3d {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    )
}

// ── Startup system ────────────────────────────────────────────────────────────

/// Builds the procedural sprig atlas at app startup and stores its handle in
/// [`FoliageSprigAtlas`].
fn build_sprig_atlas_system(
    mut atlas: ResMut<FoliageSprigAtlas>,
    mut images: ResMut<Assets<Image>>,
) {
    let img = build_sprig_atlas_image();
    atlas.handle = Some(images.add(img));
}

// ── Plugin ────────────────────────────────────────────────────────────────────

/// Bevy plugin that registers the foliage wind shader, the
/// [`FoliageWindMaterial`] material type, the [`FoliageSprigAtlas`] resource,
/// and the atlas-builder startup system.
///
/// Add this plugin to your [`App`] before creating any [`FoliageWindMaterial`]
/// assets.
///
/// # Examples
///
/// ```no_run
/// use antares::game::systems::foliage_material::FoliageMaterialPlugin;
/// use bevy::prelude::*;
///
/// App::new()
///     .add_plugins(DefaultPlugins)
///     .add_plugins(FoliageMaterialPlugin)
///     .run();
/// ```
pub struct FoliageMaterialPlugin;

impl Plugin for FoliageMaterialPlugin {
    fn build(&self, app: &mut App) {
        // Register the embedded WGSL shader under a deterministic UUID handle
        // so it is never shadowed by a campaign-local copy on disk.
        if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
            register_foliage_wind_shader(&mut shaders);
        }

        // Guard material asset registration against double-init.  In test
        // environments using MinimalPlugins the AssetServer may not be present;
        // fall back to a plain resource init in that case.
        if !app
            .world()
            .contains_resource::<Assets<FoliageWindMaterial>>()
        {
            if app.world().contains_resource::<AssetServer>() {
                app.init_asset::<FoliageWindMaterial>();
            } else {
                app.init_resource::<Assets<FoliageWindMaterial>>();
            }
        }

        app.add_plugins(bevy::pbr::MaterialPlugin::<FoliageWindMaterial>::default())
            .init_resource::<FoliageSprigAtlas>()
            .add_systems(Startup, build_sprig_atlas_system);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sprig_atlas_has_alpha_cutout_rgb_dilation_and_uniform_layout() {
        let img = build_sprig_atlas_image();
        let data = img.data.as_ref().expect("image has pixel data");

        // ── Dimensions ────────────────────────────────────────────────────────
        assert_eq!(
            data.len(),
            512 * 256 * 4,
            "atlas must be 512 × 256 × 4 bytes"
        );

        // ── Opaque leaf pixels ────────────────────────────────────────────────
        let opaque_count = data.chunks(4).filter(|p| p[3] > 128).count();
        assert!(
            opaque_count > 1000,
            "expected leaf pixels to be drawn, got {opaque_count}",
        );

        // ── RGB dilation ──────────────────────────────────────────────────────
        // After dilation, transparent texels adjacent to leaves should carry
        // non-zero RGB so mipmap generation never blends against zero-black.
        let dilated_count = data
            .chunks(4)
            .filter(|p| p[3] == 0 && (p[0] > 0 || p[1] > 0 || p[2] > 0))
            .count();
        assert!(
            dilated_count > 0,
            "expected dilated border pixels but found none",
        );

        // ── Struct layout ─────────────────────────────────────────────────────
        assert_eq!(
            std::mem::size_of::<FoliageWindUniform>(),
            64,
            "FoliageWindUniform must be exactly 64 bytes",
        );
        assert_eq!(
            std::mem::size_of::<WindFieldUniform>(),
            32,
            "WindFieldUniform must be exactly 32 bytes",
        );
    }
}
