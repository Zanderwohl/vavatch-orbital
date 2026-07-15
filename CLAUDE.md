# CLAUDE.md — vavatch-orbital

Playground/simulator for the destruction of a Culture-style **Orbital** (Iain M. Banks). Rotating megastructure ring, ~2.2×10⁹ m radius, fragments into panels that drift off along a swept destruction line. Bevy 0.19 + egui + a custom starfield shader.

## The invariant that governs everything: time is a pure input

Every visible thing derives its position from `SimulationSettings::seconds` as a **pure function**. Nothing integrates state over frames. There are no velocity accumulators, no per-frame incremental writes to sim state, no "the ring rotated by dt this frame" style code.

Consequence: **the user can scrub `sim.seconds` forward and backward freely** — including negative values — and the whole scene will be exactly what it was at that moment in absolute time.

Any code you add that touches sim-driven rendering (fragment drift, grid fire, orbital rotation, starfield twinkle in the future) **must** be a closed-form function of `sim.seconds`. If you need randomness, hash-per-index; don't call `rand`, `Time::elapsed_secs()`, or accumulate. See `hash_u32` in `src/rendering/fragments.rs`, `src/rendering/starfield.rs`, `src/rendering/destroyed_orbital.rs` (three copies, deliberately small; feel free to unify if it comes up again).

Only `tick_simulation` in `src/simulation/mod.rs` writes to `sim.seconds`, and only as `+= time.delta_secs() * time_scale` in `FixedUpdate` when `sim.playing`.

## Scale — two different things share the word

- **`sim.scale`** (`SimulationSettings::scale`, f32): multiplier from simulation meters to Bevy world units. Default `1.0 / 2.2e10`, meaning the 2.2×10⁹ m Orbital radius becomes 0.1 world units.
- **The Scale window slider** (key `2`): shows `1 / sim.scale` (i.e. the *divisor*), range `2.2e9 ..= 2.2e12`, log. UI writes `sim.scale = 1.0 / divisor`.

Simulation coords are in **meters**. Orbital radius = 2.2e9 m. Grid cell size = 1e9 m. Destruction defaults are in sim seconds (start = 300, end = 300 + 4h).

The `SimulationTransform(Mat4)` component holds an entity's canonical sim-frame transform. `apply_simulation_transform` (in `SimUpdate::ApplyToTransforms`) composes `Mat4::from_scale(sim.scale) * sim_transform.0` into its `Transform` each frame. Systems that write sim-space transforms belong in `SimUpdate::WriteSimTransforms`, which is `.chain()`ed before Apply.

