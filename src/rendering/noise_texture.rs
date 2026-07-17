//! Full-resolution procedural textures for the three fragment materials
//! (floor / back / wall), driven by a per-surface `LayerGraph` from
//! `crate::rendering::noise_graph`.
//!
//! Each surface owns one `Handle<Image>` in `NoiseTextures`. Full-res
//! generation runs on a background thread (`std::thread::spawn`) because the
//! textures are large; on completion the poll system swaps the handle and
//! `sync_fragment_textures` (in `fragments.rs`) re-binds `base_color_texture`.
//!
//! Layer editing (per-layer 128×128 live previews, drag/drop reorder) lives
//! in `src/ui/mod.rs`; this file only knows how to build and swap final
//! textures.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageAddressMode;
use bevy::image::{Image, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::rendering::noise_graph::{
    LayerGraph, SampleParams, evaluate_rgba8, starter_graph,
};
use crate::simulation::orbital::Orbital;

pub const NOISE_SEED: u32 = 0xC0DE_D00D;
/// Half-cycles of noise per meter along the surface. Used as the seed
/// frequency for default `Noise` layers and to compute the preview's
/// `meters_per_px`.
pub const NOISE_FREQUENCY_PER_METER: f64 = 5e-7;
/// Height (V) resolution in pixels for the floor/back textures.
const FLOOR_V_RES: u32 = 32;
/// Height (V) resolution in pixels for the wall texture. Wall is a
/// long, thin strip; fewer V pixels keeps the total size sane.
const WALL_V_RES: u32 = 16;
/// Startup textures are square and small — the real content is generated on
/// demand via Regenerate.
pub const STARTUP_SIZE: u32 = 256;
/// Hard limit on either texture dimension. Matches the common wgpu / D3D12 /
/// Metal `max_texture_dimension_2d` of 16384; going larger fails at
/// `Device::create_texture` with "Dimension … exceeds the limit of 16384".
/// The wall's true aspect (~4880:1) blows past this, so its U axis clamps
/// and the noise ends up stretched around the ring.
pub const MAX_TEXTURE_DIM: u32 = 16384;

#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash)]
pub enum NoiseSurface {
    Floor,
    Back,
    Wall,
}

impl NoiseSurface {
    pub const ALL: [NoiseSurface; 3] =
        [NoiseSurface::Floor, NoiseSurface::Back, NoiseSurface::Wall];

    pub fn label(self) -> &'static str {
        match self {
            NoiseSurface::Floor => "floor",
            NoiseSurface::Back => "back",
            NoiseSurface::Wall => "wall",
        }
    }

    pub fn index(self) -> usize {
        match self {
            NoiseSurface::Floor => 0,
            NoiseSurface::Back => 1,
            NoiseSurface::Wall => 2,
        }
    }
}

// ---- Sizing --------------------------------------------------------------

/// Sizes of the surface in sim-meters. Circumference is the U axis (wraps),
/// width is the V axis (does not wrap).
#[derive(Copy, Clone)]
pub struct SurfaceMetrics {
    pub circumference_m: f64,
    pub width_m: f64,
}

pub fn metrics_for(surface: NoiseSurface, orb: &Orbital) -> SurfaceMetrics {
    let circ = std::f64::consts::TAU * orb.radius as f64;
    let width_m = match surface {
        NoiseSurface::Floor | NoiseSurface::Back => orb.width as f64,
        NoiseSurface::Wall => {
            let h = orb.edge_wall_height as f64;
            let w = orb.edge_wall_widening as f64;
            (h * h + w * w).sqrt()
        }
    };
    SurfaceMetrics {
        circumference_m: circ,
        width_m,
    }
}

/// Chooses U/V pixel counts so that the aspect ratio matches the surface.
pub fn full_size_for(surface: NoiseSurface, orb: &Orbital) -> (u32, u32) {
    let m = metrics_for(surface, orb);
    let v = match surface {
        NoiseSurface::Wall => WALL_V_RES,
        _ => FLOOR_V_RES,
    };
    let aspect = (m.circumference_m / m.width_m).max(1.0);
    let u = (v as f64 * aspect).round().max(64.0) as u32;
    (u.min(MAX_TEXTURE_DIM), v.min(MAX_TEXTURE_DIM))
}

/// `SampleParams` for a full-resolution render of `surface` at its
/// aspect-matched size.
pub fn full_sample_params(surface: NoiseSurface, orb: &Orbital) -> SampleParams {
    let size = full_size_for(surface, orb);
    let metrics = metrics_for(surface, orb);
    SampleParams {
        size,
        meters_per_px: (
            metrics.circumference_m / size.0 as f64,
            metrics.width_m / size.1 as f64,
        ),
        seed: NOISE_SEED,
    }
}

/// `SampleParams` used for the 128×128 in-editor previews. Fixed
/// `meters_per_px` so `Noise` layer features stay at a comparable feature
/// scale regardless of the surface.
pub fn preview_sample_params(size: u32) -> SampleParams {
    let step = 1.0 / NOISE_FREQUENCY_PER_METER / size as f64;
    SampleParams {
        size: (size, size),
        meters_per_px: (step, step),
        seed: NOISE_SEED,
    }
}

// ---- Job payload --------------------------------------------------------

/// A single completed generation job.
pub struct GenerationResult {
    pub surface: NoiseSurface,
    pub size: (u32, u32),
    /// RGBA8 tightly packed pixels.
    pub pixels: Vec<u8>,
}

