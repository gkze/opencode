//! Interactive New Session OpenCode wordmark:
//! - **Blueprint Trace entrance:** fast (`660 ms`) architectural stroke-draw across the 8 SVG paths
//!   (`splash::wordmark_shape`) that cross-fades cleanly into the resting `78×14` pitch blocks.
//! - **Tactile Relief hover & click ripple:** damped spring pin elevation, subtle crisp shadow,
//!   and luminance lift on pointer hover/click across the `78×14` grid.
//!
//! Zero overhead at rest: while `State::Idle`, `Box<Live>` is dropped, `poll` schedules no wakes
//! (`0 fps`), and `draft_region` renders the static 40-rect `egg::view::wordmark` unchanged.
//! Yields immediately to `features/egg` whenever the Easter egg takes over the letters, and
//! respects `reduced_motion`.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;
use std::time::Duration;

use opencode_kernel::Slot;
use rune::machine::Effects;
use rune::time::Instant;
use rune::{Anim, Color, Direction, El, Phase, PointerButton, PointerEvent, Shape, Transition, Tx, canvas, el};

use crate::palette::Pal;
use crate::{App, Route};

const COLS: usize = 78;
const ROWS: usize = 14;
const STEP_INTERVAL: Duration = Duration::from_millis(16);

const TRACE_MS: f32 = 440.0;
const FADE_START_MS: f32 = 280.0;
const ENTRANCE_TOTAL_MS: f32 = 660.0;
const RIPPLE_LIFE_SECS: f32 = 1.1;
const MAX_RIPPLES: usize = 4;

const HOVER_RADIUS: f32 = 9.5;
const HOVER_RADIUS_SQ: f32 = HOVER_RADIUS * HOVER_RADIUS;
const STIFFNESS: f32 = 175.0;
const DAMPING: f32 = 18.0;
const REST_ENERGY: f32 = 0.015;

/// Exact `78×14` wordmark pitch grid matching `features/egg/src/pins/mod.rs`:
/// `1` = recessed counter shadow, `2` = "open", `3` = "code".
const GRID: [&str; ROWS] = [
    "..................................................................33..........",
    "..................................................................33..........",
    "22222222..22222222..22222222..222222....33333333..33333333..33333333..33333333",
    "22222222..22222222..22222222..222222....33333333..33333333..33333333..33333333",
    "22....22..22....22..22....22..22....22..33........33....33..33....33..33....33",
    "22....22..22....22..22....22..22....22..33........33....33..33....33..33....33",
    "22111122..22111122..22222222..22111122..33111111..33111133..33111133..33333333",
    "22111122..22111122..22222222..22111122..33111111..33111133..33111133..33333333",
    "22111122..22111122..22111111..22111122..33111111..33111133..33111133..33111111",
    "22111122..22111122..22111111..22111122..33111111..33111133..33111133..33111111",
    "22222222..22222222..22222222..22111122..33333333..33333333..33333333..33333333",
    "22222222..22222222..22222222..22111122..33333333..33333333..33333333..33333333",
    "..........22..................................................................",
    "..........22..................................................................",
];

#[derive(Clone, Copy)]
struct CellDef {
    col: u8,
    row: u8,
    counter: bool,
}

fn cell_defs() -> &'static [CellDef] {
    static DEFS: OnceLock<Box<[CellDef]>> = OnceLock::new();
    DEFS.get_or_init(|| {
        let mut out = Vec::with_capacity(512);
        for (r, line) in GRID.iter().enumerate() {
            for (c, b) in line.bytes().enumerate() {
                if b == b'.' {
                    continue;
                }
                out.push(CellDef { col: c as u8, row: r as u8, counter: b == b'1' });
            }
        }
        out.into_boxed_slice()
    })
}

#[derive(Clone, Copy, Default)]
struct CellPhys {
    lift: f32,
    v_lift: f32,
    dx: f32,
    dy: f32,
    v_dx: f32,
    v_dy: f32,
    lum: f32,
    v_lum: f32,
}

