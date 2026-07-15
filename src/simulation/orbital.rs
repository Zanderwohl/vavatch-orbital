use bevy::prelude::*;

use crate::simulation::{SimUpdate, SimulationSettings, SimulationTransform};

pub struct OrbitalPlugin;

impl Plugin for OrbitalPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            update_orbital_sim_transforms.in_set(SimUpdate::WriteSimTransforms),
        );
    }
}

fn update_orbital_sim_transforms(
    sim: Res<SimulationSettings>,
    mut orbitals: Query<(&Orbital, &mut SimulationTransform)>,
) {
    for (orb, mut sim_transform) in &mut orbitals {
        let angle = orb.orientation_at(sim.seconds);
        sim_transform.0 = Mat4::from_rotation_z(angle);
    }
}

#[derive(Component, Clone, Debug)]
pub struct Orbital {
    pub radius: f32,
    pub width: f32,
    pub edge_wall_height: f32,
    pub edge_wall_widening: f32,
    pub target_gravity: f32,
}

impl Default for Orbital {
    fn default() -> Self {
        Self {
            radius: 2.2e9,
            width: 3.5e7,
            edge_wall_height: 2.0e6,
            edge_wall_widening: 2.0e6,
            target_gravity: 9.8 * 1.2,
        }
    }
}

impl Orbital {
    pub fn angular_velocity(&self) -> f32 {
        (self.target_gravity / self.radius).sqrt()
    }

    pub fn orientation_at(&self, seconds: f32) -> f32 {
        self.angular_velocity() * seconds
    }
}
