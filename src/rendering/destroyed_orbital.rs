//! Laser source: the point in space where the destruction beam originates.
//!
//! Space has no medium to scatter the beam along its length, so we don't draw
//! the beam itself — only a small bright "star" at the source location. The
//! destination is already visible via the fragment-heat pulse in
//! `src/rendering/fragments.rs`.
//!
//! The star is a camera-facing billboard quad with a soft radial falloff and
//! an HDR emissive color, so the bloom pipeline gives it a halo.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;

use crate::rendering::fragments::DEFAULT_HEATING_DURATION;
use crate::simulation::SimulationSettings;
use crate::simulation::destruction::Destruction;

const SHADER_PATH: &str = "shaders/laser_source.wgsl";

// Source position at t=0, in orbital-local (pre-scale) meters.
const LASER_SOURCE_ORIGIN: Vec3 = Vec3::new(-1.2e5, 2.3e7, 5.7e8);
// Linear velocity of the source, in m/s of sim time. Position(t) = origin + velocity * t.
const LASER_SOURCE_VELOCITY: Vec3 = Vec3::new(1.1e3, 2.5e4, -7.5e4);

// On-screen half-extent (pixels) of the star's bounding quad. The core is a
// tight central spot; the horizontal/vertical diffraction spikes extend
// roughly to the quad edges. Bloom does the halo beyond.
const DEFAULT_PIXEL_RADIUS: f32 = 50.0;
// Emissive intensity multiplier when the beam is actively hitting a fragment.
const DEFAULT_INTENSITY: f32 = 0.5;
// Base color (linear RGB).
const LASER_SOURCE_COLOR: Vec3 = Vec3::new(1.0, 1.0, 1.0);
// Multiplier applied to the source's emissive during the brief gap between
// successive fragment heating windows. Nonzero so the source stays visible
// as a reference point.
const DIM_SCALE: f32 = 0.15;
// Shimmer: multiplicative noise on the brightness, purely a function of
// sim.seconds so it stays deterministic across scrubs.
const SHIMMER_FREQ: f32 = 12.0;      // noise samples per sim-second
const SHIMMER_AMPLITUDE: f32 = 0.05; // ±5%

#[derive(Resource)]
pub struct LaserSourceSettings {
    pub intensity: f32,
}

impl Default for LaserSourceSettings {
    fn default() -> Self {
        Self {
            intensity: DEFAULT_INTENSITY,
        }
    }
}

// ---- Material -----------------------------------------------------------

#[derive(Clone, Debug, ShaderType)]
pub struct LaserSourceUniform {
    // xyz = linear RGB, w = peak intensity multiplier.
    pub emissive: Vec4,
    // x = target pixel radius (quad half-extent on screen)
    // y = brightness scale (0..1) — 1.0 when a fragment is currently heating,
    //     DIM_SCALE otherwise
    // zw = unused
    pub params: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct LaserSourceMaterial {
    #[uniform(0)]
    pub uniforms: LaserSourceUniform,
}

impl Material for LaserSourceMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    fn vertex_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout =
            layout.0.get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

// ---- Shared asset handle + marker ---------------------------------------

#[derive(Resource)]
struct LaserSourceAssets {
    material: Handle<LaserSourceMaterial>,
}

#[derive(Component)]
struct LaserSource;

// ---- Plugin -------------------------------------------------------------

pub struct DestroyedOrbitalRenderPlugin;

impl Plugin for DestroyedOrbitalRenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<LaserSourceMaterial>::default())
            .init_resource::<LaserSourceSettings>()
            .add_systems(Startup, setup_laser_source)
            .add_systems(Update, (sync_laser_source_material, update_laser_source));
    }
}

fn setup_laser_source(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<LaserSourceMaterial>>,
    settings: Res<LaserSourceSettings>,
) {
    // 2-tri quad with corners at (±1, ±1, 0). The vertex shader treats the
    // xy of POSITION as the corner direction and billboards in view space.
    let positions: Vec<[f32; 3]> = vec![
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
    ];
    let indices: Vec<u32> = vec![0, 1, 2, 0, 2, 3];

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_indices(Indices::U32(indices));

    let mesh_handle = meshes.add(mesh);
    let material_handle = materials.add(LaserSourceMaterial {
        uniforms: LaserSourceUniform {
            emissive: LASER_SOURCE_COLOR.extend(settings.intensity),
            params: Vec4::new(DEFAULT_PIXEL_RADIUS, DIM_SCALE, 0.0, 0.0),
        },
    });

    commands.insert_resource(LaserSourceAssets {
        material: material_handle.clone(),
    });

    commands.spawn((
        LaserSource,
        Mesh3d(mesh_handle),
        MeshMaterial3d(material_handle),
        Transform::IDENTITY,
        Visibility::Hidden,
        // Mesh AABB doesn't cover the shader-inflated size; skip culling to
        // avoid a tiny local quad getting frustum-culled when the source is
        // near the frustum edge.
        bevy::camera::visibility::NoFrustumCulling,
    ));
}

