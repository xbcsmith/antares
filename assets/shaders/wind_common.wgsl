#define_import_path antares::wind_common

// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Shared wind utilities imported by grass, foliage, and future surface shaders.
//!
//! Import this module in a WGSL shader with:
//!
//!     #import antares::wind_common::{WindFieldUniform, compute_grass_sway, compute_foliage_sway}
//!
//! Bind group and binding slots are NOT declared here; each consumer shader
//! declares its own `@group / @binding` for the uniform.

// ── Uniform ──────────────────────────────────────────────────────────────────

/// Shared wind parameter uniform.  Exactly 32 bytes.
///
/// Layout (std140 / WGSL default):
///   offset  0: direction      vec2<f32>  (8 bytes)
///   offset  8: strength       f32        (4 bytes)
///   offset 12: frequency      f32        (4 bytes)
///   offset 16: gust_strength  f32        (4 bytes)
///   offset 20: turbulence     f32        (4 bytes)
///   offset 24: wind_system    u32        (4 bytes)
///   offset 28: elapsed_time   f32        (4 bytes)
///   ─────────────────────────────────────
///   total                                32 bytes
struct WindFieldUniform {
    /// Normalised XZ wind direction vector.
    direction: vec2<f32>,
    /// Sway amplitude in world units.
    strength: f32,
    /// Base oscillation frequency in cycles per second.
    frequency: f32,
    /// Additional gust amplitude layered on top of the base sway.
    gust_strength: f32,
    /// High-frequency turbulence amount (per-leaf flutter scale).
    turbulence: f32,
    /// Active wind algorithm:  0 = None, 1 = Sine, 2 = Perlin.
    wind_system: u32,
    /// Pause-safe elapsed time in seconds supplied by the CPU-side WindClock.
    /// Advances only during Exploration and Combat; freezes in menus/dialogue.
    elapsed_time: f32,
}

// ── Hash / noise helpers ──────────────────────────────────────────────────────

