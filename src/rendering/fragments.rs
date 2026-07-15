use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use std::f32::consts::TAU;

use crate::simulation::SimulationSettings;
use crate::simulation::destruction::Destruction;
use crate::simulation::orbital::Orbital;

const MAX_SPIN_RATE: f32 = 0.0002;
const MAX_JITTER_FRACTION: f32 = 0.05;

const SHADER_PATH: &str = "shaders/fragments_hot.wgsl";

// Contact-pulse defaults. See fragments_hot.wgsl for the piecewise.
const DEFAULT_HEATING_DURATION: f32 = 10.0;
// 100× brighter than the previous 4.0 baseline so the pulse comfortably
// clears the HDR bloom threshold from any zoom level.
const DEFAULT_HEATING_INTENSITY: f32 = 4000.0;
const DEFAULT_GLOW_MULTIPLIER: f32 = 5.0;

#[derive(Resource)]
pub struct FragmentHeatSettings {
    /// Runtime scale on the fragment emissive output. Multiplies both the
    /// heating-window pulse and the cooling blackbody. Tune upward to boost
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
                (spawn_fragments, update_fragment_transforms, sync_fragment_heat),
            );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FragmentFace {
    Floor,
    Wall,
}

#[derive(Component)]
struct Fragment {
    col: u32,
    side_i: u32,
    #[allow(dead_code)]
    face: FragmentFace,
    // Cached centroid in orbital-local (pre-scale) meters.
    centroid_local: Vec3,
}

// ---- Extended material ---------------------------------------------------
//
// Fields must appear in the same order (and with the same alignment) as the
// corresponding `FragmentHeat` struct in `assets/shaders/fragments_hot.wgsl`.
// Bindings 100+ are reserved for extensions (0-99 = StandardMaterial).

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct FragmentHeat {
    // Packed vec4 so the extension binding is a single WGSL-aligned uniform.
    // Field order matches the `FragmentHeat` struct in the WGSL:
    //   heat = (sim_seconds, heating_duration, heating_intensity, glow_multiplier)
    #[uniform(100)]
    pub heat: Vec4,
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
        }
    }
}

impl MaterialExtension for FragmentHeat {
    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
    fn deferred_fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }
}

pub type HotFragmentMaterial = ExtendedMaterial<StandardMaterial, FragmentHeat>;

#[derive(Resource)]
struct FragmentMaterials {
    floor: Handle<HotFragmentMaterial>,
    wall: Handle<HotFragmentMaterial>,
    outer_shell: Handle<HotFragmentMaterial>,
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
    orbitals: Query<(&Orbital, &Destruction), Added<Destruction>>,
) {
    // Prepare (or reuse) the three material handles the first time an orbital shows up.
    let mats = if let Some(stored) = stored {
        FragmentMaterials {
            floor: stored.floor.clone(),
            wall: stored.wall.clone(),
            outer_shell: stored.outer_shell.clone(),
        }
    } else {
        let floor = materials.add(steel_material());
        let wall = materials.add(steel_material());
        let outer_shell = materials.add(steel_material());
        let m = FragmentMaterials {
            floor: floor.clone(),
            wall: wall.clone(),
            outer_shell: outer_shell.clone(),
        };
        commands.insert_resource(FragmentMaterials {
            floor,
            wall,
            outer_shell,
        });
        m
    };

    for (orb, dest) in &orbitals {
        let r = orb.radius;
        let hw = orb.width * 0.5;
        let inner_r = r - orb.edge_wall_height;
        let hw_wall = hw + orb.edge_wall_widening;
        let d_theta = TAU / dest.columns as f32;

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

            for side_i in 0..2u32 {
                let s: f32 = if side_i == 0 { -1.0 } else { 1.0 };

                // Floor face: 4 corners on the inner cylinder surface, radius r.
                // z spans 0 to s*hw. V spans across the full ring width -hw..+hw → 0..1.
                let floor_corners = [
                    Vec3::new(r * ca, r * sa, 0.0),
                    Vec3::new(r * cb, r * sb, 0.0),
                    Vec3::new(r * cb, r * sb, s * hw),
                    Vec3::new(r * ca, r * sa, s * hw),
                ];
                // z=0 maps to V=0.5; z=+hw → 1.0; z=-hw → 0.0.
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
                // V=0 at ring edge, V=1 at wall top.
                let wall_uvs = [
                    Vec2::new(u_a, 0.0),
                    Vec2::new(u_b, 0.0),
                    Vec2::new(u_b, 1.0),
                    Vec2::new(u_a, 1.0),
                ];
                let wall_front_hint =
                    Vec3::new(-home_angle.cos(), -home_angle.sin(), -s).normalize();

                spawn_face(
                    &mut commands,
                    &mut meshes,
                    &mats,
                    col,
                    side_i,
                    FragmentFace::Floor,
                    floor_corners,
                    floor_uvs,
                    floor_front_hint,
                    release_time,
                    sim.scale,
                );
                spawn_face(
                    &mut commands,
                    &mut meshes,
                    &mats,
                    col,
                    side_i,
                    FragmentFace::Wall,
                    wall_corners,
                    wall_uvs,
                    wall_front_hint,
                    release_time,
                    sim.scale,
                );
            }
        }
    }
}

