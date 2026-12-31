// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//
// UUID: b719e4a2-82c6-4f31-a905-6d38f2c4e830
//
// Building weathering shader for
// `ExtendedMaterial<StandardMaterial, BuildingWeatheringExtension>`.
//
// The vertex stage passes standard mesh attributes through and forwards UV_1
// (height-above-ground, encoded by `push_box_beveled`) when the VERTEX_UVS_B
// shader def is present.
//
// The fragment stage:
//   1. Blends moss/dirt/sand weathering near ground level using wind_hash21
//      noise to break up uniform horizontal banding.
//   2. Accumulates snow/dust on upward-facing surfaces (world normal Y > 0.5).
//   3. Multiplies by vertex AO stored in ATTRIBUTE_COLOR.r.
//   4. Applies a multiplicative wall colour tint.
//   5. Lights the result with simple Lambert + fixed ambient.

#import antares::wind_common::{wind_hash21}

#import bevy_pbr::{
    mesh_functions,
    forward_io::{Vertex, VertexOutput},
    view_transformations::position_world_to_clip,
}

// ── Weathering uniform ────────────────────────────────────────────────────────
//
// Exactly 48 bytes; must match `BuildingWeatheringUniform` in
// `src/game/systems/building_weathering.rs`.
//
// Layout (WGSL default / 16-byte vec4 alignment):
//   offset  0: ground_weathering_color  vec4<f32>  (moss/dirt/sand linear RGBA)
//   offset 16: weather_params           vec4<f32>  (strength, height_m, snow, 0)
//   offset 32: wall_tint                vec4<f32>  (multiplicative RGBA tint)
//   total                                          48 bytes

struct BuildingWeatheringUniform {
    /// Linear RGBA moss/dirt/sand colour blended near ground level.
    ground_weathering_color: vec4<f32>,
    /// (weathering_strength, weathering_height_m, snow_coverage, _pad).
    weather_params: vec4<f32>,
    /// Multiplicative RGBA wall colour tint.
    wall_tint: vec4<f32>,
}

@group(2) @binding(100) var<uniform> weathering: BuildingWeatheringUniform;

// ── Vertex shader ─────────────────────────────────────────────────────────────
//
// Passes all standard mesh vertex attributes through.  UV_1 (height-
// above-ground) is forwarded via `uv_b` when the mesh provides it.

@vertex
fn vertex(in: Vertex) -> VertexOutput {
    var out: VertexOutput;

    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(
        world_from_local,
        vec4<f32>(in.position, 1.0),
    );
    out.position = position_world_to_clip(out.world_position.xyz);
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        in.normal,
        in.instance_index,
    );
    out.uv = in.uv;

#ifdef VERTEX_UVS_B
    out.uv_b = in.uv_b;
#endif

#ifdef VERTEX_COLORS
    out.color = in.color;
#endif

    return out;
}

// ── Fragment shader ───────────────────────────────────────────────────────────
//
// All weathering blending, AO, tinting, and lighting happen here.
// A fixed sun direction keeps the lighting lightweight; full deferred PBR
// integration is left to a later phase when the building mesh is wired into
// Bevy's deferred lighting path.

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Height above ground: UV_1.x when the mesh exposes the second UV channel;
    // UV_0.y as a stand-in otherwise (acceptable for the Phase-4 fragment-only
    // approach where push_box_beveled sets UV coordinates appropriately).
#ifdef VERTEX_UVS_B
    let height_above_ground = in.uv_b.x;
#else
    let height_above_ground = in.uv.y;
#endif

    // Start from a neutral stone-like base colour.
    var base_color = vec3<f32>(0.70, 0.68, 0.65);

    // ── 1. Ground weathering (moss / dirt / sand) ─────────────────────────────
    //
    // A smooth ramp from full weathering at y=0 to none at weathering_height_m.
    // wind_hash21 noise breaks the otherwise perfectly horizontal transition band.
    let weathering_height_m = weathering.weather_params.y;
    if height_above_ground < weathering_height_m {
        let weathering_factor = smoothstep(weathering_height_m, 0.0, height_above_ground)
            * weathering.weather_params.x;
        // Per-fragment spatial noise — different scale (3.5) from wind to avoid
        // visible repetition patterns on large flat facades.
        let noise_variation = 0.7 + 0.3 * wind_hash21(in.world_position.xz * 3.5);
        base_color = mix(
            base_color,
            weathering.ground_weathering_color.rgb,
            weathering_factor * noise_variation,
        );
    }

    // ── 2. Snow / dust on upward-facing surfaces ──────────────────────────────
    //
    // Surfaces with world-normal Y > 0.5 (≤ ~60° from horizontal) can carry snow.
    // A smoothstep fades the snow on from 0.5 up to 0.9 to soften the
    // transition between angled ledges and flat cap surfaces.
    if in.world_normal.y > 0.50 {
        let snow_coverage = weathering.weather_params.z;
        let snow_factor = snow_coverage * smoothstep(0.5, 0.9, in.world_normal.y);
        base_color = mix(base_color, vec3<f32>(0.92, 0.95, 0.98), snow_factor);
    }

    // ── 3. Vertex AO (stored in ATTRIBUTE_COLOR.r by push_box_beveled) ────────
    //
    // The procedural box mesh stores pre-baked ambient occlusion per vertex in
    // the red channel of ATTRIBUTE_COLOR so the crevice darkening persists even
    // when real-time AO is disabled.
#ifdef VERTEX_COLORS
    let ao = in.color.r;
#else
    let ao = 1.0;
#endif
    base_color = base_color * ao;

    // ── 4. Wall colour tint ───────────────────────────────────────────────────
    base_color = base_color * weathering.wall_tint.rgb;

    // ── 5. Simple Lambert + ambient ───────────────────────────────────────────
    //
    // A fixed sun-like direction (not the actual scene directional light) is used
    // to keep this shader self-contained and render-graph–agnostic.
    let sun_dir    = normalize(vec3<f32>(0.3, 1.0, 0.5));
    let diffuse    = max(dot(in.world_normal, sun_dir), 0.0);
    let ambient    = 0.25;
    let lit_color  = base_color * (ambient + (1.0 - ambient) * diffuse);

    return vec4<f32>(lit_color, 1.0);
}
