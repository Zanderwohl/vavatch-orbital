//! Fragment rendering: 8192 quad meshes make up the orbital's inner surface,
//! plus their post-release drift and tumble.
//!
//! All positioning math lives in the vertex shader
//! (`assets/shaders/fragments_hot.wgsl`). CPU-side per-frame work is:
//!   - one uniform write (sim_seconds + heat params) per changed frame,
//!   - one Mat4 uniform write for the sim→world scale on `sim.scale` changes,
//! and that's it. Per-fragment `Transform`s are never touched after spawn —
//! Bevy's `GlobalTransform` propagation and per-instance re-upload become
//! effective no-ops. The vertex shader reads the fragment's centroid,
//! pre-baked velocity, tumble axis/rate, and release time from custom mesh
//! attributes, then computes `sim_position = centroid + velocity * dt +
//! rotate(tumble, position_local)` and multiplies by `world_from_sim`.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{
    Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology,
};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, VertexFormat,
};
use bevy::shader::ShaderRef;
use std::f32::consts::TAU;

use crate::rendering::noise_texture::{NoiseSurface, NoiseTextures};
use crate::simulation::SimulationSettings;
use crate::simulation::destruction::Destruction;
use crate::simulation::orbital::Orbital;

const MAX_SPIN_RATE: f32 = 0.0002;
const MAX_JITTER_FRACTION: f32 = 0.05;

const SHADER_PATH: &str = "shaders/fragments_hot.wgsl";

// Contact-pulse defaults. See fragments_hot.wgsl for the piecewise.
// Public so the laser-source star can drive its "any fragment currently
// heating?" check off the same window.
pub const DEFAULT_HEATING_DURATION: f32 = 10.0;
// 100× brighter than the previous 4.0 baseline so the pulse comfortably
// clears the HDR bloom threshold from any zoom level.
const DEFAULT_HEATING_INTENSITY: f32 = 4000.0;
const DEFAULT_GLOW_MULTIPLIER: f32 = 5.0;

// Custom per-vertex attributes for shader-side positioning. IDs are unique
// u64s; the "FRAG" prefix (0x4652_4147) matches the earlier scheme.
pub const ATTRIBUTE_CENTROID: MeshVertexAttribute = MeshVertexAttribute::new(
    "FragCentroid",
    0x4652_4147_0002,
    VertexFormat::Float32x3,
);
pub const ATTRIBUTE_VEL_RELEASE: MeshVertexAttribute = MeshVertexAttribute::new(
    "FragVelRelease",
    0x4652_4147_0003,
    VertexFormat::Float32x4,
);
pub const ATTRIBUTE_TUMBLE: MeshVertexAttribute = MeshVertexAttribute::new(
    "FragTumble",
    0x4652_4147_0004,
    VertexFormat::Float32x4,
);

#[derive(Resource)]
pub struct FragmentHeatSettings {
    /// Runtime scale on the fragment emissive output. Tune upward to boost
    /// bloom visibility.
    pub glow_multiplier: f32,
}

impl Default for FragmentHeatSettings {
    fn default() -> Self {
        Self {
            glow_multiplier: DEFAULT_GLOW_MULTIPLIER,
        }
    }
}

pub struct FragmentsPlugin;

impl Plugin for FragmentsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<HotFragmentMaterial>::default())
            .init_resource::<FragmentHeatSettings>()
            .add_systems(
                Update,
                (spawn_fragments, sync_fragment_heat, sync_fragment_textures),
            );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FragmentFace {
    Floor,
    Wall,
}

/// Marker on every fragment mesh entity. All positioning data lives inside
/// the mesh's vertex attributes; this component exists only so future systems
/// can filter for fragments.
#[derive(Component)]
struct Fragment;

// ---- Extended material ---------------------------------------------------
//
// `heat.xyzw` = (sim_seconds, heating_duration, heating_intensity, glow_multiplier)
// `world_from_sim` is a Mat4 (currently pure scale) applied at the tail of the
// vertex shader to bring the sim-space position into world space.
// Bindings 100+ are reserved for extensions (0-99 = StandardMaterial).

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct FragmentHeat {
    #[uniform(100)]
    pub heat: Vec4,
    #[uniform(101)]
    pub world_from_sim: Mat4,
}

