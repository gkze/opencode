//! T3 Code–style vertical turn timeline rail pinned to the left gutter of the chat history view.
//!
//! Renders inside its own [`RetainedRegion`] driven directly by the timeline's scroll offset so
//! active ticks stay pixel-aligned to the visible reading viewport at 120 Hz without rebuilding
//! `view::app()` or busting the timeline's retained region. Hovering any tick opens an instant
//! frosted preview card; clicking jumps directly to that turn.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use opencode_kernel::Slot;
use opencode_kit::model::Message;
use opencode_ui::palette::{Elevate as _, Pal};
use opencode_ui::style::{UI, UI_SMALL, glass_blur_active, glass_rim, settled_software};
use opencode_ui::virtual_key::with_prefixed_key;
use rune::{Anim, Curve, Cx, Easing, El, RetainedRegion, ScrollPos, Spring, Tx, col, el, row, spacer, text};
use session_view::focus::FocusExt;
use session_view::timeline::RowContent;

use crate::App;

const RAIL_LEFT: f32 = 14.0;
const RAIL_W: f32 = 20.0;
const CARD_GAP: f32 = 8.0;
const CARD_W: f32 = 268.0;
const MIN_TICK_PITCH: f32 = 6.0;
const MAX_TICK_PITCH: f32 = 9.0;
const MIN_GUTTER: f32 = 40.0;
const MAX_PREVIEW_CHARS: usize = 180;
const MAX_TICKS: usize = 80;
const SCROLL_DELTA_EPS: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnVis {
    Offscreen,
    Visible,
    Focal,
}

#[derive(Clone, Debug, PartialEq)]
struct HoveredTurn {
    session_id: String,
    prompt_id: String,
    index: usize,
    total: usize,
    in_view: bool,
    preview: String,
    tick_center_y: f32,
}

struct TurnRailScroll {
    region: RetainedRegion,
    last_y: Cell<f32>,
    last_max_y: Cell<f32>,
}

impl Default for TurnRailScroll {
    fn default() -> Self {
        Self {
            region: RetainedRegion::new(),
            last_y: Cell::new(f32::NAN),
            last_max_y: Cell::new(f32::NAN),
        }
    }
}

/// Per-window scroll-aligned retained region and hover state for the turn timeline rail.
#[derive(Default)]
pub(crate) struct TurnRailHover {
    scroll: Rc<TurnRailScroll>,
    hovered: RefCell<Option<HoveredTurn>>,
}

/// Static slot registering per-window [`TurnRailHover`] in `kernel::build`.
pub(crate) static TURN_RAIL_HOVER: Slot<TurnRailHover> = Slot::new();

struct TurnMark {
    index: usize,
    prompt_id: String,
    preview: String,
    vis: TurnVis,
}

/// Cheap scroll observer for the timeline scrollport: invalidates only the rail's [`RetainedRegion`]
/// when scroll offset or scroll range moves past `SCROLL_DELTA_EPS`.
pub(super) fn watch_scroll(s: &App) -> impl Fn(ScrollPos) + 'static {
    let scroll = s
        .kernel
        .slots
        .try_untracked(&TURN_RAIL_HOVER)
        .map(|slot| Rc::clone(&slot.scroll));
    move |pos: ScrollPos| {
        let Some(scroll) = &scroll else {
            return;
        };
        let y = if pos.offset[1].is_finite() { pos.offset[1] } else { 0.0 };
        let max_y = if pos.max[1].is_finite() { pos.max[1] } else { 0.0 };
        let moved = (y - scroll.last_y.get()).abs() >= SCROLL_DELTA_EPS
            || (max_y - scroll.last_max_y.get()).abs() >= SCROLL_DELTA_EPS
            || !scroll.last_y.get().is_finite();
        if moved {
            scroll.last_y.set(y);
            scroll.last_max_y.set(max_y);
            let _ = scroll.region.invalidate();
        }
    }
}

fn set_hovered(s: &App, next: Option<HoveredTurn>, tx: &mut Tx) {
    let Some(slot) = s.kernel.slots.try_untracked(&TURN_RAIL_HOVER) else {
        return;
    };
    let mut guard = slot.hovered.borrow_mut();
    if *guard != next {
        *guard = next;
        if slot.scroll.region.is_mounted() {
            tx.invalidate_region(slot.scroll.region.token());
        } else {
            tx.instant();
        }
    }
}

