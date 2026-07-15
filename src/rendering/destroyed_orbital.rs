use bevy::prelude::*;
use std::f32::consts::TAU;

use crate::rendering::orbital::ORBITAL_COLOR;
use crate::simulation::SimulationSettings;
use crate::simulation::destruction::Destruction;
use crate::simulation::orbital::Orbital;

const MAX_SPIN_RATE: f32 = 0.0002;
const SWEEP_COLOR: Color = Color::srgb(1.0, 0.0, 0.0);

pub struct DestroyedOrbitalRenderPlugin;

impl Plugin for DestroyedOrbitalRenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, destroyed_gizmo);
    }
}

fn destroyed_gizmo(
    mut gizmos: Gizmos,
    orbitals: Query<(&Orbital, &Destruction)>,
    sim: Res<SimulationSettings>,
) {
    for (orb, dest) in &orbitals {
        draw_panels(&mut gizmos, orb, dest, sim.seconds, sim.scale);
        draw_sweep_line(&mut gizmos, orb, dest, sim.seconds, sim.scale);
    }
}

fn draw_panels(
    gizmos: &mut Gizmos,
    orb: &Orbital,
    dest: &Destruction,
    t: f32,
    world_scale: f32,
) {
    let r = orb.radius;
    let hw = orb.width * 0.5;
    let inner_r = r - orb.edge_wall_height;
    let d_theta = TAU / dest.columns as f32;
    // Outward drift speed: same magnitude as the ring's tangential speed at radius,
    // but directed radially. Gives visible drift over the sweep window.
    let outward_speed = orb.angular_velocity() * orb.radius;

    for col in 0..dest.columns {
        let home_angle = col as f32 / dest.columns as f32 * TAU;
        let release_time = dest.start_time
            + ((col as f32 + 0.5) / dest.columns as f32) * (dest.end_time - dest.start_time);

        for side_i in 0..2u32 {
            let s: f32 = if side_i == 0 { -1.0 } else { 1.0 };

            let theta_a = home_angle - d_theta * 0.5;
            let theta_b = home_angle + d_theta * 0.5;
            let (sa, ca) = theta_a.sin_cos();
            let (sb, cb) = theta_b.sin_cos();

            // Home corners in orbital-local coords — same as world-inertial since the
            // fragments are pinned (no ring rotation applied to the panels).
            let ring_corners = [
                Vec3::new(r * ca, r * sa, 0.0),
                Vec3::new(r * cb, r * sb, 0.0),
                Vec3::new(r * cb, r * sb, s * hw),
                Vec3::new(r * ca, r * sa, s * hw),
            ];
            let wall_corners = [
                Vec3::new(r * ca, r * sa, s * hw),
                Vec3::new(r * cb, r * sb, s * hw),
                Vec3::new(inner_r * cb, inner_r * sb, s * (hw + orb.edge_wall_widening)),
                Vec3::new(inner_r * ca, inner_r * sa, s * (hw + orb.edge_wall_widening)),
            ];

            if t < release_time {
                draw_quad_scaled(gizmos, &ring_corners, world_scale);
                draw_quad_scaled(gizmos, &wall_corners, world_scale);
            } else {
                // Centroid at the ring surface, halfway between the panel's z bounds.
                let (sh, ch) = home_angle.sin_cos();
                let centroid = Vec3::new(r * ch, r * sh, s * hw * 0.5);
                // Radial-outward drift direction (in XY plane).
                let outward = Vec3::new(ch, sh, 0.0);
                let v = outward * outward_speed;

                let dt = t - release_time;
                let (axis, rate) = tumble_for(col, side_i);
                let spin = Quat::from_axis_angle(axis, rate * dt);

                let released_ring = drift_corners(&ring_corners, centroid, spin, v, dt);
                let released_wall = drift_corners(&wall_corners, centroid, spin, v, dt);

                draw_quad_scaled(gizmos, &released_ring, world_scale);
                draw_quad_scaled(gizmos, &released_wall, world_scale);
            }
        }
    }
}

fn drift_corners(
    corners: &[Vec3; 4],
    centroid: Vec3,
    spin: Quat,
    velocity: Vec3,
    dt: f32,
) -> [Vec3; 4] {
    let mut out = [Vec3::ZERO; 4];
    for i in 0..4 {
        let offset = corners[i] - centroid;
        let spun = spin * offset;
        out[i] = centroid + spun + velocity * dt;
    }
    out
}

fn draw_quad_scaled(gizmos: &mut Gizmos, corners: &[Vec3; 4], scale: f32) {
    let p0 = corners[0] * scale;
    let p1 = corners[1] * scale;
    let p2 = corners[2] * scale;
    let p3 = corners[3] * scale;
    gizmos.line(p0, p1, ORBITAL_COLOR);
    gizmos.line(p1, p2, ORBITAL_COLOR);
    gizmos.line(p2, p3, ORBITAL_COLOR);
    gizmos.line(p3, p0, ORBITAL_COLOR);
}

fn draw_sweep_line(
    gizmos: &mut Gizmos,
    orb: &Orbital,
    dest: &Destruction,
    t: f32,
    world_scale: f32,
) {
    if t < dest.start_time || t > dest.end_time {
        return;
    }
    let progress = ((t - dest.start_time) / (dest.end_time - dest.start_time)).clamp(0.0, 1.0);
    let sweep_angle = progress * TAU;
    let (s, c) = sweep_angle.sin_cos();
    let tip = Vec3::new(orb.radius * c, orb.radius * s, 0.0) * world_scale;
    gizmos.line(Vec3::ZERO, tip, SWEEP_COLOR);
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
