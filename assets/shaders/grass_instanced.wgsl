// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Instanced grass vertex and fragment shader.
//!
//! Vertex buffer 0 (step Vertex):  position, normal, UV, vertex color -- the
//! standard Bevy mesh attributes for a grass clump mesh.
//!
//! Vertex buffer 1 (step Instance): per-instance transform, wind phase, and
//! linear RGB tint. Each instance corresponds to one grass clump drawn at a
//! specific world location.
//!
//! Wind paths (identical to `grass.wgsl`):
//!   0 = None  -- static geometry
//!   1 = Sine  -- world-coherent sinusoidal sway
//!   2 = Perlin -- noise-texture-driven spatially-varying gusts
//!
//! Lighting: the fragment stage computes Lambert diffuse + ambient directly
//! from the view/lights bind-group (group 0), without importing
//! bevy_pbr::pbr_functions.  That import would transitively pull in
//! bevy_pbr::pbr_bindings which declares a material uniform at
//! @group(3) @binding(0) -- the same slot as the grass wind uniform, causing
//! a binding conflict that prevents shader compilation.
//!
//! Bind groups:
//!   @group(0) -- view (camera, globals, lights) -- SetMeshViewBindGroup
//!   @group(1) -- mesh-view binding array (environment maps) -- Bevy
//!   @group(2) -- mesh uniforms (per-object transform, identity for batches)
//!   @group(3) -- grass wind uniforms + noise texture (vertex stage only)

#import bevy_pbr::{
    forward_io::{Vertex, VertexOutput},
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{globals, view, lights},
}
#import antares::wind_common

// ── Lighting constants ────────────────────────────────────────────────────────

/// Blend factor pulling blade shading normals toward the clump up axis.
/// 0.0 = pure blade normal, 1.0 = ground normal.
const GRASS_NORMAL_UP_BLEND: f32 = 0.55;
/// Fallback base color used when the clump mesh carries no vertex colors.
const GRASS_FALLBACK_BASE_COLOR: vec4<f32> = vec4<f32>(0.08, 0.32, 0.04, 1.0);

// ── Per-instance vertex attributes ────────────────────────────────────────────
// Each attribute occupies a distinct @location that does not collide with the
// standard mesh attributes (0 = position, 1 = normal, 2 = uv, 5 = color).

struct GrassInstance {
    /// World-space position of this clump.
    @location(8)  i_position:  vec3<f32>,
    /// Wind phase offset for staggered animation across neighbouring clumps.
    @location(9)  i_phase:     f32,
    /// Ground-surface normal for this clump location (default: up).
    @location(10) i_normal:    vec3<f32>,
    /// Uniform scale applied to the clump mesh before placing it.
    @location(11) i_scale:     f32,
    /// Y-axis rotation applied to the clump mesh (radians).
    @location(12) i_rotation_y: f32,
    /// Linear RGB tint multiplied into the clump vertex colors.
    @location(13) i_tint:      vec3<f32>,
}

// ── Wind bind group ────────────────────────────────────────────────────────────
// @group(3): placed after Bevy's three standard groups (view, mesh-view-array,
// mesh-uniforms) that SpecializedMeshPipeline::specialize establishes.

struct GrassWindUniform {
    strength:     f32,
    frequency:    f32,
    direction:    vec2<f32>,
    wind_system:  u32,   // 0 = None, 1 = Sine, 2 = Perlin
    perlin_scale: f32,
    elapsed_time: f32,
    _pad:         f32,
}

@group(3) @binding(0) var<uniform> wind: GrassWindUniform;
@group(3) @binding(1) var wind_noise:   texture_2d<f32>;
@group(3) @binding(2) var wind_sampler: sampler;

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Rotate a vector around the Y axis by `angle` radians.
fn rotate_y(v: vec3<f32>, angle: f32) -> vec3<f32> {
    let s = sin(angle);
    let c = cos(angle);
    return vec3<f32>(v.x * c - v.z * s, v.y, v.x * s + v.z * c);
}

/// Rotate a local vector whose up axis is `+Y` onto the orthonormal basis
/// aligned with `surface_normal`.
fn align_to_normal(v: vec3<f32>, surface_normal: vec3<f32>) -> vec3<f32> {
    let up = normalize(surface_normal);
    let ref_axis = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(up.z) > 0.99);
    let tangent = normalize(cross(up, ref_axis));
    let bitangent = cross(tangent, up);
    return tangent * v.x + up * v.y + bitangent * v.z;
}

