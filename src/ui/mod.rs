use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};

use crate::rendering::destroyed_orbital::LaserSourceSettings;
use crate::rendering::fragments::FragmentHeatSettings;
use crate::rendering::grid::ShowGrid;
use crate::rendering::noise_texture::{
    self, GenerationKind, NoiseJobs, NoiseSurface, NoiseTextures,
};
use crate::rendering::starfield::StarfieldSettings;
use crate::scene::ShowSunLine;
use crate::simulation::SimulationSettings;
use crate::simulation::orbital::Orbital;

#[derive(Resource)]
pub struct UiState {
    pub time_window_open: bool,
    pub scale_window_open: bool,
    pub noise_window_open: bool,
    pub noise_selected: NoiseSurface,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            time_window_open: false,
            scale_window_open: false,
            noise_window_open: false,
            noise_selected: NoiseSurface::Floor,
        }
    }
}

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .init_resource::<UiState>()
            .add_systems(Update, toggle_ui_windows)
            .add_systems(EguiPrimaryContextPass, (time_ui, scale_ui, noise_ui));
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
    if keys.just_pressed(KeyCode::Digit3) || keys.just_pressed(KeyCode::Numpad3) {
        ui.noise_window_open = !ui.noise_window_open;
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

fn noise_ui(
    mut contexts: EguiContexts,
    mut ui_state: ResMut<UiState>,
    textures: Option<Res<NoiseTextures>>,
    images: Res<Assets<Image>>,
    mut jobs: ResMut<NoiseJobs>,
    orbitals: Query<&Orbital>,
) -> Result {
    if !ui_state.noise_window_open {
        return Ok(());
    }
    let Some(textures) = textures else {
        return Ok(());
    };

    let selected = ui_state.noise_selected;
    let handle = textures.get(selected).clone();
    let tex_id = contexts.image_id(&handle);
    let dims = images
        .get(&handle)
        .map(|img| (img.width(), img.height()))
        .unwrap_or((0, 0));

    let ctx = contexts.ctx_mut()?.clone();
    let mut requested: Option<GenerationKind> = None;
    let mut new_selection = selected;

    egui::Window::new("Noise Texture")
        .open(&mut ui_state.noise_window_open)
        .default_size([600.0, 220.0])
        .show(&ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("surface");
                egui::ComboBox::from_id_salt("noise_surface")
                    .selected_text(selected.label())
                    .show_ui(ui, |ui| {
                        for s in NoiseSurface::ALL {
                            ui.selectable_value(&mut new_selection, s, s.label());
                        }
                    });
                if ui.button("Preview").clicked() {
                    requested = Some(GenerationKind::Preview);
                }
                if ui.button("Regenerate").clicked() {
                    requested = Some(GenerationKind::Full);
                }
            });
            ui.label(format!("{} × {}", dims.0, dims.1));
            ui.separator();
            // Constant on-screen display height; width preserves the source
            // aspect ratio and scrolls horizontally when the texture is wider
            // than the window.
            let display_h = 128.0f32;
            let display_w = if dims.1 > 0 {
                display_h * dims.0 as f32 / dims.1 as f32
            } else {
                display_h
            };
            egui::ScrollArea::horizontal().show(ui, |ui| {
                if let Some(tex_id) = tex_id {
                    ui.image((tex_id, egui::vec2(display_w, display_h)));
                } else {
                    ui.label("(texture not yet registered)");
                }
            });
        });

    if new_selection != selected {
        ui_state.noise_selected = new_selection;
    }
    if let Some(kind) = requested {
        let orb = orbitals.iter().next().cloned().unwrap_or_default();
        noise_texture::dispatch_job(jobs.as_mut(), selected, &orb, kind);
    }
    Ok(())
}
