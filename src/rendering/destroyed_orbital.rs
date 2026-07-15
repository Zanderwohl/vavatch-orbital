use bevy::prelude::*;
use std::f32::consts::TAU;

use crate::simulation::SimulationSettings;
use crate::simulation::destruction::Destruction;
use crate::simulation::orbital::Orbital;

const GRID_FIRE_COLOR: Color = Color::WHITE;
// Source position at t=0, in orbital-local (pre-scale) meters.
const GRID_FIRE_SOURCE: Vec3 = Vec3::new(-1.2e5, 2.3e7, 5.7e8);
// Linear velocity of the grid-fire source, in m/s of sim time. Position(t) = source + velocity * t.
const GRID_FIRE_VELOCITY: Vec3 = Vec3::new(1.1e3, 2.5e4, -7.5e4);
// Angular window (radians) ahead of the sweep in which a seam's fire is active.
const GRID_FIRE_DELTA: f32 = 0.004;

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
        draw_grid_fire(&mut gizmos, orb, dest, sim.seconds, sim.scale);
    }
}

fn draw_grid_fire(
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

    let r = orb.radius;
    let hw = orb.width * 0.5;
    let inner_r = r - orb.edge_wall_height;
    let hw_wall = hw + orb.edge_wall_widening;

    let source = (GRID_FIRE_SOURCE + GRID_FIRE_VELOCITY * t) * world_scale;

    for col_seam in 0..dest.columns {
        let seam_angle = col_seam as f32 / dest.columns as f32 * TAU;
        let ahead = (seam_angle - sweep_angle).rem_euclid(TAU);
        if ahead > GRID_FIRE_DELTA {
            continue;
        }
        let (ss, cc) = seam_angle.sin_cos();
        let seam_vertices = [
            Vec3::new(r * cc, r * ss, 0.0),
            Vec3::new(r * cc, r * ss, hw),
            Vec3::new(r * cc, r * ss, -hw),
            Vec3::new(inner_r * cc, inner_r * ss, hw_wall),
            Vec3::new(inner_r * cc, inner_r * ss, -hw_wall),
        ];
        for v in &seam_vertices {
            gizmos.line(source, *v * world_scale, GRID_FIRE_COLOR);
        }
    }
}
