// Starfield background shader.
//
// Each star is drawn as a single camera-facing billboard quad (2 triangles).
// The quad center sits on the unit sky sphere along the star's precomputed
// direction; the corners are expanded in view space by the star's angular
// radius. Camera translation is ignored (w = 0 below), so the field depends
// only on where the camera is looking, not where it is.
//
// Per-vertex data baked on the CPU:
//   POSITION : unit direction to the star (randomized per-star at load time)
//   COLOR    : vec4(linear_rgb, baked_brightness)   -- brightness folded into .a
//   CORNER   : quad corner in [-1, 1]^2 (also the falloff coordinate)
//   SIZE_T   : 0..1 size factor from magnitude (bright stars -> 1 -> max radius)

#import bevy_pbr::mesh_view_bindings::view

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) corner: vec2<f32>,
    @location(3) size_t: f32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) corner: vec2<f32>,
    @location(1) color: vec4<f32>,
}

struct StarfieldMaterialUniform {
    star_count: u32,
    brightness: f32,
    star_radius_min: f32,
    star_radius_max: f32,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> material: StarfieldMaterialUniform;

// Arcminutes -> radians (pi / (180 * 60)).
const ARCMIN_TO_RAD: f32 = 0.0002908882;

@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    var out: VertexOutput;

    let dir_view = normalize((view.view_from_world * vec4<f32>(vertex.position, 0.0)).xyz);

    let radius_rad = mix(material.star_radius_min, material.star_radius_max, vertex.size_t) * ARCMIN_TO_RAD;

    let pos_view = dir_view + vec3<f32>(vertex.corner, 0.0) * radius_rad;

    var clip = view.clip_from_view * vec4<f32>(pos_view, 1.0);

    // Pin to the far plane so the starfield renders behind the scene.
    // Bevy uses reverse-Z (near = 1.0, far = 0.0) with `GreaterEqual` depth
    // compare, so setting NDC z = 0 makes any real geometry win the depth
    // test. Setting `clip.z = clip.w` (NDC z = 1) puts stars at the NEAR
    // plane and made them draw ON TOP of everything.
    clip.z = 0.0;

    out.clip_position = clip;
    out.corner = vertex.corner;
    out.color = vertex.color;
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let r = length(in.corner);
    if (r > 1.0) {
        discard;
    }
    let falloff = 1.0 - r;

    let brightness = in.color.a;
    let emissive = in.color.rgb * brightness * falloff * material.brightness;
    return vec4<f32>(emissive, 1.0);
}
