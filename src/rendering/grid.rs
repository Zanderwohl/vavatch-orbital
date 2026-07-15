use bevy::prelude::*;

#[derive(Component)]
pub struct Grid {
    pub cell_size: f32,
    pub line_color: Color,
    pub width: u32,
    pub length: u32,
}

#[derive(Resource, Default)]
pub struct ShowGrid(pub bool);

pub struct GridPlugin;

impl Plugin for GridPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShowGrid>()
            .add_systems(Update, draw_grids);
    }
}

fn draw_grids(mut gizmos: Gizmos, grids: Query<(&Grid, &Transform)>, show: Res<ShowGrid>) {
    if !show.0 {
        return;
    }
    for (grid, transform) in &grids {
        let w = grid.width as f32 * grid.cell_size;
        let l = grid.length as f32 * grid.cell_size;
        let half_w = w * 0.5;
        let half_l = l * 0.5;

        for i in 0..=grid.width {
            let x = -half_w + i as f32 * grid.cell_size;
            let a = transform.transform_point(Vec3::new(x, 0.0, -half_l));
            let b = transform.transform_point(Vec3::new(x, 0.0, half_l));
            gizmos.line(a, b, grid.line_color);
        }
        for j in 0..=grid.length {
            let z = -half_l + j as f32 * grid.cell_size;
            let a = transform.transform_point(Vec3::new(-half_w, 0.0, z));
            let b = transform.transform_point(Vec3::new(half_w, 0.0, z));
            gizmos.line(a, b, grid.line_color);
        }
    }
}
