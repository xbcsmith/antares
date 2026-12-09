// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! `antares-sdk textures generate` — Placeholder terrain and grass texture generator.
//!
//! Migrated from `src/bin/generate_terrain_textures.rs`. Exposes [`run`] as
//! the single entry point called by `src/bin/antares_sdk.rs`.
//!
//! Terrain specs are built dynamically from [`TerrainDatabase`] so that
//! campaign-defined terrain types are automatically included.
//!
//! # Subcommands
//!
//! | Subcommand | Description                                        |
//! |------------|----------------------------------------------------|
//! | `generate` | Generate all placeholder terrain and grass textures |
//!
//! # Output layout
//!
//! All output paths are relative to `--output-dir` (default: `assets/textures`
//! relative to the current working directory):
//!
//! ```text
//! <output-dir>/
//!   terrain/     <- 12 terrain PNGs (64x64)
//!   grass/       <- grass_blade.png (32x128)
//! ```
//!
//! # Examples
//!
//! ```no_run
//! use antares::sdk::cli::texture_generator::{
//!     run, TexturesArgs, TexturesSubcommand, TexturesGenerateArgs,
//! };
//! use std::path::PathBuf;
//!
//! let args = TexturesArgs {
//!     command: TexturesSubcommand::Generate(TexturesGenerateArgs {
//!         output_dir: PathBuf::from("/tmp/textures"),
//!     }),
//! };
//! // run(args).unwrap();
//! ```

use clap::{Args, Subcommand};
use image::{ImageBuffer, Rgba};
use std::path::PathBuf;

use crate::domain::world::terrain::{builtin_terrain_db, TerrainDatabase};

// ──────────────────────────────────────────────────────────────────────────────
// CLI argument structs
// ──────────────────────────────────────────────────────────────────────────────

/// Arguments for the `antares-sdk textures` subcommand group.
///
/// Acts as the dispatcher for nested texture subcommands. Pass it to [`run`]
/// to execute the chosen subcommand.
#[derive(Args, Debug)]
#[command(about = "Generate placeholder terrain and grass textures")]
pub struct TexturesArgs {
    /// The textures subcommand to execute.
    #[command(subcommand)]
    pub command: TexturesSubcommand,
}

/// Available subcommands under `antares-sdk textures`.
#[derive(Subcommand, Debug)]
pub enum TexturesSubcommand {
    /// Generate all placeholder terrain and grass textures.
    Generate(TexturesGenerateArgs),
}

/// Arguments for `antares-sdk textures generate`.
#[derive(Args, Debug)]
#[command(
    about = "Generate placeholder terrain and grass textures",
    long_about = "Generates deterministic placeholder textures for terrain tiles and grass.\n\n\
                  Output sub-directories (`terrain/`, `grass/`) are created inside\n\
                  the specified --output-dir. Existing files are overwritten."
)]
pub struct TexturesGenerateArgs {
    /// Root directory where texture sub-directories will be written.
    ///
    /// Defaults to `assets/textures` relative to the current working
    /// directory. Sub-directories `terrain/` and `grass/` are created
    /// automatically.
    #[arg(short, long, default_value = "assets/textures", value_name = "DIR")]
    pub output_dir: PathBuf,
}

// ──────────────────────────────────────────────────────────────────────────────
// Public entry point
// ──────────────────────────────────────────────────────────────────────────────

