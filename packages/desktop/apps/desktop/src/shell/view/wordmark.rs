//! Interactive New Session OpenCode wordmark:
//! - **Blueprint Trace entrance:** fast (`660 ms`) architectural stroke-draw across the 8 SVG paths
//!   (`splash::wordmark_shape`) that cross-fades cleanly into the resting `78×14` pitch blocks.
//! - **Tactile Relief hover & click ripple:** damped spring pin elevation, subtle crisp shadow,
//!   and luminance lift on pointer hover/click across the `78×14` grid.
//!
//! Zero overhead at rest: while `State::OffDraft` or `State::Idle`, `Box<Live>` is dropped, `poll`
//! schedules no wakes (`0 fps`), and `draft_region` renders the static 40-rect `egg::view::wordmark`
//! unchanged. Once a stationary hover converges (`State::HoverSettled`), physics settles cleanly to
//! `0 Hz` with a stable stamp and zero `draft_page` rebuilds. Yields immediately to `features/egg`
//! whenever the Easter egg takes over the letters, and respects `reduced_motion`.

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
        for (r, line) in crate::egg::pins::GRID.iter().enumerate() {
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

/// Scale-invariant spring state per occupied cell (`dx`/`dy` are in pitch units).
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
    col: f32,
    row: f32,
    started: Instant,
    power: f32,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Pointer {
    #[default]
    Outside,
    Inside {
        col: f32,
        row: f32,
    },
}

#[derive(Clone, Copy)]
enum Entrance {
    None,
    Tracing {
        started: Instant,
        elapsed_ms: f32,
    },
}

struct Live {
    entrance: Entrance,
    pointer: Pointer,
    ripples: Vec<Ripple>,
    cells: Box<[CellPhys]>,
    last_step: Instant,
    frame: u64,
}

impl Live {
    fn new(now: Instant, entrance: Entrance, pointer: Pointer, frame: u64) -> Box<Self> {
        Box::new(Self {
            entrance,
            pointer,
            ripples: Vec::new(),
            cells: vec![CellPhys::default(); cell_defs().len()].into_boxed_slice(),
            last_step: now,
            frame,
        })
    }

    fn push_ripple(&mut self, col: f32, row: f32, now: Instant) {
        if self.ripples.len() >= MAX_RIPPLES {
            self.ripples.remove(0);
        }
        self.ripples.push(Ripple { col, row, started: now, power: 1.35 });
    }
}

#[derive(Default)]
enum State {
    #[default]
    OffDraft,
    Idle {
        tab: u64,
    },
    Animating {
        tab: u64,
        live: Box<Live>,
    },
    HoverSettled {
        tab: u64,
        live: Box<Live>,
    },
}

impl State {
    fn tab(&self) -> Option<u64> {
        match *self {
            Self::OffDraft => None,
            Self::Idle { tab } | Self::Animating { tab, .. } | Self::HoverSettled { tab, .. } => Some(tab),
        }
    }

    fn has_fx(&self) -> bool {
        matches!(self, Self::Animating { .. } | Self::HoverSettled { .. })
    }
}

#[derive(Clone, Copy)]
enum Event {
    SyncRoute {
        draft: Option<u64>,
        splash_revealed: bool,
        egg_owns: bool,
        now: Instant,
        reduced_motion: bool,
    },
    PointerMove {
        tab: u64,
        col: f32,
        row: f32,
        now: Instant,
        reduced_motion: bool,
    },
    PointerLeave {
        now: Instant,
    },
    Click {
        tab: u64,
        col: f32,
        row: f32,
        now: Instant,
        reduced_motion: bool,
    },
    Tick {
        now: Instant,
        reduced_motion: bool,
    },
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

fn step_physics(live: &mut Live, now: Instant) -> bool {
    let dt = now.saturating_duration_since(live.last_step).as_secs_f32().clamp(1.0 / 240.0, 1.0 / 30.0);
    live.last_step = now;

    live.ripples.retain(|r| now.saturating_duration_since(r.started).as_secs_f32() <= RIPPLE_LIFE_SECS);

    let defs = cell_defs();
    let pointer_cell = match live.pointer {
        Pointer::Inside { col, row } => Some((col, row)),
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
                let tilt = falloff * 0.22;
                target_dx = dx * norm * tilt;
                target_dy = dy * norm * tilt;
            }
        }

        for rip in &live.ripples {
            let age = now.saturating_duration_since(rip.started).as_secs_f32();
            let wave_r = age * 46.0;
            let dist = (cx - rip.col).hypot(cy - rip.row);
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

        energy += (target_lift - cell.lift).abs()
            + cell.v_lift.abs()
            + (target_dx - cell.dx).abs()
            + (target_dy - cell.dy).abs()
            + cell.v_dx.abs()
            + cell.v_dy.abs()
            + (target_lum - cell.lum).abs()
            + cell.v_lum.abs();
    }

    energy > REST_ENERGY || !live.ripples.is_empty()
}

/// Pure transition function for the interactive New Session wordmark state machine.
fn step(state: &mut State, frame_seq: &mut u64, event: Event) -> Effects<Effect> {
    let next_frame = |seq: &mut u64| {
        *seq = seq.wrapping_add(1).max(1);
        *seq
    };
    match event {
        Event::SyncRoute { draft: None, .. } => {
            let had_fx = state.has_fx();
            *state = State::OffDraft;
            if had_fx { Effects::one(Effect::Repaint) } else { Effects::none() }
        }
        Event::SyncRoute { draft: Some(tab), splash_revealed, egg_owns, now, reduced_motion } => {
            if state.tab() != Some(tab) {
                let had_fx = state.has_fx();
                if !egg_owns && splash_revealed && !reduced_motion {
                    let f = next_frame(frame_seq);
                    let entrance = Entrance::Tracing { started: now, elapsed_ms: 0.0 };
                    *state = State::Animating { tab, live: Live::new(now, entrance, Pointer::Outside, f) };
                    return Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL));
                }
                *state = State::Idle { tab };
                return if had_fx { Effects::one(Effect::Repaint) } else { Effects::none() };
            }
            if (egg_owns || reduced_motion) && state.has_fx() {
                *state = State::Idle { tab };
                return Effects::one(Effect::Repaint);
            }
            Effects::none()
        }
        Event::PointerMove { tab, col, row, now, reduced_motion } => {
            if reduced_motion {
                return if state.has_fx() {
                    *state = State::Idle { tab };
                    Effects::one(Effect::Repaint)
                } else {
                    Effects::none()
                };
            }
            let target = Pointer::Inside { col, row };
            match std::mem::take(state) {
                State::OffDraft | State::Idle { .. } => {
                    let f = next_frame(frame_seq);
                    *state = State::Animating { tab, live: Live::new(now, Entrance::None, target, f) };
                    Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
                }
                State::Animating { tab: cur_tab, mut live } => {
                    live.pointer = target;
                    *state = State::Animating { tab: cur_tab, live };
                    Effects::one(Effect::WakeAfter(STEP_INTERVAL))
                }
                State::HoverSettled { tab: cur_tab, mut live } => {
                    if live.pointer == target {
                        *state = State::HoverSettled { tab: cur_tab, live };
                        return Effects::none();
                    }
                    live.pointer = target;
                    live.last_step = now;
                    *state = State::Animating { tab: cur_tab, live };
                    Effects::one(Effect::WakeAfter(STEP_INTERVAL))
                }
            }
        }
        Event::PointerLeave { now } => match std::mem::take(state) {
            State::OffDraft => Effects::none(),
            State::Idle { tab } => {
                *state = State::Idle { tab };
                Effects::none()
            }
            State::Animating { tab, mut live } => {
                let was_inside = live.pointer != Pointer::Outside;
                live.pointer = Pointer::Outside;
                *state = State::Animating { tab, live };
                if was_inside { Effects::one(Effect::WakeAfter(STEP_INTERVAL)) } else { Effects::none() }
            }
            State::HoverSettled { tab, mut live } => {
                live.pointer = Pointer::Outside;
                live.last_step = now;
                *state = State::Animating { tab, live };
                Effects::one(Effect::WakeAfter(STEP_INTERVAL))
            }
        },
        Event::Click { tab, col, row, now, reduced_motion } => {
            if reduced_motion {
                return if state.has_fx() {
                    *state = State::Idle { tab };
                    Effects::one(Effect::Repaint)
                } else {
                    Effects::none()
                };
            }
            match std::mem::take(state) {
                State::OffDraft | State::Idle { .. } => {
                    let f = next_frame(frame_seq);
                    let mut live = Live::new(now, Entrance::None, Pointer::Inside { col, row }, f);
                    live.push_ripple(col, row, now);
                    *state = State::Animating { tab, live };
                    Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
                }
                State::Animating { tab: cur_tab, mut live } => {
                    live.push_ripple(col, row, now);
                    *state = State::Animating { tab: cur_tab, live };
                    Effects::one(Effect::WakeAfter(STEP_INTERVAL))
                }
                State::HoverSettled { tab: cur_tab, mut live } => {
                    live.push_ripple(col, row, now);
                    live.last_step = now;
                    *state = State::Animating { tab: cur_tab, live };
                    Effects::one(Effect::WakeAfter(STEP_INTERVAL))
                }
            }
        }
        Event::Tick { now, reduced_motion } => {
            if !matches!(state, State::Animating { .. }) {
                return Effects::none();
            }
            let State::Animating { tab, mut live } = std::mem::take(state) else {
                return Effects::none();
            };
            if reduced_motion {
                *state = State::Idle { tab };
                return Effects::one(Effect::Repaint);
            }
            let entrance_active = match &mut live.entrance {
                Entrance::Tracing { started, elapsed_ms } => {
                    let ms = now.saturating_duration_since(*started).as_secs_f32() * 1000.0;
                    if ms < ENTRANCE_TOTAL_MS {
                        *elapsed_ms = ms;
                        true
                    } else {
                        live.entrance = Entrance::None;
                        false
                    }
                }
                Entrance::None => false,
            };
            let physics_active = step_physics(&mut live, now);
            if entrance_active || physics_active {
                live.frame = next_frame(frame_seq);
                *state = State::Animating { tab, live };
                Effects::two(Effect::Repaint, Effect::WakeAfter(STEP_INTERVAL))
            } else if live.pointer != Pointer::Outside {
                *state = State::HoverSettled { tab, live };
                Effects::none()
            } else {
                *state = State::Idle { tab };
                Effects::one(Effect::Repaint)
            }
        }
    }
}

