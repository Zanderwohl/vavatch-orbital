use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};

use crate::rendering::destroyed_orbital::LaserSourceSettings;
use crate::rendering::fragments::FragmentHeatSettings;
use crate::rendering::grid::ShowGrid;
use crate::rendering::noise_graph::{
    self, BlendMode, GradientAxis, Layer, LayerGraph, LayerOp, hash_graph,
};
use crate::rendering::noise_texture::{
    self, NOISE_FREQUENCY_PER_METER, NoiseGraphs, NoiseJobs, NoiseSurface,
    preview_sample_params,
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

// ---- Noise texture (layer graph editor) --------------------------------

const PREVIEW_PX: u32 = 128;

/// System-local: per-surface cache of layer preview `TextureHandle`s + a
/// hash of the graph they were built from, so we only recompute when the
/// graph actually changed.
#[derive(Default)]
struct PreviewCache {
    hashes: [Option<u64>; 3],
    previews: [Vec<egui::TextureHandle>; 3],
}

/// One row edit action to apply after the immutable-borrow ScrollArea loop
/// ends. Batching keeps the graph borrow scoped to the loop body.
enum RowAction {
    Delete(usize),
    ChangeCategory(usize, LayerOp),
}

fn noise_ui(
    mut contexts: EguiContexts,
    mut ui_state: ResMut<UiState>,
    mut graphs: ResMut<NoiseGraphs>,
    mut jobs: ResMut<NoiseJobs>,
    orbitals: Query<&Orbital>,
    mut cache: Local<PreviewCache>,
) -> Result {
    if !ui_state.noise_window_open {
        return Ok(());
    }

    let selected = ui_state.noise_selected;
    let surface_idx = selected.index();
    let ctx = contexts.ctx_mut()?.clone();

    // Refresh the per-layer previews if the current surface's graph changed.
    // Cheap short-circuit: the hash comparison runs every frame, the actual
    // evaluate_rgba8 run only when it differs.
    let current_hash = hash_graph(graphs.get(selected));
    let layer_count = graphs.get(selected).layers.len();
    let stale = cache.hashes[surface_idx] != Some(current_hash)
        || cache.previews[surface_idx].len() != layer_count;
    if stale {
        recompute_previews(&ctx, &mut *cache, surface_idx, graphs.get(selected));
    }

    // Deferred edits collected inside the window closure.
    let mut regen = false;
    let mut new_selection = selected;
    let mut pending_move: Option<(usize, usize)> = None;
    let mut pending_action: Option<RowAction> = None;
    let mut pending_add: Option<LayerOp> = None;

    egui::Window::new("Noise Texture")
        .open(&mut ui_state.noise_window_open)
        .default_size([900.0, 500.0])
        .resizable(true)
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
                if ui.button("Regenerate").clicked() {
                    regen = true;
                }
            });
            ui.separator();

            let graph = graphs.get_mut(selected);
            let count = graph.layers.len();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for i in 0..count {
                        draw_drop_zone(ui, i, surface_idx, &mut pending_move);
                        draw_layer_row(
                            ui,
                            i,
                            count,
                            surface_idx,
                            graph,
                            &cache.previews[surface_idx],
                            &mut pending_action,
                        );
                    }
                    // Trailing drop zone (append past the last row).
                    draw_drop_zone(ui, count, surface_idx, &mut pending_move);

                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.menu_button("+ Add Layer", |ui| {
                            if ui.button("Color").clicked() {
                                pending_add = Some(LayerOp::Color {
                                    rgba: [1.0, 1.0, 1.0, 1.0],
                                });
                                ui.close();
                            }
                            if ui.button("Gradient").clicked() {
                                pending_add = Some(LayerOp::Gradient {
                                    a: [0.0, 0.0, 0.0, 1.0],
                                    b: [1.0, 1.0, 1.0, 1.0],
                                    axis: GradientAxis::U,
                                });
                                ui.close();
                            }
                            if ui.button("Noise").clicked() {
                                pending_add = Some(LayerOp::Noise {
                                    frequency: NOISE_FREQUENCY_PER_METER as f32,
                                    seed_offset: 0,
                                });
                                ui.close();
                            }
                            if ui.button("Map").clicked() {
                                pending_add = Some(LayerOp::Map {
                                    value: count.max(1) as u32,
                                    color: count.max(1) as u32,
                                });
                                ui.close();
                            }
                            ui.separator();
                            for m in BlendMode::ALL {
                                if ui.button(m.label()).clicked() {
                                    pending_add = Some(LayerOp::Mix {
                                        mode: m,
                                        a: (count.max(1)) as u32,
                                        b: (count.max(1)) as u32,
                                        factor: 0.5,
                                    });
                                    ui.close();
                                }
                            }
                        });
                    });
                });
        });

    if new_selection != selected {
        ui_state.noise_selected = new_selection;
    }
    if let Some((from, to)) = pending_move {
        noise_graph::reorder(graphs.get_mut(selected), from, to);
    }
    match pending_action {
        Some(RowAction::Delete(i)) => noise_graph::delete(graphs.get_mut(selected), i),
        Some(RowAction::ChangeCategory(i, op)) => {
            if let Some(l) = graphs.get_mut(selected).layers.get_mut(i) {
                l.op = op;
            }
        }
        None => {}
    }
    if let Some(op) = pending_add {
        graphs.get_mut(selected).layers.push(Layer { op });
    }
    if regen {
        let orb = orbitals.iter().next().cloned().unwrap_or_default();
        let graph = graphs.get(selected).clone();
        noise_texture::dispatch_job(jobs.as_mut(), selected, &orb, graph);
    }
    Ok(())
}

