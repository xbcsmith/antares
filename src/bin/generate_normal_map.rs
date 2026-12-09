// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! CLI utility for generating tangent-space normal and roughness maps.
//!
//! Supports two operating modes:
//! - Single-file mode: `--input <PATH> --output <PATH>` converts one diffuse
//!   texture into an `RGBA8` normal+roughness PNG.
//! - Batch terrain directory mode: `--terrain-dir <DIR>` processes every
//!   top-level `.png` file whose stem does not end with `_n`, resizing to
//!   `512x512` (or `--size`) and writing `<DIR>/<stem>_n.png`.

// Error-handling regression gate (Phase 4): forbid new panicking `unwrap`/
// `expect` and ignored `#[must_use]` results in non-test code. Test code is
// exempt.
#![warn(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::let_underscore_must_use
)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::let_underscore_must_use
    )
)]

use antares::game::systems::terrain_splat_material::TERRAIN_ATLAS_RESOLUTION;
use antares::sdk::normal_map::{
    default_terrain_roughness_for_stem, generate_normal_roughness_map, NormalMapConfig,
    NormalMapError, DEFAULT_NORMAL_MAP_STRENGTH, DEFAULT_TERRAIN_ROUGHNESS,
};
use clap::Parser;
use image::imageops::FilterType;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors that can occur while parsing options or generating normal maps.
#[derive(Error, Debug)]
pub enum CliError {
    /// An I/O error occurred (for example, reading directories or creating folders).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The `image` crate failed to open, decode, or encode an image file.
    #[error("Image error: {0}")]
    Image(#[from] image::ImageError),

    /// Normal-map generation failed (for example, invalid strength).
    #[error("Normal-map generation error: {0}")]
    NormalMap(#[from] NormalMapError),

    /// Command-line arguments were missing, invalid, or mutually incompatible.
    #[error("Invalid arguments: {0}")]
    InvalidArgs(String),
}

/// Command-line options for `generate-normal-map`.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "generate-normal-map",
    about = "Generate tangent-space normal + roughness RGBA8 textures from diffuse images"
)]
pub struct Cli {
    /// Source diffuse image path for single-file mode (must be paired with --output).
    #[arg(long)]
    pub input: Option<PathBuf>,

    /// Destination normal+roughness PNG path for single-file mode (must be paired with --input).
    #[arg(long)]
    pub output: Option<PathBuf>,

    /// Directory of terrain diffuse PNG textures to batch-convert into `<stem>_n.png`.
    #[arg(long)]
    pub terrain_dir: Option<PathBuf>,

    /// Sobel gradient strength multiplier (must be finite and >= 0.0).
    #[arg(long, default_value_t = DEFAULT_NORMAL_MAP_STRENGTH)]
    pub strength: f32,

    /// Optional base perceptual roughness override in `[0.04, 1.0]`.
    ///
    /// Defaults to `0.85` in single-file mode or the built-in terrain roughness
    /// per file stem in `--terrain-dir` mode.
    #[arg(long)]
    pub roughness: Option<f32>,

    /// Optional square output resolution in pixels. Defaults to `512` in
    /// `--terrain-dir` mode and preserves source dimensions in single-file mode.
    #[arg(long)]
    pub size: Option<u32>,

    /// Clamp edge samples instead of wrapping seamlessly across texture borders.
    #[arg(long, default_value_t = false)]
    pub clamp_edges: bool,
}

/// Processes a single source image and saves the generated `RGBA8`
/// normal+roughness map to `output`.
fn process_single_file(
    input: &Path,
    output: &Path,
    target_size: Option<u32>,
    base_roughness: f32,
    config: NormalMapConfig,
) -> Result<(), CliError> {
    let mut rgba = image::open(input)?.to_rgba8();
    if let Some(size) = target_size.filter(|&s| rgba.width() != s || rgba.height() != s) {
        rgba = image::imageops::resize(&rgba, size, size, FilterType::Lanczos3);
    }

    let normal_map = generate_normal_roughness_map(&rgba, base_roughness, config)?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    normal_map.save(output)?;
    println!(
        "Generated: {} ({}x{}, roughness={:.2})",
        output.display(),
        normal_map.width(),
        normal_map.height(),
        base_roughness
    );
    Ok(())
}