fn update_laser_source(
    sim: Res<SimulationSettings>,
    destructions: Query<&Destruction>,
    assets: Option<Res<LaserSourceAssets>>,
    mut materials: ResMut<Assets<LaserSourceMaterial>>,
    mut source: Query<(&mut Transform, &mut Visibility), With<LaserSource>>,
) {
    if !sim.is_changed() {
        return;
    }
    let Ok((mut transform, mut visibility)) = source.single_mut() else {
        return;
    };

    let t = sim.seconds;

    // Source is present whenever any fragment is either about to release
    // (in its heating window) or has recently released. Widening the window
    // by `heating_duration` on the leading edge matches when fragments start
    // glowing.
    let visible = destructions.iter().any(|d| {
        t >= d.start_time - DEFAULT_HEATING_DURATION && t <= d.end_time
    });

    *visibility = if visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };

    if !visible {
        return;
    }

    transform.translation =
        (LASER_SOURCE_ORIGIN + LASER_SOURCE_VELOCITY * t) * sim.scale;

    // Are we within some fragment's heating window right now? Release times
    // for a Destruction are evenly spaced at `step = (end - start) / columns`,
    // with the first at `start + 0.5 * step`. Given the current time `t`, the
    // next release is the one with the smallest index `i_next` satisfying
    // `rt(i) >= t`. Heating iff that release is within `heating_duration`.
    let heating = destructions
        .iter()
        .any(|d| any_fragment_heating(d, t, DEFAULT_HEATING_DURATION));
    let brightness_base = if heating { 1.0 } else { DIM_SCALE };
    let brightness = brightness_base * shimmer_at(t);

    if let Some(assets) = assets {
        if let Some(mut m) = materials.get_mut(&assets.material) {
            m.uniforms.params.y = brightness;
        }
    }
}

/// Deterministic ±SHIMMER_AMPLITUDE noise as a function of sim seconds.
/// Value-noise: hash integer samples and smoothstep between them, giving a
/// continuous (non-jittery) shimmer without any per-frame state.
fn shimmer_at(t: f32) -> f32 {
    let phase = t * SHIMMER_FREQ;
    let i = phase.floor();
    let f = phase - i;
    let i = i as i32;
    let a = hash_noise(i);
    let b = hash_noise(i.wrapping_add(1));
    let smooth = f * f * (3.0 - 2.0 * f);
    let n = a * (1.0 - smooth) + b * smooth;
    1.0 + SHIMMER_AMPLITUDE * n
}

fn hash_noise(x: i32) -> f32 {
    let h = hash_u32(x as u32);
    (h as f32) / (u32::MAX as f32) * 2.0 - 1.0
}

fn hash_u32(mut x: u32) -> u32 {
    x = (x ^ 0x9E37_79B9).wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^ (x >> 16)
}

fn any_fragment_heating(d: &Destruction, t: f32, heating_duration: f32) -> bool {
    if d.columns == 0 || d.end_time <= d.start_time {
        return false;
    }
    let cols = d.columns as f32;
    let step = (d.end_time - d.start_time) / cols;
    // rt(i) = start + (i + 0.5) * step ≥ t
    //   →  i ≥ (t − start)/step − 0.5
    let i_next = ((t - d.start_time) / step - 0.5).ceil();
    if i_next < 0.0 || i_next >= cols {
        return false;
    }
    let rt_next = d.start_time + (i_next + 0.5) * step;
    let gap = rt_next - t;
    gap >= 0.0 && gap <= heating_duration
}

fn sync_laser_source_material(
    settings: Res<LaserSourceSettings>,
    assets: Option<Res<LaserSourceAssets>>,
    mut materials: ResMut<Assets<LaserSourceMaterial>>,
) {
    if !settings.is_changed() {
        return;
    }
    let Some(assets) = assets else {
        return;
    };
    if let Some(mut m) = materials.get_mut(&assets.material) {
        m.uniforms.emissive.w = settings.intensity;
    }
}
