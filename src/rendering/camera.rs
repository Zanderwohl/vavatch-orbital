use bevy::camera::Hdr;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::post_process::bloom::Bloom;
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
            yaw: std::f32::consts::FRAC_PI_6,
            pitch: -std::f32::consts::FRAC_PI_6,
            distance: 0.5,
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
            mouse_move_speed_factor: 0.003,
            scroll_speed: 0.01,
            distance_min: 0.1,
            distance_max: 100.0,
        }
    }
}

/// Orbit-active is `esc_toggled || right_mouse_held`.
/// `esc_toggled` is the sticky part flipped by Escape; RMB is transient.
#[derive(Resource, Default)]
pub struct OrbitLock {
    pub esc_toggled: bool,
}

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraControlSettings>()
            .init_resource::<OrbitLock>()
            .add_systems(Startup, spawn_camera)
            .add_systems(Update, (update_cursor_grab, camera_orbit).chain());
    }
}

fn spawn_camera(mut commands: Commands) {
    let look = CameraLook::default();
    let transform = transform_from_look(&look);
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            near: 0.001,
            far: 1000.0,
            ..default()
        }),
        Bloom::NATURAL,
        Hdr,
        transform,
        look,
        AmbientLight {
            color: Color::srgb(0.7, 0.8, 1.0),
            brightness: 50.0,
            ..default()
        },
    ));
}

fn transform_from_look(look: &CameraLook) -> Transform {
    let dir = Quat::from_axis_angle(Vec3::Y, look.yaw)
        * Quat::from_axis_angle(Vec3::X, look.pitch)
        * Vec3::Z;
    Transform::from_translation(dir * look.distance).looking_at(Vec3::ZERO, Vec3::Y)
}

fn update_cursor_grab(
    mut cursor: Single<&mut CursorOptions>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut lock: ResMut<OrbitLock>,
) {
    if keys.just_pressed(KeyCode::Escape) {
        lock.esc_toggled = !lock.esc_toggled;
    }
    let orbit_active = lock.esc_toggled || buttons.pressed(MouseButton::Right);
    let want_grab = if orbit_active {
        CursorGrabMode::Locked
    } else {
        CursorGrabMode::None
    };
    if cursor.grab_mode != want_grab {
        cursor.grab_mode = want_grab;
        cursor.visible = !orbit_active;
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
        // Continuous exponential zoom: d(distance)/d(scroll) = -scroll_speed * distance,
        // integrated over the scroll delta. Symmetric and chunking-independent — scrolling
        // in Δ then out Δ returns exactly to the starting distance regardless of Δ.
        let factor = (-scroll.delta.y * settings.scroll_speed).exp();
        look.distance =
            (look.distance * factor).clamp(settings.distance_min, settings.distance_max);
    }

    **transform = transform_from_look(look);
}