#[derive(Clone, Copy)]
struct Ripple {
    x: f32,
    y: f32,
    started: Instant,
    power: f32,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Pointer {
    #[default]
    Outside,
    Inside {
        x: f32,
        y: f32,
    },
}

struct Live {
    entrance_started: Option<Instant>,
    pointer: Pointer,
    ripples: Vec<Ripple>,
    cells: Box<[CellPhys]>,
    last_step: Instant,
    frame: u64,
}

impl Live {
    fn new(now: Instant, entrance_started: Option<Instant>, pointer: Pointer, frame: u64) -> Box<Self> {
        Box::new(Self {
            entrance_started,
            pointer,
            ripples: Vec::new(),
            cells: vec![CellPhys::default(); cell_defs().len()].into_boxed_slice(),
            last_step: now,
            frame,
        })
    }
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Active(Box<Live>),
}

#[derive(Clone, Copy)]
enum Event {
    EnterDraft { now: Instant, reduced_motion: bool },
    PointerMove { x: f32, y: f32, now: Instant, reduced_motion: bool },
    PointerLeave,
    Click { x: f32, y: f32, now: Instant, reduced_motion: bool },
    Tick { now: Instant, reduced_motion: bool },
    Reset,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    WakeAfter(Duration),
    Repaint,
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn step_physics(live: &mut Live, now: Instant, pitch: f32) -> bool {
    let dt = now.saturating_duration_since(live.last_step).as_secs_f32().clamp(1.0 / 240.0, 1.0 / 30.0);
    live.last_step = now;

    live.ripples.retain(|r| now.saturating_duration_since(r.started).as_secs_f32() <= RIPPLE_LIFE_SECS);

    let defs = cell_defs();
    let inv_pitch = if pitch > 0.0 { 1.0 / pitch } else { 1.0 / 7.0 };
    let pointer_cell = match live.pointer {
        Pointer::Inside { x, y } => Some((x * inv_pitch, y * inv_pitch)),
        Pointer::Outside => None,
    };

    let mut energy = 0.0f32;
    for (cell, def) in live.cells.iter_mut().zip(defs.iter()) {
        let cx = f32::from(def.col) + 0.5;
        let cy = f32::from(def.row) + 0.5;

        let mut target_lift = 0.0f32;
        let mut target_dx = 0.0f32;
        let mut target_dy = 0.0f32;
        let mut target_lum = 0.0f32;

        if let Some((px, py)) = pointer_cell {
            let dx = cx - px;
            let dy = cy - py;
            let d2 = dx * dx + dy * dy;
            if d2 < HOVER_RADIUS_SQ {
                let dist = d2.sqrt();
                let u = 1.0 - dist / HOVER_RADIUS;
                let falloff = u * u;
                target_lift = falloff;
                target_lum = falloff * 0.36;
                let norm = if dist > 0.001 { 1.0 / dist } else { 0.0 };
                let tilt = falloff * 0.22 * pitch;
                target_dx = dx * norm * tilt;
                target_dy = dy * norm * tilt;
            }
        }

        for rip in &live.ripples {
            let age = now.saturating_duration_since(rip.started).as_secs_f32();
            let wave_r = age * 46.0;
            let dist = (cx - rip.x).hypot(cy - rip.y);
            let band = (dist - wave_r).abs();
            if band < 3.4 {
                let env = (1.0 - band / 3.4) * (-age * 2.6).exp() * rip.power;
                target_lum = target_lum.max(env * 0.55);
                target_lift += env * 0.75;
            }
        }

        let a_lift = (target_lift - cell.lift) * STIFFNESS - cell.v_lift * DAMPING;
        cell.v_lift += a_lift * dt;
        cell.lift += cell.v_lift * dt;

        let a_dx = (target_dx - cell.dx) * STIFFNESS - cell.v_dx * DAMPING;
        cell.v_dx += a_dx * dt;
        cell.dx += cell.v_dx * dt;

        let a_dy = (target_dy - cell.dy) * STIFFNESS - cell.v_dy * DAMPING;
        cell.v_dy += a_dy * dt;
        cell.dy += cell.v_dy * dt;

        let a_lum = (target_lum - cell.lum) * (STIFFNESS * 0.9) - cell.v_lum * (DAMPING * 0.95);
        cell.v_lum += a_lum * dt;
        cell.lum += cell.v_lum * dt;

        energy += cell.lift.abs()
            + cell.v_lift.abs()
            + cell.dx.abs()
            + cell.dy.abs()
            + cell.v_dx.abs()
            + cell.v_dy.abs()
            + cell.lum.abs()
            + cell.v_lum.abs();
    }

    energy > REST_ENERGY || !live.ripples.is_empty() || live.pointer != Pointer::Outside
}

/// Pure transition function for the interactive New Session wordmark state machine.
fn step(state: &mut State, frame_seq: &mut u64, pitch: f32, event: Event) -> Effects<Effect> {
    let next_frame = |seq: &mut u64| {
        *seq = seq.wrapping_add(1).max(1);
        *seq
    };
    match event {
        Event::Reset => match state {
            State::Idle => Effects::none(),
            State::Active(_) => {
                *state = State::Idle;
                Effects::one(Effect::Repaint)
            }
        },
        Event::EnterDraft { now, reduced_motion } => {
            if reduced_motion {
                return step(state, frame_seq, pitch, Event::Reset);
            }
            let f = next_frame(frame_seq);
            *state = State::Active(Live::new(now, Some(now), Pointer::Outside, f));
            Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
        }
        Event::PointerMove { x, y, now, reduced_motion } => {
            if reduced_motion {
                return Effects::none();
            }
            match state {
                State::Idle => {
                    let f = next_frame(frame_seq);
                    *state = State::Active(Live::new(now, None, Pointer::Inside { x, y }, f));
                    Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
                }
                State::Active(live) => {
                    live.pointer = Pointer::Inside { x, y };
                    Effects::one(Effect::WakeAfter(STEP_INTERVAL))
                }
            }
        }
        Event::PointerLeave => match state {
            State::Idle => Effects::none(),
            State::Active(live) => {
                live.pointer = Pointer::Outside;
                Effects::one(Effect::WakeAfter(STEP_INTERVAL))
            }
        },
        Event::Click { x, y, now, reduced_motion } => {
            if reduced_motion {
                return Effects::none();
            }
            let inv_pitch = if pitch > 0.0 { 1.0 / pitch } else { 1.0 / 7.0 };
            let rip = Ripple { x: x * inv_pitch, y: y * inv_pitch, started: now, power: 1.35 };
            match state {
                State::Idle => {
                    let f = next_frame(frame_seq);
                    let mut live = Live::new(now, None, Pointer::Inside { x, y }, f);
                    live.ripples.push(rip);
                    *state = State::Active(live);
                    Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
                }
                State::Active(live) => {
                    if live.ripples.len() >= MAX_RIPPLES {
                        live.ripples.remove(0);
                    }
                    live.ripples.push(rip);
                    Effects::one(Effect::WakeAfter(STEP_INTERVAL))
                }
            }
        }
        Event::Tick { now, reduced_motion } => {
            if reduced_motion {
                return step(state, frame_seq, pitch, Event::Reset);
            }
            let State::Active(live) = state else {
                return Effects::none();
            };
            let entrance_active = match live.entrance_started {
                Some(started) => {
                    let ms = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
                    if ms < ENTRANCE_TOTAL_MS {
                        true
                    } else {
                        live.entrance_started = None;
                        false
                    }
                }
                None => false,
            };
            let physics_active = step_physics(live, now, pitch);
            if entrance_active || physics_active {
                live.frame = next_frame(frame_seq);
                Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
            } else {
                *state = State::Idle;
                Effects::one(Effect::Repaint)
            }
        }
    }
}

struct Inner {
    state: State,
    last_draft_tab: Option<u64>,
    pitch: f32,
    frame_seq: u64,
}

impl Default for Inner {
    fn default() -> Self {
        Self { state: State::Idle, last_draft_tab: None, pitch: 7.0, frame_seq: 0 }
    }
}

/// Per-window interactive wordmark state stored in `opencode_kernel::StateSlots` (zero `struct App` fields).
#[derive(Default)]
pub(crate) struct Wordmark {
    inner: RefCell<Inner>,
}

pub(crate) static WORDMARK: Slot<Wordmark> = Slot::new();

fn hash_tab_id(id: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

fn egg_owns_letters(s: &App) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        s.kernel
            .slots
            .untracked(&crate::egg::EGG)
            .live
            .as_deref()
            .is_some_and(|l| l.page.flat != crate::egg::Flat::Page)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = s;
        false
    }
}

fn apply_event(s: &App, event: Event, tx: &mut Tx) -> bool {
    let Some(slot) = s.kernel.slots.try_untracked(&WORDMARK) else {
        return false;
    };
    let effects = {
        let mut inner = slot.inner.borrow_mut();
        let pitch = inner.pitch;
        let mut seq = inner.frame_seq;
        let eff = step(&mut inner.state, &mut seq, pitch, event);
        inner.frame_seq = seq;
        eff
    };
    let mut repaint = false;
    for eff in effects {
        match eff {
            Effect::WakeAfter(dur) => tx.wake_after(dur),
            Effect::Repaint => repaint = true,
        }
    }
    repaint
}

/// Narrow stamp included in `draft_region` inputs (`0` at rest so the region stays a cache hit).
pub(super) fn stamp(s: &App) -> u64 {
    let Some(slot) = s.kernel.slots.try_untracked(&WORDMARK) else {
        return 0;
    };
    match &slot.inner.borrow().state {
        State::Idle => 0,
        State::Active(live) => live.frame,
    }
}

/// Per-frame poll advancing the Blueprint Trace entrance and Tactile Relief spring physics.
/// Returns `false` and schedules zero wakes while `State::Idle`.
pub(crate) fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let Some(slot) = s.kernel.slots.try_untracked(&WORDMARK) else {
        return false;
    };
    let draft_hash = match rune::Tracked::untracked(&s.route) {
        Route::Draft(id) if !s.settings_open() => Some(hash_tab_id(id)),
        _ => None,
    };
    let Some(tab_hash) = draft_hash else {
        slot.inner.borrow_mut().last_draft_tab = None;
        return apply_event(s, Event::Reset, tx);
    };
    if egg_owns_letters(s) {
        return apply_event(s, Event::Reset, tx);
    }

