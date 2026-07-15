// Fragment contact-pulse shader — extends StandardMaterial with a bright
// white emissive pulse during the grid-fire laser-contact window.
//
// Per-fragment `release_time` is packed into the second UV set (UV_1). We
// hijack UV_B because it's the cheapest way to get per-vertex data through
// Bevy's standard PBR pipeline without duplicating the entire vertex shader.
// The mesh has no textures that sample UV_B, so its use for anything else
// is a no-op inside `pbr_input_from_standard_material`.
//
// Piecewise on s = sim_seconds − release_time:
//   s < -heating_duration → 0    (cold; PBR steel visible)
//   -heating_duration ≤ s ≤ 0    → white * heating_intensity * glow_multiplier
//   s > 0                        → 0    (fragment has been released; no afterglow)

#import bevy_pbr::forward_io::VertexOutput
#import bevy_pbr::pbr_fragment::pbr_input_from_standard_material
#import bevy_pbr::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing}
#import bevy_pbr::pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT

// heat.xyzw = (sim_seconds, heating_duration, heating_intensity, glow_multiplier)
@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> heat: vec4<f32>;

fn heat_emissive(release_time: f32) -> vec3<f32> {
    let s = heat.x - release_time;
    if (s < -heat.y || s > 0.0) {
        return vec3<f32>(0.0);
    }
    return vec3<f32>(heat.z * heat.w);
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> @location(0) vec4<f32> {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

#ifdef VERTEX_UVS_B
    let release_time = in.uv_b.x;
#else
    let release_time = 0.0;
#endif

    pbr_input.material.emissive = vec4<f32>(heat_emissive(release_time), 1.0);

    var color: vec4<f32>;
    if ((pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u) {
        color = apply_pbr_lighting(pbr_input);
    } else {
        color = pbr_input.material.base_color;
    }
    color = main_pass_post_lighting_processing(pbr_input, color);
    return color;
}
