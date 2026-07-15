use bevy::prelude::*;

#[derive(Component)]
pub struct Destruction {
    pub start_time: f32,
    pub end_time: f32,
    pub columns: u32,
}

impl Default for Destruction {
    fn default() -> Self {
        Self {
            start_time: 300.0,
            end_time: 300.0 + 4.0 * 60.0 * 60.0,
            columns: 1024,
        }
    }
}
