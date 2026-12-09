// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Reusable Sobel tangent-space normal and roughness map generator.
//!
//! Converts an `RGBA8` diffuse albedo texture into a packed `RGBA8`
//! normal+roughness texture where:
//! - `R`, `G`, `B` encode the tangent-space normal vector remapped from
//!   `[-1.0, 1.0]` to `[0, 255]` (`+Z` up is `[128, 128, 255]`), and
//! - `A` encodes per-texel perceptual roughness in `[0.04, 1.0]` mapped to
//!   `[0, 255]`, optionally modulated by `3x3` local luminance variance.
//!
//! # Examples
//!
//! ```
//! use antares::sdk::normal_map::{generate_normal_roughness_map, NormalMapConfig};
//! use image::{Rgba, RgbaImage};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let flat = RgbaImage::from_pixel(16, 16, Rgba([128, 128, 128, 255]));
//! let normal = generate_normal_roughness_map(&flat, 0.85, NormalMapConfig::default())?;
//! let center = *normal.get_pixel(8, 8);
//! assert_eq!(center[0], 128);
//! assert_eq!(center[1], 128);
//! assert_eq!(center[2], 255);
//! # Ok(())
//! # }
//! ```

use bevy::math::Vec3;
use image::{Rgba, RgbaImage};
use std::path::Path;
use thiserror::Error;

/// Default Sobel gradient strength multiplier for normal-map generation.
///
/// # Examples
///
/// ```
/// use antares::sdk::normal_map::{NormalMapConfig, DEFAULT_NORMAL_MAP_STRENGTH};
///
/// assert_eq!(NormalMapConfig::default().strength, DEFAULT_NORMAL_MAP_STRENGTH);
/// ```
pub const DEFAULT_NORMAL_MAP_STRENGTH: f32 = 2.5;

/// Fallback perceptual roughness returned when a texture stem is not found in
/// [`crate::domain::world::terrain::builtin_terrain_definitions`].
///
/// # Examples
///
/// ```
/// use antares::sdk::normal_map::{
///     default_terrain_roughness_for_stem, DEFAULT_TERRAIN_ROUGHNESS,
/// };
///
/// assert_eq!(
///     default_terrain_roughness_for_stem("unregistered_custom_surface"),
///     DEFAULT_TERRAIN_ROUGHNESS
/// );
/// ```
pub const DEFAULT_TERRAIN_ROUGHNESS: f32 = 0.85;

/// ITU-R BT.709 perceptual luminance weight for red.
const LUM_R: f32 = 0.2126;

/// ITU-R BT.709 perceptual luminance weight for green.
const LUM_G: f32 = 0.7152;

/// ITU-R BT.709 perceptual luminance weight for blue.
const LUM_B: f32 = 0.0722;

/// Minimum clamped perceptual roughness encoded into the alpha channel.
const MIN_ROUGHNESS: f32 = 0.04;

/// Maximum clamped perceptual roughness encoded into the alpha channel.
const MAX_ROUGHNESS: f32 = 1.0;

/// Scale factor applied to 3x3 luminance variance when modulating roughness.
const ROUGHNESS_VARIANCE_SCALE: f32 = 0.25;

/// Errors returned by normal-map generation and file helpers.
///
/// # Examples
///
/// ```
/// use antares::sdk::normal_map::{
///     generate_normal_roughness_map, NormalMapConfig, NormalMapError,
/// };
/// use image::{Rgba, RgbaImage};
///
/// let img = RgbaImage::from_pixel(4, 4, Rgba([128, 128, 128, 255]));
/// let config = NormalMapConfig {
///     strength: -1.0,
///     ..NormalMapConfig::default()
/// };
/// let err = generate_normal_roughness_map(&img, 0.85, config);
/// assert!(matches!(err, Err(NormalMapError::InvalidStrength(_))));
/// ```
#[derive(Debug, Error)]
pub enum NormalMapError {
    /// An I/O error occurred while reading or writing normal-map files.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The `image` crate failed to decode or encode an image.
    #[error("Image error: {0}")]
    Image(#[from] image::ImageError),

    /// The configured Sobel strength was negative, NaN, or infinite.
    #[error("Invalid normal-map strength {0}: must be finite and >= 0.0")]
    InvalidStrength(f32),
}

/// Configuration parameters for [`generate_normal_roughness_map`].
///
/// # Examples
///
/// ```
/// use antares::sdk::normal_map::NormalMapConfig;
///
/// let config = NormalMapConfig::default();
/// assert_eq!(config.strength, 2.5);
/// assert!(config.wrap_edges);
/// assert!(config.roughness_from_variance);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalMapConfig {
    /// Multiplier applied to Sobel X and Y luminance gradients before
    /// normalizing the tangent-space normal vector. Must be finite and `>= 0.0`.
    pub strength: f32,

