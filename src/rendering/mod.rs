pub mod camera;
pub mod destroyed_orbital;
pub mod fragments;
pub mod grid;
pub mod noise_graph;
pub mod noise_texture;
pub mod orbital;
pub mod starfield;

use bevy::prelude::*;

pub struct RenderingPlugin;

impl Plugin for RenderingPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            camera::CameraPlugin,
            grid::GridPlugin,
            destroyed_orbital::DestroyedOrbitalRenderPlugin,
            noise_texture::NoiseTexturePlugin,
            fragments::FragmentsPlugin,
            starfield::StarfieldPlugin,
        ));
    }
}