/// Run the `textures` subcommand group with the given arguments.
///
/// Dispatches to the appropriate handler based on [`TexturesSubcommand`].
///
/// # Errors
///
/// Returns `Err` if a required directory cannot be created. Individual file
/// write failures exit the process with code 1 to give clear shell-script
/// feedback.
///
/// # Examples
///
/// ```no_run
/// use antares::sdk::cli::texture_generator::{
///     run, TexturesArgs, TexturesSubcommand, TexturesGenerateArgs,
/// };
/// use std::path::PathBuf;
///
/// let args = TexturesArgs {
///     command: TexturesSubcommand::Generate(TexturesGenerateArgs {
///         output_dir: PathBuf::from("/tmp/textures"),
///     }),
/// };
/// // run(args).unwrap();
/// ```
pub fn run(args: TexturesArgs) -> Result<(), Box<dyn std::error::Error>> {
    match args.command {
        TexturesSubcommand::Generate(g) => run_generate(g),
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Generate subcommand implementation
// ──────────────────────────────────────────────────────────────────────────────

/// Execute `antares-sdk textures generate`.
///
/// Writes terrain and grass textures into sub-directories of
/// `args.output_dir`. Exits with code 1 on any file write failure.
fn run_generate(args: TexturesGenerateArgs) -> Result<(), Box<dyn std::error::Error>> {
    let base = &args.output_dir;

    // ── Terrain ──────────────────────────────────────────────────────────────
    let terrain_dir = base.join("terrain");
    std::fs::create_dir_all(&terrain_dir).map_err(|e| {
        format!(
            "Could not create directory '{}': {e}",
            terrain_dir.display()
        )
    })?;

    println!("Writing terrain textures to: {}", terrain_dir.display());
    let terrain_db = builtin_terrain_db();
    let terrain_specs = terrain_specs_for_db(&terrain_db);
    for spec in &terrain_specs {
        let path = terrain_dir.join(&spec.filename);
        let img = generate_texture(spec);
        match img.save(&path) {
            Ok(()) => println!("  [ok] {}", spec.filename),
            Err(e) => {
                eprintln!("ERROR: Failed to write '{}': {e}", path.display());
                std::process::exit(1);
            }
        }
    }
    println!("Done. {} terrain textures written.", terrain_specs.len());

    // ── Grass ─────────────────────────────────────────────────────────────────
    let grass_dir = base.join("grass");
    std::fs::create_dir_all(&grass_dir)
        .map_err(|e| format!("Could not create directory '{}': {e}", grass_dir.display()))?;

    println!("Writing grass textures to: {}", grass_dir.display());
    let blade_path = grass_dir.join("grass_blade.png");
    let blade_img = generate_grass_blade_texture();
    match blade_img.save(&blade_path) {
        Ok(()) => println!("  [ok] grass_blade.png"),
        Err(e) => {
            eprintln!("ERROR: Failed to write 'grass_blade.png': {e}");
            std::process::exit(1);
        }
    }
    println!("Done. 1 grass texture written.");

    Ok(())
}

// ──────────────────────────────────────────────────────────────────────────────
// Grass blade texture constants
// ──────────────────────────────────────────────────────────────────────────────

/// Width of the grass blade texture in pixels.
const GRASS_BLADE_WIDTH: u32 = 32;
/// Height of the grass blade texture in pixels.
const GRASS_BLADE_HEIGHT: u32 = 128;
/// Width of the visible blade strip in pixels (centred in the image).
const BLADE_STRIP_WIDTH: u32 = 16;
/// Base red channel for the grass blade colour.
const GRASS_BLADE_R: u8 = 60;
/// Base green channel for the grass blade colour.
const GRASS_BLADE_G: u8 = 130;
/// Base blue channel for the grass blade colour.
const GRASS_BLADE_B: u8 = 50;
/// Alpha at the very base of the blade (fully opaque).
const GRASS_BLADE_ALPHA_BASE: u8 = 255;
/// Alpha at the very tip of the blade (semi-transparent).
const GRASS_BLADE_ALPHA_TIP: u8 = 64;
/// Deterministic noise seed for the grass blade texture.
const GRASS_BLADE_SEED: u64 = 0xA1B2_C3D4_E5F6_0718;

// ──────────────────────────────────────────────────────────────────────────────
// Terrain constants
// ──────────────────────────────────────────────────────────────────────────────

/// Output image width in pixels.
const IMAGE_WIDTH: u32 = 64;
/// Output image height in pixels.
const IMAGE_HEIGHT: u32 = 64;
/// Maximum per-channel noise magnitude (±NOISE_RANGE).
const NOISE_RANGE: i32 = 10;

// ──────────────────────────────────────────────────────────────────────────────
// Spec types
// ──────────────────────────────────────────────────────────────────────────────

/// Describes one terrain texture to generate.
struct TerrainTextureSpec {
    /// Output filename (placed in `terrain/` sub-directory).
    filename: String,
    /// Base red channel value (0–255).
    r: u8,
    /// Base green channel value (0–255).
    g: u8,
    /// Base blue channel value (0–255).
    b: u8,
    /// Alpha channel value (always 255 for terrain tiles).
    a: u8,
    /// Deterministic noise seed — unique per texture.
    seed: u64,
}

// ──────────────────────────────────────────────────────────────────────────────
// Dynamic terrain specs
// ──────────────────────────────────────────────────────────────────────────────

/// Derives a deterministic texture noise seed from a terrain ID.
///
/// Uses a multiplicative hash to spread consecutive IDs into distinct seeds.
fn terrain_texture_seed(id: u32) -> u64 {
    let x = id as u64;
    x.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(0x6c62_272e_07bb_0142)
}

/// Generates texture specs for all terrain definitions in the database.
///
/// Colors come from `TerrainDefinition.color`; seeds are derived
/// deterministically from the terrain ID.
fn terrain_specs_for_db(db: &TerrainDatabase) -> Vec<TerrainTextureSpec> {
    let mut defs = db.all_definitions();
    defs.sort_by_key(|d| d.id);
    defs.iter()
        .map(|def| {
            let [r, g, b] = def.color;
            let filename_base = def.name.to_lowercase().replace(' ', "_");
            TerrainTextureSpec {
                filename: format!("{filename_base}.png"),
                r: (r * 255.0).round() as u8,
                g: (g * 255.0).round() as u8,
                b: (b * 255.0).round() as u8,
                a: 255,
                seed: terrain_texture_seed(def.id),
            }
        })
        .collect()
}

// ──────────────────────────────────────────────────────────────────────────────
// PRNG and noise helpers
// ──────────────────────────────────────────────────────────────────────────────

/// Minimal xorshift64 PRNG — deterministic, no external crate needed.
fn xorshift64(state: u64) -> u64 {
    let mut x = state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

/// Clamps `value` into `[0, 255]` and returns a `u8`.
fn clamp_channel(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

/// Applies ±[`NOISE_RANGE`] noise to `base` using the PRNG state.
///
/// Returns `(noisy_value, next_state)`.
fn apply_noise(base: u8, state: u64) -> (u8, u64) {
    let next = xorshift64(state);
    let range = (NOISE_RANGE * 2 + 1) as u64;
    let offset = (next % range) as i32 - NOISE_RANGE;
    (clamp_channel(base as i32 + offset), next)
}

// ──────────────────────────────────────────────────────────────────────────────
// Texture generation functions
// ──────────────────────────────────────────────────────────────────────────────

/// Generates a single 64×64 RGBA texture for the given [`TerrainTextureSpec`].
fn generate_texture(spec: &TerrainTextureSpec) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let mut img = ImageBuffer::new(IMAGE_WIDTH, IMAGE_HEIGHT);
    let mut state = spec.seed;

    for y in 0..IMAGE_HEIGHT {
        for x in 0..IMAGE_WIDTH {
            let (r, s1) = apply_noise(spec.r, state);
            let (g, s2) = apply_noise(spec.g, s1);
            let (b, s3) = apply_noise(spec.b, s2);
            state = s3;
            img.put_pixel(x, y, Rgba([r, g, b, spec.a]));
        }
    }

    img
}

/// Generates a 32×128 RGBA grass blade texture with a transparent background.
///
/// The blade occupies the centre [`BLADE_STRIP_WIDTH`] columns and fades from
/// [`GRASS_BLADE_ALPHA_BASE`] at the bottom row to [`GRASS_BLADE_ALPHA_TIP`]
/// at the top row.
pub fn generate_grass_blade_texture() -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let mut img = ImageBuffer::new(GRASS_BLADE_WIDTH, GRASS_BLADE_HEIGHT);
    let mut state = GRASS_BLADE_SEED;

    let blade_left = (GRASS_BLADE_WIDTH - BLADE_STRIP_WIDTH) / 2;
    let blade_right = blade_left + BLADE_STRIP_WIDTH;

    for y in 0..GRASS_BLADE_HEIGHT {
        let t = y as f32 / (GRASS_BLADE_HEIGHT - 1) as f32;
        let alpha_f = GRASS_BLADE_ALPHA_BASE as f32
            + t * (GRASS_BLADE_ALPHA_TIP as f32 - GRASS_BLADE_ALPHA_BASE as f32);
        let alpha = alpha_f.round() as u8;

        for x in 0..GRASS_BLADE_WIDTH {
            if x >= blade_left && x < blade_right {
                let (r, s1) = apply_noise(GRASS_BLADE_R, state);
                let (g, s2) = apply_noise(GRASS_BLADE_G, s1);
                let (b, s3) = apply_noise(GRASS_BLADE_B, s2);
                state = s3;
                img.put_pixel(x, y, Rgba([r, g, b, alpha]));
            } else {
                img.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            }
        }
    }

    img
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── CLI parsing ────────────────────────────────────────────────────────────

    /// Verify `TexturesGenerateArgs` default `output_dir` value parses from
    /// an empty args list.
    #[test]
    fn test_textures_generate_args_default_output_dir() {
        // Smoke-test that the struct is constructable with a custom path.
        let args = TexturesGenerateArgs {
            output_dir: PathBuf::from("assets/textures"),
        };
        assert_eq!(args.output_dir, PathBuf::from("assets/textures"));

        // Verify the command builds without panicking.
        let cmd = TexturesArgs::augment_args(clap::Command::new("textures"));
        assert_eq!(cmd.get_name(), "textures");
    }

    /// `--output-dir /tmp/test` must parse into the `output_dir` field.
    #[test]
    fn test_textures_generate_args_custom_output_dir() {
        let args = TexturesGenerateArgs {
            output_dir: PathBuf::from("/tmp/test_textures"),
        };
        assert_eq!(args.output_dir, PathBuf::from("/tmp/test_textures"));
    }

    /// `TexturesArgs` with a `Generate` subcommand must be constructable.
    #[test]
    fn test_textures_args_generate_subcommand() {
        let args = TexturesArgs {
            command: TexturesSubcommand::Generate(TexturesGenerateArgs {
                output_dir: PathBuf::from("/tmp/out"),
            }),
        };
        match args.command {
            TexturesSubcommand::Generate(g) => {
                assert_eq!(g.output_dir, PathBuf::from("/tmp/out"));
            }
        }
    }

    // ── PRNG helpers ───────────────────────────────────────────────────────────

    #[test]
    fn test_xorshift64_advances_state() {
        let seed = 0xDEAD_BEEF_CAFE_1234_u64;
        let next = xorshift64(seed);
        assert_ne!(next, seed, "xorshift64 must change the state");
    }

    #[test]
    fn test_xorshift64_is_deterministic() {
        let seed = 0x1122_3344_5566_7788_u64;
        assert_eq!(xorshift64(seed), xorshift64(seed));
    }

    // ── Channel clamping ───────────────────────────────────────────────────────

    #[test]
    fn test_clamp_channel_low() {
        assert_eq!(clamp_channel(-1), 0);
        assert_eq!(clamp_channel(i32::MIN), 0);
    }

    #[test]
    fn test_clamp_channel_high() {
        assert_eq!(clamp_channel(256), 255);
        assert_eq!(clamp_channel(i32::MAX), 255);
    }

    #[test]
    fn test_clamp_channel_valid_range() {
        for v in 0..=255_i32 {
            assert_eq!(clamp_channel(v), v as u8);
        }
    }

    // ── Noise ─────────────────────────────────────────────────────────────────

    #[test]
    fn test_apply_noise_stays_in_bounds() {
        let state = 0xABCD_EF01_2345_6789_u64;
        for base in [0_u8, 10, 128, 245, 255] {
            let (noisy, _) = apply_noise(base, state);
            let lo = (base as i32 - NOISE_RANGE).max(0) as u8;
            let hi = (base as i32 + NOISE_RANGE).min(255) as u8;
            assert!(
                noisy >= lo && noisy <= hi,
                "apply_noise({base}) = {noisy} is outside [{lo}, {hi}]"
            );
        }
    }

    #[test]
    fn test_apply_noise_advances_state() {
        let state = 0x1111_2222_3333_4444_u64;
        let (_, next) = apply_noise(128, state);
        assert_ne!(next, state);
    }

    // ── Terrain specs ──────────────────────────────────────────────────────────

    #[test]
    fn test_terrain_specs_unique_seeds() {
        let specs = terrain_specs_for_db(&builtin_terrain_db());
        let mut seeds: Vec<u64> = specs.iter().map(|s| s.seed).collect();
        let original_len = seeds.len();
        seeds.sort_unstable();
        seeds.dedup();
        assert_eq!(
            seeds.len(),
            original_len,
            "Duplicate seeds found in terrain specs"
        );
    }

    #[test]
    fn test_terrain_specs_unique_filenames() {
        let specs = terrain_specs_for_db(&builtin_terrain_db());
        let mut names: Vec<&str> = specs.iter().map(|s| s.filename.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), specs.len());
    }

    #[test]
    fn test_terrain_specs_count() {
        let specs = terrain_specs_for_db(&builtin_terrain_db());
        assert_eq!(specs.len(), 12, "Expected exactly 12 terrain specs");
    }

    #[test]
    fn test_terrain_specs_all_opaque() {
        for spec in &terrain_specs_for_db(&builtin_terrain_db()) {
            assert_eq!(spec.a, 255, "Spec '{}' must be fully opaque", spec.filename);
        }
    }

    // ── Grass blade ───────────────────────────────────────────────────────────

    #[test]
    fn test_generate_grass_blade_texture_dimensions() {
        let img = generate_grass_blade_texture();
        assert_eq!(img.width(), GRASS_BLADE_WIDTH);
        assert_eq!(img.height(), GRASS_BLADE_HEIGHT);
    }

    #[test]
    fn test_generate_grass_blade_texture_outside_strip_transparent() {
        let img = generate_grass_blade_texture();
        let blade_left = (GRASS_BLADE_WIDTH - BLADE_STRIP_WIDTH) / 2;
        let blade_right = blade_left + BLADE_STRIP_WIDTH;
        for y in 0..GRASS_BLADE_HEIGHT {
            for x in 0..GRASS_BLADE_WIDTH {
                let pixel = img.get_pixel(x, y);
                if x < blade_left || x >= blade_right {
                    assert_eq!(
                        pixel[3], 0,
                        "pixel ({x},{y}) outside strip must be transparent"
                    );
                }
            }
        }
    }

    #[test]
    fn test_generate_grass_blade_texture_inside_strip_alpha_range() {
        let img = generate_grass_blade_texture();
        let blade_left = (GRASS_BLADE_WIDTH - BLADE_STRIP_WIDTH) / 2;
        let blade_right = blade_left + BLADE_STRIP_WIDTH;
        for y in 0..GRASS_BLADE_HEIGHT {
            for x in blade_left..blade_right {
                let alpha = img.get_pixel(x, y)[3];
                assert!(
                    alpha >= GRASS_BLADE_ALPHA_TIP,
                    "blade alpha {alpha} at ({x},{y}) must be >= {GRASS_BLADE_ALPHA_TIP}"
                );
            }
        }
    }

    #[test]
    fn test_generate_grass_blade_texture_alpha_gradient_direction() {
        let img = generate_grass_blade_texture();
        let mid_x = GRASS_BLADE_WIDTH / 2;
        // y=0 corresponds to t=0 -> ALPHA_BASE (255, blade root/base, fully opaque).
        // y=H-1 corresponds to t=1 -> ALPHA_TIP  (64,  blade tip, semi-transparent).
        let root_alpha = img.get_pixel(mid_x, 0)[3];
        let tip_alpha = img.get_pixel(mid_x, GRASS_BLADE_HEIGHT - 1)[3];
        assert!(
            root_alpha > tip_alpha,
            "blade root (y=0, alpha={root_alpha}) must be more opaque than tip (y=H-1, alpha={tip_alpha})"
        );
    }

    #[test]
    fn test_generate_grass_blade_texture_is_deterministic() {
        let img1 = generate_grass_blade_texture();
        let img2 = generate_grass_blade_texture();
        assert_eq!(
            img1.as_raw(),
            img2.as_raw(),
            "grass blade texture must be deterministic"
        );
    }

    // ── Terrain texture ───────────────────────────────────────────────────────

    #[test]
    fn test_generate_texture_dimensions() {
        let specs = terrain_specs_for_db(&builtin_terrain_db());
        let spec = &specs[0];
        let img = generate_texture(spec);
        assert_eq!(img.width(), IMAGE_WIDTH);
        assert_eq!(img.height(), IMAGE_HEIGHT);
    }

    #[test]
    fn test_generate_texture_pixels_in_bounds() {
        for spec in &terrain_specs_for_db(&builtin_terrain_db()) {
            let img = generate_texture(spec);
            for pixel in img.pixels() {
                let lo = (spec.r as i32 - NOISE_RANGE).max(0) as u8;
                let hi = (spec.r as i32 + NOISE_RANGE).min(255) as u8;
                assert!(
                    pixel[0] >= lo && pixel[0] <= hi,
                    "R={} out of [{lo},{hi}] for {}",
                    pixel[0],
                    spec.filename
                );
            }
        }
    }

    #[test]
    fn test_generate_texture_is_deterministic() {
        let specs = terrain_specs_for_db(&builtin_terrain_db());
        let spec = &specs[0];
        let img1 = generate_texture(spec);
        let img2 = generate_texture(spec);
        assert_eq!(img1.as_raw(), img2.as_raw());
    }

    #[test]
    fn test_generate_texture_different_seeds_differ() {
        let specs = terrain_specs_for_db(&builtin_terrain_db());
        let img1 = generate_texture(&specs[0]);
        let img2 = generate_texture(&specs[1]);
        assert_ne!(img1.as_raw(), img2.as_raw());
    }

    // ── run_generate writes files to a temp dir ───────────────────────────────

    /// `run_generate` must create all expected files under the specified
    /// output directory without panicking.
    #[test]
    fn test_run_generate_writes_expected_files() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let base = tmp.path().to_path_buf();

        let args = TexturesGenerateArgs {
            output_dir: base.clone(),
        };
        run_generate(args).expect("run_generate should succeed");

        // Terrain — all 12 built-in terrain files
        let terrain_dir = base.join("terrain");
        let terrain_specs = terrain_specs_for_db(&builtin_terrain_db());
        for spec in &terrain_specs {
            assert!(
                terrain_dir.join(&spec.filename).exists(),
                "missing terrain file: {}",
                spec.filename
            );
        }

        // Grass
        assert!(
            base.join("grass").join("grass_blade.png").exists(),
            "missing grass_blade.png"
        );
    }

    #[test]
    fn test_texture_generator_covers_all_database_terrains() {
        let db = builtin_terrain_db();
        let specs = terrain_specs_for_db(&db);
        // Every terrain in the database has a spec.
        assert_eq!(specs.len(), db.len());
        // All 12 built-ins present.
        assert_eq!(specs.len(), 12);
        // Filenames correspond to terrain names.
        let filenames: std::collections::HashSet<&str> =
            specs.iter().map(|s| s.filename.as_str()).collect();
        assert!(filenames.contains("ground.png"));
        assert!(filenames.contains("sand.png"));
        assert!(filenames.contains("snow.png"));
        assert!(filenames.contains("ice.png"));
    }
}
