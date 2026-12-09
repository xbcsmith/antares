// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Integration specification tests for committed terrain normal+roughness maps.

use antares::game::systems::terrain_splat_material::TERRAIN_ATLAS_RESOLUTION;
use image::ColorType;
use std::path::Path;

const COMMITTED_TERRAIN_STEMS: [&str; 12] = [
    "ground",
    "grass",
    "water",
    "lava",
    "swamp",
    "stone",
    "dirt",
    "forest_floor",
    "mountain",
    "sand",
    "ice",
    "snow",
];

#[test]
fn test_committed_terrain_normal_maps_exist_and_have_valid_dimensions() {
    let terrain_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/textures/terrain");

    for stem in COMMITTED_TERRAIN_STEMS {
        let path = terrain_dir.join(format!("{stem}_n.png"));
        assert!(
            path.is_file(),
            "Expected committed terrain normal map to exist at {}",
            path.display()
        );

        let img = image::open(&path).unwrap_or_else(|err| {
            panic!(
                "Failed to decode terrain normal map {}: {err}",
                path.display()
            )
        });

        assert_eq!(
            img.width(),
            TERRAIN_ATLAS_RESOLUTION,
            "Expected width {} for {}, got {}",
            TERRAIN_ATLAS_RESOLUTION,
            path.display(),
            img.width()
        );
        assert_eq!(
            img.height(),
            TERRAIN_ATLAS_RESOLUTION,
            "Expected height {} for {}, got {}",
            TERRAIN_ATLAS_RESOLUTION,
            path.display(),
            img.height()
        );
        assert_eq!(
            img.color(),
            ColorType::Rgba8,
            "Expected RGBA8 color format for {}, got {:?}",
            path.display(),
            img.color()
        );

        let rgba = img.to_rgba8();
        let pixel_count = f64::from(rgba.width()) * f64::from(rgba.height());
        let blue_sum: f64 = rgba.pixels().map(|pixel| f64::from(pixel[2])).sum();
        let mean_blue = blue_sum / pixel_count;

        assert!(
            mean_blue > 200.0,
            "Expected mean blue (+Z) channel > 200.0 for {}, got {:.2}",
            path.display(),
            mean_blue
        );
    }
}
