pub mod destruction;
pub mod orbital;

use bevy::prelude::*;

#[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]
pub enum SimUpdate {
    WriteSimTransforms,
    ApplyToTransforms,
}

#[derive(Component)]
pub struct SimulationTransform(pub Mat4);

#[derive(Resource)]
pub struct SimulationSettings {
    pub seconds: f32,
    pub playing: bool,
    pub scale: f32,
    pub time_scale: f32,
}

impl Default for SimulationSettings {
    fn default() -> Self {
        Self {
            seconds: 0.0,
            playing: false,
            scale: 1.0 / 2.2e10,
            time_scale: 1.0,
        }
    }
}

pub struct SimulationPlugin;

impl Plugin for SimulationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SimulationSettings>()
            .add_plugins(orbital::OrbitalPlugin)
            .configure_sets(
                Update,
                (SimUpdate::WriteSimTransforms, SimUpdate::ApplyToTransforms).chain(),
            )
            .add_systems(FixedUpdate, tick_simulation)
            .add_systems(
                Update,
                apply_simulation_transform.in_set(SimUpdate::ApplyToTransforms),
            );
    }
}

fn tick_simulation(mut sim: ResMut<SimulationSettings>, time: Res<Time<Fixed>>) {
    if sim.playing {
        sim.seconds += time.delta_secs() * sim.time_scale;
    }
}

fn apply_simulation_transform(
    sim: Res<SimulationSettings>,
    mut entities: Query<(&SimulationTransform, &mut Transform)>,
) {
    let origin = Mat4::from_scale(Vec3::splat(sim.scale));
    for (sim_transform, mut transform) in &mut entities {
        *transform = Transform::from_matrix(origin * sim_transform.0);
    }
}