fn clear_hovered_if(s: &App, prompt_id: &str, tx: &mut Tx) {
    let Some(slot) = s.kernel.slots.try_untracked(&TURN_RAIL_HOVER) else {
        return;
    };
    let mut guard = slot.hovered.borrow_mut();
    if guard.as_ref().is_some_and(|h| h.prompt_id == prompt_id) {
        *guard = None;
        if slot.scroll.region.is_mounted() {
            tx.invalidate_region(slot.scroll.region.token());
        } else {
            tx.instant();
        }
    }
}

/// Mounts the pinned left-gutter turn timeline rail inside its dedicated [`RetainedRegion`] so
/// scroll-driven active-turn updates and hover preview cards never rebuild `view::app()`.
pub(super) fn mount(s: &App, p: &Pal, shown: &str, top: f32, composer_h: f32) -> El {
    let host = el()
        .key("turn-timeline-host")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .paint_order(2);
    let Some(slot) = s.kernel.slots.try_untracked(&TURN_RAIL_HOVER) else {
        return host.children(build_inner(s, p, shown, top, composer_h));
    };
    let shown_owned = shown.to_owned();
    host.retained(&slot.scroll.region, move |s: &App, cx: &mut Cx<App>| {
        let pal = crate::view::WindowPalette::sync_retained(s, cx);
        el().key("turn-timeline-inner")
            .w_full()
            .h_full()
            .children(build_inner(s, &pal, &shown_owned, top, composer_h))
    })
}

fn build_inner(s: &App, p: &Pal, shown: &str, top: f32, composer_h: f32) -> Option<El> {
    if s.narrow() {
        return None;
    }
    let [_, _, view_w, view_h] = s
        .kernel
        .slots
        .untracked(&crate::message_nav::MESSAGE_NAV)
        .view
        .get()
        .or_else(|| rune::memo::layout_with("timeline-area", |r| r))?;
    let content_w = session_view::TimelineHost::content_width(s);
    if (view_w - content_w) * 0.5 < MIN_GUTTER {
        return None;
    }
    let transcript = rune::Tracked::untracked(&s.transcripts).get(shown)?;
    let turns = collect_turns(s, shown, transcript, top, composer_h);
    let total_turns = turns.len();
    if total_turns < 2 {
        return None;
    }
    let rail_top = top + 20.0;
    let rail_bottom = composer_h + 20.0;
    let avail_h = (view_h - rail_top - rail_bottom).max(48.0);
    let cap = ((avail_h / MIN_TICK_PITCH).floor() as usize).clamp(8, MAX_TICKS);
    let sampled = sample_turns(turns, cap);
    let pitch = (avail_h / sampled.len() as f32).clamp(MIN_TICK_PITCH, MAX_TICK_PITCH);
    let stack_h = pitch * sampled.len() as f32;
    let stack_top = rail_top + ((avail_h - stack_h) * 0.5).max(0.0);

    let animate = !*s.appearance_state.reduced_motion && !settled_software();
    let tick_spring = if animate { Spring::new(0.18, 0.0) } else { Spring::NONE };
    let tick_fade = if animate {
        Anim::new(Curve::tween(0.16, Easing::EASE_OUT))
    } else {
        Anim::INSTANT
    };

    let hovered = s
        .kernel
        .slots
        .try_untracked(&TURN_RAIL_HOVER)
        .and_then(|slot| slot.hovered.borrow().clone())
        .filter(|h| h.session_id == shown);

    let mut stack = col().key("turn-timeline-ticks").w(RAIL_W).gap(0.0);
    for (slot_idx, mark) in sampled.into_iter().enumerate() {
        let is_hovered = hovered.as_ref().is_some_and(|h| h.prompt_id == mark.prompt_id);
        let in_view = mark.vis != TurnVis::Offscreen;
        let sid_press = shown.to_owned();
        let pid_press = mark.prompt_id.clone();
        let sid_hover = shown.to_owned();
        let pid_hover = mark.prompt_id.clone();
        let preview_hover = mark.preview.clone();
        let tick_center_y = stack_top + (slot_idx as f32 + 0.5) * pitch;
        let label = if mark.preview.is_empty() {
            opencode_i18n::t!("rune.turnRail.turn", index = mark.index + 1)
        } else {
            opencode_i18n::t!("rune.turnRail.turnPreview", index = mark.index + 1, preview = mark.preview)
        };
        let (bar_w, bar_h, bar_op) = if is_hovered {
            (14.0, 2.0, 1.0)
        } else {
            match mark.vis {
                TurnVis::Focal => (12.0, 1.75, 0.94),
                TurnVis::Visible => (8.5, 1.5, 0.50),
                TurnVis::Offscreen => (6.0, 1.5, 0.22),
            }
        };
        let bar = el()
            .key("bar")
            .w(bar_w)
            .h(bar_h)
            .radius(bar_h * 0.5)
            .fill(p.text)
            .opacity(bar_op)
            .motion(tick_spring)
            .opacity_motion(tick_fade);
        let tick = with_prefixed_key("turn-tick-", &mark.prompt_id, |k| row().key(k))
            .role("button")
            .label(label)
            .w(RAIL_W)
            .h(pitch)
            .center_y()
            .hover_group_focus()
            .focus_default(p)
            .on_hover_change(move |s: &mut App, inside: bool, tx: &mut Tx| {
                if inside {
                    set_hovered(
                        s,
                        Some(HoveredTurn {
                            session_id: sid_hover.clone(),
                            prompt_id: pid_hover.clone(),
                            index: mark.index,
                            total: total_turns,
                            in_view,
                            preview: preview_hover.clone(),
                            tick_center_y,
                        }),
                        tx,
                    );
                } else {
                    clear_hovered_if(s, &pid_hover, tx);
                }
            })
            .on_press(move |s: &mut App, tx: &mut Tx| {
                set_hovered(s, None, tx);
                crate::message_nav::jump_to(s, &sid_press, &pid_press, tx);
            })
            .child(bar);
        stack = stack.child(tick);
    }

    let rail = col()
        .key("turn-timeline-rail")
        .pin(Some(RAIL_LEFT), Some(rail_top), None, Some(rail_bottom))
        .w(RAIL_W)
        .paint_order(2)
        .child(spacer())
        .child(stack)
        .child(spacer());

    let card = hovered.map(|h| preview_card(p, &h, top, composer_h, view_h, animate));

    Some(
        el().key("turn-timeline-layer")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .paint_order(2)
            .child(rail)
            .children(card),
    )
}