/// A fast 2D-to-1D hash returning a pseudo-random value in [0, 1).
///
/// Uses a classic dot-product + fract trick that is cheap on the GPU and
/// provides sufficient randomness for wind variation without a texture lookup.
///
/// # Arguments
/// * `p` - Input 2D position (any scale; world XZ works fine).
///
/// # Returns
/// A scalar in [0, 1) with apparent randomness.
fn wind_hash21(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

// ── Gust wave ─────────────────────────────────────────────────────────────────

/// Computes a gust amplitude at world position `pos` and time `t`.
///
/// Layering two cosine waves with slightly different spatial frequencies gives
/// a low-frequency "breathing" envelope that makes gusts feel organic rather
/// than perfectly periodic.  The hash per-cell value breaks up the spatial
/// regularity so adjacent blades do not all peak together.
///
/// # Arguments
/// * `pos`  - World XZ position of the receiver.
/// * `t`    - Pause-safe elapsed time in seconds (`WindFieldUniform.elapsed_time`).
/// * `wind` - Wind parameters.
///
/// # Returns
/// Signed gust amplitude in [−1, 1], scaled by `wind.gust_strength`.
fn sample_gust_wave(pos: vec2<f32>, t: f32, wind: WindFieldUniform) -> f32 {
    // Coarse spatial cell gives each region a unique phase offset.
    let cell = floor(pos * 0.05);
    let cell_hash = wind_hash21(cell) * 6.2832; // map to [0, 2π)

    // Two overlapping gust waves at slightly different frequencies.
    let wave_a = cos(t * wind.frequency * 0.7 + cell_hash);
    let wave_b = cos(t * wind.frequency * 1.3 + cell_hash * 1.618);

    // Average and scale by gust_strength.
    return wind.gust_strength * (wave_a + wave_b) * 0.5;
}

// ── Flutter ───────────────────────────────────────────────────────────────────

/// Computes a fast per-leaf flutter noise value.
///
/// Runs at a higher frequency than the gust wave to simulate small,
/// semi-random vibrations of individual leaves or blade tips.
///
/// # Arguments
/// * `pos`   - World XZ position of the receiver.
/// * `phase` - Per-instance phase offset (from vertex or instance data).
/// * `t`     - Pause-safe elapsed time in seconds.
/// * `wind`  - Wind parameters.
///
/// # Returns
/// Signed flutter value in [−1, 1], scaled by `wind.turbulence`.
fn sample_flutter(pos: vec2<f32>, phase: f32, t: f32, wind: WindFieldUniform) -> f32 {
    // High-frequency oscillation with per-instance phase prevents lockstep.
    let flutter_t = t * wind.frequency * 4.5 + phase * 6.2832;
    // Spatial hash breaks up the grid pattern.
    let spatial_hash = wind_hash21(pos * 0.3) * 3.14159;
    return wind.turbulence * sin(flutter_t + spatial_hash);
}

// ── Grass sway ────────────────────────────────────────────────────────────────

/// Computes XZ blade-tip displacement for a grass vertex.
///
/// The displacement scales with `uv_y * uv_y` so the blade base is anchored
/// (uv_y ≈ 0) while the tip sways at full amplitude (uv_y ≈ 1).
/// A gust wave and optional flutter are layered on top of the base sine sway.
///
/// # Arguments
/// * `world_xz` - World XZ position of the grass clump.
/// * `phase`    - Per-blade random phase offset in [0, 1).
/// * `uv_y`     - Blade-height UV coordinate (0 at base, 1 at tip).
/// * `wind`     - Wind parameters including `elapsed_time`.
///
/// # Returns
/// XZ world-space displacement `vec2<f32>` to add to the blade-tip position.
fn compute_grass_sway(
    world_xz: vec2<f32>,
    phase: f32,
    uv_y: f32,
    wind: WindFieldUniform,
) -> vec2<f32> {
    // No wind: skip all computation.
    if wind.wind_system == 0u {
        return vec2<f32>(0.0, 0.0);
    }

    let t = wind.elapsed_time;

    // World-coherent base phase: adjacent blades stay in sync along the wind
    // direction, while the per-blade phase breaks up perfect lockstep.
    let base_phase = t * wind.frequency
        + world_xz.x * 0.17
        + world_xz.y * 0.13   // y here is the Z world axis (vec2 XZ layout)
        + phase * 6.2832;

    let base_sway = wind.strength * sin(base_phase);

    // Layer gust and flutter on top.
    let gust    = sample_gust_wave(world_xz, t, wind);
    let flutter = sample_flutter(world_xz, phase, t, wind);

    let total_sway = (base_sway + gust + flutter) * uv_y * uv_y;

    return wind.direction * total_sway;
}

// ── Foliage / branch sway ─────────────────────────────────────────────────────

/// Computes XZ branch-tip displacement for a tree or large foliage vertex.
///
/// Tree branches sway much more slowly than grass and are dominated by a
/// low-frequency trunk bend rather than high-frequency flutter.  UV1.x stores
/// the per-vertex trunk bend coefficient (0 at the root, 1 at the outermost
/// leaf cluster) so the artist can sculpt the bend envelope directly in the
/// mesh UVs.
///
/// # Arguments
/// * `world_xz` - World XZ position of the tree's root (branch's world anchor).
/// * `uv1_x`    - Trunk-bend coefficient from UV channel 1 (0 = root, 1 = tip).
/// * `wind`     - Wind parameters including `elapsed_time`.
///
/// # Returns
/// XZ world-space displacement `vec2<f32>` to add to the branch vertex.
fn compute_foliage_sway(
    world_xz: vec2<f32>,
    uv1_x: f32,
    wind: WindFieldUniform,
) -> vec2<f32> {
    // No wind: skip all computation.
    if wind.wind_system == 0u {
        return vec2<f32>(0.0, 0.0);
    }

    let t = wind.elapsed_time;

    // Trees sway at ~20% of the base wind frequency for a slow, majestic bend.
    let trunk_phase = t * wind.frequency * 0.2
        + world_xz.x * 0.05
        + world_xz.y * 0.04;  // y here is the Z world axis (vec2 XZ layout)

    // Single sine wave for trunk bend; no flutter on branches.
    let trunk_sway = wind.strength * 1.5 * sin(trunk_phase);

    // uv1_x acts as the envelope: 0 at trunk base → no sway; 1 at leaf tips.
    return wind.direction * trunk_sway * uv1_x;
}
