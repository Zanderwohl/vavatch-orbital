use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions};

#[derive(Component)]
pub struct CameraLook {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for CameraLook {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: std::f32::consts::FRAC_PI_6,
            distance: 15.0,
        }
    }
}

#[derive(Resource)]
pub struct CameraControlSettings {
    pub mouse_move_speed_factor: f32,
    pub scroll_speed: f32,
    pub distance_min: f32,
    pub distance_max: f32,
}

impl Default for CameraControlSettings {
    fn default() -> Self {
        Self {
            mouse_move_speed_factor: 0.005,
            scroll_speed: 0.1,
            distance_min: 0.1,
            distance_max: 100.0,
        }
    }
}

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraControlSettings>()
            .add_systems(Startup, spawn_camera)
            .add_systems(Update, (toggle_cursor_grab, camera_orbit));
    }
}

fn spawn_camera(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 8.0, 15.0).looking_at(Vec3::ZERO, Vec3::Y),
        CameraLook::default(),
        AmbientLight {
            color: Color::srgb(0.7, 0.8, 1.0),
            brightness: 150.0,
            ..default()
        },
    ));
}

fn toggle_cursor_grab(
    mut cursor: Single<&mut CursorOptions>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    if keys.just_pressed(KeyCode::Escape) {
        if cursor.grab_mode == CursorGrabMode::None {
            cursor.grab_mode = CursorGrabMode::Locked;
            cursor.visible = false;
        } else {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
    }
}

fn camera_orbit(
    cursor: Single<&CursorOptions>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    settings: Res<CameraControlSettings>,
    mut camera: Single<(&mut CameraLook, &mut Transform), With<Camera3d>>,
) {
    if cursor.grab_mode == CursorGrabMode::None {
        return;
    }

    let (look, transform) = &mut *camera;

    if motion.delta != Vec2::ZERO {
        look.yaw -= motion.delta.x * settings.mouse_move_speed_factor;
        look.pitch -= motion.delta.y * settings.mouse_move_speed_factor;
        let pitch_limit = std::f32::consts::FRAC_PI_2 - 0.01;
        look.pitch = look.pitch.clamp(-pitch_limit, pitch_limit);
    }

    if scroll.delta.y != 0.0 {
        let factor = 1.0 - scroll.delta.y * settings.scroll_speed;
        look.distance =
            (look.distance * factor).clamp(settings.distance_min, settings.distance_max);
    }

    let dir = Quat::from_axis_angle(Vec3::Y, look.yaw)
        * Quat::from_axis_angle(Vec3::X, look.pitch)
        * Vec3::Z;
    let pos = dir * look.distance;
    **transform = Transform::from_translation(pos).looking_at(Vec3::ZERO, Vec3::Y);
}