#[derive(Default)]
struct Inner {
    state: State,
    frame_seq: u64,
}

/// Per-window interactive wordmark state stored in `opencode_kernel::StateSlots` (zero `struct App` fields).
#[derive(Default)]
pub(crate) struct Wordmark {
    inner: RefCell<Inner>,
}

impl Wordmark {
    /// True while Blueprint Trace entrance, click ripples, or spring return are actively ticking.
    pub(crate) fn is_active(&self) -> bool {
        matches!(self.inner.borrow().state, State::Animating { .. })
    }
}

pub(crate) static WORDMARK: Slot<Wordmark> = Slot::new();

pub(crate) fn is_active(s: &App) -> bool {
    s.kernel.slots.try_untracked(&WORDMARK).is_some_and(Wordmark::is_active)
}

fn hash_tab_id(id: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

fn draft_tab(s: &App) -> Option<u64> {
    match rune::Tracked::untracked(&s.route) {
        Route::Draft(id) if !s.settings_open() => Some(hash_tab_id(id)),
        _ => None,
    }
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
        let mut seq = inner.frame_seq;
        let eff = step(&mut inner.state, &mut seq, event);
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

/// Narrow stamp included in `draft_region` inputs (`0` at rest, stable while hover-settled).
pub(super) fn stamp(s: &App) -> u64 {
    let Some(slot) = s.kernel.slots.try_untracked(&WORDMARK) else {
        return 0;
    };
    match &slot.inner.borrow().state {
        State::OffDraft | State::Idle { .. } => 0,
        State::Animating { live, .. } | State::HoverSettled { live, .. } => live.frame,
    }
}

/// Per-frame poll advancing the Blueprint Trace entrance and Tactile Relief spring physics.
/// Returns `false` and schedules zero wakes while `OffDraft`, `Idle`, or `HoverSettled`.
pub(crate) fn poll(s: &mut App, tx: &mut Tx) -> bool {
    if s.kernel.slots.try_untracked(&WORDMARK).is_none() {
        return false;
    }
    let draft = draft_tab(s);
    let egg_owns = draft.is_some() && egg_owns_letters(s);
    let reduced_motion = s.effective_reduced_motion_now();
    let splash_revealed = s
        .kernel
        .slots
        .try_untracked(&super::splash::SPLASH)
        .is_none_or(|sp| sp.is_revealed());
    let now = Instant::now();
    let synced = apply_event(
        s,
        Event::SyncRoute { draft, splash_revealed, egg_owns, now, reduced_motion },
        tx,
    );
    if synced || draft.is_none() || egg_owns || !is_active(s) {
        return synced;
    }
    apply_event(s, Event::Tick { now, reduced_motion }, tx)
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
    let (stem_base, weak_base) = crate::egg::view::letter_colors(p);
    let (base_a, weak_a) = (stem_base.a * 0.16, weak_base.a * 0.16);
    let (stem_bright, weak_bright, stroke_color, shadow_color) = match (p.theme, p.dark) {
        (0, true) => (
            hex("#eeeeee"),
            hex("#969696"),
            Color::srgb_u8(238, 238, 238).alpha(0.32),
            Color::BLACK.alpha(0.55),
        ),
        (0, false) => (
            hex("#1f1f1f"),
            hex("#5f5f5f"),
            Color::srgb_u8(31, 31, 31).alpha(0.28),
            Color::BLACK.alpha(0.16),
        ),
        (_, _) => (
            p.text,
            p.muted,
            p.icon_faint.alpha(p.icon_faint.a * 0.5),
            Color::BLACK.alpha(if p.dark { 0.45 } else { 0.16 }),
        ),
    };
    (stem_base, stem_bright, weak_base, weak_bright, base_a, weak_a, stroke_color, shadow_color)
}

fn build_fx_el(live: &Live, p: &Pal, pitch: f32) -> El {
    let stage_w = COLS as f32 * pitch;
    let stage_h = ROWS as f32 * pitch;
    let (stem_base, stem_bright, weak_base, weak_bright, base_a, weak_a, stroke_color, shadow_color) =
        wordmark_palette(p);

    let (fill_alpha, trace_info) = match live.entrance {
        Entrance::Tracing { elapsed_ms, .. } => {
            let trace_t = ease_out_cubic(elapsed_ms / TRACE_MS);
            let fill_t = ease_out_cubic((elapsed_ms - FADE_START_MS) / (ENTRANCE_TOTAL_MS - FADE_START_MS));
            (fill_t, Some((trace_t, (1.0 - fill_t).clamp(0.0, 1.0))))
        }
        Entrance::None => (1.0, None),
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
                let dx_px = cell.dx * pitch;
                let dy_px = cell.dy * pitch;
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

                let (x, y) = if dx_px.abs() < 0.05 && dy_px.abs() < 0.05 && lift_px.abs() < 0.05 {
                    (base_x, base_y)
                } else {
                    (base_x + dx_px, base_y + dy_px - lift_px)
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
/// Strictly read-only and deterministic: reads `WORDMARK` via shared borrow with zero clock reads.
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
    let inv_pitch = 1.0 / pitch_f32;
    let fx = if egg_owns_letters(s) {
        None
    } else {
        s.kernel.slots.try_untracked(&WORDMARK).and_then(|slot| {
            let inner = slot.inner.borrow();
            match &inner.state {
                State::OffDraft | State::Idle { .. } => None,
                State::Animating { live, .. } | State::HoverSettled { live, .. } => {
                    Some(build_fx_el(live, p, pitch_f32))
                }
            }
        })
    };

    let row = crate::egg::view::wordmark(s, p, width, top, p.dark, fx);
    row.preserve_focus_on_press(true)
        .on_pointer_move_local(move |s: &mut App, e: PointerEvent, tx: &mut Tx| {
            if egg_owns_letters(s) {
                return;
            }
            let Some(tab) = draft_tab(s) else {
                return;
            };
            let lx = e.x - row_stage_x;
            let ly = e.y - row_stage_y;
            let inside = lx >= 0.0 && lx <= stage_w && ly >= 0.0 && ly <= stage_h;
            let now = Instant::now();
            let ev = if inside {
                Event::PointerMove {
                    tab,
                    col: lx * inv_pitch,
                    row: ly * inv_pitch,
                    now,
                    reduced_motion: s.effective_reduced_motion_now(),
                }
            } else {
                Event::PointerLeave { now }
            };
            apply_event(s, ev, tx);
        })
        .on_hover_change(|s: &mut App, inside, tx: &mut Tx| {
            if !inside {
                apply_event(s, Event::PointerLeave { now: Instant::now() }, tx);
            }
        })
        .on_drag(move |s: &mut App, d, tx: &mut Tx| {
            if d.phase != Phase::Down || tx.button() != PointerButton::Primary || egg_owns_letters(s) {
                return;
            }
            let Some(tab) = draft_tab(s) else {
                return;
            };
            let lx = d.x - row_stage_x;
            let ly = d.y - row_stage_y;
            if lx >= 0.0 && lx <= stage_w && ly >= 0.0 && ly <= stage_h {
                let reduced_motion = s.effective_reduced_motion_now();
                apply_event(
                    s,
                    Event::Click {
                        tab,
                        col: lx * inv_pitch,
                        row: ly * inv_pitch,
                        now: Instant::now(),
                        reduced_motion,
                    },
                    tx,
                );
            }
        })
}
