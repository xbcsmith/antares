// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
}
#endif

struct TerrainSplatUniform {
    map_size: vec2<f32>,
    layer_count: u32,
    splatting_enabled: u32,
    triplanar_sharpness: f32,
    triplanar_slope_cos: f32,
    cliff_layer_index: u32,
    _pad_cliff: u32,
    uv_scales: array<vec4<f32>, 8>,
    roughness_values: array<vec4<f32>, 8>,
};

struct StochasticTexSample {
    albedo: vec4<f32>,
    normal_rough: vec4<f32>,
};

struct TerrainLayerSample {
    albedo: vec4<f32>,
    world_normal: vec3<f32>,
    roughness: f32,
};

@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> params: TerrainSplatUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101) var albedo_array: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102) var albedo_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103) var normal_array: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104) var normal_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105) var control_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106) var weight_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(107) var weight_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(108) var metadata_map: texture_2d<f32>;

fn layer_uv_scale(layer: u32) -> f32 {
    let clamped = min(layer, 31u);
    let vec_idx = clamped / 4u;
    let comp_idx = clamped % 4u;
    return params.uv_scales[vec_idx][comp_idx];
}

fn hash2(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(
        dot(p, vec2<f32>(127.1, 311.7)),
        dot(p, vec2<f32>(269.5, 183.3)),
    );
    return fract(sin(q) * 43758.5453);
}

fn unpack_tangent_normal(tex_n: vec4<f32>) -> vec3<f32> {
    return normalize(vec3<f32>(tex_n.xy * 2.0 - 1.0, max(tex_n.z * 2.0 - 1.0, 0.001)));
}

fn fallback_tangent(world_n: vec3<f32>) -> vec3<f32> {
    let ref_axis = select(
        vec3<f32>(0.0, 0.0, 1.0),
        vec3<f32>(1.0, 0.0, 0.0),
        abs(world_n.z) > 0.9,
    );
    return normalize(cross(world_n, ref_axis));
}

// Width of the smoothstep band (in `abs(world_n.y)`) below `triplanar_slope_cos`
// over which terrain fades from its splat layers to the cliff rock layer.
const CLIFF_BLEND_BAND: f32 = 0.12;

// Sign that never returns 0 (`sign(0.0) == 0.0` would zero the projected axis).
fn sign_nonzero(v: f32) -> f32 {
    return select(-1.0, 1.0, v >= 0.0);
}

// 0 on gentle slopes (abs(n.y) >= triplanar_slope_cos), ramping to 1 once the
// surface is `CLIFF_BLEND_BAND` steeper than the onset threshold.
fn compute_cliff_factor(world_n: vec3<f32>) -> f32 {
    return 1.0 - smoothstep(
        params.triplanar_slope_cos - CLIFF_BLEND_BAND,
        params.triplanar_slope_cos,
        abs(world_n.y),
    );
}

fn sample_stochastic_layer(
    uv: vec2<f32>,
    layer: u32,
    ddx_uv: vec2<f32>,
    ddy_uv: vec2<f32>,
) -> StochasticTexSample {
    let layer_i = i32(min(layer, max(params.layer_count, 1u) - 1u));

    let cell_a = floor(uv);
    let frac_a = fract(uv);
    let off_a = hash2(cell_a);

    let shifted = uv + vec2<f32>(0.5, 0.5);
    let cell_b = floor(shifted);
    let off_b = hash2(cell_b + vec2<f32>(17.3, 41.7));

    // Smooth radial blend factor between primary and half-shifted stochastic cells.
    let d_center = abs(frac_a - vec2<f32>(0.5, 0.5)) * 2.0;
    let edge = max(d_center.x, d_center.y);
    let blend = smoothstep(0.35, 0.95, edge);

    let uv_a = uv + off_a;
    let uv_b = uv + off_b;

    let albedo_a = textureSampleGrad(albedo_array, albedo_sampler, uv_a, layer_i, ddx_uv, ddy_uv);
    let albedo_b = textureSampleGrad(albedo_array, albedo_sampler, uv_b, layer_i, ddx_uv, ddy_uv);

    let normal_a = textureSampleGrad(normal_array, normal_sampler, uv_a, layer_i, ddx_uv, ddy_uv);
    let normal_b = textureSampleGrad(normal_array, normal_sampler, uv_b, layer_i, ddx_uv, ddy_uv);

    return StochasticTexSample(
        mix(albedo_a, albedo_b, blend),
        mix(normal_a, normal_b, blend),
    );
}

