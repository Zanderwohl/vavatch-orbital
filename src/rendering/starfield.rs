//! Starfield background: 659 real HYG stars, magnitude-scaled + B-V colored,
//! with randomized sky positions (no constellations).
//!
//! Each star renders as a camera-facing billboard quad via a custom `Material`.
//! Per-star data lives in mesh vertex attributes; shared knobs (overall
//! brightness, angular radius range) live in the material uniform.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError, VertexFormat,
};
use bevy::shader::ShaderRef;
use std::f32::consts::TAU;

const CATALOG_PATH: &str = "assets/catalogs/stars.csv";
const SHADER_PATH: &str = "shaders/starfield.wgsl";

// Magnitude → size mapping (matches rusty-space).
const MAG_BRIGHT: f32 = -1.5;
const MAG_FAINT: f32 = 6.0;

// CPU-side brightness baking (matches rusty-space).
const BRIGHTNESS_SCALE: f32 = 0.15;
const MAG_ZERO_BRIGHTNESS: f32 = 1.0;

const QUAD_CORNERS: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];

// Custom vertex attribute IDs. Copied from rusty-space; any unique u64 works.
pub const ATTRIBUTE_STAR_COLOR: MeshVertexAttribute =
    MeshVertexAttribute::new("StarColor", 0x5354_4152_0003, VertexFormat::Float32x4);
pub const ATTRIBUTE_STAR_CORNER: MeshVertexAttribute =
    MeshVertexAttribute::new("StarCorner", 0x5354_4152_0001, VertexFormat::Float32x2);
pub const ATTRIBUTE_STAR_SIZE_T: MeshVertexAttribute =
    MeshVertexAttribute::new("StarSizeT", 0x5354_4152_0002, VertexFormat::Float32);

// ---- Material ------------------------------------------------------------

#[derive(Clone, Debug, ShaderType)]
pub struct StarfieldMaterialUniform {
    // 4 × f32 = 16 bytes total, one uniform slot, no padding needed.
    pub star_count: u32,
    pub brightness: f32,
    pub star_radius_min: f32,
    pub star_radius_max: f32,
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct StarfieldMaterial {
    #[uniform(0)]
    pub uniforms: StarfieldMaterialUniform,
}

impl Material for StarfieldMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    fn vertex_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        // Additive blending. Brightness is baked into the RGB output, so dim
        // stars add tiny values (nearly invisible), bright stars add lots,
        // and the black background stays black. Opaque would write those
        // dim-RGB values as-is over whatever the star's quad covers,
        // punching dark rectangles into scene geometry — the "value written
        // as alpha=1 opaque" bug.
        AlphaMode::Add
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            ATTRIBUTE_STAR_COLOR.at_shader_location(1),
            ATTRIBUTE_STAR_CORNER.at_shader_location(2),
            ATTRIBUTE_STAR_SIZE_T.at_shader_location(3),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        descriptor.primitive.cull_mode = None;
        if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
            depth_stencil.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

// ---- Settings ------------------------------------------------------------

#[derive(Resource)]
pub struct StarfieldSettings {
    pub brightness: f32,
    pub radius_min_arcmin: f32,
    pub radius_max_arcmin: f32,
}

impl Default for StarfieldSettings {
    fn default() -> Self {
        Self {
            brightness: 110.0,
            radius_min_arcmin: 1.2,
            radius_max_arcmin: 7.5,
        }
    }
}

#[derive(Component)]
struct Starfield;

// ---- Plugin --------------------------------------------------------------

pub struct StarfieldPlugin;

impl Plugin for StarfieldPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<StarfieldMaterial>::default())
            .init_resource::<StarfieldSettings>()
            .add_systems(Startup, spawn_starfield)
            .add_systems(Update, sync_starfield_uniform);
    }
}

// ---- Spawning ------------------------------------------------------------