fn recompute_previews(
    ctx: &egui::Context,
    cache: &mut PreviewCache,
    surface_idx: usize,
    graph: &LayerGraph,
) {
    let params = preview_sample_params(PREVIEW_PX);
    let mut new_previews = Vec::with_capacity(graph.layers.len());
    for i in 0..graph.layers.len() {
        let pixels = noise_graph::evaluate_rgba8(graph, i, params);
        let img = egui::ColorImage::from_rgba_unmultiplied(
            [PREVIEW_PX as usize, PREVIEW_PX as usize],
            &pixels,
        );
        let name = format!("noise_preview_{}_{}", surface_idx, i);
        let handle = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
        new_previews.push(handle);
    }
    cache.previews[surface_idx] = new_previews;
    cache.hashes[surface_idx] = Some(hash_graph(graph));
}

fn draw_drop_zone(
    ui: &mut egui::Ui,
    to_before: usize,
    surface_idx: usize,
    pending: &mut Option<(usize, usize)>,
) {
    let dz_id = egui::Id::new(("noise_dz", surface_idx, to_before));
    let (response, dropped) = ui.dnd_drop_zone::<usize, _>(
        egui::Frame::default().inner_margin(2.0),
        |ui| {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 8.0),
                egui::Sense::hover(),
            );
            // Draw hover indicator when a valid drag is over us.
            if egui::DragAndDrop::has_payload_of_type::<usize>(ui.ctx())
                && rect.contains(ui.ctx().pointer_hover_pos().unwrap_or_default())
            {
                ui.painter().hline(
                    rect.x_range(),
                    rect.center().y,
                    egui::Stroke::new(3.0, ui.visuals().selection.bg_fill),
                );
            }
        },
    );
    // Silence unused variable warnings — the id derivation is enough context
    // for egui to disambiguate the drop zones.
    let _ = (response, dz_id);
    if let Some(payload) = dropped {
        *pending = Some((*payload, to_before));
    }
}

fn draw_layer_row(
    ui: &mut egui::Ui,
    idx: usize,
    layer_count: usize,
    surface_idx: usize,
    graph: &mut LayerGraph,
    previews: &[egui::TextureHandle],
    pending_action: &mut Option<RowAction>,
) {
    let row_id = egui::Id::new(("noise_layer_row", surface_idx, idx));
    let layer = &mut graph.layers[idx];
    ui.horizontal(|ui| {
        // Grabbable region: number + preview only. Controls to the right
        // stay outside the drag source so clicks on them behave normally.
        ui.dnd_drag_source(row_id, idx, |ui| {
            ui.horizontal(|ui| {
                let label = if idx == 0 {
                    format!("▶ {}", idx)
                } else {
                    format!("{}", idx)
                };
                ui.add_sized([32.0, PREVIEW_PX as f32], egui::Label::new(label));
                if let Some(handle) = previews.get(idx) {
                    ui.image((handle.id(), egui::vec2(PREVIEW_PX as f32, PREVIEW_PX as f32)));
                } else {
                    let (_r, _) = ui.allocate_exact_size(
                        egui::vec2(PREVIEW_PX as f32, PREVIEW_PX as f32),
                        egui::Sense::hover(),
                    );
                }
            });
        });

        ui.vertical(|ui| {
            // Category selector — switching resets to that category's defaults.
            let current = layer.op.category_label();
            egui::ComboBox::from_id_salt(row_id.with("cat"))
                .selected_text(current)
                .width(90.0)
                .show_ui(ui, |ui| {
                    for (label, mk) in category_options() {
                        if ui.selectable_label(current == label, label).clicked()
                            && current != label
                        {
                            *pending_action = Some(RowAction::ChangeCategory(idx, mk()));
                        }
                    }
                });

            ui.horizontal_wrapped(|ui| {
                draw_op_widgets(ui, row_id, layer, idx, layer_count);
            });

            if ui.small_button("× delete").clicked() {
                *pending_action = Some(RowAction::Delete(idx));
            }
        });
    });
    ui.add_space(2.0);
}

