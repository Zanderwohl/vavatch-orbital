//! Procedurally-generated tiling noise textures for the three fragment
//! materials (floor / back / wall).
//!
//! Each surface gets one `Image` handle stored in the `NoiseTextures` resource.
//! Generation runs on a background thread (`std::thread::spawn`) because the
//! full-resolution textures are large; the result is polled each frame and the
//! image data is written back into the existing handle so materials don't need
//! to be re-bound.
//!
//! Two flavors:
//!   - **Regenerate**: full-resolution texture whose aspect matches the target
//!     surface (`width_px / height_px = circumference / surface_width`), so
//!     noise features look isotropic when applied.
//!   - **Preview**: a small square generated from the same source noise for
//!     quick iteration on parameters.
//!
//! Both use the same deterministic seed and one layer of 2D simplex. Tinting
//! per-surface makes the three textures visually distinct while iterating.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageSampler, ImageSamplerDescriptor};
use bevy::image::ImageAddressMode;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy_egui::{EguiTextureHandle, EguiUserTextures};
use noise::{NoiseFn, Simplex};

use crate::simulation::orbital::Orbital;

pub const NOISE_SEED: u32 = 0xC0DE_D00D;
/// Half-cycles of noise per meter along the surface. Tune here for feature
/// size on the ring.
pub const NOISE_FREQUENCY_PER_METER: f64 = 5e-7;
/// Height (V) resolution in pixels for the floor/back textures.
const FLOOR_V_RES: u32 = 32;
/// Height (V) resolution in pixels for the wall texture. Wall is a
/// long, thin strip; fewer V pixels keeps the total size sane.
const WALL_V_RES: u32 = 16;
/// Preview textures are always square.
pub const PREVIEW_SIZE: u32 = 256;
/// Hard limit on either texture dimension. Matches the common wgpu / D3D12 /
/// Metal `max_texture_dimension_2d` of 16384; going larger fails at
/// `Device::create_texture` with "Dimension … exceeds the limit of 16384".
/// The wall's true aspect (~4880:1) blows past this, so its U axis clamps
/// and the noise ends up stretched around the ring. Fine as a starting point;
/// a proper fix would tile the texture across multiple UV wraps.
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

    /// Distinctive tint so it's obvious which texture landed on which face.
    fn tint(self) -> [f32; 3] {
        match self {
            NoiseSurface::Floor => [1.0, 0.45, 0.35],
            NoiseSurface::Back => [0.4, 0.55, 1.0],
            NoiseSurface::Wall => [0.5, 1.0, 0.55],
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
            // Wall goes from ring's outer edge to wall top; slanted by the
            // widening amount. Length along the slant:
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

/// Chooses U/V pixel counts so that the aspect ratio matches the surface
/// (features look isotropic on the ring when the UV rect maps to 1x-around).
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

// ---- Generation ----------------------------------------------------------

/// A single completed generation job.
pub struct GenerationResult {
    pub surface: NoiseSurface,
    pub size: (u32, u32),
    /// RGBA8 tightly packed pixels.
    pub pixels: Vec<u8>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GenerationKind {
    Full,
    Preview,
}

fn generate_pixels(
    surface: NoiseSurface,
    size: (u32, u32),
    metrics: SurfaceMetrics,
    kind: GenerationKind,
    seed: u32,
) -> Vec<u8> {
    let (w, h) = size;
    let simplex = Simplex::new(seed);
    let tint = surface.tint();

    // Frequency-per-meter → pixels per noise cycle. Preview is 1:1 with a
    // fixed-per-pixel step so the same feature scale is visible in the small
    // preview without needing to match the full-texture layout.
    let (dx, dy) = match kind {
        GenerationKind::Full => (
            metrics.circumference_m / w as f64,
            metrics.width_m / h as f64,
        ),
        GenerationKind::Preview => {
            let step = 1.0 / NOISE_FREQUENCY_PER_METER / PREVIEW_SIZE as f64;
            (step, step)
        }
    };

    let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        for x in 0..w {
            let sx = x as f64 * dx * NOISE_FREQUENCY_PER_METER;
            let sy = y as f64 * dy * NOISE_FREQUENCY_PER_METER;
            // Simplex 2D returns roughly [-1, 1]; remap to [0, 1] as
            // brightness.
            let n = (simplex.get([sx, sy]) as f32 * 0.5 + 0.5).clamp(0.0, 1.0);
            let base = ((y * w + x) * 4) as usize;
            pixels[base] = (n * tint[0] * 255.0) as u8;
            pixels[base + 1] = (n * tint[1] * 255.0) as u8;
            pixels[base + 2] = (n * tint[2] * 255.0) as u8;
            pixels[base + 3] = 255;
        }
    }
    pixels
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
    // Repeat wrap so U seams don't look bad even if aspect doesn't match
    // perfectly, and so V outside [0,1] doesn't clamp weirdly if UVs drift.
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

// ---- Resource + jobs -----------------------------------------------------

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
            .add_systems(Startup, init_noise_textures)
            .add_systems(Update, poll_generation_jobs);
    }
}

fn init_noise_textures(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut egui_textures: ResMut<EguiUserTextures>,
    orbitals: Query<&Orbital>,
) {
    // Fall back to Orbital::default() if the orbital hasn't spawned yet; the
    // scene startup ordering makes this reliable in practice, but the fallback
    // keeps init unconditional.
    let orb = orbitals.iter().next().cloned().unwrap_or_default();

    let mut make = |s: NoiseSurface| -> Handle<Image> {
        // Startup uses a small preview-sized texture so the app launches
        // quickly. The user can trigger Regenerate to get the full resolution.
        let size = (PREVIEW_SIZE, PREVIEW_SIZE);
        let metrics = metrics_for(s, &orb);
        let pixels = generate_pixels(s, size, metrics, GenerationKind::Preview, NOISE_SEED);
        let handle = images.add(build_image(pixels, size));
        egui_textures.add_image(EguiTextureHandle::Strong(handle.clone()));
        handle
    };

    let textures = NoiseTextures {
        floor: make(NoiseSurface::Floor),
        back: make(NoiseSurface::Back),
        wall: make(NoiseSurface::Wall),
    };
    commands.insert_resource(textures);
}

/// Dispatch a generation job on a background thread. Returns immediately;
/// the main thread polls the receiver in `poll_generation_jobs`.
pub fn dispatch_job(
    jobs: &mut NoiseJobs,
    surface: NoiseSurface,
    orb: &Orbital,
    kind: GenerationKind,
) {
    let size = match kind {
        GenerationKind::Full => full_size_for(surface, orb),
        GenerationKind::Preview => (PREVIEW_SIZE, PREVIEW_SIZE),
    };
    let metrics = metrics_for(surface, orb);
    let (tx, rx) = mpsc::channel();
    jobs.receivers.get_mut().expect("NoiseJobs mutex poisoned").push(rx);
    std::thread::spawn(move || {
        let pixels = generate_pixels(surface, size, metrics, kind, NOISE_SEED);
        // Ignore send errors — receiver may have been dropped if the app is
        // shutting down.
        let _ = tx.send(GenerationResult {
            surface,
            size,
            pixels,
        });
    });
}

fn poll_generation_jobs(
    mut jobs: ResMut<NoiseJobs>,
    mut images: ResMut<Assets<Image>>,
    mut egui_textures: ResMut<EguiUserTextures>,
    mut textures: Option<ResMut<NoiseTextures>>,
) {
    // Drain any results that are ready this frame. We rebuild the receiver
    // list only for those still pending, so completed channels drop cleanly.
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
                    egui_textures
                        .add_image(EguiTextureHandle::Strong(new_handle.clone()));
                    // Free the old egui id + image asset.
                    let old_handle = textures.get(result.surface).clone();
                    egui_textures.remove_image(&old_handle);
                    images.remove(&old_handle);
                    match result.surface {
                        NoiseSurface::Floor => textures.floor = new_handle,
                        NoiseSurface::Back => textures.back = new_handle,
                        NoiseSurface::Wall => textures.wall = new_handle,
                    }
                }
            }
            Err(TryRecvError::Empty) => still_pending.push(rx),
            Err(TryRecvError::Disconnected) => {
                // Worker crashed or was dropped; nothing to apply.
            }
        }
    }
    *receivers = still_pending;
}