**Not everything routes through `SimulationTransform`.** Fragments (`src/rendering/fragments.rs`) bypass it entirely — they compute their transforms in world-inertial space and multiply by `sim.scale` directly. This is deliberate: fragments are pinned (don't rotate with the ring; the user asked for that), so routing them through the orbital's rotating `SimulationTransform` would cancel out with extra math.

## Coordinate system

Right-handed, Y-up in Bevy convention. **The Orbital's axis of rotation is +Z** — it spins like a wheel. Hoops are in XY planes at various Z offsets. Fragments are pinned; the ring's rotation (computed by `update_orbital_sim_transforms`) is not applied to the fragments visually anymore, but is still computed and stored on the orbital entity's `SimulationTransform`.

The camera is an **orbit control** around the world origin: `yaw` (around Y), `pitch` (around X), `distance`. Distance zoom is **exponential-continuous** (integrated `d(distance)/ds = -k · distance` → `distance *= exp(-k·Δs)`), symmetric and chunking-independent. See `camera_orbit` at `src/rendering/camera.rs`.

## Module map

```
src/
  main.rs                 App, DefaultPlugins, ClearColor::BLACK
  scene.rs                Startup spawn (grid, orbital, sun); ShowSunLine + sun-direction gizmo
  simulation/
    mod.rs                SimulationSettings, SimulationTransform, SimUpdate SystemSet
    orbital.rs            Orbital component, angular_velocity, orientation_at, OrbitalPlugin
                            (writes sim rotation into SimulationTransform each frame)
    destruction.rs        Destruction component (start_time, end_time, columns)
  rendering/
    mod.rs                RenderingPlugin composes:
    camera.rs             Orbit camera + Hdr + exponential zoom + cursor grab
    grid.rs               Grid component + gizmo; ShowGrid toggle
    orbital.rs            LEGACY intact_gizmo — plugin no longer registered, but
                          the file lives on because destroyed_orbital.rs imports
                          ORBITAL_COLOR from it. Has #![allow(dead_code)] at top.
    destroyed_orbital.rs  grid_fire gizmo only (sweep line was removed)
    fragments.rs          8192 fragment mesh entities; the visual heart of the sim
    starfield.rs          Custom Material, HYG billboard shader, B-V color, randomized sky
  ui/
    mod.rs                egui windows: Time (key 1), Scale (key 2)
```

## Fragment architecture (the biggest thing)

The orbital's inner surface is tiled: `Destruction { columns: 1024 }` × 2 sides × 2 faces (floor + wall) × 2 (front + back) = **8192 mesh entities**. Each has:
- Its own `Mesh` with vertices in **face-local** coords (corner − centroid).
- One of three shared `Handle<StandardMaterial>`s (`floor`, `wall`, `outer_shell`), currently all rough steel.
- UVs baked so `U = θ/2π` across the ring and `V = 0..1` across the ring width (floor) or ring-edge-to-wall-top (wall).
- Front vs back are separate meshes with reversed winding + flipped normals so future different textures on the "outside" of the shell work without restructuring.

`update_fragment_transforms` is **guarded on `sim.is_changed()`** because writing to `Transform` on 8192 entities every frame cascades into GlobalTransform propagation and render-instance re-upload — a real ~1ms/frame cost when nothing has changed. **Do not remove that guard.** If you need to force an update, mutate the resource.

`spawn_fragments` computes the attached-state transform inline and spawns each fragment at its correct position immediately — do not rely on `update_fragment_transforms` to run "first" to place them. That was a bug once already.

## Starfield

Custom `Material` (`StarfieldMaterial`), one shared mesh, one entity, `NoFrustumCulling`. Per-star data (position, color, brightness, size factor) lives in **custom mesh vertex attributes** (not a storage buffer). Uniform is 16 bytes: `star_count, brightness, star_radius_min, star_radius_max` (all f32/u32).

The shader (`assets/shaders/starfield.wgsl`) treats star direction as a **direction vector** (`w=0` in the view transform), so it's translation-invariant — the mesh's world position doesn't matter, and the field looks correct from any camera position. It **discards depth-write** so scene geometry occludes stars naturally.

**Do not reuse `Mesh::ATTRIBUTE_COLOR`** for per-star color. Bevy's prepass pipeline inspects that attribute and enables a `VERTEX_COLORS` shader-def which injects a `@location(7)` varying into auto-generated pipelines and breaks the custom vertex layout. We use `ATTRIBUTE_STAR_COLOR` (a fresh `MeshVertexAttribute` with a unique hex ID) specifically to avoid this. The comment on it explains why. Any per-star attribute you add: pick a fresh unique hex, don't reuse builtins.

Star positions are **randomized per-index** via `random_unit_dir(i)` — deterministic wang-hash → uniform-on-sphere. The user requested "same stars, alien sky" (real HYG magnitudes and colors, but no visible Orion). The CSV's `ra_hours` and `dec_deg` columns are read but currently discarded; kept for a future "real sky" toggle.

## Data pipeline

`assets/catalogs/hygdata_v42_dist_sort.csv` and `hygdata_v42_mag_sort.csv` are copied verbatim from the sibling project `~/RustroverProjects/rusty-space`. `scripts/merge_star_catalogs.py` dedupes them by HYG `id`, drops the Sun and rows missing `ci`, and writes the trimmed runtime catalog `assets/catalogs/stars.csv` with columns `ra_hours,dec_deg,mag,ci`. Re-run the script (`python3 scripts/merge_star_catalogs.py`) after touching the source CSVs; the Rust side reads only the trimmed output.

## Bevy 0.19 gotchas we hit

- `Hdr` is a Component from `bevy::camera::Hdr` (moved out of `bevy_render` in 0.18) — **not in `bevy::prelude`**. Explicit import required.
- `DirectionalLight::shadow_maps_enabled` (renamed from `shadows_enabled` sometime around 0.18).
- `WindowResolution: From<(u32, u32)>` but **not** `From<(f32, f32)>` — cast literals explicitly.
- `RenderPipelineDescriptor::depth_stencil.depth_write_enabled` is `Option<bool>`, not `bool` (`Some(false)` to disable).
- `Assets::get_mut(&handle)` returns a wrapper that must be bound `let mut m = ...` (or `if let Some(mut m) = ...`) — the deref chain needs mut on the binding.
- No `*Bundle` types — spawn tuples of components. `Camera3d` + `Transform` (no `Camera3dBundle`), `Mesh3d(h)` + `MeshMaterial3d(h)` (no `PbrBundle`).
- Cursor grab lives on the `CursorOptions` component (0.18+), not on `Window.cursor`.
- WGSL bind groups use `@group(#{MATERIAL_BIND_GROUP})` (preprocessor token) — not literal `@group(2)`. `Material2d` still uses literal `@group(2)`.
- View bindings: `#import bevy_pbr::mesh_view_bindings::view` for 3D materials, `bevy_sprite::mesh2d_view_bindings::view` for 2D.

## egui / bevy_egui 0.41 gotchas

- UI systems **must** run in the `EguiPrimaryContextPass` schedule, not `Update`. Multi-pass mode is default in 0.41; systems in `Update` will silently not render. See `src/ui/mod.rs`.
- `EguiPlugin::default()` — the old `enable_multipass_for_primary_context` field is deprecated.
- `ctx_mut()` now returns `Result<&mut egui::Context, _>`, so UI systems return `Result` and use `?`.
- Checking whether egui owns keyboard focus: `ctx_mut()?.egui_wants_keyboard_input()` — note the `egui_` prefix. `wants_keyboard_input()` alone won't compile in bevy_egui's context.
- **`egui::Slider::add_contents` unconditionally rewrites the value every render when `SliderClamping::Always` (the default)**. Combined with `fixed_decimals(n)`, this rounds any sub-precision value to zero on every frame. If your slider value is being written to by another system (e.g. simulation tick), use `.clamping(SliderClamping::Edits)` — clamps/rounds only during actual user interaction. This bit us once, and it's very confusing to debug because the slider "just doesn't advance." `DragValue` doesn't have this problem by default when created without a range.

## Performance patterns

- **Change detection guards on expensive systems**. `update_fragment_transforms` (8192 entities) and `sync_starfield_uniform` both `if !res.is_changed() { return; }`. When adding a heavy per-frame system that reads sim state, do the same.
- **Do not call `Assets::get_mut(&handle)`** unless you actually intend to change the asset. `get_mut` marks the asset dirty, triggering re-extraction and GPU re-upload. Even if you write the same value, the round-trip runs.
- **`Transform` writes are not free**. Each cascades to `GlobalTransform` propagation and render-instance re-upload. Only write when the value would actually change (or gate the whole system).
- Optimization already applied: `sync_starfield_uniform` guards on `settings.is_changed()`. `update_fragment_transforms` guards on `sim.is_changed()`. Do not remove.

## System sets and ordering

`SimUpdate::WriteSimTransforms` → `SimUpdate::ApplyToTransforms` are `.chain()`ed in `Update`. Systems that write to `SimulationTransform` (e.g. `update_orbital_sim_transforms`) belong in the first set; `apply_simulation_transform` reads them and writes `Transform` in the second.

Fragments and the starfield **do not** go through this pipeline — they use `sim.scale` directly. Their update systems just run in `Update` unordered (and gated on change detection).

## Camera invariants

- Camera is at some `look.distance` from origin (yaw/pitch orbit around origin). It **always looks at origin** — never modify `Transform::rotation` directly, always go through `CameraLook` fields so we don't accumulate quaternion drift.
- Cursor grab (Esc toggles) gates mouse look input, but the initial `Transform` is computed from `CameraLook::default()` in `spawn_camera` — so the camera is already correctly positioned before the first Esc press.
- Camera has `Hdr`. Bloom can be added by the user (Component from `bevy::post_process::bloom::Bloom`); it needs `Hdr` to work.
- Sun `Transform` rotation drives light direction: `sun.back()` (Bevy `Transform::back` = +Z of local frame) is the direction toward the light. Yellow debug gizmo in `src/scene.rs` renders 100 units in that direction (in world units, ignoring `sim.scale`, so it stays visible at any zoom).

## Keybindings (see `src/ui/mod.rs` and `src/rendering/camera.rs`)

- `Esc` — toggle cursor grab. Mouse look only active when grabbed.
- `1` / `Numpad1` — toggle Time window (unless egui has keyboard focus).
- `2` / `Numpad2` — toggle Scale window (same guard). Contains: divisor slider, Sun/Grid gizmo toggles, starfield brightness.
- Scroll wheel — zoom (exponential; only when cursor grabbed).
- Mouse motion — orbit yaw/pitch (only when cursor grabbed).

## Things NOT to do

- Don't add WASD/free-fly camera code back. It was removed when the camera became orbit-only. The origin is the anchor.
- Don't integrate state over frames for anything visible. Purity of `sim.seconds` is the invariant.
- Don't put a UI system in `Update` — it must be in `EguiPrimaryContextPass`.
- Don't use `rand`. Use hash-per-index (see the three `hash_u32` copies).
- Don't spawn mesh entities without setting their `Transform` to something plausible at spawn time — updates may be gated on change detection and can miss the first frame.
- Don't add per-frame work without change-detection guards on large-entity systems.

## Reading the diff / debugging

- If fragments visually "stick" or don't move: check that `sim.is_changed()` is true. UI slider drags flag changes. `tick_simulation` in FixedUpdate flags them (~64Hz).
- If a slider "won't advance": check for `SliderClamping::Always` + `fixed_decimals` interaction. Switch to `SliderClamping::Edits` or use a `DragValue`.
- If the whole scene is invisible: the default `sim.scale` puts things at world coords < 1 unit. Camera near-plane is 0.001. Make sure camera is inside `[near, far]` at the current scale.
- If a shader change doesn't take effect: Bevy hot-reloads WGSL from `assets/`, but the material's specialize function is only called when the pipeline is created — vertex-attribute layout changes require a restart.
- `cargo run` output includes `Starfield: 659 stars` if the catalog loaded correctly. Missing that line means CSV parse failed silently.
