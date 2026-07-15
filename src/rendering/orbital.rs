#![allow(dead_code)]

use bevy::prelude::*;
use std::f32::consts::TAU;

use crate::simulation::SimUpdate;
use crate::simulation::orbital::Orbital;

const CIRCLE_SEGMENTS: usize = 128;
const STRUT_COUNT: usize = 16;
pub const ORBITAL_COLOR: Color = Color::srgb(0.4, 0.7, 1.0);

pub struct OrbitalRenderPlugin;

impl Plugin for OrbitalRenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, intact_gizmo.after(SimUpdate::ApplyToTransforms));
    }
}

fn intact_gizmo(mut gizmos: Gizmos, orbitals: Query<(&Orbital, &Transform)>) {
    let color = ORBITAL_COLOR;

    for (orb, transform) in &orbitals {
        let r = orb.radius;
        let hw = orb.width * 0.5;
        let inner_r = r - orb.edge_wall_height;
        let hw_wall = hw + orb.edge_wall_widening;

        draw_hoop(&mut gizmos, transform, r, -hw, color);
        draw_hoop(&mut gizmos, transform, r, hw, color);
        draw_hoop(&mut gizmos, transform, inner_r, -hw_wall, color);
        draw_hoop(&mut gizmos, transform, inner_r, hw_wall, color);

        for i in 0..STRUT_COUNT {
            let theta = i as f32 * TAU / STRUT_COUNT as f32;
            let (s, c) = theta.sin_cos();

            let p_wall_left =
                transform.transform_point(Vec3::new(inner_r * c, inner_r * s, -hw_wall));
            let p_edge_left = transform.transform_point(Vec3::new(r * c, r * s, -hw));
            let p_edge_right = transform.transform_point(Vec3::new(r * c, r * s, hw));
            let p_wall_right =
                transform.transform_point(Vec3::new(inner_r * c, inner_r * s, hw_wall));

            gizmos.line(p_wall_left, p_edge_left, color);
            gizmos.line(p_edge_left, p_edge_right, color);
            gizmos.line(p_edge_right, p_wall_right, color);
        }
    }
}

fn draw_hoop(gizmos: &mut Gizmos, transform: &Transform, radius: f32, z: f32, color: Color) {
    let mut prev = transform.transform_point(Vec3::new(radius, 0.0, z));
    for i in 1..=CIRCLE_SEGMENTS {
        let t = i as f32 * TAU / CIRCLE_SEGMENTS as f32;
        let (s, c) = t.sin_cos();
        let curr = transform.transform_point(Vec3::new(radius * c, radius * s, z));
        gizmos.line(prev, curr, color);
        prev = curr;
    }
}
