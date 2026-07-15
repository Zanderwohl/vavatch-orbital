// Fragment shader: shader-side positioning + PBR + contact-pulse emissive.
//
// The vertex shader computes each vertex's world position from per-fragment
// data baked into the mesh — centroid, velocity, tumble axis/rate, release
// time — plus the uniform `sim_seconds`. No `Transform` on the entity is
// consulted; Bevy's per-instance world_from_local upload becomes moot.
//
// Positioning math (matches the Rust code that used to live in
// `update_fragment_transforms`):
//   dt          = max(sim_seconds - release_time, 0)     // 0 while attached
//   rotation    = axis-angle(tumble_axis, tumble_rate * dt)
//   sim_position = centroid + velocity * dt + rotation · position_local
//   world       = world_from_sim · sim_position
//
// Contact-pulse emissive (piecewise on s = sim_seconds - release_time):
//   s ∈ [-heating_duration, 0]  → vec3(heating_intensity * glow_multiplier)
//   else                         → 0

#import bevy_pbr::forward_io::VertexOutput
#import bevy_pbr::mesh_view_bindings::view
#import bevy_pbr::pbr_fragment::pbr_input_from_standard_material
#import bevy_pbr::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing}
#import bevy_pbr::pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT

@group(#{MATERIAL_BIND_GROUP}) @binding(100) var<uniform> heat: vec4<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(101) var<uniform> world_from_sim: mat4x4<f32>;

struct FragmentVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,       // corner offset from centroid, sim m
    @location(1) normal: vec3<f32>,         // local normal
    @location(2) uv: vec2<f32>,
    @location(3) centroid: vec3<f32>,       // fragment centroid, sim m
    @location(4) vel_release: vec4<f32>,    // xyz = post-release velocity (sim m/s), w = release_time
    @location(5) tumble: vec4<f32>,         // xyz = spin axis (unit), w = spin rate (rad/s)
}

// Fields at @location(...) match Bevy's forward_io::VertexOutput layout for
// the shader defs enabled here (POSITION, NORMAL, UV_A, no UV_B/tangents/color).
// Extra field `release_time` at @location(7) — a slot Bevy only uses when
// VISIBILITY_RANGE_DITHER is on, which our material doesn't enable.
struct FragmentVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(6) @interpolate(flat) instance_index: u32,
    @location(7) release_time: f32,
}

fn quat_from_axis_angle(axis: vec3<f32>, angle: f32) -> vec4<f32> {
    let half = angle * 0.5;
    return vec4<f32>(axis * sin(half), cos(half));
}

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

@vertex
fn vertex(v: FragmentVertex) -> FragmentVaryings {
    let sim_seconds = heat.x;
    let release_time = v.vel_release.w;
    let dt = max(sim_seconds - release_time, 0.0);

    let q = quat_from_axis_angle(v.tumble.xyz, v.tumble.w * dt);
    let rotated_pos = quat_rotate(q, v.position);
    // world_from_sim is a pure uniform scale, so we don't need the
    // inverse-transpose dance — the rotated normal is the world normal.
    let rotated_normal = quat_rotate(q, v.normal);

    let sim_position = v.centroid + v.vel_release.xyz * dt + rotated_pos;
    let world_position = world_from_sim * vec4<f32>(sim_position, 1.0);

    var out: FragmentVaryings;
    out.position = view.clip_from_world * world_position;
    out.world_position = world_position;
    out.world_normal = rotated_normal;
    out.uv = v.uv;
    out.instance_index = v.instance_index;
    out.release_time = release_time;
    return out;
}

@fragment
fn fragment(
    in: FragmentVaryings,
    @builtin(front_facing) is_front: bool,
) -> @location(0) vec4<f32> {
    // Build the standard VertexOutput that Bevy's PBR helpers expect.
    var vo: VertexOutput;
    vo.position = in.position;
    vo.world_position = in.world_position;
    vo.world_normal = in.world_normal;
    vo.uv = in.uv;
    vo.instance_index = in.instance_index;

    var pbr_input = pbr_input_from_standard_material(vo, is_front);

    let sim_seconds = heat.x;
    let heating_duration = heat.y;
    let heating_intensity = heat.z;
    let glow_multiplier = heat.w;
    let s = sim_seconds - in.release_time;
    var emissive: vec3<f32>;
    if (s < -heating_duration || s > 0.0) {
        emissive = vec3<f32>(0.0);
    } else {
        emissive = vec3<f32>(heating_intensity * glow_multiplier);
    }
    pbr_input.material.emissive = vec4<f32>(emissive, 1.0);

    var color: vec4<f32>;
    if ((pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u) {
        color = apply_pbr_lighting(pbr_input);
    } else {
        color = pbr_input.material.base_color;
    }
    color = main_pass_post_lighting_processing(pbr_input, color);
    return color;
}