impl Default for FragmentHeat {
    fn default() -> Self {
        Self {
            heat: Vec4::new(
                0.0,
                DEFAULT_HEATING_DURATION,
                DEFAULT_HEATING_INTENSITY,
                DEFAULT_GLOW_MULTIPLIER,
            ),
            world_from_sim: Mat4::IDENTITY,
        }
    }
}

impl MaterialExtension for FragmentHeat {
    fn vertex_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    // We ignore the entity's Transform entirely — positioning happens in the
    // vertex shader from per-vertex attributes. If prepass/shadows ran, Bevy's
    // default vertex shaders would place every fragment at the origin. Disable
    // both to avoid drawing 8192 stacked quads into depth/shadow textures.
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            ATTRIBUTE_CENTROID.at_shader_location(3),
            ATTRIBUTE_VEL_RELEASE.at_shader_location(4),
            ATTRIBUTE_TUMBLE.at_shader_location(5),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        Ok(())
    }
}

pub type HotFragmentMaterial = ExtendedMaterial<StandardMaterial, FragmentHeat>;

#[derive(Resource)]
struct FragmentMaterials {
    floor: Handle<HotFragmentMaterial>,
    wall: Handle<HotFragmentMaterial>,
    back: Handle<HotFragmentMaterial>,
}

fn steel_material() -> HotFragmentMaterial {
    // Rough steel PBR params. base_color drives reflection tint for full-metallic.
    ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::srgb(0.55, 0.57, 0.60),
            metallic: 1.0,
            perceptual_roughness: 0.55,
            ..default()
        },
        extension: FragmentHeat::default(),
    }
}

// ---- Spawning ------------------------------------------------------------

fn release_time_for(col: u32, dest: &Destruction) -> f32 {
    dest.start_time
        + ((col as f32 + 0.5) / dest.columns as f32)
            * (dest.end_time - dest.start_time)
}