fn spawn_face(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    mats: &FragmentMaterials,
    col: u32,
    side_i: u32,
    face: FragmentFace,
    corners: [Vec3; 4],
    uvs: [Vec2; 4],
    front_hint: Vec3,
    release_time: f32,
    world_scale: f32,
) {
    let centroid = (corners[0] + corners[1] + corners[2] + corners[3]) * 0.25;
    let local: [Vec3; 4] = std::array::from_fn(|i| corners[i] - centroid);

    let (front_mesh, back_mesh) = build_face_meshes(local, uvs, front_hint, release_time);
    let front_handle = meshes.add(front_mesh);
    let back_handle = meshes.add(back_mesh);

    let (front_mat, back_mat) = match face {
        FragmentFace::Floor => (mats.floor.clone(), mats.outer_shell.clone()),
        FragmentFace::Wall => (mats.wall.clone(), mats.outer_shell.clone()),
    };

    // Attached-state transform at t=0. Default Destruction.start_time is > 0, so
    // every fragment is attached at scene start; this places them correctly on
    // frame 1 without depending on update_fragment_transforms racing spawn_fragments.
    let initial_transform = Transform {
        translation: centroid * world_scale,
        rotation: Quat::IDENTITY,
        scale: Vec3::splat(world_scale),
    };

    commands.spawn((
        Fragment {
            col,
            side_i,
            face,
            centroid_local: centroid,
        },
        Mesh3d(front_handle),
        MeshMaterial3d(front_mat),
        initial_transform,
    ));
    commands.spawn((
        Fragment {
            col,
            side_i,
            face,
            centroid_local: centroid,
        },
        Mesh3d(back_handle),
        MeshMaterial3d(back_mat),
        initial_transform,
    ));
}

fn build_face_meshes(
    local: [Vec3; 4],
    uvs: [Vec2; 4],
    front_hint: Vec3,
    release_time: f32,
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

    let front = new_quad_mesh(&positions, &uv_attr, front_normal, &front_indices, release_time);
    let back = new_quad_mesh(&positions, &uv_attr, back_normal, &back_indices, release_time);
    (front, back)
}

fn new_quad_mesh(
    positions: &[[f32; 3]],
    uvs: &[[f32; 2]],
    normal: Vec3,
    indices: &[u32; 6],
    release_time: f32,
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
    // UV_1 hijacked to carry per-fragment release_time. The heat shader
    // reads in.uv_b.x; nothing samples UV_B for real textures on these meshes.
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[release_time, 0.0]; 4]);
    mesh.insert_indices(Indices::U32(indices.to_vec()));
    mesh
}

// ---- Per-frame systems --------------------------------------------------

fn update_fragment_transforms(
    orbital: Option<Single<(&Orbital, &Destruction)>>,
    sim: Res<SimulationSettings>,
    mut fragments: Query<(&Fragment, &mut Transform)>,
) {
    // Fragment transforms are a pure function of sim.seconds and sim.scale — nothing
    // else feeds in. If neither has changed since we last ran (paused, no UI drag,
    // no fixed-timestep tick), we can skip the whole 8192-entity write pass. Each
    // write on Transform marks Changed<Transform>, which cascades into propagation
    // + render-instance re-upload every frame otherwise.
    if !sim.is_changed() {
        return;
    }

    let Some(orbital) = orbital else { return };
    let (orb, dest) = *orbital;

    let t = sim.seconds;
    let world_scale = sim.scale;
    let outward_speed = orb.angular_velocity() * orb.radius;

    for (frag, mut transform) in &mut fragments {
        let home_angle = frag.col as f32 / dest.columns as f32 * TAU;
        let release_time = release_time_for(frag.col, dest);

        if t < release_time {
            // Attached: centroid at its home position, no rotation.
            transform.translation = frag.centroid_local * world_scale;
            transform.rotation = Quat::IDENTITY;
            transform.scale = Vec3::splat(world_scale);
        } else {
            let (sh, ch) = home_angle.sin_cos();
            let outward = Vec3::new(ch, sh, 0.0);
            let v = outward * outward_speed + jitter_for(frag.col, frag.side_i, outward_speed);

            let dt = t - release_time;
            let (axis, rate) = tumble_for(frag.col, frag.side_i);
            let spin = Quat::from_axis_angle(axis, rate * dt);

            transform.translation = (frag.centroid_local + v * dt) * world_scale;
            transform.rotation = spin;
            transform.scale = Vec3::splat(world_scale);
        }
    }
}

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
    for handle in [&f.floor, &f.wall, &f.outer_shell] {
        if let Some(mut m) = materials.get_mut(handle) {
            m.extension.heat.x = sim.seconds;
            m.extension.heat.w = settings.glow_multiplier;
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