/// Executes the CLI workflow and returns all generated output paths in
/// deterministic order.
///
/// # Errors
///
/// Returns [`CliError::InvalidArgs`] for invalid flag combinations, or propagates
/// I/O, image decoding/encoding, and [`NormalMapError`] failures.
pub fn run(cli: &Cli) -> Result<Vec<PathBuf>, CliError> {
    if cli.size == Some(0) {
        return Err(CliError::InvalidArgs(
            "--size must be greater than 0".to_string(),
        ));
    }

    if cli.roughness.is_some_and(|r| !r.is_finite()) {
        return Err(CliError::InvalidArgs(
            "--roughness must be a finite number".to_string(),
        ));
    }

    let config = NormalMapConfig {
        strength: cli.strength,
        wrap_edges: !cli.clamp_edges,
        roughness_from_variance: true,
    };

    if let Some(dir) = &cli.terrain_dir {
        if cli.input.is_some() || cli.output.is_some() {
            return Err(CliError::InvalidArgs(
                "cannot combine --terrain-dir with --input or --output".to_string(),
            ));
        }

        let target_size = cli.size.unwrap_or(TERRAIN_ATLAS_RESOLUTION);
        let mut sources: Vec<(PathBuf, String)> = Vec::new();

        for entry_res in std::fs::read_dir(dir)? {
            let entry = entry_res?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }

            let is_png = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
            if !is_png {
                continue;
            }

            let Some(stem) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if stem.to_ascii_lowercase().ends_with("_n") {
                continue;
            }

            sources.push((path, stem));
        }

        sources.sort_by(|a, b| a.0.cmp(&b.0));

        let mut outputs = Vec::with_capacity(sources.len());
        for (source_path, stem) in sources {
            let base_roughness = cli
                .roughness
                .unwrap_or_else(|| default_terrain_roughness_for_stem(&stem));
            let output_path = dir.join(format!("{stem}_n.png"));
            process_single_file(
                &source_path,
                &output_path,
                Some(target_size),
                base_roughness,
                config,
            )?;
            outputs.push(output_path);
        }

        Ok(outputs)
    } else if let (Some(input), Some(output)) = (&cli.input, &cli.output) {
        let base_roughness = cli.roughness.unwrap_or(DEFAULT_TERRAIN_ROUGHNESS);
        process_single_file(input, output, cli.size, base_roughness, config)?;
        Ok(vec![output.clone()])
    } else {
        Err(CliError::InvalidArgs(
            "specify either --terrain-dir <DIR> or both --input <PATH> and --output <PATH>"
                .to_string(),
        ))
    }
}