fn spawn_fragments(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<HotFragmentMaterial>>,
    stored: Option<Res<FragmentMaterials>>,
    sim: Res<SimulationSettings>,
    heat_settings: Res<FragmentHeatSettings>,
    noise_textures: Option<Res<NoiseTextures>>,
    orbitals: Query<(&Orbital, &Destruction), Added<Destruction>>,
) {
    // Prepare (or reuse) the three material handles the first time an orbital shows up.
    // Initialize the uniforms from current sim state — otherwise the material
    // sits at world_from_sim = IDENTITY until the first is_changed frame, and
    // the ring renders at 1:1 sim-meter world scale (giant) until then.
    let mats = if let Some(stored) = stored {
        FragmentMaterials {
            floor: stored.floor.clone(),
            wall: stored.wall.clone(),
            back: stored.back.clone(),
        }
    } else {
        let make = |surface: NoiseSurface| {
            let mut m = steel_material();
            m.extension.heat.x = sim.seconds;
            m.extension.heat.w = heat_settings.glow_multiplier;
            m.extension.world_from_sim = Mat4::from_scale(Vec3::splat(sim.scale));
            if let Some(t) = noise_textures.as_ref() {
                m.base.base_color_texture = Some(t.get(surface).clone());
            }
            m
        };
        let floor = materials.add(make(NoiseSurface::Floor));
        let wall = materials.add(make(NoiseSurface::Wall));
        let back = materials.add(make(NoiseSurface::Back));
        let m = FragmentMaterials {
            floor: floor.clone(),
            wall: wall.clone(),
            back: back.clone(),
        };
        commands.insert_resource(FragmentMaterials {
            floor,
            wall,
            back,
        });
        m
    };

    for (orb, dest) in &orbitals {
        let r = orb.radius;
        let hw = orb.width * 0.5;
        let inner_r = r - orb.edge_wall_height;
        let hw_wall = hw + orb.edge_wall_widening;
        let d_theta = TAU / dest.columns as f32;
        let outward_speed = orb.angular_velocity() * orb.radius;

        for col in 0..dest.columns {
            let home_angle = col as f32 / dest.columns as f32 * TAU;
            let theta_a = home_angle - d_theta * 0.5;
            let theta_b = home_angle + d_theta * 0.5;
            let (sa, ca) = theta_a.sin_cos();
            let (sb, cb) = theta_b.sin_cos();

            // U spans this fragment's slice of the full ring.
            let u_a = col as f32 / dest.columns as f32;
            let u_b = (col + 1) as f32 / dest.columns as f32;

            let release_time = release_time_for(col, dest);
            let (sh, ch) = home_angle.sin_cos();
            let outward = Vec3::new(ch, sh, 0.0);

            for side_i in 0..2u32 {
                let s: f32 = if side_i == 0 { -1.0 } else { 1.0 };

                let velocity =
                    outward * outward_speed + jitter_for(col, side_i, outward_speed);
                let (tumble_axis, tumble_rate) = tumble_for(col, side_i);

                // Floor face: 4 corners on the inner cylinder surface, radius r.
                let floor_corners = [
                    Vec3::new(r * ca, r * sa, 0.0),
                    Vec3::new(r * cb, r * sb, 0.0),
                    Vec3::new(r * cb, r * sb, s * hw),
                    Vec3::new(r * ca, r * sa, s * hw),
                ];
                let v_zero = 0.5;
                let v_edge = if s > 0.0 { 1.0 } else { 0.0 };
                let floor_uvs = [
                    Vec2::new(u_a, v_zero),
                    Vec2::new(u_b, v_zero),
                    Vec2::new(u_b, v_edge),
                    Vec2::new(u_a, v_edge),
                ];
                let floor_front_hint = Vec3::new(-home_angle.cos(), -home_angle.sin(), 0.0);

                // Wall face: from outer ring edge to wall top, at radius r → inner_r.
                let wall_corners = [
                    Vec3::new(r * ca, r * sa, s * hw),
                    Vec3::new(r * cb, r * sb, s * hw),
                    Vec3::new(inner_r * cb, inner_r * sb, s * hw_wall),
                    Vec3::new(inner_r * ca, inner_r * sa, s * hw_wall),
                ];
                let wall_uvs = [
                    Vec2::new(u_a, 0.0),
                    Vec2::new(u_b, 0.0),
                    Vec2::new(u_b, 1.0),
                    Vec2::new(u_a, 1.0),
                ];
                let wall_front_hint =
                    Vec3::new(-home_angle.cos(), -home_angle.sin(), -s).normalize();

                // Shared tumble pivot for this (column, side). Both the floor
                // and the wall face have to rotate around the same point,
                // otherwise their shared outer edge drifts by (R − I)·ΔP as
                // tumble accumulates. Midpoint of the two face centroids is a
                // reasonable rigid-body-CoM approximation.
                let floor_centroid = (floor_corners[0]
                    + floor_corners[1]
                    + floor_corners[2]
                    + floor_corners[3])
                    * 0.25;
                let wall_centroid = (wall_corners[0]
                    + wall_corners[1]
                    + wall_corners[2]
                    + wall_corners[3])
                    * 0.25;
                let pivot = (floor_centroid + wall_centroid) * 0.5;

                spawn_face(
                    &mut commands,
                    &mut meshes,
                    &mats,
                    FragmentFace::Floor,
                    pivot,
                    floor_corners,
                    floor_uvs,
                    floor_front_hint,
                    release_time,
                    velocity,
                    tumble_axis,
                    tumble_rate,
                );
                spawn_face(
                    &mut commands,
                    &mut meshes,
                    &mats,
                    FragmentFace::Wall,
                    pivot,
                    wall_corners,
                    wall_uvs,
                    wall_front_hint,
                    release_time,
                    velocity,
                    tumble_axis,
                    tumble_rate,
                );
            }
        }
    }
}