    /// When `true`, 3x3 neighborhood lookups wrap modulo image dimensions so
    /// tiling textures have zero seams across borders. When `false`, edge
    /// coordinates clamp to `[0, dim - 1]`.
    pub wrap_edges: bool,

    /// When `true`, modulates `base_roughness` with local 3x3 luminance
    /// variance (`(base_roughness + var * 0.25).clamp(0.04, 1.0)`). When
    /// `false`, encodes `base_roughness.clamp(0.04, 1.0)` uniformly.
    pub roughness_from_variance: bool,
}

impl Default for NormalMapConfig {
    fn default() -> Self {
        Self {
            strength: DEFAULT_NORMAL_MAP_STRENGTH,
            wrap_edges: true,
            roughness_from_variance: true,
        }
    }
}

/// Samples a single luminance texel from a flat row-major buffer using either
/// seamless modulo wrap-around or clamp-to-edge addressing.
fn sample_luma(luma: &[f32], width: u32, height: u32, x: i64, y: i64, wrap_edges: bool) -> f32 {
    let w = i64::from(width);
    let h = i64::from(height);
    let sx = if wrap_edges {
        x.rem_euclid(w) as u32
    } else {
        x.clamp(0, w - 1) as u32
    };
    let sy = if wrap_edges {
        y.rem_euclid(h) as u32
    } else {
        y.clamp(0, h - 1) as u32
    };
    luma[(sy * width + sx) as usize]
}

