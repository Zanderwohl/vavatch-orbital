// Laser source: a camera-facing billboard rendered as a lens-flare "star"
// (tight bright core + horizontal & vertical diffraction spikes). CPU decides
// each frame whether the source is actively hitting a fragment; the vertex/
// fragment shaders just position + shade + apply the CPU-computed brightness.
//
// The mesh is a unit quad at the origin (POSITION.xy ∈ ±1). The vertex shader
// treats POSITION.xy as the corner direction and billboards in view space so
// the quad always faces the camera with a constant on-screen pixel radius.

#import bevy_pbr::mesh_view_bindings::view
#import bevy_pbr::mesh_functions

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) corner: vec2<f32>,
}

struct LaserSourceUniform {
    // xyz = linear RGB, w = peak intensity multiplier.
    emissive: vec4<f32>,
    // x = pixel_radius, y = brightness_scale, zw = unused
    params: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> material: LaserSourceUniform;

@vertex
fn vertex(v: Vertex) -> VertexOutput {
    let m = mesh_functions::get_world_from_local(v.instance_index);
    let center_world = (m * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xyz;
    let center_view = view.view_from_world * vec4<f32>(center_world, 1.0);

    let depth = max(abs(center_view.z), 1e-6);
    let world_per_pixel = 2.0 * depth / (view.viewport.w * view.clip_from_view[1][1]);
    let radius = material.params.x * world_per_pixel;

    let corner = v.position.xy;
    let offset_view = center_view.xyz + vec3<f32>(corner * radius, 0.0);

    var out: VertexOutput;
    out.clip_position = view.clip_from_view * vec4<f32>(offset_view, 1.0);
    out.corner = corner;
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let u = in.corner.x;
    let v = in.corner.y;

    // Tight Gaussian core — a small hot central spot.
    let core_sigma_sq = 0.006;
    let core = exp(-(u * u + v * v) / core_sigma_sq);

    // Horizontal & vertical diffraction spikes. Each spike is a 2D Gaussian
    // that's very thin on one axis and moderately spread on the other.
    let thin_sigma_sq = 0.0008;   // small = razor-thin streak
    let wide_sigma_sq = 0.18;     // controls streak length
    let h_spike = exp(-v * v / thin_sigma_sq) * exp(-u * u / wide_sigma_sq);
    let v_spike = exp(-u * u / thin_sigma_sq) * exp(-v * v / wide_sigma_sq);

    // Combine. Weight spikes below the core so the star reads as
    // "bright dot + tapered smear" rather than an equal cross.
    let brightness = core + (h_spike + v_spike) * 0.55;

    // Discard barely-visible fragments to avoid blend work on empty pixels.
    if (brightness < 0.001) {
        discard;
    }

    // CPU-driven scale: full brightness while a fragment is actively heating,
    // DIM_SCALE (typically 0.15) during the brief gap between heating windows.
    let scale = material.params.y;

    let rgb = material.emissive.rgb * material.emissive.w * brightness * scale;
    let alpha = clamp(brightness * scale, 0.0, 1.0);
    return vec4<f32>(rgb, alpha);
}