fn spawn_face(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    mats: &FragmentMaterials,
    face: FragmentFace,
    pivot: Vec3,
    corners: [Vec3; 4],
    uvs: [Vec2; 4],
    front_hint: Vec3,
    release_time: f32,
    velocity: Vec3,
    tumble_axis: Vec3,
    tumble_rate: f32,
) {
    // Mesh vertex positions are corners relative to the shared pivot; the
    // shader stores `pivot` in ATTRIBUTE_CENTROID and does
    // `pivot + q · position_local + velocity·dt`. Passing the same pivot for
    // this face's sibling face keeps the two welded together under tumble.
    let local: [Vec3; 4] = std::array::from_fn(|i| corners[i] - pivot);

    let (front_mesh, back_mesh) = build_face_meshes(
        local,
        uvs,
        front_hint,
        pivot,
        velocity,
        release_time,
        tumble_axis,
        tumble_rate,
    );
    let front_handle = meshes.add(front_mesh);
    let back_handle = meshes.add(back_mesh);

    // Floor front = inside-of-ring surface (mapped to `floor` texture);
    // floor back  = ring's outer shell as seen from space (`back` texture).
    // Wall front + back both use the `wall` texture — the same edge appears
    // on both sides of the mesh.
    let (front_mat, back_mat) = match face {
        FragmentFace::Floor => (mats.floor.clone(), mats.back.clone()),
        FragmentFace::Wall => (mats.wall.clone(), mats.wall.clone()),
    };

    // Transform is ignored — the vertex shader computes world position from
    // per-vertex attributes. NoFrustumCulling because the entity's AABB (near
    // the origin, since Transform is Identity) doesn't reflect where the mesh
    // actually renders.
    commands.spawn((
        Fragment,
        Mesh3d(front_handle),
        MeshMaterial3d(front_mat),
        Transform::IDENTITY,
        NoFrustumCulling,
    ));
    commands.spawn((
        Fragment,
        Mesh3d(back_handle),
        MeshMaterial3d(back_mat),
        Transform::IDENTITY,
        NoFrustumCulling,
    ));
}

fn build_face_meshes(
    local: [Vec3; 4],
    uvs: [Vec2; 4],
    front_hint: Vec3,
    centroid: Vec3,
    velocity: Vec3,
    release_time: f32,
    tumble_axis: Vec3,
    tumble_rate: f32,
) -> (Mesh, Mesh) {
    // Natural CCW normal from vertex order 0→1→2.
    let ccw_normal = (local[1] - local[0])
        .cross(local[2] - local[0])
        .normalize_or_zero();

    // Standard winding order for two triangles on a quad.
    let winding_ccw: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let winding_cw: [u32; 6] = [0, 2, 1, 0, 3, 2];

    let (front_indices, front_normal, back_indices, back_normal) =
        if ccw_normal.dot(front_hint) >= 0.0 {
            (winding_ccw, ccw_normal, winding_cw, -ccw_normal)
        } else {
            (winding_cw, -ccw_normal, winding_ccw, ccw_normal)
        };

    let positions: Vec<[f32; 3]> = local.iter().map(|v| [v.x, v.y, v.z]).collect();
    let uv_attr: Vec<[f32; 2]> = uvs.iter().map(|v| [v.x, v.y]).collect();

    let front = new_quad_mesh(
        &positions,
        &uv_attr,
        front_normal,
        &front_indices,
        centroid,
        velocity,
        release_time,
        tumble_axis,
        tumble_rate,
    );
    let back = new_quad_mesh(
        &positions,
        &uv_attr,
        back_normal,
        &back_indices,
        centroid,
        velocity,
        release_time,
        tumble_axis,
        tumble_rate,
    );
    (front, back)
}

fn new_quad_mesh(
    positions: &[[f32; 3]],
    uvs: &[[f32; 2]],
    normal: Vec3,
    indices: &[u32; 6],
    centroid: Vec3,
    velocity: Vec3,
    release_time: f32,
    tumble_axis: Vec3,
    tumble_rate: f32,
) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.to_vec());
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        vec![[normal.x, normal.y, normal.z]; 4],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.to_vec());
    mesh.insert_attribute(
        ATTRIBUTE_CENTROID,
        vec![[centroid.x, centroid.y, centroid.z]; 4],
    );
    mesh.insert_attribute(
        ATTRIBUTE_VEL_RELEASE,
        vec![[velocity.x, velocity.y, velocity.z, release_time]; 4],
    );
    mesh.insert_attribute(
        ATTRIBUTE_TUMBLE,
        vec![[tumble_axis.x, tumble_axis.y, tumble_axis.z, tumble_rate]; 4],
    );
    mesh.insert_indices(Indices::U32(indices.to_vec()));
    mesh
}