/// Generates a packed `RGBA8` tangent-space normal and roughness map from an
/// `RGBA8` diffuse albedo image using a `3x3` Sobel height-field filter.
///
/// # Arguments
///
/// * `albedo` - Source diffuse image in `RGBA8` format.
/// * `base_roughness` - Baseline perceptual roughness for the surface (clamped
///   to `[0.04, 1.0]`).
/// * `config` - Sobel strength, edge wrapping, and roughness variance settings.
///
/// # Returns
///
/// Returns an `RgbaImage` of the same dimensions as `albedo`, with tangent-space
/// normal components in `RGB` and per-texel perceptual roughness in `A`.
///
/// # Errors
///
/// Returns [`NormalMapError::InvalidStrength`] if `config.strength` is not
/// finite or is less than `0.0`.
///
/// # Examples
///
/// ```
/// use antares::sdk::normal_map::{generate_normal_roughness_map, NormalMapConfig};
/// use image::{Rgba, RgbaImage};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let albedo = RgbaImage::from_pixel(8, 8, Rgba([100, 100, 100, 255]));
/// let normal = generate_normal_roughness_map(&albedo, 0.5, NormalMapConfig::default())?;
/// assert_eq!(normal.dimensions(), (8, 8));
/// assert_eq!(*normal.get_pixel(0, 0), Rgba([128, 128, 255, 128]));
/// # Ok(())
/// # }
/// ```
pub fn generate_normal_roughness_map(
    albedo: &RgbaImage,
    base_roughness: f32,
    config: NormalMapConfig,
) -> Result<RgbaImage, NormalMapError> {
    if !config.strength.is_finite() || config.strength < 0.0 {
        return Err(NormalMapError::InvalidStrength(config.strength));
    }

    let width = albedo.width();
    let height = albedo.height();
    if width == 0 || height == 0 {
        return Ok(RgbaImage::new(width, height));
    }

    let luma: Vec<f32> = albedo
        .pixels()
        .map(|pixel| {
            let Rgba([r, g, b, _]) = *pixel;
            LUM_R * (f32::from(r) / 255.0)
                + LUM_G * (f32::from(g) / 255.0)
                + LUM_B * (f32::from(b) / 255.0)
        })
        .collect();

    let mut out = RgbaImage::new(width, height);

    for y in 0..height {
        let yi = i64::from(y);
        for x in 0..width {
            let xi = i64::from(x);

            let tl = sample_luma(&luma, width, height, xi - 1, yi - 1, config.wrap_edges);
            let tc = sample_luma(&luma, width, height, xi, yi - 1, config.wrap_edges);
            let tr = sample_luma(&luma, width, height, xi + 1, yi - 1, config.wrap_edges);
            let ml = sample_luma(&luma, width, height, xi - 1, yi, config.wrap_edges);
            let mc = sample_luma(&luma, width, height, xi, yi, config.wrap_edges);
            let mr = sample_luma(&luma, width, height, xi + 1, yi, config.wrap_edges);
            let bl = sample_luma(&luma, width, height, xi - 1, yi + 1, config.wrap_edges);
            let bc = sample_luma(&luma, width, height, xi, yi + 1, config.wrap_edges);
            let br = sample_luma(&luma, width, height, xi + 1, yi + 1, config.wrap_edges);

            let dx = (tr + 2.0 * mr + br) - (tl + 2.0 * ml + bl);
            let dy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);

            let n = Vec3::new(-dx * config.strength, -dy * config.strength, 1.0).normalize();

            let r = ((n.x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = ((n.y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = ((n.z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;

            let rough = if config.roughness_from_variance {
                let samples = [tl, tc, tr, ml, mc, mr, bl, bc, br];
                let mean = samples.iter().sum::<f32>() / 9.0;
                let var = samples
                    .iter()
                    .map(|&s| {
                        let d = s - mean;
                        d * d
                    })
                    .sum::<f32>()
                    / 9.0;
                (base_roughness + var * ROUGHNESS_VARIANCE_SCALE)
                    .clamp(MIN_ROUGHNESS, MAX_ROUGHNESS)
            } else {
                base_roughness.clamp(MIN_ROUGHNESS, MAX_ROUGHNESS)
            };

            let a = (rough * 255.0).round().clamp(0.0, 255.0) as u8;
            out.put_pixel(x, y, Rgba([r, g, b, a]));
        }
    }

    Ok(out)
}

/// Looks up the default perceptual roughness for a terrain texture file stem.
///
/// Compares `stem` case-insensitively against the file stem of each entry's
/// `texture_path` in [`crate::domain::world::terrain::builtin_terrain_definitions`],
/// falling back to [`DEFAULT_TERRAIN_ROUGHNESS`] (`0.85`) when no built-in
/// terrain matches.
///
/// # Arguments
///
/// * `stem` - File stem without extension (for example `"water"` or `"forest_floor"`).
///
/// # Examples
///
/// ```
/// use antares::sdk::normal_map::default_terrain_roughness_for_stem;
///
/// assert!((default_terrain_roughness_for_stem("water") - 0.10).abs() < 1e-6);
/// assert!((default_terrain_roughness_for_stem("forest_floor") - 0.90).abs() < 1e-6);
/// assert!((default_terrain_roughness_for_stem("custom_tile") - 0.85).abs() < 1e-6);
/// ```
pub fn default_terrain_roughness_for_stem(stem: &str) -> f32 {
    crate::domain::world::terrain::builtin_terrain_definitions()
        .into_iter()
        .find(|def| {
            Path::new(&def.texture_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(stem))
        })
        .map(|def| def.roughness)
        .unwrap_or(DEFAULT_TERRAIN_ROUGHNESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn test_sobel_normal_map_flat_input_produces_neutral_up_normal() {
        let albedo = RgbaImage::from_pixel(64, 64, Rgba([128, 128, 128, 255]));
        let base_roughness = 0.72_f32;
        let expected_alpha = (base_roughness * 255.0).round() as u8;

        let normal =
            generate_normal_roughness_map(&albedo, base_roughness, NormalMapConfig::default())
                .expect("flat image normal map generation should succeed");

        assert_eq!(normal.dimensions(), (64, 64));
        for (x, y, pixel) in normal.enumerate_pixels() {
            let Rgba([r, g, b, a]) = *pixel;
            assert!(
                (i16::from(r) - 128).abs() <= 1,
                "expected neutral R (~128) at ({x}, {y}), got {r}"
            );
            assert!(
                (i16::from(g) - 128).abs() <= 1,
                "expected neutral G (~128) at ({x}, {y}), got {g}"
            );
            assert!(
                (i16::from(b) - 255).abs() <= 1,
                "expected +Z up B (~255) at ({x}, {y}), got {b}"
            );
            assert_eq!(
                a, expected_alpha,
                "expected alpha matching base_roughness at ({x}, {y})"
            );
        }
    }

    #[test]
    fn test_sobel_normal_map_horizontal_step_tilts_x_and_wraps_seamlessly() {
        // Periodic horizontal luminance wave across 64x64 so derivatives across
        // x = 63 -> x = 0 -> x = 1 are continuous and positive (dx > 0 -> n.x < 0 -> R < 128).
        let wave = RgbaImage::from_fn(64, 64, |x, _y| {
            let phase = TAU * (x as f32) / 64.0;
            let lum = ((0.5 + 0.4 * phase.sin()) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            Rgba([lum, lum, lum, 255])
        });

        let wrapped = generate_normal_roughness_map(&wave, 0.85, NormalMapConfig::default())
            .expect("periodic wave normal map generation should succeed");

        let border_left = *wrapped.get_pixel(0, 32);
        let border_right = *wrapped.get_pixel(63, 32);
        let interior_rising = *wrapped.get_pixel(1, 32);
        let interior_falling = *wrapped.get_pixel(32, 32);

        // Rising slope has dx > 0 => n.x < 0 => R < 128 across interior and both wrapped edges.
        assert!(
            interior_rising[0] < 128,
            "expected rising interior pixel R < 128, got {}",
            interior_rising[0]
        );
        assert!(
            border_left[0] < 128,
            "expected wrapped x=0 border pixel R < 128, got {}",
            border_left[0]
        );
        assert!(
            border_right[0] < 128,
            "expected wrapped x=63 border pixel R < 128, got {}",
            border_right[0]
        );
        // Falling slope at x=32 has dx < 0 => n.x > 0 => R > 128.
        assert!(
            interior_falling[0] > 128,
            "expected falling interior pixel R > 128, got {}",
            interior_falling[0]
        );
        // Purely horizontal variation produces zero vertical derivative (G == 128).
        assert_eq!(border_left[1], 128);
        assert_eq!(border_right[1], 128);
        assert_eq!(interior_rising[1], 128);

        // Also verify a linear increasing horizontal ramp tilts R < 128 under clamped edges.
        let ramp = RgbaImage::from_fn(64, 64, |x, _y| {
            let lum = ((x as f32 / 63.0) * 255.0).round().clamp(0.0, 255.0) as u8;
            Rgba([lum, lum, lum, 255])
        });
        let clamped_config = NormalMapConfig {
            wrap_edges: false,
            ..NormalMapConfig::default()
        };
        let ramp_normal = generate_normal_roughness_map(&ramp, 0.85, clamped_config)
            .expect("linear ramp normal map generation should succeed");
        for x in 0..64 {
            let px = *ramp_normal.get_pixel(x, 32);
            assert!(
                px[0] < 128,
                "expected increasing linear ramp R < 128 at x={x}, got {}",
                px[0]
            );
            assert_eq!(px[1], 128);
        }
    }

    #[test]
    fn test_sobel_normal_map_rejects_invalid_strength() {
        let albedo = RgbaImage::from_pixel(8, 8, Rgba([128, 128, 128, 255]));

        for bad_strength in [-0.01_f32, -2.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let config = NormalMapConfig {
                strength: bad_strength,
                ..NormalMapConfig::default()
            };
            let result = generate_normal_roughness_map(&albedo, 0.85, config);
            assert!(
                matches!(result, Err(NormalMapError::InvalidStrength(_))),
                "expected InvalidStrength error for strength={bad_strength:?}, got {result:?}"
            );
        }

        // Zero strength is valid and yields flat +Z normals.
        let zero_config = NormalMapConfig {
            strength: 0.0,
            ..NormalMapConfig::default()
        };
        let flat = generate_normal_roughness_map(&albedo, 0.85, zero_config)
            .expect("zero strength should be accepted");
        assert_eq!(flat.get_pixel(4, 4)[0], 128);
        assert_eq!(flat.get_pixel(4, 4)[1], 128);
        assert_eq!(flat.get_pixel(4, 4)[2], 255);
    }

    #[test]
    fn test_sobel_normal_map_empty_image_returns_empty() {
        let empty = RgbaImage::new(0, 0);
        let result = generate_normal_roughness_map(&empty, 0.85, NormalMapConfig::default())
            .expect("empty image should succeed");
        assert_eq!(result.dimensions(), (0, 0));
    }

    #[test]
    fn test_sobel_normal_map_variance_modulates_roughness_channel() {
        let checker = RgbaImage::from_fn(16, 16, |x, y| {
            let v = if (x + y) % 2 == 0 { 0 } else { 255 };
            Rgba([v, v, v, 255])
        });

        let with_var = generate_normal_roughness_map(
            &checker,
            0.5,
            NormalMapConfig {
                roughness_from_variance: true,
                ..NormalMapConfig::default()
            },
        )
        .expect("variance roughness map should succeed");

        let without_var = generate_normal_roughness_map(
            &checker,
            0.5,
            NormalMapConfig {
                roughness_from_variance: false,
                ..NormalMapConfig::default()
            },
        )
        .expect("constant roughness map should succeed");

        assert!(
            with_var.get_pixel(8, 8)[3] > without_var.get_pixel(8, 8)[3],
            "high-variance checkerboard should increase encoded roughness alpha"
        );
    }

    #[test]
    fn test_default_terrain_roughness_for_stem_matches_builtin_and_fallback() {
        assert!((default_terrain_roughness_for_stem("ground") - 0.95).abs() < 1e-6);
        assert!((default_terrain_roughness_for_stem("WATER") - 0.10).abs() < 1e-6);
        assert!((default_terrain_roughness_for_stem("forest_floor") - 0.90).abs() < 1e-6);
        assert!((default_terrain_roughness_for_stem("ice") - 0.05).abs() < 1e-6);
        assert!((default_terrain_roughness_for_stem("unknown_surface") - 0.85).abs() < 1e-6);
    }
}