    let reduced_motion = s.effective_reduced_motion_now();
    let is_new_draft = {
        let mut inner = slot.inner.borrow_mut();
        if inner.last_draft_tab == Some(tab_hash) {
            false
        } else {
            inner.last_draft_tab = Some(tab_hash);
            true
        }
    };

    if is_new_draft {
        let splash_revealed = s
            .kernel
            .slots
            .try_untracked(&super::splash::SPLASH)
            .is_none_or(|sp| sp.is_revealed());
        if splash_revealed && !reduced_motion {
            return apply_event(s, Event::EnterDraft { now: Instant::now(), reduced_motion }, tx);
        }
        return false;
    }

    let is_active = matches!(slot.inner.borrow().state, State::Active(_));
    if !is_active {
        return false;
    }
    apply_event(s, Event::Tick { now: Instant::now(), reduced_motion }, tx)
}

fn mix_u8(a: u8, b: u8, t: f32) -> u8 {
    (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round().clamp(0.0, 255.0) as u8
}

fn mix_color(a: Color, b: Color, t: f32, alpha: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::srgb_u8(
        mix_u8((a.r * 255.0).round() as u8, (b.r * 255.0).round() as u8, t),
        mix_u8((a.g * 255.0).round() as u8, (b.g * 255.0).round() as u8, t),
        mix_u8((a.b * 255.0).round() as u8, (b.b * 255.0).round() as u8, t),
    )
    .alpha(alpha.clamp(0.0, 1.0))
}

fn wordmark_palette(p: &Pal) -> (Color, Color, Color, Color, f32, f32, Color, Color) {
    let hex = |h: &str| rune::color::hex(h).unwrap_or(Color::BLACK);
    if p.theme == 0 && p.dark {
        (
            hex("#7e7e7e"),
            hex("#eeeeee"),
            hex("#343434"),
            hex("#969696"),
            0.16,
            0.16,
            Color::srgb_u8(238, 238, 238).alpha(0.32),
            Color::BLACK.alpha(0.55),
        )
    } else if p.theme == 0 {
        (
            hex("#8f8f8f"),
            hex("#1f1f1f"),
            hex("#8f8f8f"),
            hex("#5f5f5f"),
            0.16,
            0.048,
            Color::srgb_u8(31, 31, 31).alpha(0.28),
            Color::BLACK.alpha(0.16),
        )
    } else {
        (
            p.standard.icon,
            p.text,
            p.standard.icon,
            p.muted,
            0.16,
            0.048,
            p.icon_faint.alpha(p.icon_faint.a * 0.5),
            Color::BLACK.alpha(if p.dark { 0.45 } else { 0.16 }),
        )
    }
}

fn build_fx_el(live: &Live, p: &Pal, pitch: f32) -> El {
    let stage_w = COLS as f32 * pitch;
    let stage_h = ROWS as f32 * pitch;
    let (stem_base, stem_bright, weak_base, weak_bright, base_a, weak_a, stroke_color, shadow_color) =
        wordmark_palette(p);

    let (fill_alpha, trace_info) = match live.entrance_started {
        Some(started) => {
            let elapsed = Instant::now().saturating_duration_since(started).as_secs_f32() * 1000.0;
            let trace_t = ease_out_cubic(elapsed / TRACE_MS);
            let fill_t = ease_out_cubic((elapsed - FADE_START_MS) / (ENTRANCE_TOTAL_MS - FADE_START_MS));
            (fill_t, Some((trace_t, (1.0 - fill_t).clamp(0.0, 1.0))))
        }
        None => (1.0, None),
    };

    let defs = cell_defs();
    let mut grid = Shape::with_capacity(defs.len() + 64).view_box(stage_w, stage_h);

    if fill_alpha > 0.001 {
        // Draw recessed counters first, then primary stems so Tactile Relief layers cleanly.
        for pass in 0..2 {
            let want_counter = pass == 0;
            for (cell, def) in live.cells.iter().zip(defs.iter()) {
                if def.counter != want_counter {
                    continue;
                }
                let lum_t = cell.lum.clamp(0.0, 1.0);
                let lift_px = cell.lift * pitch * 0.42;
                let base_x = f32::from(def.col) * pitch;
                let base_y = f32::from(def.row) * pitch;

                if cell.lift > 0.04 {
                    let sh_a = (cell.lift * 0.35 * fill_alpha).min(0.45) * shadow_color.a;
                    grid = grid.rounded_rect_corners(
                        [(base_x + lift_px * 0.45).round(), (base_y + lift_px * 0.65).round(), pitch, pitch],
                        [0.0; 4],
                        shadow_color.alpha(sh_a),
                    );
                }

                let (c0, c1, a0, boost) = if want_counter {
                    (weak_base, weak_bright, weak_a, 0.28)
                } else {
                    (stem_base, stem_bright, base_a, 0.58)
                };
                let alpha = ((a0 + lum_t * boost) * fill_alpha).min(0.95);
                let color = mix_color(c0, c1, lum_t, alpha);

                let (x, y) = if cell.dx.abs() < 0.05 && cell.dy.abs() < 0.05 && lift_px.abs() < 0.05 {
                    (base_x, base_y)
                } else {
                    (base_x + cell.dx, base_y + cell.dy - lift_px)
                };
                grid = grid.rounded_rect_corners([x, y, pitch, pitch], [0.0; 4], color);
            }
        }
    }

    let mut stage = el()
        .size(stage_w, stage_h)
        .dir(Direction::Ltr)
        .transition(Transition::none())
        .child(canvas(grid).absolute(0.0, 0.0).size(stage_w, stage_h).dir(Direction::Ltr));

    if let Some((trace_t, stroke_opacity)) = trace_info
        && stroke_opacity > 0.001
    {
        let trace = super::splash::wordmark_shape(stroke_color, trace_t);
        stage = stage.child(
            canvas(trace)
                .key("wordmark-trace")
                .absolute(0.0, 0.0)
                .size(stage_w, stage_h)
                .dir(Direction::Ltr)
                .opacity(stroke_opacity)
                .opacity_motion(Anim::INSTANT),
        );
    }

    stage
}

/// Renders the New Session wordmark with Blueprint Trace entrance and Tactile Relief hover/click,
/// delegating seamlessly to `egg::view::wordmark` at rest and whenever the Easter egg is active.
pub(super) fn render(s: &App, p: &Pal, width: f32, top: Option<f32>) -> El {
    let w = f64::from(if width > 0.0 { width } else { 1280.0 });
    let span = 0.8 * (w - 48.0).min(720.0);
    let content = (w - 48.0).min(880.0);
    let bx = 24.0 + (w - 48.0 - content) / 2.0 + (content - span) / 2.0;
    let by = f64::from(top.unwrap_or(0.0));
    let bh = span * 42.0 / 234.0;
    let pitch = (span / COLS as f64).round().max(3.0);
    let stage_w = (pitch * COLS as f64) as f32;
    let stage_h = (pitch * ROWS as f64) as f32;
    let sx = (bx + (span - pitch * COLS as f64) / 2.0).round();
    let sy = (by + (bh - pitch * ROWS as f64) / 2.0).round();
    let row_stage_x = ((content - span) / 2.0 + (sx - bx)) as f32;
    let row_stage_y = (sy - by) as f32;

    let pitch_f32 = pitch as f32;
    let fx = s.kernel.slots.try_untracked(&WORDMARK).and_then(|slot| {
        let mut inner = slot.inner.borrow_mut();
        inner.pitch = pitch_f32;
        if egg_owns_letters(s) {
            return None;
        }
        match &inner.state {
            State::Idle => None,
            State::Active(live) => Some(build_fx_el(live, p, pitch_f32)),
        }
    });

    let row = crate::egg::view::wordmark(s, p, width, top, p.dark, fx);
    row.preserve_focus_on_press(true)
        .on_pointer_move_local(move |s: &mut App, e: PointerEvent, tx: &mut Tx| {
            if egg_owns_letters(s) {
                return;
            }
            let lx = e.x - row_stage_x;
            let ly = e.y - row_stage_y;
            let inside = lx >= 0.0 && lx <= stage_w && ly >= 0.0 && ly <= stage_h;
            let now = Instant::now();
            let reduced_motion = s.effective_reduced_motion_now();
            let ev = if inside {
                Event::PointerMove { x: lx, y: ly, now, reduced_motion }
            } else {
                Event::PointerLeave
            };
            apply_event(s, ev, tx);
        })
        .on_hover_change(|s: &mut App, inside, tx: &mut Tx| {
            if !inside {
                apply_event(s, Event::PointerLeave, tx);
            }
        })
        .on_drag(move |s: &mut App, d, tx: &mut Tx| {
            if d.phase != Phase::Down || tx.button() != PointerButton::Primary || egg_owns_letters(s) {
                return;
            }
            let lx = d.x - row_stage_x;
            let ly = d.y - row_stage_y;
            if lx >= 0.0 && lx <= stage_w && ly >= 0.0 && ly <= stage_h {
                let reduced_motion = s.effective_reduced_motion_now();
                apply_event(s, Event::Click { x: lx, y: ly, now: Instant::now(), reduced_motion }, tx);
            }
        })
}