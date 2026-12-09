// SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    mesh_view_bindings::globals,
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

struct WaterUniform {
    shallow_color: vec4<f32>,
    deep_color: vec4<f32>,
    foam_color: vec4<f32>,
    wave_speed: vec2<f32>,
    wave_scale: vec2<f32>,
    foam_threshold: f32,
    fresnel_power: f32,
};

@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> params: WaterUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101) var water_normal_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102) var water_normal_sampler: sampler;

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    let in = vertex_output;
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // Two counter-scrolling normal map layers over world XZ coordinates.
    let uv = in.world_position.xz;
    let uv_a = uv * params.wave_scale.x + globals.time * params.wave_speed;
    let uv_b = uv * params.wave_scale.y - globals.time * params.wave_speed.yx * 0.8;

    let tex_a = textureSample(water_normal_map, water_normal_sampler, uv_a);
    let tex_b = textureSample(water_normal_map, water_normal_sampler, uv_b);

    let n_a = vec3<f32>(tex_a.xy * 2.0 - 1.0, max(tex_a.z * 2.0 - 1.0, 0.001));
    let n_b = vec3<f32>(tex_b.xy * 2.0 - 1.0, max(tex_b.z * 2.0 - 1.0, 0.001));

    // Whiteout blending for dual tangent-space ripple layers.
    let n_ts = normalize(vec3<f32>(n_a.xy + n_b.xy, n_a.z * n_b.z));

    // Map combined tangent-space normal onto the horizontal water plane.
    var water_n = normalize(vec3<f32>(n_ts.x, max(n_ts.z, 0.1), n_ts.y));
    if !is_front {
        water_n = -water_n;
    }
    pbr_input.N = water_n;

    // Schlick Fresnel blend between shallow and deep water colors.
    let ndotv = saturate(dot(pbr_input.N, pbr_input.V));
    let fresnel = pow(1.0 - ndotv, max(params.fresnel_power, 0.1));
    let water_color = mix(params.shallow_color, params.deep_color, fresnel);

    // Shoreline proximity is encoded in vertex color alpha by build_water_chunk_mesh.
#ifdef VERTEX_COLORS
    let shore = in.color.a;
#else
    let shore = 0.0;
#endif

    let foam_edge = clamp(1.0 - params.foam_threshold, 0.0, 0.99);
    let ripple_foam = saturate(shore + n_a.x * 0.08 * shore);
    let foam_factor = smoothstep(foam_edge, 1.0, ripple_foam);

    pbr_input.material.base_color = mix(water_color, params.foam_color, foam_factor);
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