fn preview_card(p: &Pal, h: &HoveredTurn, top: f32, composer_h: f32, view_h: f32, animate: bool) -> El {
    let blur_active = glass_blur_active(p);
    let surface = if p.dark { p.layer1 } else { p.bg_base };
    let tint = surface.alpha(if blur_active { if p.dark { 0.86 } else { 0.90 } } else { 1.0 });
    let (rim_top, rim_bot) = glass_rim(p);
    let min_y = top + 12.0;
    let max_y = (view_h - composer_h - 104.0).max(min_y);
    let card_y = (h.tick_center_y - 34.0).clamp(min_y, max_y);
    let header_ink = if h.in_view {
        if p.catppuccin_accents() { p.accent } else { p.text }
    } else {
        p.muted
    };
    let head = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text(opencode_i18n::t!("rune.turnRail.position", index = h.index + 1, total = h.total))
                .font(UI_SMALL)
                .color(header_ink),
        )
        .children(h.in_view.then(|| text(opencode_i18n::t!("rune.turnRail.inView")).font(UI_SMALL).color(header_ink)));
    let body_text = if h.preview.is_empty() {
        opencode_i18n::t!("rune.turnRail.emptyPrompt").to_owned()
    } else {
        h.preview.clone()
    };
    let mut card = col()
        .key("turn-timeline-preview-card")
        .pin(Some(RAIL_LEFT + RAIL_W + CARD_GAP), Some(card_y), None, None)
        .w(CARD_W)
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .radius(10.0)
        .fill(tint)
        .border_gradient(0.5, rim_top, rim_bot)
        .elevate(p.floating)
        .clip_soft(0.0)
        .motion(if animate { Spring::new(0.16, 0.0) } else { Spring::NONE })
        .inert()
        .a11y_hidden()
        .paint_order(3)
        .child(head)
        .child(text(body_text).font(UI).color(p.text).wrap());
    if blur_active {
        card = card.backdrop_blur(18.0);
    }
    card
}

