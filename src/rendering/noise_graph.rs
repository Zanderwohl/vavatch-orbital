//! Layer-graph procedural texture data model + evaluator.
//!
//! Bevy-free on purpose: `LayerGraph` is `Clone + Send + 'static` so we can
//! hand it to a `std::thread::spawn` worker for full-resolution generation
//! without any lifetimes.
//!
//! Contract:
//!   - `layers[0]` is the OUTPUT.
//!   - `Mix` inputs must reference some other layer; input 0 is disallowed
//!     (would recurse into the output). Self-reference and cycles produce
//!     opaque black at eval time.
//!   - Everything is a pure function of `(&LayerGraph, SampleParams)`, so
//!     scrubbing / regeneration is deterministic and repeatable.

use std::hash::{Hash, Hasher};

use noise::{NoiseFn, Simplex};

use crate::rendering::noise_texture::NoiseSurface;

// ---- Data model ---------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendMode {
    Add,
    Subtract,
    Multiply,
    Burn,
    Dodge,
    Blend,
}

impl BlendMode {
    pub const ALL: [BlendMode; 6] = [
        BlendMode::Add,
        BlendMode::Subtract,
        BlendMode::Multiply,
        BlendMode::Burn,
        BlendMode::Dodge,
        BlendMode::Blend,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BlendMode::Add => "Add",
            BlendMode::Subtract => "Subtract",
            BlendMode::Multiply => "Multiply",
            BlendMode::Burn => "Burn",
            BlendMode::Dodge => "Dodge",
            BlendMode::Blend => "Blend",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GradientAxis {
    U,
    V,
}

impl GradientAxis {
    pub fn label(self) -> &'static str {
        match self {
            GradientAxis::U => "U",
            GradientAxis::V => "V",
        }
    }
}

#[derive(Clone, Debug)]
pub enum LayerOp {
    Color {
        rgba: [f32; 4],
    },
    /// HSL blend from `a` at t=0 to `b` at t=1 along `axis`. Alpha lerps
    /// linearly. Hue takes the shortest arc.
    Gradient {
        a: [f32; 4],
        b: [f32; 4],
        axis: GradientAxis,
    },
    Noise {
        frequency: f32,
        seed_offset: u32,
    },
    Mix {
        mode: BlendMode,
        a: u32,
        b: u32,
        /// Only consulted for `BlendMode::Blend` (0 = all A, 1 = all B).
        factor: f32,
    },
    /// Gradient-map / palette lookup. `value` provides a per-pixel `t` (Rec.709
    /// luma of its output, clamped to `[0, 1]`). We then sample `color` at
    /// `(t * (W-1), 0)` — treating `color` as a 1D palette across the U axis of
    /// the output. A U-axis `Gradient` used as `color` therefore acts as a
    /// natural palette; other layers work but read only their top row.
    Map {
        value: u32,
        color: u32,
    },
}

impl LayerOp {
    pub fn category_label(&self) -> &'static str {
        match self {
            LayerOp::Color { .. } => "Color",
            LayerOp::Gradient { .. } => "Gradient",
            LayerOp::Noise { .. } => "Noise",
            LayerOp::Mix { .. } => "Mix",
            LayerOp::Map { .. } => "Map",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub op: LayerOp,
}

#[derive(Clone, Debug, Default)]
pub struct LayerGraph {
    pub layers: Vec<Layer>,
}

/// Cheap stable hash of the whole graph, used by the preview cache to know
/// when it must re-run the evaluator. Not cryptographic; collisions just
/// mean a preview refresh gets skipped once.
pub fn hash_graph(g: &LayerGraph) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (g.layers.len() as u64).hash(&mut h);
    for layer in &g.layers {
        match &layer.op {
            LayerOp::Color { rgba } => {
                0u8.hash(&mut h);
                for c in rgba {
                    c.to_bits().hash(&mut h);
                }
            }
            LayerOp::Gradient { a, b, axis } => {
                1u8.hash(&mut h);
                for c in a.iter().chain(b.iter()) {
                    c.to_bits().hash(&mut h);
                }
                axis.hash(&mut h);
            }
            LayerOp::Noise {
                frequency,
                seed_offset,
            } => {
                2u8.hash(&mut h);
                frequency.to_bits().hash(&mut h);
                seed_offset.hash(&mut h);
            }
            LayerOp::Mix {
                mode,
                a,
                b,
                factor,
            } => {
                3u8.hash(&mut h);
                mode.hash(&mut h);
                a.hash(&mut h);
                b.hash(&mut h);
                factor.to_bits().hash(&mut h);
            }
            LayerOp::Map { value, color } => {
                4u8.hash(&mut h);
                value.hash(&mut h);
                color.hash(&mut h);
            }
        }
    }
    h.finish()
}

// ---- Reorder / delete remap --------------------------------------------

/// Move `from` to slot `to_before` (both in `[0, len]`), remapping all
/// mixer input indices so they still reference the same logical layers.
pub fn reorder(g: &mut LayerGraph, from: usize, to_before: usize) {
    if from >= g.layers.len() {
        return;
    }
    // No-op if the drop position wouldn't actually move anything.
    if from == to_before || from + 1 == to_before {
        return;
    }
    let layer = g.layers.remove(from);
    let dest = if to_before > from {
        to_before - 1
    } else {
        to_before
    };
    g.layers.insert(dest.min(g.layers.len()), layer);
    let remap = |old: u32| -> u32 {
        let old = old as usize;
        (if old == from {
            dest
        } else if from < old && old <= dest {
            old - 1
        } else if dest <= old && old < from {
            old + 1
        } else {
            old
        }) as u32
    };
    for l in &mut g.layers {
        remap_inputs(&mut l.op, &remap);
    }
}

/// Remove layer at `i` and rewrite mixer inputs: refs > i shift down by 1,
/// refs == i become 0 (which then renders black — visible alert).
pub fn delete(g: &mut LayerGraph, i: usize) {
    if i >= g.layers.len() {
        return;
    }
    g.layers.remove(i);
    let remap = |old: u32| -> u32 {
        let old = old as usize;
        (if old == i {
            0
        } else if old > i {
            old - 1
        } else {
            old
        }) as u32
    };
    for l in &mut g.layers {
        remap_inputs(&mut l.op, &remap);
    }
}

fn remap_inputs(op: &mut LayerOp, remap: &impl Fn(u32) -> u32) {
    match op {
        LayerOp::Mix { a, b, .. } => {
            *a = remap(*a);
            *b = remap(*b);
        }
        LayerOp::Map { value, color } => {
            *value = remap(*value);
            *color = remap(*color);
        }
        _ => {}
    }
}

// ---- Starter graphs -----------------------------------------------------

/// Default per-surface graph.
/// - Floor: gradient-map of `(Noise − Gradient(black→white))` through a
///   blue→green color palette.
/// - Back/Wall: `Multiply(Noise, Color(tint))` (the pre-Map default).
pub fn starter_graph(s: NoiseSurface) -> LayerGraph {
    match s {
        NoiseSurface::Floor => LayerGraph {
            layers: vec![
                Layer {
                    op: LayerOp::Map { value: 1, color: 4 },
                },
                Layer {
                    op: LayerOp::Mix {
                        mode: BlendMode::Subtract,
                        a: 2,
                        b: 3,
                        factor: 0.5,
                    },
                },
                Layer {
                    op: LayerOp::Noise {
                        frequency: 6.0e-8,
                        seed_offset: 0,
                    },
                },
                Layer {
                    op: LayerOp::Gradient {
                        a: [0.0, 0.0, 0.0, 1.0],
                        b: [1.0, 1.0, 1.0, 1.0],
                        axis: GradientAxis::U,
                    },
                },
                Layer {
                    op: LayerOp::Gradient {
                        a: [0.0 / 255.0, 53.0 / 255.0, 205.0 / 255.0, 1.0],
                        b: [0.0 / 255.0, 92.0 / 255.0, 31.0 / 255.0, 1.0],
                        axis: GradientAxis::U,
                    },
                },
            ],
        },
        NoiseSurface::Back | NoiseSurface::Wall => LayerGraph {
            layers: vec![
                Layer {
                    op: LayerOp::Mix {
                        mode: BlendMode::Blend,
                        a: 1,
                        b: 4,
                        factor: 0.80,
                    },
                },
                Layer {
                    op: LayerOp::Mix {
                        mode: BlendMode::Multiply,
                        a: 2,
                        b: 3,
                        factor: 0.5,
                    },
                },
                Layer {
                    op: LayerOp::Noise {
                        frequency: 1.0e-8,
                        seed_offset: 0,
                    },
                },
                Layer {
                    op: LayerOp::Color {
                        rgba: [192.0 / 255.0, 192.0 / 255.0, 192.0 / 255.0, 1.0],
                    },
                },
                Layer {
                    op: LayerOp::Map { value: 5, color: 6 },
                },
                Layer {
                    op: LayerOp::Noise {
                        frequency: 5.0e-7,
                        seed_offset: 0,
                    },
                },
                Layer {
                    op: LayerOp::Gradient {
                        a: [175.0 / 255.0, 175.0 / 255.0, 175.0 / 255.0, 1.0],
                        b: [149.0 / 255.0, 149.0 / 255.0, 149.0 / 255.0, 1.0],
                        axis: GradientAxis::U,
                    },
                },
            ],
        },
    }
}

// ---- Evaluator ----------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct SampleParams {
    pub size: (u32, u32),
    /// World meters per output pixel along (u, v). For the wrapping U axis
    /// this is `circumference / width_px`; for V, `surface_width / height_px`.
    pub meters_per_px: (f64, f64),
    pub seed: u32,
}

