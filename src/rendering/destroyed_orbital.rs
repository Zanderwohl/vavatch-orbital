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
// Emissive intensity multiplier at the peak of a pulse. Must clear bloom.
const DEFAULT_INTENSITY: f32 = 30.0;
// Pulse frequency, cycles per sim-second (Hz in sim time).
const DEFAULT_PULSE_FREQ: f32 = 4.0;
// Base color (linear RGB).
const LASER_SOURCE_COLOR: Vec3 = Vec3::new(1.0, 1.0, 1.0);

#[derive(Resource)]
pub struct LaserSourceSettings {
    pub intensity: f32,
    pub pulse_freq: f32,
}

impl Default for LaserSourceSettings {
    fn default() -> Self {
        Self {
            intensity: DEFAULT_INTENSITY,
            pulse_freq: DEFAULT_PULSE_FREQ,
        }
    }
}

// ---- Material -----------------------------------------------------------

#[derive(Clone, Debug, ShaderType)]
pub struct LaserSourceUniform {
    // xyz = linear RGB, w = peak intensity multiplier.
    pub emissive: Vec4,
    // x = target pixel radius (quad half-extent on screen)
    // y = sim_seconds (drives the pulse phase)
    // z = pulse_freq (Hz in sim time)
    // w = unused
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
            params: Vec4::new(DEFAULT_PIXEL_RADIUS, 0.0, settings.pulse_freq, 0.0),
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
    let active = destructions
        .iter()
        .any(|d| t >= d.start_time && t <= d.end_time);

    *visibility = if active {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };

    if active {
        transform.translation =
            (LASER_SOURCE_ORIGIN + LASER_SOURCE_VELOCITY * t) * sim.scale;

        // Push sim.seconds into the material so the fragment shader can
        // compute the pulse phase. Cheap — one Assets::get_mut per changed
        // frame, and only while destruction is active.
        if let Some(assets) = assets {
            if let Some(mut m) = materials.get_mut(&assets.material) {
                m.uniforms.params.y = t;
            }
        }
    }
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
        m.uniforms.params.z = settings.pulse_freq;
    }
}