// ---- Per-frame sync -----------------------------------------------------

fn sync_fragment_heat(
    sim: Res<SimulationSettings>,
    settings: Res<FragmentHeatSettings>,
    fragments: Option<Res<FragmentMaterials>>,
    mut materials: ResMut<Assets<HotFragmentMaterial>>,
) {
    if !sim.is_changed() && !settings.is_changed() {
        return;
    }
    let Some(f) = fragments else { return };
    let world_from_sim = Mat4::from_scale(Vec3::splat(sim.scale));
    for handle in [&f.floor, &f.wall, &f.back] {
        if let Some(mut m) = materials.get_mut(handle) {
            m.extension.heat.x = sim.seconds;
            m.extension.heat.w = settings.glow_multiplier;
            m.extension.world_from_sim = world_from_sim;
        }
    }
}

/// Rebind fragment materials' `base_color_texture` when the shared
/// `NoiseTextures` handles change (e.g. after a Regenerate replaces a handle).
fn sync_fragment_textures(
    noise: Option<Res<NoiseTextures>>,
    fragments: Option<Res<FragmentMaterials>>,
    mut materials: ResMut<Assets<HotFragmentMaterial>>,
) {
    let Some(noise) = noise else { return };
    if !noise.is_changed() {
        return;
    }
    let Some(f) = fragments else { return };
    for (handle, surface) in [
        (&f.floor, NoiseSurface::Floor),
        (&f.wall, NoiseSurface::Wall),
        (&f.back, NoiseSurface::Back),
    ] {
        if let Some(mut m) = materials.get_mut(handle) {
            m.base.base_color_texture = Some(noise.get(surface).clone());
        }
    }
}

// ---- Deterministic per-fragment randomness ------------------------------

fn jitter_for(col: u32, side_i: u32, base_speed: f32) -> Vec3 {
    let key = col.wrapping_mul(2).wrapping_add(side_i) ^ 0x5A5A_A5A5;
    let h1 = hash_u32(key);
    let h2 = hash_u32(h1);
    let h3 = hash_u32(h2);

    let u = (h1 as f32) / (u32::MAX as f32);
    let v = (h2 as f32) / (u32::MAX as f32);
    let theta = u * TAU;
    let z = v * 2.0 - 1.0;
    let r_xy = (1.0 - z * z).max(0.0).sqrt();
    let dir = Vec3::new(r_xy * theta.cos(), r_xy * theta.sin(), z);

    let magnitude_fraction = (h3 as f32) / (u32::MAX as f32) * MAX_JITTER_FRACTION;
    dir * magnitude_fraction * base_speed
}

fn tumble_for(col: u32, side_i: u32) -> (Vec3, f32) {
    let key = col.wrapping_mul(2).wrapping_add(side_i);
    let h1 = hash_u32(key);
    let h2 = hash_u32(h1);
    let h3 = hash_u32(h2);

    let u = (h1 as f32) / (u32::MAX as f32);
    let v = (h2 as f32) / (u32::MAX as f32);
    let theta = u * TAU;
    let z = v * 2.0 - 1.0;
    let r_xy = (1.0 - z * z).max(0.0).sqrt();
    let axis = Vec3::new(r_xy * theta.cos(), r_xy * theta.sin(), z);

    let w = (h3 as f32) / (u32::MAX as f32);
    let rate = (w * 2.0 - 1.0) * MAX_SPIN_RATE;

    (axis, rate)
}

fn hash_u32(mut x: u32) -> u32 {
    x = (x ^ 0x9E37_79B9).wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^ (x >> 16)
}
