use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions};

#[derive(Component, Default)]
pub struct CameraLook {
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Resource)]
pub struct CameraControlSettings {
    pub mouse_move_speed_factor: f32,
    pub base_speed: f32,
    pub speed_multiplier: f32,
}

impl Default for CameraControlSettings {
    fn default() -> Self {
        Self {
            mouse_move_speed_factor: 0.002,
            base_speed: 8.0,
            speed_multiplier: 4.0,
        }
    }
}

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraControlSettings>()
            .add_systems(Startup, spawn_camera)
            .add_systems(
                Update,
                (toggle_cursor_grab, camera_mouse_look, camera_move),
            );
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

fn camera_mouse_look(
    cursor: Single<&CursorOptions>,
    motion: Res<AccumulatedMouseMotion>,
    settings: Res<CameraControlSettings>,
    mut camera: Single<(&mut CameraLook, &mut Transform), With<Camera3d>>,
) {
    if cursor.grab_mode == CursorGrabMode::None {
        return;
    }
    if motion.delta == Vec2::ZERO {
        return;
    }

    let (look, transform) = &mut *camera;
    look.yaw -= motion.delta.x * settings.mouse_move_speed_factor;
    look.pitch -= motion.delta.y * settings.mouse_move_speed_factor;

    let pitch_limit = std::f32::consts::FRAC_PI_2 - 0.01;
    look.pitch = look.pitch.clamp(-pitch_limit, pitch_limit);

    transform.rotation =
        Quat::from_axis_angle(Vec3::Y, look.yaw) * Quat::from_axis_angle(Vec3::X, look.pitch);
}

fn camera_move(
    cursor: Single<&CursorOptions>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Res<CameraControlSettings>,
    time: Res<Time>,
    mut transform: Single<&mut Transform, With<Camera3d>>,
) {
    if cursor.grab_mode == CursorGrabMode::None {
        return;
    }

    let mut planar = Vec3::ZERO;
    if keys.pressed(KeyCode::KeyW) {
        planar.z -= 1.0;
    }
    if keys.pressed(KeyCode::KeyS) {
        planar.z += 1.0;
    }
    if keys.pressed(KeyCode::KeyA) {
        planar.x -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) {
        planar.x += 1.0;
    }

    let mut vertical = 0.0;
    if keys.pressed(KeyCode::KeyQ) {
        vertical += 1.0;
    }
    if keys.pressed(KeyCode::KeyE) {
        vertical -= 1.0;
    }

    if planar == Vec3::ZERO && vertical == 0.0 {
        return;
    }

    let yaw_only = Quat::from_axis_angle(Vec3::Y, transform.rotation.to_euler(EulerRot::YXZ).0);
    let world_planar = (yaw_only * planar).normalize_or_zero();

    let mut speed = settings.base_speed;
    if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
        speed *= settings.speed_multiplier;
    }

    transform.translation += world_planar * speed * time.delta_secs();
    transform.translation.y += vertical * speed * time.delta_secs();
}