fn main() -> Result<(), CliError> {
    let cli = Cli::parse();
    let _outputs = run(&cli)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ColorType, Rgba, RgbaImage};
    use tempfile::TempDir;

    #[test]
    fn test_cli_parses_single_file_arguments() {
        let cli = Cli::try_parse_from([
            "generate-normal-map",
            "--input",
            "in.png",
            "--output",
            "out_n.png",
            "--strength",
            "3.2",
            "--roughness",
            "0.4",
            "--size",
            "256",
            "--clamp-edges",
        ])
        .expect("single-file CLI arguments should parse");

        assert_eq!(cli.input, Some(PathBuf::from("in.png")));
        assert_eq!(cli.output, Some(PathBuf::from("out_n.png")));
        assert!(cli.terrain_dir.is_none());
        assert!((cli.strength - 3.2).abs() < 1e-6);
        assert_eq!(cli.roughness, Some(0.4));
        assert_eq!(cli.size, Some(256));
        assert!(cli.clamp_edges);
    }

    #[test]
    fn test_cli_parses_terrain_dir_arguments() {
        let cli = Cli::try_parse_from([
            "generate-normal-map",
            "--terrain-dir",
            "assets/textures/terrain",
        ])
        .expect("terrain-dir CLI arguments should parse");

        assert_eq!(
            cli.terrain_dir,
            Some(PathBuf::from("assets/textures/terrain"))
        );
        assert!(cli.input.is_none());
        assert!(cli.output.is_none());
        assert!((cli.strength - DEFAULT_NORMAL_MAP_STRENGTH).abs() < 1e-6);
        assert!(cli.roughness.is_none());
        assert!(cli.size.is_none());
        assert!(!cli.clamp_edges);
    }

    #[test]
    fn test_run_rejects_missing_or_conflicting_arguments() {
        let empty_cli = Cli {
            input: None,
            output: None,
            terrain_dir: None,
            strength: DEFAULT_NORMAL_MAP_STRENGTH,
            roughness: None,
            size: None,
            clamp_edges: false,
        };
        assert!(matches!(run(&empty_cli), Err(CliError::InvalidArgs(_))));

        let conflicting_cli = Cli {
            input: Some(PathBuf::from("a.png")),
            output: Some(PathBuf::from("b.png")),
            terrain_dir: Some(PathBuf::from("dir")),
            strength: DEFAULT_NORMAL_MAP_STRENGTH,
            roughness: None,
            size: None,
            clamp_edges: false,
        };
        assert!(matches!(
            run(&conflicting_cli),
            Err(CliError::InvalidArgs(_))
        ));

        let zero_size_cli = Cli {
            input: Some(PathBuf::from("a.png")),
            output: Some(PathBuf::from("b.png")),
            terrain_dir: None,
            strength: DEFAULT_NORMAL_MAP_STRENGTH,
            roughness: None,
            size: Some(0),
            clamp_edges: false,
        };
        assert!(matches!(run(&zero_size_cli), Err(CliError::InvalidArgs(_))));
    }

    #[test]
    fn test_run_single_file_mode_preserves_dimensions_and_creates_parents() {
        let temp = TempDir::new().expect("temp dir should be created");
        let input_path = temp.path().join("diffuse.png");
        let output_path = temp.path().join("nested").join("diffuse_n.png");

        let img = RgbaImage::from_pixel(32, 48, Rgba([120, 140, 160, 255]));
        img.save(&input_path).expect("source PNG should save");

        let cli = Cli {
            input: Some(input_path),
            output: Some(output_path.clone()),
            terrain_dir: None,
            strength: DEFAULT_NORMAL_MAP_STRENGTH,
            roughness: Some(0.6),
            size: None,
            clamp_edges: false,
        };

        let generated = run(&cli).expect("single-file run should succeed");
        assert_eq!(generated, vec![output_path.clone()]);

        let decoded = image::open(&output_path).expect("output PNG should decode");
        assert_eq!(decoded.color(), ColorType::Rgba8);
        assert_eq!(decoded.width(), 32);
        assert_eq!(decoded.height(), 48);
    }

    #[test]
    fn test_run_terrain_dir_batch_skips_normal_and_non_png_and_outputs_512_rgba8() {
        let temp = TempDir::new().expect("temp dir should be created");
        let dir = temp.path();

        // Diffuse PNGs at non-512 dimensions to verify Lanczos3 resizing to 512x512.
        RgbaImage::from_pixel(64, 64, Rgba([80, 140, 60, 255]))
            .save(dir.join("grass.png"))
            .expect("grass.png should save");
        RgbaImage::from_pixel(32, 32, Rgba([40, 90, 180, 255]))
            .save(dir.join("water.png"))
            .expect("water.png should save");

        // Pre-existing normal map should be skipped (must not produce grass_n_n.png).
        RgbaImage::from_pixel(16, 16, Rgba([128, 128, 255, 200]))
            .save(dir.join("grass_n.png"))
            .expect("existing grass_n.png should save");

        // Non-PNG files and subdirectories should be ignored.
        std::fs::write(dir.join("readme.txt"), b"ignore me").expect("txt should write");
        std::fs::write(dir.join("preview.jpg"), b"not a png").expect("jpg should write");
        let subdir = dir.join("subdir");
        std::fs::create_dir_all(&subdir).expect("subdir should create");
        RgbaImage::from_pixel(16, 16, Rgba([100, 100, 100, 255]))
            .save(subdir.join("nested.png"))
            .expect("nested.png should save");

        let cli = Cli {
            input: None,
            output: None,
            terrain_dir: Some(dir.to_path_buf()),
            strength: DEFAULT_NORMAL_MAP_STRENGTH,
            roughness: None,
            size: None,
            clamp_edges: false,
        };

        let generated = run(&cli).expect("terrain-dir batch run should succeed");
        assert_eq!(
            generated,
            vec![dir.join("grass_n.png"), dir.join("water_n.png")]
        );
        assert!(!dir.join("grass_n_n.png").exists());
        assert!(!dir.join("readme_n.png").exists());
        assert!(!dir.join("preview_n.png").exists());
        assert!(!subdir.join("nested_n.png").exists());

        let grass_n = image::open(dir.join("grass_n.png")).expect("grass_n.png should decode");
        assert_eq!(grass_n.color(), ColorType::Rgba8);
        assert_eq!(grass_n.width(), TERRAIN_ATLAS_RESOLUTION);
        assert_eq!(grass_n.height(), TERRAIN_ATLAS_RESOLUTION);

        let water_n = image::open(dir.join("water_n.png")).expect("water_n.png should decode");
        assert_eq!(water_n.color(), ColorType::Rgba8);
        assert_eq!(water_n.width(), TERRAIN_ATLAS_RESOLUTION);
        assert_eq!(water_n.height(), TERRAIN_ATLAS_RESOLUTION);

        // Built-in terrain roughness: grass (0.90) > water (0.10).
        let grass_alpha = grass_n.to_rgba8().get_pixel(0, 0)[3];
        let water_alpha = water_n.to_rgba8().get_pixel(0, 0)[3];
        assert!(
            grass_alpha > water_alpha,
            "expected grass roughness alpha ({grass_alpha}) > water roughness alpha ({water_alpha})"
        );
    }
}
