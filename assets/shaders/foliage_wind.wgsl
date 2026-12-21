// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//
// UUID: 9a47d3e2-51c8-4b09-8e14-2c6f93a8b520
//
// Foliage wind material shader for
// `ExtendedMaterial<StandardMaterial, FoliageWindExtension>`.
//
// The vertex stage:
//   1. Applies standard local-to-world mesh transform.
//   2. Displaces vertices along XZ with a low-frequency trunk sway driven by
//      UV1.x (bend coefficient: 0 at trunk root, 1 at outermost leaf cluster).
//   3. Adds high-frequency per-leaf flutter scaled by UV1.y (phase seed).
//   4. Tilts the world normal in the sway direction so the canopy appears
//      physically responsive to the wind.
//   5. Forwards UV0, UV1, and optional vertex colour to the fragment stage.
//
// The prepass vertex stage uses the same entry point compiled with Bevy's
// PREPASS_PIPELINE define, forwarding only the displaced clip position and
// UVs for accurate depth / shadow maps.
//
// The fragment stage:
//   1. Computes Lambert diffuse + scene ambient from mesh_view_bindings lights.
//   2. Adds a warm backlit translucency wrap: sun_translucency * UV1.y *
//      max(dot(sun_dir, -N), 0).
//   3. Multiplies by the canopy_tint RGBA.
//   4. Applies camera exposure.
//
// UV channel conventions:
//   UV0 (uv)   – atlas texture coordinates for the foliage card sprite.
//   UV1 (uv_b) – per-vertex wind coefficients:
//                  .x = trunk-bend coefficient (0 = root, 1 = leaf-cluster tip)
//                  .y = per-leaf flutter phase seed (spatial/temporal offset)
//
// Bind groups:
//   @group(0) – Bevy view uniforms (camera, lights, globals)
//   @group(1) – Mesh-view binding array (environment maps, light probes)
//   @group(2) – Material uniforms: StandardMaterial occupies bindings 0–99;
//               FoliageWindExtension adds the uniform at binding 100.
//   @group(3) – Mesh per-instance uniforms (world_from_local, etc.)

#import antares::wind_common::{WindFieldUniform, compute_foliage_sway, sample_flutter}

#import bevy_pbr::{
    mesh_functions,
    forward_io::{Vertex, VertexOutput},
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{view, lights},
}

// ── Extension uniform ─────────────────────────────────────────────────────────
// StandardMaterial occupies @group(2) bindings 0-99; extension bindings start
// at 100 per Bevy's ExtendedMaterial convention.

/// Per-material foliage wind and tinting parameters.
///
/// Layout (64 bytes, matches `FoliageWindUniform` in `foliage_material.rs`):
///   offset  0..32 : wind            WindFieldUniform  (32 bytes)
///   offset 32..48 : foliage_params  vec4<f32>         (16 bytes)
///       .x = trunk_sway_scale   (CPU default 0.08)
///       .y = leaf_flutter_scale (CPU default 0.12)
///       .z = sun_translucency   (CPU default 0.35)
///       .w = crown_ao_strength  (CPU default 0.65; reserved for future AO)
///   offset 48..64 : canopy_tint     vec4<f32>         (16 bytes RGBA)
///   total                                              64 bytes
struct FoliageWindUniform {
    /// Shared wind parameters (direction, strength, frequency, etc.).
    wind: WindFieldUniform,
    /// Per-species foliage shading scalars packed into a vec4.
    foliage_params: vec4<f32>,
    /// Linear RGBA colour multiplied into the final fragment output.
    canopy_tint: vec4<f32>,
}

@group(2) @binding(100) var<uniform> foliage_wind: FoliageWindUniform;

// ── Vertex entry point ────────────────────────────────────────────────────────

/// Displaces foliage vertices with trunk sway and per-leaf flutter, then
/// forwards world position, tilted world normal, and UV channels.
@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;

    // 1. Standard local-to-world transform.
    let world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);
    var world_pos = mesh_functions::mesh_position_local_to_world(
        world_from_local,
        vec4<f32>(vertex_no_morph.position, 1.0),
    );

    // 2. UV channel 1 carries per-vertex wind coefficients.
    //    UV1.x = trunk-bend envelope (0 at root, 1 at outermost leaf cluster).
    //    UV1.y = per-leaf flutter phase seed for staggered animation.
#ifdef VERTEX_UVS_B
    let uv1 = vertex_no_morph.uv_b;