// ── Vertex entry point ────────────────────────────────────────────────────────

@vertex
fn vertex(vertex_no_morph: Vertex, instance: GrassInstance) -> VertexOutput {
    var out: VertexOutput;

    // Apply per-instance scale, Y-axis rotation, and surface-normal tilt
    // to the blade geometry. The clump mesh is in local space centred
    // at the origin; we scale, rotate, align onto `instance.i_normal`, then
    // place it at `instance.i_position` in world space.
    let local_scaled = vertex_no_morph.position * instance.i_scale;
    let local_rotated = rotate_y(local_scaled, instance.i_rotation_y);
    let local_aligned = align_to_normal(local_rotated, instance.i_normal);
    var world_pos = vec4<f32>(local_aligned + instance.i_position, 1.0);

    // Wind sway.
    // `vertex_no_morph.uv.y` is 0 at the blade base and 1 at the tip.
    // Squaring it anchors the base while the tip sways at full amplitude.
    var sway = 0.0f;
    if wind.wind_system == 1u {
        // Sine: world-coherent phase keeps adjacent blades aligned.
        let t = wind.elapsed_time * wind.frequency
            + world_pos.x * 0.17
            + world_pos.z * 0.13
            + instance.i_phase;
        sway = wind.strength * vertex_no_morph.uv.y * vertex_no_morph.uv.y * sin(t);
    } else if wind.wind_system == 2u {
        // Perlin: scroll a tiling noise texture through the world.
        // textureSampleLevel is required in the vertex stage (no implicit LOD).
        let scrolled_uv = world_pos.xz / wind.perlin_scale
            + wind.direction * wind.elapsed_time * wind.frequency;
        let noise = textureSampleLevel(wind_noise, wind_sampler, scrolled_uv, 0.0).r;
        sway = wind.strength * vertex_no_morph.uv.y * vertex_no_morph.uv.y
            * (noise * 2.0 - 1.0 + instance.i_phase * 0.3);
    }
    // wind.wind_system == 0  ->  sway = 0.0 (no displacement)

    world_pos.x += sway * wind.direction.x;
    world_pos.z += sway * wind.direction.y;

    // Recompute clip position from the (potentially displaced) world position.
    out.world_position = world_pos;
    out.position = position_world_to_clip(world_pos.xyz);

    // Rotate the vertex normal the same way as the position, then soften it
    // toward the clump's ground normal so thin blades shade like a canopy.
    let rotated_normal = rotate_y(vertex_no_morph.normal, instance.i_rotation_y);
    let blade_normal = align_to_normal(rotated_normal, instance.i_normal);
    out.world_normal = blade_normal;

#ifdef VERTEX_UVS_A
    out.uv = vertex_no_morph.uv;
#endif

#ifdef VERTEX_COLORS
    // Vertex colors are a dark-AO-to-bright-tip gradient; the per-batch tint
    // multiplied in here supplies the actual grass hue.
    out.color = vertex_no_morph.color * vec4<f32>(instance.i_tint, 1.0);
#endif

    return out;
}

// ── Fragment entry point ──────────────────────────────────────────────────────

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Retrieve the tinted base color from the vertex stage.
#ifdef VERTEX_COLORS
    var base_color = in.color.rgb;
#else
    var base_color = GRASS_FALLBACK_BASE_COLOR.rgb;
#endif

    // Blend normal toward world up so thin blades shade softly and stably.
    // Back-face culling is disabled via cull_mode: None on the material;
    // the back-face normal flip is no longer needed here.
    var n = normalize(in.world_normal);
    n = normalize(mix(n, vec3<f32>(0.0, 1.0, 0.0), GRASS_NORMAL_UP_BLEND));

    // Lambert diffuse + ambient from the view/lights binding (group 0).
    // This avoids importing bevy_pbr::pbr_functions which would pull in
    // bevy_pbr::pbr_bindings at @group(3) @binding(0), conflicting with the
    // grass wind uniform at the same slot.
    var irradiance = lights.ambient_color.rgb;
    for (var i = 0u; i < lights.n_directional_lights; i++) {
        let n_dot_l = max(dot(n, lights.directional_lights[i].direction_to_light), 0.0);
        irradiance += lights.directional_lights[i].color.rgb * n_dot_l;
    }

    // Apply camera exposure to match the scene's overall brightness scale.
    return vec4<f32>(base_color * irradiance * view.exposure, 1.0);
}
