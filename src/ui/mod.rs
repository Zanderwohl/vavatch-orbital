use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};

use crate::simulation::SimulationSettings;

#[derive(Resource, Default)]
pub struct UiState {
    pub time_window_open: bool,
    pub scale_window_open: bool,
}

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .init_resource::<UiState>()
            .add_systems(Update, toggle_ui_windows)
            .add_systems(EguiPrimaryContextPass, (time_ui, scale_ui));
    }
}

fn toggle_ui_windows(keys: Res<ButtonInput<KeyCode>>, mut ui: ResMut<UiState>) {
    if keys.just_pressed(KeyCode::Digit1) || keys.just_pressed(KeyCode::Numpad1) {
        ui.time_window_open = !ui.time_window_open;
    }
    if keys.just_pressed(KeyCode::Digit2) || keys.just_pressed(KeyCode::Numpad2) {
        ui.scale_window_open = !ui.scale_window_open;
    }
}

fn time_ui(
    mut contexts: EguiContexts,
    mut sim: ResMut<SimulationSettings>,
    mut ui: ResMut<UiState>,
) -> Result {
    if !ui.time_window_open {
        return Ok(());
    }
    egui::Window::new("Time")
        .open(&mut ui.time_window_open)
        .show(contexts.ctx_mut()?, |ui| {
            let playing = sim.playing;
            ui.add_enabled(
                !playing,
                egui::Slider::new(&mut sim.seconds, 0.0..=60.0)
                    .clamping(egui::SliderClamping::Edits)
                    .fixed_decimals(1)
                    .text("seconds"),
            );
            let label = if playing { "Pause" } else { "Play" };
            if ui.button(label).clicked() {
                sim.playing = !playing;
            }
        });
    Ok(())
}

fn scale_ui(
    mut contexts: EguiContexts,
    mut sim: ResMut<SimulationSettings>,
    mut ui: ResMut<UiState>,
) -> Result {
    if !ui.scale_window_open {
        return Ok(());
    }
    egui::Window::new("Scale")
        .open(&mut ui.scale_window_open)
        .show(contexts.ctx_mut()?, |ui| {
            let mut divisor = (1.0 / sim.scale).clamp(1.0, 100_000.0);
            let changed = ui
                .add(
                    egui::Slider::new(&mut divisor, 1.0..=100_000.0)
                        .logarithmic(true)
                        .text("1 / scale"),
                )
                .changed();
            if changed {
                sim.scale = 1.0 / divisor;
            }
            ui.label(format!("scale = {:.3e}", sim.scale));
        });
    Ok(())
}