/// Render `out_index` at the given resolution. Returns RGBA8 (sRGB) tightly
/// packed. Invalid input references (index 0, self, out-of-bounds, cycles)
/// resolve to opaque black.
pub fn evaluate_rgba8(g: &LayerGraph, out_index: usize, p: SampleParams) -> Vec<u8> {
    let (w, h) = p.size;
    let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
    if g.layers.is_empty() || out_index >= g.layers.len() {
        return pixels;
    }

    // Scratch stacks reused per pixel — allocated once.
    let n = g.layers.len();
    let mut cache: Vec<Option<[f32; 4]>> = vec![None; n];
    let mut in_progress: Vec<bool> = vec![false; n];

    for y in 0..h {
        for x in 0..w {
            // Reset per-pixel scratch. `fill` is fast on Vec<Option<_>>.
            for c in cache.iter_mut() {
                *c = None;
            }
            for f in in_progress.iter_mut() {
                *f = false;
            }
            let sample = SamplePoint {
                x,
                y,
                w,
                h,
                mpx: p.meters_per_px.0,
                mpy: p.meters_per_px.1,
            };
            let rgba = eval(g, out_index, &sample, p.seed, &mut cache, &mut in_progress);
            let base = ((y * w + x) * 4) as usize;
            pixels[base] = to_u8(rgba[0]);
            pixels[base + 1] = to_u8(rgba[1]);
            pixels[base + 2] = to_u8(rgba[2]);
            pixels[base + 3] = to_u8(rgba[3]);
        }
    }
    pixels
}