fn spawn_starfield(
    mut commands: Commands,
    settings: Res<StarfieldSettings>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StarfieldMaterial>>,
) {
    let stars = match load_catalog(CATALOG_PATH) {
        Ok(v) => v,
        Err(e) => {
            error!("failed to load star catalog {CATALOG_PATH}: {e}");
            return;
        }
    };

    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(stars.len() * 4);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(stars.len() * 4);
    let mut corners: Vec<[f32; 2]> = Vec::with_capacity(stars.len() * 4);
    let mut size_ts: Vec<f32> = Vec::with_capacity(stars.len() * 4);
    let mut indices: Vec<u32> = Vec::with_capacity(stars.len() * 6);

    for (i, star) in stars.iter().enumerate() {
        // Randomized unit direction per star: deterministic, so scrubbing / restart
        // produces the same "alien sky" every run.
        let dir = random_unit_dir(i as u32);
        let mag = star.mag;

        let brightness = MAG_ZERO_BRIGHTNESS * 2.512_f32.powf(-mag) * BRIGHTNESS_SCALE;
        let size_t = ((MAG_FAINT - mag) / (MAG_FAINT - MAG_BRIGHT)).clamp(0.0, 1.0);
        let linear = bv_to_color(star.ci).to_linear();

        let base = positions.len() as u32;
        for corner in &QUAD_CORNERS {
            positions.push([dir.x, dir.y, dir.z]);
            colors.push([linear.red, linear.green, linear.blue, brightness]);
            corners.push(*corner);
            size_ts.push(size_t);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    let star_count = (positions.len() / 4) as u32;
    info!("Starfield: {} stars", star_count);

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(
        ATTRIBUTE_STAR_COLOR,
        VertexAttributeValues::Float32x4(colors),
    );
    mesh.insert_attribute(
        ATTRIBUTE_STAR_CORNER,
        VertexAttributeValues::Float32x2(corners),
    );
    mesh.insert_attribute(ATTRIBUTE_STAR_SIZE_T, VertexAttributeValues::Float32(size_ts));
    mesh.insert_indices(Indices::U32(indices));

    let mesh_handle = meshes.add(mesh);
    let material_handle = materials.add(StarfieldMaterial {
        uniforms: StarfieldMaterialUniform {
            star_count,
            brightness: settings.brightness,
            star_radius_min: settings.radius_min_arcmin,
            star_radius_max: settings.radius_max_arcmin.max(settings.radius_min_arcmin),
        },
    });

    commands.spawn((
        Mesh3d(mesh_handle),
        MeshMaterial3d(material_handle),
        Transform::IDENTITY,
        NoFrustumCulling,
        Starfield,
    ));
}

fn sync_starfield_uniform(
    settings: Res<StarfieldSettings>,
    starfields: Query<&MeshMaterial3d<StarfieldMaterial>, With<Starfield>>,
    mut materials: ResMut<Assets<StarfieldMaterial>>,
) {
    if !settings.is_changed() {
        return;
    }
    let brightness = settings.brightness;
    let radius_min = settings.radius_min_arcmin;
    let radius_max = settings.radius_max_arcmin.max(radius_min);

    for handle in &starfields {
        if let Some(mut m) = materials.get_mut(&handle.0) {
            m.uniforms.brightness = brightness;
            m.uniforms.star_radius_min = radius_min;
            m.uniforms.star_radius_max = radius_max;
        }
    }
}

// ---- Catalog loader ------------------------------------------------------

struct StarRow {
    // ra_hours / dec_deg intentionally unused: we randomize positions per star.
    // Kept in the CSV so a future "real sky" mode is a one-line change.
    mag: f32,
    ci: f32,
}

fn load_catalog(path: &str) -> Result<Vec<StarRow>, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_path(path)
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (i, record) in reader.records().enumerate() {
        let r = record.map_err(|e| format!("row {}: {e}", i + 2))?;
        // Columns: ra_hours,dec_deg,mag,ci
        let mag: f32 = r.get(2).and_then(|s| s.parse().ok()).ok_or_else(|| {
            format!("row {}: bad mag", i + 2)
        })?;
        let ci: f32 = r.get(3).and_then(|s| s.parse().ok()).ok_or_else(|| {
            format!("row {}: bad ci", i + 2)
        })?;
        out.push(StarRow { mag, ci });
    }
    Ok(out)
}

// ---- Random per-star direction (deterministic) ---------------------------

fn random_unit_dir(idx: u32) -> Vec3 {
    let h1 = hash_u32(idx);
    let h2 = hash_u32(h1);
    let u = h1 as f32 / u32::MAX as f32;
    let v = h2 as f32 / u32::MAX as f32;
    let phi = u * TAU;
    let z = v * 2.0 - 1.0;
    let r = (1.0 - z * z).max(0.0).sqrt();
    Vec3::new(r * phi.cos(), r * phi.sin(), z)
}

fn hash_u32(mut x: u32) -> u32 {
    x = (x ^ 0x9E37_79B9).wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^ (x >> 16)
}

// ---- B-V color ramp (Charity 2001, ported from rusty-space) --------------

/// Map HYG B-V color index to a linear-space `Color`. Table covers B-V from
/// -0.40 (hot blue) to +2.00 (cool red) in 0.05 steps. Values outside the
/// table are clamped.
fn bv_to_color(bv: f32) -> Color {
    const TABLE: [(u8, u8, u8); 49] = [
        (155, 178, 255),
        (158, 181, 255),
        (163, 185, 255),
        (170, 191, 255),
        (178, 197, 255),
        (187, 204, 255),
        (196, 210, 255),
        (204, 216, 255),
        (211, 221, 255),
        (218, 226, 255),
        (223, 229, 255),
        (228, 233, 255),
        (233, 236, 255),
        (238, 239, 255),
        (243, 242, 255),
        (248, 246, 255),
        (254, 249, 255),
        (255, 249, 251),
        (255, 247, 245),
        (255, 245, 239),
        (255, 243, 234),
        (255, 241, 229),
        (255, 239, 224),
        (255, 237, 219),
        (255, 235, 214),
        (255, 233, 210),
        (255, 229, 206),
        (255, 230, 202),
        (255, 229, 198),
        (255, 227, 195),
        (255, 226, 191),
        (255, 224, 187),
        (255, 223, 184),
        (255, 221, 180),
        (255, 218, 173),
        (255, 218, 173),
        (255, 216, 169),
        (255, 214, 165),
        (255, 213, 161),
        (255, 210, 156),
        (255, 208, 150),
        (255, 204, 143),
        (255, 200, 133),
        (255, 193, 120),
        (255, 183, 101),
        (255, 169, 75),
        (255, 149, 35),
        (255, 123, 0),
        (255, 82, 0),
    ];

    let bv_clamped = bv.clamp(-0.40, 2.00);
    let t = (bv_clamped + 0.40) / 0.05;
    let idx = (t.floor() as usize).min(TABLE.len() - 2);
    let frac = t - idx as f32;

    let (r0, g0, b0) = TABLE[idx];
    let (r1, g1, b1) = TABLE[idx + 1];

    let r = lerp(r0 as f32, r1 as f32, frac) / 255.0;
    let g = lerp(g0 as f32, g1 as f32, frac) / 255.0;
    let b = lerp(b0 as f32, b1 as f32, frac) / 255.0;

    Color::linear_rgba(srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), 1.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