fn sample_layer_with_triplanar(
    world_pos: vec3<f32>,
    world_n: vec3<f32>,
    tangent_t: vec3<f32>,
    tangent_b: vec3<f32>,
    cliff_factor: f32,
    layer: u32,
    ddx_xz: vec2<f32>,
    ddy_xz: vec2<f32>,
    ddx_xy: vec2<f32>,
    ddy_xy: vec2<f32>,
    ddx_zy: vec2<f32>,
    ddy_zy: vec2<f32>,
) -> TerrainLayerSample {
    let scale = layer_uv_scale(layer);
    let planar = sample_stochastic_layer(
        world_pos.xz * scale,
        layer,
        ddx_xz * scale,
        ddy_xz * scale,
    );
    let n_ts_planar = unpack_tangent_normal(planar.normal_rough);
    let planar_world_n = normalize(
        tangent_t * n_ts_planar.x + tangent_b * n_ts_planar.y + world_n * n_ts_planar.z,
    );
    let planar_rough = planar.normal_rough.a;

    if cliff_factor <= 0.001 {
        return TerrainLayerSample(planar.albedo, planar_world_n, planar_rough);
    }

    let tri_raw = pow(abs(world_n), vec3<f32>(params.triplanar_sharpness));
    let tri_sum = max(tri_raw.x + tri_raw.y + tri_raw.z, 0.0001);
    let tri_w = tri_raw / tri_sum;

    let layer_i = i32(min(layer, max(params.layer_count, 1u) - 1u));
    let uv_zy = world_pos.zy * scale;
    let uv_xy = world_pos.xy * scale;

    let albedo_zy = textureSampleGrad(
        albedo_array,
        albedo_sampler,
        uv_zy,
        layer_i,
        ddx_zy * scale,
        ddy_zy * scale,
    );
    let albedo_xy = textureSampleGrad(
        albedo_array,
        albedo_sampler,
        uv_xy,
        layer_i,
        ddx_xy * scale,
        ddy_xy * scale,
    );

    let normal_zy = textureSampleGrad(
        normal_array,
        normal_sampler,
        uv_zy,
        layer_i,
        ddx_zy * scale,
        ddy_zy * scale,
    );
    let normal_xy = textureSampleGrad(
        normal_array,
        normal_sampler,
        uv_xy,
        layer_i,
        ddx_xy * scale,
        ddy_xy * scale,
    );

    let n_zy = unpack_tangent_normal(normal_zy);
    let n_xy = unpack_tangent_normal(normal_xy);

    // UDN triplanar world-space projection. Each projected tangent-space normal
    // is rotated into world axes: the texture's u/v axes map onto the two world
    // axes spanning the projection plane and the z (out-of-plane) component maps
    // onto the projection axis, signed by the face's facing direction.
    //   zy projection (uv = world.zy): x -> +Z, y -> +Y, z * sign(world_n.x) -> X
    //   xy projection (uv = world.xy): x -> +X, y -> +Y, z * sign(world_n.z) -> Z
    let n_x = normalize(vec3<f32>(
        n_zy.z * sign_nonzero(world_n.x),
        n_zy.y,
        n_zy.x,
    ));
    let n_z = normalize(vec3<f32>(
        n_xy.x,
        n_xy.y,
        n_xy.z * sign_nonzero(world_n.z),
    ));
    // The y (xz) projection is the planar path: `planar_world_n` is the xz-UV
    // tangent-space normal rotated through the mesh tangent frame, already in world space.
    let tri_n = normalize(n_x * tri_w.x + planar_world_n * tri_w.y + n_z * tri_w.z);
    let world_normal = normalize(mix(planar_world_n, tri_n, cliff_factor));

    let tri_albedo = albedo_zy * tri_w.x + planar.albedo * tri_w.y + albedo_xy * tri_w.z;
    let blended_albedo = mix(planar.albedo, tri_albedo, cliff_factor);

    let tri_rough = normal_zy.a * tri_w.x + planar_rough * tri_w.y + normal_xy.a * tri_w.z;
    let blended_rough = mix(planar_rough, tri_rough, cliff_factor);

    return TerrainLayerSample(blended_albedo, world_normal, blended_rough);
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    let in = vertex_output;
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // Precompute screen-space gradients in uniform control flow for textureSampleGrad.
    let world_pos = in.world_position.xyz;
    let world_n = normalize(in.world_normal);
    let ddx_xz = dpdx(world_pos.xz);
    let ddy_xz = dpdy(world_pos.xz);
    let ddx_xy = dpdx(world_pos.xy);
    let ddy_xy = dpdy(world_pos.xy);
    let ddx_zy = dpdx(world_pos.zy);
    let ddy_zy = dpdy(world_pos.zy);

#ifdef VERTEX_TANGENTS
    let raw_t = in.world_tangent.xyz;
    let ortho_t = raw_t - world_n * dot(raw_t, world_n);
    let t_len_sq = dot(ortho_t, ortho_t);
    var tangent_t = fallback_tangent(world_n);
    var tangent_b = normalize(cross(tangent_t, world_n));
    if t_len_sq > 1e-6 {
        tangent_t = ortho_t * inverseSqrt(t_len_sq);
        let handedness = select(-1.0, 1.0, in.world_tangent.w >= 0.0);
        tangent_b = normalize(cross(world_n, tangent_t)) * handedness;
    }
#else
    let tangent_t = fallback_tangent(world_n);
    let tangent_b = normalize(cross(tangent_t, world_n));
#endif

    let safe_map_size = max(params.map_size, vec2<f32>(1.0, 1.0));
    let clamped_xz = clamp(world_pos.xz, vec2<f32>(0.0), safe_map_size - vec2<f32>(0.0001));
    let tile_xy_f = floor(clamped_xz);
    let tile_xy = vec2<i32>(tile_xy_f);
    let local_uv = fract(clamped_xz);

    // Sample the tile's 2x2 weight quadrant without crossing into neighboring tiles
    // that may assign terrain layers to different control-map slots.
    let tile_weight_uv = (tile_xy_f + vec2<f32>(0.25) + local_uv * 0.5) / safe_map_size;
    let weights = textureSample(weight_map, weight_sampler, tile_weight_uv);
    let ids_raw = textureLoad(control_map, tile_xy, 0);
    let ids = vec4<u32>(
        u32(round(ids_raw.x * 255.0)),
        u32(round(ids_raw.y * 255.0)),
        u32(round(ids_raw.z * 255.0)),
        u32(round(ids_raw.w * 255.0)),
    );

    var blended_albedo = vec4<f32>(1.0);
    var blended_world_normal = world_n;
    var blended_roughness = 0.85;

    // Steep faces fade to the cliff rock layer so stretched grass never shows on cliffs.
    let cliff_factor = compute_cliff_factor(world_n);

    if params.splatting_enabled == 0u {
        let layer = ids.r;
        let scale = layer_uv_scale(layer);
        let layer_i = i32(min(layer, max(params.layer_count, 1u) - 1u));
        let uv = world_pos.xz * scale;
        blended_albedo = textureSampleGrad(
            albedo_array,
            albedo_sampler,
            uv,
            layer_i,
            ddx_xz * scale,
            ddy_xz * scale,
        );
        let tex_n = textureSampleGrad(
            normal_array,
            normal_sampler,
            uv,
            layer_i,
            ddx_xz * scale,
            ddy_xz * scale,
        );
        let n_ts = unpack_tangent_normal(tex_n);
        blended_world_normal = normalize(
            tangent_t * n_ts.x + tangent_b * n_ts.y + world_n * n_ts.z,
        );
        blended_roughness = tex_n.a;
    } else {
        var accum_color = vec4<f32>(0.0);
        var accum_normal = vec3<f32>(0.0);
        var accum_rough = 0.0;
        var w_sum = 0.0;

        if weights.x > 0.001 {
            let s0 = sample_layer_with_triplanar(
                world_pos, world_n, tangent_t, tangent_b, cliff_factor, ids.x,
                ddx_xz, ddy_xz, ddx_xy, ddy_xy, ddx_zy, ddy_zy,
            );
            accum_color += s0.albedo * weights.x;
            accum_normal += s0.world_normal * weights.x;
            accum_rough += s0.roughness * weights.x;
            w_sum += weights.x;
        }
        if weights.y > 0.001 {
            let s1 = sample_layer_with_triplanar(
                world_pos, world_n, tangent_t, tangent_b, cliff_factor, ids.y,
                ddx_xz, ddy_xz, ddx_xy, ddy_xy, ddx_zy, ddy_zy,
            );
            accum_color += s1.albedo * weights.y;
            accum_normal += s1.world_normal * weights.y;
            accum_rough += s1.roughness * weights.y;
            w_sum += weights.y;
        }
        if weights.z > 0.001 {
            let s2 = sample_layer_with_triplanar(
                world_pos, world_n, tangent_t, tangent_b, cliff_factor, ids.z,
                ddx_xz, ddy_xz, ddx_xy, ddy_xy, ddx_zy, ddy_zy,
            );
            accum_color += s2.albedo * weights.z;
            accum_normal += s2.world_normal * weights.z;
            accum_rough += s2.roughness * weights.z;
            w_sum += weights.z;
        }
        if weights.w > 0.001 {
            let s3 = sample_layer_with_triplanar(
                world_pos, world_n, tangent_t, tangent_b, cliff_factor, ids.w,
                ddx_xz, ddy_xz, ddx_xy, ddy_xy, ddx_zy, ddy_zy,
            );
            accum_color += s3.albedo * weights.w;
            accum_normal += s3.world_normal * weights.w;
            accum_rough += s3.roughness * weights.w;
            w_sum += weights.w;
        }

        if w_sum > 0.0001 {
            blended_albedo = accum_color / w_sum;
            let n_len_sq = dot(accum_normal, accum_normal);
            if n_len_sq > 1e-6 {
                blended_world_normal = accum_normal * inverseSqrt(n_len_sq);
            } else {
                blended_world_normal = world_n;
            }
            blended_roughness = accum_rough / w_sum;
        } else {
            let layer_i = i32(min(ids.r, max(params.layer_count, 1u) - 1u));
            let scale = layer_uv_scale(ids.r);
            let uv = world_pos.xz * scale;
            blended_albedo = textureSampleGrad(
                albedo_array,
                albedo_sampler,
                uv,
                layer_i,
                ddx_xz * scale,
                ddy_xz * scale,
            );
            let tex_n = textureSampleGrad(
                normal_array,
                normal_sampler,
                uv,
                layer_i,
                ddx_xz * scale,
                ddy_xz * scale,
            );
            let n_ts = unpack_tangent_normal(tex_n);
            blended_world_normal = normalize(
                tangent_t * n_ts.x + tangent_b * n_ts.y + world_n * n_ts.z,
            );
            blended_roughness = tex_n.a;
        }

        // Override with the cliff rock layer (always fully triplanar) on steep slopes.
        if cliff_factor > 0.001 {
            let cliff = sample_layer_with_triplanar(
                world_pos, world_n, tangent_t, tangent_b, 1.0, params.cliff_layer_index,
                ddx_xz, ddy_xz, ddx_xy, ddy_xy, ddx_zy, ddy_zy,
            );
            blended_albedo = mix(blended_albedo, cliff.albedo, cliff_factor);
            blended_world_normal = normalize(
                mix(blended_world_normal, cliff.world_normal, cliff_factor),
            );
            blended_roughness = mix(blended_roughness, cliff.roughness, cliff_factor);
        }
    }

    // ── Rock variant visual effects (Mountain tiles only) ────────────────────────
    // metadata_map R channel: 0=Smooth, 1=Jagged, 2=Layered, 3=Crystal.
    // Non-mountain tiles always store 0 (Smooth = no change).
    let rock_meta = textureLoad(metadata_map, tile_xy, 0);
    let rock_v = u32(round(rock_meta.r * 255.0));
    if rock_v == 1u {
        // Jagged: darker surface, higher roughness.
        blended_albedo = vec4<f32>(blended_albedo.rgb * 0.80, blended_albedo.a);
        blended_roughness = clamp(blended_roughness + 0.12, 0.04, 1.0);
    } else if rock_v == 2u {
        // Layered: horizontal sedimentary banding every 1.5 world units.
        let band = smoothstep(0.3, 0.7, fract(world_pos.y * 0.667));
        let band_dark = blended_albedo.rgb * mix(0.75, 1.1, band);
        blended_albedo = vec4<f32>(band_dark, blended_albedo.a);
    } else if rock_v == 3u {
        // Crystal: subtle blue-grey tint, lower roughness (more specular).
        let tint = vec3<f32>(0.85, 0.92, 1.08);
        blended_albedo = vec4<f32>(
            clamp(blended_albedo.rgb * tint, vec3<f32>(0.0), vec3<f32>(1.0)),
            blended_albedo.a,
        );
        blended_roughness = clamp(blended_roughness - 0.15, 0.04, 1.0);
    }

    let final_normal = select(-blended_world_normal, blended_world_normal, is_front);
    pbr_input.N = normalize(final_normal);
    pbr_input.material.base_color = vec4<f32>(blended_albedo.rgb, 1.0);
    pbr_input.material.perceptual_roughness = clamp(blended_roughness, 0.04, 1.0);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material,
        pbr_input.material.base_color,
    );

#ifdef PREPASS_PIPELINE
    let out = deferred_output(in, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
#endif

    return out;
}