struct SamplePoint {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    mpx: f64,
    mpy: f64,
}

impl SamplePoint {
    fn sx_m(&self) -> f64 {
        self.x as f64 * self.mpx
    }
    fn sy_m(&self) -> f64 {
        self.y as f64 * self.mpy
    }
}

fn eval(
    g: &LayerGraph,
    idx: usize,
    p: &SamplePoint,
    seed: u32,
    cache: &mut [Option<[f32; 4]>],
    in_progress: &mut [bool],
) -> [f32; 4] {
    if idx >= g.layers.len() {
        return [0.0; 4];
    }
    if let Some(v) = cache[idx] {
        return v;
    }
    if in_progress[idx] {
        // Cycle — opaque black.
        return [0.0, 0.0, 0.0, 1.0];
    }
    in_progress[idx] = true;

    let rgba = match &g.layers[idx].op {
        LayerOp::Color { rgba } => *rgba,
        LayerOp::Gradient { a, b, axis } => {
            let t = match axis {
                GradientAxis::U => {
                    if p.w <= 1 {
                        0.0
                    } else {
                        p.x as f32 / (p.w - 1) as f32
                    }
                }
                GradientAxis::V => {
                    if p.h <= 1 {
                        0.0
                    } else {
                        p.y as f32 / (p.h - 1) as f32
                    }
                }
            };
            hsl_lerp_srgba(*a, *b, t)
        }
        LayerOp::Noise {
            frequency,
            seed_offset,
        } => {
            let simplex = Simplex::new(seed.wrapping_add(*seed_offset));
            let sx = p.sx_m() * *frequency as f64;
            let sy = p.sy_m() * *frequency as f64;
            let n = (simplex.get([sx, sy]) as f32 * 0.5 + 0.5).clamp(0.0, 1.0);
            [n, n, n, 1.0]
        }
        LayerOp::Mix {
            mode,
            a,
            b,
            factor,
        } => {
            let ca = eval_input(g, *a, idx, p, seed, cache, in_progress);
            let cb = eval_input(g, *b, idx, p, seed, cache, in_progress);
            mix(ca, cb, *mode, *factor)
        }
        LayerOp::Map { value, color } => {
            let val = eval_input(g, *value, idx, p, seed, cache, in_progress);
            let t = luma(val).clamp(0.0, 1.0);
            let max_x = p.w.saturating_sub(1);
            let lookup_x = (t * max_x as f32).round().clamp(0.0, max_x as f32) as u32;
            let lookup = SamplePoint {
                x: lookup_x,
                y: 0,
                w: p.w,
                h: p.h,
                mpx: p.mpx,
                mpy: p.mpy,
            };
            // The outer cache/in_progress belong to `p`, not `lookup`, so we
            // can't share them for the color subtree. Fresh scratch — with
            // this layer marked in-progress to block a cycle back through us.
            let n = g.layers.len();
            let mut sub_cache = vec![None; n];
            let mut sub_ip = vec![false; n];
            sub_ip[idx] = true;
            eval_input(g, *color, idx, &lookup, seed, &mut sub_cache, &mut sub_ip)
        }
    };

    in_progress[idx] = false;
    cache[idx] = Some(rgba);
    rgba
}

