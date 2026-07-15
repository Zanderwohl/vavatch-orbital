pub mod camera;
pub mod grid;

use bevy::prelude::*;

pub struct RenderingPlugin;

impl Plugin for RenderingPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((camera::CameraPlugin, grid::GridPlugin));
    }
}
