use bevy::prelude::*;

use crate::rendering::grid::Grid;
use crate::simulation::SimulationTransform;
use crate::simulation::destruction::Destruction;
use crate::simulation::orbital::Orbital;

#[derive(Resource, Default)]
pub struct ShowSunLine(pub bool);

pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShowSunLine>()
            .add_systems(Startup, setup)
            .add_systems(Update, draw_sun_direction_gizmo);
    }
}

fn draw_sun_direction_gizmo(
    mut gizmos: Gizmos,
    sun: Single<&Transform, With<DirectionalLight>>,
    show: Res<ShowSunLine>,
) {
    if !show.0 {
        return;
    }
    // A directional light shines along its local -Z; +Z (Transform::back) points at the
    // light source. Draw a fixed 100-unit line in Bevy world space so it's visible at
    // any sim.scale.
    let dir: Vec3 = sun.back().into();
    gizmos.line(Vec3::ZERO, dir * 100.0, Color::srgb(1.0, 1.0, 0.0));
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
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -0.2, 0.5, 0.0)),
    ));
}