fn eval_input(
    g: &LayerGraph,
    input: u32,
    self_idx: usize,
    p: &SamplePoint,
    seed: u32,
    cache: &mut [Option<[f32; 4]>],
    in_progress: &mut [bool],
) -> [f32; 4] {
    let i = input as usize;
    // Layer 0 is the output and cannot be an input. Self-reference disallowed.
    if input == 0 || i == self_idx {
        return [0.0, 0.0, 0.0, 1.0];
    }
    eval(g, i, p, seed, cache, in_progress)
}

fn mix(a: [f32; 4], b: [f32; 4], mode: BlendMode, factor: f32) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    for i in 0..3 {
        out[i] = match mode {
            BlendMode::Add => a[i] + b[i],
            BlendMode::Subtract => a[i] - b[i],
            BlendMode::Multiply => a[i] * b[i],
            // Burn = 1 - (1-a) / b  (guard b==0 → black)
            BlendMode::Burn => {
                if b[i] <= 1e-6 {
                    0.0
                } else {
                    1.0 - ((1.0 - a[i]) / b[i]).min(1.0)
                }
            }
            // Dodge = a / (1-b)  (guard b==1 → white)
            BlendMode::Dodge => {
                let denom = 1.0 - b[i];
                if denom <= 1e-6 {
                    1.0
                } else {
                    (a[i] / denom).min(1.0)
                }
            }
            BlendMode::Blend => a[i] + (b[i] - a[i]) * factor,
        };
    }
    // Alpha always lerps; using the factor for Blend, average for the rest.
    out[3] = match mode {
        BlendMode::Blend => a[3] + (b[3] - a[3]) * factor,
        _ => (a[3] + b[3]) * 0.5,
    };
    for c in &mut out {
        *c = c.clamp(0.0, 1.0);
    }
    out
}

fn to_u8(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Rec.709 luma — treats grayscale (R=G=B) as itself and weights colored
/// pixels perceptually. Used by `Map` to derive `t` from a value input.
fn luma(rgba: [f32; 4]) -> f32 {
    0.2126 * rgba[0] + 0.7152 * rgba[1] + 0.0722 * rgba[2]
}

// ---- HSL blending -------------------------------------------------------

/// Interpolate two sRGB colors in HSL, taking the shortest hue arc.
/// Alpha lerps linearly.
pub fn hsl_lerp_srgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let (ah, as_, al) = rgb_to_hsl(a[0], a[1], a[2]);
    let (bh, bs, bl) = rgb_to_hsl(b[0], b[1], b[2]);

    let mut dh = bh - ah;
    if dh > 0.5 {
        dh -= 1.0;
    } else if dh < -0.5 {
        dh += 1.0;
    }
    let mut h = ah + dh * t;
    h = h.rem_euclid(1.0);
    let s = as_ + (bs - as_) * t;
    let l = al + (bl - al) * t;
    let (r, g, bch) = hsl_to_rgb(h, s, l);
    [r, g, bch, a[3] + (b[3] - a[3]) * t]
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let delta = max - min;
    if delta.abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / delta + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s.abs() < 1e-6 {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    (
        hue_component(p, q, h + 1.0 / 3.0),
        hue_component(p, q, h),
        hue_component(p, q, h - 1.0 / 3.0),
    )
}

fn hue_component(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}
