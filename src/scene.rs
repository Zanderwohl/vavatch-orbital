use bevy::prelude::*;

use crate::rendering::grid::Grid;
use crate::simulation::SimulationTransform;
use crate::simulation::destruction::Destruction;
use crate::simulation::orbital::Orbital;

pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup);
    }
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Grid {
            cell_size: 1.0e9,
            line_color: Color::srgb(0.5, 0.5, 0.5),
            width: 20,
            length: 20,
        },
        SimulationTransform(Mat4::IDENTITY),
        Transform::IDENTITY,
    ));

    commands.spawn((
        Orbital::default(),
        Destruction::default(),
        SimulationTransform(Mat4::IDENTITY),
        Transform::IDENTITY,
    ));

    commands.spawn((
        Name::new("Sun"),
        DirectionalLight {
            illuminance: 100_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -1.0, 0.5, 0.0)),
    ));
}
