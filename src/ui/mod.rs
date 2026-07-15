use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};

use crate::rendering::destroyed_orbital::LaserSourceSettings;
use crate::rendering::fragments::FragmentHeatSettings;
use crate::rendering::grid::ShowGrid;
use crate::rendering::starfield::StarfieldSettings;
use crate::scene::ShowSunLine;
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

fn toggle_ui_windows(
    keys: Res<ButtonInput<KeyCode>>,
    mut contexts: EguiContexts,
    mut ui: ResMut<UiState>,
) -> Result {
    // Suppress the toggle while egui owns keyboard focus (e.g. editing a DragValue).
    if contexts.ctx_mut()?.egui_wants_keyboard_input() {
        return Ok(());
    }
    if keys.just_pressed(KeyCode::Digit1) || keys.just_pressed(KeyCode::Numpad1) {
        ui.time_window_open = !ui.time_window_open;
    }
    if keys.just_pressed(KeyCode::Digit2) || keys.just_pressed(KeyCode::Numpad2) {
        ui.scale_window_open = !ui.scale_window_open;
    }
    Ok(())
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
            ui.horizontal(|ui| {
                ui.label("seconds");
                ui.add_enabled(
                    !playing,
                    egui::DragValue::new(&mut sim.seconds)
                        .fixed_decimals(1)
                        .speed(0.1),
                );
            });
            ui.add(
                egui::Slider::new(&mut sim.time_scale, 1.0..=100000.0)
                    .logarithmic(true)
                    .text("time scale"),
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
    mut show_sun_line: ResMut<ShowSunLine>,
    mut show_grid: ResMut<ShowGrid>,
    mut starfield: ResMut<StarfieldSettings>,
    mut laser_source: ResMut<LaserSourceSettings>,
    mut fragment_heat: ResMut<FragmentHeatSettings>,
) -> Result {
    if !ui.scale_window_open {
        return Ok(());
    }
    egui::Window::new("Scale")
        .open(&mut ui.scale_window_open)
        .show(contexts.ctx_mut()?, |ui| {
            let mut divisor = (1.0 / sim.scale).clamp(2.2e9, 2.2e12);
            let changed = ui
                .add(
                    egui::Slider::new(&mut divisor, 2.2e9..=2.2e12)
                        .logarithmic(true)
                        .text("1 / scale"),
                )
                .changed();
            if changed {
                sim.scale = 1.0 / divisor;
            }
            ui.label(format!("scale = {:.3e}", sim.scale));
            ui.separator();
            ui.checkbox(&mut show_sun_line.0, "Sun direction");
            ui.checkbox(&mut show_grid.0, "Grid");
            ui.separator();
            ui.add(
                egui::Slider::new(&mut starfield.brightness, 0.0..=1000.0)
                    .logarithmic(true)
                    .text("star brightness"),
            );
            ui.separator();
            let mut intensity = laser_source.intensity;
            if ui
                .add(
                    egui::Slider::new(&mut intensity, 0.0..=1000.0)
                        .logarithmic(true)
                        .text("laser source intensity"),
                )
                .changed()
            {
                laser_source.intensity = intensity;
            }
            let mut pulse = laser_source.pulse_freq;
            if ui
                .add(
                    egui::Slider::new(&mut pulse, 0.0..=20.0)
                        .text("laser pulse (Hz sim)"),
                )
                .changed()
            {
                laser_source.pulse_freq = pulse;
            }
            ui.separator();
            let mut glow = fragment_heat.glow_multiplier;
            if ui
                .add(
                    egui::Slider::new(&mut glow, 0.0..=100.0)
                        .logarithmic(true)
                        .text("fragment heat glow"),
                )
                .changed()
            {
                fragment_heat.glow_multiplier = glow;
            }
        });
    Ok(())
}