fn collect_turns(
    s: &App,
    shown: &str,
    transcript: &opencode_kit::model::Transcript,
    top: f32,
    composer_h: f32,
) -> Vec<TurnMark> {
    let marks = s.timeline_fx.ends.recall.marks(shown);
    if let Some((proj, visible)) = marks.drawn_rows() {
        let mut starts: Vec<(usize, usize)> = Vec::new();
        for (row_idx, spec) in proj.iter().enumerate() {
            if let RowContent::User { message, .. } = spec.content {
                starts.push((row_idx, message));
            }
        }
        if !starts.is_empty() {
            let total_rows = proj.len();
            let viewport = marks.view_drawn_rect().map(|[_, vy, _, vh]| {
                let vis_top = vy + top;
                let vis_bot = (vy + vh - composer_h).max(vis_top + 1.0);
                (vis_top, vis_bot, vis_top + (vis_bot - vis_top) * 0.25)
            });

            let mut out = Vec::with_capacity(starts.len());
            let mut best_focal: Option<(usize, f32, f32)> = None;
            let mut any_geom_overlap = false;

            for (turn_idx, &(row_start, msg_idx)) in starts.iter().enumerate() {
                let row_end = starts.get(turn_idx + 1).map_or(total_rows, |&(next, _)| next);
                let Some(Message::User { id, text }) = transcript.messages.get(msg_idx) else {
                    continue;
                };
                let mut vis = TurnVis::Offscreen;
                if let Some((vis_top, vis_bot, reading_y)) = viewport {
                    let mut overlap = 0.0f32;
                    let mut min_dist = f32::INFINITY;
                    let scan_start = row_start.max(visible.start);
                    let scan_end = row_end.min(visible.end);
                    for row_idx in scan_start..scan_end {
                        if let Some(spec) = proj.get(row_idx)
                            && let Some([_, ry, _, rh]) = marks.row_drawn_rect(&spec.key)
                            && rh > 0.0
                        {
                            let row_bot = ry + rh;
                            let ov = (row_bot.min(vis_bot) - ry.max(vis_top)).max(0.0);
                            if ov > 0.0 {
                                overlap += ov;
                                let dist = if reading_y >= ry && reading_y <= row_bot {
                                    0.0
                                } else {
                                    (reading_y - ry).abs().min((reading_y - row_bot).abs())
                                };
                                min_dist = min_dist.min(dist);
                            }
                        }
                    }
                    if overlap > 0.0 {
                        any_geom_overlap = true;
                        vis = TurnVis::Visible;
                        let out_idx = out.len();
                        let better = match best_focal {
                            None => true,
                            Some((_, best_ov, best_dist)) => {
                                (min_dist == 0.0 && best_dist > 0.0)
                                    || ((min_dist == 0.0) == (best_dist == 0.0) && overlap > best_ov)
                            }
                        };
                        if better {
                            best_focal = Some((out_idx, overlap, min_dist));
                        }
                    }
                } else if row_end > visible.start && row_start < visible.end {
                    vis = TurnVis::Visible;
                }
                out.push(TurnMark {
                    index: turn_idx,
                    prompt_id: id.clone(),
                    preview: text.with_str(compact_preview),
                    vis,
                });
            }
            if let Some((focal_idx, _, _)) = best_focal {
                out[focal_idx].vis = TurnVis::Focal;
            } else if !any_geom_overlap {
                // Fallback when row rects haven't been drawn yet: highlight last turn intersecting visible.
                if let Some(last) = out.iter_mut().rev().find(|m| m.vis == TurnVis::Visible) {
                    last.vis = TurnVis::Focal;
                } else if let Some(last) = out.last_mut() {
                    last.vis = TurnVis::Focal;
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    let mut out = Vec::new();
    for msg in &transcript.messages {
        if let Message::User { id, text } = msg {
            let idx = out.len();
            out.push(TurnMark {
                index: idx,
                prompt_id: id.clone(),
                preview: text.with_str(compact_preview),
                vis: TurnVis::Offscreen,
            });
        }
    }
    if let Some(last) = out.last_mut() {
        last.vis = TurnVis::Focal;
    }
    out
}

fn sample_turns(turns: Vec<TurnMark>, cap: usize) -> Vec<TurnMark> {
    let len = turns.len();
    if len <= cap || cap < 2 {
        return turns;
    }
    let mut keep = vec![false; len];
    keep[0] = true;
    keep[len - 1] = true;
    for (i, t) in turns.iter().enumerate() {
        if t.vis != TurnVis::Offscreen {
            keep[i] = true;
        }
    }
    let step = (len - 1) as f32 / (cap - 1) as f32;
    for k in 1..(cap - 1) {
        let idx = ((k as f32) * step).round() as usize;
        if idx < len {
            keep[idx] = true;
        }
    }
    turns.into_iter().enumerate().filter(|&(i, _)| keep[i]).map(|(_, t)| t).collect()
}

fn compact_preview(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = true;
    let mut count = 0usize;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
                count += 1;
            }
        } else {
            out.push(ch);
            prev_ws = false;
            count += 1;
        }
        if count >= MAX_PREVIEW_CHARS {
            out.push('…');
            break;
        }
    }
    out.trim_end().to_owned()
}