#else
    let uv1 = vec2<f32>(0.0, 0.0);
#endif

    let world_xz           = world_pos.xz;
    let trunk_sway_scale   = foliage_wind.foliage_params.x;
    let leaf_flutter_scale = foliage_wind.foliage_params.y;

    // 3a. Trunk sway: low-frequency arc along the wind direction.
    //     `compute_foliage_sway` returns an XZ displacement scaled by UV1.x so
    //     vertices near the trunk root are anchored while leaf-cluster tips sway.
    let sway_xz = compute_foliage_sway(world_xz, uv1.x, foliage_wind.wind)
        * trunk_sway_scale;

    // 3b. Per-leaf flutter: high-frequency noise offset.
    //     UV1.y is used as a per-vertex phase seed so adjacent leaves do not
    //     oscillate in perfect lockstep.
    let flutter = sample_flutter(
        world_xz,
        uv1.y,
        foliage_wind.wind.elapsed_time,
        foliage_wind.wind,
    ) * leaf_flutter_scale;
    let flutter_xz = foliage_wind.wind.direction * flutter;

    // Apply total XZ displacement.
    world_pos.x += sway_xz.x + flutter_xz.x;
    world_pos.z += sway_xz.y + flutter_xz.y;

    out.world_position = world_pos;
    out.position       = position_world_to_clip(world_pos.xyz);

    // 4. World normal, tilted in the sway direction by a small amount
    //    proportional to the sway magnitude.  This makes the canopy look
    //    physically responsive without changing silhouettes noticeably.
    var world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex_no_morph.normal,
        vertex_no_morph.instance_index,
    );
    let sway_len = length(sway_xz);
    world_normal = normalize(
        world_normal + vec3<f32>(sway_xz.x, 0.0, sway_xz.y) * sway_len * 0.5,
    );
    out.world_normal = world_normal;

    // 5. Forward UV channels and optional vertex colour.
#ifdef VERTEX_UVS_A
    out.uv = vertex_no_morph.uv;
#endif
#ifdef VERTEX_UVS_B
    out.uv_b = uv1;
#endif
#ifdef VERTEX_COLORS
    out.color = vertex_no_morph.color;
#endif

    return out;
}

// ── Fragment entry point ──────────────────────────────────────────────────────

/// Shades foliage with Lambert diffuse, scene ambient, and a warm backlit
/// translucency wrap, then multiplies by the per-material canopy tint.
@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // No double-sided normal flip — foliage cards face outward by convention.
    let N = normalize(in.world_normal);

    // UV1.y acts as a per-vertex leaf weight (0 = stem, 1 = leaf tip).
    // It modulates the backlit wrap so only exposed leaf-tip geometry glows.
#ifdef VERTEX_UVS_B
    let uv1 = in.uv_b;
#else
    let uv1 = vec2<f32>(0.0, 0.0);
#endif

    let sun_translucency = foliage_wind.foliage_params.z;

    // Lambert diffuse + scene ambient from the view/lights bind group (@group 0).
    // Avoids importing bevy_pbr::pbr_functions / pbr_bindings to prevent any
    // binding-slot conflict with the extension uniform at @group(2) @binding(100).
    var irradiance = lights.ambient_color.rgb;
    var sun_dir    = vec3<f32>(0.0, 1.0, 0.0);  // fallback when no directional lights
    for (var i = 0u; i < lights.n_directional_lights; i++) {
        let light   = lights.directional_lights[i];
        let n_dot_l = max(dot(N, light.direction_to_light), 0.0);
        irradiance += light.color.rgb * n_dot_l;
        // Capture the primary (index-0) sun direction for the backlit wrap.
        if i == 0u {
            sun_dir = light.direction_to_light;
        }
    }

    // Warm backlit translucency wrap.
    //   sun_translucency – controls how much light passes through leaf tissue.
    //   uv1.y            – per-vertex leaf weight; 0 on stems, 1 on leaf tips.
    //   dot(sun_dir, -N) – positive when the fragment faces away from the sun.
    let back_wrap = sun_translucency * uv1.y * max(dot(sun_dir, -N), 0.0);
    irradiance += back_wrap;

    // Canopy tint and camera exposure.
    let rgb = foliage_wind.canopy_tint.rgb * irradiance * view.exposure;
    return vec4<f32>(rgb, foliage_wind.canopy_tint.a);
}