fn build_image(pixels: Vec<u8>, size: (u32, u32)) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

// ---- Resources ----------------------------------------------------------

#[derive(Resource)]
pub struct NoiseTextures {
    pub floor: Handle<Image>,
    pub back: Handle<Image>,
    pub wall: Handle<Image>,
}

impl NoiseTextures {
    pub fn get(&self, s: NoiseSurface) -> &Handle<Image> {
        match s {
            NoiseSurface::Floor => &self.floor,
            NoiseSurface::Back => &self.back,
            NoiseSurface::Wall => &self.wall,
        }
    }
}

/// Per-surface `LayerGraph` state. Edited by the Noise Texture UI, cloned
/// into worker threads by `dispatch_job`.
#[derive(Resource)]
pub struct NoiseGraphs {
    pub per_surface: [LayerGraph; 3],
}

impl NoiseGraphs {
    pub fn get(&self, s: NoiseSurface) -> &LayerGraph {
        &self.per_surface[s.index()]
    }
    pub fn get_mut(&mut self, s: NoiseSurface) -> &mut LayerGraph {
        &mut self.per_surface[s.index()]
    }
}

impl Default for NoiseGraphs {
    fn default() -> Self {
        Self {
            per_surface: [
                starter_graph(NoiseSurface::Floor),
                starter_graph(NoiseSurface::Back),
                starter_graph(NoiseSurface::Wall),
            ],
        }
    }
}

/// Pending background jobs. `Receiver` isn't `Sync`, so the vec lives inside
/// a `Mutex` — the ECS never has more than one accessor at once anyway.
#[derive(Resource, Default)]
pub struct NoiseJobs {
    receivers: Mutex<Vec<Receiver<GenerationResult>>>,
}

pub struct NoiseTexturePlugin;

impl Plugin for NoiseTexturePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NoiseJobs>()
            .init_resource::<NoiseGraphs>()
            .add_systems(Startup, init_noise_textures)
            .add_systems(Update, (poll_generation_jobs, auto_regen_startup));
    }
}

fn init_noise_textures(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    graphs: Res<NoiseGraphs>,
) {
    let params = preview_sample_params(STARTUP_SIZE);
    let mut make = |s: NoiseSurface| -> Handle<Image> {
        let pixels = evaluate_rgba8(graphs.get(s), 0, params);
        images.add(build_image(pixels, params.size))
    };

    commands.insert_resource(NoiseTextures {
        floor: make(NoiseSurface::Floor),
        back: make(NoiseSurface::Back),
        wall: make(NoiseSurface::Wall),
    });
}

/// Dispatch a full-resolution generation for `surface` using `graph`. The
/// graph is cloned into the worker thread; edits made after dispatch don't
/// affect the in-flight job.
pub fn dispatch_job(
    jobs: &mut NoiseJobs,
    surface: NoiseSurface,
    orb: &Orbital,
    graph: LayerGraph,
) {
    let params = full_sample_params(surface, orb);
    let (tx, rx) = mpsc::channel();
    jobs.receivers
        .get_mut()
        .expect("NoiseJobs mutex poisoned")
        .push(rx);
    std::thread::spawn(move || {
        let pixels = evaluate_rgba8(&graph, 0, params);
        let _ = tx.send(GenerationResult {
            surface,
            size: params.size,
            pixels,
        });
    });
}

/// Auto-dispatch full-res jobs for each surface on the first few frames so
/// the ring lands on the real textures without the user having to hit
/// Regenerate. The `Startup` seed is a tiny 256×256 placeholder; these bring
/// in the aspect-matched full textures.
fn auto_regen_startup(
    mut frame: Local<u32>,
    mut jobs: ResMut<NoiseJobs>,
    graphs: Res<NoiseGraphs>,
    orbitals: Query<&Orbital>,
) {
    *frame += 1;
    let surface = match *frame {
        4 => NoiseSurface::Floor,
        5 => NoiseSurface::Back,
        6 => NoiseSurface::Wall,
        _ => return,
    };
    let Some(orb) = orbitals.iter().next() else {
        return;
    };
    let graph = graphs.get(surface).clone();
    dispatch_job(jobs.as_mut(), surface, orb, graph);
}

fn poll_generation_jobs(
    mut jobs: ResMut<NoiseJobs>,
    mut images: ResMut<Assets<Image>>,
    mut textures: Option<ResMut<NoiseTextures>>,
) {
    let receivers = jobs
        .receivers
        .get_mut()
        .expect("NoiseJobs mutex poisoned");
    let mut still_pending = Vec::with_capacity(receivers.len());
    for rx in receivers.drain(..) {
        match rx.try_recv() {
            Ok(result) => {
                if let Some(textures) = textures.as_mut() {
                    let new_image = build_image(result.pixels, result.size);
                    let new_handle = images.add(new_image);
                    let old_handle = textures.get(result.surface).clone();
                    images.remove(&old_handle);
                    match result.surface {
                        NoiseSurface::Floor => textures.floor = new_handle,
                        NoiseSurface::Back => textures.back = new_handle,
                        NoiseSurface::Wall => textures.wall = new_handle,
                    }
                }
            }
            Err(TryRecvError::Empty) => still_pending.push(rx),
            Err(TryRecvError::Disconnected) => {}
        }
    }
    *receivers = still_pending;
}