fn category_options() -> [(&'static str, fn() -> LayerOp); 5] {
    [
        ("Color", || LayerOp::Color {
            rgba: [1.0, 1.0, 1.0, 1.0],
        }),
        ("Gradient", || LayerOp::Gradient {
            a: [0.0, 0.0, 0.0, 1.0],
            b: [1.0, 1.0, 1.0, 1.0],
            axis: GradientAxis::U,
        }),
        ("Noise", || LayerOp::Noise {
            frequency: NOISE_FREQUENCY_PER_METER as f32,
            seed_offset: 0,
        }),
        ("Mix", || LayerOp::Mix {
            mode: BlendMode::Multiply,
            a: 1,
            b: 1,
            factor: 0.5,
        }),
        ("Map", || LayerOp::Map { value: 1, color: 1 }),
    ]
}

fn draw_op_widgets(
    ui: &mut egui::Ui,
    row_id: egui::Id,
    layer: &mut Layer,
    self_idx: usize,
    layer_count: usize,
) {
    match &mut layer.op {
        LayerOp::Color { rgba } => {
            ui.color_edit_button_rgba_unmultiplied(rgba);
        }
        LayerOp::Gradient { a, b, axis } => {
            ui.label("A");
            ui.color_edit_button_rgba_unmultiplied(a);
            ui.label("B");
            ui.color_edit_button_rgba_unmultiplied(b);
            egui::ComboBox::from_id_salt(row_id.with("axis"))
                .selected_text(axis.label())
                .width(48.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(axis, GradientAxis::U, "U");
                    ui.selectable_value(axis, GradientAxis::V, "V");
                });
        }
        LayerOp::Noise {
            frequency,
            seed_offset,
        } => {
            ui.add(
                egui::Slider::new(frequency, 1e-9..=1e-3)
                    .logarithmic(true)
                    .text("freq"),
            );
            ui.add(
                egui::DragValue::new(seed_offset)
                    .speed(1.0)
                    .prefix("seed+"),
            );
        }
        LayerOp::Mix {
            mode,
            a,
            b,
            factor,
        } => {
            egui::ComboBox::from_id_salt(row_id.with("mode"))
                .selected_text(mode.label())
                .width(90.0)
                .show_ui(ui, |ui| {
                    for m in BlendMode::ALL {
                        ui.selectable_value(mode, m, m.label());
                    }
                });
            draw_input_combo(ui, row_id.with("input_a"), a, self_idx, layer_count, "A");
            draw_input_combo(ui, row_id.with("input_b"), b, self_idx, layer_count, "B");
            if matches!(mode, BlendMode::Blend) {
                ui.add(egui::Slider::new(factor, 0.0..=1.0).text("mix"));
            }
        }
        LayerOp::Map { value, color } => {
            draw_input_combo(
                ui,
                row_id.with("input_value"),
                value,
                self_idx,
                layer_count,
                "value",
            );
            draw_input_combo(
                ui,
                row_id.with("input_color"),
                color,
                self_idx,
                layer_count,
                "color",
            );
        }
    }
}

fn draw_input_combo(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &mut u32,
    self_idx: usize,
    layer_count: usize,
    label: &str,
) {
    let text = format!("{}={}", label, current);
    egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(58.0)
        .show_ui(ui, |ui| {
            // Layer 0 (output) and self are disallowed.
            for i in 1..layer_count {
                if i == self_idx {
                    continue;
                }
                ui.selectable_value(current, i as u32, format!("{}", i));
            }
        });
}
